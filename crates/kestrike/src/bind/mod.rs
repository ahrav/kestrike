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
//!   while no process holds the owner lock, and only on the running kernel
//!   and VFIO modules the record approves. It opens a guard on the VFIO
//!   group file of each recorded device on `vfio-pci`, which the kernel
//!   grants while no process holds the group or one of its devices, checks
//!   the opened file against the group device sysfs names and the group's
//!   status, and holds every guard from before its first write through the
//!   restores. It restores exactly the recorded driver and override,
//!   verifies them, and reports each device's actual state when a step
//!   fails.
//! - The [`Mappings`] file is written atomically and records the instance,
//!   the boot, and each bound device's identity, geometry and original
//!   driver and override, and names its one format; the binder and the
//!   owner refuse a file naming any other. The owner refuses a file from another
//!   instance or boot and re-identifies the device before any payload I/O.
//! - The dataplane ENI is the one secondary interface the configured ENI ID
//!   names in the instance metadata, which lists exactly one IPv4 address
//!   for it, inside its subnet and on its device. Its permanent MAC names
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
//!   deployment. The second check reads the MTU, link state, addresses and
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
//! - Each peer's next-hop MAC comes from a `REACHABLE` neighbor entry, the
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
//!   [`Host::check_wc_mapping`] checks the ENA's write-combining BAR mapping
//!   once `vfio-pci` holds the ENA and the poll-mode driver has probed it:
//!   through the kernel's PAT table on x86_64, and through the loaded
//!   approved modules on aarch64, whose mmap sets the guest mapping's
//!   memory type.
//! - Each owner is one state directory, named by `--state-dir`, holding its
//!   [`OwnerLock`] and its mappings file; one owner per volume and N owners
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
//!   `/proc/sys/kernel/overflowuid`. A bind refuses a device
//!   that another owner's directory, when given, records. A release takes
//!   every recorded device's lock, then refuses when a given other owner's
//!   directory records one of those devices, before it restores anything.
//! - A file or directory under `proc` or `sys` is evidence only as the
//!   kernel's own. A mount the tool's mount table lists over one, as a
//!   container runtime's tmpfs and bind mounts are, shows the mount's text
//!   or entries at the covered path. [`DeviceLock::acquire`] reads the owner
//!   of `/proc/thread-self`, reads `/proc/sys/kernel/overflowuid` and opens
//!   its lock entry under
//!   `/proc/thread-self/fd`, and `Host::netdev_on` reads
//!   `<attribute>` and `device` through `/proc/thread-self/fd/<n>`, where
//!   `<n>` is the device directory's file descriptor in the calling thread's
//!   own descriptor table. [`Host::in_initial_pid_namespace`]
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
//!   open finds the tool running (`tool`). The read of that record goes
//!   through `openat2`, so a tool run needs Linux 5.6 or later, below the
//!   5.14 that the ENI's capture needs, and a `/proc` that numbers the
//!   binder's PID namespace; where either is missing every open is
//!   refused: a run whose tool has exited at the wait behind the open
//!   still returns its result, a run whose tool still runs then returns
//!   the open's error, and a stop or a drop signals that tool by PID
//!   behind a wait that found it running, as for every refused open
//!   (`tool`). The check refuses 0, which a seccomp filter's error answer
//!   returns, and each value that `/proc` does not show as a process
//!   descriptor of the tool's PID.

mod authority;
#[cfg(test)]
pub(crate) mod authority_tests;
mod binder;
#[cfg(test)]
mod binder_tests;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod capture_closing_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod changed_pci_identity_tests;
}
}
}
}
mod changes;
mod checkpoint;
#[cfg(test)]
pub(crate) mod configfs_pin_tests;
mod count;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod count_cut_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod cut_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod derived_flags_tests;
}
}
}
}
mod eni;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod eni_preflight_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod eni_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod eni_thread_view_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod entering_ring_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod entering_task_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod expected_identity_tests;
}
}
}
}
#[cfg(test)]
mod fake_disk;
#[cfg(test)]
crate::beyond_storage! {
mod fault_tests;
}
#[cfg(test)]
pub(crate) mod fixture;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod fixture_tests;
}
}
}
}
mod group;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod group_hardware_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod guest_tests;
}
}
}
}
mod held_directory;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod held_directory_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod held_sysfs_tests;
}
}
}
}
mod host;
mod identity;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod identity_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod identity_thread_view_tests;
}
}
}
}
mod joined_threads;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod joined_threads_tests;
}
}
}
}
mod kind;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod kind_guard_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod kind_tests;
}
}
}
}
mod lock;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod lock_contention_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
mod lock_directory_tests;
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod lock_link_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod lock_state_path_tests;
}
}
}
}
mod mappings;
#[cfg(test)]
pub(crate) mod mappings_tests;
mod metadata;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod metadata_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod mount_order_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod network_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod next_hop_recheck_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod next_hop_refusal_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod other_format_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod reading_order_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod record_removal_tests;
}
}
}
}
pub(crate) mod record_step;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod release_record_states_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod release_replay_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod release_retry_record_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod reloaded_module_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod rename_tests;
}
}
}
}
#[cfg(test)]
mod replay_control;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod replay_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod restore_second_read_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod restore_target_tests;
}
}
}
}
mod rings;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod rings_closing_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod rings_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod round_trip_tests;
}
}
}
}
mod tool;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
pub(crate) mod tool_tests;
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod uptime_tests;
}
}
}
}
mod walk;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod walk_thread_capability_tests;
}
}
}
}
mod wc;
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod wc_bar_rows_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod wc_first_check_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod wc_kernel_release_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod wc_loaded_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod wc_manifest_link_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod wc_module_digest_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod wc_module_srcversion_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod wc_repeated_module_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod wc_tests;
}
}
}
}
#[cfg(test)]
crate::beyond_net! {
crate::beyond_failover! {
crate::beyond_storage! {
crate::beyond_worker! {
mod wc_value_equals_tests;
}
}
}
}

pub use authority::FreshRecords;
#[cfg(test)]
pub(crate) use authority::private_read;
pub(crate) use authority::{
    ASSIGNMENT_NAME, AUTHORITY_NAME, AttachAuthority, HOST_KEY_NAME, REFUSAL_PREFIX,
    UNCONFIRMED_PREFIX, authority_directory,
};
pub use binder::{
    BindError, BindRequest, Binder, DeviceState, EniRequest, RELEASE_SCOPE, VfioPosture,
    mappings_path, prepare_state_dir, private_state_dir,
};
pub(crate) use binder::{VFIO, private_canonical_outside_proc};
pub use eni::{Eni, EniError, NetState, is_eni_id};
#[cfg(test)]
pub(crate) use held_directory::UNREPORTED;
pub(crate) use held_directory::{HeldDirectory, Place};
pub use host::{Fed, Host, Kernel, Started, SysfsKernel, is_cache_volume, is_volume_id};
pub(crate) use host::{STATUS_BYTES, serial_of};
#[cfg(test)]
pub(crate) use identity::IDENTITIES;
pub use identity::{Controller, IdentityError};
pub(crate) use identity::{
    ControllerIdentity, SerialRule, format_pci, identity_reach, identity_row,
};
pub use kind::{DeviceKind, DeviceRequest, is_serial};
pub(crate) use lock::{DEVICE_LOCKS, open_directory};
pub use lock::{DeviceLock, OverflowUserRefusal, OwnerLock};
pub(crate) use mappings::FORMAT_VERSION as MAPPINGS_VERSION;
pub use mappings::{EniBinding, Mappings, MappingsError, NvmeBinding};
pub(crate) use mappings::{MAPPINGS_NAME, STAGING_SUFFIX};
#[cfg(test)]
pub(crate) use mappings::{Unconfirmed, Unsynced};
pub use metadata::{ENDPOINT, Imds, LIMITS, Limits, Metadata};
pub(crate) use tool::{Word, raw};
pub use wc::{WcError, WcManifest, WcModule};
