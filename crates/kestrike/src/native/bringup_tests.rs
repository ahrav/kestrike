//! The bring-up and its one release path over scripted stages. The script
//! builds each native value through the constructors the crate's tests
//! already have: a detached environment, a registration over the scripted
//! DMA port, a detached port over a scripted PCI function, and mock packet
//! pools over the start's own heap arena. So the gates of the pieces run for
//! real under it: the registration's device count, the environment's
//! registration count, the port's stop and close, and the arena's release.

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::mem::MaybeUninit;
use std::net::Ipv4Addr;
use std::os::unix::fs::FileExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use super::bringup::{
    CallerStage, Cause, Custody, Dataplane, DataplaneConfig, Ended, Held, KeptLog, MarkKeeper,
    Native, Release, ReleaseReport, ReleaseStage, Returned, Stage, Stages, StartError, ValueError,
    run,
};
use super::burst::{Burst, BurstError, BurstRefusal, BurstReport, Link, Port, Unproven};
use super::dataplane::{
    DataplaneError, SOURCE_PORTS, StartupReport, Stop, Unstopped, allowed_devices, attach_port_in,
    claim, controls, current, owners_devices, stations, stop_functions, stop_port,
};
use super::dataplane_tests::{COVERS, MOUNTS, UNSHOWN, bound, host, mappings};
use super::dma::{DmaObserved, DmaPolicy, DmaReport, IovaMode};
use super::ena::{EnaPort, Llq, PortError, PortReading, PortReport, Unclosed};
use super::ena_reset::tests::{Act, Card};
use super::ena_reset_log_tests::dpdk_lines_leave_standard_error;
use super::env::{
    EnvConfig, EnvError, Environment, Lcore, PciAddress, Registrations, Reservation, Unfinished,
};
use super::frame_held_tests;
use super::handoff::Handoff;
use super::handoff::tests::{DEADLINE, Kept, tally};
use super::hosted::{self, Counts, Given, Locked, Ran, Record, Streams};
use super::mempool::{MempoolError, OpsState, PacketMempool, Role};
use super::mock::{self, MockPool};
use super::pci::{BUS_MASTER, Command, Function};
use super::pci_tests::{Dir, function_files};
use super::pin::{self, PinError, PinStep};
use super::pin_tests::{Event, Made, Setter};
use super::recovery::RecoveryWatch;
use super::registration::{
    ArenaRegistration, DeviceId, DeviceLease, DeviceStopped, RegistrationError, RegistrationStep,
    Retained, Unregistered,
};
use super::registration_tests::{
    Call, Fake, PinScript, Recorder, new_arena, ready, register, watchdog,
};
use super::watchdog::{self, Reserved, Supervisor, Watchdog};
use super::watchdog_tests::{self, AtBegin, reserved_beginning, reserved_for, scripted};
use super::wire::{Station, Wire, WireError};
use crate::bind::{Host, Mappings, NvmeBinding, OwnerLock, VFIO};
use crate::net::ena_hardware_tests::{FAILED_BEHIND_ATTACH, HoldsView};
use crate::net::{Datagrams, MAX_PEERS, PacketPool, PacketPoolError};
use crate::storage::device::DeviceClaim;
use crate::storage::test_platform::{Fail, Log, Op, TestPlatform};
use crate::storage::{
    ArenaFailure, BufferArena, BufferConfig, BufferConfigError, EngineBudget, EngineBudgetExceeded,
    HugepageSize, InitError, InitPhase, NodeMask, OsCode, PoolKind, PoolSpec, Region,
    ReleaseBlocked, Released, RetainedMapping, ValidatedBufferConfig,
};

mod boot_mark;
mod card;
mod frame_held;
pub(crate) mod owner_ports;
mod pin_order;
mod runner;
pub(crate) mod several;
mod stalled_stop;

/// The bytes of one page the made library takes.
const LIBRARY_PAGE: usize = 2 << 20;
/// The pages the made library takes inside the environment's initialization, at addresses no arena of a case holds.
const STARTED: [usize; 2] = [0x7000_0000_0000, 0x7000_0000_0000 + LIBRARY_PAGE];

/// The acquisition order.
pub(super) const UP: [Stage; 16] = [
    Stage::Arena,
    Stage::Environment,
    Stage::Registration,
    Stage::CallerAttach,
    Stage::PortAttach,
    Stage::Map,
    Stage::Verify,
    Stage::CallerCheck,
    Stage::View,
    Stage::HeaderPool,
    Stage::PayloadPool,
    Stage::ReceivePool,
    Stage::PortStart,
    Stage::Stations,
    Stage::Wire,
    Stage::Burst,
];

/// The release order, each stage beside the acquisition it ends: a release
/// runs, in this order, the stages whose acquisition completed. The port's
/// stop stands beside the environment's stage: where no port attached, it
/// stops the functions that stand on `vfio-pci` or on no driver for a
/// start that claimed no function, which each start of this file's own
/// process is unless its case claims one. For a start whose case claimed
/// its network function the stage asks the claim's own stop in that
/// stop's place, with the function's reset behind it, and speaks of that
/// function alone.
const DOWN: [(ReleaseStage, Stage); 12] = [
    (ReleaseStage::PortBack, Stage::Burst),
    (ReleaseStage::CallerStop, Stage::CallerAttach),
    (ReleaseStage::PortStop, Stage::Environment),
    (ReleaseStage::ReceivePool, Stage::ReceivePool),
    (ReleaseStage::HeaderPool, Stage::HeaderPool),
    (ReleaseStage::PayloadPool, Stage::PayloadPool),
    (ReleaseStage::Undo, Stage::Registration),
    (ReleaseStage::PortClose, Stage::PortAttach),
    (ReleaseStage::CallerDetach, Stage::CallerAttach),
    (ReleaseStage::EnvironmentFinish, Stage::Environment),
    (ReleaseStage::ViewDrop, Stage::View),
    (ReleaseStage::ArenaRelease, Stage::Arena),
];

/// A stop the script is called for in a release. Each records, at its own call, what it reads of the release's teardown watchdog by then ([`Script::stops`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StopCall {
    /// The burst's hand-back.
    Back,
    /// The caller's stop.
    Caller,
    /// The port's stop stage over a port: the port's own stop.
    Port,
    /// The port's stop stage where no port attached: the stop of the allowed functions.
    Functions,
    /// The port's driver, inside a stop of the port.
    Driver,
    /// The claim's own stop of its network function.
    Claim,
}

/// What a scripted stop reads of the teardown watchdog at its own call, from the watchdog's own state and not from what its arm returned. A stop of a release whose watchdog's thread started reads `Running` or `Expired`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Watched {
    /// No deadline of the start in hand has begun: its release has begun none by then, or the reservation of its worker was refused.
    Absent,
    /// The deadline runs: neither expired nor ended.
    Running,
    /// The deadline's expiry is decided, by the watchdog's worker or by a check of the release.
    Expired,
    /// The deadline ended with no expiry decided, at the final checkpoint or at the watchdog's drop. A watchdog whose state went with it at its drop, as one on the real clock, reads so whatever it decided. A stop that reads this stands behind its release's watch.
    Ended,
}

/// One call a start made on its stages or on the caller's stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    Up(Stage),
    Down(ReleaseStage),
    /// The ask for the stop of the network function the start's caller claimed ([`Stages::stop_function`]): no release step of the script's, whoever asks, the release at its port's stop stage or the start's caller behind the bring-up's return.
    Ask,
}

/// The one fault a script plants in a start's release, or ahead of its first stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Plant {
    /// The release stage refuses: the caller's stage and the port's close by
    /// their word, the port's stop by its driver, a pool by handing itself
    /// back, and the undo by the DMA port's SPDK unregistration. Where no
    /// port attached, the port's stop refuses by its function, which sets
    /// its bus mastering again ahead of the clear's read-back.
    Refuse(ReleaseStage),
    Strikes(Stage),
    /// The teardown watchdog's deadline passes ahead of the release stage.
    Expire(ReleaseStage),
    /// The teardown watchdog's deadline passes inside the environment's
    /// finish, behind its first finalizer.
    ExpireInFinish,
    /// A watchdog of the start's own expires where the release begins its deadline and asks the supervisor, and the release runs under another, whose clock stands still, in its place: a release that goes on behind the watchdog's expiry.
    ExpiryUnheeded,
    /// The scripted clock reaches the teardown watchdog's deadline ahead of
    /// the release stage with the worker left in its wait, so no expiry is
    /// published: only a check that reads the clock finds the deadline.
    Cross(ReleaseStage),
    /// The release stage refuses, and the scripted clock reaches the teardown
    /// watchdog's deadline inside its call, behind the refusal, with the
    /// worker left in its wait: no expiry is published, and only a read of
    /// the clock at the stage's return finds the deadline. The undo, the
    /// port's close and the caller's detach refuse as under
    /// [`Plant::Refuse`]; the environment's finish refuses a registration
    /// kept as under [`Plant::RetainedRegistration`].
    Late(ReleaseStage),
    /// The worker of the teardown watchdog cannot start: the start's reservation of it, ahead of its first stage, is refused.
    NoWatchdog,
    /// The scripted clock passes the teardown watchdog's deadline right behind the stamp by which the release begins it, and the worker, which that begin wakes, publishes the expiry: the scripted hand-back waits for that publication, so it stands published by the burst's hand-back, where the release makes one. Where the release makes none, its first gate stands directly behind the begin, with no call of the script between the two, and the expiry is latched by the worker or by that gate's own read of the clock, whichever reaches the watchdog's lock first. The release holds a watchdog that is due from its first stage on.
    DueAtArm,
    /// The scripted clock reaches the teardown watchdog's deadline right behind the stamp by which the release begins it, with the worker left in its wait, so no expiry is published: the release holds a watchdog that only a read of the clock finds due. The worker stands in its idle wait by the begin, since its reservation returns behind that wait's entry, so the clock's hold takes it there at every start.
    CrossAtArm,
    /// The recovery watch's worker cannot start: the burst stage hands its real check a watch whose start failed.
    NoRecoveryWorker,
    /// The calling thread's core is unreadable.
    Coreless,
    /// The scratch host's boot ID is unreadable where the inventory is checked against the host.
    Unidentified,
    /// The header pool's release returns its proof and leaves its kind served.
    KeptPool,
    /// The receive pool's release takes effect behind the arena's release.
    LatePool,
    /// The payload pool's release is recorded behind the arena's release,
    /// which completes, since the payload pool serves no kind of the arena.
    LatePayload,
    /// The arena stage fails with a rollback whose unmap the kernel refused.
    KeptMapping,
    /// The arena stage's hugepage map fails with `ENOMEM`.
    ShortMap,
    /// The kernel refuses the unmap of the arena's release.
    Unmappable,
    /// The registration stage fails with a cleanup that failed too, so its
    /// hold and the environment's count of it stay.
    RetainedRegistration,
    /// The port's attach returns a port that holds no lease.
    Unleased,
    /// The port's stop stage refuses, as a stop repeated behind a proven one
    /// does where its write to the function fails.
    NoRepeat,
    /// The port's stop stage of a start that attached no port records its call and reports the functions stopped with no clear made: a stop that reports a function it left enabled.
    UnclearedStop,
    /// The port's driver fails its close with [`CLOSE_STATUS`].
    FailedClose,
    /// The burst's hand-back stops the port, as a burst that settles a
    /// quarantined chain does.
    SettledBack,
    /// The caller's stop returns `None` and retains any held lease.
    NoProof,
    /// The caller's stop refuses, and the driver's stop fails where the
    /// port, dropped unstopped behind that refusal, stops itself.
    UnprovenDrop,
    /// The port's driver does not return from its stop until the case's hold returns ([`Script::in_stop`]), and the script moves no clock there: the hold is given the script, reads what the stop finds of the teardown's deadline and moves the clock itself.
    HeldStop,
    /// The port's driver does not return from its stop until the case lets it go ([`Script::in_stop`]), and the scripted clock passes the teardown watchdog's deadline inside that stop, where a watchdog stands by then.
    StalledStop,
    /// The caller's stop refuses, and the port's driver, which the port's drop then stops, stays in that stop as under [`Plant::StalledStop`], with the scripted clock passed inside it where a watchdog's deadline runs by then.
    StalledDrop,
    /// The port's stop stage is admitted, the scripted clock reaches the teardown watchdog's deadline inside it with the worker left in its wait, so no expiry is published, and the stage then unwinds.
    CrossedStopUnwinds,
    /// The script builds the header pool over the caller's device id.
    ForeignPool,
    /// The caller's stop returns a proof from another registration's device lease.
    ForeignProof,
    /// The port's stop stage returns a proof from another registration's device lease.
    ForeignStop,
    /// The caller's stage leases a second device at its attach, and no stop gives that lease's proof.
    SecondLease,
    /// The caller's attach refuses with its lease kept, as an attach whose rollback detach was refused does.
    KeptAttach,
    /// The environment stage refuses its configuration, which leaves the start's reservation unspent.
    Unconfigured,
    /// The environment stage refuses its configuration, and the kernel then refuses the unmap of the arena's release.
    UnconfiguredUnmappable,
    /// The port's attach, where the script fails it, refuses with this error of the port's own, as the attach of a recorded interface does: a qualification's error ahead of the driver's configure, or a native step's behind it.
    Attach(PortError),
    /// The caller's hook behind the arena's stage unwinds.
    HookUnwinds,
    /// The acquisition stage unwinds where the script records its entry, ahead of anything the stage acquires.
    Unwinds(Stage),
    /// The environment's stage unwinds behind its taking of the start's reservation, as an initialization that unwinds behind its first native step does.
    UnwindsEntered,
    /// The stages' answer to a hosted start that asks them to show its function stopped, its bus mastering off and no request of its own pending, unwinds, behind the count of the asking and ahead of any read or write of the register.
    ClearUnwinds,
    /// The caller's place ahead of the arena's release unwinds.
    PlaceUnwinds,
    /// The arena's release is recorded where the view drops, ahead of the view's drop, and not again at the arena's own stage: the place between the view's drop and the arena's release then stands behind the recorded unmap.
    EarlyArena,
}

/// The calling thread's core under the script.
const CORE: u32 = 5;

/// The scripted function's command register as the environment's probe leaves it: memory decoding, bus-master enable and interrupt disable.
const PROBED: u16 = 0x0406;

/// The MAC the scripted port at the recorded address reports: the one the cases' inventory records for its interface.
const PORT_MAC: [u8; 6] = [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55];

/// Another MAC than the cases' inventory records, for a port that is not the recorded one.
const OTHER_MAC: [u8; 6] = [0x0a, 0x11, 0x22, 0x33, 0x44, 0x56];

/// What one reading of the port at the recorded address gives, where a case scripts the readings one by one.
#[derive(Clone, Copy)]
pub(super) enum Seen {
    /// The recorded port: the ENA driver's name and the recorded MAC.
    Own,
    /// No port at the address.
    Gone,
    /// A reading that failed: it shows nothing either way.
    Failed,
}

const ENI: &str = "0000:00:06.0";

/// The code the planted unmap refusals return.
const KEPT: OsCode = OsCode(libc::EBUSY);

/// The status the port's driver gives its close under [`Plant::FailedClose`].
const CLOSE_STATUS: i32 = -libc::EIO;

/// What a script has recorded, for a case on another thread than the script's own: a hosted start's stages run on its polling thread. It counts the acquisition and the release steps and how often a hosted start asked the stages to show its network function stopped, its bus mastering off and no request of its own pending, with the release steps recorded at the first such ask, and holds that function's command register as the stages left it.
#[derive(Default)]
pub(super) struct Steps {
    ups: AtomicUsize,
    downs: AtomicUsize,
    /// The registrations the release undid: the calls of the registration's undo that returned unregistered.
    undone: AtomicUsize,
    /// How often a start asked the stages to show the scripted function stopped, its bus mastering off and no request of its own pending, which it owes where it ends with no stop of a port proven.
    clears: AtomicUsize,
    /// One more than the release steps recorded where a start first asked that; zero until then.
    asked: AtomicUsize,
    /// The scripted function's command register where the stages dropped, beside [`LEFT`]; zero until then.
    left: AtomicU32,
    /// The scripted function's command register behind the last asking of the stages that returned, beside [`LEFT`]; zero until then.
    behind: AtomicU32,
    /// The platform log of a hosted start's arena.
    memory: OnceLock<Log>,
}

/// Marks a command register [`Steps`] holds, whose own value may be zero.
const LEFT: u32 = 1 << 16;

impl Steps {
    /// The acquisition and release steps recorded so far.
    pub(super) fn read(&self) -> (usize, usize) {
        let read = |count: &AtomicUsize| count.load(Ordering::SeqCst);
        (read(&self.ups), read(&self.downs))
    }

    /// How often a start asked the stages to show the scripted function stopped, its bus mastering off and no request of its own pending.
    pub(super) fn clears(&self) -> usize {
        self.clears.load(Ordering::SeqCst)
    }

    /// The release steps recorded ahead of the first ask of the stages to show the scripted function stopped, its bus mastering off and no request of its own pending: `Some(0)` where no release step was recorded ahead of that ask. The count holds each recorded step, a refused one among them, and not what the release gave back. `None` where no start asked.
    pub(super) fn asked_at(&self) -> Option<usize> {
        self.asked.load(Ordering::SeqCst).checked_sub(1)
    }

    /// The registrations the release undid.
    pub(super) fn undone(&self) -> usize {
        self.undone.load(Ordering::SeqCst)
    }

    /// The platform log of the hosted start's arena: its maps and unmaps, and the mappings that stand.
    pub(super) fn memory(&self) -> &Log {
        (self.memory.get()).expect("a hosted start built its platform")
    }

    /// The scripted function's command register as the stages left it where they dropped; `None` while they stand.
    pub(super) fn function(&self) -> Option<u16> {
        let left = self.left.load(Ordering::SeqCst);
        (left & LEFT != 0).then_some(left as u16)
    }

    /// The scripted function's command register as it read behind the last asking of the stages that returned, for a start whose stages never drop; `None` where no asking returned.
    pub(super) fn behind_asking(&self) -> Option<u16> {
        let behind = self.behind.load(Ordering::SeqCst);
        (behind & LEFT != 0).then_some(behind as u16)
    }
}

pub(super) type Watch = Box<dyn Fn(Step)>;

/// A case's hold of the scripted port's driver inside its stop ([`Script::in_stop`]).
pub(super) type InStop = Box<dyn FnMut(&Script)>;

/// A weak reference to a watchdog's locked state and its condvar ([`watchdog::Shared`]).
type WatchdogState = std::sync::Weak<(Mutex<watchdog::State>, Condvar)>;

/// What a start's stages and its caller's stage share: the faults and the calls in order.
#[derive(Default)]
pub(super) struct Script {
    /// The acquisition stage that refuses.
    pub(super) fail: Cell<Option<Stage>>,
    pub(super) plant: Cell<Option<Plant>>,
    /// The count of the steps [`up`](Self::up) and [`down`](Self::down) recorded, which a case may keep past the script's own thread.
    pub(super) counted: Arc<Steps>,
    /// The receive ring's bound and the reserve of a start whose case sizes them otherwise than the bring-up cases' configuration.
    pub(super) sized: Cell<Option<(u32, u32)>>,
    /// The effective receive ring the scripted port reports, where a case sets one. Unset, the port reports a ring of zero, under which no reserve that holds a client's batch lies below the ring plus that batch.
    pub(super) ring: Cell<Option<u16>>,
    pub(super) lending: Cell<Option<(u32, usize, Duration)>>,
    /// Each case can override `(payload pool descriptor count, transport batch size)` as a pair.
    pub(super) counts: Cell<Option<(u32, usize)>>,
    /// `reserves` counts every call of the scripted stages' `reserve`, including calls a set latch refuses.
    reserves: Cell<usize>,
    /// The command register the scripted network function reads from the environment's stage on, for the port's handle and for every later open, where a case sets one: zero for a register that reads all zeroes, and bus-master enable alone for a function whose clear writes zero. Unset, the function reads as the fixture makes it, live with bus mastering on.
    pub(super) function: Cell<Option<u16>>,
    /// Whether the scripted network function's command register refuses its open where a hosted start claims the function, where a case sets it: the function's `config` entry is gone by then.
    pub(super) unopenable: Cell<bool>,
    /// Whether the scripted network function has no `reset` entry where a hosted start claims it, where a case sets it: its `config` stands, so its command register still opens and can be cleared and read back.
    pub(super) resetless: Cell<bool>,
    /// Whether the scripted host shows no boot ID where a hosted start claims its function, where a case sets it: the host's identity then does not read.
    pub(super) unbooted: Cell<bool>,
    /// The driver the scripted host shows the recorded network function bound to, where a case sets one: unset, the function stands on `vfio-pci`, as a completed bind leaves it.
    pub(super) driver: Cell<Option<&'static str>>,
    /// Whether the scripted environment holds no port at the recorded address, where a case sets it: the start is then shown to control no function.
    pub(super) unheld: Cell<bool>,
    /// Whether the port at the recorded address stands only from the bring-up's reading ahead of the attach on, where a case sets it: the reading at the environment's stage finds none, and that later reading and the attach's own find the port with its driver's name and the recorded MAC, ahead of the step that refuses the attach.
    pub(super) late: Cell<bool>,
    /// Whether the port at the recorded address reports another MAC than the inventory records, where a case sets it: the driver's name is the ENA's, so only the MAC tells the port from the recorded one.
    pub(super) foreign: Cell<bool>,
    /// What the readings of the port at the recorded address give, where a case sets them: the bring-up's reading at the environment's stage, its reading ahead of the attach, and the attach's own, in that order. Set, they stand in place of what `unheld`, `late` and `foreign` give.
    pub(super) seen: Cell<Option<[Seen; 3]>>,
    /// Whether the access a hosted start claims to the scripted function's command register takes no write, where a case sets it: the register reads, and a clear through that access fails at its write. The scripted port's own access is another one, and writes.
    pub(super) unwritable: Cell<bool>,
    /// Whether a port's start that the script refuses stands behind the receive pool's mark, where a case sets it: the refusal is then one of the driver's own steps, a queue's setup or the device's start, which a port takes behind its pool's pointer, and the port stays configured with a receive pool.
    pub(super) pooled: Cell<bool>,
    /// Whether the scripted function's command register reads [`PROBED`] again behind the environment's finish, where a case sets it: the finished environment holds the function no longer, and another holder has it at work.
    pub(super) reprobed: Cell<bool>,
    /// Whether the scripted host stands in the physical-address posture, where a case sets it: no IOMMU, with a physical address for every page. The registration's stage then expects the policy that admits that posture.
    pub(super) physical: Cell<bool>,
    /// The made kernel and library the start's pin runs over, where a case sets them. With none, the pin's step pins nothing and the scripted DMA port answers that every range is pinned.
    pub(super) made: RefCell<Option<Made>>,
    /// Whether both roads on which the kernel moves a huge page stand open on the scripted host, where a case sets it: the scripted DMA port then judges that host's own kernel files.
    pub(super) movable: Cell<bool>,
    /// The supervisor a hosted start's rig gives the start, where a case sets one; else the start's recording supervisor.
    pub(super) supervisor: RefCell<Option<Arc<dyn Supervisor>>>,
    /// The mount table the scripted claim writes over its own, where a case sets one: `Some(None)` removes the table.
    pub(super) table: RefCell<Option<Option<String>>>,
    log: RefCell<Vec<Step>>,
    /// The stages the caller's stage was told are reached, in order.
    reached: RefCell<Vec<Stage>>,
    /// The calls the caller's stage got ahead of the arena's release, in order, each with whether it was told that the start made a view.
    arena_next: RefCell<Vec<bool>>,
    /// The device the caller's stage leased.
    caller: Cell<Option<DeviceId>>,
    /// This host's station and the peers', as the last wire stage got them.
    addressed: RefCell<Option<(Station, Vec<Station>)>>,
    /// The native log the environment stage keeps for its start, where a
    /// case scripts one, and the slot that stage keeps it in, which a case
    /// shares with its start's supervisor as the program's bench does.
    pub(super) probe: Cell<Option<&'static str>>,
    pub(super) kept: KeptLog,
    /// The log the scripted port's driver writes at a re-initialization, which then fails with `EIO`, where a case scripts one. A recovery reaches that step only over a function that resets.
    reset: Cell<Option<&'static str>>,
    /// The scripted clock of the teardown watchdog of the start in hand. It stands still unless the start's plant moves it: under [`Plant::Expire`], [`Plant::ExpireInFinish`], [`Plant::Cross`], [`Plant::Late`], [`Plant::DueAtArm`], [`Plant::CrossAtArm`], [`Plant::StalledStop`] and [`Plant::StalledDrop`].
    pub(super) deadline: RefCell<Option<watchdog_tests::Scripted>>,
    /// Whether the inventory the start is given records the volume's controller, whose address the environment's
    /// stage is then given beside the ENI's.
    volume: Cell<bool>,
    /// Whether the release called the stop of the allowed functions.
    allowed: Cell<bool>,
    /// A case's act on the polling thread where the scripted port's driver refuses its stop: the driver's last act ahead of its failure's return, behind which the port asks its supervisor with no step of a case between.
    pub(super) at_refused_stop: RefCell<Option<Box<dyn FnMut()>>>,
    /// A case's hold of the scripted port's driver inside its stop under [`Plant::StalledStop`], [`Plant::StalledDrop`] and [`Plant::HeldStop`], on the thread that stops the port, with the script in hand: the driver answers once the hold returns.
    pub(super) in_stop: RefCell<Option<InStop>>,
    /// The state of the teardown watchdog whose worker the stages reserved for the start in hand, which each scripted stop reads at its own call. A weak reference, so the script keeps no watchdog's state alive and counts as no holder of it. A reservation that failed leaves none.
    watchdog: RefCell<Option<WatchdogState>>,
    /// The stops the script was called for, in order, each with what it read of the teardown watchdog at its own call.
    pub(super) stops: RefCell<Vec<(StopCall, Watched)>>,
    /// The platform log of the arena of the start in hand, for a case's hold inside a scripted stage to hand to the case's own thread.
    pub(super) memory: RefCell<Option<Log>>,
    pub(super) card: Rc<Card>,
    unported: Cell<bool>,
    listed: RefCell<Vec<Listed>>,
    listing: RefCell<Option<Vec<PciAddress>>>,
    asked: RefCell<Vec<String>>,
    pub(super) watch: RefCell<Option<Watch>>,
    pub(super) wire: RefCell<Option<Rc<RefCell<mock::MockPort>>>>,
    pub(super) lcore: Cell<bool>,
}

struct Listed {
    bdf: String,
    dir: Dir,
    card: Rc<Card>,
}

impl Script {
    fn log(&self, step: Step) {
        // The record is the fixture's own, kept out of the count of this thread's allocations that a case reads around a path of the code it holds. The watcher runs behind it, so it reads a count that holds no record of the fixture's.
        crate::instrument::unmeasured(|| self.log.borrow_mut().push(step));
        if let Some(watch) = self.watch.borrow().as_ref() {
            watch(step);
        }
    }

    /// Records the acquisition `stage` and tells whether the script fails it; where the script plants an unwind of the stage, it unwinds behind the record.
    fn up(&self, stage: Stage) -> bool {
        self.log(Step::Up(stage));
        self.counted.ups.fetch_add(1, Ordering::SeqCst);
        if self.plants(Plant::Unwinds(stage)) {
            panic!("the scripted {stage:?} stage unwinds");
        }
        self.fail.get() == Some(stage)
    }

    /// Records the release `stage` and tells whether the script refuses it.
    fn down(&self, stage: ReleaseStage) -> bool {
        crate::instrument::unmeasured(|| {
            self.card.released(stage);
            for listed in self.listed.borrow().iter() {
                listed.card.released(stage);
            }
        });
        self.log(Step::Down(stage));
        self.counted.downs.fetch_add(1, Ordering::SeqCst);
        self.plants(Plant::Refuse(stage)) || self.plants(Plant::Late(stage))
    }

    /// Records `stop` with what it reads of the teardown watchdog at this call.
    fn stop(&self, stop: StopCall) {
        let watched = self.watched();
        crate::instrument::unmeasured(|| self.stops.borrow_mut().push((stop, watched)));
    }

    /// The teardown watchdog of the start in hand as its own state reads now. The two reads take the state's lock one after the other, in this order: a deadline that ended with no expiry decided takes none later.
    pub(super) fn watched(&self) -> Watched {
        let Some(state) = self
            .watchdog
            .borrow()
            .as_ref()
            .map(std::sync::Weak::upgrade)
        else {
            return Watched::Absent;
        };
        match state {
            // The worker stands reserved, and the release has begun no deadline by now.
            Some(state) if !watchdog::begun(&state) => Watched::Absent,
            Some(state) if watchdog::running(&state) => Watched::Running,
            Some(state) if watchdog::expired(&state) => Watched::Expired,
            _ => Watched::Ended,
        }
    }

    /// The scripted clock reaches the teardown watchdog's deadline here, inside the stage ahead of `stage`, where the script plants [`Plant::Expire`] or [`Plant::Cross`] of `stage`: with the expiry published under the first and with the worker left in its wait under the second.
    fn passes_ahead_of(&self, stage: ReleaseStage) {
        let (expires, crosses) = (Plant::Expire(stage), Plant::Cross(stage));
        if !self.plants(expires) && !self.plants(crosses) {
            return;
        }
        let clock = self.deadline.borrow();
        let clock = clock.as_ref().expect("the release armed the watchdog");
        if self.plants(expires) {
            assert!(clock.pass(), "the deadline passed at {expires:?}");
        } else {
            clock.cross();
        }
    }

    /// Records an ask for the stop of the claimed function, which is no release step and counts as none: its place in the log, the count of the asks and, at the first, the release steps recorded so far.
    fn ask(&self) {
        self.stop(StopCall::Claim);
        self.log.borrow_mut().push(Step::Ask);
        let counted = &self.counted;
        counted.clears.fetch_add(1, Ordering::SeqCst);
        let first = counted.downs.load(Ordering::SeqCst) + 1;
        let order = Ordering::SeqCst;
        let _ = counted.asked.compare_exchange(0, first, order, order);
    }

    /// When the script plants `Plant::Late(stage)`, `late_in` sets the scripted clock to the teardown watchdog's deadline.
    fn late_in(&self, stage: ReleaseStage) {
        if self.plants(Plant::Late(stage)) {
            let clock = self.deadline.borrow();
            let clock = clock.as_ref().expect("the release armed the watchdog");
            clock.cross();
        }
    }

    fn plants(&self, plant: Plant) -> bool {
        self.plant.get() == Some(plant)
    }

    /// The receive ring's bound and the reserve the stages are to be given: the case's own where it set them, else the bring-up cases' configuration's.
    fn sizes(&self) -> (u32, u32) {
        (self.sized.get()).unwrap_or((config().receive, config().reserve))
    }

    fn lent(&self) -> (u32, usize, Duration) {
        let (descriptors, batch) = self.counts();
        (self.lending.get()).unwrap_or((descriptors, batch, config().recovery))
    }

    /// The scripted payload pool and burst stages expect bring-up to supply the returned descriptor count and batch size.
    fn counts(&self) -> (u32, usize) {
        (self.counts.get()).unwrap_or((config().descriptors, config().batch))
    }
}

/// The scripted stages of one process. No case module reaches them: a
/// start runs over them through [`Process`], under the guard that drops
/// what they cached over its arena.
struct Scripted {
    script: Rc<Script>,
    /// The process's latch: a start reserves it ahead of its arena, and the
    /// environment stage spends the reservation, as the process's own does.
    latch: &'static AtomicBool,
    /// The scratch host the inventory is checked against, and its root.
    host: (Host, PathBuf),
    /// Runs once inside the next arena stage, ahead of its mapping: what
    /// another thread of the process does while this start is under way.
    inside_arena: Option<Box<dyn FnOnce()>>,
    /// Runs once inside the next arena release, ahead of its unmap: what
    /// another thread of the process does while this start still holds its
    /// mapped arena.
    inside_release: Option<Box<dyn FnOnce()>>,
    fake: Fake,
    pci: Dir,
    /// The receive pool's mock, made at the view stage, the last ahead of it that gets the arena.
    receive: Option<MockPool>,
    /// The receive pool's state while [`Plant::LatePool`] holds its release back.
    late: Option<&'static OpsState>,
    /// How often the start in hand asked for a teardown watchdog.
    armed: u32,
    /// What the start's caller claimed ahead of the bring-up, as a hosted start does, over the scripted host and the scripted function's file-backed register, and what shows the start to control that function: the bring-up's own custody, which the script gives its port's reading alone.
    custody: Custody,
    /// How often the start in hand read the port at the claimed address: the reading at the environment's stage is the first, the bring-up's reading ahead of the attach the second, and the attach's own the third.
    readings: u32,
    /// How often this process's starts read the host's posture ahead of an arena.
    observations: u32,
    /// The expired watchdog under [`Plant::ExpiryUnheeded`].
    unheeded: Option<Watchdog>,
}

impl Scripted {
    /// The script's port at the recorded address as the next reading gives it: what the case set for that reading, where it set the readings one by one; else the ENA driver's name with the recorded MAC, or with another where the script says so; none where the script holds none; and none at the first reading, the environment's, where the port stands only from the later readings on. What a reading shows of the start's control is the custody's own judgment.
    fn reading(&mut self) -> PortReading {
        let at = self.readings as usize;
        self.readings += 1;
        let own = || PortReading::Port(c"net_ena".to_owned(), PORT_MAC);
        if let Some(seen) = self.script.seen.get() {
            return match seen[at.min(seen.len() - 1)] {
                Seen::Own => own(),
                Seen::Gone => PortReading::Absent,
                Seen::Failed => PortReading::Failed,
            };
        }
        if self.script.unheld.get() || (at == 0 && self.script.late.get()) {
            PortReading::Absent
        } else if self.script.foreign.get() {
            PortReading::Port(c"net_ena".to_owned(), OTHER_MAC)
        } else {
            own()
        }
    }

    /// Passes the teardown watchdog's deadline where the script plants `expiry`.
    fn expire(&self, expiry: Plant) {
        if self.script.plants(expiry) {
            let clock = self.script.deadline.borrow();
            let clock = clock.as_ref().expect("the release armed the watchdog");
            assert!(clock.pass(), "the deadline passed at {expiry:?}");
        }
    }

    /// Passes the teardown watchdog's deadline where the script plants its expiry ahead of `stage`.
    fn expire_ahead_of(&self, stage: ReleaseStage) {
        self.expire(Plant::Expire(stage));
    }

    fn cross_ahead_of(&self, stage: ReleaseStage) {
        if self.script.plants(Plant::Cross(stage)) {
            let clock = self.script.deadline.borrow();
            let clock = clock.as_ref().expect("the release armed the watchdog");
            clock.cross();
        }
    }
}

impl Scripted {
    fn stop_listed(&self, record: &Mappings) -> Result<(), Unstopped> {
        let interface = record
            .eni
            .as_ref()
            .expect("an owner's record names its function");
        let bdf = &interface.eni.bdf;
        self.script.asked.borrow_mut().push(bdf.clone());
        let listed = self.script.listed.borrow();
        let listed = listed.iter().find(|listed| listed.bdf == *bdf);
        let Listed { dir, card, .. } = listed.expect("the start lists the device");
        let stop = Stop::Reset(Rc::clone(card));
        let command = Command::file_backed(&dir.0).unwrap();
        stop_functions([(bdf.as_str(), Ok((command, stop)))]).map_err(Unstopped::Unproven)
    }
}

impl Drop for Scripted {
    fn drop(&mut self) {
        // The function's directory stands until this value's fields drop, behind this body.
        if let Some(command) = self.pci.command_read() {
            let left = LEFT | u32::from(command);
            self.script.counted.left.store(left, Ordering::SeqCst);
        }
        let _ = std::fs::remove_dir_all(&self.host.1);
    }
}

fn refused(step: RegistrationStep) -> RegistrationError {
    RegistrationError {
        step,
        code: None,
        page: None,
        retained: false,
    }
}

/// `foreign_proof` leaks the second registration, its arena, and its environment to keep them alive after returning its device lease's stop proof.
fn foreign_proof() -> DeviceStopped {
    let env = Box::leak(Box::new(Environment::detached()));
    let arena = Box::leak(Box::new(new_arena()));
    let mut other = register(env, arena, &Fake::iommu(), config().dma).unwrap();
    let proof = other.device_attached().stopped();
    std::mem::forget(other);
    proof
}

/// A pool over `mock` that serves `lease`'s device, its kind claimed as a native pool's constructor claims it.
fn pool(mock: &MockPool, lease: &DeviceLease) -> PacketMempool<'static> {
    let state = mock.state;
    if state.role() != Role::Payload {
        assert!(
            state.pool().claim_served(),
            "every buffer of the kind is free"
        );
    }
    PacketMempool::mocked(mock.mp, state, lease.device())
}

/// Asserts that every buffer of `kind` is free: no handle of one is out, so
/// no reference into the kind's bytes is live while a mock writes its
/// mbufs, whoever calls the stage and in whatever order.
fn all_free(arena: &BufferArena<TestPlatform>, kind: PoolKind, stage: Stage) {
    let free = arena.pools().pool(kind).free_count();
    let count = arena.config().pool(kind).count;
    assert_eq!(free, count, "{stage:?}: every buffer of {kind:?} is free");
}

/// The pair gives the refused dequeue count and the outstanding object count for the pool refused at `stage`, in that order.
fn refusal(stage: ReleaseStage) -> (u64, u32) {
    match stage {
        ReleaseStage::ReceivePool => (1, 2),
        ReleaseStage::HeaderPool => (2, 1),
        _ => (3, 4),
    }
}

fn occupy(state: &OpsState, refused: u64, out: u32) {
    let mut slots = vec![MaybeUninit::uninit(); state.count() as usize + 1];
    for _ in 0..refused {
        assert!(!state.take(&mut slots), "a dequeue above the count");
    }
    if state.role() == Role::Header {
        // A handle forgotten here stays out for the life of the process, and so does its backing: the refusal it plants holds the release, which leaks the arena mapped.
        for _ in 0..out {
            std::mem::forget(state.pool().acquire().expect("a free header buffer"));
        }
    } else {
        assert!(state.take(&mut slots[..out as usize]), "free objects");
    }
    assert_eq!(state.outstanding(), out);
}

impl Stages<TestPlatform> for Scripted {
    fn current(&mut self, mappings: &Mappings) -> Result<(), DataplaneError> {
        if self.script.plants(Plant::Unidentified) {
            let identity = self.host.1.join("proc/sys/kernel/random/boot_id");
            std::fs::remove_file(identity).expect("the scratch host's boot ID");
        }
        current(&self.host.0, mappings)
    }

    fn several(
        &mut self,
        drive: &Mappings,
        owners: &[Mappings],
    ) -> Result<Vec<PciAddress>, DataplaneError> {
        let listed = owners_devices(&self.host.0, drive, owners)?;
        *self.script.listing.borrow_mut() = Some(listed.clone());
        Ok(listed)
    }

    fn reserve(&mut self) -> Option<Reservation<'static>> {
        self.script.reserves.set(self.script.reserves.get() + 1);
        Reservation::of(self.latch)
    }

    fn core(&mut self) -> Option<u32> {
        (!self.script.plants(Plant::Coreless)).then_some(CORE)
    }

    fn lcore<'e>(&mut self, shared: &'e Registrations) -> Result<Option<Lcore<'e>>, i32> {
        match self.script.lcore.get() {
            true => shared.lcore().map(Some),
            false => Ok(None),
        }
    }

    fn observed(&mut self) -> DmaObserved {
        // The physical-address posture is the host's, so it stands on the scripted DMA port from the start's first read of the port on, ahead of the registration's.
        if self.script.physical.get() {
            self.fake.physical();
        }
        if self.script.movable.get() {
            frame_held_tests::open(&self.host.0);
            self.fake.over(&self.host.0);
        }
        self.observations += 1;
        DmaObserved::read(&self.fake)
    }

    fn arena(
        &mut self,
        config: &ValidatedBufferConfig,
        platform: TestPlatform,
        budget: &mut EngineBudget,
    ) -> Result<BufferArena<TestPlatform>, ArenaFailure> {
        if let Some(overlap) = self.inside_arena.take() {
            overlap();
        }
        if self.script.up(Stage::Arena) {
            if self.script.plants(Plant::ShortMap) {
                platform.fail_at(Fail {
                    op: Op::MapHuge(config.hugepage()),
                    ordinal: 1,
                    code: OsCode(libc::ENOMEM),
                    region: None,
                });
                return BufferArena::initialize(config, platform, budget);
            }
            if !self.script.plants(Plant::KeptMapping) {
                return Err(ArenaFailure {
                    error: InitError::PageSizeUnavailable(OsCode(libc::ENOMEM)),
                    retained: None,
                });
            }
            // The map succeeds, the first population fails, and the rollback's unmap is refused.
            for (op, code) in [(Op::Populate, OsCode(libc::EIO)), (Op::Unmap, KEPT)] {
                platform.fail_at(Fail {
                    op,
                    ordinal: 1,
                    code,
                    region: None,
                });
            }
            return BufferArena::initialize(config, platform, budget);
        }
        if self.script.plants(Plant::Unmappable)
            || self.script.plants(Plant::UnconfiguredUnmappable)
        {
            platform.fail_at(Fail {
                op: Op::Unmap,
                ordinal: 1,
                code: KEPT,
                region: None,
            });
        }
        let arena = BufferArena::initialize(config, platform, budget)?;
        arena.backing().base().as_ptr().expose_provenance();
        Ok(arena)
    }

    fn environment(
        &mut self,
        config: &EnvConfig<'_>,
        reservation: &mut Option<Reservation<'static>>,
    ) -> Result<Environment, EnvError> {
        // The slot goes through the custody's loan, as the process's own stage lends it, so the stages keep whether this stage took the reservation, also where it unwinds.
        let mut lent = self.custody.lend(reservation);
        assert_eq!(config.core, CORE, "the environment's core is the caller's");
        assert_eq!(config.hugepage_dir, self::config().hugepage_dir);
        let allowed = self.script.listing.borrow().clone();
        let inventory = || allowed_devices(&mappings(self.script.volume.get()));
        assert_eq!(config.allowed, allowed.unwrap_or_else(inventory));
        // The register reads as the case sets it from this stage's entry on, so an unwind at that entry finds it so.
        if let Some(command) = self.script.function.get() {
            self.pci.set_command(command);
        }
        let refused = self.script.up(Stage::Environment);
        // The stage keeps the scripted native log for its start, whatever its outcome.
        if let Some(log) = self.script.probe.get() {
            self.script.kept.keep(log.to_owned());
        }
        let unconfigured = [Plant::Unconfigured, Plant::UnconfiguredUnmappable];
        if refused
            && unconfigured
                .into_iter()
                .any(|plant| self.script.plants(plant))
        {
            // A refused configuration leaves the reservation in the start's slot.
            return Err(EnvError::Config);
        }
        // The process latches at its first initialization past the configuration checks, whatever its outcome.
        let reservation = lent.slot().take();
        reservation
            .expect("the start holds its reservation")
            .spent();
        if self.script.plants(Plant::UnwindsEntered) {
            panic!("the scripted environment unwinds behind its reservation's spend");
        }
        // The native initialization maps the libraries' first pages, whatever it then returns.
        if let Some(made) = self.script.made.borrow().as_ref() {
            for page in STARTED {
                made.library.take(page, LIBRARY_PAGE);
            }
            made.started();
            // As the environment's own initialization does at its native step's return: a page hold the pin refused names the failure, and behind a step that returned 0 the environment goes back live and not ready.
            if let Some(unheld) = pin::refused() {
                return match refused {
                    true => Err(EnvError::Pin(unheld)),
                    false => Ok(Environment::unready(unheld)),
                };
            }
        }
        if refused {
            return Err(EnvError::Init(-libc::ENOMEM));
        }
        self.script.card.probed();
        for listed in self.script.listed.borrow().iter() {
            listed.card.probed();
        }
        Ok(Environment::detached())
    }

    fn register<'a>(
        &mut self,
        env: &'a Environment,
        arena: &'a BufferArena<TestPlatform>,
        policy: DmaPolicy,
    ) -> Result<ArenaRegistration<'a>, RegistrationError> {
        if self.script.up(Stage::Registration) {
            return Err(refused(RegistrationStep::Mode));
        }
        // The physical-address posture is the host's: it stands on the scripted DMA port since the start's read ahead of its arena, and the start's own words admit it.
        let physical = self.script.physical.get();
        let admitted = DmaPolicy {
            allow_no_iommu: physical,
        };
        assert_eq!(policy, admitted);
        let unfinished = Plant::Late(ReleaseStage::EnvironmentFinish);
        if self.script.plants(Plant::RetainedRegistration) || self.script.plants(unfinished) {
            let cleanup = Call::ExtmemUnregister;
            self.fake
                .fail(Call::SpdkRegister, libc::EIO)
                .fail(cleanup, libc::EIO);
        }
        register(env, arena, &self.fake, policy)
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
        // The attach's own reading of its port, which the port's attach makes first and hands out whatever it then answers.
        *read = self.reading();
        assert!(
            !self.script.plants(Plant::Strikes(Stage::PortAttach)),
            "planted in the attach"
        );
        if self.script.up(Stage::PortAttach) {
            let Some(Plant::Attach(refusal)) = self.script.plant.get() else {
                return Err(DataplaneError::NoEni);
            };
            if matches!(refusal, PortError::Native(..)) {
                // A native step's refusal comes out of a constructed port: the port's own order of its last steps runs over a file-backed port whose configure refuses, and the port drops there with no lease taken.
                let function = Function::file_backed(&self.pci.0).unwrap();
                let id = registration.id();
                let port = EnaPort::detached(function, None, id, false, supervisor);
                let configure = |_: &mut EnaPort<'e>| Err(refusal);
                let Err(refused) = port.leased_behind(registration, configure, |_| Ok(())) else {
                    unreachable!("the scripted configure refuses");
                };
                return Err(DataplaneError::Port(refused));
            }
            return Err(DataplaneError::Port(refusal));
        }
        if shared.lost_port().is_some() {
            let host = &self.host.0;
            return attach_port_in(
                shared,
                probe,
                registration,
                host,
                mappings,
                receive,
                supervisor,
                read,
            );
        }
        assert_eq!(receive, self.script.sizes().0, "the receive ring's bound");
        let unproven = self.script.plants(Plant::Refuse(ReleaseStage::PortStop))
            || self.script.plants(Plant::Late(ReleaseStage::PortStop))
            || self.script.plants(Plant::UnprovenDrop);
        let function = Function::file_backed(&self.pci.0).unwrap();
        // An attached port holds no receive pool until its start gives it one, so its drop stops nothing until then, as the drop of a port that was never given a receive pool does.
        let port = EnaPort::detached(function, None, registration.id(), false, supervisor);
        let port = match self.script.ring.get() {
            Some(ring) => port.ringed(ring),
            None => port,
        };
        if self.script.plants(Plant::Unleased) {
            return Ok(port);
        }
        let closed = match self.script.plants(Plant::FailedClose) {
            true => CLOSE_STATUS,
            false => 0,
        };
        let mut at_refused = self.script.at_refused_stop.take();
        let stalled = [Plant::StalledStop, Plant::StalledDrop];
        let stalled = stalled.into_iter().find(|plant| self.script.plants(*plant));
        let held = stalled.is_some() || self.script.plants(Plant::HeldStop);
        let mut in_stop = self.script.in_stop.take();
        let script = Rc::clone(&self.script);
        let card = Rc::clone(&self.script.card);
        let wire = self.script.wire.borrow().clone();
        let port = match &wire {
            Some(wire) => {
                let bdf = &mappings.eni.as_ref().unwrap().eni.bdf;
                port.wired(Rc::clone(wire)).sharing(shared).claiming(bdf)
            }
            None => port,
        };
        let port = port
            .leased(registration.device_attached())
            .device(Rc::clone(&card))
            .driver_stop(move |_| {
                script.stop(StopCall::Driver);
                if let Some(plant) = stalled {
                    // The deadline passes with the stop in its driver, where a watchdog stands by then, and the driver answers only once the case's hold returns. Under the stalled drop the case's own wait for the asking shows whether a deadline ran by then.
                    if let Some(clock) = script.deadline.borrow().as_ref() {
                        let passed = clock.pass();
                        assert!(
                            passed || plant == Plant::StalledDrop,
                            "the deadline passed inside the port's stop"
                        );
                    }
                }
                if held && let Some(hold) = in_stop.as_mut() {
                    hold(&script);
                }
                if !unproven {
                    if let Some(wire) = &wire {
                        wire.borrow_mut().stopped();
                    }
                    card.driver_stopped();
                    return 0;
                }
                if let Some(act) = at_refused.as_mut() {
                    act();
                }
                -libc::EIO
            })
            .driver_close(move || closed);
        Ok(match self.script.reset.get() {
            // The placement is the detached port's own, so the port's report stays as it was.
            Some(log) => port.driver_reset(Llq { entry: 0, push: 0 }, -libc::EIO, log),
            None => port,
        })
    }

    fn map(&mut self, registration: &mut ArenaRegistration<'_>) -> Result<(), RegistrationError> {
        if self.script.up(Stage::Map) {
            return Err(refused(RegistrationStep::Map));
        }
        registration.map()
    }

    fn verify(
        &mut self,
        registration: &mut ArenaRegistration<'_>,
    ) -> Result<DmaReport, RegistrationError> {
        if self.script.up(Stage::Verify) {
            return Err(refused(RegistrationStep::Verify));
        }
        registration.verify()
    }

    fn view<'a>(
        &mut self,
        arena: &'a BufferArena<TestPlatform>,
        reserve: u32,
    ) -> Result<PacketPool<'a>, PacketPoolError> {
        if self.script.up(Stage::View) {
            return Err(PacketPoolError::Reserve);
        }
        assert_eq!(reserve, self.script.sizes().1);
        all_free(arena, PoolKind::PacketReceive, Stage::View);
        // SAFETY: the assertion above shows every buffer of the receive kind free, so no handle of one is out and no reference into its bytes is live while the mock writes their mbufs. The mock's ops run through the pool the receive stage returns and the burst over it, which borrow the arena and so end ahead of its release and of its drop; a mock that no receive stage took is dropped unused when the start's call ends, and so is the state a late release kept. Behind a release the arena refused, the script only ends the kind's served claim, which is the arena's own state: a refused release hands the arena back alive and mapped.
        let mock =
            unsafe { mock::unarmed_pool_over(arena, PoolKind::PacketReceive, Role::Receive) };
        mock.arm();
        if let Some(wire) = &*self.script.wire.borrow() {
            wire.borrow_mut().receive = Some(mock.state);
        }
        self.receive = Some(mock);
        PacketPool::new(arena, PoolKind::PacketReceive, reserve)
    }

    fn header_pool<'a>(
        &mut self,
        arena: &'a BufferArena<TestPlatform>,
        registration: &ArenaRegistration<'a>,
        device: &DeviceLease,
        budget: &mut EngineBudget,
    ) -> Result<PacketMempool<'a>, MempoolError> {
        if self.script.up(Stage::HeaderPool) {
            return Err(MempoolError::Native(libc::ENOMEM));
        }
        if arena.config().pool(PoolKind::PacketHeader).count == 0 {
            return PacketMempool::header(arena, registration, device, c"none", budget);
        }
        budget
            .charge(PacketMempool::ARENA_CHARGE)
            .map_err(MempoolError::Budget)?;
        all_free(arena, PoolKind::PacketHeader, Stage::HeaderPool);
        // SAFETY: as for the receive pool's mock: the assertion above shows every buffer of the header kind free, and the returned pool borrows the arena.
        let mock = unsafe { mock::unarmed_pool_over(arena, PoolKind::PacketHeader, Role::Header) };
        mock.arm();
        if self.script.plants(Plant::ForeignPool) {
            let caller = self.script.caller.get().expect("the caller leased");
            assert!(mock.state.pool().claim_served());
            return Ok(PacketMempool::mocked(mock.mp, mock.state, caller));
        }
        Ok(pool(&mock, device))
    }

    fn payload_pool<'a>(
        &mut self,
        arena: &'a BufferArena<TestPlatform>,
        _: &ArenaRegistration<'a>,
        device: &DeviceLease,
        descriptors: u32,
        budget: &mut EngineBudget,
    ) -> Result<PacketMempool<'a>, MempoolError> {
        if self.script.up(Stage::PayloadPool) {
            return Err(MempoolError::Count);
        }
        // A count of no descriptor has no size by the native pool's own function: the stage refuses it as the native pool does, ahead of its charge and of the check of the fixture's count.
        let charge = PacketMempool::payload_charge(descriptors).ok_or(MempoolError::Count)?;
        budget.charge(charge).map_err(MempoolError::Budget)?;
        assert_eq!(descriptors, self.script.lent().0);
        // SAFETY: the returned pool borrows the arena, so it and every handle made through it end ahead of the arena's release and of its drop.
        let mock = unsafe { mock::payload_pool_over(arena, descriptors) };
        Ok(pool(&mock, device))
    }

    fn receive_pool<'a>(
        &mut self,
        view: &PacketPool<'a>,
        _: &ArenaRegistration<'a>,
        device: &DeviceLease,
        budget: &mut EngineBudget,
    ) -> Result<PacketMempool<'a>, MempoolError> {
        if self.script.up(Stage::ReceivePool) {
            return Err(MempoolError::Kind);
        }
        budget
            .charge(PacketMempool::ARENA_CHARGE)
            .map_err(MempoolError::Budget)?;
        let mock = self.receive.take().expect("the view stage made the mock");
        // The mock is used only over the arena it was made over: its pool is the one this view holds. A mock that an earlier view stage cached over another arena is refused here, ahead of any use. The comparison of the two pools' addresses is sound because the mock's leaked state holds the anchor that owns its arena's pool records: they stay allocated at their address for as long as the mock exists, through that arena's release, so no other arena's pool can stand there.
        assert!(
            std::ptr::eq(view.served(), mock.state.pool()),
            "the view stage's mock serves this view's arena"
        );
        self.late = self.script.plants(Plant::LatePool).then_some(mock.state);
        Ok(pool(&mock, device))
    }

    fn start_port(
        &mut self,
        port: &mut EnaPort<'_>,
        receive: &PacketMempool<'_>,
        registration: &ArenaRegistration<'_>,
        mappings: &Mappings,
    ) -> Result<StartupReport, DataplaneError> {
        if self.script.up(Stage::PortStart) {
            if self.script.pooled.get() {
                // A driver's step that fails behind the pool's pointer: the port holds its receive pool and never started.
                port.posted();
                let refused = PortError::Native("start", -libc::EIO);
                return Err(DataplaneError::Port(refused));
            }
            return Err(DataplaneError::Port(PortError::NotReady));
        }
        let role = receive.ops().role();
        assert_eq!(role, Role::Receive, "the port starts over its receive pool");
        self.script.card.started();
        // The start gives the port its receive pool, so the port's drop stops it from here on.
        port.posted();
        assert!(
            !self.script.plants(Plant::Strikes(Stage::PortStart)),
            "planted behind the driver's start"
        );
        let eni = &mappings.eni.as_ref().unwrap().eni;
        Ok(StartupReport {
            dma: registration.report(),
            port: PortReport {
                rx_ring: 512,
                rx_wanted: 1_024,
                ..port.report()
            },
            wc: mappings.wc.clone(),
            instance: mappings.instance.clone(),
            eni: eni.id.clone(),
            bdf: eni.bdf.clone(),
            configuration: None,
        })
    }

    fn stations(
        &mut self,
        mappings: &Mappings,
        port: u16,
        peers: &[(Ipv4Addr, u16)],
    ) -> Result<(Station, Vec<Station>), DataplaneError> {
        if self.script.up(Stage::Stations) {
            return Err(DataplaneError::Peer(Ipv4Addr::UNSPECIFIED));
        }
        stations(mappings, port, peers)
    }

    fn wire<'w>(
        &mut self,
        local: Station,
        peers: &'w [Station],
        budget: &mut EngineBudget,
    ) -> Result<Wire<'w>, WireError> {
        if self.script.up(Stage::Wire) {
            return Err(WireError::Ports);
        }
        *self.script.addressed.borrow_mut() = Some((local, peers.to_vec()));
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
        if self.script.up(Stage::Burst) {
            let error = BurstError::Batch;
            return Err(BurstRefusal { error, port, wire });
        }
        let roles = pools.map(|pool| pool.ops().role());
        assert_eq!(roles, [Role::Header, Role::Payload, Role::Receive]);
        let (_, stated, recovery) = self.script.lent();
        assert_eq!(batch, stated);
        assert_eq!(watch.deadline(), recovery, "the recovery's deadline");
        // Under the plant the stage's real check gets a watch whose worker's start failed, in place of the bring-up's own.
        let watch = if self.script.plants(Plant::NoRecoveryWorker) {
            mock::unarmed_watch()
        } else {
            watch
        };
        Burst::over(port, wire, pools, registration, watch, batch, budget)
    }

    fn port_back<'e>(&mut self, burst: Burst<'_, EnaPort<'e>>) -> EnaPort<'e> {
        // Under the plant the clock passed the deadline behind the stamp of the release's begin, and the expiry is published by here, at the release's first stage.
        self.expire(Plant::DueAtArm);
        self.script.stop(StopCall::Back);
        self.script.down(ReleaseStage::PortBack);
        let mut port = burst.into_port();
        if self.script.plants(Plant::SettledBack) {
            port.stop().expect("the scripted function proves its stop");
        }
        self.script.passes_ahead_of(ReleaseStage::CallerStop);
        port
    }

    fn stop_port(&mut self, port: &mut EnaPort<'_>) -> Result<DeviceStopped, Unproven> {
        self.script.stop(StopCall::Port);
        // A planted refusal stands in the port's driver, so the port's own stop meets it.
        self.script.down(ReleaseStage::PortStop);
        if self.script.plants(Plant::CrossedStopUnwinds) {
            // The clock reaches the deadline inside the admitted stage, with the worker left in its wait, and the stage unwinds with the port still in the release's hands.
            let clock = self.script.deadline.borrow();
            let clock = clock.as_ref().expect("the release began its deadline");
            clock.cross();
            panic!("the scripted port's stop unwinds behind the deadline");
        }
        if self.script.plants(Plant::NoRepeat) {
            return Err(Unproven);
        }
        if self.script.plants(Plant::ForeignStop) {
            return Ok(foreign_proof());
        }
        let stopped = stop_port(port);
        self.script.late_in(ReleaseStage::PortStop);
        self.script.passes_ahead_of(ReleaseStage::ReceivePool);
        stopped
    }

    fn stop_allowed(&mut self, _: &Environment, mappings: &Mappings) -> Result<(), Unstopped> {
        self.script.stop(StopCall::Functions);
        if self.script.listing.borrow().is_some() {
            return self.stop_listed(mappings);
        }
        // The call is recorded first, so a case reads from the script's log whether the release called the stop at all.
        let refused = self.script.down(ReleaseStage::PortStop);
        self.script.allowed.set(true);
        let inventory = self::mappings(self.script.volume.get());
        assert_eq!(
            allowed_devices(mappings),
            allowed_devices(&inventory),
            "the functions to stop are the ones the environment was allowed"
        );
        if self.script.plants(Plant::UnclearedStop) {
            return Ok(());
        }
        // The scripted function is the inventory's ENI. The production reading of control judges the script's next reading of the port at its address.
        let held = controls(&self.reading());
        let function = Command::file_backed(&self.pci.0).unwrap();
        if refused {
            let config = OpenOptions::new()
                .write(true)
                .open(self.pci.0.join("config"))
                .unwrap();
            function.stall_before_readback(move || {
                config.write_all_at(&PROBED.to_le_bytes(), 4).unwrap();
            });
        }
        let stop = match held {
            true => Stop::Reset(Rc::clone(&self.script.card)),
            false => Stop::Read,
        };
        if self.script.unported.get() {
            return Err(Unstopped::Unported(ENI.to_owned()));
        }
        let stopped = stop_functions([(ENI, Ok((function, stop)))]).map_err(Unstopped::Unproven);
        // Under the late plant the clock reaches the deadline inside this call, behind the stop that failed.
        self.script.late_in(ReleaseStage::PortStop);
        stopped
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
        let state = pool.ops();
        let stage = match state.role() {
            Role::Receive => ReleaseStage::ReceivePool,
            Role::Header => ReleaseStage::HeaderPool,
            Role::Payload => ReleaseStage::PayloadPool,
        };
        if stage == ReleaseStage::ReceivePool && self.late.is_some() {
            // The release is recorded and takes effect behind the arena's.
            return Ok(stopped);
        }
        if stage == ReleaseStage::PayloadPool && self.script.plants(Plant::LatePayload) {
            // The release is recorded behind the arena's.
            return Ok(stopped);
        }
        if self.script.down(stage) {
            let (refused, out) = refusal(stage);
            occupy(state, refused, out);
            self.script.late_in(stage);
        }
        if stopped.device() != pool.device() || state.outstanding() != 0 {
            return Err((pool, stopped));
        }
        let kept = stage == ReleaseStage::HeaderPool && self.script.plants(Plant::KeptPool);
        if state.role() != Role::Payload && !kept {
            state.pool().end_served();
        }
        match stage {
            ReleaseStage::ReceivePool => self.script.passes_ahead_of(ReleaseStage::HeaderPool),
            ReleaseStage::HeaderPool => self.script.passes_ahead_of(ReleaseStage::PayloadPool),
            // The deadline passes at the last pool's return, ahead of the undo's dispatch: the undo is then called and meets the expiry itself.
            ReleaseStage::PayloadPool => self.expire_ahead_of(ReleaseStage::Undo),
            _ => {}
        }
        Ok(stopped)
    }

    fn watchdog(
        &mut self,
        deadline: Duration,
        supervisor: Arc<dyn Supervisor>,
    ) -> std::io::Result<Reserved> {
        self.armed += 1;
        let (reserved, clock) = match self.script.plant.get() {
            Some(Plant::NoWatchdog) => {
                // The count above rises on a refused reservation as well, and the script then holds no watchdog's state.
                *self.script.watchdog.borrow_mut() = None;
                return Err(std::io::ErrorKind::WouldBlock.into());
            }
            Some(Plant::ExpiryUnheeded) => {
                let (expired, clock) = scripted(Arc::clone(&supervisor));
                self.unheeded = Some(expired);
                let expires = move || {
                    assert!(clock.pass(), "the deadline passed where the release began");
                };
                reserved_beginning(deadline, supervisor, AtBegin::Runs(Box::new(expires)))
            }
            Some(Plant::DueAtArm) => {
                let past = deadline + Duration::from_secs(1);
                reserved_beginning(deadline, supervisor, AtBegin::Passes(past))
            }
            Some(Plant::CrossAtArm) => {
                reserved_beginning(deadline, supervisor, AtBegin::Crosses(deadline))
            }
            Some(
                Plant::Expire(_)
                | Plant::ExpireInFinish
                | Plant::Cross(_)
                | Plant::Late(_)
                | Plant::StalledStop
                | Plant::StalledDrop
                | Plant::CrossedStopUnwinds,
            ) => reserved_for(deadline, supervisor),
            // THE TEARDOWN'S CLOCK STANDS STILL WHERE NO PLANT MOVES IT: the scripted clock stays at its first reading, so the worker finds no deadline passed however long a thread of the case pauses, and a case that counts the askings of a port alone counts no asking of the watchdog beside them.
            _ => {
                assert_eq!(deadline, config().teardown, "the teardown's deadline");
                reserved_for(deadline, supervisor)
            }
        };
        *self.script.deadline.borrow_mut() = Some(clock);
        // What a stop reads at its call is the state of the watchdog whose worker the start reserved.
        *self.script.watchdog.borrow_mut() = Some(Arc::downgrade(&reserved.shared()));
        Ok(reserved)
    }

    fn unregister<'a>(
        &mut self,
        registration: ArenaRegistration<'a>,
        watchdog: &Watchdog,
    ) -> Result<Unregistered<'a>, Retained<'a>> {
        if self.script.down(ReleaseStage::Undo) {
            self.fake.fail(Call::SpdkUnregister, libc::EIO);
        }
        let undone = registration.unregister(watchdog);
        let unregistered = usize::from(undone.is_ok());
        (self.script.counted.undone).fetch_add(unregistered, Ordering::SeqCst);
        self.script.late_in(ReleaseStage::Undo);
        self.expire_ahead_of(ReleaseStage::PortClose);
        self.cross_ahead_of(ReleaseStage::PortClose);
        if self.script.plants(Plant::Cross(ReleaseStage::PortClose)) {
            assert!(!watchdog.expired(), "the worker published no expiry");
        }
        undone
    }

    fn close_port<'e>(
        &mut self,
        port: EnaPort<'e>,
        undone: &Unregistered<'_>,
    ) -> Result<(), Unclosed<'e>> {
        if self.script.down(ReleaseStage::PortClose) {
            self.script.late_in(ReleaseStage::PortClose);
            return Err(Unclosed::Refused(Box::new(port)));
        }
        let closed = port.close(undone);
        self.expire_ahead_of(ReleaseStage::CallerDetach);
        self.cross_ahead_of(ReleaseStage::CallerDetach);
        closed
    }

    fn finish(&mut self, env: Environment, watchdog: &Watchdog) -> Result<(), Unfinished> {
        self.script.down(ReleaseStage::EnvironmentFinish);
        self.expire_ahead_of(ReleaseStage::EnvironmentFinish);
        let finished = env.finish_with(watchdog, |_| self.expire(Plant::ExpireInFinish));
        self.script.late_in(ReleaseStage::EnvironmentFinish);
        // SHOWN CONTROL: as the native stages' finish.
        let finished = self.custody.finished(finished);
        if finished.is_ok() && self.script.reprobed.get() {
            let config = OpenOptions::new()
                .write(true)
                .open(self.pci.0.join("config"));
            (config.unwrap().write_all_at(&PROBED.to_le_bytes(), 4)).unwrap();
        }
        finished
    }

    fn drop_view(&mut self, view: PacketPool<'_>) {
        if self.script.plants(Plant::EarlyArena) {
            self.script.down(ReleaseStage::ArenaRelease);
        }
        self.script.down(ReleaseStage::ViewDrop);
        drop(view);
    }

    fn release_arena(
        &mut self,
        arena: BufferArena<TestPlatform>,
    ) -> Result<Released, ReleaseBlocked<TestPlatform>> {
        if !self.script.plants(Plant::EarlyArena) {
            self.script.down(ReleaseStage::ArenaRelease);
        }
        if let Some(overlap) = self.inside_release.take() {
            overlap();
        }
        let released = arena.release();
        if let Some(state) = self.late.take() {
            self.script.down(ReleaseStage::ReceivePool);
            state.pool().end_served();
        }
        if self.script.plants(Plant::LatePayload) {
            self.script.down(ReleaseStage::PayloadPool);
        }
        released
    }

    fn pin(&mut self, arena: &BufferArena<TestPlatform>) -> Result<bool, PinError> {
        let made = self.script.made.borrow();
        let Some(made) = made.as_ref() else {
            return Ok(false);
        };
        let journal = made.journal.clone();
        self.fake.pins(PinScript {
            pin: Box::new(pin::arena),
            unpin: Box::new(pin::release),
            read: Box::new(move |va, len| journal.frame(va, len)),
        });
        let backing = arena.backing();
        made.begin(backing.base().as_ptr().addr(), backing.extent())
    }

    fn unpin(&mut self, arena: &BufferArena<TestPlatform>, ring: bool) {
        if self.script.made.borrow().is_none() {
            return;
        }
        if ring {
            return pin::end();
        }
        let backing = arena.backing();
        pin::release(backing.base().as_ptr().addr(), backing.extent());
    }

    fn native_log(&mut self) -> Option<String> {
        self.script.kept.take()
    }

    fn claim(&mut self, mappings: &Mappings) -> Result<(), DataplaneError> {
        // The scripted host shows the recorded function on the driver the script names: `vfio-pci` where it names none.
        if let Some(eni) = &mappings.eni {
            let driver = self.script.driver.get().unwrap_or(VFIO);
            bound(&self.host.0, &eni.eni.bdf, driver);
        }
        if let Some(table) = self.script.table.take() {
            let mounts = self.host.1.join("proc/thread-self/mountinfo");
            match table {
                Some(table) => std::fs::write(mounts, table).unwrap(),
                None => std::fs::remove_file(mounts).unwrap(),
            }
        }
        // A removal that fails leaves the function as it stood, and the case then reads another end than the one it scripts.
        if self.script.unopenable.get() {
            let _ = std::fs::remove_file(self.pci.0.join("config"));
        }
        if self.script.resetless.get() {
            let _ = std::fs::remove_file(self.pci.0.join("reset"));
        }
        if self.script.unbooted.get() {
            let _ = std::fs::remove_file(self.host.0.proc.join("sys/kernel/random/boot_id"));
        }
        // The production claim over the scratch host. Its opener alone is the script's: the judged open refuses a scratch file, so the scripted function's file-backed register stands in its place.
        let function = self.pci.0.clone();
        let unwritable = self.script.unwritable.get();
        let open = |_: &Host, _: &str| {
            if unwritable {
                Command::read_only(&function)
            } else {
                Command::file_backed(&function)
            }
        };
        self.custody.claim(claim(&self.host.0, mappings, open)?);
        Ok(())
    }

    fn shown(&mut self, _: &Environment) {
        let reading = self.reading();
        self.custody.shown(|_| reading);
    }

    fn attached(&mut self, reading: PortReading) {
        self.custody.record(reading);
    }

    fn stop_function(&mut self) -> std::io::Result<()> {
        self.script.ask();
        if self.script.plants(Plant::ClearUnwinds) {
            panic!("the scripted function's stop unwinds");
        }
        let stopped = self.custody.stop();
        if let Some(command) = self.pci.command_read() {
            let behind = LEFT | u32::from(command);
            self.script.counted.behind.store(behind, Ordering::SeqCst);
        }
        stopped
    }

    fn reset_function(&mut self) -> std::io::Result<()> {
        // The script's card stands for the device registers of the port at the recorded address, as it does for the stop of a start that claimed nothing.
        self.custody.reset(|_| Ok(Rc::clone(&self.script.card)))
    }
}

/// The caller's stage's refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Refused;

/// The scripted caller's stage: it leases a device at its attach and gives that lease's proof at its stop.
struct Caller {
    script: Rc<Script>,
    lease: Option<DeviceLease>,
    /// The second device's lease under [`Plant::SecondLease`].
    spare: Option<DeviceLease>,
    /// A stop proof a body handed the stage: its stop returns this one and keeps its own lease.
    handed: Option<DeviceStopped>,
    /// The controller entry the stage claims ahead of the environment, with the host it reads, where a case gives
    /// it one.
    claiming: Option<(Host, NvmeBinding)>,
    /// The claim the stage took at its claim and keeps for its attach.
    claimed: Option<DeviceClaim>,
    /// `asked` counts every `Caller::claim` call, including calls when `claiming` is `None`.
    asked: usize,
}

impl CallerStage<TestPlatform> for Caller {
    type Error = Refused;

    /// The scripted stage leases a device of its own at its attach, as an owner's stage leases its controller.
    fn brings_device(&self) -> bool {
        true
    }

    fn claim(&mut self) -> Result<(), Refused> {
        self.asked += 1;
        if let Some((host, nvme)) = &self.claiming {
            self.claimed = Some(DeviceClaim::acquire(host, nvme).map_err(|_| Refused)?);
        }
        Ok(())
    }

    fn attach(&mut self, registration: &mut ArenaRegistration<'_>) -> Result<(), Refused> {
        if self.script.up(Stage::CallerAttach) {
            if self.script.plants(Plant::KeptAttach) {
                self.lease = Some(registration.device_attached());
            }
            return Err(Refused);
        }
        let lease = registration.device_attached();
        self.script.caller.set(Some(lease.device()));
        self.lease = Some(lease);
        if self.script.plants(Plant::SecondLease) {
            self.spare = Some(registration.device_attached());
        }
        Ok(())
    }

    fn check(
        &mut self,
        registration: &ArenaRegistration<'_>,
        _: &BufferArena<TestPlatform>,
    ) -> Result<(), Refused> {
        if self.script.up(Stage::CallerCheck) {
            return Err(Refused);
        }
        assert!(registration.is_ready(), "the check stands behind verify");
        Ok(())
    }

    fn stop(&mut self) -> Result<Option<DeviceStopped>, Refused> {
        self.script.stop(StopCall::Caller);
        if self.script.down(ReleaseStage::CallerStop)
            || self.script.plants(Plant::UnprovenDrop)
            || self.script.plants(Plant::StalledDrop)
        {
            self.script.late_in(ReleaseStage::CallerStop);
            return Err(Refused);
        }
        self.script.passes_ahead_of(ReleaseStage::PortStop);
        if self.script.plants(Plant::NoProof) {
            return Ok(None);
        }
        if self.script.plants(Plant::ForeignProof) {
            return Ok(Some(foreign_proof()));
        }
        if let Some(handed) = self.handed.take() {
            return Ok(Some(handed));
        }
        Ok(self.lease.take().map(DeviceLease::stopped))
    }

    fn detach(&mut self, _: &Unregistered<'_>) -> Result<(), Refused> {
        if self.script.down(ReleaseStage::CallerDetach) {
            self.script.late_in(ReleaseStage::CallerDetach);
            return Err(Refused);
        }
        Ok(())
    }

    fn completed(&mut self, stage: Stage) {
        // The hook stands right behind its own stage: the last acquisition step recorded is the one it names, so a hook that runs late, early or with others fails every start through it.
        let last = ups(&self.script.log.borrow()).last().copied();
        assert_eq!(last, Some(stage), "the hook behind its own stage");
        if stage == Stage::Arena && self.script.plants(Plant::HookUnwinds) {
            panic!("the hook behind the arena's stage unwinds");
        }
        self.script.reached.borrow_mut().push(stage);
    }

    fn ahead_of_arena_release(&mut self, view: bool) {
        // The call stands between the finish and the arena's release: the arena's release is not recorded, and the last release step recorded is the view's drop for a start that made a view and the environment's finish for one that made none. Where the environment's stage refused, no finish ran and no release step is recorded.
        let log = self.script.log.borrow();
        let (ups, downs) = (ups(&log), downs(&log));
        assert!(
            !downs.contains(&ReleaseStage::ArenaRelease),
            "the call ahead of the arena's release: {downs:?}"
        );
        let place = match downs.last() {
            Some(ReleaseStage::ViewDrop) => view,
            Some(ReleaseStage::EnvironmentFinish) => !view,
            None => !view && ups.last() == Some(&Stage::Environment),
            Some(_) => false,
        };
        assert!(place, "the call behind the finish, told {view}: {log:?}");
        self.script.arena_next.borrow_mut().push(view);
        if self.script.plants(Plant::PlaceUnwinds) {
            panic!("the call ahead of the arena's release unwinds");
        }
    }
}

const POOLS: [PoolSpec; 3] = [
    PoolSpec {
        kind: PoolKind::ReadResponse,
        count: 8,
        buffer_len: 16384,
    },
    PoolSpec {
        kind: PoolKind::PacketReceive,
        count: 34,
        buffer_len: 16384,
    },
    PoolSpec {
        kind: PoolKind::PacketHeader,
        count: 8,
        buffer_len: 4096,
    },
];

/// The peer the fixture's inventory records a next hop for.
pub(crate) const PEERS: [(Ipv4Addr, u16); 1] = [(Ipv4Addr::new(10, 0, 2, 7), 9000)];

pub(super) fn config() -> DataplaneConfig<'static> {
    DataplaneConfig {
        arena: BufferConfig {
            hugepage: HugepageSize::TwoMiB,
            nodes: NodeMask::from_nodes(&[0]).unwrap(),
            pools: &POOLS,
        },
        receive: 34,
        reserve: 2,
        descriptors: 6,
        batch: 4,
        port: 7000,
        hugepage_dir: Path::new("/dev/hugepages"),
        dma: DmaPolicy {
            allow_no_iommu: false,
        },
        recovery: Duration::from_secs(60),
        teardown: Duration::from_secs(45),
        peers: &PEERS,
    }
}

/// What the scripted body charges the budget it is lent.
const BODY_CHARGE: usize = 7;

/// What the scripted payload pool charges for the fixture's `descriptors` descriptors: the bytes the native payload pool charges, by its own function. The scripted header and receive pools charge the native arena pool's own figure, so a scripted start charges for its three pools what a native one does.
fn payload_charge(descriptors: u32) -> usize {
    let charge = PacketMempool::payload_charge(descriptors);
    charge.expect("a payload pool of at least one descriptor")
}

/// One process's scripted stages, its caller's stage and its supervisor.
pub(super) struct Process {
    pub(super) script: Rc<Script>,
    stages: Scripted,
    caller: Caller,
    pub(super) supervisor: Arc<Recorder>,
    /// The inventory each start is given.
    inventory: Mappings,
    lock: Option<OwnerLock>,
    /// The platform log of the last start's arena.
    memory: Option<Log>,
    /// What the last start's budget holds: the stages' charges and the body's.
    charged: usize,
    limit: usize,
}

impl Process {
    pub(super) fn new() -> Self {
        Self::under(Box::leak(Box::new(AtomicBool::new(false))))
    }

    /// Another thread's start in `self`'s process: its own stages and
    /// script under the same latch.
    fn beside(&self) -> Self {
        Self::under(self.stages.latch)
    }

    fn under(latch: &'static AtomicBool) -> Self {
        let script = Rc::new(Script::default());
        Self {
            stages: Scripted {
                script: Rc::clone(&script),
                latch,
                host: host(),
                inside_arena: None,
                inside_release: None,
                fake: Fake::iommu(),
                pci: Dir::new(PROBED, Some(false)),
                receive: None,
                late: None,
                armed: 0,
                custody: Custody::default(),
                readings: 0,
                observations: 0,
                unheeded: None,
            },
            caller: Caller {
                script: Rc::clone(&script),
                lease: None,
                spare: None,
                handed: None,
                claiming: None,
                claimed: None,
                asked: 0,
            },
            supervisor: Arc::new(Recorder::new()),
            inventory: mappings(false),
            lock: None,
            script,
            memory: None,
            charged: 0,
            limit: usize::MAX,
        }
    }

    /// The stops the script was called for in the last start, in order. Each read the teardown watchdog's state at its own call, and this fails at the first that read another state than a deadline that runs.
    fn watched_stops(&self) -> Vec<StopCall> {
        let watched = |(stop, watched): &(StopCall, Watched)| {
            assert_eq!(
                *watched,
                Watched::Running,
                "{stop:?} was called with no teardown watchdog running"
            );
            *stop
        };
        self.script.stops.borrow().iter().map(watched).collect()
    }

    /// The unmap calls the last start's arena made, refused ones included.
    fn unmaps(&self) -> usize {
        let log = self.memory.as_ref().expect("a start ran");
        log.calls(Op::Unmap).len()
    }

    /// The ranges of the last start's arena that are mapped now: neither
    /// unmapped by a release nor freed by the platform's drop.
    fn mapped(&self) -> usize {
        self.memory.as_ref().expect("a start ran").live()
    }

    /// Whether the process's one environment is reserved or spent.
    fn latched(&self) -> bool {
        self.stages.latch.load(Ordering::Acquire)
    }

    /// The directory of the scripted network function, whose `config` a case reads while the process's stages stand.
    pub(super) fn function_dir(&self) -> PathBuf {
        self.stages.pci.0.clone()
    }

    /// One start whose `fail` stage refuses, under `plant`, with `body`: how it ended and the calls it made, in order.
    fn start<R>(
        &mut self,
        fail: Option<Stage>,
        plant: Option<Plant>,
        config: &DataplaneConfig<'_>,
        body: impl for<'b, 'e> FnOnce(
            Dataplane<'b, 'e, TestPlatform>,
            &mut Caller,
        ) -> (Returned<'b, 'e>, R),
    ) -> (Ended<R, Refused>, Vec<Step>) {
        self.start_writing(fail, plant, config, None, body)
    }

    /// [`start`](Self::start) for a start that gives its port `lines` as the writer of its reset log, where the case has one.
    fn start_writing<R>(
        &mut self,
        fail: Option<Stage>,
        plant: Option<Plant>,
        config: &DataplaneConfig<'_>,
        lines: Option<&Handoff>,
        body: impl for<'b, 'e> FnOnce(
            Dataplane<'b, 'e, TestPlatform>,
            &mut Caller,
        ) -> (Returned<'b, 'e>, R),
    ) -> (Ended<R, Refused>, Vec<Step>) {
        self.script.fail.set(fail);
        self.script.plant.set(plant);
        self.script.log.borrow_mut().clear();
        self.script.reached.borrow_mut().clear();
        self.stages.armed = 0;
        *self.script.watchdog.borrow_mut() = None;
        self.script.stops.borrow_mut().clear();
        let platform = TestPlatform::heap(4096);
        self.memory = Some(platform.log());
        *self.script.memory.borrow_mut() = Some(platform.log());
        let mut budget = EngineBudget::new(self.limit);
        // The script keeps no mock over the start's arena behind the call, however the call ends.
        let stages = Uncached(&mut self.stages);
        let ended = run(
            &mut *stages.0,
            config,
            &self.inventory,
            self.lock.as_ref(),
            None,
            self.supervisor.clone(),
            lines,
            platform,
            &mut budget,
            &mut self.caller,
            body,
        );
        drop(stages);
        self.charged = budget.used();
        (ended, self.script.log.take())
    }

    /// [`start`](Self::start) with a body that checks what it was lent,
    /// charges the lent budget and hands the transport back. The body's
    /// value is what the stages had charged that budget.
    fn served(
        &mut self,
        fail: Option<Stage>,
        plant: Option<Plant>,
    ) -> (Ended<usize, Refused>, Vec<Step>) {
        self.start(fail, plant, &config(), |dataplane, _| {
            assert_eq!(dataplane.transport.link(), Link::Up);
            assert!(dataplane.registration.is_ready());
            assert_eq!(dataplane.view.report().free, POOLS[1].count);
            assert!(dataplane.pools.iter().all(|pool| pool.armed()));
            assert!(dataplane.arena.acquire(PoolKind::ReadResponse).is_ok());
            assert_eq!(dataplane.startup.eni, "eni-0123");
            let staged = dataplane.budget.used();
            dataplane.budget.charge(BODY_CHARGE).unwrap();
            (Returned::Transport(dataplane.transport), staged)
        })
    }
}

/// Drops what the script cached over a start's arena when the start's call
/// ends, by return or by unwind: the receive mock a failed start made and
/// no receive stage took, and the state a late release kept.
struct Uncached<'s>(&'s mut Scripted);

impl Drop for Uncached<'_> {
    fn drop(&mut self) {
        self.0.receive = None;
        self.0.late = None;
    }
}

/// What a case of the hosted program runs on its start's polling thread: between two turns, with the time the thread waits to, and where the body ends, with the port's own report and what crossed the silent transport. And the supervisor of that start, where the case gives another than the scripted process's own, which records each containment it is asked for and returns.
pub(super) struct Hooks {
    pub(super) between: Box<dyn FnMut(u64)>,
    pub(super) crossed: Box<dyn FnMut(BurstReport, Option<hosted::runtime::Tally>)>,
    pub(super) supervisor: Option<Arc<dyn Supervisor>>,
}

impl Default for Hooks {
    fn default() -> Self {
        Self {
            between: Box::new(|_| {}),
            crossed: Box::new(|_, _| {}),
            supervisor: None,
        }
    }
}

/// What the polling thread of a hosted program's start builds for itself in a case: a fresh scripted process under `latch`, its stages on a fresh heap platform and its supervisor. `prepare` runs on that thread ahead of the stages, with the process, where a case plants its faults and takes what it reads back across threads. The stages are the start's own and drop with its polling thread, behind the release, so no mock stays cached over the start's arena.
fn bench(
    latch: &'static AtomicBool,
    prepare: impl FnOnce(&Process) -> Hooks + Send + 'static,
) -> impl FnOnce() -> hosted::Bench<Scripted, TestPlatform> + Send + 'static {
    move || {
        let process = Process::under(latch);
        let hooks = prepare(&process);
        let recording: Arc<dyn Supervisor> = process.supervisor;
        hosted::Bench {
            placed: Ok(()),
            stages: process.stages,
            platform: TestPlatform::heap(4096),
            supervisor: hooks.supervisor.unwrap_or(recording),
            // The scripted stages' port has no device behind it, and a service of it calls into native libraries that never started.
            wire: hosted::runtime::Wire::Silent,
            between: hooks.between,
            crossed: hooks.crossed,
        }
    }
}

/// The hosted program's [`hosted::started`] over the scripted stages of a fresh process, which the start's polling thread builds and `prepare` scripts, with `lock` as the lock of its mappings' directory and with what that function returns.
pub(super) fn hosted_started(
    given: Given<'_>,
    lock: OwnerLock,
    prepare: impl FnOnce(&Process) -> Hooks + Send + 'static,
    counts: &Counts,
    at_ready: impl FnOnce(&Record, &hosted::Handle) -> Result<(), hosted::Unserved>,
) -> Option<Ran> {
    hosted_started_in(process_latch(), given, lock, prepare, counts, at_ready)
}

/// [`hosted_started`] in the scripted process whose latch is `latch`, which a case shares between the starts of one process.
pub(super) fn hosted_started_in(
    latch: &'static AtomicBool,
    given: Given<'_>,
    lock: OwnerLock,
    prepare: impl FnOnce(&Process) -> Hooks + Send + 'static,
    counts: &Counts,
    at_ready: impl FnOnce(&Record, &hosted::Handle) -> Result<(), hosted::Unserved>,
) -> Option<Ran> {
    let reserve = move || Reservation::of(latch);
    let bench = bench(latch, prepare);
    hosted::started(given, lock, reserve, bench, counts, at_ready)
}

/// The hosted program's [`hosted::guarded`] over the scripted stages of a fresh process, which the start's polling thread builds and `prepare` scripts, with the status that function returns.
pub(super) fn hosted_guarded(
    locked: Locked<'_>,
    prepare: impl FnOnce(&Process) -> Hooks + Send + 'static,
    counts: &Counts,
    notify: Option<&OsStr>,
    streams: Streams,
) -> u8 {
    let latch = process_latch();
    let reserve = move || Reservation::of(latch);
    let bench = bench(latch, prepare);
    hosted::guarded(locked, reserve, bench, counts, notify, streams)
}

/// The hosted program's [`hosted::native_on`] on `host`, the admission and the guarded start as the program composes them, over the scripted stages of a fresh process under `latch`, which the start's polling thread builds and `prepare` scripts, with the status that function returns. The start waits for no lock.
pub(super) fn hosted_native(
    host: &Host,
    start: (hosted::Kind, &hosted::Start),
    latch: &'static AtomicBool,
    prepare: impl FnOnce(&Process) -> Hooks + Send + 'static,
    counts: &Counts,
    streams: Streams,
) -> u8 {
    let reserve = move || Reservation::of(latch);
    let stages = (reserve, bench(latch, prepare));
    hosted::native_on(host, start, Duration::ZERO, stages, counts, None, streams)
}

/// Runs `body` as test `id` in a fresh child, as [`crate::exact_child::run`] does, with the child's scratch base a directory of its own. The parent makes that directory under its own checked scratch base, gives it to the child as its `TMPDIR`, and removes it with everything under it once the child is reaped, whatever the child's outcome. It is for a case whose child ends with a thread parked for good: what that thread holds never drops, so the child removes none of those fixtures' directories itself.
///
/// The directory is removed only behind an outcome that shows the child reaped. Where no wait reaped the child, and where the spawn failed, which can leave a live child to the deferred reaper, a process may still use what stands there: the directory is kept. The panic names its path where the child's end came back unreaped and where the spawn failed; where polling the child's status failed, the panic is the child's own and names no path.
///
/// # Panics
///
/// As [`crate::exact_child::run`], naming the kept directory where the child's end came back unreaped or its spawn failed, and where the scratch directory cannot be removed. Where polling the child's status failed, the child's own panic stands, which names no directory.
pub(super) fn run_in_scratch(id: &str, deadline: Duration, body: impl FnOnce()) {
    use crate::exact_child::{ExactChild, Outcome, credited, entered, is_child, report};
    let caller = std::thread::current();
    let declared = "the test on this thread declares another ID";
    assert_eq!(caller.name(), Some(id), "{declared}");
    if is_child(id) {
        report(&entered(id));
        return body();
    }
    let base = crate::bind::fixture::temp_base();
    let root = crate::scratch::own_dir(&base, "child-scratch", 0o700);
    let kept = || format!("its scratch directory is kept at {}", root.display());
    let started = ExactChild::spawn(id, &[("TMPDIR", root.as_os_str())]);
    let child = started.unwrap_or_else(|error| panic!("spawn {id}: {error}; {}", kept()));
    let outcome = child.finish(std::time::Instant::now() + deadline);
    if let Outcome::Unreaped { .. } = outcome {
        panic!("{id} in a fresh child: {outcome:?}; {}", kept());
    }
    let removed = std::fs::remove_dir_all(&root);
    assert!(credited(id, &outcome), "{id} in a fresh child: {outcome:?}");
    removed.unwrap_or_else(|error| panic!("remove {}: {error}", root.display()));
}

/// Runs `body`, then runs test `id` again in a fresh child. The child's mode-0777 `TMPDIR` triggers the scratch-base fallback under `HOME`. Tests that compare a fixture root's parent with the checked base can therefore detect a root created under `TMPDIR`.
///
/// The helper removes the child's two directories once the child is reaped, whatever its outcome. Where `ExactChild::spawn` fails or `finish` returns `Outcome::Unreaped`, a process may still use them: the helper keeps both and names their root in the panic message.
pub(super) fn also_under_a_refused_temporary_directory(id: &str, body: impl FnOnce()) {
    use crate::exact_child::{ExactChild, Outcome, credited, entered, is_child, report};
    use crate::scratch::{HOME_BASE, checked, own_dir};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let caller = std::thread::current();
    let declared = "the test on this thread declares another ID";
    assert_eq!(caller.name(), Some(id), "{declared}");
    if is_child(id) {
        report(&entered(id));
        return body();
    }
    body();
    let user = crate::bind::fixture::euid();
    let home = PathBuf::from(std::env::var_os("HOME").expect("premise: HOME is set"));
    let private = home.join(HOME_BASE);
    crate::bind::prepare_state_dir(&private, user).expect("premise: a private home fallback");
    // `root` uses the fallback's canonical path, so `open` equals the level the check names on refusal.
    let private = checked(&private, user).expect("premise: the home fallback passes the check");
    let root = own_dir(&private, "refused-temp", 0o700);
    let [open, stand_in] = ["open", "home"].map(|name| {
        let dir = root.join(name);
        let mut private = std::fs::DirBuilder::new();
        private.mode(0o700).create(&dir).unwrap();
        dir
    });
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
    let refused = checked(&open, user);
    let env = [("TMPDIR", open.as_os_str()), ("HOME", stand_in.as_os_str())];
    let within = Duration::from_secs(60);
    let kept = || format!("its directories are kept at {}", root.display());
    let started = ExactChild::spawn(id, &env);
    let child = started.unwrap_or_else(|error| panic!("spawn {id}: {error}; {}", kept()));
    let outcome = child.finish(std::time::Instant::now() + within);
    if let Outcome::Unreaped { .. } = outcome {
        panic!("{id} in a fresh child: {outcome:?}; {}", kept());
    }
    let left = std::fs::read_dir(&open).map(Iterator::count);
    let removed = std::fs::remove_dir_all(&root);
    assert_eq!(
        refused,
        Err(open),
        "premise: the check refuses the child's temporary directory"
    );
    assert!(credited(id, &outcome), "{id} in a fresh child: {outcome:?}");
    assert_eq!(
        left.ok(),
        Some(0),
        "the refused temporary directory's entries"
    );
    removed.unwrap_or_else(|error| panic!("remove {}: {error}", root.display()));
}

/// A latch of a scripted process that several hosted starts share, as the
/// starts of one process share its one environment.
pub(super) fn process_latch() -> &'static AtomicBool {
    Box::leak(Box::new(AtomicBool::new(false)))
}

/// The hosted runtime's start from `config` over the scripted stages of a
/// process whose latch is `latch`, on a fresh heap platform. `prepare` runs
/// on the polling thread ahead of the stages, with the process's script,
/// where a case plants its faults, and gives what the runtime's body runs
/// between two turns. The stages are the start's own and drop with its
/// polling thread, behind the release, so no mock stays cached over the
/// start's arena.
pub(super) fn hosted_start(
    config: hosted::Config,
    latch: &'static AtomicBool,
    prepare: impl FnOnce(&Script) -> Box<dyn FnMut(u64)> + Send + 'static,
) -> Result<hosted::Runtime, hosted::StartError> {
    hosted_start_observed(config, latch, prepare, || Box::new(()))
}

/// [`hosted_start`] under the observer `observer` gives on the polling thread, where a case watches the start as a caller in this crate does.
pub(super) fn hosted_start_observed(
    config: hosted::Config,
    latch: &'static AtomicBool,
    prepare: impl FnOnce(&Script) -> Box<dyn FnMut(u64)> + Send + 'static,
    observer: impl FnOnce() -> Box<dyn hosted::runtime::Observer> + Send + 'static,
) -> Result<hosted::Runtime, hosted::StartError> {
    let reserve = move || Reservation::of(latch);
    hosted::runtime::start_over(config, reserve, scripted_rig(latch, prepare, observer))
}

/// `hosted_unwatched` waits for the polling thread to finish, then returns the shell's final `Option<Told>`.
pub(super) fn hosted_unwatched(
    config: hosted::Config,
    latch: &'static AtomicBool,
    prepare: impl FnOnce(&Script) -> Box<dyn FnMut(u64)> + Send + 'static,
) -> Option<hosted::runtime::Told> {
    let reserve = move || Reservation::of(latch);
    let rig = scripted_rig(latch, prepare, || Box::new(()));
    hosted::runtime::unwatched(config, reserve, rig)
}

/// [`hosted_start`] under the reservation `reserve` gives, where a case
/// reads the calls of a start's reserve: `reserve` takes `latch`, the
/// scripted process's, as the start's own reserve does.
pub(super) fn hosted_start_under(
    config: hosted::Config,
    latch: &'static AtomicBool,
    reserve: impl FnOnce() -> Option<Reservation<'static>>,
    prepare: impl FnOnce(&Script) -> Box<dyn FnMut(u64)> + Send + 'static,
) -> Result<hosted::Runtime, hosted::StartError> {
    let rig = scripted_rig(latch, prepare, || Box::new(()));
    hosted::runtime::start_over(config, reserve, rig)
}

/// The polling thread of [`hosted_start_observed`] invokes the returned closure to build the rig.
fn scripted_rig(
    latch: &'static AtomicBool,
    prepare: impl FnOnce(&Script) -> Box<dyn FnMut(u64)> + Send + 'static,
    observer: impl FnOnce() -> Box<dyn hosted::runtime::Observer> + Send + 'static,
) -> impl FnOnce(
    &hosted::Config,
) -> Result<hosted::runtime::Rig<Scripted, TestPlatform>, hosted::StartError>
+ Send
+ 'static {
    move |_| {
        let process = Process::under(latch);
        let between = prepare(&process.script);
        let platform = TestPlatform::heap(4096);
        let _ = process.script.counted.memory.set(platform.log());
        let recording: Arc<dyn Supervisor> = process.supervisor;
        Ok(hosted::runtime::Rig {
            stages: process.stages,
            platform,
            supervisor: (process.script.supervisor.take()).unwrap_or(recording),
            mappings: process.inventory,
            guard: None,
            // The scripted stages' port has no device behind it, and a service of it calls into native libraries that never started.
            wire: hosted::runtime::Wire::Silent,
            observer: observer(),
            hold: None,
            between,
            crossed: Box::new(|_, _| {}),
        })
    }
}

/// The hosted runtime's start from `config` on the public start's own path,
/// [`hosted::runtime::public`], over the scripted stages of a process whose
/// latch is `latch`: the rig takes the lock of the directory `config` names
/// for its mappings and reads the inventory under it, as the public start
/// does. `prepare` is [`hosted_start`]'s, and gets the transport that rig
/// names beside the script; it runs only for a start whose rig was built.
/// The driver is then lent the silent transport in that transport's place,
/// since the scripted stages' port has no device behind it. The rig's
/// supervisor is the one `prepare` set in the script, where a case set one,
/// as [`hosted_start`] takes it.
pub(super) fn hosted_public_start(
    config: hosted::Config,
    latch: &'static AtomicBool,
    prepare: impl FnOnce(&Script, hosted::runtime::Wire) -> Box<dyn FnMut(u64)> + Send + 'static,
) -> Result<hosted::Runtime, hosted::StartError> {
    let reserve = move || Reservation::of(latch);
    hosted::runtime::start_over(config, reserve, move |config| {
        let process = Process::under(latch);
        let platform = TestPlatform::heap(4096);
        let rig = hosted::runtime::public(config, process.stages, platform, process.supervisor)?;
        let between = prepare(&process.script, rig.wire);
        let supervisor = (process.script.supervisor.take()).unwrap_or(rig.supervisor);
        // A case that wired the scripted port lends it, as the public start does: the wire stands in for the device, so the driver's datagrams cross the port's own burst.
        let wire = match process.script.wire.borrow().is_some() {
            true => rig.wire,
            false => hosted::runtime::Wire::Silent,
        };
        Ok(hosted::runtime::Rig {
            wire,
            between,
            supervisor,
            ..rig
        })
    })
}

fn ups(log: &[Step]) -> Vec<Stage> {
    let up = |step: &Step| match step {
        Step::Up(stage) => Some(*stage),
        Step::Down(_) | Step::Ask => None,
    };
    log.iter().filter_map(up).collect()
}

fn downs(log: &[Step]) -> Vec<ReleaseStage> {
    let down = |step: &Step| match step {
        Step::Down(stage) => Some(*stage),
        Step::Up(_) | Step::Ask => None,
    };
    log.iter().filter_map(down).collect()
}

/// The release stages of a start that completed the acquisitions `acquired`, by [`DOWN`].
fn release_of(acquired: &[Stage]) -> Vec<ReleaseStage> {
    let ends = DOWN.iter().filter(|(_, ends)| acquired.contains(ends));
    ends.map(|(stage, _)| *stage).collect()
}

/// The stages of a release that ran to its end.
fn released(release: Result<super::ReleaseReport, Held<Refused>>) -> Vec<ReleaseStage> {
    match release {
        Ok(report) => report.stages,
        Err(Held { stage, cause, .. }) => panic!("the release held at {stage:?}: {cause:?}"),
    }
}

/// The error the script plants at each acquisition stage.
fn planted(stage: Stage) -> StartError<Refused> {
    match stage {
        Stage::Arena => StartError::Arena(ArenaFailure {
            error: InitError::PageSizeUnavailable(OsCode(libc::ENOMEM)),
            retained: None,
        }),
        Stage::Environment => StartError::Environment(EnvError::Init(-libc::ENOMEM)),
        Stage::Registration => StartError::Registration(refused(RegistrationStep::Mode)),
        Stage::CallerAttach => StartError::CallerAttach(Refused),
        Stage::PortAttach => StartError::PortAttach(DataplaneError::NoEni),
        Stage::Map => StartError::Map(refused(RegistrationStep::Map)),
        Stage::Verify => StartError::Verify(refused(RegistrationStep::Verify)),
        Stage::CallerCheck => StartError::CallerCheck(Refused),
        Stage::View => StartError::View(PacketPoolError::Reserve),
        Stage::HeaderPool => StartError::HeaderPool(MempoolError::Native(libc::ENOMEM)),
        Stage::PayloadPool => StartError::PayloadPool(MempoolError::Count),
        Stage::ReceivePool => StartError::ReceivePool(MempoolError::Kind),
        Stage::PortStart => StartError::PortStart(DataplaneError::Port(PortError::NotReady)),
        Stage::Stations => StartError::Stations(DataplaneError::Peer(Ipv4Addr::UNSPECIFIED)),
        Stage::Wire => StartError::Wire(WireError::Ports),
        Stage::Burst => StartError::Burst(BurstError::Batch),
    }
}

/// A start whose `stage` the script fails, under `plant`: [`refused_start`]
/// with the error the script plants at that stage.
fn failed_start(stage: Stage, plant: Option<Plant>) {
    let process = Process::new();
    refused_start(process, stage, Some(stage), plant, planted(stage));
}

/// The one start of `process`, which made none before, that ends at `stage`
/// with `refused`, where the script fails
/// `fail` under `plant`: the error names the stage, which is the last
/// one called; the release then runs to its end over exactly what the start
/// acquired, in order, so the arena is released, with its one unmap, and
/// the environment finished; and nothing asks for containment.
fn refused_start(
    mut process: Process,
    stage: Stage,
    fail: Option<Stage>,
    plant: Option<Plant>,
    refused: StartError<Refused>,
) {
    let (ended, log) = process.served(fail, plant);
    let error = ended.body.expect_err("the start failed");
    assert_eq!(error, refused);
    assert_eq!(error.stage(), Some(stage), "{error:?}");
    let at = UP.iter().position(|up| *up == stage).unwrap();
    assert_eq!(ups(&log), UP[..=at], "no stage behind {stage:?} ran");
    let reached = process.script.reached.take();
    assert_eq!(
        reached,
        UP[..at],
        "the caller hears of each completed stage"
    );
    let expected = release_of(&UP[..at]);
    let stages = released(ended.release);
    assert_eq!(stages, expected, "{stage:?}");
    assert_eq!(downs(&log), expected, "{stage:?}");
    if stage != Stage::Arena {
        assert_eq!(stages.last(), Some(&ReleaseStage::ArenaRelease));
    }
    let reserved = process.stages.armed;
    assert_eq!(
        reserved, 1,
        "{stage:?}: one watchdog, reserved ahead of the arena"
    );
    let stopped = expected.contains(&ReleaseStage::PortStop);
    let stops = process.watched_stops();
    let staged = [StopCall::Port, StopCall::Functions];
    assert_eq!(
        stops.iter().any(|stop| staged.contains(stop)),
        stopped,
        "{stage:?}: the port's stop stage reads at its own call a watchdog whose deadline runs: {stops:?}"
    );
    let mapped = usize::from(stage != Stage::Arena);
    assert_eq!(process.unmaps(), mapped, "{stage:?}: a mapped arena unmaps");
    let finished = stages.contains(&ReleaseStage::EnvironmentFinish);
    assert_eq!(
        finished,
        at > 1,
        "{stage:?}: an initialized environment finishes"
    );
    assert_eq!(process.supervisor.requests(), 0);
    assert!(
        process.stages.receive.is_none(),
        "{stage:?}: the script keeps no mock over the released arena"
    );
}

/// Record `b-failed-start-leaves-arena-releasable`: each acquisition stage
/// failing once ends with its typed error, the arena released and the
/// environment finished.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_failed_stage_ends_with_its_error_the_arena_released_and_the_environment_finished() {
    for stage in UP {
        failed_start(stage, None);
    }
}

/// The control of `b-failed-start-leaves-arena-releasable`: a release whose
/// header pool returns its proof and keeps its kind served fails the same
/// check at the arena's release, which the arena blocks.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "the release held at ArenaRelease: ReleaseBlocked")]
fn negative_control_a_release_that_keeps_a_pool_fails_the_failed_start_at_the_arena() {
    failed_start(Stage::Burst, Some(Plant::KeptPool));
}

/// A start whose recovery worker cannot start is refused at its burst stage
/// by the stage's own check, with no stage failed by the script: the start
/// returns [`BurstError::Watch`] ahead of its body, and its release is a
/// failed start's, over every stage it acquired, in order, with no
/// containment asked.
///
/// The case rejects a burst stage that takes a watch with no worker: that
/// start reaches its body.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_recovery_worker_cannot_start_is_refused_at_its_burst_stage_ahead_of_its_body() {
    let unwatched = StartError::Burst(BurstError::Watch);
    let plant = Some(Plant::NoRecoveryWorker);
    refused_start(Process::new(), Stage::Burst, None, plant, unwatched);
}

/// The bring-up cases' configuration under a policy that admits a host with
/// no IOMMU, where a function the environment's probe enabled has no
/// isolation behind it.
fn admitting() -> DataplaneConfig<'static> {
    DataplaneConfig {
        dma: DmaPolicy {
            allow_no_iommu: true,
        },
        ..config()
    }
}

/// What a start left of the function the environment's probe enabled and
/// of its release, as plain values.
#[derive(Debug, PartialEq, Eq)]
struct Left {
    /// Whether the scripted function's bus mastering reads enabled.
    mastering: bool,
    /// How the release ended.
    release: Release<Refused>,
}

/// A start of `process`, which has made none, under [`admitting`], whose
/// `fail` stage refuses, under `plant`:
/// what it left, the calls its script got for the release, in order, each
/// release stage and each ask for a claimed function's stop,
/// and its process. The scripted function stands for one the environment's
/// probe enabled: its command register reads bus mastering enabled ahead of
/// the start.
fn left_behind_the_probe(
    mut process: Process,
    fail: Option<Stage>,
    plant: Option<Plant>,
) -> (Left, Vec<Step>, Process) {
    // The configuration admits a host with no IOMMU, and the scripted host stands in that posture.
    process.script.physical.set(true);
    let enabled = process.stages.pci.command() & BUS_MASTER;
    assert_ne!(enabled, 0, "premise: the probe left bus mastering enabled");
    let (ended, log) = process.start(fail, plant, &admitting(), |dataplane, _| {
        (Returned::Transport(dataplane.transport), ())
    });
    assert_eq!(ended.body.err(), fail.map(planted), "{fail:?}");
    let left = Left {
        mastering: process.stages.pci.command() & BUS_MASTER != 0,
        release: ended.release,
    };
    let called = log.into_iter().filter(|step| !matches!(step, Step::Up(_)));
    (left, called.collect(), process)
}

/// A start refused at `stage`, under `plant`, behind the environment's
/// start and with no port attached, under a configuration that admits a
/// host with no IOMMU:
/// the scripted function's bus mastering reads clear, and the release ran
/// to its end through `stages`, the port's stop among them ahead of
/// everything the release gives back. The script was called for those
/// stages and no other, the arena unmapped once, and nothing asked for
/// containment. A start that releases with the function left as the probe
/// left it fails here on both values: bus mastering reads enabled, and the
/// release names no stop.
fn stops_the_function_it_leaves_probed(
    stage: Stage,
    plant: Option<Plant>,
    stages: &[ReleaseStage],
) {
    let (left, called, process) = left_behind_the_probe(Process::new(), Some(stage), plant);
    let stopped = Left {
        mastering: false,
        release: Ok(ReleaseReport {
            stages: stages.to_vec(),
        }),
    };
    assert_eq!(left, stopped, "{stage:?}");
    let stages: Vec<_> = stages.iter().copied().map(Step::Down).collect();
    assert_eq!(called, stages, "{stage:?}: the stages the script ran");
    assert_eq!(process.unmaps(), 1, "{stage:?}: the arena unmaps once");
    assert_eq!(process.supervisor.requests(), 0, "{stage:?}");
}

/// A registration refused behind the environment's start, as one refused at
/// its mode check: the start stops the function the
/// probe enabled ahead of the environment's finish and the arena's release.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_registration_stops_the_function_the_probe_enabled() {
    let stages = [
        ReleaseStage::PortStop,
        ReleaseStage::EnvironmentFinish,
        ReleaseStage::ArenaRelease,
    ];
    stops_the_function_it_leaves_probed(Stage::Registration, None, &stages);
}

/// A start that claimed its network function ahead of its bring-up, as a
/// hosted start does, and that its registration, its caller's attach or
/// its port's attach refuses: the release asks the claim's own stop of
/// that function, once, ahead of everything it gives back, and behind the
/// caller's stop where the caller attached. The script's log holds the ask
/// at that place, the release names the port's stop there and runs to its
/// end with the arena's one unmap, and the function's bus mastering reads
/// off. The script's stop of the allowed functions is not called:
/// under a claim the stage speaks of the network function
/// alone. On no arm does the script's card record a release stage that
/// gave memory back while the device could write: the function's reset,
/// read back, stands behind the ask and ahead of each such stage.
///
/// The case rejects a release that makes no stop under a claim, which
/// names no port's stop and leaves the register as the probe left it; one
/// that asks behind the undo, the environment's finish or the arena's
/// release, or on one arm alone; one that names the stage with no ask;
/// one that runs its stop of the allowed functions under a claim; and one
/// that takes the clear of bus mastering for the function's stop and
/// undoes, finishes and unmaps over a device that was not reset.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_start_that_claimed_its_function_stops_it_ahead_of_what_its_release_gives_back() {
    use ReleaseStage::{ArenaRelease, CallerDetach, CallerStop, EnvironmentFinish, Undo};
    // Each arm's release, in order, written out by hand: `None` is the ask, where the release names the port's stop.
    let arms: [(Stage, &[Option<ReleaseStage>]); 3] = [
        (
            Stage::Registration,
            &[None, Some(EnvironmentFinish), Some(ArenaRelease)],
        ),
        (
            Stage::CallerAttach,
            &[
                None,
                Some(Undo),
                Some(EnvironmentFinish),
                Some(ArenaRelease),
            ],
        ),
        (
            Stage::PortAttach,
            &[
                Some(CallerStop),
                None,
                Some(Undo),
                Some(CallerDetach),
                Some(EnvironmentFinish),
                Some(ArenaRelease),
            ],
        ),
    ];
    let mut given = Vec::new();
    for (stage, release) in arms {
        let mut process = Process::new();
        Stages::<TestPlatform>::claim(&mut process.stages, &process.inventory)
            .expect("the scripted function is claimed");
        let (left, called, process) = left_behind_the_probe(process, Some(stage), None);
        let calls: Vec<_> = release
            .iter()
            .map(|down| down.map_or(Step::Ask, Step::Down))
            .collect();
        assert_eq!(
            called, calls,
            "{stage:?}: the ask stands ahead of everything the release gives back"
        );
        let stages = release
            .iter()
            .map(|down| down.unwrap_or(ReleaseStage::PortStop));
        let stopped = Left {
            mastering: false,
            release: Ok(ReleaseReport {
                stages: stages.collect(),
            }),
        };
        assert_eq!(left, stopped, "{stage:?}");
        let asks = process.script.counted.clears();
        assert_eq!(asks, 1, "{stage:?}: the function is asked once");
        let allowed = process.script.allowed.get();
        assert!(!allowed, "{stage:?}: no stop of the allowed functions");
        assert_eq!(process.unmaps(), 1, "{stage:?}: the arena unmaps once");
        assert_eq!(process.supervisor.requests(), 0, "{stage:?}");
        given.push((stage, process.script.card.given()));
    }
    assert!(
        given.iter().all(|(_, given)| given.is_empty()),
        "each arm with the release stages that gave memory back while the device could write: {given:?}"
    );
}

/// A caller's attach refused behind the registration: the start stops the
/// function the probe enabled ahead of the registration's undo.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_caller_attach_stops_the_function_the_probe_enabled() {
    let stages = [
        ReleaseStage::PortStop,
        ReleaseStage::Undo,
        ReleaseStage::EnvironmentFinish,
        ReleaseStage::ArenaRelease,
    ];
    stops_the_function_it_leaves_probed(Stage::CallerAttach, None, &stages);
}

/// A port's attach refused behind the caller's: the start stops the function
/// the probe enabled behind the caller's stop and ahead of the
/// registration's undo, though no port attached to stop it.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_port_attach_stops_the_function_the_probe_enabled() {
    let stages = [
        ReleaseStage::CallerStop,
        ReleaseStage::PortStop,
        ReleaseStage::Undo,
        ReleaseStage::CallerDetach,
        ReleaseStage::EnvironmentFinish,
        ReleaseStage::ArenaRelease,
    ];
    stops_the_function_it_leaves_probed(Stage::PortAttach, None, &stages);
}

/// The control of the three cases above: a start that comes up under the
/// same configuration releases in [`DOWN`]'s order, as a start under the
/// bring-up cases' configuration does. Its port's stop clears the
/// function's bus mastering, and the script is called for that stage once.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_admitted_start_under_that_configuration_releases_through_its_port_s_one_stop() {
    let (left, called, process) = left_behind_the_probe(Process::new(), None, None);
    let down = DOWN.map(|(stage, _)| stage);
    let stopped = Left {
        mastering: false,
        release: Ok(ReleaseReport {
            stages: down.to_vec(),
        }),
    };
    assert_eq!(left, stopped);
    assert_eq!(
        called,
        down.map(Step::Down),
        "each stage is called once, the port's stop too"
    );
    assert_eq!(process.unmaps(), 1);
    assert_eq!(process.supervisor.requests(), 0);
}

/// The three arms, each over a process that `prepare` set up ahead of its
/// start and under `plant`: the release is
/// held at the port's stop as unproven, behind the caller's stop alone on
/// the arm whose caller attached. `stop` is the call the script records for
/// that stop: its stop of the allowed functions for a start that claimed no
/// function, and the ask for one whose case claimed its network function.
/// The script is called for nothing behind that call, so nothing is undone
/// or finished: the arena makes no
/// unmap call and stays mapped, one teardown watchdog is armed, ahead of
/// that stop, and
/// nothing asks for containment. The script's card records no release
/// stage that gave memory back while the device could write. The function's
/// bus mastering reads
/// enabled, which is what the hold answers.
fn held_at_the_port_s_stop(prepare: impl Fn(&mut Process), plant: Option<Plant>, stop: Step) {
    let arms = [
        (Stage::Registration, &[][..]),
        (Stage::CallerAttach, &[]),
        (Stage::PortAttach, &[ReleaseStage::CallerStop]),
    ];
    for (stage, ran) in arms {
        let mut process = Process::new();
        prepare(&mut process);
        let (left, called, process) = left_behind_the_probe(process, Some(stage), plant);
        let held = Left {
            mastering: true,
            release: Err(Held {
                stage: ReleaseStage::PortStop,
                cause: Cause::Unproven,
                ran: ran.to_vec(),
            }),
        };
        assert_eq!(left, held, "{stage:?}");
        let through: Vec<_> = ran.iter().copied().map(Step::Down).chain([stop]).collect();
        assert_eq!(
            called, through,
            "{stage:?}: nothing behind the port's stop is called"
        );
        assert_eq!(process.unmaps(), 0, "{stage:?}: no unmap call");
        assert_eq!(process.mapped(), 1, "{stage:?}: the arena stays mapped");
        assert_eq!(process.stages.armed, 1, "{stage:?}: one teardown watchdog");
        let stops: Vec<_> = through
            .iter()
            .map(|step| match step {
                Step::Down(ReleaseStage::CallerStop) => StopCall::Caller,
                Step::Ask => StopCall::Claim,
                _ => StopCall::Functions,
            })
            .collect();
        assert_eq!(
            process.watched_stops(),
            stops,
            "{stage:?}: each stop reads at its own call a watchdog whose deadline runs"
        );
        assert_eq!(process.supervisor.requests(), 0, "{stage:?}");
        let given = process.script.card.given();
        assert_eq!(given, [], "{stage:?}: given back under a live queue");
    }
}

/// The three arms over a function that sets its bus mastering again ahead
/// of the clear's read-back, so the clear proves nothing: the release is
/// held at the port's stop as unproven, as [`held_at_the_port_s_stop`]
/// reads it on each arm.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_clear_that_does_not_read_back_holds_the_release_at_the_port_s_stop() {
    let unread = Plant::Refuse(ReleaseStage::PortStop);
    let allowed = Step::Down(ReleaseStage::PortStop);
    held_at_the_port_s_stop(|_| {}, Some(unread), allowed);
}

/// The three arms of a start that is not shown to control its network
/// function: its environment shows no port at the recorded address, or the
/// reading of that port fails. The stop writes nothing, so the function
/// reads as the probe left it, bus mastering on, and the release is held at
/// the port's stop as unproven, as [`held_at_the_port_s_stop`] reads it on
/// each arm. A stop that clears a function by its driver link alone, with
/// no look at who holds it, completes the release over a cleared function
/// and fails here on both.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_start_with_no_port_of_its_own_writes_no_function_and_holds_the_release() {
    let allowed = Step::Down(ReleaseStage::PortStop);
    let unheld = |process: &mut Process| process.script.unheld.set(true);
    held_at_the_port_s_stop(unheld, None, allowed);
    let unread = |process: &mut Process| process.script.seen.set(Some([Seen::Failed; 3]));
    held_at_the_port_s_stop(unread, None, allowed);
}

/// The three arms of a start that claimed its network function, as a
/// hosted start does, whose claim's stop is not shown: over an access to
/// the function's command register that takes no write, so the clear fails
/// at its write, and over an environment that shows no port at the recorded
/// address, so the start is shown to control no function, writes nothing
/// and reads bus mastering on. The release is held at the port's stop as
/// unproven behind its one ask, as [`held_at_the_port_s_stop`] reads it on
/// each arm: the script is called for nothing behind the ask, the arena
/// makes no unmap call and stays mapped, and one teardown watchdog is armed,
/// ahead of the ask.
///
/// The case rejects a release that makes no stop under a claim, and one
/// that asks the claim's stop and drops a stop that failed: each undoes,
/// finishes and unmaps behind a function whose bus mastering reads on.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_claimed_function_whose_stop_is_not_shown_holds_the_release_at_the_port_s_stop() {
    let claimed = |process: &mut Process| {
        Stages::<TestPlatform>::claim(&mut process.stages, &process.inventory)
            .expect("the scripted function is claimed");
    };
    // The scripted claim opens the access it keeps, so the access that takes no write is scripted ahead of the claim.
    let unwritable = |process: &mut Process| {
        process.script.unwritable.set(true);
        claimed(process);
    };
    held_at_the_port_s_stop(unwritable, None, Step::Ask);
    let unheld = |process: &mut Process| {
        process.script.unheld.set(true);
        claimed(process);
    };
    held_at_the_port_s_stop(unheld, None, Step::Ask);
}

/// The control of record `b-refused-start-stops-its-probed-functions`: over
/// a stop that reports the functions stopped and clears none, the check of
/// the refused port attach fails at its comparison of what the start left.
/// The release is the one that check expects, stage for stage, and reads
/// complete; the function alone differs, which reads enabled. That is the
/// defect the check is for: a release that reads complete over a function
/// left as the probe left it.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "mastering: true, release: Ok(ReleaseReport { stages: [CallerStop,")]
fn negative_control_a_stop_that_clears_nothing_fails_the_refused_attach_s_check() {
    let uncleared = Some(Plant::UnclearedStop);
    let stages = [
        ReleaseStage::CallerStop,
        ReleaseStage::PortStop,
        ReleaseStage::Undo,
        ReleaseStage::CallerDetach,
        ReleaseStage::EnvironmentFinish,
        ReleaseStage::ArenaRelease,
    ];
    stops_the_function_it_leaves_probed(Stage::PortAttach, uncleared, &stages);
}

/// A start that reaches its body and gets its transport back, under `plant`:
/// every acquisition ran in [`UP`]'s order, then every release in [`DOWN`]'s,
/// the release reports that order and the arena unmapped once. The body got
/// the caller's budget behind the stages' charges.
fn stop_in_order(plant: Option<Plant>) {
    let mut process = Process::new();
    let (ended, log) = process.served(None, plant);
    let staged = ended.body.expect("the start reached its body");
    let down = DOWN.map(|(stage, _)| stage);
    assert_eq!(released(ended.release), down);
    let calls = UP.map(Step::Up).into_iter().chain(down.map(Step::Down));
    let calls: Vec<_> = calls.collect();
    assert_eq!(log, calls, "the stages ran out of the stop's order");
    let reached = process.script.reached.take();
    assert_eq!(reached, UP, "the caller hears of each stage, in order");
    assert_eq!(process.unmaps(), 1);
    let armed = process.stages.armed;
    assert_eq!(armed, 1, "one teardown watchdog covers the release");
    let stops = process.watched_stops();
    let order = [StopCall::Back, StopCall::Caller, StopCall::Port];
    let order = order.map(|stop| stops.iter().position(|called| *called == stop));
    assert!(
        order.iter().all(Option::is_some) && order.is_sorted(),
        "the hand-back, the caller's stop and the port's stop each read at its own call a watchdog whose deadline runs: {stops:?}"
    );
    let total: usize = charges(PEERS.len()).iter().sum();
    assert_eq!(staged, total, "the stages charged the body's budget");
    assert_eq!(process.charged, staged + BODY_CHARGE);
    assert_eq!(process.supervisor.requests(), 0);
}

/// Record `b-stop-tears-down-in-order`: a stop runs the release stages in
/// order and reports them.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stop_releases_in_order_and_reports_every_stage() {
    stop_in_order(None);
}

/// The control of `b-stop-tears-down-in-order`: a receive pool whose release
/// takes effect behind the arena's fails the same check at the arena's
/// release, which the arena blocks.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "the release held at ArenaRelease: ReleaseBlocked")]
fn negative_control_the_arena_s_release_ahead_of_a_pool_fails_the_stop_s_order() {
    stop_in_order(Some(Plant::LatePool));
}

/// A second control of `b-stop-tears-down-in-order`, on the order
/// comparison itself: a payload pool whose release is recorded behind the
/// arena's leaves the release complete, since that pool serves no kind of
/// the arena, and fails the comparison of the recorded calls with the order.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "the stages ran out of the stop's order")]
fn negative_control_a_pool_recorded_behind_the_arena_fails_the_stop_s_order() {
    stop_in_order(Some(Plant::LatePayload));
}

/// The caller's stage is called once between the finish and the arena's
/// release by every start whose release reaches that place, and told
/// whether the start made a view: a start that came up, a start refused
/// behind its view's stage, a start refused at that stage or ahead of it,
/// which made none, one whose environment's stage refused, behind which no
/// finish runs, and one whose release then holds at the arena's release
/// itself. A start refused at its arena's stage, which maps nothing, and a
/// start whose release holds at the environment's finish or ahead of it
/// get no call.
///
/// The case rejects a start that makes no call, one that calls where its
/// release held, and one that calls ahead of a refused arena.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_caller_is_called_once_between_the_finish_and_the_arena_s_release() {
    let calls = |fail: Option<Stage>, plant: Option<Plant>| {
        let mut process = Process::new();
        let (ended, _) = process.served(fail, plant);
        (process.script.arena_next.take(), ended.release.is_ok())
    };
    assert_eq!(
        calls(None, None),
        (vec![true], true),
        "a start that came up"
    );
    let view = UP.iter().position(|up| *up == Stage::View).unwrap();
    for (at, stage) in UP.into_iter().enumerate() {
        // A start refused at its arena's stage maps nothing, and one refused at its view's stage or ahead of it made no view.
        let expected = if stage == Stage::Arena {
            vec![]
        } else {
            vec![at > view]
        };
        assert_eq!(calls(Some(stage), None), (expected, true), "{stage:?}");
    }
    let held = [
        // The finish holds over a registration that its failed stage kept.
        (None, Plant::RetainedRegistration, vec![]),
        (None, Plant::Refuse(ReleaseStage::HeaderPool), vec![]),
        (None, Plant::Refuse(ReleaseStage::CallerDetach), vec![]),
        // The arena's own release holds, behind the call.
        (None, Plant::KeptPool, vec![true]),
    ];
    for (fail, plant, expected) in held {
        assert_eq!(calls(fail, Some(plant)), (expected, false), "{plant:?}");
    }
    // A start that the reservation of its watchdog's worker refused maps nothing and gets no call.
    let unwatched = calls(Some(Stage::Registration), Some(Plant::NoWatchdog));
    assert_eq!(unwatched, (vec![], true), "a refused reservation");
}

/// A second start in a process whose environment stage ran past its
/// configuration checks is refused with its own error and calls no stage,
/// whether the first start served or failed at that stage; a start refused
/// at the arena leaves the environment unspent, so a later start runs. The
/// latch here is the script's, reserved and spent where the process's is.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_second_start_is_refused_and_reaches_no_stage() {
    for first in [None, Some(Stage::Environment)] {
        let mut process = Process::new();
        let (ended, _) = process.served(first, None);
        assert_eq!(ended.body.is_ok(), first.is_none());
        released(ended.release);
        let (second, log) = process.served(None, None);
        assert_eq!(second.body, Err(StartError::Second));
        assert_eq!(StartError::<Refused>::Second.stage(), None);
        assert_eq!(second.release, Ok(super::ReleaseReport::default()));
        assert_eq!(log, [], "a second start calls no stage");
    }
    let mut process = Process::new();
    let (refused, _) = process.served(Some(Stage::Arena), None);
    assert!(matches!(refused.body, Err(StartError::Arena(_))));
    let (later, _) = process.served(None, None);
    later
        .body
        .expect("a refused arena leaves the environment unspent");
    released(later.release);
}

/// A start that begins while another start of the process is inside its
/// arena stage, ahead of the environment's, is refused as a second start:
/// it calls no stage and maps nothing, whether the start it overlaps then
/// serves or fails at its arena. A start that fails at its arena gives the
/// process's one environment back, so a start behind it runs. A start
/// whose environment stage refuses its configuration gives it back behind
/// its arena's release, so a start that begins inside that release is
/// refused too.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_overlaps_another_is_refused_and_reaches_no_stage() {
    for fail in [None, Some(Stage::Arena)] {
        let mut first = Process::new();
        let mut second = first.beside();
        let overlapped = Rc::new(RefCell::new(None));
        let seen = Rc::clone(&overlapped);
        first.stages.inside_arena = Some(Box::new(move || {
            let (ended, log) = second.served(None, None);
            let memory = second.memory.as_ref().expect("the start ran").all();
            *seen.borrow_mut() = Some((ended.body.err(), ended.release, log, memory.len()));
        }));
        let (ended, _) = first.served(fail, None);
        let (body, release, log, platform_calls) = overlapped
            .take()
            .expect("the second start ran inside the first's arena stage");
        assert_eq!(body, Some(StartError::Second), "{fail:?}");
        assert_eq!(release, Ok(super::ReleaseReport::default()));
        assert_eq!(log, [], "{fail:?}: an overlapping start calls no stage");
        assert_eq!(
            platform_calls, 0,
            "{fail:?}: an overlapping start maps nothing"
        );
        assert_eq!(ended.body.is_ok(), fail.is_none(), "{fail:?}");
        released(ended.release);
        let (later, _) = first.beside().served(None, None);
        match fail {
            None => assert_eq!(later.body, Err(StartError::Second)),
            Some(_) => {
                later
                    .body
                    .expect("a start refused at its arena gives the environment back");
                released(later.release);
            }
        }
    }

    // A start whose environment stage refuses its configuration keeps its reservation until its arena is released: a start that begins inside that release, ahead of the unmap, is refused, and a start behind the release runs.
    let mut first = Process::new();
    let mut second = first.beside();
    let overlapped = Rc::new(RefCell::new(None));
    let seen = Rc::clone(&overlapped);
    first.stages.inside_release = Some(Box::new(move || {
        let (ended, log) = second.served(None, None);
        let memory = second.memory.as_ref().expect("the start ran").all();
        *seen.borrow_mut() = Some((ended.body.err(), ended.release, log, memory.len()));
    }));
    let unconfigured = Some(Plant::Unconfigured);
    let (ended, log) = first.served(Some(Stage::Environment), unconfigured);
    let refused = StartError::Environment(EnvError::Config);
    assert_eq!(ended.body, Err(refused));
    assert_eq!(ups(&log), UP[..2]);
    assert_eq!(released(ended.release), [ReleaseStage::ArenaRelease]);
    assert_eq!(first.unmaps(), 1);
    let (body, release, log, platform_calls) = overlapped
        .take()
        .expect("the second start ran inside the first's arena release");
    assert_eq!(
        body,
        Some(StartError::Second),
        "a start is refused while the refused start's arena is mapped"
    );
    assert_eq!(release, Ok(super::ReleaseReport::default()));
    assert_eq!(log, [], "a start inside the rollback calls no stage");
    assert_eq!(
        platform_calls, 0,
        "a start inside the rollback maps nothing"
    );
    assert!(
        !first.latched(),
        "a refused configuration leaves the environment unspent"
    );
    let (later, _) = first.beside().served(None, None);
    later
        .body
        .expect("a start behind the refused configuration's release runs");
    released(later.release);
}

/// An inventory of another instance or another boot, and a host that does
/// not show its instance and boot IDs, each refuse the start ahead of
/// everything: no stage is called, so no environment probes a device the
/// inventory names, nothing is mapped, the release has nothing to run, and
/// the process's one environment is not reserved, so a start with this
/// boot's inventory runs behind a stale inventory's refusal. A host shows
/// no IDs where the boot ID's file cannot be read and, with both files
/// reading as the inventory records them, under each mount of [`COVERS`]
/// and each state of [`UNSHOWN`].
/// Under a check that passes one of those states, the start runs its
/// stages over an inventory that is not shown to be this boot's.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stale_inventory_refuses_the_start_ahead_of_every_stage() {
    let mut other = mappings(false);
    other.instance = "i-0fffffffffffffff0".into();
    let mut earlier = mappings(false);
    earlier.boot = "earlier".into();
    for (inventory, check) in [(other, "instance"), (earlier, "boot")] {
        let mut process = Process::new();
        process.inventory = inventory;
        let (ended, log) = process.served(None, None);
        let stale = StartError::Inventory(DataplaneError::Inventory(check));
        assert_eq!(stale.stage(), None);
        assert_eq!(ended.body, Err(stale.clone()), "{check}");
        assert_eq!(ended.release, Ok(super::ReleaseReport::default()));
        assert_eq!(
            log,
            [],
            "{check}: no acquisition, no probe and no release ran"
        );
        let memory = process.memory.as_ref().expect("the start ran");
        assert!(memory.all().is_empty(), "{check}: nothing was mapped");
        assert!(!process.latched(), "{check}: the start reserved nothing");
        // `start` reports the stale inventory even when `batch` is zero.
        let zero = DataplaneConfig {
            batch: 0,
            ..config()
        };
        let (unvalued, log) = process.start(None, None, &zero, |dataplane, _| {
            (Returned::Transport(dataplane.transport), ())
        });
        assert_eq!(
            (unvalued.body, log),
            (Err(stale), vec![]),
            "{check}: the inventory is judged ahead of the values"
        );
        process.inventory = mappings(false);
        let (current, _) = process.served(None, None);
        current.body.expect("this boot's inventory starts");
        released(current.release);
    }
    let unread = || StartError::Inventory(DataplaneError::Inventory("host"));
    for (file, cover) in COVERS {
        let mut process = Process::new();
        let host = &process.stages.host;
        let table = host.1.join("proc/thread-self/mountinfo");
        std::fs::write(table, format!("{MOUNTS}{cover}")).unwrap();
        let recorded = mappings(false);
        assert_eq!(
            host.0.instance_and_boot(),
            Some((recorded.instance, recorded.boot)),
            "premise: {file} reads the recorded value under the mount"
        );
        let (ended, log) = process.served(None, None);
        assert_eq!(ended.body, Err(unread()), "a mount over {file}");
        assert_eq!(ended.release, Ok(super::ReleaseReport::default()));
        assert_eq!(log, [], "a mount over {file}: no stage ran");
        let memory = process.memory.as_ref().expect("the start ran");
        assert!(memory.all().is_empty(), "{file}: nothing was mapped");
        assert!(!process.latched(), "{file}: the start reserved nothing");
    }
    let mut process = Process::new();
    let identity = process.stages.host.1.join("proc/sys/kernel/random/boot_id");
    std::fs::remove_file(identity).unwrap();
    let (ended, log) = process.served(None, None);
    assert_eq!(ended.body, Err(unread()));
    assert_eq!(ended.release, Ok(super::ReleaseReport::default()));
    assert_eq!(log, []);
    assert!(!process.latched(), "the start reserved nothing");
    let recorded = mappings(false);
    let recorded = Some((recorded.instance, recorded.boot));
    for (state, _, enter) in UNSHOWN {
        let mut process = Process::new();
        enter(&process.stages.host.0);
        let files = process.stages.host.0.instance_and_boot();
        assert_eq!(files, recorded, "premise: {state}");
        let (ended, log) = process.served(None, None);
        assert_eq!(ended.body, Err(unread()), "{state}");
        let unreleased = Ok(super::ReleaseReport::default());
        assert_eq!(ended.release, unreleased, "{state}");
        assert_eq!(log, [], "{state}: no stage ran");
        let memory = process.memory.as_ref().expect("the start ran");
        assert!(memory.all().is_empty(), "{state}: nothing was mapped");
        assert!(!process.latched(), "{state}: the start reserved nothing");
    }
}

/// A caller's stage that claims its controller, as an owner's stage does, over an inventory that records the
/// volume. Another device took the recorded address: the PCI pair the host reads there is not the recorded one.
/// The claim refuses under the device lock, and the start ends with the claim's error ahead of every stage: no
/// call of the script ran, so the environment's stage, whose initialization is given the inventory's addresses,
/// did not; nothing was reserved and nothing mapped, and the device lock is free again. A start whose refusal
/// came only at its attach would have run the environment's stage over that address first. With the recorded
/// pair at the address the same start runs its stages, the environment's among them, and the stage holds its
/// claim, and so the device lock, from ahead of the environment through its attach.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_caller_s_claim_that_reads_another_pci_pair_ends_the_start_ahead_of_the_environment() {
    use crate::storage::{IdentityPart, SpdkAttachError};
    let mut process = Process::new();
    let inventory = mappings(true);
    let nvme = inventory
        .nvme
        .clone()
        .expect("the inventory records the volume");
    // The stage reads its controller on a host of its own, which shows a function at the recorded address.
    let owner = crate::bind::authority_tests::Setup::new();
    let host = owner.host().clone();
    let function = host.pci(&nvme.bdf);
    let stamp = |pair: (u16, u16)| {
        std::fs::write(function.join("vendor"), format!("{:#06x}\n", pair.0)).unwrap();
        std::fs::write(function.join("device"), format!("{:#06x}\n", pair.1)).unwrap();
    };
    let other = (nvme.pci.0, nvme.pci.1 ^ 0x0100);
    stamp(other);
    process.script.volume.set(true);
    process.inventory = inventory;
    process.caller.claiming = Some((host.clone(), nvme.clone()));
    let (ended, log) = process.served(None, None);
    let refused = StartError::CallerClaim(Refused);
    assert_eq!(refused.stage(), None);
    assert_eq!(ended.body, Err(refused));
    assert_eq!(ended.release, Ok(super::ReleaseReport::default()));
    assert_eq!(
        log,
        [],
        "no acquisition ran: the environment's stage was given no address"
    );
    let memory = process.memory.as_ref().expect("the start ran");
    assert!(memory.all().is_empty(), "nothing was mapped");
    assert!(!process.latched(), "the start reserved nothing");
    assert!(process.caller.claimed.is_none(), "the stage holds no claim");
    let pair = IdentityPart::Pci { read: Some(other) };
    assert_eq!(
        DeviceClaim::acquire(&host, &nvme).err(),
        Some(SpdkAttachError::Identity(pair)),
        "the refusal is the claim's read of the pair, and the device lock is free behind it"
    );
    stamp(nvme.pci);
    let (current, log) = process.served(None, None);
    current.body.expect("the recorded pair starts");
    assert_eq!(
        ups(&log),
        UP,
        "every stage ran, the environment's behind the claim"
    );
    assert!(
        matches!(
            DeviceClaim::acquire(&host, &nvme),
            Err(SpdkAttachError::DeviceLock(_))
        ),
        "the stage holds its claim's device lock"
    );
    assert!(process.caller.claimed.is_some());
    released(current.release);
}

/// The line of the rule of a client's inventory for an inventory that records a storage controller.
const CONTROLLER: &str = "the inventory records a storage controller, so it is an owner's: a client binds its network interface alone";

/// The line of the rule of a client's inventory for an inventory that records no network interface.
const INTERFACE: &str = "the inventory records no network interface";

/// One start over `stages` with `caller` as its stage, over `inventory`, whose body hands the transport back:
/// how it ended, and the platform's log of what its arena mapped.
fn started_as<C: CallerStage<TestPlatform>>(
    stages: &mut Scripted,
    caller: &mut C,
    inventory: &Mappings,
) -> (Ended<(), C::Error>, Log) {
    let platform = TestPlatform::heap(4096);
    let memory = platform.log();
    // The script keeps no mock over the start's arena behind the call, however the call ends.
    let stages = Uncached(stages);
    let ended = run(
        &mut *stages.0,
        &config(),
        inventory,
        None,
        None,
        Arc::new(Recorder::new()),
        None,
        platform,
        &mut EngineBudget::unlimited(),
        caller,
        |dataplane, _| (Returned::Transport(dataplane.transport), ()),
    );
    drop(stages);
    (ended, memory)
}

/// A start over `stages` with `caller` as its stage, over `inventory`, that the role refuses with `lines`, the
/// lines of the rule of a client's inventory. No call of the script ran, so the environment's stage, which the
/// script holds to the devices an inventory records, was given no address. The refusal belongs to no stage and
/// reads the rule's lines, nothing was mapped, the release has nothing to run, and the process's one
/// environment is not reserved.
fn refused_for_its_role<C>(
    stages: &mut Scripted,
    caller: &mut C,
    what: &str,
    inventory: &Mappings,
    lines: &str,
) where
    C: CallerStage<TestPlatform>,
    C::Error: std::fmt::Debug + PartialEq,
{
    let (ended, memory) = started_as(stages, caller, inventory);
    let log = stages.script.log.take();
    assert_eq!(
        ups(&log),
        [],
        "{what}: no acquisition ran, so the environment's stage was given no device of the inventory"
    );
    assert_eq!(log, [], "{what}: no release ran");
    let refusal = ended.body.expect_err("the role refuses the start");
    assert_eq!(refusal.stage(), None, "{what}: {refusal:?}");
    assert_eq!(
        format!("{refusal:?}"),
        format!("Role({lines:?})"),
        "{what}: the rule's lines are the reason"
    );
    assert_eq!(ended.release, Ok(super::ReleaseReport::default()), "{what}");
    assert!(memory.all().is_empty(), "{what}: nothing was mapped");
    let latched = stages.latch.load(Ordering::Acquire);
    assert!(!latched, "{what}: the start reserved nothing");
}

/// A stage that brings no device beside the port is a client's, and the bring-up holds a client's start to a
/// client's inventory: its network interface and no storage controller. Over an owner's inventory, a controller
/// beside the interface, the start is refused with the controller's line, over a controller's alone with that
/// line and the interface's, and over an inventory that records neither device with the interface's. Each
/// refusal stands ahead of every stage: the environment's stage is given no address, nothing is mapped, and
/// the process's one environment is not reserved, so the client's own inventory starts in the same process
/// behind the three. The inventory's own check stands ahead of the role's: an owner's inventory of another boot
/// is refused as stale, by that check's error. The role's stands ahead of the reservation: in the process that
/// then started, where a later start reads a second start, the owner's inventory is still refused for the
/// role. An owner's stage, which brings its controller, starts over the owner's inventory, and its
/// environment's stage is given the controller's address ahead of the interface's, as the script holds that
/// stage's list to the list's function.
///
/// The case rejects a bring-up that makes its list with no look at its caller's stage, one that reads the
/// controller alone, one whose refusal stands behind its reservation or its arena, one that judges the role
/// ahead of the inventory's own check, one that refuses every inventory, and one that holds an owner's stage to
/// a client's inventory.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_client_s_stage_is_refused_an_inventory_that_is_not_a_client_s_ahead_of_every_stage() {
    let alone = Mappings {
        eni: None,
        ..mappings(true)
    };
    let neither = Mappings {
        nvme: None,
        ..alone.clone()
    };
    let rows = [
        (
            "a controller beside the interface",
            mappings(true),
            CONTROLLER.to_owned(),
        ),
        (
            "a controller alone",
            alone,
            format!("{CONTROLLER}; {INTERFACE}"),
        ),
        ("neither device", neither, INTERFACE.to_owned()),
    ];
    let mut process = Process::new();
    // The script holds the environment's stage to the devices of an inventory with the volume, so a start that is admitted over the first row's inventory runs that stage with the controller's address on its list.
    process.script.volume.set(true);
    for (what, inventory, lines) in rows {
        refused_for_its_role(&mut process.stages, &mut (), what, &inventory, &lines);
    }
    let earlier = Mappings {
        boot: "earlier".into(),
        ..mappings(true)
    };
    let (ended, _) = started_as(&mut process.stages, &mut (), &earlier);
    let stale = StartError::Inventory(DataplaneError::Inventory("boot"));
    assert_eq!(
        ended.body.err(),
        Some(stale),
        "another boot's inventory is refused by the inventory's own check, ahead of the role"
    );

    process.script.volume.set(false);
    let (ended, _) = started_as(&mut process.stages, &mut (), &mappings(false));
    ended
        .body
        .expect("a client's stage starts over the interface alone, behind the refusals");
    let report = ended.release.expect("the release ran to its end");
    assert_eq!(report.stages, DOWN.map(|(stage, _)| stage));
    let own = |stage: &Stage| !matches!(stage, Stage::CallerAttach | Stage::CallerCheck);
    let log = process.script.log.take();
    assert_eq!(ups(&log), UP.into_iter().filter(own).collect::<Vec<_>>());

    // The start that ran spent the process's one environment, so a later start reads a second start at its reservation: the role's refusal stands ahead of that.
    assert!(process.latched(), "the start that ran spent the latch");
    let (ended, _) = started_as(&mut process.stages, &mut (), &mappings(true));
    assert_eq!(
        format!("{:?}", ended.body.err()),
        format!("Some(Role({CONTROLLER:?}))"),
        "in a process that started, the role refuses ahead of the reservation"
    );

    let mut owner = Process::new();
    owner.script.volume.set(true);
    owner.inventory = mappings(true);
    let (ended, log) = owner.served(None, None);
    ended
        .body
        .expect("an owner's stage starts over the owner's inventory");
    assert_eq!(
        ups(&log),
        UP,
        "every stage ran, the environment's among them"
    );
    assert_eq!(released(ended.release), DOWN.map(|(stage, _)| stage));
}

/// The control of the role's refusal: the same check over a stage that brings its controller, as an owner's
/// does, with the owner's inventory. The bring-up holds such a stage to no client's inventory, so the start is
/// admitted and runs its stages, the environment's with the controller's address on its list, and the check
/// fails at its first reading, of the acquisitions that ran.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(
    expected = "no acquisition ran, so the environment's stage was given no device of the inventory"
)]
fn negative_control_a_stage_that_brings_its_controller_fails_the_role_s_refusal() {
    let mut process = Process::new();
    process.script.volume.set(true);
    let (stages, caller) = (&mut process.stages, &mut process.caller);
    let what = "a stage that brings its controller";
    refused_for_its_role(stages, caller, what, &mappings(true), CONTROLLER);
}

/// A start that cannot begin calls no stage: an unreadable core and an
/// invalid arena configuration each return their error with nothing
/// acquired and the environment unspent.
#[test]
fn a_start_without_a_core_or_a_valid_configuration_reaches_no_stage() {
    let mut process = Process::new();
    let (ended, log) = process.served(None, Some(Plant::Coreless));
    assert_eq!(ended.body, Err(StartError::Core));
    assert_eq!(StartError::<Refused>::Core.stage(), None);
    assert_eq!(ended.release, Ok(super::ReleaseReport::default()));
    assert_eq!(log, []);
    let mut invalid = config();
    invalid.arena.pools = &[];
    let (ended, log) = process.start(None, None, &invalid, |dataplane, _| {
        (Returned::Transport(dataplane.transport), ())
    });
    let unconfigured = StartError::Config(BufferConfigError::NoPools);
    assert_eq!(unconfigured.stage(), Some(Stage::Arena));
    assert_eq!(ended.body, Err(unconfigured));
    assert_eq!(ended.release, Ok(super::ReleaseReport::default()));
    assert_eq!(log, []);
    assert!(!process.latched());
}

const RECEIVE_32: [PoolSpec; 3] = [
    POOLS[0],
    PoolSpec {
        count: 32,
        ..POOLS[1]
    },
    POOLS[2],
];

const RECEIVE_8: [PoolSpec; 3] = [
    POOLS[0],
    PoolSpec {
        count: 8,
        ..POOLS[1]
    },
    POOLS[2],
];

fn start_under(
    process: &mut Process,
    config: &DataplaneConfig<'_>,
) -> (Ended<(), Refused>, Vec<Step>) {
    let script = &process.script;
    script.sized.set(Some((config.receive, config.reserve)));
    script.counts.set(Some((config.descriptors, config.batch)));
    process.start(None, None, config, |dataplane, _| {
        (Returned::Transport(dataplane.transport), ())
    })
}

/// Value validation precedes stage execution and memory mapping. A value error preserves the process's single start for a valid configuration. The refusal takes no claim of the caller's stage, and it stands ahead of the reservation: behind a start that spent the process's one start, the same value is refused as a value again and not as a second start.
fn refused_by_its_value(
    process: &mut Process,
    refused: ValueError,
    change: fn(&mut DataplaneConfig<'_>),
) {
    let arena = BufferConfig {
        pools: &RECEIVE_32,
        ..config().arena
    };
    let good = DataplaneConfig {
        arena,
        receive: 32,
        ..config()
    };
    let mut bad = good;
    change(&mut bad);
    let asked = process.caller.asked;
    let reserved = process.script.reserves.get();
    let (ended, log) = start_under(process, &bad);
    let refused = StartError::Value(refused);
    assert_eq!(refused.stage(), None);
    assert_eq!(
        (ended.body, ups(&log)),
        (Err(refused.clone()), vec![]),
        "the value is refused ahead of every stage"
    );
    assert_eq!(ended.release, Ok(ReleaseReport::default()));
    assert_eq!(log, [], "no release stage ran");
    let memory = process.memory.as_ref().expect("the start ran");
    assert!(memory.all().is_empty(), "nothing was mapped");
    assert!(!process.latched(), "the process's one start is unspent");
    assert!(
        process.caller.claimed.is_none(),
        "the caller's stage holds no claim"
    );
    assert_eq!(process.caller.asked, asked, "the claim is not asked");
    let reserves = process.script.reserves.get();
    assert_eq!(reserves, reserved, "the reservation is not asked");
    let (corrected, log) = start_under(process, &good);
    let body = corrected.body;
    body.expect("the corrected value starts in the same process");
    assert_eq!(ups(&log), UP, "every stage ran");
    released(corrected.release);
    assert!(
        process.latched(),
        "premise: the corrected start spent the process's one start"
    );
    assert_eq!(process.caller.asked, asked + 1, "the corrected start asks");
    let reserves = process.script.reserves.get();
    assert_eq!(reserves, reserved + 1, "the corrected start reserves once");
    let (again, log) = start_under(process, &bad);
    assert_eq!(
        (again.body, log),
        (Err(refused), vec![]),
        "the value is refused ahead of the reservation, which a spent start refuses"
    );
    assert_eq!(process.caller.asked, asked + 1, "the claim is not asked");
    let reserves = process.script.reserves.get();
    assert_eq!(reserves, reserved + 1, "the reservation is not asked");
}

/// The values at the bounds of `check_values` over an arena of 32 receive buffers: a reserve of 31, one
/// descriptor and a batch of one.
fn at_the_bounds() -> DataplaneConfig<'static> {
    let arena = BufferConfig {
        pools: &RECEIVE_32,
        ..config().arena
    };
    DataplaneConfig {
        arena,
        receive: 32,
        reserve: 31,
        descriptors: 1,
        batch: 1,
        ..config()
    }
}

#[test]
fn a_reserve_one_below_the_receive_count_one_descriptor_and_a_batch_of_one_pass_the_value_check() {
    assert_eq!(at_the_bounds().check_values(), Ok(()));
}

/// The view, the payload pool and the burst take the values that `check_values` passes at its bounds: the
/// start runs every stage.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_values_at_the_value_check_s_bounds_start_through_every_stage() {
    let (ended, log) = start_under(&mut Process::new(), &at_the_bounds());
    ended.body.expect("the values at the check's bounds start");
    assert_eq!(ups(&log), UP, "every stage ran");
    released(ended.release);
}

/// `check_values` requires `reserve` to be strictly less than the arena's receive pool count.
#[test]
fn the_value_check_takes_the_reserve_s_bound_from_the_arena_s_receive_pool() {
    let arena = BufferConfig {
        pools: &RECEIVE_32,
        ..config().arena
    };
    let under = DataplaneConfig {
        arena,
        receive: 8,
        reserve: 31,
        ..config()
    };
    assert_eq!(under.check_values(), Ok(()), "31 < 32 buffers");
    for reserve in [33, u32::MAX] {
        let above = DataplaneConfig {
            arena,
            receive: 32,
            reserve,
            ..config()
        };
        let refused = Err(ValueError::Reserve);
        assert_eq!(above.check_values(), refused, "{reserve} >= 32 buffers");
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_reserve_above_the_arena_s_receive_count_is_refused_under_a_larger_stated_receive() {
    refused_by_its_value(&mut Process::new(), ValueError::Reserve, |stated| {
        stated.arena = BufferConfig {
            pools: &RECEIVE_8,
            ..config().arena
        };
        stated.reserve = 31;
    });
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_reserve_at_the_receive_count_is_refused_by_its_field_ahead_of_every_stage() {
    let mut process = Process::new();
    let inventory = mappings(true);
    let nvme = inventory
        .nvme
        .clone()
        .expect("the inventory records the volume");
    let owner = crate::bind::authority_tests::Setup::new();
    let function = owner.host().pci(&nvme.bdf);
    std::fs::write(function.join("vendor"), format!("{:#06x}\n", nvme.pci.0)).unwrap();
    std::fs::write(function.join("device"), format!("{:#06x}\n", nvme.pci.1)).unwrap();
    process.script.volume.set(true);
    process.inventory = inventory;
    process.caller.claiming = Some((owner.host().clone(), nvme));
    refused_by_its_value(&mut process, ValueError::Reserve, |config| {
        config.reserve = 32;
    });
    assert!(
        process.caller.claimed.is_some(),
        "premise: the corrected start's stage claimed its controller"
    );
    // `check_values` gives `ValueError::Reserve` precedence over the descriptor and batch errors.
    let all = DataplaneConfig {
        reserve: POOLS[1].count,
        descriptors: 0,
        batch: 0,
        ..config()
    };
    assert_eq!(all.check_values(), Err(ValueError::Reserve));
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_payload_pool_of_no_descriptor_is_refused_by_its_field_ahead_of_every_stage() {
    refused_by_its_value(&mut Process::new(), ValueError::Descriptors, |config| {
        config.descriptors = 0;
    });
    // `check_values` gives `ValueError::Descriptors` precedence over the batch error.
    let two = DataplaneConfig {
        descriptors: 0,
        batch: 0,
        ..config()
    };
    assert!(two.reserve < POOLS[1].count, "premise: the reserve passes");
    assert_eq!(two.check_values(), Err(ValueError::Descriptors));
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_batch_of_zero_is_refused_by_its_field_ahead_of_every_stage() {
    refused_by_its_value(&mut Process::new(), ValueError::Batch, |config| {
        config.batch = 0;
    });
}

/// A start whose DMA policy admits no address mode on the host's observed
/// posture is refused ahead of every stage, with what it read. The scripted
/// host stands in the no-IOMMU posture: physical addresses, no guest IOMMU
/// and VFIO in no-IOMMU mode. The bring-up cases' policy allows no such
/// host, so the registration's rule admits neither address mode there. The
/// start returns the refusal that names no stage, with both observations.
/// It calls no stage, so no environment probes a device; nothing is
/// mapped; the release has nothing to run; and the process's one
/// environment stays unspent. With the port back in the IOMMU posture, a
/// second start in the same process is therefore no second start: it
/// reaches its body and releases in order.
///
/// The case rejects a start that first holds its policy to the posture at
/// its registration: its log then holds the arena's, the environment's and
/// the registration's stages ahead of the registration's refusal at its
/// mode step, and the process is latched. It rejects a refusal that keeps
/// the start's reservation: the second start then reads
/// [`StartError::Second`].
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_dma_policy_that_admits_no_address_mode_refuses_the_start_ahead_of_every_stage() {
    let mut process = Process::new();
    // The posture stands on the scripted DMA port itself, under the bring-up cases' policy: the script's own cell would hold the start to a policy that admits the posture.
    process.stages.fake.physical();
    let (ended, log) = process.served(None, None);
    let refused = ended.body.expect_err("the policy admits no address mode");
    assert_eq!(log, [], "no stage ran ahead of the refusal {refused:?}");
    let memory = process.memory.as_ref().expect("the start ran");
    assert!(memory.all().is_empty(), "nothing was mapped");
    assert!(
        !process.latched(),
        "the process's one environment is unspent"
    );
    let forbidden = StartError::Dma(DmaObserved {
        guest_iommu: Some(false),
        vfio_no_iommu: Some(true),
        movable: None,
    });
    assert_eq!(forbidden.stage(), None);
    assert_eq!(refused, forbidden);
    assert_eq!(ended.release, Ok(ReleaseReport::default()));
    assert_eq!(process.stages.observations, 1, "one read of the posture");
    // The port back in the IOMMU posture: VA, a guest IOMMU, VFIO out of no-IOMMU mode.
    process
        .stages
        .fake
        .observe(IovaMode::Va, Some(true), Some(false));
    let (second, log) = process.served(None, None);
    second
        .body
        .expect("the refusal gave the process's one environment back");
    let down = DOWN.map(|(stage, _)| stage);
    assert_eq!(released(second.release), down);
    let calls = UP.map(Step::Up).into_iter().chain(down.map(Step::Down));
    let calls: Vec<_> = calls.collect();
    assert_eq!(log, calls, "the second start runs and releases in order");
}

/// The control of the case above, on the registration. What the start
/// reads ahead of its arena admits an address mode: a guest IOMMU, and
/// VFIO out of no-IOMMU mode. The environment's effective mode is one the
/// rule refuses there, physical addresses. The start runs its arena, its
/// environment and its registration, and ends at the registration's own
/// check of the mode. Its release runs to its end as that of a start
/// refused at its registration does: the stop of the functions the
/// environment was allowed, the environment's finish and the arena's
/// release.
///
/// The case rejects a start that takes its read ahead of the arena for the
/// registration's check of the effective mode: it would register under an
/// address mode the rule refuses.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_posture_the_start_s_first_read_admits_is_still_held_to_the_registration_s_rule() {
    let process = Process::new();
    // A guest IOMMU and VFIO out of no-IOMMU mode, which admit VA, under an environment that chose PA.
    process
        .stages
        .fake
        .observe(IovaMode::Pa, Some(true), Some(false));
    // The script fails no stage: the refusal is the registration's own.
    let mode = StartError::Registration(refused(RegistrationStep::Mode));
    refused_start(process, Stage::Registration, None, None, mode);
}

/// The registration reads the host's posture itself: what the start read
/// ahead of its arena is not what its registration is held to. A start on
/// the IOMMU posture passes its first read. Inside its arena's stage, so
/// behind that read, the scripted DMA port changes one reading and keeps
/// virtual addresses: VFIO turns to no-IOMMU mode in one start, and the
/// IOMMU class becomes unreadable in the other. Each start ends at the
/// registration's own check of the mode, behind its arena and its
/// environment, and releases as a start refused at its registration does.
///
/// The case rejects a registration that is handed the start's first
/// reading in place of its own read: that start registers under a posture
/// the rule refuses.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_posture_that_changes_behind_the_start_s_first_read_is_refused_at_the_registration() {
    let changed = [(Some(true), Some(true)), (None, Some(false))];
    for (guest_iommu, vfio_no_iommu) in changed {
        let mut process = Process::new();
        let port = process.stages.fake.clone();
        process.stages.inside_arena = Some(Box::new(move || {
            port.observe(IovaMode::Va, guest_iommu, vfio_no_iommu);
        }));
        // The script fails no stage: the refusal is the registration's own.
        let mode = StartError::Registration(refused(RegistrationStep::Mode));
        refused_start(process, Stage::Registration, None, None, mode);
    }
}

/// The start reads the host's posture behind its earlier checks alone. On
/// a host whose posture the start's policy forbids, an unreadable core
/// and an invalid arena configuration each end the start with their own
/// error, and so does a second start in a process whose one environment
/// an earlier start spent: none of the three reads as the posture's
/// refusal, none calls a stage, and none reads the posture at all. The
/// start between them, which the IOMMU posture admits, reads it once.
///
/// The case rejects a start that decides on the posture ahead of its
/// reservation, of its core's read or of its configuration's validation:
/// on this host each of the three starts would then end with the
/// posture's refusal. It rejects a start that reads the posture ahead of
/// one of the three and decides in its place: the count of the reads then
/// rises at a start that is to make none.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_forbidden_posture_is_read_behind_the_reservation_the_core_and_the_configuration() {
    let mut process = Process::new();
    process.stages.fake.physical();
    let (coreless, log) = process.served(None, Some(Plant::Coreless));
    assert_eq!(coreless.body, Err(StartError::Core));
    assert_eq!(log, [], "an unreadable core calls no stage");
    let read = |process: &Process| process.stages.observations;
    assert_eq!(read(&process), 0, "an unreadable core reads no posture");
    let mut invalid = config();
    invalid.arena.pools = &[];
    let (unconfigured, log) = process.start(None, None, &invalid, |dataplane, _| {
        (Returned::Transport(dataplane.transport), ())
    });
    let no_pools = StartError::Config(BufferConfigError::NoPools);
    assert_eq!(unconfigured.body, Err(no_pools));
    assert_eq!(log, [], "an invalid configuration calls no stage");
    assert_eq!(read(&process), 0, "an invalid configuration reads none");
    // A start under the IOMMU posture spends the process's one environment, and the port then stands in the forbidden posture again.
    process
        .stages
        .fake
        .observe(IovaMode::Va, Some(true), Some(false));
    let (served, _) = process.served(None, None);
    served.body.expect("the IOMMU posture is admitted");
    released(served.release);
    assert_eq!(read(&process), 1, "the admitted start read it once");
    process.stages.fake.physical();
    let (second, log) = process.served(None, None);
    assert_eq!(second.body, Err(StartError::Second));
    assert_eq!(log, [], "a second start calls no stage");
    assert_eq!(read(&process), 1, "a second start reads no posture");
}

/// Each refused release stage ends the release there with the stage, its
/// cause and the stages that ran ahead of it; no stage behind it is called
/// and the arena makes no unmap call, so nothing the coordinator calls
/// releases what that stage and the later ones would. The held arena stays
/// mapped: the call leaks it with its platform, so the heap platform, whose
/// drop frees its ranges, keeps the arena's range live. An
/// unproven stop and an expired watchdog
/// each asked the supervisor once; the watchdog's expiry holds ahead of the
/// caller's stop, of the port's stop, of each pool's release, of the undo,
/// of the port's close, of the caller's detach and of the environment's
/// finish alike. The watchdog is armed on every row ahead of the burst's
/// hand-back, which reads one armed at its own call, as each stop behind it
/// does. On the row whose watchdog cannot start each stop reads none, and
/// the release, its stops made with no watch, is held at the undo. A
/// deadline the clock reaches ahead of a stage the coordinator gates, each
/// of those but the undo and the finish, while the watchdog's worker is
/// still in its wait and has published no expiry, holds the release there
/// too: the coordinator's check reads the clock, and the stage does not
/// begin.
/// A start that made no pool has no pool's gate behind its port's stop:
/// where its port's map refused and the deadline passes inside that stop,
/// the undo is called and refuses with the watchdog's step as the
/// registration's cause.
/// Each refused pool reports its refused dequeue count and outstanding
/// object count.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_refused_release_stage_ends_the_release_there() {
    let undo = |step, code| {
        Cause::Registration(RegistrationError {
            step,
            code,
            page: None,
            retained: true,
        })
    };
    let pool = |refused, outstanding| Cause::Pool {
        report: super::OpsReport {
            refused,
            ..Default::default()
        },
        outstanding,
    };
    let blocked = Cause::ReleaseBlocked {
        held: PoolKind::ALL.map(|kind| (kind, 0)),
        served: PoolKind::ALL.map(|kind| (kind, kind == PoolKind::PacketHeader)),
        registrations: 0,
    };
    let unregister = RegistrationStep::SpdkUnregister;
    let rows = [
        (
            Plant::Refuse(ReleaseStage::CallerStop),
            ReleaseStage::CallerStop,
            Cause::Caller(Refused),
            0,
        ),
        (
            Plant::ForeignProof,
            ReleaseStage::CallerStop,
            Cause::Registration(refused(RegistrationStep::DeviceStop)),
            0,
        ),
        (
            Plant::Refuse(ReleaseStage::PortStop),
            ReleaseStage::PortStop,
            Cause::Unproven,
            1,
        ),
        (
            Plant::Refuse(ReleaseStage::ReceivePool),
            ReleaseStage::ReceivePool,
            pool(1, 2),
            0,
        ),
        (
            Plant::Refuse(ReleaseStage::HeaderPool),
            ReleaseStage::HeaderPool,
            pool(2, 1),
            0,
        ),
        (
            Plant::Refuse(ReleaseStage::PayloadPool),
            ReleaseStage::PayloadPool,
            pool(3, 4),
            0,
        ),
        (
            Plant::Refuse(ReleaseStage::Undo),
            ReleaseStage::Undo,
            undo(unregister, Some(libc::EIO)),
            0,
        ),
        (
            Plant::Expire(ReleaseStage::Undo),
            ReleaseStage::Undo,
            undo(RegistrationStep::Watchdog, None),
            1,
        ),
        (
            Plant::Refuse(ReleaseStage::PortClose),
            ReleaseStage::PortClose,
            Cause::Port(PortError::State),
            0,
        ),
        (
            Plant::Expire(ReleaseStage::PortClose),
            ReleaseStage::PortClose,
            Cause::Expired,
            1,
        ),
        (
            Plant::Refuse(ReleaseStage::CallerDetach),
            ReleaseStage::CallerDetach,
            Cause::Caller(Refused),
            0,
        ),
        (
            Plant::Expire(ReleaseStage::CallerDetach),
            ReleaseStage::CallerDetach,
            Cause::Expired,
            1,
        ),
        (
            Plant::Expire(ReleaseStage::EnvironmentFinish),
            ReleaseStage::EnvironmentFinish,
            Cause::Expired,
            1,
        ),
        (
            Plant::ExpireInFinish,
            ReleaseStage::EnvironmentFinish,
            Cause::Expired,
            1,
        ),
        // The clock reaches the deadline behind the stage before, with no expiry published: the coordinator's own check ahead of the stage reads the clock, and the stage does not begin.
        (
            Plant::Cross(ReleaseStage::PortClose),
            ReleaseStage::PortClose,
            Cause::Expired,
            1,
        ),
        (
            Plant::Cross(ReleaseStage::CallerDetach),
            ReleaseStage::CallerDetach,
            Cause::Expired,
            1,
        ),
        (Plant::KeptPool, ReleaseStage::ArenaRelease, blocked, 0),
        (
            Plant::UnprovenDrop,
            ReleaseStage::CallerStop,
            Cause::Caller(Refused),
            1,
        ),
    ];
    // The stages the coordinator gates ahead of the undo: the watchdog's expiry, and a clock that crossed with no expiry published, inside the stage before holds the release there, and the stage is not called.
    const GATED: [ReleaseStage; 5] = [
        ReleaseStage::CallerStop,
        ReleaseStage::PortStop,
        ReleaseStage::ReceivePool,
        ReleaseStage::HeaderPool,
        ReleaseStage::PayloadPool,
    ];
    let gated = GATED.into_iter().flat_map(|stage| {
        [Plant::Expire(stage), Plant::Cross(stage)].map(|plant| (plant, stage, Cause::Expired, 1))
    });
    for (plant, stage, cause, contained) in rows.into_iter().chain(gated) {
        let mut process = Process::new();
        let (ended, log) = process.served(None, Some(plant));
        ended.body.expect("the start reached its body");
        let at = DOWN.iter().position(|(down, _)| *down == stage).unwrap();
        let ran: Vec<_> = DOWN[..at].iter().map(|(down, _)| *down).collect();
        let called = downs(&log);
        assert_eq!(called[..at], ran, "{plant:?}");
        // The coordinator holds ahead of these stages itself, so their own call is not made; every other row's stage is called and refuses.
        let ahead = GATED
            .into_iter()
            .chain([ReleaseStage::PortClose, ReleaseStage::CallerDetach]);
        let ahead = ahead.flat_map(|stage| [Plant::Expire(stage), Plant::Cross(stage)]);
        let own = !ahead.into_iter().any(|held| held == plant);
        let expected: Vec<_> = ran.iter().copied().chain(own.then_some(stage)).collect();
        assert_eq!(
            called, expected,
            "{plant:?}: no stage behind {stage:?} is called"
        );
        assert_eq!(ended.release, Err(Held { stage, cause, ran }), "{plant:?}");
        assert_eq!(
            process.unmaps(),
            0,
            "{plant:?}: the arena makes no unmap call"
        );
        assert_eq!(
            process.mapped(),
            1,
            "{plant:?}: the held arena stays mapped"
        );
        assert_eq!(process.stages.armed, 1, "{plant:?}: one watchdog");
        // Each stop reads the watchdog's own state at its own call. On every row a deadline runs from the hand-back on, and a stop reads it expired in one place: where the coordinator's gate held the release ahead of the caller's stop or of the port's, the port is left running and stops as its drop stops it, behind the expiry and ahead of the release's final checkpoint.
        let stops = process.script.stops.borrow().clone();
        let first = Watched::Running;
        assert_eq!(
            stops.first(),
            Some(&(StopCall::Back, first)),
            "{plant:?}: the hand-back, the first stage"
        );
        let unstopped = [ReleaseStage::CallerStop, ReleaseStage::PortStop];
        let unstopped = unstopped.map(|stage| [Plant::Expire(stage), Plant::Cross(stage)]);
        let dropped = unstopped.as_flattened().contains(&plant);
        let (last, ahead) = stops.split_last().expect("the hand-back");
        let ahead = ahead.iter().chain((!dropped).then_some(last));
        assert!(
            ahead.into_iter().all(|(_, read)| *read == first),
            "{plant:?}: {stops:?}"
        );
        if dropped {
            let expired = (StopCall::Driver, Watched::Expired);
            assert_eq!(*last, expired, "{plant:?}: the drop's stop: {stops:?}");
        }
        assert_eq!(process.supervisor.requests(), contained, "{plant:?}");
        assert_eq!(
            process.stages.pci.command() & BUS_MASTER,
            0,
            "{plant:?}: a port the release did not stop stops as its drop stops it"
        );
    }

    // A start whose port's map refused attached its port and made no pool, so no pool's gate stands behind its port's stop. The deadline passes inside that stop, at the receive pool's place: the next stage that exists is the undo, which is called and refuses with the watchdog's step as the registration's cause, where a gate of the coordinator would hold the release as expired with no call.
    let mut process = Process::new();
    let plant = Plant::Expire(ReleaseStage::ReceivePool);
    let (ended, log) = process.served(Some(Stage::Map), Some(plant));
    assert_eq!(ended.body, Err(planted(Stage::Map)));
    let stopped = [ReleaseStage::CallerStop, ReleaseStage::PortStop];
    let retained = Held {
        stage: ReleaseStage::Undo,
        cause: Cause::Registration(RegistrationError {
            step: RegistrationStep::Watchdog,
            code: None,
            page: None,
            retained: true,
        }),
        ran: stopped.to_vec(),
    };
    assert_eq!(ended.release, Err(retained), "no pool");
    assert_eq!(
        downs(&log),
        [stopped[0], stopped[1], ReleaseStage::Undo],
        "no pool: the undo is called, and no stage behind it"
    );
    let stops = process.script.stops.borrow().clone();
    let began = (StopCall::Port, Watched::Running);
    assert!(
        stops.contains(&began) && stops.iter().all(|(_, read)| *read == Watched::Running),
        "no pool: each stop began inside the deadline: {stops:?}"
    );
    assert_eq!(
        process.stages.pci.command() & BUS_MASTER,
        0,
        "no pool: the port's stop cleared the function"
    );
    assert_eq!(process.supervisor.requests(), 1, "no pool: the watchdog");
    assert_eq!(process.unmaps(), 0, "no pool: no unmap call");
    assert_eq!(process.mapped(), 1, "no pool: the arena stays mapped");
    assert_eq!(process.stages.armed, 1, "no pool: one watchdog");
}

/// A teardown watchdog that is due from the release's begin holds the release
/// at its first gated stage, and that stage is not called. The scripted
/// clock reaches the deadline right behind the stamp by which the release
/// begins it, under one of two plants: with the expiry published by the
/// worker that the begin wakes, and with the worker left in its wait, so that nothing is
/// published and only a read of the clock finds the deadline.
///
/// A start whose registration refuses runs the port's stop stage alone,
/// ahead of its environment's finish. Under each plant its release is held
/// at the port's
/// stop as expired with no stage run, and the script is called for nothing
/// behind the refused registration: neither for the stop of the allowed
/// functions nor, for a start whose case claimed its network function, for
/// the claim's own. The scripted card's acts read as they stood where the
/// registration's stage was called, the supervisor was asked once, by the
/// watchdog, and the arena made no unmap call. One comparison holds those
/// six values: the release, the asks of the claim's stop, whether the stop
/// of the allowed functions was called, the card's acts, the askings and
/// the unmap calls. Beside them the function's bus mastering reads as the
/// probe left it, one watchdog was asked for and the arena stays mapped.
///
/// A start that reached its body and handed its transport back has its
/// hand-back made, which gives the release its port whatever the clock
/// reads, and is held at the caller's stop, the next stage, as expired,
/// with the hand-back alone as ran. Its row stands under the published
/// expiry alone: the gate ahead of the caller's stop is the one that the
/// table of refused stages holds under a crossed clock. The hold starts no
/// stage. The port,
/// which still runs, is dropped there, and its drop makes the driver's
/// stop and the function's reset under the expired watchdog, which asks no
/// second time: the card's acts behind the hold are the hand-back, the
/// driver's stop and the two writes of the reset, and the supervisor was
/// asked once.
///
/// The case rejects a release of a refused registration that begins its
/// watchdog's deadline and then its stop with no read of the deadline: the stop is
/// then called, and the release is held behind it, at the environment's
/// finish, where the case requires the hold at the port's stop with no
/// stage run. Under the crossed clock it rejects as well a release whose
/// gate reads the published expiry and not the clock: nothing is published
/// at that gate, so the stop is called and the release is held at the
/// finish in the same way.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn a_watchdog_due_at_its_arm_holds_the_release_at_its_first_gated_stage_with_no_stop_called() {
    let due = Some(Plant::DueAtArm);
    let expired = |stage, ran: &[ReleaseStage]| -> Release<Refused> {
        Err(Held {
            stage,
            cause: Cause::Expired,
            ran: ran.to_vec(),
        })
    };
    let six = "the release, the asks of the claim's stop, whether the stop of the allowed functions was called, the card's acts, the askings and the unmap calls";
    let plants = [Plant::DueAtArm, Plant::CrossAtArm];
    let rows = plants
        .into_iter()
        .flat_map(|plant| [(plant, false), (plant, true)]);
    for (plant, claim) in rows {
        let claimed = if claim { "a claim" } else { "no claim" };
        let row = format!("{plant:?} with {claimed}");
        let mut process = Process::new();
        if claim {
            Stages::<TestPlatform>::claim(&mut process.stages, &process.inventory)
                .expect("the scripted function is claimed");
        }
        // The card's acts as they stand where the registration's stage is called: the held release leaves them so.
        let at_registration = Rc::new(RefCell::new(None));
        let (card, seen) = (Rc::clone(&process.script.card), Rc::clone(&at_registration));
        *process.script.watch.borrow_mut() = Some(Box::new(move |step| {
            if step == Step::Up(Stage::Registration) {
                *seen.borrow_mut() = Some(card.acts());
            }
        }));
        let refused = Some(Stage::Registration);
        let (left, called, process) = left_behind_the_probe(process, refused, Some(plant));
        let stood = at_registration.take();
        let stood = stood.expect("the registration's stage was called");
        let script = &process.script;
        assert_eq!(
            (
                left.release,
                script.counted.clears(),
                script.allowed.get(),
                script.card.acts(),
                process.supervisor.requests(),
                process.unmaps(),
            ),
            (expired(ReleaseStage::PortStop, &[]), 0, false, stood, 1, 0),
            "{row}: {six}"
        );
        assert!(left.mastering, "{row}: the function as the probe left it");
        assert_eq!(called, [], "{row}: the script is called for no stop");
        assert_eq!(*script.stops.borrow(), [], "{row}: no stop");
        assert_eq!(process.stages.armed, 1, "{row}: one teardown watchdog");
        assert_eq!(process.mapped(), 1, "{row}: the arena stays mapped");
    }

    let mut process = Process::new();
    let (ended, log) = process.served(None, due);
    ended.body.expect("the start reached its body");
    let back = ReleaseStage::PortBack;
    let script = &process.script;
    // Behind the hold the port still runs and is dropped: its drop makes the driver's stop and the reset's two writes.
    let dropped = vec![
        Act::Release(back),
        Act::DriverStop,
        Act::Control(1),
        Act::Control(0),
    ];
    assert_eq!(
        (
            ended.release,
            script.counted.clears(),
            script.allowed.get(),
            script.card.acts(),
            process.supervisor.requests(),
            process.unmaps(),
        ),
        (
            expired(ReleaseStage::CallerStop, &[back]),
            0,
            false,
            dropped,
            1,
            0
        ),
        "a returned transport: {six}"
    );
    assert_eq!(downs(&log), [back], "the caller's stop is not called");
    assert_eq!(
        *script.stops.borrow(),
        [
            (StopCall::Back, Watched::Expired),
            (StopCall::Driver, Watched::Expired)
        ],
        "the hand-back and the drop's stop each read the expiry"
    );
    assert_eq!(process.stages.armed, 1, "one teardown watchdog");
    assert_eq!(process.mapped(), 1, "the arena stays mapped");
}

/// A served start under `plant` whose release is required held at the
/// port's close with the driver's status as the port's cause: each stage
/// ahead of the port's close ran and is reported so, the port's close is
/// called and is not among them, no stage behind it is called, the arena
/// makes no unmap call and stays mapped, one teardown watchdog is armed,
/// and nothing asks for containment: the port's stop was proven, which
/// the function's clear bus mastering shows beside the stop's place among
/// the stages that ran, and the teardown's deadline has not passed.
fn held_at_the_failed_close(plant: Option<Plant>) {
    let mut process = Process::new();
    let (ended, log) = process.served(None, plant);
    ended.body.expect("the start reached its body");
    let stage = ReleaseStage::PortClose;
    let at = DOWN.iter().position(|(down, _)| *down == stage).unwrap();
    let ran: Vec<_> = DOWN[..at].iter().map(|(down, _)| *down).collect();
    let held = match ended.release {
        Err(held) => held,
        Ok(report) => {
            let stages = report.stages;
            assert!(
                stages.contains(&stage),
                "a complete release closed the port"
            );
            panic!("the release names the port's close among the stages that ran: {stages:?}")
        }
    };
    let called: Vec<_> = ran.iter().copied().chain([stage]).collect();
    let cause = Cause::Port(PortError::Native("close", CLOSE_STATUS));
    assert_eq!(held, Held { stage, cause, ran });
    assert_eq!(downs(&log), called, "no stage behind the close is called");
    assert_eq!(process.unmaps(), 0, "the arena makes no unmap call");
    assert_eq!(process.mapped(), 1, "the held arena stays mapped");
    assert_eq!(process.stages.armed, 1, "one teardown watchdog is armed");
    let mastering = process.stages.pci.command() & BUS_MASTER;
    assert_eq!(mastering, 0, "the port's stop cleared bus mastering");
    let asked = process.supervisor.requests();
    assert_eq!(asked, 0, "a proven stop, and the deadline has not passed");
}

/// Record `port-close-returns-the-drivers-failure`: a start whose port's
/// driver fails its close ends with the release held at the port's close,
/// with the driver's status as the port's cause. The caller's detach and
/// every later stage are not called, so the caller keeps what its detach
/// gives up, and the port's close is not among the stages the release
/// reports as ran.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_port_whose_driver_fails_its_close_holds_the_release_at_the_port_s_close() {
    held_at_the_failed_close(Some(Plant::FailedClose));
}

/// The control of `port-close-returns-the-drivers-failure`: over a driver
/// whose close returns zero the release runs to its end, and the same
/// check fails at its read of the release's outcome, which names the
/// port's close among the stages that ran. A close that drops its driver's
/// status gives a failed close that outcome as well.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "the release names the port's close among the stages that ran")]
fn negative_control_a_driver_whose_close_returns_zero_fails_the_hold_at_the_port_s_close() {
    held_at_the_failed_close(None);
}

/// The native stages' close stage returns what the port's close returns:
/// the release reads the port's close through it on a device. Over a
/// stopped, detached port whose scripted driver fails its close, the stage
/// hands back the native error of the step `close` with the status, and
/// over a driver whose close returns zero it returns `Ok`. The stage makes
/// the port's close and no other call, so no environment starts and no
/// device is reached.
///
/// The case rejects a native stage that drops the port's refusal and
/// returns `Ok`, over which a release on a device records a failed close
/// as a stage that ran.
#[test]
fn the_native_close_stage_returns_what_the_port_s_close_returns() {
    let (env, arena) = (Environment::detached(), new_arena());
    let dir = Dir::new(0x0402, None);
    let closed = |status: i32| {
        let registration = ready(&env, &arena);
        let function = Function::file_backed(&dir.0).unwrap();
        let supervisor = Arc::new(Recorder::new());
        let port = EnaPort::detached(function, None, registration.id(), true, supervisor)
            .driver_close(move || status);
        let undone = registration.unregister(&watchdog()).unwrap();
        let closed = Stages::<TestPlatform>::close_port(&mut Native::default(), port, &undone);
        closed.map_err(|refused| refused.error())
    };
    let refused = PortError::Native("close", CLOSE_STATUS);
    assert_eq!(closed(CLOSE_STATUS), Err(refused));
    assert_eq!(closed(0), Ok(()));
}

/// A watched release stage that refuses behind the teardown's deadline is
/// contained, and the held outcome keeps the stage and its own cause. For
/// the caller's stop, the port's stop, the receive pool's release, the
/// undo, the port's close, the caller's detach and the environment's
/// finish, the scripted clock reaches the deadline inside the stage's
/// call, behind its refusal, with the watchdog's worker left in its wait:
/// only a read of the clock at the stage's return finds the deadline, and
/// the watchdog asks the supervisor to contain once before the release
/// returns. The port's stop, which fails in that release, has asked it
/// once by then, on the calling thread, so that release asks twice.
/// The control, the same refusal with the deadline's time left, holds at
/// the same stage with the same cause, and nothing but the port whose stop
/// failed asks for containment.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_watched_release_stage_that_refuses_behind_its_deadline_is_contained_with_its_own_cause() {
    let finish = ReleaseStage::EnvironmentFinish;
    let cause = |stage: ReleaseStage| match stage {
        ReleaseStage::CallerStop => Cause::Caller(Refused),
        ReleaseStage::PortStop => Cause::Unproven,
        ReleaseStage::ReceivePool => Cause::Pool {
            report: super::OpsReport {
                refused: 1,
                ..Default::default()
            },
            outstanding: 2,
        },
        ReleaseStage::Undo => Cause::Registration(RegistrationError {
            step: RegistrationStep::SpdkUnregister,
            code: Some(libc::EIO),
            page: None,
            retained: true,
        }),
        ReleaseStage::PortClose => Cause::Port(PortError::State),
        ReleaseStage::CallerDetach => Cause::Caller(Refused),
        _ => Cause::Registered(1),
    };
    let stages = [
        ReleaseStage::CallerStop,
        ReleaseStage::PortStop,
        ReleaseStage::ReceivePool,
        ReleaseStage::Undo,
        ReleaseStage::PortClose,
        ReleaseStage::CallerDetach,
        finish,
    ];
    for stage in stages {
        // The environment's finish refuses a registration its failed stage kept, so that start's release runs the stop of the functions the probe enabled and no other stage ahead of it.
        let (inside, ran) = match stage == finish {
            true => (Plant::RetainedRegistration, vec![ReleaseStage::PortStop]),
            false => {
                let at = DOWN.iter().position(|(down, _)| *down == stage).unwrap();
                let ran = DOWN[..at].iter().map(|(down, _)| *down).collect();
                (Plant::Refuse(stage), ran)
            }
        };
        for (plant, contained) in [(inside, 0), (Plant::Late(stage), 1)] {
            let mut process = Process::new();
            let (ended, _) = process.served(None, Some(plant));
            assert_eq!(ended.body.is_ok(), stage != finish, "{plant:?}");
            let held = Held {
                stage,
                cause: cause(stage),
                ran: ran.clone(),
            };
            assert_eq!(ended.release, Err(held), "{plant:?}: its own cause");
            assert_eq!(process.stages.armed, 1, "{plant:?}: one watchdog");
            // The port's stop that fails in the release asks on the calling thread, whatever the deadline.
            let unproven = u32::from(stage == ReleaseStage::PortStop);
            assert_eq!(
                process.supervisor.requests(),
                unproven + contained,
                "{plant:?}: the watchdog asks behind the deadline alone"
            );
            assert_eq!(process.unmaps(), 0, "{plant:?}: no unmap call");
            assert_eq!(process.mapped(), 1, "{plant:?}: the arena stays mapped");
        }
    }
}

/// The release of a start that made no registration reads its teardown's
/// deadline where its one stage refuses. The registration refuses, so the
/// release is the port's stop stage alone, under its own watchdog. The stop
/// of the allowed functions fails, and the scripted clock reaches the
/// deadline inside that stop, behind its failure, with the watchdog's
/// worker left in its wait: no expiry is published, and only a read of the
/// clock at the stage's return finds the deadline. The release is held at
/// the port's stop as unproven with no stage run, the stop's own cause and
/// not the deadline's. The supervisor is asked once, which only the
/// watchdog can have done, since a failed stop of the functions asks
/// nothing. The script is called for no stage behind the stop, so the
/// environment is not finished, and the arena makes no unmap call and
/// stays mapped.
///
/// The case rejects a release that returns that stage's refusal with no
/// final checkpoint of its watchdog: the watchdog then drops with no read
/// of the clock, and nothing asks.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_failed_stop_of_a_start_with_no_registration_is_contained_behind_its_deadline() {
    let stop = ReleaseStage::PortStop;
    let mut process = Process::new();
    let refused = Some(Stage::Registration);
    let (ended, log) = process.served(refused, Some(Plant::Late(stop)));
    assert_eq!(ended.body.err(), refused.map(planted));
    let held = Held {
        stage: stop,
        cause: Cause::Unproven,
        ran: Vec::new(),
    };
    assert_eq!(ended.release, Err(held), "the stop's own cause");
    let asked = process.supervisor.requests();
    assert_eq!(asked, 1, "the watchdog asked once, behind the deadline");
    assert_eq!(downs(&log), [stop], "no finish behind the failed stop");
    assert_eq!(process.unmaps(), 0, "no unmap call");
    assert_eq!(process.mapped(), 1, "the arena stays mapped");
    assert_eq!(process.stages.armed, 1, "one teardown watchdog");
}

/// A start reserves the worker of its teardown watchdog ahead of its first
/// stage, so ahead of the environment's probe, and a reservation that is
/// refused refuses the start there: the start ends with the watchdog's
/// refusal and a release of no stage, the script is called for no stage,
/// up or down, the arena maps nothing, the scripted card takes no act, the
/// function's command register reads as the fixture made it, the
/// supervisor is asked nothing, and the process's one environment is given
/// back, so a later start is admitted.
///
/// The case rejects a start that asks for its watchdog only where its
/// release begins: the environment is then probed and the port attached
/// ahead of the refusal, and the thread, its name and its shared state are
/// allocated while the device may write. Its second start holds its own
/// lock, under which a start lays the mark of the boot: no mark stands
/// behind the refusal, and a control of the same process, whose worker is
/// reserved and whose release holds, leaves one. That rejects a start that
/// lays its mark ahead of the reservation, which no release would lift.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_reservation_of_the_watchdog_refuses_the_start_ahead_of_the_probe() {
    let mut process = Process::new();
    let (ended, log) = process.served(None, Some(Plant::NoWatchdog));
    assert_eq!(ups(&log), [], "no stage is called ahead of the refusal");
    assert_eq!(downs(&log), [], "no release stage is called");
    let refused = StartError::Watchdog(std::io::ErrorKind::WouldBlock);
    assert_eq!(ended.body.err(), Some(refused), "the watchdog's refusal");
    assert_eq!(ended.release, Ok(ReleaseReport::default()), "no stage ran");
    assert_eq!(process.stages.armed, 1, "one reservation was asked for");
    assert_eq!(process.script.card.acts(), [], "the card takes no act");
    let register = process.stages.pci.command();
    assert_eq!(register, PROBED, "the function as the fixture made it");
    assert_eq!(process.supervisor.requests(), 0, "nothing is asked");
    assert_eq!(process.mapped(), 0, "the arena maps nothing");
    assert!(!process.latched(), "the reservation is given back");

    // A start whose own lock would lay the mark of the boot: the refused reservation stands ahead of the lay, and no release would lift a mark that a start laid ahead of that refusal.
    let _live = crate::bind::fixture::Live::enter();
    let state = boot_mark::State::new();
    let mut process = state.process();
    let (ended, log) = process.served(None, Some(Plant::NoWatchdog));
    assert_eq!((ups(&log), downs(&log)), (vec![], vec![]), "no stage");
    let refused = StartError::Watchdog(std::io::ErrorKind::WouldBlock);
    assert_eq!(ended.body.err(), Some(refused), "the watchdog's refusal");
    assert_eq!(state.mark(), None, "no mark is laid");
    assert!(!process.latched(), "the reservation is given back");
    // The control: a start of the same process whose worker is reserved lays the mark, and a release that holds at its arena leaves it standing.
    let (ended, _) = process.served(None, Some(Plant::Unmappable));
    assert!(ended.release.is_err(), "the control's release holds");
    assert_eq!(state.mark(), boot_mark::laid(), "the control laid its mark");
}

/// A failed start whose release is refused returns both: the stage's error
/// and the held outcome. A registration whose cleanup failed keeps its hold
/// and the environment's count, so the environment refuses to finish; a
/// start whose watchdog's worker cannot start is refused at its
/// reservation, ahead of the registration the script would refuse, with no
/// stage called, no stop made and no release held; a failed attach of
/// the caller's stage and of the port each hold where a later stage of
/// their release refuses; a port that holds no lease fails the start at the
/// first pool and has no stop proof to give. Each start that attached
/// no port ran the port's stop stage ahead of its hold, in a port's stop's
/// place, under the release's watchdog. None
/// unmaps the arena or asks for containment.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_failed_start_whose_release_is_refused_returns_its_error_and_the_held_outcome() {
    let finish = ReleaseStage::EnvironmentFinish;
    let port = ReleaseStage::PortStop;
    let mut process = Process::new();
    let (ended, log) = process.served(None, Some(Plant::RetainedRegistration));
    let retained = |step| RegistrationError {
        step,
        code: Some(libc::EIO),
        page: None,
        retained: true,
    };
    let unregistered = StartError::Registration(retained(RegistrationStep::SpdkRegister));
    assert_eq!(ended.body, Err(unregistered));
    let held = |stage, cause, ran: &[ReleaseStage]| Held {
        stage,
        cause,
        ran: ran.to_vec(),
    };
    assert_eq!(
        ended.release,
        Err(held(finish, Cause::Registered(1), &[port]))
    );
    assert_eq!(downs(&log), [port, finish]);
    assert_eq!(
        process.unmaps(),
        0,
        "the registered arena makes no unmap call"
    );
    assert_eq!(process.supervisor.requests(), 0);

    // The reservation stands ahead of the registration that the script would refuse: the start ends at the watchdog's refusal, and no release is held, since no stage ran.
    let mut process = Process::new();
    let (ended, log) = process.served(Some(Stage::Registration), Some(Plant::NoWatchdog));
    let unwatched = StartError::Watchdog(std::io::ErrorKind::WouldBlock);
    assert_eq!(ended.body, Err(unwatched));
    assert_eq!(ended.release, Ok(ReleaseReport::default()), "no stage ran");
    assert_eq!(
        (ups(&log), downs(&log)),
        (vec![], vec![]),
        "no stage is called without the watchdog's worker"
    );
    assert_eq!(process.stages.armed, 1, "the reservation is tried once");
    assert_eq!(
        *process.script.stops.borrow(),
        [],
        "no stop is made with no watch"
    );
    assert_eq!(process.unmaps(), 0);
    assert_eq!(process.supervisor.requests(), 0);

    let (stop, undo, detach) = (
        ReleaseStage::CallerStop,
        ReleaseStage::Undo,
        ReleaseStage::CallerDetach,
    );
    let mut process = Process::new();
    let (ended, log) = process.served(Some(Stage::CallerAttach), Some(Plant::Refuse(undo)));
    assert_eq!(ended.body, Err(planted(Stage::CallerAttach)));
    let kept = Cause::Registration(retained(RegistrationStep::SpdkUnregister));
    assert_eq!(ended.release, Err(held(undo, kept, &[port])));
    assert_eq!(
        downs(&log),
        [port, undo],
        "a stage that attached nothing is not stopped"
    );
    assert_eq!(process.unmaps(), 0);
    assert_eq!(process.supervisor.requests(), 0);

    let mut process = Process::new();
    let (ended, log) = process.served(Some(Stage::PortAttach), Some(Plant::Refuse(detach)));
    assert_eq!(ended.body, Err(planted(Stage::PortAttach)));
    let refused = Cause::Caller(Refused);
    assert_eq!(
        ended.release,
        Err(held(detach, refused, &[stop, port, undo]))
    );
    assert_eq!(downs(&log), [stop, port, undo, detach]);
    assert_eq!(process.unmaps(), 0);
    assert_eq!(process.supervisor.requests(), 0);

    // A port without a lease serves no pool and has no stop proof to give.
    let mut process = Process::new();
    let (ended, log) = process.served(None, Some(Plant::Unleased));
    let unleased = StartError::HeaderPool(MempoolError::Device);
    assert_eq!(ended.body, Err(unleased));
    assert_eq!(ended.release, Err(held(port, Cause::Unproven, &[stop])));
    assert_eq!(downs(&log), [stop, port]);
    assert_eq!(process.unmaps(), 0);
    assert_eq!(process.supervisor.requests(), 0);

    // The device mismatch blocks the header pool's release even with zero outstanding objects.
    let mut process = Process::new();
    let (ended, log) = process.served(None, Some(Plant::ForeignPool));
    assert_eq!(ended.body, Err(StartError::Burst(BurstError::Port)));
    let (receive, header) = (ReleaseStage::ReceivePool, ReleaseStage::HeaderPool);
    let foreign = Cause::Pool {
        report: super::OpsReport::default(),
        outstanding: 0,
    };
    let ran = [stop, port, receive];
    assert_eq!(ended.release, Err(held(header, foreign, &ran)));
    assert_eq!(downs(&log), [stop, port, receive, header]);
    assert_eq!(process.unmaps(), 0);
    assert_eq!(process.supervisor.requests(), 0);

    // Failure at `Stage::Map` precedes pool acquisition, so the foreign port proof reaches the registration. The registration rejects the proof ahead of the undo, under the release's one watchdog.
    let mut process = Process::new();
    let (ended, log) = process.served(Some(Stage::Map), Some(Plant::ForeignStop));
    assert_eq!(ended.body, Err(planted(Stage::Map)));
    let foreign = Cause::Registration(RegistrationError {
        step: RegistrationStep::DeviceStop,
        code: None,
        page: None,
        retained: false,
    });
    assert_eq!(ended.release, Err(held(undo, foreign, &[stop, port])));
    assert_eq!(downs(&log), [stop, port]);
    assert_eq!(process.stages.armed, 1, "one teardown watchdog");
    // The stage gave a foreign proof with no stop of the port. The port was never given a receive pool, since its start was not reached, so its drop stops nothing: the function keeps its bus mastering as the probe left it.
    assert_eq!(
        process.watched_stops(),
        [StopCall::Caller, StopCall::Port],
        "each stop reads at its own call a watchdog whose deadline runs"
    );
    let mastering = process.stages.pci.command() & BUS_MASTER;
    assert_ne!(
        mastering, 0,
        "the drop of a port that was never given a receive pool stops nothing"
    );
    assert_eq!(process.unmaps(), 0);
    assert_eq!(process.supervisor.requests(), 0);
}

/// A port's drop stops it where the port was given a receive pool, whether it started or not, and stops nothing where it was given none. Each start claims its function and is refused with its port attached, and the scripted clock reaches the teardown's deadline right behind the stamp of the release's begin, with the worker left in its wait: the release admits no stop, is held at the caller's stop as expired with nothing as ran, and drops the port it still holds. A start refused at the registration's verify, and one refused at its port's start ahead of the receive pool's mark, drop a port with no receive pool: the card takes no act, and the function's bus mastering reads as the probe left it. A start whose port's start fails behind the pool's mark, as a queue's setup or the device's start that fails behind the installed pointer does, drops a port that holds its receive pool and never started: that drop stops the port, so the card takes the driver's stop and the two writes of the reset, and bus mastering reads off. In each row the supervisor was asked once, by the watchdog, and the reading of the start answers in reach with the function's stop not asked: neither drop shows that reading a reset.
///
/// The case rejects a drop that stops a port only once it has started, under which the third row's card takes no act and the function stays as the probe left it behind a driver that holds its queues. It rejects as well a reading that takes the drop of a port with a receive pool for a shown reset.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_port_that_was_given_a_receive_pool_and_never_started_stops_at_its_drop() {
    use crate::native::in_reach;
    let stopped = vec![Act::DriverStop, Act::Control(1), Act::Control(0)];
    // The stage that refuses, whether its refusal stands behind the receive pool's mark, the card's acts behind the hold, and whether bus mastering reads on there.
    let rows = [
        (
            "refused at the verify",
            Stage::Verify,
            false,
            Vec::new(),
            true,
        ),
        (
            "refused at the port's start ahead of the pool's mark",
            Stage::PortStart,
            false,
            Vec::new(),
            true,
        ),
        (
            "refused at the port's start behind the pool's mark",
            Stage::PortStart,
            true,
            stopped,
            false,
        ),
    ];
    for (row, stage, pooled, acts, mastering) in rows {
        let mut process = Process::new();
        Stages::<TestPlatform>::claim(&mut process.stages, &process.inventory)
            .expect("the scripted function is claimed");
        process.script.pooled.set(pooled);
        let (ended, log) = process.served(Some(stage), Some(Plant::CrossAtArm));
        let held = Held {
            stage: ReleaseStage::CallerStop,
            cause: Cause::Expired,
            ran: Vec::new(),
        };
        assert_eq!(ended.release, Err(held), "{row}: the hold of the start");
        assert_eq!(downs(&log), [], "{row}: the script is called for no stage");
        assert_eq!(process.script.card.acts(), acts, "{row}: the card's acts");
        let on = process.stages.pci.command() & BUS_MASTER != 0;
        assert_eq!(on, mastering, "{row}: whether bus mastering reads on");
        assert_eq!(
            process.supervisor.requests(),
            1,
            "{row}: the watchdog asked"
        );
        let asked = Cell::new(false);
        let reach = in_reach(
            ended.body.as_ref().err(),
            Some(&ended.release),
            false,
            || {
                asked.set(true);
                Stages::<TestPlatform>::stop_function(&mut process.stages)
            },
        );
        assert_eq!(
            (reach, asked.get()),
            (true, false),
            "{row}: in reach, with the function's stop not asked"
        );
    }
}

/// A mapping the kernel keeps holds the release at the arena, whose stage
/// it is: on a stop, behind every other stage; on a start whose arena stage
/// failed and whose rollback the kernel refused, with nothing run; and on a
/// start whose environment stage refused its configuration and whose arena
/// the kernel then would not unmap. A start that returns beside a mapping
/// it kept and holds its reservation still keeps the reservation: the
/// process stays latched, and a later start is refused as a second one
/// and calls no stage.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_mapping_the_kernel_keeps_holds_the_release_at_the_arena() {
    let arena = ReleaseStage::ArenaRelease;
    let kept = |process: &Process| {
        let memory = process.memory.as_ref().expect("a start ran");
        let &[(base, len)] = memory.mapped().as_slice() else {
            panic!("the start maps one range");
        };
        assert_eq!(memory.ranges(Op::Unmap), [(base, len)]);
        RetainedMapping {
            region: Region::Buffers,
            base,
            len,
            code: KEPT,
        }
    };
    let mut process = Process::new();
    let (ended, log) = process.served(None, Some(Plant::Unmappable));
    ended.body.expect("the start reached its body");
    let down = DOWN.map(|(stage, _)| stage);
    let held = Held {
        stage: arena,
        cause: Cause::Mapping(kept(&process)),
        ran: down[..11].to_vec(),
    };
    assert_eq!(ended.release, Err(held));
    assert_eq!(downs(&log), down);
    assert_eq!(process.supervisor.requests(), 0);

    let mut process = Process::new();
    let (ended, log) = process.served(Some(Stage::Arena), Some(Plant::KeptMapping));
    let rolled = kept(&process);
    let failure = ArenaFailure {
        error: InitError::Os {
            phase: InitPhase::Populate,
            region: Region::Buffers,
            code: OsCode(libc::EIO),
        },
        retained: Some(rolled),
    };
    assert_eq!(ended.body, Err(StartError::Arena(failure)));
    let held = Held {
        stage: arena,
        cause: Cause::Mapping(rolled),
        ran: Vec::new(),
    };
    assert_eq!(ended.release, Err(held));
    assert_eq!(log, [Step::Up(Stage::Arena)]);
    assert_eq!(process.supervisor.requests(), 0);
    let second = |process: &Process, what: &str| {
        assert!(process.latched(), "{what}: the reservation stays");
        let (later, log) = process.beside().served(None, None);
        assert_eq!(later.body, Err(StartError::Second), "{what}");
        assert_eq!(log, [], "{what}: a start beside the mapping calls no stage");
    };
    second(&process, "a rollback that kept its mapping");

    // The environment's stage refuses its configuration, which leaves the reservation in the start's slot, and the arena's release then keeps its mapping.
    let mut process = Process::new();
    let plant = Some(Plant::UnconfiguredUnmappable);
    let (ended, log) = process.served(Some(Stage::Environment), plant);
    let refused = StartError::Environment(EnvError::Config);
    assert_eq!(ended.body, Err(refused));
    let held = Held {
        stage: arena,
        cause: Cause::Mapping(kept(&process)),
        ran: Vec::new(),
    };
    assert_eq!(ended.release, Err(held));
    assert_eq!(ups(&log), UP[..2]);
    assert_eq!(downs(&log), [arena]);
    second(
        &process,
        "a refused configuration whose arena stayed mapped",
    );
}

/// A body that unwinds runs no release stage: the caller's stage gets
/// neither its stop nor its detach and the arena makes no unmap call. The
/// port stops as its drop stops it, which the function's cleared bus
/// mastering shows, and its proven stop asks for no containment.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_body_that_unwinds_runs_no_release_stage() {
    let mut process = Process::new();
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        process.start(None, None, &config(), |dataplane, _| {
            assert!(dataplane.pools.is_empty(), "the body unwinds");
            (Returned::Transport(dataplane.transport), ())
        })
    }));
    let Err(panic) = unwound else {
        panic!("the body's panic leaves the call");
    };
    // The payload is the body's own, so no stage ahead of the body raised it.
    let text = panic.downcast_ref::<&str>().copied();
    let text = text.or_else(|| panic.downcast_ref::<String>().map(String::as_str));
    assert_eq!(text, Some("the body unwinds"));
    let log = process.script.log.take();
    assert_eq!(ups(&log), UP);
    assert_eq!(downs(&log), []);
    assert_eq!(process.unmaps(), 0);
    assert_eq!(process.mapped(), 1, "the unwind leaves the arena mapped");
    assert_eq!(process.supervisor.requests(), 0);
    assert_eq!(
        process.stages.pci.command() & BUS_MASTER,
        0,
        "the dropped port cleared bus mastering"
    );
}

/// A DEADLINE THAT PASSED IS NOT TAKEN BACK BY AN UNWIND: a served start hands its transport back, its caller's stop gives its proof, and its port's stop stage is admitted inside the deadline. The scripted clock reaches the deadline inside that stage, with the worker left in its wait, so no expiry is published, and the stage then unwinds. The unwind drops the started port, which stops as its drop stops it and whose driver reads the deadline still running at its call, and then the frame that holds the release's watchdog, whose drop makes the final checkpoint: the supervisor is asked once, by the watchdog, behind the port's own stop, which proved itself and asked nothing. The stage's panic leaves the call, no stage behind the port's stop was called, nothing is unmapped and the arena stays mapped.
///
/// The case rejects a release whose watchdog drops behind an unwind with no read of its clock: the worker then finds the deadline ended, and nothing is asked. It rejects as well a checkpoint made ahead of the port's drop, under which the driver reads an expiry at its call.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_unwind_out_of_an_admitted_stop_reads_the_deadline_that_crossed_inside_it() {
    let mut process = Process::new();
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        process.served(None, Some(Plant::CrossedStopUnwinds))
    }));
    let Err(panic) = unwound else {
        panic!("the stage's panic leaves the call");
    };
    let text = panic.downcast_ref::<&str>().copied();
    let unwinds = "the scripted port's stop unwinds behind the deadline";
    assert_eq!(text, Some(unwinds), "the stage's own panic");
    let log = process.script.log.take();
    let ahead = [
        ReleaseStage::PortBack,
        ReleaseStage::CallerStop,
        ReleaseStage::PortStop,
    ];
    assert_eq!(downs(&log), ahead, "no stage behind the port's stop");
    assert_eq!(
        process.supervisor.requests(),
        1,
        "the watchdog asked once, at the unwind's checkpoint"
    );
    let stops = [
        StopCall::Back,
        StopCall::Caller,
        StopCall::Port,
        StopCall::Driver,
    ];
    assert_eq!(
        *process.script.stops.borrow(),
        stops.map(|stop| (stop, Watched::Running)),
        "each stop, the drop's among them, reads its deadline running: no expiry is published ahead of the port's drop"
    );
    assert_eq!(process.unmaps(), 0, "no unmap call");
    assert_eq!(process.mapped(), 1, "the unwind leaves the arena mapped");
    assert_eq!(
        process.stages.pci.command() & BUS_MASTER,
        0,
        "the dropped port cleared bus mastering"
    );
}

/// A caller's hook that unwinds behind the arena's stage leaves the arena
/// mapped, as a body's unwind does, and keeps the start's reservation: the
/// process stays latched, so its next start returns `Second`, reaches no
/// stage and maps no arena beside the one the unwind leaked.
#[test]
fn a_hook_that_unwinds_behind_the_arena_keeps_the_arena_mapped_and_the_process_latched() {
    let mut process = Process::new();
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        process.served(None, Some(Plant::HookUnwinds))
    }));
    let Err(panic) = unwound else {
        panic!("the hook's panic leaves the call");
    };
    let text = panic.downcast_ref::<&str>().copied();
    assert_eq!(text, Some("the hook behind the arena's stage unwinds"));
    let log = process.script.log.take();
    assert_eq!(ups(&log), [Stage::Arena]);
    assert_eq!(downs(&log), []);
    assert_eq!(process.unmaps(), 0);
    assert_eq!(process.mapped(), 1, "the unwind leaves the arena mapped");
    assert!(process.latched(), "the unwound start keeps its reservation");
    let (ended, log) = process.served(None, None);
    assert_eq!(ended.body.err(), Some(StartError::Second));
    assert_eq!(ended.release.map(|report| report.stages), Ok(Vec::new()));
    assert!(log.is_empty(), "the next start reaches no stage: {log:?}");
}

/// A caller's place ahead of the arena's release that unwinds leaves the
/// arena mapped and keeps the start's reservation, as the hook behind the
/// arena's stage does: every release stage but the arena's ran, the arena
/// makes no unmap call, the process stays latched, and its next start
/// returns `Second` and reaches no stage.
///
/// The case rejects a start that catches the unwind and goes on to the
/// arena's release.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_call_ahead_of_the_arena_s_release_that_unwinds_keeps_the_arena_mapped_and_the_process_latched()
{
    let mut process = Process::new();
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        process.served(None, Some(Plant::PlaceUnwinds))
    }));
    let Err(panic) = unwound else {
        panic!("the call's panic leaves the start");
    };
    let text = panic.downcast_ref::<&str>().copied();
    assert_eq!(text, Some("the call ahead of the arena's release unwinds"));
    let log = process.script.log.take();
    assert_eq!(ups(&log), UP);
    let ahead = DOWN.map(|(stage, _)| stage);
    let ahead = &ahead[..ahead.len() - 1];
    assert_eq!(downs(&log), ahead, "every release stage but the arena's");
    assert_eq!(process.unmaps(), 0);
    assert_eq!(process.mapped(), 1, "the unwind leaves the arena mapped");
    assert!(process.latched(), "the unwound start keeps its reservation");
    let (ended, log) = process.served(None, None);
    assert_eq!(ended.body.err(), Some(StartError::Second));
    assert_eq!(ended.release.map(|report| report.stages), Ok(Vec::new()));
    assert!(log.is_empty(), "the next start reaches no stage: {log:?}");
}

/// The scripted receive stage uses the mock its view stage cached only
/// over the arena that mock was made over: handed a view of another arena,
/// as a caller of the stages outside the coordinator's order could hand
/// it, it refuses ahead of any use of the mock.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_receive_stage_refuses_a_mock_made_over_another_arena() {
    let arena = || {
        let validated = config().arena.validate().unwrap();
        let (platform, mut budget) = (TestPlatform::heap(4096), EngineBudget::unlimited());
        // Leaked with everything made over it: nothing below is dropped behind the refusal.
        &*Box::leak(Box::new(
            BufferArena::initialize(&validated, platform, &mut budget).unwrap(),
        ))
    };
    let (first, second) = (arena(), arena());
    let mut process = Process::new();
    let reserve = config().reserve;
    std::mem::forget(process.stages.view(first, reserve).unwrap());
    let view = PacketPool::new(second, PoolKind::PacketReceive, reserve).unwrap();
    let view = &*Box::leak(Box::new(view));
    let env = &*Box::leak(Box::new(Environment::detached()));
    let mut registration = register(env, second, &Fake::iommu(), config().dma).unwrap();
    let lease = registration.device_attached();
    let mut budget = EngineBudget::unlimited();
    let refused = catch_unwind(AssertUnwindSafe(|| {
        let stages = &mut process.stages;
        let pool = stages.receive_pool(view, &registration, &lease, &mut budget);
        std::mem::forget(pool);
    }));
    std::mem::forget((registration, lease));
    let Err(panic) = refused else {
        panic!("the receive stage took a mock made over another arena");
    };
    let text = panic.downcast_ref::<&str>().copied();
    assert_eq!(text, Some("the view stage's mock serves this view's arena"));
}

/// The words `stage` unwinds with over a leaked arena that has one buffer of `kind` out, which the case holds as its premise ahead of the stage's call. A stage that returns fails the case here.
fn unwound_with_a_buffer_out(
    kind: PoolKind,
    stage: impl FnOnce(&mut Scripted, &'static BufferArena<TestPlatform>),
) -> String {
    let arena = mock::arena();
    let mut process = Process::new();
    // Forgetting the handle keeps one buffer checked out for the leaked arena's lifetime.
    std::mem::forget(arena.acquire(kind).unwrap());
    let free = arena.pools().pool(kind).free_count();
    assert_eq!(free, mock::COUNT - 1, "premise: one {kind:?} buffer is out");
    let refused = catch_unwind(AssertUnwindSafe(|| stage(&mut process.stages, arena)));
    let Err(panic) = refused else {
        panic!("the stage made its mock over {kind:?} with a buffer out");
    };
    let formatted = panic.downcast_ref::<String>().cloned();
    let literal = panic.downcast_ref::<&str>().map(|text| (*text).to_owned());
    formatted.or(literal).expect("a panic with words")
}

/// The scripted view stage refuses to make its mock while a receive buffer is out, in its own words: a handle that is out can reference bytes the mock writes. The case rejects a view stage without its own assertion, which makes the mock and returns its view.
#[test]
fn the_view_stage_refuses_its_mock_with_a_receive_buffer_out() {
    let words = unwound_with_a_buffer_out(PoolKind::PacketReceive, |stages, arena| {
        std::mem::forget(stages.view(arena, config().reserve));
    });
    let own = "View: every buffer of PacketReceive is free";
    assert!(words.contains(own), "the view stage's refusal: {words}");
}

/// The scripted header stage refuses to make its mock while a header buffer is out, in its own words. The case rejects a header stage without its own assertion, which unwinds later, at the fixture's served claim, in that claim's words.
#[test]
fn the_header_stage_refuses_its_mock_with_a_header_buffer_out() {
    let words = unwound_with_a_buffer_out(PoolKind::PacketHeader, |stages, arena| {
        let env = &*Box::leak(Box::new(Environment::detached()));
        // The leaked `registration` and `lease` survive the stage's unwind.
        let registration = register(env, arena, &Fake::iommu(), config().dma).unwrap();
        let registration = Box::leak(Box::new(registration));
        let lease = &*Box::leak(Box::new(registration.device_attached()));
        let mut budget = EngineBudget::unlimited();
        std::mem::forget(stages.header_pool(arena, registration, lease, &mut budget));
    });
    let own = "HeaderPool: every buffer of PacketHeader is free";
    assert!(words.contains(own), "the header stage's refusal: {words}");
}

/// The port's stop is callable apart from the release: a body that takes
/// the port back and stops it keeps the lease, the pools and the
/// registration as they were, and the release then takes the stopped port's
/// proof as it stands and runs every later stage: the stage's stop, which
/// the script refuses as a failed repeat of the stop would, is not called,
/// so a proven stop is not lost to its repeat. A port that the burst's
/// hand-back stopped, as a burst that settles a quarantined chain stops it,
/// releases nothing on that stop: the pools and the undo stand behind the
/// caller's stop and the port's proof, in the one order.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_port_the_body_stopped_releases_from_its_own_proof() {
    let stop = ReleaseStage::PortStop;
    let unstopped = |stage: &ReleaseStage| *stage != stop;

    let mut process = Process::new();
    let (ended, log) = process.served(None, Some(Plant::SettledBack));
    ended.body.expect("the start reached its body");
    let down = DOWN.map(|(stage, _)| stage);
    let called: Vec<_> = down.iter().copied().filter(unstopped).collect();
    assert_eq!(
        downs(&log),
        called,
        "no pool and no undo is released ahead of the caller's stop and the port's proof"
    );
    assert_eq!(released(ended.release), down);
    assert_eq!(process.supervisor.requests(), 0);

    let mut process = Process::new();
    let repeat = Some(Plant::NoRepeat);
    let (ended, log) = process.start(None, repeat, &config(), |dataplane, _| {
        let mut port = dataplane.transport.into_port();
        port.stop().expect("the scripted function proves its stop");
        assert!(port.device_lease().is_some(), "the stop keeps the lease");
        assert!(dataplane.pools.iter().all(|pool| pool.armed()));
        assert!(dataplane.registration.is_ready());
        (Returned::Port(port), ())
    });
    ended.body.expect("the start reached its body");
    let down = &DOWN.map(|(stage, _)| stage)[1..];
    assert_eq!(released(ended.release), down, "no burst gave the port back");
    let called: Vec<_> = down.iter().copied().filter(unstopped).collect();
    assert_eq!(downs(&log), called, "the stopped port is not stopped again");
    assert_eq!(process.supervisor.requests(), 0);

    // A port handed back running is stopped by the release, at its stage.
    let mut process = Process::new();
    let (ended, log) = process.start(None, None, &config(), |dataplane, _| {
        (Returned::Port(dataplane.transport.into_port()), ())
    });
    ended.body.expect("the start reached its body");
    assert_eq!(released(ended.release), down, "no burst gave the port back");
    assert_eq!(downs(&log), down, "the release stops the running port");
    assert_eq!(process.supervisor.requests(), 0);
}

/// The stop proof of a port the body hands back stays the port's: a body
/// that takes it leaves the release's stop without one, so the release
/// holds at the port's stop with every pool, the registration and the arena
/// held. With the teardown's deadline not passed, nothing asks for
/// containment: the port's stop was proven ahead of the release, so the
/// port asks nothing, and no stop of it fails in the release. The release
/// calls no stop of the stopped port.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_body_that_takes_the_port_s_proof_holds_the_release_at_the_port_s_stop() {
    let mut process = Process::new();
    let (ended, log) = process.start(None, None, &config(), |dataplane, _| {
        let mut port = dataplane.transport.into_port();
        let taken = stop_port(&mut port).expect("the scripted function proves its stop");
        (Returned::Port(port), taken)
    });
    ended.body.expect("the start reached its body");
    let held = Held {
        stage: ReleaseStage::PortStop,
        cause: Cause::Unproven,
        ran: vec![ReleaseStage::CallerStop],
    };
    assert_eq!(ended.release, Err(held));
    assert_eq!(downs(&log), [ReleaseStage::CallerStop]);
    assert_eq!(process.unmaps(), 0);
    assert_eq!(process.supervisor.requests(), 0);
}

/// A caller's stage that returns the port's own proof, which a body took
/// and handed it, keeps its own leases counted: the release holds at
/// `CallerStop`, the cause counts every lease of the caller's, one or two,
/// no stage behind the caller's stop is called, and one teardown watchdog
/// is armed, ahead of that stop.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_caller_s_stop_that_returns_the_port_s_proof_holds_the_release_for_its_own_leases() {
    for (plant, leases) in [(Some(Plant::SecondLease), 2), (None, 1)] {
        let mut process = Process::new();
        let (ended, log) = process.start(None, plant, &config(), |dataplane, caller| {
            let mut port = dataplane.transport.into_port();
            let taken = stop_port(&mut port).expect("the scripted function proves its stop");
            caller.handed = Some(taken);
            (Returned::Port(port), ())
        });
        ended.body.expect("the start reached its body");
        let held = Held {
            stage: ReleaseStage::CallerStop,
            cause: Cause::CallerUnstopped(leases),
            ran: Vec::new(),
        };
        assert_eq!(ended.release, Err(held), "{plant:?}");
        assert_eq!(downs(&log), [ReleaseStage::CallerStop], "{plant:?}");
        assert_eq!(process.stages.armed, 1, "{plant:?}: one teardown watchdog");
        // The body's own stop of the port stands ahead of the release, and no watchdog is armed by then.
        assert_eq!(
            *process.script.stops.borrow(),
            [
                (StopCall::Driver, Watched::Absent),
                (StopCall::Caller, Watched::Running)
            ],
            "{plant:?}: the caller's stop reads at its own call a watchdog whose deadline runs"
        );
        assert_eq!(process.unmaps(), 0, "{plant:?}");
        assert_eq!(process.supervisor.requests(), 0, "{plant:?}");
    }
}

/// A caller's attach that refuses with its lease kept holds the release at
/// the undo: the cause counts the one lease, no stage behind the port's
/// stop is called, no undo is attempted, one teardown watchdog is armed,
/// ahead of that stop, and the arena stays
/// mapped. The port's stop stage ran ahead of the hold: no port attached,
/// so it ran in a port's stop's place. Where the stop of the functions is
/// unproven as well, over an environment that shows no port at the recorded
/// address, the hold is the stop's: the release is held at the port's stop
/// as unproven with nothing run, and the kept lease does not stand in its
/// place. A release that reads the kept lease ahead of that stop holds at
/// the undo there, over a function it never stopped, and fails here.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_caller_s_attach_that_fails_with_its_lease_kept_holds_the_release_at_the_undo() {
    let mut process = Process::new();
    let fail = Stage::CallerAttach;
    let (ended, log) = process.served(Some(fail), Some(Plant::KeptAttach));
    assert_eq!(ended.body.err(), Some(planted(fail)));
    let held = Held {
        stage: ReleaseStage::Undo,
        cause: Cause::CallerUnstopped(1),
        ran: vec![ReleaseStage::PortStop],
    };
    assert_eq!(ended.release, Err(held));
    assert_eq!(
        downs(&log),
        [ReleaseStage::PortStop],
        "no stage behind the port's stop is called"
    );
    assert_eq!(process.stages.armed, 1, "one teardown watchdog");
    assert_eq!(
        process.watched_stops(),
        [StopCall::Functions],
        "the stop of the functions reads at its own call a watchdog whose deadline runs"
    );
    assert_eq!(process.unmaps(), 0);
    assert_eq!(process.mapped(), 1, "the arena stays mapped");
    assert_eq!(process.supervisor.requests(), 0);

    // With the stop of the functions unproven as well, the hold is the stop's: the kept lease does not stand in its place.
    let mut process = Process::new();
    process.script.unheld.set(true);
    let (ended, log) = process.served(Some(fail), Some(Plant::KeptAttach));
    assert_eq!(ended.body.err(), Some(planted(fail)));
    let unproven = Held {
        stage: ReleaseStage::PortStop,
        cause: Cause::Unproven,
        ran: Vec::new(),
    };
    assert_eq!(ended.release, Err(unproven), "an unproven stop");
    assert_eq!(downs(&log), [ReleaseStage::PortStop]);
}

/// A caller's stage that keeps its lease holds the release at `CallerStop`
/// whether `PortAttach` succeeds or fails: the cause counts the one lease,
/// the caller's stop is the last stage called, one teardown watchdog is
/// armed and the arena stays mapped. A stage that gives a proof of one
/// lease of its own while it holds a second holds the same way, with the
/// second lease counted. On the row of a refused `PortAttach` the stop of
/// the allowed functions stands behind that hold, so no function is
/// cleared: the scripted function still reads bus mastering enabled. The
/// client's `()` stage completes
/// its release behind a failed `PortAttach`.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_caller_s_lease_without_a_stop_proof_holds_the_release_at_the_caller_s_stop() {
    let stop = ReleaseStage::CallerStop;
    let back = [ReleaseStage::PortBack];
    let (kept, second) = (Plant::NoProof, Plant::SecondLease);
    let rows = [
        (None, kept, &back[..]),
        (Some(Stage::PortAttach), kept, &[]),
        (None, second, &back[..]),
    ];
    for (fail, plant, ran) in rows {
        let mut process = Process::new();
        let (ended, log) = process.served(fail, Some(plant));
        assert_eq!(ended.body.err(), fail.map(planted), "{fail:?} {plant:?}");
        let held = Held {
            stage: stop,
            cause: Cause::CallerUnstopped(1),
            ran: ran.to_vec(),
        };
        assert_eq!(ended.release, Err(held), "{fail:?} {plant:?}");
        let called: Vec<_> = ran.iter().copied().chain([stop]).collect();
        assert_eq!(
            downs(&log),
            called,
            "{fail:?} {plant:?}: no stage behind the caller's stop is called"
        );
        assert_eq!(process.stages.armed, 1, "{fail:?}: one teardown watchdog");
        // A started port that the hold leaves running stops as its drop stops it, under the same watchdog.
        let stops: Vec<_> = (ran.iter().map(|_| StopCall::Back))
            .chain([StopCall::Caller])
            .chain(ran.iter().map(|_| StopCall::Driver))
            .collect();
        assert_eq!(
            process.watched_stops(),
            stops,
            "{fail:?} {plant:?}: each stop, the drop's among them, reads at its own call a watchdog whose deadline runs"
        );
        assert_eq!(process.unmaps(), 0, "{fail:?}");
        assert_eq!(process.mapped(), 1, "{fail:?}: the arena stays mapped");
        assert_eq!(process.supervisor.requests(), 0, "{fail:?}");
        if fail == Some(Stage::PortAttach) {
            let enabled = process.stages.pci.command() & BUS_MASTER;
            assert_ne!(enabled, 0, "{plant:?}: no function is cleared");
        }
    }

    let mut process = Process::new();
    process.script.fail.set(Some(Stage::PortAttach));
    let ended = run(
        &mut process.stages,
        &config(),
        &mappings(false),
        None,
        None,
        process.supervisor.clone(),
        None,
        TestPlatform::heap(4096),
        &mut EngineBudget::unlimited(),
        &mut (),
        |dataplane, ()| (Returned::Transport(dataplane.transport), ()),
    );
    let unattached = StartError::PortAttach(DataplaneError::NoEni);
    assert_eq!(ended.body, Err(unattached));
    let report = ended.release.expect("a client's release ran to its end");
    assert_eq!(report.stages, release_of(&UP[..4]));
}

/// A client passes no caller's stage, and a start may name no peer: the
/// start and the release run every other stage, and the release reports the
/// stage's two places, which hold nothing.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_without_a_caller_s_stage_or_a_peer_runs_every_other_stage() {
    let mut process = Process::new();
    let peerless = DataplaneConfig {
        peers: &[],
        ..config()
    };
    let ended = run(
        &mut process.stages,
        &peerless,
        &mappings(false),
        None,
        None,
        process.supervisor.clone(),
        None,
        TestPlatform::heap(4096),
        &mut EngineBudget::unlimited(),
        &mut (),
        |dataplane, ()| (Returned::Transport(dataplane.transport), ()),
    );
    ended.body.expect("the start reached its body");
    let report = ended.release.expect("the release ran to its end");
    assert_eq!(report.stages, DOWN.map(|(stage, _)| stage));
    let own = |stage: &Stage| !matches!(stage, Stage::CallerAttach | Stage::CallerCheck);
    let log = process.script.log.take();
    assert_eq!(ups(&log), UP.into_iter().filter(own).collect::<Vec<_>>());
    let (_, peers) = process.script.addressed.take().expect("the wire stage ran");
    assert_eq!(peers, [], "no configured peer, no peer of the wire");
}

/// The [`HoldsView`] check keeps the receive pool claimed through the
/// arena's release.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_caller_s_check_holds_the_receive_view_is_refused_as_in_use_and_released_whole() {
    let mut process = Process::new();
    let platform = TestPlatform::heap(4096);
    let memory = platform.log();
    let stages = Uncached(&mut process.stages);
    let ended = run(
        &mut *stages.0,
        &config(),
        &mappings(false),
        None,
        None,
        process.supervisor.clone(),
        None,
        platform,
        &mut EngineBudget::unlimited(),
        &mut HoldsView,
        |dataplane, _| (Returned::Transport(dataplane.transport), ()),
    );
    drop(stages);
    assert_eq!(
        ended.body.err(),
        Some(StartError::View(PacketPoolError::InUse))
    );
    let report = ended.release.expect("the release ran to its end");
    assert_eq!(report.stages, FAILED_BEHIND_ATTACH);
    let mapped = memory.mapped();
    assert_eq!(mapped.len(), 1, "premise: the start maps one range");
    assert_eq!(
        memory.ranges(Op::Unmap),
        mapped,
        "the release unmaps the arena"
    );
    assert_eq!(memory.live(), 0, "the arena is unmapped");
}

/// The wire gets this host's station at the configuration's base port and
/// each peer's station in the configuration's order, which is the order of
/// their `PeerId`s: a base port other than the fixture's, and two peers in
/// an order that sorting by address, by port or by next-hop MAC would
/// change. The first is the fixture's peer behind the subnet's router and
/// the second a peer of the subnet under a MAC of its own, as a record the
/// mappings read admits holds two next-hop MACs. The inventory records the
/// two in the other order, so a start that paired the configured peers with
/// the recorded MACs by position would address each peer to the other's.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_wire_gets_the_configured_base_port_and_the_peers_in_their_order() {
    let routed = (PEERS[0].0, PEERS[0].1, [0x0a, 0, 0, 0, 1, 1]);
    let inside = (Ipv4Addr::new(10, 0, 1, 9), 8400, [0x0a, 0, 0, 0, 1, 0]);
    let mut process = Process::new();
    let eni = process.inventory.eni.as_mut().expect("the fixture's ENI");
    eni.next_hops.insert(0, (inside.0, inside.2));
    let (ip, mac) = (eni.eni.ipv4, eni.eni.mac);
    let peers = [(routed.0, routed.1), (inside.0, inside.1)];
    let ordered = DataplaneConfig {
        port: 7411,
        peers: &peers,
        ..config()
    };
    let (ended, _) = process.start(None, None, &ordered, |dataplane, _| {
        (Returned::Transport(dataplane.transport), ())
    });
    ended.body.expect("the start reached its body");
    released(ended.release);
    let station = |ip: Ipv4Addr, port, mac, ports| Station {
        mac,
        ip: ip.octets(),
        port,
        ports,
    };
    let addressed = process.script.addressed.take();
    let expected = (
        station(ip, 7411, mac, SOURCE_PORTS),
        vec![
            station(routed.0, routed.1, routed.2, SOURCE_PORTS),
            station(inside.0, inside.1, inside.2, SOURCE_PORTS),
        ],
    );
    assert_eq!(addressed, Some(expected));
}

/// A peer with no recorded next hop fails the start at the stations stage,
/// behind the started port, and the release then frees everything.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_peer_without_a_next_hop_fails_the_start_at_its_stations() {
    let stranger = Ipv4Addr::new(10, 0, 3, 3);
    let peers = [(stranger, 9000)];
    let unrouted = DataplaneConfig {
        peers: &peers,
        ..config()
    };
    let mut process = Process::new();
    let (ended, log) = process.start(None, None, &unrouted, |dataplane, _| {
        (Returned::Transport(dataplane.transport), ())
    });
    assert_eq!(
        ended.body,
        Err(StartError::Stations(DataplaneError::Peer(stranger)))
    );
    assert_eq!(ups(&log).last(), Some(&Stage::Stations));
    assert_eq!(released(ended.release), release_of(&UP[..13]));
}

const ROOMED: &str = concat!(
    "native::bringup_tests::",
    "a_release_asks_for_no_memory_from_its_entrance_to_the_port_s_stop",
);

/// NOTHING OF A RELEASE ASKS FOR MEMORY AHEAD OF THE DEVICE'S STOP: from the entrance of a release to its port's stop stage, the thread that runs the release makes no allocation, by the allocator's count of that thread's calls. In the first row a served start hands its transport back: the count is taken at the body's last line and read where the script records the call of the port's stop stage, behind the begin of the teardown's deadline, the burst's hand-back with its note in the list of the stages that ran, the caller's stop with its note, and the gate of the port's stop. In the second row the registration's verify refuses, with a port attached that never started: the count is taken at the refusing stage's call and read at that same record, behind the begin of the deadline, the caller's stop with its note and the gate. Each release then runs to its end. The scripted stages keep their own records out of the count, each for its own push alone. The count of those two rows is the release's thread's own, so they hold neither worker's thread: the teardown's worker is held by the third part, and the recovery's worker, which starts on a thread of its own behind the port's attach and asks for memory there at a time that no call of the start chooses, is held by no part. The third part stands under a refusal of every allocation of every thread: the reservation of the teardown's worker, which a start takes ahead of its first stage, returns with the worker's own start behind it.
///
/// The body runs in a child of its own, since an allocation that meets the third part's refusal aborts its process. The case rejects a start whose list of the stages that ran is made with no room: its first note is its first allocation, the burst's hand-back in the first row and the caller's stop in the second, each ahead of the port's stop, and the row counts it. It rejects as well a reservation of the teardown's worker that returns behind its spawn: the new thread's start then falls inside the refusal of every thread, and the child ends by the abort.
#[cfg(debug_assertions)]
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn a_release_asks_for_no_memory_from_its_entrance_to_the_port_s_stop() {
    use crate::instrument::{allocations, refuse_every};
    run_in_scratch(ROOMED, CHILD, || {
        // The count of this thread's allocations at the release's entrance, and how many it made from there to the script's record of the call of the port's stop stage: what the scripted stage does behind that record is the fixture's.
        type Count = Rc<Cell<Option<usize>>>;
        let counts = || -> (Count, Count) { Default::default() };
        let watches = |entrance: &Count, made: &Count, at: Option<Step>| -> Watch {
            let (entrance, made) = (Rc::clone(entrance), Rc::clone(made));
            Box::new(move |step| {
                if Some(step) == at {
                    entrance.set(Some(allocations()));
                }
                if step == Step::Down(ReleaseStage::PortStop) {
                    made.set(entrance.get().map(|entrance| allocations() - entrance));
                }
            })
        };
        let (entrance, made) = counts();
        let mut process = Process::new();
        *process.script.watch.borrow_mut() = Some(watches(&entrance, &made, None));
        let (ended, log) = process.start(None, None, &config(), |dataplane, _| {
            let transport = dataplane.transport;
            // The release's entrance: nothing of the body stands behind this line.
            entrance.set(Some(allocations()));
            (Returned::Transport(transport), ())
        });
        assert_eq!(
            made.get(),
            Some(0),
            "a returned transport: the allocations of the release's thread from its entrance to the port's stop"
        );
        ended.body.expect("the start reached its body");
        let report = ended
            .release
            .expect("a returned transport: the release ran");
        let every: Vec<ReleaseStage> = DOWN.iter().map(|(stage, _)| *stage).collect();
        assert_eq!(
            report.stages, every,
            "a returned transport: every stage ran"
        );
        assert_eq!(
            downs(&log),
            every,
            "a returned transport: every stage called"
        );

        // The release's entrance: the stage that refuses, behind which the start calls no stage but its release's.
        let (entrance, made) = counts();
        let mut process = Process::new();
        let refusing = Some(Step::Up(Stage::Verify));
        *process.script.watch.borrow_mut() = Some(watches(&entrance, &made, refusing));
        let (ended, _) = process.served(Some(Stage::Verify), None);
        assert_eq!(
            made.get(),
            Some(0),
            "a port that never started: the allocations of the release's thread from its entrance to the port's stop"
        );
        let refused = matches!(ended.body, Err(StartError::Verify(_)));
        assert!(refused, "a port that never started: refused at the verify");
        let report = ended
            .release
            .expect("a port that never started: the release ran");
        let ahead = [ReleaseStage::CallerStop, ReleaseStage::PortStop];
        assert!(
            report.stages.starts_with(&ahead),
            "a port that never started: the caller's stop and the port's stop ran first: {:?}",
            report.stages
        );

        // THE WORKER'S OWN START LIES BEHIND ITS RESERVATION: a thread asks for memory of its own where it starts, on the new thread and at a time that no call of its spawner chooses. Behind the return of the reservation that a start takes ahead of its first stage, every allocation of every thread of this process is refused while the deadline is begun, read and ended: the worker wakes, times its deadline and ends under the refusal. A reservation that returns behind its spawn leaves the new thread's start inside the refusal, and the child ends by the abort.
        let supervisor = Arc::new(Recorder::new());
        let (reserved, _clock) = reserved_for(config().teardown, supervisor.clone());
        refuse_every(true);
        let watchdog = reserved.begin();
        let decided = watchdog.disarm();
        drop(watchdog);
        refuse_every(false);
        assert_eq!(
            (decided, supervisor.requests()),
            (watchdog::Disarm::Ended, 0),
            "the worker's own start: a deadline begun and ended in time under the refusal"
        );
    });
}

/// The exit deadline of the child that runs the native binding's case, from its spawn; the wait ahead of the spawn and the kill and reap behind a passed deadline come on top.
const CHILD: Duration = Duration::from_secs(120);

/// A fresh state directory of this user's own, mode 0700, for the native
/// binding's case, as an entry of the crate's checked scratch base.
fn native_state() -> PathBuf {
    let base = crate::bind::fixture::disk_temp_base();
    crate::scratch::own_dir(&base, "bringup-native", 0o700)
}

/// The native binding's state directory grants group and others nothing
/// and is an entry of the checked scratch base, so no other user can
/// rename it, or a directory on the path to it, under the case that takes
/// its lock.
#[test]
fn the_native_binding_s_state_directory_is_an_entry_of_the_checked_scratch_base() {
    use std::os::unix::fs::MetadataExt;
    const ID: &str = "native::bringup_tests::the_native_binding_s_state_directory_is_an_entry_of_the_checked_scratch_base";
    also_under_a_refused_temporary_directory(ID, || {
        let state = native_state();
        let base = crate::bind::fixture::disk_temp_base();
        let mode = std::fs::metadata(&state).map(|entry| entry.mode());
        let _ = std::fs::remove_dir_all(&state);
        assert_eq!(state.parent(), Some(base.as_path()), "the case's base");
        let mode = mode.expect("the state directory reads");
        assert_eq!(mode & 0o077, 0, "the state directory: {mode:o}");
    });
}

/// The process's own binding through the public entry, in a child process,
/// since a spent latch lasts for the life of its process. An inventory that
/// is not this host's is refused ahead of everything and reserves nothing.
/// A start that an invalid arena configuration refuses gives the process's
/// latch back. Once an environment's attempt spent the latch, a start over
/// this host's own inventory is refused as a second start. No start here
/// calls the platform, charges the budget or runs its body. Where the
/// host's instance or boot ID cannot be read or stands under a mount, or
/// the mount table cannot be read or fails its check, the inventory's
/// check refuses every start, and the case ends behind its first part.
#[test]
fn the_native_binding_refuses_a_stale_inventory_and_a_second_start_with_nothing_acquired() {
    let id = concat!(
        "native::bringup_tests::",
        "the_native_binding_refuses_a_stale_inventory_and_a_second_start_with_nothing_acquired",
    );
    crate::exact_child::run(id, CHILD, || {
        let state = native_state();
        let lock = crate::bind::OwnerLock::acquire(&state).unwrap();
        // No start of this case attaches a port, so the writer takes no line.
        let lines = Handoff::over(std::io::sink(), "native-binding-lines", 1, 1).unwrap();
        let start_on = |observed, config: &DataplaneConfig<'_>, inventory: &Mappings| {
            let platform = TestPlatform::heap(4096);
            let log = platform.log();
            let mut budget = EngineBudget::unlimited();
            let mut ran = false;
            let ended = super::bring_up(
                config,
                observed,
                inventory,
                MarkKeeper::Start(&lock),
                None,
                Arc::new(Recorder::new()),
                &lines,
                platform,
                &mut budget,
                &mut (),
                |dataplane, ()| {
                    ran = true;
                    (Returned::Transport(dataplane.transport), ())
                },
            );
            assert_eq!(ended.release, Ok(super::ReleaseReport::default()));
            assert!(log.all().is_empty(), "the start called the platform");
            assert_eq!(budget.used(), 0, "the start charged the budget");
            assert!(!ran, "the body ran");
            ended.body.err()
        };
        let start = |config: &DataplaneConfig<'_>, inventory: &Mappings| {
            start_on(DmaObserved::of_host(), config, inventory)
        };
        // The stale start carries a configuration the arena refuses, so a start that passed the inventory's check would end at that refusal, ahead of the arena and of the environment's probe.
        // A start whose policy admits a host with no IOMMU takes the directory for its device memory from its caller.
        let mut listed = config();
        listed.dma.allow_no_iommu = true;
        let readings = [None, Some(false), Some(true)];
        for (guest_iommu, vfio_no_iommu) in readings
            .into_iter()
            .flat_map(|guest| readings.map(|vfio| (guest, vfio)))
        {
            let observed = DmaObserved {
                guest_iommu,
                vfio_no_iommu,
                movable: None,
            };
            let refused = start_on(observed, &listed, &mappings(false));
            let contained = (guest_iommu, vfio_no_iommu) == (Some(true), Some(false));
            assert_eq!(
                matches!(refused, Some(StartError::Unheld)),
                !contained,
                "a start handed no files under a policy that admits a host with no IOMMU, on {observed:?}: {refused:?}"
            );
        }
        let mut invalid = config();
        invalid.arena.pools = &[];
        let stale = start(&invalid, &mappings(false));
        assert!(
            matches!(
                stale,
                Some(StartError::Inventory(DataplaneError::Inventory(
                    "host" | "instance" | "boot"
                )))
            ),
            "the fixture's inventory is no running host's: {stale:?}"
        );
        assert!(
            !Environment::latched(),
            "a stale inventory reserves nothing"
        );
        if let Some((instance, boot)) = Host::system().shown_instance_and_boot() {
            let current = Mappings {
                instance,
                boot,
                ..mappings(false)
            };
            assert_eq!(
                start(&invalid, &current),
                Some(StartError::Config(BufferConfigError::NoPools))
            );
            assert!(
                !Environment::latched(),
                "a refused configuration gives the process's latch back"
            );
            let handed = DmaObserved {
                guest_iommu: None,
                vfio_no_iommu: None,
                movable: None,
            };
            assert_eq!(
                start_on(handed, &config(), &current),
                Some(StartError::Dma(handed)),
                "the bring-up judges the reading that its caller hands it"
            );
            assert!(!Environment::latched(), "the refused posture's latch");
            let mark = state.join("cell-unstopped");
            std::fs::write(&mark, &current.boot).unwrap();
            let marked = start(&config(), &current);
            let named = |line: &String| line.contains("reboot the host before the next start");
            assert!(
                matches!(&marked, Some(StartError::BootMark(line)) if named(line)),
                "a mark of the running boot refuses the start: {marked:?}"
            );
            assert!(!Environment::latched(), "the refused start's latch");
            std::fs::remove_file(&mark).unwrap();
            let refused = crate::native::refused_pre_init();
            assert!(
                matches!(refused, Some(EnvError::PreInit(_))),
                "premise: the attempt ends at its pre-init hook: {refused:?}"
            );
            assert!(Environment::latched(), "premise: the attempt set the latch");
            assert_eq!(start(&config(), &current), Some(StartError::Second));
        }
        drop(lock);
        std::fs::remove_dir_all(&state).unwrap();
    });
}

/// What a start over the fixture's dataplane with `peers` peers charges at the bring-up's stages, by the figures the scripted stages charge: the arena with its three pools, the wire, the peers' station table and the burst.
pub(super) fn charges(peers: usize) -> [usize; 4] {
    let arena = config().arena.validate().unwrap().charge();
    // The pools' figures are the ones the scripted stages charge: the arena pool's for the header and the receive pool, and the payload pool's for the fixture's descriptors.
    let pools = 2 * PacketMempool::ARENA_CHARGE + payload_charge(config().descriptors);
    let ahead = arena + pools;
    let wire = Wire::charge(peers).unwrap();
    let table = peers * size_of::<Station>();
    let translations = POOLS[0].count as usize;
    let burst = Burst::<EnaPort<'_>>::charge(translations, peers, config().batch).unwrap();
    [ahead, wire, table, burst]
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_wire_stage_charges_the_station_table_to_the_caller_s_budget() {
    let start = |limit: usize, peers: &[(Ipv4Addr, u16)]| {
        let mut process = Process::new();
        process.limit = limit;
        let config = DataplaneConfig { peers, ..config() };
        let (ended, log) = process.start(None, None, &config, |dataplane, _| {
            (Returned::Transport(dataplane.transport), ())
        });
        released(ended.release);
        (ended.body, ups(&log).last().copied(), process.charged)
    };
    let exceeded = |limit, used, requested| EngineBudgetExceeded {
        limit,
        used,
        requested,
    };
    for peers in [&[][..], &PEERS[..]] {
        let [ahead, wire, table, burst] = charges(peers.len());
        let through = ahead + wire + table;
        let (body, last, charged) = start(through, peers);
        let short = BurstError::Budget(exceeded(through, through, burst));
        assert_eq!(body, Err(StartError::Burst(short)), "{peers:?}");
        assert_eq!((last, charged), (Some(Stage::Burst), through), "{peers:?}");

        let (used, requested) = match table {
            0 => (ahead, wire),
            _ => (ahead + wire, table),
        };
        let (body, last, charged) = start(through - 1, peers);
        let short = WireError::Budget(exceeded(through - 1, used, requested));
        assert_eq!(body, Err(StartError::Wire(short)), "{peers:?}");
        assert_eq!((last, charged), (Some(Stage::Wire), ahead), "{peers:?}");
    }

    // Station validation reports an unbound peer before the wire stage checks the remaining budget.
    let [ahead, ..] = charges(1);
    let stranger = Ipv4Addr::new(10, 0, 3, 3);
    let (body, last, charged) = start(ahead, &[(stranger, 9000)]);
    let unbound = DataplaneError::Peer(stranger);
    assert_eq!(body, Err(StartError::Stations(unbound)));
    assert_eq!((last, charged), (Some(Stage::Stations), ahead));

    let crowd = vec![PEERS[0]; MAX_PEERS + 1];
    let (body, last, charged) = start(usize::MAX, &crowd);
    assert_eq!(body, Err(StartError::Wire(WireError::Peers)));
    assert_eq!((last, charged), (Some(Stage::Wire), ahead));
}

/// A limit of `total + BODY_CHARGE` admits the start, and the body reads
/// `total` as used. With a limit of `total - 1`, the burst returns
/// `BurstError::Budget` and the release completes over the earlier stages.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_stages_charge_the_caller_s_budget_to_its_limit() {
    let [ahead, wire, table, burst] = charges(PEERS.len());
    let total = ahead + wire + table + burst;

    let mut process = Process::new();
    process.limit = total + BODY_CHARGE;
    let (ended, _) = process.served(None, None);
    assert_eq!(ended.body.ok(), Some(total));
    released(ended.release);
    assert_eq!(process.charged, total + BODY_CHARGE);

    let mut process = Process::new();
    process.limit = total - 1;
    let entered = Cell::new(false);
    let (ended, log) = process.start(None, None, &config(), |dataplane, _| {
        entered.set(true);
        (Returned::Transport(dataplane.transport), ())
    });
    let short = EngineBudgetExceeded {
        limit: total - 1,
        used: total - burst,
        requested: burst,
    };
    let refused = StartError::Burst(BurstError::Budget(short));
    assert_eq!(ended.body, Err(refused));
    assert!(!entered.get(), "the burst's refusal precedes the body");
    assert_eq!(process.charged, total - burst);
    let down = release_of(&UP[..15]);
    assert!(down.contains(&ReleaseStage::EnvironmentFinish));
    assert_eq!(released(ended.release), down);
    assert_eq!(downs(&log), down);
    assert_eq!(process.unmaps(), 1);
    assert_eq!(process.supervisor.requests(), 0);
}

/// A line the native stages note goes where their start puts the
/// environment's native log. Stages that keep that log, as a hosted start's
/// do, put the line at the end of the kept log and write nothing, and the
/// start takes the line with the log. The line stands in the slot itself,
/// behind the environment's log: a sharer of the slot that takes it once,
/// as a supervisor does ahead of a park, has the log first and the line
/// behind it, and the stages then have none. Stages that keep none hand the
/// line to the write and keep nothing. Stages that wrote the line under a
/// kept log would put it ahead of the log it stands behind and outside the
/// rule by which their start writes that log; ones that kept it and wrote
/// nothing where no log is kept, or dropped it, would lose the line; and
/// ones that kept noted lines beside the slot, for their own take alone,
/// would hand the slot's sharer the log without them.
#[test]
fn the_native_stages_note_a_line_in_the_kept_log_or_write_it_where_none_is_kept() {
    let taken = |stages: &mut Native| Stages::<TestPlatform>::native_log(stages);
    let mut written = Vec::new();

    let mut keeping = Native::keeping_log();
    keeping.note("first\n", |line| written.push(line.to_owned()));
    keeping.note("second\n", |line| written.push(line.to_owned()));
    assert_eq!(written, [""; 0], "a write under a kept log");
    assert_eq!(taken(&mut keeping).as_deref(), Some("first\nsecond\n"));

    let mut shared = Native::keeping_log();
    shared.kept_log().keep("probe".to_owned());
    shared.note("noted\n", |line| written.push(line.to_owned()));
    assert_eq!(
        shared.kept_log().take().as_deref(),
        Some("probe\nnoted\n"),
        "the slot's sharer takes the log without the noted line"
    );
    assert_eq!(written, [""; 0], "a write under a kept log");
    assert_eq!(taken(&mut shared), None, "a log that goes out twice");

    let mut plain = Native::default();
    plain.note("first\n", |line| written.push(line.to_owned()));
    assert_eq!(written, ["first\n"]);
    assert_eq!(taken(&mut plain), None, "a line kept where no log is kept");
}

/// A start gives the port it attaches the start's writer, and a start that has none leaves the port its
/// replay. Each start runs one recovery of its port through the lent transport's reclaim, over a function
/// that resets and a driver whose re-initialization writes a two-line log, the last line without its line
/// feed, and fails. With a writer, the writer takes the log's two lines, its stream holds them line for
/// line, the last with a feed added, and descriptor 2 takes no byte: a bring-up that kept the writer to
/// itself gives the writer no line. With none, descriptor 2 takes the log's own bytes, no feed added, as
/// the environment's replay writes them. The case runs in a child, since descriptor 2 and DPDK's log stream
/// are the process's.
#[test]
fn a_start_gives_its_port_its_writer_for_the_reset_log_and_a_start_with_none_leaves_the_replay() {
    const LOG: &str = "ENA_DRIVER: eth_ena_dev_init(): LLQ entry size 128B\n\
                       ENA_DRIVER: eth_ena_dev_init(): Placement policy: Low latency";
    let id = concat!(
        "native::bringup_tests::",
        "a_start_gives_its_port_its_writer_for_the_reset_log_and_a_start_with_none_leaves_the_replay",
    );
    crate::exact_child::run(id, CHILD, || {
        use std::io::Read;
        use std::os::fd::AsFd;
        dpdk_lines_leave_standard_error();
        // One start with `lines` as its writer: what descriptor 2 took, and the link its recovery left.
        let recovered = |lines: Option<&Handoff>| {
            let mut process = Process::new();
            function_files(&process.function_dir(), PROBED, Some(true));
            process.script.reset.set(Some(LOG));
            let (mut error, writes) = std::io::pipe().expect("a pipe");
            let started = crate::exact_child::on_standard_error(writes.as_fd(), || {
                process.start_writing(None, None, &config(), lines, |dataplane, _| {
                    let mut transport = dataplane.transport;
                    transport.port().request_reset();
                    transport.reclaim();
                    let link = transport.link();
                    (Returned::Transport(transport), link)
                })
            });
            drop(writes);
            let (ended, _) = started.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            let mut took = String::new();
            error.read_to_string(&mut took).expect("the pipe ends");
            released(ended.release);
            (took, ended.body.ok())
        };
        let kept = Kept::default();
        let lines = Handoff::over(kept.clone(), "bring-up-reset-log", 16, 4096).unwrap();
        let (took, link) = recovered(Some(&lines));
        assert_eq!(link, Some(Link::Down), "the scripted restart failed");
        let ended = lines.finish(DEADLINE);
        assert_eq!(ended, tally(2, 0, 2, 0), "the writer took the log");
        assert_eq!(kept.text(), format!("{LOG}\n"), "the writer's stream");
        assert_eq!(took, "", "descriptor 2 beside a writer");
        let (took, link) = recovered(None);
        assert_eq!(link, Some(Link::Down), "the scripted restart failed");
        assert_eq!(took, LOG, "descriptor 2 with no writer");
    });
}

#[test]
fn a_short_pool_s_words_come_for_a_held_start_whose_arena_s_mapping_ended_for_want_of_pages() {
    use crate::storage::{ArenaFailure, InitError, InitPhase, OsCode, Region};

    let scratch = crate::bind::ScratchStart::new("short-pool");
    let start = scratch.lock.held_start(scratch.pool()).unwrap();
    let free = crate::bind::NodePages::read(&crate::bind::Host::system());
    let ended = |code: i32| Ended::<(), ()> {
        body: Err(StartError::Arena(ArenaFailure {
            error: InitError::Os {
                phase: InitPhase::Map,
                region: Region::Buffers,
                code: OsCode(code),
            },
            retained: None,
        })),
        release: Ok(super::ReleaseReport::default()),
    };
    let config = config();
    let arena = config.arena.validate().unwrap();
    let wanted = arena.backing_len() / arena.hugepage().bytes();
    let words = super::short_pool(&config, &ended(libc::ENOMEM), Some(&start), &free).unwrap();
    let opens = format!("the hugepage pool {} ", scratch.pool().display());
    let asked = format!("the arena takes {wanted} pages of 2097152 bytes and ");
    assert!(
        words.starts_with(&opens) && words.contains(&asked),
        "{words}"
    );

    assert_eq!(
        super::short_pool(&config, &ended(libc::ENOMEM), None, &free),
        None
    );
    assert_eq!(
        super::short_pool(&config, &ended(libc::EINVAL), Some(&start), &free),
        None
    );
    let ended = |body| Ended::<(), ()> {
        body,
        release: Ok(super::ReleaseReport::default()),
    };
    let words = |ended| super::short_pool(&config, &ended, Some(&start), &free);
    assert_eq!(words(ended(Ok(()))), None);
    let code = -libc::EACCES;
    let library = |refused| words(ended(Err(StartError::Environment(refused))));
    assert_eq!(library(EnvError::Init(code)), None);
    let count = library(EnvError::Unprobed {
        code,
        words: String::new(),
    });
    let count = count.expect("the pool's count");
    let named = " pages of 2097152 bytes are free in the hugepage pool ";
    assert!(count.contains(named), "{count}");
}
