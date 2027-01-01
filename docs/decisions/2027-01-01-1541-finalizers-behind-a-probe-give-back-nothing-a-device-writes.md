# 2027-01-01. The environment's finalizers stay behind a probe where its timers or its core fail: they give back nothing that a device writes

The environment's initialization keeps its two ways out behind a native
initialization that returned 0 (`Environment::initialize_files` in
`crates/kestrike/src/native/env.rs`). Where the timers' initialization
fails, it runs the environment's finalizer and returns
`EnvError::Timers`. Where the calling thread is another core than the
configured one, it runs the timers' finalizer, then the environment's,
and returns `EnvError::Core`. Both stand behind the bus probe, which
turns a network function's bus mastering on and programs three pieces
of the environment's hugepage memory into it, and ahead of any stop of
that function. The code of the two ways out does not change. This entry
records why it may stay, and the tree now says so where the rule
stands: at `Finalizer` and at the two calls in `env.rs`.

The invariant: no memory that a device can still write is given back.

## What was read

The pinned native sources, in the copy the native build makes. The
build removes its own tree behind the install, so the copy was laid
again from the same inputs:

- SPDK at `44b23be7c35469bc0aba4b942c08c935125e2315` and DPDK at
  `cf36799c473a686fa14fde9af97f917a2125d3d5`, the commits that
  `crates/spdk-sys/native/install.sh` pins as `SPDK_COMMIT` and
  `DPDK_COMMIT` and that the `Source` line of an install's
  `share/spdk-sys/build.txt` names.
- The two trees as the code host's archives of those commits,
  `https://github.com/spdk/spdk/archive/44b23be7c35469bc0aba4b942c08c935125e2315.tar.gz`
  with the SHA-256
  `b3ebdcd94b1c58fcbc2806800b733ce2d1f65b6137ba74fd5f9e8b09f42d5c41`, and
  `https://github.com/spdk/dpdk/archive/cf36799c473a686fa14fde9af97f917a2125d3d5.tar.gz`
  with the SHA-256
  `33329a9ccf3e34f61467c50f8c54c2677de2ef5e41b802a7dcc9944c61c9bab5`,
  DPDK's laid at `dpdk/` of SPDK's, where the build has it as a
  submodule.
- The twelve patches of `crates/spdk-sys/native/patches`, applied with
  `git apply` from SPDK's root in the order of their names, as the
  build applies them: `0001-nvme-skip-pci-uevent-listener.patch`,
  `0002-ena-skip-null-queue-release.patch`,
  `0003-env-dpdk-log-openssl-init-failures.patch`,
  `0004-ena-report-failed-metrics-copy.patch`,
  `0005-env-dpdk-chain-sigbus-outside-mapped-bars.patch`,
  `0006-nvme-ask-for-no-doorbell-buffers.patch`,
  `0007-nvme-keep-what-a-controller-holds.patch`,
  `0008-ena-return-failed-statistics-command.patch`,
  `0009-ena-reset-before-freeing-admin-queues.patch`,
  `0010-ena-keep-queues-of-a-failed-start.patch`,
  `0011-eal-hold-each-page-ahead-of-its-frame-read.patch` and
  `0012-nvme-reap-completions-with-no-submission-doorbell.patch`. Each
  applied with no refusal.

A line below is of that copy of SPDK's tree, where DPDK stands under
`dpdk/`.

- `spdk_env_fini` (`lib/env_dpdk/init.c` 783 to 787) calls
  `spdk_env_dpdk_post_fini` (`init.c` 597 to 607) and nothing else. That
  function calls `vtophys_fini`, `mem_map_fini` and `pci_env_fini` and
  frees the EAL's argument strings.
- It detaches and resets no function. `pci_env_fini`
  (`lib/env_dpdk/pci.c` 342 to 359) drops SPDK's records of removed
  devices of its own PCI drivers, logs each such device that is still
  attached and unregisters its device event callback. It calls nothing
  of DPDK's bus or of a port. `rte_eal_cleanup` stands in one place of
  the environment library, its exit destructor (`init.c` 774 to 781).
- It unmaps and frees no hugepage memory. `vtophys_fini`
  (`lib/env_dpdk/memory.c` 1617 to 1623) and `mem_map_fini` (`memory.c`
  799 to 804) free SPDK's translation tables through
  `spdk_mem_map_free` (`memory.c` 298 to 329); the tables are memory of
  the process heap. For a region the EAL manages, the walk ahead of
  that free clears a translation and nothing else (`memory.c` 1319 to
  1327). Its one unmap from an IOMMU (`memory.c` 1270 to 1316) is of a
  region that a caller registered, and at the two ways out no caller
  has registered one: both stand inside the initialization.
- The function's three pieces are zones of the EAL's heap
  (`ena_mem_alloc_coherent`, `dpdk/drivers/net/ena/ena_ethdev.c` 4134
  to 4173). The driver alone frees them, and `spdk_env_fini` calls no
  driver.
- The timers' finalizer, `rte_timer_subsystem_finalize`
  (`dpdk/lib/timer/rte_timer.c` 187 to 203), frees the timer library's
  own zone into the EAL's heap at the zone's last user. No device
  writes that zone. The heap returns a page to the system only where
  the whole page is free and does not carry
  `RTE_MEMSEG_FLAG_DO_NOT_FREE` (`malloc_heap_free`,
  `dpdk/lib/eal/common/malloc_heap.c` 857 to 936, and
  `dpdk/lib/eal/linux/eal_memalloc.c` 1181 to 1186). A page that holds
  a piece of a function is not wholly free, and the pre-init hook
  `keep_pages` (`crates/spdk-sys/native/pages.c`) sets that flag on
  every page the EAL allocates.

So the two finalizers give nothing back that a device can write. Behind
them the function stands as the probe left it, enabled, with its three
pieces in hugepage memory that stays mapped in the process. Neither way
out ends the pin's ring, so on a host that gives a device frames the
ring's pins still hold those pages' frames: the ring's end is the one
finalizer that gives up a hold on such a page, and it runs in a finish
alone, behind a stop that is shown.

## What a caller sees

Nothing new. `EnvError::Timers` and `EnvError::Core` count as probed, as
before. Behind either the bring-up releases its arena and runs no other
release stage, keeps a ring it made with the libraries' pins, and keeps
the mark of the boot. A
start whose caller claimed the function, as a hosted start does, is
shown no port behind either refusal, since no environment comes back:
it writes nothing to the function and reads its command register once
where its bring-up returns, and it returns its refusal only where that
read shows bus mastering off with no request pending. Elsewhere it is
contained.

The words that said otherwise are corrected. The sentences on
`KESTRIKE_START_STAGE_ENVIRONMENT` in `crates/kestrike-c/include/kestrike.h`
and in `docs/agents/c-interface.md` named the library's own clear for
every start that refused its environment behind an initialization that
returned. The library clears, and then resets, only where a refused
page hold left the environment live and not ready. The safety comments
at the two calls said that no memory user is live; a probed function
can be.

The case
`a_way_out_behind_the_probe_runs_no_finalizer_that_gives_back_a_page_a_function_writes`
of `native::env::init_tests` holds the two ways out to the finalizers
this entry covers, over the scripted steps, with a ring that the
initialization made: it fails where a way out ends that ring.

This adds to the entry of 2026-12-27 in `docs/DECISIONS.md` that opens
"A start whose caller claimed its network function", whose reason says
that no code of this tree decides what the native finish gives back,
and to the entry of 2027-01-01 in
`docs/decisions/2027-01-01-0740-a-refused-start-resets-the-function-it-claimed.md`.
The timers' finalizer and the environment's are now read; the order
those entries set for a release stands.

## Not shown

This is a reading of sources. No run shows it, on a device or off one:
the cases run over scripted steps, which record the calls and make
none. The object code of an install was not read, so that an install's
archives hold these lines rests on the record the install keeps of its
source commits and of its patch set. What becomes of the environment's
memory at the process's end is no part of this reading.

## Rejected

- The road of the refused page hold for these two ways out: the
  environment goes back live and not ready, its holder stops and resets
  the allowed functions at `PortStop` and then finishes it. That road
  is owed where a finalizer gives a page back ahead of a stop, and the
  reading shows that neither does. It would also change what a caller
  sees: a hosted start whose timers or core fail behind its probe would
  reset its function and return its refusal where it is contained
  today. That is a change of the bring-up's stages with its own cases
  and its own decision, and it is not made here.
- An end of the ring at the two ways out, for a ring the initialization
  made. It would end the pins of pages that a function still writes.
