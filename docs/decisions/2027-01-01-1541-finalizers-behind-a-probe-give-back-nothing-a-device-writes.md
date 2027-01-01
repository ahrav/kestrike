# 2027-01-01. The environment's finalizers stay behind a probe where its timers or its core fail: they give back nothing that a device writes

The environment's initialization keeps its two ways out behind a native
initialization that returned 0 (`Environment::initialize_files` in
`crates/kestrike/src/native/env.rs`). Where the timers' initialization
fails, it runs the environment's finalizer and returns
`EnvError::Timers`. Where the calling thread is another core than the
configured one, it runs the timers' finalizer, then the environment's,
and returns `EnvError::Core`. Both stand behind the bus probe and ahead
of any stop of a function that the probe enabled. Where it enabled an
ENA, the bus turned the function's bus mastering on and the driver gave
the card the addresses of buffers of the environment's hugepage memory;
"What the driver gives the card" below lists them. The code of the two
ways out does not change. This entry
records why it may stay, and the tree now says so where the rule
stands: at `Finalizer` and at the two calls in `env.rs`.

The invariant: no memory that a device can still write is given back.
What the reading shows of it, and what the title means by "writes": no
buffer whose address the probe programmed into a function is freed or
loses its mapping, in the process or for the device. It does not show
that a function can reach nothing else, as "Not shown" states.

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
  attached and attempts to unregister its device event callback:
  `rte_dev_event_callback_unregister`
  (`dpdk/lib/eal/common/eal_common_dev.c` 534 to 585) frees the
  matching entry where one stands and is not running, and leaves an
  entry whose callback runs (568 to 576). `pci_env_fini` does not read
  its result, and the finalizer itself dispatches no device event. It
  calls nothing
  of DPDK's bus or of a port. `rte_eal_cleanup` stands in one place of
  the environment library, its exit destructor (`init.c` 774 to 781).
- It unmaps and frees no hugepage memory. `vtophys_fini`
  (`lib/env_dpdk/memory.c` 1617 to 1623) and `mem_map_fini` (`memory.c`
  799 to 804) free SPDK's translation tables through
  `spdk_mem_map_free` (`memory.c` 298 to 329); the tables are memory of
  the process heap. The walk ahead of that free reads SPDK's own
  registrations: at its start SPDK registers each segment of the EAL's
  (`memory.c` 780 to 785, through `memory_iter_cb`, 719 to 724), so
  registrations stand at the two ways out, and they are of the EAL's
  memory alone. For such a region, where the EAL gives its address a
  valid IOVA, the walk clears a translation in SPDK's tables and
  nothing else (`memory.c` 1319 to 1327). Its one unmap from an IOMMU
  (`memory.c` 1270 to 1316) is of a region that the EAL does not manage
  and that is no BAR. An application's own registration brings such a
  region, and at the two ways out no application has registered one and
  no device of SPDK's own drivers is attached: both stand inside the
  initialization.
- The buffers whose addresses an ENA's driver gives the card are zones
  of the EAL's heap (`ena_mem_alloc_coherent`,
  `dpdk/drivers/net/ena/ena_ethdev.c` 4134 to 4173). The driver alone
  frees them, and `spdk_env_fini` calls no driver.
- The timers' finalizer, `rte_timer_subsystem_finalize`
  (`dpdk/lib/timer/rte_timer.c` 187 to 203), frees the timer library's
  own zone into the EAL's heap at the zone's last user. The way out of
  the other core alone runs it: a failure of the timers' initialization
  runs the environment's finalizer and no other. No place was found
  where a probe gives that zone's address to a function. The heap looks
  for pages to return to the system only inside the element that the
  free leaves free (`malloc_heap_free`,
  `dpdk/lib/eal/common/malloc_heap.c` 857 to 943). An element in use,
  as each buffer that a driver reserved is, is no part of it, so this
  road frees and unmaps no such buffer, whatever flag its pages carry.
  Of the whole pages inside the free element, the function passes over
  those that carry `RTE_MEMSEG_FLAG_DO_NOT_FREE` from the first on, as
  far as they stand in a row (926 to 940); it does not pass over a
  flagged page behind one that lacks the flag. The EAL flags the pages
  it allocates at its start (`dpdk/lib/eal/common/eal_common_dynmem.c`
  322 to 328), and the pre-init hook `keep_pages`
  (`crates/spdk-sys/native/pages.c`) flags the pages of each allocation
  that the EAL announces. Where every page of the range carries the
  flag, the row is the whole range, and the function returns (942 to
  943) ahead of its notice of a free and of any unmap (998 to 1006).
  The later refusal of a flagged page
  (`dpdk/lib/eal/linux/eal_memalloc.c` 1181 to 1186) stands behind that
  notice, and this entry does not rest on it.

So behind the two finalizers no buffer whose address the probe
programmed is freed or loses its mapping. A function that the probe
enabled, if it enabled one, stands as the probe left it, with those
buffers in hugepage memory that stays mapped in the process and for
the device. Neither way out ends the pin's ring. The initialization
installs pins only on a host that gives a device frames; where it
installed them, they still hold those buffers' frames. The ring's end
is the one finalizer that gives up a hold on such a page, and it runs
in a finish alone. It asks for a proven stop of every user of those
frames. For a device that leased a registration, the registration's
undo proves it. For a function that the probe enabled and that leased
none, it is the duty of the caller of `Environment::finish`, as that
function's document states, and no type of the crate holds the caller
to it.

## What the driver gives the card

Where the probe reaches an ENA's driver, the driver gives the card the
address of each buffer below. A file is of
`dpdk/drivers/net/ena/` in the DPDK copy. The direction is what the
driver's own use of the buffer shows; no run on a device shows a write
or a read of the card's. The allocator alone shows no direction and no
handoff.

| Buffer | Where its address is given | Direction | Condition |
|---|---|---|---|
| The register-read response | `ena_com_mmio_reg_read_request_write_dev_addr`, `base/ena_com.c` 2070 to 2080: the registers `ENA_REGS_MMIO_RESP_LO_OFF` and `ENA_REGS_MMIO_RESP_HI_OFF` (2078 and 2079), from `ena_com_mmio_reg_read_request_init` (2020 to 2044) | The card writes: the driver reads its fields (`ena_com_reg_bar_read32`, 873 to 893). | Each probe that reaches `ena_device_init` and allocates the buffer (`ena_ethdev.c`, the call at 2008). |
| The admin submission queue | `ena_com_admin_init`, `base/ena_com.c`: the registers `ENA_REGS_AQ_BASE_LO_OFF` and `ENA_REGS_AQ_BASE_HI_OFF` (2131 and 2132); allocated in `ena_com_admin_init_sq` (94 to 115) | The card reads: the driver copies each command into it (265). | Behind the card's reset and its version check, where both admin queues were allocated (`ena_ethdev.c`, the call at 2037). |
| The admin completion queue | `ena_com_admin_init`: the registers `ENA_REGS_ACQ_BASE_LO_OFF` and `ENA_REGS_ACQ_BASE_HI_OFF` (2137 and 2138); allocated in `ena_com_admin_init_cq` (117 to 135) | The card writes: the driver reads completions from it (500 and 518). | As the submission queue. |
| The event queue | `ena_com_admin_init_aenq`, `base/ena_com.c` 137 to 183: the registers `ENA_REGS_AENQ_BASE_LO_OFF` and `ENA_REGS_AENQ_BASE_HI_OFF` (162 and 163) | The card writes: the driver reads events from it (2470 and 2504). | Behind the two admin queues' addresses, where the event queue was allocated (the call at 2158). |
| The host information | The admin command of `ena_com_set_host_attributes`, `base/ena_com.c` from 3342: its field `os_info_ba` (3369 to 3371); allocated in `ena_com_allocate_host_info` (3240 to 3257) | The card reads: the driver fills the page (`ena_config_host_info`, `ena_ethdev.c` 805 to 853) and reads nothing back from it. | Where the page was allocated and the command was sent (`ena_ethdev.c`, the call at 2050). The driver frees the page at once where the card answers that it does not support the command. |
| The debug area | The same command, its field `debug_ba` (3361 to 3363), sent again by `ena_config_debug_area` (`ena_ethdev.c` 867 to 898); allocated in `ena_com_allocate_debug_area` (`base/ena_com.c` 3259 to 3277) | Not shown: the driver neither reads nor writes the area behind its allocation. | Behind a device initialization that returned, where the area was allocated and the command was sent (`ena_ethdev.c`, the call at 2550). Freed at once where the card answers that it does not support the command. |

The three that the card writes are the admin completion queue, the
event queue and the register-read response. The bus's probe can also
enable no ENA at all. A start that is allowed no device probes none:
`initialize_files` sets `no_pci` for it. The bus logs its call of a
driver ahead of the driver's probe
(`dpdk/drivers/bus/pci/pci_common.c` 237 and 297), and the EAL logs a
bus's failed probe and goes on
(`dpdk/lib/eal/common/eal_common_bus.c` 78 to 91), so a native
initialization that returned 0 shows no function enabled.

## What each finalizer frees, clears or leaves: a summary

The tables below are a summary of what each finalizer frees, clears or
leaves, in the order of the calls. They are no whole list of the calls
that a finalizer makes. Four kinds of call are left out: the lookups of
a page's segment (`rte_mem_virt2memseg`, `virt2memseg`,
`rte_fbarray_get`), the fetch of a second-level table
(`mem_map_get_map_1gb`), the bookkeeping of the free element
(`malloc_elem_join_adjacent_free`, `malloc_elem_free_list_insert`), and
locks, logs and traces; a row names one of them only in passing. SPDK
is the copy at
`44b23be7c35469bc0aba4b942c08c935125e2315`, DPDK the copy at
`cf36799c473a686fa14fde9af97f917a2125d3d5`, each with the patches above;
a file with no `dpdk/` ahead of it is SPDK's. "Heap" is the process
heap, the C library's `free`. "At the two ways out" means: inside the
initialization, behind a native initialization that returned 0, with
no registration of an application's made and no device of SPDK's own
PCI drivers attached yet. SPDK's own registrations of the EAL's
segments stand there.

The environment's finalizer, which both ways out run:

| Function | File and lines | Copy | What it frees, clears or leaves |
|---|---|---|---|
| `spdk_env_fini` | `lib/env_dpdk/init.c` 783 to 787 | SPDK | Calls `spdk_env_dpdk_post_fini` and nothing else. |
| `spdk_env_dpdk_post_fini` | `lib/env_dpdk/init.c` 597 to 607 | SPDK | Calls `vtophys_fini`, `mem_map_fini`, `pci_env_fini` and `free_args`, then clears its two words for the argument list. |
| `vtophys_fini` | `lib/env_dpdk/memory.c` 1617 to 1623 | SPDK | Calls `spdk_mem_map_free` on three maps: the address translations, the NUMA ids and the reference counts. |
| `spdk_mem_map_free` | `lib/env_dpdk/memory.c` 298 to 329 | SPDK | For a map with a callback, walks the registered regions with the action unregister and takes the map off SPDK's list. Then frees the map's tables and the map to the heap and destroys its mutex. Leaves every registered region mapped. |
| `mem_map_notify_walk` | `lib/env_dpdk/memory.c` 126 to 253 | SPDK | Reads the registration map and calls the map's callback once for each contiguous region. Frees nothing. |
| `vtophys_notify`, the unregister arm | `lib/env_dpdk/memory.c` 1104 to 1335, the arm at 1240 to 1329 | SPDK | For a region of the EAL's whose address has a valid IOVA, which `vtophys_get_paddr_memseg` (1004 to 1022) tells by finding its page: clears the region's translations in SPDK's tables (1319 to 1327) and nothing else. SPDK's registrations at the two ways out are of such regions (`memory.c` 780 to 785). Every other region takes one of three branches, none of them taken for such a region. A BAR: drops its entries in SPDK's tables and returns with no unmap from an IOMMU (1242 to 1268). Another region under an IOMMU: asks `vtophys_iommu_unmap_dma` (939 to 978, the calls at 1270 to 1316), which leaves the mapping where another reference holds it (959 to 969), drops its record alone where no device of SPDK's is attached (919 to 936), and otherwise unmaps the region from the IOMMU; then the translations are cleared. Another region with no IOMMU: clears the translations. No branch unmaps a page from the process or frees one. |
| `numa_notify`, the unregister arm | `lib/env_dpdk/memory.c` 1337 to 1369 | SPDK | Clears the region's entry in the map of NUMA ids. |
| `spdk_mem_map_clear_translation`, `spdk_mem_map_set_translation` | `lib/env_dpdk/memory.c` 620 to 624, 579 to 618 | SPDK | Writes the map's default value into the entries of the region in the map's own tables. Frees nothing. |
| `mem_map_fini` | `lib/env_dpdk/memory.c` 799 to 804 | SPDK | Calls `mem_map_mem_event_callback_unregister`, then `spdk_mem_map_free` on the registration map, which has no callback: its tables go to the heap. |
| `mem_map_mem_event_callback_unregister` | `lib/env_dpdk/memory.c` 742 to 749 | SPDK | Calls `rte_mem_event_callback_unregister` for SPDK's own callback, named `spdk`. |
| `rte_mem_event_callback_unregister`, `eal_memalloc_mem_event_callback_unregister` | `dpdk/lib/eal/common/eal_common_memory.c` 487 to 500, `dpdk/lib/eal/common/eal_common_memalloc.c` 197 to 234 | DPDK | Takes that one entry off the EAL's list of memory event callbacks and frees the entry to the heap. Leaves every other entry, the pre-init hook's among them. |
| `pci_env_fini` | `lib/env_dpdk/pci.c` 342 to 359 | SPDK | Calls `cleanup_pci_devices`, logs each device of SPDK's list that is still attached, and attempts to unregister SPDK's device event callback, whose result it does not read (356 to 358). Calls nothing of DPDK's bus or of a port. |
| `cleanup_pci_devices` | `lib/env_dpdk/pci.c` 270 to 294 | SPDK | For each device of SPDK's own PCI drivers that is marked removed: calls `vtophys_pci_device_removed`, takes its record off SPDK's list and frees the record to the heap. Moves each newly attached record onto that list and calls `vtophys_pci_device_added`. Both lists are empty at the two ways out: SPDK registers its drivers with the bus behind the bus's own probe (`pci_env_init`, `lib/env_dpdk/pci.c` 313 to 330, which `spdk_env_dpdk_post_init` calls at `lib/env_dpdk/init.c` 576), and they probe where a caller enumerates (`spdk_pci_enumerate`, the call of `dpdk_bus_probe` at `lib/env_dpdk/pci.c` 715). |
| `vtophys_pci_device_removed` | `lib/env_dpdk/memory.c` 1517 to 1568 | SPDK | Not reached at the two ways out. Frees SPDK's record of the device to the heap and, under VFIO at the last such device, unmaps from the IOMMU each entry of SPDK's list of mappings (1554), which holds the regions that applications registered and the BARs that SPDK mapped (`lib/env_dpdk/pci.c` 751 to 772). |
| `vtophys_pci_device_added` | `lib/env_dpdk/memory.c` 1471 to 1515 | SPDK | Not reached at the two ways out. Allocates a record and, under VFIO at the first such device, maps each entry of that list into the IOMMU (1506). Frees nothing. |
| `rte_dev_event_callback_unregister` | `dpdk/lib/eal/common/eal_common_dev.c` 534 to 585 | DPDK | Where SPDK's entry stands on the EAL's list of device event callbacks and its callback is not running: takes the entry off the list and frees it to the heap. Leaves an entry whose callback runs and returns `-EAGAIN` (568 to 576): the EAL marks an entry active and drops its lock around the callback (603 to 608). No entry stands where the registration at SPDK's start failed, whose result SPDK does not read (`lib/env_dpdk/pci.c` 308 to 310). |
| `free_args` | `lib/env_dpdk/init.c` 120 to 136 | SPDK | Frees each argument string and their array to the heap. |

The timers' finalizer, which the way out of the other core runs ahead
of the environment's:

| Function | File and lines | Copy | What it frees, clears or leaves |
|---|---|---|---|
| `rte_timer_subsystem_finalize` | `dpdk/lib/timer/rte_timer.c` 187 to 203 | DPDK | Under the timer lock (`rte_mcfg_timer_lock`, `rte_mcfg_timer_unlock`, `dpdk/lib/eal/common/eal_common_mcfg.c` 168 to 178): at the last user of the timer library's zone calls `rte_memzone_free` on it, and clears the library's word that says it is initialized. |
| `rte_memzone_free` | `dpdk/lib/eal/common/eal_common_memzone.c` 298 to 339 | DPDK | Clears the zone's entry in the EAL's table of zones and calls `rte_free` on the zone's memory. |
| `rte_free`, `mem_free` | `dpdk/lib/eal/common/rte_malloc.c` 41 to 45, 30 to 39 | DPDK | Calls `malloc_heap_free` on the zone's element. |
| `malloc_heap_free` | `dpdk/lib/eal/common/malloc_heap.c` 857 to 1076 | DPDK | Marks the element free and joins it with its free neighbours (`malloc_elem_free`, `dpdk/lib/eal/common/malloc_elem.c` 569 to 605, which may write zeroes over the zone's own bytes): the memory stays in the EAL's heap, mapped. It goes on to look for pages to give to the system only among the whole pages inside that free element (899 to 921); an element in use is no part of it. Of those pages it passes over the ones that carry `RTE_MEMSEG_FLAG_DO_NOT_FREE` from the first on, as far as they stand in a row (926 to 940), and returns where none is left (942 to 943). Where every page of the range carries the flag, the row is the whole range: the function sends no notice of a free and calls no unmap. |
| `malloc_heap_free_pages`, `eal_memalloc_free_seg`, `eal_memalloc_free_seg_bulk` | `dpdk/lib/eal/common/malloc_heap.c` 832 to 855, `dpdk/lib/eal/linux/eal_memalloc.c` 1218 to 1229 and 1164 to 1216 | DPDK | Reached only where a whole free page is left behind that row of flagged pages, and behind the notice of a free that `malloc_heap_free` sends ahead of them (`malloc_heap.c` 998 to 1006). Refuses each flagged page again (1181 to 1186); this entry does not rest on that refusal. The EAL flags the pages it allocates at its start (`dpdk/lib/eal/common/eal_common_dynmem.c` 322 to 328), and the pre-init hook `keep_pages` (`crates/spdk-sys/native/pages.c`) flags the pages of each allocation that the EAL announces. A buffer that a driver reserved is an element in use and no part of a free element, whatever flag its pages carry. |

The buffers of "What the driver gives the card", for the comparison:
each is a zone of the EAL's heap that the driver reserves through
`ena_mem_alloc_coherent` (`dpdk/drivers/net/ena/ena_ethdev.c` 4134 to
4173, DPDK). The driver alone frees them, through
`ena_com_delete_debug_area`, `ena_com_delete_host_info`,
`ena_com_admin_destroy` and `ena_com_mmio_reg_read_request_destroy`:
in its close (`ena_close`, the calls at `ena_ethdev.c` 951, 952, 956
and 957) and behind the reset of a failed probe (`ena_device_init`,
the calls at 2081 to 2083, and `eth_ena_dev_init`, the calls at 2623
to 2625), and the two of the host's attributes at once where the card
answers that it does not support their command (852 and 897). No row
above calls the driver, and no row frees or unmaps a zone but the
timer library's own.

## What a caller sees

Nothing new. `EnvError::Timers` and `EnvError::Core` count as probed, as
before. A path below that opens with `native/` stands under
`crates/kestrike/src/`. Behind either the bring-up attempts its
arena's release and
runs no other release stage: a refused unmap leaves that release held
at `ArenaRelease` (`release_arena` in `native/bringup.rs`). It keeps a
ring it made, with the pins where it installed any. Four things are
kept apart, since each has its own holder:

- **The ordinary bring-up's mark of the boot.** A start that gave the
  bring-up its mark keeps it behind either refusal: `lifted`
  (`native/bringup.rs`) lifts a mark only behind a refusal that did
  not probe or behind a release that records `PortStop`, and neither
  holds here. The case
  `a_start_that_ends_with_no_stop_proven_keeps_its_mark` of
  `native::bringup_tests::boot_mark` shows that mark kept for `Init`,
  `Timers` and `Core`, and a fresh start of the boot refused by it
  ahead of every stage.
- **The hosted start's mark.** The hosted runtime lays a mark of its
  own and gives the bring-up none (`native/hosted/runtime.rs`), so the
  rule above keeps nothing for it and the case above shows nothing of
  it. The runtime lifts its mark where the release ran to its end and
  the function does not read as in reach. Behind `Timers` or `Core`
  that is: the arena's release completed, the command register read
  nonzero with bus mastering off, and Transactions Pending then read
  clear.
- **What the linked start returns.** A start whose caller claimed the
  function, as a hosted start does, is shown no port behind either
  refusal, since no environment comes back, so it writes nothing to
  the function. It reads the function's command register once where
  its bring-up returns. That one read never shows both facts. Where
  it shows bus mastering off, the start then reads the function's
  Device Status for Transactions Pending, at once and then every
  10 ms, 100 reads at most (`shown_stopped` in `native/dataplane.rs`;
  `command` and `no_request_pending` in `native/pci.rs`). It returns
  its refusal where the first read shows bus mastering off and one of
  the later reads shows no request pending. Elsewhere, as where bus
  mastering reads on, it returns `Contained`.
- **What the program `kestrike-client` does inside.** Its starter pays
  the hold itself. Where the function reads as in reach, the runtime
  arms the starter's half of the hold and can still tell the starter
  the stage's refusal; the starter makes its attempt at the end record
  and then parks (`native/hosted/runtime.rs`, the arm of a starter
  that pays; `native/hosted.rs`, the drop of that half).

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

The reading shows nothing of what a function can reach beyond the
addresses that its driver gave it. On the road of the other core the
timer library's zone goes back to the EAL's heap while the segment that
holds it stays mapped for a device: under VFIO the EAL maps each
segment for reads and writes (`dpdk/lib/eal/linux/eal_vfio.c` 1404 to
1436 and 1477 to 1480), and with no IOMMU no mapping bounds a device.
No place was found where a probe gives a function the timer zone's
address.

No type of the crate holds a direct caller of `Environment::finish` to
the stop of a function that leased no registration. Where such a
function stands enabled and the environment made its ring, a finish
inside its deadline ends the ring's pins: the stop is that caller's
duty, as the function's document states.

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
  made. It would end the pins of pages that hold buffers whose
  addresses a function was given.
