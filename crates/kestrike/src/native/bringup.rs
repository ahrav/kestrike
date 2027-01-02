//! One process's dataplane from one configuration value: the stages
//! acquired in order, the transport and the receive view lent to the
//! caller's body, and one ordered release that a stop and a failed start
//! both run.
//!
//! Invariants owned by this module:
//!
//! - Up, in [`Stage`]'s order: the arena is mapped ahead of the environment,
//!   so a refused configuration leaves the process's one environment unspent;
//!   then the registration, the caller's attach, the port's attach, map and
//!   verify, the caller's check, the receive view, the header, payload and
//!   receive pools, the port's start, the peers' stations, the wire and the
//!   burst.
//! - Down, in [`ReleaseStage`]'s order: the burst gives the port back, the
//!   caller's stage gives its stop proof, the port stops with its proof, the
//!   receive, header and payload pools release behind that proof, the
//!   registration takes the port's proof and is undone, the port closes on
//!   the undo's proof, the caller's stage
//!   detaches, the environment finishes, the view drops and the arena
//!   releases last. The undo stands ahead of the port's close because the
//!   close takes the undo's proof.
//! - A failure at any stage runs the release stages of what was acquired, in
//!   that order, and returns the stage's error with the release's outcome.
//! - A refused release stage ends the release there, and no later stage
//!   runs. What that stage and the later ones release stays held for the life
//!   of the process: behind an unproven stop the port keeps its lease, every
//!   pool stays allocated, so each packet kind stays served, the
//!   registration keeps its hold and the arena stays mapped; a refused pool
//!   release, a retained undo and an expired watchdog hold the same way. A
//!   started port that a refusal ahead of its stop leaves running stops as
//!   its drop stops it. A held release unmaps nothing: the call leaks the
//!   arena's value with its platform, so no platform's drop runs and the
//!   mapping stays whatever that drop would do. The one unmap call a held
//!   release can follow is the arena's own, at
//!   [`ReleaseStage::ArenaRelease`], where the kernel refused it. The
//!   supervisor is the caller's: the port and the
//!   watchdog ask it to contain, and what containment does is the caller's
//!   to decide.
//! - A start reserves the worker of its teardown watchdog once, ahead of
//!   its first stage, so ahead of the environment's probe: the thread,
//!   its name and the state it shares are allocated while no device can
//!   write, the reservation returns only once the worker stands in its
//!   first wait, so the new thread's own start lies there as well, and a
//!   reservation that is refused refuses the start there
//!   ([`StartError::Watchdog`]), with nothing mapped and nothing probed.
//!   A release begins that watchdog's deadline once, where it begins, by
//!   a stamp of the clock that allocates nothing: ahead
//!   of the burst's hand-back, where the body handed its transport back;
//!   ahead of the caller's stop, where the body handed the port back
//!   itself or a stage behind the caller's attach refused; and ahead of
//!   the port's stop stage, where no caller's stage attached. Where a body
//!   began the deadline itself, ahead of a stop of the port that it makes
//!   ahead of its return, the release begins none and goes on under that
//!   one. Every stage
//!   from there through the checkpoint of
//!   the environment's finish stands under it, the port's stop among
//!   them: where one does not return, the watchdog asks the supervisor to
//!   contain at its deadline, and the release, which stands in that call,
//!   gives nothing back. The burst's hand-back is made whatever the clock
//!   reads, behind an expiry as well, since it is the act that gives the
//!   release its port, and every stage behind it is admitted only inside
//!   the deadline. The gate is a read of the clock ahead of a stage and no
//!   entry into it: a call it admitted runs to its return. A
//!   stop that a body makes of a port it took back itself stands ahead of
//!   the release, under no deadline, unless the body began the release's
//!   deadline ahead of it ([`Teardown::begin`]), as the hosted client's
//!   body does ahead of its burst's hand-back, whose settling of a frame
//!   set aside stops the port. A start of several owners reserves
//!   no worker: it arms its watchdog where it takes one, behind its stops.
//! - Every exit behind the teardown watchdog's arming reads the deadline.
//!   A release that runs to its end reads it at the environment's finish,
//!   and a stage the deadline passed ahead of is
//!   not admitted. Such a hold starts no stage, and a port the release
//!   still holds is dropped there. A port that was never given a receive
//!   pool, as one whose start a stage ahead of that start refused, posted
//!   no receive buffer, and its drop stops and resets nothing: the function
//!   keeps what the probe and the driver's configure left it, and the
//!   start's caller reads such a hold as a function in reach. Where that
//!   port holds its receive pool, because it still runs, as ahead of
//!   the caller's stop and of the port's stop stage, or because its start
//!   failed behind the pool's pointer, at a queue's setup or at the
//!   device's start, its drop attempts a
//!   stop with no watch, since the expired watchdog asks no second time: a
//!   clear of the function's bus mastering that fails runs neither the
//!   driver's stop nor the function's reset, a driver's stop that fails
//!   runs no reset, and a port that holds its lease and whose stop fails
//!   so asks the supervisor itself. The watchdog's latch of an expiry and
//!   its asking are two acts, the second on its own thread, so that drop
//!   can come ahead of the asking. Behind its stop
//!   the port drops with no act. So a stop of the port that returns proven
//!   behind the deadline releases no pool: the release is held at the next
//!   stage that
//!   exists, as expired at the first pool the start made, and where it
//!   made none at the undo, which is called and refuses with the
//!   watchdog's step as the registration's cause. The undo and the
//!   environment's finish have no gate ahead of them: each is entered
//!   whatever the clock reads, and its native call is admitted only inside
//!   the deadline, by a read inside its own dispatch. The finish refuses a
//!   registration that is still counted first, ahead of that read, and the
//!   release then reads the deadline at that refusal's return, outside the
//!   dispatch. A stage that refuses
//!   reads the deadline at its return, behind the drop of a port the
//!   refusal left running: where the deadline has passed by then, the
//!   watchdog asks the supervisor to contain before the release returns,
//!   and the held outcome keeps the stage and its own cause. An unwind out
//!   of a watched stage reads the deadline as well: each frame of the
//!   release holds the watchdog in a value whose drop makes the final
//!   checkpoint, and the unwind drops that value behind the port that the
//!   unwound stage still held, so behind that port's own drop. Where the
//!   clock has crossed by then and the worker has not yet published the
//!   expiry, the checkpoint latches it, and the watchdog asks the
//!   supervisor to contain before the unwind leaves the frame. That
//!   asking does not show that a stop in flight finished. A port whose stop
//!   fails in the release asks the supervisor itself, on the calling
//!   thread, as it does under a recovery's watch; the watchdog asks beside
//!   it only at or behind its own deadline, which runs from the release's
//!   arm, and on its own thread. A port that reaches the release already
//!   lost asked at its loss and asks no second time there, so a release
//!   that then ends inside its deadline adds no asking. The recovery's
//!   watch that a hand-back arms, over a read of the port's count that is
//!   still out, is a further asker at its own deadline.
//! - A release makes no stop of a port that reaches it stopped, so it
//!   writes no register of a stopped port's function. It takes the proof
//!   such a port holds. A stopped port that holds no proof, as where the
//!   body took it, holds the release at [`ReleaseStage::PortStop`] as
//!   unproven: the release calls no stop of it, releases no pool, undoes
//!   nothing and unmaps nothing.
//! - A caller lease that remains registered after the caller's stop holds
//!   the release at [`ReleaseStage::CallerStop`]: the port's stop stage,
//!   every pool's release and the undo do not run, and a started port stops
//!   as its drop stops it, with its lease kept. A proof of the port's own
//!   device that the caller's stage returns retires the port's lease and
//!   none of the caller's. A lease that a caller's failed attach kept holds
//!   the release at [`ReleaseStage::Undo`], behind the proven stop of the
//!   functions, where the release makes one, with no undo attempted.
//! - A start that claimed no function and that its registration, its
//!   caller's attach or its port's attach refuses holds no port, and the
//!   environment's probe can have enabled the network function it was allowed.
//!   Its release stops that
//!   function itself, at [`ReleaseStage::PortStop`], under every DMA
//!   policy, behind the caller's stop and ahead of the
//!   undo, the environment's finish and the arena's release. It writes the
//!   function only where a port of the environment's ENA driver at its
//!   recorded address shows the start to control it. Such a
//!   function is cleared and then reset through that port. A
//!   function with no control shown takes no write and counts as stopped
//!   only where its bus mastering reads off and it then shows no request
//!   pending. The
//!   dataplane's stop ([`stop_allowed`]) says which recorded function
//!   is opened at all. A stop that gives no proof holds the release there
//!   as unproven, so nothing is undone,
//!   finished or unmapped behind a function that may still reach memory,
//!   and, with the teardown's deadline not passed, nothing asks the
//!   supervisor to contain: the caller reads the hold. An
//!   exit is no such proof, so a refused start does not leave the stop to
//!   its process's end. On a refused port's attach the stop stands behind
//!   the caller's stop: a release held at [`ReleaseStage::CallerStop`]
//!   made no stop of the functions, and is held, so nothing is given
//!   back. A claim here is a claim of the start's network function by
//!   the start's caller, as a hosted start makes it. A device claim of the caller's stage
//!   ([`CallerStage::claim`]) is none, and the stop reads no controller: the
//!   volume's controller is shown off by its own disable, which the caller's
//!   stage reads back ahead of its stop proof, and a lease of it that the
//!   registration counts holds the release. A start
//!   whose caller claimed its network function, as
//!   a hosted start's does, is given no stop of the allowed functions:
//!   at the same stage, on each of the four refusals that reach it, the
//!   three above and an environment that a refused page hold left live
//!   and not ready, its release asks the
//!   claim's own stop of that function ([`Stages::stop_function`]), once,
//!   and behind a stop that is shown the function's own reset through the
//!   port of its environment that holds it, read back
//!   ([`Stages::reset_function`]), both ahead of the undo, the
//!   environment's finish and the arena's release. NO MEMORY THAT A DEVICE
//!   CAN STILL WRITE IS GIVEN BACK: bus mastering that reads off does not
//!   show that the device writes no more, and its reset read back does.
//!   Where the stop and the reset are shown the release names the stage
//!   and goes on; where either is not, the release is held there as
//!   unproven, with nothing
//!   undone, finished or unmapped, as for a start that claimed nothing.
//!   THE TWO SHAPES of that reset: a function that a port of the start's
//!   environment holds is reset through that port; one that no such port
//!   holds has no reset to show, so the release is held, also where its
//!   bus mastering reads off with no request pending, and whatever the
//!   environment's log shows of a probe. So under a claim no release goes
//!   on from this stage without a reset read back.
//!   Under a claim the stage speaks of the network function alone, and a
//!   controller such a start records beside it is left to its caller's
//!   stage. The caller shows the claimed function stopped itself at every
//!   end this stage does not cover, a release held at
//!   [`ReleaseStage::CallerStop`] by the caller's own refusal among them,
//!   so the function is asked
//!   once a start whose bring-up returns ([`Custody`]), but for a stop
//!   that is not admitted. The stage makes either stop, of the allowed
//!   functions or the claim's own, only where the release admits it:
//!   where the teardown's deadline has passed by then, as behind a
//!   caller's stop that returned late, neither stop is called, the
//!   release is held at the stage as expired, and the function stands as
//!   the probe left it, asked by nobody: the caller of a start whose
//!   release its deadline held here, or at the caller's stop ahead of
//!   here, counts the function as in reach and asks no stop in the
//!   release's place, with a port attached or with none, since a stop
//!   shows no reset. So three ends stand apart at this
//!   stage: a stop proven, a stop attempted and unproven, and a stop not
//!   admitted. Both holds give nothing back.
//! - One start per process: a start reserves the process's one environment
//!   through the environment's own latch ahead of the arena's stage, so a
//!   start that passed the inventory's check, the value check and its
//!   caller's claim in a process whose latch is set, by an earlier start's
//!   environment or by a start that holds its reservation at that moment,
//!   returns [`StartError::Second`] and reaches no stage. The environment's
//!   stage spends the reservation once its configuration checks pass. A
//!   start that ends ahead of that stage gives the reservation back, so a
//!   refused configuration and a refused arena leave the process's one
//!   environment unspent; a start whose environment stage refuses its
//!   configuration gives it back behind its arena's release, so no other
//!   start is admitted while that arena is mapped. A start that unwinds
//!   ahead of the environment's stage keeps its reservation, wherever the
//!   unwind began, and the process stays latched: an unwind behind the
//!   arena's stage, as out of the caller's `completed` there, leaks the
//!   arena mapped, and one ahead of it leaves the process latched with
//!   nothing mapped.
//! - The inventory is checked ahead of everything: a start whose mappings
//!   are another instance's or another boot's, or on a host whose identity
//!   is unreadable or stands under a mount, or whose mount table cannot be
//!   read or fails its check, returns [`StartError::Inventory`] with
//!   nothing reserved and nothing acquired. The environment's probe maps,
//!   enables and resets each device the inventory names, so the check
//!   stands ahead of it; the port's attach checks again.
//! - A client's start is held to a client's inventory. A caller's stage
//!   that brings no device beside the port
//!   ([`CallerStage::brings_device`]) is a client's, and behind the
//!   inventory's check its start returns [`StartError::Role`], with
//!   nothing reserved and nothing acquired, unless the inventory records a
//!   network interface and no storage controller ([`client_inventory`]).
//!   The environment's list is made of every device the inventory records,
//!   with no role, so this check is what keeps an owner's controller off a
//!   client's list and out of the probe. A stage that brings its device is
//!   held to no such rule.
//! - After the inventory's check and the role's, the coordinator calls
//!   [`DataplaneConfig::check_values`] before the caller's claim and the
//!   reservation: a start whose reserve, payload descriptor count or batch
//!   the check refuses returns [`StartError::Value`] with nothing acquired.
//!   When the coordinator takes the reservation itself, it calls the check
//!   before reading the process's latch, so the start returns `Value` in a
//!   process whose latch is set as well. A caller that already holds the
//!   reservation handles a second start before invoking the coordinator.
//! - The start's DMA policy is held to the host's posture ahead of the
//!   arena. Behind the inventory's check, the caller's claim, the
//!   reservation, the core's read and the arena configuration's
//!   validation, a start that keeps the boot's mark reads it; behind that
//!   read, and ahead of that mark's lay and of the arena's stage,
//!   a start reads
//!   two things ([`Stages::observed`]): whether the kernel's IOMMU class
//!   lists a guest IOMMU unit, and whether VFIO runs in no-IOMMU mode. Where
//!   they show the no-IOMMU posture it also reads whether the kernel moves a
//!   huge page by itself, by the registration's own rule
//!   ([`frames_held`](super::dma::frames_held)). It
//!   asks the registration's rule whether any decided address mode would
//!   be admitted for them under its policy ([`DmaObserved::admitted`]).
//!   Where none would, the start returns [`StartError::Dma`] with its
//!   readings and its reservation given back, and reaches no stage:
//!   nothing is mapped, a start that keeps the boot's mark lays none,
//!   and the environment, whose probe maps, enables
//!   and resets each device the inventory names, is given no address. The
//!   read acquires nothing. Over the native binding it is a read of the
//!   calling thread's mount table, by which no mount covers the kernel's
//!   IOMMU class, a directory read of that class, `/sys/class/iommu`, and
//!   a read of one byte of VFIO's module parameter
//!   `enable_unsafe_noiommu_mode`, and under the no-IOMMU posture a read of
//!   `/proc/meminfo` and of one or two entries of `/proc/sys/vm`, each
//!   behind that mount table, which calls no native library:
//!   it opens no VFIO container, group or device and no PCI resource,
//!   changes no driver binding and writes no entry of the host. It
//!   refuses nothing the registration would admit, since both ask the one
//!   rule ([`DmaMode::select`](super::dma::DmaMode::select)). It admits
//!   what the registration can still refuse: the environment chooses the
//!   effective address mode, and VFIO's parameter can change between the
//!   two reads, so the registration's own check of the mode stands.
//! - On a posture that gives a device frames the pin stands ahead of the
//!   environment. Behind the arena's stage and ahead of the environment's,
//!   a start whose first read showed no guest IOMMU unit and VFIO in its
//!   no-IOMMU mode pins the arena's pages at their frames and gives the
//!   native libraries their page hold ([`Stages::pin`]). A pin that fails
//!   returns [`StartError::Pin`] with the
//!   arena released and the environment given no address, as a refused
//!   arena does. WHO LAID THE RING ENDS IT: [`Stages::pin`] tells whether
//!   its call made the process's ring, and the start ends a ring it made
//!   ahead of the arena's release ([`Stages::unpin`]), where the
//!   environment finished or its initialization made no native call. Behind
//!   an initialization that may have probed and that no finish followed,
//!   the arena's range alone leaves the table, and the libraries' pages
//!   stay pinned for the life of the process. A ring the environment's own
//!   initialization made is the environment's, whose finish ends it. A
//!   release that holds ahead of the arena's release reaches no
//!   [`Stages::unpin`], so the ring and its pins stand; one that holds at
//!   the arena's release has ended them, behind the devices' proven stop.
//! - A page hold refused inside an initialization that returned 0 leaves
//!   the environment live and not ready
//!   ([`Environment::unheld`](super::env::Environment::unheld)). The start
//!   ends as [`StartError::Environment`] with that hold's name, by the
//!   release of a start that attached no port: the stop of the functions
//!   the environment was allowed, at [`ReleaseStage::PortStop`], then the
//!   environment's finish behind that proof. A stop that gives no proof
//!   holds the release there, with the environment live, the ring standing
//!   and the arena mapped.
//! - With [`MarkKeeper::Start`], `run` writes the boot mark before the arena stage maps device memory. After a successful release, `lifted` attempts removal if the report records [`ReleaseStage::PortStop`], the arena stage failed, or the environment refused the start before probing. A start that claimed the network function alone beside a recorded controller keeps its mark where the registration or the caller's attach refuses it, and where a refused page hold left its environment live and not ready. A retained mark blocks later starts in the same directory during the same boot.
//!
//! [`Stages`] binds each acquisition and release. [`Native`] binds the
//! process's SPDK and DPDK calls; a test binds a script, so every branch of
//! the one coordinator runs without native environment state.

use std::cell::Cell;
use std::ffi::{CStr, CString};
use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use spdk_sys as sys;

use super::burst::{Burst, BurstError, BurstRefusal, Port, Unproven};
use super::dataplane::{
    Claimed, DataplaneError, POOLS, StartupReport, Unstopped, allowed_devices, attach_port_in,
    claim, current, owner_pools, owners_devices, start_port, stations, stop_allowed, stop_port,
};
use super::dma::{DmaObserved, DmaPolicy, DmaReport};
use super::ena::{
    EnaPort, PortError, PortReading, Unclosed, identified, registers_at, unkept, unmarked,
    unported, unreset, unstopped,
};
use super::ena_reset::DeviceRegisters;
use super::env::{
    EnvConfig, EnvError, Environment, Lcore, PciAddress, Registrations, Reservation, Unfinished,
    echo, probe_words, probed,
};
use super::handoff::Handoff;
use super::mempool::{MempoolError, OpsReport, PacketMempool};
use super::pci::Command;
use super::pin::{self, PinError};
use super::recovery::RecoveryWatch;
use super::registration::{
    ArenaRegistration, DeviceId, DeviceLease, DeviceStopped, RegistrationError, Retained,
    Unregistered,
};
use super::watchdog::{Reserved, Supervisor, Watchdog};
use super::wire::{Station, Wire, WireError};
use crate::bind::{BootMark, HeldStart, Host, Mappings, NodePages, OwnerLock};
use crate::net::{PacketPool, PacketPoolError};
use crate::storage::{
    ArenaFailure, BufferArena, BufferConfig, BufferConfigError, EngineBudget, InitError, InitPhase,
    OsCode, Platform, PoolKind, Region, ReleaseBlocked, Released, RetainedMapping,
    ValidatedBufferConfig,
};

mod owner_ports;
mod port;

pub use owner_ports::{OwnerPorts, PortOf, PortRefused, PortUp, Why};
#[cfg(test)]
pub(crate) use owner_ports::{Raised, Shared};

/// What one start is configured with, beside its arguments. The value is
/// plain: [`BufferConfig::validate`] checks the arena's part, and every other
/// field reaches the stage that uses it as given.
/// [`check_values`](Self::check_values) rejects an invalid configuration
/// value before the first stage begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataplaneConfig<'a> {
    /// The arena's pools with their page size and nodes: the packet kinds,
    /// and the kinds the caller's role needs.
    pub arena: BufferConfig<'a>,
    /// Buffers of the arena's packet receive pool, which bound the port's receive ring.
    pub receive: u32,
    /// Receive buffers the view keeps from data use.
    pub reserve: u32,
    /// Descriptors of the payload pool.
    pub descriptors: u32,
    /// Datagrams one transport call carries at most.
    pub batch: usize,
    /// This host's base UDP port.
    pub port: u16,
    pub hugepage_dir: &'a Path,
    /// The start's DMA policy. The start holds it to the host's posture
    /// ahead of its arena, where a posture it does not admit ends the start
    /// with [`StartError::Dma`], and hands it unchanged to the registration's
    /// stage, which holds the environment's address mode to it.
    pub dma: DmaPolicy,
    /// The deadline of each in-place recovery of the port.
    pub recovery: Duration,
    /// The teardown watchdog's deadline. A start of [`bring_up`] reserves
    /// the watchdog's worker once, ahead of its first stage, and its release
    /// begins the deadline ahead of its own first stage: it covers every
    /// stage from there through the checkpoint of
    /// the environment's finish: the burst's hand-back, the caller's stop,
    /// the port's stop with the pools' release, the undo, the port's close,
    /// the caller's detach and the finish up to that checkpoint. A start of
    /// several
    /// owners arms it later: ahead of the undo, behind the stops of its
    /// owners' ports and behind a refused start's stop of its functions, or
    /// ahead of the environment's finish where it made no registration. Its
    /// worker decides expiry and then asks
    /// the supervisor to contain, as two acts: a covered stage behind the
    /// burst's hand-back is not admitted once the deadline has passed, by a
    /// read of the clock ahead of it that interrupts no call already
    /// admitted, and a finish that disarms the watchdog first
    /// completes with nothing asked. So the deadline is the threshold from
    /// which containment is asked and no bound on when that asking is
    /// delivered: the worker latches the expiry under its lock and asks
    /// when it is next scheduled. It bounds neither how long a release
    /// takes nor when the call returns, and
    /// a value below what a right release takes has containment asked for
    /// one. By the sums of the source's constants, which are no readings of
    /// a run, the pauses a stop of the port asks for sum to 8.19 s on the
    /// road where the function's own reset is shown behind every pause of
    /// its waits, and to 30.17 s on the longest road counted, where that
    /// reset is not shown once its read-back's wait has run out and the
    /// kernel's reset follows with every pause of its clear, of its 21
    /// read-backs and between them (`PENDING_READS` and `PENDING_PAUSE` of
    /// `native/pci.rs`, `reset_awaited` and `kernel_reset_behind` of
    /// `native/ena_reset.rs`). The driver's native calls, the kernel's
    /// write of the reset and a caller's stop come on top: set the value
    /// above them. Behind a refused start whose caller claimed its network
    /// function, the function's reset at the port's stop stage stands
    /// under the same deadline, behind the claim's stop: each of its two
    /// waits pauses, while status reads succeed, until the device's
    /// status reads as the wait wants or
    /// its pauses reach or pass the reset timeout the device states
    /// (`reset_awaited`), so the pauses of one wait can sum to a little
    /// more than that timeout, by less than its last pause. Size the
    /// value for that whole stage, the claim's stop and both waits with
    /// the reads around them. The bring-up holds the value to no such
    /// minimum.
    pub teardown: Duration,
    /// Each peer's address and base UDP port, in [`PeerId`](crate::net::PeerId) order.
    pub peers: &'a [(Ipv4Addr, u16)],
}

/// Each variant identifies the field that failed [`DataplaneConfig::check_values`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueError {
    /// The reserve is at or above the positive count of the arena's packet receive pool, which the view's stage would refuse.
    Reserve,
    /// The payload pool is given no descriptor, which its stage would refuse.
    Descriptors,
    /// The batch is zero, which the burst's stage would refuse.
    Batch,
}

impl DataplaneConfig<'_> {
    /// The view requires `reserve` below the count of the arena's `PacketReceive` pool, the payload pool requires `descriptors > 0`, and the burst stage requires `batch > 0`.
    /// When the first `PacketReceive` pool has count zero or the arena has no `PacketReceive` pool, `check_values` proceeds to `descriptors` regardless of `reserve`.
    ///
    /// # Errors
    ///
    /// If multiple fields fail, `check_values` reports the first in this order: `reserve`, `descriptors`, `batch`.
    pub fn check_values(&self) -> Result<(), ValueError> {
        let mut pools = self.arena.pools.iter();
        let receive = pools.find(|pool| pool.kind == PoolKind::PacketReceive);
        let receive = receive.map_or(0, |pool| pool.count);
        if receive != 0 && self.reserve >= receive {
            return Err(ValueError::Reserve);
        }
        if self.descriptors == 0 {
            return Err(ValueError::Descriptors);
        }
        if self.batch == 0 {
            return Err(ValueError::Batch);
        }
        Ok(())
    }
}

/// An acquisition stage, in the order a start runs them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Arena,
    Environment,
    Registration,
    /// The caller's stage attaches its device beside the port.
    CallerAttach,
    PortAttach,
    Map,
    Verify,
    /// The caller's stage checks its device over the verified registration.
    CallerCheck,
    View,
    HeaderPool,
    PayloadPool,
    ReceivePool,
    PortStart,
    Stations,
    Wire,
    Burst,
}

/// A release stage, in the order the one release path runs them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseStage {
    /// The burst gives the port back. A burst that holds a quarantined chain
    /// whose recovery deadline has not passed settles it here by stopping
    /// the port, ahead of the caller's stop; the port's stop then takes the
    /// stopped port's proof. A proven settling stop returns the packets the
    /// device held, and the chain, to their pools; an unproven one leaves
    /// the chain charged to its pools and has asked the supervisor to
    /// contain. Neither releases a pool: the pools and the undo wait on
    /// each proof.
    PortBack,
    /// The caller's stage gives its stop proof, which the registration takes.
    /// The stage completes when the registration counts no leased device
    /// beside the port's. A proof of the port's own device counts for the
    /// port's lease alone.
    CallerStop,
    /// The port stops with its proof. A port that arrives stopped, by its
    /// body or by the burst's settle, gives the proof it holds and is not
    /// stopped again. A start that claimed no function, refused behind its
    /// environment's stage with no port attached, stops here the network
    /// function the environment was
    /// allowed, where it stands on `vfio-pci` or on no driver: it
    /// clears the bus mastering of one that the start is shown to control and
    /// resets it through the port that holds it; one with no
    /// control shown takes no write and passes only where its bus mastering
    /// reads off and it then shows no request pending. A function on a UIO
    /// driver makes the stop unproven, with
    /// nothing opened. A start whose caller claimed its network function,
    /// refused the same way, asks here the claim's own stop of that
    /// function in the place of that stop
    /// ([`Stages::stop_function`]) and, behind a stop that is shown, the
    /// function's reset through the port that holds it, read back
    /// ([`Stages::reset_function`]), and is held here where that reset is
    /// not shown or no port of the environment holds the function: under
    /// a claim the stage speaks of the
    /// network function alone.
    PortStop,
    ReceivePool,
    HeaderPool,
    PayloadPool,
    /// The registration takes the port's proof and is undone.
    /// A lease that a caller's failed attach kept ends the release here, behind the functions' stop, where the release makes one, with no undo attempted.
    Undo,
    PortClose,
    CallerDetach,
    EnvironmentFinish,
    ViewDrop,
    ArenaRelease,
}

impl ReleaseStage {
    /// How many stages a release has. Each runs at most once in a release, so the list of the stages that ran holds no more.
    const COUNT: usize = Self::ArenaRelease as usize + 1;
}

/// Why a start did not reach its body: the stage that refused, holding that
/// stage's error. `E` is the caller's stage's error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError<E> {
    /// The inventory is another instance's or another boot's, or the
    /// host's identity is unreadable or stands under a mount, or the
    /// calling thread's mount table cannot be read or fails its check; no
    /// stage ran and this start reserved nothing.
    Inventory(DataplaneError),
    /// The caller's stage brings no device beside the port, so the start is a client's, and the inventory is no
    /// client's: it records a storage controller, as an owner's does, or no network interface. Holds the line
    /// of each of the two the inventory met, the controller's first, joined by `; `; no stage ran, this start
    /// reserved nothing and the environment was given no address.
    Role(String),
    /// The caller's stage refused its claim of its device, as where the PCI pair at the recorded address is not
    /// the recorded one; no stage ran, this start reserved nothing and the environment was given no address.
    CallerClaim(E),
    /// A value [`DataplaneConfig::check_values`] refuses: a reserve at or above the positive count of the arena's
    /// receive pool, zero payload
    /// descriptors or a batch of zero. The check runs behind the inventory's and the role's and ahead of the caller's
    /// claim; no stage ran. On value failure, the start returns before reading the process's reservation and drops any
    /// caller-supplied reservation unspent. A corrected retry returns [`Second`](Self::Second) if another start
    /// holds or has spent the process's reservation.
    Value(ValueError),
    /// Another start of the process holds or spent its one environment; no stage ran.
    Second,
    /// The calling thread's core is unreadable; no stage ran.
    Core,
    /// The arena's configuration is invalid; nothing was mapped.
    Config(BufferConfigError),
    /// The start's DMA policy admits no address mode on the host's posture,
    /// read ahead of the lay of the boot's mark and of the arena: for the two
    /// observations this holds, the
    /// registration's rule refuses VA and PA alike, whichever the
    /// environment would choose; or the posture is the no-IOMMU one and the
    /// kernel may move a huge page by itself, whose words
    /// [`DmaObserved::movable`] holds. No stage ran: nothing was mapped, a start
    /// that keeps the boot's mark laid none, the
    /// environment was given no address, so no device was probed, and this
    /// start gave its reservation back.
    Dma(DmaObserved),
    /// Under [`MarkKeeper::Start`], if `admit_boot` or `lay_boot_mark` refuses the start, `run` returns the reservation before reporting `BootMark`, before the arena stage. `BootMark` stores the refusal's display text to preserve `StartError`'s `Clone` and `Eq` implementations: `BootMarkRefusal::Step` contains an `io::Error`.
    BootMark(String),
    /// The worker of the teardown watchdog could not start, by the kind of the system's error. The start reserves that worker ahead of the mark's lay and of every stage, so ahead of the environment's probe: no stage ran, nothing was mapped, a start that keeps the boot's mark laid none, no device was probed, and this start gave its reservation back.
    Watchdog(std::io::ErrorKind),
    Unheld,
    Arena(ArenaFailure),
    /// When `guest_iommu` is `Some(false)`, a pinning error sends startup directly to arena cleanup before environment initialization. Cleanup attempts to release the arena.
    Pin(PinError),
    /// The environment's initialization failed. A failure behind a started
    /// EAL leaves the EAL started: the arena's release is safe, since
    /// nothing registered it, and a later start needs a fresh process.
    /// Where the network function may have been probed, a direct caller
    /// ends its process only as THE DIRECT CALLER'S RULE of [`bring_up`]
    /// lets it. The release
    /// report then covers the arena alone, and the pages the EAL holds
    /// become free at the process's exit, not at the arena's release. Such
    /// a failure can stand behind the EAL's probe of the network function,
    /// which turns the function's bus mastering on, and this release stops
    /// no function: neither the failure nor a cleanup at the process's
    /// exit proves the device's writes stopped.
    /// A
    /// refused configuration ([`EnvError::Config`]) started nothing and
    /// leaves the process's one environment unspent, and so does a posture
    /// the environment could not read. A page hold refused inside an
    /// initialization that returned 0 ([`EnvError::Pin`] at
    /// [`PinStep::Page`](super::pin::PinStep::Page)) left the environment
    /// live: its release stops the functions the environment was allowed,
    /// at [`ReleaseStage::PortStop`], for a start that claimed nothing,
    /// and for a start whose caller claimed its network function asks
    /// there the claim's own stop and that function's reset, as behind a
    /// refused registration ([`Registration`](Self::Registration)); it
    /// finishes the environment behind
    /// that proof, or is held there as unproven, or as unported
    /// ([`Cause::Unported`]), or, where the teardown's
    /// deadline has passed by that stage, as expired with the stop not
    /// called. The hold is unported only where each of these holds: the
    /// start claimed nothing, holds no lease and keeps a directory of
    /// its own for its memory's files; its network function shows no
    /// port at its recorded address; no reading of the host's posture
    /// shows a guest IOMMU unit or VFIO in another mode than its
    /// no-IOMMU mode; and the environment's log shows the function's
    /// probe or is empty. Where a reading shows either, as on a host
    /// with an IOMMU, a function with no port does not count as probed.
    /// A stop that fails under a claim
    /// is unproven on every host. Under such a claim the
    /// stage speaks of the network function alone: a controller that the
    /// start records beside it was given to the probe as well and takes
    /// no stop of this release, whose caller's stage attached nothing.
    Environment(EnvError),
    /// The registration refused. The environment's probe may have reached
    /// the network function by then. This refusal's release stops no port.
    /// For a start that claimed nothing it stops the functions the
    /// environment was allowed, at [`ReleaseStage::PortStop`], or is held
    /// there as unproven, or as unported ([`Cause::Unported`]) on the
    /// conditions that [`Environment`](Self::Environment) states: no
    /// lease, a directory of its own for its memory's files, no port at
    /// the function's recorded address, a posture of which no reading
    /// shows an IOMMU and a log that shows the function's
    /// probe or is empty; for a start whose caller
    /// claimed its network
    /// function it asks the claim's own stop of that function at that
    /// stage and then the function's reset, read back, or is held there
    /// as unproven, the one cause of a stop or a reset that fails under
    /// a claim. A claimed function that no port of the environment
    /// holds has no reset to show: its
    /// start's release ends held there also where the function's bus
    /// mastering reads off with no request pending, and the start's caller
    /// reads that hold. A release whose teardown
    /// deadline has passed by that stage does not admit it: it calls
    /// neither stop and is held there as expired. What
    /// [`Environment`](Self::Environment) says of a
    /// direct caller's exit holds behind such a hold.
    Registration(RegistrationError),
    /// The caller's attach refused, behind the environment's probe and with
    /// no port stopped. The release makes the stop that the release of a
    /// refused registration makes ([`Registration`](Self::Registration)).
    CallerAttach(E),
    /// The port's attach refused, behind the environment's probe and with
    /// no port stopped. The release makes the stop that the release of a
    /// refused registration makes ([`Registration`](Self::Registration)). That
    /// stop stands behind the caller's stop: a release held at
    /// [`ReleaseStage::CallerStop`], by a caller's stop that refused, a
    /// proof the registration turned away or a lease left counted, made no
    /// stop of the functions and asked no claim's stop, and what [`Environment`](Self::Environment)
    /// says of a direct caller's exit holds behind that hold as well.
    PortAttach(DataplaneError),
    Map(RegistrationError),
    Verify(RegistrationError),
    CallerCheck(E),
    View(PacketPoolError),
    HeaderPool(MempoolError),
    PayloadPool(MempoolError),
    ReceivePool(MempoolError),
    PortStart(DataplaneError),
    /// A peer has no recorded next hop. An inventory that records no ENI is
    /// refused earlier: by the role for a stage that brings no device, else
    /// at the port's attach.
    Stations(DataplaneError),
    /// The wire stage charges the peers' station table with the wire's own
    /// state, so [`WireError::Budget`] covers both.
    Wire(WireError),
    Burst(BurstError),
}

impl<E> StartError<E> {
    /// `stage()` returns `None` for a stale inventory, an inventory the
    /// caller's role refuses, a refused value, a refused claim of the
    /// caller's stage, a second start, an unreadable core, or a DMA policy
    /// that admits no address mode. An
    /// invalid arena configuration belongs to the arena's stage, though it
    /// is refused ahead of that stage's call.
    /// `stage()` returns `None` for [`StartError::BootMark`] because boot-mark refusal precedes the arena stage.
    pub fn stage(&self) -> Option<Stage> {
        Some(match self {
            Self::Inventory(_)
            | Self::Role(_)
            | Self::Value(_)
            | Self::CallerClaim(_)
            | Self::Second
            | Self::Core
            | Self::Dma(_)
            | Self::BootMark(_)
            | Self::Watchdog(_)
            | Self::Unheld => return None,
            Self::Config(_) | Self::Arena(_) | Self::Pin(_) => Stage::Arena,
            Self::Environment(_) => Stage::Environment,
            Self::Registration(_) => Stage::Registration,
            Self::CallerAttach(_) => Stage::CallerAttach,
            Self::PortAttach(_) => Stage::PortAttach,
            Self::Map(_) => Stage::Map,
            Self::Verify(_) => Stage::Verify,
            Self::CallerCheck(_) => Stage::CallerCheck,
            Self::View(_) => Stage::View,
            Self::HeaderPool(_) => Stage::HeaderPool,
            Self::PayloadPool(_) => Stage::PayloadPool,
            Self::ReceivePool(_) => Stage::ReceivePool,
            Self::PortStart(_) => Stage::PortStart,
            Self::Stations(_) => Stage::Stations,
            Self::Wire(_) => Stage::Wire,
            Self::Burst(_) => Stage::Burst,
        })
    }
}

/// Why a release stage refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause<E> {
    /// The caller's stage refused its stop proof or its detach.
    Caller(E),
    /// The registration counts this many leases of the caller's stage that
    /// no stop proof retired. Behind the caller's stop the release ends at
    /// [`ReleaseStage::CallerStop`]: the port's stop stage, every pool's
    /// release and the undo do not run, and a started port stops as its
    /// drop stops it, with its lease kept. Behind a caller's attach that
    /// failed with its lease kept, the release ends at
    /// [`ReleaseStage::Undo`], behind the proven stop of the functions,
    /// where the release makes one, with no undo attempted.
    CallerUnstopped(u32),
    /// The port's stop gave no proof. Where the stop stayed unproven, the
    /// port keeps its lease and asked its supervisor to contain. Where the
    /// body took the proof of the port it handed back, the port holds no
    /// lease, the release called no stop of it and nothing was asked. Where
    /// the start claimed no function and attached no port, the stop of a
    /// function the environment
    /// was allowed gave no proof: its clear failed or did not read back, it
    /// did not open, its driver could not be read, it stands on a UIO
    /// driver, which the stop does not open, the bind module
    /// refused its recorded address or its `config` path, the start was
    /// not shown to control it and its bus mastering read on or could not
    /// be read, or its bus mastering read off and its Transactions Pending
    /// stayed set through the stop's wait or could not be read. It may
    /// still reach memory, and nothing was asked. Where the start's caller
    /// claimed its network function and the start attached no port, the
    /// claim's own stop of that function gave no proof, by the error of
    /// [`Stages::stop_function`], or the function's reset behind that stop
    /// was not shown, by the error of [`Stages::reset_function`]; the
    /// function may still reach memory, and nothing was asked. Where the
    /// stop asked nothing, the teardown
    /// watchdog of a release of [`bring_up`], which stands over that stop,
    /// asks all the same where its deadline has passed by the stage's
    /// return.
    Unproven,
    Unported,
    /// A pool came back from its release with this report. `outstanding` is
    /// the count its release gate read when it came back: payload
    /// descriptors off the free stack, or receive and header buffers
    /// outside the free and the retired sets, the application's leases
    /// among them. Zero means the proof named another device.
    Pool {
        report: OpsReport,
        outstanding: u32,
    },
    /// The registration refused a stop proof, or its undo failed or was cut
    /// short by the watchdog, as the step says.
    Registration(RegistrationError),
    /// The teardown watchdog could not start where a start of several
    /// owners armed it: ahead of the undo, or ahead of the environment's
    /// finish where the start made no registration, and that stage is not
    /// called. A start of [`bring_up`] reserves its watchdog's worker ahead
    /// of its first stage and is refused there
    /// ([`StartError::Watchdog`]), so its release is held with no such
    /// cause.
    Watchdog(std::io::ErrorKind),
    /// The port refused to close.
    Port(PortError),
    /// The environment refused to finish while this many registrations lived.
    Registered(u32),
    /// The teardown watchdog had expired ahead of the stage, or inside the
    /// environment's finish, and asked the supervisor to contain.
    Expired,
    /// The arena refused its release: buffers are held, a device pool serves
    /// a kind, or a registration's hold has not ended.
    ReleaseBlocked {
        held: [(PoolKind, u32); PoolKind::ALL.len()],
        served: [(PoolKind, bool); PoolKind::ALL.len()],
        registrations: u32,
    },
    /// The kernel refused to unmap the arena's backing.
    Mapping(RetainedMapping),
}

/// A release that ended at `stage`. Only the stages in `ran` completed: an
/// [`ReleaseStage::Undo`] entry there is what shows the registration was
/// undone, and a release held at the environment's finish can follow a
/// registration that never was. No stage behind `stage` is called and
/// nothing retries `stage`, which can have made some of its native calls
/// before it refused. What `stage` and the later ones release is released
/// by no call for the life of the process, and the arena stays mapped: the
/// call leaks the arena's value with its platform, so no drop unmaps it.
/// The call drops the other values it owned, and a started port stops as
/// its drop stops it. At [`ReleaseStage::ArenaRelease`] with
/// [`Cause::Mapping`] the arena's unmap was called and the kernel refused
/// it. A start whose arena stage kept its mapping holds at
/// [`ReleaseStage::ArenaRelease`] with nothing run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held<E> {
    pub stage: ReleaseStage,
    pub cause: Cause<E>,
    /// The stages that completed ahead of `stage`, in order.
    pub ran: Vec<ReleaseStage>,
}

/// A release that ran to its end: its stages, in order, the arena's unmap
/// last where an arena was mapped. Empty for a start that acquired nothing:
/// a stale inventory, an inventory the caller's role refuses, a refused
/// value, a refused claim of the caller's stage, a second
/// start, an unreadable core, an invalid configuration, a DMA policy that
/// admits no address mode, and an arena stage that failed with its rollback
/// complete.
/// `run` also returns an empty report with [`StartError::BootMark`], which it reports before the arena stage.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReleaseReport {
    pub stages: Vec<ReleaseStage>,
}

/// How the one release path ended.
pub type Release<E> = Result<ReleaseReport, Held<E>>;

/// How a start ended: the body's value, or the error of the stage that
/// refused, and in both cases the outcome of the release that ran behind it.
#[derive(Debug)]
#[must_use = "a held release keeps the process's memory mapped"]
pub struct Ended<R, E> {
    pub body: Result<R, StartError<E>>,
    pub release: Release<E>,
}

/// Who keeps the boot mark of the state directory whose lock a start borrows.
///
/// The lock must belong to the state directory that records the start's devices; the caller reads the start's mappings under it ([`OwnerLock::mappings`]), and `run` trusts that pairing.
///
/// The call borrows the lock, which blocks binds and releases of that directory while the dataplane is up. A caller whose start ends with a held release must keep the lock until its process exits: a release held before the port closes leaves the device with the port.
///
/// With `Start`, `run` calls `admit_boot` and `lay_boot_mark` before the arena stage. `lifted` attempts to lift the mark only if release succeeds and at least one condition holds: the report records `ReleaseStage::PortStop`, the arena stage failed, or the environment refused the start before probing. With `Caller`, the caller handles mark admission, placement, and removal.
#[derive(Clone, Copy)]
pub enum MarkKeeper<'l> {
    Start(&'l OwnerLock),
    Caller(&'l OwnerLock),
}

/// The caller's own device beside the port, on the one registration: none
/// for a client, the volume's controller for an owner. A start reads the
/// stage's role first, then runs its claim, ahead of every acquisition, and
/// its four other places in order
/// around the port's, and tells the stage once where the arena's release
/// is next ([`ahead_of_arena_release`](Self::ahead_of_arena_release)).
pub trait CallerStage<P: Platform> {
    type Error;

    /// Whether the stage brings a device of its own beside the port, as an owner's stage brings its volume's
    /// controller. The default says none, which is a client's stage: the start then holds its inventory to a
    /// client's, a network interface and no storage controller, behind the inventory's check and ahead of the
    /// claim and of every acquisition, and ends with [`StartError::Role`] over any other. A stage that answers
    /// `true` is held to no such rule.
    fn brings_device(&self) -> bool {
        false
    }

    /// Up, behind the inventory's check and ahead of every acquisition, the environment's stage among them:
    /// claims the stage's device. The environment's initialization is given the inventory's addresses, so an
    /// owner's stage takes its controller's device claim here, which holds the PCI pair the host reads at the
    /// recorded address to the recorded pair under the device lock, and keeps the claim for its attach: a device
    /// that took the recorded address then keeps the environment's stage from every device of the inventory.
    /// The default claims nothing. A stage that claims nothing leaves the inventory's addresses on the
    /// environment's list as they are: a client's stage attaches no controller, and a stage that attaches one
    /// without this claim has its address given to the environment with no look at its pair ahead of it.
    /// The coordinator calls `claim` after the inventory check and [`DataplaneConfig::check_values`] and before
    /// the first acquisition.
    /// A start can end behind a claim that succeeded with neither the stage's stop nor its detach called: each
    /// refusal between the claim and the stage's attach returns with the claim as the stage holds it, so a
    /// stage that is given to a later start reuses what it claimed or drops it first.
    ///
    /// # Errors
    ///
    /// The claim's refusal. The start then ends with [`StartError::CallerClaim`] and nothing acquired: no
    /// reservation, no arena and no environment.
    fn claim(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Up, behind the registration and ahead of the port's attach: attaches
    /// the device and leases it from `registration`.
    ///
    /// # Errors
    ///
    /// The attach's refusal. The stage then holds no lease of
    /// `registration`, and the release asks it for neither a stop proof nor
    /// a detach. A refused attach whose own rollback detach was refused
    /// leaves its lease counted on the registration, and the release then
    /// holds at the undo with [`Cause::CallerUnstopped`], behind the proven
    /// stop of the functions, where the release makes one, with no undo
    /// attempted.
    fn attach(&mut self, registration: &mut ArenaRegistration<'_>) -> Result<(), Self::Error>;

    /// Up, behind verify: checks the device over the verified registration.
    ///
    /// # Errors
    ///
    /// The check's failure; the release then asks for the device's stop proof and its detach.
    fn check(
        &mut self,
        registration: &ArenaRegistration<'_>,
        arena: &BufferArena<P>,
    ) -> Result<(), Self::Error>;

    /// Down, ahead of the port's stop: stops the device and returns its stop
    /// proof for the registration, or `None` for a stage that leased nothing.
    /// A stage whose answer leaves a lease of its own counted on the
    /// registration, `None` or a proof of another device of the
    /// registration than its own, ends the release here, with
    /// [`Cause::CallerUnstopped`].
    ///
    /// # Errors
    ///
    /// The stop is unproven; the release ends there.
    fn stop(&mut self) -> Result<Option<DeviceStopped>, Self::Error>;

    /// Down, behind the port's close: detaches the device against the undo's proof.
    ///
    /// # Errors
    ///
    /// The device stayed attached; the release ends there.
    fn detach(&mut self, undone: &Unregistered<'_>) -> Result<(), Self::Error>;

    /// Up, behind each acquisition stage that completed, the stage's own
    /// two included, in the start's order: a caller that records its start
    /// reads its clock here. The default records nothing.
    fn completed(&mut self, _stage: Stage) {}

    /// Down, once, between the finish and the arena's release: behind the
    /// environment's finish and the drop of the receive view, and ahead of
    /// the arena's unmap, so every release stage of the start ran but the
    /// arena's. `view` says whether the start made a receive view, which
    /// the finish then dropped. A start whose environment's stage refused
    /// gets the call too, behind no finish and with no view. A start
    /// refused at its arena's stage or ahead of it gets none, and neither
    /// does a start whose release held at the environment's finish or ahead
    /// of it. No teardown watchdog stands by then: the finish ended the
    /// release's own, and a start whose environment's stage refused armed
    /// none. So the call stands under no deadline. It returns nothing: it
    /// can neither hold nor fail the release, it is no stage, and no report
    /// names it. An unwind out of it leaves the arena mapped and the
    /// start's reservation kept, as an unwind out of
    /// [`completed`](Self::completed) behind the arena's stage does. The
    /// default does nothing.
    fn ahead_of_arena_release(&mut self, _view: bool) {}
}

/// No device beside the port: a client's stage.
impl<P: Platform> CallerStage<P> for () {
    type Error = std::convert::Infallible;

    fn attach(&mut self, _: &mut ArenaRegistration<'_>) -> Result<(), Self::Error> {
        Ok(())
    }

    fn check(&mut self, _: &ArenaRegistration<'_>, _: &BufferArena<P>) -> Result<(), Self::Error> {
        Ok(())
    }

    fn stop(&mut self) -> Result<Option<DeviceStopped>, Self::Error> {
        Ok(None)
    }

    fn detach(&mut self, _: &Unregistered<'_>) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// Refuses `mappings` unless they are a client's inventory: its network
/// interface and no storage controller. An inventory that records a
/// controller is an owner's, whose environment may attach that controller,
/// and one that records no interface gives a client no port. The bring-up
/// holds a start whose stage brings no device to this rule, and each
/// hosted start holds the mappings it decoded to it ahead of every native
/// stage, so one function states the rule for every entry of the client's
/// role.
///
/// # Errors
///
/// The line of each rule the inventory met, the controller's first, joined
/// by `; `: a controller beside no interface reads both.
pub(crate) fn client_inventory(mappings: &Mappings) -> Result<(), String> {
    let rules = [
        (
            mappings.nvme.is_some(),
            "the inventory records a storage controller, so it is an owner's: a client binds its network interface alone",
        ),
        (
            mappings.eni.is_none(),
            "the inventory records no network interface",
        ),
    ];
    let met: Vec<&str> = rules
        .into_iter()
        .filter_map(|(met, line)| met.then_some(line))
        .collect();
    if met.is_empty() {
        return Ok(());
    }
    Err(met.join("; "))
}

/// What a start lends its caller's body. The body builds its endpoint over
/// `transport`, a [`Datagrams`](crate::net::Datagrams) implementation, and
/// `view`, and hands back the transport, or the port it took out of it,
/// when it returns.
pub struct Dataplane<'b, 'e, P: Platform> {
    pub transport: Burst<'b, EnaPort<'e>>,
    /// The receive view the transport's receive pool serves.
    pub view: &'b PacketPool<'b>,
    pub arena: &'b BufferArena<P>,
    pub registration: &'b ArenaRegistration<'b>,
    /// The header, payload and receive pools, for their reports and for a
    /// transport the body builds over the port it took back.
    pub pools: [&'b PacketMempool<'b>; 3],
    pub startup: StartupReport,
    /// The budget the stages charged, for the endpoint's own state.
    pub budget: &'b mut EngineBudget,
    /// The start's teardown watchdog, for a body that makes a stop of the port ahead of its return ([`Teardown::begin`]); `None` for a start of several owners, which reserves no worker.
    pub(crate) teardown: Option<&'b Teardown>,
}

/// What the body hands back for the release.
#[expect(
    clippy::large_enum_variant,
    reason = "a start hands one value back, once, by move"
)]
pub enum Returned<'b, 'e> {
    /// The transport; the release takes its port back.
    Transport(Burst<'b, EnaPort<'e>>),
    /// The port the body took back itself, running or stopped through
    /// [`Port::stop`], with its stop proof still its own: the release takes
    /// a stopped port's proof as it stands and stops a running port. A port
    /// whose proof the body took holds the release at
    /// [`ReleaseStage::PortStop`], and the release makes no stop of it.
    Port(EnaPort<'e>),
}

/// The teardown watchdog of a start between its reservation and its release, as the start's body is lent it. THE RELEASE BEGINS WHERE THE START ENDS: the release begins the deadline behind the body's return, ahead of its own first stage. NO STOP OF THE PORT STANDS OUTSIDE THE DEADLINE for a body that begins it first: a body that makes a stop of the port ahead of its return, as the hosted client's does where the burst it takes its port back from settles a frame set aside, begins the deadline itself, ahead of that stop, and the release goes on under that one deadline. The hosted client's body begins it as well where an unwind passes its frame, ahead of the drop of the burst that the frame holds, which stops a started port. A driver that does not return from such a stop is so asked about at the deadline, and an unwind out of the body behind the begin makes the final checkpoint where this value drops, behind the body's frames and the port they held.
pub(crate) struct Teardown {
    reserved: Cell<Option<Reserved>>,
    begun: Cell<Option<Watch>>,
}

impl Teardown {
    fn over(watch: Reserved) -> Self {
        Self {
            reserved: Cell::new(Some(watch)),
            begun: Cell::new(None),
        }
    }

    /// Begins the deadline where it has not begun, by [`Reserved::begin`], a stamp of the clock that allocates nothing. A later call does nothing.
    pub(crate) fn begin(&self) {
        if let Some(watch) = self.reserved.take() {
            self.begun.set(Some(Watch::begin(watch)));
        }
    }

    /// The release's watchdog, taken once: the one whose deadline the body began, or begun here.
    fn watch(&self) -> Watch {
        self.begin();
        let begun = self.begun.take();
        // `begin` leaves the watchdog in the place of the worker it takes, and the release takes it here, once.
        begun.unwrap_or_else(|| unreachable!("a teardown holds its worker or its watchdog"))
    }
}

/// One method for each acquisition and release, in the order [`run`] calls
/// them, over the native types. [`Native`] binds the process's calls.
pub(crate) trait Stages<P: Platform> {
    /// Whether `mappings` are this host's, from this boot.
    fn current(&mut self, mappings: &Mappings) -> Result<(), DataplaneError>;
    fn several(
        &mut self,
        drive: &Mappings,
        owners: &[Mappings],
    ) -> Result<Vec<PciAddress>, DataplaneError>;
    /// Reserves the process's one environment: `None` where another start holds or spent it.
    fn reserve(&mut self) -> Option<Reservation<'static>>;
    /// The calling thread's core, which owns the environment.
    fn core(&mut self) -> Option<u32>;
    fn lcore<'e>(&mut self, shared: &'e Registrations) -> Result<Option<Lcore<'e>>, i32> {
        shared.lcore().map(Some)
    }
    /// The host's posture as it reads ahead of the environment: whether the
    /// kernel's IOMMU class lists a guest IOMMU unit, and whether VFIO runs
    /// in no-IOMMU mode, each `None` where unreadable, through the readers
    /// the registration's mode step calls, and under the no-IOMMU posture
    /// whether the kernel may move a huge page by itself. The read acquires nothing: it
    /// opens no VFIO container, group or device and no PCI resource,
    /// changes no driver binding and writes no entry of the host.
    fn observed(&mut self) -> DmaObserved;
    fn arena(
        &mut self,
        config: &ValidatedBufferConfig,
        platform: P,
        budget: &mut EngineBudget,
    ) -> Result<BufferArena<P>, ArenaFailure>;
    /// The environment, which takes the reservation out of `reservation`
    /// and spends it once its configuration checks pass. A refused
    /// configuration leaves the reservation in its slot.
    fn environment(
        &mut self,
        config: &EnvConfig<'_>,
        reservation: &mut Option<Reservation<'static>>,
    ) -> Result<Environment, EnvError>;
    fn register<'a>(
        &mut self,
        env: &'a Environment,
        arena: &'a BufferArena<P>,
        policy: DmaPolicy,
    ) -> Result<ArenaRegistration<'a>, RegistrationError>;
    fn attach_port<'e>(
        &mut self,
        environment: (&'e Registrations, &str),
        registration: &mut ArenaRegistration<'_>,
        mappings: &Mappings,
        receive: u32,
        supervisor: Arc<dyn Supervisor>,
        read: &mut PortReading,
    ) -> Result<EnaPort<'e>, DataplaneError>;
    fn map(&mut self, registration: &mut ArenaRegistration<'_>) -> Result<(), RegistrationError>;
    fn verify(
        &mut self,
        registration: &mut ArenaRegistration<'_>,
    ) -> Result<DmaReport, RegistrationError>;
    fn view<'a>(
        &mut self,
        arena: &'a BufferArena<P>,
        reserve: u32,
    ) -> Result<PacketPool<'a>, PacketPoolError>;
    /// The header pool of the device `device` leases.
    fn header_pool<'a>(
        &mut self,
        arena: &'a BufferArena<P>,
        registration: &ArenaRegistration<'a>,
        device: &DeviceLease,
        budget: &mut EngineBudget,
    ) -> Result<PacketMempool<'a>, MempoolError>;
    fn payload_pool<'a>(
        &mut self,
        arena: &'a BufferArena<P>,
        registration: &ArenaRegistration<'a>,
        device: &DeviceLease,
        descriptors: u32,
        budget: &mut EngineBudget,
    ) -> Result<PacketMempool<'a>, MempoolError>;
    fn receive_pool<'a>(
        &mut self,
        view: &PacketPool<'a>,
        registration: &ArenaRegistration<'a>,
        device: &DeviceLease,
        budget: &mut EngineBudget,
    ) -> Result<PacketMempool<'a>, MempoolError>;
    fn start_port(
        &mut self,
        port: &mut EnaPort<'_>,
        receive: &PacketMempool<'_>,
        registration: &ArenaRegistration<'_>,
        mappings: &Mappings,
    ) -> Result<StartupReport, DataplaneError>;
    fn stations(
        &mut self,
        mappings: &Mappings,
        port: u16,
        peers: &[(Ipv4Addr, u16)],
    ) -> Result<(Station, Vec<Station>), DataplaneError>;
    fn wire<'w>(
        &mut self,
        local: Station,
        peers: &'w [Station],
        budget: &mut EngineBudget,
    ) -> Result<Wire<'w>, WireError>;
    #[expect(
        clippy::too_many_arguments,
        clippy::result_large_err,
        reason = "the burst takes its parts, and a refusal hands the port and the addressing back, as the constructor it binds does"
    )]
    fn burst<'b, 'e>(
        &mut self,
        port: EnaPort<'e>,
        wire: Wire<'b>,
        pools: [&'b PacketMempool<'_>; 3],
        registration: &'b ArenaRegistration<'_>,
        watch: RecoveryWatch,
        batch: usize,
        budget: &mut EngineBudget,
    ) -> Result<Burst<'b, EnaPort<'e>>, BurstRefusal<'b, EnaPort<'e>>>;
    fn port_back<'e>(&mut self, burst: Burst<'_, EnaPort<'e>>) -> EnaPort<'e>;
    fn stop_port(&mut self, port: &mut EnaPort<'_>) -> Result<DeviceStopped, Unproven>;
    /// The stop of a start that claimed no function and attached no port:
    /// shows stopped the network function the environment was
    /// allowed from `mappings`, where it stands on `vfio-pci` or on no driver.
    /// It clears one the start is shown to control, resets the network function through its port,
    /// and reads one it is not shown to control, writing nothing. The network
    /// function's control is a port of the ENA driver that `env` holds at
    /// the recorded address, read here. The volume's controller is left to
    /// its caller's stage and to the registration's count of its lease. A
    /// function on a UIO driver makes the stop unproven, with nothing
    /// opened. The
    /// release calls it for no start
    /// whose stages hold a claim ([`claims`](Self::claims)): the claimed
    /// function's stop is its claim's, which the release asks in this
    /// stop's place ([`stop_function`](Self::stop_function)), with the
    /// function's reset behind it ([`reset_function`](Self::reset_function)).
    fn stop_allowed(&mut self, env: &Environment, mappings: &Mappings) -> Result<(), Unstopped>;
    /// Whether the stages hold a claim of the network function
    /// ([`claim`](Self::claim)). The start's caller then claimed that
    /// function, as a hosted start does: its
    /// release makes no stop of the
    /// functions the environment was allowed and asks the claim's own stop
    /// in that stop's place, with the function's reset behind it
    /// ([`reset_function`](Self::reset_function)), and the caller shows the
    /// claimed function stopped at every end that stage does not cover
    /// ([`stop_function`](Self::stop_function)).
    fn claims(&self) -> bool;
    /// Whether the environment's stage of the start in hand took the start's reservation out of its slot, which it does ahead of the first native step of its initialization ([`Custody::lend`]): the start may then have entered that initialization, whose probe programs the function. The start's caller reads this behind an unwind of the bring-up, which names no stage and shows no release.
    fn entered(&self) -> bool;
    fn release_pool<'a>(
        &mut self,
        pool: PacketMempool<'a>,
        stopped: DeviceStopped,
    ) -> Result<DeviceStopped, (PacketMempool<'a>, DeviceStopped)>;
    /// Starts the worker of a teardown watchdog of `deadline` over `supervisor`, idle, and returns once that worker stands in its first wait: the deadline runs from [`Reserved::begin`], which allocates nothing. [`run`] calls this once a start, ahead of its first stage, and a start of several owners where it takes its watchdog.
    ///
    /// # Errors
    ///
    /// The system's error where the worker's thread cannot start.
    fn watchdog(
        &mut self,
        deadline: Duration,
        supervisor: Arc<dyn Supervisor>,
    ) -> std::io::Result<Reserved>;
    fn unregister<'a>(
        &mut self,
        registration: ArenaRegistration<'a>,
        watchdog: &Watchdog,
    ) -> Result<Unregistered<'a>, Retained<'a>>;
    fn close_port<'e>(
        &mut self,
        port: EnaPort<'e>,
        undone: &Unregistered<'_>,
    ) -> Result<(), Unclosed<'e>>;
    fn finish(&mut self, env: Environment, watchdog: &Watchdog) -> Result<(), Unfinished>;
    fn drop_view(&mut self, view: PacketPool<'_>);
    #[expect(
        clippy::result_large_err,
        reason = "a refused release hands the arena back by value, as the arena's own release does"
    )]
    fn release_arena(&mut self, arena: BufferArena<P>) -> Result<Released, ReleaseBlocked<P>>;
    /// When `guest_iommu` is `Some(false)`, environment initialization requires the arena's frames to remain stable for device access. `Ok(true)` tells that this call made the process's ring, which this start then ends; `Ok(false)` that a ring stood, which its maker ends.
    fn pin(&mut self, arena: &BufferArena<P>) -> Result<bool, PinError>;
    /// Ends the ring with every pin when `ring`; otherwise ends the arena's pin alone.
    fn unpin(&mut self, arena: &BufferArena<P>, ring: bool);
    /// Claims the network function `mappings` record for a start whose caller claims it, as a hosted start does, ahead of the start's bring-up and so of its environment's native initialization: the inventory is this host's, from this boot, the function stands on `vfio-pci` and shows an ENA's PCI id, and its command register opens by the judged open of its `config`. The stages keep what they claimed for [`stop_function`](Self::stop_function). The claim is of the network function alone: it refuses an inventory that records a storage controller beside it. A caller that claims over the network function's record alone and starts over an inventory that records a controller leaves that controller to its caller's stage: under the claim the release makes no stop of it. The hardware runner alone claims the network function beside a recorded controller (`stopped_or_held` of `net/ena_hardware_tests.rs`): its cases hold the pages until the network function's stop has answered, and the controller's stop is its stage's own, which a start refused ahead of that stage's attach does not ask. The bring-up calls this nowhere, so a start whose caller made no claim claims nothing.
    ///
    /// # Errors
    ///
    /// The refusal of the dataplane's `claim`: a stale inventory, one that records no network interface or records a storage controller beside it, a function that does not stand on `vfio-pci` or shows another device than an ENA, or a `config` that refuses its open.
    fn claim(&mut self, mappings: &Mappings) -> Result<(), DataplaneError>;
    /// Reads the port at the claimed address for the claim of the start's caller, and keeps what the reading shows of the start's control of the function, as [`Custody::record`] judges it. The bring-up calls this where the environment's stage completed and again ahead of the port's attach; stages that claimed nothing read no port.
    fn shown(&mut self, env: &Environment);
    /// Keeps what `reading`, the attach's own reading of its port, shows of the start's control of the function its caller claimed, as the two readings of [`shown`](Self::shown) are kept. The bring-up calls this behind the port's attach, whatever the attach answered.
    fn attached(&mut self, reading: PortReading);
    /// Shows the claimed function stopped, its bus mastering off and no request of its own pending, for a start whose caller claimed the function and that ends with no stop of a port proven. Where the start's environment holds a port at the claimed address, which shows the start to control the function, this clears its bus mastering, reads the clear back and waits until the function has no request pending. Where it holds none, this writes nothing and passes only where the function's command register reads bus mastering off and the function then shows no request pending. The bring-up calls this at one place, for stages that hold a claim: the port's stop stage of a release that attached no port, behind a refused registration, caller's attach or port's attach or behind an environment that a refused page hold left live and not ready, ahead of the undo, the environment's finish and the arena's release ([`ReleaseStage::PortStop`]), where an error holds the release as unproven and an `Ok` is followed by the function's reset ([`reset_function`](Self::reset_function)), and only where the release reaches that stage and admits it: a release whose teardown deadline has passed by then is held there as expired with this not called, and one whose caller's stage attached, as behind a refused port's attach, is held ahead of it, at the caller's stop, where the deadline has passed by that stop. The start's caller calls it for every other end that can have probed the function and shows no stop of a port proven, a release held at the caller's stop by the caller's own refusal among them, but for a release that its teardown's deadline held at the caller's stop or at the port's stop stage, with a port attached or with none: that release admitted no stop of the port and shows no reset, so its caller counts the function as in reach and asks no stop, whose answer would lift nothing. Where the bring-up returned, the caller calls it for no start that attached no port and whose release made the call or is held at the port's stop stage. So the function is asked at most once a start whose bring-up returns, and not at all behind a release that its deadline held at the caller's stop or at the port's stop. For a start that claimed nothing the release clears a function's bus mastering through an attached port's stop and, refused behind its environment with no port attached, through the stop of the functions the environment was allowed.
    ///
    /// # Errors
    ///
    /// `NotFound` where nothing was claimed, and the error of the claim's `stop`.
    fn stop_function(&mut self) -> std::io::Result<()>;
    /// The reset that the release of a start that attached no port owes a claimed function behind the claim's stop, as [`Custody::reset`] makes it. The bring-up calls this at one place, for stages that hold a claim: the port's stop stage of such a release ([`ReleaseStage::PortStop`]), behind a [`stop_function`](Self::stop_function) that returned `Ok` and ahead of the undo, the caller's detach, the environment's finish and the arena's release, where an error holds the release as unproven. The start's caller does not call it: its own asks at the ends that stage does not cover stay the claim's stop alone.
    ///
    /// THE TWO SHAPES: a function that a port of the start's environment holds is reset through that port, and the reset is read back. A function that no such port holds has no reset to show: the call fails with nothing written and no register opened, also where the function's bus mastering reads off with no request pending, and whatever the environment's log shows of a probe. So under a claim no release goes on from this stage without a reset read back.
    ///
    /// # Errors
    ///
    /// `NotFound` where nothing was claimed; `Other` where no port of the start's environment is shown to hold the function, with nothing written; the error of the open of the port's device registers; and the error of the claim's `reset`.
    fn reset_function(&mut self) -> std::io::Result<()>;
    /// The environment's native log of initialization, with each line the
    /// stages noted behind it, taken once, where
    /// the stages kept it for their caller in place of its echo to the
    /// native libraries' log stream; `None` where they echoed it there or
    /// made none, and where a sharer of their slot took it first.
    fn native_log(&mut self) -> Option<String> {
        None
    }
}

/// The claim a start's caller made of the start's network function ahead of the bring-up, as a hosted start makes it, with what shows the start to control that function, and, for every start, whether its environment's stage took the start's reservation ([`lend`](Self::lend)).
///
/// SHOWN CONTROL: the start writes the clear, and the reset its release asks behind the clear, only to a function it is shown to control. Control is shown once the start has read its own recorded port in this environment: a port at the claimed address that reports the ENA driver's name and the recorded MAC. It lasts until a reading shows another port there, a reading finds no port there, which is the port having left the environment, the port is closed, or the environment's finish returns `Ok`: a finished environment holds no port, also where the start attached none, and a finish that failed shows nothing of it. A reading that fails shows nothing either way, so it changes nothing. The bring-up has the port read three times: where the environment's initialization returned, again ahead of the port's attach, and by the attach itself, whose own reading it records whatever the attach then answers. So a start refused at its registration has the answer, and so has one whose attach read its port and then refused at a later step. A start that claimed nothing reads no port and is shown to control none.
#[derive(Debug, Default)]
pub(crate) struct Custody {
    claimed: Option<Claimed>,
    held: bool,
    /// Whether the environment's stage of the start in hand took the start's reservation out of its slot, as [`lend`](Self::lend) reads it where that stage leaves.
    entered: bool,
}

/// The slot of a start's reservation on loan to the environment's stage, from [`Custody::lend`]. Where it drops, by the stage's return or by an unwind out of the stage, it writes into the custody whether the stage took the reservation out of the slot.
pub(crate) struct Lent<'a> {
    slot: &'a mut Option<Reservation<'static>>,
    entered: &'a mut bool,
}

impl Lent<'_> {
    /// The slot, for the environment's stage to take the reservation out of.
    pub(crate) fn slot(&mut self) -> &mut Option<Reservation<'static>> {
        self.slot
    }
}

impl Drop for Lent<'_> {
    fn drop(&mut self) {
        *self.entered = self.slot.is_none();
    }
}

impl Custody {
    /// Keeps `claimed` for the start's end, with no control shown yet and no initialization entered.
    pub(crate) fn claim(&mut self, claimed: Claimed) {
        self.claimed = Some(claimed);
        self.held = false;
        self.entered = false;
    }

    /// Lends `slot`, the slot of the start's reservation, to the environment's stage. THE ENTRY IS WRITTEN AHEAD OF THE INITIALIZATION'S CALL: the stage takes the reservation out of the slot and spends it once its configuration checks pass, ahead of the first native step of its initialization, and leaves it there where it refuses a configuration. The loan reads the slot where the stage leaves, by a return or by an unwind, and keeps the reading here, with the stages the start's caller holds across an unwind of the bring-up: an emptied slot says that the start may have entered its native initialization, whose probe maps the function, turns its bus mastering on and lets a driver program its queues.
    pub(crate) fn lend<'a>(&'a mut self, slot: &'a mut Option<Reservation<'static>>) -> Lent<'a> {
        Lent {
            slot,
            entered: &mut self.entered,
        }
    }

    /// Whether the environment's stage of the start in hand took the start's reservation, by the last loan of [`lend`](Self::lend): `false` for a start whose environment's stage was not called or refused its configuration.
    pub(crate) fn entered(&self) -> bool {
        self.entered
    }

    /// Records what `read` gives for the port at the claimed address, as [`record`](Self::record) judges it. `read` is not called where nothing was claimed.
    pub(crate) fn shown(&mut self, read: impl FnOnce(&str) -> PortReading) {
        if let Some(claimed) = &self.claimed {
            let reading = read(claimed.bdf());
            self.record(reading);
        }
    }

    /// Records one reading of the port at the claimed address. A port there shows control where [`identified`] takes its driver's name and its MAC for the ENA driver's and the recorded MAC, and ends it where not. No port there ends it. A reading that failed changes nothing. Nothing is recorded where nothing was claimed.
    pub(crate) fn record(&mut self, reading: PortReading) {
        let Some(claimed) = &self.claimed else {
            return;
        };
        match reading {
            PortReading::Port(driver, mac) => {
                self.held = identified(&driver, mac, claimed.mac());
            }
            PortReading::Absent => self.held = false,
            PortReading::Failed => {}
        }
    }

    /// Whether the stages hold a claim of the network function: the start's caller then claimed it, as a hosted start does, and the start's release makes no stop of the functions the environment was allowed ([`Stages::stop_allowed`]) and asks this claim's stop in that stop's place, with the function's reset behind it.
    pub(crate) fn claims(&self) -> bool {
        self.claimed.is_some()
    }

    /// A closed port is the environment's hold of the function no longer.
    pub(crate) fn closed(&mut self) {
        self.held = false;
    }

    /// Ends the control behind an environment's finish that returned `Ok`, since no port of a finished environment holds the function; a finish that failed changes nothing. Returns `finished` as it was given.
    pub(crate) fn finished(&mut self, finished: Result<(), Unfinished>) -> Result<(), Unfinished> {
        if finished.is_ok() {
            self.held = false;
        }
        finished
    }

    /// [`Claimed::stop`] with what the readings showed.
    ///
    /// # Errors
    ///
    /// `NotFound` where nothing was claimed, and the error of the claim's `stop`.
    pub(crate) fn stop(&self) -> std::io::Result<()> {
        let claimed = self.claimed.as_ref();
        claimed.ok_or(std::io::ErrorKind::NotFound)?.stop(self.held)
    }

    /// The reset a release owes the claimed function behind the claim's stop, by what the readings of the port showed. `registers` opens the device registers of the port at the claimed address.
    ///
    /// - Control shown: [`Claimed::reset`] through those registers, read back. The control shown is that of the last reading of the port that decided, since a reading that failed changes nothing; where no port answers at the address when `registers` looks it up, the lookup fails and the release holds.
    /// - No control shown: no port of the start's environment is shown to hold the function, so nothing resets it. This writes nothing, does not call `registers` and fails, also over a function whose bus mastering reads off with no request pending: the claim stands on a function the environment was allowed, and a register that reads quiet does not show that the device writes no more. It reads no log: a log that lacks the line of a probe does not show that no driver called the function.
    ///
    /// # Errors
    ///
    /// `NotFound` where nothing was claimed; `Other` where no control is shown; the error of `registers`; and the error of the claim's `reset`.
    pub(crate) fn reset<R: DeviceRegisters>(
        &self,
        registers: impl FnOnce(&str) -> std::io::Result<R>,
    ) -> std::io::Result<()> {
        let claimed = self.claimed.as_ref();
        let claimed = claimed.ok_or(std::io::ErrorKind::NotFound)?;
        if !self.held {
            let unported =
                "no port of the start's environment holds the function, so nothing resets it";
            return Err(std::io::Error::other(unported));
        }
        claimed.reset(&registers(claimed.bdf())?)
    }
}

/// The environment's native log of one start, in the one slot the start's
/// stages and its caller share: the environment's stage fills the slot,
/// once a start, the port's stage puts behind that fill each line it
/// notes, and whoever takes the log first has it, so a start's log
/// goes out once. The slot does not close: a take leaves it empty until
/// the next fill or note. The slot's
/// lock is held for the fill, for a note and for the take alone, never
/// across a write of the log.
#[derive(Debug, Clone, Default)]
pub(crate) struct KeptLog(Arc<Mutex<Option<String>>>);

impl KeptLog {
    /// Puts `log` in the slot, in place of what stood there. A nonempty
    /// log that does not end with a line feed is given one here, where
    /// the environment's stage fills the slot ahead of the port's attach:
    /// each line of a kept log ends with its line feed, so a writer of the
    /// log's lines writes them from the log itself and copies none.
    pub(crate) fn keep(&self, mut log: String) {
        if !log.is_empty() && !log.ends_with('\n') {
            log.push('\n');
        }
        *self.slot() = Some(log);
    }

    /// Takes the log that stands in the slot out of it, so each kept log
    /// goes to one taker: `None` for a slot that holds none or an empty
    /// one, as it does behind a take until the next [`keep`](Self::keep)
    /// or [`note`](Self::note).
    pub(crate) fn take(&self) -> Option<String> {
        self.slot().take().filter(|log| !log.is_empty())
    }

    /// Puts `line`, which ends with its line feed, at the end of the log
    /// that stands in the slot, where the port's stage notes a line behind
    /// the environment's fill. A slot that holds none, as behind a take,
    /// holds the line alone until the next take or fill.
    pub(crate) fn note(&self, line: &str) {
        self.slot().get_or_insert_with(String::new).push_str(line);
    }

    /// The slot as it stands: a thread that unwound while it held the lock
    /// changed nothing a reader misreads.
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The process's native calls, over the running host's sysfs.
#[derive(Debug, Default)]
pub(crate) struct Native {
    /// `Some` for a start that keeps the environment's native log to
    /// itself: the environment's stage puts the log in this slot and echoes
    /// none of it to the native libraries' log stream, and the port's stage
    /// puts behind it each line it notes of the linked driver. The slot
    /// stays with the stages behind a take of the log, so they stay in the
    /// form that keeps it.
    log: Option<KeptLog>,
    /// What the start's caller claimed ahead of the bring-up, as a hosted start does, and what shows the start to control that function; empty for a start whose caller claimed nothing.
    custody: Custody,
    /// When `held` is `Some`, the arena maps its file in the start's directory and the native environment takes that directory as its hugepage directory.
    held: Option<Arc<HeldStart>>,
    pools: Option<[CString; 3]>,
    observed: Option<DmaObserved>,
}

impl Native {
    pub(crate) fn of_owner(owner: u8) -> Self {
        Self {
            pools: Some(owner_pools(owner)),
            ..Self::default()
        }
    }

    fn name(&self, at: usize) -> &CStr {
        self.pools.as_ref().map_or(POOLS[at], |pools| &pools[at])
    }

    fn posture(&self) -> DmaObserved {
        self.observed.unwrap_or_else(DmaObserved::of_host)
    }

    /// The native calls for a start that writes the environment's native
    /// log itself: its environment stage echoes none of that
    /// log, so the start's own rule for its lines decides where it stands. The
    /// log stands in one slot ([`KeptLog`]) and goes to one of two
    /// takers: the start, which takes it behind its release through
    /// [`Stages::native_log`], or a supervisor that shares the slot
    /// ([`kept_log`](Self::kept_log)) and takes it ahead of a park.
    pub(crate) fn keeping_log() -> Self {
        Self {
            log: Some(KeptLog::default()),
            ..Self::default()
        }
    }

    /// Whether these calls keep the environment's native log for their
    /// caller, as [`keeping_log`](Self::keeping_log) makes them.
    #[cfg(test)]
    pub(crate) fn keeps_log(&self) -> bool {
        self.log.is_some()
    }

    /// Puts `line` where this start puts the environment's native log: at
    /// the end of the kept log where the start keeps one, with nothing
    /// written, and through `write` where it keeps none. Of the starts that
    /// keep the log, the program writes it by its own rule, and a linked
    /// `start` and the C interface's start write no log that holds a noted
    /// line, so a line written here would stand outside the start's rule
    /// for its log.
    pub(crate) fn note(&mut self, line: &str, write: impl FnOnce(&str)) {
        match self.log.as_ref() {
            Some(kept) => kept.note(line),
            None => write(line),
        }
    }

    /// The slot these calls keep the environment's native log in, for a
    /// caller that shares it with them. Calls that keep no log give a slot
    /// of the caller's own, which nothing fills.
    pub(crate) fn kept_log(&self) -> KeptLog {
        self.log.clone().unwrap_or_default()
    }
}

impl<P: Platform> Stages<P> for Native {
    fn current(&mut self, mappings: &Mappings) -> Result<(), DataplaneError> {
        current(&Host::system(), mappings)
    }

    fn several(
        &mut self,
        drive: &Mappings,
        owners: &[Mappings],
    ) -> Result<Vec<PciAddress>, DataplaneError> {
        owners_devices(&Host::system(), drive, owners)
    }

    fn reserve(&mut self) -> Option<Reservation<'static>> {
        Environment::reserve()
    }

    fn core(&mut self) -> Option<u32> {
        crate::soak::current_cpu()
    }

    fn observed(&mut self) -> DmaObserved {
        self.posture()
    }

    fn arena(
        &mut self,
        config: &ValidatedBufferConfig,
        platform: P,
        budget: &mut EngineBudget,
    ) -> Result<BufferArena<P>, ArenaFailure> {
        match &self.held {
            Some(held) => BufferArena::initialize_held(config, held, platform, budget),
            None => BufferArena::initialize(config, platform, budget),
        }
    }

    fn environment(
        &mut self,
        config: &EnvConfig<'_>,
        reservation: &mut Option<Reservation<'static>>,
    ) -> Result<Environment, EnvError> {
        // The log is kept whatever the initialization returned.
        let mut kept = self.log.is_some().then(String::new);
        let held = self.held.as_deref();
        let mut lent = self.custody.lend(reservation);
        let env = Environment::initialize_placed(config, held, lent.slot(), kept.as_mut());
        drop(lent);
        if let (Some(slot), Some(log)) = (&self.log, kept) {
            slot.keep(log);
        }
        env
    }

    fn register<'a>(
        &mut self,
        env: &'a Environment,
        arena: &'a BufferArena<P>,
        policy: DmaPolicy,
    ) -> Result<ArenaRegistration<'a>, RegistrationError> {
        ArenaRegistration::register(env, arena, policy)
    }

    fn attach_port<'e>(
        &mut self,
        (shared, probe): (&'e Registrations, &str),
        registration: &mut ArenaRegistration<'_>,
        mappings: &Mappings,
        receive: u32,
        supervisor: Arc<dyn Supervisor>,
        read: &mut PortReading,
    ) -> Result<EnaPort<'e>, DataplaneError> {
        let host = Host::system();
        let port = attach_port_in(
            shared,
            probe,
            registration,
            &host,
            mappings,
            receive,
            supervisor,
            read,
        )?;
        // What the linked driver lacks stands behind the driver's probe log, once for the
        // attached port.
        let lacks = [
            unmarked(sys::ENA_STATISTICS_MARKED, sys::ENA_STATISTICS_MARK),
            unreset(sys::ENA_PROBE_MARKED, sys::ENA_PROBE_MARK),
            unkept(sys::ENA_START_MARKED, sys::ENA_START_MARK),
        ];
        for line in lacks.iter().flatten() {
            self.note(line, echo);
        }
        Ok(port)
    }

    fn map(&mut self, registration: &mut ArenaRegistration<'_>) -> Result<(), RegistrationError> {
        registration.map()
    }

    fn verify(
        &mut self,
        registration: &mut ArenaRegistration<'_>,
    ) -> Result<DmaReport, RegistrationError> {
        registration.verify()
    }

    fn view<'a>(
        &mut self,
        arena: &'a BufferArena<P>,
        reserve: u32,
    ) -> Result<PacketPool<'a>, PacketPoolError> {
        PacketPool::new(arena, PoolKind::PacketReceive, reserve)
    }

    fn header_pool<'a>(
        &mut self,
        arena: &'a BufferArena<P>,
        registration: &ArenaRegistration<'a>,
        device: &DeviceLease,
        budget: &mut EngineBudget,
    ) -> Result<PacketMempool<'a>, MempoolError> {
        PacketMempool::header(arena, registration, device, self.name(0), budget)
    }

    fn payload_pool<'a>(
        &mut self,
        arena: &'a BufferArena<P>,
        registration: &ArenaRegistration<'a>,
        device: &DeviceLease,
        descriptors: u32,
        budget: &mut EngineBudget,
    ) -> Result<PacketMempool<'a>, MempoolError> {
        let name = self.name(1);
        PacketMempool::payload(arena, registration, device, name, descriptors, budget)
    }

    fn receive_pool<'a>(
        &mut self,
        view: &PacketPool<'a>,
        registration: &ArenaRegistration<'a>,
        device: &DeviceLease,
        budget: &mut EngineBudget,
    ) -> Result<PacketMempool<'a>, MempoolError> {
        PacketMempool::receive(view, registration, device, self.name(2), budget)
    }

    fn start_port(
        &mut self,
        port: &mut EnaPort<'_>,
        receive: &PacketMempool<'_>,
        registration: &ArenaRegistration<'_>,
        mappings: &Mappings,
    ) -> Result<StartupReport, DataplaneError> {
        start_port(port, receive, registration, &Host::system(), mappings)
    }

    fn stations(
        &mut self,
        mappings: &Mappings,
        port: u16,
        peers: &[(Ipv4Addr, u16)],
    ) -> Result<(Station, Vec<Station>), DataplaneError> {
        stations(mappings, port, peers)
    }

    fn wire<'w>(
        &mut self,
        local: Station,
        peers: &'w [Station],
        budget: &mut EngineBudget,
    ) -> Result<Wire<'w>, WireError> {
        Wire::new(local, peers, budget)
    }

    fn burst<'b, 'e>(
        &mut self,
        port: EnaPort<'e>,
        wire: Wire<'b>,
        pools: [&'b PacketMempool<'_>; 3],
        registration: &'b ArenaRegistration<'_>,
        watch: RecoveryWatch,
        batch: usize,
        budget: &mut EngineBudget,
    ) -> Result<Burst<'b, EnaPort<'e>>, BurstRefusal<'b, EnaPort<'e>>> {
        Burst::over(port, wire, pools, registration, watch, batch, budget)
    }

    fn port_back<'e>(&mut self, burst: Burst<'_, EnaPort<'e>>) -> EnaPort<'e> {
        burst.into_port()
    }

    fn stop_port(&mut self, port: &mut EnaPort<'_>) -> Result<DeviceStopped, Unproven> {
        stop_port(port)
    }

    fn stop_allowed(&mut self, env: &Environment, mappings: &Mappings) -> Result<(), Unstopped> {
        let port = |bdf: &str| EnaPort::read(env, bdf);
        let host = Host::system();
        let framed = self.posture().frames() != Some(false);
        let files = self.held.is_some();
        let probed = |bdf: &str| framed && probed(env.probe_log(), bdf);
        let stopped = stop_allowed(&host, mappings, port, Command::open, registers_at, probed);
        stopped.map_err(|refused| match refused {
            Unstopped::Unported(why) if !files => Unstopped::Unproven(why),
            Unstopped::Unported(why) => {
                let bdf = mappings.eni.as_ref().map_or("", |eni| &eni.eni.bdf);
                let words = probe_words(env.probe_log(), bdf);
                Unstopped::Unported(format!("{why} (the probe: {words})"))
            }
            refused => refused,
        })
    }

    fn claims(&self) -> bool {
        self.custody.claims()
    }

    fn entered(&self) -> bool {
        self.custody.entered()
    }

    fn release_pool<'a>(
        &mut self,
        pool: PacketMempool<'a>,
        stopped: DeviceStopped,
    ) -> Result<DeviceStopped, (PacketMempool<'a>, DeviceStopped)> {
        pool.release(stopped)
    }

    fn watchdog(
        &mut self,
        deadline: Duration,
        supervisor: Arc<dyn Supervisor>,
    ) -> std::io::Result<Reserved> {
        Watchdog::reserve(deadline, supervisor)
    }

    fn unregister<'a>(
        &mut self,
        registration: ArenaRegistration<'a>,
        watchdog: &Watchdog,
    ) -> Result<Unregistered<'a>, Retained<'a>> {
        registration.unregister(watchdog)
    }

    fn close_port<'e>(
        &mut self,
        port: EnaPort<'e>,
        undone: &Unregistered<'_>,
    ) -> Result<(), Unclosed<'e>> {
        let closed = port.close(undone);
        // SHOWN CONTROL: a port that the driver's close consumed, whatever its status, is the environment's hold of the function no longer.
        if !matches!(closed, Err(Unclosed::Refused(_))) {
            self.custody.closed();
        }
        closed
    }

    fn finish(&mut self, env: Environment, watchdog: &Watchdog) -> Result<(), Unfinished> {
        // SHOWN CONTROL: an environment that finished holds no port, so a start that attached none controls the function no longer either.
        self.custody.finished(env.finish(watchdog))
    }

    fn drop_view(&mut self, view: PacketPool<'_>) {
        drop(view);
    }

    fn release_arena(&mut self, arena: BufferArena<P>) -> Result<Released, ReleaseBlocked<P>> {
        arena.release()
    }

    fn pin(&mut self, arena: &BufferArena<P>) -> Result<bool, PinError> {
        let backing = arena.backing();
        pin::begin(backing.base().as_ptr().addr(), backing.extent())
    }

    fn unpin(&mut self, arena: &BufferArena<P>, ring: bool) {
        if ring {
            return pin::end();
        }
        let backing = arena.backing();
        pin::release(backing.base().as_ptr().addr(), backing.extent());
    }

    fn claim(&mut self, mappings: &Mappings) -> Result<(), DataplaneError> {
        self.custody
            .claim(claim(&Host::system(), mappings, Command::open)?);
        Ok(())
    }

    fn shown(&mut self, env: &Environment) {
        self.custody.shown(|bdf| EnaPort::read(env, bdf));
    }

    fn attached(&mut self, reading: PortReading) {
        self.custody.record(reading);
    }

    fn stop_function(&mut self) -> std::io::Result<()> {
        self.custody.stop()
    }

    fn reset_function(&mut self) -> std::io::Result<()> {
        self.custody.reset(registers_at)
    }

    fn native_log(&mut self) -> Option<String> {
        self.log.as_ref().and_then(KeptLog::take)
    }
}

/// Brings the dataplane up from `config` over the devices `mappings` records,
/// lends it to `body`, and releases it when the body returns.
///
/// `supervisor` is asked to contain by the port, by each recovery of the
/// transport and by the teardown watchdog. The port asks on the calling
/// thread, and the release waits for a watchdog that asked. So where the
/// release's own stop of the port asks, the release returns only if that
/// `contain` returns: one that unwinds leaves the release by the unwind.
/// Where the release reaches the port's stop with the port lost, as where
/// the body stopped it and caught its supervisor's panic, that stage
/// returns unproven, with the device untouched and the supervisor asked
/// for nothing again, whatever that earlier `contain` did. A release held
/// behind an expired watchdog cannot return before the watchdog's worker
/// has ended, behind a `contain` that returned or unwound on that thread,
/// and an expiry interrupts no call in flight. Under a
/// supervisor that parks, a call whose release asks or waits so does not
/// return. Not every held release asks: a body that took the proof of the
/// port it handed back holds the release with nothing asked, and so does a
/// start that claimed no function, attached no port and could not prove
/// the stop of a function its environment was allowed, and one whose
/// caller claimed its network function, that attached no port and whose
/// claim's stop of that function, or the function's reset behind that
/// stop, was not shown. Each of these holds
/// stands under the release's teardown watchdog, whose worker the start
/// reserved ahead of its first stage and whose deadline the release begins
/// ahead of its own, the port's stop among them:
/// where its deadline has passed by the hold, it
/// asks. The stages
/// charge `budget`, which the body then gets. `caller` is the role's own
/// stage, `()` for a client, and the body gets it too. The environment's
/// core is the calling thread's.
///
/// `lines` is the caller's writer for the log the port's driver writes at a
/// re-initialization, which a recovery of the transport runs on the thread
/// that polls it: the port offers that log to `lines` a line a write, and
/// `lines` takes a line whole or refuses it without a wait, so the polling
/// thread writes that log to no descriptor and waits on no reader of it.
/// The handoff counts each line it refuses, and the caller reads its tally.
/// The environment's own log of its initialization is not offered to
/// `lines`: the environment's stage echoes it to the environment's stream
/// on the calling thread, ahead of the port.
///
/// `mark` selects the boot-mark keeper and lends the caller's state-directory lock for the call. The caller must read `mappings` under that lock and keep the lock until process exit if release is held.
/// With [`MarkKeeper::Start`], `lifted` returns the original [`Ended`] even if `lift_boot_mark` fails. If the mark remains at its name, the directory's next start in the same boot can return [`StartError::BootMark`].
///
/// Under [`MarkKeeper::Start`], if the start unwinds or the process exits after `lay_boot_mark` succeeds but before `lifted` runs, the start leaves its boot mark in place.
///
/// The result holds the body's value and the release's outcome. A stage that
/// refuses ends the start: the release runs for what was acquired, and the
/// result holds that stage's [`StartError`] in the body's place. A start
/// over an inventory that is not this host's, from this boot, returns
/// [`StartError::Inventory`] before anything else; a start whose `caller`
/// brings no device beside the port, over an inventory that records a
/// storage controller or no network interface, returns
/// [`StartError::Role`] behind that check; a start whose reserve,
/// payload descriptor count or batch
/// [`DataplaneConfig::check_values`] refuses returns
/// [`StartError::Value`] behind both, with the caller's claim not
/// asked; a caller's stage whose
/// claim of its device refuses returns [`StartError::CallerClaim`] behind
/// those checks and before any stage, so the environment is given no address;
/// and a second start in
/// the process, one that overlaps a start still under way included, returns
/// [`StartError::Second`] behind the inventory's check, the role's, the
/// value check and the caller's claim, and before any stage. A start whose
/// DMA policy admits
/// no address mode on the host's posture returns [`StartError::Dma`] behind
/// those checks and before any stage, with its reservation of the process's
/// one environment given back, so a later start in the process is no second
/// start. A claim the caller's stage took stays with that stage: this
/// refusal calls neither the stage's stop nor its detach.
/// With [`MarkKeeper::Start`], a start that `admit_boot` or `lay_boot_mark` refuses returns [`StartError::BootMark`] after the arena configuration's check and before any stage.
///
/// A body that unwinds runs no release stage and returns no result, and so
/// does a caller's attach, check or `completed` that unwinds. A caller's
/// claim that unwinds does so ahead of the start's reservation, with nothing
/// acquired. A started port stops as
/// its drop stops it, which asks the supervisor to contain where that stop
/// stays unproven, and no port is closed. A stop that itself panics ahead
/// of that request, as the pause in its wait for the function's pending
/// request can where the host's system call policy refuses the sleep, ends
/// in the drop's catch, and the drop then asks the supervisor in the
/// stop's place, once. Where the supervisor returns or panics there, the
/// unwind goes on with its own payload: it then shows the clear of bus
/// mastering read back and does not show a request of the function's own
/// gone, and the port keeps its lease, so the arena stays registered and
/// mapped while the process lives. The caller's stage gets neither
/// its stop nor its detach. The pools, the registration and the arena stay
/// as a held release leaves them, and an environment that had started
/// stays started, so a later start in the process then returns
/// [`StartError::Second`]. An unwind ahead of the environment's stage
/// keeps the start's reservation, so a later start returns that error
/// behind it as well. So does a return that keeps a mapping with the
/// reservation unspent: a failed arena stage whose rollback's unmap the
/// kernel refused, and a refused environment configuration behind which
/// the arena's release held. A caller's
/// stop or detach that unwinds ends the release there: the stages ahead of
/// it ran, and no later stage runs. A caller's `ahead_of_arena_release`
/// that unwinds does so behind every release stage of the start but the
/// arena's: the arena stays mapped, the reservation is kept and no result
/// returns. A caller that outlives an unwind keeps
/// the lock, which it owns outside the frames the unwind drops, for the
/// life of the process, as behind a held release.
///
/// THE DIRECT CALLER'S RULE: a caller of this function lets its process
/// end only with the network function shown stopped, or on a
/// host whose IOMMU contains the function. The rule binds a
/// start that entered its environment's native initialization: the probe
/// there turns the function's bus mastering on, and the release clears it
/// through an attached port's stop, or, for a start that is refused
/// behind its environment with no port attached, at
/// [`ReleaseStage::PortStop`]: through its stop of the allowed functions
/// where its caller claimed nothing, and through the claim's own stop of
/// the network function, with the function's reset read back behind it,
/// where its caller claimed that function, each of
/// which holds the release where it gives
/// no proof. So a start that ends at or
/// behind that initialization with neither stop proven, a release
/// that holds ahead of that proof, and an unwind out of this call can each
/// leave the function's bus mastering on, and neither the call's return
/// nor the process's exit shows the device's writes stopped. The caller
/// then shows the function stopped itself, and where it
/// cannot, it keeps its process until the device is contained from
/// outside. A hosted start ([`hosted`](super::hosted)) is the example for
/// a call that returns: it claims the function ahead of this call, so a
/// start refused at its registration or its port's attach, or whose
/// environment a refused page hold left live and not ready, shows the
/// function stopped and its reset read back inside its release, ahead
/// of everything the release
/// gives back, or is held there; and it reads the function's stop behind
/// the return for every other end, whether the start was refused or
/// stopped and whether the release ran
/// or held. It is the example for an unwind out of this call as well: it
/// catches the unwind, makes the same reading with no release to read,
/// and resumes the unwind only behind that reading, with the lock of the
/// mappings' directory kept. A caller that such an unwind can reach
/// reads the function's stop on that path itself. The rule holds for each
/// function the start attached: a device that the caller's stage attached
/// beside the port needs that stage's stop proven as well, which the
/// caller reads from the release where this call returns and asks of the
/// stage itself where it unwinds, and where it is not proven the caller
/// keeps its process the same way.
#[expect(
    clippy::too_many_arguments,
    reason = "each argument is one of the caller's own resources, which the stages borrow for the call"
)]
pub fn bring_up<P, C, B, R>(
    config: &DataplaneConfig<'_>,
    observed: DmaObserved,
    mappings: &Mappings,
    mark: MarkKeeper<'_>,
    held: Option<Arc<HeldStart>>,
    supervisor: Arc<dyn Supervisor>,
    lines: &Handoff,
    platform: P,
    budget: &mut EngineBudget,
    caller: &mut C,
    body: B,
) -> Ended<R, C::Error>
where
    P: Platform,
    C: CallerStage<P>,
    B: for<'b, 'e> FnOnce(Dataplane<'b, 'e, P>, &'b mut C) -> (Returned<'b, 'e>, R),
{
    if observed.listed(config.dma) && held.is_none() {
        return Ended {
            body: Err(StartError::Unheld),
            release: Ok(ReleaseReport::default()),
        };
    }
    run(
        &mut Native {
            held,
            observed: Some(observed),
            ..Native::default()
        },
        config,
        mappings,
        match mark {
            MarkKeeper::Start(lock) => Some(lock),
            MarkKeeper::Caller(_) => None,
        },
        None,
        supervisor,
        Some(lines),
        platform,
        budget,
        caller,
        body,
    )
}

pub fn short_pool<R, E>(
    config: &DataplaneConfig<'_>,
    ended: &Ended<R, E>,
    held: Option<&HeldStart>,
    free: &NodePages,
) -> Option<String> {
    let unported = matches!(&ended.release, Err(held) if held.cause.unported());
    shortage(config, (ended.body.as_ref().err(), unported), held, free)
}

fn shortage<E>(
    config: &DataplaneConfig<'_>,
    (refused, unported): (Option<&StartError<E>>, bool),
    held: Option<&HeldStart>,
    free: &NodePages,
) -> Option<String> {
    let unprobed = matches!(
        refused,
        Some(StartError::Environment(EnvError::Unprobed { .. }))
    );
    if unprobed || unported {
        let count = free
            .total()
            .map_or("an unread count of".to_owned(), |free| free.to_string());
        let page = config.arena.hugepage.bytes();
        return Some(format!(
            "{count} pages of {page} bytes are free in the hugepage pool {} beside what this start holds",
            config.hugepage_dir.display()
        ));
    }
    let Some(StartError::Arena(failure)) = refused else {
        return None;
    };
    let short = InitError::Os {
        phase: InitPhase::Map,
        region: Region::Buffers,
        code: OsCode(libc::ENOMEM),
    };
    let arena = config.arena.validate().ok()?;
    let page = arena.hugepage().bytes();
    let wanted = u64::try_from(arena.backing_len() / page).ok()?;
    let held = held.filter(|_| failure.error == short)?;
    let page = u64::try_from(page).ok()?;
    Some(held.short_pool(wanted, page, free.total(), &free.each()))
}

/// [`bring_up`] over `stages`. The arena and the environment are this
/// frame's: every stage between them borrows one or both, so those stages
/// and their release run inside [`Start::devices`], and the environment's
/// finish, the view's drop, the caller's place ahead of the arena's
/// release and that release follow here.
///
/// `reserved` is the start's reservation of the process's one environment
/// where the caller took it ahead of this call, as a start does that
/// answers a second start ahead of what it builds for itself; the
/// bring-up then uses that reservation and takes none of its own. A
/// reservation handed over is given back where the start ends ahead of its
/// use: at a stale inventory, at the role's refusal, at a refused value or
/// at a refused claim.
///
/// With [`MarkKeeper::Start`], `run` uses `mark` to write the boot mark before the arena stage maps device memory. With `None`, the caller manages the boot mark.
///
/// `lines` is the start's writer for its port's reset log, where the
/// caller lends one: the port the start attaches then offers each
/// re-initialization's log to it ([`EnaPort::replay_to`]). A start that
/// lends none leaves its port the environment's replay: the echo to the
/// stream the native libraries log to, whose write hands each line to a
/// bounded queue and waits on no reader.
#[expect(
    clippy::too_many_arguments,
    reason = "the arguments of `bring_up`, the binding of its stages and the caller's reservation"
)]
pub(crate) fn run<P, S, C, B, R>(
    stages: &mut S,
    config: &DataplaneConfig<'_>,
    mappings: &Mappings,
    mark: Option<&OwnerLock>,
    reserved: Option<Reservation<'static>>,
    supervisor: Arc<dyn Supervisor>,
    lines: Option<&Handoff>,
    platform: P,
    budget: &mut EngineBudget,
    caller: &mut C,
    body: B,
) -> Ended<R, C::Error>
where
    P: Platform,
    S: Stages<P>,
    C: CallerStage<P>,
    B: for<'b, 'e> FnOnce(Dataplane<'b, 'e, P>, &'b mut C) -> (Returned<'b, 'e>, R),
{
    let unstarted = |error| Ended {
        body: Err(error),
        release: Ok(ReleaseReport::default()),
    };
    if let Err(error) = stages.current(mappings) {
        return unstarted(StartError::Inventory(error));
    }
    // The role stands ahead of the claim, the reservation, the arena and the environment. That stage's list holds every device the inventory records, and its initialization is given each address on the list, so a client's start over an owner's inventory would hand it the owner's controller.
    if !caller.brings_device()
        && let Err(lines) = client_inventory(mappings)
    {
        return unstarted(StartError::Role(lines));
    }
    // On value failure, this start drops any caller-supplied reservation unspent and returns before the caller's claim, the reservation read, and the first stage. A corrected retry returns `Second` if another start holds or has spent the process's reservation.
    if let Err(error) = config.check_values() {
        return unstarted(StartError::Value(error));
    }
    // The caller's claim stands ahead of the reservation, the arena and the environment, whose initialization is
    // given the inventory's addresses. What that initialization does to an allowed NVMe function is the pinned
    // library's and is not read here, so the claim precedes it whatever it does. For a start whose caller
    // claimed nothing of it, the ENI's address has no recorded PCI pair and no claim: the port's attach holds it
    // by its own checks. A caller that claimed that address ahead of this bring-up, as a hosted start does, held
    // it to the ENA's IDs.
    if let Err(error) = caller.claim() {
        return unstarted(StartError::CallerClaim(error));
    }
    // The slot keeps the process's one start, and gives it back only where this start returns with nothing mapped: at each return ahead of the arena's stage, at a failed arena stage whose rollback unmapped, and behind an arena's release that ran to its end where the environment's stage refused its configuration.
    let Some(reservation) = reserved.or_else(|| stages.reserve()) else {
        return unstarted(StartError::Second);
    };
    let mut reservation = Slot(Some(reservation));
    let Some(core) = stages.core() else {
        reservation.give_back();
        return unstarted(StartError::Core);
    };
    let validated = match config.arena.validate() {
        Ok(validated) => validated,
        Err(error) => {
            reservation.give_back();
            return unstarted(StartError::Config(error));
        }
    };
    // THE MARK IS READ AHEAD OF THE POSTURE AND LAID BEHIND IT: a mark of the running boot refuses the start whatever the host's posture, as it refuses a hosted start, whose mark stands ahead of this call. The lay stands behind the posture's check, since no release would lift a mark that a start laid ahead of that refusal. The caller holds the lock across both.
    let boot = mappings.boot.as_str();
    if let Some(lock) = mark
        && let Err(refused) = lock.admit_boot(Some(boot))
    {
        reservation.give_back();
        return unstarted(StartError::BootMark(refused.to_string()));
    }
    // THE POLICY IS HELD TO THE POSTURE AHEAD OF THE PROBE: the environment's initialization maps, enables and resets each device the inventory names, and the registration behind it is the first stage that takes the start's policy. Where the registration's rule admits neither address mode for what the host shows now, that stage would refuse whichever mode the environment chose, so the start ends here, with nothing mapped, no mark laid and its reservation given back.
    let observed = stages.observed();
    if !observed.admitted(config.dma) {
        reservation.give_back();
        // Where the policy forbids the posture, no change of the kernel's two settings would admit it.
        let movable = observed.movable.filter(|_| config.dma.allow_no_iommu);
        return unstarted(StartError::Dma(DmaObserved {
            movable,
            ..observed
        }));
    }
    // THE WATCHDOG'S WORKER STANDS AHEAD OF THE PROBE: the thread, its name and the state it shares are allocated here, ahead of the mark's lay, of the arena and of the environment's initialization, so the release's begin of the deadline, a stamp of the clock under that state's lock, asks for no memory while a device may write. The reservation returns only once the worker stands in its first wait, so what the new thread asks for on its own thread where it starts lies ahead of the mark and of the probe as well. Its deadline begins where the release begins. A refusal ends the start with no mark laid, nothing mapped, nothing probed and its reservation of the environment given back.
    let watch = match stages.watchdog(config.teardown, Arc::clone(&supervisor)) {
        Ok(watch) => watch,
        Err(refused) => {
            reservation.give_back();
            return unstarted(StartError::Watchdog(refused.kind()));
        }
    };
    let laid = mark.map(|lock| lock.lay_boot_mark(boot).map(|laid| (lock, laid)));
    let laid = match laid.transpose() {
        Ok(laid) => laid,
        Err(refused) => {
            reservation.give_back();
            return unstarted(StartError::BootMark(refused.to_string()));
        }
    };
    let arena = match stages.arena(&validated, platform, budget) {
        Ok(arena) => arena,
        Err(failure) => {
            // A rollback whose unmap the kernel refused keeps its mapping, which nothing retries, and the start keeps its reservation beside it.
            let release = match failure.retained {
                None => {
                    reservation.give_back();
                    Ok(ReleaseReport::default())
                }
                Some(mapping) => Err(Held {
                    stage: ReleaseStage::ArenaRelease,
                    cause: Cause::Mapping(mapping),
                    ran: Vec::new(),
                }),
            };
            let body = Err(StartError::Arena(failure));
            return lifted(Ended { body, release }, laid, false);
        }
    };
    // The arena's value leaves this frame through its release alone. A held release and an unwind leak it with its platform, so no platform's drop unmaps memory a device may still reach.
    let arena = ManuallyDrop::new(arena);
    // The hook stands behind the arena's custody: an unwind out of it leaves the arena mapped and the reservation kept.
    caller.completed(Stage::Arena);
    let allowed = allowed_devices(mappings);
    let environment = EnvConfig {
        core,
        hugepage_dir: config.hugepage_dir,
        allowed: &allowed,
    };
    let alone = stages.claims() && mappings.nvme.is_some();
    // THE LIST OF THE STAGES THAT RAN HAS ITS ROOM AHEAD OF THE PROBE: it is made here, behind the arena and ahead of the environment's stage, with room for every stage of a release, so a release that notes a stage asks for no memory. With the watchdog's worker, reserved above, that is what this start moves ahead of the probe: from a release's entrance to the port's stop, neither the release's own steps nor the begin of its deadline ask for memory. The errors that a port and the stages build behind a clear or a stop that failed, and the line a port writes of a stop that is not shown, are made where they were and stand outside this.
    let mut start = Start {
        stages,
        config,
        mappings,
        supervisor,
        lines,
        contained: observed.contained(),
        ran: Vec::with_capacity(ReleaseStage::COUNT),
        platform: PhantomData,
    };
    // With the guest IOMMU disabled, devices address physical frames directly. Pinning before environment initialization keeps those addresses stable during probing.
    // `ring` holds whether this start's pin made the process's ring: `None` where the first look gave no device a frame and the start pinned nothing.
    let ring = match observed.frames() {
        Some(true) => start.stages.pin(&arena).map(Some),
        _ => Ok(None),
    };
    let environment = match ring {
        Err(refused) => Err(StartError::Pin(refused)),
        Ok(_) => {
            let environment = start.stages.environment(&environment, &mut reservation.0);
            environment.map_err(StartError::Environment)
        }
    };
    let (body, ended) = match environment {
        Err(error) => (Err(error), Ok(())),
        Ok(env) => {
            // SHOWN CONTROL: read here, with the environment live and ahead of every stage that can refuse, so that a start refused at its registration has the answer as one refused at its port's attach has.
            start.stages.shown(&env);
            let mut view = None;
            let (body, devices) = match env.unheld() {
                // The environment is live and not ready: its probe ran, so the stop of what it was allowed stands ahead of its finish, as for a start that attached no port.
                Some(refused) => {
                    let stopped = start.halted(&env, Watch::begin(watch));
                    let refused = StartError::Environment(EnvError::Pin(refused));
                    (Err(refused), stopped)
                }
                None => {
                    caller.completed(Stage::Environment);
                    start.devices(budget, &env, &arena, &mut view, caller, body, watch)
                }
            };
            let ended = devices.and_then(|watchdog| start.finish(env, view, Some(watchdog)));
            (body, ended)
        }
    };
    // The caller's place between the finish and the arena's release: behind a finish that returned, and where the environment's stage refused, behind which no finish runs. A release that held gets no call. The finish records the view's drop last, and only for a view the start made. An unwind out of the call leaves the arena mapped and the reservation kept.
    if ended.is_ok() && !matches!(body, Err(StartError::Pin(_))) {
        caller.ahead_of_arena_release(start.ran.last() == Some(&ReleaseStage::ViewDrop));
    }
    let released = ended.and_then(|()| {
        if let Ok(Some(made)) = ring {
            // Behind an environment's stage that may have probed and that no finish followed, the libraries' pages stay pinned, because a device may still write to them.
            let probed = matches!(&body, Err(StartError::Environment(refused)) if refused.probed());
            let finished = start.ran.contains(&ReleaseStage::EnvironmentFinish);
            start.stages.unpin(&arena, made && (finished || !probed));
        }
        start.release_arena(ManuallyDrop::into_inner(arena))
    });
    let release = match released {
        Ok(()) => Ok(ReleaseReport { stages: start.ran }),
        Err((stage, cause)) => Err(Held {
            stage,
            cause,
            ran: start.ran,
        }),
    };
    // A reservation the environment's stage left unspent clears the process's latch here, behind an arena's release that ran to its end. Behind a held release the arena can stay mapped, and the reservation stays with it.
    if release.is_ok() {
        reservation.give_back();
    }
    lifted(Ended { body, release }, laid, alone)
}

/// A successful release permits a lift after an arena failure or a pre-probe environment refusal. Otherwise, the release must record `PortStop`. With `alone` set, `PortStop` proves only that the claimed network function stopped, so `Registration` and `CallerAttach` errors, and an `Environment` error behind a probe, keep the mark for the next start. `lifted` returns `ended` even if the lift fails.
fn lifted<R, E>(
    ended: Ended<R, E>,
    laid: Option<(&OwnerLock, BootMark)>,
    alone: bool,
) -> Ended<R, E> {
    let unprobed = match &ended.body {
        Err(StartError::Arena(_) | StartError::Pin(_)) => true,
        Err(StartError::Environment(refused)) => !refused.probed(),
        _ => false,
    };
    let refused = matches!(
        ended.body,
        Err(StartError::Environment(_) | StartError::Registration(_) | StartError::CallerAttach(_))
    );
    let covers = !(alone && refused);
    let stopped = |report: &ReleaseReport| {
        unprobed || (covers && report.stages.contains(&ReleaseStage::PortStop))
    };
    if let Some((lock, laid)) = laid
        && ended.release.as_ref().is_ok_and(stopped)
    {
        let _ = lock.lift_boot_mark(laid);
    }
    ended
}

impl<E> Cause<E> {
    pub fn unported(&self) -> bool {
        matches!(self, Self::Unported)
    }
}

/// A release stage that refused, and why.
type Refused<E> = (ReleaseStage, Cause<E>);

/// The start's reservation of the process's one environment, in the slot
/// the environment's stage takes it out of. A reservation still in the
/// slot is kept wherever the slot drops, by a return or by an unwind, so
/// the process stays latched: a start that ends with its arena mapped, or
/// with a mapping its rollback kept, admits no later start beside that
/// mapping. [`Slot::give_back`] alone clears the latch, and the start
/// calls it only on a return that left nothing mapped.
struct Slot(Option<Reservation<'static>>);

impl Slot {
    /// Gives a reservation still in the slot back, which clears the
    /// process's latch.
    fn give_back(mut self) {
        drop(self.0.take());
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        // A forgotten reservation never clears the latch.
        std::mem::forget(self.0.take());
    }
}

/// Holds the release at `stage` once the teardown's deadline has passed,
/// and the stage does not begin. The check reads the watchdog's clock
/// itself through [`Watchdog::due`], so it holds for a deadline whose
/// expiry the worker has not published as well as for one it has, and the
/// watchdog then asks the supervisor to contain. The check stands ahead
/// of the stage and interrupts no call that was already admitted.
fn in_time<E>(watchdog: &Watchdog, stage: ReleaseStage) -> Result<(), Refused<E>> {
    if watchdog.due() {
        return Err((stage, Cause::Expired));
    }
    Ok(())
}

/// The exit of a watched release stage that refused: reads the teardown's
/// deadline as the exit of a release that ran to its end reads it, through
/// the watchdog's final checkpoint, and returns `refused`, the stage and
/// its own cause, unchanged. A deadline the read finds passed is latched
/// as expired, so the watchdog asks the supervisor to contain before its
/// drop returns; one with time left ends there, as its drop would end it.
fn behind<E>(watchdog: &Watchdog, refused: Refused<E>) -> Refused<E> {
    watchdog.disarm();
    refused
}

/// The teardown watchdog of a release whose deadline has begun, as each frame of the release holds it. EVERY EXIT BEHIND THE TEARDOWN WATCHDOG'S ARMING READS THE DEADLINE: where this value drops, it makes the watchdog's final checkpoint, a read of the clock under the watchdog's lock, ahead of the watchdog's own drop, which reads no clock. A return has made that checkpoint already, at the environment's finish or through [`behind`], and the drop then finds the decision made. An unwind out of a watched stage drops this value as it passes the frame that holds it, behind the drop of a port that the unwound stage still held, so a deadline that passed inside that stage or inside that port's drop is latched there also where the worker has not published it, and the watchdog asks the supervisor to contain before its drop returns. The checkpoint says nothing of the call that unwound: an expiry does not show that a stop in flight finished.
struct Watch(Watchdog);

impl Watch {
    /// Begins the deadline of the worker that the start reserved, by [`Reserved::begin`].
    fn begin(watch: Reserved) -> Self {
        Self(watch.begin())
    }
}

impl std::ops::Deref for Watch {
    type Target = Watchdog;

    fn deref(&self) -> &Watchdog {
        &self.0
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.0.disarm();
    }
}

/// One start's fixed inputs and the release stages that completed so far.
struct Start<'s, P, S> {
    stages: &'s mut S,
    config: &'s DataplaneConfig<'s>,
    mappings: &'s Mappings,
    supervisor: Arc<dyn Supervisor>,
    /// The writer the start's caller lent for the port's reset log.
    lines: Option<&'s Handoff>,
    contained: bool,
    ran: Vec<ReleaseStage>,
    platform: PhantomData<fn(P)>,
}

/// The pools that exist, in release order: receive, header, payload.
type Pools<'r> = [Option<PacketMempool<'r>>; 3];

/// Unwraps a stage's result inside the labeled block `$up` and tells
/// `$caller` that the stage completed, or leaves the block with the stage's
/// error.
macro_rules! stage {
    ($up:lifetime, $caller:ident, $stage:ident, $result:expr) => {
        match $result {
            Ok(acquired) => {
                $caller.completed(Stage::$stage);
                acquired
            }
            Err(error) => break $up Err(StartError::$stage(error)),
        }
    };
}

impl<'s, P: Platform, S: Stages<P>> Start<'s, P, S> {
    /// The stages from the registration to the burst, the body, and the
    /// release through the caller's detach: everything that borrows the
    /// environment, which finishes once this returns. `view` receives the
    /// receive view, which outlives the environment's finish.
    ///
    /// Returns the body's value or the refusing stage's error, and the
    /// release's outcome so far: the release's teardown watchdog, which the
    /// environment's finish takes, or the
    /// release stage that refused. `watch` is the worker that [`run`]
    /// reserved ahead of the start's first stage: each road of this call
    /// begins its deadline once, where its release begins. A refused
    /// registration runs one release stage here, the port's stop stage,
    /// which stands ahead of the environment's
    /// finish: the stop of the functions the environment was allowed for a
    /// start that claimed no function, and the claim's own stop, with the
    /// function's reset behind it, for one
    /// whose caller claimed its network function.
    #[expect(
        clippy::type_complexity,
        reason = "the start's outcome and the release's are independent, and each is a result"
    )]
    #[expect(
        clippy::too_many_arguments,
        reason = "what the stages borrow, the caller with its body, and the worker reserved ahead of the probe"
    )]
    fn devices<'e, 'a, C, B, R>(
        &mut self,
        budget: &mut EngineBudget,
        env: &'e Environment,
        arena: &'a BufferArena<P>,
        view: &mut Option<PacketPool<'a>>,
        caller: &mut C,
        body: B,
        watch: Reserved,
    ) -> (
        Result<R, StartError<C::Error>>,
        Result<Watch, Refused<C::Error>>,
    )
    where
        's: 'e,
        C: CallerStage<P>,
        B: for<'b> FnOnce(Dataplane<'b, 'e, P>, &'b mut C) -> (Returned<'b, 'e>, R),
    {
        let config = self.config;
        let mut registration = match self.stages.register(env, arena, config.dma) {
            Ok(registration) => registration,
            Err(error) => {
                let release = self.halted(env, Watch::begin(watch));
                return (Err(StartError::Registration(error)), release);
            }
        };
        caller.completed(Stage::Registration);
        if let Err(error) = caller.attach(&mut registration) {
            let (unattached, watchdog) = ([None, None, None], Watch::begin(watch));
            let release =
                self.descend(env, caller, registration, false, None, unattached, watchdog);
            return (Err(StartError::CallerAttach(error)), release);
        }
        caller.completed(Stage::CallerAttach);
        let mappings = self.mappings;
        // SHOWN CONTROL: read again ahead of the attach, by the reading the attach itself makes first, and then by the attach, whose own reading is recorded whatever the attach answers: an attach that reads its port and then refuses at a later step leaves what its reading shows. A reading the attach did not make stands as one that failed, and changes nothing.
        self.stages.shown(env);
        let attached = port::attached(
            self.stages,
            (env.registrations(), env.probe_log()),
            &mut registration,
            mappings,
            config.receive,
            &self.supervisor,
            self.lines,
        );
        let mut port = match attached {
            Ok(port) => port,
            Err(error) => {
                let (unattached, watchdog) = ([None, None, None], Watch::begin(watch));
                let release =
                    self.descend(env, caller, registration, true, None, unattached, watchdog);
                return (Err(StartError::PortAttach(error)), release);
            }
        };
        caller.completed(Stage::PortAttach);
        // The device the port's attach leased, kept here because a body may take the port's proof and its lease with it.
        let leased = port.device_lease().map(DeviceLease::device);
        let mut pools = [None, None, None];
        let stages = &mut *self.stages;
        let started = 'up: {
            stage!('up, caller, Map, stages.map(&mut registration));
            stage!('up, caller, Verify, stages.verify(&mut registration));
            stage!('up, caller, CallerCheck, caller.check(&registration, arena));
            let mut told = |stage| caller.completed(stage);
            let rigged = port::rigged(
                stages,
                config,
                mappings,
                arena,
                &registration,
                &mut port,
                budget,
                &mut told,
            );
            rigged.map_err(|unrigged| {
                (*view, pools) = (unrigged.view, unrigged.pools);
                unrigged.error
            })
        };
        // Every outcome behind the port's attach hands the port to the one release. THE RELEASE BEGINS WHERE THE START ENDS: its deadline is begun here, ahead of its first stage, which is the burst's hand-back where the body handed its transport back, and where the body did not begin it itself ahead of a stop of its own.
        let (outcome, port, watchdog) = match started {
            Err(error) => (Err(error), port, Watch::begin(watch)),
            Ok(rig) => {
                let over = port::Over {
                    arena,
                    registration: &registration,
                    budget,
                };
                let teardown = Teardown::over(watch);
                let (outcome, port::Left(returned)) = port::lent(
                    self.stages,
                    config,
                    &self.supervisor,
                    &rig,
                    port,
                    over,
                    Some(&teardown),
                    &mut self.ran,
                    caller,
                    C::completed,
                    body,
                    |_, _, returned| port::Left(returned),
                );
                let watchdog = teardown.watch();
                let port = port::port_of(self.stages, &mut self.ran, returned);
                let (made, laid) = rig.into_parts();
                (*view, pools) = (Some(made), laid);
                (outcome, port, watchdog)
            }
        };
        let port = Some((port, leased));
        let release = self.descend(env, caller, registration, true, port, pools, watchdog);
        (outcome, release)
    }

    /// The release from the caller's stop proof through the caller's detach,
    /// for `registration` and whatever else exists: the caller's stage where
    /// it `attached`, the port with the device its attach leased, and its
    /// pools. Where no port attached, the port's stop stage stops the
    /// functions the environment was allowed in its place, for a start that
    /// claimed none, with `env` as the environment whose port shows the
    /// start's control of its network function, and asks the claim's own
    /// stop, and behind it the function's reset, for a start whose caller
    /// claimed that function.
    ///
    /// The release stands under `watchdog` from its first stage on: its
    /// caller began the deadline ahead of the burst's hand-back, where that
    /// was the first stage, and else ahead of this call, so ahead of the
    /// caller's stop where the caller's stage attached and ahead of the
    /// port's stop stage where it did not. Returns the watchdog, which the environment's
    /// finish reads. EVERY EXIT UNDER THE WATCHDOG READS THE
    /// DEADLINE: a stage that refuses, the lease a failed attach of the
    /// caller's kept among them, leaves through [`behind`], behind the drop
    /// of a port the refusal left running, whose stop so stands under the
    /// watchdog too. An unwind out of a stage drops the watchdog's value in
    /// this frame, behind the port that the stages' frame held, and that
    /// drop makes the same checkpoint ([`Watch`]).
    #[expect(
        clippy::too_many_arguments,
        reason = "what the release takes down, and the watchdog where the release began ahead of this call"
    )]
    fn descend<C: CallerStage<P>>(
        &mut self,
        env: &Environment,
        caller: &mut C,
        registration: ArenaRegistration<'_>,
        attached: bool,
        port: Option<(EnaPort<'_>, Option<DeviceId>)>,
        pools: Pools<'_>,
        watchdog: Watch,
    ) -> Result<Watch, Refused<C::Error>> {
        let released = self.released(env, caller, registration, attached, port, pools, &watchdog);
        match released {
            Ok(()) => Ok(watchdog),
            Err(refused) => Err(behind(&watchdog, refused)),
        }
    }

    /// The stages of [`descend`](Self::descend), in order. Under `watchdog`, a
    /// stage the watchdog expired ahead of does not begin, and a stage that
    /// refuses ends them with its own cause. A started port that a refusal
    /// ahead of its stop leaves running is this call's, and stops as its
    /// drop stops it where this call returns.
    #[expect(
        clippy::too_many_arguments,
        reason = "what the release takes down, and the watchdog it stands under"
    )]
    fn released<C: CallerStage<P>>(
        &mut self,
        env: &Environment,
        caller: &mut C,
        mut registration: ArenaRegistration<'_>,
        attached: bool,
        port: Option<(EnaPort<'_>, Option<DeviceId>)>,
        pools: Pools<'_>,
        watchdog: &Watchdog,
    ) -> Result<(), Refused<C::Error>> {
        // The registration counts the port's lease until a proof of the port's device reaches it.
        let mut counted = port.as_ref().and_then(|(_, leased)| *leased);
        if attached {
            let stage = ReleaseStage::CallerStop;
            in_time(watchdog, stage)?;
            let proof = caller
                .stop()
                .map_err(|error| (stage, Cause::Caller(error)))?;
            if let Some(proof) = proof {
                // A proof of the port's device retires the port's lease and none of the caller's.
                if Some(proof.device()) == counted {
                    counted = None;
                }
                registration
                    .device_stopped(proof)
                    .map_err(|error| (stage, Cause::Registration(error)))?;
            }
            // Every lease the registration counts beside the port's is the caller's and has no proof.
            let port = u32::from(counted.is_some());
            let unstopped = registration.devices().saturating_sub(port);
            if unstopped > 0 {
                return Err((stage, Cause::CallerUnstopped(unstopped)));
            }
            self.ran.push(stage);
        }
        in_time(watchdog, ReleaseStage::PortStop)?;
        let port = match port {
            None => {
                self.stop_allowed(env, registration.devices() > 0)?;
                None
            }
            Some((mut port, _)) => {
                let stopped = port::stopped(self.stages, &mut port, &mut self.ran)?;
                let begins = |stage| in_time(watchdog, stage);
                let (stopped, given) =
                    port::given_back(self.stages, pools, stopped, &mut self.ran, begins);
                given?;
                registration
                    .device_stopped(stopped)
                    .map_err(|error| (ReleaseStage::Undo, Cause::Registration(error)))?;
                Some(port)
            }
        };
        // A caller's attach that failed with its lease kept leaves a device without a stop proof, which the undo refuses: the release holds here, with no undo attempted.
        let kept = registration.devices();
        if kept > 0 {
            return Err((ReleaseStage::Undo, Cause::CallerUnstopped(kept)));
        }
        let undone = self
            .stages
            .unregister(registration, watchdog)
            .map_err(|retained| (ReleaseStage::Undo, Cause::Registration(retained.error)))?;
        self.ran.push(ReleaseStage::Undo);
        if let Some(port) = port {
            in_time(watchdog, ReleaseStage::PortClose)?;
            self.stages
                .close_port(port, &undone)
                .map_err(|refused| (ReleaseStage::PortClose, Cause::Port(refused.error())))?;
            self.ran.push(ReleaseStage::PortClose);
        }
        if attached {
            in_time(watchdog, ReleaseStage::CallerDetach)?;
            caller
                .detach(&undone)
                .map_err(|error| (ReleaseStage::CallerDetach, Cause::Caller(error)))?;
            self.ran.push(ReleaseStage::CallerDetach);
        }
        Ok(())
    }

    /// Arms a teardown watchdog where the stage takes one, for a start that reserved none ahead of its probe: a refusal holds the release at `stage`.
    fn watchdog<E>(&mut self, stage: ReleaseStage) -> Result<Watch, Refused<E>> {
        self.stages
            .watchdog(self.config.teardown, Arc::clone(&self.supervisor))
            .map(Watch::begin)
            .map_err(|error| (stage, Cause::Watchdog(error.kind())))
    }

    /// The release of a start that made no registration, behind a
    /// registration that refused and behind an environment that a refused
    /// page hold left live: the port's stop stage alone, under `watchdog`,
    /// whose deadline the caller began ahead of this call and which the environment's
    /// finish then reads. The stage is admitted only inside the deadline, as in
    /// [`released`](Self::released), by a read of the clock and not of the
    /// published expiry alone: where the deadline has passed by then, the release is held at the stage as expired and the
    /// stop is not called. A stop that gives no proof holds the release
    /// at the port's stop, with the stop's own cause. A hold, the gate's and that of a
    /// stop that gives no proof, leaves through [`behind`], as every exit
    /// behind the arming that returns does; an unwind out of the stop makes
    /// the same checkpoint where this frame drops the watchdog ([`Watch`]).
    fn halted<E>(&mut self, env: &Environment, watchdog: Watch) -> Result<Watch, Refused<E>> {
        let stage = ReleaseStage::PortStop;
        let stopped = in_time(&watchdog, stage).and_then(|()| self.stop_allowed(env, false));
        match stopped {
            Ok(()) => Ok(watchdog),
            Err(refused) => Err(behind(&watchdog, refused)),
        }
    }

    /// The port's stop stage of a start that attached no port: the
    /// environment's probe can have enabled the network function it was allowed,
    /// and no port's stop clears one. A stop that gives no proof holds the
    /// release here as unproven, and the stop itself asks nothing of the
    /// supervisor. The stage stands under the release's teardown watchdog,
    /// as a port's stop does: each clear is one
    /// write of a command
    /// register between two reads of it and waits on no thread of this
    /// process, and a configuration access can wait while the kernel holds
    /// the function's configuration access locked, as during a reset. The
    /// stage then waits with it, with nothing given back, and where the
    /// wait passes the deadline the watchdog asks the supervisor to
    /// contain. Which stop the stage makes is
    /// decided here, once, for every set of stages. Under a claim the stage
    /// speaks of the network function alone: it asks the claim's own stop
    /// ([`Stages::stop_function`]), which the start's caller then asks no
    /// second time where the bring-up returns, and behind a stop that is
    /// shown the function's reset through the port that holds it
    /// ([`Stages::reset_function`]), and makes no stop of the allowed
    /// functions. The reset stands under that watchdog as well, and no
    /// deadline ends it: each of its two waits
    /// is a budget of pauses taken from the reset timeout the device
    /// states, with a read of the device's status behind each pause, and
    /// its last check of the function's pending request makes reads of its
    /// own. A reset that is not shown holds the release here as a
    /// stop that is not shown does, and so does a function that no port of
    /// the environment holds, which nothing
    /// resets: a start of that shape ends held here also where the
    /// function's bus mastering reads off with no request pending, and its
    /// caller reads the hold,
    /// as a hosted start's does, which then contains. So under a claim no
    /// release goes on from this stage without a reset read back, on each
    /// of the four refusals that reach it. For a start
    /// that claimed nothing the stage hands that stop what shows the start's control: the
    /// environment, whose port at the recorded address the stop reads.
    fn stop_allowed<E>(&mut self, env: &Environment, leased: bool) -> Result<(), Refused<E>> {
        let stage = ReleaseStage::PortStop;
        let cause = if self.stages.claims() {
            // NO MEMORY THAT A DEVICE CAN STILL WRITE IS GIVEN BACK: the claim's stop shows the function's bus mastering off, which does not show that the device writes no more, so the function's own reset, read back, stands behind it and ahead of every stage that gives memory back. A reset that is not shown holds the release here as a stop that is not shown does, and so does a function that no port of the environment holds.
            let stopped = self.stages.stop_function();
            let reset = stopped.and_then(|()| self.stages.reset_function());
            reset.err().map(|_| Cause::Unproven)
        } else {
            match self.stages.stop_allowed(env, self.mappings) {
                Ok(()) => None,
                Err(Unstopped::Unported(why)) if !leased => {
                    self.lines.inspect(|lines| unported(lines, &why));
                    Some(Cause::Unported)
                }
                Err(Unstopped::Unported(why) | Unstopped::Unproven(why)) => {
                    self.lines
                        .inspect(|lines| unstopped(lines, &why, &*self.supervisor, self.contained));
                    Some(Cause::Unproven)
                }
            }
        };
        if let Some(cause) = cause {
            return Err((stage, cause));
        }
        self.ran.push(stage);
        Ok(())
    }

    /// The environment's finish under the teardown watchdog, and the view's
    /// drop behind it. The watchdog is the release's own, whose deadline began
    /// where the release began; a start of several owners that made no
    /// registration hands none, and one
    /// is armed here.
    fn finish<E>(
        &mut self,
        env: Environment,
        view: Option<PacketPool<'_>>,
        watchdog: Option<Watch>,
    ) -> Result<(), Refused<E>> {
        let stage = ReleaseStage::EnvironmentFinish;
        let watchdog = match watchdog {
            Some(watchdog) => watchdog,
            None => self.watchdog(stage)?,
        };
        self.stages
            .finish(env, &watchdog)
            .map_err(|unfinished| match unfinished {
                Unfinished::Registered(_, live) => {
                    behind(&watchdog, (stage, Cause::Registered(live)))
                }
                Unfinished::Expired(_) | Unfinished::Contained(_) => (stage, Cause::Expired),
            })?;
        self.ran.push(stage);
        if let Some(view) = view {
            self.stages.drop_view(view);
            self.ran.push(ReleaseStage::ViewDrop);
        }
        Ok(())
    }

    /// The arena's release, last: a blocked release or a refused unmap holds.
    fn release_arena<E>(&mut self, arena: BufferArena<P>) -> Result<(), Refused<E>> {
        let stage = ReleaseStage::ArenaRelease;
        match self.stages.release_arena(arena) {
            Ok(Released::Complete) => {
                self.ran.push(stage);
                Ok(())
            }
            Ok(Released::Retained(mapping)) => Err((stage, Cause::Mapping(mapping))),
            Err(blocked) => {
                let cause = Cause::ReleaseBlocked {
                    held: blocked.held,
                    served: blocked.served,
                    registrations: blocked.registrations,
                };
                // The blocked arena stays mapped: leaked with its platform, as every held release leaves it.
                std::mem::forget(blocked.arena);
                Err((stage, cause))
            }
        }
    }
}

pub(crate) mod several;

#[cfg(test)]
#[path = "bringup_custody_tests.rs"]
mod custody_tests;
