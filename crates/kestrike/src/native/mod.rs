//! The process's native SPDK and DPDK environment, the arena's
//! device-facing registration, and the DPDK ENA transport.
//!
//! Invariants owned by this module:
//!
//! - One [`Environment`] exists per process. It initializes once, from a
//!   [`EnvConfig`] naming the owning thread's core, the hugepage directory and
//!   the only PCI devices the process may attach, with no shared-memory
//!   identity, and finishes once. Initialization runs the pre-init hooks
//!   (where mempool ops register), then SPDK and DPDK, then DPDK's timer
//!   subsystem, and checks that the calling thread is the configured core.
//!   Finish finalizes the timers and then the environment. A finish refused
//!   before either finalizer returns the live environment; once the timers
//!   are finalized, a watchdog expiry leaves only a [`Contained`] value,
//!   whose only operation is drop.
//! - An [`ArenaRegistration`] is the one owner of the arena's device-facing
//!   state for every device in the process. It computes explicit per-page
//!   IOVAs, registers the arena with DPDK as external memory and then with
//!   SPDK, maps it once in the default VFIO container in IOMMU mode after a
//!   device attaches, and verifies every backing page's SPDK and DPDK
//!   translation. No device may use arena memory before
//!   [`ArenaRegistration::is_ready`].
//! - Undo runs only after every attached device proved its stop: SPDK
//!   unregisters while the external memory still exists, the IOMMU mapping is
//!   removed while the devices remain attached, then the external memory
//!   unregisters. A failed or unproven step keeps the registration's
//!   [`RegistrationHold`](crate::storage::RegistrationHold), so the arena
//!   stays mapped, charged and unreleasable.
//! - The DPDK transport serves the arena's packet kinds through Rust mempool
//!   ops ([`PacketMempool`]), validates every received frame before frame
//!   parsing and sends each datagram as a header buffer chained to at most
//!   two retained read buffers ([`Burst`], [`Wire`]), each holding a device
//!   reference until the device returns it. [`Burst::over`] builds a
//!   [`Burst`] only when its port's device lease and every pool's device
//!   name one device that the registration leased. [`EnaPort`] runs the ENA port
//!   only as qualified, starts it only over a verified registration, proves
//!   its DMA stop by clearing bus mastering before the driver frees anything,
//!   and recovers in place after a reset. The dataplane functions bring a
//!   port up and down in registration order and report its startup settings
//!   ([`StartupReport`]), and [`PATCHES`] states the native patch set's digest
//!   by the linked install's record and by the build's checkout.
//! - [`bring_up`] composes those pieces for one process from one
//!   [`DataplaneConfig`]: the arena ahead of the environment, then the
//!   registration, the caller's own device ([`CallerStage`]), the port, the
//!   receive view, the packet pools and the burst. It lends the burst and
//!   the view to its caller's body and releases through one ordered path,
//!   which a stop and a failed start both run and which ends with the arena
//!   unmapped. A release stage that refuses ends that path as [`Held`]:
//!   behind an unproven stop no pool releases, no undo is attempted and the
//!   arena stays mapped. A release held behind a port's stop that stayed
//!   unproven or an
//!   expired teardown watchdog returns once the supervisor's `contain`
//!   returns, so under a supervisor that parks it does not return. One held
//!   where a start that attached no port could not prove the stop of a
//!   function its environment was allowed asks nothing and returns. A
//!   process starts once.
//! - [`run_client`] is the program `kestrike-client`: a start of a hosted
//!   client through [`hosted::start`]'s own path over that composition,
//!   with the words' own client over the port's transport, answering its request words until the service
//!   manager's stop, with the free hugepages read ahead of the start, with
//!   everything held and behind the release, and the records a host
//!   exercise reads.
//! - [`Handoff`] is the process side of a line writer that an owner's thread
//!   is given: it takes a line whole or refuses it, without a wait, and a
//!   thread of its own writes each taken line to the descriptor.
//!   [`ignore_write_signals`] sets ignored the three signals a write to a
//!   descriptor can be answered with, whose default actions end or stop the
//!   process with its custody held.
//! - Memory falls in three accounts:
//!   - The engine budget holds the Rust heap state that [`PacketMempool`]'s
//!     constructors, [`Wire::new`] and [`Burst::over`] retain:
//!     each packet mempool's boxed ops state and a payload pool's
//!     descriptor stack, out flags and descriptor memory, the burst logic's
//!     translations, routes and batch arrays,
//!     the addressing's source table and header templates, and, for a
//!     [`bring_up`], the peers' station table. The wire stage of
//!     [`bring_up`] charges the boxed station slice, behind its allocation:
//!     the stations stage builds the table ahead of the wire's peer limit
//!     and of that charge, so a start that either refuses has allocated the
//!     table and drops it. Each of
//!     these constructors charges its state to a
//!     copy of the caller's [`EngineBudget`](crate::storage::EngineBudget)
//!     before it allocates, claims a pool kind or creates a native pool, and
//!     commits the copy on success, so a composition that passes one budget
//!     charges each allocation once.
//!   - DPDK's control structures, mempool headers and device queue memory
//!     come from the host's hugepage pool, which every owner process on the
//!     host shares; the host's hugepage reservation must cover the native
//!     use of every owner process, which [`EnvConfig`] leaves unbounded per
//!     process. The transmit submission ring is not part of that queue
//!     memory: under the low-latency placement an [`EnaPort`] requires,
//!     that ring lives in the device's memory, and the host allocates its
//!     bookkeeping, its bounce buffers and a header staging buffer.
//!   - Process-level work allocates from the process heap uncharged:
//!     environment initialization and teardown, the environment's arguments,
//!     its captured probe log, an [`ArenaRegistration`]'s per-page IOVA table
//!     and readiness flag, an [`EnaPort`]'s claim of its PCI address and its
//!     reset flag, which stays allocated for the process's life, each
//!     watchdog's thread, each [`Handoff`]'s drain thread with the lines its
//!     queue holds and each
//!     [`ControllerSupervisor`]'s id, expected acknowledgement and frame
//!     buffer of up to [`FRAME`] bytes.
//! - Teardown runs under a [`Watchdog`]. Its expiry asks the [`Supervisor`]
//!   to contain the devices and host, and every later step is skipped, so the
//!   mapped memory stays held in the parked process. Process exit is not a
//!   proof that DMA stopped: in no-IOMMU mode an abrupt death can release the
//!   backing before VFIO's close disables bus mastering, and a later reset
//!   does not undo that exposure. Hosts running in that mode accept this
//!   limitation explicitly.

#[cfg(test)]
mod arena_pool_charge_tests;
mod bringup;
#[cfg(test)]
mod bringup_tests;
mod burst;
#[cfg(test)]
mod burst_poison_tests;
#[cfg(test)]
mod burst_tests;
#[cfg(test)]
mod bus_master_clear_tests;
#[cfg(test)]
mod chain_tests;
mod containment;
#[cfg(test)]
mod containment_lost_channel_tests;
#[cfg(test)]
mod containment_tests;
mod dataplane;
#[cfg(test)]
mod dataplane_tests;
mod dma;
mod ena;
#[cfg(test)]
mod ena_tests;
#[cfg(test)]
mod ended_watch_tests;
mod env;
#[cfg(test)]
mod env_latch_tests;
#[cfg(test)]
mod env_tests;
mod handoff;
pub mod hosted;
#[cfg(test)]
mod hosted_tests;
mod mempool;
#[cfg(test)]
mod mempool_forget_tests;
#[cfg(test)]
mod mempool_tests;
#[cfg(test)]
pub(crate) mod mock;
mod pci;
#[cfg(test)]
mod pci_tests;
mod recovery;
mod registration;
#[cfg(test)]
pub(crate) mod registration_tests;
mod watchdog;
#[cfg(test)]
pub(crate) mod watchdog_tests;
mod wire;
#[cfg(test)]
mod wire_checksum_tests;
#[cfg(test)]
pub(crate) mod wire_fuzz_tests;
#[cfg(test)]
mod wire_tests;

pub use bringup::{
    CallerStage, Cause, Dataplane, DataplaneConfig, Ended, Held, Release, ReleaseReport,
    ReleaseStage, Returned, Stage, StartError, bring_up,
};
pub use burst::{
    Burst, BurstError, BurstRefusal, BurstReport, Health, Link, Port, PortCounts, Prepared,
    TxBurst, Unproven,
};
pub use containment::{ControllerSupervisor, EndpointError, FRAME};
pub(crate) use dataplane::pci_address;
pub use dataplane::{
    DataplaneError, PATCHES, SOURCE_PORTS, StartupReport, allowed_devices, attach_port, start_port,
    stations, stop_port,
};
#[cfg(test)]
pub(crate) use dataplane::{StopFailure, watched};
pub use dma::{DmaMode, DmaPolicy, DmaReport, IovaMode};
#[cfg(test)]
pub(crate) use ena::CAUSE_TURNS;
pub use ena::{ALLOWANCES, EnaConfig, EnaPort, Llq, MTU, PortError, PortReport};
pub use env::{Contained, EnvConfig, EnvError, Environment, PciAddress, Unfinished};
#[cfg(test)]
pub(crate) use env_latch_tests::refused_pre_init;
pub use handoff::{Handoff, Tally, ignore_write_signals};
pub use hosted::run_client;
pub use mempool::{MempoolError, OpsReport, PacketMempool};
#[cfg(test)]
pub(crate) use mempool::{OpsState, Role};
#[cfg(test)]
pub(crate) use pci::BUS_MASTER;
pub use recovery::{RecoveryEpisode, RecoveryStage, RecoveryWatch};
pub use registration::{
    ArenaRegistration, DeviceLease, DeviceStopped, RegistrationError, RegistrationStep, Retained,
    Unregistered,
};
pub(crate) use registration::{Readiness, RegistrationId};
pub(crate) use watchdog::{Disarm, Reserved};
pub use watchdog::{Supervisor, Watchdog};
pub use wire::{Refused, RxMeta, Station, Wire, WireError};
