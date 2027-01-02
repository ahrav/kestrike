# CI scheduling

Read this before changing workflows or reasoning about lane order and runner
capacity, as `AGENTS.md` directs. Each script documents its own mechanics in
its header; this file holds the policy that chooses what runs where.

## Fast tier

Pull requests and pushes to `main` run, in dependency order:

1. Comment policy, script contract tests, hardware smoke checks, the
   `lane-script` job's install of the pinned stable, and pinned
   stable rustfmt over every tracked Rust file,
   including the Verus, GenMC, and fuzz sources outside the workspace. The
   review workflow's contract cases run in the workspace suite of step 3.
   The lane script's cases of the tools crate, under
   `crates/kestrike-tools/tests/rust_lane/` and the entries `rust_lane_*`
   beside it, run in the workspace suite of step 3.
2. The small RC11 checker after step 1, which runs
   [the lane's two litmus sets](#the-litmus-sets-of-the-rc11-lane). Native
   preflight starts independently
   on the build runners, so a busy fast runner does not leave them idle.
3. The workspace after native preflight, on a build runner whose service
   has a memory maximum of 24 GiB, as
   [Runner capacity and isolation](#runner-capacity-and-isolation) states.
   The workflow that holds the lane's job, `agent-checks`, is switched off
   in the repository's settings, so no runner runs the lane today and
   nobody reads a green run of it. The lane runs format, check, clippy, the build
   of the test binaries in eight steps, their two listings, the ordinary
   test suite, the atomic-site census check
   `bash scripts/tool.sh classify-atomics check`, built ahead of `clippy`
   by a first call of the tool's help, which runs
   here because the `mc-atomic-classification` record's credit needs the
   census the lane's witness tests validate, the bound on the library test
   process's peak resident memory, and the simulation worker's
   protocol contract case under `--cfg protocol_contract`, in its own target
   directory, which feeds each worker output form the supervisor's parser
   reads through that parser. The lane writes the case's run to
   `contract.txt` in the evidence and fails without the case's passing
   line there; the workspace receipt binds that file, and credit reads
   the line from it again, so a completed receipt whose `contract.txt`
   lacks the line is refused. The lab step for the owner binary's
   package, which follows the contract case, is stated at the end of this item. Cargo starts each test binary of the suite
   through the tool `peak-rss`, by the path of the tools' binary that
   the step `tool` built, `target/tools/<host>/debug/kestrike-tools`,
   and its `run` records two figures of the binary's peak resident
   memory in `peak-rss.txt` in the evidence. The first is the runner's
   wait's: the largest resident set among the binary and the descendants
   it waited for, so a compiler that a test case starts and waits for
   reads there. The second is the binary's own, which counts no child:
   a test executable of the `kestrike` crate writes it from an exit
   handler to a file the runner names, as
   [The tool peak-rss](tools.md#the-tool-peak-rss) states. The workspace
   receipt binds that file as well, and credit holds the library's test
   process to the lane's two bounds again in the bytes it binds, so a
   completed receipt whose record does not show that process within
   them is refused. The lane fails when the
   library's test process, `kestrike-<hash>`, or `net_unit-<hash>`,
   `failover_unit-<hash>`, `storage_unit-<hash>` or `cell_unit-<hash>`,
   which run the library's unit tests of `net`, of `failover` and `host`,
   of `storage` and of the measurement cell's trees, peaked itself above
   `LIBRARY_PEAK_MIB` in `scripts/rust-lane.sh` (4096 MiB on four test
   threads), when the largest process of its tree peaked above
   `LIBRARY_TREE_PEAK_MIB` (8192 MiB), when its row holds no own figure,
   as the row of a process that a signal ended or that ran no exit
   handler does, or when the record holds no row of one of the five, and
   the message names that process's figures; credit refuses the same
   records, and a lane script that declares no `LIBRARY_TREE_PEAK_MIB`
   is a gap of a completed workspace receipt. Credit also holds the
   rows of the five patterns to the run by file name: a row whose
   executable no `Running` line of the bound `run.txt` names, an
   executable of those lines that one of the patterns matches and
   no row names, a name whose rows and `Running` lines differ in number,
   a row whose process did not end at exit 0,
   and a receipt that binds no `run.txt` are each such a gap. A record
   of another run that holds the same names in the same numbers passes
   this rule. An empty `UNIT_TEST_PROCESSES` fails the lane and is a
   gap at credit. Credit reads the lane's four settings and its two
   lists of cases, `MOUNT_CASE` and `LAB_CASES`,
   for the workspace job alone, and a line of the script that holds a
   second assignment of one of the six, in the forms that `assigned` of the
   verifier counts, is a fault of that job's credit. The script makes
   the four settings and the two lists read-only behind their
   declarations, so no later write changes the value of one. A refused
   write in a subshell, or through `declare` or `unset`, leaves the lane
   running where the script handles its failure.
   The two bounds sum to
   12288 MiB, 8192 MiB less than the 20480 MiB at which the service of this
   lane's runner ends a step. The bounds read two figures of one test
   binary and the maximum counts every process of the step, so that
   difference is no measured reserve. The tree's figure also holds each
   case that a test runs in a fresh process of its own executable: such
   a process is a waited child, so it is held to the tree's bound and
   not to the process's.
   Cases of `net_unit` start the launcher's fresh build of the tools
   binary, whose compiler of the tools crate's library read 4,432 MiB on
   an aarch64 host on 2026-12-22 and 6,980 to 7,191 MiB in eight whole
   runs of 2026-12-28, where the test process itself read
   2,972 to 3,441 MiB in seven runs; the entry of 2026-12-23 under
   "Judges and receipts" in `docs/DECISIONS.md` holds the measurement.
   The reading of 2026-12-22 was taken ahead of `opt-level = 2` for the
   tools crate in the dev profile: the launcher passes its build no
   profile value, so the fresh build compiles the tools crate at that
   level. One reading at each level, 4,732 MiB at level 0 and 5,098 MiB
   at level 2, stands with its frame in the entry of 2026-12-27 on the
   dev profile's level for the tools crate, under "Tooling" in
   `docs/DECISIONS.md`.
   A test executable of the `kestrike` crate fixes glibc's trim
   threshold at 128 KiB at its start where `PEAK_RSS_OWN` and
   `PEAK_RSS_RUNNER` are set, the process that `PEAK_RSS_RUNNER` names
   is its parent and its C library is glibc, behind which
   the process of `net_unit` read 2,257 and 2,357 MiB in two runs of
   the whole executable, which the entry of 2026-12-23 under "Tests"
   holds, and 2,518 MiB, 1,578 MiB under the bound, in one whole run
   of the lane on the same day. That run of the lane used four Cargo
   jobs and four test threads on an aarch64 host, at the commit that
   added the setting, its record's row of
   `net_unit` holds 2,577,500 KiB as the process's own peak, and it
   ended at exit 1 on two other suites.
   Where
   `bash scripts/tool.sh peak-rss holds "$EVIDENCE"` exits 0 inside 30 seconds,
   the lane has the runner start each test binary in a Landlock domain
   in which no process opens a file under `EVIDENCE` to change it or
   changes a name there or on its path, and the summary says so. No
   test process holds `run.txt` open: the suite's standard output and
   error are a pipe, and the lane copies what arrives into `run.txt`,
   so a test process adds to that file by printing and changes no line
   that stands there. A case that writes to its process's descriptors,
   or starts a process that does, can put bytes between a case's name
   and its outcome word, which breaks that line of `run.txt`. The judge
   therefore takes the outcomes of each test binary that runs libtest's
   harness from a record of the binary's own: the lane names the
   evidence directory in `PEAK_RSS_OUTCOMES`, the runner gives such a
   binary a file of the runner's private directory as libtest's
   `--logfile` and copies it to
   `<binary>.<the runner's process ID>.outcomes` in the evidence when
   the binary ends, and the lane passes `--outcomes "$EVIDENCE"` to
   `select-tests run`, as [The tool peak-rss](tools.md#the-tool-peak-rss)
   and [The test selector](tools.md#the-test-selector) state. `judge`
   removes the evidence's `.outcomes` files ahead of the suite, with
   `run.txt`, so each record behind the suite is this run's. A record
   stands under `EVIDENCE` once its binary has ended, so a held test
   process changes none that stands; the log of a running binary stands
   in the runner's directory under the temporary directory, where the
   binary itself writes it. The
   judge reads the `doc:` targets and the four targets with a harness
   of their own (`sim_worker`, `sim_launch`, `custody` and `host`) from
   `run.txt` as before: a case of one of them can still break its own
   line there. The workspace receipt binds the digest of each record
   its judgment read, and credit derives that judgment again over the
   records the evidence holds; an evidence directory that holds no
   record is judged on `run.txt` alone. The files
   outside `EVIDENCE` stay the suite's to write, among them the scripts
   the lane runs after it and the tools' binary and sources, the tool
   `select-tests` among them. A held process cannot mount, even in its
   own user namespace, so the fifty-four cases that mount, `MOUNT_CASE`
   in `scripts/rust-lane.sh`, each take their
   `not run` path held and pass without their bodies: thirty of the
   kernel crate's suite, ten of the reconciler's library, four of the
   campaign supervisor's library, three of the tools crate's test target
   `tools`, whose lanes end ahead of the removal of a directory that holds
   a mount, and seven of
   `crates/kept-threads/src/descriptor_tests.rs`,
   `a_thread_names_itself_under_a_read_only_proc`,
   `a_directory_takes_the_kind_of_the_mount_it_stands_on`,
   `a_record_on_another_mount_is_refused`,
   `a_refused_root_or_record_leaves_no_descriptor_open`,
   `a_check_fails_where_the_callers_fdinfo_stands_behind_a_mount`,
   `a_checked_root_opens_its_child_behind_a_mount_over_proc` and
   `a_record_name_behind_a_mount_leaves_a_held_number_unowned`. The
   supervisor's four are the cases of its library that run through
   `in_a_mount_namespace` of
   `crates/campaign-supervisor/src/store/publish_tests.rs`, three of that
   file,
   `a_tree_removal_stops_at_a_mount_and_leaves_what_stands_behind_it`
   among them, and one of `campaign/seeds/fuzz_tests.rs`.
   The same holds for five cases outside the list. The namespace legs of
   `a_pidfd_is_owned_only_through_records_beneath_the_held_proc` in
   `crates/kestrike-tools/tests/process_support/mod.rs` need
   `unshare --user --map-root-user --mount`, print `not run` under the
   hold and pass without their bodies, and no step runs them outside the
   hold: the case stands in a test target, and the step outside the hold
   runs library tests. The case
   `a_marker_inherited_by_a_run_of_other_arguments_mounts_in_no_caller_s_namespace`
   of `publish_tests.rs` starts the listed tree-removal case in a process
   of its own, which takes the same
   `not run` path held. The case
   `a_mount_placed_after_the_open_cannot_supply_the_held_entry_s_mount_id`
   of `crates/kestrike-tools/src/tools/pre_push_checks/worktree_tests.rs`
   prints `skipped:` and passes the same way. So do
   `a_start_takes_one_inode_on_two_mounts_for_two_directories` of
   `crates/kestrike/src/native/hosted_tests/two_mounts.rs`, which prints
   `not run`, and
   `an_input_under_a_bind_mount_of_the_evidence_directory_is_refused` of
   `crates/kestrike-tools/src/tools/lane_read/artifact_tests.rs`, which
   prints `skipped:`. These are the cases this
   guide names; a further case that mounts passes held without its body
   as well. Where the suite runs held, the lane therefore shows no mount
   of these five: the namespace legs of the first, the mount of the
   tree-removal case that the second starts, and the bodies of the others.
   The second still asserts held: its child passes one case and reports
   no attempted mount.
   The test harness keeps the output of a passing case, so `run.txt`
   shows each of these cases as `ok` with no line of its skip.
   Where the kernel offers no Landlock ABI 3, the ten cases of
   `crates/kestrike-tools/tests/rust_lane_held.rs` and
   `crates/kestrike-tools/tests/rust_lane_suite.rs` that start a held
   suite print `skipped:` and pass without their bodies as well.
   Before the suite, whether it will run held or not, the workspace lane
   runs every mount case listed in `scripts/rust-lane.sh` outside the
   hold and fails unless each runs its body and passes. The run sets
   `KESTRIKE_REQUIRE_BODY`, under which a case's `not run` path fails,
   and writes a new `unheld.txt`, in which the lane requires, once for
   each listed case, the case's passing line and its `body ran` line,
   and no further line of either kind.
   The listed cases outside the kernel crate start their bodies under
   `unshare --user --map-root-user --mount`, so the lane's host needs
   that program and a user and mount namespace it can make. That run of
   `unshare` is the probe alone. The bodies need more: the supervisor's
   four start `mount` and `umount` by name, for a bind mount and a tmpfs
   mount in that namespace; the seven of `kept-threads` make tmpfs
   mounts and bind mounts there, and one remounts `/proc` read-only.
   The three of the tools crate make no probe. Their helper
   `Lane::over_mount` of `crates/kestrike-tools/tests/rust_lane/mod.rs`
   starts the lane under `unshare` with those words and
   `--propagation unchanged`, behind a wrapper that binds a directory,
   with `mount` by name, at or below the tree the lane removes, and
   ends at 77 where that mount fails. Once the bind stands, the wrapper
   writes a mark through a descriptor that it closes before it starts
   the lane, so no process of the lane inherits a descriptor of the
   mark. Where the wrapper has no number for that descriptor, or cannot
   write the mark or close the descriptor, it ends at 97 and starts no
   lane. `Lane::mount_kept` reads the finished run by that mark and
   starts no second `unshare`. The mark shows that the bind stood and
   that the wrapper wrote it, not that the lane started. Behind the
   mark the case judges the run whole, also where the lane's command
   did not start: an exit of 1, the lane's failure file and the entry
   beyond the mount. A run without the mark takes the `not run` path
   where it ended at 77 or at 1, the status of `unshare`'s own failure,
   which is also the lane's own exit. Any other end without the mark
   fails the case.
   Five of the listed cases, the four of `bind::fuse_base_tests` and
   `a_path_write_unlinks_an_empty_stage_only_where_the_listing_shows_its_exact_name`
   of `bind::equated_names_tests`, mount a
   FUSE file system that a thread of the case's forked copy serves. For them the
   lane's host needs a user and mount namespace that the lane's user can
   make; a `/dev/fuse` that the lane's user opens for reading and
   writing; and a kernel that mounts FUSE for the root of a user
   namespace, as Linux does from 4.18 on. The four need in that
   namespace a tmpfs mount, a recursive bind of `/proc` and `chroot` as
   well. On a host that lacks one of
   these, each case that needs it takes
   its `not run` path, which fails the case under
   `KESTRIKE_REQUIRE_BODY` with the premise it names, and the lane fails.
   Its headline names the first listed case, in the list's order, that
   lacks its passing line or its `body ran` line. Cargo stops at the
   first test executable that fails, so that case can be one whose
   executable never started: the output of the executable that failed,
   in `unheld.txt`, names the case that failed. Such a host gives no
   passing run of the lane.
   The lane also fails where that run changed, removed or replaced a
   file that stood under `EVIDENCE` ahead of it, `pins.txt`, an earlier
   step's output and the listings among them. A completed workspace
   receipt binds `unheld.txt`, and credit requires one exact passing
   line there for each listed case and no line of another case. Where the probe does not exit 0 in that time, the suite
   runs unheld and the reason goes to the lane's standard error. A
   runner offers the hold with Linux 6.2 or later and `landlock` in
   `/sys/kernel/security/lsm`, and an `EVIDENCE` named by its physical
   path. A held test binary makes no entry directly in a directory above
   `EVIDENCE`: the probe refuses a `TMPDIR` that is one, and a `TMPDIR`
   or a home directory that is `EVIDENCE` or below it, and a held lane
   makes `~/.tmp` before the suite, under which the bind, SPDK connect
   and soak tests keep their state and the measurement cell's cases make
   a scratch root where their two earlier bases refuse one, and, where no entry stands under
   that name, `target` at the checkout's top, below which the tools'
   launcher builds.
   Kestrike's unit tests build as five test targets from one module
   tree: the library's; `net_unit`, which holds the tests of `net` but
   those of the test modules `crates/kestrike/src/net/mod.rs` declares
   above its `unit_test!` and those of `body_check`, `client`, `owner`,
   `takeover_history_tests::preserve_replay` and its sibling `join_replay`,
   which define their own; and `failover_unit`, which holds the
   tests of `failover` but
   those of the seven test modules that define their own `unit_test!`, the
   Quint replays and the two modules of the `isa-aarch64` lane's tests,
   which those lanes run in the library's target by name, and the tests of
   `host`, whose `mod.rs` hands them to that target with no module that
   defines its own; and
   `storage_unit`, which holds the tests of `storage` but those of the 42
   modules that define their own `unit_test!`: the SPDK hardware tests with
   the measurement cell and `warm_cycle`, which the hardware lane runs, and
   whose commands the binary `kestrike-measure` runs in each measurement once
   the recipe's later block builds it, and the
   modules whose tests the Miri lane, the Miri sweep, the ISA lanes, the
   ThreadSanitizer step, the litmus lane, the barrier scan, the Quint replay,
   the registry's `ordinary` rows and the inventory's `loom` entries name
   in the library's target. `bash scripts/tool.sh select-tests check` holds
   that list, `STORAGE_LIBRARY` of
   `crates/kestrike-tools/src/selector/check.rs`, to the sources and to
   those lanes and records, the `id` of each case of
   `scripts/hardware-profiles.json` among them.
   The fifth target, `cell_unit`, holds the tests of three trees below the
   SPDK hardware tests, `batch`, `cell` and `gated`,
   each of whose `mod.rs` defines the tree's `unit_test!`. Ten modules of
   those trees define their own and hand their tests to
   `command_unit_test!`: they hold the 65 ignored commands a cell starts
   by name, `cell::commands::*`, `cell::measure::*`, `cell::merge::merge`,
   `cell::binding::kinds::*`, `cell::plan_tests::composed::measure::measure`,
   `gated::commands::*`, `gated::crash::*`,
   `gated::late_completion::settle`, `gated::late_completion::quiet`,
   `batch::judged::judged` and `batch::measure::measure`. The trees `io2`,
   `io2_ceiling` and `io2_journal` beside them stay in the library's target and define no
   `unit_test!`. The baseline executor lays the files of `io2` alone over
   the start tree of the kind `io2`. A module that a command module declares above its own
   `unit_test!` takes the tree's macro, so its tests build in `cell_unit`
   alone, as those of `cell::binding::kinds::tests` and
   `cell::measure::recovery_tests` do, and `select-tests check` refuses a
   `mod` item below a command module's `unit_test!`, and an item macro
   call there whose expansion can declare a module. Each command compiles twice: in the library's
   test executable, which every measurement and the cell's recipe run, and
   in `cell_unit`, where the cases of those trees start a command in a
   child of their own executable. The registry holds an `ordinary` row of
   `cell_unit` beside each command's row of `kestrike`, with the same
   class and cause, and the listing judge admits a test in two unit-test
   targets only where each of them ignores it. `select-tests check` holds those
   three trees and their lists, `CELL_UNIT` of
   `crates/kestrike-tools/src/selector/check.rs`, to the sources, to
   the registry's rows and to the names that
   reach a test of them in the library's target. It holds `host` to
   `failover_unit` by the rule it holds `failover` to it, with no keeper:
   `crates/kestrike/src/host/mod.rs` hands its tests to that target by one
   `unit_test!` ahead of its module declarations, no file of `host` defines
   one of its own, and a test of `host` that a lane, a registry row, a
   hardware profile or the inventory places in the library's target is
   refused; a path of `host` or of `storage` at any depth, a filter among
   them, read by the check on a line of `scripts/rust-lane.sh` before the
   check's per-line comment cutoff or in a string of the keyops driver is
   judged by the package and the targets of the command the check assigns to
   the path: on a command of the kernel package it is refused where, by the
   check's rules, no target that the command selects builds it, on a command
   of another package it places nothing, and one whose command the check does
   not read is refused; the entry of 2026-12-21 on `select-tests check` in
   `docs/DECISIONS.md` gives examples of the commands the check reads, what
   it reads as no path, and its limits. Two decisions of 2027-01-01 replace
   limits of that entry: the one on
   [a lane line and a declaration](../decisions/2027-01-01-0130-selector-reads-what-the-lane-reads.md)
   and the one on
   [a Cargo test command](../decisions/2027-01-01-0335-selector-reads-a-command-as-cargo-runs-it.md).
   The path of a documentation step is
   left unread as such where it stands behind `--doc` on a line that is
   `step`, a name, `deadline`, a limit, then `cargo`, `cargo "+$NAME"` or
   `"${NAME[@]}"`, where the script assigns the array once as a Cargo command up
   to its word `cargo`, then `test`, any plain words, `--doc` and words to the line's
   end, every word but those two quoted ones of letters, digits and
   `_:-.=/+,@`, with no word `--` or `--doc` ahead of that `--doc` and no
   `--lib` in the line's code. On a documentation step of another form the
   check judges the paths left after its comment and `--skip` rules by the
   package and the targets of their command, so a step of the kernel package that
   writes out a path of `host` or `storage` as its filter in another form is
   refused until its writer extends the form in `documented`
   of `crates/kestrike-tools/src/selector/check.rs`, whose comment and
   [decision](../decisions/2026-12-31-1159-documentation-path-by-the-step-form.md)
   state that form, the one of a list's entry and their limits. The first of
   the two decisions of 2027-01-01 replaces the limit on an array in the
   command's place. The check reads
   the script as it is written: it sees no path that Bash builds by an expansion,
   as `{host,storage}::`.
   `crates/kestrike/src/lib.rs` states how, and the case
   `rust_lane_text::each_unit_test_of_the_kestrike_builds_in_exactly_one_target`
   of `crates/kestrike-tools/tests/rust_lane_text.rs` refuses a group of
   tests that no root, or more than one, keeps, but for the group of
   `command_unit_test!`, which the library's root and `cell_unit`'s keep.
   The same case holds the roots that keep a group under `cfg(clippy)` to
   the roots that keep it in the compiler's build, so the step `clippy`
   lints each unit test in the target that runs it. A test keeps its name in
   the listings, the inventory and the
   catalog. Its frames do not: in a backtrace a test of `net_unit`, and the
   crate's own code below it, reads `net_unit::net::` where it read
   `kestrike::net::`, a test of `failover_unit` reads
   `failover_unit::failover::` or `failover_unit::host::`, a test of
   `storage_unit` reads `storage_unit::storage::` and a test of `cell_unit`
   reads `cell_unit::storage::`, so a search of a log for a frame of such a
   test takes `net_unit::`, `failover_unit::`, `storage_unit::` or
   `cell_unit::`.
   A test module's declaration can be [wrapped](#test-wraps): the
   target that keeps its tests and the simulation worker's then compile the
   module, and every other target drops it with its fixtures.
   The five unit test targets
   and the simulation worker's target each compile the whole tree less
   the modules that they drop, so the
   lane builds the worker's in `build-worker`, `net_unit` in `build-net`,
   `failover_unit` in `build-failover`, `storage_unit` in `build-storage`,
   `cell_unit` in `build-cell`,
   the library's test target in `build-library`, the tools crate's
   library test target, which holds that crate's unit tests, in
   `build-tools-library` and
   the rest of the selection in `build`, one of the seven compilers at a
   time, ahead of the listings, which then compile nothing. `build` holds
   the tools crate's `tools` test executable and the workspace's other
   units.
   A host of `cargo test -p kestrike-tools --test tools` needs a user
   service manager that gives `systemd-run --user --scope -p Delegate=yes`:
   the case
   `chaos_recorded::whole::the_built_harness_gives_each_recorded_whole_run_under_a_delegated_cgroup`
   starts the built harness through a copy of the launcher with stand-ins for
   `rustup`, Cargo and rustc. It fails with `systemd-run`'s reason where no
   delegated scope opens. A real launcher build needs `rustup` and the workflow's
   pinned toolchain. The Linux pre-push judges row runs the library cases
   (`--lib -- chaos_`); this delegated-scope case runs in `--test tools`.
   A host of `cargo test -p kestrike-tools --lib` needs Linux 5.11 for the
   library test executable's close-on-exec marking, Linux 6.9 for its
   watcher's group signal, and a user namespace that its user can make for
   one run of the in-flight case and for the quarantine tool's case of a node
   named `unknown`: on an older kernel the cases of
   `restart::watcher::tests` that end a role and require its stand-ins' end
   fail ([the tools guide](tools.md#adding-a-tool) states the arrangement).
   The lanes' hosts read on 2026-12-28 run Linux 6.12.115. The suite
   (`cargo test --locked --workspace --no-fail-fast`) ran on Linux 6.18.62
   on that day alone, once, on one aarch64 host of 32 CPUs with Amazon
   Linux 2023, at `2149af7886` with the clock value's case of
   `storage::portable::segment_v2_tests` repaired: 50,485 passed, 636 were
   ignored and two failed. One of the two was the unwinding scope's write to
   a file on XFS, which passes there since its repair of the same day. The
   other is the delegated-scope case above: the run gave it no user service
   manager. With one, the 15 cases of `chaos_recorded::whole::` pass there.
   No suite ran on Linux 6.18 on x86-64, and no hardware lane ran there.
   Each build
   step's Cargo starts through `bash scripts/tool.sh peak-rss run`, which records the
   step's largest process in `<step>-peak.txt` in the evidence, and the
   lane's output and its summary state the eight figures, each behind its
   own step. On two Cargo
   workers, the workflow's
   count, the lane fails a step whose figure is above `COMPILER_PEAK_MIB`
   in `scripts/rust-lane.sh` (23552 MiB) or whose record holds no row, at
   that step and ahead of the next one, and the line of a figure above
   the bound names the remedy; on
   another count it states the figure and goes on. A build step whose
   command fails, as it does where the kernel kills a compiler, prints the
   verdict of its record in the lane's output, with the remedy above the
   bound on two workers, ahead of the line of the step's failure; a step
   that left no record prints that instead, and a check of the record that
   gives no verdict inside 30 seconds prints that it gave none.
   [Runner capacity and isolation](#runner-capacity-and-isolation) states
   what the bound is for. The listing judge refuses a listing in which
   two of the library's target, `net_unit`, `failover_unit`, `storage_unit` and `cell_unit`, the crate's
   `unit_tests` in the inventory, hold one test name, which a test compiled
   into both leaves, unless each target that lists the name ignores it, as
   the library's target and `cell_unit` ignore each command.
   A test of
   `net_unit`, of `failover_unit`, of `storage_unit` or of `cell_unit` that the catalog's `workspace` job cites
   stands in that target's entry of `scripts/test-inventory.json` by name,
   since the
   listing judge requires a job's cited tests of the one target that names
   the job, less those another target of the crate lists. A change that
   has a record of that job cite a test of one of the four adds the test's
   name to the entry. `bash scripts/tool.sh select-tests check` fails for a
   missing name of each of the four.
   A test that a record of that job cites and that one required target of
   another crate lists, as the tools crate's `tools` target lists a case
   of its own, is that target's test. The selector's declaration leaves it
   out of the list of the target that names the job and refuses the
   inventory where a second required target lists the test as well, and
   `bash scripts/tool.sh verify-receipts admit` looks the test up in the
   sources of the target that lists it. A change that has a record of
   that job cite such a test adds the test's name to that target's entry
   of the inventory and to `LISTED_BY_ANOTHER_CRATE` in
   `crates/kestrike-tools/src/selector/other_crate_tests.rs`, which a case
   of the selector's library holds to the tests the declaration left out.

   Check and clippy link no test binary, so the lane's eight build steps,
   `cargo test --locked --workspace --no-run` with `--test sim_worker`, with
   `--test net_unit`, with `--test failover_unit`, with `--test
   storage_unit`, with `--test cell_unit`, with `--lib` and nine `--exclude` options, with
   `--lib` and seven, and with
   none, are its
   first commands that compile
   and link the test binaries, every one of them on a runner whose
   target directory holds none. The steps have the deadlines that the
   record below states and write `build-worker.txt`, `build-net.txt`,
   `build-failover.txt`, `build-storage.txt`, `build-cell.txt`, `build-library.txt`,
   `build-tools-library.txt` and
   `build.txt` in the evidence. The two listings behind them name
   the same selection, so Cargo compiles no crate in them.
   Cargo names a library's test target by `--lib` alone, which takes
   every member's, and a selection of one package gives the kernel
   library's dependencies other features than `test --workspace` does. So
   `build-library` names `--lib` under `--workspace` and excludes each
   member whose absence leaves every unit of the selection a unit of
   `test --workspace`: `campaign-supervisor`, `kept-threads`,
   `kestrike-aws`, `kestrike-tools`, `sim-host`, `source-anchors`,
   `spdk-sys` and `unit-test-attribute`. `campaign-monitor` and
   `kestrike-reconciler` stay in the selection, since without either the
   units the kernel library depends on take other features and another
   hash; the step builds their library test targets too, under 1 GiB each
   and in its first 70 seconds. The tools crate's tests enable `process`
   of `rustix`, and the kernel library's tests reach `rustix` through
   `quint-connect`; the dev-dependencies of `campaign-monitor` name that
   feature, so `build-library`'s selection gives `rustix` the features
   `test --workspace` gives it. `build-tools-library` names `--lib` with
   six of those members excluded and with `kestrike-tools` and
   `source-anchors` in its selection, since their dependencies give the
   packages of the tools crate's tests their features. It finds the
   kernel library's test target built and compiles the tools library's,
   alone. Both lists hold for the manifests as they
   stand. A manifest change that makes an excluded member the only one
   to enable a feature of a package one of the two selections holds gives
   that step's units other hashes, and a later step would then compile
   the step's target again beside its own compilers: the kernel library's
   test compiler beside the tools library's is more than a runner's
   memory. So the lane lists, ahead of the build steps, the packages and
   features of `test --workspace` and of each of the two selections with
   `cargo tree`, each selection twice: over every edge into
   `<name>-features.txt` in the evidence, and over the normal and dev
   edges alone (`-e no-build,no-proc-macro`) into
   `<name>-target-features.txt`, under the names `workspace`,
   `build-library` and `build-tools-library` (`same_features`). The tool
   `lane-read other-features` compares each listing of a step with the
   whole selection's listing of the same edges, and the lane fails where
   a package line of the step's listing is absent from the whole
   selection's, with the package and its features.
   The fix names the feature in the dev-dependencies of a member the
   step keeps, as `crates/campaign-monitor/Cargo.toml` does, or changes
   the members the step excludes. The comparison reads what `cargo tree`
   resolves for the host's target, line by line: a line names a package,
   its version and its features and carries no mark of the copy it
   lists, so a step's line passes where any copy of that package in the
   whole selection's listing of the same edges has those features. The
   listing over every edge holds the copies that build scripts and
   procedural macros use beside the target's, and the listing over normal
   and dev edges holds the tree of a member that is a procedural macro.
   No check compares the hashes
   themselves: on a runner with an empty target directory `build.txt`
   shows a unit a step built under another hash, since the artifact
   message of the kernel library's or the tools library's test target
   then reads `"fresh":false`.
   The lane exports `CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG` at the value
   of `CARGO_PROFILE_DEV_DEBUG`. Under Cargo's default a unit that only
   build scripts and procedural macros depend on takes the ordinary debug
   level where the selection also holds it as an ordinary dependency, as
   `test --workspace` holds `unicode-ident`, and level 0 elsewhere, as a
   `--test NAME` selection does; the hashes of `proc-macro2`,
   `serde_derive`, `serde` and each target that takes them follow, and
   `build` compiled `sim_worker`, `net_unit` and `failover_unit` a second
   time. With one level in every selection `build` finds them built.
   The lane also exports `CARGO_INCREMENTAL=0` and
   `CARGO_PROFILE_DEV_CODEGEN_UNITS=256`. An incremental build raises the
   peak memory of the compiler of the library's test target, and a lane
   that starts from an empty target directory gains nothing from it. With
   it off Cargo's dev profile would take 16 codegen units, so the lane
   sets the 256 that it takes with it on.
   `CARGO_PROFILE_DEV_OPT_LEVEL=1` also keeps the links of the kernel
   crate's test targets short on aarch64. A branch there reaches 128 MiB,
   and in an executable with more code than that GNU `ld` lays stubs for
   the calls that reach farther. `ld` 2.41 then walks its table of stubs
   again and again, also in a link by hand without the
   `--fix-cortex-a53-843419` that `rustc` passes for this target, and the
   seconds of the link grow about as the stubs times the sections of code.
   Two trees of 2026-12-30, the library's test target on Cargo's plain dev
   profile, on one host at the same time:

   | Code | Sections of code | Stubs | Link by GNU `ld`, one CPU | Link by the toolchain's `rust-lld` |
   |---|---|---|---|---|
   | 177 MiB | 785,486 | 27,904 | 423 s | 2 s |
   | 191 MiB | 832,946 | 54,950 | 963 s | 3 s |

   At level 1 the second tree's library test target holds 104 MiB of code
   and its `cell_unit` 99 MiB, each with no stub. A build of a test target
   that begins to take minutes longer is read by its code first:
   `size -A EXECUTABLE` prints `.text` in bytes, against 134,217,728.
   Clippy runs on one Cargo job (`--jobs 1`): on two it checks two of the
   kernel crate's six whole-tree targets at once, and the two checks
   together passed the 12,288 MiB that a runner's service then had: 12,443
   MiB in a cgroup of that size, which the kernel then killed, and 13,066
   MiB outside one. One such check read 7,278 MiB on 2026-12-19 and 10,674
   MiB on 2026-12-28, in the records below, so two at once would pass the
   20,480 MiB that this lane's runner has. A check
   generates no code, so one job costs the step the seconds of checking
   units in turn. Each listing
   still compiles the workspace's doctests: rustdoc builds them every
   time it lists them and keeps none, so no build step can do that ahead
   of a listing. In a hand run on an m8g.4xlarge aarch64 host (Neoverse
   V2, 16 CPUs) a listing took 5.3 seconds with the workspace's 168
   doctests and 0.5 seconds without them, 5.3 seconds again pinned to
   one CPU, at a peak under 0.5 GiB resident. The listings have 1
   minute each, 11 times that, so a listing that reaches its deadline
   hung. Check has 4 minutes and clippy 36. In a run of the lane's lints
   and build steps on an aarch64 host of 32 CPUs at two Cargo jobs, from
   an empty target directory, in a cgroup
   with a runner service's four-CPU quota and 12 GiB memory maximum and
   no swap, check took 37 seconds, clippy on its one job 451, and the
   five build steps the lane then had
   200, 427, 200, 639 and 618 seconds, and in a later run in such a
   cgroup `build-storage` took 325 seconds behind the steps ahead of it.
   In a run of the seven build steps on 2026-12-11, on such a host and
   in such a cgroup, from an empty target directory, they took 226, 444,
   218, 281, 532, 534 and 530 seconds, and the largest process of each
   read 5,939, 9,659, 7,292, 7,874, 10,394, 9,345 and 4,064 MiB; the two
   largest compilers of `build`, the `tools` test executable's and the
   supervisor library's test compiler, together read 5,304 MiB. That
   run started each step's Cargo with `--timings` and ran outside the
   lane, with no lint ahead of the steps.
   In two runs of the lane's commands on 2026-12-19, on such a host and in
   such a cgroup, with the cases of `host` in `failover_unit`, the trees
   `batch`, `cell` and `gated` in `cell_unit` and each root's own tests
   under Clippy, `check` took 56 s and `clippy` on its one job 882 s, the
   eight build steps took 277 s, 441 s, 399 s, 341 s, 348 s, 488 s, 610 s
   and 593 s, and the largest process of clippy read 7,278 MiB and those of
   the build steps 7,077, 10,877, 9,892, 9,394, 9,652, 10,468, 10,567 and
   4,667 MiB. Both runs started their steps outside the lane, each through
   the peak runner but `check`. In the first, `check` and `clippy` each
   started from an empty target directory. The second ran the build steps
   in the lane's order from an empty target directory, at a tree that
   holds the tests `net`, `bind` and the SPDK hardware tests gained behind
   the first. Other builds and test runs used the host's other processors,
   so the seconds are upper readings. Until 2026-12-26 each build step's
   deadline held 1.8 times that run's build of the step.
   A record of 2026-12-26 is of the frame its runner then had: two runs of the lane itself on the tree of `main`'s commit
   `582758ce2a`, by the lane script of the commit `e6730f2b29`, which
   differs from that tree's in the bound of 15,360 MiB and its remedy
   alone, with `CARGO_BUILD_JOBS=2` in the lane's environment, each alone
   on an aarch64 host of 32 CPUs, at two Cargo
   jobs from empty target directories, in a cgroup with a four-CPU quota,
   a 16 GiB memory maximum and no swap. The first read the SPDK install
   under `/usr/local`. It took 58 s for `check`, 913 s for `clippy` and
   290, 493, 489, 387, 408, 590, 647 and 785 s for the eight build steps,
   whose largest processes read 8,213, 12,875, 12,620, 10,963, 11,202,
   13,179, 11,822 and 9,293 MiB. In it each build step compiled `spdk-sys`
   and the kernel library a second time and `build` the six whole-tree
   targets, and the lane ended at its first listing, which passed its
   minute on the same compiles;
   [Runner capacity and isolation](#runner-capacity-and-isolation) states
   the cause. The second read the install under a prefix that holds the
   install alone and was stopped at the suite's first line; it is that
   record. In it `check` took 58 s, `clippy` 912 s and the
   eight build steps 290 s, 490 s, 483 s, 377 s, 400 s, 587 s, 638 s and
   630 s, their largest processes read 8,215, 12,876, 12,613, 10,963,
   11,204, 13,196, 11,814 and 4,922 MiB, and `build` found the six targets
   built. Neither run had a kill. Ahead of `build`, the two runs' builds
   of one step differ by at most 10 s, at `build-storage`, and the first
   run's second compile is among the causes; `build` took 155 s longer in
   the first run, which compiled the six whole-tree targets again there.
   The lane's present record is of 2026-12-30, on `main`'s commit
   `a856559db3`: a run of the lane on an aarch64 host of 32 CPUs that did
   no other work, at two Cargo jobs from an empty target directory, under
   no quota and no memory maximum of a runner service. By Cargo's own
   lines `check` took 71 s, `clippy` on its one job 1166 s and the eight build steps
   398 s, 685 s, 992 s, 637 s, 901 s, 1052 s, 838 s and 825 s, with largest
   processes of 10,604, 16,455, 17,215, 14,094, 15,982, 16,768, 12,735 and
   5,355 MiB. A second host of the same type, whose memory was slower that
   hour, ran the lane on the same commit: `build-worker`, `build-net`,
   `build-failover` and `build-storage` took 499 s, 949 s, 1,294 s and
   806 s there, and `build-cell` met its deadline, then 18 minutes. The
   largest process of `clippy` read 10,674 MiB at `499f1ac11c` on
   2026-12-28, where `build-failover` took 767 s.
   Each build step's deadline is the
   least whole minute that holds 1.8 times the step's build in the
   present record: `build-worker` has 12 minutes, `build-net` 21,
   `build-failover` 30, `build-storage` 20, `build-cell` 28,
   `build-library` 32, `build-tools-library` 26 and `build` 25. The deadline of check holds
   three times its run, and that of clippy, 39 minutes, is the least whole minute that
   holds twice its run. With them and with the deadlines of the steps
   behind the suite, which the end of this item states, the lane's
   deadlines fill the workflow's step, as the paragraph on the sum below
   states.
   Each of the six listings
   of `same_features` has 5 seconds: in the lane's frame the three over
   every edge took at most one second each, and on an aarch64 host of 32
   CPUs outside that frame each of the six took under 0.1 second in three
   runs with the registry read. The step `tool`, between
   clippy and the build steps, runs
   `bash scripts/tool.sh peak-rss run true` with its record at the null
   device; its exit 0 says that the tool is registered and started and
   that its child ended with 0. The launcher builds the tools at the
   lane's first `deadline`, which starts its command through the tool
   `lane-supervise`: that build runs ahead of the step's limit and under
   no limit of the lane, and a build that fails there fails that step
   with the launcher's 127. Three cold builds of the tools from an empty
   build directory at two Cargo jobs on an idle aarch64 host of 32 CPUs,
   outside a runner service's cgroup, took 51, 52 and 54 seconds. Those
   three builds were taken ahead of `opt-level = 2` for the tools crate
   in the dev profile, which lengthens the build; no cold build with it
   was taken at two Cargo jobs on that host. In a
   lane whose target directory holds no tools' binary those seconds
   stand in the line of `fmt`, the lane's first step with a `deadline`,
   ahead of that step's 3 minutes. `fmt` itself is one thread over every
   source of the workspace: on 2026-12-29 it took 49 seconds over 4.3
   million lines in a cgroup of four CPUs on an aarch64 host of 64 CPUs
   (Neoverse V2), and 25 seconds on an earlier tree. The table `[profile.dev.package.kestrike-tools]` of
   the workspace's `Cargo.toml`, which sets that level, also outranks the
   `workspace` lane's `CARGO_PROFILE_DEV_OPT_LEVEL=1`, so the lane's steps
   `build-tools-library` and `build` compile the tools crate's library
   test target and its `tools` test target at level 2, as they stand in
   the record of 2026-12-30 above; the record of 2026-12-26 was taken at
   level 1. One reading outside the lane's frame, on an aarch64 host of 96 CPUs,
   pinned to four of them at two Cargo jobs under the lane's profile
   values, with every other target built ahead, one run each: the tools
   library's test target compiled in 688 s without the table and 763 s
   with it, with largest processes of 12,260 and 12,254 MiB, and the
   crate's `tools` test target with the library and the binary it links
   in 450 s and 533 s, with largest processes of 5,273 and 5,227 MiB.
   The step `tool`'s 1 minute holds the
   launcher's check of the built tools and the tool's start, which took
   under a second in that hand run; the lane's
   `tool took` line on the runner class that runs the job is the figure
   to judge that deadline by. The step `measure`, behind `check`, runs
   `cargo check --locked -p kestrike --features measure --bin kestrike-measure`
   and then `cargo clippy --locked -p kestrike --features measure --bin kestrike-measure -- -D warnings`,
   in one shell under the step's one deadline. The shell runs in posix mode
   and clears an inherited function `cargo` first, so an exported `cargo`
   takes the place of neither command, and an exported function under the
   name of a special builtin, such as `unset`, ends the step with a failure:
   the binary's target requires the feature `measure`, so `check --workspace`
   builds neither the binary nor the library under that feature outside
   `cfg(test)`, the build the cell recipe's later block makes. The clippy
   run denies warnings, so an `expect` of that build left unfulfilled fails
   the step as an error of that build does. Behind the
   lane's `check` in one target directory, at two Cargo jobs on four CPUs
   of an aarch64 host of 32 CPUs (Neoverse V2), outside a runner service's
   cgroup and beside other work, the check took 19 seconds and the clippy
   behind it 17; the step's 2 minutes hold above three times their sum. The
   suite's watchdog and `fmt` each gave the step one of its 2 minutes, so the lane's
   deadlines then still summed to 298 minutes. The census tool's check ahead of `clippy`
   has 1 minute for the same check and the start of
   `classify-atomics --help`; it gave the step `campaign-perf` 2 of the 3
   minutes it had.
   The suite runs under a watchdog of 150 minutes. In a run on
   2026-12-11 on an aarch64 host of 32 CPUs, in a cgroup with a runner
   service's four-CPU quota and 12 GiB memory maximum and no swap, on
   four test threads and from built test binaries, the suite took
   3,990 seconds: the `tools` test executable of the tools crate 1,595
   of them, that crate's library tests 676, the kernel library's 382,
   the supervisor library's 376, `net_unit` 339, the simulation worker
   197 and the simulation host's `host` executable 189. The `tools`
   executable alone took 1,595, 1,607 and 1,633 seconds in three runs
   there. On 2026-12-19, on such a host
   and in such a cgroup, on four test threads and from the built test
   binaries of the first of the two runs of that day, the lane's suite
   command took 5,453 seconds outside the lane. On 2026-12-28, at `main`'s commit `499f1ac11c`,
   on an aarch64 host of 64 CPUs with other work beside it, in the
   frame of 18 GiB and on four test threads, it took 6,625 seconds,
   `net_unit` 1,115 of them. One case there builds the tools twice from
   an empty directory, and since the tools crate builds at optimization
   level 2 each build takes about 330 seconds at two Cargo jobs. The
   two builds ran one behind the other; they now run beside each other, and
   `net_unit` took 791 seconds in that frame, whose processes held
   11,587 MiB of anonymous memory at the most. On 2026-12-29, over the
   train that brought that change to `main` as `d22a50472d`, the suite
   took 6,864 seconds in that frame, where the watchdog then held 7,380. It
   holds 9,000 since, 1.31 times that run: it bounds a hang, and it was
   raised once and does not follow the suite's growth. Where the suite
   reads above 7,500 seconds, cut the cost of its cases. In that run the `tools`
   executable took 2,191 seconds on four test threads and used about two
   of the four CPUs, since its cases wait on children and clocks. On
   eight test threads it took 1,641 seconds in the same frame, with every
   case passed, so the lane names `tools=8` in `PEAK_RSS_THREADS` and the
   runner starts that one program so. Every other program keeps the four
   of the workflow's `RUST_TEST_THREADS`, among them the five test
   processes whose peaks the lane bounds. In the frame of
   2026-12-19 a profile of the `tools` executable read 0.13 percent of
   its processor time in Cargo, 0.09 percent in rustc and 64.6 percent
   in the tools' own binary, which its cases start on fixtures, so its
   time is that binary's work and its cases' waits and no build. The
   lane's deadlines, the 60 seconds of the run of the mount cases, the 30 seconds of the probe
   of the suite's hold and the 30 seconds of the six listings of
   `same_features` among them, sum to 435 minutes. With 13 Git reads of the
   lane's commit, each of up to 60 seconds, and 5 minutes of margin, they
   fill the workflow's 453-minute step. The job holds 473. The sum counts the
   steps' own deadlines alone. A step's clock starts behind the launcher's
   build and its wait for a lock, and the lane's work between its steps has no
   deadline, so where these take more than the margin, the workflow's
   `timeout` ends a run ahead of a step's own deadline. The
   row judge states the same limit a second time, and it runs while the
   workflow is switched off: the recipe of
   `bash scripts/tool.sh verify-receipts row` for a row of the workspace
   lane (`RECIPE` of
   `crates/kestrike-tools/src/verify_receipts/row_workspace.rs`) starts
   the lane under that `timeout` where `EVIDENCE` names no stored run of
   the lane, as [The row judge](#the-row-judge) states. The lane's
   self-test,
   `the_workspace_step_budget_holds_the_lints_the_builds_the_listings_the_suite_the_census_and_the_contract`
   of `crates/kestrike-tools/tests/rust_lane_text.rs`, counts the
   deadlines and the Git reads in the script and holds four texts to the
   count: the sentence above, the one such sentence of this guide, the
   workflow's step, and the limit that `verification/invariants/project.yaml`
   and the claim beside it state among the row judge's premises. It asks
   for five minutes of margin at the least. A deadline whose move changes
   the sum fails the case until these texts move with it. A case of the
   verifier holds the row judge's two commands to the workflow's, word for
   word, and the case `every_lane_keeps_its_prerequisite_and_run_deadlines`
   holds the job ten minutes above the budgets of its steps. The lane's
   script, the workflow's file, the project file and the verifier's
   sources are frozen paths of a verification ledger, so they move by that
   route.

   The `build` step runs with `--message-format=json-render-diagnostics`,
   so `build.txt` also holds Cargo's artifact messages, one line of JSON
   for each unit the step compiled or found built, and the option adds
   no unit to the build. The lane reads from them the one library of the
   kernel crate whose profile is no test, takes the dependency file
   rustc wrote beside that library's `.rlib`, copies it into the
   evidence as `build-record.d` with its time kept, and gives the
   copy's path to the suite's run alone as `WEAKEN_BUILD_RECORD`; the
   summary names both paths. The case of the tools crate that runs
   `weaken-orderings check` on the checkout passes the copy as
   `--record`, so the check refuses a source exclusion that the lane's
   own build contradicts. The message selects the unit among the units
   of the target directory, where the dependency file of the library's
   test build stands beside the library's. A unit of the step's own
   features, flags and profile that the step found built is tied to the
   sources by Cargo's comparison of file times, and the
   directory is this checkout's alone, by
   [One target directory a checkout](#one-target-directory-a-checkout).
   The copy is taken right behind the `build` step, so a
   later build into the target directory leaves it as it is, and a
   held test process cannot change it; a build that lands between the
   step's end and the copy is the window that remains. A `build` step
   whose messages name no such library, or more than one, fails the
   lane ahead of the listings with the count in its sentence, and so
   does a copy that fails. The lookup takes a library by the kind
   `lib`, as the lookup of the `verus` lane does, so a manifest of the
   kernel crate whose declared crate types leave out `lib` gives a
   count of none and fails the lane there. A record the check refuses
   fails the case and with it the lane, and a stale record gives the
   check's result with no record, as
   `bash scripts/tool.sh weaken-orderings --help` states; a green
   lane's evidence names the record the check was given and does not
   say whether the check found it fresh. The workspace receipt binds
   the files it bound without the record: `build-record.d` is a file
   of the evidence directory that no receipt's inputs hold, as
   `build.txt` is. The landing gate's suite command and the tool
   `suite-with-selection` set no `WEAKEN_BUILD_RECORD`, so there the
   case runs with no record; a run of the suite holds an exclusion
   against a build only where its caller sets the variable, as this
   lane does.

   Each step of a lane writes one line to the lane's output behind its
   command: its name, the whole seconds the command took and the
   deadline it ran under, as `build took 618 s of its 28m deadline`. A
   step's own output stays in its evidence file, so these lines are what
   a job's log holds of a step's time on the runner that ran it. In
   this lane `step` writes the line, and the build of the census tool
   ahead of `clippy` writes its own. The suite runs from `judge`
   under its 150-minute watchdog, and `judge` writes the suite's line
   behind it, as `suite took 3990 s of its 150m watchdog`, in this lane
   and in each other lane whose suite it runs. The probe of the suite's
   hold runs in `suite_hold` under its 30 seconds and through no
   `step`, so a job's log holds no line for that half minute of the
   lane's 435 minutes of deadlines. The TLC run and a Kani batch are no steps either,
   since their exit statuses are the judges' to read, and their lanes
   write the same line behind each: `tlc` beside the limit the tool
   check and the identity left the run, and `kani-1`, `kani-2` and on
   beside the seconds the total left each batch, then `kani-run`, the
   seconds of all batches beside the total. Of the figures above, those
   of check, clippy, the build steps and the suite are an aarch64
   host's under a runner service's limits, and the
   listing's is of a hand run. Judge a step's
   deadline and the suite's watchdog, and change one, against the lines
   of the runner class
   that runs the job: for this lane `kestrike-vm-build` on a push or a
   pull request and `kestrike-ci-heavy` on the schedule and a dispatch,
   as [Runner roles](#runner-roles) lists them.

   The step `campaign-perf` stands behind the census check and the
   suite's peak bound. It runs, for `campaign-perf/bench/Cargo.toml` and
   then for `campaign-perf/bench/check/Cargo.toml`,
   `cargo clippy --locked --manifest-path <manifest> --all-targets -- -D warnings`
   and `cargo test --locked --manifest-path <manifest>`: four commands in
   one shell under the step's one deadline, started as the step `measure`
   starts its two. The two packages are the driver and the check of the
   performance contracts `campaign-perf/` and `campaign-perf/nvme/`. Each is a Cargo workspace of its
   own, so `clippy --workspace` and `test --workspace` build neither. A
   case of the check holds `campaign-perf/bench/workload.json` to the
   sealed `verification/measurement/targets/workload-ebs.json` but for
   five values, so a change to that file's `inputs` fails the step until
   the copy follows. A second case holds
   `campaign-perf/nvme/bench/workload.json` to the sealed
   `verification/measurement/targets/workload-nvme.json` but for three
   values in the same way. A third case holds
   `campaign-perf/nvme/bench/shape.json` to the line that
   `verification/measurement/targets/shape-records.md` states for the
   `nvme` cells. The step's `env` unsets
   `CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG`,
   `CARGO_PROFILE_DEV_CODEGEN_UNITS` and `CARGO_INCREMENTAL`, which the
   lane exports. No case needs that: the check's build refuses an
   environment that sets one of the three, and a case that calls it does
   one of three things. It runs the build in a child with a cleared
   environment, or it takes that refusal, or its call in the test process
   ends ahead of the environment check: at a `target` that is no
   directory, at a turn that another holder keeps, or at a sync that the
   case makes fail. Neither
   package holds a build script or a procedural macro, so the first
   variable changes no unit of theirs. In three runs of the step's text from an
   empty target directory, on an aarch64 host of 32 CPUs (Neoverse V2),
   at two Cargo jobs and four test threads in a cgroup with a four-CPU
   quota, a 16 GiB memory maximum and no swap, the four commands took 22
   seconds each time (22.2 to 22.5); the step's 2 minutes hold five
   times that. The figure is an aarch64 host's, and neither x64 runner
   class of the lane is measured.
   The census tool's check ahead of `clippy` gave the step both minutes,
   so the step adds nothing to the sum of the lane's deadlines. No
   pre-push row starts the four commands. The step is their one automatic
   run, and no runner runs the lane today: run them before pushing a
   change under `campaign-perf/`, to either sealed file, to
   `shape-records.md`, to `merge.rs`, `measure.rs`, `ops.rs`,
   `subcommands.rs`, `start-commit-recipe.md` or the merged samples
   fixture `fixtures/merged.jsonl` of the cell, or to the tools
   `measure-symbols` and `cargo-config`, whose words the cases read.

   The protocol contract case's target directory holds nothing the
   build steps built, so where that directory is empty the `contract`
   step compiles the worker's dependencies, the library and the worker.
   In a hand run on an m8g.4xlarge aarch64 host (Neoverse V2, 16 CPUs),
   from an empty directory at two Cargo
   jobs, the step took 275 seconds, 264 of them its compile, at a peak
   of 5.1 GiB resident in its largest process. Its 10 minutes held
   twice that until 2026-12-26; the record of the steps behind the
   suite, at the end of this item, states the step's run in the lane's
   present frame and its deadline.

   The lab step follows the contract case. Its first two commands, the
   steps `lab-clippy` and `lab-test`, run `clippy --all-targets` and
   `test --bins` for `-p kestrike-aws`, the one package whose
   `src/bin/` holds the owner binary, each with
   `CARGO_ENCODED_RUSTFLAGS` unset, `KESTRIKE_LAB_SETTER=workspace-lane`,
   `RUSTFLAGS` of `--cfg kestrike_lab -D warnings`,
   `CARGO_TERM_COLOR=never`, `CARGO_TERM_PROGRESS_WHEN=never` and
   `CARGO_TARGET_DIR` and
   `CARGO_BUILD_BUILD_DIR` set to a directory of the run's own,
   `target/lab.XXXXXX` of the checkout, so Cargo's intermediate units and
   its build lock stand in the step's directory whatever build directory
   the environment or a configuration file names. On aarch64 the
   flags end with `-C target-feature=+lse`: a set `RUSTFLAGS` replaces
   the flags of `.cargo/config.toml`, and the lab cfg is no exemption
   of the kernel crate's LSE guard. `kestrike_lab` is the build cfg
   under which `HostGate::lab` and `StandbyGate::lab` compile. The
   commands that follow those two, in the step and in the lane case
   behind it, take it from the same flags, and no other command of the
   lane sets it: the tools crate's case
   `the_lab_step_sets_the_lab_cfg_in_three_commands_and_requires_each_lab_case_and_block`
   holds the script to the one setting. No manifest, Cargo
   configuration, workflow, unit file or build script sets it either:
   the kernel crate's `gates_closed_tests` holds the files it reads to
   that. The lane prints one
   line ahead of the step with the marker, those two commands' flags,
   their package
   and their target and build directory, writes their output to
   `lab-clippy.txt` and
   `lab-test.txt` in the evidence, and fails without the passing line
   of each case of `LAB_CASES` in `lab-test.txt`, since a run that
   selects no case exits 0.

   The marker and the lane case. `KESTRIKE_LAB_SETTER` is the marker of
   the kernel crate's lab guard, a `const` item under the cfg in
   `crates/kestrike/src/host/gate.rs`: a build of that crate that
   received the cfg fails there unless its environment names the cfg's
   setter in the variable, and an empty value fails as an unset one
   does. The step is the tree's one setter of the cfg and of the marker,
   and the marker stands in no flags variable, so a command that only
   inherits the step's flags carries none. The step names no instance in
   `KESTRIKE_LAB_INSTANCE`, the variable in which a lab build names the
   host that builds it: its programs open no device on any host, and its
   cases state that they open none. Behind the step's three
   commands the lane case of the guard runs in the step's directory.
   `lab-owner` builds the owner binary under the step's environment, as
   `build --locked -p kestrike-aws --bin kestrike-owner`, through `step`
   under `noclobber` behind a removal of its log's name; that build
   resolves the package without its dev-dependencies, so it compiles the
   kernel library again. The four commands behind it each run as the
   command of the tool `lane-probe`,
   `step <name> deadline 1m bash scripts/tool.sh lane-probe [pair] STATUS PREFIX LINE COMMAND ...`,
   under `noclobber` behind a removal of the log's name. The tool copies
   the command's standard error into the step's log and exits 0 only
   where the command exited with `STATUS` and the first line of its
   standard error that starts with `PREFIX` is `LINE`, whole and by its
   bytes, or, behind the word `pair`, is `LINE` with a pair of digests
   behind it; it reads that line from the command's pipe, and its own
   line stands last in the log of a probe that fails. `lab-line` has
   Cargo start the built binary,
   `run --quiet --locked -p kestrike-aws --bin kestrike-owner` under the
   step's environment with the target runner `env -i nice -n 0`, which
   empties the program's environment, and the lane requires exit status
   2 and the lab line as the first line of its standard error, which
   `lab-line.txt` in the evidence holds: the lane gives the tool the
   word `pair` and the line's words to their end, `patches=`, and the
   tool holds what stands behind them, the two digests of the native
   patch set that the binary states, to the pair's form and to no
   value. Three builds of `-p kestrike-aws` follow, `lab-refused-flags`,
   `lab-refused-encoded` and `lab-refused-empty`: with the marker unset
   and the step's flags in `RUSTFLAGS`, with the marker unset and the
   same flags in `CARGO_ENCODED_RUSTFLAGS`, and with the marker set to
   the empty string. The lane requires of each Cargo's status 101 and
   the build's own error line as the first error it states: a build that
   passes, a failure whose first error is another one and a status 125
   of the deadline tool each fail the step, and a status 124 leaves 124
   in `exit.txt`, as in every stopped step. The binary is built first,
   since a refused build leaves the kernel library to build again. The
   lab step's directory is the run's own: the lane makes it under the
   checkout's `target` and removes it at its end, so no lane of another
   checkout builds a binary there or holds its build lock. A lane that
   is killed with no handler run leaves its directory under `target`,
   which a clean of the checkout takes.

   The step's limits. Under the cfg clippy lints the targets of that
   one package and the library of each workspace crate it depends on,
   the kernel crate's among them, so a lab item of the kernel crate's
   library is held by the compiler's warnings, which the flags deny,
   and by clippy; the kernel crate's test targets stand outside the
   build, and no lint reads them under the cfg.
   Those two commands run no doctest, and the step's third command,
   `lab-doc`, selects none of the `compile_fail` doctests that name a
   lab constructor: they pass only where the cfg is unset, and the default
   build's doctest run holds them. The lab cases are unit tests of the
   binary's own target, because a lab build of the package compiles
   the kernel crate without its test build. The workspace receipt
   binds `lab-test.txt` and no other file of the step. Credit
   refuses a completed workspace receipt that binds no digest for
   it, as `unbound-input`, and reads the bound bytes against
   `LAB_CASES` of the lane script: one line `test <case> ... ok` for
   each listed case and no other line of a case, in any outcome. A
   case's line that is absent, that stands twice or that states
   another outcome, a line of a case the list lacks, a script that
   declares no `LAB_CASES` and a list that names a case twice are
   each a `missing-result`. Behind `lab-refused-empty`, the last
   probe of the lane case behind the step and the last of the lane's
   lab commands, the lane appends one line to `lab-test.txt`,
   `lab commands ended: every command returned 0`. Each lab command
   fails the lane where it returns another status, so the line
   stands only where each of them returned 0, and the lane writes it
   through no link at the log's name. Credit requires the line once
   and as the log's last, behind the cases' lines: a log that lacks
   it, that holds it twice, that holds a line of its opening which
   says another thing or that holds a line behind it is a
   `missing-result` in a sentence of its own. A lane that was lost
   among its lab commands therefore leaves no log that credits,
   though the test command prints each passing line ahead of its
   return. A start that completed its cleanup unlinked an earlier
   run's `lab-test.txt`, among the records the lane clears there, so
   a lane that such a start opened and that was cut ahead of the lab
   step leaves none to bind. The unlink stands behind the lane's
   guard on the evidence directory, and a start that the guard
   refuses keeps every earlier record.
   A credited receipt therefore binds a log that holds the one passing line
   of each listed lab case and, as its last line, the lane's word that
   each lab command returned 0; a log of another run of the same
   revision that holds the same lines passes this rule, since a
   digest dates no bytes. The outputs of the step's other commands and
   of the lane case behind it stay outside the receipt, which binds
   nothing of the lab commands but this log with its last line. No
   obligation record cites a lab case, and the receipt credits a
   record by the names of the suite's run alone, which hold no case
   behind the lab cfg: a record that comes to cite one finds no
   outcome of it there. An artifact in the step's target directory is a lab
   build: it stays on the host that built it, and no release command
   reads that directory. The figures of the lab step below and those
   of `fmt`, `check` and `tool` are an aarch64 host's, and neither x64
   runner class of the lane is measured. The `took` lines of the first
   `workspace` job on each class are the figures these deadlines are
   judged by: a step whose run there stands under the multiple its
   deadline is stated to hold is rebalanced inside the lane's 435
   minutes of deadlines.

   <!-- figures: tool-time -->
   The steps behind the suite have a record of one run of the lane. On
   2026-12-31, on an aarch64 host of 32 CPUs, at two Cargo jobs and
   under no quota, with the install under a prefix of its own,
   `contract` took 470 s, `lab-clippy` 32 s, `lab-test` 151 s,
   `lab-doc` 121 s and `lab-owner` 121 s. The run was on `main`'s commit
   `256ac8b238`, `contract` behind the suite and from an empty directory
   of the contract case, and the lab step from an empty directory of its
   own. The start of the owner binary took under 1 s and each of the
   three refused builds 20 s at most. `lab-doc` names the kernel crate's
   package, so Cargo compiles that crate's development dependencies and
   the kernel library again ahead of the cases, and `lab-owner` compiles
   the kernel library once more. So each of the five steps grows with
   that library: five days earlier the same steps took 369 s, 27 s,
   95 s, 89 s and 72 s. `contract` has 15 minutes, `lab-test` 5 and
   `lab-doc` 4, each the least whole minute that holds 1.8 times the
   step's run. `lab-owner` has 5 minutes, the least whole minute that
   holds twice its build. `lab-clippy` keeps its minute, which holds 1.87
   times its run, `measure` keeps its 2 minutes, and each of the four
   steps behind `lab-owner` keeps its minute. Until that day `contract`
   had 12 minutes and `lab-test`, `lab-doc` and `lab-owner` 3 each, and
   on a second host of that kind the lane ended red at the 3 minutes of
   `lab-test`, with `contract` at 648 s and `lab-clippy` at 45 s. Two
   cases of `crates/kestrike-tools/tests/rust_lane_text.rs` read the
   sentence of the five figures, the one such sentence of this guide:
   `the_deadlines_of_the_contract_case_and_of_the_lab_step_s_first_three_commands_hold_from_1_8_to_3_times_their_recorded_runs`
   holds the deadlines of `contract`, `lab-clippy`, `lab-test` and
   `lab-doc` to the figures, and
   `the_suite_s_watchdog_holds_the_multiple_it_reaches_and_the_owner_binary_s_lab_build_two_to_three_times_their_recorded_runs`
   that of `lab-owner`.

4. Three shallow qualified lanes: `campaigns` and `search` after the
   workspace, reusing its target directory where the same checkout still
   stands on the registration, and
   `fuzz-smoke` after preflight.

Receipt self-tests run at most 8 cases at once, capped by the CPUs in the
runner's affinity mask. A CPU-time quota leaves that mask and the count as
they are; `--workers` lowers the count. Each case may start child processes.
A failed worker or interrupted pool fails the check. Hardware
harness tests stay serial because their cancellation scenarios create
independent process sessions. Pull requests and pushes run the hardware
harness's mappings, host-fact, readiness, and stop-proof smoke checks; the
full fault matrix runs on schedule and manual events and on changes to its
scripts, inputs, or workflow. An unavailable or uncertain change comparison
selects the full suite.

### Test wraps

Read this before you wrap or unwrap the declaration of a test module.
`test_module! { mod x_tests; }` under its `cfg` hands the declaration to the
`unit_test!` in scope at the call, by the macro of `crates/kestrike/src/mod.rs`.
A plain declaration stays lawful. Wrap one only where all of this holds:

- `net_unit`, `failover_unit` or `storage_unit` keeps the module's tests, and
  the call stands below the `unit_test!` of its own file where that file
  defines one.
- The module compiles under `cfg(test)` alone, and no target that drops it
  uses an item of it or of a module below it, a method it adds to a type
  among them.
- Neither it nor a module below it defines a `unit_test!`, imports one or names
  a root macro, which each name that ends in `_unit_test` counts for. A module
  that a `#[path]` mounts there a second time counts too.
- The declaration has no doc comment and one attribute, `#[cfg(test)]` or
  `#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]`, which
  the call keeps. One without an attribute, in a test-only file, gains
  `#[cfg(test)]` on its call.
- No list of `frozen_paths`, in the `project.yaml` of `chaos/`,
  `verification/invariants/`, `verification/checkpoint-recovery/` and
  `verification/recovery-and-handoff/`, covers the declaring file or a file at
  or below the module.
- No JSON record under `scripts/`, `verification/` or `chaos/` holds, as a whole
  string, the path by which the test listings name the module or a module or
  test below it. Neither check below judges this; search as with
  `git grep -E '"(kestrike::)?storage::x_tests(::|")' -- scripts verification chaos`.
- Its file stands outside `net/world_tests/`, and the declaring file is none
  of `host/gate.rs`, `failover/reconcile.rs` and `failover/assignment.rs`,
  where the closed-gates rule refuses the call.
- Until the other work open there has landed, the declaring file stands outside
  `bind/supervise/`, `failover/rollout_tests/`, each `hardware_tests/` and
  `net/takeover_history_tests/fleet.rs` with `fleet/`.

A call holds the visibility and the one `mod` item on one line, as above. No
formatter reads the tokens between its braces: `weaken-orderings check` stops
at every other layout, and `select-tests check` takes none for a declaration.
Both read the macro's one definition and take no call by its name, so run both
before you push a change of a wrap or of the definition. Neither lets the crate
load a source that is no `.rs` file below its `src`, by a `#[path]`, an
`include!` or a link: a second definition could stand there unread. Both refuse
every other macro whose tokens hold a `mod`, in its definition or in a call.
`select-tests check` reads a `mod` at a file's top level, in an inline module
and in such a call, and refuses each other one, in a function's body or a block as
well, a use of the name `test_module` for anything else, a `#[path]` that leads
into `failover`, `host`, `net`, `storage` or a tree of `cell_unit` from outside
that tree or into `src` itself, and a root macro in another
form than the three that the crate's roots hold. It also holds the `unit_test!` of
`crates/kestrike/src/mod.rs`: the file has one, which passes every token to
`library_unit_test!`, ahead of each module and call of the file, and no root names
`unit_test`. In `src` itself, declare a
module by its name or put its file into a directory. Take a wrap out where the
compiler or a reader refuses the module, and in the change by which a record
comes to hold such a path.

### The litmus sets of the rc11 lane

`bash scripts/rust-lane.sh rc11` runs two declared sets of litmus tests under
the pinned herd7 and judges each with `bash scripts/tool.sh judge-rc11`. The
lane fails where either judgment refuses. It judges the set `rc11` last, so
that set's `report.json` and `receipt.json`, which the lane's summary and
`bash scripts/tool.sh verify-receipts credit` read, stand only once the
judgment of every other set has passed.

| Set | Declaration and litmus files | Model | Evidence |
| --- | --- | --- | --- |
| `rc11`, which the judge takes with no `--set` | `verification/rc11/expected.json`, `verification/rc11/litmus/` | `rc11.cat`, C tests | the lane's evidence directory |
| `aarch64`, which the judge takes as `--set aarch64` | `verification/aarch64/expected.json`, `verification/aarch64/litmus/` | `aarch64.cat`, AArch64 tests | `aarch64/` below the lane's evidence directory |

Each declaration names its own herd7 version, model, options and the digest of
each file of the model's closure in herd7's library, and the judge holds its
set's run to them. One judge serves both sets with one set of rules: the
declared options are `-model`, the declared model, `-speedcheck` and `false`,
so herd7 runs the model whose closure the declaration pins; the declared
closure holds a SHA-256 digest under that model's name, under `stdlib.cat`
and under each other name; the
recorded identity equals the declaration, each recorded command is the
identified herd7 with exactly the declared options on the set's committed
litmus file, each test has one completed result with the declared header,
condition and outcome over one final state at least, and over two for
`Sometimes`, which herd7 prints where one final state satisfies the condition
and another fails it, and the base and variant rules of
`crates/kestrike-tools/src/rc11/relation.rs` hold. The condition line of each
litmus file is its test's declared condition, in the words herd7 prints for
it, with white space set aside; another line is a relation defect. A base is
declared `Never`,
each of its fences is dropped alone by a variant, and one variant at least is
`Sometimes`. A fence is an `atomic_thread_fence` statement in a C test and a
`DMB` instruction in an AArch64 test.

The identity step takes the closure as the model, `stdlib.cat` and each file
that an `include "NAME"` at a line's start of one of them names. A closure
file that holds the word `include` in another place ends the step with exit 2
and one line that names the file and the word's line.

To add a set:

1. Add its declaration and its litmus files as
   `verification/<name>/expected.json` and `verification/<name>/litmus/`. The
   lane reads the litmus files at that path by the set's name.
2. Add its row to `SETS` and its name to `SET_NAMES` of
   `crates/kestrike-tools/src/rc11/mod.rs`, and its name to the two `--set`
   lists in the help of `crates/kestrike-tools/src/rc11/command.rs` and to
   the usage that `TOOL_USAGE` of
   `crates/kestrike-tools/src/rc11/replay_tests.rs` expects. A set in a litmus
   language other than C and AArch64 also needs its `Form` with that form's
   syntax rules in `crates/kestrike-tools/src/rc11/reader.rs`.
3. Add its name to `RC11_SETS` of `scripts/rust-lane.sh` behind the first
   name. The first set's evidence is the lane's evidence directory, and each
   later set's is the directory of its name below it. The lane judges the
   first set last. A case of
   `crates/kestrike-tools/tests/rc11_declaration/mod.rs` holds the script's
   list equal to `SETS` and each row's paths to the set's name; add the name
   to that case's list and the outcomes of the set's tests to a case of that
   file.
4. Add its model to `herd_library` and its row to the set rows of
   `crates/kestrike-tools/tests/rust_lane_checkers/rc11.rs`.
5. Add its row to the table above, and state below what a pass of the set
   shows and leaves out.

The lane unlinks its own `exit.txt` with its judged records ahead of its stop
handler, and with them the evidence's own `summary.md` where
`GITHUB_STEP_SUMMARY` is unset or holds that path as the lane spells it. The
lane owns that
summary: a refusal unlinks the name and writes its red line into a new file,
and writes no line where that unlink fails. A set's evidence directory that
is a symbolic link ends the lane behind that unlink, ahead of the stop
handler and of every run, with exit 2 and one line on standard error that
names the set and the path; the lane unlinks no name behind the link.
Ahead of each set's runs the lane unlinks that set's `herd-*`
records, its `exit.txt`, the identity step's log and a link at its graph
directory, and ahead of each test's run that test's graph file, so a
record of an earlier run, a link or a FIFO left at one of those names is gone
before the lane opens the name. A set's evidence directory that the lane
cannot list, and an unlink of a set's records or of the link at its graph
directory that fails, each end the lane ahead of that set's runs, with one
sentence in `failure.txt`. A name made while the run goes is opened as
it stands.

Each judgment writes `report.json` and `receipt.json` into its set's evidence
directory, and the receipt of the set `aarch64` names the set in `module`.
`bash scripts/tool.sh verify-receipts credit` and `aggregate` read the receipt
of the set `rc11` alone, and no obligation record cites a test of the set
`aarch64`. The lane's step summary lists the tests of the set `rc11`; a
refusal of the set `aarch64` stands in the summary as the lane's red line
with the judge's reason.

A pass of the set `rc11` is finite C11/RC11 litmus evidence for the
inventoried encodings only; the Rust translation, the compiler and the
hardware obligations stay separate.

The set `aarch64` states the memory-order argument for one update of the
clock daemon's segment against one attempt of the segment reader: a writer
that stores the odd generation with release, runs a full barrier (`DMB ISH`),
stores the body and stores the even generation with release, and a reader
that loads the header, the body and the header again with a load barrier
(`DMB ISHLD`) between each two. The tests take that writer as given: they
read no executable, and which writer the reader trusts is the reader's own
rule, `Host::writer_stores_ordered` of
`crates/kestrike/src/storage/portable/segment_v2.rs`. A pass shows that
herd7's `aarch64.cat` forbids, for those instruction sequences with one
update and with two, a reader that reads one even generation twice around a
body that is not that generation's own, and that each of five controls
reaches that outcome with one update: the writer without its fence, the
reader without its opening load barrier, the reader without its closing one,
a plain store of the even generation, and a load barrier in the fence's
place. A sixth control reaches it with two updates, with a load barrier in
the place of the second update's fence, so the condition of the test with two
updates has its witness.

A pass of the set `aarch64` leaves out:

- whether the clock daemon's executable and the reader's machine code hold
  the modeled instruction sequences;
- how the kernel's copy inside a positioned read loads the bytes, and a move
  of the reader to another processor between two reads. The module
  documentation of `crates/kestrike/src/storage/portable/segment_v2.rs`
  states the reader's premises on both;
- the wrap of the 16-bit generation, a restart of the daemon, and freshness;
- the body's size. The tests with one update hold it as two words, which the
  model lets a reader see in either order, and the tests with two updates as
  one word;
- the model itself and the processor's conformance to it. herd7 flags each
  run of the set `Assuming-common-inner-shareable-domain`: the model takes
  the writer and the reader to share one inner shareable domain, and the
  judge reads no `Flag` line.

The slowest tests of the set `aarch64` are the two with two updates,
`K6-clock-writer-fenced-two-updates` and its control
`K7-clock-second-update-load-fence`. On
an aarch64 host (Neoverse V2, 32 CPUs) the first ran 3.07, 3.09 and 3.08
seconds and the second 3.09, 3.09 and 3.10 seconds of
wall time in three runs under herd7 7.58, of the lane's limit of 1 minute a
test, and each other test of the set under 1 second. Both hold the body as
one
word: with two words the first ran 27.70, 27.72 and 27.74 seconds there, close to
half the limit. Where a test of the set `aarch64` meets the limit, the lane
records exit 124 for the test,
the judge reads the run as incomplete and exits 3, and the lane fails ahead
of the judgment of the set `rc11` with
`the aarch64 judgment refused: <test> was interrupted (exit 124)` in
`failure.txt` and in its summary; `aarch64/report.json` holds the verdict
`incomplete` and `aarch64/receipt.json` the completion `timeout`, the
lane's `exit.txt` and `aarch64/exit.txt` hold 3, and the set `rc11` has no
report and no receipt. The judge names its first
refusal alone; a later test that met the limit holds 124 in its
`herd-<test>.exit` record. That is a run to repeat on a
faster host or with a longer limit, and no finding against the tests. No x64
runner of the lane is measured.

### The short landing gate

The full gate decides every landing until the build lead records the
switch in the shared queue. Use the full gate for any doubt about the
files, the profile or a worker. Keep the review, scan, hold, source push
and publication rules for both gates.

[Publishing first](#publishing-first) is the wider form: a ten-minute
check before publication, the full gate behind it, and a revert on a
failure. It replaces the short gate for each class that the build lead
enables there.

#### Choosing the gate

A short batch has one to eight clean two-parent merges. Check each merge
against its first parent and each head against its one merge base with
that parent. Check the combined change too. Require the reserved tree
and ordered heads. A hold stops publication on either path.

Always take the full gate for a change under `crates/kestrike/src/storage/`
or `crates/kestrike/src/failover/`, a frozen path, or a rule or program
that controls either gate, the push lock, the publisher's choice of
branch or the advance of `verified`. Take it for a manual resolution,
deletion, rename, binary, change of mode or unknown path too. Check
both sides of each change. Only regular UTF-8 text files of mode
`100644` can qualify. Require the reviewer to confirm the scope.

The build lead keeps one table of classes in the shared queue.
Before listing a path, check which deferred tests read or include
the file, compile it or link the code it supplies. Check directory
walks and follow Cargo dependencies, including build and test
dependencies. Check again at the reserved tree. Name the dependent
tests in the table. Use the full gate first if any deferred test reads
or includes the changed file, directly or through a helper. Check
directory scans, file digests and paths assembled at run time too.
Tests that only compile or link the changed code can run after
publication.

A Rust file under `crates/*/src/` has one rule of its own. The short
gate runs each known case that reads such a file from outside the file's
own top directory: the [whole-tree scans](#whole-tree-scans) and the
readers beside them. A reader in the file's own top directory may wait
for the full gate, since the author runs that directory's tests on the
reviewed head. Check that result as for any change. Check the class's
readers at the reserved tree as above. Where a reader is missing,
add it to the table. Until then, use the full gate first for files it reads.

Always use the full gate first for
[a file that another crate reads or includes by path](#sources-read-from-another-crate)
outside the short gate.
The files that always take the full gate, listed first above, keep it.

For each class record its exact paths, both profile digests,
the comparison interval, full results,
missed failures, supporting records and **live since** in UTC. Leave
that last field empty until the class qualifies and the build lead
enables it. Check the current table again under the push lock. Every
path in every merge must match a live class. Conflicting entries,
missing evidence or a different profile require the full gate.

#### Running the checks

Keep [the per-merge checks](#a-landing-gate-outside-the-workflow),
the batch check for Python, the full policy and lint groups, and all
tests of `kestrike-tools`, including the atomic census cases and doc
tests. Use separate target directories for lint, policy, library tests
and the other tools tests. Workspace Clippy must cover all targets.
When splitting a test target, run a filter and its complement. Check
the combined list of case names and counts against the whole target.
Count ignored cases separately and run doc tests once.

Run the following targets of `kestrike` in a separate build
directory. Pass all filters for a target in one invocation, with four
test threads. Require a pass for every filter and the full gate's
memory checks. A filter can match several cases.

| Cargo target | Filter | What it checks |
| --- | --- | --- |
| `--lib` | `bind::binder_tests::` | Bind and client guides |
| `--lib` | `bind::reading_label_tests::` | Bind runbook |
| `--lib` | `gates_closed_tests::` | Gate sources and tools tests |
| `--lib` | `sequences_closed_tests::` | Sequence sources and tools tests |
| `--lib` | `bind::lock_file_tests::` | Held lock |
| `--lib` | `bind::route_step_lock_tests::` | Route lock |
| `--lib` | `clients_closed_tests::` | Crate manifests and binary sources |
| `--lib` | `native::hosted_tests::a_client_unit_s_size_words_back_the_arena_with_ten_pages_of_two_mebibytes` | Client unit |
| `--lib` | `bind::attachment_change_tests::the_boot_s_run_binds_the_owner_who_stays_behind_a_reboot_at_each_act_of_a_planned_leaving` | Retirement runbook |
| `--lib` | `oracle::reach_guard_tests::the_guard_prints_the_sync_command_the_guide_gives` | Simulation guide |
| `--test failover_unit` | `host::plan::sizing::tests::` | Sizing, client and activation guides |
| `--test failover_unit` | `failover::rollout::tests::rule_rows::` | Activation rules |
| `--test failover_unit` | `host::exit_tests::` | All failover runbooks |
| `--test failover_unit` | `failover::report::alarm_tests::status_rows::` | Alarm index and reconciler guide |
| `--test failover_unit` | `failover::rollout::tests::landed::the_mappings_break_s_road_names_the_wave_runbook_s_step_on_a_host_s_crossing` | Wave runbook |
| `--test failover_unit` | `host::time_namespace::tests::the_assumptions_record_names_the_check_by_two_of_its_lines` | Storage assumptions |
| `--test storage_unit` | `storage::device::spdk::rollback_tests::` | Controller rollback in the bind runbook |
| `--bin kestrike-bind` | `tests::` | Bind command and runbook |
| `--test cell_unit` | `storage::device::spdk::hardware_tests::cell::peer_tests::` | Cell peer protocol |

These examples need the full gate first. Their other readers fall
outside the filters above. Check the reserved tree even for a path
absent from this table. A scan of literal names misses directory
walks. Check the callers of helpers that walk the tree.

| Input | Other readers |
| --- | --- |
| `docs/agents/reconciler.md` | `kestrike-reconciler` service tests |
| `docs/agents/tools.md`, `docs/agents/sim-hosts.md` | `spdk-sys` selection tests |
| `README.md` and `RB-unknown-write.md` under `docs/runbooks/failover/` | `kestrike` test target `record_cli` |
| `crates/kestrike-tools/tests/measure/` | Cell, io2 and io2 ceiling tests |
| `crates/kestrike-tools/tests/measure_compare/` | Network host pair tests |
| `crates/campaign-supervisor/README.md` | Hardware usage tests |
| `crates/kestrike/clock-daemon/README.md` | Clock writer tests |

##### Whole-tree scans

These cases of `kestrike` scan the workspace or crate, or read files
of other modules or crates. Run them with the filters above, in the same
invocation for each target. `net_unit` is one more build in that
directory. `clients_closed_tests::`,
`gates_closed_tests::` and `sequences_closed_tests::` scan the workspace
too and stand in the first table.

| Cargo target | Filter |
| --- | --- |
| `--lib` | `bind::authority_tests::an_attach_authority_is_built_by_the_preparation_and_the_restart_alone` |
| `--lib` | `bind::kind_guard_tests::` |
| `--lib` | `bind::listing_tests::the_help_and_the_tool_s_explanation_state_the_floor_s_numbers` |
| `--lib` | `bind::supervise::tests::a_planned_rerun_is_written_behind_a_serving_tenure_s_planned_withdrawal_alone` |
| `--lib` | `bind::supervise::tests::the_gate_of_the_supervisor_s_agent_is_made_once_in_the_function_that_calls_the_agent_s_constructor` |
| `--lib` | `bind::tool_tests::the_crate_sources_outside_test_modules_name_the_syscall_wrapper_in_raw_and_the_installer_alone` |
| `--lib` | `native::dma::tests::one_place_registers_memory_with_the_native_libraries_and_none_sends_a_raw_command` |
| `--lib` | `oracle::guard_tests::` |
| `--lib` | `oracle::reach_guard_tests::` |
| `--lib` | `sim::chaos_guard_tests::` |
| `--lib` | `sim::choice_tests::choices_read_no_environment_clock_or_hash_order` |
| `--lib` | `sim::chaos::tests::the_test_executable_links_the_mark` |
| `--lib` | `soak::inputs::tests::the_help_text_names_the_inputs_of_the_list_alone_and_the_binary_s_source_the_build_s_variable_beside_them` |
| `--lib` | `soak::release_tests::the_unregister_word_stands_in_one_driver_method_whose_token_the_soak_s_release_alone_makes` |
| `--lib` | `storage::device::spdk::hardware_tests::io2::characterize_tests::the_block_of_the_conversion_is_the_block_the_tools_round_a_class_up_to` |
| `--lib` | `storage::device::spdk::hardware_tests::io2::characterize_tests::the_flags_the_receipt_s_members_and_the_refused_names_are_the_tools_own` |
| `--lib` | `storage::device::spdk::hardware_tests::io2_journal::sealed_tests::each_input_the_io2_workload_s_seal_pins_holds_its_pinned_digest` |
| `--lib` | `storage::device::spdk::hardware_tests::warm_cycle::bootstrap_deadline::tests::` |
| `--test cell_unit` | `storage::device::spdk::hardware_tests::cell::binding_tests::each_block_of_the_recipe_lists_its_release_executable_and_its_measure_copy_for_the_cases_that_arm_the_refusal` |
| `--test cell_unit` | `storage::device::spdk::hardware_tests::cell::shipped_tests::no_file_of_a_counted_run_takes_a_step_of_the_product_s_turn` |
| `--test cell_unit` | `storage::device::spdk::hardware_tests::gated::clock_tests::the_shipped_provider_s_arguments_and_contract_are_the_soak_s` |
| `--test cell_unit` | `storage::device::spdk::hardware_tests::gated::owner_tests::the_gated_connect_starts_the_device_rig_s_driver_under_the_medium_gate_ahead_of_the_canary_read` |
| `--test failover_unit` | `failover::reach_readers_tests::` |
| `--test failover_unit` | `failover::report::tests::no_production_source_outside_the_status_module_reads_a_status` |
| `--test failover_unit` | `failover::report::tests::report_types_appear_only_in_the_allowed_readers` |
| `--test failover_unit` | `failover::report::tests::the_count_of_frames_of_another_version_is_a_ticket_s_and_no_other_source_names_it` |
| `--test failover_unit` | `failover::zone_loop::tests::detach_guard::` |
| `--test failover_unit` | `host::fallback::tests::the_owners_read_is_private_to_serve_and_only_start_up_fills_it` |
| `--test failover_unit` | `host::incarnation::tests::refused_starts::` |
| `--test failover_unit` | `host::serve::record_tests::label_tests::only_an_acknowledged_write_mints_the_witness_and_an_enrollment_is_made_from_a_witness_alone` |
| `--test net_unit` | `net::world_tests::bundle::tests::the_test_executable_links_the_control_mark` |
| `--test net_unit` | `net::world_tests::narrate::rules::tests::` |
| `--test storage_unit` | `storage::device::acceptance_tests::only_the_acceptance_mode_s_inspection_forms_an_open_report` |
| `--test storage_unit` | `storage::device::acceptance_tests::the_reach_register_lists_judged_as_the_one_site_that_constructs_no_mechanism` |
| `--test storage_unit` | `storage::device::loss_pairing::every_implementor_of_disk_holds_a_row_with_its_case` |
| `--test storage_unit` | `storage::device::spdk::withheld_tests::the_owner_opens_its_client_ahead_of_its_bring_up_and_composes_a_single_reach_device_by_the_mechanism` |
| `--test storage_unit` | `storage::device::spdk::withheld_tests::the_owner_s_stage_refuses_no_short_grant_of_queue_pairs_and_its_connect_says_the_grant_once` |
| `--test storage_unit` | `storage::readiness_tests::every_production_readiness_word_writer_is_named` |
| `--test storage_unit` | `storage::volume::open::tests::every_code_has_a_row_and_every_row_names_a_test_that_exists` |
| `--test storage_unit` | `storage::volume::warm::sim_tests::the_guard_of_an_unmaintained_owner_has_its_eighteen_holders_and_no_other` |

Add a case here when it starts to read sources outside its own top
directory, or to call `oracle::guard_tests::workspace`. Follow each
helper to all the cases that call it.

Run these scans of two small crates as well, in a build directory of
their own. Check that each named filter selected its cases and that they
passed.

```sh
cargo test --locked -p campaign-supervisor --lib -- choke_point_tests::
cargo test --locked -p kestrike-reconciler --lib -- status::tests::the_service_opens_no_deploy_phase_and_calls_no_actuation state::tests::the_library_s_test_sources_start_a_child_at_the_guard_s_spawn_alone
```

Run every group beside the tools library's tests, which set the length
of the short gate.

Neither gate runs the workspace lane's lab step. A case that only that
step builds, such as the clock scan of `kestrike-owner`, keeps its cover
of today: the lane's run on the tip of `main` every two hours.

The separate `owner_service` test of `kestrike-aws` reads
`run/tenure.rs`, `run/stage.rs`, `run/lines.rs` and `supervise.rs`
under `crates/kestrike-aws/src/bin/kestrike-owner/`. Use the full gate
first for those four files.

##### Sources read from another crate

Another crate reads or includes each file below by path. Use the full
gate first for a change to one. Where such a test is in a
program that the short gate builds, add it to the scans instead. Search
the tests of the other crates again before listing a class, for
`include_str!` and for paths that lead out of their crate. Follow the
input lists in data files too.

| Files | Reader |
| --- | --- |
| `crates/kestrike/src/bind/local_fs.rs` | `kestrike-c`, `kestrike-reconciler` and the owner command tests of `kestrike-aws` |
| `host/config.rs`, `host/keys.rs`, `native/containment.rs`, `native/hosted.rs`, `native/hosted/words.rs`, `net/driver/mod.rs`, `net/geometry.rs`, `net/session.rs` and `soak/mod.rs` under `crates/kestrike/src/` | `kestrike-c`: values that the C programs state again |
| `net/observe.rs`, `net/world_tests.rs`, `oracle/obligation.rs`, `sim/trace.rs`, and `bundle.rs`, `catalog.rs`, `cluster.rs`, `fleet.rs` and `narrate/rules.rs` under `net/world_tests/`, all under `crates/kestrike/src/` | `campaign-supervisor`: calibration controls |
| `crates/kestrike/src/host/plan.rs` | `kestrike-aws`: the owner's service |
| `crates/kestrike/src/scratch.rs` | `kestrike-reconciler` and the owner command tests of `kestrike-aws` |
| `version.rs`, `format_set_word.rs` and `format_set_refusal.rs` under `crates/kestrike/tests/support/` | The service tests of `kestrike-reconciler` |
| `crates/kestrike/tests/support/file_size_limit.rs` | The service tests of `kestrike-reconciler` and the owner command tests of `kestrike-aws` |
| `crates/kestrike/tests/support/store_check.rs` | The store record tests of `kestrike-aws` |
| `index/sequence.rs`, `storage/credit.rs`, `storage/credit_steps.rs`, `storage/grace.rs`, `storage/word.rs`, `storage/fill.rs` and `storage/row.rs` under `crates/kestrike/src/` | The GenMC kernels in `verification/genmc/packages/kernels/src/` |
| `client.rs`, `closed.rs`, `content.rs`, `driver.rs`, `plan.rs`, `samples.rs`, `steady.rs` and `tape.rs` under `crates/kestrike-tools/src/tools/measure_drive/` | The cases of `kestrike-end-to-end` |
| `crates/kept-threads/Cargo.toml` | The exact child tests of `kestrike` |
| `crates/spdk-sys/native/cpu.c` | The command line tests of `kestrike-reconciler` |
| `crates/spdk-sys/src/cpu_tests/hwcap.c` | The AArch64 load tests of `kestrike-c` |
| `crates/campaign-supervisor/testdata/retire-dispose.args` | The retirement tests of `sim-host` |
| The storage and failover files that `verification/verus/src/lib.rs` includes by path | The Verus package outside the workspace |
| `tools/hardware_lane.rs` under `crates/kestrike-tools/src/` | `campaign-supervisor`: hardware usage |
| `tools/native_install/cleared.rs`, `tools/native_install/prefix.rs`, `tools/native_install/reader.rs` and `measure/sha256.rs` under `crates/kestrike-tools/src/` | `spdk-sys` build and selection |

The Verus inputs already take the full gate as storage or failover files.
Require `bash scripts/tool.sh judge-verus reconcile` at landing. It checks
the trust inventory. The proofs stay in the [scheduled and manual tier](#scheduled-and-manual-tier).

The workspace does not build the GenMC package. When a batch changes
any file in the GenMC row, run `bash scripts/rust-lane.sh genmc pr` once
on the reserved commit beside the full gate. Require both passes before
publication. Naming individual cases skips the judge. A successful exit
from such a run does not establish a pass.

Keep the worker's other build settings and thread limits. Defer tests
only under [the selection rules](#choosing-the-gate). Record each
result under its own profile.
A short pass gives no credit toward a full result.

Compare all candidate classes together from the start. Enable each
class separately once it qualifies. For 24 hours compare both verdicts
on the same reservations while the full result decides.
Record both timings and every short pass with
a full failure, including the failing commands. A full record can supply
both verdicts when it covers every short command with the same inputs.
Measure a separate short run for its elapsed time. Keep the first
failure even if a repeat passes. The build lead checks every discrepancy.
A class needs a matching full record of a landing in the comparison or
the preceding history. An unexplained discrepancy keeps it on full.
If a missed failure stands after the permitted repeat, add the suite
that caught it and compare the revised profile for another 24 hours.

Before the switch, land the change that makes the
[simulation publisher](sim-hosts.md#prepare-the-publisher) fetch
`refs/heads/verified`. Confirm that the installed program fetches that
branch and stops on a failed fetch. If the publisher is stopped, keep it
stopped until the operator installs and checks that version. Record each
campaign's tested pin. A change of profile or scope requires a fresh
comparison before the affected batches can use the short gate. The 24
hours of that comparison may lie before the change. A full record of
that time supplies both verdicts when it ran every command of the new
short profile on the same inputs. Check the actual record, including
workspace Clippy on all targets. A scheduled run on another commit
cannot supply a missing command.

#### Publishing and catching up

The driver that pushes reserves its own full worker before a short
landing. Record the worker, batch and both profiles in the shared queue
before the push. Without that reservation run the full gate first.
Reconcile the queue with the first-parent history of `main` before every
[locked push](#publishing-a-batch) and after any restart or lost reply.
On readback of a short landing, start the full gate immediately on the
reserved tip and base, even if a later batch has landed. Count each
batch once from reservation through its full result. A landed batch
awaiting that result still holds one of the six places set by
[Landing](../DECISIONS.md#landing). The limit of three pending results
never adds places.

Stop all ordinary pushes at three landed batches awaiting a full result,
any red full result or an uncertain publication. A lost worker still
counts as pending. Hold publication, record the loss and assign another
worker to the same reservation in the shared queue. Restart the full
gate on the same base, tip, tree, heads, profile and inputs. Accept
only the replacement worker's complete record. A known failure cannot
be treated as a worker loss.

On failure the driver sets a shared hold and tells the build lead.
Keep the first record. Apply [the lane evidence rules](#lane-evidence-and-flaky-tests).

- For a known intermittent test, the record must name the case and
  its open issue from before the run. Check the complete first run of
  the command. The named case must be its only failure. If any other
  case or step failed, or the log is incomplete, keep the hold.
  The driver repeats the failing command at once and asks nobody first.
  Repeat it once, alone on the same commit with the same inputs. Use the
  same worker while it is healthy, since its build is there. Keep both
  results. If it passes, the driver records the case, its issue and both
  logs in the shared queue, and that record clears this failure. Count
  the full gate as passed only when all its other commands pass too. With
  no prior issue or a second failure, keep the hold for a repair and its
  full pass. Assign an owner within an hour of a case's third failure in
  a day.
- For a proven host fault, the build lead and hold owner record the
  cause and the correction. Assign a healthy worker to the original
  reservation and repeat the full gate with the same inputs. Only
  after both owners record the full pass and link it to the failure
  can they clear that hold and count the tip as passed. An unexplained
  failure or a test that passes on a repeat alone gives no such proof.
- For a faulty change, the build lead and hold owner must record the
  failure, the exact repair and its full pass before releasing that
  repair alone through the lock. Keep the faulty tip ineligible for use.

Resume ordinary pushes only with the log reconciled, no unresolved
failures or holds and fewer than three pending. Advance
[the verified branch](#the-verified-branch) in order through full passes.
A repair can cover a failed batch only with that recorded resolution.
A later pass alone cannot clear an earlier failure or a gap.

#### Publishing first

Publish a batch behind the quick check and run the full gate on the
published tip. A batch takes the full gate first when it changes any of
these:

- a frozen path
- a rule or program that controls a gate, the push lock, the publisher's
  choice of branch or the advance of `verified`, and every file under
  `.github/`
- a file in the GenMC row of
  [the table of readers](#sources-read-from-another-crate), whose own run
  neither gate holds
- a file whose check lets it move only forward and so refuses a plain
  revert: [the landed format table](#the-landed-format-table),
  `verification/measurement/revisions.json`, `verification/ledgers.txt`, and
  `contract.json` and `status_contract.json` under
  `crates/kestrike/src/failover/report/`
- a class that the build lead has not enabled

There are two classes: the sources under `crates/kestrike/src/storage/` and
`crates/kestrike/src/failover/`, and every other path. The table of classes
by path, the search for readers, and the limits on deletions, renames and
binaries belong to the short gate and do not apply here. The full gate runs
each deferred reader minutes later, and a failure is reverted.

**The quick check** runs on the exact tip to be published:

- the [checks of each merge](#a-landing-gate-outside-the-workflow) and the
  batch check for Python
- the `comment-policy` script commands, `rustfmt`, the atomic-site census
  and the Verus trust inventory
- Clippy on all targets of the workspace
- the filters under [Running the checks](#running-the-checks) and
  [Whole-tree scans](#whole-tree-scans)
- for a batch that changes `crates/kestrike-tools/`, the tests of the
  changed modules there

The author's own run of the changed modules' tests on the reviewed head
stays required. Hold the quick check to ten minutes from its start to its
result. When the median of the last twenty runs is above that, speed up its
slowest command or move it behind publication. The checks of each merge, the
`comment-policy` commands and Clippy never move. After a move, take both
classes back to the full gate first until the seven-day record below stands
for the smaller check.

**Before the switch,** the build lead records all of these in the shared
queue, for each class on its own:

- Ten quick checks on gate hosts, with a median of ten minutes or less.
- Every full gate failure of the last seven days, as a failure by chance or
  a real one. For each real one, state whether the quick check refuses the
  same tree. Fewer than one batch in fifty had a real failure that the
  quick check passes.
- One rehearsal of the [revert](#reverting-a-failed-batch) on a scratch
  branch, from the failure to the passing quick check.
- Every reader that builds or deploys from this repository takes `verified`
  and not `main`.

Take a class back to the full gate first when more than two of its last
hundred batches were reverted. Keep it there until the cause is repaired.

The reservation of a full worker, the locked push and the limit of three
pending results under
[Publishing and catching up](#publishing-and-catching-up) hold here too.

#### Reverting a failed batch

This replaces the hold for a repair when a batch that was published first
fails its full gate. The driver does it and waits for nobody.

1. Stop ordinary pushes and keep the first record.
2. If the only failure is a known intermittent test, repeat it as
   [above](#publishing-and-catching-up). On a pass, resume pushes and stop
   here. On a second failure, go to step 4.
3. For any other failure, repeat each failed command once, alone. If they
   all pass, open an issue for each failed case that has none and run the
   full gate again on the same tip. The batch counts as pending again and
   pushes resume. A pass of that gate is the recorded resolution of the
   first failure. If it fails on any case, go to step 4.
4. Run the failing command on the base of the batch and on each of its
   merges, side by side on the free hosts. If the base fails through a merge
   that is already being reverted, link that record and open no new hold. If
   it fails for another reason, the batch is not the cause: keep the hold and
   find the cause as [above](#publishing-and-catching-up). Otherwise the
   first merge that fails is the one to revert. If none is named in fifteen
   minutes, revert every merge of the batch.

   One run settles nothing for a case that was known as intermittent or has
   passed once on this tip. Run its command on the base as many times as on
   all the merges together. If the base fails once, the batch is not the
   cause. If no merge is named, revert nothing and start reproduction. Keep
   the hold until a repair of the case has its full pass, which is the
   recorded resolution.
5. On the tip of `main` run `git revert -m 1` on the merge, and on each later
   merge that depends on it, newest first. If a revert conflicts, start again
   from the tip and revert every merge down to the faulty one, newest first.
   That gives back the tree from before it. The driver then lands the good
   merges among them again, by reverting their reverts in the next batch.
   Where any merge to revert changes a frozen path or a file that moves only
   forward, revert nothing. Keep the hold and repair the fault in a reviewed
   change, and leave a frozen path to
   [its own route](../DECISIONS.md#guidance).
   If any proposed revert would remove a stored chaos run or one of its
   receipts, revert nothing. Keep the hold and repair the fault without
   removing the evidence. Reverting a merge does not grant
   [permission to retire a run](chaos.md#when-the-receipts-of-record-are-made-again).
6. Run the quick check and the command that failed on the reverted tip.
   Two of its checks ask for a record of what the revert takes back. Put
   each into the revert's own commit:
   - `verify-receipts admit` refuses an invariant that goes back to its
     earlier text. Add one [intake row](#intake) for each record it names, as
     `contract-change-<record>-back-to-its-earlier-text`, with the
     `property_action` `none` and the failed gate as the reason. Put an
     ordinal behind the name where the register holds it already.
   - The scan for weakened tests names a change that only undoes the
     reverted merge. Add its `Weakens-Test` line to the commit message.

   Also run each check that [Source pushes](#source-pushes) selects for the
   files that the revert changes. Publish the tip ahead of the queue through
   the push lock. It needs no review, since it only takes reviewed changes
   back.

   If a check still refuses the revert, or the failed command fails on the
   reverted tip, publish nothing. Keep the hold and repair the fault in a
   reviewed change. Here and in step 5, the full pass of that repair is the
   recorded resolution for the failed batch and for each tip on top of it
   that failed on the same fault. Where a check refused the revert because a
   file moves only forward, add that file to the list under
   [Publishing first](#publishing-first).
7. Resume ordinary pushes once the revert is on `main`. Stop the full gates
   still running on tips between the faulty merge and the revert, since each
   holds the fault. Run the full gate on the revert's tip. Its pass is the
   recorded resolution for the failed batch and for each tip between the
   faulty merge and the revert, whether its gate failed on that fault or you
   stopped it. `verified` moves to the revert's tip.
8. Tell the author. To land the change again, branch from `main`, revert the
   revert and add the repair in a new pull request. Merging the old branch
   again brings nothing back, since its commits are in the history of `main`.
   That pull request takes the full gate first.

#### The runs behind a failed batch

Each batch is built on the proposed tip of the batch ahead. A failure
ahead spoils the runs behind it only when a change in the failed batch
caused it. When a full gate, a short gate or a quick check fails before
publication, publish nothing from that batch or behind it. Let the runs
behind it go on, and take the step that fits the cause:

- **A known intermittent test** is the only failure. Repeat it as above.
  New batches may start behind it meanwhile. If it passes, publish the
  batches in order as their own gates pass.
- **A proven host fault** caused the failure. Repeat the gate on a healthy
  worker as above. New batches may start behind it meanwhile. After it
  passes, publish the batches in order as their own gates pass.
- **A change in the batch** caused the failure. Stop the runs behind it
  and discard their results. Rebuild those batches without the change and
  its dependents.
- **The cause is not known yet.** Start reproduction under
  [the lane evidence rules](#lane-evidence-and-flaky-tests), keep the
  runs and start no new batch behind them. If a rebuilt batch or the
  reproduction needs a host and none is free, stop the run furthest back.

Use a kept result only when every base, head, merge commit, tree, profile
and required input in the chain is the one reserved for that run. A pass
further back does not clear the failure ahead. The exception for an
[independent batch](#lane-evidence-and-flaky-tests) stays as it is.

### The verified branch

After a batch lands, the build lead's program advances `verified` only
when the worker assigned to the reservation records a pass of the full
[landing gate](#a-landing-gate-outside-the-workflow). Read the worker's
original record in the reserved run's records directory. Match its digest,
tip, tree, base, ordered heads, gate profile and command results against
the reservation and published batch. For a generated merge commit, verify
that the published tree and reservation match the tested ones. Never use
a message reporting a pass as the record.

For a [known intermittent test](#publishing-and-catching-up), a full
pass can include one command that passed only on its isolated repeat.
Require `passed` to be true and `passed_alone_only` to name just that
command. Check both results in the original record. Require the
complete first log of that command to show only the named case failed.
Every other command must have passed on its first run. In the publication log,
link that record to the case, its issue open before the run and the
driver's record of the repeat. Missing evidence or an
unresolved hold keeps `verified` in place.

Advance only by fast-forward to that batch tip on the first-parent history
of `main`. Read back the commit. The build lead keeps the worker, record
path and digest with the commit in the publication log.
Missing or inconsistent evidence leaves the reference in place. Investigate
a failed update without delaying a fully gated landing.

A reader fetches the commit, checks the record named in the log and pins
that commit for the run. The [simulation publisher](sim-hosts.md#prepare-the-publisher)
is the exception to the reader's record check. It relies on the build
lead's check before the branch advances. It reads neither the publication
log nor the worker record. It pins the fetched commit for one pass.
Keep existing pins. The branch can lag `main`.
It reports only the landing gate. Check other required lanes separately.
A later failure still follows [the lane evidence rules](#lane-evidence-and-flaky-tests).

### Publishing a batch

From 03:00 UTC on 31 December 2026, the driver uses the external
`push-free.sh` for the final update of `main`. Pass the repository URL,
reserved base and tested tip, with both commits in full. Keep the
[landing checks](../DECISIONS.md#landing) ahead of that call.
Use the copies of `push-free.sh` and `hold.sh` the build lead supplies.
Check both against the digests the lead gives the driver. If either
is missing or differs, stop and notify the build lead.

For a frozen path the campaign driver still checks the approvals and
merges by hand in a separate batch. The driver runs the same locked
push by hand to publish that merge.

Each campaign records who reviewed each of its heads, the commit they
read and each lane's result. After its checks pass, the campaign sets
`refs/free/<campaign>/<tip>` to the tested tip. Never approve a draft.
The build lead covers independent branches. Include campaigns with an
open head inside another merge. An approval for a lower merge cannot
stand for approval of the batch.

The program reads open pull requests once. Keep their heads, branch
names, draft status and membership fixed through publication. If one
must change, set a hold with `hold.sh` first and check whether the
batch already landed. The push checks the expected base and the
hold record, advances `main` and consumes the approvals atomically.

- On exit 0, read back the branch and record the landing.
- On exit 5, resolve the refusal and check the reservation again.
- On any other result, including exit 6 or a lost reply, stop automatic
  retries. Read the remote first-parent history and the publication log.
  If the tip landed,
  recover its record. Otherwise establish the outcome and recheck the
  base, approvals and holds before another attempt.

### A landing gate outside the workflow

Before landing, follow [Source pushes](#source-pushes) even if the branch
has stayed at its reviewed commit. The current base can require checks
that the gate omits.

The full gate outside this workflow takes its
verdict on a joined tree from `cargo test --workspace --no-fail-fast` and from
the script commands of the `comment-policy` job. The `lane-script`,
`rust-format`, `preflight`, `workspace`, `campaigns`, `search`, `fuzz-smoke`,
`rc11` and `rust-gate` jobs then stand outside that verdict. The table names,
for each judgment those jobs make beyond the suite's pass, the cover it has
today: a command the gate runs at every landing, from the checkout's root with
the workflow's pins in its environment; a whole run of the lane on `main`'s
tip every two hours; or the workflow's own runs alone. An entry the gate does
not run yet is named as one, with the commands it takes.

The table also names each check of [the pre-push hook](#pre-push-checks)
whose command is no `cargo test` of a package of the workspace, since the
suite's pass holds no such check: the Verus reconciliation in its job's row
and the others in the table's last rows, each with the cover it has at a
landing. The case
`each_row_outside_the_suite_stands_in_the_table_of_the_landing_gate` of
`crates/kestrike-tools/src/hook_tests.rs` reads the hook's table and this
one. It fails for each row of the hook whose command no Cover cell holds as
a code span, alone or with options behind it, beside the table's words for
a command the gate runs, `every landing` or `At each landing run`, or for an
entry it does not run yet, `Not run by the gate today` or
`Not run at a landing today`. The case reads this table and not the gate's
own list of commands, which stands outside the tree: a row states what the
gate runs and adds no command to it.

Before the gate starts, the driver assigns a worker and reserves the
batch in the shared queue under [Landing](../DECISIONS.md#landing).
The reservation names the worker, base commit, final tree and gate
profile. In merge order, list each pull request head, its merge commit
and every command required at that commit, including the base each
command uses. The parents of each merge must be the preceding merge
(the reserved base for the first) and the listed head, in that order.

Each worker record names the merge commit it checked, its tree and
the gate profile. Record each command with its exit status and any
base it used. The arguments suffice if they name the commit or use
`HEAD^1` at the recorded merge. For a variable such as `$base`, record
its value. A batch base alone cannot show which base each command used.
Keep a record for each intermediate merge. The worker reports the path
and SHA-256 digest of each completed record with the reservation.

Before updating `main`, the driver reads each original record from the
assigned worker. Check the source, path and digest against the
reservation. Verify each commit's tree and both parents in Git. The
second parents must give the reserved heads in order. For every
required command, check the profile, commit, base and passing exit
against the reservation. Hold the batch on any missing field, mismatch,
omitted check or failed check.

For each merge in the batch, check out that merge and run
`bash scripts/tool.sh verify-receipts admit --base HEAD^1`,
`bash scripts/ci-scan-weakened-tests.sh --base HEAD^1` and
`bash scripts/tool.sh measurement-frame check --base HEAD^1`.
The first parent isolates each pull request and its acknowledgements.
A failure holds the batch. At the last merge run
`bash scripts/tool.sh no-python --commit HEAD --since "$base"` with
`base` set to the reserved batch base. It walks the first-parent chain.
Run the full suite and the remaining commands there once. For a
[short landing](#the-short-landing-gate), record the short checks before
the push and run the full gate on that same tip after publication.

| Job | Judgment | Cover |
| --- | --- | --- |
| `workspace` | the atomic-site census check | At each landing run `bash scripts/tool.sh classify-atomics check`. The suite runs `classify_atomics::` in the `kestrike-tools` library. A split suite must include `cargo test --locked -p kestrike-tools --lib` or shards that together cover that target. Do not repeat the census cases in a second command. |
| `rust-gate` | the Verus trust inventory | every landing: `bash scripts/tool.sh judge-verus reconcile` |
| `rust-format` | the pinned stable rustfmt over every tracked Rust file, the Verus, GenMC and fuzz sources outside the workspace among them | every landing: `rustup run "$STABLE" rustfmt --check` over the files `git ls-files -z '*.rs'` lists |
| `workspace` | format, check and clippy, the peak bound, the protocol contract case, the lints and cases of the performance contracts' two packages, the lab step's lints and lab cases, the lane case of the lab guard, the receipt and its credit | every two hours: `bash scripts/rust-lane.sh workspace`, then the job's credit command |
| `campaigns`, `search` | each row's witness, member and bound lines, the receipt and its credit | every two hours: `bash scripts/rust-lane.sh campaigns` and `bash scripts/rust-lane.sh search`, each followed by its job's credit command |
| `workspace` | the selection judge's listing and execution checks | every two hours, as a step of the workspace lane's run. Not run at a landing today: the gate takes that entry next, with `bash scripts/tool.sh suite-with-selection` as its suite command in place of `cargo test --workspace --no-fail-fast`. The tool builds the suite's test programs in one build step, runs the suite as three streams side by side, takes its two listings and then judges once, in its own process, the selector's `run --cfg ordinary --arch ARCH` over the listings, the streams' output and the suite's status |
| `rc11` | the pinned herd7, each litmus outcome of [the lane's two sets](#the-litmus-sets-of-the-rc11-lane), each set's receipt, and the credit of the RC11 set's receipt | the workflow's own runs alone. Not run by the gate today: it takes this entry next, once its host has run the lane green and red with its herd7, as `bash scripts/rust-lane.sh herdtools`, `bash scripts/rust-lane.sh rc11`, then the job's credit command |
| `preflight` | the native pins, the install's identity and the count of the registry tests listed and passed | the workflow's own runs alone |
| `fuzz-smoke` | the doctests of the crates that hold `compile_fail` blocks under the pinned nightly, the pinned cargo-fuzz, the instrumented build, each target's seeds and timed run, the planted control, the receipt and its credit | the workflow's own runs alone |
| `rust-gate` | the job results and the receipts of one run | the workflow's own runs alone: `gate` and `aggregate` read what only a workflow run holds |
| `comment-policy` | the test selector's check of the inventory, the registry and the obligation catalog, which the pre-push hook runs too | every landing: `bash scripts/tool.sh select-tests check`, one of the job's script commands |
| `comment-policy` | the receipt admission of the obligation catalog, which the pre-push hook runs too | for each merge of a landing, against that merge's first parent: `bash scripts/tool.sh verify-receipts admit --base HEAD^1`, as the paragraph above this table and the decision under [Landing](../DECISIONS.md#landing) ask. Today the gate runs the admission once at every landing, as `bash scripts/tool.sh verify-receipts admit --base` and the commit that `main` held ahead of the push, which for a landing of one pull request is the merge's first parent. Not run by the gate today: the run for each merge of a landing of several pull requests, where a `contract-change` row of one pull request can cover a later pull request's change of the same record's `invariant`. As an entry it takes the first command at each merge of the batch |
| none: the pre-push hook alone | the links registry `verification/models/links.json`: each action of an enrolled model names its code site or a declared abstraction | the hook's run on a pushed tip that changes an input of the check, and a run on the combined tree ahead of a landing where [Source pushes](#source-pushes) asks for one. Not run by the gate today: no job of the workflow holds the command. As an entry it takes `bash scripts/tool.sh model-links check` |
| none: the pre-push hook alone | the chaos contract: the ledger, the project, the receipts and the checked claim | the hook's run on a pushed tip that changes an input of the check, and a run on the combined tree ahead of a landing where [Source pushes](#source-pushes) asks for one. Not run by the gate today: no job of the workflow holds the command. As an entry it takes `bash scripts/tool.sh chaos-validate-contract chaos/ledger.json --root . --project chaos/project.yaml --receipts chaos/receipts --check-claim chaos/READINESS.md` |
| none: the pre-push hook alone | the chaos receipts: each run receipt against the receipt that its judge writes again from the stored evidence | the hook's run, on Linux alone, on a pushed tip that changes the chaos tree, and a run on the combined tree ahead of a landing where [Source pushes](#source-pushes) asks for one. Not run by the gate today: no job of the workflow holds the command. As an entry it takes `bash scripts/tool.sh chaos-receipt-replay` |

The selection entry at a landing reads three files: the suite's judged text
and two listings. The gate takes the entry next,
with `bash scripts/tool.sh suite-with-selection` as its suite command, which
makes the three files itself, so one command holds the suite's output, its
exit status and both listings, and judges them once, as one whole run. Each
listing holds both streams of two `cargo test` calls, one for each selection
of the build step, with `-- --list` and with `-- --list --ignored`; the judged
text holds the streams' output in the table's order as the tool printed it,
and, under the tool's runner word, of what a test program wrote to standard
error only the lines the judge reads as a cancel or timeout marker; under a
caller's runner it holds what that runner hands Cargo. The
tool takes the arguments and the environment its caller gives it and starts a
run in two steps. The build step is `cargo test --no-run` with the caller's
words ahead of `--`, once for `-p kestrike-tools` and once for
`--workspace --exclude kestrike-tools`, one after the other; where it fails,
no stream starts and its status is the suite's. Behind it the suite runs as
three streams side by side in the one target directory, the rows of this
table, each call a `cargo test` with its row's words, `--no-fail-fast` and the
caller's words:

| Stream | Its calls, one after the other |
| --- | --- |
| `tools` | `-p kestrike-tools --test tools` |
| `library` | `-p kestrike-tools --lib`, then `-p kestrike-tools --doc` |
| `others` | `--workspace --exclude kestrike-tools --tests`, then `--workspace --exclude kestrike-tools --exclude no-python --exclude unit-test-attribute --doc` |

A call that runs test programs finds them built by the build step where
Cargo finds each unit of them fresh, which the tool does not check, and then
builds no further test program, but for `no-python`, whose index check Cargo
runs on every build: each call that selects that package runs the check and
builds the package's empty test target again. In a `--doc` call rustdoc
compiles and runs the doc tests. A
call runs whatever the call ahead of it in its row ended with, and a stream
runs to its end whatever another's status. The tool changes no variable, so
`RUST_TEST_THREADS` holds for each test program, and Cargo runs up to three
test programs at once where one command runs one. A package that no row names runs in
the last stream, so a new member needs no row. `cargo test --doc` runs a
library's doc tests whatever its `doctest` field says, so the last stream's
`--doc` call excludes by name each member whose library sets
`doctest = false`. A new member needs no edit of the tool unless its library
sets that field; it then takes one `--exclude` with its name in that call of
the tool's table, the one place of the tool's code that holds those names; the
texts and the cases that state the call's words follow it. Until it stands
there the judge refuses the run for
summaries from unlisted targets, and a case of the tool holds the names to
the members' manifests. A selection builds its dependencies with the
features its own packages enable, so the streams' test programs are built
under two selections where `cargo test --workspace` builds them under one;
the last `--doc` call selects fewer packages and finds the build step's builds
while the members it excludes, taken out together, change no feature and no
other build input of a package it still builds: the two excluded today
hold no dependency, target or feature table, which a case of the tool holds
of each member excluded there.
The suite's status is the first status above 0 among the streams in the
table's order, a stream's being the first above 0 of its calls: Cargo's 101
where a test failed. Each listing is two Cargo calls in the build step's two
selections, joined in one file. Where the build step ended 0, a listing reads
the builds the streams ran and, where Cargo finds them fresh, builds no
further test program, but for
`no-python`'s; where the build step failed, no stream ran, and the listings
run all the same: each listing call has Cargo build what Cargo finds unbuilt
or stale of its selection when that call starts, which the tool does not
check. The first listing's calls find unbuilt what the build step left so;
the second listing's calls build what they still find unbuilt, which is
nothing where Cargo finds the first listing's units fresh. A call whose build
fails again ends above 0 and leaves unbuilt what Cargo had not built by then. rustdoc compiles a
selection's doc tests each
time it lists them. The tool prints the build step's output and then each
stream's output whole in the table's order, the first stream's as it is
written, and runs the judge over the joined listings, the streams' output as
it printed it, in
the table's order, and the suite's status. Where the output of a stream that
is not the last holds a byte and ends at no line feed, the tool writes one
line feed behind it, on standard output and in the judged text alike and
ahead of the stream's standard-error section, so the next stream's first line
starts at a line's start; the joins between the calls of one stream and the
joins inside each listing's file stay as the calls wrote them, so a call's
open last line there stands on one line with the next call's first bytes. A listing holds the targets of
`kestrike-tools` first. Where every stream passes and the judge credits the
run, its report is one command's, and the closing line is where the two
listings' statuses are too. A run that the judge refuses is refused under
either order of its listings. Its report holds the targets that the judge had
reached in the joined order, so it can differ from one command's; and where
the run holds more than one cause of a refusal, the judge can name another of
them first, with that cause's code, than it would for one command.

Each call of a stream that starts test programs through Cargo, which is each
but the two `--doc` calls, carries a Cargo runner word that names the tools
binary and the tool's own first word `--test-program-runner`. Cargo then
starts each test program of the call through that entry of the tool, which
makes a file of the stream the program's standard error, behind a line feed
where the file's last line stands open, and replaces itself
with the program, by `execve` alone and through no shell, with the program's
environment, arguments and working
directory as Cargo gave them; the entry looks at the file's last bytes once,
so a process that an earlier program left running can still write ahead of
the program's first byte. A start of the tool with that first word is
Cargo's start of the entry: it runs no build, no stream and no judge and
prints no closing line, so it is no run of the suite. The entry follows no
link at the file's name or at the name of the file's directory, takes that
directory only as one of its own user that neither its group nor other users
can write, and takes the file only as a regular file of its own
user that has one name. These checks bind a program's standard error to the
stream's file against a link and against another user's entry alone: the
binding holds against no writer of the same user or of root, which can put
another file at that name and can write the streams' files themselves. The
entry takes an owner's id as the kernel reports it in its own user namespace:
an owner that a user namespace or an ID-mapped mount shows as the entry's
user passes as that user, as an owner with no mapping there does where that
user is the kernel's overflow id. The runner word names the tools binary by its path,
so the binary stands there until the last test program of a run has started;
a start that finds none fails, and its call ends above 0. The judged text of
such a call so holds Cargo's lines and the
test programs' standard output, and no line that a test program, or a process
that inherits its standard error, writes to standard error: libtest writes an
outcome's word and its line end in two writes, and such a line between the
two leaves the judge an outcome it cannot read. One kind of such a line still
reaches the judge: a cancel or timeout marker, which with one command stood
in the run's text and made the judge refuse the run. The tool appends each
line of the standard-error sections it printed that the selector's reader of
a run refuses as such a marker to the judged text, behind the streams' texts,
so the judge refuses that run as before and no other status changes. It reads
the sections for this through the selector's own reader of an input, as the
judge reads a run's text: a carriage return ends a line and a control
sequence of the form that reader takes out, the form of Cargo's colors, is
taken out ahead of the parser, so a marker inside a color sequence
is found, and it stands in the judged text as a whole line of its own without
the sequence. Other terminal formatting stays in the line, for the tool and
for the judge alike: it hides a marker that has to start its line or to be
the whole line, as `##[error]`, `Killed` and `Terminated` have to, and a line
that holds `(signal: N, SIGKILL` or `(signal: N, SIGTERM` behind it is still
found, with one exception. A line that the selector's parser reads as Cargo's
`Running` header of a target, once the control sequences are out of it and
the space around it is off, is no marker, whatever signal text its path
holds, and the tool does not carry it: the parser reads a line as a header
ahead of its look for a marker. It reads as that header the word `Running`,
then `unittests` or not, then one word that holds no space, and behind one
space a path in parentheses that ends the line, whose part behind its last
slash holds no parenthesis. A `Running` line of another form, as one whose
source holds a space, is no header to the parser: it is read for a marker as
every other line, and the tool carries it where it holds such a signal text. Ahead of that reader the tool reads each byte sequence of a
standard-error line that is no UTF-8 text as the replacement character, where
the judge refuses a run's text that holds such bytes. No other line of a test program's standard error enters the
judged text. A marker is carried where a line of the standard-error file
matches the marker rule by itself, cut at that file's own line ends: the tool
keeps no order between a test program's writes to its two streams, and that
order can give another verdict than one command's in either direction, a
refusal for a marker that stood glued to standard output's bytes in one
command's text, and a credit where a line end of standard output made the
marker a line of its own there. A line of more bytes than that reader takes of an input is a
fault of the tool, which ends 1; the tool counts a line between two line
breaks that the reader knows, the three of more bytes than one among them,
behind which the runner's entry writes no line feed. The runner is no shell,
because a host's shell hands the program it starts another environment.
rustdoc starts each doc test itself and captures both of its streams, so a
`--doc` call carries no word. The tool prints a stream's standard-error file
behind the stream's output, under one line of its own, once the stream has
ended: what a test program writes to standard error is not printed while it
runs, and a stop or a fault ends the tool with what it had printed, without
the sections and the later streams' text it had not reached. Beside the word, a
runner that the caller's Cargo configuration declares under another `cfg` key
that holds for the target is Cargo's refusal, status 101, at a stream's call,
behind the build step. A runner keyed by
the target triple, or declared under the word's own key in a `--config` word
of the caller's, takes the word's place with no line: the run is then a
judgment of the output and the status that runner hands Cargo, and the tool
checks nothing of it. Where it hands
a test program its two streams on, the judged text then
holds the test programs' standard error too, which can make the judge refuse
a sound run. A process that inherits a test
program's standard output writes into the stream's file, under a caller's
runner as far as that runner hands the stream on, and what the tool copies
of that file, up to the end that its last copy of it found, reaches the
judged text. A
package word of the caller, `-p NAME` or one of Cargo's four other spellings
of it, goes to the calls that hold `--workspace` and to no other; beside
`--exclude` Cargo neither narrows by such a word nor checks it, so the run is
the whole suite whatever package the word names. A `p` behind other short
flags in one word, as in `-vp NAME`, is none of the five: it reaches every
call and ends at Cargo's status or at the judge's. The tool's module
documentation states each of these rules in full.

The tool ends with the suite's exit status where that
is nonzero, else with the status of a listing that failed, else with the
judge's: a suite that passed is red where its build lacks a required test,
ignores a test that has no registry row, or ran with a listed test filtered
out. The judge's report and its line follow the streams' output, but for a
judge that refuses its own words, which writes no report, and the tool
then writes one line that names the four statuses and the status they give,
`exit N`. The tool keeps its files in a
directory it makes under `TMPDIR`, or under `/tmp`, and removes at its end. A
removal that fails ends the tool 1 behind one more line, which names the
directory and the error and stands behind the line of the four statuses: a
run whose statuses are each 0 then ends 1 with `exit 0` in its second to last
line. The tool
ends 1 with one line, having started no command, where the path of that
parent does not resolve or resolves to another directory, by device and
inode, than a lookup of its spelling finds, where a user other than its
own and root owns that parent, where the parent's group or other users can
write it without the sticky bit, where the path of its directory there, of
the tools binary or of the top level is no UTF-8 text, which the runner word
cannot hold, and where the tool is started
with SIGCHLD ignored. It keeps a stop signal ignored that it inherits ignored, so
a caller that wants SIGINT or SIGHUP to stop the suite starts the tool with
that signal at its default action. The tool sends a stop signal on, once, to
each command that runs, the Cargo calls and `uname -m`, and waits for each; a
write of the tool's output to standard output, or of the judged text, that
fails while commands run sends each of them
SIGTERM, as each other fault of the tool does then, whatever stop signal went
to it before. One command gets no such SIGTERM: the command whose own wait
failed, where that failure is the fault. Behind a wait of its own that
failed, there or in the wait behind a fault, the tool sends a command nothing
further and does not wait for it again, since its process id may by then
name another process, but for the command that stops under a trace, which it
ends as stated below. Where the kernel refuses a
stop signal or that SIGTERM, the
tool makes that send no second time and waits for the command as before. It
tries one line for the refused send, which names the signal, the command and
the error: the line goes to standard error in pieces, each once a `poll`
that does not wait reports that the stream takes data. The write that
follows can wait all the same: where the stream is a pipe that another
writer fills between the two, the write waits until the pipe's reader drains
it, and while it waits the tool looks at no command and reads no stop
signal. Where the stream takes no data, or a write moves no
byte or fails, the line or its rest is dropped; a write that `EINTR`
interrupts is no such failure and is tried again, where the stream then
takes data. A run's output can so lack the line of a send
that the kernel refused. One command it
does not wait for in that way: a command that stops under a trace, whose stop
the kernel reports to the tool's wait as a status that is no end. The tool
sends that command SIGKILL and waits for its end with a blocking wait, in
which it looks at no other command, reads no stop signal and copies no
output, so that wait can keep the other streams and the handling of a stop
from their turn. Where the kernel refuses that SIGKILL, or that wait fails,
the tool waits no further for the command. Such a refused SIGKILL gets no
line of a signal that could not be sent: in a pass the fault's line gives the
command's wait status, says that the tool could not end the command and gives
the system's error, and names neither SIGKILL nor which of the two failed,
the send or the wait; in the wait behind a fault, where a look's error is
dropped, it gets no line at all. Where the first stop signal the tool has recorded is a SIGINT or a SIGHUP, it
goes, in the wait
behind that fault, to each command the tool still waits for and has not sent
it, whether it came ahead of the fault or during that wait; a stop
signal that arrives behind another goes to no command. [The pre-push hook](#pre-push-checks) runs
the tool's cases for a push that changes the tool, its cases, the judge or a
file the judge loads. The `workspace` lane does not call the tool: the lane
judges its listings ahead of the suite, copies the suite's output through a
pipe so that no test process holds `run.txt`, and binds each file in its
receipt. A run of the tool writes no receipt and credits no record.

`ARCH` is the gate host's `uname -m`, `x86_64` or `aarch64`. With
`--arch` the judge requires no control of a module that
`scripts/test-inventory.json` declares under `unbuilt` for that architecture,
no runnable test of a required module at or below it and no ignored test of
the registry under it, and refuses a listing that holds a test of one; the
lanes pass no `--arch` and require every control, module and ignore. The
inventory declares no module unbuilt, so the
two judgments ask the same of a host of either architecture, as
[the lane evidence rules](#lane-evidence-and-flaky-tests) state with the
rule for such a declaration. The
workspace lane's `cargo fmt --all -- --check` reads the workspace's packages
alone, so the `rust-format` entry is the one cover of the Rust sources outside
them. That check follows no declaration inside a macro's call, so the entry
is also the one cover of a file that a wrapped declaration loads and of each
file below it: a green `workspace` shows nothing of such a file's format.
The peak bound is stated at each count of test threads that a check
uses: four, the workflow's `RUST_TEST_THREADS`, which holds for each of
its jobs, the `workspace` job among them, whose lane script names a
count for the tools crate's `tools` program alone; and eight, on which
the landing checks outside the workflow run the library's cases. A run
on more test threads than a check uses is no input for
it. The gate's suite runs outside the lane's hold, and
its output shows the `ok` line of each case of `MOUNT_CASE`, which the
selection entry requires. The gate sets no `KESTRIKE_REQUIRE_BODY`, so a case
that takes its `not run` path passes there too, and only the lane's
`unheld.txt` shows that each case's body ran. The targets `service` and
`client_cli` pass under a hard core limit (`RLIMIT_CORE`) of zero as under
one of 1 byte: where a test process may not raise a hard limit of zero, a
reconciler's `run` and a client's start write one more line on standard
error first, and the helpers of the two targets that read a start's standard
error for a whole comparison return the text behind that line. A
gate command's
pass is no lane evidence: only a lane's receipt credits a record, as
[the lane evidence rules](#lane-evidence-and-flaky-tests) state.

## Scheduled and manual tier

The daily 06:17 UTC schedule and manual runs add, after the workspace: the
long-run gate, the nightly ServeCore searches, Verus, Loom, Miri, the
weak-memory sweep, fuzz, GenMC, Kani, TLC, Quint, the address-sanitized
library tests, the QEMU guest binder, and the architecture qualification
lanes that have their prerequisites. They run the shallow lanes too.

The native AArch64 barrier and ISA lanes are deferred until a dedicated Linux
runner is provisioned. Their workflow jobs stay disabled and `PENDING_JOBS`
names the missing prerequisite. Every gate summary reports them as pending with no coverage credit; passing the enabled software
lanes does not establish AArch64 barrier or ISA qualification.
Activation restores the job condition, moves `barriers` to `FAST_JOBS` and
`isa-aarch64` to `HEAVY_JOBS`, and removes their `PENDING_JOBS` entries after
the native prerequisites and receipts have been validated. A change that
restores the condition of `barriers`, `isa-aarch64` or `tag-compare-aarch64`
first shows, on that job's runner, that the runner's operator made the
install at `/opt/spdk-v25.05.1-aarch64` by the whole act that
[Runner capacity and isolation](#runner-capacity-and-isolation) states for an
install under `/opt`: root's one act on the empty directory where root owns
`/opt`, the one user's run of `crates/spdk-sys/native/install.sh build` into
it, and the install made read-only for the account that runs jobs. It shows
two things of that install: its record `share/spdk-sys/build.txt`, with a
`Patches:` line that holds the digest of the tree's patch set, and that the
account that runs jobs cannot write it. Aggregation judges
a barrier receipt in the process of the bounded child that reads the lane's
artifact (`barrier_judgment` of
`crates/kestrike-tools/src/verify_receipts/barrier.rs`), and that judgment's
one start is `scan-tag-compare callers-gaps` from the verifier's own image,
so it needs no toolchain and builds nothing. The `rust-gate` job, which
aggregates, needs the pinned stable toolchain for its own
`bash scripts/tool.sh verify-receipts` launcher, and its step
`Pinned toolchain` installs it ahead of the job's first start. Before the
condition of `isa-aarch64` is restored, each step the job runs beside its
lane is measured on the runner from a cold target directory at the job's
Cargo job and test-thread counts, its peak memory is checked against the
runner's memory limit, and its deadlines, its budget and the job's
`timeout-minutes` are set from that measurement. The measurement is repeated
when the step's test selection or the nightly pin changes.

- Qualified lanes (`campaigns`, `search`, `search-nightly`, `long-run`, the
  fuzz lanes, `isa-*`) run the rows of their `qualified` entry in
  `scripts/test-inventory.json` by exact ID. The tool `select-tests`
  states what credits a row; the lane summary names each blocked row.
- GenMC, Kani, and TLC run their `scheduled` profiles on the schedule and
  their `pr` profiles on manual runs. GenMC's and Kani's `scheduled` profiles
  are wider: a `scheduled` receipt credits both record sets and a `pr` receipt
  credits only the `pr` records. TLC's two profiles hold the same cases.
  `scripts/rust-lane.sh` holds the Kani run deadlines, 72 minutes for `pr`,
  twice its longest run of 2026-12-29, and a measured total for `scheduled`,
  and the measurement behind them.
  The two `scheduled` limits that span a whole run, the Kani total and the
  TLC lane's allowance from its start, each hold twice a measure the script
  declares beside its rule, `KANI_MEASURED_SECONDS` and
  `TLC_MEASURED_SECONDS`: the seconds of the profile's longest scheduled
  run on `kestrike-ci-heavy`, where a run that its limit stopped counts at
  that limit. A scheduled job's log states the figure to compare, in the
  lines `kani-run took` and `tlc-lane took`; the line `tlc took` states the
  model check's seconds alone, without the tool check, the identity and
  the judgment that the TLC measure holds. `tlc-lane took` ends at the
  judgment, and the step's five minutes hold the closing checks of the lock and
  the checkout behind it. A run that takes longer than the
  declared measure moves the measure, and the `timeout` of the lane's
  workflow step and the job's `timeout-minutes` move with it. The cases
  `rust_lane_text::the_kani_step_budget_holds_a_cold_provision_the_listing_and_the_scheduled_run`
  and `rust_lane_text::the_tlc_run_deadline_ends_five_minutes_before_its_workflow_step`
  of `crates/kestrike-tools/tests/rust_lane_text.rs` hold each of the two
  steps to its lane's deadlines and five minutes and no more. The TLC case
  compares seconds, so a TLC measure or step that moves alone, up or down,
  fails it. The Kani case counts the scheduled total in whole minutes,
  rounded up, so a Kani step that moves alone fails it, and a Kani measure
  fails it where the measure moves that rounded total. The case
  `rust_lane_workflows::every_lane_keeps_its_prerequisite_and_run_deadlines`
  of `crates/kestrike-tools/tests/rust_lane_workflows/` holds a job's
  `timeout-minutes` to ten minutes or more above the job's steps, so a job's
  limit raised alone passes. The lane runs
  Kani at two workers for `pr` and four for `scheduled`, or at
  `CARGO_BUILD_JOBS` where that is lower, with two malloc arenas
  (`MALLOC_ARENA_MAX=2`); `KANI_JOBS` sets another count within the bound.
  Four is the CPU quota of a runner service, and a worker is one
  single-threaded CBMC process. The count acts on the `scheduled` batches
  of several harnesses alone: the declaration gives each proof it weighs a
  batch of its own, where a second worker has no harness to take, and the
  profile's peak, like that of the 35-batch cut at three workers below, is
  one of those proofs'. The figures below of `pr` and of `scheduled` as one
  `cargo kani` are of another shape: one `kani-driver` holds the results of
  41 to 222 harnesses, and more of them at once with every worker, so there
  the count acts on memory. The batches of several harnesses hold the
  proofs of weight 1,
  whose processes together stay far under the memory-high threshold at
  four workers: each of the sixteen such batches of the 40-batch cut ran
  at four workers in a scope of its own with the runner's limits and no
  swap, on an aarch64 m8g.2xlarge (Neoverse V2, 8 CPUs), one reading a
  batch, recorded on 2026-12-04, with self-tests running beside most of
  them. Each exited 0 with no memory-high event, the largest peak was
  3.25 GiB, and the sixteen took 9,453 seconds together without their
  compiles. In such a scope
  the profile's largest proof, alone in its batch, peaked at 9.38 GiB with
  no memory-high event. No run on the x86-64 runner has measured the
  profile at four workers; the first scheduled run there is that measure.
  Every figure here is from an aarch64 host, a whole Graviton4 socket unless
  another is named, on 2026-11-23 and 2026-11-24, on 2026-12-06 for the
  record window's two harnesses and on 2026-12-29 for the 64-harness `pr`
  runs; none is
  from the x86-64 runner, which took 0.82
  of that host's seconds over the 193 harnesses of its nightly run of
  2026-11-20. The heavy runner's limits are a four-CPU quota on eight
  processors, the 11 GiB memory-high threshold and the 12 GiB maximum. The
  `pr` profile holds the harnesses of the declaration's list `pr`. With no
  memory bound the lane's run of 42 of them, build included, took 527 seconds and its verification 779
  CPU-seconds. In that run the
  longest harness was the ownership round-trip proof,
  `net::ownership::verification::ownership_fields_round_trip_at_every_byte_and_close_flags_state_and_reserved_bytes`,
  at 96 seconds and a peak of 4.2 GiB. The lane's CBMC argument keeps that
  proof inside the profile: its 65-byte body is one element past CBMC's
  default, and without the argument the proof took 3,109 to 5,132 seconds
  and 21.4 GiB. Under the runner's limits `pr` completed in each of four
  runs in 488 to 501 seconds at a peak of 8.7 to 9.9 GiB, with no
  memory-high event. At three workers its 41 harnesses of an earlier day
  peaked at 10.1 to 10.7 GiB, and at four workers they reached the threshold
  in three of four runs with two arenas and were killed for memory in both
  runs with the allocator's default arenas. The `scheduled` profile holds
  those of `pr` and its own, the deploy gate's `room` harness among them, which
  verifies in 14 seconds on an aarch64 host. At three workers under the four-CPU quota
  with a 40 GiB memory maximum the command over 222 of them, build included,
  took 184 minutes, its
  verification 32,267 CPU-seconds, and it peaked at 14.6 GiB; at four
  workers with no quota and no memory bound it took 136 minutes. The largest
  CBMC process of the lane takes 5.3 GiB. `kani-driver` keeps every finished
  harness's parsed result, traces included, to the end of the run: in that
  run it held 7.6 GiB from the 75th finished harness on and 9.9 GiB at its
  peak. Under the runner's limits `scheduled` is therefore short of memory
  at three workers and of time at two. The next three runs held the 221
  harnesses of the profile before `main` added its newest one. At three
  workers, on a second aarch64 host with 16 processors, the twelve census
  admission proofs over two and three entries stalled at the threshold and
  the 209 other harnesses were stopped by the 210-minute deadline with 204
  verified. At two workers the lane's run of the 221 was credited after 301
  minutes at a peak of 11.8 GiB with 654,022 memory-high events, and the
  209 without the twelve completed in 275 minutes at a peak of 10.9 GiB with
  no memory-high event. The 222 harnesses run in two halves at two workers,
  each half its own `cargo kani` process, took 201 minutes for the first
  111 cases at a
  peak of 11.8 GiB with 635,894 memory-high events, and 110 minutes at 2.8
  GiB for the last 111. The profile fits the runner's memory when the lane
  runs it in batches or the runner's memory maximum holds the 14.6 GiB.
  In the 35 batches the declaration cut on 2026-11-24, at three workers
  under the runner's limits, the lane's run of the 222 was credited five
  times with no memory-high event. Four runs that shared a 16-vCPU Graviton4 host
  peaked at 10.39 GiB in 263 to 288 minutes. One run alone on that host
  peaked at 10.51 GiB in 280 minutes, build included, with 32,736
  CPU-seconds of verification. The scheduled total rests on no figure of that
  host: it holds twice the longest scheduled run on the runner class. A
  `scheduled` run that reaches the total is judged a timeout and credits no
  record. The declared cut has grown past those 35 batches: the four harnesses over
  the standby credit of the pending count and the sealed unit's spread and
  gather proof each run alone, as does each harness whose weight is the
  `scheduled` budget, 14, that has come since.
  `bash scripts/tool.sh judge-kani batches --profile scheduled` prints the
  cut, a batch a line; no `scheduled` run has measured it. That proof,
  `storage::recovery::sector_kani::verification::spread_moves_each_logical_byte_outside_the_tags_and_gather_restores_it_and_zeroes_the_tail`,
  stands in `scheduled` alone at weight 14: on 2026-12-05, measured alone
  under the lane's CBMC argument on a 32-vCPU Graviton4 share, its CBMC
  process peaked at 1.57 GiB resident and wrote 1.46 GB of JSON, and a run of
  it alone that built the crate took 94 seconds, 59 of them in verification.
  The two harnesses of the record window,
  the proof and its control in `failover::serving::record_window_kani`,
  are declared for `scheduled` alone, the profile their record names for
  its credit. At weight 1 they share one `scheduled` batch
  with other harnesses. Measured alone on 2026-12-06 on a 16-vCPU Graviton4
  share, three runs each, their CBMC processes took a median of 286 and 7
  seconds at peaks of 1.40 and 0.38 GiB, with results of 530 and 27 MB.
  A revision is fit for
  the runner when the anonymous memory of each profile at its default worker
  count peaks at or below 10.5 GiB under the runner's limits. The
  35-batch cut is 6 MiB over that line in the run alone, so it is not fit
  by this rule there, and under the line in the four other runs. It stays
  as declared at that figure because its peak is one proof,
  `failover::standbys::population_kani::verification::an_admission_into_one_entry_keeps_the_cap_and_the_other_entry`,
  which already runs alone, so no weight or budget lowers it. A
  `scheduled` run above the line whose peak is a batch of several harnesses
  needs a heavier weight or a smaller budget first. Where the peak is a
  harness that already runs alone, that proof's CBMC result must shrink
  first. `pr` is cut the same way by its own budget of 20, below twice
  that weight, so a `pr` batch holds one harness of weight 14 at the most,
  which `each_profile_runs_in_the_batches_its_weights_cut_from_its_sorted_harnesses`
  of `crates/kestrike-tools/src/kani/declaration_tests.rs` checks. What sets
  the budget is the first batch, which holds the tenure writers' proof: that
  proof's result alone leaves `kani-driver` with 7.7 GiB. On 2026-12-29 that
  batch also held the ancestry codec's proof under a budget of 39, and a
  run was killed at the 12 GiB maximum; under 27 it held eleven harnesses
  of weight 1 beside the proof and took 9.0 to 10.3 GiB in three runs; under
  20 it holds six and took 6.5 and 7.1 GiB. The 64 harnesses of `pr` are ten
  batches there. Two runs, side by side under the runner's limits on an
  aarch64 host of 32 CPUs with other work, took 2,144 and 2,134 seconds, and
  their largest batch, the eighth with 17 harnesses of weight 1, took 8.6
  and 6.8 GiB. No run was killed. These
  figures are the anonymous memory of the run's cgroup (`anon` of
  `memory.stat`): the page cache of the crate's build fills such a cgroup to
  the memory-high threshold, so its `memory.peak` reads 11 GiB in every run.
  No time of a single harness inside those runs is
  recorded here. Measured alone, the CBMC process of the pending-count proof
  took 256 seconds, and those of its role-only control, its inverted-role
  control and the last-free-slot proof took 133, 123 and 100 seconds (the
  record `census-pending-count-exempts-the-standby-role-verified` of
  `verification/obligations.json`), each more than the 96 seconds the
  ownership proof took inside the 42-harness run. The lane runs each
  profile in the batches that
  `verification/kani/expected.json` declares through its `batch_budget`
  and `weights`: the profile's sorted harnesses cut in order, each batch
  taking harnesses while their summed weight stays within the profile's
  budget, one `cargo kani` process a batch, in order, in one target
  directory, under one shared deadline. A harness weighs 1 unless it
  declares a weight. A harness whose CBMC process reaches 2 GiB resident, or
  whose CBMC result reaches 1 GB of JSON, weighs the `scheduled` budget, so
  it runs alone in a `scheduled` batch; a `pr` batch holds one such harness
  at the most, beside weight-1 ones. Measure both
  from the CBMC command Kani prints for the harness under the lane's own
  CBMC arguments, which `bash scripts/tool.sh judge-kani arguments` prints:
  `cargo kani -p kestrike --lib --exact --harness NAME --verbose -Z unstable-options --cbmc-args ARGUMENTS`,
  with `--cbmc-args` and its arguments last. The `[Kani] Running: cbmc ...`
  line names the command, which holds those arguments and ends with
  `--json-ui`. Run that command once as `/usr/bin/time -f %M COMMAND > /dev/null`
  for the peak resident set in KiB, and once as `COMMAND | wc -c` for the
  result's bytes. The judge reads only
  Kani's terse output, which names neither size, so the weights rest on
  this measurement and on the declaration's review. A heavy harness left at
  weight 1 shows as a memory-high event or a kill in its batch when the
  changed profile runs under the runner's limits. A profile of one batch
  writes `kani.argv`, `kani.txt`, `kani.exit`, `kani.end` and `kani.d`; a
  profile of several writes `kani-N.argv`, `kani-N.txt`, `kani-N.exit`,
  `kani-N.end` and `kani-N.d` for batch N. The `.d` file is the dependency
  record Cargo wrote beside the library of the batch's build, and
  `kani-list.d` is that record of the listing's build
  ([The Kani judge](tools.md#the-kani-judge)). Under an exclusive lock on
  its target directory, which `kani-compare` takes as well, the lane removes
  the builds of earlier runs from that directory ahead of provisioning, and
  it removes the
  record ahead of each batch, so the `.d` file the lane keeps for a batch is
  one that batch's build wrote. A build that does not finish can leave no
  record or a part of one: the lane fails behind a listing that left none,
  and the judge refuses a batch whose record is absent, is no whole rule
  or names another set of paths than the listing's. The tool `lane-supervise`
  writes the end file, which states
  the batch's end apart from the exit the lane's wait returned. Behind an
  exit of 137 the lane starts `lane-read killed` on that file, which prints
  what the file states: a file that holds `exit 137` or `signal 9` states
  the batch's end, and an empty or cut file states none
  ([The tool lane-supervise](tools.md#the-tool-lane-supervise)). The judge
  reads the other four files. The
  lane writes `kani-run.json` as the batches run, and
  the tool `judge-kani` credits the profile only when every batch credits
  on its own against that record. A harness that runs a write into an inner
  array, or a copy whose length is no constant, follows
  [The writes that the pinned CBMC loses](#the-writes-that-the-pinned-cbmc-loses).
  A change that adds a Kani harness
  measures its profile against that figure; for a `pr` harness that is
  three runs of `pr` under the runner's limits, each peak stated. It also runs `bash scripts/rust-lane.sh
  kani-compare HARNESS`, which runs the new harness once with the CBMC
  argument omitted and, where the status the lane's wait returns for
  that run is outside 125, 129, 130, 137 and 143, once under it, each with
  `--export-json`, records the command and that status of each run it
  starts, and then runs `bash scripts/tool.sh judge-kani compare`. The judge
  checks the run without the argument first, and compares the two runs'
  exports only where both records pass. The
  harness meets the comparison when both exports give it the status
  `Success`, every check reported under the argument
  appears without it with the same function, category, description, place
  and status, the only checks missing under the argument are unwinding
  assertions that succeeded without it, and the covers, their statuses and
  the unreachable count are the same. Checks that are equal in function,
  category, description, place and status are compared by their count in
  each export, so a check reported twice under the argument and once
  without it counts as one check added. The change then lists the harness in
  `compared` of `verification/kani/expected.json`, or in `argument_only`
  with the figures of a run without the argument that ran out of memory or
  time. The judge refuses a declared harness that is in neither list or in
  both. A comparison holds for the harness and the code it reached when it
  was made; a paired run of both arms over the lane covers a later change
  of either. A change that alters a key or a row that the rule in
  [The Kani subject list](#the-kani-subject-list) gives changes
  `verification/kani/subjects.json` in the same change. Adding,
  removing or renaming a harness file, adding a Rust file below a module
  directory whose files a row holds, and changing a path or an include that
  a harness's read text holds can each alter one. A change that moves what a
  `by_hand` row names, such as the definition of a re-exported type, or that
  changes, in a file that the harness's row or its hand row names, what the
  hand row answers while no path moves, brings that row to the maintainers in
  the same change. The cases under
  `crates/kestrike-tools/tests/kani_subjects/` hold the list's keys, paths
  and form and recompute no row. A run that loses one proof is refused whole
  and credits no record of the profile. The Kani command ends with `-Z unstable-options
  --cbmc-args` and the `cbmc` list of `verification/kani/expected.json`,
  `--max-field-sensitivity-array-size` with its size: CBMC keeps the elements
  of an array of at most that size as separate values, 64 by default, which
  the census admission proofs over two and three entries need to fit in
  memory. The argument reaches every harness and disables no check. Where it
  lets symbolic execution decide a loop exit, CBMC states no unwinding
  assertion for that loop, so a harness's check total can fall: the
  ownership round-trip proof reports one check fewer. The tool `judge-kani`
  refuses a run with another list. The list holds for the Kani release and
  the size under which every harness of the `compared` list met that
  comparison, 0.68.0 with CBMC 6.11.0 at size 128. On 2026-11-24 that was
  210 harnesses and 69,070 checks; the ownership round-trip proof alone
  drops one unwinding assertion under the argument. The twelve admission
  proofs of the `argument_only` list each passed 34 GiB in CBMC within 135
  seconds without the argument. The
  judge refuses the list beside another declared
  Kani version, a declared list with another size, and a run whose output
  names another CBMC, so a Kani upgrade or another size repeats that
  comparison: the change records the new release or size in `COMPARED` and
  the declaration, runs both arms, and keeps the record only when `compare`
  accepts every compared harness.
- The `genmc` lane's judge is the tool `judge-genmc`, which the lane starts
  as `bash scripts/tool.sh judge-genmc <command>`. The tool takes the
  options `--profile`, `--toolchain`, `--evidence` and `--revision`, each with
  one value; the lane passes the first three and no `--revision`. `options`
  prints the `options` of `verification/genmc/expected.json`
  and `cases --profile PROFILE` the cases of the `pr` profile with those of
  `PROFILE`, each once and sorted, one to a line; both exit 0.
  `identity --toolchain PREFIX --evidence DIR` reads `PREFIX/identity.json`,
  which `verification/genmc/provision.sh` writes, checks it against the
  declaration and the installed files on the lane's host, makes `DIR` with
  its parents, writes `identity.json` and `pins.txt` there, prints
  `{"identity": "DIR/identity.json"}` and exits 0. `config --evidence DIR`
  reads `DIR/cargo-config.json`, the projection of Cargo's merged
  configuration that `cargo-config record` writes
  ([The tool cargo-config](tools.md#the-tool-cargo-config)), and refuses a
  `build` key, an `env` name or a
  table that shapes the build, `paths` among them; a `target` table that equals the repository's
  aarch64 table of `-C target-feature=+lse` flags is admitted. It exits 0
  with both streams empty where it admits the file.
  `derive --profile PROFILE --evidence DIR --revision SHA` judges the case
  runs in `DIR` away from the lane's host, writes no file, prints one JSON
  object whose members are the receipt as `receipt` and the report as
  `report`, and exits 0 whatever the report credits; each of the three
  options is required, and an empty value or `--` is a usage fault.
  `declared-sources` prints one JSON array of the absolute paths of the
  sources the declaration binds (the kernel package's files, the production
  sources its `#[path]` attributes include and the production sources the
  declaration lists as transcribed) and exits 0.
  `judge --profile PROFILE --toolchain PREFIX --evidence DIR [--revision SHA]`
  judges the profile's case runs in `DIR`, writes `report.json` and then
  `receipt.json` there, prints the report as one line, writes
  `judge-genmc: <reason>` on standard error where the report holds a reason,
  and exits with the report's code: 0 credited, 1 outcome mismatch, 2 tool
  failure, 3 incomplete. Where `--revision` is absent, empty or `--`, the
  receipt names the revision Git gives for `HEAD`; another value stands in
  the receipt as given. A usage fault exits 2 behind the usage
  text. An error a command returns in the place of its result exits 2 with
  one line `judge-genmc: <words>` where it is a refusal, an operating-system
  error or a missing key, and 1 with one such line otherwise. For `judge`
  that line stands in the place of the printed report: an error ahead of the
  write of `report.json` (a failed revision lookup, a failed listing of
  `DIR`, a refusal of the receipt's inputs, a refused write of `report.json`)
  leaves `DIR` as it stood, and one behind it (a refused write of
  `receipt.json`, a sum of executions past 4,300 digits) leaves the new
  `report.json` beside the `receipt.json` that stood before it, where one
  stood. On Linux the tool catches
  SIGXFSZ ahead of every command; where installing that handler fails, it
  writes one line and exits 2, or 120 where that write returns an error, and
  that line's write past the soft file size limit can end the process by the
  signal. A write of a standard stream that returns an error exits 120; off
  Linux SIGXFSZ keeps the action the process started with, so a write past
  the soft file size limit ends the process by the signal where that action
  is the default one.
  The launcher's own failures exit 127, and its refusal to build outside a clean shell exits 126.
  `identity`, `judge`, `derive` and
  `declared-sources` are served on Linux alone.
  The tool `verify-receipts` starts `cases`, `derive` and
  `declared-sources`, each through the tool
  `bounded-start` with each value attached to its option by `=`. That tool
  passes on one line of standard error of at most 4,096 bytes, so a refusal
  whose line holds a line feed or runs longer reaches the caller as
  `bounded-start`'s exit 125 with its own line, and so does a usage fault.
- The ASan lane (`scripts/rust-lane.sh asan`) is advisory: the gate waits for
  it and accepts failure or cancellation, so a registration without the
  sanitized install at `/opt/spdk-v25.05.1-asan` leaves the gate to the other
  lanes. The workflow runs it on x86-64. By hand it runs on x86-64 and on
  aarch64, the machines with a sanitized install record: it builds for
  `<machine>-unknown-linux-gnu`, on aarch64 with `-Ctarget-feature=+lse` among
  its flags, and refuses another machine before it reads an install. A
  sanitized AArch64 program runs the sanitizer's constructors, priority 99,
  ahead of the CPU check of `crates/spdk-sys/native/cpu.c`, priority 100. The
  case that holds every other constructor behind that check leaves out a
  priority-99 one by its relocations, so it does not see a constructor that
  calls `__asan_init` and does further work that leaves no relocation.
  At one commit the two machines list the same cases of `net_unit`,
  `failover_unit`, `storage_unit` and `cell_unit`. The library's target and
  `spdk-sys` differ by the cases of code that one machine alone compiles. On
  AArch64 alone stand `cpu_tests` of `spdk-sys`; the callers of
  `storage::barrier_tests` and `storage::portable::segment_v2_barrier_tests`;
  the kernels of `net::sha_lanes_tests`, `failover::report::sha256_tests` and
  `storage::record::crc32c_tests` for that machine; the case that withholds
  trust from a fresh segment; and the case of the places of a hosted entry. On
  x86-64 alone stand the case of the AVX-512 pass of `index::lanes` and the case
  that trusts a fresh segment. A green run on one machine says nothing of the
  other's cases, and the lane compares no two listings. `spdk-sys` compiles
  `doorbell_tests`, `kept_tests` and `sigbus_tests` under no sanitizer, so
  neither machine's listing holds them. The lane runs
  the unit tests of
  `spdk-sys` and the five unit-test targets
  of `kestrike`, the library's, `net_unit`, `failover_unit`,
  `storage_unit` and `cell_unit`, and builds them in a step each, `build`,
  `build-net`, `build-failover`, `build-storage` and `build-cell`, since each
  compiles Kestrike's whole module tree, less the wrapped modules it drops,
  and two of the sanitized
  compilers at once pass a runner's
  memory. `select-tests check` holds the lane's targets to the
  crate's `unit_tests`. The check also holds the modules of
  the `cell_unit` member of the `asan` entry of `scripts/test-inventory.json` to
  the three trees of `CELL_UNIT`, `batch`, `cell` and `gated`: the listing
  judge refuses a target that lists no runnable test of a required module, so
  those three modules have the judge require a runnable test of each tree.
  Two of them, or the module above the three, leave the third tree to the
  controls an entry names among its `tests`. The check compares the witness
  whole, its empty `tests` included, so the modules stand in the order of
  `CELL_UNIT`, as those of the target's
  ordinary entry do; the order changes no judgment of the listing judge.
  The lane sets `ASAN_OPTIONS=detect_leaks=0:allocator_may_return_null=1`:
  leak detection is off and earns no credit, and the sanitizer's allocator
  returns null for a size it refuses, as the system allocator does, so a
  test of a reservation that must be refused sees the refusal where the
  sanitizer would otherwise end the process. It also sets
  `RUST_MIN_STACK=16777216`, the stack of each thread that states none, the
  test threads among them: the sanitizer lays guard bytes around the locals
  of a frame, and a case of `cell_unit` that keeps to a test thread's 2 MiB
  elsewhere passes them in this lane, where the overflow ends the whole
  program.
  The five build steps run on two Cargo jobs, the lane's own count
  (`ASAN_BUILD_JOBS`), which each step names on its command line, where
  Cargo takes it ahead of the workflow's `CARGO_BUILD_JOBS`: under a
  four-CPU mask on an x86-64 host the process tree of `build` peaked at
  13,066 MiB on four jobs, above a runner's 12,288 MiB, and at 11,377 MiB on
  two. In the three runs of 26 December 2026 that the record is of, the
  largest single process of each build step read 14,667 MiB for `build`,
  16,386 for `build-net`, 13,843 for `build-failover`, 11,984 for
  `build-storage` and 12,301 for `build-cell`, and the run stood at 12,185
  MiB inside `net_unit`, each with the 31,556 MiB of the measuring host
  whole. Four of the five builds pass that quota and the run comes within
  about 100 MiB of it, and `build-net` passes 16 GiB as well, so the lane
  needs a registration with more memory than either runner service has: at
  those maxima the kernel can end those builds. The record's
  `memory_mib` is the measuring host's and no runner's quota.
  Its deadlines derive from `verification/asan/measurement.json`.
  The record's seconds are of those three runs, at revision `01504028a5a6`
  on three x86-64 hosts of one kind, 8 CPUs each, under a four-CPU mask, at
  that job count: each run made the lane's five
  build commands in the lane's order and then the run, from an empty target
  directory. `build` read 1,121, 1,245 and 1,215 s, `build-net` 974, 1,073
  and 1,055 s, `build-failover` 875, 970 and 948 s, `build-storage` 668, 738
  and 720 s, `build-cell` 727, 806 and 788 s, and the run 2,973, 3,185 and
  3,106 s. Each member holds the longest of its step's three readings.
  Four times the 1,245 s of the
  longer build step gives `build` and `build-net` 83 minutes each, ten
  times the run's 3,185 s gives the run 531, and each listing, which builds
  nothing, keeps two. Those five sum to 701 minutes. The lane holds no
  constant for `build-failover`, `build-storage` or `build-cell`: it reads
  each step's deadline from the
  record, four times its member (`build_failover_seconds`,
  `build_storage_seconds`, `build_cell_seconds`) rounded up to
  whole minutes
  (`bash scripts/tool.sh qualified-envelope minutes asan build-failover`,
  and the same with `build-storage` and `build-cell`),
  and with a record that lacks the member it fails ahead of its envelope
  and of any build, naming the member. No other step's minutes stand in for
  a build nobody measured. The members hold 970 s, 738 s and 806 s, which
  give the three steps 65, 50 and 54 minutes. Each step built
  behind the steps ahead of it, which had built the standard library, `spdk-sys`
  and every dependency in the same target directory, so each figure serves
  the step in this lane and no build of the target from an empty
  directory. The eight deadlines sum to 870 minutes. The
  workflow's step holds five minutes beyond them, 875, and the case
  `rust_lane_asan_qemu::asan::the_asan_step_budget_holds_the_builds_the_listings_and_the_run`
  of `crates/kestrike-tools/tests/rust_lane_asan_qemu/` holds it.
  The job holds the toolchain step and ten minutes of margin beyond that,
  895, and the case
  `rust_lane_workflows::every_lane_keeps_its_prerequisite_and_run_deadlines`
  of `crates/kestrike-tools/tests/rust_lane_workflows/` holds that margin at
  ten minutes or more. Each of the three runs ended with status 0 and gave
  the result of all six executables. They ran the lane's commands by hand;
  no run of the scheduled job on its runner class has ended with `cell_unit`
  in it yet, and the 12 GiB service that this guide gives the lane is under
  the readings of four of the five builds. The rule of
  ten times a run keeps the job's limit inside a day only while a run stays
  below about 107 minutes beside these builds; a run past that needs
  another rule. A build
  step stays in the `asan` job while each deadline of the
  lane is its factor times a figure the record holds and the job's limit
  holds their sum with those margins; `build-failover`, `build-storage` and
  `build-cell`
  stay by that rule. A build leaves the job for a job of its own only with that job's
  own measure in the record first: a sanitized build of its target from
  an empty target directory, which such a job starts from, and a run of
  that target's tests alone. The 970 s, the 738 s and the 806 s serve no such job.
  Re-measure on the runner at the lane's first
  dispatch and whenever the suite or toolchain grows, and update the record.
  The runner's install is the portable sanitized one, built with
  `crates/spdk-sys/native/install.sh build /opt/spdk-v25.05.1-asan --target-arch=x86-64-v2 --enable-asan`
  under the trust model of
  [Who the controlled build trusts](tools.md#who-the-controlled-build-trusts): the build runs as
  one user, into a PREFIX that user owns; under `/opt`, a directory of root, root's one act is
  `mkdir -m 0755 -- /opt/spdk-v25.05.1-asan` and then
  `chown -h -- <user> /opt/spdk-v25.05.1-asan`, which makes the empty directory and gives it to
  that user, and fails on a name that stands; each process of that user is inside the trust boundary; and an install that the
  account of the runner's jobs must not write is made read-only for that account by the
  operator's own means once `build` has exited 0, an act of the operator outside `install.sh`.
  `build` configures under the prefix as spelled, and the `asan` job reads the install through its
  `SPDK_PKG_CONFIG_PATH`, which names that prefix's `lib/pkgconfig`, so the command names
  `/opt/spdk-v25.05.1-asan` whether or not `/opt` or that name is a link on the runner. The install's
  flags select the record `x86_64-unknown-linux-gnu-x86-64-v2-asan`
  under `crates/spdk-sys/src/generated/installs/` on every x86-64 host, while
  the record of a native sanitized install,
  `x86_64-unknown-linux-gnu-native-asan`, holds the header digest of one
  host's `-march=native` build. A build without `--target-arch=x86-64-v2`
  selects that record, and `install.sh` refuses it on a host whose compiler
  reads other CPU features: `rte_build_config.h` names them
  (`RTE_COMPILE_TIME_CPUFLAGS`), and it is among the headers the digest
  covers. On aarch64 the command takes no `--target-arch`, and the install
  selects `aarch64-unknown-linux-gnu-neoverse-v2-asan`, which Graviton4 and
  Graviton5 builds share. The portable record holds one header digest,
  taken on Amazon Linux 2023 with GCC 11.5.0 from an install under
  `/opt/spdk-v25.05.1-asan`. Where the install's include root is its prefix
  and `/include`, as the record's is, the build takes a runner's digest with
  the install's prefix replaced by the record's, so the same headers under
  another prefix have the record's digest, apart from a prefix that leads a
  path a header holds as a fixed literal, the exception that
  `crates/spdk-sys/src/lib.rs` states under "Prerequisite install"; of an
  install of another layout it compares the digest of the raw bytes. The
  build of a runner whose
  install's headers digest otherwise fails, naming the record. The record
  holds its target line, header digest and output and no lineage. A
  record's lineage is two lines, `Source` and `Patches`: the pinned SPDK
  and DPDK commits and the digest of the patch set under
  `crates/spdk-sys/native/patches/`. The lineage names the source and the
  patches a build starts from and neither its build inputs nor an archive,
  so each `install.sh build` of that source and patch set writes the same
  two lines on whatever host and in whatever tree it builds, a Graviton5
  build that passes ` -Dplatform=v2` among them.
  The measurement of one build, with the digest of its
  `share/spdk-sys/build-inputs.txt`, its compilers, its configure
  settings and a digest for each archive, stays in that install's
  `share/spdk-sys/build.txt`. The lanes end where a record's lineage
  names other commits than the pinned ones or another digest than the
  checkout's patch set measures, and the
  build script and the lanes refuse a record that holds a `Build inputs`,
  `Compilers`, `Configure` or `Archive` line. This record holds no lineage
  until `install.sh record` writes one from an install that
  `install.sh build` made.
  `install.sh build` ends by writing its build's lineage into the
  checkout's record; leave that change
  uncommitted. A change of the install's headers needs the record made again
  with `crates/spdk-sys/regenerate.sh` on a host of the install's own
  architecture with Amazon Linux 2023: the script names the target and the
  record from its host's machine, and takes the clang of that distribution
  alone (`clang version 15.0.7 (AWS 15.0.7-3.amzn2023.0.4)`).
  `regenerate.sh` writes a record as its target line, header digest and
  output alone, so it takes the lineage out of a record that held one;
  `crates/spdk-sys/native/install.sh record`, run behind it on an install
  that `install.sh build` made, writes the two lineage lines again.
- The QEMU lane (`scripts/rust-lane.sh qemu`) is a required heavy lane. Its
  program is the tool `guest-binder` (`bash scripts/tool.sh guest-binder`),
  and a qemu receipt names its harness scripts/guest-binder.py in
  `tool.name`, the name each stored qemu receipt holds. Runner
  provisioning owns its inputs file, `/etc/kestrike/guest-inputs.env`, as the
  lane's header lists them. The artifact reference among those inputs
  (`KESTRIKE_GUEST_ARTIFACT`) is written by the hardware build's own
  program, which stands outside this repository.
  [The guest inputs of the QEMU lane](#the-guest-inputs-of-the-qemu-lane)
  states how to make the four inputs without it. At its start the lane
  copies the inputs file and then the reference into a directory of its
  own, which `mktemp -d` makes under `RUNNER_TEMP` and the lane removes
  behind the envelope or at its exit. The lane parses its copy of the
  inputs file, and behind a start that the lane accepts each later read of
  the lane and of the envelope writer takes the two copies, so an inputs
  file or a reference replaced during such a run changes no field of that
  run's `pins.txt` or envelope. The envelope's
  `inputs.path` names the lane's copy of the inputs file, and `pins.txt`
  names the provisioned file. The evidence directory holds no copy of
  either, and a refusal names the provisioned path. The lane unlinks
  twenty-four files of an earlier attempt in the evidence directory at its
  start: each file it writes there by a fixed name, `envelope.txt`,
  `build.txt` and `guest-initrd.img` among them, so a write of the lane
  reaches no file that a link at such a name leads to, and that attempt's
  `receipt.json` and `credit.json`. The script's own
  start unlinks none of them for this lane, and a stop that arrives ahead
  of the lane's unlink is held until it; a start that the lane
  refuses ends with its refusal. Behind the unlink the lane takes a stop
  it held; where none arrived, it removes that attempt's directory `guest`
  with `rm --one-file-system --preserve-root=all`, and ends where `guest`
  is a mount point or keeps an entry. Ahead of both removals the word
  `provisioned-apart` of the tool `lane-read` judges the five provisioned
  paths: the inputs file, the reference, the guest's kernel, its initrd
  and its emulator, a bare emulator name as `PATH` resolves it. A path
  whose lookup reads a name in the evidence directory ends the lane there:
  a file of that directory or of a directory below it, a symbolic link in
  it on the way to a file outside it, and a path through a bind mount of
  it, which the word knows by the directory's device and inode. A start
  of `provisioned-apart` that ends with another status than 0 or 1 judged
  no path and ends the lane with a sentence that names the status, and an
  inputs file that the lane refuses ends it with the refusal. In each of
  the three cases the lane leaves the directory `guest` as it stands,
  unlinks those of the twenty-four files that are
  no symbolic link, no directory and no file of a provisioned path, and
  then writes its sentence to `failure.txt`; where an entry still stands
  at that name the lane prints the sentence alone, and it appends no line
  to a step summary that is the file of a provisioned path. For a refused
  inputs file the provisioned paths are the text behind the first `=` of
  each of its lines; where the lane cannot read that file, it unlinks
  nothing. An input under a bind mount of a directory below the evidence
  directory passes the word. A start of
  `artifact-rows` that ends with another status than 0 or 1
  fails the lane with a sentence that names the status, in place of a
  refusal's. Its member
  `archives_sha256` is a JSON string of 64 lowercase hexadecimal digits: the
  SHA-256 of the bytes of the `native-archive-rows.txt` that a successful
  `crates/spdk-sys/native/install.sh measure` wrote into its DIR. The file
  holds one `Archive: ` row for each entry of the install's libdir whose
  name ends in `.a` and starts with another byte than `.`, in the byte
  order of the names, each row ended by one line feed;
  [the tool `native-install`](tools.md#the-tool-native-install) states the
  form of a row. The digest names the archives as measured before the
  lane's build. That build links copies of the archives of its link plan:
  the lane exports the rows as `SPDK_SYS_ARCHIVE_ROWS` beside their
  SHA-256, and `crates/spdk-sys/build.rs` fails for such a copy whose
  SHA-256 is another than its row's, or whose archive has no row. That
  check holds with or without this member, and a library that the link
  takes by a bare name with no copy is outside it. The
  reference's `archives` is the SHA-256 of `native-archives.txt`, which
  holds the `sha256sum` lines of the `libspdk_` archives and then of the
  `librte_` archives, with no `Archive: ` prefix. The lane
  measures the install the reference names and starts the word
  `artifact-rows` of the tool `lane-read` on the reference, the
  `native-archive-rows.txt` it measured and the SHA-256 it took of the
  `Archive: ` rows that `measure` printed: it ends before any build where
  the SHA-256 of that file differs from that digest or from the reference's
  `archives_sha256`. A
  reference without the member reads as unprotected: the lane compares
  `archives` alone, goes on, and writes into its `pins.txt` that the
  reference holds no `archives_sha256`, so an archive of the install outside
  `native-archives.txt`, ISA-L's among them, can change under such a
  reference. The protection holds for a reference that carries the member
  and for no other. The envelopes of the QEMU and ASan lanes carry the
  digest as `native.archives_sha256` beside `native.archives`. The lanes
  pass the file to the envelope writer as `--archive-rows` and the digest
  they measured as `--archive-rows-sha256`. The writer takes the two options
  together and, ahead of every other read, refuses a file whose SHA-256
  differs from that digest or that holds a line off the form of an
  `Archive: ` row. For the ASan lane the writer writes the file's SHA-256; a
  run without the options writes an envelope without the member. Ahead of
  its envelope the ASan lane starts the word `measured-rows` of the tool
  `lane-read` on the `native-archive-rows.txt` it measured and the SHA-256
  it took of the rows that `measure` printed, ends before any build where
  the word refuses the file, and appends the word's line,
  `- measured archives_sha256 <digest>: the SHA-256 of the install's archive rows`,
  to its `pins.txt`. For the
  QEMU lane the writer requires the options where the reference holds
  `archives_sha256` and writes the reference's
  member once it equals the file's SHA-256. For a reference without the
  member it writes no `native.archives_sha256`. A receipt binds the
  SHA-256 of `native-archive-rows.txt` in its `inputs`, and the receipt
  verifier refuses, as `unqualified`, bound rows that are off the
  form of an archive-rows file, whatever the envelope holds. It reads an
  envelope's `native.archives_sha256` together with the bound rows and, for
  the QEMU lane, with the lines of the receipt's `tool.provenance` that
  start with `- artifact reference `, which the word `artifact-rows` printed
  into `pins.txt` ahead of the build. It credits three states. In the
  first the envelope holds the member, the member is the SHA-256 the receipt
  binds for the rows, and a QEMU receipt's one such line is the comparison
  line of that digest. In the second, of the QEMU lane alone, the envelope
  holds no member, the receipt binds the rows, and the one such line is the
  line for a reference without `archives_sha256`. In the third the envelope
  holds no member, the receipt binds no rows file and a QEMU receipt holds
  no such line: evidence written before the member. Every other state is
  refused as `unqualified`, a QEMU receipt with two such lines among them.
  An envelope without the member is named unprotected in the second and
  third states: the credit's report carries the member `unprotected` and
  its summary a line of the same words. For the ASan lane the verifier
  reads the lines of `tool.provenance` that start with
  `- measured archives_sha256 `. An ASan receipt with one such line is
  credited only where its envelope holds the member and the line is the
  lane's line of that digest, so a rows file and an envelope's digest that
  are replaced together behind the lane's line are refused as `unqualified`;
  a receipt with two such lines is refused as well. An ASan receipt without
  such a line, as each one written before the lane wrote the line, keeps
  the reading of the first and third states. The envelope writer and the
  word `artifact-rows` each read the artifact reference as a regular file
  of at most 2^30 bytes. The provisioned initrd holds the guest's init as
  `/init`, and the lane appends the library test executable at
  `usr/lib/kestrike/kestrike-tests`. The guest's init receives the
  `KESTRIKE_GUEST_*` inputs and the case's exact ID
  (`KESTRIKE_GUEST_TEST_ID`) on the kernel command line, prints
  `guest-binder: ready <facts>` once the guest can run the case, runs the case
  as root by exact ID among the ignored cases with
  `--test-threads=1 --nocapture`, prints `guest-binder: exit <code>` and powers
  the guest off; a well-formed `<code>` is an optional `-` and one to three
  ASCII digits (`EXIT_CODE` of `crates/kestrike-tools/src/guest_binder/console.rs`).
  The receipt verifier requires `kernel=`, `modules=` and `iommu=` among the
  ready facts. The binder's deadlines, grace and outcomes stand in
  `crates/kestrike-tools/src/guest_binder/supervise.rs` and
  `crates/kestrike-tools/src/guest_binder/outcome.rs`.
  `verification/qemu/measurement.json` holds the larger reading of each figure
  from two KVM measurements with a guest of two CPUs, 2048 MiB, and a 64 MiB
  backing file; the envelope and receipt reject other guest settings. The first
  is of 17 October 2026 on the two heavy registrations, under their 4-CPU,
  12 GiB quota: 2.341 s to the handshake. The second is of 28 December 2026 at
  `7db7af9b66`, by hand on an x86-64 host of 96 CPUs and 386,550 MiB that the
  record names `hand-x86-64`, with inputs made as
  [the recipe](#the-guest-inputs-of-the-qemu-lane) states: three runs of 5.1 to
  5.5 s in a scope of that quota, at a peak of 1,443 MiB, behind a build that had
  the host's whole memory, which is the record's `memory_mib`, and peaked at
  15,235 MiB in one process. Before changing guest inputs, accelerator, or
  runner capacity, re-measure under the intended quota. Deadlines are at
  least four (handshake) and ten (run) times the measured seconds, rounded up
  to whole minutes, at most 60 minutes each, with the handshake at most the
  run deadline. After its binder checks the guest case runs each member of the
  QEMU inventory's `namespace_cases` by exact ID in a child process, and the
  guest judge and receipt require every member once. The run deadline also
  covers, for each member, its `deadline_seconds` and the inventory's
  `member_drain_seconds`, the longest the member's two output pipes hold the
  guest case after the member ends. The guest needs a Linux 5.14 or later
  kernel, an `ip` of iproute2 6.2.0 or newer as the first `ip` of
  `/usr/sbin`, `/usr/bin`, `/sbin` and `/bin`, searched in that order, which
  prints the kernel's own message for a request the kernel refuses, as
  `Error: Proxy neighbour entry not found.` for an absent proxy entry, which
  its version line does not show, with
  the `ip` on `PATH` printing the same version line, `unshare`, `mount`,
  `umount`, the dummy and veth link
  types, IPv6 with policy routing, and user, network and mount
  namespaces; a guest without them fails the lane. Each namespace child
  also mounts a tmpfs of its own at `/run`, where a replay's route-step
  lock lies, so the guest's kernel takes a tmpfs mount inside a user
  namespace. The binder refuses an
  older `ip`, a bind of an ENI with `Eni(Unverifiable("version"))` ahead of
  its first capture and a release that restores an ENI at its `network` step
  ahead of its first driver write. The guest campaign of
  `bind::network_tests` reads `ip -V` through the binder's runner ahead of
  its first namespace case, fails where the binder would refuse the line,
  prints `guest-binder: ip version <line>`, and fails where the `ip` on its
  `PATH` prints another line, so the lane's console shows the version of the
  tool a capture starts. The cases of the workspace lane are scripted and
  run no `ip`, but for
  `bind::proxy_lookup_tests::the_host_s_own_ip_tells_a_not_found_from_a_device_the_host_lacks`,
  which runs the first `ip` of those four directories where a bind admits its
  version, it prints the kernel's message for an absent entry, no proxy entry
  of 198.51.100.1 or 198.51.100.2 stands on `lo` or on no device and no device
  is named `ks-no-device`, and runs no body on any other host; the read of
  the tool below 6.10.0 rests on the upstream
  source at the tags `v6.1.0`, `v6.2.0` and `v6.10.0` and on the reader's
  refusals, and no distribution's package was read. A measured run over 360
  seconds needs a separately reviewed
  harness-bound change. The lane step holds two 15-minute listings, the
  15-minute build, and the guest deadline plus one minute; the job adds the
  toolchain step and ten minutes of margin.
- The Quint lane checks `quint/session.qnt`, `quint/detect.qnt`,
  `quint/route.qnt`, `quint/tenure.qnt`, `quint/prefix.qnt`,
  `quint/coverage.qnt`, `quint/capture.qnt`, `quint/preserve.qnt`,
  `quint/suffix.qnt`, `quint/saturation.qnt`, `quint/keyops.qnt`,
  `quint/binder.qnt`, `quint/creation.qnt`, `quint/standbys.qnt`,
  `quint/loss.qnt` and the composed projections of
  `quint/joins.qnt` with the tools that `verification/quint/expected.json`
  pins. Its Node.js is one archive for x86-64 and one for AArch64, and its JDK
  is the x86-64 one, so this lane runs on x86-64 alone, while `long-run`, which
  starts Quint without the JDK, runs on both. The lane compares the cached JDK, Node.js, Apalache and `node_modules`
  trees with their digests there ahead of its first start of one of them,
  installs the four anew where one differs, and compares them again behind
  the install. It first fails where the cache entry's name is not 12 lowercase
  hexadecimal digits of each of the five declared digests, or where the declared
  Apalache version gives no one directory name. The fetch takes no credential;
  a failure ahead of the end of that install names the tree that differed. A
  process that rewrites the cache behind a comparison is outside it; the
  identity step digests the trees once more ahead of the models, and the judge
  holds that record to the declaration.
  The lane then compares the `tlc` lane's cached JDK and TLA+ tools jar with
  `verification/tlc/expected.json`, as that lane does, and gives the jar to the
  runner as `TLA_TOOLS_JAR`, which starts each case with a temporal property
  under it ([quint/README.md](../../quint/README.md)). Where that cache entry is
  absent or differs, its install takes `GH_TOKEN`. The step's output is the
  evidence's `tlctools.txt`. The identity record does not name the jar: the
  result of each temporal case holds the digest of the run's own copy, and its
  `quint.log` the line in which the jar's TLC names its version. The judge holds
  both to the declaration. The copy stands in the run's output, and the receipt
  binds `verification/tlc/expected.json`.
  `bash scripts/tool.sh quint-check` runs all families through the
  Rust runner. Ahead of it a single run and the first shard start
  `quint-check compiled`, which makes the TLA+ texts that Quint wrote under
  `tla/` again and ends that run or shard ahead of its models where one differs, as
  [the Quint guide](../../quint/README.md#tla-texts-of-the-two-modules) states;
  no receipt holds that step. The launcher builds the runner within the lane's deadline.
  The tool `judge-quint` judges recorded runs and joined shards against the
  Rust case declarations. The workspace suite runs the listing and replay
  tests. Schedule and dispatch split every declared case
  between two jobs on the Linux heavy registrations and preserve each case's
  worker count. In each job the lane step gives the runner a 600-minute
  deadline inside the step's own 640-minute limit, and the job's limit is 665
  minutes. The Quint judge credits
  one receipt only after rechecking both raw artifacts from that attempt.
  The `quint` job runs after every shard result except a skip, so a shard
  that failed a case or passed its deadline yields the lane's refused
  receipt from the evidence it uploaded. A refused judgment uploads the raw
  shards it read as `quint-refused-RUN-ATTEMPT`, kept 90 days. The two
  shards share a VM: each TLC case claims its server port by holding the UDP
  socket of the same number, and a runner that finds the number claimed
  draws another port.
  Outside GitHub the two shards and their join run under a host run, whose
  name `bash scripts/tool.sh judge-quint host-run` mints and `QUINT_HOST_RUN`
  holds in the place of GitHub's run and attempt:
  `bash scripts/rust-lane.sh quint 0`, `bash scripts/rust-lane.sh quint 1`
  and `bash scripts/rust-lane.sh quint join`, as
  [the Quint guide](../../quint/README.md) lays out. The judge refuses a
  join of one host shard and one GitHub shard, a host run's name in a CI
  variable and a number in the host variable. A host join's receipt credits
  at `verify-receipts credit --job quint --receipt` and in the
  acceptance and readiness judges, as an unsharded host run's does; the
  workflow's aggregate credits a receipt of the workflow's run alone.
  The deadline comes from two runs of both shards beside each other at
  `b047608e677d`, with 1,511 cases in shard 0 and 1,542 in shard 1, each on
  an x86-64 host of its own. On 64 cores with one thread each (AMD EPYC
  9R45) the shards took 272 and 271 minutes. On 16 cores with two threads
  each (an m7i.8xlarge) both met the former 360-minute deadline with no
  failed case and 34 and 11 cases left, which are about 3 minutes and
  1 minute of work there by the seconds of the first host.
  The registry of 3,870 cases at `a856559db33e` ran whole on 30 December 2026,
  both shards beside each other on one host of 64 cores with one thread each
  (AMD EPYC 9R45), on two such hosts. Shard 0, with 1,934 cases, took 447 and
  440 minutes, 26,700 case-seconds on the first host. Shard 1, with 1,936,
  took 412 and 410 minutes, 24,452 case-seconds. The longer one ends at 75
  percent of the deadline. The 16-core host took 360 minutes for 270 of the
  64-core host at `b047608e677d`, and by that ratio the longer shard comes to
  about 595 minutes there, 99 percent of the deadline. That figure is reckoned:
  it takes the minutes of a host that two shards share for those of a host of
  its own, and no shard of this registry has run on 16 cores. A registry with
  more cases passes the deadline on that host by the same reckoning.
  The original deadline was about twice the 186 minutes the 508 cases of
  that measurement took with eight workers on a
  128-core AMD EPYC 9R14 workstation. Cases added since are outside that
  measurement, among them the 24 join cases, which took 544 seconds at eight
  workers on a shared development workstation, the 53 binder cases, which
  took 365 seconds at eight workers on a shared 128-core development host,
  the 14 binder cases of `RollbackOnlyMoved` and `UnlinkOnlyAfterRestores`,
  which took 140 seconds at eight workers on a shared 192-CPU development
  host,
  the 38 creation cases that check the model, which took 397 seconds at eight
  workers on a shared
  64-core arm64 development host under Quint 0.33.0 and Apalache 0.62.1 with
  that host's Node.js and JDK, the 216 standbys cases, with the attach end in
  their scheduler, 215 of which took 3,222 case-seconds at eight workers
  (the model-host-headroom-loop plan assumed 20 minutes and about 75 cases) on a 16-vCPU Graviton4 host
  with nothing else running, under Quint 0.33.0 and Apalache 0.62.1 with
  that host's aarch64 builds of Temurin 21.0.12.1 and Node.js v24.22.3, the
  230 tenure cases with the admitted-set poll and the reclaim schedule,
  which took 9,545 case-seconds at six workers in two parallel runs on that
  host under its earlier Node.js v24.22.0 build and otherwise those builds,
  1,399 of them in the 85 cases of the reclaim schedule, the 30 tenure cases
  that an audit of that model's checks added, which took 264 case-seconds
  there, the 312 tenure
  cases with the restart's lineage arm and model-attachment-authority-ended's poll withdrawal, whose
  280 cases before that withdrawal took 12,613 case-seconds on that host
  under those builds, the 49 free-scheduler cases at seven workers two at a
  time and the rest at three workers five at a time, 489 of them in the 20
  arm cases then registered and measured, before the arm's later merges
  and review registered more, and 132 of whose 134 cases from
  `reclaimInit` took 2,409
  case-seconds after model-attachment-authority-ended's review fixes at three workers four at a time
  on that host under those builds with Node.js v24.22.3,
  the 384 tenure cases with the handoff schedule, whose 365 cases before
  model-attachment-authority-ended's review fixes took 14,481 case-seconds on that host under those
  builds with Node.js v24.22.3, the 48 free-scheduler cases at seven
  workers two at a time and the rest at three workers, and whose 325 cases
  outside the free scheduler took 9,219 case-seconds after those fixes,
  the 199 from `reclaimInit` at three workers four at a time and the rest
  at three workers five at a time, 1,425 of them in the 67 handoff cases,
  whose five cases of a transfer to a target whose attach ended took
  30 to 31 case-seconds in each of three runs, one case at a time, on such
  a host under those builds, and whose six cases that the review fixes of
  model-attachment-authority-ended and the activate-record-named-owner change added took 40 case-seconds there, one case at a time
  beside other checks,
  the 98 suffix cases with the planned exit, which took 1,185 case-seconds
  at three workers five at a time on that host under that JDK and Node.js
  v24.22.3, 237 of them in the 22 drain cases, the 24 join cases, which keep
  their state counts with that exit and took 985 case-seconds in that run,
  the cold fallback's cases, which those runs do not hold: 22 suffix cases,
  13 preserve cases and 2 join cases, which bring those families to 120, 95
  and 26 cases and have no measurement here, and the watermark family at its
  133 recorded cases, which took 1,279 case-seconds at four workers six cases at a
  time on a 32-vCPU Graviton4 (Neoverse V2) host of its own under Quint
  0.33.0 and Apalache 0.62.1 with the 32-vCPU host's aarch64 builds of
  Node.js v24.22.3 and Temurin 21.0.12.1, `watermark-safety` 57 seconds
  there for 3,659,341 distinct states, where the entries behind this one
  name the 16-vCPU host again as that host, and 17 of the 18 watermark cases of
  `added_cases.json`, which that run does not hold and which took 97
  case-seconds, 5 to 9 each, in one run of 150 of the family's cases at eight
  workers one case at a time on such a 32-vCPU host under those builds,
  beside other work on the host, a run whose 1,075 case-seconds are the 97
  and the 978 that the 133 recorded cases took in it, each a sum of
  case-seconds on a development host and no shard's elapsed time, and the
  eighteenth, which took 5 case-seconds in one run of eight of the family's
  cases on such a host under those builds,
  the 225 standbys
  cases with the planned transfer, model-attachment-authority-ended's storm instance and its review
  fixes, each case's instance pruned to what the case reaches, which took
  4,324 case-seconds at seven workers two at a time on that host under
  those builds with Node.js v24.22.3, `standbys-cross-safety` 322 seconds
  for 9,234,583 distinct states,
  the 18 standbys reach cases of a planned transfer past a root's prefix,
  which took 187 case-seconds at four workers four at a time on that host
  under those builds,
  the 251 standbys cases that check the model whose end writes the shard
  record back, which took 4,869 case-seconds at eight workers, two at a time,
  on a 32-vCPU Graviton4 (Neoverse V2) host under Quint 0.33.0, Apalache 0.62.1
  and that host's aarch64 builds of Temurin 21.0.12.1 and Node.js v24.22.3,
  beside the same 251 cases of the model before that write-back, which ran at
  once with them in the same way and took 4,734, one run of each,
  the three standbys cases of the fresh contender's order, which took 22
  case-seconds one case at a time on that host under those builds with
  Node.js v24.22.3, beside other checks,
  the nine tenure cases of the lineage arm's Register condition, which took
  64 case-seconds one case at a time at eight workers on an 8-vCPU
  Graviton4 (Neoverse V2) host under Quint 0.33.0 and Apalache 0.62.1 with
  that host's aarch64 builds of Node.js v24.22.3 and Temurin 21.0.12.1,
  the 500 tenure cases whose takeover fences every host other than the
  successor, which took 21,254 case-seconds at five workers, three at a time,
  on a 32-vCPU Graviton4 (Neoverse V2) host under Quint 0.33.0, Apalache
  0.62.1 and that host's aarch64 builds of Temurin 21.0.12.1 and Node.js
  v24.22.3, beside the 493 cases of the model that fenced the owner alone,
  which ran at once with them in the same way and took 17,648, one run of
  each: 6,425 against 3,607 of them in the takeover schedule's twelve
  searches, which grew from 6,392,813 to 8,381,889 distinct states, and 7,920
  against 7,913 in the seventeen free-scheduler searches, whose state counts
  stand, each of those within 3.2 percent of its twin; thirty workers on
  those 32 vCPUs stretch every search, and `tenure-safety` took 1,056 seconds
  of its 1,100-second case deadline there, against 701 with 24 workers busy,
  the 499 TLC cases of the tenure family over the model with the resume of a
  first acquisition, which took 19,985 case-seconds at six workers, five at
  a time, in one run on that host under those builds, with the restart
  schedule's six searches at 6,327,461 distinct states and the takeover
  schedule's twelve at 8,397,440, and `tenure-safety` at 913 seconds,
  the eighteen tenure cases of that resume, which took 369 case-seconds one
  case at a time beside that run: 130 in the fourteen directed cases at four
  workers and 239 in the three witnesses and the variant
  `tenure-mutant-resume-ignores-page-fence` at eight workers, all four on
  shard 0, the variant taking 164,
  the six tenure cases of a first bump's settlement, which took 44
  case-seconds at eight workers, in a run of the family's 541 TLC cases
  four at a time that took 19,521, on a 32-vCPU Graviton4
  (Neoverse V2) host under those builds, beside builds and tests, and with
  which the restart schedule's six searches stood at 9,827,428 distinct
  states, where the step of a further ask of a throttled bump leaves them at
  9,841,869,
  the two tenure cases that read the takeover fence from the attach entries,
  which took 389 case-seconds one case at a time at eight workers on that
  host under those builds, beside a build: 383 in the search and 6 in its
  control,
  the `creation-replay` and
  `detect-witness-replay` cases, whose tests took 21 and 18 seconds on 16
  cores of a 96-vCPU Graviton4 (Neoverse V2) host under Quint 0.33.0 and
  Node.js v24.22.3, after the build,
  the `standbys-replay` case, whose test regenerated its 93 traces eight
  Quint runs at a time and replayed them in 33.6 to 34.0 seconds in four
  runs on a 16-vCPU Graviton4 (Neoverse V2) host under Quint 0.33.0 and that
  host's aarch64 build of Node.js v24.22.3, after the build, 33.7 to 34.0
  seconds as the case's command with cargo's start in those four runs,
  the 157 loss cases, with the shard a volume record names, the typed
  steps and a first volume that starts provisioned, which took 5,240
  case-seconds in one run at eight workers on an 8-vCPU Graviton4
  (Neoverse V2) host under Quint 0.33.0 and Apalache 0.62.1 with that
  host's aarch64 builds of Node.js v24.22.3 and Temurin 21.0.12.1,
  `loss-safety-init` 398 seconds for 15,488,935 distinct states with the
  host at rest and the cases from `loss-safety-opened` to the directed runs
  beside compiler builds, so the total overstates a run at rest,
  the `loss-replay` case, whose test regenerated its 118 traces eight Quint
  runs at a time and replayed them in 62.51 to 63.64 seconds in three runs
  on that host under Quint 0.33.0 and that host's aarch64 build of Node.js
  v24.22.3, after the build, 62.61 and 63.67 seconds in two of those runs
  as the case with cargo's start,
  the 37 cases of `quint/unfenced.qnt` that the loss family lists, which
  took 423 case-seconds at eight workers one case at a time on a 32-vCPU
  Graviton4 (Neoverse V2) host under Quint 0.33.0 and Apalache 0.62.1 with
  that host's aarch64 builds of Node.js v24.22.3 and Temurin 21.0.12.1,
  `loss-unfenced-safety-replaced` 72 seconds for 4,647,281 distinct states,
  the 59 cases of `quint/succession.qnt` that the loss family lists, which
  took 1,181 case-seconds at eight workers one case at a time on that host
  under the same versions, `loss-succession-safety-flights` 350 seconds for
  29,502,120 distinct states,
  the 12 cases of `quint/overtaken.qnt` that the loss family lists, which
  took 47 case-seconds at eight workers one case at a time on a host of that
  kind under the same versions,
  the 249 searches and runs of the suffix family over the model that holds a
  closed end to what each load took, a refused load to the record it read and a
  journal command to two blocks, both of which a load can leave late, which took
  8,996 case-seconds at eight workers beside other runs on that host under the same
  versions, the two searches that share `safety` 740 and 755 seconds for 5,805,108
  distinct states each. The family has 280 cases since. The 26 of
  `quint/attempt.qnt` took 967 seconds in a run with nothing beside it, 76 of them in
  the nine of a joined write. An earlier run, whose load left one block late at most,
  took 1,943 seconds for the twelve cases of the close of admission, 753 and 746 for
  the two searches that share `closedSafety`, at 21,132,893 distinct states each, and
  473 for `suffix-attempt-safety`, at 8,605,150. Beside them stand
  the 103 cases of the family `displaced` beside its replay, which took 3,973
  case-seconds at eight workers one case at a time on eight CPUs of that host
  under the same versions, beside other searches there,
  `displaced-cleared-no-end` 2,109 seconds for 57,392,069 distinct states and
  `displaced-bad-end` 181 for 4,117,772 on shard 0, `displaced-bad-end-no-end`
  322 for 11,405,686 and `displaced-attempts-no-end` 247 for 5,358,687 on
  shard 1,
  the 19 overlap cases of the configuration `W`, which took 93 case-seconds at
  eight workers one case at a time on that host under the same versions,
  `overlap-W-bound` 7 seconds for 367,190 distinct states,
  the fourteen join cases of the projection `coverage-replacement`, which took
  614 case-seconds at eight workers one case at a time on that host under the
  same versions, `join-coverage-replacement-safety` 449 seconds for 11,265,567
  distinct states,
  the seven join cases of the projection `pass-publication` with the recovery
  clause as it stood ahead of commit `606128696c`, which took 1,055
  case-seconds at eight workers one case at a time on a 16-vCPU Graviton4
  (Neoverse V2) host under the same versions, beside another search there,
  the 121 payload cases, of which 112 took 2,727 case-seconds at eight workers, three
  cases at a time beside builds, on a 32-vCPU share of a Graviton4 host under the
  same versions, `payload-safety` 1,008 seconds for 19,733,651 distinct states and
  `payload-beside-safety` 520 for 10,684,597,
  the 17 cases of `quint/tails.qnt`, which took 313 case-seconds at eight workers,
  three cases at a time beside other runs, on that host, `tails-safety` 181 seconds
  for 4,801,111 distinct states,
  the 58 coverage cases beside their replay, which took 1,535 case-seconds at eight
  workers, two cases at a time beside builds, on that host, each of the seven
  safety searches 152 to 185 seconds for 11,093,232 distinct states,
  the 114 rewrite cases, of which 74 took 1,513 case-seconds at eight workers on eight
  CPUs, one case at a time beside three such runs on the other CPUs of a 32-vCPU
  share of a Graviton4 host under the same versions,
  `rewrite-broad-third-tenure-safety` 465 seconds for 26,869,142 distinct states
  and `rewrite-broad-both-keys-safety` 220 for 13,295,532, and the 40 of a record in
  two commands and of the hit that asked took 631 there, four cases at a time,
  `rewrite-two-commands-fill-safety` 130 for 6,232,836,
  the 118 tail cases, which took 4,116 case-seconds at eight workers on eight CPUs,
  one case at a time beside three such runs on the other CPUs of a 32-vCPU share
  of a Graviton4 host under the same versions,
  `tail-broad-any-role-two-fills-safety` 429 seconds for 8,304,519 distinct states
  and `tail-broad-answered-first-later-version-third-tenure-safety`
  379 for 7,555,557,
  the `tenure-replay` case, whose test regenerated its then 22 traces eight Quint
  runs at a time and replayed them in 21.1 to 21.7 seconds in three runs on an
  8-vCPU aarch64 host under Quint 0.33.0 and that host's aarch64 build of
  Node.js v24.22.3, after the build, 21.2 to 21.8 seconds in two of those
  runs as the case with cargo's start,
  the 19 declared-hold detect cases, which took 87 seconds at eight workers
  on a 96-vCPU Graviton4 (Neoverse V2) host under Quint 0.33.0 and Apalache
  0.62.1 with that host's aarch64 builds of Node.js v24.22.0 and Temurin
  21.0.12.1, where `detect-safety` grew from 412,463 to 6,572,653 distinct
  states and from 8 to 113 seconds,
  the 96 put, identity and settle cases, which took 726 seconds at eight
  workers on a shared 128-core development host, the two `put-beside-`
  cases, which took 5 seconds each there,
  the six settle cases of `supersede`, which took 26 case-seconds at eight
  workers one case at a time on a 32-vCPU share of a Graviton4 host under the
  same versions,
  the twelve window cases of a caller that lends its memory, which took 176
  case-seconds at eight workers one case at a time beside builds on that host
  under the same versions, `window-safety-lent` 108 seconds for 4,428,726
  distinct states,
  the seven window cases of an object of no byte, which took 275 case-seconds
  at eight workers, four cases at a time beside builds, on that host under
  the same versions, `window-safety-empty` 240 seconds for 8,772,982 distinct
  states,
  the thirteen put cases of an upload revoked ahead of its READY and of a
  publication that waits, which took 58 case-seconds at eight workers one case
  at a time on that host under the same versions,
  the twelve keyops cases of the two versions, which took 370 case-seconds at
  eight workers one case at a time beside other searches on that host under
  the same versions, `keyops-safety-versions` 145 seconds for 5,488,898
  distinct states and `keyops-safety-versions-two-units` 137 for 5,285,418,
  the seven coverage cases of a purge by versions, which took 679 case-seconds
  at eight workers, five cases at a time beside a build, on that host under
  the same versions, `coverage-safety-versions` 477 seconds for 10,930,224
  distinct states and `coverage-safety-versions-successor` 154 for 3,388,116,
  and the 207 gate, grace, visit, extent, lookup and escrow cases, which took
  707 seconds at eight workers on an 18-core Apple silicon workstation, under
  macOS builds of Node.js v24.22.0 and the pinned JDK version. The runner has
  completed no run of the suite: in two scheduled
  runs under its quota the 32 cases before `safety` took 0.7 to 0.8 times
  their workstation seconds, and `quint/README.md` records the rate `safety`
  reached there. The lane step holds five ten-minute tool-install deadlines, the
  thirty-minute build of the tools binary, in a single run and the first shard the
  ten-minute comparison of the TLA+ texts, and the run deadline. Each is a stop for a
  command that hangs, and their sum passes the step's limit, which then ends the lane;
  the job adds the toolchain step and
  fifteen minutes. Re-measure on the runner at the lane's first complete run
  and whenever the suite grows, and resize the three limits together. The 407
  cases of the board, mempool, custody, episode, claims, window, watermark,
  allowance, report and parked families, the `settle-run-pressure` and
  `settle-run-replaced` runs and `mutant-step-drops-reboot` took 2,968
  seconds at eight workers on a shared 64-core AArch64 development host,
  under that host's builds of JDK 21 and Node.js 26; no runner measurement
  covers them. Four cases are outside that measurement and took 25 seconds
  at eight workers on a 64-core AArch64 development host under JDK 21 and
  Node.js 26: the `watermark-run-timeout-after-other` run, its reachability
  case, `watermark-uncommitted-timeout-is-unwitnessed` and
  `custody-mutant-FailedRestartReturnsEvery-charged`. The watermark
  family's measurements above cover all 133 of its recorded cases, those among the
  407 and among the four included, so the 1,279 and the 978 are two
  measurements of the same cases and overlap both figures.
- The architecture lanes `isa-x86-64` and `isa-aarch64` require native hosts
  labelled `kestrike-isa-x86-64` and `kestrike-isa-aarch64`. Each lane's
  inventory entry declares its `arch` and the `/proc/cpuinfo` features its
  kernels need; a host short of one fails the lane with every row uncredited.
  The evidence is test-build execution on the lane's host; release-build code
  inspection is a separate claim.
- `.cargo/config.toml` enables LSE atomics for aarch64 builds with
  `-C target-feature=+lse` as `rustflags` and `rustdocflags`. Cargo reads it
  when the build starts inside the repository. For an aarch64 target the
  table takes the place of `build.rustflags`, `build.rustdocflags`,
  `CARGO_BUILD_RUSTFLAGS` and `CARGO_BUILD_RUSTDOCFLAGS`, so other rustc flags
  for such a build go in `RUSTFLAGS` and other rustdoc flags in
  `RUSTDOCFLAGS`, each beside `-C target-feature=+lse`. Without
  `--target` the table also applies to build scripts and proc macros, so every
  aarch64 host that builds in the repository, the arm64 `kestrike-hardware` and
  `kestrike-aarch64-native` registrations included, must report `atomics`: on
  a CPU without LSE such a build can stop with an illegal instruction, and
  neither Cargo nor the crate checks the CPU. kestrike refuses to compile
  for aarch64 without the feature unless the build sets `miri`, `kani`, `loom`
  or `protocol_contract`. A set `RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS`
  replaces the config file's `rustflags`, and a set `RUSTDOCFLAGS` or
  `CARGO_ENCODED_RUSTDOCFLAGS` its `rustdocflags`, so whatever sets one for an
  aarch64 build of kestrike outside those four cfgs carries the flag, as the
  `barriers` and `tag-compare-aarch64` lanes do. The GenMC checker sets
  `RUSTFLAGS` for its own build of the kernels package, which holds no guard,
  so the bitcode it checks is compiled without `lse`. cargo-fuzz sets
  `RUSTFLAGS` for its build and appends the caller's value, and Cargo prefers
  `CARGO_ENCODED_RUSTFLAGS`, even empty, over both, so an aarch64 `cargo fuzz`
  run needs
  `env -u CARGO_ENCODED_RUSTFLAGS RUSTFLAGS="-C target-feature=+lse"`. The
  workflow runs the `fuzz` and `fuzz-smoke` lanes on x64 runners. On an
  aarch64 host the frame step of the two lanes starts `cargo fuzz` with that
  prefix, and their build of the instrumented worker names the host's own
  target and states the flag itself.
  `isa-aarch64`
  requires `atomics` on every processor. The guard checks only that a
  non-exempt aarch64 compilation of kestrike has the feature; it says
  nothing about the flags of a deployed binary built outside the repository.
- The `fuzz` and `fuzz-smoke` lanes build the instrumented worker, a release
  build of the `sim_worker` test target, at 16 codegen units and with
  link-time optimization off (`CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16` and
  `CARGO_PROFILE_RELEASE_LTO=false`, which the lane sets on that build and
  names in `pins.txt`), while the release profile builds one unit and sets
  `lto = "fat"`.
  The target holds Kestrike's module tree, the worker ships nowhere,
  and `fuzz-smoke` builds it on a runner whose step ends at 12288 MiB, so the
  build keeps the form it had before the profile named either.
- The tag comparison inspection lanes, `tag-compare-x86-64` and
  `tag-compare-aarch64` (`bash scripts/tool.sh scan-tag-compare`), stay pending
  (`if: false && ...` and `PENDING_JOBS`) until the security and build owner
  confirms the inspected artifact and procedure on the pull request. The
  inspected artifact is the library test executable of a release build at
  16 codegen units and with link-time optimization off
  (`CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16` and
  `CARGO_PROFILE_RELEASE_LTO=false`, which the lane
  sets and its build identity records), while the release profile that ships
  builds one unit and sets `lto = "fat"`: at one unit the compiler of the
  library test target does not fit a build runner's memory.
  Activation replaces each `if:` with the heavy jobs' condition and moves both
  to `HEAVY_JOBS`; their summaries also report no coverage credit while pending.
- Quarantine runs after preflight, independent of the workspace, as a
  diagnostic outside the gate. The FIS controller's process cases run in the
  job `fis-controller` outside the gate, on the schedule and on dispatch
  alone, as
  `cargo test --locked -p kestrike-tools --test tools -- --ignored fis_controller::`
  with the workspace lane's profile values, and the job fails where that
  filter passes no case. A pull request that changes the controller has its
  author run that command without `--locked` on a Linux checkout under the pinned stable
  toolchain (`STABLE` of the workflow's `env` block), with the host's
  `git` at `/usr/bin`, and see a nonzero count of passed cases.

The Rust gate requires every selected lane except the advisory ASan lane to
succeed and checks that unselected heavy lanes are skipped on pull requests and
pushes. It runs after failed dependencies, but a cancelled pull-request run does
not queue a gate job. A cancelled pull-request run provides
no passing gate or successful receipt aggregation: its gate job is skipped.
GitHub reports a skipped job as a successful required status check, so the
merge rule in [Concurrency](#concurrency) reads the run's conclusion, and a
branch rule that required only the gate check would admit a cancelled run.
Scheduled and manual runs retain their
advisory ASan cancellation rule. While no online runner carries an enabled
lane's label, the job stays queued, the gate stays unsuccessful, and the run stays open until GitHub ends
it after a day; `hardware.yml` cannot start and the next scheduled run waits
behind it. A manual run confirms that a new registration takes jobs.

### The guest inputs of the QEMU lane

The four inputs that `/etc/kestrike/guest-inputs.env` names are made from public
packages and one install of this repository's `install.sh`. A guest made so ran
the lane's case at `main`'s commit `b047608e67`: on 28 December 2026 the tool
`guest-binder` reported `qualified pass` in three of three runs, 59.6 to 60.3 s
each, with QEMU 11.0.0 and the kernel 6.1.190-237.446 of Amazon Linux 2023. Those
runs were under `tcg` on an aarch64 host, with a test executable cross-compiled for
x86-64, so they show the inputs and are no run of the lane.

1. Fetch the guest's packages and its kernel. The commands need no root. On a host
   of another machine give `dnf` the option `--forcearch x86_64`. The guest's
   kernel leaves `CONFIG_IOMMUFD` unset, as the bind requires
   (`check_wc_kernel` of `crates/kestrike/src/bind/wc.rs`), and holds its modules
   uncompressed: the package `kernel`, version 6.1, does both.

   ```sh
   export guest=$HOME/guest; mkdir -p "$guest"/{packages,kernel}
   dnf download --resolve --alldeps --setopt=install_weak_deps=False --destdir "$guest/packages" \
     bash coreutils util-linux iproute kmod glibc openssl-libs numactl-libs libuuid libaio libgcc libstdc++ zlib filesystem
   dnf download --destdir "$guest" kernel
   rpm2cpio "$guest"/kernel-6.1.*.rpm | (cd "$guest/kernel" && cpio -idm --quiet)
   ```

2. Write the guest's init as `$guest/init`. The kernel hands it each
   `KESTRIKE_GUEST_*` word of the command line in its environment.

   ```sh
   cat > "$guest/init" <<'END'
   #!/bin/bash
   export PATH=/usr/bin:/usr/sbin HOME=/root LC_ALL=C
   mount -t proc proc /proc; mount -t sysfs sysfs /sys; mount -t devtmpfs devtmpfs /dev
   mount -t tmpfs -o mode=755 tmpfs /run; mount -t tmpfs -o mode=1777 tmpfs /tmp
   for module in irqbypass vfio vfio_virqfd vfio_iommu_type1 vfio-pci-core vfio-pci dummy veth; do
     insmod "/lib/modules/$(uname -r)/$module.ko"
   done
   for _ in {1..100}; do [ ! -b /dev/nvme0n1 ] || break; sleep 0.1; done
   groups=(/sys/kernel/iommu_groups/[0-9]*)
   echo "guest-binder: ready kernel=$(uname -r) modules=$(cut -d' ' -f1 /proc/modules | sort | paste -sd,) iommu=${#groups[@]}"
   cd /root
   /usr/lib/kestrike/kestrike-tests --ignored --exact "$KESTRIKE_GUEST_TEST_ID" --test-threads=1 --nocapture
   echo "guest-binder: exit $?"
   stty -echo <&1; sleep 1
   echo 1 > /proc/sys/kernel/sysrq; echo o > /proc/sysrq-trigger; sleep 30
   END
   ```

   The line ahead of the power-off holds the exit line whole on the console:
   `stty` sets the console's mode once its output has gone out, and the second
   covers a console that refuses the call. Without that line the kernel's
   power-off message fell into the exit line in two of three runs on one
   x86-64 host, and the lane ended red on a guest case that passed. With it
   the lane ended at 0 in three of three runs there, at `a856559db33e`. The
   runs of 28 December above were of an init without it.

3. Make the kernel image and the initrd. The initrd holds the packages, the
   modules, the kernel's configuration under `/boot` and the write-combining
   manifest that `KESTRIKE_GUEST_WC_MANIFEST` names, whose `kernel`,
   `config_sha256` and `module` lines are taken from those files. The user
   namespace gives the archive's files to root.

   ```sh
   export modules=$(echo "$guest"/kernel/lib/modules/*); export release=${modules##*/}
   install -m 0644 "$modules/vmlinuz" "$guest/vmlinuz"
   unshare --user --map-root-user bash -eu > "$guest/initrd.img" <<'END'
   root=$(mktemp -d "$guest/root.XXXXXX"); held=$root/lib/modules/$release
   for package in "$guest"/packages/filesystem-*.rpm "$guest"/packages/*.rpm; do
     rpm2cpio "$package" | (cd "$root" && cpio -idmu --quiet)
   done
   rm -rf "$root"/usr/share/{doc,man,info,locale} "$root"/usr/lib*/python3*
   mkdir -p "$held" "$root"/{proc,sys,dev,run,tmp,etc/kestrike}; chmod 0755 "$root"
   for module in irqbypass vfio vfio_virqfd vfio_iommu_type1 vfio-pci-core vfio-pci dummy veth; do
     install -m 0644 "$(find "$modules/kernel" -name "$module.ko")" "$held/"
   done
   install -m 0644 "$modules/config" "$root/boot/config-$release"
   install -m 0755 "$guest/init" "$root/init"
   digest() { sha256sum < "$1" | cut -c1-64; }
   { echo "kernel=$release"; echo "config_sha256=$(digest "$modules/config")"; echo "patch=distribution"
     for name in vfio vfio_pci_core vfio_pci; do
       file=$held/${name//_/-}.ko
       echo "module=$name:/usr${file#"$root"}:$(digest "$file"):$(tr '\0' '\n' < "$file" | sed -n '/^srcversion=/{s///p;q}')"
     done; } > "$root/etc/kestrike/wc-manifest.json"
   (cd "$root" && find . | LC_ALL=C sort | cpio --quiet -o -H newc --reproducible -R 0:0) | gzip -1n
   rm -rf "$root"
   END
   ```

4. Where the hardware build's program has published no artifact reference, write
   one from the portable install that this checkout's `install.sh build` made.
   Such a reference states that install and no build outside the checkout.

   ```sh
   install=/opt/spdk-v25.05.1-x86-64-v2 name=x86_64-unknown-linux-gnu-x86-64-v2
   generated=crates/spdk-sys/src/generated; record=$generated/installs/$name; mkdir -p "$guest/measure"
   crates/spdk-sys/native/install.sh measure "$install/lib" "$install/include" "$guest/measure" > /dev/null
   digest() { sha256sum < "$1" | cut -c1-64; }
   jq -n --arg install "$install" --arg generated "$name" --arg header "$(sed -n 's/^Header digest: //p' "$record")" \
     --arg generator "$(sed -n 's|^// Generator digest: ||p' "$generated/outputs/$(sed -n 's/^Output: //p' "$record")/bindings.rs")" \
     --arg archives "$(digest "$guest/measure/native-archives.txt")" --arg rows "$(digest "$guest/measure/native-archive-rows.txt")" \
     '{target: "x86_64-unknown-linux-gnu", rustflags: "-Ctarget-cpu=x86-64-v2", generated: $generated, header_digest: $header,
       generator_digest: $generator, archives: $archives, archives_sha256: $rows, install: $install, source: "install.sh build"}' \
     > "$guest/artifact-reference.json"
   ```

5. Write the inputs file. `KESTRIKE_GUEST_ACCEL` is `kvm` where the lane's account
   can open `/dev/kvm`, and `tcg` elsewhere.

   ```sh
   printf 'KESTRIKE_GUEST_%s\n' "QEMU=$(command -v qemu-system-x86_64)" "KERNEL=$guest/vmlinuz" \
     "INITRD=$guest/initrd.img" "ARTIFACT=$guest/artifact-reference.json" "ACCEL=kvm" > "$guest/guest-inputs.env"
   ```

6. Measure before the lane can credit a run with new inputs. The envelope refuses a
   host whose machine, accelerator or `RUNNER_NAME` is another than those of
   `verification/qemu/measurement.json`. It compares no digest of the kernel or
   the initrd with a measured one and no memory cap of the runner, so it takes a
   listed host whose inputs or cap changed: the new measurement there is the
   operator's rule. The record's build peak was read on a host with no cap
   and does not show that the build fits a runner's 12 GiB. A lane started on a host that
   the envelope refuses builds the
   test executable, writes the combined `evidence/guest-initrd.img` and then ends
   at the envelope, so take the record's seconds and memory from runs of the lane's
   `guest-binder` command over that initrd, under the runner's quota of four CPUs
   and 12 GiB, and land the record ahead of the run that is to be credited.
   The verb `credit` credits a CI run of this lane alone: it refuses, as
   `unqualified`, a receipt with no `GITHUB_RUN_ID` and `GITHUB_RUN_ATTEMPT`
   (`crates/kestrike-tools/src/verify_receipts/envelope.rs`), so a run by hand
   shows that the lane passes and leaves its three records uncredited.

### The Kani subject list

The check of the cases under `crates/kestrike-tools/tests/kani_subjects/`
returns how the Kani subject list's text departs from its form and from the
tree, none at a pass.

Form. One JSON object, written as `json.dumps(value, indent=1)` and one
newline. Its member `harnesses` maps each harness file to its row, the files
that the rule below names from that file's text; a member `by_hand` behind it,
where the list holds a hand row, keeps in the same form the rows a maintainer
writes for what the rule leaves out: the file that defines a type a module
re-exports by `pub use`, the file of an item a macro generates, and the file
of each path and import that a refusal a hand row answers names, as stated
below, each left out where it is the row's own harness file. Each key and each
path is one string, the file's whole path from the repository's root, a file
at the root as `./name`. Keys stand in the order of their paths with a leading
`./` dropped, and each row is sorted as Python sorts its written strings, each
path once. A harness file whose text names no file keeps its key with an empty
row.

Keys. The harness files are the tracked files named `*.rs` with a line that
fits the harness pattern, the regular expression
`#\[(cfg_attr\(kani, *)?kani(::)proof`, read as text, so a line of a comment
or a string literal counts; the check's tracked files are the files Git's
index tracks.

The rule. The code of a text is that text with its comments, strings and
character literals blanked. R1, the text read: a harness file named
`*_kani.rs` is read whole, and any other from its `mod verification { ... }`
blocks alone (`r#verification` among them), or whole where it has none. A
block runs from the word `mod` to its closing brace, the braces of its code
counted and comments allowed between the name and the brace, or to the file's
end where none closes it. A harness file with no `src/` directory in its path
names only the files its read text includes. R2, the paths: (a) each `use`
declaration of the text, from the whole word `use` to its `;`, its tree
expanded into full paths, `x as y` read as `x`, a glob `*` and a `self` inside
braces segments like a name; (b) each path of the text that begins with the
whole word `crate`, `super` or `self` and goes on with one or more `::`
segments of word characters; (c) for each module `x` the code declares by `mod
x;`, `self::x` and each path of the text that begins with `x` spelt exactly as
the declaration spells it, an `r#` ahead of it included, read as
`self::x::...`; (d) each file the code takes in by `include!`, `include_str!`
or `include_bytes!` whose first argument is a plain string literal, from `"`
to `"` with no backslash, the literal read from the harness file's directory,
whatever the file's type. Any other path names nothing. A path that R2 takes
reads `r#x` as `x` where R3 and R4 place it. R3, the module path: `<src>` is
the last `src/` directory of the path, and the file's module M its path below
`<src>` without `.rs`, a final `/mod` dropped, `/` read as `::`; `lib.rs` and
`main.rs` are the empty module. `crate::p` is `p`. In a block's text `self::p`
is `M::verification::p`, one `super` is M and each further one a module up. In
a file read whole `self::p` is `M::p`, and a run of n `super` is read n
modules up from M and n-1 up, both taken. A `self` directly ahead of `super`
adds nothing. A reading climbs at most as many modules as M has segments, or
one where M is empty; a reading that would climb further names nothing. R4,
the files: the longest leading part of the module path, from all its segments
down to none, that has a tracked file, `<src>/a/b.rs`, else
`<src>/a/b/mod.rs`, and with no segment each of `<src>/lib.rs` and
`<src>/main.rs` that exists, ends the search. A file found other than the
harness file is named and, where exactly one segment is left over and the part
holds two or more, so is every tracked `.rs` file below the directory
`<src>/a/b/`, at every depth. R5, left out: the harness file, and each file of
R4 whose module path ends in `_tests`, holds a segment ending in `_tests`
ahead of a further one, or is `tests` or ends in `::tests`. A file of R2 (d)
stays whatever its module path, unless it is the harness file itself. R6, a
nested root: where a directory at or above the harness file and below `<src>`
holds a `lib.rs` or `main.rs`, each path is also read from the nearest such
directory, M being the path below it, and the row holds what either reading
names. A row is the rule's reading of the text, which can differ from what
Rust resolves: the two readings of a `super` run can name a file the harness
does not reach, `lib.rs` among them, and a file the harness reaches can stand
in no row, as the module tree that `crates/kestrike/src/lib.rs` includes does
at this list's writing. Such rows stand, and a change to a file that stands in
no row can still affect a harness. The rule reads no `#[path]` attribute: a
module it declares is read at its default place. The list's program, which the
maintainers hold outside this repository, applies the rule and writes no list
where it cannot place a construct. Where the program is out of reach, an
editor applies the rule by hand and brings each construct of the refusals
below, and each `#[path]` on a harness file's module or on a module its read
text declares in code, to the maintainers. One `#[path]` is settled:
`crates/kestrike-tools/src/rust_text.rs` declares its test module at
`rust_text_tests.rs`, that harness file is read as text at its own path, and
its row stands. The refusals, each read from the code: a path that a read with
blanks around `::` finds and the text's read lacks; a `mod` item whose name it
does not take or with no file at its place; an include it does not place, one
whose first argument is a raw string or holds a backslash among them, that
argument read from the text itself, since the code holds a literal blanked; in
a harness file with no `src/` directory, a path that begins with `crate`,
`super`, `self` or a declared module, or a `mod x;`; a path that begins with
the name of a package or a target, which a line of a tracked `Cargo.toml` that
begins `name =` gives (`-` read as `_`), a module the harness file declares
excepted; and, inside a `.rs` file that the read text includes, `crate`,
`super`, `self` or such a name with `::` behind it, blanks allowed before the
`::`, a `mod x;` item or an include. One more is read from the raw text, a
line at a time: a tracked `.rs` file with a line that holds `kani::proof`,
blanks allowed around `::` on that line, and with no line that the harness
pattern fits. The census applies this one refusal too and refuses such a file
by its name; a file that names `kani::proof` in a comment or a string alone
and holds no harness is refused with it, and that text is reworded. A proof
attribute with a comment or a line break between `kani` and `::proof` fits
neither read, so its file is a key only where another of its lines fits the
harness pattern; a proof file spells its attribute on one line as the harness
pattern reads it. The refusals of a package's name and of an import inside an
included file pass where `by_hand` holds a row for the harness, whatever paths
that row holds, and the maintainer who writes the row names in it the file of
each such path and import; a row of either table leaves out its own harness
file, the hand row included; every other refusal stands whatever `by_hand`
holds, and the check checks none of them.

Faults, each a sentence: the text is no JSON, a UTF-8 byte order mark
included, or no object of `harnesses` and an optional `by_hand` each mapping
strings to lists of strings; a harness file is no key; a key is no harness
file; a row's path is no tracked file; a row holds its own key; the text
differs from its value written in the form. A string that holds more than a
path, or a path spelt other than the form spells it, is no harness file or no
tracked file. The faults hold the list's structure and form, not each row's
reading.

### The writes that the pinned CBMC loses

CBMC 6.11.0, which Kani 0.68.0 brings, drops three forms of write before its
solver starts. The array then holds its old value behind the write, so a
false assertion passes, and an `assume` of the new value removes each execution
that lost the write. In the table a free index or length is one that CBMC
does not hold as a constant, such as a `kani::any()` value, and `a` is a local
array. A harness writes the form of the third column.

| Form | What is lost | Sound form | Upstream state on 2026-12-26 |
| --- | --- | --- | --- |
| A slice of a fixed row above row 0, written at a free index, where the elements are one byte wide: `let r = &mut a[1][..]; r[i] = 1;`, or `&mut a[1]` passed to a function that takes `&mut [u8]` | The write | The row written by index and sliced nowhere: `let r = &mut a[1]; r[i] = 1;`. The rows in a `Box`, a `Vec` or a struct's field | Open: the report "Unsound optimization of pointer dereferencing" names the function at fault on another case. No repair is known |
| An inner array at a free outer index plus a fixed offset above 0, borrowed, then written at index 0, or at a free index through a slice: `let r = &mut a[o].b; r[0] = 1;` where `b` does not start its struct, `&mut a[o][1][..]` or `&mut a[1][o][..]` | The write, where the free outer index is above 0 | The outer element borrowed and the inner array written by index: `let r = &mut a[o]; r.b[0] = 1;`. The outer array in a `Box` or a `Vec` | Open: the report "Write through a pointer into a member array of a symbolically indexed struct element is lost (unsound)", with a draft repair |
| `copy_from_slice`, `copy_within` or a `fill` of bytes over a free length, `a[..n]` and `a[i..i + 2]` among them, where the elements of `a` are wider than a byte, as a row or a struct is | The write to the last element of `a` that it reaches: all of it where it reaches one | A fixed length: `a[i..][..2].copy_from_slice(&v)`. A loop over the elements. The array in a `Box`, a `Vec` or a field of a struct that is no array element | Repaired on the development branch by commit `d3af488efe80` of 2026-12-14, in no release |

A harness over a new write of one of these forms asserts that the last element
written reads its new value, and keeps that assertion, which fails where the
write is lost. Three things would let it pass over a lost write: an `assume` of
the new value ahead of it, an element that held that value before, and in the
second form an outer index held at 0. So the harness assumes no new value
ahead of the assertion, writes a value that can differ from the old one, and
leaves the outer index free in the second form.

At commit
`ee71f3e827a326ee03dd28fe56799a175106bfc0` none of the 252 harnesses loses a
write this way: a CBMC 6.11.0 built to report each arrival at the three faulty
places read the goto binary of every harness from the lane's build, and 0
harnesses arrived at the first place, 2 at the second and 29 at the third,
all of them with writes outside the table's forms. The entry of 2026-12-26 on
the pin of Kani 0.68.0, under "Judges and receipts" in `docs/DECISIONS.md`,
states why the pin stays and what moves it.

### The ThreadSanitizer step

The `isa-aarch64` job runs `bash scripts/rust-lane.sh tsan` after its
qualification step, with its own evidence directory, `evidence/tsan`. The step
credits no obligation record. It builds the kestrike library tests,
`storage_unit`, which holds the unit tests of `storage` that no lane names
in the library's target, and `cell_unit`, which holds the unit tests of the
trees `batch`, `cell` and `gated` below the SPDK hardware tests, on the
pinned nightly with `-Zsanitizer=thread`, `-C target-feature=+lse` and
`-Zbuild-std`: its step `build` builds the library's test target
(`--lib --no-run`), its step `build-cell` builds `cell_unit`
(`--test cell_unit --no-run`), and its listing, which names `--lib --test
storage_unit --test cell_unit`, then builds `storage_unit` alone. `build`
and the listing each have `TSAN_BUILD_MINUTES`, 48 minutes, `build-cell`
has `TSAN_BUILD_CELL_MINUTES`, 38, and the run has `TSAN_RUN_MINUTES`, 178:
four times the longest build and ten times the longest run of three
sequences on 26 December 2026 on one aarch64 host of 32 CPUs (Neoverse V2),
each from an empty target directory at four Cargo jobs and four test
threads, in the step's order, with nothing else running on the host. The
library's build read 545.9, 705.5 and 627.2 s, `cell_unit`'s 396.7, 559.7
and 404.7 s behind it, and `storage_unit`'s 328.1, 475.3 and 331.6 s behind
both, which the listing's deadline holds. The run of the three executables
read 1,063.1 and 960.5 s, over 9,190 passed tests with no report file; the
first sequence's run ended at a case of `cell_unit` that has since been
fitted to the runtime, after 752.0 s, and gives no third figure. The same
build read 29 to 45 percent apart between two of the sequences, so each
deadline rests on the longest reading and none on a difference between
them. On 27 December 2026 the run read 2,065 s on a host of the same kind
that ran up to eight lanes at once, over 10,413 passed tests with no report
file. `TSAN_RUN_MINUTES` stays at 178: it holds ten times the longest run
of a host with nothing beside it, and 5.2 times this one reading, which gives
a ratio and no spread under such a load. The workflow's step holds 320 minutes and the job 445. The LSE flag satisfies the aarch64 build guard. The sanitizer
replaces each atomic `load`, `store`, `swap` and `compare_exchange`, and each
`fetch_add`, `fetch_sub`, `fetch_and`, `fetch_or`, `fetch_xor` and
`fetch_nand`, with a call into its runtime. The pinned toolchain's pass leaves
`fetch_max` and `fetch_min` as native atomic instructions that the sanitizer
does not record. The tests this step runs reach `fetch_max` in
`crates/kestrike/src/storage/coverage/advance.rs`,
`crates/kestrike/src/storage/register.rs` and
`crates/kestrike/src/storage/publish.rs`; the crate calls no `fetch_min`.
The step holds two rules:

- The selection, the tests of the three targets matched by the step's
  filters, `storage::`, `index::`, `net::client::route`, `native::hosted::`
  and the three trees of `cell_unit`, runs with the planted race skipped
  and passes only
  with no failed test, a passed test for each filter, the production gate's
  contention test among them, a passing result of at least one test from
  each of the three executables, and no report file.
  `bash scripts/tool.sh select-tests sections` judges the whole run: it
  takes the step's selection, `--lib --test storage_unit --test cell_unit`,
  reads each
  executable's result from that executable's own sections of the run, each
  from its `Running` line to the next `Running` or `Doc-tests` line, and
  requires exactly one complete passing result line in each, so the
  library's passed tests of `storage` do not stand in for a `storage_unit`
  or a `cell_unit`
  that ran none. The same scan holds the gate's passing line, the absent
  control and each filter's passed test. The filters of the three trees,
  `storage::device::spdk::hardware_tests::batch::`, `...::cell::` and
  `...::gated::`, add no test to the run, since `storage::` selects them:
  each has the scan require a passed test of its tree, so a `cell_unit`
  that passed tests of two trees alone fails the step. The library's target
  builds those trees' commands alone and ignores each, so its section
  passes no test under them; the listing's count for the three filters
  holds those ignored commands and requires less. An ignored test stays ignored and
  does not run.
- The planted race, `storage::gate::tests::negative_control_a_relaxed_take_races_the_guarded_counter`,
  runs alone in the library's executable and must report `ThreadSanitizer: data race`
  with a frame in `storage::gate::tests::contend` and a data-race summary line
  in `storage/gate.rs`, the file of the guarded counter the workload's holders
  touch. The check matches the file, not the counter's line. A build without
  the sanitizer compiles no control, so the step fails.

The runtime writes each process's reports to `log_path.PID`, not to the test
output, so the step reads the run's reports under `evidence/tsan/tsan-run/`
and the control's under `evidence/tsan/tsan-control/`.

Four things the runtime does at a process's start, at a thread's start and
at a process's exit, two calls it answers itself, and the locks it takes
change what a test
reads, and the tests carry their fit to it, with no skip added beside the
filters. The entry of 2026-12-24 on
the cases that ThreadSanitizer's runtime ended, failed or reported on, and
the entries of 2026-12-30 on the two calls and on the locks, under
"Tests" in `docs/DECISIONS.md` give each reason.

- At each thread's start the runtime reads the thread's attributes with
  `pthread_getattr_np` and ends the process where that read fails. A test
  that answers `sched_getaffinity` through a seccomp filter answers the
  call that names PID 0 alone, as `affinity_filter` of
  `crates/kestrike/src/storage/device/spdk/hardware_tests/gated/owner_tests.rs`
  does, so a thread started under the filter keeps that read.
- Ahead of `main` the runtime writes 524,288 bytes to a file that it makes
  and removes below the temporary directory. A sanitized child started
  under a file size limit of 0 ends there on `SIGXFSZ`, and a temporary
  directory's modification time moves. Under `cfg(kestrike_tsan)` the
  merge's case and the usage path's case of a limited start read that signal
  where every other build reads the merge's exit 2 and the list's status, and the fixture's case of a refused temporary
  directory leaves the directory's pinned time uncompared.
- The runtime keeps one record of descriptors for the process, by number.
  A thread with a descriptor table of its own beside other test threads
  reads as a race on each number both tables hold. Under
  `cfg(kestrike_tsan)` `with_private_descriptor_table` of the cell's command
  cases prints `not run` and starts no such thread, so its three cases of
  `cell::commands_tests` and one of `cell::channel_tests` read nothing
  there; the cases that run such a thread alone in a child keep it.
- At a process's exit the runtime can report each thread that has ended and
  is neither joined nor detached, as a thread leak, and exit 66. The run and
  the control set `report_thread_leaks=0`, since a contained hosted client
  gives up its polling thread's handle on purpose, `unjoined` of
  `crates/kestrike/src/native/hosted/runtime.rs`; the option leaves every
  report of a race. A
  one-case child started through `crate::exact_child::run` waits up to two
  seconds at the end of its case for the soak's output threads and joins
  the finished ones.
- The runtime's allocator serves `realloc`, and it moves an allocation that
  shrinks. Under `cfg(kestrike_tsan)`, as under `cfg(kestrike_asan)`,
  `a_move_releases_the_draining_slots_where_they_stand` of
  `crates/kestrike/src/storage/cache/coverage/tests.rs` takes the slots'
  address again behind their release.
- The runtime answers `mlock` with 0 and locks nothing. Under that cfg
  `the_linux_platform_locks_this_program_or_names_the_limit_it_read` of
  `crates/kestrike/src/storage/os/program_tests.rs` requires that the
  program's own range reads unlocked, and leaves the count of locked bytes
  unread.
- The runtime takes locks of its own in the calls and the code it
  instruments, and a child inherits each lock as another thread of its parent
  held it. The launch of a one-case child (`crates/kept-threads`) creates it
  with a raw `clone3`, which the runtime does not see. Under
  `cfg(kestrike_tsan)`, which that crate's `build.rs` sets as well, the launch
  makes that call between the runtime's two fork hooks,
  `__sanitizer_syscall_pre_impl_fork` and `__sanitizer_syscall_post_impl_fork`:
  the first waits for the runtime's locks and takes them, and the second
  releases them in both processes. Without them a child created while another
  thread held one waits for it for ever ahead of its `execve`, and the case
  ends at the launch's 60 seconds.

One case reads nothing in the step for a reason that is none of these:
the runtime's allocator stands in the C library's place, so `mallinfo2`
counts none of a thread's blocks. Under `cfg(kestrike_tsan)` the case
`a_park_on_a_thread_the_standard_library_did_not_spawn_makes_no_thread_handle`
of `storage::device::spdk::connect_tests`, which compares two readings of
`mallinfo2`, prints `not run` and returns ahead of its child. The test
harness keeps the output of a passing case, so the step's `run.txt` shows
the case as `ok` with no line of its skip.

A clean run judges only the schedules that ran. The sanitizer derives no edge
from a fence and sees no access made by inline assembly, by the uninstrumented
native library, by a device, or by the kernel outside an intercepted call. It
sees no lock the native library builds from its own atomics, and neither the
access nor the ordering of a native `fetch_max` or `fetch_min`. A race through
any of these goes unreported, and an exclusion that rests on one can be
reported. Its other atomic accesses go through its runtime, so a clean run is
no evidence about reordering on a weakly ordered CPU. Ordering defects are
judged by the model lanes (RC11, GenMC, loom and the Miri sweep), not by this
step.

This table covers the fence call sites and the barrier instructions the
selection reaches:

| Site | On aarch64 | What the sanitizer sees | Stand-in under the sanitizer |
| --- | --- | --- | --- |
| `Busy::begin` and `terminate`, `reserve_pair` and `cancel_pair`, the terminal-shard branch of removal, `Binding::publish` | Release fence before `Relaxed` stores. The barrier scan declares the first two | No edge. Every store it orders and every load that reads one is atomic, and a reader discards a rejected copy, so no plain access rests on the edge | Each store after the fence that a reader may acquire, at `Release`. Not needed |
| `load_run` | Acquire fence after `Relaxed` loads; a scan site | No edge to the owner's `Release` departure. Plain memory the owner wrote and the service pass then reads would be reported | The loads at `Acquire` |
| `serialize_before_sample`, `serialize_after_sample`, `order_loads` | `dsb sy` and `isb`; `isb`; `dmb ishld` (a scan site) | Nothing. They order a clock sample and the kernel's loads inside `pread`, and `serialize_after_sample` also holds the hosted lock's second read of its word, an atomic, behind a polling turn's clock sample, and `serialize_before_sample` also completes three stores of the hosted client's atomics ahead of what follows them: the lock's store of that word in `close` and in `stop`, ahead of the section's release, and the handle's store of the counters' note in `Handle::counters`, ahead of its snapshot; no plain access between threads rests on them | None |
| The `svc` entropy draw, the hash kernels | aarch64-only assembly | Their memory accesses are invisible, so a race through them goes unreported | None |

The language gives `SeqCst` operations a single total order. The sanitizer
is reported to treat a `SeqCst` load as `Acquire` and a `SeqCst` store as
`Release`, without that order. The total order adds no happens-before edge by
itself, so at a `SeqCst` store-then-load point the sanitizer judges plain
memory by the release and acquire edges the run took, as it judges any other
access. A clean run there says nothing about the store-then-load argument on
aarch64, and a report there is classified like any other report.

When the selection writes a report, in a hand run on an aarch64 host or on
the runner, classify it under the
[simulation guide's class table](simulation.md#classify-every-result) before
any change. A race on guarded cache memory breaks that site's invariant, a
race in a test fixture is a minor bug, and a report whose exclusion the
sanitizer cannot see is a harness result. Change no code ahead of the
decision on a stand-in or a named skip beside the filters: decide each
yourself, as the section "Ownership and autonomy" of `AGENTS.md` gives you
to, and add the decision and its reason to `docs/DECISIONS.md` in the pull
request that first rests on it, where the review that "Landing" has a
landing wait for reads it before it lands. Every invocation of the step, a
refused one included,
first clears `tsan-run/`, `tsan-control/` and the step's record files in its
evidence directory, so copy a hand run's evidence directory aside before
running the step again there. Give a hand run its own `EVIDENCE`, as the job
does: the step's record names are the names every lane writes.

A stand-in is a stronger ordering compiled only under the sanitizer so that
it can see an order a fence provides. A stand-in enters production code only
for a classified report that needs it, with that decision and its reason
added to `docs/DECISIONS.md` in the pull request that brings the stand-in.

## Hardware and FIS

`.github/workflows/hardware.yml` starts when a scheduled or manual
`agent-checks` run completes and runs at that revision only when its
comment-policy, preflight and workspace succeeded. The workspace job runs
the hardware lane's cases with the tools crate, so live devices run only a revision whose
fault matrix passed. All three jobs are outside the gate. The workflow's `gate` job checks out the
default branch and asks `bash scripts/tool.sh hardware-gate admission jobs.json` whether the completed
run admits each device job, and each device job starts `bash ../gate/scripts/tool.sh hardware-gate revision`
from its checkout of the revision in `revision`,
the launcher of a second checkout of the default branch, in `gate` beside it, with its own name for the pins of the revision it checked out;
[the tools guide](tools.md#the-hardware-workflows-steps) states both words. The hardware job runs
`bash scripts/tool.sh hardware-lane sweep` over the roles `KESTRIKE_HARDWARE_ROLES`
names from `scripts/hardware-profiles.json`; the FIS job runs
`bash scripts/tool.sh fis-controller campaign` over the profiles
`KESTRIKE_FIS_PROFILES` names from `scripts/fis-profiles.json`, after the
FIS controller's process cases succeeded in the completed attempt. A host's profiles
share one attachment mode, since its one volume admits one: the `single`
profiles need Multi-Attach disabled, and the `-multi-attach` profiles need
Multi-Attach enabled with exactly one settled attachment, the declared one.
The controller's cases with the `aws` stand-in cover that guard; they are no hardware or
provider qualification. An owner's attach under kind `ebs` refuses a controller that reports
bit 0 of CTRATT clear, and the repository holds no record of what a volume of that kind
with Multi-Attach disabled reports: the attach makes that check, which the crate documentation
states with the host requirement (`crates/kestrike/src/lib.rs`), whatever the volume's attachment
mode. A campaign lists the other mode's profiles as unrun,
so with the checked-in manifest the matrix is covered once the campaigns on
hosts of each mode together leave every profile with a HELD receipt. The
module comments of `crates/kestrike-tools/src/hardware_run/` and
`crates/kestrike-tools/src/hardware_host/`
state its envelope, custody markers, exit codes, and operator procedure.

The FIS controller's `episode` exits 0 for HELD, 1 for DISPROVEN or
INCONCLUSIVE, 2 for INVALID or rejected input, 4 when the case left custody
held or the custody marker could not be written or removed, and 5 when
interrupted. Both commands exit 4 before any call while a custody marker under
`--custody` holds the host or another controller or sweep holds the host's
reservation. `campaign` exits 2 for rejected input, else with the most severe
episode's code, held custody first, and starts no profile after one that left
custody held, was interrupted or left its fault's end unconfirmed. The
launcher's own failure exits 127, or 126 where it refuses to build outside a clean shell, and the lane
reads either status of the campaign's start as a tool that did not build, and a panic that leaves the controller's
entry exits 101 with one line. Either command exits 120 in place of each code
above from 0 to 5 once a write to its standard error has failed: the text of a
refused command line, the line of an error the controller does not catch, or
the receipt's line `receipt: ` or `receipt unwritten: `, whose failure also
ends the run as rejected input and starts no further profile. Either command
also exits 120 where a write of the help, of a held host's line or of the
rejected input's line fails. A descriptor opened for reading alone, a full
device and a pipe with no reader each fail the write. A verdict's line, an
unrun line or the matrix line that cannot be written ends the run as rejected
input, whose line meets the same stream. A stream that a run attempts no write
to does not change the run's code. Exit 120 says nothing about
the receipt or about custody: for each episode that ran, the receipt and the
marker are those the same episode leaves with working streams, and a campaign
runs no profile behind the failed line. Where that episode would exit 4 for a
custody marker it could not write, the host can lack a marker, and the
receipt, where one was written, records the unwritten marker in its
`quarantine` member. Before the template's creation the controller
writes the custody marker `<custody>/fis-<episode>.json`, which names the
creation's tag and the start's token. It removes the marker once the template
is confirmed gone, the experiment ended and the volume reads ok, or when no
start was requested; otherwise the marker holds across reboots while the
fault's end or the template is in doubt, and for the current boot while only
the case's custody is unknown. A HELD verdict is the episode's result, and a
held host is one a marker or the reservation holds. The controller reads the
volumes' attachments at discrete times, so the operator contract's volumes are
disposable ones that only the controller's role may attach or detach, which the
account's IAM policy holds through the fault.

The campaign supervisor's episode starts `bash <--fis> fis-controller episode`
with the controller's options, so `--fis` names the launcher,
`scripts/tool.sh` by default; a sweep starts `bash <--lane> hardware-lane sweep`.
Once the hardware store opens and admits the earlier runs, a fleet target
(`--fleet`) is refused with exit 2 before the supervisor allocates a run,
stages the fleet document or starts a process, because the lane holds no
fleet command; an earlier held run without a disposition answers exit 4
first, and an earlier check of the arguments or the state reports its own
refusal.
The launcher's build, where one is due, runs inside `--wall`, and a
stop of the supervisor during that build ends `bash` and records the run as
Held, which takes a disposition. Building the tool before the run
(`bash scripts/tool.sh fis-controller --help`) leaves the episode's time to the
controller.

The manifest holds three platform rows: `x86_64-nitro-ebs` and one aarch64
row per `r8gb` size, `aarch64-r8gb-4xlarge-ebs` and
`aarch64-r8gb-8xlarge-ebs`. Each is unsupported: the x86_64 row declares its
envelope but for `eni` and the network function of `devices`, and the two
aarch64 rows hold every envelope field
empty, so no profile credits until the platform owner fills a row and sets
`supported`. The platform owner is the lead whose session is to run a row's
profiles. The mark shows no pass: the lane refuses a profile on an unsupported
row ahead of its build, so the mark opens the runs, and each credit rests on the
receipts of its own run. The owner sets it once at least one profile `runs` on
the row and every field of the envelope is filled: what a host shows is read from
a host of its instance type, and each authority and each disposable resource is
named by the one who may grant it. A second reader who took none of those
readings has compared the row with them. The change that sets the mark names what
stays `pending`. A row's envelope includes `cpu_family`, the raw `/proc/cpuinfo`
identity lines (`CPU implementer` and `CPU part` on aarch64, `vendor_id`,
`cpu family` and `model` on x86_64), which the host must report exactly. Each
profile names a disposition on every row: `runs`, `pending` while the
platform owner has not decided whether the profile runs there, or `excluded`
when the profile does not run on that row, as the FIS profiles do not on the
aarch64 rows because the FIS job routes to x64 hosts. `prerequisites` is
`pending` on the x86_64 row: two of its cases need a second NUMA node, and
the row's instance type has one. `ena-failed-start` is `pending` there as
well: its three cases start only where the host shows the recorded network
function under an IOMMU, the row's instance type shows none, and the row
declares `vfio` as `noiommu`. `cr1-controller-reset`
and `pk1-process-kill` are `pending` on every row, whatever a row's approval:
their tenures run under fixture authority with a harness-built record and
coverage copy, and the process-kill case kills a device-holding child outside
the lane's kill custody. They move to `runs` once their tenures recover
authority and coverage through the restart path on the SPDK driver and that
kill runs under the lane's kill custody; the case
`recovery_packages::packages::tests::the_committed_packages_validate_and_list_what_keeps_them_uncredited`
of the tools crate's library holds the two `pending` on the row
`x86_64-nitro-ebs` of the committed manifest. `owner-supervised` and
`owner-supervised-sigkill` are `pending` on every row as well: each has one
owner-side case, which drives a lab build of the owner program by its words and
binds and releases its volume itself, and the second sends its kill inside the
case, outside the lane's kill custody. The lane credits neither until the
platform owner has ruled the rows and, with them, the custody of a device
holder outside the case's process group. A profile that moves its kill
under the lane's kill custody declares `kill` for the role, and the manifest
check refuses that role until the table `KILL_PARKS` of
`crates/kestrike-tools/src/hardware_lane/manifest.rs` holds a row for its
case: a row takes a case whose every park behind a stop that is not shown
goes through `hold` or `hold_once` of
`crates/kestrike/src/storage/device/spdk/connect.rs`, and for a case that
parks in another way the same change adds that kind of park to the check
with the condition that makes the kill safe.
A profile credits only on a row where
it `runs`, and `judge` credits it only when every role's receipt names that
one row: the receipt's `platform.row` selects the row, and the current
manifest supplies its support, machine, envelope and disposition. `judge`
credits a receipt only beside the files of its run: each case's
`<stem>.stdout` and `<stem>.stderr` in the directory of the receipt's file,
which must print the summary lines and the witnesses the case records, and
the exit event the case records under `end` in `observer/<episode>.jsonl`
of the directory that holds that directory, where a sweep puts the log by
default. A receipt of a role run with no `--observer`, or with one named
elsewhere, a receipt of a run whose run id, profile or role holds a path
separator, and a receipt moved away from its run directory draw no credit
from `judge`. The reads hold two rules more, which
`crates/kestrike-tools/src/hardware_lane/judge/run_files.rs` states at its
head: a case that is a release is held to its start event and its two
observations of the released record in that log, and the receipts of one
judgment are held to one run. A hardware
host names its row in `KESTRIKE_HARDWARE_PLATFORM`; a sweep on a host
without one refuses, and so do the FIS job and the FIS controller, whose lane
runs read the same variable. While a custody marker under `/var/tmp/kestrike-hardware-custody`
holds a host, also take its runner offline: a revision from before
`hardware.yml` reads no marker, and one from before the FIS marker removes it
after a reboot.

The manifest's `qualification` object is the predeclared hit-latency and
recovery protocol of the `hit-gate` profile, so each lane receipt's manifest
digest binds it. `bash scripts/tool.sh hit-gate judge --campaign CAMPAIGN` reads
the campaign file, the lane receipts it names and each run's samples file (the
run's `samples`, or else the client receipt's `KESTRIKE_HIT_SAMPLES`), and
writes a gate receipt, to `--output OUTPUT` where given and otherwise to
standard output, whose verdict is `pass`, `fail`, `inconclusive` or `handoff`; the module
documentation of `crates/kestrike-tools/src/hit_gate/mod.rs` states the
campaign file's fields and the schedule, statistics, pacing, recovery and
campaign safety rules. `bash scripts/tool.sh hit-gate check` lists what keeps
the committed protocol from passing. A campaign on an unsupported row is
research evidence and credits no obligation. The client prints the line that
opens `observe: hit-gate samples` once the measured open-loop phase of its
drive has ended and the samples file is written and synced. Under an observer
log the lane does not append that line. Its relay cuts the opening `observe: `
off, splits the rest at its first space and appends one event of kind
`observed` to the log: `name` is `hit-gate`, `detail` is the rest of the line
from `samples` on, `case` is the case's id, `after` is the last ordinal of each
other role of the profile in the log, and `episode`, `ordinal`, `profile`,
`role`, `kind`, `monotonic_ns`, `wall_diagnostic` and `host` stand as in every
event of the log. The lane adds that event, member for member, to the case's
`observed` list of the lane receipt. That entry is the relay's
observation: its `monotonic_ns` and `wall_diagnostic` are the lane host's
clocks, read under the log's lock ahead of the event's write, and they date
that append, which the relay makes at a later read of the case's output and so
behind the client's print. The
run's client windows come from the samples file, whose sample times are
offsets on the client's run clock. The lane host's clocks and the client's run
clock share no zero, so neither time is subtracted from the other. The entry
dates no window's end, no arrival at a collector and no reading by a person.

A row of the product's own owner on one device is measured by hand, with the
binary `kestrike-measure` under `KESTRIKE_CELL_OWNER=product`.
[The cell's guide](../../crates/kestrike/src/storage/device/spdk/hardware_tests/cell/shipped-guide.md)
states the build, the two steps, the words, what a failed phase says and what
the record leaves out. The build carries the feature `measure` and the lab cfg
together, and no lane or script makes it. The run's record credits no
obligation.

The manifest's `packages` object defines the controller-reset package (CR-1)
and the process-kill control of the reboot package (PK-1) over the
`cr1-controller-reset` and `pk1-process-kill` profiles: each package's class,
its warm recovery class, its injection, its persistence statement, its
simulated-device proxy and its unrun legs, with the repeat, restoration and
stop contract every repeat follows. The lane checks only that the object is an
object and binds its bytes through the manifest digest every receipt records;
the tool `recovery-packages` validates its fields. Each repeat runs as its
own lane run under a fresh observer log (`hardware-lane run --observer DIR
--episode <run identity>`; a sweep qualifies only with `KESTRIKE_EPISODE`
set to the run identity on a host that runs the package role alone), since the
judge reads the case's start event and its observed lines from the receipt and
checks them against the raw output.
`bash scripts/tool.sh recovery-packages judge` reads a package campaign file and each
repeat's lane receipt and raw output, and writes a package receipt with S, its
served, eligible, unaffected and affected bytes, the first warm hit, the
signed residual inventory, the injection observable and five separate
verdicts: safety, containment, retention, progress and residuals. The module
documentation of `crates/kestrike-tools/src/recovery_packages/mod.rs`
states the campaign file's fields and the rules. A cycle that breaks a rule
fails its case, so its repeat earns no lane credit and reads as missing
evidence with every verdict inconclusive; a `fail` verdict marks an admitted
repeat whose lines disagree. `bash scripts/tool.sh recovery-packages check`
lists what keeps each package
uncredited: the unsupported rows, each row on which a package's profile is not
`runs` (both are `pending` on every row, so the lane credits no repeat), the
repeat count, the qualified authority and coverage legs, each package's
injection authority, the native class and credit interface, the restoration
record no package binds and the host reservation and custody check no repeat
binds. It also lists each unrun leg, which stays outside its package's
credit: PK-1's reboot leg runs in no case, so PK-1 covers process kill only.

The warm-recovery measurement frame lives in `verification/measurement/`:
`frame.json`, `statistics.json` and `policy.json`, whose policy names the
frame and statistics versions by SHA-256, and `revisions.json`, which logs
each version's digest. Changing a record's bytes takes a new version and a new
log entry, and a new frame or statistics version also re-pins
`verification/measurement/sizing.json`. For a campaign that names a target and
whose own policy pin names a version above `LAST_TARGETLESS` of
`crates/kestrike-tools/src/measurement_frame/vocabulary.rs`, the judge also
reads `claimed-improvement.json` of `verification/measurement/` at the measured
commit: one JSON object of exactly the members `class`, `field` and `stratum`,
each a nonempty text, the stratum one of the hit gate's phases or `all`. CI runs
`bash scripts/tool.sh measurement-frame check --base REV` with REV the pull
request's base commit, the previous main commit for a push
to main, and `origin/main` for scheduled and manual runs; it refuses a log
that rewrites or drops an entry REV holds, and a REV it cannot read.
`check` also refuses when the manifest's `qualification` object changes or a
source declaration named in `frame.json` is renamed or moved: the frame then
needs a new version pinning the new qualification digest or anchor, the policy
a new version naming that frame, and the log an entry for each, and the
qualification's refusal prints the expected digest. A record edit beyond its owner inputs also
changes the record's entry in the library's `FIXED` table
(`crates/kestrike-tools/src/measurement_frame/vocabulary.rs`), which the same
change updates. `check` validates the records, their field
sources and their pin of the hit-gate qualification, and lists the inputs the
records leave null and the provisional alpha and power; it does not show
whether the producers that fields hand off to have landed. It resolves a Rust
source anchor against the declarations `crates/source-anchors` parses from the
file, so the tool's commands run `cargo` and the
`comment-policy` job installs the pinned toolchain for them. `report` reads a
campaign file and writes a receipt under the frame's floor, admission, clock,
control and policy rules, with H of a cited hit-gate campaign judged by the
hit gate's Rust judge (`crates/kestrike-tools/src/hit_gate/`); the module
documentation of `crates/kestrike-tools/src/measurement_frame/mod.rs` states
the measurement campaign file's fields and the receipt's. A campaign registered under an earlier policy
version reads `retained` and is never judged again under a later one. A
`retained` receipt establishes no verdict; a receipt issued under the
campaign's own policy version shows whether it was judged and how. Every
receipt judged under the current policy holds the four evidence columns. A
campaign that declares a class or revision contrast also carries its C2
calibration, seeded ABBA and BAAB blocks and AWS safety manifest, and its
receipt holds the bounds and, for a revision contrast, the bound verdict.
`bash scripts/tool.sh measurement-frame ticket` reports the campaign again,
refuses a receipt file it does not derive and prints a block for the change's
ticket: the verdict, then the reasons and the frozen rules, the receipt's SHA-256
on its `Retained receipt SHA-256:` line, and the judged head commit on the last
line, `Gate head:`. Only PASS merges as a performance change. A revision
contrast's bound verdict is `PASS`,
`UNACCEPTABLE_REGRESSION` or `INCONCLUSIVE`, and `ticket` prints
`Merges as a performance change: yes` for `PASS` alone and `no` for the other
two. A change that lands on an `INCONCLUSIVE` receipt under the performance
rule of `AGENTS.md` lands with that line reading `no`: it merges as no
performance change and claims no gain. On this revision
`report` takes each control's outcome and each block and calibration value as
the campaign driver's declaration and bounds no request tail, so a contrast
reads `UNACCEPTABLE_REGRESSION` or `INCONCLUSIVE`. It reads `INCONCLUSIVE`,
whatever its blocks hold, while the policy's campaign authority is null or the
campaign's platform row is unsupported: either withholds every bound verdict,
a regression included. `ticket` prints each member's verdict and the reasons,
those that withhold every verdict ahead of those that withhold `PASS` alone,
and `check` lists the null inputs before a campaign runs.

`verification/measurement/sizing.json` is the shared-volume warm-recovery
sizing worksheet. It pins the frame and statistics versions it reads and
defines its inputs, resource rows and conditional scenarios: the named
standby's takeover, the fresh-host recovery after owner and standby loss, and
the actual-volume-loss control. `bash scripts/tool.sh sizing-worksheet check`
validates the records as the measurement frame's check does, then the
worksheet, and lists the open inputs: unrecorded owner inputs and quantiles,
null envelope keys and inputs with no measured source. It resolves Rust
anchors as the frame check does, so it also runs `cargo`, and it compares each
structural input with the value of the Rust constant it names.
CI runs `check`. `bash scripts/tool.sh sizing-worksheet evaluate --inputs F`
reads an inputs file that cites a comparison receipt R, which
`bash scripts/tool.sh measurement-frame report --campaign C --output R` writes
for a campaign file C, and writes, per
scenario, each step's per-host L_h and shared L_S, the binding row, resource
and path, elasticities and occupancy rows. The receipt must state the build-time
digest of the measurement frame's Rust judge, so a receipt that the frame's
deleted Python script wrote is a receipt problem, and
the rows that read its measured and calibrated inputs read unscored; such a
receipt is written again by the tool's `report` from its campaign, and the
inputs file's `receipt` member then names the new receipt's path and the
SHA-256 of its bytes, before the worksheet admits it. Every
scenario reads conditional
with its probability not identified, a row with a missing input reads
unscored and names it, and the module documentation of
`crates/kestrike-tools/src/sizing_worksheet/mod.rs` states the rules.
The row `journal_life` sizes a generation's journal: the blocks its tenures
consume over the volume's planned service life against `LSN_LIMIT` less one
`suffix_margin`. The limit clips the last tenure's bound, so that tenure's
roll can leave up to one margin unused beyond what the row charges each
roll, and the row takes that margin out of the blocks it sizes against. A row
that names a `life`, as that row does, holds `life_days` in the evaluation:
the value of its `life` input divided by the row's ratio and by 86,400. The
ratio is the resource's mean consumption over that duration against its
limit, so `life_days` is the time the resource lasts where that mean rate
holds. `life_days` reads `unbounded` where that quotient is no finite
number, as at a ratio of zero, and null for an
unscored or unbounded row. `check` refuses a row whose `life` input holds a
recorded value that is not above zero, so the duration is positive.
`unbounded` states that the quotient is no finite number: a ratio that rounds
to zero prints it as well, and is no evidence of no consumption.

The worksheet's SHA-256 is pinned twice: by `records.sizing` of
`verification/measurement/acceptance.json`, and through that record's bytes
by `pins.acceptance_sha256` of `verification/readiness/failover.json`. A
change of the worksheet's bytes, an owner's value among them, moves both.
`sizing-worksheet check` prints under `pins` each of the two pins whose text
differs from the digest to write, the acceptance record's first, with its
`record`, its `member` and that `sha256`. The readiness digest it names is
that of the acceptance record's text with the worksheet's digest written under
`records.sizing`, so both pins can be written from one run. The two records
pin the file at `verification/measurement/sizing.json`, so `check` names
`pins` where the file it checked is that file: with no `--worksheet`, or
with a `--worksheet` path whose opened file has that entry's device and
inode. For any other `--worksheet` file it reads neither record and prints
`staged` in the place of `pins`: `worksheet`, the path as the command line
gave it, and `sha256`, the digest of that file's bytes, which is the digest
`records.sizing` takes once the file stands at the checkout's path. A record with no
entry at its path names no pin, and a record that is no single JSON document, repeats an object key or
holds its pin member other than once is refused, the readiness record also where no acceptance
record stands. Where the walk of a record's members, or of the
worksheet's members for the lines of `evaluate`, finds no memory for a
reservation, the command prints `sizing-worksheet: refused: ` on standard
error and exits 2. `acceptance check` refuses a record whose pins differ
from the committed ones with `records.<name> takes <pin>` for each such pin.
A scored or unbounded row of `evaluate` holds `inputs`: each input its
expression reads with its `kind`, its admitted `value`, its `unit` and its
`line` in the worksheet's text, so a value written in another unit than the
input's shows in the row.

`verification/measurement/acceptance.json` is the warm-recovery acceptance
record. It pins the frame, statistics, policy and sizing worksheet and names
each evidence source as its own receipt identity: the seeded cycle histories,
the composed model joins, the implementation history records, the package
proxies, the hardware packages, the actual-volume-loss record and the
comparison receipts. Each failure class (host loss with warm takeover,
same-host restart, controller reset, process kill and the actual-volume-loss
cold control) cites those sources by evidence kind and column. `bash
scripts/tool.sh acceptance check` refuses a citation that crosses evidence kinds or
classes or claims cold retention, and lists the open gates and unrun domains.
CI runs `check`. `bash scripts/tool.sh acceptance judge --inputs F` re-derives
each supplied lane, package and comparison receipt through its own judge (a
lane's through the tool `verify-receipts` of its own image, command `credit`, a package's
and a comparison's through the library calls `recovery_packages::judge` and
`measurement_frame::report`) and writes per class the structural verdict
of each column by evidence kind and its quantitative verdict, with H under
the policy's ceilings and F apart for a class with a frame class (for a class
without one the member rows read `unscored`, a quantitative column that holds
such a row reads `inconclusive` and a column with no member `none`, and the
class reads no better than `inconclusive`). An optional sizing input adds the worksheet's
conditional scenarios from the library call `sizing_worksheet::evaluate` with no
verdict. That call admits a cited comparison receipt only where its
`judge_sha256` is the build-time digest of the measurement frame's Rust judge,
so a receipt that the frame's deleted Python script wrote is a
receipt problem there and the inputs that depend on it read withheld; the
verdict stays as it reads. The `comparisons` inputs name campaign files, which
the judge reports itself; the sizing input's inputs file cites a receipt, which
`bash scripts/tool.sh measurement-frame report` writes, and a receipt the
deleted script wrote is written again by it from its campaign, with the sizing
inputs file's `receipt` member naming the new receipt's path and the SHA-256
of its bytes, before the acceptance tool admits it. A citation
whose input is absent reads unrun, a supplied input its judge refuses reads
inconclusive, and either keeps the column from passing. Lane credit runs
`verify-receipts credit --read-only`, which leaves the lane's
evidence directory and the step summary unchanged. Both commands run
the measurement frame's check, which builds its source lister with `cargo` and
starts no Python interpreter: it refuses a cited source whose path ends in `.py`. They need the pinned Rust
toolchain. The module documentation of
`crates/kestrike-tools/src/acceptance/mod.rs` states the rules.

`verification/readiness/failover.json` is the failover readiness record. It
names 19 gates, each with an owner and its lifting condition. The gate
`trace-replay` reads `lifted: true`; the 18 others read `lifted: false` and
keep failover closed. The record pins the acceptance record and the hardware
and fault-injection profile manifests, the game-day catalog and the runbook
index by SHA-256. A change to a file whose pin is not null updates that pin in
the record in the same change, so the pin matches the final bytes, a resolved
merge included. The game-day catalog, runbook index and alarm catalog pins may
read null, and `check` lists each null pin as an open item of its gate, noting
when its file exists. The readiness record holds one row per failure scenario,
each mapped to a failure class FC1 to FC12 or to the requirement it evidences,
with citations by evidence kind (`model`, `simulation`, `hardware`, `store`,
`staging`, `rehearsal`, `review`) or a written exclusion per kind. `staging` is
always cited or excluded; another kind may be left open.
The readiness rows for the five classes the acceptance record judges cite only
`acceptance:<class>` and name the failure class that acceptance class
evidences. `bash scripts/tool.sh readiness check` refuses a dropped gate, a lift
the repository's evidence contradicts, a pin other than its file's bytes, a
citation under another kind than its source's, a source, catalog record or
package the acceptance record already cites, a failure class FC1 to FC12 that
no row names and no `unmapped` entry explains, and a failure class whose every
row excludes every kind. It prints every unlifted gate, the open items of each
gate whose lift it contradicts, the failure-class map, the `unmapped` reasons,
each row's open and excluded kinds (with the acceptance record's unrun kinds
for a row delegated to it) and the verdict, as one JSON document on standard
output whose `verdict` member reads `NOT READY`. It refuses a runbook whose
page holds, in a `Status` row of its header table, a cell that is whole one
of the plain words `DRAFT`, `VERIFIED` and `VERIFIED WITH LIMITATIONS` and is
not the status its index entry stores. It compares no other cell: a word
inside backticks or emphasis, another letter case, a page with another opening
and a table with no `Status` row pass this rule, and a pass of it shows no
rehearsal.
A gate without open items stays open while it reads `lifted: false`; its lift
is a reviewed diff of the record. CI runs `bash scripts/tool.sh readiness check`,
and `cargo test -p kestrike-tools` runs the readiness cases of the tools crate. `check` runs the
acceptance check, which calls `cargo` and starts no Python interpreter, so it needs the pinned Rust toolchain.
Only the tools crate's library `readiness` and its cases read the record, and the module documentation of
`crates/kestrike-tools/src/readiness/mod.rs` states the rules.

The record's `items` grade one criterion each in 14 evidence domains, from a
named source or as an open gap with its owner; `floors` names the floors, the
classes of item an exception never covers, and each item names its floor;
`waves` names the az-color unit and the fields a wave's authorization names,
and `authority` the launch and risk roles, all null.
`docs/runbooks/failover/index.json` lists in `sections`, for each section of
`docs/runbooks/failover/README.md` that cites a production source file, that
file with one declaration of it, and one entry per runbook slug: an
entry's `id` is the slug an alarm catalog row names in `runbook`, and its
`file` is the runbook under `docs/runbooks/failover/`. One file may serve
several slugs, one entry each, and `check` refuses entries of one file that
differ in their actions, their verification or their rehearsal. Every alarm
catalog `runbook` slug needs an
entry, and an entry no row names holds no alarms, of either kind. An entry's
`executor` and `author` are opaque handles copied from a rehearsal record that
stays outside the repository; `check` compares the handles and reads no record.
`check` refuses an item with no criterion or of a kind its class excludes, a
runbook slug off its form, an unresolved runbook action anchor (naming the
runbook STALE), an action anchor in test code, a runbook that cites a
production `.rs` or `.py` file, by its path or by a tail of it, that no action
of its entry anchors, a cited tail that several production sources share, a
cited Rust file that the check cannot place in a build, a local link to a
`.rs` or `.py` path where git tracks no file, a line that names a
source file outside plain text, a runbook file outside
`docs/runbooks/failover/` or in another spelling, rehearsal `paths` that name
no anchor of the file, an index entry whose alarms are not the present
catalog's rows that link it, a VERIFIED entry without a MET tabletop rehearsal
naming at least one path, or without each action source's SHA-256, an entry
that reads VERIFIED, with no stale reason, while its `paths` leave out the
anchor of a `### Step` heading of its file (an entry that reads VERIFIED WITH
LIMITATIONS may, and a step added after the digest was recorded reads the entry
STALE), an
entry that reads VERIFIED over a page with a line that looks like a step
heading and is none the step rule counts, as "Recording a rehearsal" of
`docs/runbooks/failover/README.md` states both forms, and a
rehearsal executed by its author, and a paging catalog row whose `runbook`
names no index entry. It lists a runbook whose bytes, or whose action source's bytes,
changed after verification as STALE, and so one whose linked sections of
`docs/runbooks/failover/README.md` changed or whose linked README anchor is
gone, since the verified digest covers the runbook and the README sections it
links. The digest also holds the SHA-256 of each production source file those
sections cite, with the declaration each such section anchors in it, so a
change to such a file after an entry's digest was recorded, or a declaration moved to
another section, reads that entry STALE; `check` refuses a README that cites a production source the
`sections` list does not anchor, and a listed source its section does not
cite. The digest covers the whole README for a link that names no section.
While the README leaves the form its own section on changing a runbook states
(`sectioned` of `crates/kestrike-tools/src/readiness/sections.rs`), no link to one of its anchors
resolves, and each rehearsed entry with such a link reads STALE. It lists a
VERIFIED WITH LIMITATIONS entry with its
limitations and a ticket row with no index entry as open under `runbooks`,
and with them each entry that is neither DRAFT nor STALE, that the README's
rung rule holds to the `isolated-live` or `game-day` rung and that lists
neither: an entry a paging row names, a procedure the row's guide reaches for
that alarm, an entry whose file names IRREVERSIBLE or HIGH-BLAST-RADIUS
anywhere, an entry whose header states no READ-ONLY or REVERSIBLE effect in
the README's header table, and an entry whose header states one over text
the check does not read in full (an HTML tag outside a code span, a comment
opener anywhere, a run of three backticks or tildes off the first column of
a line, a link other than a plain inline link, a `<` or such a link on a
line that keeps a backtick outside the code spans of that line or opens a
code span inside a link, a tag, a web address or a footnote's label, or
after such a line, up to the next blank line or fenced block, a character
outside ASCII).
A tabletop alone lifts no gate for such an entry.
A standing reason also stays while the gate is unlifted, since `check`
holds no inventory of operator actions; `judge` grades a lift of `runbooks`
against the runbook items, `runbook-coverage` and operator-procedures. It lists each null
`max_age_days` as POLICY UNDEFINED under `evidence-age`, each not-applicable
item without an approver under `authority`, and, while the alarm catalog is
absent, `monitors` open with the alarm cross-check skipped. While the catalog
is pinned, `check` keeps `monitors` open for a catalog with no row and for
each row whose basis is `assumed` or stated as no text, and while the gate is
unlifted it adds the note that it judges only the rows' basis. Once no row
blocks it, `check` admits a lift, and `judge` grades that lift against the
observability and alarm-routing items. Beside the open
reasons, the report lists `domains` and `floors` (item ids), `not_applicable`
(each waived item with its reason and approver), `gaps` (each applicable item
with no source, with its gap owner; a source names where an item's grade is
read, so an item with a source may still hold no evidence), `runbooks` (each
index entry's status) and
`alarm_cross_check`. A pass judges the shape and links of these files, never a
receipt.
`check` reads a runbook's anchors line by line over a subset of Markdown. Of
the page's structure it models two blocks and nothing else: a fenced block that
opens and closes on a line that starts with the fence run behind at most three
spaces, and a comment block that opens on a line led by `<!--` and closes on
the line holding `-->`. A quote, a list item, a raw HTML block, indented code
and a span that runs across the lines of a paragraph are unseen. An explicit
anchor counts where its whole `<a id="...">` open tag leads its line, after the
quote and list markers the line begins with; `check` refuses by name a path to
an anchor that follows other content on its line. It can count an anchor or
heading where the page shows none on a line that an unseen construct holds, and
on a line after its fence state has left the page's: after a fenced block
inside a list item, or a fence run inside a raw HTML block such as `<details>`,
it can read the later fenced blocks as text and the text between them as
fenced. The doc comments of `crates/kestrike-tools/src/readiness/scan.rs` state what the scan
reads; this paragraph states where it differs from the page, as far as it is known.

`verification/readiness/gamedays.json` defines the game-day packages GD-1 to
GD-14: each names its mode (causal and rehearsal packages run in staging, a
tabletop rehearses), the hypothesis clauses with the budgets that bound them,
the injection (a fault-injection profile by its name in
`scripts/fis-profiles.json` where one applies), an oracle that shows the
intended fault was reached and the expected outcome, abort guardrails, a
restoration class and the prerequisites, a missing one reading `TBD - BLOCKS
EXECUTION`. A prerequisite names the environment or a capability the runbooks
mark blocked; the access a runbook step states for itself is the runbook's.
Packages share the budgets, and each stays null until the lead of a ticket that
needs a value sets it in a reviewed change of the catalog, with the reason in a
decision entry, as [the decision record](../DECISIONS.md) directs. A value that
the lead sets serves the packages and does not by itself lift the readiness gate
on budgets; what lifts that gate stands in its `lifts_when`. The catalog's
`run_rule` states what every run obeys: what its filled package pins before any
injection, when a phase failed to inject, and which observations grade a
clause. An oracle text that leaves a precondition unnamed is decided by that
rule. `check` refuses a class row with neither a staging citation nor a written
staging exclusion, a citation of a package that grades none of the row's items,
a class a package grades that does not cite it, a package that grades no item,
a package whose prerequisites are not as many distinct texts as
`GAMEDAY_PREREQUISITES` counts (a met prerequisite stays listed without the
marker), a bounded clause that grades a floor item, a package whose safety
floor items are not the ones `GAMEDAY_SAFETY` fixes, a tabletop item without
the `runbook` invalidator, an item without it of a rehearsal that lists a
runbook or of a package whose oracle reads the runbook index, a package item
without the `guardrail` invalidator
or, where its package names a profile, the `manifest` one, and a package that
stops or restarts hosts, a partition or an AZ (GD-2 to GD-5, GD-7, GD-10, GD-12
and GD-13) without the guardrails against a generation change and a
CreateVolume by the reconciler principal. It lists each package's blocking
prerequisites and null budgets, and a tabletop that names no runbook, under
`gamedays` and `budgets`. While the gate is unlifted it notes under `gamedays`
that it judges the definitions only; once no package is blocked, `check` admits
a lift, and `judge` grades the run records against each package's digest and
the lift against the game-day items. Filled packages and run records stay
outside the repository.

A run of `judge` whose receipt is credited against a revision is started as
`bash scripts/tool.sh --fresh-build DIR readiness judge --inputs F [--output F]`,
with DIR as [a fresh build](tools.md#a-fresh-build) states it. The shared
binary under `target/tools` follows Cargo's fingerprint, which compares file
times, and the receipt's `judge_sha256` and the judge digests of its
`owning_judges_sha256` are the build's: `judge` holds the checkout's commit and
tracked files to the inputs' revision and compares no source of the tool with
those digests. A fresh build compiles the sources that stand in the checkout, so
the code that judges is the revision's. The receipt verifier's GenMC judgment
starts `judge-genmc` from the shared binary
under `target/tools`, which no fresh build binds. The plain form below serves a look at
the record.

`bash scripts/tool.sh readiness judge --inputs F [--output F]` runs in a full
checkout of the revision it judges. It refuses a tracked file that differs from
that commit, or that an index flag hides from Git's comparison, by name. The
files that a sparse clone leaves out it refuses by their count, with no name.
It runs `check`,
then re-derives each supplied receipt through its owning judge, read-only:
the acceptance inputs through the acceptance judge of
`crates/kestrike-tools/src/acceptance/` (recovery package
campaigns go in that file, since the acceptance record owns them), a lane
whose receipt names the judged revision through the tool `verify-receipts` of the judge's own image, command `credit --receipt --read-only`
(a lane receipt of another revision reads STALE with no run of `credit`), a hit-gate
campaign through the hit gate of `crates/kestrike-tools/src/hit_gate/` and a fault-injection episode's lane
receipt through `judge_profile` of `crates/kestrike-tools/src/hardware_lane/`. `judge` checks the
manifest's registry rows in its own process, through `registry_rows` of
`crates/kestrike-tools/src/hardware_lane/registry.rs` and the loaders of
`crates/kestrike-tools/src/selector/`, at the first judgment that reaches the manifest, and keeps a
manifest the check admits. The loaders declare the inventory, so, where a required target names a
catalog job, the check refuses a catalog that holds a record the catalog's shape rule fails. Behind a
refusal or a fault of that check the next judgment that reaches the manifest runs the check again.
The limit of 600 seconds that bounded the check's Python child bounds no step of it; the selector's
reader bounds each read. A HELD episode verifies only when
it names the SHA-256 of that lane receipt, the digest of its pinned profile
row and the SHA-256 of the pinned `scripts/fis-profiles.json` bytes, which
`crates/kestrike-tools/src/fis_controller/` records in a credited episode, and when
the lane receipt's observed events witness the fault window the episode names:
a timeout after the controller's fault-start mark, then restored bytes after
its fault-end mark or the named stop under the fault. The episode's status and
verdict are the controller's attestation of what the provider reported. `judge`
checks a game-day run record against its committed package's digest. For
GD-2, the package the tool `gameday-judge` judges, the inputs entry also
pins `seal_sha256`, the SHA-256 of the evidence directory's seal as the stop
controller printed it, and names that directory under `evidence`. `judge`
reruns the judgment while it gathers the entry's evidence, whatever the record's seal reads, by
starting `bash scripts/tool.sh --fresh-build DIR gameday-judge` over the
directory with the catalog and the profiles it read, which it writes beside
the tool's record into a directory of mode 0700 that it makes under the
checkout's `target` and attempts to remove before every return, where a failed removal replaces the
rerun's result with a fault; behind the record's bindings, its grade refuses a record whose
seal differs from the pin, evidence whose seal differs from the pin, and a record that differs
from the rerun's, naming both verdicts. The launcher builds the tool for that rerun alone, from
the checkout's sources, in the directory DIR inside the rerun's own, as
[a fresh build](tools.md#a-fresh-build) states, so the rerun runs the judge of
the checked checkout and no binary an earlier build left; a cold build counts
in the rerun's time. The rerun starts that child without `BASH_ENV` and
without `SHELLOPTS`, so the shell that runs the launcher reads no startup file
and writes no trace of its commands to the standard error the refusal is read
from. The rerun reads its
child's wait status itself: a status
that another handler took or the process discarded leaves the record
unconfirmed. It admits the tool's record only at the exit the record's verdict
gives, 0 for `HELD` and 1 for any other verdict; a record at the other exit
leaves the record unconfirmed with
`the game-day judge's exit <code> contradicts its record's verdict <verdict>`.
At exit 2 it passes on the tool's refusal from the first line of standard error
that starts with `gameday-judge: ` to the end: a name the refusal quotes can
hold a line feed, and the one line the tool writes ahead of that line is the
usage line of a refused command line, which quotes no name, so no name moves
the place where the refusal starts. Either seal refusal reads MISSING; a record that differs
from the rerun's reads FAILED when the rerun reads DISPROVEN and MISSING
otherwise. Absent evidence, or evidence the game-day judge refuses, leaves a
HELD record UNVERIFIED with that reason. For every other package `judge` reads
the record's verdict as its producer attests it, and a package with no owning
judge is never VERIFIED. Each entry of `verification/readiness/gamedays.json`
names its owning judge under `judge`, by its key among the receipt's owning
judges: the judge whose rules re-derive the package's result from its run
records, `gameday-judge` for GD-2 and null for every other package today.
`check` refuses a catalog whose `judge` differs from the key `GAMEDAY_JUDGES`
of `crates/kestrike-tools/src/readiness/gamedays.rs` fixes, and the case
`an_owning_judge_off_the_receipts_keys_ends_the_import` of
`crates/kestrike-tools/src/readiness/command_tests.rs` holds each value of `GAMEDAY_JUDGES` a key of
the receipt's owning judges and `GAMEDAY_JUDGES` naming a package exactly where `CONFIRMS` holds the
function that confirms its run record by the judge's rerun. A run record reads
VERIFIED only through that function, so a package gains a judge in the field
and in the grader's rerun together. The receipt's `owning_judges_sha256`
holds the build-time digest of each of the ten modules of `OWNING`, `verify_receipts` and
`control_text` among them, and, under `gameday-judge`, the
SHA-256 of its running image that the tool printed under `--identity` when the
rerun started it, or null where no tool printed one, as at exit 126 and 127.
The digest identifies the image that ran and is no proof of the revision. A run
record of a package whose `judge` is null that would read VERIFIED after aging
reads UNVERIFIED instead, marked `unjudged` in the receipt and in the class
cells that cite it, with a reason naming the producer's verdict ("GD-14 reads
MET, unjudged: ..."); its other grades stand. An unjudged item is unresolved,
so it holds the verdict at NOT READY on a floor item and needs an accepted
exception elsewhere, and a lifted `gamedays` gate is contradicted until every
package that grades an applicable item has its judge. A package whose items
all read not applicable with an approver has no run record graded and needs
none. The package digest leaves `judge` out, so a package
that gains a judge stales no run record. Each grade read
from a run record is marked `run_record_graded`. A reviewer entry names the release
revision it graded and reads STALE under another. The inputs name the
rehearsal record of a runbook whose index entry records a rehearsal, by its
file. `judge` refuses, naming the entry, a record supplied for an entry that
records none, a record it cannot read and a record whose bytes' SHA-256 is
not the digest the entry records, with both digests. The item
`runbook-coverage` cites the source `runbooks`: `judge` grades it MISSING
while the alarm catalog is absent, holds no row or holds a ticket row whose
runbook has no index entry (a paging row with none is `check`'s refusal, and
`judge` then writes no receipt), naming each such row and, behind them, each
runbook of
the other rows that reads another grade than VERIFIED, and otherwise as the
worst of the index entries the catalog's rows name, each aged by the item's
`max_age_days`,
with every other runbook that keeps the item down named behind the worst
one's reason. `operator-procedures` cites no source
and reads MISSING: its criterion speaks of every operator action, and no
inventory of those actions exists to grade it against. `--output` names a new
path: `judge` refuses an existing entry there when its check runs ahead of the write. The write reads
the path again and refuses an entry that is no regular file; its rename replaces a regular file another
writer makes there after `judge`'s check, and a rename onto a directory is a fault. The operator
keeps other writers off that path for the run. `judge` grades every item
VERIFIED, FAILED, STALE, MISSING, UNVERIFIED or NOT APPLICABLE and writes a
receipt with each
grade, the unresolved items per domain, each class's cells by evidence kind,
each open gate with its owner, its lifting condition and its reasons, the
exception register, `recommended_verdict` and `ready`. On
the committed record with no evidence every applicable item reads MISSING,
but for `runbook-coverage`, which reads UNVERIFIED while an entry the alarm
catalog's rows name is DRAFT, and the verdict reads NOT READY. The register rejects an exception for a floor item,
and a null authority reads NOT READY. `judge` exits 0 only for READY with no
open gate and no lift the evidence contradicts. An inputs file that a rule of
the inputs check refuses ends `judge` at exit 2 with two lines on standard
error: the rule's sentence, and `readiness: the inputs file: ` with the member
at fault as a path from the file's top, what it holds and what it takes, as
`reviews[0].grade holds 'PASS', where it takes one of VERIFIED, FAILED, STALE,
MISSING and UNVERIFIED`; a list's entries count from 0. `check` and `judge`
write such a second line, `readiness: the runbook index: `, behind the refusal
of an index entry's `verified_revision` that is no commit and of a `rehearsal`
of other keys than the five it takes. Like `check`, it needs the
pinned Rust toolchain. It reads the record, the pinned files and the committed
evidence from the tree it runs in, so it runs in
a git checkout of the inputs' `revision` and refuses a checkout at another
commit or with a tracked file that differs from that commit; it asks Git for
that comparison with the clone's file monitor (`core.fsmonitor`) and its
replace refs off. It also holds
the bytes it reads to the revision's stored objects, whatever Git reports of
the checkout. For each file that its own readers and the registry check's
reader read below the checkout's top, it takes Git's blob ID of the bytes
that read returned and compares it with the ID the revision's tree names at
that path, listed with replace refs off. A read is compared at its place:
its path with the directory of the last name resolved and the last name as
the reader spelled it. A file that a reader reaches through a link, inside
the checkout or above it, is so compared under its directory's own name,
and a link that is the path's last name is compared as the link the
revision stores. The reader takes the place while it holds the file open,
and where the directory does not resolve by its name, the name the kernel
gives the open file stands in. It refuses, with exit 2, a path
whose ID differs, a path the revision stores as a link or a submodule, a
path the index holds and the revision does not, and an optional pinned file
or the runbook README that its read found absent and the revision stores;
the line names the path, the ID read and what the revision stores. It makes
the comparison once behind the checkout's check, ahead of the lanes and the
rerun, and once more behind the judgment. A filter of the clone's
`.git/info/attributes`, a line-end conversion of the clone and a file that
holds other bytes only while it is read each end the run so.
Untracked files,
such as the inputs, the evidence and the receipt, are admitted, and so is an
untracked Rust source below a crate that the sizing worksheet's scan reads. The programs
`judge` starts read their files themselves, outside this comparison: Git, the
source lister, `verify-receipts` and the rerun of the game-day judge with its
build. It runs by
hand in the readiness review, outside CI,
because its inputs are the release's receipts, which the review collects and
the repository does not hold. The receipt is a recommendation, and its reader
is the named human who authorizes each writable wave in a separate artifact.
The module documentation of `crates/kestrike-tools/src/readiness/mod.rs` states the inputs and the
grade rules.

### The game-day judge

`bash scripts/tool.sh gameday-judge --evidence DIR --record FILE`, the Rust
tool `gameday-judge` of `crates/kestrike-tools`, derives the
verdict of one run of GD-2 from an evidence directory and writes the run
record that `bash scripts/tool.sh readiness judge` reads under `gamedays`. It reads GD-2
from `verification/readiness/gamedays.json` and the fleet bounds below from
two Rust files, all of its own tree, and makes no git or network call; the
launcher first builds the tool with the pinned toolchain under `--locked`,
which fails where the tracked `Cargo.lock` does not satisfy the manifests, as `docs/agents/tools.md` states, and where it cannot download a locked package the Cargo home lacks. It creates FILE and replaces no entry, and exits 0 on a
`HELD` record, 1 on any other record and 2 when the run delivers no record.
Exit 2 acknowledges no record of this run, and an entry at FILE after it is
no judged record: one that stood before the run, one another writer made
during it (the message says it appeared), or this run's record whose removal
after a failed directory sync is not known to be durable, or whose link
returned an error behind which the tool could not compare FILE's name with the
file it wrote, could not remove that file's temporary name, or read FILE's name as absent or as another file while that
file's link count showed a link (in each
the message says it may stand). These statements assume a local file system
with POSIX file and directory sync: the look behind a link error tells files
apart by device and inode number and reads an absent name as the
directory serves it. A staging run, the
simulated rehearsal and the stop controller write the one layout below; every
file is a regular file of at most 64 MiB holding JSON or JSON lines with
exactly the keys listed, and a time is seconds on the clock `package.json`
names. A link, a special file or a directory other than `injection` and
`records` is refused. A shard name starts with an ASCII letter or digit,
continues with letters, digits, `.`, `_` or `-`, and is not `receipts`, since
it names `records/<shard>.jsonl` beside `records/receipts.jsonl`. A
fractional number's decimal value equals that of its double's shortest form
(`1.2300` is accepted, `0.10000000000000001` refused). The
subsection below states each field's type, its writer and every refusal.

| File | Keys |
|---|---|
| `package.json` | `id` (`GD-2`), `kind` (`staging` or `simulation`), `revision`, `date`, `clock`, `target` {`host`, `instance`}, `hosts`, `shards`, `witness` [{`key`, `shard`, `sha256`}], `baseline` and `run` {`start`, `end`}, `interval`, `reconciler_principal`, `working_budgets` {budget: value}, `outside` {observation: reason}, `clock_error_seconds`, optional `note` |
| `injection/roles.json` | `package_sha256`, `time`, `shards` {shard: {`owner`, `standby`, `generation`, `volume`, `attempts`}}, `standbys` {host: {`instance`, `instance_state`, `host_report`}} |
| `injection/stop.json` | `instance`, `time`, `identity` |
| `injection/stopped.json` | `instance`, `state`, `time`, `request` {`instance`, `time`, `identity`}, `launch` |
| `injection/abort.json` | `cause`, `guardrail`, `time`, `detail` |
| `injection/restoration.json` | `instance`, `state`, `time`, `reviewed_sha256` (the SHA-256 of the operator's record of GD-2's abort steps after an abort, else null) |
| `injection/watch.json` | `instance`, `state`, `from`, `to`, `reads`, `launch` |
| `injection/collected.json` | `time`, `files` {file: SHA-256} for `coverage.json`, each collected file present and each other mark under `injection/` that stood when it was written |
| `records/<shard>.jsonl` | `time`, `owner`, `standby`, `generation`, `volume`, `attempts` |
| `records/receipts.jsonl` | `time`, `shard`, `principal` |
| `activations.jsonl` | `host`, `activations` [{`shard`, `generation`, `attempt`, `time`}] |
| `witness.jsonl` | `key`, `host`, `time`, `outcome` (`hit`, `miss`, `error`), `sha256` |
| `origin.jsonl` | `time`, `key` |
| `provider.jsonl` | `event` (`volume` with `volume`, or `CreateVolume` with `principal`), `time` |
| `blockers.jsonl` | `shard`, `time`, `name` |
| `coverage.json` | {file: {`from`, `to`, `lines`}} for each collected file present |

`injection/roles.json` and `injection/collected.json` are required; the other
five marks under `injection/` are optional. `collected.json` is the stop
controller's seal of the collections and the marks, written by its `seal`
once the run window has ended; the judge refuses a collected file,
`coverage.json` or a mark whose bytes differ from the digest it names, a file
it names that is missing, and a mark it does not name, except a
`restoration.json` dated at or after the run window's end plus
`clock_error_seconds`, which `restore` may write after the
seal. An evidence directory without it is refused (exit 2). `origin.jsonl`, `provider.jsonl` and `blockers.jsonl` hold
the observations `origin`, `provider` and `re-enrollment`; a `simulation`
package names those its world lacks under `outside`, their files stand
absent, and the rules that read them read `outside`. A package whose `hosts`,
`shards` or `witness` list holds more entries than its bound in
`FLEET_BOUNDS` is refused once `package.json` is decoded, before any entry is
checked against the schema, put in a set or used to lay out files. The zone's
fleet directory refuses a listing of more than `MAX_HOSTS` hosts
(`crates/kestrike/src/failover/zone_loop/directory.rs`) or `MAX_SLOTS`
shards (`crates/kestrike/src/failover/standbys.rs`), and the judge bounds
`hosts` and `shards` by those constants. No record declares a count of
witness keys, so the judge bounds `witness` by `MAX_SLOTS` too, a working
value in keys: one key for each shard a zone may hold. The judge compares GD-2's five
clauses with their bound names, its eight guardrails and both oracle texts
with the texts its eleven rules were written from, and exits 2 on any
difference. The record holds `id`, `mode` (`causal` for `staging`,
`simulation` for `simulation`), `kind`, `revision`, `date`, `run_status`,
`verdict`, `package_sha256` (the SHA-256 of `package.json`), `catalog_sha256`
(the package digest `readiness check` reports), `reach`, `abort`, `rules`
(each rule's `result`, `text`, `guardrail`, `past_stop_condition` and
`detail`), `budgets` (each bound's `value` and `source`), `seal` (the SHA-256
of `injection/collected.json` and its `time`) and `result`. While
GD-2 is blocked, `readiness judge` reads a `HELD` staging record as
UNVERIFIED, and it refuses a `simulation` record under a staging item.
`cargo test -p kestrike-tools --lib -- gameday::` runs the library's cases
over the committed fixture `scripts/gameday-fixtures/held/` and the copies
they plant, and `cargo test -p kestrike-tools --test tools -- gameday_judge::`
starts the binary Cargo built. The `workspace` job runs them with every case of
the crate once its workflow is enabled, and no CI job runs them until then. The
pre-push hook runs both, built into `target/tools`, at a tip
that holds `crates/kestrike-tools/tests/gameday_judge.rs`, for a push that
changes a file at or under `crates/kestrike-tools/src/gameday/`,
`crates/kestrike-tools/src/restart/`, `crates/kestrike-tools/tests/restart/`,
`crates/kestrike/src/restart/` or `crates/kestrike-tools/tests/stand_in/` (the restart helper, its
shared token code and the stand-in writer it imports from), or changes
`crates/kestrike-tools/src/tools/gameday_judge.rs`,
`crates/kestrike-tools/src/host_stop/files.rs`, that file of cases, a path
under `scripts/gameday-fixtures/`, `scripts/fis-profiles.json`,
`verification/readiness/gamedays.json` or a file that declares one of its
`FLEET_BOUNDS`. The cases of the readiness rerun in
`crates/kestrike-tools/src/readiness/rerun_tests.rs` and
`crates/kestrike-tools/tests/readiness_admission.rs` start a stand-in in the launcher's place.

A refused command line exits 2 with the usage line and
`gameday-judge: error: <words>`, and a host other than Linux exits 2 with
`gameday-judge: error: the judge needs Linux`; neither writes a record.
Every other exit 2 writes its reason as `gameday-judge: <reason>` and a line
feed; the reason spans more than one line where it quotes a name that holds a
line feed. The reason ends in `; no record written` except in two cases, in
each of which this run's record may stand at FILE: the record was linked at
FILE, the directory sync failed and the record's removal is not known to be
durable; or the link to FILE's name returned an error and the tool could not
compare FILE's name with the file it wrote, could not remove that file's temporary name, or read FILE's name as absent or as
another file while that file's link count showed a link, so the link's outcome
is not known.
The tool publishes the record as a new file of a random name in FILE's
directory, synced, then linked to FILE's name, which fails where an entry
stands there, and the directory synced. Behind an error of that link the tool
reads FILE's name once in the directory it holds open, with no link followed,
and compares it with the device and inode number of the file it wrote, which
it keeps open through that read, so the number stays that file's:
where they are equal the link was made and the publication goes on; where
FILE's name is absent the run ends with the error's line, which for the error
"the name exists" is the line of an entry that appeared; where another file
stands there it is left as it stands, and the run ends with the line of an
entry that appeared. Ahead of either of those two ends the tool removes the
random name, which its message calls the temporary name, and then reads the link count of the file it wrote, which is 0 once
no name holds the file: a count above 0, a removal that fails for another
reason than a name already gone, or a count that cannot be read, leaves the link's
outcome unknown, and the run ends naming the record that may stand. Behind a removal that fails, the file can stay in FILE's
directory under that name, a dot, FILE's last component, a dot and 16 hexadecimal digits, and it is no judged record. The look
tells files apart by device and inode number, so
on a network file system whose client folds inode numbers or serves a name
from its cache it can read another writer's file as this run's record. On a file system that keeps an open file under
another name when its last name is removed, the count stays above 0 behind the removal, and a failed link whose name
reads absent or as another file ends naming the record that may stand. Three arguments serve
the tools `readiness` and `readiness-admission`, each of which starts the tool for its
rerun, and change nothing of the judgment: `--catalog CATALOG`
and `--profiles PROFILES` name the game-day catalog and the fault-injection
profiles in place of `verification/readiness/gamedays.json` and
`scripts/fis-profiles.json` of its tree, and `--identity` prints `sha256`, a
space and the SHA-256 of the running binary as one line on standard output
before it reads the catalog or the evidence, and exits 2 where the write of
that line fails. A standard output that is closed when the tool starts takes
the line without a failure, since the Rust runtime opens `/dev/null` in its
place. A panic inside the run exits 2 with the one line
`gameday-judge: panic: <message>; no record written`. The tool trusts the
evidence directory and FILE's directory that its caller names: it checks the
owner of neither.

#### The evidence layout, the rules and the record

The judge follows this statement; its names in capitals are constants of
the tools library's `crates/kestrike-tools/src/gameday/`.

```text
The evidence directory. Every file is UTF-8 JSON (`.json`) or JSON lines (`.jsonl`, one object per line, each line
ending in a newline), a regular file of at most FILE_LIMIT (64 MiB) bytes; a link or a special file in DIR, or a
directory other than `injection` and `records`, is refused. Every object holds exactly the keys listed, decoded with
distinct keys; NaN, infinities, a number beyond a double's range or with an exponent `decimal` cannot hold, and a
fractional number whose decimal value differs from that of its double's shortest form are refused, so each number
decodes to its literal's value. A time is seconds on the clock `package.json` names: a JSON number of at most 2^53 in
magnitude; a positive number (`interval`, a working budget, a catalog budget) is one too. Every text (a host, shard,
key, instance, principal, volume, state, report, identity, clock, reason, blocker name, note or detail) holds a
character other than whitespace and has no lone surrogate, so it UTF-8 encodes; a shard starts with an ASCII letter or
digit followed by letters, digits, `.`, `_` or `-`, and is not `receipts`, since it names `records/<shard>.jsonl`
beside `records/receipts.jsonl`. A `generation` is an integer from 1 to 2^32 - 1, a record's `attempts` from 0 to
ATTEMPTS_MAX (2^31 - 2), an activation's `attempt` (the activated epoch) from 0 to 2 x ATTEMPTS_MAX, and a line count
from 0 to 2^53. Windows are half-open: a time t lies in [start, end) when start <= t < end. No other file or directory
stands in DIR, which the judge names by its last component and opens following no link there (`link`, `link/` and
`link/.` alike); an empty name is refused.
  package.json              {id, kind, revision, date, clock, target, hosts, shards, witness, baseline, run, interval,
                             reconciler_principal, working_budgets, outside, clock_error_seconds} and optionally
                             `note`, a text (a synthetic
                             fixture says so there). `id` "GD-2"; `kind` "staging" or "simulation"; `revision` the
                             40-hex commit the run ran; `date` YYYY-MM-DD; `clock` the clock's name; `target` {host,
                             instance}, the host the run stops, one of `hosts`; `hosts` and `shards` every host and
                             shard of the zone, distinct; `witness` [{key, shard, sha256}], distinct keys, each the
                             SHA-256 (64 lowercase hex) of the key's bytes recorded before the fault from a reference
                             outside the cache; `baseline` and `run` {start, end}, the baseline window and the run
                             window, the baseline ending at or before the stop and at or after the run window's
                             start, and the run window holding the stop; either window may start first;
                             `hosts` holds at most the MAX_HOSTS and `shards` at most the MAX_SLOTS that their
                             FLEET_BOUNDS files declare, the bounds the zone's fleet directory refuses a longer
                             listing by, and `witness` at most MAX_SLOTS keys, a working value; a longer list is
                             refused after the file is decoded and before any of its entries is checked;
                             `interval` the seconds of one origin-rate interval, positive, a whole number of which
                             spans the run window; `reconciler_principal`; `working_budgets` {budget: positive
                             number}, a working value for a budget GD-2's clauses name; `outside` {observation: reason}
                             with observations of OBSERVATION_FILES, empty for `staging`; `clock_error_seconds` a
                             number >= 0, 0 for `simulation`, the largest difference between two writers' clocks the
                             operator vouches for. `package_sha256` is the SHA-256 of this file's bytes.
  injection/roles.json      {package_sha256, time, shards, standbys}: the package's digest; the read's time, before the
                             stop; `shards` {shard: {owner, standby, generation, volume, attempts}} for exactly the
                             package's shards, each equal to its last version stamped before `time` by more than
                             `clock_error_seconds` (at or before `time` when that is 0) or to a version stamped
                             within `clock_error_seconds` of `time` (`standby` a host or null; `generation` and
                             `attempts` counts);
                             `standbys` {host: {instance, instance_state, host_report}}, the control plane's state of
                             each standby host of the target's owned shards (`running` when running) and the host's own
                             report (`healthy` when healthy). Required.
  injection/stop.json       {instance, time, identity}: the stop request. Optional.
  injection/stopped.json    {instance, state, time, request, launch}: the control plane's report, `state` "stopped"
                             when the
                             instance stopped, its record of the stop request {instance, time, identity}, read apart
                             from the stop request's reply, and `launch`, the time of the instance's last launch
                             as the record that showed the stop dates it. Its `time` is "the stop" when it names the target's
                             instance `stopped`: the injection has occurred when the instance is reported stopped, and
                             every window that starts at the stop starts there; any other report gives no stop.
                             Optional.
  injection/abort.json      {cause, guardrail, time, detail}: `cause` one of CAUSES, `guardrail` one of GD-2's guardrail
                             texts when `cause` is "guardrail" and null otherwise, `detail` a text or null. Optional.
  injection/restoration.json {instance, state, time, reviewed_sha256}: the instance `stop.json` names (the target's
                             with no `stop.json`) observed `running` again, at or after the stop request, the abort
                             mark and a stopped report of that instance read inside the run window, where they stand,
                             and the SHA-256 of the
                             operator's record that GD-2's abort steps were done before the start: 64 hex digits when
                             `abort.json` stands, null when it does not. A `time` at or after the run window's start and
                             less than `clock_error_seconds` after its end ends observation (the rules' common part
                             below). The controller's `restore` writes the mark only behind a status read that found the
                             instance running, with both checks `ok`. The wall reading of that read is not recorded, and
                             `time` is no evidence of a status read at that instant, nor of a stop that lasted up to it.
                             `time` is the later of two times: the instance's launch record's time less the clock
                             difference that the controller admits, and the latest of the stop request, the stopped
                             report and the abort mark. Where a stopped report stands, `restore` admits only a launch
                             record whose time is no earlier than the report's less that difference. Where none stands, it
                             admits only one whose time is later than the abort mark's plus that difference, unless the
                             abort mark's detail opens with `no stop request was sent` and `; `: then it asks no fresh launch.
                             So `time` is the bound computed from the last launch and these marks, not a measurement of
                             the first return. A launch ahead of the last one does not enter it. `time` is the abort
                             mark's own where a stopped report stands, where the abort mark is the latest of the three
                             marks, and where the last launch's time less that difference is no later than the abort
                             mark, all three together. And behind a request that was never sent `time` may date no start
                             at all.
                             Where it ends observation, the cut lies at `time` less `clock_error_seconds`, whichever of
                             these times it is. The witness rows of a staging run date when the client sent each
                             GET, and this mark does not. Optional.
  injection/watch.json      {instance, state, from, to, reads, launch}: the controller's reads of the target's status
                             behind
                             its stop, `instance` the target's, `state` "stopped", `from` and `to` the times of the
                             first and the last read that showed it stopped with no start since the stop, `reads`
                             their number, at least 1, one read holding one time in both, `launch` the time of the
                             instance's last launch as those reads date it, equal to the stopped report's `launch`.
                             It follows a stopped report of the target's instance, at or
                             before `from`, and its `to` is at or before the seal's `time`. A `to` less
                             `clock_error_seconds` at or after the end of observation shows a staging day's target
                             stopped to that end (the rules' common part below). Optional.
  injection/collected.json  {time, files}: the controller's seal of the collections, `time` at or after the run
                             window's end and each `coverage.json` span's `to`, `files` {file: sha256} for
                             `coverage.json`, each file `coverage.json` names and each other mark under `injection/`
                             that stood when the seal was written, the SHA-256 of its bytes. `time` is the seal's
                             start: the stop controller's one wall reading as `seal` begins, ahead of its lock and its
                             file checks; a simulation export writes the run window's end there. A named file that is
                             missing, a mark it does not name (a `restoration.json` dated at or after the run window's
                             end plus `clock_error_seconds` excepted) and a file whose bytes differ from its digest are
                             refused, collected files before the marks and `coverage.json`. Required.
  records/<shard>.jsonl     one per package shard: each committed version of the shard record over both windows, in
                             commit order (times never decrease): {time, owner, standby, generation, volume, attempts}.
  records/receipts.jsonl    each replacement receipt: {time, shard, principal}.
  activations.jsonl         one line per host, at most one each: {host, activations}, `activations` a list of {shard,
                             generation, attempt, time}, `attempt` the activated epoch, twice the record's attempt
                             counter, each activation the host made over both windows. A package host with no line
                             has missing activation records.
  witness.jsonl             each GET of a witness key from the stop request on, in send order (times never decrease,
                             none before `stop.json`'s time by more than the clock error), `time` the client's send
                             time (one time per GET, so the
                             judge sees no latency): {key, host, time, outcome, sha256}, `outcome` one of OUTCOMES
                             (`hit` and `miss` are answers of the host, a `miss` one that holds no object, and a GET
                             that the host did not answer is an `error`), `sha256` the
                             SHA-256 of the bytes received, 64 hex for a hit and a digest or null otherwise.
                             The simulated fleet's export does not keep the first sentence in two points, and its
                             package says so. It holds the GETs of the recoveries' sweeps alone. And it stamps every row
                             of a recovery's sweep with one round, the round in which that recovery's client session
                             became active, which is a lower bound for the send round of each GET of the sweep. The
                             package calls it the send round of the sweep's first GET; the fleet's host loop sends that
                             GET in that round or, where it was sweeping another recovery in that round, once that sweep
                             has ended. That is a fault of the export and lowers no demand: the first sentence stands
                             whole for every package. Of a GET that the export lists, its stamp shows only that the GET
                             was sent no earlier than that round. So a judgment takes nothing from a row of this export
                             for the GET's own send time, and nothing for a GET that the export leaves out.
                             For a pin and a hit, both `sha256`s must cover exactly `metadata || body`, payload
                             `[0, M+B)` in offset order, `M` and `B` as specified by the reference outside the
                             cache or, when hashing the bytes received, by the GET's bound manifest; no headers
                             or padding.
  origin.jsonl              each origin request over both windows: {time, key}. Observation `origin`.
  provider.jsonl            each volume created in the run window, {event: "volume", volume, time}, and each
                             CreateVolume call, {event: "CreateVolume", principal, time}. Observation `provider`.
  blockers.jsonl            each named blocker: {shard, time, name}. Observation `re-enrollment`; a standby's enrollment
                             is read from `records/`.
  coverage.json             {file: {from, to, lines}} for exactly each `records/` file, `activations.jsonl`,
                             `witness.jsonl`, `origin.jsonl`, `provider.jsonl` and `blockers.jsonl` present: the span its
                             collector covered (`from` <= `to`, on the package's clock) and its line count, which equals
                             the file's, and its `to` at or before the seal's `time`. A span that does not cover the
                             window a rule reads leaves the rule unobserved: the run window up to the end of
                             observation, the baseline window too for
                             origin-load and for the versions and activations one-owner-per-tenure reads, which
                             both read from the earlier of the two windows' starts, for `witness.jsonl` and
                             `origin.jsonl` as the two witness rules and origin-load read them, and for
                             `blockers.jsonl` as standby-again reads it, the span from the
                             clock error before the stop on when that precedes the start the rule reads from, and
                             for a
                             shard's `records/` file the span from the roles read on when that read precedes the
                             window. A version or an activation stamped within the clock error before the
                             reference's stamp (the roles read, or the stop behind a roles read at or after it) may
                             follow the reference, so a shard's `records/` file, and `activations.jsonl` for
                             one-owner-per-tenure, are needed from the clock error before that stamp when that
                             precedes the span above. A rule that reads a collection ending before the end of
                             observation is judged as if observation ended at the earliest such end: a contradiction
                             the collected rows show still stands, a row of a longer collection after that end
                             included, and a rule that needs a row past that end (a first hit, an enrollment, a
                             takeover's end state, the version an activation is made under) reads unobserved.
                             standby-again is contradicted by the absence of an enrollment and a blocker alone, so
                             over a collection of its that starts after the span above it reads unobserved where
                             the collected rows would contradict it. So do witness-first-hit and
                             no-origin-before-hit over a `witness.jsonl` that starts after it: they take a key's
                             first collected hit as its first, and the log may lack an earlier one. A hit or a miss
                             that the stopped target gives a GET sent at or after its stop reads one collected row,
                             so over such a log it still contradicts witness-first-hit, with those answers alone as
                             the rule's detail.
A file of an observation the package names in `outside` stands absent, with no coverage entry. Every other file above is
required, except the five optional marks under `injection/`. The writers: `package.json` and `coverage.json` the
operator; `injection/` the controller, `collected.json` by its `seal` once every collection is in DIR; `records/` the
operator's collection of the store; `activations.jsonl` the hosts; `witness.jsonl` the client; `origin.jsonl` the
origin; `provider.jsonl` the provider; `blockers.jsonl` the hosts and the reconciler. Stamps of one writer compare
exactly. Two stamps of different writers within `clock_error_seconds` of each other, a difference of exactly that
bound included, are undecided, and the rule that reads the comparison reads
unobserved: a witness GET against the stop or its
shard's takeover write, an origin request against the stop or a first hit, an enrollment or a blocker against the
drain's ends, an activation against the reference of its shard, and one by the stopped target against the stop, the
shard versions against the roles read and the
stop. A roles read that names a version within the clock error of it is ordered against that shard's other versions by
commit order (the rules' common part below). The judge opens DIR and its two directories once,
following no link, lists each directory and reads each file relative to the directory it listed, and reads
`package.json` first: every other listed path, and every required path missing from the listing, is checked against
the layout it names before any of them is read. The catalog and `scripts/fis-profiles.json` are parsed by
`parse_input` of `crates/kestrike-tools/src/gameday/judge.rs` as UTF-8 JSON with distinct keys, as the
library `readiness` reads them, except that the library skips a leading UTF-8 byte order mark and the
judge does not.

What the record vouches for. The judge derives each rule's result from the row files under the committed GD-2 texts. It
refuses a file, host, shard or key outside the package's lists, a package off the digest `roles.json` carries and a
coverage count other than its file's. Four statements it takes as their writers' declarations and checks for shape
alone: that `hosts` and `shards` are every host and shard of the zone, that each collected file held every row of the
span `coverage.json` names when the controller sealed it, that the run ran `revision` on `date`, and that
`reviewed_sha256` names the operator's record. `injection/watch.json` is a fifth, the controller's: the judge
holds its instance, its times, its launch and its bytes to the stopped report and the seal, the evidence holds none of the
provider's replies behind its reads, and the provider publishes no bound on how long after a start a reply still
shows the instance stopped with its earlier launch, so a `HELD` staging day rests on those reads as the controller
counted them. The seal binds each collected file, `coverage.json` and each mark that stood to the bytes the
controller read after the run window's end: a row removed from a collection after the seal, with its count lowered to
match, a span widened after it, or an abort or restoration mark removed, added or changed after it, changes what the
seal names, and the judge refuses it. A restoration dated at or after the run window's end plus
`clock_error_seconds` may stand unsealed. The seal itself is a file
of DIR, checked for shape: a seal removed and written again over changed files, by the controller or another writer,
reads to the judge as the first one does. The record carries the SHA-256 and time of the seal the judge read, and a
`seal` that wrote that mark printed the same digest; the digest `seal` prints for a mark that may stand is of the bytes
of that attempt.
The inputs file of `readiness judge` pins the printed digest as GD-2's `seal_sha256`, outside DIR, and `judge`
refuses a record or a directory whose seal differs from it, so a second seal over changed files is told from the first
there, and a record of the judge run alone establishes no origin of DIR. The run's producers write every file of DIR,
so a directory with a shard, a row or a date left out or changed reads as an honest one does, and a `HELD` record states
that the evidence delivered meets GD-2's oracle. The record's `package_sha256` covers `package.json` alone (the lists,
the revision and the date): `readiness judge` compares it with its inputs entry, which binds them when that entry's
digest was taken from the package as filled before the injection, and compares `revision` with the release revision.
`coverage.json`, the row files and the marks stand in the seal's digests, inside DIR, and the record's `seal` carries the seal's
own digest; `reviewed_sha256` stands in the seal's digest of a sealed `restoration.json`, and in no digest of an
unsealed one. While GD-2 is blocked, `readiness judge` grades
a `HELD` staging record UNVERIFIED.

GD-2's texts. The judge holds the five hypothesis clauses with their bound names, the eight guardrail texts, and the
SHA-256 of `oracle.reach` and of `oracle.expected` its rules were written from (`WRITTEN_CLAUSES`, `WRITTEN_GUARDRAILS`, `WRITTEN_REACH` and
`WRITTEN_EXPECTED` of `crates/kestrike-tools/src/gameday/`), and a catalog that holds any other text, or
GD-2 under another mode, is exit 2. `prerequisites`, `runbooks` and the budget values are read as they stand. A bound is
the catalog's budget value, null or a positive number; where that is null, the package's working value; with neither, a
rule it bounds reads unobserved.

Reach (`oracle.reach`, with "several" read as at least MIN_OWNED and "others" as at least MIN_STOOD, working values):
the target owns at least MIN_OWNED shards in `roles.json` and is the standby of at least MIN_STOOD; each owned shard
names a standby other than the target; each such standby host has a `standbys` entry reading `running` and `healthy`
with an instance other than the target's; and the stop is shown. The stop is shown when the roles were read before
the stop and at or after the baseline window's start; each shard's `records/` collection spans the roles read to the
stop request, from `clock_error_seconds` before the read to `clock_error_seconds` after the request; no version
committed
from the roles read to the stop request, or stamped within `clock_error_seconds` of either, names another owner or
standby than `roles.json`; `stop.json` names the target's instance; and
`stopped.json` names it `stopped`, records a request of the same instance and identity as `stop.json` at a time within
`clock_error_seconds` of its (equal when that is 0), and was read at or after the request and before the run window's
end. Any of these unmet fails to inject. The conditions read before the stop (the roles, the standbys' states and
reports) are `roles_reach`, a function of the roles mark and the package alone, which the stop controller calls before
it sends the stop and the reach calls too. A shard with no version the roles read can have seen and that equals it
is read from `roles.json` and every version of its file after it, behind a late roles read too: each version follows
the read, and the read follows the stop on the controller's own clock. The version such a late read names is the
shard's state at the stop where the file's span starts at or before `clock_error_seconds` before the stop and the
file cannot lack that version behind its end; where the span starts later, or the file may lack it there, that
version may follow the stop, and the shard meets no guardrail of others-keep-owner and is not refused for a
missing witness key. That holds where what is read of the file would
hold the version the read names, which is stamped at most `clock_error_seconds` after the read: where the file's
collection ends before that stamp, or the end of observation lies at or before it, a version of the file may precede
the named one, none is read as later, and each rule that reads the shard's versions reads unobserved unless another
row contradicts it. A shard whose late roles read names a
version committed after the stop, with none before the stop, takes its first version
as the reference, and its later versions after it. The judge compares a standby's reported instance with the
target's alone: the package maps no other host to its instance. Each owned shard needs a witness key, owned as the
reference version reads (the last version before the stop for a late read, and then only a shard that each version
the stop may follow names the target's).

The eleven rules (RULES). The target "owned" a shard, or "stood by" for it, as `roles.json` reads. The successor of a
witness key is the standby `roles.json` names for its shard, which the target owned. An owned shard's takeover write is
its first version in commit order after the roles read and before the end of observation naming an owner other than
the target; the rules that read the versions from it on read them in commit order from it. Rules 2,
4 and 11 read each shard's versions before the run window's end from a reference version on: from a roles read before
the stop, the version of `roles.json` and the versions committed after the version the read names; from a read at or
after the stop that names no version of the shard's file it can have seen, the version of `roles.json` and every
version of the file (none where the file may lack the version the read names, as the reach's part states); from any
other read at or after the stop, the last
version committed before the stop (the shard's first version where it has none, `roles.json` where the end of
observation precedes every version) and the versions from the stop on.
After such a
read a version stamped within the clock error of the stop may be that last version or may follow the stop, so the stop
has one place for each such version: a rule is disproven on a shard when the versions contradict it at every place,
unobserved when they do at some, and held when they do at none; others-keep-owner names its guardrail when it is met
at every place. The version
a roles read names is the first in commit order that equals `roles.json` among the shard's last version stamped
before the read by more than the clock error and its versions stamped within the clock error of the read, so a version
committed after it is read even when its stamp precedes the read; a shard with no such version has every version read.
With no clock error a version stamped at the read's own stamp precedes the read.
The search starts from the last version surely before the read, and behind a late read the reference is the last
version surely before the stop. A version is that one only where it is stamped at or after its file's `from`: between
an earlier row and `from` a later version may be missing, and a version that may be missing there may be stamped
before any collection starts, where no coverage span asks for it. So where a file covers no version surely before
the read and versions of it precede the one the read names, a version the file lacks may be the one the read saw and
those versions may follow the read; and where behind a late read that names a version of the file the file covers
none surely before the stop, the shard's state at the stop is not read, and no version before the file's span stands
as the reference unless it surely follows the stop. The stop may still follow a version before the span, or one the
file lacks, so what holds at each place the file gives need not hold at every place of the stop: such a shard meets
the guardrail of others-keep-owner at no place, and it is not refused for a missing witness key. The same holds for
a shard whose late read names no version of its file where the file's span starts after `clock_error_seconds`
before the stop, or where the file may lack the named version behind its end: the version the read names may
follow the stop. Each rule that
reads such a shard's versions reads unobserved unless a row contradicts it. A read
that names no version of a file whose last version before it precedes the file's span is not refused: it may name a
version the span lacks, and of the versions behind that last one those stamped at or after `from`, or surely after
the read, follow it. The same holds behind a version the read names: a version behind it that precedes the file's
span follows the read only where its stamp surely does.
The end of observation is the run window's end, or, when the time of `injection/restoration.json` lies at or after the
run window's start and less than `clock_error_seconds` after its end, that time less `clock_error_seconds`: the fault is over when the instance runs again, and a row stamped by
another writer within the clock error of the controller's restoration is undecided. No rule reads a line of `records/`,
`activations.jsonl` (each activation by its own time), `witness.jsonl`, `origin.jsonl`, `provider.jsonl` or
`blockers.jsonl` at or after the end of observation, a row's time and that end compared as the decimal values their
digits state; each window below that ends at the run window's end reads up to
the end of observation, and a coverage span needs to reach that end alone. A rule whose window or deadline that end
leaves open reads unobserved, unless a line before it contradicts the rule, and that contradiction is kept; a rule
whose window closed before it is judged as stated. Eight rules read the run window to its end, so under an earlier end
of observation they read unobserved unless disproven (takeover's end state is then not read; a takeover write's other
generation or volume still contradicts it). The other three are judged on the lines before that end: standby-again,
where a drain that ends within the clock error of the end of observation, or after it, is open; witness-first-hit and
no-origin-before-hit, where a requested key with no first hit before the end leaves them unobserved, and a takeover
write or first hit that is not read counts as at the end of observation. Origin-load keeps the run window's intervals,
the stop's cut interval joined to the next as planned. A restoration at or after the run window's end plus
`clock_error_seconds` changes nothing.
A `staging` day whose stop is reported before the end of observation is held over that end only where the target is
read stopped to it: `injection/watch.json` stands and its `to` less `clock_error_seconds` is at or after the end of
observation. One read is enough, a read long behind that end included: the mark's `launch` equals the stopped
report's, the provider dates there the instance's last launch, and so no start lies between the stop and the read.
Without the mark, or with one whose reads end earlier, each of the eight rules that read the run window
to its end reads unobserved unless a line contradicts it, with the absent or short watch as its detail (takeover's
end state is then not read, as under an earlier end of observation); the other
three are judged as stated. A restoration at or after the run window's end shows the target running then and does not
show it stopped before, so it stands in for no read. The controller's status read shows the target
running; its wall reading is not recorded. The mark's `time` is the bound that the layout states for
`injection/restoration.json`, and is no evidence of a status read at that instant.
Under an earlier end of observation the eight rules read
unobserved for the restoration, as above. A `simulation` export carries no watch mark and its rules read without
one.
  takeover               clause 1: each owned shard's last version before the run window's end names its standby as
                         owner at the generation and volume of `roles.json`, and its takeover write and each later
                         version before that end name that generation and volume. The last version is one stamped
                         at or after its file's `from`; with none the shard ends as `roles.json` names it, since a
                         version before the span may be followed by one the collection lacks.
  others-keep-owner      clause 2: every version a shard the target did not own holds after its reference names the
                         reference's owner, and names the target standby only where the shard's last reference
                         version does; a change of owner of a shard with no role on the target meets the guardrail
                         "a takeover of a shard with no role on the stopped host", and a version that names the
                         target standby meets none.
  no-volume-created      clause 3: `provider.jsonl` holds no volume created in the run window and no CreateVolume call
                         by the reconciler principal in it, the guardrail "any CreateVolume by the reconciler
                         principal".
  no-generation-change   clause 3: every version after its reference holds the reference's generation; guardrail "any
                         generation change".
  one-owner-per-tenure   clause 3 and the expected outcome's last two clauses: the version `roles.json` pins and the versions
                         of a shard before the run window's end name one owner per (generation, attempts); each
                         activation (shard, g, a) after the reference and before that end has an even epoch a >= 2, is
                         made by the host a version of that shard names owner at generation g and attempts a / 2, and
                         is the tenure's only activation; two activating hosts meet the guardrail "two hosts
                         activating one tenure of a shard". A conflict counts when one of its versions or activations
                         follows the reference (after a roles read before the stop, from the stop for a late read);
                         earlier ones are compared against. An activation stamped at the reference's stamp
                         follows it. An activation within the clock error of the reference is
                         undecided: one that breaks the epoch or owner rule, or repeats a tenure activated only
                         before the reference, leaves the rule unobserved. An activation that no version read names
                         its host owner for contradicts the rule where its shard's versions are read to the run
                         window's end and the activation precedes the end of each collection the rule reads; under a
                         restoration that ends observation, or where that shard's `records/` collection ends early,
                         the owning version may stand unread and the rule reads unobserved. An activation by the
                         stopped target stamped at or after its stop contradicts the rule, also where a version
                         names the target owner of that tenure and the tenure began before the collection; one
                         within the clock error of the stop leaves the rule unobserved. The rule reads the stop
                         for this from a stopped report read at or after `stop.json`'s time, where `stop.json`
                         names the target's instance. With nothing
                         contradicted, a package host with no activation line leaves it unobserved. The rule
                         compares the versions and activations of both windows, so a `records/` file or the
                         activations collected from after the earlier of the two windows' starts leave it
                         unobserved; an owner
                         named or a tenure activated only before the collections start is outside what it compares.
  standby-again          clause 4: each shard the target owned or stood by for has, within the drain and before the run
                         window's end, a version naming a standby other than the target and the version's owner, or a
                         line of `blockers.jsonl`, a stamp of another writer than the drain's start counting only
                         beyond the clock error inside each end. The drain is [start, start + bound]; it starts at
                         the later of the
                         stop and an owned shard's takeover write, and at the stop for a stood-by shard. An owned shard
                         with no takeover write starts no drain and reads unobserved; a drain that ends at or past the
                         run window's end with neither reads unobserved; guardrail "a shard without a standby or a
                         named blocker past the re-enrollment drain".
  origin-load            clause 5: for each interval [run.start + i * interval, run.start + (i + 1) * interval) of the
                         run window, the origin requests at or after the stop over the part of the interval from the
                         stop on, as a rate, less the baseline window's rate, stay within the bound. The part of the
                         interval that holds the stop after the stop joins the next interval, so no graded span is
                         shorter than one interval, unless the stop lies in the last interval, which is graded over
                         [stop, run.end); with no stop the whole run window is read. A request within the clock error
                         of the stop is undecided and is counted, as a possible request, in the interval its stamp
                         falls in or in the first graded interval, whichever is later. One stamped inside the
                         baseline window is a request of the baseline where it precedes the stop and a possible
                         request where it follows it, never both: an interval's requests surely after the stop are
                         compared above the baseline's rate over every request stamped in its window, and those
                         with its possible requests above the baseline's rate without the possible ones. An interval
                         that passes the bound only in the second comparison leaves the rule unobserved, a later
                         interval with no possible request of its own included. The arithmetic is exact
                         over the decimal values; guardrail "the
                         zone's origin request rate above its baseline past the origin-load budget".
  witness-first-hit      the witness sentence of `oracle.expected` and its last clause: each requested witness key's first hit in the run
                         window is served by its successor with the pinned digest, at or after its shard's takeover
                         write; a key requested and never hit in the window contradicts it (leaves it unobserved
                         under an earlier end of observation); a key never requested leaves it unobserved. A GET
                         within the clock error of the stop, one stamped before the run window's start included, is
                         no request after it: a hit among such GETs, which may
                         be the first hit after the stop, or a key with no other GET leaves this rule and the next
                         unobserved, and any other key is judged on its GETs beyond the clock error. A hit or a miss
                         that the stopped target gives a GET sent at or after its stop contradicts the rule, whatever
                         the key's first hit; one sent within the clock error of the stop leaves it unobserved, and a
                         row whose outcome is `error` is no answer. A row holds its GET's send time and no time of
                         its answer, so the rule dates an answer by its request. A row of the simulated fleet's export
                         holds a lower bound for its GET's send time, as the layout states for `witness.jsonl`, and
                         shows the rule no more than that bound does.
  no-origin-before-hit   the same sentence: no origin request for a requested key in [stop, its first hit), or [stop,
                         run.end) when it has none; a key never requested leaves it unobserved. It reads the first
                         hit's time alone: a first hit within the clock error of its shard's takeover write leaves
                         witness-first-hit unobserved and this rule judged.
  no-replacement-receipt guardrail "any replacement receipt written by the reconciler principal", over the run window.
  changes-hands-once     guardrail "a shard that changes hands twice": no shard's owner changes more than once over its
                         versions after its reference, counted from the reference's owner.
The safety rules are no-volume-created, no-generation-change, one-owner-per-tenure, no-replacement-receipt and
changes-hands-once. A rule reads `held`, `disproven`, `unobserved` or, for a rule that reads an observation the
package names outside its world, `outside`. A rule's guardrail is named when the evidence meets its condition, and the
record names it as a run that went on past its stop condition unless `abort.json` names that guardrail as its cause.

The record, written as sorted JSON with one space of indent and a final newline, so two runs over one directory are
byte-equal:
  id, revision, date      the package's; `mode` "causal" for a `staging` package and "simulation" for a `simulation`
                          one, set by `kind` alone; `kind` the package's kind.
  run_status, verdict     by the first row that applies, in this order. Reach unmet: FAILED_TO_INJECT, INCONCLUSIVE, and
                          HALTED, DISPROVEN when a safety rule of RULES is disproven; the other rules then read
                          unobserved, since the phase grades none of its clauses. The guardrails of others-keep-owner
                          and origin-load are still read, and that of standby-again when the stop is shown; a met one
                          adds the observations behind it to the rule's detail. `abort.json` with the
                          reach met, before or after the stop request (`abort.before_stop` tells which): HALTED,
                          DISPROVEN with a rule disproven, else INCONCLUSIVE. A rule disproven: COMPLETED, DISPROVEN.
                          A rule unobserved: COMPLETED, INCONCLUSIVE. Else COMPLETED, HELD.
  package_sha256          the SHA-256 of `package.json`'s bytes.
  catalog_sha256          the library's `package_digest` over GD-2 with the run rule and budgets of the catalog the
                          tool read, the digest `readiness check` reports; a working budget leaves it
                          unchanged.
  rules                   {rule: {result, text, guardrail, past_stop_condition, detail}}: `text` the hypothesis clause,
                          the guardrail or the witness sentence that names the rule (the rule table above names each
                          further clause of `oracle.expected` that the rule judges), `guardrail` the guardrail text
                          whose condition the evidence meets or null,
                          `past_stop_condition` true when that guardrail is met and `abort.json` names another cause or
                          stands absent, `detail` a list of the observations behind the result.
  reach                   {met, detail}; `abort` {cause, guardrail, before_stop} of `abort.json`, `before_stop` true
                          for a mark earlier than the stop request, `stop.json`'s time (both are the controller's
                          stamps), or null.
  budgets                 {budget: {value, source}}: the bound each bounded rule used, `source` "catalog", "package"
                          (a working value) or null (none).
  seal                    {sha256, time}: the SHA-256 of `injection/collected.json`'s bytes and its `time`, the seal's
                          start for a staging run, which dates neither the last collected row nor a recovery.
  result                  one line: "held on N rules", with ", K outside its world" for a simulation package, then the
                          rules disproven and unobserved by name, and a note when the abort mark precedes the stop
                          request.

Exit 2 delivers no record of this run: a file of the layout missing, unreadable or malformed; an unknown file or
directory in DIR, a link or a special file; a package off the digest in `roles.json`; `roles.json` reading a shard other
than its last version stamped before the read by more than the clock error and each version within the clock error
of the read; a
restoration mark of another instance, another state or a time
before the stop request, the abort mark or the matching stopped report; a watch mark of another instance than the
target's or another state than `stopped`, one that counts no read, whose `to` precedes its `from`, that counts one
read over two times, that follows no
stopped report of the target's instance, that dates another launch than that report's or that reads past the seal's
time; a baseline window that ends before the run
window starts; a run window that is not a whole number of origin intervals, from 1 to
MAX_INTERVALS; an owned shard with no witness key, or, with the reach met, a witness key of a shard the target did not
own; a coverage entry missing, extra, backwards, with another line count or spanning past the seal's time; a seal
missing, dated before the run window's end, leaving out `coverage.json`, a collected file or a mark that stands (a
restoration dated at or after the run window's end plus `clock_error_seconds` excepted), naming a file that is missing
or one outside them, or naming
a digest other than its file's; a `hosts`, `shards` or `witness` list longer than its FLEET_BOUNDS bound, or
a FLEET_BOUNDS file that cannot be read, is not UTF-8 or declares its constant other than once as `pub const NAME:
usize = N;` (a CRLF read as LF) or as a value past a 64-bit `usize`; a `simulation`
package with a clock error other than 0; a `staging` package naming an observation as outside; a file of an outside
observation present; a GD-2 text other
than those texts or a catalog budget other than null or a positive number; a record path at which an entry exists or whose
directory lies inside DIR; and a failed write. The record's directory is opened once, before the evidence is read, as
the kernel resolves the path given (a missing or non-directory component before `..` is refused), and every check and
entry acts on that descriptor: the containment check on the directory it names, then a new file created there with
the mode an ordinary create gets (the umask or the directory's default ACL), synced, linked to FILE's name (which fails
if an entry appeared there) and the directory synced. Behind an error of that link the judge reads FILE's name once on
the descriptor, with no link followed, and compares it with the device and inode number of the file it wrote, which it
keeps open through that read: the same file is a link that was made, and the publication goes on to the directory sync;
an absent name ends with the error's line, which for the error "the name exists" is the line of an entry that appeared;
another file is left as it stands, with the line of an entry that appeared; ahead of either of those two ends the judge
removes its random name, the temporary name of its message, and reads the link count of the file it wrote, 0 once no name holds it: a count above 0, a
removal that fails for another reason than a name already gone, or a failed read of the count,
exits 2 naming the record that may stand, as a failed read of the name does. When that sync fails the record is removed
and the directory
synced again; when the removal or that sync fails too, the judge exits 2 naming the record that may stand, which is no
judged record. A failed close of the directory after these steps leaves the outcome, and a standard error that cannot
be written leaves exit 2. The descriptor keeps the record in the directory that was checked; it does not stop another
writer inside that directory.
```

### The host stop controller

`bash scripts/tool.sh host-stop-controller run --operator F --package F
--evidence DIR` stops the one target instance of a GD-2 run and writes the
marks under `DIR/injection/` in
[the evidence layout](#the-evidence-layout-the-rules-and-the-record) of the
game-day judge; `watch` reads the stopped instance to the run window's end
and writes `watch.json`; `restore` records the instance
running again after the operator starts it. `roles.json` holds the digest of
the `--package` bytes, so the operator copies the same package to
`DIR/package.json` before the run, and the controller refuses a run whose
`DIR/package.json` holds other bytes. The operator file, kept outside the
repository, names the
region, the caller identity, the owner's approval of the package digest,
the target and the evidence directory's name, the declared instance set, the snapshot of shard records and host
reports, one CloudWatch metric alarm for each of GD-2's eight guardrail texts
and four time bounds. Two other files go by the same words and are no file of
this controller: the FIS controller's operator contract, which its `--operator`
names ([Hardware and FIS](#hardware-and-fis)), and the operator file that the
failover runbooks resolve their names from
([Parameters](../runbooks/failover/README.md#parameters)).
One approval admits one run: `DIR` is the directory of
the approved name in the operator file's directory, compared by device and
inode number, and `run` writes the approval's spent mark, `<name>.spent` in
that directory, once it holds the lock of `injection/` and ahead of
`roles.json`. The operator file's directory is the one the kernel reads the
file in, with every link of the path's directory part resolved, and an
approved name does not end in `.spent`. `run` opens that directory and `DIR`
in its first step and keeps both open to its end: it looks the approved name
and the spent mark's name up, writes the spent mark, and makes, locks and
removes `injection/` through those descriptors, and writes each mark through
the directory its lock holds, so a path whose links change during the run
moves none of them to another directory. It refuses an operator file's
directory on tmpfs or ramfs, which would lose the spent mark at a restart of
the host. A run under an approval whose spent mark stands, or cannot be
looked up, is refused before any call, so an abort, one ahead of any stop
request included, a recorded run and a refusal behind the spent mark each
leave the approval spent, also where `DIR` is removed and made again. The
rule rests on the operator where the controller reads nothing: the operator
file stays in the directory of the owner's approval with the `.spent` files
the controller wrote, no copy of it is run from another directory, and the
`approval` member changes by the owner's word alone. Where step 1 refuses
the operator file's directory, the approval is unspent, and the operator
moves the operator file, `DIR` and each `.spent` file together to a directory
on a disk file system and leaves no copy behind. Before the stop request the controller refuses a run
while the catalog marks a GD-2 prerequisite `TBD - BLOCKS EXECUTION`, and a
run that lacks the approval, a declared target, the caller, a fresh snapshot
cut at or after the start of the package's baseline window, a run inside the
package's run window or every declared instance running. Ahead of any call
it refuses an operator file, a snapshot or a `--package` path that lies
inside `DIR`, a snapshot
that is `DIR` itself included, in either of two forms: as its path is written
and made absolute by its text, which a link inside `DIR` that leads out of it
has, or once the path is resolved with its links. Of these a `--package`
path passes where it is written as `DIR/package.json`, or is written outside
`DIR` and leads to that file. It also refuses one of those paths that, as
written, leads through an entry below `DIR`, whatever that entry is and
whether the path then leaves `DIR` by `..` or returns to its `package.json`:
each prefix of the path that ends ahead of a slash is made absolute by its
text and compared with `DIR` in both forms, a relative path takes the working
directory as its first prefix, so `../../operator.json` given from a
directory below `DIR` is refused, and a path through `DIR` itself,
as `DIR/../operator.json`, passes. The rule exists for a link or another
entry that the judge refuses there, which the operator removes; a path
through `records/` or `injection/` is refused as well and is named again
without them. Ahead of that comparison it refuses one of those paths longer
than 4095 bytes, the longest the system opens, which bounds the comparison's
work. The judge admits no file
outside its layout there. It
aborts on the judge's pre-stop reach conditions (`roles_reach`) and on an
alarm that is not
`OK`, changed state since the read before the stop, or is configured so that
it can read `OK` without data. That check covers the alarm's configuration:
it does not show that a guardrail's source still reports, so the owner
qualifies each alarm to signal the loss of its source within
`observe_seconds`. The controller shows the stop by a status read and a
`describe-instances` record apart from the request's reply, and its one abort
path attempts `abort.json` and sends no call that changes an instance; a write
of `abort.json` that fails is named on standard error, and the run still
exits 1. The abort path's last line is on the `restore` that follows GD-2's
restoration steps. Where the run counts no `stop.json` as written, it says
that `restore` refuses evidence without one, so none follows unless
`stop.json` stands. Where it counts `stop.json` and `abort.json` as written,
it names `restore --reviewed` with the operator's record of the steps and
says that `restore` without `--reviewed` prints that record's form or the
reason it admits no record. Where `abort.json` is unwritten or may stand, it
names plain `restore`, which asks for `--reviewed` where the abort mark
stands and records nothing where neither that mark nor the stopped mark
stands. The abort
path starts once `roles.json` counts as written, which is once its write
returns with the mark standing; a mark that may stand behind a link of unknown
outcome counts as unwritten. A failure of a run that has made
`injection/`, before that, ends as a
refusal, so the controller writes `abort.json` only beside `roles.json`. A
failure the controller did not foresee between the mark's link and the return
of its write leaves the mark uncounted, so that run ends with exit 2 and a
refusal; where the mark's name is still linked, the refusal names
`injection/` as possibly standing, with `roles.json` in it. A
run that holds the lock of `injection/` then attempts to remove the directory
again and to sync `DIR` before it frees the lock; where the removal or the
sync fails, its refusal names `injection/` as possibly standing. A run that
never held the lock, since another command took it first or the directory
cannot be opened, leaves `injection/` and names it in its refusal. The
operator removes that directory before another run, once no run, watch,
restore or seal on `DIR` holds it, and starts no command on `DIR` until it is removed.
The abort mark's `detail` holds each lone surrogate of its text,
from a reply's field or a byte of `DIR` with no UTF-8 form, as the six
characters `\udXXX`, written before the detail is cut to its length, so the
mark has a UTF-8 form. The `detail` ends with the
SHA-256 of the restoration steps text the run printed: the digest stands at
the end of `detail` because the layout fixes the mark's four keys. After an
abort, `restore` needs the operator's reviewed record of those steps, the text
with that digest whatever the catalog holds when `restore` runs,
kept outside `DIR` since the judge admits no file outside its layout,
in both of the forms the run's inputs are compared in, named by a path
that leads through no entry below `DIR`, and of at most 4095 bytes,
and keeps its digest in `restoration.json`. A `restore` of an abort with no
`--reviewed` ends its refusal with the form of that record,
`{"abort_sha256": ..., "steps": ..., "reviewer": "<the reviewer's name>", "time": <the POSIX second the steps were done, from the abort's time T to the start of the restore that reads this record>}`,
with the digest of the `abort.json` it read, the catalog's steps as a JSON
string and T written out, and the reviewer and the time left for the
operator to fill in; the form is no JSON until its time is a number, and
`restore` refuses a record whose reviewer is still the text
`<the reviewer's name>`, the one open place of the form that a JSON record
can hold. Where
the catalog's steps are no longer those whose digest ends the mark's
`detail`, the form leaves `steps` open as well and says to copy them whole,
line breaks included, from the text the aborted run printed behind
`GD-2's restoration steps: `. Where
`abort.json` cannot be read, or is a mark `restore` refuses whatever record
is given, the refusal ends with that reason and no form. A `restore` of a
run that left neither `stopped.json` nor `abort.json`, as a killed run does,
refuses and ends its line with GD-2's restoration steps as the catalog holds
them at that restore. Each command refuses a catalog whose GD-2 restoration
steps hold a control character other than a line break (U+0000 to U+001F but
U+000A, and U+007F to U+009F), which a terminal
does not print as written: the abort path and `restore` print the steps for
the operator to follow and to copy. The operator takes the character out of
the catalog and runs the command again, and a review of the steps the
aborted run printed is admitted as before. `restore` serves runs of this
controller: it refuses an abort mark whose `detail` ends otherwise, which
includes one another writer made, such as the simulation export's.
`restore` writes the mark once a status read shows the target running with
both checks `ok`, and its exit-0 line ends with
`; a new run takes a new export of the snapshot, cut after this start`: the
target's roles may have changed since the export a run read, and none of
`run`'s reads
ahead of its stop yields the target's launch time, so the line names the slip
of a second run over the earlier export and `run` leaves it unrefused.
`restore` dates the mark from the target's `describe-instances` record:
the record's `LaunchTime` less the clock difference the controller admits
(`SKEW_SECONDS`), and at least the latest time among the stop request, the
stopped report and the abort mark. That is the earliest time at which the
target may have run again, but for the two cases named further down, in which the
mark lies behind a start or dates none, so a target started inside the run window ends the
judge's observation there, and a start less than
`2 * SKEW_SECONDS + 1` seconds plus `clock_error_seconds` after the run
window's end may still end it before the run window's end; `run` prints that
bound, a POSIX second on its wall clock, and, while that clock reads before
the bound, the whole seconds left to it, rounded up and counted from that
line, as a wait ahead of the start
(`start the instance and run restore once watch has exited 0 and N s have passed`),
behind the words that say to run `watch` now, that no command reads the
alarms from there on and that, where an alarm fires, the operator ends
`watch` and follows GD-2's restoration steps before any start. The mark's time
is the bound computed from the last launch and these marks, not a measurement of
the first return, so it is not always the earliest time named above. It can lie
behind a start: where a stopped report stands and an abort mark is later than
the record's `LaunchTime` less `SKEW_SECONDS`, than the stop request and than
the stopped report, `restore` does not hold the launch against the abort mark,
so the mark's time is the abort mark's own. And it can
date no start: where no stopped report stands, only an abort mark whose `detail`
opens with `no stop request was sent` and `; ` frees `restore` from asking a
fresh launch, and the mark's time is then the latest of the stop request, the
abort mark and that `LaunchTime` less `SKEW_SECONDS`. The judge cuts on the
recorded time alone, `clock_error_seconds` ahead of it where it ends the
observation, and on no inferred start and no status read. `run` writes
into `stopped.json`, as `launch`, the `LaunchTime` of the record that showed
the stop, in POSIX seconds, and a record that names none shows no stop.
`watch` reads the wall and the monotonic clock at its
start, polls the target's status and, behind each read that shows `stopped`,
the target's record: a read counts where both read `stopped`, its wall
reading is at or after the stopped report and the record's `LaunchTime` is
the `launch` of `stopped.json`: that time is the instance's last launch, so
no start lies between the stop and the read. It ends
at the first counted read whose wall reading, as an exact decimal, is at or
after the run window's end plus `clock_error_seconds` and whose monotonic
reading is at or after that time as the clocks stood
at its start; it then writes `watch.json`, which holds that launch time, and
exits 0. One counted read writes the mark, also one made long behind the
window's end. A read that shows
another state, a later launch or a wall reading before the stopped report, a
signal, and its deadline with no read that ends it each end it at exit 1 with
no mark; the deadline is `deadline_seconds` behind that end, or behind the
watch's start where it starts later, and holds the caller check. After a
signal, the deadline, an unwritten mark, a read of another state or a wall
reading before the stopped report the operator runs `watch` again
while the instance is still stopped; only after a read of a
later launch no watch can be made good, and `restore` follows. `watch` reads
no alarm: the operator keeps GD-2's alarms in view until the instance runs
again and, where one fires or the host is needed back, ends `watch` with a
signal, follows GD-2's restoration steps and only then starts the instance,
and that day does not read `HELD`. It takes
the lock of `injection/` first and holds it to its end, so a `restore` or a
`seal` started before then is refused, reads each mark and writes its own
through the directory it locked, and refuses evidence with no `stopped.json`
or with a `watch.json`, a `restoration.json`, a `collected.json` or an
`abort.json`. A record that dates no return (unread, of another state, without a
`LaunchTime` in UTC, or one that shows no start after the stopped report or,
where a stop request is open, after that request)
ends `restore` with exit 1 and no mark; the judge reads the whole run window
where no restoration stands, so that evidence is not to be judged as it
stands. A stop request is open after an abort that left no `stopped.json`,
unless the abort mark's `detail` opens with `no stop request was sent` and
`; `. The abort path opens the `detail` with one of three texts, and
`restore` reads a request that was sent and answered, one that may have left
and a `detail` that opens with none of the three alike: as a request that can
still take effect. `stop.json` holds the time of the check ahead of the
request, which leaves up to half of `effect_timeout_seconds` later, so a
launch dated after that time can lie before the request. The abort path
dates the abort mark after the stop call returned, at the later of its wall
reading and the time `stop.json` holds plus the monotonic seconds since that
time's check, so a wall clock set back behind the stop call dates the mark
no earlier than the call's start on the clock of `stop.json`'s time. That
time so lies
behind the request, and within the clock error a launch dated up to
`SKEW_SECONDS` after it can lie before it,
so there only a launch dated more than `SKEW_SECONDS` after the abort's time
dates a return, and at its bound `restore` ends the line
of exit 1, behind what its last read showed, by saying that the stop's
outcome is open until a read shows a launch more than `SKEW_SECONDS` after
the abort, and what
the operator does: where AWS dates the instance's last launch
(`LaunchTime`) that long after the abort, run `restore` again; otherwise see
the instance stop and start it,
or stop and start it
by hand, starting it more than `2 * SKEW_SECONDS + 1` seconds after the
abort on this host's clock, then run `restore` again. A stop call that ends with an error, a
refusal by the service for a missing permission among them, reads as a
request that may have left: the controller keeps a failed call's exit code
and the end of its standard error, reads no error code of the service from
them, and so takes no failed stop call as proof that the request had no
effect. The run goes on to its polls, which can still show a stop, unless a
signal that stands when the call returns or a deadline passed by then ends
it there. An
operator who reads in an abort mark's `detail` that the service
refused the request still stops and starts the instance by hand before
`restore` records a return, as after a lost reply. A read that shows the instance running,
and a wait, show nothing about a request that left, so `restore` records a
restoration only where the record shows a start behind the last stop request
that left, or where none left. A start behind the request shows that the
instance started again. It does not show that a request whose reply was lost
can no longer act, and no read shows that. Where the `detail` opens with no request sent,
a launch from before the request is admitted and the mark is dated at the
abort. That a start from `stopped` sets `LaunchTime` is read from the AWS
CLI reference ("the time that the instance was last launched"); the cases'
stand-in pins the field, and no test reads a real control plane.
`restore` reads and writes the marks by the pathname
`DIR/injection`, so the operator keeps that directory under that name until
`restore` ends. Once it holds the lock, `restore` refuses where a lookup of
that name finds another entry than the directory it locked, or fails. No
command of the controller changes the name under a `restore`, so that refusal
covers a change made outside the controller. `seal --operator F --evidence DIR`, run once the run window
has ended, every collection named in `DIR/coverage.json` is in DIR and, behind
a run that ended at exit 0, `watch` has written `watch.json` or can no longer
write it (a standing seal refuses a later `watch`; while the instance is
still stopped, the operator removes `collected.json`, runs `watch` for its
one read and seals again), writes
`collected.json`: the SHA-256 of `coverage.json`, of each collected file and
of each mark under `injection/`, dated by the wall clock at its start, and prints the mark's own SHA-256,
also for a mark it linked whose sync then failed (exit 1), whether that mark is
removed with the removal synced, removed with the removal unsynced or left
standing, and for a mark whose link's outcome is
unknown (exit 1, on the line
`host-stop-controller: the mark that may stand: injection/collected.json sha256 <digest>`):
in each the digest is of the bytes the seal passed to its link, and the error's sentence names which outcome holds. It makes no AWS call. It lists DIR, `records/` and `injection/` as the judge
does and refuses an entry outside the layout before it reads any file but
`package.json`. It reads each file relative to the descriptor of its
directory, following no link, syncs each file and reads it again past the
page cache (`O_DIRECT`), refusing a file whose second read differs from its
first and asking for it to be written again from its source, then syncs
`records/`, `injection/` and DIR, and runs
the judge's loader over the bytes it seals with the mark it would write, so
it refuses evidence the loader would refuse; the judge's witness checks
against `roles.json` run in the judge alone. Keep a game-day run's evidence
directory on a disk file system whose `O_DIRECT` read reaches storage: `seal`
refuses a DIR whose file system refuses such a read. tmpfs from Linux 6.6 on
and ext4 mounted `data=journal` take the flag and answer the read from their
cache, so a seal there passes with its read-back showing no more than the
first read, and tmpfs holds no file across a restart of the host. `run`
refuses a `DIR` on tmpfs or ramfs, and one whose file system's type it cannot
read, ahead of any call, naming the loss of the marks at a restart of the
host, and reads the type again from the descriptor that locks `injection/`,
ahead of `roles.json`, where the same refusal removes `injection/` again. The
type is the one `fstatfs` reports at each of those two reads: an overlay
whose upper layer is on tmpfs and a disk file system on a device kept in
memory pass, and so does a mount placed over `DIR` behind the second read, so
a pass does not show that the marks hold across a restart. `restore` and
`seal` read no such type, and `seal` keeps its own requirement of a read past
the page cache. The seal
names a restoration
that stands, so an operator who started the target before the seal runs
`restore` first. A `restore` after the seal reads DIR as the judge does
before any call, refuses any evidence
the judge's loader refuses of the directory as it stands (a seal that leaves
out a collected file, `coverage.json` or a standing mark, a sealed file that
is missing or holds other bytes, a file outside the layout) and then a
package other than the approval's, refuses where
that read holds other bytes for `stop.json` than the file it read before its
lock, or holds no `stop.json`, refuses where that read holds a
`restoration.json`, takes `stopped.json` and `abort.json`, and whether each
stands, from the bytes that read held to the seal, and, behind its poll,
writes
the restoration with its true time, which is the time that the layout states for
`injection/restoration.json` and not that of a status read; one dated less than
`clock_error_seconds`
after the run window's end exits 1, since the seal must name it (the judge's
`must_be_sealed`), and
the judge refuses the evidence while that unsealed mark stands. `seal` also refuses a
package other than the approval's, a package of kind other than `staging` (a
simulation export seals its own files), a second seal, a held lock and a time
before the run window's end, when a collection may still grow. A signal
raises in `seal` from the lock to the read of the signal record that ends its
checks, ahead of the mark's write. That seal ends with exit 2 ahead of its
mark's write, a `collected.json` that an earlier seal wrote keeps its bytes,
and standard error holds
`host-stop-controller: signal <name> before the seal's mark; this seal wrote no collected.json and the run's marks stand as they were`.
A signal that arrives after that read stays stored through the mark's write
and the seal's end. `seal` checks for an existing mark and writes its own by
the pathname `DIR/injection`, as `restore` does, and refuses in the same way
once it holds the lock, before it reads a file: a run that holds the lock can
remove its new, empty `injection/` between a seal's open of the directory and
its `flock`. A signal that stands at that refusal is raised in its place. The judge refuses a file
whose bytes differ from the seal, so a row removed after the seal with its
count lowered to match is refused. A collection that was short when sealed
is the collector's declaration, and a seal removed and written again reads
as the first, so the operator keeps the digest `seal` printed.
The five AWS calls of `run` and `restore` run under the environment the run
read at its start. The tool's help, which
`bash scripts/tool.sh host-stop-controller -h` prints on Linux and
`crates/kestrike-tools/src/tools/host_stop_controller/help.txt` holds, states
the operator file, the
snapshot's two file shapes, the five AWS calls and the reply fields it reads.
The controller's Rust cases, under `crates/kestrike-tools/tests/host_stop/`,
`host_stop_checks/` and `host_stop_controller/`, with their helpers under
`host_stop_support/`, run it over an in-process stand-in control plane and
judge what it wrote on a copy of the held fixture through the tools library's
game-day loader, the loader the tool `gameday-judge` runs; the started cases
run the built binary against a stand-in `aws` that the test executable plays,
and no test calls a real control plane. Three cases read a tmpfs mount
at `/dev/shm`: the system's read of that mount's type, the scratch chooser's
skip of a file on it, and a child whose temporary directory it is. Where the
mount table names no tmpfs there, each prints that and leaves that part
unrun, or fails where `KESTRIKE_REQUIRE_BODY` is set. The
`workspace` job runs the cases with every case of the crate, and the pre-push
hook runs them for a push that changes the controller's Rust modules, its
cases, its fixtures, the held fixture or a file they read, as
[the pre-push checks](#pre-push-checks) list.

### The cell start scan

The cases under `crates/kestrike-tools/tests/cell_start_scan/` parse each Rust
source under the measurement cell's test directory
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/` and fail on a
process start there that their read of the source's syntax credits neither to
a live spawn guard of its function, nor to the guard parameter of a cell start
function, nor to the cache crate's spawner written by its whole path. The
credit is a read of syntax. The cell's case also holds the starts it credits
to the list `CREDITED` of the cases' `mod.rs`: each entry states a start's
source, function, token and credit, the list holds the starts of the cell's
sources alone, and the case compares it with those starts in the order of its
scan. Where the case reports `credited starts differ from CREDITED`, read the
start's guard or its call of the spawner first, and then bring the list to
the starts.

The cell's two binding forms, the directory's `binding.rs` and
`binding_start.rs`, define the guard type `Quiet`. Its one private field takes
its value from `bind::fixture::spawn_quiet()` in each form's wrapper
`spawn_quiet`, the one function of the tree that builds a `Quiet`. Two cell
start functions stand beside the wrapper in both forms: `spawned` takes
`&mut Quiet` and a `&mut Command` and returns the result of that command's
`spawn`, and `unshared`, an `unsafe` function built under `cfg(test)`, takes
`&mut Quiet` and the flags of `unshare` and returns that call's result. A call
of either builds only with an exclusive borrow of a `Quiet`, so the compiler
holds that a `Quiet` is live across the call. A `Quiet` holds a `MutexGuard`,
which is not `Send`, so an exclusive borrow of one stays on the thread that
holds it, and the call runs on that thread. The scan reads no start at the
call. Rust's privacy admits the field to the form's own module and to every
module nested under it at any depth, the sources under `binding/` among them,
and the compiler refuses a `Quiet` built in any other module, a sibling such
as the binding cases' included. A raw `Command` or `unshare` start still
builds in every build of the cell, since the crate's
`clippy::disallowed_methods` list names no process start, so the scan fails on
one outside a guard as before. The scan credits a start in the body of a cell
start function to that function's guard parameter. It reads such a function by
syntax: a top-level function, `async` excepted, with a parameter written
`NAME: &mut Quiet`, the parameter and its pattern under no attribute, in a
source that the directory walk names `binding.rs` or `binding_start.rs`; the
first such parameter of a function gives the credit. It gives that credit
only where the source's tokens hold the name `Quiet`, at any depth, in these
places alone: once as the name of a top-level struct with one field, named
`_spawn_guard`, of inherited visibility, an empty generics list and no
attribute but `doc` attributes, a doc comment among them; in one top-level
function named `spawn_quiet`, `async` excepted, as its return type and in its
body, whose one statement is the tail expression
`Quiet { _spawn_guard: bind::fixture::spawn_quiet() }` under no
attribute; and as the type of such parameters. So it credits no start under a
parameter typed by an alias of the type, by `MutexGuard`, by `&Quiet` or by
`Quiet` itself, none in a method or in a function inside a module or a block,
none in a source of another name, and none in a form that names `Quiet` in
another place, as in a second constructor, an `impl` block, a type alias, a
macro's tokens or such a parameter of a method, of an `async` function or of
a function inside a module: one name out of place takes the credit of every
start function of that form. The parameter's credit follows a guard's rules:
a statement that names the parameter ends it, a closure in the function reads
apart, the scan fails on a fork there, and it fails on a call of the spawner
there. The scan reads those names and shapes and no type behind them. It holds
the wrapper's field to the written call `bind::fixture::spawn_quiet()` and
reads neither what that path resolves to nor which mutex the guard locks, and
the compiler checks that the call's value has the field's type, which the
guard of any `static Mutex<u32>` has. The scan fails on the field's name,
`_spawn_guard`, wherever a source of the directory writes it, a macro's tokens
included, outside two places of a form: the field of such a struct and the
field of such a wrapper's literal. A `Quiet` built from another guard and a
write or a read of its field each write that name, so the scan fails on one
in a form and in a module nested under a form alike. In a form the scan also
passes the name of such a wrapper; in a source of another name it fails on
that name, as it does on any function named `spawn_quiet` whose body is not
the one call `bind::fixture::spawn_quiet()`. Each wrapper is marked must-use,
so a bare call of one fails the build under `-D warnings`, and the scan fails
on a statement `let _ = PATH();`, with or without a type on the wildcard,
where `PATH` ends in `spawn_quiet`: the wildcard binds no guard, so the guard
ends with that statement.

A source whose one item is a
call of a macro whose path ends in `head_form`, with no outer attribute on the
call, reads as a source of the items that the call's tokens parse to. The
reading matches the call by its path's last segment alone: a call that the
build resolves to another macro of that name, through a plain or glob import, a
macro outside the directory or a binding file's re-export of another macro
under that name, reads as items too. Where such a call writes a name between
its `!` and its tokens and those tokens parse as a file, the scan fails on the
call, as `head_form! with a name`. Where an unnamed one's tokens parse to a
file that opens with an inner attribute, as a `//!` line, a `/*! .. */` block
or `#![...]`, the scan fails on the call, as
`head_form! with an inner attribute`. It reads the tokens of either call as
any macro's. Rust refuses a
name on an item-position call of any macro but `macro_rules!` and an inner
attribute at the head of an item-position expansion, so the head form's macro
cannot expand either call. A macro that places its tokens in a module can
expand the second, and a macro that takes the first among its own call's
tokens can expand it to any items; the token reading fails, as the reading of
parsed items does, on the name that follows `fn` inside the braces of an
`extern` block (a brace group behind `extern`, or behind `extern` and one
literal), and it lacks the rules that read parsed items alone, as the one that
fails on a `use` item that imports the name `libc` (`use other::libc;`).
The head form's `head_form!`, in the
directory's `binding.rs`, expands to its tokens, and the start form's, in
`binding_start.rs`, to nothing. The case
`the_head_form_s_macro_expands_to_its_call_s_tokens_and_the_start_form_s_to_none`
holds each of those two files to one match of the token sequences
`macro_rules ! head_form` and `as head_form` among its tokens at any depth,
the head form's definition to that one arm and the start form's to its empty
one. The case
`the_cell_defines_a_head_form_macro_in_its_two_binding_files_alone_at_any_depth`
finds those sequences, a macro call's tokens included, in those two files
alone among the directory's sources. Both cases read tokens: neither reads
which macro a call resolves to or what a macro expands its tokens to. A cast
written `as head_form` counts as a match, and so does either sequence that a
macro's body or a call's tokens write, as `make!(as head_form)`; a call that
passes the bare name to a macro whose expansion defines a macro of that name,
as `make!(head_form)`, writes neither sequence and counts as none. The
scan and both cases refuse a source whose text, after one optional byte-order
mark, opens with `#!` and not with `#![`, since rustc can drop such a first
line as a shebang. A `head_form!` call
in any other place, under an outer attribute or with
tokens that fail to parse as a file's items, reads as any macro's tokens. The
spawner takes the spawn
guard in its own body and waits on a guard its caller holds, so its caller
holds none: the scan credits a call expression written
`crate::exact_child::ExactChild::spawn`,
`crate::exact_child::ExactChild::spawn_under` or `crate::exact_child::run`,
with no outer attribute on an argument, where it reads no spawn guard as held
in the calling function or in a body around it. It fails under a held guard on
a call that names the spawner's type with either method or whose path ends in
`exact_child::run`, and on such a call among a macro's tokens whether or not a
guard is held, except a `spawn` written after `thread::`, which the token rule
reads as a thread's start even where `thread` aliases the spawner's type. It
fails on a `use` item, parsed or not, or a macro's tokens that import `run`
from `exact_child` by its path, rename that module (`exact_child as ec`,
`exact_child::self as ec`) or import its every name (`exact_child::*`,
`exact_child::self::*`); a parsed `use` item reads a brace group after
`exact_child` or `exact_child::self` as its members. Where the tail of a block
(its last expression, or a macro, with no semicolon, or such a statement that
only statements of three forms follow, which the scan passes by their syntax:
a statement under an attribute named `cfg` or `cfg_attr`, whatever that
attribute holds, since a false `cfg` removes a statement; a macro with no
semicolon, in braces or as the block's last statement in parentheses or
brackets, since a macro may expand to no statement; and an item with an
attribute, since an attribute macro may expand an item to no item) names one
of the block's
own guards while that guard is held, an escape in that tail included, the scan
reads the innermost function, closure or async block around the block as held
to its end, and a later drop of the binding that takes the block's value
leaves that hold in place. A statement `PATH(NAME);` with `PATH` ending in
`drop` ends the hold of the guard `NAME` of its block. A block's tail call
`PATH(NAME)` has no semicolon and yields the callee's value, so the scan reads
it, whatever `PATH` is, as a tail that names the guard `NAME`.
A drop call with an outer attribute on the call or on its argument, as
`#[allow(unused)] drop(g);`, ends no hold. It compares
names unrawed and in NFC. A `let` of a guard's block whose pattern binds the
guard's name hides the guard from that block's tail, apart from a move into a
binding of the same name (`let g = g;`), which keeps the guard's record and
its hold with or without an attribute on that `let`; any other such `let` under a `cfg` or
`cfg_attr` attribute, one that binds the name in a field under such an
attribute, or one with a macro pattern that holds the name, keeps the guard
held to the block's end, and so does a statement macro of the block whose
tokens name the guard while it is held, since the macro's expansion may bind
that name again. A pass is no proof that a
caller holds no guard. The scan reads a guard where a path that ends in
`spawn_quiet` is called, so a guard taken through a function of another name
is unread; it reads a closure where the closure is defined, whatever is held
where it is called; it reads a direct alias of the spawner's type in the file
that declares it alone; it leaves unread an import of `run`, a rename through
`self` and a glob inside a brace group after `exact_child` or
`exact_child::self` (`exact_child::{run}`, `exact_child::{self as ec}`,
`exact_child::{*}`) in a
`use` item the parser keeps unparsed or among a macro's tokens; it reads a
guard that a `let` of a block binds to one name (`let g = spawn_quiet();`) and
whose value leaves that block in a statement other than the block's tail, as
by `break`, `return`, an assignment to an outer binding, a move into another
binding or a call, as released at the block's end; it reads a guard that a
closure or async block binds and yields as released at that body's end; it
reads the innermost body around any other call of a path that ends in
`spawn_quiet`, such as `kept = spawn_quiet();`, as held to that body's end,
and a guard that a closure captures keeps its record in the body that bound
it; and it reads each body once, in source order apart from these reads: a
plain assignment's value ahead of its target and the arguments of a call it
reads as the spawner's ahead of that call, as Rust evaluates them; a `spawn`,
`output` or `status` method call by its name ahead of its receiver and
arguments; a statement that names a live guard, all of whose starts it reads
as behind that naming, so that no guard credits them; and the identifiers the
walk of the parsed tree leaves unread, as an attribute's arguments, after that walk
and with no credit. So a call that a loop's next pass runs behind a hold set
later in the loop's body, or one in a compound assignment's target, reads by
its place in the text. The
cases read
`crates/kestrike/src/exact_child.rs`, the cache crate's guarded spawner,
beside the cell's sources. The spawner's case holds that file's starts, its
imports of the supervisor and of the guard, and its paths through them to the
list `expected` of its body, in order, and holds the copy `SPAWNER` of the
cases' `rows.rs` to the same list, so a change of the spawner that moves one
of those lines changes the list and the copy with it. The spawner's case
holds `child_only` to its call of `marked` and reads no assertion on that
call's value, and it reads no call of `child_only` in `run`; two cases of the
crate's `exact_child_tests.rs` hold both by what a process with the marker and
two cases does. A
child that a case forks outside the guard while a cell case holds a
ledger open inherits a reference to the ledger's open file description. The
lock belongs to that description, so the reference keeps the ledger locked
behind the cell case's close of its descriptor, whether the case took the lock
ahead of the fork or behind it. The child drops its reference where it
executes (the descriptor is close-on-exec), closes the descriptor or exits,
and the lock ends with the last reference. So a cell case that closes a ledger
and opens it again
meanwhile reads `the ledger has another writer`.

The scanner has three readings of syntax and reads a source under one of
them: the cell's, for each source of the cell's directory outside its two
binding forms; the cell's with its form, for those two forms, which adds the
guard parameter's credit to the cell's rules and passes three written names
that the cell's reading reports: the field `_spawn_guard` of the struct
`Quiet`, the same field in the wrapper's literal, and the wrapper's own name
`spawn_quiet`; and the library's, for every
other Rust source under `crates/kestrike/src/`. The library case,
`every_process_start_in_the_library_s_sources_outside_the_cell_has_its_credit_or_its_row`
of the cases' `library.rs`, holds those other sources to the same rule. The
library reading gives a guard parameter no credit, fails as the cell's does on
the name `_spawn_guard` and on a wildcard `let` of the guard helper, and
differs from the cell's in five rules:

- It reads a `spawn`, `output` or `status` method call with no argument, and a
  path call that ends in `output` or `status`, as a start only in a source
  whose tokens write `process::Command`, `process::{`, `process::*` or
  `process as`. A path call that ends in `spawn` or `spawn_under` reads as a
  start in every source, as in the cell's reading, a `spawn` behind
  `thread::` excepted. A source that writes none of the four sequences and
  takes a command from a function of another file, or under a name another
  item gives it, has that command's method call unread.
- It passes a name of the cell reading's list of calls, as `fork`, `unshare`
  or `syscall`, where the name stands behind one `.`, behind `fn` or `mod`
  outside an `extern` block, or ahead of `::`, and it passes `kept_threads`
  ahead of `::` and an identifier other than `child` or `self`. A call
  written `libc::fork()`, a bare `fork()`, a `use` item's leaf of that name
  and a binding of that name read as starts.
- Where no guard is held, it credits to the spawner a call that names the
  spawner's type with `spawn` or `spawn_under`, or whose path ends in
  `exact_child::run`, in place of the whole path the cell's reading asks for.
  It reports `mod`, `as`, `type`, `struct`, `enum` or `union` ahead of
  `exact_child` or `ExactChild`, since such a word declares that name or gives
  it to another item; the spawner's own two declarations stand in rows.
- It credits a start to the one-case child in two places. The first is behind
  a statement `crate::exact_child::child_only();`, written by that whole path
  with no argument and no attribute, in the outermost block of the function,
  closure or async block that holds the start, or of a closure or async block
  of the same function around it. The second is in a closure that is the last
  argument of a call the reading reads as the spawner's `run`. `child_only`
  panics unless the process has the marker that the spawner sets in a case's
  child and the process's own arguments are `--exact`, `--test-threads=1` and
  one test name, with `--nocapture` and `--include-ignored` the only other
  words, and the spawner's `run` calls it ahead of the closure's body. A
  process that passes it runs one case, so a process it forks, a thread that
  takes a descriptor table of its own and a command it spawns hold references
  to that case's descriptors alone. The check reads the environment and the
  arguments, which a caller can also set by hand. A start among a macro's tokens, one in a
  named function inside the function that holds the statement, and one ahead
  of the statement take no such credit.
- It names the literal of an `include!` it reads as an item and of a reported
  `path` attribute in the start's token.

Each start the library reading leaves uncredited stands in a row of `LEFT` in
`library.rs`: the source, the token, the count of such starts in the source
and the reason they stand. The case fails where a source's uncredited starts
of a token have no row or another count than their row's, where a row has no
such start, where two rows name one source and token, and where a row has no
reason. A row whose reason is that the walk reads the included file must name,
from its source's directory, a source the walk read. The count holds the
number of starts and not their lines, and a reason is prose that a reader
checks against the source: the case reads no caller of a production start and
no process a source's cases run in. The cell's own sources stay with the
cell's case and its two readings.

The library reading has these limits:

- a `child_only` statement in one branch of a closure whose body is a bare
  `if` or `match` credits a start in another branch of that closure;
- a closure of a `const` or `static` item written inside a block takes the
  credit of a `child_only` statement of that block;
- the spawner's credit for the short forms follows the written names, so a
  call through a trait or a type parameter named `ExactChild` or
  `exact_child` takes it;
- a source whose one item is a `head_form!` call reads as that call's items,
  where no case holds the macro's definition outside the cell;
- a listed name ahead of `::<` is passed as a path prefix;
- a `spawn`, `output` or `status` method call, and a path call that ends in
  `output` or `status`, is unread in a source that takes `Command` through a
  glob import and writes none of the four `process` sequences;
- a row holds no argument of its start, so an `unshare` with other flags in
  a source whose row states `CLONE_FS` keeps the row's count;
- a row holds no function, so a start that takes the place of a listed one in
  the same source keeps the row's count;
- a `path` attribute inside an inline module is resolved from the directory
  of the source that writes it.

The scan's cases are cases of
the `tools` test executable:
`cargo test --locked -p kestrike-tools --test tools -- cell_start_scan::` runs
them, and the `workspace` job runs them with every case of the crate once its
workflow is enabled. The pre-push hook runs them for a push that changes a
path at or under the cell's directory, a file under
`crates/kestrike-tools/tests/cell_start_scan/` or
`crates/kestrike/src/exact_child.rs`, as
[the pre-push checks](#pre-push-checks) list. On a ref line with a comparison
base, a change to another source under `crates/kestrike/src/` does not select
the scan's row, so its writer runs the command by hand before the push; the
hook can still run other rows for that push.

## Lane admission

Put expensive formal verification, model checking, fuzzing, and long-running
tests on schedule and manual events after the workspace. Add nothing long to
the pull-request or push path without a specific reason recorded in
`docs/DECISIONS.md` in the same change. Keep the small
RC11 lane in the fast tier. Preserve pinned tools, negative controls,
deadlines, receipts, and artifacts when changing a lane's schedule.

The shallow bounds are the worker campaigns over the sample suffix tree, the
ServeCore search to depth 5, and 10, 20, 10, and 10 seconds for the frame,
campaign, record, and wire fuzz targets. The nightly bounds are the search to
depth 6, the seeded pre-final-ACK and completed-held searches to depth 5, the
reply-pressure search at a batch of two to depth 7 with its replies-first
control, the long-run lane, and fuzz budgets of 60, 120, 60, and 60 seconds.
The `search-nightly` lane also runs the fleet's scheduled roots in its row
`fleet-scheduled-roots`: the ignored library cases that run a fleet scenario's
further roots and crash cells. It is the nightly lane that selects ignored
tests of the `kestrike` library target.

The two fuzz lanes also run, under the pinned nightly, the doctests of the
crates whose documentation holds `compile_fail` blocks, in the step `doctests`
of the function `fuzz` of `scripts/rust-lane.sh`, ahead of the frame run:
`cargo "+$NIGHTLY" test --locked --doc` with one `-p` word for each such
crate. The pinned nightly's rustdoc fails a `compile_fail` block whose stated
error code the compiler does not give; the pinned stable's, under which the
workspace lane runs the doctests, checks only that the block fails to compile.
A failing run fails the lane ahead of the frame run and leaves its output in
`doctests.txt` in the evidence; the step stands behind the lane's seeds-only
`fuzz.json` and the removal of a former `exit.txt`, so in an evidence
directory that an earlier attempt filled a failing run leaves neither that
attempt's count of runs in `fuzz.json` nor its `exit.txt`; that attempt's
other fuzz logs stay. The lane's start empties `seeds/` and `artifacts/` of
the evidence, so a second run there loads the tracked seeds alone and counts
no crash input of the first. Where a mount stands at or below a directory that
a fuzz lane or the ThreadSanitizer lane removes from the evidence, or the mount
list does not read, the lane
fails ahead of the removal. A fuzz lane's receipt binds no digest of
`doctests.txt`, and the step credits no obligation record. The step's
6-minute deadline holds four times its longest cold run on an aarch64 host,
and the comment at the step states the figures. The x86-64 runner classes
that run the two lanes are unmeasured, and there the `took` line of a job
whose fuzz target directory held no build is the figure to judge the deadline
by; a built directory's line says nothing of the cold build. The case
`the_doctest_step_names_exactly_the_packages_whose_sources_hold_a_compile_fail_block`
of `crates/kestrike-tools/tests/rust_lane_text.rs` holds the step's packages
to the crates that hold such a block, and a case of
`crates/kestrike-tools/tests/rust_lane_fuzz.rs` holds the step's command in
both lanes.

The fuzz package is a workspace of its own, and its tracked
`crates/kestrike/fuzz/Cargo.lock` holds the workspace lock's versions.
`cargo fuzz` takes no `--locked`, so the step `fuzz-lock` runs
`cargo fetch --locked` on the package first, and a lock that a changed
dependency of `kestrike` leaves short fails both fuzz lanes there. After such a
change, copy the workspace's `Cargo.lock` over it and run
`cargo metadata --format-version 1 --manifest-path crates/kestrike/fuzz/Cargo.toml`,
which cuts it to the package's own dependencies.

Lane policy lives once, in `FAST_JOBS`, `HEAVY_JOBS`, `ADVISORY_JOBS`,
`PENDING_JOBS`, and `EVENT_HEAVY` of the tool `verify-receipts`; its `gate`
command judges job results and its `aggregate` command judges receipts. Run
the event matrix, fail-closed cases, and catalog admission before publishing a
change. A skipped proof lane is not proof credit.

### The census tool behind admit and credit

Each start of the tool `verify-receipts` that judges the atomic-site census, `admit` and every `credit`,
starts `classify-atomics check` from its own image through the tool `bounded-start`, under
60 seconds and 1 MiB of standard output, with the catalog cut to its
shape-valid records and the committed inventory in two temporary files whose removal the verifier
attempts on every path. It passes over a removal that fails and leaves an entry that it did not
make. The check reads the checkout's workflow file as well, for the architecture of each lane, and its
test registry, over which it declares the inventory. That
start runs the verifier's own image, so it needs no toolchain and builds nothing. The
credit step's own `bash scripts/tool.sh verify-receipts credit` needs `rustup` with the workflow's
pinned stable, so the `rc11` job installs it ahead of its `Judge build` step and the `quint` job ahead
of its judgment step, each under `always()`; without it the step's launcher exits 127 before the
verifier starts and the step writes no credit report. The launcher's first start in a checkout builds
the tools binary into `target/tools`: from an empty `target/tools` on an aarch64 host of 64
processors, one run each on 2026-12-28, that build took 328 s at two Cargo jobs and 193 s at four, with
largest processes of 4,664 and 5,306 MiB; a hosted runner's own time is read once the workflow is
enabled. A built tool's `check` over
the committed census took 8 s on an aarch64 host of 16 processors in one run on 2026-12-30.

## Cases that read the host sources

Read this section before an edit under `crates/kestrike/src/host/`. The rule
stands in `AGENTS.md`, in the item that opens "After Rust changes", with the
commands for a change under `host/`. It says that an edit under `host/` that
changes text a case of another target asserts runs that case too,
as `gates_closed_tests` reads each source of the crate for a gate's construction and the lab cfg's name, the
owner cases of the gated hardware tests, which build in `cell_unit`, include `host/incarnation.rs`, a case of
`bind::authority_tests` reads `host/fencer.rs` and the simulation's source guard
`sim::chaos_guard_tests` reads each source of the crate for a `chaos!` call and for a nonblocking
attempt, of which its table of declined attempts names one in `host/link.rs`, one in
`host/lane.rs` and one in `host/plan.rs`, and the case
`program::each_value_the_programs_state_again_stands_once_in_its_rust_source_and_once_in_c` of
`crates/kestrike-c/tests/c_client.rs`, which `cargo test -p kestrike-c --test c_client` runs, asserts
one whole line of `host/keys.rs`, the declaration of `EPOCH`, and one of `host/config.rs`, the
declaration of `FILE_BYTES`, and the case
`unit::the_unit_file_holds_the_supervisor_s_settings_and_no_limit_on_its_starts` of
`crates/kestrike-aws/tests/owner_service.rs`, which `cargo test -p kestrike-aws --test owner_service` runs,
reads one line of `host/plan.rs`, the release bound `teardown: Duration::from_secs(60),` of `Plan::dataplane`;
each path here that opens with `host/` stands under `crates/kestrike/src/`,
and the crate of every case but the last two is `kestrike`.

## The test inventory and the obligation catalog

Read this section before you edit or repair the obligation catalog, and when
`check` refuses another change. The rule stands in `AGENTS.md`, and `check`
is `bash scripts/tool.sh select-tests check`.
A change that gives a record the name of a [wrapped](#test-wraps)
test module, or of a module or test below one, takes that wrap out.

The obligation catalog,
`verification/obligations.json`, stands in one form: its records in the byte
order of their ids, each member and each item on a line of its own with two
spaces a level, a record's members in the order the record holds them, each
code point above U+007E as an escape, and one final line feed. It holds
texts, lists, maps, `true`, `false` and `null`, and no number. The form is the writing of
`json::indented_in_order` of `crates/kestrike-tools/src/json.rs` for the file's document with its
records in that order, and that one line feed behind it.

`check` holds the order and the layout byte for byte, by its rule `catalog_form` of
`crates/kestrike-tools/src/selector/catalog_form.rs`:
it names the first record out of order or the first line that differs, and
its refusal prints one line of `jq`,
`LC_ALL=C jq --indent 2 -a '.records |= sort_by(.id)' verification/obligations.json`,
and says to run it with `HOME` set, for that one call, to a directory that holds no `.jq`, and
otherwise neither to run it nor to install its output: a definition of `sort_by/1` in such a file
replaces the built-in while `jq` exits 0, and the line can then drop a record.
The refusal also names the tree that the check read: it says to run the line in that tree and in
no other, on its catalog as the check read it, and to run `check` in the reader's own tree first
where that tree is gone or is not the reader's, or its catalog has changed since.
Run that line only where the refusal of that same file prints it: write its
output into a separate new file that takes the catalog's place once `jq` has
exited 0, never onto its own input and with no option that sorts keys, and
run `check` again behind the replacement. Where `check` refuses a value
with no line (a member that a record holds twice, a number, or a lone
surrogate), repair it by hand in the changed text and run no `jq` on it:
the line is the cure only where `jq` writes every value as the layout does, and it need not for
these. The rule's text names what a `jq` can do with a number and with a lone surrogate: keep the
number as the file spells it, and write the surrogate as another character.
`jq` keeps the last of two members of one name and exits 0. Beyond such a
repair, lay no part of the file out by hand.

That rule runs `check` as well for a list of further changes. In the next
paragraph, "each such case" is a case `id` or a package's `case` of
`scripts/hardware-profiles.json`, "the lane script" is
`scripts/rust-lane.sh`, "the keyops driver" is
`crates/kestrike-tools/src/quint_check/keyops.rs`, and "the other changes"
are the changes of that list outside
`crates/kestrike-tools/src/quint_check/`, a hardware-profile case among
them.

`check` holds each such case under `storage::` to the
library's test target, holds the modules of `storage`, of `failover`, of `host` and of the
three trees of `cell_unit` below `storage/device/spdk/hardware_tests/`
that define their own `unit_test!` to its lists of them, holds `host` to
`failover_unit` by the one `unit_test!` of its `mod.rs`, with no module
that defines its own, judges a path of `storage` or of `host` that it reads,
in a line of the lane script before the check's per-line comment cutoff and
in a string of the keyops driver, by the package and the targets of the
command it assigns to the path, so that it refuses such a path on a command
of the kernel package where, by the check's rules, no target that the
command selects builds it, passes one on a command of another package, and
refuses one whose command it does not read, as the entry of 2026-12-21 on
`select-tests check` in `docs/DECISIONS.md` illustrates with examples of the
commands it reads, what it reads as no path, and its limits, with the two
readings of a documentation case replaced by the
[decision](../decisions/2026-12-31-1159-documentation-path-by-the-step-form.md)
of 2026-12-31, and limits of both replaced by the decisions of 2027-01-01 on
[a lane line and a declaration](../decisions/2027-01-01-0130-selector-reads-what-the-lane-reads.md)
and on
[a Cargo test command](../decisions/2027-01-01-0335-selector-reads-a-command-as-cargo-runs-it.md),
and requires in
the inventory's entries of `storage_unit`, `failover_unit`, `net_unit` and `cell_unit`
each test of that target a `workspace` record cites; the pre-push hook
starts it for a change at or under
`crates/kestrike-tools/src/quint_check/`, the keyops driver's directory,
and for none of the other changes.

`check` holds as well the `unit_test!` definitions that stand outside those
trees, by its rules `root_keeper` and `outside_keepers`: the source root,
`crates/kestrike/src/mod.rs`, holds exactly one, at its top level in the
ordinary build, that hands its tests to `library_unit_test!`, no `mod` line of
the root stands under `macro_use`, and no item macro call stands below the
definition but a call of `test_module!` in its one form, while the crate
holds that macro; the `mod.rs` of `failover`, of `host`, of `net` and of
`storage` holds no inner `cfg`, `macro_use` or `path` attribute at its top
level; and no other file outside the four trees defines one. Each refused
form can put another `unit_test!` over a module than the one the check reads
for it.
`bash scripts/tool.sh verify-receipts admit` takes from these rules and the
trees' lists the target that keeps a cited unit test of the kernel crate, and
admits the citation only where the inventory places the test in that target.
It refuses, under the code `nonexistent-test`, a citation placed in a target
whose build drops the test, and names the target that keeps it: a test that
the library keeps in the entry of `net_unit`, and a cited test of `net_unit`
that its entry lacks, which the library's target, the one that names the job,
then takes. Under the same code it refuses a test for which no target is
proved, with the line that `check` prints for the definitions that decide for
it; that refusal goes where `check` passes. A root outside
`crates/kestrike/src` that brings in the unit-test attribute has no routing
that the check reads, and each of its cited tests is refused so. The pre-push
hook starts `check` for none of these source changes; it starts `check` and
the admission for a change of the inventory or the catalog, and the hosted
job runs both on every pull request. The entry of 2026-12-30 under "Judges
and receipts" in `docs/DECISIONS.md` gives the reason and the two forms that
stay limits.

## Ledger admission

Read this section before a change that the ledger rule of `AGENTS.md` names:
adding a ledger, a change of the list of ledgers alone, a new entry of a
listed ledger, an edit of a row's statement or mutant and a change of an
entry's status are among them. Read it as well when the admission refuses a
change. The rule stands in `AGENTS.md`, with what a run that names its
ledgers reads and what a change that adds a ledger owes. The two kinds of
ledger are a verification ledger, which holds rows, and a formal ledger,
which holds targets and properties, as
`bash scripts/tool.sh verify-receipts -h` states them. The list is the list
of ledgers, `verification/ledgers.txt`; where a sentence ties a list to
`frozen_paths` or to a project file, it is that file's list of frozen paths.
The admission is
`bash scripts/tool.sh verify-receipts admit --base origin/main`.
With no
`--ledger` it reads each ledger the list names, one path a line, and none
while the list is absent or empty; `--ledger <path>`, once for each, names the
ledgers it reads in the list's place, as for a ledger the list lacks yet.

A
ledger whose path a later change adds to the list enters with that change,
whatever file the base holds there: each of its rows reads `open` and each
lane-backed property `unchecked`, or the change is refused.
`bash scripts/tool.sh verify-receipts -h` states what the two kinds of
ledger hold. The pointer rule refuses, by name, an entry whose link to a
record of `verification/obligations.json` does not resolve, a held status
of a lane-backed formal property without its target's bounds text, its
record file, its check at a commit the head reaches and, among its record's
tests, a `tlc` case that the Quint runner lists as expecting `ok` with no
mutation and no recipe, and with no step or with a step of which the
listing's member `stepped` states no scripted turn, the model's whole
`step`, the model's own `init`, unreduced inputs and a depth pinned at the
bound plus one (the rule reads that declaration and no
run of the lane), or over a case of its record that the lane withholds
from credit, that the Quint runner does not list or
whose expected outcome is not the entry the lane pins for it, a
row that reads `credited` over such a case of a `quint` record, a held
property one of whose
compared items differs from that commit's, a held property that a case
under a step alone earns where a file of the Quint runner that states
that case's step, by the table the rule holds for the case's family, is
no file at that commit or in the working tree or differs between the
two, a ledger the base holds and the
head lacks, and a line the base's list holds and the head's lacks. A
commit the head reaches is one its history holds: a commit of the change's
own branch is one, and stays one on `main` where the change lands as one
merge commit, as the decision under "Landing" in `docs/DECISIONS.md` has
it. A landing that makes the branch's commits again, a rebase or a squash,
leaves the check's commit out of `main`'s history, and the same tree is
then refused with `ledger-held`. Against
the merge base it also refuses a change under a standing credit: a
`credited` row of which a member other than its `status` or an item of its
record differs, unless the head's row reads `open`; a row that comes to
read `credited` where its record, or the expected outcome or the block of a
case that record names, differs, where the items of a TLC record are the
record and each case's entry in `verification/tlc/expected.json`; a changed
item under a `held-bounded`
property
that links its record, unless the head resets it to `unchecked` or brings a
check at another commit; a row that reads `credited` where a file under the
base's `frozen_paths` is not held as the base holds it (a tracked file that
differs by Git's comparison, or by its bytes or its execute bit against
the base's entry, whatever a filter or a conversion of line endings makes
of them, a link to another target than the base's, a file or a link
the base lists under a name the rule reads as no path (no UTF-8, a control
character, a `.git` part, more than 4,096 bytes), a file Git
does not track, a submodule's entry, a file the index
marks as unchanged, skipped or unmerged), where the head's list lacks an
entry of the base's as it is written, or where the base's `project.yaml`
gives no list to compare, which a repair of the head's file does not lift;
a ledger that comes to hold the other kind of entries over an
entry under a credit; a row or a lane-backed property that enters above
`open` or `unchecked`; a row of the base that comes to read neither `open`
nor `credited`; and a status that rises beside any other edit of a
ledger the run reads: the change that raises a status writes a row's
`status`, or the `status`, `bounds` and `check` of properties that link a
record, and no other member of a ledger's document. A held property's compared items hold its
`text`, `form`, `intent.kind` and `statement`, a member that a side lacks
reading as `null`, at the commit its `check` names and against the merge
base alike, so a change of one of them is refused by the property's id and
the member's name unless the head resets the property to `unchecked` or
brings a check at a commit that holds the change. A property with no link
is the formal
validator's where its `intent.ref` does not name the catalog and its `check`
has no lane's form; one that does either is refused. A verification ledger
is read with the `project.yaml` beside
it, whose `frozen_paths` both of the list's readers must give alike (a
line of the list that holds white space other than a space, and an item
that is a dash alone, are among the forms refused), and
with each project file that a row's judge names with `--project`, whatever
the row's status: a named file whose list the rule cannot read is refused
as `ledger-project`, by the file's name. The
comparison of frozen paths reads the `project.yaml` beside the ledger and
each project file that the judge of a `credited` row names with
`--project`. A row whose `assumptions` name a record the catalog lacks,
name one on a row of another strength than `sampled`, or
are no list of texts, is refused by name, and under a standing credit a
`credited` row keeps each record its `assumptions` name as the base has
it. A row whose judge holds an absolute path among its words, as the id
of a record or of a row that opens with `/` or holds a `/` directly behind
a `:`, is refused by name, and so is a row of exact tests of a `lib` for whose
package `scripts/test-inventory.json` lists no target of its own:
the command `row` gives no verdict on either. The rule holds a row to
that command's reading of its five members and of its mutant's one line:
a row that lacks `statement.path`, `mutant.path`, `mutant.old`,
`mutant.new` or `mutant.expect`, states one of them as no text or a path
as none below the top or with white space in it, or holds an old or a new
text with a line feed, an empty old text or a new text that is the old
one, is refused by the member's name, as `row` refuses it. The rule reads no file
at a row's two paths: a `statement.path` or a `mutant.path` that names no
regular file of the judged commit passes the admission, and `row` ends on
it at exit 2, naming the member. The
hosted admission step runs `admit` with a base and no
`--ledger` on every pull request of this repository and every push to
`main`, so it reads the listed ledgers.

The refusals join the report behind the contract comparison's. Each is one
line on standard error, `verify-receipts: <code>: <reason>`, and one object
of the report's `refusals`, under these codes: `ledger-link`, a link whose
ledger, row, record, job or file does not resolve, a row whose members
or whose selection of tests the command `row` takes no verdict from, and a
`credited` row over a case of a `quint` record that the lane withholds
from credit or does not pin;
`ledger-no-link`, an entry the rule cannot read as a link, and a property
whose `intent.ref` names a record the catalog lacks; `ledger-held`, a
status of a lane-backed property without its evidence form;
`ledger-change`, a change under a standing credit, which the rule reads
with a base alone; `ledger-project`, a project file of a verification
ledger that is missing or gives no list to compare; `ledger-file`, a named
or listed file that is no ledger; `ledger-argument`, a `--ledger` value
that names no file of the tree or of the base; `ledger-deleted`, a ledger
the merge base holds and the head lacks; `ledger-list`, a list that is
malformed, names a missing path or drops a line the base's list holds. A
row links a record of the job `workspace`, `quint`, `loom` or `tlc`, and a
property a record of the job `quint`; a link to a record of another job is
refused under `ledger-link`. Two notices are lines of the same form that
refuse nothing: `ledger-left` names each property with no link and no check
of the lane form, which the rule leaves to the formal validator, and
`ledger-word` names an assumption of a row or an `intent.ref` that is a
record's id in one word and so names no record. The report holds the member
`ledgers`, the paths read, where a ledger was read. The command exits 1
with a refusal and 0 with notices alone.

## The row judge

Read this section before you write or edit a row of a verification ledger,
start the row judge or cite a run's result, and when a run of it exits above
0 or is killed. The row judge is
`bash scripts/tool.sh verify-receipts row`.
Its words
are the row's own `judge`: `--ledger <path> [--project <path>] --row <id>
--job <lane>`, then `--module <module>` for the jobs `loom`, `genmc`,
`kani` and `tlc`, whose records and receipts a module keys, and for no
other job, and a selection, `--record <record id>` or, for the
`workspace` and `loom` lanes, `--package <package> --target <target>` with
`--test <test id>` once or more. The module's word amends the clause of
the verification contract's specification by which a judge string keeps
its form: the judge of a keyed job names its record's own module, and the
judge of any other job names none. `row` refuses a keyed job with no
module or an empty one, another job with a module and a second `--module`
at exit 2 ahead of the receipt's placement, so it writes no receipt and a
receipt of an earlier run at that path stays, and hands the module to the
read-only path of `credit`; `admit` refuses a row whose judge's module
misfits its job or
is not its record's own. An arm of `row` serves each of the jobs `loom`
and `tlc`, and none serves `genmc` or `kani`, so `row` ends on a row of
one of those two at exit 2, and `admit` reads no link of a row's judge to
a record of one; it does resolve such a record where the row's
`assumptions` name it. `row` reads the lane run whose evidence
directory `EVIDENCE` names, with the receipt the lane's receipt step saved
there, through the read-only path of `credit`; with no `EVIDENCE` it runs
the lane's own recipe in a clean scratch copy of `HEAD`, which takes the
lane's whole time, but for a row of the job `quint`: that arm runs no
recipe, and the command refuses the row and asks for the evidence
directory of a stored lane run. A stored run of the `workspace` lane is made outside
the workflow at the commit that `row` judges, in a clean checkout, by the
commands of the workflow's `workspace` job under one `EVIDENCE` and the
workflow's `env` values, with `SPDK_PKG_CONFIG_PATH` naming the host's own
install: `bash scripts/rust-lane.sh toolchains` where the host lacks a
pinned toolchain, `bash scripts/rust-lane.sh workspace` with
`CARGO_BUILD_JOBS=2`, `bash scripts/rust-lane.sh summary workspace`, and
`bash scripts/tool.sh verify-receipts credit --job workspace --evidence <that directory>`,
which saves the receipt there. The install stands under a prefix that no
other program of the host writes to: the build watches that prefix whole, so
a file rewritten there makes the lane's test listing compile again and pass
its deadline. Make no edit,
commit or checkout between the lane's start and the `credit` step. Each
`workspace` row of a ledger is then judged with `EVIDENCE` naming that
directory, so those rows cost one lane run.
A stored run of the `workspace`, the `loom` or the
`tlc` lane is judged where its evidence holds `commit.txt` with the
judged commit's id and one line feed: evidence with no such record, or
with another commit, is exit 2. Each of the three lanes writes the record
ahead of its main build, where its starting directory is the top of a
repository at a commit where Git's status shows no tracked change and the
index marks each entry as a plain tracked file, where every path under
`crates/` that Git does not track is one it ignores, and where no untracked
`.cargo`, `.gitattributes` or `.gitignore` stands, an ignored one among them.
An ignored directory is read by its own name and not for what it holds. It reads `HEAD`,
the status and the marks again behind the suite and ahead of the selection's judgment
for the `workspace` and the `loom` lane, ahead of its judge for the `tlc`
lane, and at the script's end for all three. Each of these
reads has 60 seconds, and one that runs past them is a read that Git
cannot make. Where `HEAD` names another
commit, the status or a mark shows a change, or Git cannot read them, it
fails, and it first unlinks the record where the evidence directory allows
that. The record rests on what Git's status shows, read with
`core.fileMode` on and with replace refs off: a difference that a clean
filter hides from the status, or a change that is made and undone between
two readings, is not seen. A lane
that starts elsewhere writes no record and prints the reason on standard
error, and its run is judged from no
stored evidence. The lane's receipt binds the record's digest, the TLC
lane's where its judge could read the receipt's other inputs, and the
receipt step and the TLC lane's judge refuse a record of another commit
than the revision they write, as where a checkout moved between the lane
and the receipt step. `row` reads the record once and holds the judged
receipt to the digest of those bytes: a receipt that binds no digest of
the record, or another, is exit 2. A scratch copy stands under `TMPDIR`, which names a
directory that the caller alone controls: one that another user owns or
can write, a plain `/tmp` among them, is exit 2. A checkout whose sparse
patterns leave a tracked file out is exit 2 ahead of any copy: the index marks
such a file as skipped, and the command's opening comparison refuses an entry
that is no plain tracked file. Every run, one on a stored
lane run among them, stages the files of the admission's census under
`TMPDIR`, or `/tmp` where it names none: a `TMPDIR` inside the tree, its
Git directories or the evidence, or one at or under a directory that
a user other than the caller and root owns, or that its group or others
can write with no sticky bit, is exit 2. The recipe takes the
lane's pins that are values from the judged commit's workflow, over what
the caller's environment holds under their names: the toolchains `STABLE`
and `NIGHTLY`, and `SPDK_VERSION`, `DPDK_VERSION`, `SPDK_COMMIT` and
`DPDK_COMMIT` of the native install; a workflow that states one of them in
no form the reader takes is exit 2, and so is one whose top-level `env`
block holds a line that is neither blank, a comment nor an entry at two
spaces of a name and one value (bare with no `#`, in single quotes, or in
double quotes with no backslash), one that states a value bare where YAML
reads a number, a boolean, a null, a block, an alias, an anchor or a tag,
and one in which a line behind `jobs:` names one of them, another
toolchain pin or `RUSTUP_TOOLCHAIN` as a key; the one line
`RUSTUP_TOOLCHAIN: ${{ env.STABLE }}` passes by its exact text. The pins
that are places of a host stay
the caller's: `SPDK_PKG_CONFIG_PATH`, `RUSTUP_HOME` and `CARGO_HOME`. It exits 0 for a credited row, 1 for a mismatch, 3 for
an incomplete run and 2 for a tool failure. Every run records a signal
that reaches the command from its read of `HEAD`'s commit on, which stands
ahead of every read of the checkout's files: a run that a signal
interrupts there is an incomplete one, but for a signal that
ends a Git child of an opening read or of a scratch copy, or that the
admission's census takes, which is exit 2; a signal of a terminal that also
ends the Git of the comparison of a plan's copy leaves the run an incomplete
one, at exit 3, whose receipt says so; where its closing
comparison of the checkout then
fails, as under a signal that also ends that comparison's Git, it is exit
3 still and writes no receipt. Ahead of that point a signal ends the
command as it ends
any process. `--receipt FILE` names the one
file it writes, outside the tree and in a directory that the caller alone
controls, by the rule of `TMPDIR`: a receipt in or below a directory that
another user owns or can write is exit 2, and so is a receipt whose
directory, at the run's end, no longer stands where the run checked it: a
directory that was moved, with a link left at its old name, takes no
receipt. A receipt's `run` names the judged commit, says in `evidence`
whether the judged lane run was `stored` or one from a `clean-tree`, or
`none` where a signal ended the run ahead of that judgment, and
holds in `lane_receipt_sha256` the digest of the lane's saved receipt as the
judgment read it, `null` where it read none. Its `key` has no member for the
three, and its detail names the commit for a credited row and a surviving
mutant alone, so two judgments of one stored lane run leave equal keys: two
receipts with one such digest count as one lane run, two digests alone
prove no two, and a reader compares the commits of the two `run` members. `--mutant` first judges the same
evidence live, then applies the row's
one-line mutant in a scratch copy and reruns the selection's tests through
`reproduce-test`: exit 1 is then the row's own check rejecting the mutant
with the row's expected text, and exit 0 a surviving mutant. A rejection's
detail, which its receipt's key holds, is `<test id> FAILED: <mutant.expect>`,
the row's expected text as the ledger states it; the line of the failed
test's output that holds the text stands in the run's report, as `said`, and
on standard error, and in no receipt, so cite that line from the report. A rerun of the
workspace lane builds
its target over the workspace's packages, as the lane's
`cargo test --locked --workspace` does, so its test executable holds each
package with the features that the workspace's members ask of it, and it
runs the test executable of the test's own package and target: a build
that names no one such executable is exit 2. Ahead of the reruns of the
workspace lane of a selection that holds a library's test it builds the
workspace's library tests as the lane does, by the two selections that the
judged commit's `scripts/rust-lane.sh` states in its arrays `library` and
`tools_library`, so that the kernel library's test compiler and the tools
library's never run in one build; a commit whose script states no such
array, and a build that fails, are exit 2. A rerun holds
`KESTRIKE_REQUIRE_BODY=1`, under which a case whose body cannot run on
the host fails, so such a case gives no verdict. The head, the
evidence and each scratch copy name one commit, the checkout holds no
tracked change, and the ledger, the project file and the row's two files
are read as that commit holds them. The judged commit holds the root
manifest, the lock file, the census's declaration and the lane's declared
inputs as regular files. The admission runs on the checkout and reads the
sources of each package there, so a checkout that holds an entry Git does
not track, an ignored one among them, under `crates/<name>/src`, or at
that directory's name, at the package's or at `crates`, is exit 2: commit
the entry or take it out of the checkout. This check refuses no untracked
entry elsewhere. The judge of a lane that lists its models by their names
in the checkout still does: a model under `tla/` on a row of the TLC lane,
as that lane's paragraph below states, and a `.qnt` or `.py` entry directly
under `quint/` on a row of the Quint lane, where the row says that the saved
receipt differs from the derived one. So does the command itself, for a row
of every lane, for a file of the declaration that the admission reads for a
checker job that a record of the catalog names or that the workflow credits
by profiles (the job's declaration under `verification/`, and for `kani`
the Verus lane's declaration and trust inventory as well): the judged
commit holds each such file as a regular file, and an untracked copy at
its path, where the commit lacks the file, is exit 2.
A model under `quint/` that the admission's listing of the Quint cases reads is not held so: where the judged commit lacks one, a copy that Git does not track feeds that listing for a row of another lane.
A judged commit that lists a link whose target is
absolute, passes above the top or names no regular file or directory of
that commit is exit 2 as well: a copy holds a link by its text and not by
what it leads to. An exact test is held to an `ok`
outcome in the lane's receipt and under the judge's own target in the
lane's run, which the command reads of the judged commit from Cargo's
metadata: `lib` is the package's library, whatever its name, and every
other word the package's target of that literal name. A name that passed
in another target credits no row, and a target that the judged commit's
package does not hold, or whose test executable's name a second tested
target of the package bears, or a tested target of another package of the
judged commit's workspace, or that `scripts/test-inventory.json` does
not list for the package, or lists for another as well, is exit 2. A run
of exact tests, stored or live, reads those targets in a scratch copy of
`HEAD`, so it needs `cargo` on the search path and a `TMPDIR` as a run
from a clean tree does. That copy is held to the commit, its `HEAD` and each file
that the commit lists, behind the reading, as a lane's copy is behind the last child
ahead of the lane's receipt: a copy that departs from it is exit 2. The mutant
run takes a test by its package and target, the library as `lib` or an
integration test of the package: a target of another kind, a binary's
among them, is exit 2 ahead of the lane's judgment. A record's test is
rerun in the one tested target of its package whose test executable bears
the name that the inventory lists the test under, which the mutant run
reads from Cargo's metadata as well: a name that no tested target of the
package bears, or more than one, is exit 2 ahead of the lane's judgment.
A run removes its
scratch copies, but for four kinds, which it leaves whole and names as it
ends at exit 2: one in which a child of the run was not seen to stop,
one that holds a directory of another file system than its own, as a mount
of one below it is, one at whose name, or at whose worktree's, another entry stands
than the directory that the run made, as where a child moved it and left a
link, and one that it cannot read to tell. The last three hold as well of
the directory that Git keeps for the copy's worktree in the checkout's own,
which Git's removal empties too, and a copy stays where one of the two files
that join the worktree to that directory, its `.git` and the directory's
`gitdir`, leads elsewhere. The run asks behind the copy's making, ahead of its
first use, behind each child and ahead of the removal. A run the
system kills leaves `verify-receipts-row-*` under `TMPDIR` as well.
`git worktree remove --force --force <directory>/tree` and the directory's
removal clear each of these copies, and neither looks at what it takes: run
them once no process writes there, nothing is mounted in the copy or in that
directory of Git's, the three directories are the ones that were made, and the
worktree's `.git` and that directory's `gitdir` lead to each other. The
refusal names the first entry that it met, and there can be more. For a copy
whose `.git` or `gitdir` leads elsewhere the refusal names that file and the
path that it holds, and no removal: the run asked Git for none and made none,
so find out who wrote the file ahead of any removal by hand. A bind
mount of the copy's own file system below one of these directories is not seen:
the removal then takes the files behind it and can fail at the mount itself, so
the copy can stay behind in part. A copy stays too where the Cargo that reads
its configuration was not seen to end, or its output was not read to the end,
which it reaches once no process holds it: a process still held it when the time
of the reading was over, it passed the bound of the reading, or the reading
failed.

A row of the Loom lane names its module and selects one record of that
module, or exact tests of the library that holds the module as
`--package <package> --target lib`: the package is the one whose targets in
`scripts/test-inventory.json` hold the module's declared target, and
`admit` and `row` refuse another package or target. A run of exact tests
and a mutant run read the judged commit's targets from Cargo's metadata
and are exit 2 where the package's library reports its tests under another
name than the module's declared target. No check holds an exact test to the
tests that the module declares, so a row can name another test of the
library. A test whose executable never started reads as a mismatch where
the run reached its judgment, as a test with no `ok` outcome does; the
lane's `run.txt` shows whether a `Running` line names the executable. A run
that cannot build or list it ends ahead of the judgment as a tool failure.
A credited or a mismatched detail
states what the run shows of Loom's search, ahead of the records the row
assumes: `search loom v<version>: no LOOM_ variable in the lane's
environment`, and then what was read of Cargo's `env` table. The version
is the `- loom v` line of the lane's pins, and the rest is what
`loom-env.txt` of the evidence records, the file in which the lane lists
the `LOOM_` variables that its environment kept behind their clearing.
A credit and a mismatch need that statement: for such a run, evidence with
no such file, or with a variable listed there, a lane
receipt that binds no digest of the file or another digest than the
file's bytes give, and a
receipt whose pins name no one version of Loom, are exit 2: a run that
states no search gives no verdict. A run that was stopped ahead of its
verdict states no search and is an incomplete one, exit 3, also where it
ended ahead of the file. The arm reads the file once and reads
that it lists no variable from the bytes it held to the receipt's digest.
A run from a clean tree reads the
Cargo configuration in effect for its scratch copy ahead of the lane's
first step and again behind its steps, and is exit 2 where its `env`
table sets a `LOOM_` name at either reading, which Cargo would give each
test it starts; its detail ends `and none in Cargo's env table ahead of
and behind the lane's steps`. The two readings bound the time between
them and prove nothing of it: an entry that is set and taken out between
them is not seen, and neither is a variable that a Cargo target runner
sets, or one that a package's build script gives its tests by a
`cargo::rustc-env` line. No build script of the workspace names a `LOOM_`
variable; a change that adds one makes the statement false. A second
reading that fails is reported as a configuration that differs behind the
steps, with the cause behind those words. The detail of a stored run ends `Cargo's env table unread`, and no
file of its evidence changes that. Neither detail states the bounds a
model ran under: Loom takes them from the model's builder in the source
at the judged commit wherever no `LOOM_` variable reaches the test. The
recipe is the hosted `loom` job's two steps under the
workflow's `STABLE`, `NIGHTLY`, `LOOM`, `CARGO_BUILD_JOBS` and
`RUST_TEST_THREADS`, and then the lane's receipt step. Both steps run
under a home that the recipe makes beside the scratch copy's worktree,
and an entry at its name that is no directory of the caller's alone ends
the run at exit 2 ahead of the next step. `--mutant` applies
the row's line and reruns each test of the selection through
`reproduce-test --release` under `RUSTFLAGS="--cfg loom"`, with no
`LOOM_` variable in the rerun's environment and a watchdog of 3,600
seconds a test; the reproducer starts the test executable itself, so no
`env` table of Cargo reaches a rerun.

A row of the TLC lane names its profile as its module and selects one
record of that profile; exact tests, a record of another profile and a
record of another job are exit 2 ahead of the lane's judgment, though
`credit` itself credits a `pr` record from a `scheduled` run. `row` judges
the row from the lane run's evidence, the lane's directory or an intact
copy of it, through the read-only path of `credit`, which starts
`judge-tlc derive` on the evidence and compares the receipt that the
lane's own judge saved there, so a run with no saved receipt is exit 2.
The lane's receipt lists no case of a profile that its judge refused, so
such a run attributes its refusal to no case: a run whose receipt records
an interrupted model check, exit 124 of the lane's limit, 130 or 143, is an
incomplete one, exit 3, and `row` ends every other
at exit 2 with the lane's reason, under `--mutant` as well, and a live
run of the lane gives no exit 1.
The lane's judge saves its receipt inside the lane, so a credited receipt
gives a verdict only where
[the lane's own end](#lane-evidence-and-flaky-tests) is that credit, and
every other end is exit 2. `row` lists the entries directly under `tla/` whose names end in
`.tla` or `.cfg`, the files the lane's judge reads by their names, and
is exit 2 where one of them is no regular file of the checkout and of
the judged commit, by its name: ahead of the lane's run or of a stored
run's judgment, and again at the run's close. A checkout whose `tla`
it cannot list is exit 2 as well. Between the two listings the lane's judge
and `credit` read the models again, and a model that the judged commit does
not hold and that stands at one of these readings is exit 2. A model
that enters `tla/` and leaves it between two readings is not seen.
The judged commit holds `verification/tlc/expected.json` as a regular
file. A case's entry in a detail line is `<case>: ok` for a check that
completes and `<case>:` with the outcome line the case declares for
every other, as `Error: Invariant Capacity is violated.`. With no
`EVIDENCE`, `row` runs the hosted `tlc` job's two steps in a clean
scratch copy under the workflow's `STABLE` and `NIGHTLY`, and judges the
receipt that the lane's judge wrote. The lane's step has a limit of 215
minutes; the summary's step, and the processes that `row` starts for its
plan, have none. That run keeps the caller's home
directory, and asks neither that `HOME` is an absolute path nor that it
stands outside the judged tree: the lane holds the pinned JDK and the TLA+ tools jar in its
cache there, installs them on a cold cache where `GH_TOKEN` grants the
fetch, and compares both with the digests of
`verification/tlc/expected.json` on every run, ahead of its first start
of either. It first fails where the cache entry's name is not 16 lowercase
hexadecimal digits of each declared digest. A cached tool that differs is
installed anew under `GH_TOKEN` and compared once more,
and without the token the lane fails with the tool's path and starts
nothing of the entry. The comparison covers the files as it read them; a
process that rewrites the cache behind it is outside it. The lane's step
takes up to 215 minutes. `--mutant` reruns nothing: the lane ran
each control of the record on a copy of its model with the control's
mutation made, and a credited record is one whose controls each ended in
their declared outcome. Of the record's controls `row` takes the one
whose case declares the mutant's old and new text as its mutation of the
model at the mutant's path under `tla/`, read less one final line feed
where both texts end in one; no such control, or two, is exit 2, and so
is a control whose declared outcome is no violation of an invariant or
of an action property. Exit 1 names that control
with its declared outcome, where the row's expected text ends that line
and holds the outcome whole; with another expected text it is exit 2.

For the `quint` lane the command judges a record from a stored lane run alone, with no `EVIDENCE` at exit 2, and a stored run that holds no `results.json`, or whose results state another revision than `HEAD`, is exit 2. A join of shards is judged only where `GITHUB_RUN_ID` and `GITHUB_RUN_ATTEMPT`, or `QUINT_HOST_RUN` with neither of them, name the run that produced it, and a join with a shard whose results state another run or attempt than the join's is exit 2. `--mutant` reruns nothing there: exit 1 names the one control of the record whose case declares the row's replacement in the model file at the mutant's path, where the row's expected text ends that control's line and holds its declared outcome whole; no such control, or two, is exit 2. The image that runs the command lists the cases, so it is built from a commit whose Quint lane sources are the judged commit's.

## Source pushes

Keep the reviewed head when only `main` advances. Update the source branch
for a fix, a dependency, a conflict or an explicit base or stack requirement.
Combine updates that can wait for the same push.

Once a head has its required read and no open blocker, do not push a fix
for a suggestion alone. The push changes the head and starts its reviews
again. List the suggestion under "Review remainder" in the pull request's
description, as [Landing](../DECISIONS.md#landing) directs. Include the fix
when a blocker, a conflict or a failed check needs a push anyway.

A [pre-push hook](#pre-push-checks) run satisfies a rule to run a check
before pushing when it runs the required command on the same tip with the
required inputs and base. Run it separately if the rule explicitly asks for
a manual run or the hook lacks a matching run. Also run it separately
to test the hook or diagnose a failure. Keep the hook enabled on the push.
Resolve failures before retrying.

Before landing, select the required checks again. Use the rules and
registries on the combined tree and compare that tree with the current
base. A new row in `verification/models/links.json` on `main` can cite a
file the branch edits and require a check the push never selected.

For each required check the [landing gate](#a-landing-gate-outside-the-workflow)
omits, run it on the combined tree if it is newly required or any of its
inputs changed. This applies to `model-links check`, `chaos-validate-contract`
and `chaos-receipt-replay`, among others. Follow each check's own comparison
rules and require a pass. If the base moves, repeat the selection and
recheck any new or affected results before landing.
Verify review of the final head under [Landing](../DECISIONS.md#landing).

## Pre-push checks

With `git config --local core.hooksPath .githooks`, `.githooks/pre-push` reads
Git's ref lines from its standard input once and holds them in the shell,
its only copy of them. It runs `bash scripts/tool.sh no-python --pushed`, which
holds the tree of each pushed tip to
[the no-Python rule](tools.md#the-no-python-rule), then
`bash scripts/tool.sh pre-push-checks REMOTE` and then
the user-wide hook, each with those bytes on its standard input through a
pipe. An exit status of either tool other than 0 ends the hook with that status
before the next reader starts, and so does the user-wide hook's. A reader that
exits before it has read the lines decides with its
exit status as one that read them. A writer of the lines that fails
otherwise, or that a signal ends, fails the push where its reader exits 0.
A reader that leaves a process holding its standard input open and unread
holds the hook as it would hold Git, once the lines are more than a pipe
holds. Before it starts the tool, the hook refuses with
exit 2 an input that holds a NUL byte, which Git writes in none of its ref
lines, and with exit 1 an input whose read ends before the input does. Behind
its last reader the hook reads each pushed source again and refuses the push
with exit 1 where the source names another object than its ref line gave: for
an HTTPS remote, Git reads the source's name again behind the hook, so a commit
made while the checks ran would go out unread. A commit made between the hook's
read and Git's still does; `git push REMOTE ID:refs/heads/NAME`, with the
commit's id, sends that commit alone. The tool
`pre-push-checks` runs the checks
`AGENTS.md` requires before a push, each in a worktree of the pushed tip that
it adds under `TMPDIR`, or `/tmp` when `TMPDIR` is unset or empty, and removes
at the end. The worktree checks run the pushed tip's own scripts, a fetched
commit pushed under a new name included; the test selection's check, receipt
admission, receipt replay, links check and Verus reconciliation run the hook's
own image on the tip's tree. A failed check blocks the push. The
tool trusts no more of the directory `TMPDIR` names than its checks show. For
the scratch directory, the
tool reads each owner as `stat` reports it, and classifies a reported owner
as foreign where it is neither the pushing user's id nor an id 0 that the
tests of the next paragraph take for root's. Exit 2 is a refusal by one of
the tests listed here. Before it reads its standard
input, the tool refuses with exit 2 a directory there whose reported owner
it classifies as foreign, and one whose mode, or the mode of a
directory its path is reached through, from the root down and through links,
gives its group or every user write access without the sticky bit: such a
user could swap a worktree or a directory on the way between the
steps that name them. The scratch check reads owner, mode, link and mount,
and no access control list on any system: a scratch directory, or a
directory above it, that a list opens to another user passes it. On macOS
a worktree made below such a directory inherits each entry of the list that
is marked for inheritance, whatever mode the tool gives the worktree; the
Cargo row's read of a list, stated under that row, covers the directories
that row trusts. A directory in which the path looks up only `..` is
not judged by its mode: `..` resolves to that directory's parent whatever
its entries are, and moving the directory takes write access to that
parent, which is judged. So `TMPDIR=BASE/shared/../private` passes where
`BASE/shared` has mode 0777, and `BASE/shared/inner` is refused. The tool
holds one path as it walks and drops that path's last name at a `..`, as
the kernel does. On Linux it opens each entry of the path once, with
`O_PATH`, `O_NOFOLLOW` and `O_CLOEXEC`, through the descriptor it holds for the
directory above, and reads the entry's status, its mount id, its
filesystem and a link's text through that one descriptor: all of them
belong to one object, whatever stands at the entry's name a moment later. The
open asks for a directory first, with `O_DIRECTORY`, which mounts an
automount point as a lookup of a name below it would; where the kernel
answers `ENOTDIR`, a second open takes the link or the file as itself. An
automount point on the scratch path is mounted by the walk's own
directory-first open and held by the walk's descriptor through the final
check; the final open triggers no mount at the last name, so where the
mount has gone by then it reads the mount point underneath, whose device
differs, and the push ends with exit 1, while the `mkdir` that follows
resolves the path again and can bring up a mount the check did not read. A
directory that the second open returns behind a directory attempt that
answered `ENOTDIR`, as where the automount daemon ended the mount request
with that error, is refused: the push ends with exit 1 and
`pre-push-checks: ENTRY: the open that asks for a directory answered ENOTDIR for a directory, as a failed automount does`.
The walk's directory-first open of an automount point waits on the
automount daemon with no bound of the tool's own. The walk
reads an entry's mount id, and the listing where the mount is new to it,
ahead of the entry's status, and the open itself reads no status: for a
mount that the listing refuses, the tool makes no status read of its own
and opens nothing below it. The request for the mount id can itself reach
the server of the mount's file system. The walk's other
calls on a mount it passed, the opens of the entries below the mount's first
one and of `..`, the reads of an entry's status, mount id and
link text, the file system query of a link and of the directory that holds
it, the open by name that confirms a recorded mount, the final open of the
scratch path with the reads of its status and mount id, and the `mkdir`
of the worktree, wait on that mount's file system with no bound of the
tool's own either. A
name that the walk looks up a second time in one directory resolves to the
entry it holds for that name. For a `..` the walk opens `..` in the
directory it stands in and steps to the directory it holds above where the
device and inode match and any two reported mount IDs match; where they differ, the push
ends with exit 1 and
`pre-push-checks: ENTRY: the entry changed while it was read`. A mode read
at a `..` step counts for the directory above. Its group and other write
bits join those that the owner tests read for that directory's links and
directories, a link or directory held from an earlier lookup included. Where
the mode gives such access without the sticky bit, the next lookup of a name
other than `..` in that directory is refused, and so is the directory itself
where the path ends there; a `..` there is resolved as this paragraph states
for every `..`. The walk
keeps every descriptor open through the mount listing and the final path check.
A walk holds at most 256 entries, including `/`, each new lookup in a held
directory and each `..` it opens. A path can reach this limit below `PATH_MAX`.
Unless a mount refusal or a recorded signal takes precedence, a path that needs
more entries ends the push with exit 1 and
`pre-push-checks: ENTRY: the scratch path leads through more than 256 entries, the most one walk holds; set TMPDIR to a directory on a shorter path`,
where `ENTRY` is the first entry past the bound. Off Linux the tool holds
pathname observations under the same cap and runs neither mount test below. A `TMPDIR` whose absolute path holds `PATH_MAX` bytes or
more, 4096 on Linux, ends the push before any status is read, with exit 1
and `pre-push-checks: PATH: File name too long (os error 36)`. It also refuses a directory there whose path passes
through a link whose reported owner it classifies as foreign, in a directory
its group or every user can write, a sticky one included, since a user who
owns such a link can replace it. A link with such an owner is trusted where
the directory that
holds it gives its group and other users no write access. A directory above
the scratch directory whose reported owner the tool classifies as foreign is
refused whatever the mode
of the directory that holds it, since its owner can rename what stands below
it between any two steps: on a mount that reports the owners its filesystem
stores, `/tmp/build/tmp` is refused where another user made
`/tmp/build`, and `/home/alice/tmp` is refused for every pusher but Alice,
root included. The remedy for a refused directory is a `TMPDIR` outside it.
The sentence names the scratch directory and the entry. The filesystem root
is judged as every directory on the way is: a `/` whose reported owner the
tool classifies as foreign
is refused, and since every path passes through it, the remedy is a host or
a user namespace in which root or the pushing user owns `/`. The tool
refuses every link in a directory on procfs, whoever owns it and whatever
its text, with exit 2 and a sentence that names the link: the kernel can
follow such a link to a place its text does not name, as it does for
`/proc/<pid>/fd/<n>` and `/proc/<pid>/root`, and the remedy is a `TMPDIR` that names the
directory by its own path. `/proc/self` is itself such a link, so a path
through it is refused too, and so is a path through an ordinary link whose
target passes through one. The tool asks for the filesystem of the
directory that holds a link and of the link itself, each through the
descriptor it holds for it; where either is procfs the link is refused, and where either query
fails the link is refused with a sentence that says its filesystem cannot
be read. Each query is an `fstatfs` on a descriptor
opened with `O_PATH`, which Linux answers from 3.12. That is the oldest
kernel the check supports: on an older one the three files of procfs, which
the tool tests through such a descriptor too, read as absent, so every
push, with a link on its scratch path or with none, is refused for two
files that cannot be read, ahead of the walk. The scratch walk refuses a mount it identifies as
ID-mapped; where the kernel cannot report that attribute, a directory
another account owns can still appear to belong to you or root, so choose a
private `TMPDIR` reached only through mounts that are not ID-mapped, or push
outside the container if `/` is one. For `/`, each directory on the way,
each link itself and the scratch directory, the tool takes the id of the
entry's mount from `statx` on the descriptor it holds for the entry and
reads that mount's line of
`/proc/self/mountinfo`. The tool reads the listing each time the walk
crosses to a mount it has not read yet, behind the open of that mount's
first entry and ahead of its next open. It
also opens a separate descriptor for the final listing before the walk
reserves its entry descriptors. It reads the final contents after the walk's
last open, with every entry still held. It takes every reading from procfs alone and
reads to a bound of 4 MiB, as bytes: a mount's name may hold any byte, and
only the judged mount's own line is parsed. An entry whose mount has the option `idmapped`
among its per-mount options, the line's sixth field, is refused with exit 2
and a sentence that names the entry, and so is an entry whose mount id the
listing does not hold on exactly one line that goes on behind its options to
the separator `-` and the filesystem's type, as with a
listing that cannot be read. The kernel writes a line feed in a field ahead
of the separator as an escape. Behind the type, a filesystem that prints
its own source, as CIFS does, or its own options can write a raw line feed,
which cuts the line there; the judged mount's line is read by its part
ahead of the cut. Text behind such a line feed that reads as a line of the
judged mount's id gives that id two lines, which is a refusal. The kernel
may reuse a removed mount's ID once its last reference goes away. Each
held descriptor keeps its mount ID allocated through the listing read.
A detached mount has no genuine record in the listing, which normally
leads to an unlisted refusal. The text parser cannot distinguish a
record-shaped continuation from a genuine mount record where a filesystem
supplies an unescaped line feed, as CIFS, 9p and AFS can, so the listing
alone does not show that a held mount is still attached. Behind the final
listing, with every entry still held, the tool therefore opens by name the
path at which it first read each mount, with `O_PATH` and `O_NOFOLLOW` and
no request for a directory, and requires the same mount id there: a
detached mount stands at no path, and its id names no other mount while
the walk holds its entry. A recorded path of `PATH_MAX` bytes or more,
which the kernel takes as no one name, is opened name by name from a
descriptor of `/` that this step opens, with a request for a directory
(`O_DIRECTORY`) for each name but the last, and the last name is opened as
a shorter path is. Where a path names an entry on another mount or
cannot be opened, the push ends with exit 1 and
`pre-push-checks: ENTRY: the path names an entry on another mount than the one the walk read it on, as where a mount was placed or detached on the path while it was read`,
or the open's error. A mount that the listing read at its crossing refuses,
or does not hold on one line, or a listing that cannot be read there, stops
the walk before it opens another entry, so the walk opens no entry below a
mount it has not judged by a listing read behind the open of that mount's
first entry. The final read governs all passes. A server of a refused
mount has seen the lookup of the mount's first entry, which the walk needs
in order to read the mount's id, and can delay it; a mount whose line
changes behind its crossing is refused by the final reading with entries
below it opened. A mount refusal takes precedence over the walk's other
results. A recorded signal takes precedence over both. A mount that the walk's own
opens bring up, an automount, stands in the listing by the time it is
read. Inside a plain chroot whose directory is no
mount, the listing leaves out the mount that holds `/`, so every push is
refused for `/`; the remedy is to make the chroot's directory a mount first
(`mount --bind DIR DIR` before `chroot`), or to push outside it. The kernel reports the mount id from Linux 5.8,
and ID-mapped mounts and the option both come with Linux 5.12, so the
ID-mapped test holds on every kernel that has such mounts. Where `statx`
reports no mount id for an entry, as on a kernel before 5.8 and where the
kernel or a sandbox's filter answers the call with `ENOSYS`, the walk makes
neither mount test for that entry, the ID-mapped one or the FUSE one below,
and goes on by the reported owner: a missing mount id is no evidence that
the entry stands on no FUSE mount. Two
mounts stay outside the test: an overlay whose lower layers are ID-mapped
shows translated owners and its own line carries no such option, and a
filesystem whose server chooses the owners it reports is read as it
reports, a FUSE mount excepted. The server of a FUSE mount answers each
status as it chooses: an account that mounts one with `allow_other` on a
directory of its own in a sticky directory can report the mount's root as
root's and a directory below it as the pusher's. So the walk refuses, with
exit 2, an entry on a mount whose filesystem type, the field behind the
separator, is `fuse` or `fuseblk` or one of the two with a subtype
(`fuse.NAME`), unless the `user_id=` among that mount's
super options, the id of the account that made the mount, is the pushing
user's id or 0. `fusectl`, which has no server, is no such type. A mount of such a type whose line gives no `user_id=`, or
more than one, is refused too. The sentence names the entry, the mount by
its id in `/proc/self/mountinfo` and the id that made it, and the remedy is
a `TMPDIR` on another file system. The kernel prints that id as the user
namespace of the mount shows it, so the comparison holds only where the
pusher's ids are the host's: under the id map that is the one line
`0 0 4294967295`, which the kernel accepts only over a parent namespace with
the same line. Under any other reading of the map, one that covers every id
in other lines included, since such a map can exchange two ids, the walk refuses
every mount of such a type, with a sentence that says it cannot tell which
account the id names, and the remedy is a `TMPDIR` on another file system
or a push from the host's initial user namespace. Where the map cannot be
read or has another form, the pusher may stand in the initial user
namespace under a sandbox that hides the file, so the sentence says that
the tool cannot read `/proc/self/uid_map` as a map of user ids, and its
second remedy is a view of `/proc` that shows that file. A rootless container
whose root is such a mount, as fuse-overlayfs gives it, is refused so for
every path. In the initial namespace one limit stays: a mount that another
user namespace made and that was brought into the pusher's mount namespace
prints its maker's id in that namespace.
The tool reads no mount's id map. The tool calls `statx`
by its system call number with the call's five arguments: glibc before 2.28 and musl before 1.2.5 have no
wrapper for the call, and the call by number builds against both. It is the
form the Rust standard library falls back to on glibc where the wrapper is
missing. The call also supplies a zero sixth word for musl's `syscall`;
the kernel uses five. The tool asks `statx` for the mount id alone, with
`AT_EMPTY_PATH` on the descriptor it holds for the entry. `AT_STATX_DONT_SYNC`
allows FUSE implementations that honor it to use cached attributes for this
mount-ID request. The tool reads the entry's owner, mode, kind, device and inode
from a separate metadata request on the same descriptor. An `ENOSYS` from the
mount-ID request counts as an unavailable syscall only if a separate null-path
probe also returns `ENOSYS`. The probe asks with no flag at the working
directory, a second descriptor, so a filter that answers `ENOSYS` for the
entry's descriptor or for the request's flags alone ends the push with exit
1; a filter that answers every `statx` so reads as a kernel without the
call. Where the
kernel refuses the call with `EPERM` or `EACCES`, as a sandbox's
system-call filter does and as a file system does that admits another
account alone, the tool refuses the scratch directory with exit 2
and a sentence that names the call and the entry, and the remedy is a
sandbox that allows `statx` or a `TMPDIR` on another file system. `ENOSYS` reads as a kernel that reports no
mount id. Every other failure of the call ends the push with
exit 1.
The tool
reads the statuses again before each worktree it adds under the scratch
directory, and makes that worktree's directory only where this second read
reached a directory and the kernel resolves the path to the same directory:
where a name on the way is absent then, where an entry on the path is a
file, or where the path passes through more than 40 links,
the push ends with exit 1 and a `pre-push-checks: ` line that names the
scratch directory and the entry, and so it does where the kernel resolves
the path to another entry than its names and links give. It ends the same
way for a failed entry or link read, unless a mount refusal or signal takes
precedence. The Linux link reader takes up to 65,536 bytes from the held link;
a longer target returns `ENAMETOOLONG`. Failure to make a relative `TMPDIR`
absolute gives the system's error. At final confirmation the tool compares
device, inode and mount ID (if either observation reports one). Its open
takes the entry the pathname resolves to with `O_PATH` alone, and the
comparison accepts a directory alone. A final owner
or mode that fails the same policy also vetoes the result. The final comparison
checks the directory the pathname resolves to at that moment. The following
`mkdir` resolves the path again. A push that adds no worktree
under the scratch directory does not end for a path that names no directory. A default `/tmp` that is sticky and reports root as its owner
passes. The cases of the tools crate's `tools` test executable make their
scratch directories in the directory `CARGO_TARGET_TMPDIR` names, `tmp` of
the target directory in Cargo's default layout. Cargo makes it and the
directory that holds it with the mode the run's umask leaves, which the
group can write under a umask of 002, so the first case of a run that takes
that root (`scratch_root` in `crates/kestrike-tools/tests/scratch_support.rs`)
clears the group's and other users' write bits of those two directories,
each where the run's user owns it and it has no sticky bit, and asks for no
other change; the kernel also clears the set-group-ID bit of a directory
whose group a run without `CAP_FSETID` is not in. The run's user loses no access, and
another user of a group that shares the holding directory can then create no
entry in those two directories. Every directory above the two keeps its
mode, and the same first call judges each of them, with each directory that
the root's spelling leads through on the way to the holder, ahead of the
clearing, and behind it the two as the clearing left them and the whole
spelling again: where another account than the run's user and root
owns one of those directories, or its group or other users can write one,
sticky or not, `scratch_root` panics in every case that takes the root. A
case that takes the scratch root therefore runs only under a target
directory whose every ancestor belongs to the run's user or to root and
takes the writes of neither its group nor other users; the scratch check of
this section, which judges the tool's own scratch directory, still refuses
such a mode only without the sticky bit. The hook's Cargo rows build into
`target/tools` of the checkout, so the checkout's top and `target` stand
above that root and its holder: in a checkout whose top or `target` its
group can write, as one made under a umask of 002, a case of such a row that
takes the scratch root panics until that write bit is cleared. A target
directory with further new directories above it needs those cleared once by
hand. The lanes have one: `scripts/rust-lane.sh` puts each target directory
in `$HOME/.cache/kestrike-target`, which Cargo makes with the first build
(the lab step's is a directory that each run makes under the checkout's
`target` and removes), one for each checkout and suffix,
and on a host where `$HOME/.cache` did not exist before that build Cargo
makes that directory too, with the same mode. So on a host whose lanes run
under a umask of 002, run
`chmod go-w "$HOME/.cache" "$HOME/.cache/kestrike-target"` once after that
build. The cases of `spdk-sys` that take their directory from `scratch` of
`crates/spdk-sys/src/generators_tests.rs` judge every directory from `/` down
to the build's output directory and change no mode, so a host runs the lanes
that build that crate's tests under a umask that clears 022. The umask governs
the directories that Cargo makes from then on, so a host that built under a
umask of 002 removes the lane's target directory once. The hand step above the
target directory stays as it is.

Apart from the cases of `crates/kestrike-tools/src/plants/child_tests.rs` and
`crates/kestrike-tools/src/plants/run_tests.rs` that watch for a child's
start of a program, which watch every process's opens of that program for
execution, and the one of
`crates/kestrike-tools/src/readiness/rerun_tests.rs` that reads the opens and
closes of a new file, which keeps a watch of every process's opens,
the cases of the tools crate's library tests that count or name the opens of
a scratch directory's files take `Opens::own` of
`crates/kestrike-tools/src/measurement_frame/test_support.rs`, which tells
the test process's opens from every other process's, so a program of the
host that opens each new file once adds no name to `Opens::present`, and the
doc comment of `Opens::opened` states where a count or an order can still
differ under such a program. They need a host that gives a process without
`CAP_SYS_ADMIN` an fanotify group that reports a directory's handle and a
name (`FAN_REPORT_DFID_NAME`: Linux 5.13 or later, and no seccomp filter on
`fanotify_init`), a free group under the user's
`fs.fanotify.max_user_groups`, and a temporary directory on a file system
that gives a file handle for a directory. Where the group or its mark cannot
be made, each such case fails with the call's name and its error
(`fanotify_init: ...` or `fanotify_mark: ...`). The plants cases take
`Opens` of `crates/kestrike-tools/src/plants_tests.rs`, an fanotify mark of
the program for `FAN_OPEN_EXEC` (Linux 5.0 or later): a program of the host
that reads the program adds no event, and one that starts it adds one. They
need the same of a host, with a group that reports a file's handle
(`FAN_REPORT_FID`) and a file system that gives a file handle for the
program, and they fail in the same form where the group or its mark cannot
be made.

Inside a user namespace whose map leaves ids unmapped, every unmapped
account's directories read as one id, the one in
`/proc/sys/kernel/overflowuid`. The tool reads that file and
`/proc/self/uid_map`, each through one descriptor, and takes an owner that
reads as that id for an unmapped account before it compares the owner with
root's id and the pushing user's. It refuses the scratch directory, whatever
its path and whatever the map, with a sentence that names
`kernel.overflowuid` and its value, where that value is 0 or the pushing
user's id: an ID-mapped mount, or a filesystem mounted in another user
namespace, reports an owner it leaves unmapped as the overflow id under any
map of the process, so such an owner would read as root's or the pusher's.
This holds in the initial namespace too, for the account `nobody` under the
default value 65534 and for every account where the value is 0. The remedy
is a push as an account whose id differs from the value, another value of
the sysctl set by the host's administrator, or a push from a host or a user
namespace where the two differ. The tool refuses the same way where the map
leaves the pushing user's own id unmapped, as with a map that holds no line;
the remedy is a user namespace that maps the pushing user's id. One
exception passes a directory on the way whose owner reads as the overflow
id. It rests on the owner of the opened `/proc/sys/kernel/overflowuid`, which
the initial namespace's root owns: where that owner reads as the overflow id
and no line of the map covers the id, root itself is unmapped, as in a
namespace that maps the pushing user alone. The tool cannot tell root's
directory from another unmapped account's there, and passes a directory with
that owner where the directory that holds it gives its group and other users
no write access: such a `/`, `/home` and `/tmp` pass on the way to a `TMPDIR`
the user owns, and such a `/tmp` is refused as the scratch directory itself,
with
`pre-push: the scratch directory /tmp reads as owned by the user id ID, which is neither your id nor one the tool takes for root's; set TMPDIR to a private directory, one that you own and only you can write`,
where ID is the id the tool read.
In a namespace that maps the initial namespace's root, as the map `0 0 1`
beside the pusher's line does, the file's owner reads as the id root is
mapped to and a directory
that reads as the overflow id is another account's: it is refused, and the
remedy is a `TMPDIR` outside it. A namespace that maps an id 0 of its own,
such as a container's root, while the initial namespace's root is unmapped,
has the exception as the pusher-alone namespace has it. In the scratch
check, a reported owner of
0 that is not the pusher's is taken for root's only where the initial
namespace's root is shown to read as 0: where the owner of the opened
`/proc/sys/kernel/overflowuid` itself reads as 0. For this check the
overflow file's owner gates trust in a reported 0 for a pusher that is not
0; it does not establish who owns another inode. Where that owner reads
otherwise, as under a map that gives id 0 to another account of the host
(`0 4242 1` beside `1001 1001 1`), a directory or a link that reads as
owned by 0 is another account's and is refused as one, in a sticky
directory too; no other id gains trust by this. A filesystem root that
reads as owned by such an id 0 is refused, and no `TMPDIR` remedies it: the
remedy is a push outside that container, or from a host or a user
namespace whose root directory the pusher or the initial namespace's root
owns. A pusher that is not id 0 inside a rootless container whose root
directory belongs to the container's root is refused so. Where the map
cannot be read, on Linux, a reported owner of 0 that is not the pusher's is
root's only where the owner of the overflow file reads as 0, the rule the
host stop row has; where that owner reads otherwise, an owner of 0 is
another account's and is refused as one. Where neither file can be read,
as in a tree with no procfs or under a sandbox that hides both, and where
the map cannot be read beside an overflow file that reads and holds no id,
the tool refuses the scratch directory with exit 2 and
`pre-push: the scratch directory PATH is refused: the tool can read neither /proc/self/uid_map nor /proc/sys/kernel/overflowuid, so it cannot tell whether a directory that reads as owned by 0 is root's; mount procfs at /proc, or push from a sandbox that lets the tool read one of the two files`.
On a system that is not Linux, owners are compared by their reported ids,
0 included. Where a range of the map covers the overflow
id there is no exception either: a directory that reads as that id is
refused. The tool takes its three files from procfs alone. It opens `/proc`
itself without following a link and requires procfs's root directory there,
by the filesystem's type and the inode number 1. On Linux, where an entry
stands at `/proc` and is no such directory (a link, a plain directory,
another filesystem, or one whose query fails), the tool refuses the scratch
directory with exit 2 and a sentence that says to mount procfs at `/proc`;
where nothing stands at `/proc`, the three files read as absent, which on
Linux is the refusal above for two files that cannot be read. The tool
pins that directory once and reads the three files through it. It opens each name
below that directory without following a link, and the process's own
directory by the id that the link `self` holds there. It opens a file's
name first with `O_PATH`, requires a regular file of procfs there, and only
then opens the name for reading, beneath the same directory descriptor, and
repeats both tests on the descriptor it reads: a device node that already
stands at the name is refused by the probe, before any open for reading.
The second open resolves the name again, so a device that is mounted over
the name between the two opens has its open called before the tests of the
kept descriptor refuse it. A file on a
filesystem that does not report itself as procfs is not read, and another
entry of procfs bound over a file's name is read as that file. A mount over
a directory below the pinned one (`/proc/<pid>`, `sys`, `sys/kernel`) is
not tested either. Both take the right to mount in the pusher's mount
namespace. Where the map
cannot be read, is no regular file, is longer than the tool's bound for it
(340 lines of 33 bytes, which the kernel's own text stays within), or has a
text of another form (a missing final line feed, a line
that is not three decimal numbers, a number written with a leading zero, a
range of length 0, ranges that overlap
or pass the largest id 4294967294), there is no exception, and the tool
compares each owner with root's id and the pushing user's alone, taking a
reported 0 for root's as the rule for a map that cannot be read states, once the
overflow id has passed the test above. A map that covers every id reads the
same way where the owner of the overflow file reads as 0, as in the initial
namespace; where that owner reads otherwise, an owner that reads as 0 or as
the overflow id is refused. Where the overflow file
cannot be read (its bound is 16 bytes) or has another form while the map can
be read and is not the initial namespace's one line, the tool refuses the scratch directory
before it reads any owner, also where the map covers the pushing user or
every id: it
cannot tell which owner root or an unmapped account reads as. The sentence names
`/proc/sys/kernel/overflowuid` and no value, and the remedy is a view of
`/proc` that shows the file, or a push outside the sandbox. With no overflow
file, the tool compares owners by number only where the map is the one line
`0 0 4294967295`: the kernel accepts a line of a map only where its whole
range lies in one line of the parent's map, so that line cannot stand over a
parent namespace that moves id 0. Every other map that covers every id is
refused with the same sentence.
A build the launcher starts, and the programs that build starts, make their
own entries under `TMPDIR` ahead of the tool's check, each created by the
process that uses it: on the pinned toolchain the linker driver creates three
files for each link, exclusively and with mode 0600, and unlinks them, and
rustc's own link directory stands beside the output under `target/tools`.
A tip gets its worktree under `target/pre-push.d` on Linux when its checks include the chaos
libraries', game-day judge, host stop controller, suite tool, links, TLC runner and judge, or cell
start scan cases. Every check of that tip runs there. On a host without `/proc`, macOS among them, the
hook refuses the push.
A tip without a remaining Cargo row keeps its worktree under the scratch directory. CI
runs the selection and reconciliation checks on every PR; the model links check
runs in the hook. The chaos contract check, the receipt
replay and the judges' test run in the hook and by hand; no CI job runs
them. The hook also runs the host stop controller's Rust cases, which the
`workspace` job runs with every case of the crate, and the Rust cases of the
game-day judge, the links check, the suite tool, the TLC runner's and
the TLC judge's library modules and the cell start scan; the `workspace` job runs
them with every case of the crate once its workflow is enabled, and no CI job
runs them until then.

Git gives one line per ref, `<local ref> <local sha> <remote ref> <remote sha>`,
each sha a full object id of 40 or 64 hexadecimal digits, which the tool reads
in lowercase, as Git writes it. The tool checks every line's form before its
first Git read and refuses the push as malformed where a line holds another
field there.
For each pushed tip the tool lists the files the push changes against the
remote commit, or against the tip's merge base with `origin/main` for a new
branch or a remote commit this clone lacks, and runs the checks those files
require:

- `bash scripts/tool.sh select-tests check` and
  `bash scripts/tool.sh verify-receipts admit` for a change to the test inventory
  or registry, the test selector (`crates/kestrike-tools/src/selector/`), the judge scripts
  (`scripts/judge-*.py`), the receipt verifier's sources (under
  `crates/kestrike-tools/src/verify_receipts/` and
  `crates/kestrike-tools/src/control_text/`, and its two tool roots,
  `crates/kestrike-tools/src/tools/verify_receipts.rs` and
  `crates/kestrike-tools/src/tools/verify_receipts_child.rs`), the three libraries the
  admission takes rules from in its own image (at or under
  `crates/kestrike-tools/src/kani/`, `crates/kestrike-tools/src/tla_check/` and
  `crates/kestrike-tools/src/judge_quint/`), the obligation catalog and
  `verification/control-less.json`, a checker's `expected.json`, a file under
  `verification/intake/`, the atomic census, the census tool's sources (at or
  under `crates/kestrike-tools/src/classify_atomics/` and
  `crates/kestrike-tools/src/control_text/`, and the files
  `crates/kestrike-tools/src/tools/classify_atomics.rs`,
  `crates/kestrike-tools/src/production_text.rs`,
  `crates/kestrike-tools/src/rust_text.rs`,
  `crates/kestrike-tools/src/bounded_start.rs` and
  `crates/kestrike-tools/src/tools/bounded_start.rs`), a path under `tla/`, a `.qnt`
  file directly under `quint/`, a path at or under `crates/kestrike-tools/src/quint_check/`,
  the Verus inventory, `.github/workflows/agent-checks.yml`, or
  a Rust change to an `#[ignore]` or `cfg_attr(.., ignore)` attribute or to the
  name of the fn it marks. The selection check runs at a tip that holds
  `scripts/test-inventory.json`. It is the pushing checkout's image on the tip's
  worktree: it reads the tip's inventory, registry, catalog and sources, and judges
  the qualified rows against the sample lines that the image built in from its own
  `crates/kestrike-tools/src/selector/samples.json`; the workflow's step builds the
  tool from the tip and runs the same check. On a host without `/proc`, macOS among them, the hook
  refuses the push, so a writer there runs
  `bash scripts/tool.sh select-tests check`, and pushes, on a Linux host. `check` runs the
  selector's rules and its sample runs and none of its library's cases: after a
  change under `crates/kestrike-tools/src/selector/` or to the inventory, also run
  `cargo test -p kestrike-tools --lib -- selector::`. The admission's row is
  the hook's already built image, with the tip's worktree as the checkout.
  Admission and its census run from that image; the build stays in the pushing checkout. On a host
  without `/proc`, macOS among them, the hook refuses the push, so the admission runs, and the push
  is made, on Linux at the same tip.
  Admission compares invariant text and the schemas of the two operator contracts only when the command names a base;
- the Verus reconciliation, `bash scripts/tool.sh judge-verus reconcile`, for a
  change under `verification/verus/` or to a source its inventory names. The
  row is the pushing checkout's tool on the tip's tree: it starts the image the
  hook runs with the tip's worktree as the checkout, so a tip cut before the
  tool is judged by the pushing checkout's tool as well. On a host without
  `/proc`, macOS among them, the hook refuses the push;
- the links check, `bash scripts/tool.sh model-links check`, for a change to
  `verification/models/links.json`, a model it enrolls, a file one of its rows
  cites, or a file at or under `crates/kestrike-tools/src/`. The hook parses registry dependencies with the
  checker's parser. Exact path selection applies when the pushed Git tree
  holds each dependency as a regular blob at its written path. Tracked
  `.gitattributes` on those paths also select the check because checkout can
  change the bytes it materializes. A refused registry or a dependency without
  a regular Git entry selects the check for every nonempty diff. A linked
  registry parent also selects the check at a tip with no comparison base.
  The row is the pushing
  checkout's tool on the tip's tree: it starts the image the hook runs with the
  tip's worktree as the checkout. The registry, the models and the cited code
  come from the tip; the TLC case catalog and parser, the Quint families with the
  reader of a model's `step`, and the readers of a cited Rust file, `code_text` and `masked_literals` of
  `crates/kestrike-tools/src/rust_text.rs`, come from the pushing
  checkout's binary, which starts no other program for the check. At a tip cut
  before the tool, the row's command names a tool that tree lacks, and a person
  runs it again as that checkout's
  `scripts/tool.sh model-links check --root <the tip's tree>`. A push that
  removes the registry or a parent link that supplies it runs the check,
  which refuses an unreadable registry. A failed start of the image fails the push, and a recorded signal
  ends it with 128 plus the signal's number. On a host without `/proc`, macOS among them, the hook
  refuses the push, and no CI job runs the check, so a writer
  there runs `bash scripts/tool.sh model-links check`, and pushes, on a Linux
  host;
- the links check's Rust cases,
  `cargo test --locked --package kestrike-tools --lib --test tools -- links:: model_links::`,
  built into `target/tools` as the host stop controller's row below is, at any
  tip, for a change at or under `crates/kestrike-tools/src/links/`,
  `crates/kestrike-tools/src/tools/model_links/`,
  `crates/kestrike-tools/tests/links/`,
  `crates/kestrike-tools/tests/model_links/` or
  `crates/kestrike-tools/tests/process_support/`, the support the tool's signal
  cases read, at or under `crates/kestrike-tools/src/restart/`,
  `crates/kestrike-tools/tests/restart/`, `crates/kestrike/src/restart/` or
  `crates/kestrike-tools/tests/stand_in/`, the restart helper, its shared token
  code and the stand-in writer it imports from, to
  `crates/kestrike-tools/src/links_tests.rs`, or to one of the three files of
  other case modules that the cases take helpers from,
  `crates/kestrike-tools/tests/chaos_receipt_replay/streams.rs`,
  `crates/kestrike-tools/tests/pre_push_checks/file_size.rs` and
  `crates/kestrike-tools/tests/pre_push_checks/push.rs`. The `workspace` job runs them
  with every case of the crate once its workflow is enabled, and no CI job
  runs them until then;
- for `chaos` itself, a path under `chaos/`, a path at or under
  `crates/kestrike-tools/src/chaos_contract/`,
  `crates/kestrike-tools/src/chaos_harness/` or
  `crates/kestrike-tools/src/chaos_judges/`, or a file that the digest of
  `chaos_harness` or `chaos_judges` hashes (`judges::files` of each, as a path
  below the repository's top: the files of `src/chaos_replay/`, the build
  script's `CHAOS_FILES` and `CHAOS_INPUTS`, among them `Cargo.lock`, the
  workspace's `Cargo.toml` and `.github/workflows/agent-checks.yml`), the
  contract check
  `bash scripts/tool.sh chaos-validate-contract chaos/ledger.json --root . --project chaos/project.yaml --receipts chaos/receipts --check-claim chaos/READINESS.md`,
  which builds the validator at the tip. Shared inputs are the tools crate's sources and
  build inputs from the build inventory and the harness and judges’ digest lists, including the launcher, manifests, lockfile,
  Cargo configuration, toolchain file and workflow pin, the ledger and project, the checked claim `chaos/READINESS.md`, and
  data under `chaos/runs/`, `chaos/receipts/`, `chaos/tests/`, `crates/kestrike-tools/tests/chaos_recorded/`
  and `crates/kestrike-tools/tests/chaos_contract_streams/`, the four supervisor tables listed below, and every path covered by `frozen_paths` in the pushed tip's `chaos/project.yaml`. A change
  to any shared input selects the contract check where the tip holds the ledger and the
  judges' cases where it holds their library. A tip with neither ledger nor project
  uses the pre-contract triggers. An unreadable project or malformed frozen list,
  or a ledger with no project, stops the plan with a nonzero exit.
  For a chaos tree change at a tip that holds `chaos/ledger.json`, the separate receipt replay
  `bash scripts/tool.sh chaos-receipt-replay`,
  which runs each run receipt's judge again on its evidence and fails a receipt
  that differs from the one the judge writes, in the verdict or in any other
  field but the time and the interpreter of the judging. It also fails a
  receipt whose judge's exit is not the one of the outcome it writes, a broken
  receipt whose detail lacks the rule text its row expects of a control, a
  receipt or a `chaos/runs/*/run.json` whose `system_build` is not 64
  lowercase hexadecimal digits, and a `chaos/project.yaml` with no
  `out_of_scope` item, one line on standard output for each refusal. The judges
  run in a scratch copy of `chaos/` without its receipts under `TMPDIR`, or
  `/tmp` where it is unset or empty. The tool trusts the working directory
  its starter names: it reads under the root as given, with the starter's
  authority, and as the root it checks that directory's owner nowhere. Of the
  scratch parent it checks the owner and the mode, as the refusals below
  state: once, before it makes the scratch tree, on the directory that the
  parent's name resolves to, which is the working directory where `TMPDIR`
  resolves to it. It makes the tree by the parent's name as given, so it
  trusts the directories and the links on that name's path, and the
  directories above the resolved one, to stay as they are through the run.
  It refuses a scratch parent that does not resolve
  or that resolves
  to the tree's `chaos/` or below it, with one line on standard error and exit
  1, and makes a scratch tree a judge removed again only by an exclusive
  `mkdir` of mode 0700, stopping where the name holds another entry. It
  refuses a scratch parent that belongs to another account than the effective
  user and root, and one that group or others can write without the sticky
  bit, since such a user can rename the parent's entries. It checks the
  scratch parent itself and no directory above it. Another user can replace
  the parent where that user owns a directory above it, where a directory
  above it gives that user write access without the sticky bit, or where a
  link on the parent's path stands in a directory that user can write and,
  if that directory is sticky, that user owns the link or the directory. A
  link is replaced through the directory that holds it, so name a scratch
  parent whose path only the starter and root can replace. It holds the scratch
  tree it made open and requires a directory of the effective user with no
  group or other bit there. It asks for mode 0700, and that check passes a
  mode the starter's umask narrows. The copy into the tree then needs the
  owner's write and search bits, which 0300 keeps and 0500 lacks; a starter
  that may override file permissions, as root may, copies into either. The scratch
  parent must therefore create directories that report the effective user as
  their owner and no group or other bit. A mount is refused by what it
  reports, whatever its type: one that reports another owner, as an NFS
  export that squashes root can, or a mode with a group or other bit. Where
  the fresh tree cannot be opened, the replay
  tries to remove it by its name with `rmdir`, which takes an empty directory
  alone, and only where the name holds a directory of the effective user with
  group and other bits clear; it has no open directory to compare that name
  with. Before the first judge starts it copies `chaos/` into the tree by the
  tree's name. From then on it makes a receipt's directories and starts the
  judge in the open directory, and it opens the judge's receipt by a lookup
  that starts at the open directory and follows a link the judge left in the
  tree. Two later steps act by the scratch tree's name after a comparison of
  that name with the open directory: making a removed scratch tree again,
  and removing the scratch tree when the replay ends. The comparison and the
  step are two calls: between them a process that a judge left running can
  remove the tree, and in a sticky shared parent another user can then take
  its name. The replay holds a tree made again only when the effective user
  owns it with group and other bits clear, and the removal then acts on the
  other user's entry as far as the starter's permissions reach. The hook starts the image
  it runs itself, through `/proc/self/exe`, with the worktree as the binary's
  top, so the judges compiled into the pushing checkout's build judge the tip's
  receipts, runs and ledger. A judge compares the copied sources with its build
  digest before judging. A mismatch refuses the start, so the replay fails. The row passes `TMPDIR` as the
  push gives it, so a relative `TMPDIR` names a directory under the tip's
  worktree; give an absolute path to have the hook and the replay name one
  scratch parent. A person runs it again from the tip's root with the pushing
  checkout's launcher, `bash <checkout>/scripts/tool.sh chaos-receipt-replay`,
  which builds that checkout's current sources; the tip's own
  `scripts/tool.sh` builds the tip's tool, which a tip cut before the tool
  lacks. On a host without `/proc`, macOS among them, the hook refuses the
  push and the tool run by hand ends with the launcher's status 126; neither
  is a replay that passed, so the replay of a tree written on such a host
  runs on a Linux host. A change at or under `chaos/receipts/`,
  `crates/kestrike-tools/src/chaos_contract/`,
  `crates/kestrike-tools/src/chaos_harness/` or
  `crates/kestrike-tools/src/chaos_judges/`, or to `chaos/ledger.json`,
  `chaos/project.yaml`, `chaos/approval-policy.md`, `chaos/READINESS.md`, or the
  validator, scenario or probe tool root, also runs the chaos libraries' cases,
  `cargo test --locked --package kestrike-tools --lib -- chaos_`, built into
  `target/tools`, with the tip placed under `target/pre-push.d` on Linux; on
  another host the row prints that the chaos judges' cases run on Linux alone
  and runs none of them;
- the judges' cases, at a tip that holds
  `crates/kestrike-tools/src/chaos_judges/mod.rs`, for a change to
  `crates/campaign-supervisor/src/campaign/calibration/controls.rs`,
  `crates/campaign-supervisor/src/campaign/seeds/required.rs`,
  `crates/campaign-supervisor/src/campaign/seeds.rs` or
  `crates/campaign-supervisor/src/protocol/summary.rs`, whose tables the
  cases hold the judges' copies to;
- the game-day judge's Rust cases,
  `cargo test --locked --package kestrike-tools --lib --test tools -- gameday:: gameday_judge::`,
  built into `target/tools` as the host stop controller's row below is, at a
  tip that holds `crates/kestrike-tools/tests/gameday_judge.rs`, for a change
  at or under `crates/kestrike-tools/src/gameday/`, to
  `crates/kestrike-tools/src/tools/gameday_judge.rs`,
  `crates/kestrike-tools/src/host_stop/files.rs`, that file of cases, a
  path under `scripts/gameday-fixtures/`, `scripts/fis-profiles.json`,
  `verification/readiness/gamedays.json` or a file that declares one of the
  tool's `FLEET_BOUNDS` (`crates/kestrike/src/failover/zone_loop/directory.rs`,
  `crates/kestrike/src/failover/standbys.rs`), or at or under
  `crates/kestrike-tools/src/restart/`, `crates/kestrike-tools/tests/restart/`,
  `crates/kestrike/src/restart/` or `crates/kestrike-tools/tests/stand_in/`,
  the restart helper, its shared token code and the stand-in writer it imports
  from. A push that removes the cases
  runs no row for them, and the weakened-test scan blocks the removal. On a
  host other than Linux the row prints that the cases run on Linux alone and
  runs nothing;
- the host stop controller's Rust cases,
  `cargo test --locked --package kestrike-tools --test tools -- host_stop:: host_stop_checks:: host_stop_controller:: host_stop_support::`,
  built with `CARGO_TARGET_DIR` and `CARGO_BUILD_BUILD_DIR` set to
  `target/tools` under the checkout's top level, the directory
  `scripts/tool.sh` builds into, so the dependencies' build outlasts the tip's
  worktree, with `CARGO_CACHE_RUSTC_INFO=0`, and with the checkout's
  `Cargo.lock` copied into a worktree that holds none. Under `--locked` a
  tip that tracks no lock builds in one of two states: the checkout's copy
  stands in the worktree and Cargo refuses where it does not satisfy the
  tip's manifests, or the checkout holds no regular lock file, the worktree
  holds none and Cargo refuses for the missing lock. Its `cargo` is the
  push's first `cargo` on `PATH`: the row builds with the pusher's toolchain,
  where the launcher and the `workspace` job build with the workflow's pinned
  one. It
  builds without `--target`, so its outputs stand in `target/tools/debug`
  beside the launcher's `target/tools/<host>/debug`. The package and its
  `tools` test executable compile again at each tip, whose worktree has a new
  path and new file times. While the row's `cargo` builds it holds the
  directory's build lock, so a `scripts/tool.sh` call in the same checkout
  waits for it, with no bound of the row's. Where the push's configuration
  names the host as the build target (`build.target` or `CARGO_BUILD_TARGET`),
  the row's outputs stand at the launcher's path `target/tools/<host>/debug`,
  and a launcher build of another call can replace the binary the row's cases
  start. Every push of one checkout builds this row into the same
  `target/tools`, and the row's cases start what the build left there, so a
  tip with this row holds a lock of the build directory, the file
  `target/tools/pre-push.lock`, from before its worktree's directory is made
  until `git worktree remove` and the directory's removal have returned: one
  tip's checkout, its build and its cases run as one unit, and a waiting
  push adds its worktree only after the holder's is gone. The lock orders
  the pushes, not their files' times: where the clock does not step back
  between two pushes, every file of the later worktree is newer than what
  the earlier tip's build left, which is what Cargo compares, and the
  package's build script, which names files of its worktree by their path,
  runs again at each tip. The lock is keyed by the build directory: two checkouts
  whose `target/tools` are links to one directory take one lock. In that
  directory Cargo and the launcher make `CACHEDIR.TAG`, `.rustc_info.json`,
  `tmp`, `doc`, `package`, a profile's directory, whose name holds letters,
  digits, `-` and `_` alone, and a target's directory, which carries the target's triple or the file
  stem of a custom specification: a custom target named `pre-push.lock.json`
  takes the lock's name, and the row then fails with
  `the lock PATH is no regular file`. A tool built before this lock took the
  file `target/pre-push.d/lock` and does not take this one, so a push that
  such a tool started and one this tool starts do not exclude each other;
  let the first end before the second starts. The tool takes the lock with a nonblocking `flock` on a
  descriptor that closes on exec. Each selected Cargo row inherits the lock:
  its child clears close-on-exec for that descriptor before exec. Other
  children of the tool close the descriptor on exec. The lock belongs to the
  open file description. A holder that unlocks through any copy releases it for
  all holders; otherwise it lasts until the last copy closes. The cleanup below determines which
  release applies.
  Before `main`, each process of the package's library test executable asks
  the kernel to close on `exec` the descriptors above 2 it was started with
  (`CLOSE_RANGE_CLOEXEC`, Linux 5.11). Once that call has succeeded, the
  process holds the lock's descriptor itself and a program its cases start
  holds no copy of it. When the kernel or a policy refuses the call, such a
  program inherits a copy of the descriptor, and the lock stays held until
  that copy closes too or a holder unlocks. After
  the abrupt end of a test process, a watcher ends the stand-ins that the
  process forked and, with `PIDFD_SIGNAL_PROCESS_GROUP` (Linux 6.9), the
  process groups they lead; on an older kernel it ends each stand-in alone.
  The row's filter `chaos_` selects the case
  `restart::watcher::tests::the_process_that_runs_the_chaos_cases_is_arranged_before_main`,
  which fails the row when the marking, the fork handlers or the watcher's
  start failed in the process that runs the row's cases; it does not read
  the group signal (`crates/kestrike-tools/src/restart/watcher.rs`). In a
  run that includes the case, such as the workspace suite, the case also
  fails when no filter of the row's command selects it; the row itself
  runs without the case once its filter stops selecting it.
  Before `cargo` starts the row requires that the file it holds is the
  entry `pre-push.lock` of the resolved build directory, by device and
  inode, and fails with
  `the lock this push holds is no longer the file PATH of the build directory, which changed while the push waited or ran; push again`
  where a link on the way was changed meanwhile; it then gives `cargo` the
  resolved directory as `CARGO_TARGET_DIR` and `CARGO_BUILD_BUILD_DIR`.
  That is a snapshot: a link changed while `cargo` runs is not seen. Cargo
  reads a brace in a build directory as a template, so the row fails with
  `PATH holds a brace, which Cargo reads in a build directory as a template`
  where the resolved directory's path holds `{` or `}`, a `target/tools`
  linked to a directory of such a name included; link it to a directory
  whose path holds neither. Cargo also requires a build directory whose
  path is UTF-8: with another path it fails, or, where a configuration above
  the worktree sets `build.build-dir`, writes its intermediate output
  outside the directory the lock covers. So the row fails with
  `the path of the build directory PATH is no UTF-8 text, which Cargo requires of a build directory; link TOP/target/tools to a directory whose path is UTF-8`
  where the resolved directory's path is no UTF-8.
  When the worktree is removed the tool unlocks, which frees the lock for
  every such descriptor, where the row started no `cargo` or the process
  group of each `cargo` it started is gone: the tool asks `killpg` with
  signal 0 for at most one second and takes the group as gone where the
  answer is `ESRCH`. It reads no listing of `/proc` for this. The tool ends
  its hold of the lock once both removals have returned, or at once for a
  worktree it keeps: it probes the groups and then unlocks or closes the
  lock's descriptor. Every line it writes at the end of a tip's checks
  follows that: the end line of the tip's last row where that row compares
  nothing, the line of a removal that Git refuses or cannot start for,
  the `pre-push-checks: ` line of a
  failed step of the tip's checks, as a check or an add that could not start
  or be waited on, the line of an add that Git refused and of a
  directory that could not be removed, the two lines of a kept worktree, the
  lines below on a reap and on a group, and the line of an unlocking that
  failed, `pre-push-checks: PATH: ERROR` with the lock file's path. So the
  writes of those lines do not hold the lock: a push that waits
  for it can take it while they are still unwritten,
  where the tool unlocked or no other process holds the lock's descriptor,
  also while the first
  push's standard error takes no write. The tool reads the signal record
  once both removals have returned, ahead of the probe: a record made by
  then leaves out the lines the tool writes only with no record, and one
  made during the probe leaves them in and still decides the exit. One line is written with the lock
  held: the line for a worktree directory that cannot be made. The tool keeps
  each `cargo` it started unreaped until this probe, also where a recorded
  signal ended it: on a record the tool sends SIGKILL and polls for that
  `cargo`'s end for at most ten seconds without reaping it, so the worktree
  is removed behind its end, though not behind the end of every member of
  its group. A `cargo` that has not ended at those ten seconds, as one held
  in an uninterruptible kernel wait, leaves the row unstopped: the tool
  prints
  `pre-push-checks: cargo: the process PID has not ended 10 seconds after its SIGKILL`
  and
  `pre-push: TIP: the worktree PATH stays, since a process of the check may still run in it; once no process of a check runs in it, nothing is mounted in it or in the directory that Git keeps for it, both are the directories that were made, and the worktree's .git and that directory's gitdir lead to each other, remove it with git worktree remove --force --force -- PATH`,
  with the command's PATH written as one word of a POSIX shell, or, for a
  path that is no UTF-8, the command and the words
  `and the worktree's path as one argument` in its place. The tool
  leaves the worktree registered and its directory in place and exits
  `128 + n`. The probe still runs behind those ten seconds. It polls that
  `cargo`'s group, for one second at most, only where every earlier group of
  the row was found gone; behind an earlier group that still answers, or an
  earlier `cargo` whose reap failed, it makes one attempt to reap that
  `cargo`, which does not wait and reaps nothing while the `cargo` runs, and asks
  nothing of its group. Where
  that `cargo` ends inside the probe, its group is gone and no other group of
  the row still answers, the tool unlocks
  as for a row that ended; otherwise it closes the
  lock's descriptor without an unlocking, so the lock stays held while that
  `cargo` or a process it started holds the descriptor. The tool ends the same way, with the error's text in the first
  line, where the SIGKILL or a poll behind it fails. It keeps the
  worktree where the stop of `git worktree add` fails too: the first line
  then holds `git` in the place of `cargo`, and the second is
  `pre-push: TIP: the worktree PATH stays, since the git worktree add that could not be stopped may still write it; once that add has ended, clear the worktree as docs/agents/ci.md says under Pre-push checks for a git worktree add that could not be stopped`,
  which names the sentences of this section that begin with those words; a row's lock is then
  unlocked, since the row started no `cargo` and Git holds no copy of the
  lock's descriptor. Where one of the two lines
  cannot be written, the tool still writes the other and exits 120 where no
  signal is recorded, and `128 + n` on a record. Where the reap of a
  `cargo` fails at the probe, that `cargo` may no longer be the tool's
  child: the tool sends its group no probe, closes the lock's descriptor
  without an unlocking, then prints
  `pre-push-checks: the reap of the row's process PID failed: ERROR`,
  one such line for each `cargo` whose reap failed, and, unless a signal is
  recorded, the line below of a group that may still run. That line names
  the first group of the row that the tool did not find gone: the group of
  the `cargo` whose reap failed, which got no probe, unless an earlier group
  of the row still answers. The row's closing result is then 1, and 120
  where a reap's line cannot be written, with the lines behind it still
  attempted; where each reap's line was written and the group's line cannot
  be, it stays 1. The tool exits with that result where the checks and the
  removal ended with no error of their own: a recorded signal's `128 + n`
  stands ahead of it, and so does an exit 1 or 2 with which the checks or
  the removal ended, as the paragraph on the exits says. The group's
  number names no other group before the
  probe: the probe reaps that `cargo` and asks at once. Once one group still
  answers, the tool makes one such attempt to reap each later `cargo` and does not probe its group. From the reap on,
  the number stays taken while another member of the group stands; where the
  last one goes within the probe's second and another group takes the
  number, the probe reads that group as the row's and the tool closes
  without an unlocking. Where a group
  still answers then, the tool closes its own descriptor without an unlocking
  and then prints, unless a signal is recorded,
  `pre-push: TIP: a process of the row's process group PGID may still run, and the lock PATH stays held while it or a process it started holds the lock's descriptor; a later push that builds into that directory waits for it`
  and exits as the checks' results ask. A member that has ended and waits
  for its reap still answers for its group, so the line can name a group
  whose last member has ended; an ended process holds no descriptor, so the
  lock is then free for the next push once the tool has exited, if no other
  copy of the descriptor remains open. Where the tool closed without an
  unlocking, the lock is free once the last process that holds the descriptor
  has ended, a process outside the group included, and a later push waits
  for such a process up to the lock's 600 seconds and then fails the row
  with the line below. Where the tool unlocked, a process that left the
  group and kept the descriptor holds no lock, and a later push builds
  beside it. A tool that SIGKILL ends closes its descriptor without
  unlocking, by its
  death: the lock stays held while its `cargo` or what that started runs, a
  test executable that outlives a killed `cargo` included, and a process
  that left the group and kept the descriptor, such as a compiler cache's
  server, holds it until it ends. `fuser target/tools/pre-push.lock` names
  the holders. A second push prints
  `pre-push: TIP: waiting for the lock PATH, which another push that builds into its directory, or a process such a push started, holds`,
  tries again at most 50 ms apart, reads the signal record after each attempt,
  and fails the row with `another push held the lock PATH for 600 seconds`
  once an attempt that starts 600 seconds or more after its first, on the
  monotonic clock, has found the lock held, and it makes one such attempt; the tip's other
  checks then still run. The waiting line is written as every line is, so a
  standard error that cannot take a write holds the wait until it can or a
  signal is recorded, and the attempt after the limit takes a lock that came
  free meanwhile. A lock file that stands from an earlier push
  is used as it is, and the tool reads and writes none of its bytes. A link or
  an entry that is no regular file at the lock's name fails the row with
  `the lock PATH is a link` or `the lock PATH is no regular file`, and a file
  that another user owns, or that its group or other users can open, fails it
  with `the lock PATH is owned by another user` and the advice to remove it
  with no push of this checkout running, nor of another checkout that builds
  into its directory, and with no process of an earlier push holding it, or
  with `the lock PATH is open to its group or to other users` and the advice
  to clear those bits of its mode: a push that waits keeps the first file
  open, so a name removed under it gives the next push a new file and two
  pushes a lock each, while a changed mode keeps the file. A lock file that cannot be opened ends
  the push with exit 1. The row runs the integration cases of
  `--test tools`
  and leaves the modules' unit cases to the `workspace` job. The worktree of a
  tip with this row stands under `target/pre-push.d` of the checkout,
  which Git ignores with `/target`, and every check of that tip runs there:
  under the scratch directory the row would fail with the default `/tmp`,
  since Cargo and rustup search each directory above their working directory
  for configuration. The directory stands beside the row's build directory
  `target/tools` and not inside it: Cargo records a source file that stands
  inside its build directory by its path there, so an earlier tip's worktree
  left inside it could make a later tip's build script count as built. The
  row fails, before `cargo` starts, where the worktree's resolved path lies
  inside the resolved build directory, as it does where `target/tools` is a
  link to `target`. No
  Cargo run with `target` or `target/tools` as its target directory makes an
  entry named `pre-push.d`: its entries there are `CACHEDIR.TAG`, `tmp`, `doc`,
  `package`, a profile's directory, whose name holds letters, digits, `-` and
  `_` alone, a target's directory, and names that start with a dot. The tool
  makes `target` and `target/tools` where they are absent, under the umask as
  Cargo does, and `pre-push.d` with mode 0700, and uses a `pre-push.d` that
  the pushing user owns and
  that its group and other users cannot write. Any other entry there ends the
  push with exit 2 and
  `pre-push: the worktree directory PATH STATE; remove it with no push of this checkout running, and the next push makes it`,
  where STATE is `is a link`, `is no directory`, `is owned by another user`
  or `is writable by its group or by other users`. Before `cargo`
  starts, and with the lock held, the row judges the directories it trusts
  by owner, group and mode. On macOS it also reads the access control list
  of each directory and each Cargo or rustup entry that passes that
  judgment, and of each directory on the way to a linked entry's target,
  by the path's own name and by the file that name resolves to. A list
  whose entries are all deny entries passes, as does the list
  `group:everyone deny delete` that a stock home directory carries, since
  a deny entry only takes access away. An allow entry or an entry of any
  other tag fails the row with
  `an access control list on PATHS, or on a directory on the way to the target of a link among them, holds an entry that is no deny entry, and such an entry can give another user access beyond the owner, group and mode; remove each such entry with chmod -a, or the whole list with chmod -N, or push from a checkout below directories that carry no such entry`;
  an allow entry that names the pushing user fails it too. A list that
  cannot be read fails the row with
  `the access control list of PATHS, or of a directory on the way to the target of a link among them, cannot be read, so the row cannot tell whether an entry of it gives another user access beyond the owner, group and mode; push from a checkout whose directories and whose Cargo and rustup entries let you read their lists`.
  The read's
  answer for a file without a list is also its answer for a name that
  resolves to no file, and both read as no entry; the read follows the
  status of its path, as a second snapshot. The macOS read ran on no
  host: it is built for `aarch64-apple-darwin`, and cases hold the
  decision over scripted entry tags on Linux. On every other system the
  row reads no access list of a directory, so a
  directory that an ACL opens to another user passes. The row reads each
  status once, as a snapshot: it protects against no later change and no
  descriptor that is already open. The directories are the worktree's
  parent and the build directory with each directory above them, by their
  physical paths, since Cargo and rustup walk the physical working
  directory, and each directory in which a name is looked up on the way to
  them as the tool names them, so a link is judged by the directory that
  holds it and by the directories of its target. Each is judged by where it
  stands. The checkout's top is the pushing user's own and has no write bit
  for other users; its group's write bit passes, as the launcher that builds
  and starts the tool trusts the checkout, where the top also gives that
  group search access and is not sticky, and a setgid top passes as a plain
  one does. A directory below the top,
  `target` and `target/tools` among them, is the pushing user's own, has no
  group or other write bit that the top lacks and has the top's group id;
  the tool changes no mode. `pre-push.d` is the pushing user's own with no
  group or other write bit. Every other directory, those above the top and
  those a link leads to outside the checkout, is the pushing user's or
  root's with no group or other write bit, a sticky one included; the row
  reads the owner of such a directory as the scratch check does, through
  one reading of `/proc/self/uid_map` and the overflow id for each row: an
  owner of 0 that is not the pushing user is root's only where the initial
  root is verified as 0, so under a map that gives id 0 to another account
  of the host a directory that reads as owned by 0 fails the row. The
  scratch check's exception for an owner that reads as the overflow id is
  not the row's: in a namespace that leaves the initial root unmapped,
  root's directories, `/` among them, read as the overflow id and fail the
  row, and the remedy is to push from a host or a namespace in which the
  directories above the checkout read as the pushing user's or as the
  initial root's. A reading that cannot tell which owner root or an
  unmapped account reads as fails the row with a sentence of its own. Where
  `/proc/self/uid_map` cannot be read or parsed, on Linux, an owner of 0
  that is not the pushing user is root's only where the owner of
  `/proc/sys/kernel/overflowuid`, read through the procfs the tool opened at
  `/proc`, reads as 0; where that file cannot be read either, as under a
  sandbox whose access policy hides both files of a mounted procfs, or
  where nothing stands at `/proc`, the row fails with
  `the row can read neither /proc/self/uid_map nor /proc/sys/kernel/overflowuid, so it cannot tell whether a directory above the tip's worktree that reads as owned by 0 is root's; push from a sandbox that lets the tool read one of the two files`.
  The scratch check refuses both of those states first, before the tool
  reads its standard input, so the row's own sentence is reached only where
  the view of `/proc` changes during the push.
  An entry at `/proc` that is no procfs does not reach this test: the
  scratch check refuses it first. A file of procfs that is bound over the
  name `sys/kernel/overflowuid` is read as that file, since the reader tests
  the file system's type and the entry's kind and not which file of procfs
  it opened; that takes the right to mount in the pusher's mount namespace.
  On a system that is not Linux the row compares the reported ids. The
  row reads no mount's options, so an ID-mapped mount is the scratch
  check's test alone. A Cargo or rustup entry (`.cargo`, `.cargo/config.toml`,
  `.cargo/config`, `rust-toolchain`, `rust-toolchain.toml`) in a directory
  above the worktree is judged too, by the full test: the pushing user owns
  it, and it has no group or other write bit. An entry that is a link, its
  target and each directory of its route take that test, inside the checkout
  as outside it, and a dangling link is refused. One allowance holds for
  this row alone: an entry in a directory at or below the top, and each
  directory walked to it from the top (`.cargo`), may carry its group's
  write bit where the pushing user owns it, it has no write bit for other
  users, its group id is the top's, the top passed with its group's write
  bit, it is an ordinary directory or a regular file with one link, reached
  through no link, on the top's device, and neither it nor the top carries
  an extended access list (the attribute `system.posix_acl_access`, whose
  mask shows as the group's mode bits; only the answer that the file has no
  such attribute reads as no list, and every other answer, that of a file
  system that takes no such attribute included, as CIFS gives it,
  leaves the full test). A file system that keeps NFSv4 access lists is
  not allowed: an NFSv4 client can answer that a file has no POSIX list
  while the server keeps a list of its own, so behind that answer the row
  asks for the attribute `system.nfs4_acl` too, and only the answer that
  the file system takes no such attribute, or that the file has none, reads
  as no list. The check shows the absence of those two attributes
  and of no other access model a server may keep. The allowance has two limits: a mount of the
  same device between the top and an entry is not seen, and the snapshot
  limit above holds for it. Group ids are
  compared as the user namespace shows them, where two groups of the host
  that both read as the overflow group id would compare equal. So on Linux
  the row gives no group write bit this allowance, on an entry or on a
  directory below the top, where the top's group id is the id in
  `/proc/sys/kernel/overflowgid`, which it reads through the procfs it
  opened at `/proc`, or where that file cannot be read, and fails with
  `its group can write PATHS, and the group id of the checkout's top TOP is the kernel's overflow group id or that id cannot be read from /proc/sys/kernel/overflowgid, so the id can stand for more than one group of the host; clear the group write bit of each named path. Where that file can be read, a checkout whose group id differs from the id in it passes too`.
  The row reads no map of group ids, so a checkout whose group is the
  host's own group of that id, `nobody` or `nogroup` under the default
  65534, fails so too. So a checkout made under a umask of 002, whose
  top, `target`, `.cargo` and tracked configuration files carry the group's
  write bit and one group, passes this judgment, where the directories above
  its top pass too: a `.cargo` or a configuration file above the top that its
  group can write, in the pushing user's home directory for one, still fails
  it. The row then starts `cargo`, and each of its cases that takes the
  scratch root panics in such a checkout, since `scratch_root` refuses a top
  or a `target` that its group can write.
  The row judges these files by owner, group and mode and does not follow
  what their content names: a file that a configuration includes, a
  `rustc-wrapper`, a linker or a runner. A route through a link of procfs,
  such as `/proc/self/cwd`, is judged in the tool's own view, while `cargo`
  resolves it from the worktree; such a link is the pushing user's to avoid. The row fails, and names each path with what is
  wrong and the remedy, for a top or a directory below it that another user owns, root included,
  as a `target` that a build under `sudo` made (`chown`), for a top that
  other users can write (`chmod o-w`), for a top its group can write that is sticky or gives the
  group no search access, for a group-writable Cargo or rustup entry that
  misses a condition of the allowance (`chmod g-w`), for a `target` or `target/tools` with a write bit the top
  lacks, as Cargo makes under a umask of 002 in a checkout whose top is
  closed to its group (`chmod g-w`, again after each `cargo clean`; giving
  the top the group's write bit passes this judgment too, and the row's
  cases that take the scratch root then panic), for one of another group than the top's
  (`chgrp`), for a `target/tools` of mode 0777, for a directory above the
  top that its group or other users can write, and for a `target` or
  `target/tools` linked below such a directory (push from a checkout, and
  build into a directory, below directories that only the pushing user can
  write). The row reads neither the tip's own Cargo and toolchain files nor
  the directories `CARGO_HOME` and `RUSTUP_HOME` name. Of the tip it checks
  two entries, by `lstat`: the root `Cargo.toml`, which is a regular file,
  and the root `Cargo.lock`, which is no link. The row fails where the tip
  holds no `Cargo.toml` at its top, since Cargo would then build the
  workspace of the checkout above the worktree, where the tip's `Cargo.toml`
  is a link, to a file of the tip included, since from the worktree a link
  can name the working copy's manifest, and where the tip's `Cargo.lock` is
  a link, since Cargo would read the file the link names in place of a
  lockfile the tip holds: from the worktree `../../../Cargo.lock` is the working
  copy's lockfile. The remedy is a tip that tracks a regular file. A regular
  root manifest with no workspace table still lets Cargo search the
  directories above the worktree for a workspace root, and Cargo then fails
  the package. The row trusts the tip's other files, member manifests among
  them. The
  row's build reads the configuration above the worktree's physical path.
  Under the checkout that is what a `cargo test` in the working copy
  reads: the working copy's `.cargo/config.toml` beside the tip's (a key both
  files hold takes the tip's value; a key the tip lacks and every array take
  the working copy's too), a toolchain file of the working copy where the tip
  tracks none, and a rustup directory override of the checkout, as the
  launcher's own build of the tool does. Under a `target` that is a link it
  is the lineage of the link's target, and the checkout's top is not read.
  Before `cargo` starts the row prints one line for each of
  `.cargo/config.toml`, `.cargo/config`, `rust-toolchain` and
  `rust-toolchain.toml` in each directory of that lineage, and then runs as
  it would. For the checkout's top, where it is among them, the line is
  `pre-push: TIP: the working copy's FILE differs from the tip's; the row's build reads the working copy's configuration beside the tip's`
  for a file whose bytes differ between the top and the tip's worktree; a
  file absent on both sides is equal, and a file that cannot be read, is no
  regular file or is longer than 1 MiB counts as differing. For every other
  directory, `target`, `pre-push.d` and those above the top or above a
  link's target, the line is
  `pre-push: TIP: PATH stands above the tip's worktree, where the row's Cargo and rustup look for configuration`
  for each such file that stands there, a file of the pushing user's home
  directory above the checkout included; which of those files `cargo` and
  rustup then select is theirs to decide. Those lines do not show a rustup
  directory override. `git worktree add` and
  `git worktree remove` behave under the checkout as under the scratch
  directory, a recorded signal included. A tool
  that SIGKILL ends leaves its worktree under
  `target/pre-push.d`, registered, and the lock held while its `cargo` or a
  process that `cargo` started runs; a push started behind the kill waits
  for the lock and runs the row once they have ended, or fails the row after
  600 seconds. No system cleaner removes that
  worktree. `git worktree list` shows it, and
  `git worktree remove --force --force PATH` removes it; with no push that
  builds into the same directory running
  and no process of an earlier push's row left that still runs or holds
  the lock, a process outside the row's group included, deleting `target/pre-push.d` or the
  whole `target` and then running `git worktree prune` clears every such
  worktree. `cargo clean`, or removing `target`, while a push runs this row
  deletes that push's worktree, its build and the lock file, so that push
  fails and a later push takes a new lock beside it.
  On a host other than Linux the row prints that the cases run on Linux alone
  and runs nothing. A change at or under
  `crates/kestrike-tools/src/host_stop/`,
  `crates/kestrike-tools/src/host_stop_controller/`,
  `crates/kestrike-tools/src/gameday/`, the tool's root
  `crates/kestrike-tools/src/tools/host_stop_controller/`, one of the case
  directories `crates/kestrike-tools/tests/host_stop/`, `host_stop_checks/`
  and `host_stop_controller/`, or one of their helpers' directories
  `host_stop_support/`, `process_support/`, `fis_support/`, `restart/` and `stand_in/` runs them at any tip (the cases of
  `process_support/`, `fis_support/`, `restart/` and `stand_in/` themselves run in the `workspace` job, outside the row's filter); at a
  tip that lacks the cases the filter matches no case, and the weakened-test
  scan reports the removal. The row's cases stand in the `tools` test
  executable alone, which uses the helper under
  `crates/kestrike-tools/tests/restart/`, the stand-in writer under
  `crates/kestrike-tools/tests/stand_in/` and the shared token code under
  `crates/kestrike/src/restart/`; a change under any of them runs them. A change to a path under
  `scripts/host-stop-fixtures/` or `scripts/gameday-fixtures/`, to
  `verification/readiness/gamedays.json` or to a file that declares one of the
  package's list bounds (`crates/kestrike/src/failover/zone_loop/directory.rs`,
  `crates/kestrike/src/failover/standbys.rs`) runs them at a tip that holds
  `crates/kestrike-tools/tests/host_stop_controller/mod.rs`, so a branch cut
  before the cases runs nothing for this row;
- the suite tool's Rust cases,
  `cargo test --locked --package kestrike-tools --test tools -- suite_with_selection::`,
  built into `target/tools` as the host stop controller's row above is. A
  change at or under the tool's directory
  `crates/kestrike-tools/src/tools/suite_with_selection/`, the cases'
  directory `crates/kestrike-tools/tests/suite_with_selection/`, the selector
  library's directory `crates/kestrike-tools/src/selector/`, whose judge the tool
  runs in its own process, or the stand-in writer's directory
  `crates/kestrike-tools/tests/stand_in/` with the file it includes,
  `crates/kestrike-tools/tests/restart/sigchld.rs`, through which the cases install their
  stand-ins, runs them at any tip; at a tip that lacks the cases the filter matches no case, and the
  weakened-test scan reports the removal. The cases run the tool over the
  selector library's judge, so a change to a
  file that judge loads (`scripts/test-inventory.json`,
  `scripts/test-registry.json`, `verification/obligations.json`) runs them at
  a tip that holds `crates/kestrike-tools/tests/suite_with_selection/mod.rs`.
  On a host other than Linux the row prints that the cases run on Linux alone
  and runs nothing;
- the TLC runner and judge cases, including the `tools` integration cases,
  `cargo test --locked --package kestrike-tools --lib --test tools -- tla_check:: judge_tlc:: verify_tlc::`.
  This row builds into `target/tools` and runs twelfth, directly ahead of the
  cell start scan's row. The recorded documents under
  `crates/kestrike-tools/src/tla_check/` and `crates/kestrike-tools/src/judge_tlc/`
  preserve their source blob identifiers. The cases replay made inputs; the live
  declaration and the lane judge the current models and cases.

  These paths select the row at any tip, each with every path under it:
  `crates/kestrike-tools/src/tla_check/`,
  `crates/kestrike-tools/src/judge_tlc/`,
  `crates/kestrike-tools/src/tools/tla_check.rs`,
  `crates/kestrike-tools/src/tools/judge_tlc.rs`,
  `crates/kestrike-tools/tests/tla_check.rs`,
  `crates/kestrike-tools/tests/judge_tlc/`,
  `crates/kestrike-tools/tests/verify_tlc/`, the restart helper under
  `crates/kestrike-tools/tests/restart/`, its shared token code under
  `crates/kestrike/src/restart/` and the
  stand-in writer under `crates/kestrike-tools/tests/stand_in/`. These files
  select it at a tip that holds
  `crates/kestrike-tools/src/tla_check/mod.rs`: the fifteen files `NAME.cfg`,
  `NAME.tla` and `NAMEMC.tla` under `tla/` for `Device`, `Identity`,
  `Lifecycle`, `LossFence` and `Recovery`, `verification/tlc/expected.json`,
  `verification/obligations.json` and `scripts/tool.sh`. The five base
  configurations select it because the generated-configuration case checks the
  registry from those bases. The ten model files select it because the judge
  reads the committed model set and checks registered safety conjuncts.
  `verification/tlc/expected.json` declares the case catalog and binds the lane,
  and the runner’s recovery test reads `verification/obligations.json`. The
  verifier integration cases start the built receipt verifier. The launcher
  path selects the row as well, a selection the frozen table keeps from the
  judge's launcher replay, which the judge's cases no longer run.
  The verifier's sources stand under `crates/kestrike-tools/src/verify_receipts/` and
  `crates/kestrike-tools/src/control_text/` and in the roots
  `crates/kestrike-tools/src/tools/verify_receipts*`. These
  files select the row at tips that hold the runner module. A failure includes
  the command and which evidence to check. On a host without `/proc`, macOS
  among them, the hook refuses the push;
- the cell start scan's Rust cases,
  `cargo test --locked --package kestrike-tools --test tools -- cell_start_scan::`,
  built into `target/tools` as the host stop controller's row above is. This
  row runs last. The
  cases parse each Rust source under the cache crate's source directory
  `crates/kestrike/src/` and fail on a
  process start there that their read of the source's syntax credits neither
  to a live spawn guard of its function, nor to the guard parameter of a cell
  start function, nor to the cache crate's spawner, nor
  to a one-case child, and that stands in no row of the cases' list of the
  starts they leave, a check the crate's own tests leave to these cases; the
  cell's case also holds the starts it credits to its list `CREDITED`;
  [the cell start scan](#the-cell-start-scan) states the three readings. A
  change at or under the cases'
  directory `crates/kestrike-tools/tests/cell_start_scan/` runs them at any
  tip; at a tip that lacks the cases the filter matches no case, and the
  weakened-test scan blocks the removal. A change at or under the cell's
  directory, or to `crates/kestrike/src/exact_child.rs`, the cache crate's
  guarded spawner, runs them
  at a tip that holds `crates/kestrike-tools/tests/cell_start_scan/mod.rs`.
  On a ref line with a comparison base, a change to another source under
  `crates/kestrike/src/` does not select this row, so its writer runs the
  command by hand before the push.
  The package and its `tools` test executable compile again at each tip, whose
  worktree has a new path and new file times, so the first row of a tip that runs
  that executable builds it into `target/tools` from that worktree, and a later
  row of the same tip with the same settings runs what that build left; the
  entries of 2026-12-15 and 2026-12-24 under "Tooling" of `docs/DECISIONS.md`
  record the time of the row's command, the reason it runs and the reason
  its trigger stays at those paths. On a
  host other than Linux the row
  prints that the hook runs the cases on Linux alone and runs nothing.

The six rows that run Rust cases name their inputs by one rule: the row's
own modules and tool root, the directories its cases are written in and the
support directories those cases take helpers from (`host_stop_support/`,
`process_support/` and `fis_support/` of `crates/kestrike-tools/tests/` for
the host stop row, `process_support/` for the links row, `stand_in/` for the
suite row), the files those cases read from the tree, and the directories of
the helper through which its cases start a test executable again, as the row's
test executables compile them. A helper that a host stop case takes from
another case module selects no row for the host stop cases: they take
helpers from `crates/kestrike-tools/tests/pre_push_checks/push.rs`,
`crates/kestrike-tools/tests/chaos_receipt_replay/` and
`crates/kestrike-tools/tests/measure/`, the refused system call from
`crates/kestrike-tools/tests/bounded_start/support.rs`, the checked scratch
helper from `crates/kestrike-tools/tests/paths/` and their scratch root from
`crates/kestrike-tools/tests/scratch_support.rs`. Run the host stop row's
command by hand for changes to these helpers. The
links row names the three files of other case modules that its bullet
lists, since its signal cases and its run cases are built on the helpers of
those files. The checked scratch helper selects no row for the links cases:
they take it from `crates/kestrike-tools/tests/paths/`. Run the links row's
command by hand for changes to that helper. A case of
`crates/kestrike-tools/tests/pre_push_checks/functions.rs`
scans the case files of both rows for `crate::` paths, the paths of a braced
group included, and takes the file that the first two names of each path
spell under `crates/kestrike-tools/tests/`. For each row it compares the
files of other case modules that select no row, a `mod.rs` as its directory,
with the paths that the row's sentence above names. It fails where the two
differ and where a braced group has no end. It reads text, so a path in a comment or a
string counts, and a helper reached through a `use` of another form than a
`crate::` path does not. A helper that a game-day case takes from another
case module selects no row for the game-day cases: they take their limit
helper from `crates/kestrike-tools/tests/limit_support.rs`, their limited
start from `crates/kestrike-tools/tests/pre_push_checks/file_size.rs`, the
checked scratch helper from `crates/kestrike-tools/tests/paths/` and their
scratch root from `crates/kestrike-tools/tests/scratch_support.rs`. Run the
game-day row's command by hand for changes to these helpers.
The cases of two more rows reach the checked scratch helper in
`crates/kestrike-tools/tests/paths/`: the judges' row and the TLC row. No row's
lists name that directory, and the hook's list of the tools build's inputs holds no path under it,
so on a ref line with a comparison base a change of `tests/paths/scratch.rs` alone selects none of
the five rows (these two, the links row, the host stop row and the game-day row) at a push, nor
the contract check; where this clone lacks the remote's commit, the plan adds the judges' row and
the contract check whatever the paths.
After such a change
run by hand `cargo test -p kestrike-tools --lib -- paths::tests:: chaos_`, the `paths::` cases of
the `tools` executable and those rows' commands. The case above lists the helper's module file,
`tests/paths/mod.rs`, for the links row and the host stop row among the files it finds unselected,
and asserts that the helper's text, `tests/paths/scratch.rs`, selects neither row. The library's
unit cases compile `crates/kestrike-tools/src/restart/`, which imports helpers
from `crates/kestrike-tools/tests/restart/` and
`crates/kestrike-tools/tests/stand_in/` and shared token code from
`crates/kestrike/src/restart/`. The links and game-day rows name all four
directories. The host stop row runs only the `tools` test executable and
names the latter three directories. The suite
row runs the `tools` test executable alone as well. Its lists hold the tool's
root directory `crates/kestrike-tools/src/tools/suite_with_selection/`, its
cases' directory `crates/kestrike-tools/tests/suite_with_selection/`, the
selector library's directory `crates/kestrike-tools/src/selector/`, the
stand-in writer's directory `crates/kestrike-tools/tests/stand_in/`, the file
`crates/kestrike-tools/tests/restart/sigchld.rs` that the writer includes, and the
three files those cases read from the tree: the inventory, the registry and
the catalog that the selector library loads. Its cases start the
tool's binary and the stand-ins they write, and one of them reads the manifest
of each member under `crates/` for its library's `doctest` field. No list of
the row names a member's manifest: on a ref line with a comparison base, a
push that changes such a manifest alone does not start the row, and a change
there that breaks that case first fails in the workspace suite; a ref line
with no comparison base starts the row at a tip that holds the tool's cases,
as this guide says of such a line. The tool's unit cases, in `tests.rs` of its root directory, are cases of
the library's test executable, which the row does not run:
`cargo test -p kestrike-tools --lib -- suite_with_selection::` runs them, as
the workspace suite does. The cases of the row
take their scratch root from `crates/kestrike-tools/tests/scratch_support.rs`,
which no row names. The TLC row runs `--lib --test tools` and names the runner
and judge modules, tools, integration cases and live inputs. The runner command's signal cases start the library test
executable again and use `crates/kestrike-tools/tests/process_support/`.
A change to that helper alone does not select the TLC hook row. The workspace test job
runs those cases when its workflow is enabled.
TLC recordings that remain in the tree
are historical inputs. To regenerate a historical recording, find the runner blob and command in
its `recorded` header and run that command from the revision that holds the named inputs.
`crates/kestrike-tools/src/tla_check/loss_fence_recorded.json` is no historical input: its cases hold
it to the present files. After a change to one of the four files that its `recorded.inputs` names,
write that file's `git hash-object` there. After a change to a case or a table of `loss_fence.rs`,
write its new line as `each_case_is_its_recorded_line_in_order` or
`each_table_holds_its_recorded_value` prints it on the declared side, with the escapes of the printed
string undone. At the
current revision, the Rust tests replay the retained rows and use made inputs for the live runner.
A case of
`crates/kestrike-tools/tests/pre_push_checks/functions.rs` checks that
changes to the runner and judge inputs, their registry, and each declared
case's base select the row. Add a new input to the row and its selection case.
The cell start scan's row runs the `tools` test
executable alone. Its lists hold its cases' directory
`crates/kestrike-tools/tests/cell_start_scan/` and what those cases read from
the tree: the cell's directory
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/` and the file
`crates/kestrike/src/exact_child.rs`. The library case reads every other Rust
source under `crates/kestrike/src/`, which the row's lists leave out. Its cases
take `scratch_root` from
`crates/kestrike-tools/tests/scratch_support.rs`, `fresh` from
`crates/kestrike-tools/tests/pre_push_checks/push.rs` and `on_threads` from
`crates/kestrike-tools/tests/row_support.rs`. The row names none of those files.
A writer who changes one of them runs the row's command by hand.
A library
module outside those lists that the cases compile against (`text`, `json`,
`paths` and the like) selects no row of cases: the `workspace` job runs every
case of the crate on a change to it once its workflow is enabled, and no CI
job runs them until then.

The contract check starts as the tip's own launcher, `bash scripts/tool.sh
chaos-validate-contract ...` in the tip's worktree, so the tip's own validator
judges the tip's contract. The launcher builds cold in the tip worktree's own
`target/tools`. The contract row takes no shared target lock on its own. If any
selected row for that tip uses the shared target, the hook holds the lock
through all its rows and their cleanup.

For each ref that selects either chaos row, the hook runs the same command in
a detached checkout of its base with a separate build target. For an updated
ref the base is the reported remote commit; a new ref uses its merge base
with `refs/remotes/origin/main`. The validator prints `row: rule: detail`;
the comparison keeps the ledger path, row, rule and full detail. Both judges'
Cargo commands use the workspace lane's `CARGO_PROFILE_DEV_OPT_LEVEL=1` and
`CARGO_PROFILE_DEV_DEBUG=line-tables-only`. The package settings in
`Cargo.toml` keep `kestrike-tools` at optimization level 2. Changing the
defaults can still rebuild dependencies and the test executable. The other
Cargo tests at a tip that selects the judges use the same defaults so
they can reuse that executable in the same target directory.
Only the judges override the output settings. A tip that
selects no judges keeps the pusher's profile for its other Cargo tests.
The comparison keeps every case's name and outcome from a completed libtest
report: its header's count equals the outcome lines of its block, each under
a name of its own, and its one summary's counts match them. A notice that a
case still runs is read past where that case's outcome follows; a case start
without a verdict, and a case start behind the block, make the report
incomplete. A finding that the base's output lacks refuses the push. A
finding that both outputs hold passes the comparison, and `main` can hold
one: behind the line of the two counts, `pre-push: LABEL: findings: tip N,
base M`, the hook prints `pre-push: LABEL: on the base as well: FINDING` for
each, where LABEL is the command, the ref and the base. A writer who runs
the check by hand compares its output with the same command's at the push's
base, the ref's commit on the remote or, for a new ref, the tip's merge base
with `refs/remotes/origin/main`. Where the tip's history holds that base and
each run prints a complete report (no output and exit 0, or lines of the
validator's form alone and exit 1), the tip passes where each line it prints
stands in the base's output. A base the hook skips, as the next paragraph
states, counts as an empty report, so each line the tip prints is new. While a finding other than `stale-claim` stands the validator compares no claim, so
neither comparison shows whether the claim is current. A `stale-claim`
finding, which the validator reports where no other finding stands, names
the claim file and reads the same at each tree whose claim differs from
that tree's own render: a tip and a base that both print it pass the
comparison, and the tip's claim still needs a new render. A case
that fails at the tip refuses the push as new only where the base's report
holds the same case as passed, and passes the comparison where the base's
report holds it as failed, which the hook prints in the same marked form
behind `failing cases: tip N, base M`. The absence of a base failure is not a base pass:
a failing case that the base ignored, or that the base's report lacks, makes
the comparison incomplete. A missing base, failed checkout or build,
incomplete comparison, or unreadable, ambiguous or incomplete result also
refuses the push. An unavailable old tip cannot be replaced by
`origin/main` for either comparison.

The hook runs the row at a base only where `git merge-base --is-ancestor`
reads the base as a commit of the tip's history and the base's commit holds the
row's marker file wherever the tip's commit holds it (`chaos/ledger.json` for
the contract check, `crates/kestrike-tools/src/chaos_judges/mod.rs` for the
judges' row), so the base's launcher, Cargo and build scripts start only from
commits the pushed history holds. For any other base the hook prints the
reason and compares the tip's report with an empty one: each finding at the
tip is new, and each failing case leaves the comparison incomplete. A history
read that exits with another status than 0 or 1, as it does for a base this
clone lacks, refuses the push. For the contract check the hook also lists the
base's tree with `git ls-tree -z --full-tree <base>` at the ledger and at the
validator's tool root,
`crates/kestrike-tools/src/tools/chaos_validate_contract.rs`. A listing that
exits 0 and holds one record, the ledger as a regular file, names a base that
is older than the validator: the hook starts no launcher there, prints the
reason and compares the tip's report with an empty one, so a tip whose
validator prints no finding passes and each finding at the tip is new. A
listing that exits nonzero, ends short of a record's NUL, or holds a record of
another form, of another path or of a path twice refuses the push. Every other
listing runs the row at the base. Both judges' Cargo commands also start with
`CARGO_TERM_QUIET=false` and without `RUST_TEST_NOCAPTURE`, so libtest prints
one outcome line for each case whatever the pusher's Cargo configuration and
environment hold.

The hook compares each ref with its base, so a tip that merged `main` since
the ref's last push also runs each row that the files `main` changed in
between select. A change at or under `crates/kestrike-tools/src/` is an
input of the validator's build: it selects the contract check at a tip that
holds the ledger and the judges' cases at a tip that holds their library,
and each runs at the tip and at each selecting ref's base. At the tip the
contract check builds in its worktree's own `target/tools` and the judges'
cases in the checkout's shared `target/tools`; at the base each builds in
the base checkout's own target, so such a push of one ref with one base
pays four builds of the tools
crate. On an aarch64 worker of 32 processors, with a test run of the tools
crate beside it, one push of a new branch whose changes stood under that
directory printed 73 s for the contract check at the tip and 75 s at the
base, 254 s for the judges' cases at the tip and 255 s at the base, and
231 s for the links cases, which built the `tools` test executable first;
the run took 896 s of wall time. The figures are that host's under that
load, from one run.

The test selection's check, the receipt
admission, receipt replay, links check and Verus reconciliation start
as the hook's own image, as `/proc/self/exe <worktree> select-tests check`,
`/proc/self/exe <worktree> verify-receipts admit [--base BASE]`,
`/proc/self/exe <worktree> chaos-receipt-replay`,
`/proc/self/exe <worktree> model-links check` and
`/proc/self/exe <worktree> judge-verus reconcile`; the replay's judges start as
that running image with `.` and the ledger row's judge words. Checks run in the
worktree with the push's environment and the build settings described above.
The hook captures standard output for the two comparisons, each in an
unlinked file that it makes as `.pre-push-output` in the row's worktree; a
tip whose tree holds an entry of that name ends the push with exit 1 and a
`pre-push-checks: ` line before a comparison row starts. The six rows that
start `cargo` alone (the links cases, the game-day judge's, the host stop
controller's, the suite tool's, the TLC runner's and judge's and the cell
start scan's) write standard output to a pipe. The other checks inherit
all three standard streams.
The hook reads the pipe of each of the six rows ahead of each poll of the
row's `cargo`, with a pause of at most 20 ms between two polls, and hands
the bytes to a thread of its
own, which writes them to the hook's standard output as they stand. The
thread writes in slices of at most 512 bytes and, before each slice, waits
while standard output cannot take a write, by the rule the tool holds for
its lines to standard error; a recorded signal ends that wait. The
hook queues at most sixteen reads of 64 KiB for that thread and holds one
more. With the queue full and that read in hand it reads the pipe no
further, so a row whose output standard output does not take waits on its
pipe, and each poll still reads the signal record and
the state of the row's `cargo`. Once that `cargo` has exited the hook reads
at most 1 MiB more and ends the row's wait when the thread has written what
it was handed; a signal recorded in that wait stops the row's group, as one
recorded while the `cargo` runs does. Behind a recorded signal or a wait
that failed, the hook reads at most 1 MiB more of the pipe, hands the thread
what the queue takes and waits at most one second for the thread to end.
Where the row is refused for a failed read of its pipe and the thread still
writes at that bound, the push ends with exit 120 in the place of the row's
line, so no later row starts beside that thread. Where a write fails, as on a standard output
opened for reading alone, the hook reads on, writes and keeps no more of
that row's output and ends the push with exit 120 once
the row's `cargo` has exited. A process of the row that outlives the row's
`cargo` and writes to standard output afterwards writes to a pipe with no
reader.
The hook reads a row's pipe, and closes its read end once the row's wait
has returned, on the thread that reads the signal record. The read end
does not block, so a read of a pipe that holds no byte returns at once,
also where a failed write of a process of the row left the pipe readable
with no byte. A read and that close
still take the kernel's lock of the pipe. While a process of the row holds
that lock, as Linux holds it for a `splice` into the pipe whose source has
no byte yet, the read or the close waits until the `splice` returns, and a
signal sent meanwhile ends the push only then. The hook also reads the
lines of one part of a row's output, the bytes up to a line feed and at
most 256 MiB, in one step on that thread, and acts on a signal recorded
meanwhile once that part is read.
For the judges' row that adds a failure, and for a contract row that adds a
failure while its output is no complete report, the hook writes the tip's captured
output to its own standard output. A refused contract row whose report is
complete prints each finding once for each comparison that read the base's
report or compared with an empty one, in its failure line or in its marked
line. A comparison that ends on a reason of its own prints that reason and
none of the tip's findings.

Before the worktree checks, the tool guards the chaos records: the receipts
(each `.json` path under `chaos/receipts/` or `chaos/tests/receipts/`) and the
run records (`run.json` of each run directory under `chaos/runs/` or
`chaos/tests/runs/`), which carry the harness's commands and
output. At a tip with a change under `chaos/` or with no comparison base, it
refuses the tip when an entry at or under `chaos/` is a link or a submodule,
when `chaos`, `chaos/tests` or a record directory is not a directory, when a
record path is not a regular file, and when a record holds what may be an AWS
account number. For every ref it also reads each record that a pushed commit
adds or changes, merges' side branches included. A pushed commit is one the
tip reaches and the destination is not known to hold. The destination holds
the remote commit of the ref line and each commit that a remote-tracking ref
of REMOTE reaches, as of this clone's last fetch or push. REMOTE is the hook's
first argument, the name of the remote the push goes to; a URL or a missing
name selects no remote-tracking ref, and the remote commit alone bounds the
history. The first push of a new branch by a URL has no remote commit either,
so the guard reads the tip's whole history and refuses the push for records of
the root import that hold absolute paths; fetch the remote and push by its
name, and its remote-tracking refs bound the history. The refs of another
remote whose name starts with `REMOTE/` are left
out, and a REMOTE whose own name starts with another remote's name and `/`
selects no remote-tracking ref either. A refused record in a commit the
destination holds therefore refuses no later push. The tool refuses the push
when a pushed commit's record holds such a number, or when a pushed commit
makes a record path a link or a submodule, naming that commit. It decodes a
record as JSON and matches each key, string and integer in it; a record that
is not JSON, or that Git cannot read, refuses the push. A match is 12 digits
with no ASCII letter or digit beside them, so a digit run inside a SHA-256
digest is no match, or three groups of 4 joined by `-` with no ASCII letter,
digit or `-` beside them. The tool also refuses a pushed commit's new record,
one that no parent of the commit holds at its path, when a key or a string of
it holds an absolute path or a user's number, or when `uid`, `euid`, `gid`,
`egid` or `user` names an integer or a decimal string. A text that starts with
`/` is an absolute path, whatever stands behind the slash. Inside a text a path
opens at a `/` behind a space, a quote, an opening bracket or another mark that
ends a word; the host of a URL is none. A user's number is digits behind `user`, `uid` or
`gid` and one of `-`, `@` and `=`, as in `user-1001.slice`. A record that a
merge takes from one of its parents is not new, and a commit that puts a
removed record back adds a new one. Every Git command of the tool reads the original
objects and ignores `refs/replace/`, since a push sends the originals, and
reads pathspecs with their magic whatever pathspec mode
(`GIT_LITERAL_PATHSPECS` and its kin) the push set; the checks and the scan
start in that environment too.

The tool starts Git and each check whose program is a name (`python3`,
`cargo`) by that name, and a check that runs the tool's own image by
that image's path. A name is looked up
along the `PATH` the child receives, the first `PATH` of the push's
environment, with `PATH` once or twice alike. On Linux the tool lists the
candidates itself and tries each in order by one start of the standard
library, which names the file by the candidate's path. The library makes
that start through `posix_spawn`, with no `fork`, where the C library gives
it: under glibc from 2.28, from 2.29 for a start with a working directory,
with no working directory in a glibc linked statically by the `crt-static`
target feature, and under musl. In every other state on Linux (an older
glibc, a working directory in such a static link, a target environment the
compiler names as neither `gnu` nor `musl`) the tool starts the program
behind a `fork`, where a hook tries the same candidates by `execve`: such a
start costs a fork, is refused where SIGCHLD is ignored, and reports an
error ahead of its `execve` once, with no further candidate tried. By a
reading of glibc's source and by no run: a runner whose seccomp policy
answers `clone3` with `EPERM` fails the start through `posix_spawn` under a
glibc whose spawn uses `clone3`, 2.34 among them, where it makes a start
behind a `fork`. On Linux the search
ends at the first candidate the kernel refuses with `ENOEXEC`. So an executable file
named `git` with no `#!` line, in a `PATH` directory ahead of Git's own, ends
the push with `pre-push-checks: git: Exec format error (os error 8)` and exit
1, and such a file named `python3` ends it at the first check with the same
line under that name. The
Python script this tool replaced tried each candidate and started the next
one. On Linux no shell runs a refused file. A candidate
that is missing, denied or a script with a missing `#!` interpreter passes the
search on to the next `PATH` directory, and a relative entry is read in the
child's directory, the tip's worktree for a check. A candidate behind an empty
entry is `./` and the name, where the script tried the name alone, the same
file. For a `PATH` entry of `PATH_MAX` bytes or more ahead of the last the
tool refuses a start that its script makes, and the push ends at its first
start: the script's interpreter passes such an entry over with its error kept
and tries the next one. A `PATH` whose last or only entry is that long leaves
the entry out, where the interpreter reports `ENAMETOOLONG` for it. Each child's environment
block holds exactly the variables the tool gives it, each once, whatever other
entry the tool's own block holds. These statements were
measured on Linux with glibc 2.34. The bounds of the start behind a `fork`
come from the standard library's source and from glibc's record of its
`posix_spawnp`; cases start a child through that arm under made versions on
glibc 2.34, and no host below the bounds ran it. On another system the
standard library and the C library search the child's `PATH` for Git and for
each check started by a bare name, so the candidates' spelling and the answer
to a refused file are that C library's: the `posix_spawnp` and `execvp` of
Apple's C library hand a file the kernel refuses with `ENOEXEC` to `/bin/sh`.
The start on Apple's systems is unmeasured.
The `cargo` of a row that builds into `target/tools`, which runs on Linux
alone, starts otherwise: the
tool starts it behind a hook between `fork` and `exec` that passes the lock's
descriptor, and a last hook calls `execve` on each candidate of the same list,
in the child. The tool
builds each candidate before the start: behind an entry shorter than `PATH_MAX`
bytes that ends in `/` the name follows directly, as Python's `subprocess`
joins them for a bare program name, where glibc's `execvp` tries the entry, a
second `/` and the name. On Linux Git, each other check started by a bare
name and this `cargo` are so found by one spelling of a path. A relative
entry is read in the tip's worktree, a candidate that is missing, denied or a
script with a missing interpreter passes the search on to the next entry, and
a file the kernel refuses with `ENOEXEC` ends the push with
`pre-push-checks: cargo: Exec format error (os error 8)` and exit 1, with no
shell started (measured on Linux with glibc 2.34). The scan started alone starts Git as the tool starts
Git, by the lookup along the `PATH` its child receives that this section's first sentences state,
and a refused file ends it with exit 2.

Any other Rust change runs no worktree check here, with three exceptions: a
tip whose Verus inventory is a directory or holds bytes that are no UTF-8 JSON
object, or whose `sources` is a number, a Boolean, `null` or a list holding a
list or an object, runs reconciliation on any change; a tip whose links
registry is a directory or holds bytes that are no UTF-8 JSON object, that lack
`models` or `rows`, or whose models, rows or anchors cannot be iterated or
hold an item of another shape than the selector reads, runs the links check
on any change, and so does a tip whose registry names a path that the tip's
tree holds as anything other than a regular file or whose named paths pass
65,536 bytes of path arguments, and a tip that lacks the
registry and holds `verification` or `verification/models` as a symbolic
link; and a
changed Rust path that holds a line feed runs the selection and admission
checks. The first two apply on any nonempty diff from the comparison base,
whatever path changed, and the third to `.rs` paths alone. A line with a
comparison base reads the inventory and the registry each with one
`git -c core.precomposeUnicode=false cat-file blob TIP:PATH`. A line with a
comparison base reads the Rust files it changes with one `git cat-file --batch`.
Where `git cat-file blob` exits nonzero, or the batch gives no bytes for
a file, the tool lists the entry at the file's path in that commit's tree with
`git -c core.precomposeUnicode=false ls-tree -z --full-tree COMMIT -- :(literal)PATH`.
The inventory and the registry each get a listing of
their own; the Rust files get one listing for each of the line's two commits
with every such path of that commit, the base's ahead of the tip's, and where
those paths pass the count one listing for each run, in runs of at most 65,536
bytes of path arguments, each path counted with its `:(literal)` prefix and a
longer path listed alone. Both commands carry `core.precomposeUnicode=false`, so Git on macOS
asks for a path in the spelling the batch read's name has. A path with no
entry in that tree reads as an absent file, and so do a submodule's entry
whose id names no blob of this clone and a directory at the path of
a Rust file; a submodule's entry whose id names a blob
of this clone reads as that blob, since both reads print by the entry's id. A
directory at the path of the inventory or the registry gives no bytes, on
which a line with a nonempty diff selects reconciliation or the links check.
A listed blob that Git fails to print ends the push with the
`git cat-file blob` command and Git's error, and a listing that exits
nonzero, Git
that cannot start,
output that cannot be read and a recorded signal end the plan too: an absent inventory names no
source, an absent registry names the registry and its two parent directories, `verification` and
`verification/models`, where the tip holds neither as a symbolic link, and an absent Rust file reads as an
empty text. A line so starts one more Git command for each file it reads this
way that the commit lacks: the inventory and the registry on a line with a
comparison base, and for the Rust files one listing for each run of each commit's
missed paths, as where the push adds or removes one. A line with a comparison
base also lists the paths the tip's registry names, the registry among them,
in one `git ls-tree` of the same form where they fit 65,536 bytes of path
arguments, and where the tip lacks the registry it lists the two parent
directories in a second listing. A line with no comparison
base lists the registry and its two parent directories in one listing and reads neither file's bytes, and a changed
Rust path that holds a line feed selects the checks ahead of the batch read. The
selector reads no further schema:
an inventory with no `sources`, or whose `sources` is an object or a string,
names the keys or the code points it iterates to, and a number, a Boolean or
`null` among its items names nothing. The census and
witness checks read production source and the intake checks of `admit` read
the regression files, their crates' `Cargo.toml` and the module files on their
paths, `narrate/rules.rs`, the history sources, the `site.path` file of each
escape whose fix is not delivered, and, for a model reference, the `tla/` and
`quint/` models, the TLC configurations and the Quint case modules. After
moving or renaming such a file, run `bash scripts/tool.sh verify-receipts admit`
yourself when the hook does not run admission. Use the same comparison base
when the hook announces one. CI runs the selection and reconciliation checks on every PR.

A tip's checks hold the admission only where the tip holds the tool's root,
`crates/kestrike-tools/src/tools/verify_receipts.rs`: the row is the hook's own
image, and a tip cut ahead of the tool and of the workflow that starts it runs
no admission. The hook announces `bash scripts/tool.sh verify-receipts admit --base BASE`
and starts that command's tool and arguments from its own image in the tip's
worktree. BASE is the full id of the tip's merge base with `origin/main`, also
where the files are listed against the remote commit. `admit` then refuses a record
whose `invariant` differs from the text at that merge base unless a
`contract-change` row new since that merge base names it, as
[Intake](#intake) states. The tool runs `verify-receipts admit` with no base where the clone lists
no ref under `refs/remotes/origin/main`, and where that ref shares no history
with the tip. The tool reads the merge base with `origin/main`, for
the comparison base and for BASE alike, in two Git commands: it lists the
refs under `refs/remotes/origin/main`, which matches by prefix, and where
the listing prints a line it starts
`git merge-base refs/remotes/origin/main TIP`. Git reads the remote-tracking
ref of that full name ahead of every other ref, so a local branch or a tag
named `origin/main` decides nothing. Where the listing holds no line equal
to the full name, as in a clone whose only refs stand below it
(`refs/remotes/origin/main/child`, or `refs/remotes/origin/main/HEAD` of a
remote named `origin/main`), Git looks the name up as `refs/<name>`,
`refs/tags/<name>`, `refs/heads/<name>`, `refs/remotes/<name>` and
`refs/remotes/<name>/HEAD`. With none of them the push ends with the merge
base's error and exit 2. Each answer Git still gives there, a commit or no
shared history, the tool refuses with exit 2 and the sentence
`pre-push: no remote-tracking ref refs/remotes/origin/main is listed in this
clone, and git merge-base still answered for that name`. The tool makes the
two reads one after the other and judges by the listing it made first.
In a clone without the hook, after a change to an
`invariant` of `verification/obligations.json`, run
`bash scripts/tool.sh verify-receipts admit --base origin/main` yourself.
The script reads its `--base` argument as Git reads any revision, a tag or a
local branch of that name first, so in a clone where another ref answers to
`origin/main`, a tag or a branch of that name among them, pass the id that
`git show-ref --verify --hash refs/remotes/origin/main` prints: that command
reads the ref of the exact name alone, and where none stands it prints
nothing and `admit` ends with a crash that names the empty base.

Before the guard, each ref line with a comparison base runs the weakened-test
scan of `scan-weakened-tests` over FROM..TIP inside the tool, FROM the line's
comparison base (the remote commit where this clone holds it, else the tip's
merge base with `origin/main`, so FROM and the admission's BASE can name two
commits), with the push's
environment and the tool's standard error as its report stream, and prints
`pre-push: TIP: tool.sh scan-weakened-tests --base FROM` before it, each id
cut to 12 characters. Every
nonzero scan exit is a failed check, named
`scripts/tool.sh scan-weakened-tests --base FROM --head TIP` with both ids in
full, and the
worktree checks still run after it. A scan that exits 120, because its own
write to that stream failed, is such a failed check and alone ends nothing.
Where the push reaches its list of failures and the stream takes that line, it
ends with the scan's `pre-push: failed: ` line and exit 1; where a line of the
tool's own is not taken first, it ends there with exit 120; and a refusal, a
failed step of the tool's own or a recorded signal behind the scan ends it with
its own exit, as for any push. No such push exits 0. A ref line with no comparison base prints
that its scan was skipped and runs every worktree check: the links check only
at a tip that holds an entry at the registry's path, holds `verification` or
`verification/models` as a symbolic link, or holds the tool's root
`crates/kestrike-tools/src/tools/model_links/mod.rs`, its Rust cases only at a
tip that holds `crates/kestrike-tools/tests/model_links/mod.rs`, the contract
check only
at a tip that holds `chaos/ledger.json`, the replay only beside it, and the
judges' test, the game-day judge's cases, the host stop controller's cases,
the suite tool's cases, the cases of the TLC runner's and the TLC judge's
library modules and the cell start scan's cases each only at a tip that holds it; it also
guards that tip's chaos records. A deleted ref needs no check, and a blank
line is skipped. The tool asks whether a tip holds a row's file with
`git -c core.precomposeUnicode=false ls-tree -z --full-tree TIP -- :(literal)PATH`,
which reads the trees on the way to the path and counts a blob or a tree
there, and where Git exits nonzero, as in a clone that lacks the tip's commit
or one of those trees, the push ends with exit 2 and
`pre-push: git -c core.precomposeUnicode=false ls-tree -z --full-tree TIP -- :(literal)PATH: `
before Git's error, ahead of every scan and check.

Behind the weakened-test scans, a ref line whose range FROM..TIP changes a path
under `docs/` runs the document-figure scan of `scan-document-figures` inside
the tool, with the push's environment and the tool's standard error as its
report stream. The scan compares the tip with its merge base with
`refs/remotes/origin/main`, the base that a landing compares with, so it also
judges pages of earlier pushes of the branch and no page that a merge of `main`
brought. In a clone without that ref, and for a tip that shares no history with
it, the base is FROM. A ref line with no comparison base has the tip's pages
judged whole, with no text free. A push publishes each commit it sends, so the
tool also judges each sent commit below the tip that changes a path under
`docs/`, for the figures that neither its parents nor the base nor the tip holds:
one that a commit adds and a later one takes out fails the push, and the
cure is to rewrite the commit. A parent or the tip holds a table row only where
it stands under the same head and behind the same introducing sentence, and a
parent holds a figure only under the same mark. A sent commit that `refs/remotes/origin/main`
holds is not judged, as where a clone of a fork pushes to a remote that is
behind the fork's `main`. The tool prints
`pre-push: TIP: tool.sh scan-document-figures --base BASE` before a tip's scan
and `pre-push: COMMIT: tool.sh scan-document-figures --base BASE --head TIP --at COMMIT`
before a sent commit's, each id cut to 12 characters and without `--base` where
there is none, and makes each scan once. The scan
prints each part it refuses and each part that passed by a mark, so a push that
passes shows what its writer declared. Every nonzero exit is a failed check,
named by the same command behind `scripts/`, with `--head TIP` in it and each id
in full. [Figures of a run](writing.md#figures-of-a-run) gives the rule
and the marks.

Behind those scans and before the guard, the tool scans each
commit the push sends with the research-artifact scan of
`scan-research-artifacts`, called inside the tool with the push's environment
and the tool's standard error for its refusal lines and its summary. A ref
line that pushes a commit sends each commit its tip reaches that no bound
reaches. The remote commit of the line bounds the range in every clone where
it is the line's comparison base, which is the old tip Git gives on the line
where this clone holds it as a commit. The other bound depends on the clone.
In a clone where `git remote get-url origin` prints a URL of this repository,
it is the object of `refs/remotes/origin/main` alone, for every destination:
the project's main branch holds what that ref reaches, and the destination's
remote-tracking refs are no bound there. `git for-each-ref` matches that name
by prefix, so the tool lists each ref's name with its object and takes the
object of the full name alone. In every other clone, and where `origin` has no
URL, the other bounds are the destination's remote-tracking refs. Those refs
are this clone's record of a fetch of each branch or of its own push, so they
can be stale: they outlive a branch the destination deleted or rewrote until a
fetch with pruning. The tool
compares the URL of `origin` by host and path with the `repository` value of
the tools
crate's manifest, with the scheme, a user part, one trailing slash and a
trailing `.git` set aside. A URL with a scheme names a place only under
`https`, `http`, `ssh`, `git`, `git+ssh` or `ssh+git`, and its host ends at
the first `/`, with no `?` or `#` ahead of it. A text without a scheme parts
at its first colon, as `user@host:path`, and names a place only where no `/`
stands ahead of that colon. The host holds ASCII letters, digits, `.`, `-`,
`:`, `[` and `]` alone, so a port is part of the host. The host compares in
any case of its ASCII letters and the path byte for byte. Every other text
names no place, and the clone is then read as one of another repository. So is
a clone of this repository whose URL names the host with a port or a trailing
dot, or the path in another case: the destination's remote-tracking refs then
bound its ranges, with the limit stated for them above, and
`git remote set-url origin` with the manifest's spelling of the URL makes it a
clone of this repository again. Fetch `main` from `origin` ahead of the first
push behind that change: the tool then takes `refs/remotes/origin/main`, which
still names what the earlier URL held, as a commit the project holds. The test
reads this clone's configuration and makes no network read, so it shows where
this clone records `origin` to point and nothing of what that remote holds. A
tip a bound reaches sends nothing.

Where no bound names a commit, with none or with bounds that
`git rev-list --max-count=1` answers with no commit, the tool reads the tip's
parents with `git rev-list --max-count=1 --parents`. A tip with a parent is
refused before any scan, with exit 2 and the line
`pre-push: TIP: its history was not scanned: this clone knows no commit that the destination holds; REMEDY`,
the tip's id in full. REMEDY says what gives a bound in the clone: in a clone
of this repository, `fetch main from origin and push again`; in another clone
that lists the destination as a remote whose name selects refs,
`fetch the destination with pruning and push again`; and otherwise to push by
the name of a remote whose refs the clone has fetched. A destination given by
a URL, or by a name that selects no ref, has no remote-tracking refs: a new
branch pushed to it is bounded by `refs/remotes/origin/main` in a clone of
this repository, and in a clone whose `origin` is another repository it is
refused whatever is fetched. A first push to a remote that holds no ref is
refused the same way unless the project's
main branch bounds it. A tip without a parent is scanned alone, by the id the
line gives: a root commit, an annotated tag at one, or an object that is no
commit. Where the bounds name a commit, `git rev-list --count` counts the
range before it is listed. A push that sends more than 200 commits is refused
before any scan: the tool counts each line's range, and behind the line's list
the commits that no earlier line of the push sent, and refuses the line that
takes the push past 200, with exit 2 and the line
`pre-push: TIP: the push sends COUNT commits that the destination is not known to hold, above the bound of 200 commits; push the range in parts, or FETCH`.
FETCH is `fetch main from origin so that it bounds the range` in a clone of
this repository and
`fetch the destination with pruning so that its remote-tracking refs bound the range`
in another.
COUNT is the line's range where that alone passes the bound, and otherwise
the push's commits up to and with that line.
A push of 200 commits is scanned: 200 scans take about 7 minutes at the 2.18 s
that one scan of this repository's `main` took on an aarch64 host of 16
processors, the scan's `git grep` on one thread.
Each
refusal ends the push as a failed read of the plan does: the later ref lines
of the same push are not planned, and no scan and no check starts. The
reference hook, the script pre-push-checks.py of the repository's history at
commit `bf8ea9e1247f7548fc778c7f113e413e5f9017a5`, is less strict in these
five places: it took `refs/remotes/origin/main` as a bound in every clone, it
took the destination's remote-tracking refs as bounds in a clone of this
repository too, it took each ref below the name of `refs/remotes/origin/main`
as a bound, it scanned the tip alone where no bound named a commit, and it set
no bound on the count of commits.

The list is Git's range output: the reads of the bounds, of the count and of
the list name the tip's id and each bound's id with no `--` behind them, so an
entry at the work tree's top named for one of those full ids fails the read,
and Git can list a
commit that a bound reaches only through commits of older committer dates,
which the scan then reads. Each id is scanned once, in first-seen order over
the push's lines, behind the line
`pre-push: COMMIT: tool.sh scan-research-artifacts` with the id cut to 12
characters. Every code of the scan other than 0, 120 for a failed write of
its lines included, is a failed check, named
`scripts/tool.sh scan-research-artifacts --head COMMIT` with the id in full,
and the later scans, the guard and the worktree checks still run behind it;
[the scan's guide](tools.md#the-research-artifact-scan) gives its codes. A
failed write of the tool's own announcement ends the push with 120, as for
the weakened-test scan. A Git read of the sent commits that exits nonzero ends
the push with exit 2 and Git's words, as the reads of the plan do apart from
those the list of exit 2 below sets aside, `git remote get-url origin` among
them; with
`refs/remotes/origin/main` at an object the clone lacks, the first read that
names the object fails where the ref is a bound: the guard's list of record
commits for a push to `origin`, whose remote-tracking refs hold it, and the
sent commits' `git rev-list --max-count=1` for another destination. A
scan in flight runs to its end before a recorded signal ends the push with
`128 + n`. The scan reads commits through Git alone and no
file's content by its path; Git tests one name at the work tree's top, the
scanned commit's full id, and an entry of that name makes the scan exit 2, a
failed check of the push. Three further states of the clone, which
[the scan's guide](tools.md#the-research-artifact-scan) names, bear on it: a
work tree's top the scan cannot enter gives exit 1; `submodule.recurse` read
as true with an active submodule whose repository lacks the commit its gitlink
records gives exit 2; and in a partial clone the tree's listing with sizes and
the reads of manifests can fetch objects the clone lacks, so there the scan can
add objects to the clone's store, and it writes nothing else. No deadline
stands over a scan: a push costs one scan for each commit it sends, at most
200.

The tool prints each failure as `pre-push: failed: FAILURE` at the end. The
failure of one of the six rows that start `cargo` alone, where that `cargo`
exits other than 0, reads
`COMMAND: selected by PATH [and N more]; failed: CASE, ... [and N more]`,
with `: ` and the row's advice behind it where the row has one. PATH is the
first changed path, in the order of `git diff` over each comparison base of
the tip, that selects the row where the hook's table reads that path alone,
and N counts the others. The tool reads the paths again for a refused row,
with the diff the plan ran; a read that fails puts `its selecting path was
not read: ERROR` in the clause's place and changes no verdict. A row that no
such path selects, as at a tip pushed with no comparison base, reads
`selected with no comparison base`. The cases are the failed names of each
libtest summary in the row's output, three at most, and N counts
the others; `cargo test` stops at the first test executable that fails, so
they are that executable's. The hook keeps, of the row's output, each part
up to a line feed that holds a line the summary reader reads, and reads the
names from those parts. Where they name no failed case, an output with no
summary line reads `its output holds no test summary` and one with a
summary line `its output names no failed case`; one the summary reader
refuses, a line that is no UTF-8 among its reasons, reads `its output is no
libtest report: REASON`. The kept parts count against a bound of 256 MiB by
the bytes the hook holds for them, where a byte that is no UTF-8 takes
three, and the line in hand by its own bytes: past the bound the clause
reads `its output holds more than
268435456 bytes of test lines or in one line, so no failed case is named`,
and the row's verdict stands. A read of the pipe that fails stops the row:
the hook sends SIGKILL to the row's group and refuses the row with `its
output was not read: ERROR` in the place of the cases, whatever its `cargo`
would have returned.
Each refusal of a comparison of the judges' row reads
`LABEL: selected by PATH [and N more]: REASON`, the paths read against the
comparison's own base. Where the tip has a comparison base and no such path
selects the row, the clause reads `selected by an input of the chaos
contract or a remote commit this clone lacks`: the second read asks for no
frozen path of the tip's project, and the plan adds the row where this clone
lacks the remote's commit.

Each row whose program starts prints `pre-push: TIP: COMMAND: N s` where the
wait for its leader returns a status, N the whole seconds since the write of
its start line on the
monotonic clock, so a row under one second prints `0 s`. A base arm prints
`pre-push: LABEL: N s` once its leader has exited, counted from the label's
line, the base's checkout and build included. A row refused before it
starts, a base arm the hook skips, a row a signal ends and a row that starts
`cargo` alone with a failed write of its output to standard output print no such
line, and the wait for the lock stands ahead of the first row's start line,
in no row's count. A comparison row's line follows its leader's exit at
once. Any other row's line is written ahead of the next row's start line,
and the line of a tip's last row once the hold of the lock has ended. Exit 0
passes; 1 is a failed check or a failed step of the tool's own (reading the
scratch directory's status, where the working directory of a relative
`TMPDIR` cannot be read or the `stat` fails for another reason than an absent
path, a scratch path that leads through more than 256 entries, a scratch path that names no directory when the tool makes a
worktree's directory, reading
standard input, making or removing the worktree's directory, making or
reading the tool's directory under `target`, opening, locking or unlocking
the row's lock file, reading a directory the row judges, starting or
waiting for a check or for `git worktree add`, starting Git where the start
fails with a system error, or reading or
writing the batch read's Git child), named by a `pre-push-checks: ` line or,
for Git that cannot start for the worktree's removal, by the line that names
the worktree; 2 is every other refusal before the checks, printed as
`pre-push: ` and its text: a scratch directory that another user can reach
by ownership, a write bit, or a link or a directory on the way, or one that
the kernel's overflow id leaves unjudged, as stated
above, an entry in the place of `target/pre-push.d` that the tool
refuses, a malformed ref
line, a Git read whose start fails with an error that has no system error
code, as the standard library gives for an argument it refuses, a Git read
that exits
nonzero, apart from the remote commit's presence test, a `git cat-file blob`,
a `git merge-base` and `git remote get-url origin` as this paragraph's last
sentences read them (Git's own
text), Git output
that is not UTF-8, a tree entry or a raw diff record of a form Git's manual
does not give and an answer of `git merge-base` for
`refs/remotes/origin/main` where the listing holds no line equal to that name
(the tool's
text), and a `git worktree add` that exits nonzero, which exits 1 where Git
cannot start for the removal; 2 is also signal handlers that cannot be
installed, named by a `pre-push-checks: ` line. A guarded chaos record that is
missing or not JSON is a failure listed at the end, and exits 1 with the
failed checks. The presence test of a line's remote commit,
`git cat-file -e REMOTE^{commit}`, that exits nonzero reads as a commit this
clone lacks, the ordinary state of a push over a remote branch that moved, and
the line then compares against the tip's merge base with `origin/main`; a
`git cat-file blob` that exits nonzero ends no push where the listing of the
commit's tree holds no blob at its path, a `git merge-base`
of `refs/remotes/origin/main` and a tip that exits 1 with no output is Git's
answer that the two share no commit and names no
base where the listing holds that name, a `git remote get-url origin` that
exits nonzero reads as a clone with no remote of that name, and the commits
the push sends are then bounded by the destination's remote-tracking refs
beside the line's remote commit, and a
removal that
Git refuses is a warning. 120 is a failed write to standard error, or to
standard output of a row's output or of a tip's captured output. Where a
row that holds the lock of `target/tools` has ended its checks or its
worktree's removal with exit 1 or 2 behind a written line, that exit stands
though a line the tool writes behind it on a reap, an unlocking or a group
cannot be written; and where the line of each failed reap was written, its
exit 1 stands though the group's line cannot be. A panic in
either scan ends the tool with 101.

The tool catches SIGXFSZ with a handler that does nothing, from its start. A
write that a soft file size limit (`ulimit -f`) keeps from transferring any
byte then returns an error where the default action of an unblocked SIGXFSZ
would end the tool by that signal, which a shell on Linux reports as status
153: on standard error it is exit 120, and on the step summary it is a
failed scan, printed as `pre-push: failed: ` and its command with exit 1. Git
and each check start with SIGXFSZ at its default action, whatever disposition
the tool inherited. The weakened-test scan started alone catches the signal the same way:
it exits 2 for a step summary it cannot append and 120 for a failed write to
a standard stream. Where the handler cannot be installed, each of the two
tools tries to block SIGXFSZ in its one thread and writes its diagnostic
(`pre-push-checks: the signal handlers: ERROR` or
`scan-weakened-tests: the SIGXFSZ handler: ERROR`). With the signal blocked it
exits 2, or 120 where that write fails, as it does on a standard error at the
limit; where the block fails as well, the write runs under the action and the
mask SIGXFSZ had at the tool's start. `sigaction` has no known input that
fails this installation, so the cases hand each tool's entry an installation
step that fails.

The tool records the first of SIGTERM, SIGHUP, SIGINT and SIGQUIT that
reaches it, whatever disposition or mask it inherited: it blocks the four
while it
installs their handlers, then unblocks them, and it sets SIGCHLD to its
default disposition before it starts any child. It reads the record after
reading the scratch directory's status, after
reading standard input, after checking the form of each ref line, after each
Git read of a ref line's plan and of the
guard, after each scan, ahead of each Git read of a refused row's selecting
paths, after each line it prints, and while it waits for
`git worktree add`, a check or the lock of `target/pre-push.d`; once it reads a record it starts no further
Git read, scan or check. Each check,
`git worktree add` and `git worktree remove` leads a process group of its own.
On a record the tool sends SIGKILL to the group of the running check or add
while its leader is the tool's own child that it has not reaped, a leader that
ended and waits for its reap included, then reaps the leader; a leader already
reaped gets no signal. The `cargo` of a row that builds into `target/tools`
is the one kind of leader the tool does not reap there: it polls for that `cargo`'s end for at most
ten seconds and leaves its reap to the probe of its group, behind the worktree's removal. A compared
command outside that kind, the contract check's launcher at the tip and the command of either chaos
row at a base, is polled for the same ten seconds and reaped once the poll reads its end. On Apple's systems a `killpg` that fails with `EPERM`
beside a leader that has ended reads as a group already ended, also where the
group's only live members are processes the tool may not signal, which then
run on; Linux reports success in both cases. It removes the worktree once, and the removal runs to
its end, since a signal to the tool's process group does not reach it. On
standard error it
prints only a failed removal, a check or an add that could not be stopped,
with the line of its kept worktree, a row's leader whose reap failed, and an
unlocking of a row's lock that failed
(`pre-push-checks: PATH: ERROR`, with the lock file's path), and
exits `128 + n`. On standard output its writing thread writes what the tool still reads of the pipe of a row that
starts `cargo` alone behind the stop, at most
1 MiB, as far as standard output takes it; the tool waits at most one second for that thread. Where a check's SIGKILL or the wait behind it failed, or the
`cargo` of a row or a compared command had not ended ten seconds after its SIGKILL, a process of
the check may still run in the worktree: the tool then keeps the worktree,
prints the check's line and the worktree's path with the command that
removes it, and exits `128 + n`. For a command compared at a base, the kept
worktree is the base's, the first line names the comparison in the place of
`cargo`, and the tip's worktree is removed. The same holds, with exit 1, where a probe
of a check fails with no signal recorded and the stop that follows fails
too. The read of standard input, each Git read of a plan or of
the guard, the two scans and the comparison of a worktree with its commit,
with its Git children and its read of each file that the commit lists, are
not interrupted; the record is acted on when each
returns, also when it failed, before its result is used or a skipped scan's
note is printed, so a tool started by hand with a
pipe or a terminal on standard input waits for that input to end. Each Git
read of a refused row's selecting paths (one `git ls-tree` of the tip, which
the links cases' row leaves out, and then one `git diff` for each comparison
base read) runs to its end as well: the tool reads the record ahead of each
of them and once more before it lists the row's failure. No check
has a time limit, and the reap behind the SIGKILL of a check other than a
row's `cargo` and a compared command blocks until that leader has ended. On Linux the group's SIGKILL also reaches a process that a
member of the group forks while it is delivered; on other systems such a
process can run on.
A `git worktree add` that ends after registering a locked worktree whose
directory lacks its `.git` file leaves that registration: the removal fails,
the tool prints `pre-push: could not remove worktree <tree>: <reason>`, and
`git worktree unlock` and then `git worktree prune`, or a doubly forced
`git worktree remove`, clear the entry, which `git worktree list` shows. An
add stopped earlier can leave an entry under the repository's common
`.git/worktrees` directory that holds only its `locked` file: Git lists no
such worktree, the tool's removal names a tree Git does not know, and the
entry's directory under `.git/worktrees`, told as that add's by the rule of
the sentences below, is deleted by hand.
A `git worktree add` that could not be stopped, since its SIGKILL or the
wait behind it failed, leaves the worktree in place with the line that names
these sentences, and Git may or may not have registered it. PATH in that
line is the tool's own directory, `kestrike-pre-push-` and eight letters the
tool drew at random; write it as one word of the shell in the commands
below, and for a path that is no UTF-8, which the line shows with escapes,
name the directory itself. Neither the removal nor the deletion below looks at
what it takes, so ahead of each hold that nothing is mounted in PATH or in the
entry that the add left under `.git/worktrees`, and that both are the
directories which that add made and no links. Once no process
of that add runs, `git worktree remove --force --force -- PATH` removes a
worktree whose add reached its checkout. Where Git answers
`validation failed, cannot remove working tree`, as where the add ended behind the
registration and ahead of its checkout, delete the directory PATH and run the command again.
Where Git answers that PATH `is not a working tree`, as where the add ended ahead of
the registration, delete the directory PATH and look under the repository's
common `.git/worktrees` directory for the entry that the add left. The
tool's worktree names end in eight letters drawn at random, so one entry of
exactly PATH's last name that holds no `gitdir` file or an empty one is this
add's: delete it by hand. Where an entry with a number behind that name
stands beside it, or a `gitdir` file there names another path, delete
neither by hand and run `git worktree prune` once no add is at work in the
repository; `prune` acts on every worktree entry of the repository and keeps
an entry that holds a `locked` file (read on Git 2.50.1,
with an add ended by SIGKILL at each of those points and with an entry of
`locked` and an empty `gitdir`). A line to
standard error is written in slices of at most 512 bytes, and before each
slice the tool waits while the stream cannot take a write; a recorded signal
ends that wait with `128 + n`. Another writer that fills the stream between
the poll and the write can still hold a slice's write until the stream's
reader drains it.
A removal that Git refuses prints the same line, the worktree stays
registered, and the checks' results decide the exit. A worktree that holds
a directory of another file system than its own, as a
mount of one below it is, is not removed: it stays whole and registered, the tool
prints
`pre-push: REV: the worktree PATH stays, since ENTRY stands on another file system, whose files the removal would take; once no process of a check runs in it, nothing is mounted in it or in the directory that Git keeps for it, both are the directories that were made, and the worktree's .git and that directory's gitdir lead to each other, remove it with git worktree remove --force --force -- PATH`,
and the checks' results decide the exit here too. REV is the abbreviated id
of the commit that the worktree holds, a tip or the base that a tip is
compared with, and a PATH that is no UTF-8 stands as in the kept worktree's
line above. A worktree at whose name
another entry stands than the directory that the tool made, as where a check
moved it and left a link, stays in the same way, and the line's reason reads
`since another entry stands at ENTRY than the directory that was made there, and the removal would take what that name leads to`.
So does one that the tool cannot read to tell, with
`since ENTRY cannot be read: ERROR`, a directory that it may not list among
them. The same three are asked of the directory that Git keeps for the
worktree in the repository's own, which Git's removal empties too, and the
worktree stays as well where the file `.git` of the worktree or `gitdir` of
that directory leads elsewhere. Its line names that file and the path that the
file holds, says that the tool asked Git for no removal and made none itself,
and names no command:
`pre-push: REV: the worktree PATH stays, since ENTRY no longer joins the worktree to the directory that Git keeps for it and names NAMED; the tool asked Git for no removal and made none itself: find out who wrote that file ahead of any removal by hand`.
That directory is asked of behind an add that failed or was stopped too, where the
worktree holds a `.git` file. The line
names the first entry that the tool met, with each character of its name that is
not printable as an escape, and there can be more. A bind mount
of the worktree's own file system below one of the two directories is not seen:
the removal then takes the files behind it and can fail at the mount itself, so
the worktree can stay behind in part. Behind a removal that Git made the tool
removes nothing further. The tool asks the same ahead of each check
it starts in the worktree, of a tip or of a base, where nothing at one of the two
names stops the check as well, and on Linux it then holds the worktree to the
commit: its `HEAD`, and each file that the commit lists, with the bytes that the
commit stores. The tool adds each worktree with `core.sparseCheckout` off, so
it holds each of those files also where the checkout that is pushed from is
sparse. On another host the contract check starts with no such comparison.
It asks the first question once more behind that comparison. Where an
earlier check left another commit or changed one of those files, or one of them
cannot be compared, the check does not run, and it is one of the push's failures,
as `COMMAND: its worktree holds FILE otherwise than REV lists it by now`. So does a
file that the checkout converts, by an attribute of its path or by a setting of
your own such as `core.autocrlf`: the comparison starts no filter of Git's to tell.
A tracked file of more than 1 GiB is past what the comparison reads, so no check runs
over it either, and the line says that the worktree cannot be compared.
A file that
the commit does not list stops no check, and a file that a check changed and put
back is not seen.
A check, or `git worktree add` and what it starts, that
reads the terminal or changes its modes stops by SIGTTIN or SIGTTOU in its
background group, and the tool waits for it. SIGKILL cannot be caught: a
SIGKILL to Git's process group ends the tool, while the running check or add
runs on in its own group and its worktree stays registered.

No handler covers a signal that never reaches the tool. Git starts the hook
in Git's own process group and signals no group. At a terminal, the
terminal's signals reach Git, the hook's bash, the tool and the tool's Git
reads, and not a check or the worktree's add or removal, each of which leads a
group of its own: the terminal's SIGINT and SIGQUIT reach the tool, which
stops the check as above, while its SIGTSTP stops the tool and not the check,
and under `stty tostop` a check that writes to the terminal stops and the tool
waits for it. Dying of a signal, Git
2.50.1 to 2.53 signals no hook process (run on 2.50.1), and Git 2.54.0 to
2.56.1 signals the hook's own process id alone (read in Git's
`run-command.c`). The hook's bash then dies, or waits on SIGINT, and the tool
with its check runs to its end. While the hook's launcher builds the tool,
the same holds for Cargo (read, not run).

CI runs the same scanner in the `Weakened-test scan` step of
the `comment-policy` job, after `Obligation catalog admission`. On a pull
request that step scans from the first parent of the test merge, so its range
holds the pull request's commits alone. The hook's range starts at the remote
tip, so a pushed tip that merges `main` also brings `main`'s commits and their
acknowledgements into it. The scanner compares the head with the merge base of
the base and the head, so a change made only on the base side is no finding.
It reads acknowledgements from the commits that the head reaches and the base
does not, the range its hint names. It lists them with `git rev-list` and
drops each commit the base reaches, since that walk bounds its base side by
committer date and can list one. The step summary's header names the two
commits it compares. A base that is no ancestor of the head can have two merge
bases with it, as an amended merge commit has with the merge it replaces. The
comparison then starts at the one `git merge-base` prints, and its result
depends on which that is: a change that the base and the head both took from
the other one is a finding, and a weakening at the head is no finding where
the printed one already holds the weakened state.

A change that ignores an existing test or changes the condition of its
conditional ignore (`ignore-existing`), lowers a declared test budget
(`budget-lowered`), removes a case of the tools crate (`case-removed`), or
leaves a standing test case without its `#[test]` (`attribute-lost`),
fails the push, and the CI step where `agent-checks` is enabled, until a commit
in the scanned range carries this line, with the `CLASS:PATH` key the report
prints and a nonempty reason:

```text
Weakens-Test: CLASS:PATH: REASON
```

The report, the hint and each refusal line write each code point of the table
of unprintable code points that `Text::repr` in
`crates/kestrike-tools/src/text.rs` uses, such as a control character, a
bidirectional control, a line or paragraph separator or a byte order mark, as
`repr` writes it (`\r`, `\x7f`, `\u202e`); a backslash and a quote stay. The
acknowledging line carries the character itself, as Git stores the path. A key
that the hint shows with such an escape is spelled for reading: a commit line
that repeats the escaped spelling names another key and acknowledges nothing.
The argument parser's error, a usage line and an `error:` line, prints an
unrecognized or ambiguous argument as it was given. The
CI step runs the scanner through `scripts/ci-scan-weakened-tests.sh`, which
stops the runner's workflow commands before the scan, with a token it draws at
each run and keeps out of the scan's environment, writes the scan's two
streams into standard output, and resumes the commands after the scan exits,
with the scan's status. No line of the scan's output runs as a command in the
`::name::` form or the `##[name]` form.

On a range whose head holds a commit the base lacks, the scan refuses, exit 2:

- a changed Rust path, a timeout file or the inventory whose entry at the
  merge base or the head is no regular file;
- such a path, or `crates/kestrike-tools/tests`, that has no entry at the
  merge base or the head while a directory above it is a link or a submodule
  there, since a checkout reads the path through that entry;
- `crates/kestrike-tools/tests` that is itself a link or a submodule at either
  commit.

It checks the inventory, the timeout files and the test directory on each such
range, whether or not the diff names them. A refusal exits before the
acknowledgements are read, so no `Weakens-Test` line clears it. A range whose
head holds no commit of its own exits 0 and reads no tree.

The scanner reads its rule for a case from the Git trees of the merge base and
the head, apart from the build's check of the directory that
[the tools guide](tools.md#adding-a-tool) describes. A case is a top-level
entry of `crates/kestrike-tools/tests`: a regular file `<id>.rs`, or a
directory `<id>` with a regular `mod.rs`, where `<id>` matches
`[a-z][a-z0-9_]*` and is not `tools`; the rule counts `std` and the Rust
keywords, which the build refuses.
A tree without a regular `tools.rs`, the root of the one test executable, also
recognizes `<id>/main.rs`, at the base and at the head alike. A case of the base
blocks when the head holds no case of the same id; a change of shape for the
same id passes, and a rename to another id is the absence of the old one. Its
key names the base entry's path, such as
`case-removed:crates/kestrike-tools/tests/mutants_diff`. Unit test files under
`src/` are not cases.

One line clears every finding of that class in that file. The scanner's other
findings print and never block.

`attribute-lost` reads `#[test]` among the outer attributes of each function of
a changed file, with comments and literals blanked, and takes blanks, comments
and `r#` inside the attribute as the compiler does. The cases of the tree
write `#[test]`. The root macros of the `kestrike` crate write
`#[::core::prelude::v1::test]` ahead of `$($test)*`, the case they are given
with its own attributes. The scan reads a function at its `fn` and name, and
that line holds none, so a root macro that loses the attribute is no finding.
The case
`rust_lane_text::each_unit_test_of_the_kestrike_builds_in_exactly_one_target`
of `crates/kestrike-tools/tests/rust_lane_text.rs` refuses such a root, and
one whose arm is emptied to `{}`. It runs in the tools' suite, in the
`workspace` lane and in the full suite of a landing, and not in the pre-push
hook, so such a change is refused ahead of a landing and not at the push.
A case that changes to another attribute, such as `#[tokio::test]` or the
attribute's full path, is reported although it may still run, and a reason
clears it. A case that a target with its own harness lists in a table, and a
doctest, carry no attribute and are outside the class.

The scan compares the merge base with the head by the function's name in its
file. The name holds the inline modules around the function, and `{}` for each
other block. A name is reported where its declarations with the attribute fell
in number while those without it rose, over the whole name or over the
declarations that carry the same written `cfg`. A case that is removed, renamed
or moved to another module or file is therefore no finding, unless a function
without the attribute takes its old name in that file. The scan evaluates no
`cfg` and does not read one that stands on an enclosing module. A function in a
macro's input counts as declared. A macro template's function is compared under
its written name, such as `$name`, in the file that holds the template, and no
call of the macro is followed. Between the attributes of a template's function
and its `fn` the scan passes a fragment, such as `$vis`, and a repetition, such
as `$(#[$meta])*`. It passes a repetition whole, with the attributes inside it,
since a repetition can expand to nothing. `ignore-existing` and the report of
a new ignored test read an ignore attribute ahead of a template's function
under the same written name.

A loss is seen only where the merge base that the scan compares holds the case.
The hook compares with the old remote tip, or with the merge base with
`origin/main` for a new ref or a tip that this clone lacks. So a merge can
bring a case from another branch, drop its attribute, and pass the hook. A
rebase passes it the same way: a branch that is rebased onto a commit holding
a case the old remote tip lacks, and pushed again, can drop that case's
attribute. After either, scan against the commit that held the case, named by
its id: `bash scripts/tool.sh scan-weakened-tests --base HEAD^2` where the
merge is the head, and `--base` with the full id of the commit rebased onto
after a rebase. `origin/main` can stand behind the local `main` that was
merged, and a scan from it then misses the loss.

The CI step scans a pull request where four conditions hold. The pull
request's branch is of this repository, which the `if` of the
`comment-policy` job requires. `agent-checks` is enabled. A run started: the
workflow's `pull_request` trigger lists no activity types, so GitHub starts
one when the pull request is opened or reopened or its branch takes a push,
and none when its base branch changes. Each earlier step of the job passed,
since the step carries no `if`.

A pushed ref with no comparison base prints that its scan was skipped. The CI
step still scans its pull request under the same four conditions.

### The landed format table

`crates/kestrike/src/failover/rollout_tests/landed.rs` declares two tables of
rows. `TABLE` is the build's format table: a case of that file compares it
with `FormatSet::current()`, so a change of a format version changes `TABLE`
in the same commit. `LANDED` is the table that the rollout cases judge beside
this build. A commit that changes `TABLE` writes into `LANDED` the rows that
`TABLE` held in the commit's parent.

The weakened-test scan holds the head of each range it scans to that rule: in
the hook, in the `Weakened-test scan` step and in a run by hand,
`bash scripts/tool.sh scan-weakened-tests --base origin/main`. The rule reads
the head's own history and names no base, so one head gets one verdict from
every base. The scan walks back from the head through Git's simplified history
of the file. From a commit it steps to a parent whose `TABLE` equals the
commit's own, so it passes over a merge that carries one parent's table forward
and over a commit that changes other text of the file. The walk ends at the
last change, the first commit whose `TABLE` differs from the `TABLE` of each
parent, and `LANDED` at the head equals the `TABLE` of a parent of that commit.
Where both parents of a merge hold the commit's `TABLE`, the walk follows the
parent whose whole file the merge took, and otherwise the first. The two differ
where two branches reached one table from different tables: the reviewer of
such a merge reads which branch landed. A parent that declares no `TABLE`
counts with the table of the nearest older commit that declares one, so a table
that one commit removes and a later one restores is held to the table it was. A branch that moves the table in
two commits therefore holds, at its second move, the table of its first move.
Where the last change is a merge whose `TABLE` differs from each parent's, as
the merge of two branches that each moved another family is, `LANDED` equals
the `TABLE` of either parent: the history does not say which parent landed, so
the writer takes the table of the branch the change lands on and the reviewer
reads that choice.

Two tables are equal when they name the same families and give each family the
same four bounds as numbers, whatever the order of their rows: `u32::MAX`
equals `4294967295`.

The scan compares nothing and passes where the head holds no file at that
path, where the file declares no `TABLE`, as at a tip older than the table,
and where no commit ahead of the last change declares one in a whole history,
as at the commit that first wrote it. Where, in a whole history, the history of
one parent of the last change
declares a `TABLE` and that of another declares none, as where a branch that
holds the table merges one that never did, the table ahead of the change cannot
be read on that side. The scan
then compares nothing, passes, and writes one line to standard error that
names the head, the last change and each parent that declares none. Where
each parent of the last change declares a `TABLE`, it refuses, exit 2, with a
line that names the file and the head or the commit it read:

- a `LANDED` that equals the `TABLE` of no parent of the last change, with the
  rows `LANDED` lacks and the rows it holds beside them, parent by parent;
- a file that declares `TABLE` and no `LANDED`;
- a table, at the head or at a commit of the walk, declared in another form
  than `const NAME: &[Row] = &[("Family", (a, b), (c, d)), ..];` with each
  bound a decimal `u32` or `u32::MAX`, a name declared twice, and a family
  named twice. The scan reads a declaration in code alone, so the text of a
  comment or of a literal declares no table;
- an entry at the path that is no regular file, at the head or at a commit of
  the walk, by the rule the scan holds each path it reads to;
- a walk that a shallow clone ends ahead of the last change, which the whole
  history cures;
- a commit of the walk behind the head with no `TABLE` at or behind it in a
  shallow clone, since a commit outside the clone can declare one, which the
  whole history cures.

The second and the four later refusals hold whatever the parents declare.
Each of these exits before the acknowledgements are read, so no `Weakens-Test`
line clears it. A range whose head holds no commit of its own judges no table.

The deploy gate compares the declared sets of the builds at the two ends of
one transfer and of one restart (`ends_read` in
`crates/kestrike/src/failover/rollout/gate.rs`). It reads no device and no
stored record: a form that an earlier owner's build left on a cache volume or
in the store is outside the comparison, whether or not a host still reports
that build. So a commit that raises a version that a build writes to a cache
volume, in the family `Activation`, `RecordHeader`, `RecoveryBlock`,
`CheckpointUnit` or `ClockContract`, adds in the same change a read of the
forms that a volume holds, from its checkpoint slots and its suffix, and the
gate's refusal of a transfer and of a restart onto a build that does not read
one of them. The change that lets a build stop reading a `CheckpointUnit`
version, or write another one, adds in the same change the fact that a gate
can read, the slot's unit version beside the checkpoint's name in the shard
record, and the gate's rule over it. No scan holds a commit to this paragraph;
review does. Until that read stands, the stops for a person in
`docs/runbooks/failover/RB-rollback.md` and
`docs/runbooks/failover/RB-wave.md` compare the builds that attached a device
with the release's target alone, and no stop covers a handoff onto a host on
another build.

## Lane evidence and flaky tests

Reviewers and authors apply these rules to CI results;
[the review policy](../../REVIEW.md#tests-and-evidence) links here. A reviewer
who decides whether to ask for a mutation run on a kestrike change, and a
pull request that cites a mutation report, follow
[the mutation-run rules](#mutation-runs-on-kestrike-changes).

- Rust lanes are evidence only when the qualified runner ran them and the job
  summary credits each lane. Each lane writes `receipt.json` and `credit.json`
  into its `evidence-LANE-RUN-ATTEMPT` artifact (the barrier lane's
  `report.json` serves as its receipt), and the tool `verify-receipts`
  credits `verification/obligations.json` only from a completed receipt bound
  to the revision. The gate's aggregate takes the expected revision, run and
  attempt from the workflow's `github.sha`, `github.run_id` and
  `github.run_attempt`, and a lane whose receipt records another or no value
  for any of them is incomplete. It reads only the current attempt's
  artifacts, so rerunning failed jobs alone leaves the earlier passing lanes
  without a receipt in that attempt; a full rerun supplies every lane. A
  cancelled lane step records exit 143 and its receipt completes as `timeout`.
  An earlier failure stays under the flaky-test policy until its reproduction
  is cited.
- Six lanes record their own end behind their judge, which saves the receipt
  inside the lane: `rc11`, `genmc`, `verus`, `kani`, `tlc` and `quint`. A full
  run writes `exit.txt`: `0` in the script's last line, behind the closing
  checks of the lock and the checkout, or the judge's code for a refusal. The
  second set of `rc11` has a directory of its own, whose `exit.txt` its judgment
  writes ahead of those checks. A caught stop writes 143. A step or a check that fails writes `failure.txt` and
  can leave no `exit.txt`, and a lane that the system kills can leave neither. A
  Quint shard and a `genmc` run of named cases start no judge and leave no such
  end. The lane's start removes an earlier `exit.txt` ahead of its judge.
  `verify-receipts credit`, `aggregate` and `row` take a credited receipt of
  such a lane only beside an `exit.txt` of `0` and one line feed and no
  `failure.txt`. They refuse every other end, a missing `exit.txt` among them,
  as `tool-failure`, which is exit 2 in `row`; a link at either name is a fault
  of the evidence. The hosted `quint` job judges its join with no lane script,
  so a join's receipt also passes with neither file, where no shard's directory
  under `shards/` holds one: a shard's lane writes either only where it fails or
  is stopped. A scripted join writes the word `pending` to `exit.txt` ahead of
  its judge, so one that is killed behind the receipt does not end as a hosted
  one does. No digest of the receipt binds these files, which the lane writes
  behind the receipt, so a file copied from another run reads as the lane's own.
  `rust-lane.sh summary LANE` writes neither file, and `kani-compare`, which
  writes its own `exit.txt`, removes the Kani lane's report, receipt and credit
  first. Three lanes scan a build and write their own end to `end.txt`:
  `barriers` and the two tag comparisons, whose `exit.txt` is their callers'
  exit. The script's last line writes `0` there, behind the closing checks of
  the lock and the checkout, and the lane's start removes an earlier one, so a
  scan lane that is killed at any point leaves no `0` beside its report. The
  receipt of a tag comparison and the credited `report.json` of the barrier
  scan count only beside that file and no `failure.txt`, and are otherwise
  refused as `tool-failure`. The
  heading of a barrier scan or a tag comparison that ended with another exit
  than 0 reads `red`, whatever its report credits. Every
  other lane writes no such record. The `exit.txt` of the `workspace`, the
  `loom` and each other test lane is the test run's own exit, or 124 or 143 where
  a deadline or a stop ended a step; their receipt
  step runs behind the lane and binds that file, and `failure.txt` where one
  stands, by digest.
- A run counts for the commit that it ran on. Each lane of the table writes
  `commit.txt` by `commit_record`, behind the removal of an earlier run's record
  and ahead of the lane's main build. Where that record named another commit, or none
  stood, `commit_record` removes `exit.txt` and `report.json` as well: each
  receipt of these lanes binds one of the two, so an earlier run's files earn
  nothing under the new commit. `commit_check` reads the checkout again at
  its end, on the conditions that [the row judge](#the-row-judge) states. On a
  cold checkout the launcher builds the tools ahead of the record. The script
  clears `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_COMMON_DIR` and
  `GIT_OBJECT_DIRECTORY` at its start, so its reads are of the checkout it
  starts in. They sample the source at the start and at the end and hold it at
  no point between, so make a run of record in a checkout that nobody else
  uses and that holds no untracked file under `crates/`, with no edit, commit or
  checkout until its `credit` step. A lane
  whose checkout is at no one commit, with a tracked change or such a file among
  the causes, writes
  none and runs on. The `workspace`, `loom`, `long-run`, `campaigns`, search and
  ISA lanes run `cargo-config check` ahead of their first build and fail where
  an inherited variable or a Cargo configuration file names a compiler, a
  wrapper, a flag, a target, a profile or a source; the tracked
  `.cargo/config.toml` passes, and `CARGO_TARGET_DIR` is the lane's to set.
  `verify-receipts credit` and `aggregate` refuse a completed
  run as `unbound-revision` where its evidence holds no `commit.txt`, or one of
  another commit than the judged one, for every lane that a record of
  `verification/obligations.json` can name but `quint`, and for the barrier scan.

  | Lane | Where its commit stands | What reads it |
  | --- | --- | --- |
  | `workspace`, `loom` | `commit.txt`, read again ahead of the selection's judgment | the receipt binds it; `credit`, `aggregate`, `row` |
  | `tlc` | `commit.txt`, read again ahead of the judge | the judge's receipt binds it; `credit`, `aggregate`, `row` |
  | `long-run`, `campaigns`, `search`, `search-nightly`, `isa-x86-64`, `isa-aarch64`, `miri`, `sweep`, `asan` | `commit.txt`, read again ahead of the selection's judgment | `credit`, `aggregate` |
  | `qemu`, `fuzz`, `fuzz-smoke` | `commit.txt`, read again ahead of the selection's judgment for `qemu` and ahead of each worker target's count for the fuzz lanes | `credit`, `aggregate` |
  | `rc11`, `verus`, `genmc` | `commit.txt`; the receipt names `HEAD` as the judge reads it behind the run | `credit`, `aggregate` |
  | `kani` | `commit.txt`; `kani-run.json` names `HEAD` at each batch | `credit`, `aggregate`; the judge reads the run record |
  | `tag-compare-x86-64`, `tag-compare-aarch64`, `barriers` | `commit.txt`; `identity.json` names `HEAD` behind the build | `credit`, `aggregate` |
  | `quint` | no `commit.txt`; `results.json` names `HEAD` ahead of the cases, and the lane compares its sources with that commit ahead of them and behind | the judge of the lane |
  | `preflight`, `tsan`, `litmus`, `kani-compare`, `quarantine`, `plants` | `commit.txt` | no tool: these earn no credit, and a reader compares it |
  | `hardware`, `fis` | `commit.txt`; each role's receipt names its revision | `hardware-lane judge` reads the receipts |

  `toolchains`, `herdtools`, `tlctools`, `quinttools`, `kani-toolchain`,
  `plants-due` and `summary` judge no run and write none.
- The start of `workspace`, `loom`, `tlc`, `verus`, `genmc`, `kani-compare` and
  of a tag comparison lane removes the records of an earlier run in `EVIDENCE`
  that its receipt binds or its end rests on, and the other lanes their earlier
  report and `failure.txt`, `rc11` and `kani` with their receipt and `miri`
  with its controls' records. Each removal
  stands behind the word `evidence` that the next item states, which ends the
  lane with every record as it stood where a repository tracks an entry under
  `EVIDENCE` or Git gives no answer at a `.git` above it.
- A lane writes into `EVIDENCE`, by default `evidence` under the directory it
  starts in. `scripts/rust-lane.sh` anchors a relative value to that
  directory and folds the `..` steps the value starts with against the
  directory's physical path, so `EVIDENCE=../name` names a sibling of the
  checkout. It strips each trailing `/` and `/.`, so a directory named
  through a link with either ending is named as the link, and hands on every
  other component as named: a `..` step behind
  a named component, as in `EVIDENCE=sub/../name` or
  `EVIDENCE=../sub/../name`, stays in the path, and so does each `..` step
  of an absolute value. The judges, the tag comparison and the tools
  `hit-gate` and `scan-barriers` write through the `write_receipt` of
  `crates/kestrike-tools/src/hit_gate/write.rs`, which refuses a path that holds a
  `..` step and a directory that is a link; a lane whose `EVIDENCE` it
  refuses fails at its first output through that writer, after its shell
  redirects have written into the directory. Give `EVIDENCE` no `..` step
  other than the ones a relative value starts with, and a tool's own
  `--output` or `--evidence` none. The TLC lane checks its evidence directory
  and the types of its old records before cleaning up or writing evidence.
  Every lane but `rust-lane.sh toolchains` and `rust-lane.sh herdtools`
  starts the word `evidence` of the tool `lane-read`
  ([the lane's reads](tools.md#the-lanes-reads)) ahead of its first write,
  removal or open under `EVIDENCE`, and ends with exit 2 and one line,
  `<lane>: <sentence>`, at an `EVIDENCE` whose physical path stands at or
  under a repository's Git directory or common directory, at a step summary
  of the evidence directory's own that is a symbolic link, and at a tree it
  removes that holds a Git directory or a work tree's `.git`, and at an
  `EVIDENCE` under which a repository above it tracks an entry. A lane whose
  `EVIDENCE` stands below a work tree needs Git 2.31 for these reads, and
  Git 2.43 where the repository holds no commit and no index; `rust-lane.sh quint`
  ends there with exit 1 and its own line. A step ends at a symbolic link
  left at its log's name, in the place of a write through the link. A lane whose start of the word
  ends with no sentence, as where the launcher cannot build the tools, ends
  with that status and leaves `EVIDENCE` as it stands. `toolchains` and
  `herdtools` start no launcher: a job runs each ahead of the install of
  the pinned toolchain.
  Each lane that `rust-lane.sh summary` prints, less `rust-lane.sh tlc` and
  `rust-lane.sh quint`, which refuse such a path by checks and lines of
  their own,
  `rust-lane.sh kani-compare`, `rust-lane.sh barriers`, the two tag comparison lanes,
  `rust-lane.sh toolchains` and `rust-lane.sh herdtools`, which a job runs
  ahead of its lane in the same `EVIDENCE`, and `rust-lane.sh summary` with any
  word or none behind it end with exit 2 and one line on
  standard error, ahead of their cleanup, of the default summary path inside
  `EVIDENCE`, of `mkdir -p` and of every write, at an
  `EVIDENCE` that is a symbolic link or holds a `..` step; the line names the
  path as `printf %q` quotes it, and a summary's line names the word behind
  `summary` where that word holds lowercase letters, digits and hyphens
  alone. The list `SUMMARY_RECORD` of `scripts/rust-lane.sh` names those
  lanes, each with the evidence file its summary takes its credit from:
  `fuzz.json` for the two fuzz lanes and `report.json` for every other. A
  run of a listed lane unlinks that file and `failure.txt` ahead of its stop
  handler's trap, a Quint lane behind its checks and the QEMU lane behind
  its check of the provisioned inputs, each with a stop held until that
  unlink, so the summary of a run
  that was stopped prints a red heading in an `EVIDENCE` an earlier run
  filled. A run under the guard that cannot unlink them ends with exit 1 and
  one sentence, ahead of its lock digest; the QEMU lane, which unlinks them
  in its own function, ends at the error trap's line.
  The barrier scan and the tag comparison lanes, whose report the lane itself
  prints, unlink `report.json`, `receipt.json` and `failure.txt` there as
  well, with `end.txt` and an earlier run's `summary.md` where the summary is
  that file of the evidence, so an inspection that ends ahead of its report
  prints none.
  `failure.txt`, `unheld.txt` and the Miri lanes' `miri-env.txt` are
  published by `ln -LT` of a descriptor the lane holds, so `EVIDENCE` stands
  on a filesystem that supports hard links. Each is created at a staging name
  that `mktemp -u` gives, by an `O_EXCL` open under the umask 077, so each
  has the mode 0600; the lane refuses an entry that stands at the staging
  name ahead of the open, and removes the staging name only while it names
  the file the lane holds. Where the link of `unheld.txt`
  or `miri-env.txt` fails, the lane ends with that record's refusal; where
  the link of `failure.txt` fails, `fail` prints its `::error::` line, its
  create line on standard error and its summary entry, and writes no
  `failure.txt`. A `rust-lane.sh summary` whose command fails ends with that
  command's line on standard error and its exit status, and leaves
  `failure.txt` as it stands in `EVIDENCE`.
  `rust-lane.sh quint`, sharded or not,
  ends ahead of every other step at an `EVIDENCE` that is a symbolic link,
  holds a `..` step or a line feed in its name, is the checkout's top,
  stands in a repository's Git directory or common directory, holds
  a file that a repository above it tracks, holds a Git work tree (a `.git`
  entry at any depth) or holds a directory under a record's name; a
  sharded lane, `rust-lane.sh quint SHARD`, then replaces `EVIDENCE` with
  the directory's physical path for its judge, the tool `judge-quint`.
  `rust-lane.sh quint join` keeps the value the fold left. It ends ahead of
  every removal and every write at an `EVIDENCE` that holds a `..` step, is
  the checkout's top or the top of another Git work tree, stands in a
  repository's Git directory or common directory, or holds a tracked path at
  or under an entry the join removes or its judge writes, and it ends at an
  `EVIDENCE` that is a symbolic link with `failure.txt` replaced through the
  link. Until those checks pass, a `rust-lane.sh quint` of each kind keeps
  `EVIDENCE` as it stands: the lane's start makes the directory only behind
  them, a start that fails ahead of them writes its line to standard error
  and to a step summary outside `EVIDENCE`, and that start or one a signal
  ends there leaves `failure.txt` and `exit.txt` as they stand. Every other
  lane makes `EVIDENCE` at its start, behind the refusals above, and its
  `fail` and its signal handler write `failure.txt` and `exit.txt` there
  from then on. A single `rust-lane.sh quint` run or a shard also ends at an
  `EVIDENCE` that holds `shards`, a join's directory, and writes its refusal
  into `failure.txt` there.
  [The Quint guide](../../quint/README.md) states each refusal.
- A new record of `verification/obligations.json` carries a control or a
  `no_control` member stating why it has none.
  `verify-receipts admit` refuses a record with neither as
  `control-ratchet` unless it stands on `verification/control-less.json`, the
  list of records that had neither when the ratchet began; the list excuses
  the missing control and reason alone. No pull request adds an entry to the
  list. `admit` checks each entry against its record and compares no base
  list, so it admits an entry added together with a new record; the reviewer
  reports a pull request that adds an entry, a removed one restored included.
- When a test fails in CI, start reproduction on the failing commit as
  soon as the case is known. For a case of `lab-test` or `lab-doc`, use
  the workspace lab step described below. For any other doc test, run
  `cargo test --locked --doc` on the same packages with the original
  features, filters and lane settings. For other cases run
  `bash scripts/tool.sh reproduce-test`. Use a separate Cargo target
  directory. Finish the run before the next merge that touches the same
  Cargo package, with three exceptions.

  A known intermittent test that passed its recorded repeat under
  [Publishing and catching up](#publishing-and-catching-up) holds no merge.
  Its open issue holds the diagnosis, and the landing needs no
  `reproduce-test` run for that failure.

  For a batch that was [published first](#publishing-first), the steps under
  [Reverting a failed batch](#reverting-a-failed-batch) say when pushes stop
  and resume. Reproduction goes on beside them and holds no merge, except
  where those steps keep the hold. This also
  covers a case that crashed or timed out: its revert lands behind the quick
  check and takes its full gate on the published tip.

  The third exception is for an unpublished batch.
  The driver may publish an independent batch during a `reproduce-test`
  run only when the original harness reported the named case as failed.
  A lab case, doc test, crash or timeout cannot use this exception.
  All of these conditions must hold.

  - The original failure was before publication. Its complete gate record
    shows one failed case and no other failure. A gate stopped at the
    first failure cannot qualify. The driver and an independent
    reviewer identify the change in one unmerged pull request that explains
    the failure. Record the failing commit, target, case, first log, cause,
    reviewer and worker in the shared queue. Confirm that the tool started
    on that commit with the required settings.
    A queued request or a passing retry alone does not qualify.
  - Hold that pull request, revisions of it and its dependents for the
    result and the repair. The new batch excludes them and the offending
    change. Compare the test, its fixtures and its selection with the
    failing commit. All three must be unchanged.
  - A fresh full gate passes on the exact new tip. Its first run executes
    and passes the same case in the same target with the same build and
    test settings. Record that evidence for each batch that uses this
    exception. No short gate or isolated retry qualifies.

  Keep every other publication hold. Uncertain causes, intermittent failures
  without that recorded pass and incomplete records still require the result
  before the next merge that touches the package. If the case fails on a
  batch that excludes the change, or if the diagnosis proves wrong, stop
  publication and investigate. The driver collects the result even if the pull request
  closes. A lab case needs its own result line as described below. Cite
  the command, exit status and named case result for a doc test in the
  same place as the evidence below. Neither run uses `artifact.json`.

  For `reproduce-test`, collect `reproduced` or `not reproduced`. If the
  driver used the exception and the tool reports `not reproduced`, hold
  the package until the driver and reviewer recheck the cause and record
  their conclusion. A crash or watchdog expiry shows no pass or failure.
  If a run ends without its required result, hold the package until a
  rerun gives that result or the driver takes one of the two steps below.
  For either step, the driver and an independent reviewer record where
  to find both logs, why the case has no result and what caused the
  failure. Keep every other publication hold.

  - Require a passing full gate on the exact repair or revert.
  - If the change is withdrawn before publication, exclude it and its
    dependents. Require a passing full gate on the exact replacement.

  In both cases, also run and pass the affected case in its original
  lane on that tip. If the withdrawn or fully reverted change introduced
  the case, record the diff that shows both the new case and its cause
  are absent. Only then may the full pass stand without that case.

  A diagnostic run gives no landing credit.

  Start `reproduce-test` at the checkout's top. It records the tree in its working
  directory. Its record goes under `target/reproduce` there unless
  `--artifacts` names another. A start in a directory below the top ends as
  `rejected input: DIRECTORY is not the top level of its repository, TOP`
  and makes no directory. Cite the evidence on the pull request that caused
  the failure. If the driver cannot identify one, cite it on the next pull
  request that touches the package. For `reproduce-test`, include
  the run's result line and, from its `artifact.json`, each of these members
  that the record holds: the `revision` with the `dirty` mark and whether
  `untracked` is empty, the `release:` line of `toolchain.rustc`, the
  recorded `environment`, `attempts_requested`, `lane` and the executable's
  `sha256`. The tool takes that `sha256` behind its build and again behind
  its last start of the executable, which it starts by its path for both
  listings and each attempt. Where the second reading differs, the run ends
  as `rejected input` and names both digests, so a verdict of the listings
  and attempts stands beside the digest of the bytes found at that path at
  both readings. A file that another build replaced and then restored
  between the readings passes: start no other Cargo command on the run's
  Cargo target directory until the run has ended. A run that ends ahead of a step leaves that step's members out,
  as a failed build leaves out the executable's. The record names no host:
  its `host` holds the machine's architecture, the kernel's release, the
  count of processors online and the CPU model, and it spells
  `package_root`, `executable.path` and the first word of each recorded
  `command` from the tree's top where the path lies below it and by its
  last name otherwise. Cite neither the record's own path nor a value that
  names the checkout's place or a user's directory, as the result line does
  where a refusal quotes a path and as a recorded `environment` value or a
  failed probe's words can; a lane's own setting, such as
  the `SPDK_PKG_CONFIG_PATH` below, is cited as set. The result line is the
  tool's verdict: `not reproduced in N attempts` means that N attempts
  passed, and `reproduced: reproduced on attempt K` means that the case
  failed on attempt K. `crash` and `watchdog expiry` name an attempt that
  ended with no judged pass or failure or ran past its bound, and each other
  verdict says why the tool stopped; none of these shows that the case
  failed or that it passed.
  `not reproduced` covers
  single-test isolation only. A count of attempts shows how rare a failure
  the run could still miss. Ask for at least three attempts for each run in
  which the case is known to fail once: 960 for a case that fails once in 320
  runs. Where each attempt fails at that rate and independently of the others,
  fewer than one such count of attempts in 20 passes over the failure, since
  (1 - 1/n) to the power 3n is below 0.05 for each n. A failure that comes from
  the host or from how the run was started can strike many attempts of one run
  together, and no count of attempts in one run bounds it. Where a case
  run alone fails one attempt in 320 and each attempt fails independently of
  the others, the tool reads `not reproduced in 20 attempts` in 94 of 100
  such runs and `not reproduced in 1000 attempts` in 4 of 100, since
  (319/320) to the power 20 is 0.94 and to the power 1,000 is 0.04. A rate
  seen in a lane or under load does not carry over to attempts run alone:
  the commit `197704152f` of this tree reports one failure in 320 runs of a
  case under load and none in 9,600 runs of that case alone.
  `--lane` names the run and sets nothing, so the
  caller puts the lane's variables listed below into the run's environment.
  A run with the plain profile reads `not reproduced` for a case that its
  build holds and that fails under the lane's variables alone, and
  `rejected input` for a case that only a lane's cfg compiles, as
  `--cfg protocol_contract` and `--cfg loom` do; neither is evidence about
  the failure. A case that failed in the workspace lane's suite,
  `cargo test --locked --workspace`, is run with `--workspace`: the tool then
  builds the target over every package of the workspace, so the case's
  package has the features that the workspace's members ask of it, as the
  suite built it. A case that failed in a step or a lane that tests one
  package, as `cargo test -p` does, is run without the option, in the build
  of that one package. `--target` takes `lib` or an
  integration test. A case of a binary's own unit tests, which the inventory
  lists under a target such as `campaign`, `source_anchors` or
  `kestrike_bind`, is run with `--bin BIN` in the place of `--target`, with
  BIN Cargo's name of the binary, as `source-anchors` or `kestrike-bind`;
  `--target` with such a name reads `build failure: the build exited 101`.
  The tool's `--registry-key` names the target of a `--bin` run as the
  registry does, BIN with each `-` as `_`. Set the failing lane's compiler
  and environment ahead of the command:
  `RUSTUP_TOOLCHAIN` set to the `STABLE` pin in
  `.github/workflows/agent-checks.yml`; on x86-64, `SPDK_PKG_CONFIG_PATH` set
  to `/opt/spdk-v25.05.1-x86-64-v2/lib/pkgconfig`, and for a lane of the jobs
  `isa-aarch64`, `barriers` and `tag-compare-aarch64` set to
  `/opt/spdk-v25.05.1-aarch64/lib/pkgconfig`, since `build.rs` defaults
  to `/usr/local/lib/pkgconfig`; for the workspace lane,
  `CARGO_PROFILE_DEV_OPT_LEVEL=1`,
  `CARGO_PROFILE_DEV_DEBUG=line-tables-only` and
  `CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG=line-tables-only`, which the lane
  exports and which changes no code of a test binary (its other two exports,
  `CARGO_INCREMENTAL=0` and `CARGO_PROFILE_DEV_CODEGEN_UNITS=256`, leave the
  units built for the target from the workspace's own packages at the 256
  codegen units that Cargo takes without them, and raise those of every other
  package from 16), and for its protocol contract
  case also `CARGO_ENCODED_RUSTFLAGS` unset and
  `RUSTFLAGS="--cfg protocol_contract"`, with `CARGO_TARGET_DIR` set to the
  workspace target directory with `-contract` appended, as
  `scripts/rust-lane.sh` runs it; for a loom lane, `--release`
  with `RUSTFLAGS="--cfg loom"`, where `--release` makes the tool
  `reproduce-test` build at the lane's 16 codegen units and with link-time
  optimization off (`CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16` and
  `CARGO_PROFILE_RELEASE_LTO=false`) and record both in
  `artifact.json`; for the ASan lane, the `NIGHTLY` pin,
  `SPDK_PKG_CONFIG_PATH=/opt/spdk-v25.05.1-asan/lib/pkgconfig`,
  `CARGO_BUILD_TARGET=x86_64-unknown-linux-gnu`,
  `CARGO_UNSTABLE_BUILD_STD=std`, `CARGO_PROFILE_DEV_OPT_LEVEL=1`,
  `CARGO_PROFILE_DEV_DEBUG=line-tables-only`,
  `RUST_MIN_STACK=16777216`,
  `RUSTFLAGS="-Zsanitizer=address -Cforce-frame-pointers=yes"`, and
  `ASAN_OPTIONS=detect_leaks=0:allocator_may_return_null=1`, as
  `scripts/rust-lane.sh asan` sets them. The workspace lab step runs the
  `kestrike-owner` unit cases in `lab-test` and the kernel documentation
  cases in `lab-doc`. Only the lane sets the lab cfg and marker. It
  removes the step's directory and test executable at the end. Rerun
  either kind of case through the lane on the host of the failure. Read
  the result in `lab-test.txt` or `lab-doc.txt`, respectively.
  Never set the lab cfg or its marker by hand.
  `bash scripts/rust-lane.sh workspace` is the one command that reaches
  the step, and it runs the whole lane ahead of it, the builds and the
  suite among them; where a step ahead of the lab step fails, the lane
  ends there and the lab step does not run.
  Cite the command in the same place as the evidence above, with the count
  of runs, each exit status and the case's result line of each run in
  place of an `artifact.json`; a run that prints no result line for the
  case is no result.
- A change to a site that `verification/orderings/expected.json` catalogs,
  or to a test one of its rows names, reruns those rows with the `run`
  command of `bash scripts/tool.sh weaken-orderings` on an aarch64 host. The pull
  request cites the run's report: its revision, the tool pins and host,
  each result's command, exit, output digest and result, and each row's
  agreement. An `unrun` row agrees with every result: where the run decides
  it, the same change turns it into a `kill` row, or into a `survives` row with
  the reason, and the result line names under `survived` each `unrun` row of
  which a test passed under the weakened ordering. A decided row records the
  revision of the run that set it.
- A pull request that claims a bug fix under
  [Prove a bug](simulation.md#prove-a-bug) cites the receipt of its regression
  test from `bash scripts/tool.sh red-green`: the path of its `receipt.json`
  and its result line, `red-green: ID failed on BASE with "TEXT" and passed on HEAD`.
  A successful receipt records one attempt on each side. For a case that fails
  only at times, add two runs of `reproduce-test`, which runs one case in the
  checkout that it starts in. The first one starts in the base's worktree, with
  the files that the head carries over and under the same lane environment:
  `bash scripts/tool.sh reproduce-test --package P --target T --test ID --attempts N --watchdog SECONDS`,
  with the package, the target, the case and the `watchdog_seconds` of the
  receipt, and with `--release` where the receipt's `release` is true. Where the
  first failing attempt K shows the expected text, start the same command in the
  head's checkout with more than K attempts. Report both verdicts and both
  counts, a failure on the head included.
  `red-green` runs the test through the tool `reproduce-test` on the base
  with the test files carried from the head, then on the head; run it with the
  toolchain and environment that the reproduction bullet above lists for the
  lane that runs the regression test. For a scripted history, the regression
  test is the seeded test that pins it. A reviewer checks that TEXT names the
  intended failure in the base leg's attempt output. The receipt is a local
  record that the pull request cites: it credits no lane or obligation, and
  the tool `verify-receipts` does not read it. The command trusts
  `--artifacts` and each of its parents as given: a user who can write one of
  them can replace the run directory, send the runner's writes by name into
  files the starter owns, and supply the evidence the receipt digests, so name
  a directory only you control. When the command refuses
  because the test body or its `mod` line sits in the fixed production file, or
  because the base crashes as the declared defect, the pull request cites the
  `red-green refused:` line, or the `red-green rejected:` line when the fixed
  file is the only changed path, and states the red and green runs in prose.
- Every ignored test of a target that `scripts/test-inventory.json` declares
  has one row in `scripts/test-registry.json` with a class
  and a cause that repeats the source attribute's text;
  a row for a test below a [wrapped](#test-wraps) module takes the wrap out;
  `bash scripts/tool.sh select-tests check` checks the match and the registry's
  `baseline` revision. The driver and the check of `campaign-perf/bench/`
  are packages outside the workspace and the inventory, and the selector
  refuses a row for a target the inventory does not declare: an ignored
  case of theirs states its cause in its attribute, and the commit that
  ignores it carries the `Weakens-Test` line of
  [the pre-push checks](#pre-push-checks). A flaky ignore needs a reviewed tracker ticket, an
  expiry at most 90 days from the row's date, the reproducer recipe, and the
  first-failure reference. Its row has the class `flaky-quarantine` and
  the five members `ticket`, `date`, `expiry`, `recipe` and `first_failure`,
  each a nonempty string, with `date` and `expiry` written `YYYY-MM-DD` and
  the expiry at most 90 days after the date. Its cause starts with the bytes
  `flaky` and repeats in the source attribute, as every row's cause does. The
  rule on the cause is a byte prefix: `flakyish` passes and `Flaky` fails. The
  selector refuses a cause outside the rule, in `check` and in each command
  that loads the registry, with
  `registry row <id> is flaky-quarantine but its cause states no flakiness`,
  which means that the cause does not start with `flaky`. A
  case of the target `kestrike` with an `ordinary` row takes
  a second row of the cfg `miri` with the same class and cause, since the
  Miri build keeps the plain ignore. The second row is a quarantine row of
  its own: it holds the five members too, and each of the two rows has its
  gaps judged apart. The row's `ticket` member names the
  work that owns
  the flaky test by what it delivers, in lowercase words joined by hyphens,
  and holds no tracker number or link; the pull request names the ticket.
  Review holds the row to that form and the pull request to that citation;
  the validator checks neither. The recipe opens with
  `bash scripts/tool.sh reproduce-test`, optionally behind exactly the
  quarantine lane's three words
  `RUSTUP_TOOLCHAIN=<STABLE> CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only`,
  with `<STABLE>` the pin of `.github/workflows/agent-checks.yml`; renewal is
  a reviewed registry edit whose pull request cites the
  still-open ticket. The validator reports a row lacking these, or expired, as
  a `policy gap`, and checks of the recipe only that its text is nonempty;
  report a gap without blocking the pull request.
  [The test selector](tools.md#the-test-selector) states the gap lines that
  `select-tests check` and a lane's `listing` or `run` write, and their
  exits. The quarantine lane checks
  the recipe's opening words, its target and its id, and a recipe it cannot
  use turns the lane red. The lane runs a case through its `ordinary` row
  alone. For a quarantine row of another cfg whose target and id an `ordinary`
  quarantine row holds, as the `miri` row above, its summary line
  `` - `<id>` (<cfg>): reproduced through its ordinary row `` means that the
  lane starts no run for that row, and is no verdict of a run. The nightly
  quarantine job over that registry is the one repeat path for an ignored
  test.
- A `workspace` record of the catalog cites tests of the kernel crate and tests
  that a `required` list of another crate's entry of
  `scripts/test-inventory.json` names. A test of the second kind belongs to the
  crate and target that list it, and the kernel crate's library stays the one
  holder of the `workspace` job. The rule serves that job alone: the holder of
  another job takes each test its records cite, a record of another job is
  judged by the holders of the declaration that no other crate's list changes,
  and a record of the `miri` or `sweep` lane, which run the kernel's library,
  from that library's file, as that lane's build under Miri compiles it; an
  entry of the inventory that names another crate for such a lane is refused.
  The declared inventory keeps the test out of the library's list, and the
  workspace lane's listing judgment requires it in the listing of its own
  target. `verify-receipts admit` attributes it to the one pair of crate and
  target whose list holds it, resolves it there and reads its control's
  violation text there, from the one root of that target by the crate's
  manifest, read as TOML from the target's own table: `tests/<target>.rs` and
  the modules below it for an integration target that the manifest builds at
  that file (a `[[test]]` table of its name with that path or with none, or
  automatic discovery left on, and that file standing with no
  `tests/<target>/main.rs` beside it), `src/lib.rs` for its library, where that
  file stands and the manifest names and roots the library by Cargo's default,
  and for a target whose table names that file, `src/main.rs` for a target at
  that file and for the library's name of a package that Cargo builds as one
  binary from `src/main.rs` alone (no `src/lib.rs`, no `[lib]` or `[[bin]]`
  table, binary discovery on), and the file itself for a target whose table
  names another file directly in `src`. A target is rooted where exactly one
  candidate under its name, with `_` for each `-`, is eligible and unclaimed.
  An `[[example]]` or a `[[bench]]` table of that name that sets `test = true`
  is a candidate for a command that names no kind, and no reader takes a root
  from it. A test listed for a target that the manifest does not build, roots
  at any other path (`tests/<target>/main.rs` among them) or declares in a form
  the reader takes no root from is refused as `nonexistent-test` with that
  reason, also for a holder's target; no other root is resolved. `admit` reads
  each cited test of a Rust target, the kernel library's among them, by a
  strict lookup, and no walk over a package's roots and no search among the
  crates decides an admission. A strict lookup reads one target through one
  selected root. It holds a closed list of forms that it reads as the build
  reads them, and it refuses a form outside the list: a file or a module on the
  way that it cannot read ends the admission with a fault that names the file,
  and a declaration it cannot read refuses the cited name. It takes no
  neighbouring file, no other spelling and no other declaration in its place.
  Each segment of the id is a Rust identifier in libtest's spelling, a module
  and a function count at their module's outer depth and not inside a macro's
  definition or a function's body, a function owns one whole run of direct
  attributes, and the test with every module on its way is one that a single
  build of the lane's tables compiles, on x86-64 or on aarch64: a condition
  those tables give no answer for is refused and never taken as true. A record
  of a lane whose command compiles one build (`miri`, `sweep`, `loom`, `kani`,
  `asan`, `qemu`, a qualified lane) is read for that build alone: the lane's
  mode on the architecture of its job's runner or, for a qualified lane whose
  entry names an `arch`, on that one. A source that holds a carriage return
  with no line feed behind it ends the admission with a fault. So does a
  sibling file that a root includes, at a scope the build compiles, and that
  the reader cannot read, or that ends in a line comment with no line feed
  behind it. `admit` refuses, as `nonexistent-test`, a cited name with no
  `#[test]` function in that target and a name that no required list holds, and
  as `missing-violation` a control whose violation text that function's
  attributes and body do not hold, read with each comment blank; a function
  whose body holds a statement under a `cfg` gives a control no text. A cited
  id that such a target lists beside a second required target, of any crate, is
  refused by the declaration, so by `select-tests check` and by `admit`, and so
  is a test that two required targets outside the kernel crate both list, cited
  or not. The attribution takes an explicit list alone: no prefix of a name and
  no search of the crates places a test, so an id that another crate's list
  names is that crate's test also where the kernel crate holds a test of the
  same id. A cited test that the registry ignores is refused as
  `ignored-required-test`, as a test of the kernel crate is, and the `unbuilt`
  modules of its own target tell the architectures it runs on. A cited test
  that a required target of the kernel crate lists and no holder answers for,
  for a record of any job outside those two lanes, is asked of that target's
  own root in the same strict way: `net_unit`, `failover_unit`, `storage_unit`
  and `cell_unit` at their files directly in `src`, `soak_cli` at
  `tests/soak_cli.rs`. A cited id of a required target that runs its own
  harness, `sim_worker`, is no path of a function: `admit` asks the table of
  cases in that target's root for an entry of that string and refuses an id the
  table does not hold; the table counts where the lane's build compiles it and
  the target's `main` passes it, as a whole argument, to a function that the
  target's root declares and the build compiles, in a body that binds no name
  of that call, and a control on such a case is refused, since no reader binds
  a case to the function that runs it. A record of a lane with an entry of its
  own is read in the place that entry gives, ahead of every holder and
  committed list and for that lane's build: the crate and target of a qualified
  lane, the target whose `asan` list holds the test, the library of the crate
  that declares a `loom` module's target, and the kernel's library for `qemu`.
  The target is rooted among the targets of the kind the lane's command builds,
  `--lib` or `--test`. Where the entry gives no place, or names another crate
  or target than its command runs, the citation is refused. A cited name of a
  checker's job that nothing places is a case of the checker's declaration. For
  the tools crate, a unit test of its library `kestrike_tools` and a case of
  its test executable `tools` are such tests once a list names them; the
  readers of sources find a tool's module and a case by the build script's
  rule, which [Rules held twice](tools.md#rules-held-twice) states. The
  inventory's entry of the tools crate holds a `required` list for each of its
  two targets, and a change that adds a record over a check of that crate adds
  the test's name to its target's list with the record and its control. The
  entry of 2026-12-15 under "Judges and receipts" of `docs/DECISIONS.md`
  states the rule with its reason.
- The selection judge asks a host of either architecture for the same rows:
  x86-64, the architecture of the workflow's runners, and aarch64, which
  the production build targets. A control the ordinary cfg requires, one that
  `scripts/test-inventory.json` lists for a target or a `workspace` record
  of the catalog cites, compiles in the lane's test build on both, and a
  host's listing that omits one is refused on both. A test of code both
  compile, behind an entry that differs by architecture, compiles on both
  and answers each entry in its own form, as the entropy script answers
  `libc::getrandom` and the aarch64 `svc`. A control of code that one
  architecture alone compiles is the exception, and the inventory names
  it: the target's witnesses declare its module under `unbuilt` for the
  other architecture. The tool `select-tests` with `--arch ARCH` then
  asks an ARCH listing for no control of that module, no runnable test
  of a required module at or below it and no ignored test of the registry
  under it, and refuses one that holds a test of it. It refuses a
  declaration under which no cited test of a record of the target's
  catalog job is a runnable control of that architecture, each being under
  the declared modules or ignored by the registry, since nothing would
  hold that record there; a
  record whose every test one architecture alone compiles is a record of
  that architecture's `isa` lane, whose inventory entry names its `arch`.
  The lanes and the receipts pass no `--arch` and require every control,
  so the workspace lane refuses on an architecture a module is declared
  unbuilt for, and only a command that names `--arch` judges a listing
  there. The inventory declares no module unbuilt.
  The cases of `crates/kestrike-tools/src/selector/lane_build_tests.rs`,
  `each_lane_architecture_lists_every_required_control` with the cases of
  the listing reader in
  `crates/kestrike-tools/src/verify_receipts/lane_tests.rs`, hold the
  declarations to the sources: for each libtest target
  whose witnesses the inventory declares, the first
  reads the `cfg` attributes on the way to each required control and each
  test the registry ignores for that target, on each `mod` declaration
  above it, in each module scope's inner attributes and on the test,
  builds the listing each architecture's build compiles and has the
  judge credit it under `--arch`. For a required module that listing
  names a `#[test]` fn the sources declare at or below the module and the
  build compiles, and no name where they hold none. A module declared
  unbuilt is borne out by a `cfg` on the way to the module, which keeps
  every test under it from the build. Where the build compiles the module,
  the listing names such a fn under it and the judge refuses the listing
  for it, and where the reader finds none the case fails, since it cannot
  tell that from tests a macro declares. A `cfg` that excludes an architecture
  with no declaration, and a declaration the sources do not bear out, each
  fail that case. Those targets are a crate's library and its
  `tests/*.rs` roots. It refuses a `cfg` option it holds no value for and
  a `cfg_attr` that applies a `cfg`. It does not read the case table of a
  custom-harness target such as `sim_worker`, an ignored test of a target
  that declares no witnesses, such as `campaign_supervisor`, a `cfg` a
  macro applies, or a test a macro declares, as `include!` does; for those
  the lane's listing judgment on each host is the check. It does read the two
  module lists that the tools crate's build script generates and
  `src/tools/mod.rs` and `tests/tools.rs` of that crate include, by the
  script's own rule, and the case
  `each_lane_architecture_lists_the_controls_of_a_required_list_on_each_tools_target`
  of `crates/kestrike-tools/src/verify_receipts/lane_listings_tests.rs` holds a
  required list on each of the tools crate's two targets, built in the case, to
  the checkout's sources. The values it
  holds for `target_os`, `target_pointer_width` and `target_has_atomic` on
  each architecture are compared with those `rustc --print cfg` prints for
  that architecture's Linux target by
  `the_lane_values_are_the_ones_rustc_prints_for_each_architecture`.
  The case `the_readers_read_each_module_file_of_the_checkout_as_a_parser_does`
  of `crates/kestrike-tools/src/verify_receipts/parsed_tree_tests.rs` holds
  the listing reader, and the regression reader's rule for a `#[test]` fn,
  to a `syn` walk of every module file that those targets and the tools
  crate's library reach. It asks the listing reader for each module and
  each `#[test]` fn the walk finds, on both architectures, and for each
  `fn` and `mod` name of the reader's own index, and it compares the
  `#[test]` fns of each scope with the ones the regression reader takes.
  A declaration in a form outside the readers' lists fails the case with
  its file, its line and its source lines: write the declaration in a form
  the readers take, or add the form to the reader with a case of its own.
  A name under a `cfg` option that the lane's tables hold no value for
  passes where the case's list `REFUSED` names the option. The case reads
  no module and no test that a macro's expansion declares, but for a
  `#[test]` fn written in a macro's input, which it asks of the regression
  reader alone.
- The format check that `REVIEW.md` states protects the read-only review
  that a reviewer with a shell runs in a pull request's checkout on the
  reviewer's own host: it starts rustfmt through `rustup run` and the
  `STABLE` pin of `.github/workflows/agent-checks.yml`, so a toolchain file
  of that checkout does not choose the program. The hosted review runs its
  workflow's own format step and has no shell. Take the command from the
  `REVIEW.md` of the base branch, not from the pull request's. The
  checkout's `rustfmt.toml` still configures the formatter. The claim holds
  where the reviewer's path names absolute directories outside the checkout
  and rustup's home lies outside it: a path entry that is relative or lies
  inside the checkout lets the checkout choose each program of the command,
  and no word of the command cures that. A check that did not run prints a
  line that opens `xargs: rustup:` where `rustup` is missing, and rustup's
  `error:` line that the toolchain or its rustfmt `is not installed` where
  the pinned toolchain or its rustfmt is missing; a mismatch prints a
  `Diff in` header. Those lines tell the two apart on every host. The
  statuses are those of GNU `xargs` with rustup 1.29.4: 127 where `rustup`
  is missing, and 123 both where the pinned toolchain or its rustfmt is
  missing and for a mismatch. Report a check that did not run as not run:
  start no bare `rustfmt` in its place and install nothing during the
  review. The entry of 2026-12-24 under "Guidance" in `docs/DECISIONS.md`
  gives the reason and names the one host shape in which the command starts
  a plain `rustfmt` of the host.

### Intake

`verification/intake/` holds one JSON row per file for each escape, incident,
contract change and disagreement, and `exclusions/` holds one file per
exclusion. `bash scripts/tool.sh verify-receipts admit` refuses a malformed row
under the code `intake` and prints the open escapes, disagreements and
exclusions. A row's `id` is its file name and its `kind` is `escape`,
`incident`, `contract-change` or `disagreement`.

- An escape holds `class` (`safety bug` or `correctness bug`), `property`
  (nonblank `text` and `pointer`, and a `place`: `obligation`, `rule`,
  `spec`, `documentation`, `model` or `pull-request`), `site` and `fix`.
  The pointer of a `pull-request` place names the merged change by what it
  delivers, in lowercase words joined by hyphens, and holds no number or
  link; review reads that form, and `admit` resolves no such pointer.
  `admit` resolves three places: an `obligation` pointer is a record id of
  `verification/obligations.json`, a `rule` property's `text` is a rule text
  (a string literal of an array that `scoped` in `narrate/rules.rs` lists),
  and a `model` property names its file in `model` (a `.tla` file directly
  under `tla/` or a `.qnt` file directly under `quint/`) and in `pointer` a
  property the model's runner checks in a case that passes on the committed
  text. A `spec`, `documentation` or `pull-request` pointer is checked by
  review.
- `site` holds `path`, relative to the checkout, and `function`: each
  function of `site.path` the defect lies in, written `Type::method` for a
  method. A second site in another file goes in `note` with its own path, and
  a planted control's row names its control. While `fix` is
  `not-delivered`, `site.path` names a file of the repository.
- `fix` holds `state`, `merged` or `not-delivered`, and optionally
  `fix.regression`: a `path`, a Rust file
  under the `src/` or `tests/` of a crate (a directory of `crates/` that
  holds its `Cargo.toml`), and a nonempty `tests` list of test IDs without
  repeats. Each ID is the path cargo prints: its modules follow the `mod`
  declarations from the crate root (or the integration test's root) to
  that file, and its last name is a `#[test]` fn there outside comments.
  A [wrapped](#test-wraps) declaration on that way comes out in the same change:
  for a test below one, `admit` says `declares no #[test] fn`.
  Some test build meets every `cfg` on one way to the test together: the
  inner attributes that open each module from the root on, the attributes
  of each `mod` item passed and the test's own, weighed over a free choice
  of the options and key-value pairs they name, with `test` set and one
  value at most of `panic`, `target_abi`, `target_arch`, `target_endian`,
  `target_env`, `target_os`, `target_pointer_width` and `target_vendor`. A
  way starts at any root of the target. `admit` refuses an ID where a
  predicate on its way fails its own reader, wherever the attribute
  stands and also beside a declaration of the test that a build meets. It
  reads for that the declarations of the test and the `mod` items of each
  name on the way, those under `#[cfg(any())]` or `#[cfg(false)]` among
  them. rustc refuses the file for a fault of its lexer anywhere, as a
  delimiter that does not match, and for a malformed predicate that it
  evaluates; behind a `cfg` that is false it reads no predicate, so there
  the refusal is `admit`'s own rule and stricter than the compiler. A
  predicate elsewhere in a file is left to the build. It
  refuses a predicate that nests deeper than 64 parentheses and a way with
  more than 16 names to choose among where no build meets another way. It
  weighs no `cfg` inside a `cfg_attr`, no `cfg` other than `cfg(any())` and
  `cfg(false)` on an `include!` call, no feature against a manifest, no
  option against a target and no macro that drops a test, so review checks
  those.
  `admit` reads the sources and runs no test. It takes a crate's roots from
  its files (`src/lib.rs`, `src/main.rs` and the roots under `tests/`) and
  reads nothing of the manifest beyond its presence, so review checks that
  the cited file belongs to a target cargo builds with its test harness. A
  target's `path`, `test = false`, `harness = false` or `required-features`,
  or a package's `autolib`, `autobins` or `autotests` set to `false`, can
  take a file out of those targets.
- A `pair` names the record of the same defect. A `cause` (`workload`,
  `environment`, `ordering` or `property`) comes with its nonblank
  `evidence` keys (`steps` and `sweep`, `gap` and `standing_check`,
  `constraint` and `sweep`, `unjudged` and `sweep`; `standing_check` names
  the library regression or says none; a `sweep` names its archive by the
  build digest, 64 lowercase hexadecimal characters), and then `catch` or
  `exclusion`. `catch` holds `history`, a quoted history name (the first
  literal of a history constructor in an array that `every` or `scenarios`
  of `histories.rs` chains), `rule`, a rule text, and a nonempty `tally`
  object of the run on the unfixed build, which the fix's pull request
  replaces with the run on the fixed code: its `build` is that run's archive
  digest, and it holds, at any depth, a `missed` count and a `runs` count.
  Every `missed` is 0, and every `runs` is a positive integer or the text
  `first..last` of two run numbers, the last no smaller. The catch of an
  escape fixed before its history existed names the history that passes on
  the fixed code in `history`, the planted control in `control`, a quoted
  history name as `history` is, and in `rule` the text the control ends in;
  its `tally` holds the history's tally under `history` and one for each
  control in the list `controls`, each an object with its history's `name`
  and its own `runs` and `missed`. `admit` checks the two names and the rule
  text, refuses a `control` that repeats `history` and a tally that lacks
  the entry named for `history` or for `control`, and leaves each ending and
  the run behind each tally to review. A defect with a further site
  holds each further history in the list `catch.also`: an object with
  `history`, a quoted history name that no other history of the catch
  repeats, the `site` it fails through, and a `tally` under the same rules;
  the catch then names its own `site`. Each of them fails `catch.rule`.
  `admit` reads no history's declared ending, so review checks each one:
  `catch.control` and each history of `catch.also` declare the rule's
  violation, and `catch.history` declares it in a catch without a `control`
  and passes in a catch with one. A row with neither
  `catch` nor `exclusion` stays open. A planted control that a sweep misses
  is an escape row whose `site` names the control, with `fix`
  `not-delivered`.
- An exclusion file `exclusions/<id>.json` holds `id`, `reason` and
  `covers`, the ids of the escape rows it excludes, each once; each of those
  rows names the file's id, without `.json`, in its `exclusion`. `approval`
  stays absent until a reviewer of another model family than the author's
  approves, and is then the citation of that approval. `admit` checks that the
  citation is nonblank text and leaves its authenticity to review.
- An incident or contract change holds `property_action`: `action` `added`
  with a `place` (`obligation`, `rule` or `model`, with `model` a file under
  `tla/` or `quint/`) and the `reference` there that states the property, or
  `action` `none` with a `reason`. A contract change also holds `changed`, a
  nonblank text that states what changed, and `admit` refuses one without it
  under the code `intake`. A contract change's `id` names the record
  it changes after `contract-change-`, with an ordinal or a few words behind
  the name where that record has an earlier row; a row that changes several
  records names what the change does. The `id` holds no tracker number.
  A disagreement holds two distinct
  `sources`, and once the lead of the ticket decides, behind one read by a
  reviewer of another model family, `holds` (that decision with its reason) with
  `corrected`, which reads `true` once the other text is corrected. An open
  disagreement holds neither.
- An intake row's `evidence` supports its `cause` with a run or a file a
  reviewer can read: the root and the profiles swept on the unfixed build, or
  the path and the command that show the gap. A cause without that evidence
  is unverified; report it as unverified.
- A pull request that fixes an escape, changing the code its row's `site`
  names, sets that row's `fix` (state `merged` and its regression) and, where the row holds `catch`, replaces `catch.tally`, and
  each tally under `catch.also`, with the tally of the run on the fixed code.
  Every `missed` count is 0 there as
  well: a history that still expects its violation and passes on the fixed
  code counts as missed. A reviewer reports such a pull request that leaves
  the row unchanged.
- A pull request is a contract change when it changes an `invariant` of
  `verification/obligations.json`, a rule text of
  `crates/kestrike/src/net/world_tests/narrate/rules.rs`, a model under
  `tla/` or `quint/`, or an item a row of `verification/models/links.json`
  cites. It adds its `contract-change` row with `property_action`: `added`
  with the place and the reference that states the new contract, or `none`
  with the reason. The row states what changed in `changed` and names each
  record whose `invariant` the pull request changes: the record's id is the
  `reference` of the row's `property_action`, or stands whole in `changed`,
  with no letter, digit or `-` beside it.
- `bash scripts/tool.sh verify-receipts admit --base REF` holds that rule for a
  changed `invariant`. It compares each record's `invariant` with the text at
  the merge base of REF and `HEAD` and refuses, under the code
  `contract-change`, a changed one that no `contract-change` row absent from
  the merge base names; the refusal names the record. A row names a record
  only where its `changed` is a nonblank text, whether the record's id is
  its `reference` or stands in `changed`, and only where `admit` refuses
  nothing of the row under `intake`: the comparison takes the rows of the
  register's one read that the register's judgment passed. A record the merge base
  lacks is new and needs no row, and a change made only on the side of REF is
  none of the pull request's. The comparison holds each record to the
  catalog's shape rule before it reads the record's `id` or `invariant`. A
  record of the tree that fails the rule is refused under `malformed-record`
  with the rule's sentence, beside the same refusal of the catalog's own
  judgment, and its `invariant` is compared with no earlier text. A merge
  base whose catalog holds such a record ends the command as a crash,
  `unreadable verification/obligations.json at <commit>: record <name>: <sentence>`,
  where the name is the record's `id` as Python's `repr` writes it,
  `'unit-one'` for the text `unit-one`, `None` for a map without one, or its
  place in the list, counted from 0, for an item that is no map. A
  `records` map or text holds no record: each of its keys or code points is
  an item the rule fails. The tree's judgment refuses each one under
  `malformed-record` by its place, and a merge base with one ends as that
  crash for `record 0`; an empty map, an empty text and an empty list hold
  no item. The rule reads the base's records under the base's own fuzz
  lanes, the qualified lanes without a `target` in
  `scripts/test-inventory.json` at the merge base, so a change that retires
  or renames a fuzz lane leaves its base readable. A merge base that holds
  the catalog and no inventory names no fuzz lane, and one whose inventory
  cannot be read as strict JSON ends the command as the crash
  `unreadable scripts/test-inventory.json at <commit>: <reason>`. A merge
  base that holds no catalog has no record to compare, and its inventory
  is not read. The
  base's read takes each of the two files from a regular file of the merge
  base's tree, as the one blob its path names: a symbolic link or another
  entry at either path, a path the tree lists twice or under another object
  than `git rev-parse <commit>:<path>` names, a listed object that is no
  blob, and a file
  the tree lists with more than 1,073,741,824 bytes, end the command as
  `unreadable <file> at <commit>: <reason>` with no read of the file.
  `admit` reads the tree's own inventory through the selector's bounded
  reader and the same strict parse,
  so an inventory that repeats a member ends `admit` as the crash
  `unreadable <path>: repeats the member <name>`. The
  pre-push tool names the base, the pushed
  tip's merge base with `origin/main`, as
  [the pre-push checks](#pre-push-checks) state. A call that names no base
  compares no earlier text and says so. The `Obligation catalog admission`
  step of CI names the base the `Weakened-test scan` step names: on a pull
  request `HEAD^1`, the first parent of the test merge, so the step refuses
  what the pull request changes and nothing `main` changed; on a push the
  commit the push started from; on the schedule and a manual run
  `origin/main`. `admit` compares no rule text, model or cited item with a
  base: a reviewer reports one of those changed without its row.
- `bash scripts/tool.sh verify-receipts admit --base REF` also holds the two
  operator contracts, `crates/kestrike/src/failover/report/contract.json` and
  `crates/kestrike/src/failover/report/status_contract.json`, to their numbers.
  It refuses, under the code `contract-schema`, a contract whose labels, first
  codes or wire rows differ from the merge base's while its `schema` is no
  number above the merge base's. The refusal names the file, both numbers and
  each differing row with its place in its table. A change of a sentence alone
  passes, and so does a contract that the merge base lacks. The `order` and the
  `encodings` of `wire` are sentences: an encoding that changes needs a new
  number as well, and no check reads it against the base. The pre-push hook
  starts no admission for a change to one of the two files alone, so run the
  command with `--base origin/main` after such a change.

## Mutation runs on kestrike changes

The author of a kestrike change who cites a mutation report, and any
reviewer of a kestrike change, apply these rules. One command lists the
mutants `cargo-mutants` generates for the lines a commit range adds or changes
under `crates/kestrike/src`, runs the crate's unit tests against each mutant in
a temporary worktree of the head commit, and writes
`target/mutants/<run id>/report.json`:

```sh
bash scripts/tool.sh mutants-diff --base BASE --head HEAD
```

Omit `--base` to compare the head with its merge base with
`refs/remotes/origin/main`. Where that ref is missing, pass the branch point as
`--base`. A base that you name is compared directly with the head, so where it
moved on behind the branch point, a line that the branch never edited can come
into scope.

It prints the result line, then one `missed:` line per survivor (missed
mutant):

```text
mutants: HEAD against BASE on aarch64: N listed, C caught, M missed, T timeout, U unviable; complete
```

HEAD and BASE there are the first 12 characters of the two commit ids;
`report.json` holds the full ids.

`complete` speaks of the listed mutants alone. A pull request names each changed
file under `crates/kestrike/src` that holds no listed mutant.

A mutant build that runs out of memory or disk can read `unviable`. The mutant's
tests did not run. Read its build log: tell a diagnostic that the mutation caused
from a resource failure, and say so where the log does not establish the cause.

`bash scripts/tool.sh mutants-diff --help` states the runner's options, the report
fields and the exit codes.
The run needs a native aarch64 Linux host whose CPU reports every feature the
`isa-aarch64` entry of `scripts/test-inventory.json` declares, so the library
tests run the aarch64 kernels. The host also needs the `STABLE` toolchain of
`.github/workflows/agent-checks.yml`, the native SPDK install at the build
script's default path, `cargo-mutants` at the pin in `.cargo/mutants.toml` and
a disk-backed `target/`. The run builds for the host target. The result line
names the host's architecture and checks neither the CPU features nor the
build target.

On 2026-12-26, on an r8gb.8xlarge host (32 vCPUs, Graviton4) with nothing
beside the run, one run of `--shard 0/16` over the range from `7c218666b8b9`
to `05235c6d71c8` took 57 minutes for 6 mutants of one file,
`failover/zone_loop/actuate.rs`: a 303-second baseline build and a 687-second
test pass, then 76 to 149 seconds of rebuild and 246 to 320 seconds of tests
per mutant. All six were caught in `failover_unit`, behind the passes of the
library's target (122 seconds) and of `cell_unit` (123 seconds). A missed
mutant runs the whole pass, of which `net_unit` took 360 seconds. The tool
derived a test timeout of 3,435 seconds from the baseline, five times its
test pass, so a mutant that hangs costs 57 minutes.
Rebuild time depends on the file a mutant changes. As a planning figure from
this run, a caught mutant takes 5 to 8 minutes and a missed one 13 to 14, so
the default limit of 40 mutants takes 4 to 10 hours behind the baseline's 17
minutes, plus the cost of each timeout. The build directory held 37 GB on
disk after the run; plan for 40 GB. These figures grow with the crate's unit
tests: the run of 2026-11-20 on a 16-vCPU host of the same family read an
11-second test pass and 7 GB.

A first run with `--tests=ARGS` on the changed module's cases is a triage run, and
the run a pull request cites is the default one, also where the narrower run
caught every listed mutant. For triage pass
`--tests='--test TARGET -- --skip bind:: --skip native:: --skip soak:: --skip soak_tests::'`,
with `failover_unit` for `failover/` or `host/`, `net_unit` for `net/` and
`storage_unit` for `storage/` in the place of `TARGET`.

The run is optional. A reviewer asks for one when a change claims new test
coverage or edits a guard. No check enforces the rules below, and the report
credits no lane or obligation and gates nothing. A mutant is caught when some
selected test failed or its process died. That is a signal about the suite as a
whole, so a report supports no oracle-strength claim and no kill-rate claim.

A pull request that cites a report gives its `report.json` path and its result
line, which reads `on aarch64` and ends `complete`. A report that lists no
mutant prints `mutants: 0 listed` in place of the result line; the pull
request cites that line and the report's `base` and `head` commit ids,
`machine` (`aarch64`), `shard` (K and N, or `null` for an unsharded run),
`diff_files` and `complete` (`true`). Such a report holds no survivor and
shows that no test ran. `diff_files` is the count of files that the range's
patch names under `crates/kestrike/src`, and the run states that count on
standard error behind the line. Five cases print the line:

1. the range changes no file under `crates/kestrike/src`: the count is 0;
2. the base and the head are one commit: the count is 0;
3. the change stands in the working tree and in no commit: the run judges
   the head commit, so the count is that of the committed range. Where the
   head is the checkout's `HEAD` and the working tree differs from it under
   `crates/kestrike/src`, the run says so on standard error at its start;
4. every changed file is one that `.cargo/mutants.toml` leaves out: the count
   is above 0. Its `exclude_globs` name the test, oracle and simulation
   files, the modules `bind`, `native`, `soak`, `storage/device/spdk` and
   `bin`, and the files compiled only under a gate, each with its reason
   there;
5. the changed lines hold no code the tool mutates: the count is above 0.

A count of 0 is case 1, 2 or 3, and the line at the start names case 3. The
tool does not tell case 4 from case 5, or either from a shard whose slice is
empty: for a count above 0, read the changed files against `exclude_globs`.
A report of case 4 shows that the run's scope leaves the change out and
nothing about the change's tests, so a pull request that cites one names the
excluded module. The pull request gives each survivor exactly one
class, with what the class cites, and lists each timeout, which `report.json`
records with `"outcome": "timeout"`, without a class:

| Class | What the pull request cites |
| --- | --- |
| `gap` | A test added in the same pull request, or a ticket |
| `equivalent` | The reason no observable behavior changes. The reason names the inputs the code supports and the precondition that keeps behavior equal. A search that found no distinguishing test is a `gap` with a ticket |
| `covered` | The named check that fails on the mutant, with the run that showed it, or the Verus inventory item that states it in the form the three existing `equivalent mutant, covered by the verified <name>:` items use |
| `out of scope` | An exclusion added to `.cargo/mutants.toml` with its reason, or, for code the aarch64 production build does not compile, the `cfg` predicate that gates it, such as the `test` predicate of an inline test module whose helper the tool mutated |

- A survivor is an observation about the tests. Before anyone calls one a
  cache bug, classify it under [the simulation rules](simulation.md#classify-every-result).
- Every class is stated for aarch64. An `equivalent` reason holds on aarch64,
  which is weakly ordered: a mutant that removes a barrier changes the
  generated code, so its class is `gap` or `covered`. A mutant that removes
  only a barrier passes the crate's unit tests and reads as missed.
- The `barriers` lane's fence scan checks each site that
  `verification/barriers/expected.json` declares for a sufficient DMB in the
  site's linked function extent. Where a site's declaration states a count
  as `least`, the scan requires that many sufficient DMB words in the extent;
  for every other site it requires one. It checks no barrier's
  placement: the scan reads an extent's words in address order and the set of
  its call targets, and follows no branch. A count therefore passes where one
  arm of the compiled code holds that many barriers and another arm holds
  fewer, and it does not show that a barrier stands between two reads of the
  extent on each path; that order rests on review of the source and of the
  emitted code. A barrier mutant outside the declared sites is a `gap`. The
  `barriers` job scans only the unmutated head when it runs, so an author who
  classes a barrier survivor `covered` runs `scripts/rust-lane.sh barriers`
  twice on the aarch64 host, one run after the other, so that neither
  waits for the host's processors inside its deadlines. Each worktree has a
  target directory of its own. The environment holds the workflow-level `env` values
  of `.github/workflows/agent-checks.yml` and the `barriers` job's
  `SPDK_PKG_CONFIG_PATH`, with `EVIDENCE` unset. The job's
  `SPDK_PKG_CONFIG_PATH` names the install at `/opt/spdk-v25.05.1-aarch64`,
  so the host holds that install as well, made as
  [Runner capacity and isolation](#runner-capacity-and-isolation) states,
  beside the install at the build script's default path that the list of the
  host's needs above names. One run is in a temporary
  worktree of the head commit, where the run passes, and the other in a second
  temporary worktree of the head where `patch -p0` at the top level applied
  the mutant's `diff` from the run directory's `list.json`. With `EVIDENCE`
  unset each run writes the `evidence/` directory of its own worktree, which
  stays until the pull request cites it. The pull request cites both
  runs' `report.json` files, whose `sha256` values differ; equal values show
  the mutated run scanned an earlier build and settle nothing. The survivor is
  `covered` only when the
  mutated run's scan gives the verdict `fail` to a declared site; since the
  unmutated run passed every site, the mutant caused that verdict. A mutated
  run that passes makes the survivor a `gap`; a failure before the scan or a
  `refused` verdict settles nothing.
- The report flags a file whose viable mutants were all missed. Each survivor
  in it takes its class from the table; a file compiled only under a gate
  takes one exclusion with its reason.
- A triage rerun replaces the test selection with `--tests=ARGS`, for example
  `--tests="--test sim_worker"`, and uses Miri only under the conditions
  `AGENTS.md` gives for a Miri run.
- A pull request that cites sharded runs (`--shard K/N`) cites all N reports,
  one for each K from 0 to N-1, the tool's shard index range. The N reports
  hold one `base`, one `head`, one N, one `tests` selection, one
  `diff_sha256`, one `config_sha256` and one `tool_version`. Reports from
  separate clones share one `diff_sha256` only when the clones' diff
  attributes match. Runs that share an artifacts directory go one at a time,
  since a second run exits 2 while the first holds its `build.lock`; shards
  that run at once each pass their own `--artifacts`, and each such directory
  builds from scratch.

## Runner roles

- GitHub-hosted `ubuntu-24.04`: comment policy, lane scripts, rustfmt and the
  Rust gate on every event, and reviews, one fresh machine per job. The
  workflow `tracker-references` runs its one job there on pull requests and on
  pushes to `main`, outside the lanes' order: it installs the pinned stable
  and runs `bash scripts/tool.sh tracker-references --commit HEAD`. Only
  this job builds the scanner without optimization or debug information.
  It gives Cargo a private configuration under the runner's temporary
  directory. The job restores Rust's incremental compilation data for the
  runner platform, toolchain, manifests, lockfile, tools build script, Cargo
  configuration, workflow and tools source tree. When the source tree changes,
  the job can start with the most recent entry matching the other inputs.
  Only a successful push run on `main` fills a missing entry for that tree.
  The launcher builds the tool and scans the checked-out tree on every run,
  including a cache hit. Closing a pull request cancels its pending or
  running scan through the same concurrency group and starts no runner.
- `kestrike-vm-build`: pull-request and push preflight, workspace, campaigns,
  search, and fuzz-smoke on the two registrations of the first Linux VM. The
  legacy label `kestrike-ci-build` stays on Linux while old jobs drain; new
  builds select only the Linux VM and queue while it is offline.
- `kestrike-ci-heavy`: RC11 on every event, whose runner carries the pinned
  `herd7`, and every other schedule and manual job, on the two registrations
  of the second Linux VM, plus the pending x86-64 tag comparison once
  activated. Jobs queue while Linux is
  offline.
- `kestrike-hardware` and `kestrike-fis`: the hardware and FIS jobs, each on a
  host provisioned with its inputs. The hardware job runs one leg per
  architecture, on `[self-hosted, linux, x64, kestrike-hardware]` and
  `[self-hosted, linux, arm64, kestrike-hardware]`, so an aarch64 row's roles
  run on a native arm64 host; the FIS job runs on x64 hosts. A host provisioned for both runs one
  registration carrying both labels, which takes one job at a time and so
  keeps a FIS fault off the devices under a hardware case. These
  registrations carry no other build label. While no host with the label is
  online the job stays queued, GitHub ends it after a day, and no result
  exists for that night.
- `kestrike-isa-x86-64` and `kestrike-isa-aarch64`: the architecture lanes, on
  native hosts whose CPUs report every declared feature, with no other build
  label and no fallback registration.
- `kestrike-aarch64-native`: the deferred barrier scan and the pending
  AArch64 tag comparison once activated. It refuses any host other than a
  native AArch64 Linux machine and has no fallback registration. The barrier
  job is disabled with no coverage credit until this runner is provisioned.

The review workflow uses the `pull_request_target` trigger, so each review runs
the workflow as the default branch holds it, and it runs for pull requests into
`main` from branches of this repository. The pinned action runs the review for
an event of a person with write access to the repository or of the GitHub App
`kestrike-swarm`, the one name its `allowed_bots` input holds, and fails the
job for an event of any other App or bot. Its model token is a secret of the
`claude-review` environment, which admits `main` and no other ref. A pull
request stacked on another branch is reviewed when it is retargeted to `main`.
`.github/CODEOWNERS` names the owner of `.github/`, and a ruleset on `main`
requires that owner's review of a change under it.

Keep the build roles on separate registrations. Each registration takes one
job at a time; there is no shared job-level lock. Preserve legacy labels while old jobs drain, then
retire them after verifying that no queued workflow needs them. Cancel no
other runs to complete the transition. Adding labels does not create capacity.

Runner provisioning installs the pinned LLVM's `llvm-objdump-<major>` and
`llvm-cxxfilt-<major>` (the workflow's `LLVM` version) where the barrier and
tag comparison lanes run, and `llvm-symbolizer` where the ASan lane runs and
on `kestrike-isa-aarch64` for the ThreadSanitizer step. In a hand run on an
r8gb.4xlarge aarch64 host (Neoverse V2, 16 CPUs) the step's cold build peaked
at 11.5 GB of cgroup memory, page cache included, at four Cargo jobs; that
figure is an observation, and the activation measurement checks the runner's
own peak against its limit.
Where the workspace and ASan lanes run, provisioning installs the locale
`en_US.iso88591`, which `locale -a` then lists: the case of `spdk-sys` on its
row `locale-latin-1` fails on a host that lacks it.
The `crates/campaign-supervisor` store tests create state directories under
the Cargo target directory, so provisioning places each runner's target
directory on a read-write xfs mount, or a read-write ext4 mount with a journal
in ordered or journal data mode and barriers enabled, on Linux 5.8 or later,
and runs the tests under a umask that clears no owner permission bit; the store
refuses every other mount configuration and umask.

## Runner capacity and isolation

Each Linux VM has eight vCPUs, 32 GiB RAM, and a 256 GiB disk. Each of its two
runner services uses a separate non-admin account and work directory and a
four-CPU quota, with autostart enabled. The workspace lane requires a service
with a memory maximum of 24 GiB; the other lanes' services have 12 GiB. The two
maximums together are more than the memory of such a VM, so the machine that runs
the workspace lane has more than 32 GiB or holds no second service. No label
and no check of the lane holds that requirement today: the
workflow's `runs-on` names a VM's label, which both registrations of a VM
carry, and the lane reads no memory maximum of the cgroup it runs in.
The lane's service needs `LimitNOFILE=65535` in its unit. A unit that sets
no `LimitNOFILE` gets systemd's own soft limit of 1,024 open files, which
is too few, and no check of the lane reads the limit. At 1,024 the library
cases of `kestrike-aws` fail on `Too many open files`: on an aarch64 host
in three of three runs at one test thread and in each of two at four, with
49 and 55 cases red. At 65,535 the same binary passed at four threads. No
run read a limit between the two. On a host with SELinux, in permissive mode as
well, the kernel drops a program's request for a signal at its starter's end
(`PR_SET_PDEATHSIG`) where an exec changes the program's domain. The installed
policy and the unit together decide whether one does. On the hosts read on 31
December 2026, a unit that named a script as its program ran it in the service
manager's domain, `init_t`, and each exec of a system program from there changed
the domain. Five cases then failed in every run:
`bind::supervise::tests::a_child_takes_sigterm_at_the_end_of_the_thread_that_started_it`
of `kestrike`, `restart::limits::a_child_gets_sigkill_when_its_starter_ends` and
two of `restart::watcher::tests` of `kestrike-tools`, and
`a_start_that_breaks_a_check_of_the_stand_in_ends_ahead_of_the_controllers_work`
of `campaign-supervisor`. The same binaries passed them in a
unit that named `/usr/bin/bash` as its program and the script as its argument, so
a unit that runs suites takes that form. The first of the five states the premise
and fails at once where an exec changes the domain. On a
service of 12 GiB the kernel ends the compilers of three build steps, as the
record of 2026-12-25 below shows, so the lane ends red at that step and
never green. The other lanes keep the service of
12 GiB. Several of those lanes compile one of the kernel crate's whole-tree
test targets themselves, and no run has read them in that frame at today's
tree: the readings below are of the workspace lane's build steps on an
aarch64 host at two Cargo jobs. Such a lane is read in its own frame, from
an empty target directory, before routing is activated. Each job
uses four Cargo workers and four Rust test threads, except the workspace
lane's step, which the workflow gives two Cargo workers, the ASan lane's five
build steps, which name two Cargo jobs (`ASAN_BUILD_JOBS`) on their command
lines, and the qualified lanes
of a libtest target, which `rust-lane.sh` runs on one test thread so libtest
prints each case's start line. Miri runs single-threaded;
Loom admits at most two matrix jobs at once; TLC and Quint's TLC runs declare
eight workers and a 4 GiB Java heap within the same limits. Measure TLC,
Quint, and Kani against their deadlines under these limits before activating
routing.

While the `kestrike` library test target held every unit test of the
crate, its compiler did not fit a runner service. In a hand run of the
workspace lane's build on an m8g.2xlarge aarch64
host (Neoverse V2, 8 CPUs), the `rustc` process that compiled that
target peaked at 13.6 GiB resident at two Cargo
jobs and 16.1 GiB at eight, and in a cgroup with a 12 GiB memory maximum and a
four-CPU quota the kernel killed it at two jobs, which Cargo reports as
`signal: 9, SIGKILL: kill`; those figures are observations of one host and one
revision. The runners' own jobs ended the same way. On 29 and 30 November and
on 2 and 3 December 2026, three
scheduled workspace jobs on `kestrike-ci-heavy` registrations and one push job
on a `kestrike-vm-build` registration ended with that Cargo line for the
`kestrike` library test target and with no deadline line, three at four
Cargo workers and one at two. A workspace lane whose compiler a registration
kills fails at that build step with `<step> failed` and the compiler's line
in the step's file, and the jobs that need `workspace` are skipped. A build
step's deadline does not change this; it
bounds a compile that the memory maximum lets finish. That build compiled the
simulation worker, `sim_worker`, from the same
module tree beside the library test target. In a second hand run, at two Cargo
workers from an empty target
directory on an m8g.4xlarge aarch64 host (Neoverse V2, 16 CPUs), the build took
1410 seconds. The worker's `rustc` peaked at 4.9 GiB resident and ran beside
the library test target's for 148 of its 247 seconds, and the two held at most
11.8 GiB together. The library test target's `rustc` reached its own peak,
14.0 GiB in that run, after the worker's had ended, so the worker's compile
did not raise the build's peak there.

No workspace build has been measured on an x64 registration, so no figure
here says whether a compile fits the 24 GiB maximum of the lane's runner
service there.

The memory maximum bounds the compilers a job runs at once. The largest
compilers are those of Kestrike's test targets, each of which compiles
the crate's whole module tree, less the wrapped modules it drops: the simulation worker's, `net_unit`,
`failover_unit`, `storage_unit`, `cell_unit` and the library's test target. Beside them
stands the compiler of the tools crate's library test target, which holds
that crate's unit tests. The workspace lane builds the seven
one at a time, each in
a build step of its own, and on two Cargo workers it holds each step's
largest process to `COMPILER_PEAK_MIB` of `scripts/rust-lane.sh`, 23 GiB
(23,552 MiB), 1,024 MiB less than the 24 GiB maximum of the lane's runner
service. The bound reads one process behind the step's end, and the
service's maximum counts every process of the step together, so the
difference is no measured reserve: the kernel can end a step's compiler
ahead of the lane's line. A step that ended by itself above the bound fails
the lane with its figure. Until 2026-12-26 the
bound stood at 11 GiB (11,264 MiB) under a maximum of 12 GiB, and the records
below up to 2026-12-19 are read against those two figures. The lane's summary
states the steps' figures in the lane's order; on two Cargo workers it ends
at the first figure above the bound, in a red line, and states no figure of
a step behind that one. In a run of the lane on 2026-12-03 on
an aarch64 host (Neoverse V2, 16 CPUs), on two workers from an empty target
directory, in a cgroup with a 12 GiB memory maximum, no swap and a four-CPU
quota, the three steps the lane then had read 5.05 GiB for the worker's
target, 8.70 GiB for `net_unit` and 10.38 GiB for the library's test target,
with no kill. With the unit tests of `failover` in `failover_unit`, the lane's
four steps on 2026-12-04 on an aarch64 host (8 CPUs, 30 GiB, no swap), on two
workers from an empty target directory, read 5228 MiB for the worker's
target, 9029 MiB for `net_unit`, 6078 MiB for `failover_unit` and 9394 MiB
for the library's test target, which read 10817 MiB on that host before the
move. With the library's test target in `build-library`, the lane's five
steps on 2026-12-07 on an aarch64 host of 32 CPUs, on two workers from an
empty target directory, in a cgroup with a 12 GiB memory maximum, no swap
and a four-CPU quota, read 5781 MiB for the worker's target, 9486 MiB for
`net_unit`, 7076 MiB for `failover_unit`, 12000 MiB for the library's test
target and 5597 MiB for `build`, with no kill: the library's test target
stood above the bound there, and the lane failed at that step's figure.
The unit tests of `storage` then moved to `storage_unit`, but for the 34
modules a lane names in the library's target. In the cycle that made that
move, in such a cgroup on an aarch64 host, the library's test compiler read
11,695 MiB on one Cargo job before the move; on two jobs it read 9,673 MiB
behind the move and `storage_unit`'s 7,689 MiB. The run that read
`storage_unit`'s figure reused the target directory of the run before it,
so its dependencies were built, as they are behind the lane's earlier
steps. The acceptance of the move is one cold run of the lane in that
frame, on two Cargo jobs and four test threads, from empty target
directories, which reads the library's compiler at or under 10,240 MiB and
every other compiler within the bound.
On 2026-12-11 the lane's `build` step, which then held both test targets
of the tools crate, was killed in such a cgroup on an aarch64 host of 32
CPUs: the tools library's test compiler stood at 9,059 MiB beside the
compiler of the `tools` test executable at 3,603 MiB, 12,432 MiB of
resident sets in the last sample before the kill. `build-library`'s
selection had also come to give `rustix` other features than
`test --workspace`, so `build` held the kernel library's test target a
second time, which the kill came ahead of. With the tools library's test
target in `build-tools-library` and the selections held alike by
`same_features`, the seven steps read 5,939 MiB for the worker's target,
9,659 MiB for `net_unit`, 7,292 MiB for `failover_unit`, 7,874 MiB for
`storage_unit`, 10,394 MiB for the library's test target, 9,345 MiB for the
tools library's and 4,064 MiB for `build`, with no kill, and `build` found
both library test targets built.
On 2026-12-19, on an aarch64 host of 32 CPUs in such a cgroup, on two
Cargo jobs from an empty target directory, with every unit test of the SPDK
hardware tests and of `host` in the library's target, the kernel killed the library's
test compiler 3 minutes into `build-library`. The four steps ahead of it
had read 7,011 MiB for the worker's
target, 10,608 MiB for `net_unit`, 8,541 MiB for `failover_unit` and 9,318 MiB
for `storage_unit`. A second start of `build-library` over that target
directory, under the same CPU quota and no memory maximum, read 14,052
MiB, and a third run, in the cgroup again over the directory the second
left, read 10,609 MiB for the tools library's and 4,585 MiB for
`build`. The unit tests of the trees `batch`, `cell` and `gated`
below the SPDK hardware tests then moved to `cell_unit`, with
their commands built in both executables, and those of `host` to
`failover_unit`. Behind the move, at a later tree, the eight steps read
7,021 MiB for the
worker's target, 10,629 MiB for `net_unit`, 9,805 MiB for `failover_unit`,
9,310 MiB for `storage_unit`, 9,684 MiB for `cell_unit`, 10,281 MiB for the
library's test target, 10,656 MiB for the tools library's and 4,629 MiB
for `build`, and the one-job Clippy step read 7,278 MiB, each with no
kill. The two runs are of two trees, so a step's difference between them
is the tree's as well as the run's. With the tests that `net`, `bind` and
the SPDK hardware tests gained behind that run, the eight steps read
7,077, 10,877, 9,892, 9,394, 9,652, 10,468, 10,567 and 4,667 MiB in the same order,
with no kill. `net_unit` and the tools library's test target
then stand 387 and 697 MiB under the bound, and the worker's target, which
holds the module tree and no unit test, read 1,138 MiB more than on
2026-12-11, a growth every whole-tree target carries. The bound reads one
process. A step's processes together are held by the cgroup's maximum
itself: each of these runs read the cgroup's count of kills behind every
step, 0 behind each step that passed, and none recorded the combined
charge under the maximum, which the page cache fills. The frame sets no
memory-high threshold: a runner whose service sets one at 11 GiB
throttles a step whose processes and cache together pass it, and these
runs show nothing of that state.
On 2026-12-25, at `main`'s commit `4bba9cee4e`, the frame of 12 GiB held the
lane's builds no longer. On an aarch64 host of 32 CPUs, on two Cargo jobs
from an empty target directory, in a cgroup with a four-CPU quota, a 12 GiB
memory maximum and no swap, the kernel killed the compiler of `build-net`
3.5 minutes into the step in both of two runs, that of `build-failover` 5
minutes into its step and that of `build-library` about 6 minutes into its
step, in one run each. Under the same quota and no memory maximum the steps
read 8,176 to 8,189 MiB for the worker's target in 19 runs, 12,848 and
12,851 MiB for `net_unit` and, in one run each, 12,577 MiB for
`failover_unit`, 10,960 MiB for `storage_unit`, 11,168 MiB for `cell_unit`,
13,086 MiB for the library's test target and 11,788 MiB for the tools
library's: four of the seven above the bound of 11,264 MiB, and three of
them above the maximum. `build` was not read, and six to nine of those runs
stood beside each other. No move of one module tree's unit tests gave
`net_unit` its room back. With its largest tree, `net::takeover_history_tests`
and its 1,234 cases, left out, the target read 10,704 MiB, 560 MiB under
that bound; with `net::world_tests` and its 977 cases left out it read
12,068 MiB; and a target that held the cases of
`net::takeover_history_tests` alone read 9,823 MiB, because each target
compiled the tree's test support again.
The frame then grew to the service of 16 GiB and the bound of 15,360 MiB. On
2026-12-26, on the tree of `main`'s commit `582758ce2a` and by the lane
script of the commit `e6730f2b29`, two runs of the
lane, each alone on such a host, on two Cargo jobs from empty target
directories, in a cgroup with a four-CPU quota, a 16 GiB memory maximum, no
swap and no memory-high threshold, had no kill: the cgroup's count of kills
read 0 at each run's end, and its own peak stood at the maximum, which the
page cache fills. The second run, the lane's record, read 8,215 MiB for the
worker's target, 12,876 MiB for `net_unit`, 12,613 MiB for `failover_unit`,
10,963 MiB for `storage_unit`, 11,204 MiB for `cell_unit`, 13,196 MiB for
the library's test target, 11,814 MiB for the tools library's and 4,922 MiB
for `build`. The least room under the bound is the library's test target's,
2,164 MiB. The first run read 8,213, 12,875, 12,620, 10,963, 11,202, 13,179
and 11,822 MiB for the seven steps ahead of `build`, so the two runs of one
step differ by at most 17 MiB.
On 2026-12-28 the frame grew again, to the service of 18 GiB and the bound of
17,408 MiB. On the tree of the commit `aee053b037`, on an aarch64 host of 64
CPUs, at the lane's profile values and two Cargo jobs from empty target
directories, each in a cgroup of its own with a four-CPU quota, an 18 GiB
memory maximum and no swap, the compilers read 14,492 MiB for `net_unit`,
14,923 MiB for `failover_unit` and 14,485 MiB for the library's test target.
The cgroups' own peaks were 15,319, 15,754 and 14,840 MiB, and none counted a
kill. These were three builds of one target each beside each other and no run
of the lane. In the same builds with no cgroup `failover_unit` read 14,992
MiB, `net_unit` 14,495, the library's test target 14,478, `cell_unit` 12,991,
`storage_unit` 12,243 and the tools library's 12,180. In that frame the least
room under the bound is `failover_unit`'s, 2,485 MiB; under the bound of
15,360 MiB it was 437.
On 2026-12-29 the frame grew again, to a service of 20 GiB and a bound of
19,456 MiB. A whole run of the lane on the tree of the commit `7dd9431b75`, on
such a host with other work beside it, in a cgroup with a four-CPU quota, a
20 GiB memory maximum and no swap, read 9,728 MiB for the worker's target,
15,558 MiB for `net_unit`, 16,332 MiB for `failover_unit`, 13,195 MiB for
`storage_unit`, 13,693 MiB for `cell_unit`, 15,341 MiB for the library's test
target, 12,390 MiB for the tools library's and 5,327 MiB for `build`. At
`main`'s commit `6c26223fb7`, in such a cgroup and from an empty target
directory, `failover_unit` alone read 16,411 MiB, 997 MiB under the bound of
17,408 MiB, and the cgroup's own peak was 17,348 MiB with no kill. The least
room under that new bound was that target's, 3,045 MiB.
On 2026-12-30 the frame grew to the service of 24 GiB and the bound of
23,552 MiB. On the tree of the commit `d21c37882a`, on that host, each in such
a cgroup of 20 GiB from an empty target directory and four of them beside each
other, the compilers read 17,736 MiB for `failover_unit`, 16,940 for the
library's test target, 16,734 for `net_unit` and 16,062 for `cell_unit`. The
cgroups' own peaks were 18,507, 17,226, 17,504 and 16,835 MiB, and none counted
a kill. The least room under the bound is `failover_unit`'s, 5,816 MiB; under
the bound of 19,456 MiB it was 1,720.

The frame of these figures holds the SPDK install under a prefix that holds
the install alone, as `/opt/spdk-v25.05.1-x86-64-v2` is on an x64
registration. The lane states no `SPDK_SYS_ARCHIVES`, and the `spdk-sys` build
script then names the install's prefix to Cargo as a rerun input, which Cargo
scans whole. So a host whose install shares its prefix with other software,
as an install under `/usr/local` does, needs a prefix that holds the install
alone for this lane: a byte copy of the install's `lib`, `include` and
`share` whose pkg-config files name the copy, given as
`SPDK_PKG_CONFIG_PATH`. The first run of 2026-12-26 read the install under
`/usr/local`, where a directory beside the install took a new time every
five minutes. Each Cargo start behind such a change compiled `spdk-sys` and
the kernel library again, `build` compiled the six whole-tree targets a
second time over their incremental state, in 785 s and at 9,293 MiB, and the
first listing started the same compiles and passed its minute, where the lane
ended. The second run read the copy and found each target built.

The worker's target compiles the module tree under `cfg(test)` and keeps no
unit test, so its compiler holds the whole test support and no unit test:

| Day | Tree | Largest process of `build-worker`, MiB |
| --- | --- | --- |
| 2026-12-11 | the record of that day above | 5,939 |
| 2026-12-19 | the three records of that day above | 7,011, 7,021 and 7,077 |
| 2026-12-21 | `main`'s commit `c0718de0ab` | 7,417 |
| 2026-12-25 | `main`'s commit `4bba9cee4e` | 8,176 to 8,189 in 19 runs |
| 2026-12-26 | `main`'s commit `582758ce2a` | 8,213 and 8,215 |

The kernel library built outside `cfg(test)`, `cargo build -p kestrike --lib`,
read 1,830 MiB at `c0718de0ab` and 2,066 MiB at `582758ce2a` in the frame of
16 GiB, and 2,043 MiB at `4bba9cee4e` in the frame of 12 GiB. So the test
support was 5,587 MiB of a whole-tree compile at the first of those commits,
about 6,140 MiB at `4bba9cee4e` and 6,149 MiB at the last, three
quarters of the worker's figure: the fixtures and the items
of the test modules other than the tests. At those commits each target of
the tree compiled that support again, whichever unit tests its root kept.

Between `c0718de0ab` and `582758ce2a`, 4.1 days apart by their commit times,
the library's test target grew from 11,123 MiB to 13,196 MiB, 508 MiB a
day. At that growth its 2,164 MiB of room under the bound of 15,360 MiB last
4.3 days, which is arithmetic on two readings and no forecast.
`failover_unit` grew faster behind it: from 12,613 MiB at `582758ce2a` to
14,923 MiB at `aee053b037`, 2.8 days apart by their commit times, 816 MiB a
day. At that growth its 2,485 MiB of room under the bound of 17,408 MiB last
three days. It then read 16,411 MiB at `6c26223fb7`, one day behind
`aee053b037` by their commit times, 1,476 MiB in that day. At that growth its
3,045 MiB of room under the bound of 19,456 MiB last two days. It read
17,736 MiB at `d21c37882a`, 17 hours behind `6c26223fb7` by their commit times,
1,862 MiB a day. At that growth its 5,816 MiB of room under the bound of
23,552 MiB last three days.

The sanitized compilers of the `asan` lane read higher: in three runs of
26 December 2026 on x86-64 hosts of 8 CPUs with 31 GiB and no memory
maximum, under a four-CPU mask at two Cargo jobs, the largest single
process read 14,667 MiB in `build`, 16,386 in `build-net`, 13,843 in
`build-failover`, 11,984 in `build-storage` and 12,301 in `build-cell`, so
under a 12 GiB maximum the kernel can kill four of the five and under 16 GiB
`build-net`, whatever their deadlines.

The compilers of other lanes pass 12 GiB as well. The `qemu` lane's build of the
library's tests read 15,235 MiB in one process on an x86-64 host on 28 December
2026, so the service of 12 GiB can end that lane ahead of its guest. On
27 December 2026, at
`main`'s commit `b047608e67`, on an aarch64 host of 32 CPUs (Neoverse V2) with
no memory maximum and up to eight lanes at once, each lane at four Cargo jobs,
the largest single process of a lane's step read 14,151 MiB in `loom`,
15,168 in `search` and 15,239 in `search-nightly`, three lanes of the service
of 12 GiB, and 14,599 in `tag-compare-aarch64`, 15,590 in `isa-aarch64`,
15,595 in `barriers` and 21,634 in the ThreadSanitizer step, which run on
aarch64 registrations. Each is one run of the lane, or for `loom` the highest
of its 20 modules' runs. At those readings a maximum of 12 GiB can end each of
the seven, and one of 16 GiB the ThreadSanitizer step. No run of them stood
under a memory maximum, and none was on x86-64.

With
every unit test in the library's target no profile
setting for debug info, codegen units, incremental state or LTO took off
more than 0.4 GiB of that compiler's peak, because 11.2 GiB of it stand
before code generation. The summary of
the lane's run on an x64 registration states that runner's figures. A compiler started through a
wrapper that does not pass Cargo's jobserver on runs its code generation on
every core and reads more than a gibibyte higher, so read the figure from
the lane's own steps. A target that passes the bound needs the whole-tree
compile to shrink. The moves made so far, of the tests of `net` to `net_unit`,
of those of `failover` to `failover_unit`, of those of `storage` to
`storage_unit`, of those of three trees below the SPDK hardware tests to
`cell_unit` and of those of `host` to `failover_unit`, which had the room,
each took a target's own cases off its compiler and left the test support in
every target: a new target compiles that support again, about 6,140 MiB on
2026-12-25, less the wrapped modules since then, and takes a build step of its own. What takes the support off a target is
the split of the test support, so that a target compiles the support of the
tests it keeps. The [wrapped](#test-wraps) declarations of `net`,
`storage` and `failover` are its first step. What waits: the test modules
that a record names, that carry a `#[path]` or that a place named under [Test wraps](#test-wraps)
keeps plain, those that `cell_unit` and the library keep, and the worker's own share. Where unit tests do move, each lane
that runs tests of the moved module
in the library's target (Miri and its sweep, Loom, ThreadSanitizer, litmus,
the barrier and tag comparison scans, hardware and the ISA lanes) keeps them
there or follows the move. A compiler that finds the crate's incremental state
of an earlier build in the target directory holds more than one that starts
without it, so the bound is read on a runner whose target directory is empty.
A change that
adds a test target whose root is a file of `crates/kestrike/src` gives it
a build step of its own in the workspace lane and calls `compiler_bound`
with the step's name behind it.

Separate registrations reserve job slots without guaranteeing resource
fairness.

Keep personal homes, data, model credentials, and Tailscale state out of the
VMs. Restrict guest networking from the host, home LAN, and Tailscale; allow
required outbound GitHub and package traffic with no public inbound ports.
Keep fork pull-request workflows disabled and preserve the same-repository
event guards. Labels alone do not isolate untrusted code.

Every x64 registration that runs preflight, workspace, heavy, hardware, or FIS
jobs needs the portable SPDK install at
`/opt/spdk-v25.05.1-x86-64-v2`, built as `crates/spdk-sys/src/lib.rs`
describes; the three AArch64
jobs of `.github/workflows/agent-checks.yml` (`barriers`, `isa-aarch64` and `tag-compare-aarch64`) name
the install at `/opt/spdk-v25.05.1-aarch64`, made as the sentences behind this one state, and
the arm64 hardware leg keeps the native install under `/usr/local`. Where
`crates/spdk-sys/native/install.sh build` makes an install under `/opt`, it holds to
[Who the controlled build trusts](tools.md#who-the-controlled-build-trusts): one user runs the
build into a PREFIX that user owns, at the path whose `lib/pkgconfig` the lanes' `SPDK_PKG_CONFIG_PATH`
names; root's
one act is to make that empty directory and give it to the user
(`mkdir -m 0755 -- PREFIX` and then `chown -h -- <user> PREFIX`, which fails on a name that
stands); and each process of that user is inside the trust
boundary. The lanes link whatever stands at that path, and the committed records hold no archive
digest. A release build of `kestrike` stops over an install that lacks one of the patches `0008`
to `0011` of `crates/spdk-sys/native/patches`, as
[The tool native-install](tools.md#the-tool-native-install) states: the `loom` lane on a module of
`kestrike`, the two `tag-compare` lanes, the `fuzz` and `fuzz-smoke` lanes, and the `workspace`
lane's test targets of `kestrike-c`, which build the shipped library. The other lanes build the
debug profile and go on with one warning. So a registration that runs one of these lanes needs an
install made from a tree that holds each patch of the tree the lane builds. Where an account that runs jobs must not write an install, the operator makes it
read-only for that account by the operator's own means before a registration takes jobs,
whether `build` made the install or the commands of `crates/spdk-sys/src/lib.rs` by hand; that
act is the operator's and stands outside `install.sh`. The install under
`/usr/local` is outside a controlled build: `build` refuses `/usr/local`, which holds other entries, as
occupied, and that install is made from the SPDK tree as `crates/spdk-sys/src/lib.rs` describes.
Build native
dependencies inside the guests for their architecture. `crates/spdk-sys/native/install.sh` is the one writer
of an install record's lineage. The `spdk-sys` build script refuses a record
whose lineage is incomplete or holds a line of one build's measurement, the
native lanes compare the lineage with the pinned commits and the checkout's patch set, and the
envelope and receipt tools bind the record's digest. Provision the install
before a registration takes jobs; the first job that reads it fails otherwise.

Before activating routing, verify that all four Linux registrations are online, native preflight succeeds on the new runners,
and concurrent short, build, and nightly work respects the resource and network
limits. Verify as well that the `workspace` job lands on a registration whose
service has the 24 GiB maximum: the workflow's `runs-on` names a VM's label,
which both registrations of that VM carry. Verify actual GitHub runner assignment and the required workflow result
before claiming the migration complete.

### One target directory a checkout

Cargo takes a built unit of the same features, flags and profile for the sources before it where the unit
is newer than they are. It compares file times and no path, and a unit that reads `CARGO_MANIFEST_DIR` or
holds a build script's output is no exception. Two checkouts that build into one directory can so run each
other's tests: where the second one's files are older than the first one's build, Cargo compiles nothing.

`target_dir` of `scripts/rust-lane.sh` gives each checkout directories of its own below
`$HOME/.cache/kestrike-target`, one for each suffix of a lane. A name is the digest of the host's CPU and
the pinned stable toolchain, then the digest of the checkout: the path of its top, and the inode and the
birth time of the directory there. A link to a checkout gives the checkout's own name. A checkout that is
moved, or that takes the path of another one, has a name that the other had not. The birth time counts
whole seconds, and the name holds no file system: a directory made anew at one path in the same second with
the same inode has the name of the one before it, and on a file system that keeps no birth time the inode
alone tells the two apart. `target_dir` clears an inherited `CARGO_BUILD_BUILD_DIR`. The lab step, the lane
`kani`, the cases of `genmc` and the launcher's tools build in directories of their own.

The first of these lanes in a new checkout so builds from nothing, the third-party packages as well. The
deadlines of the build steps come from runs of whole lanes that began with an empty directory; a later step
of such a run reuses what an earlier one built. What it leaves stays on the disk when the
checkout goes: no lane removes another checkout's directory. One run of the `workspace` lane leaves about
12 GiB. All of `$HOME/.cache/kestrike-target` is a
cache. Where no lane runs on the host it can be removed, and the next lane of each checkout builds from
nothing. Two lanes of one checkout that share a suffix, or that have none, wait for each other at Cargo's
lock, inside the deadline of the step that waits.

## Concurrency

Workflow-level concurrency supersedes older runs of the same pull request, so
a newer push to the pull request starts even when the previous revision awaits
an unavailable runner; enabled lanes still require their own passing evidence.
Pushes to a branch queue behind the running run of that branch instead of cancelling it, so every
merge to `main` is followed by a completed run of the merged revision or of a
later one. Scheduled and manual runs keep non-cancelling groups. A pull request
merges only after its latest `agent-checks` run completed; a cancelled or
pending run is not a passing gate. The closed-event workflow
shares the pull-request group and has no runnable job, checkout, token
permissions, or Rust gate. Verify cancellation of queued and running work on
GitHub; the local contract test does not exercise GitHub's scheduler.
