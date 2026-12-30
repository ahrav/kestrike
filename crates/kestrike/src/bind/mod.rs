//! The module binds and releases the NVMe controller and dataplane ENI
//! through the kernel's per-device PCI driver files while holding the state
//! directory's owner lock.
//!
//! Invariants owned by this module:
//!
//! - Binding touches only the one controller [`Host::resolve`] admits for
//!   the [`DeviceRequest`]. Binding requires the controller's single
//!   namespace and its partitions to be idle: a mount, swap area, holder,
//!   open descriptor, or file registered under the device's name with an
//!   io_uring instance open as a descriptor blocks binding, so the root and
//!   boot devices stay on their drivers.
//!   Every check runs again immediately before the controller leaves its
//!   kernel driver.
//! - The controller's `unbind` is written only behind a claim of the
//!   namespace that read the soft block size a first open sets. But for an
//!   open afresh between the binder's two claims, or a set of that size by
//!   another process there, that claim's open found no open file of the
//!   block device, nor of a partition, outside the binder. The kernel
//!   judges that at the open
//!   (`count`): an open file counts wherever its references stand, in a
//!   descriptor table, a table copied for a task the host has yet to
//!   enter, a ring's registered files, a socket's queue or a mapping. A
//!   process that opens the namespace afresh behind the binder's close of
//!   its first claim is not counted, and the namespace's two character
//!   devices are no open files of the block device, so the checks' walk
//!   alone guards them.
//! - The controller moves only through its own `driver_override` and the
//!   explicit unbind and bind files; no global `new_id` is written. The VFIO
//!   posture must be the observed one: `vfio-pci` loaded, IOMMU mode with a
//!   guest IOMMU, or no-IOMMU mode only on an allowlisted host without one. A
//!   shared IOMMU group refuses. A failed step restores the recorded driver
//!   and override where it can and reports the device's actual state.
//! - A failed bind restores only the devices it moved. Release runs only
//!   while no process holds the owner lock, and restores only on the running
//!   kernel and VFIO modules the record approves. It opens a guard on the VFIO
//!   group file of each recorded device on `vfio-pci`, which the kernel
//!   grants while no process holds the group or one of its devices, checks
//!   the opened file against the group device sysfs names and the group's
//!   status, and holds every guard from before its first write through the
//!   restores. It restores exactly the recorded driver and override,
//!   verifies them, and reports each device's actual state when a step
//!   fails.
//! - For an earlier-boot record from the same instance, release removes the
//!   record when each recorded device has its kind's kernel driver and a PCI
//!   pair the record admits at its recorded address. Release keeps the
//!   record otherwise. Every device keeps its driver, override and network
//!   state.
//! - The [`Mappings`] file is written atomically and records the instance,
//!   the boot, and each bound device's identity, geometry and original
//!   driver and override, and names its one format; the binder and the
//!   owner refuse a file naming any other. The owner refuses a file from another
//!   instance or boot and re-identifies the device before any payload I/O. Its
//!   admission, its restart authority, its fresh records and its storage
//!   connect hold the file to the host's instance and boot as the binder
//!   stamps them (`Host::shown_instance_and_boot`).
//! - The dataplane ENI is the one secondary interface the configured ENI ID
//!   names in the instance metadata, which lists exactly one IPv4 address
//!   for it, inside its subnet, the address of one station (not the
//!   unspecified address, a loopback or a multicast address, or the limited
//!   broadcast address), and on
//!   its device. Its permanent MAC names
//!   one network device on `ena` with a PCI ID the pinned driver supports,
//!   alone in its IOMMU group, carrying neither the main IPv4 table's
//!   default route, an IPv6 default route, nor a global IPv6 address. Bind
//!   reads the device's network state while it is still on `ena`: the MTU,
//!   the link state, the IPv4 addresses with any broadcast address they
//!   carry and the main-table IPv4 routes, with each peer's next-hop MAC.
//!   Release restores that network state, the MTU first, on the device its
//!   interface index names, once `ena` holds
//!   the device again, and assigns each address a forever lifetime; lease
//!   renewal and network-manager ownership after release belong to the
//!   deployment. Between the addresses and the routes, release reads the
//!   host's IPv4 routes. A recorded route whose destination, type of
//!   service and metric a main-table route that is not the ENI's holds, as
//!   the prefix route of a second interface in the ENI's subnet does, is
//!   left alone where the ENI's own listing already holds it and appended
//!   behind the other route where it does not; every other recorded route
//!   is replaced. Release tells the ENI's routes in the host's listing by
//!   the name the link listing of the same read gives the device at its
//!   index, and writes over no
//!   route it read as another device's; a route gained behind the read, one
//!   that every run of the read left out, and the
//!   route of a device that took the ENI's vacated name inside the read are
//!   not seen as such, and a route's command can still fail on one or write
//!   over it (`HostRoutes` in `eni.rs` lists what the read does not see). A
//!   read that fails, or that the reader cannot read, fails the `network`
//!   step
//!   ahead of every route command with the record kept. A failed bind's
//!   rollback restores the same way. The second check reads the MTU, link state, addresses and
//!   routes again under the ENI's device lock and refuses a change before
//!   any ENI driver write. The lock serializes cooperating binders alone, so
//!   the deployment marks the dedicated ENI unmanaged and keeps DHCP, SLAAC
//!   and network managers off it from the first check until a release
//!   succeeds. The capture reads the network namespace of the ENI's device
//!   and refuses a device that another device of that namespace is stacked
//!   on. When the ENI leaves `ena`, the kernel removes each device stacked
//!   on the ENI's device, such as a VLAN, a macvlan or a VXLAN device, in
//!   whichever network namespace it resides, and release recreates none of
//!   them, so the deployment keeps every other network namespace free of a
//!   device stacked on the ENI's device over the same interval.
//! - A bind takes 1 to 65,535 peers, each the address of one station by the
//!   four classes the ENI's own address is held to, inside the ENI's subnet
//!   or outside it, and refuses any other list of peers ahead of every
//!   check of a device.
//!   Each peer's next-hop MAC comes from a `REACHABLE` neighbor entry, the
//!   kernel's confirmation, or a `PERMANENT` one, which the deployment
//!   trusts as configuration. A bind resolves next hops after its first
//!   checks pass, under the ENI's device lock with the ENI still on `ena`:
//!   it removes a hop's `STALE`, `DELAY`, `PROBE`, `FAILED`, `INCOMPLETE` or
//!   `NONE` entry once and solicits each unresolved hop for up to five
//!   rounds, so a bind refused in or after the next-hop resolution, before
//!   the record, writes no driver attribute but can leave the ENI's neighbor
//!   entries refreshed. The recorded MACs hold for the owner's run; a
//!   gateway or peer that changes identity needs a controlled refresh and an
//!   endpoint restart.
//! - The approved write-combining kernel and VFIO modules are checked before
//!   any device moves, and the loaded modules' identity again before each
//!   driver move: kernel release and configuration, with the configuration
//!   exposing VFIO through the classic group and container interface alone
//!   and building the backend the host's VFIO mode uses, each module file's
//!   digest and declared `srcversion`, and each loaded module's
//!   `srcversion`. The tool only reads module state, and runs its network
//!   tools with a cleared environment and a fixed search path.
//!   A bind that names an ENI and a release that restores one run under
//!   an `ip` of iproute2
//!   6.2.0 or newer alone: a bind refuses an older one ahead of its first
//!   other `ip` process and a release ahead of its first driver write. A
//!   bind that names an ENI also needs an `ip` that prints the kernel's
//!   message for an absent proxy entry, which the version does not show:
//!   with another `ip` no next hop is shown absent, and each bind that
//!   resolves a next hop is refused. A
//!   release that clears the record of an earlier boot starts no `ip`
//!   and meets no floor, under its own checks. A
//!   bind reads its capture's address listing, the two listings of each
//!   neighbor read, the proxy entries
//!   of every device and the ordinary entries of the ENI's, and the
//!   entries that such a read's lookups of its next hops print, and
//!   a release reads each of its two link listings, in the closed form of the
//!   tool's JSON that `listing` states, which refuses every other text.
//!   [`Host::check_wc_mapping`] checks the ENA's write-combining BAR mapping
//!   once `vfio-pci` holds the ENA and the poll-mode driver has probed it:
//!   through the kernel's PAT table on x86_64, and through the loaded
//!   approved modules on aarch64, whose mmap sets the guest mapping's
//!   memory type.
//! - Each owner is one state directory, named by `--state-dir`, holding its
//!   [`OwnerLock`], its mappings file and, while one stands, the mark of the
//!   boot ([`BOOT_MARK_NAME`]); one owner per volume and N owners
//!   per host use N directories. Binding, release and the owner's run
//!   serialize on their directory's lock, which the owner holds for its whole
//!   run, so a second owner binds and releases its own devices while the
//!   first runs, and release restores only what its own directory records.
//!   A bind takes each device's [`DeviceLock`] once, before it checks the
//!   other owners' records, and holds it through the record's publication
//!   and the driver move, and each restore holds it too, so two binds naming
//!   one device move it one at a time when all holders use the same lock
//!   directory, satisfy the directory-protection contract of
//!   [`DeviceLock::acquire`] and keep each lock entry bound to the same file
//!   while any guard holds that lock, including under maintenance that runs
//!   as the directory's owner. The device lock directory must be
//!   owned by the owner of `/proc/thread-self`, which [`DeviceLock::acquire`]
//!   reads as the calling thread's effective user, with all group and other
//!   permission bits cleared. That user must differ from the kernel's
//!   overflow user ID, and the caller must be able to read
//!   `/proc/sys/kernel/overflowuid` on procfs. [`prepare_state_dir`] and
//!   [`private_state_dir`] reject a state directory when the reported owner
//!   of any checked entry matches the overflow user ID, or when reading
//!   `/proc/sys/kernel/overflowuid` fails to yield a user ID. A bind refuses
//!   a device
//!   that another owner's directory, when given, records. A release takes
//!   every recorded device's lock, then refuses when a given other owner's
//!   directory records one of those devices, before it restores anything.
//!   Every replay of an ENI's network state, in a release and in a failed
//!   bind's rollback, also holds the host's one route-step lock, an entry
//!   of the device lock directory (`RouteStepLock` in `lock.rs`), from
//!   ahead of its read of the host's routes to behind its last route
//!   command, so of two owners' releases at once neither's route commands
//!   write over a route the other's wrote, where the later one's read
//!   lists the earlier one's routes (`HostRoutes` in `eni.rs` states what
//!   a read can leave out). Each `ip` that writes a replay's routes holds
//!   the lock's open file to its exit, so the lock stands until the replay
//!   has returned and every such `ip` has exited. A bind of an ENI holds
//!   that lock as well, from ahead of its last capture of the interface
//!   to the end of the interface's move, so no replay of another owner
//!   writes a route between that capture and the detach, which takes the
//!   interface's addresses off the host and, where no other interface of
//!   the host holds them, each main-table route whose preferred source is
//!   one of them. That lock is taken last, behind the owner lock and the
//!   device locks, and nothing is acquired under it.
//!   It waits for its holder, for 180 seconds at the most, where the owner
//!   lock and the device locks refuse at once. A replay keeps it for one
//!   route read and the route commands behind it, and a bind for the
//!   ENI's second check and the driver writes of its move. A route of the
//!   recorded key that
//!   another program adds behind the release's read can still be written
//!   over by the `replace`, since the kernel's replace writes over the
//!   first route of the key whatever device holds it. The host-wide lock
//!   does not close that case.
//!   The state directory and every entry on the way to it must reside on a
//!   local file system type.
//! - A bind and a release act on a mappings record that root or the owner of
//!   the record's state directory owns. The record's permission bits must
//!   reserve write access to the file owner. `Trusted::ruled` in `binder.rs`
//!   checks record ownership and write permissions on the descriptor opened
//!   for reading. The consult reads a record only if the directory's
//!   permission bits reserve write access to its owner and the owner's user
//!   ID differs from the overflow user ID (`Trusted::of_directory`).
//! - A file or directory under `proc` or `sys` is evidence only as the
//!   kernel's own. A mount the tool's mount table lists over one, as a
//!   container runtime's tmpfs and bind mounts are, shows the mount's text
//!   or entries at the covered path. One bind among them shows the kernel's
//!   own entries where it is the one mount below `/proc` on the way to an
//!   entry: the runtime's read-only bind of `/proc/sys` on itself, whose
//!   record names the `sys` directory of the `proc` instance mounted whole
//!   at `/proc` by its root, its parent and its device, shows the
//!   directory path lookup reaches without it, and `Host::shown` passes
//!   the paths below it as the kernel's own. The record's place, type,
//!   root, parent and device make the layout, not its access mode: the
//!   same bind ahead of its read-only remount passes as well. A path that
//!   names a `..` or that is not absolute is refused under the bind. Every
//!   other
//!   bind of a subtree covers, the runtime's read-only binds of other
//!   directories on themselves included. The admission is derived: its
//!   evidence is the kernel's path lookup, the runtimes' sources and runs
//!   of their two mount calls on one kernel family (6.12, aarch64). A
//!   mount table read inside a container is outside that evidence, and the
//!   table's other records there, the container's root, the runtime's
//!   other binds and masks and the mount at `/sys` among them, are judged
//!   as every record is. A path under a base that the table lists no mount
//!   at or below is evidence only where the base is the root of a mount,
//!   the table names that mount by its ID as the whole file system of the
//!   base's kind, and `Host::shown` passes the path from that mount's
//!   place.
//!   [`DeviceLock::acquire`] reads the owner
//!   of `/proc/thread-self`, reads `/proc/sys/kernel/overflowuid` and opens
//!   its lock entry under
//!   `/proc/thread-self/fd`, and `Host::netdev_on` reads
//!   `<attribute>` and `device` through `/proc/thread-self/fd/<n>`, where
//!   `<n>` is the device directory's file descriptor in the calling thread's
//!   own descriptor table. [`OwnerLock::acquire`] reads
//!   `/proc/sys/kernel/overflowuid`, reads the owner of `/proc/thread-self`
//!   where no lock entry stands, or where a regular lock file of the
//!   directory's owner stands with no owner write bit, and
//!   `/proc/thread-self/status` for its staging sweep, and opens a lock file
//!   that stands, and a staged record the sweep reads, through
//!   `/proc/thread-self/fd/<n>`, where `<n>` is its pin of the entry. Where
//!   the calling thread's user owns such a lock file, of one name and on
//!   its directory's mount, `acquire` sets its mode to `0o600` through that
//!   path ahead of the open.
//!   [`Host::in_initial_pid_namespace`]
//!   reads the metadata of `self/ns/pid` under the host's `proc` root. A
//!   mount over `/proc` determines what the fixed-path reads see. It also
//!   determines what the namespace check sees when the host's `proc` root is
//!   `/proc`. A bind and a release resolve every other path they read under
//!   `proc` and `sys` through `Host::shown` and refuse a covered one as
//!   unreadable; their writes under `sys` name their paths directly. The
//!   configfs listings and each process's directory are judged once for a
//!   whole check. The mount table is the one text the covers are judged
//!   by: a table that is itself another file system's text takes
//!   `CAP_SYS_ADMIN` in the tool's mount namespace to place, which is the
//!   privilege to unbind the device directly, and is outside this guard.
//! - A tool the binder starts is polled and signaled through a process
//!   descriptor only once `/proc` shows the value `pidfd_open` returned as
//!   a process descriptor of the tool's PID and a wait by PID behind the
//!   open finds a running child at the tool's PID
//!   (`tool`). The read of that record goes
//!   through `openat2`, so a tool run needs Linux 5.6 or later, below the
//!   5.14 that the ENI's capture needs, and a `/proc` that numbers the
//!   binder's PID namespace; where either is missing every open is
//!   refused: a run returns its result where the wait by PID after the
//!   open returns an exit status, and the open's error where that wait
//!   finds a running child at the tool's PID. A stop or a drop retries
//!   the open. Where the retry is refused and the subsequent wait by PID
//!   finds a running child at the tool's PID, the runner signals by PID
//!   (`tool`). The check refuses 0, which a seccomp filter's error answer
//!   returns, and each value that `/proc` does not show as a process
//!   descriptor of the tool's PID. A wait by PID finds a running child at
//!   the tool's PID, and that child is the tool itself only if the tool
//!   held its PID from the spawn to that wait. The wait also matches
//!   another child of the same process if the kernel assigns that child
//!   the tool's PID. Before a signal by PID, the
//!   runner reads the `SIGCHLD` disposition once, after that wait. Where
//!   the read finds the handler set to `SIG_IGN` or the `SA_NOCLDWAIT`
//!   flag set, the runner refuses to signal the tool by PID: a stop
//!   reports the refusal as an error and a drop ends silently. The read
//!   shows the disposition at that instant alone. Given a wait that found
//!   the tool itself, the PID still names the tool at the signal if the
//!   tool stays running or waitable from that wait through the signal,
//!   which holds while the disposition keeps exited children waitable and
//!   only the runner's waits reap the tool.
//!   Where another thread ignores `SIGCHLD` or sets it with `SA_NOCLDWAIT`
//!   between the wait and the signal, the kernel releases a tool that
//!   exits under that disposition, even if the read finds a restored
//!   disposition. Another waiter in the same process can also reap the
//!   tool between the wait and the signal. The PID can then name another
//!   process at the signal (`tool`).
//! - The supervisor of an owner process (`supervise`), which tests and the
//!   lab build alone compile, starts each incarnation as its child and reads
//!   that child's end through the process descriptor
//!   `kept_threads::descriptor::of_child` opened for it, behind that
//!   function's wait and parent check. It signals through that descriptor
//!   alone, by no process ID, and the one signal it sends is `SIGTERM`
//!   (`supervise`, `descriptor`). The kill of the lab exercise, a function
//!   of the same module that another process than the supervisor calls,
//!   sends one `SIGKILL` through a descriptor of its own, which
//!   `kept_threads::descriptor::of_process` opened for the process ID of the
//!   supervisor's record. From that open on the signal cannot move to
//!   another process; ahead of it the process is taken for that child where
//!   its start tick and its command line are the ones that record states
//!   (`supervise::exercise`).
//! - The device lock directory holds one locked budget entry per running
//!   owner. `owner_budgets` rejects a start if adding the owner's budget
//!   would push the total above the host's `MemTotal`.

mod aside;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod aside_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod attachment_change_tests;
mod authority;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod authority_mounts_tests;
#[cfg(test)]
pub(crate) mod authority_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod available_memory_tests;
mod behind_open;
#[cfg(test)]
mod behind_open_tests;
mod binder;
#[cfg(test)]
mod binder_tests;
mod block_device;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod block_device_tests;
mod boot_mark;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod boot_mark_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod capture_closing_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod capture_listing_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod changed_pci_identity_tests;
mod changes;
mod checkpoint;
#[cfg(test)]
pub(crate) mod configfs_pin_tests;
mod count;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod count_cut_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod cut_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod derived_flags_tests;
mod descriptor;
#[cfg(test)]
pub(crate) mod descriptor_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod earlier_boot_tests;
mod eni;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit)]
mod eni_classes_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod eni_listings_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod eni_preflight_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit)]
mod eni_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod eni_thread_view_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod entering_ring_tests;
#[cfg(test)]
mod entering_task_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod equated_names_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod expected_identity_tests;
#[cfg(test)]
mod fake_disk;
#[cfg(test)]
mod fake_links;
#[cfg(test)]
mod fake_neighbors;
#[cfg(test)]
mod fake_routes;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit)]
mod fault_tests;
#[cfg(any(test, feature = "measure"))]
pub(crate) mod fixture;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod fixture_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod fuse_base_tests;
mod group;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod group_hardware_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod guest_tests;
mod held_directory;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
pub(crate) mod held_directory_tests;
mod held_memory;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod held_sysfs_tests;
mod host;
mod identity;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod identity_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod identity_thread_view_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit)]
mod interrupted_listing_tests;
mod joined_threads;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod joined_threads_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod judged_walk_tests;
mod kind;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod kind_guard_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod kind_tests;
mod listing;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod listing_tests;
pub(crate) mod local_fs;
mod lock;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod lock_contention_tests;
#[cfg(test)]
mod lock_directory_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod lock_file_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod lock_held_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod lock_link_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod lock_name_tests;
#[cfg(test)]
mod lock_state_path_tests;
mod mappings;
#[cfg(test)]
pub(crate) mod mappings_tests;
mod mark_guard;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod marked_directory_tests;
mod metadata;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod metadata_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod mount_order_tests;
mod names;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod names_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod neighbor_listing_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit)]
mod network_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod next_hop_recheck_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod next_hop_refusal_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod other_format_tests;
mod owner_budgets;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod owner_budgets_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod peer_station_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod proxy_lookup_tests;
#[cfg(test)]
mod reading_label_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod reading_order_tests;
mod record_create;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod record_exchange_tests;
mod record_reads;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod record_reads_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod record_removal_tests;
pub(crate) mod record_step;
#[cfg(test)]
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
pub(crate) mod refusal_marker_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod release_listing_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod release_record_states_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod release_replay_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod release_retry_record_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod release_same_key_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod release_two_owners_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod release_volume_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod reloaded_module_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod rename_tests;
#[cfg(test)]
mod replay_control;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod replay_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod restore_second_read_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod restore_target_tests;
mod rings;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod rings_closing_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod rings_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod round_trip_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod route_listing_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod route_step_lock_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod ruled_read_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod ruled_record_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod shown_ids_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit)]
mod staging_sweep_tests;
mod starts;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod starts_tests;
// The supervisor's shell compiles for tests and under the lab cfg alone: outside its cases its one caller is a
// lab build of the owner binary, whose word `supervise` runs it and whose word `status` reads its record.
#[cfg(any(test, kestrike_lab))]
pub mod supervise;
mod tool;
#[cfg(test)]
pub(crate) mod tool_tests;
#[cfg(test)]
mod unused_again_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod uptime_tests;
mod walk;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod walk_thread_capability_tests;
mod wc;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod wc_bar_rows_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod wc_first_check_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod wc_kernel_release_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod wc_loaded_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod wc_manifest_link_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod wc_manifest_scope_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod wc_module_digest_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod wc_module_srcversion_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod wc_repeated_module_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod wc_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod wc_value_equals_tests;

pub use aside::{ESCALATE, Unmoved, move_kept};
pub(crate) use aside::{kept_record, kept_stage};
pub use authority::FreshRecords;
pub(crate) use authority::{
    ASSIGNMENT_NAME, AUTHORITY_NAME, AttachAuthority, HOST_KEY_NAME, REFUSAL_PREFIX,
    STATE_DIRECTORY_RULE, UNCONFIRMED_PREFIX, held_authority_directory, named_volatile,
    state_file_cause,
};
#[cfg(test)]
pub(crate) use authority::{authority_directory, private_read};
pub(crate) use behind_open::Opened;
#[cfg(test)]
pub(crate) use behind_open::STAND_IN_READ;
pub use binder::SESSION_SPAN;
#[cfg(any(test, kestrike_lab))]
pub(crate) use binder::private_canonical_outside_proc;
pub use binder::{
    BindError, BindRequest, Binder, DeviceState, EarlierBoot, EarlierRecord, EniRequest, Left,
    OtherRecord, PathFault, RELEASE_SCOPE, Rebound, Released, StateDirFault, StateDirRefusal,
    Unruled, VfioPosture, admit_state_dir, escaped_path, make_state_dir, mappings_path,
    prepare_state_dir, private_state_dir, shell_word,
};
#[cfg(test)]
pub(crate) use binder::{OPENED, STAND_IN_TYPE};
pub(crate) use binder::{Trusted, VFIO, owned};
pub use block_device::Part;
pub use boot_mark::{BOOT_MARK_NAME, BootMark, BootMarkRefusal, MarkedBoot};
pub(crate) use eni::ENA_PCI;
pub use eni::{Eni, EniClass, EniClasses, EniError, NetState, is_eni_id, one_station};
#[cfg(any(test, feature = "measure", kestrike_lab))]
pub(crate) use group::{GroupError, vfio_request};
pub(crate) use held_directory::{
    Alias, Misplaced, OPEN_RETRIES, Place, opened_path, past_pin, reopened_regular,
};
#[cfg(test)]
pub(crate) use held_directory::{
    CALLS, EXCHANGE_ERRNO, INTERRUPTED, PINNED, UNEXAMINED, UNREAD, UNREPORTED,
};
pub use held_directory::{HeldDirectory, reaches_held};
#[cfg(test)]
pub(crate) use held_memory::ScratchStart;
pub use held_memory::{Held, HeldMemory, HeldRanges, HeldStart, SWEPT, Standing, apart};
#[cfg(test)]
pub(crate) use held_memory::{KILLED_AT, step as removal_step};
#[cfg(test)]
pub(crate) use host::INSTANCE_MARK;
pub(crate) use host::STATUS_BYTES;
pub use host::{
    Census, Fed, Host, InstanceMark, Kernel, Started, SysfsKernel, is_cache_volume, is_volume_id,
    serial_of,
};
#[cfg(test)]
pub(crate) use identity::IDENTITIES;
pub use identity::{Controller, IdentityError, identities};
pub(crate) use identity::{
    ControllerIdentity, SerialRule, format_pci, identity_reach, identity_row,
};
pub(crate) use kind::SERIAL_MAX;
pub use kind::{DeviceKind, DeviceRequest, is_serial};
#[cfg(any(test, feature = "measure"))]
pub(crate) use lock::swept_name;
pub use lock::{
    DEVICE_LOCKS, DeviceLock, DirectoryLockRefusal, LOCK_NAME, LockNameRefusal, LockOwnerRefusal,
    OverflowUserRefusal, OwnerLock, path_still_names,
};
pub(crate) use lock::{OtherDirectory, OwnerLockShare, open_directory, overflow_uid};
pub(crate) use mappings::DISPLACED_SUFFIX;
#[cfg(test)]
pub(crate) use mappings::{
    CLEANUP_LOOK_ERRNO, CLEANUP_UNLINK_ERRNO, LINKED, MODE_KEPT, PROCFS_USER,
};
pub use mappings::{
    CROSSING, EniBinding, KEPT_ACT, KeptStaging, Mappings, MappingsError, Marks, NOT_THE_WRITER,
    NvmeBinding, left_in_place,
};
pub(crate) use mappings::{DisplacedTaken, Unconfirmed, Unlooked, Unsynced};
pub use mappings::{FORMAT_VERSION as MAPPINGS_VERSION, READS as MAPPINGS_READS};
pub(crate) use mappings::{
    Family, MAPPINGS_NAME, STAGING_SUFFIX, check_record_name, staged_record, sweep, sweep_at,
};
pub use mark_guard::{Custody, Unguarded, guarded};
pub use metadata::{Answered, ENDPOINT, Imds, LIMITS, Limits, Metadata};
pub use names::NamesRefusal;
#[cfg(any(test, feature = "measure"))]
pub(crate) use owner_budgets::node_of;
pub use owner_budgets::{BudgetsRefusal, Counted, NodePages, OwnerBudgets, Seat, Seating};
pub(crate) use record_create::Taken;
pub use record_reads::{Asked, Sysfs, bounded, record_reads};
pub use starts::{LEAST_RAN, Lost, PERIOD, Series, Span, WINDOWS, pause, series};
pub(crate) use tool::{Word, idle, raw};
pub use wc::{
    KernelFault, MANIFEST_BYTES, ManifestStep, ModuleLine, VFIO_MODULES, WcError, WcManifest,
    WcModule,
};

/// `canonical_number` accepts `b"0"` or a sequence of ASCII digits starting with `1`–`9`, provided `T::from_str`
/// accepts the spelling.
pub fn canonical_number<T: std::str::FromStr + ToString>(digits: &[u8]) -> Option<T> {
    let number: T = std::str::from_utf8(digits).ok()?.parse().ok()?;
    let spelled = digits.first().is_some_and(u8::is_ascii_digit);
    (spelled && number.to_string().as_bytes() == digits).then_some(number)
}

/// The host agent of a supervisor's process (`supervise::agent`), for a supervisor whose one read
/// (`supervise::keyed`) returned `assignment`, verified under its host's key: the agent's constructor over
/// this build's gate and `time`, with its other inputs as that constructor takes them.
///
/// The gate is a local of this function and goes to that one call (HOST-GATE of `host::gate`): a lab build
/// makes it from the assignment's qualification, and a build without the lab cfg, which compiles this
/// function for its tests alone, takes the fixture's gate behind the same verified assignment. Nothing else
/// of the shell holds, takes or returns a gate.
///
/// What the gate's caller owes, as `host::gate` states it of a lab build's qualification, and what this
/// caller does with each of the two. That the key is this host's own: the read took it under the owner lock
/// from the state directory the supervisor holds, and verified the assignment under it (ONE-READ of
/// `supervise::keyed`). That the assignment names the running instance and the volume a sequence serves:
/// the assignment names the instance the supervision's configuration names for the attachment and the
/// volume the directory's mappings record binds (AS-INTENDED of `supervise::keyed`), and the premise has no
/// further object here, since this caller runs no sequence behind the gate, admits no attach by it, and
/// writes no ownership, durability or fencing state: the gate reaches this constructor alone. The instance
/// the host shows of itself, where it shows one, is compared with nothing here and is sealed as report
/// data. A reader compares it with the assignment's instance or with the volume's listed attachment, which
/// it takes from another source: the report's entries name no instance. That the instance is the running
/// one is a child's admission to confirm.
///
/// # Errors
///
/// The constructor's.
#[cfg(any(test, kestrike_lab))]
fn supervised_agent(
    assignment: &crate::failover::assignment::AuthenticatedAssignment,
    time: &crate::host::time_namespace::Source<'_>,
    host: (crate::failover::records::Host, [u8; 16], u64),
    (watch, keys): (
        crate::failover::detect::host::WatchBounds,
        crate::host::agent::Keys,
    ),
    report: (
        crate::failover::report::Writer,
        crate::failover::report::BuildIdentity,
        Option<crate::failover::attachments::InstanceId>,
    ),
) -> Result<crate::host::agent::Agent, crate::host::agent::Unbuilt> {
    #[cfg(kestrike_lab)]
    let gate = crate::host::HostGate::lab(&crate::host::LabQualification::new(assignment));
    #[cfg(not(kestrike_lab))]
    let gate = {
        let _ = assignment;
        crate::host::HostGate::qualified()
    };
    crate::host::agent::Agent::new((&gate, time), host, watch, keys, report)
}
