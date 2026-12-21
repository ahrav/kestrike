//! A hardware-oriented cache whose objects live on a block device.
//!
//! The [`storage`] module holds storage for one device volume: validated
//! configuration, checked record layout, capacity accounting and finite
//! work budgets, all without OS calls or heap allocation; and, on 64-bit
//! Linux, the owned, populated control mappings those values describe, with
//! every object held as an extent of the volume's bitmap allocator and a raw-byte
//! ledger conserved across every change, with fallible initialization,
//! exact rollback and exclusive finalization; the 32-byte record a completed
//! reservation binds into its slot, which identifies the object by its key's
//! fingerprint; and the registered lookup
//! that turns one complete key into a lease through a pinned interval, a
//! coherent snapshot, protected validation and a final live witness. On
//! Linux targets with 64-bit pointers and atomics, the [`index`] module
//! holds the concurrent index's foundations: checked geometry, the chained
//! bucket layout and its stores,
//! keyed full-key hashing, the shard sequence protocol and the reader's
//! chain scan. The `storage::device` submodule holds the storage-device
//! substrate's hugepage buffer arena and command table, and
//! [`storage::Volume`] is the one owner-thread device volume a storage
//! attaches. Objects have one payload path, the device: a fill streams its
//! record through [`storage::WritableFill::receive`] into the volume's write
//! commands and publishes only once every write succeeded, and a hit's
//! [`storage::ExtentLease`] reads the object through [`storage::Volume::read`],
//! which exposes only chunks whose header identity and checksums verified.
//!
//! The production device paths bypass the kernel. [`storage::SpdkDisk`] is
//! the SPDK NVMe poll-mode driver over an EBS volume's controller. The
//! [`native`] module holds the process's SPDK and DPDK environment, the
//! arena's registration shared by both drivers, and the DPDK ENA transport.
//! The [`bind`] module and the `kestrike-bind` tool move an owner's
//! controller and dataplane ENI to `vfio-pci` under the approved
//! write-combining modules, record them in the owner's state directory, and
//! release them.
//!
//! Each owner serves one volume from its own process, with its own
//! controller, dataplane ENI, polling core, arena and state directory; a
//! host runs N owner processes for N volumes, and a client host runs one
//! client process on its own ENI. A host runs these paths with hugepages of
//! the arena's configured size reserved, `vfio-pci` loaded in IOMMU mode,
//! or in no-IOMMU mode on an allowlisted host without a guest IOMMU, the
//! approved write-combining VFIO modules and a dedicated dataplane ENI per
//! process, and, at an owner, an EBS volume whose namespace is unmounted and
//! reserved for exclusive access by the owning process's [`storage::SpdkDisk`];
//! the bind tool and the endpoints run as root. An owner's volume of kind `ebs`,
//! the kind whose reach is shared, is a Multi-Attach io2 volume. The kind's
//! ownership rests on NVMe reservations, and its attach requires the extended
//! form of the Reservation Report, which a controller offers where
//! bit 0 of CTRATT (support for a 128-bit host identifier) is set; the attach
//! refuses a controller that reports that bit clear with
//! [`ExtendedReportUnsupported`](storage::SpdkAttachError::ExtendedReportUnsupported).
//! So the attach refuses a gp3 volume and an io2 volume without Multi-Attach,
//! which the requirement takes to report that bit clear. Under kinds `nvme` and
//! `hdd`, whose ownership is a single reach or none, the attach makes no such
//! check. The `net` module's documentation lists the production gates by
//! subject.
//!
//! On 64-bit Linux, the [`net`] module holds the network GET and PUT endpoints' substrate: exclusive owner-thread leases over the arena's packet pools, generation-checked request slots with a conserved census, shared request admission and wire routing, the checked fragment-to-buffer geometry, the one datagram seam both endpoint roles drive, which holds transmit sources until the device returns them, the frame codec, authenticated sessions, the owner and client transfer cores, the run-to-completion client endpoint, and the owner endpoint serving GETs and PUTs from a cache, a registration and a volume. Both endpoints run over the DPDK transport, and the client on its caller's thread, which polls it.
//!
//! The [`instrument`] module exposes per-thread heap counters for crate tests.
//!
//! Outside the `miri`, `kani`, `loom` and `protocol_contract` configurations,
//! an aarch64 build of the crate compiles with the `lse` target feature, so its
//! atomic read-modify-writes are LSE instructions, and an aarch64 build without
//! the feature fails to compile.

#![cfg_attr(
    test,
    allow(
        clippy::disallowed_methods,
        clippy::disallowed_types,
        reason = "unit tests can exercise host code outside the simulation harness"
    )
)]
// The crate's unit tests build as four test targets from this one module
// tree, so that no one compiler holds them all: this library target,
// `net_unit`, whose root is `net_unit.rs`, `failover_unit`, whose root
// is `failover_unit.rs`, and `storage_unit`, whose root is `storage_unit.rs`. Under `cfg(test)` the attribute
// brought in below stands ahead of the standard `#[test]` in every module
// and hands each test function to the `unit_test!` macro in scope where the
// function stands. `mod.rs` defines that macro for the tree, and a module
// that defines its own gives the tests below it to another target; each
// names the root macro of the target that keeps its tests. A root keeps its
// own target's tests as standard tests and drops the others' ahead of type
// checking. A dropped test's fixtures still compile, so a root that drops
// tests allows the dead code they leave.
//
// Clippy lints the tests and their fixtures together here: under
// `cfg(clippy)` this target keeps every test, `net_unit` and `failover_unit`
// keep none, and no allowance for dead code applies to this target.
#![cfg_attr(
    all(test, not(clippy)),
    allow(
        dead_code,
        unused_imports,
        unused_macros,
        reason = "the fixtures of the tests `net_unit`, `failover_unit` and `storage_unit` keep compile here without those tests"
    )
)]

::core::include!("mod.rs");

// The attribute and the root macros stand behind the module tree, so the
// tree's guard stays the first item of the root. The tree reaches each root
// macro by its path, `$crate::library_unit_test!`, which the `use` below it
// gives it, and the attribute through the `macro_use` prelude; neither
// depends on where in the root it stands.
#[cfg(test)]
#[macro_use]
extern crate unit_test_attribute;

#[cfg(all(test, any(clippy, debug_assertions, not(kestrike_measure_build))))]
macro_rules! library_unit_test {
    ($($test:tt)*) => { #[::core::prelude::v1::test] $($test)* };
}

// A measure build is the build of a cell recipe's measure executable, for
// which `build.rs` sets `cfg(kestrike_measure_build)`. That executable is
// started for an ignored case by exact name, so this target keeps there each
// test that carries `#[ignore]` among its attributes and drops every other one
// ahead of type checking, as a root drops another target's tests. A measure
// build with debug assertions keeps every test: the cases that stand under
// `cfg(debug_assertions)` alone then stand in its listing, by which the
// recipe refuses such an executable. The `@ignored` arms walk a test's
// attributes in order: the first keeps a test at its `#[ignore]`, with the
// attributes ahead of it in their places, the second steps over any other
// attribute, and the third drops a test whose attributes end with no
// `#[ignore]`.
#[cfg(all(test, not(clippy), not(debug_assertions), kestrike_measure_build))]
macro_rules! library_unit_test {
    (@ignored [$($ahead:tt)*] #[ignore $($reason:tt)*] $($test:tt)*) => {
        #[::core::prelude::v1::test] $($ahead)* #[ignore $($reason)*] $($test)*
    };
    (@ignored [$($ahead:tt)*] #[$($attribute:tt)*] $($test:tt)*) => {
        $crate::library_unit_test! { @ignored [$($ahead)* #[$($attribute)*]] $($test)* }
    };
    (@ignored [$($ahead:tt)*] $($test:tt)*) => {};
    ($($test:tt)*) => { $crate::library_unit_test! { @ignored [] $($test)* } };
}
#[cfg(test)]
pub(crate) use library_unit_test;

#[cfg(all(test, not(clippy)))]
macro_rules! net_unit_test {
    ($($test:tt)*) => {};
}

#[cfg(all(test, clippy))]
macro_rules! net_unit_test {
    ($($test:tt)*) => { #[::core::prelude::v1::test] $($test)* };
}
#[cfg(test)]
pub(crate) use net_unit_test;

#[cfg(all(test, not(clippy)))]
macro_rules! failover_unit_test {
    ($($test:tt)*) => {};
}

#[cfg(all(test, clippy))]
macro_rules! failover_unit_test {
    ($($test:tt)*) => { #[::core::prelude::v1::test] $($test)* };
}
#[cfg(test)]
pub(crate) use failover_unit_test;

#[cfg(all(test, not(clippy)))]
macro_rules! storage_unit_test {
    ($($test:tt)*) => {};
}

#[cfg(all(test, clippy))]
macro_rules! storage_unit_test {
    ($($test:tt)*) => { #[::core::prelude::v1::test] $($test)* };
}
#[cfg(test)]
pub(crate) use storage_unit_test;

// `cargo fmt` formats only modules declared outside macros, so this
// declaration, which no build compiles, gives it the module tree the
// `include!` above brings in.
#[cfg(any())]
#[path = "mod.rs"]
mod tree;
