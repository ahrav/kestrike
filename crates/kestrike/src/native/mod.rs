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
//!   its DMA stop by the function's own reset behind the driver's stop,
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
//!   arena stays mapped. Where the release's own stop of the port asks the
//!   supervisor, the release returns only if that `contain` returns. Where
//!   the release reaches the port's stop with the port lost, that stage
//!   returns unproven, with the device untouched and the supervisor asked
//!   for nothing again. A release held behind an expired teardown watchdog
//!   cannot return before the watchdog's worker has ended, behind a
//!   `contain` that returned or unwound on that thread, and an expiry
//!   interrupts no call in flight. Under a supervisor that parks, a
//!   release that asks or waits so does not return. One held
//!   where a start that claimed no function and attached no port could not
//!   prove the stop of a
//!   function its environment was allowed asks nothing and returns with
//!   the teardown's deadline not passed, and
//!   so does one held where a start whose caller claimed its network
//!   function attached no port and that claim's stop, or the function's
//!   reset behind it, was not shown. Behind
//!   the deadline the teardown watchdog asks for each of the two as well,
//!   and under a supervisor that parks that release does not return. A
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
//! - [`StopRequest`] is the guard of a process's stop signals for a program
//!   that holds a hosted client: while it lives, SIGTERM, and each of SIGINT
//!   and SIGHUP that its install did not find ignored, sets a record that
//!   the program's loop reads, where the signal's default action would end
//!   the process with no stop of its client.
//! - The native libraries' log lines go to one destination from ahead of
//!   the environment's first native call on, for the life of the process:
//!   one stream that SPDK and DPDK both log to, in front of a [`Handoff`]
//!   over a duplicate of descriptor 2. The stream takes a line without a
//!   wait, or drops it and counts it in its place, so no thread that polls
//!   a port and no step of a start writes a native log line to the error
//!   stream itself. The exception is a process whose start ran under a
//!   hold of the native log, as the soak's acceptance mode starts: it has
//!   no destination, and there a line SPDK logs outside the hold is still
//!   written to the error stream on the thread that logs it (the `log`
//!   module states what such a process has). The environment's first
//!   pre-init hook sets the destination up, and a start that cannot set
//!   it up is refused ([`EnvError::PreInit`]). The one wait for the
//!   destination is bounded and stands where the calling thread polls no
//!   port: an initialization that returns a refusal, the environment's
//!   finish, and the C boundary's start that is refused at its
//!   environment's stage, wait at most two seconds for the lines it holds
//!   to be written, so a process that exits right behind one of them has
//!   given a draining error stream the native lines the call produced.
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
//!   mapped memory stays held in the parked process. The bring-up's release
//!   asks for it once, ahead of its first stage. Where its thread starts, a
//!   stop of the port that does not return is contained as a stalled undo
//!   is, and a hold whose stage asked nothing has the supervisor asked all
//!   the same where the release passed its deadline by then. Where it
//!   cannot start, the release makes its stops with no watch and, where no
//!   earlier stage refused, is held at the undo, or at the environment's
//!   finish where it made no registration.
//! - The environment's probe of a network function turns its bus mastering
//!   on and programs three pieces of the environment's own hugepage memory
//!   into it that the device writes: the admin completion queue, the event
//!   queue and the register-read response buffer. None is of the arena. The
//!   bring-up's release clears that bus mastering through a port's stop,
//!   or, for a start that is refused behind its environment with no port
//!   attached, at its port's stop stage, ahead of the registration's undo,
//!   the environment's finish and the arena's release: for a start that
//!   claimed nothing through its stop of the allowed
//!   functions, which writes a function only where the start is shown to
//!   control it and reads it where not, and for a start whose caller
//!   claimed its network function through the claim's own stop of that
//!   function, behind which it resets the function through the port of
//!   the start's environment that holds it and reads the reset back, or
//!   is held there, as it is where no port of that environment holds the
//!   function; the environment's finish reaches
//!   no network function. For
//!   a port that a refused attach left open, the driver's close, where the
//!   environment's exit handler runs it at an exit through the C library's
//!   exit, frees those queues. It is no verified clear of bus mastering,
//!   and an orderly exit promises neither a reset nor a stop of the
//!   device's writes. What ends
//!   an ENA function's writes is a reset: its own, which a port's stop,
//!   the release's stop of the allowed functions and, under a claim, the
//!   release's reset behind the claim's stop make, or the kernel's at
//!   VFIO's close of the device at the process's end. Process exit is not a
//!   proof that DMA stopped: in no-IOMMU mode an exit can release that
//!   backing before VFIO's close disables bus mastering, an orderly exit
//!   through the environment's cleanup as well as an abrupt death, and a
//!   later reset does not undo that exposure. Hosts running in that mode
//!   accept this limitation explicitly. The order at an exit is read in the
//!   pinned native sources and in the kernel's stable tree at v6.12.120; the
//!   distribution's kernel is not read. A hosted start claims its network
//!   function ahead of its bring-up and is asked to show the function's bus
//!   mastering off with no request of its own pending, once where its
//!   bring-up returns, but for a stop that its release did not admit. Where
//!   its
//!   registration or its port's attach refuses, and where a refused page
//!   hold left its environment live and not ready, the bring-up's release
//!   asks that at its port's stop stage, and the function's reset read
//!   back behind it, ahead of everything it gives
//!   back, and is held there as unproven where the stop was attempted and
//!   either is not shown, as where no port
//!   of its environment holds the function. Where the teardown's deadline
//!   has passed by the return
//!   of the release's ask for its watchdog, the release's first stage is
//!   not admitted and its watchdog asks the supervisor; which stage that
//!   is follows the refusal. Behind a refused registration, and behind an
//!   environment left live and not ready, it is the port's stop: the
//!   stop is not called, the release is held there as expired, and a
//!   start whose bring-up returns
//!   counts the function as in reach with nothing asked of it. Behind a
//!   refused port's attach the caller's stage attached, so it is the
//!   caller's stop: the release is held there as expired with nothing run,
//!   ahead of the port's stop stage, and a start whose bring-up returns
//!   asks the function's stop itself, as at every other end. At every
//!   other end the
//!   start asks it where its bring-up
//!   returns at or behind its call's entry into native initialization with
//!   no stop of its port proven. Where its bring-up unwinds behind a stage
//!   that completed, the start asks it as well, whatever the release had
//!   asked or proven: an unwind shows the start no release. Either way it
//!   clears the bus mastering and
//!   reads the clear back where a port of its environment shows it to
//!   control the function, and it reads the function's command register,
//!   writing nothing, where none does. Where
//!   that is not shown, the process is held: a linked start returns
//!   `Contained` while its polling thread parks for good, and the client
//!   program's starter parks for good in its place
//!   ([`hosted`]). A caller of [`bring_up`] claims nothing: behind a refused
//!   registration, caller's attach or port's attach its release stops the
//!   allowed functions itself, or is held there, and behind a failed
//!   environment it gets no clear. On a refused port's attach that stop
//!   stands behind the caller's stop, so a release held at the caller's
//!   stop cleared no function. Where its release shows no function
//!   stopped, that caller owes the function's stop itself, by the rule
//!   that function states for its direct caller. A claim here is a claim
//!   of the start's network function by the start's caller, as a hosted
//!   start makes it; a device claim of the caller's stage
//!   ([`CallerStage::claim`]) is none, and a start that holds one is given
//!   the stop, which reads and writes no controller: the volume's controller
//!   is shown off by its own disable, read back, and the registration's count
//!   of its lease holds the release until then. A caller that claims over the network
//!   function's record alone and starts over an inventory that records a
//!   controller leaves that controller to its caller's stage: under the
//!   claim the release makes no stop of it.

#[cfg(test)]
mod arena_pool_charge_tests;
mod arrivals;
mod bringup;
#[cfg(test)]
pub(crate) mod bringup_tests;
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
#[cfg(any(test, feature = "measure", kestrike_lab))]
mod device_file;
mod dma;
mod egress;
#[cfg(test)]
mod egress_tests;
mod ena;
mod ena_reset;
#[cfg(test)]
mod ena_reset_log_tests;
#[cfg(test)]
mod ena_tests;
#[cfg(test)]
mod ended_watch_tests;
mod env;
#[cfg(test)]
mod env_latch_tests;
#[cfg(test)]
mod env_tests;
#[cfg(test)]
mod frame_held_tests;
mod handoff;
pub mod hosted;
#[cfg(test)]
mod hosted_tests;
mod log;
#[cfg(test)]
mod log_tests;
mod mempool;
#[cfg(test)]
mod mempool_forget_tests;
#[cfg(test)]
mod mempool_tests;
#[cfg(test)]
pub(crate) mod mock;
mod named;
#[cfg(test)]
mod named_tests;
#[cfg(test)]
mod owner_ports_tests;
mod pci;
#[cfg(test)]
pub(crate) mod pci_tests;
mod pin;
#[cfg(test)]
pub(crate) mod pin_tests;
mod recovery;
mod registration;
#[cfg(test)]
pub(crate) mod registration_tests;
#[cfg(test)]
mod registration_threads_tests;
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

pub use crate::net::serving::StopRequest;
pub use bringup::several::{DriveStage, LentDrive, SeveralEnded, Stays, bring_up_several};
pub use bringup::{
    CallerStage, Cause, Dataplane, DataplaneConfig, Ended, Held, MarkKeeper, OwnerPorts, PortOf,
    PortRefused, PortUp, Release, ReleaseReport, ReleaseStage, Returned, Stage, StartError,
    ValueError, Why, bring_up, short_pool,
};
#[cfg(test)]
pub(crate) use bringup::{Native, Raised, Shared, Stages, run};
#[cfg(test)]
pub(crate) use burst::port_offset;
pub use burst::{
    Burst, BurstError, BurstRefusal, BurstReport, Health, Link, Port, PortCounts, Prepared,
    TxBurst, Unproven,
};
pub use containment::{ControllerSupervisor, EndpointError, FRAME};
pub(crate) use dataplane::pci_address;
pub use dataplane::{
    DataplaneError, PATCHES, SOURCE_PORTS, StartupReport, allowed_devices, attach_port_in,
    marked_eni, owner_pools, owners_devices, start_port, stations, stop_port,
};
#[cfg(test)]
pub(crate) use dataplane::{StopFailure, watched};
#[cfg(any(test, feature = "measure", kestrike_lab))]
pub(crate) use device_file::{DeviceFile, Unopened};
pub(crate) use dma::NativeDma;
pub use dma::{DmaMode, DmaObserved, DmaPolicy, DmaReport, IovaMode, OpenRoad, OpenRoads};
pub use egress::{EgressRead, EgressReader};
pub use ena::{
    ALLOWANCES, EnaConfig, EnaPort, LEFT, Llq, MTU, PortError, PortReading, PortReport, Unclosed,
    rings_kept,
};
#[cfg(test)]
pub(crate) use ena::{CAUSE_TURNS, rx_ring_for, unkept};
#[cfg(any(test, kestrike_lab))]
pub(crate) use ena_reset::{At, DEV_CTL, DeviceRegisters, Register, reset_awaited, reset_shown};
#[cfg(test)]
pub(crate) use ena_reset::{DEV_RESET, QUEUE_ADDRESSES, RESET_IN_PROGRESS};
#[cfg(test)]
pub(crate) use env::init_tests::held_start;
pub use env::{
    Contained, EnvConfig, EnvError, Environment, Lcore, PciAddress, Registrations, Unfinished,
};
#[cfg(test)]
pub(crate) use env_latch_tests::refused_pre_init;
pub(crate) use handoff::write_signals_blocked;
pub use handoff::{Drained, Handoff, Tally, ignore_write_signals};
pub use hosted::run_client;
#[cfg(test)]
pub(crate) use hosted::runtime::in_reach;
pub use log::leave;
pub use mempool::{MempoolError, OpsReport, PacketMempool};
#[cfg(test)]
pub(crate) use mempool::{OpsState, Role};
pub use named::{DeviceNumber, LIST as HELD_PAGES, Outside, Reading};
#[cfg(test)]
pub(crate) use pci::{BUS_MASTER, MEMORY};
#[cfg(any(test, feature = "measure", kestrike_lab))]
pub(crate) use pci::{Command, nothing_pending, quiet_command};
pub use pin::{PinError, PinStep};
pub use recovery::{RecoveryEpisode, RecoveryStage, RecoveryWatch};
pub use registration::{
    ArenaRegistration, Capacity, DeviceLease, DeviceStopped, Memlock, RangeTenure,
    RegistrationError, RegistrationStep, Retained, Unregistered,
};
pub(crate) use registration::{Kept, Readiness, RegistrationId};
pub use watchdog::{Asked, Supervisor, Watchdog};
pub(crate) use watchdog::{Disarm, Reserved};
pub use wire::{Refused, RxMeta, Station, Wire, WireError};
