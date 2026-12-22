//! The hosted client's runtime: one polling thread that owns the dataplane and the request driver, started once in a process and stopped with a report.
//!
//! Invariants owned by this module:
//!
//! - ONE OWNER THREAD: the polling thread builds, turns and drops every value that is not `Send`, inside the bring-up call that lends it the transport and the receive view: the release board, the source slots, the driver with its engine client, and the engine's leases, none of which leaves it. The starter and the handles share with it the completion table under its lock, the engine's last counters, and nothing else.
//! - THE SHELL HOLDS NO REQUEST LOGIC: [`Polling::turn`] moves requests from the table to the driver and terminals back, and the driver decides every outcome. It is generic over the driver's transport, so the cases turn it over the simulated link.
//! - A TURN VISITS THE REQUESTS IT DRIVES: beside its record for each entry of the table, by which a cancel finds its start, the polling side lists the entries whose requests it drives, each once, in entry order. A start the driver took joins the list at its entry's place, and one the driver refused never does. The starts of one turn move fewer places of the list than the table has entries: a turn whose starts would move as many or more lists what it drives anew in one read of its records, so a burst of starts costs a turn's list no more than that read beside those moves and one search of the list for each start it lists. A turn's pass reads the records of the listed entries and of no other entry, so its work follows the requests outstanding and not the table's entries. The pass takes an entry off the list in place where it reports the entry's retirement, and the rest keep their order. So a turn's reports stand as a pass over every entry leaves them: across entries in entry order, whatever the order of the starts, and one entry's in the order admitted, ended, retired. The table takes a turn's reports in that order, so the entries those retirements free go free in entry order: the ones whose terminal was taken and returned, or discarded by a cancel. An entry whose completion is unread or held goes free when its caller returns it.
//! - ONE ANSWER A START, UNDER THE START'S KEY: the table hands each start out with its key, the entry and the entry's generation, and the polling side reports the admission, the terminal and the retirement of that start under that key, each once, and each terminal over the buffer its start came with, which the driver moves and never copies. Pairing each report with its own start's key is the polling side's to keep, and the table cannot check it for every report. What the table refuses is a terminal or a retirement whose key names no request its entry holds or that its entry does not owe, a second one among them, and a terminal over another buffer than its start's, which it hands back. An admission it cannot place it ignores, uncounted, and an admission or a retirement under the live key of another request that is with the polling side it takes as that request's. The turn adds the count of what the table refused to the shell's, which reads zero while this invariant holds; a count of zero does not show that each report bore its own start's key. A start the driver does not take goes back to the table under its key, to wait in its entry again; one the table then refuses is counted with the refused reports. A cancel reaches the driver only for the start whose key it carries.
//! - A REFUSED REPORT ENDS WITH ITS TURN: the polling side reports a start under the one key it holds for it, so it has no other key to report a refused report under and reports it no second time. The turn counts the report and drops it outside the table's lock, a terminal with the buffer it carries and a start the table would not take back whole. What that costs is bounded. At the most, the request the report answered for gets no answer of the driver's, so its ticket reads the table's own `Expired` at its deadline, or the stop's outcome, and its entry stays occupied for the table's life, since the table frees an entry only behind the terminal and the retirement it took. The runtime goes on serving every other entry. No call of a service brings a refusal about: the count reads zero while ONE ANSWER A START holds.
//! - NO LOCK ACROSS A TURN OR A STOP: a turn takes the table's lock for its first section and its last, and calls the driver between them; the stop ends the requests behind the thread's join.
//! - A TURN'S COUNTERS STAND AHEAD OF ITS TERMINALS: a turn records the engine's counters as it left them before it publishes what the driver decided, so a caller that holds a completion the driver decided reads counters that hold its turn, and never counters of a turn before it. A terminal the table wrote itself, in a turn's first section, at a take or a wait at the deadline, or at the stop, stands behind no such record.
//! - THE TRANSPORT IS ON LOAN: the body keeps the transport by a mutable borrow, [`OnLoan`], and the driver's transport is a shared borrow of that loan, so the port returns to the bring-up's ordered release whatever the driver's construction answers and whatever the driver holds when the runtime stops. The driver has no closing call and needs none: it is dropped, and the body hands the port back.
//! - AN ANSWER COMES AHEAD OF THE PORT'S RECOVERY: the port's burst recovers in place inside its reclaim, which each poll of the driver asks for last. The loan records that a poll asked, and the body's loop makes the reclaim once a turn, whatever the count of polls that asked, behind the turn's publication and outside the table's lock, ahead of the thread's wait and so of the next turn's sends. Of a reclaim that comes in two halves, as the burst's does, the loop makes the second, the service that reads a reset and recovers the port; the first, the cleanup that returns what the device finished, each poll's ask still makes at once, so a buffer returns between the poll's sends and the turn's offers, as it did when the poll made the whole reclaim. So a request whose outcome a turn published reads it through its wait whatever time that turn's recovery then takes. The driver decides nothing more until the recovery returns, and no deadline waits for it: a request the turn did not decide is ended at its deadline by its caller's take or wait, inside the recovery too, or is decided by a turn behind it. The loop makes its last reclaim behind the last turn that called the driver, since the turn that finds admission closed returns ahead of the driver's call; a frame the burst set aside then is settled where the burst hands its port back, behind a proven stop of the port alone, and what else the device holds returns at the ordered release's proven stop of the port and stays charged to its pools where that stop is not proven.
//! - A SEND REPORTS WHAT THE DEVICE MAY HOLD: the port's burst sets aside the first frame of a post its device may have taken and reports the prefix ahead of it. The loan, [`OnLoan`], reports that frame to the driver as taken, so the engine offers it no second time: an invalidate offered again goes out under a new request number, and the owner could apply one ticket's purge twice. The request behind such a frame waits for the owner's reply and ends at its deadline where the device never sent the frame.
//! - THE PUBLIC START LENDS THE PORT: which transport the driver is lent is a member of the polling thread's rig, [`Wire`], visible in this crate alone. [`start`] builds the one rig whose wire is the port, and no field of [`Config`] and no public call selects another. The other wire, [`Silent`], sends and receives nothing: the client program's rig lends it, since the program proves a host's lifecycle and is to open no session on an owner, and so do the cases over the scripted stages.
//! - A START AWAITS NO SESSION: [`start`] returns once the bring-up lent the transport and the driver stands over it. A stage that refuses returns behind the thread's join, with the release's outcome.
//! - THE SLOT'S SHARD IS DECLARED: the body hands the driver the configuration's slot list, one slot that holds endpoint 0 alone under the shard number the configuration declares, and takes no shard from a READY. The driver compares each activating READY of the owner with that number, the first included, so an owner whose READY names another shard is offered no request, and the slot's requests end `OwnerUnavailable` until an activating READY of that endpoint names the declared shard. The shard route table holds the routes the driver's build asks for the one slot and the one endpoint, by [`routes_needed`]: a place for the declared shard, which the driver's build holds as its last refusal, ahead of its first turn, and one spare place, which the first other shard that reaches the table takes.
//! - ADMISSION CLOSES WITH THE THREAD: [`Runtime::stop`] closes admission, which is what ends the thread's loop, and a polling thread that unwinds closes it as its frames go, so no request is admitted that no turn will run. A request the unwind found pending still ends at its own deadline, through `take` or `wait`.
//! - THE LOCK OUTLIVES AN UNWIND: the polling thread gives the lock of the mappings' directory back only behind a release that ran to its end. Behind a held release, and where the bring-up, a stage, a hook or the body unwinds, the port, the pools and the arena stay held, so the lock stays with the process for its life and no other process binds that directory or starts on it.
//! - ONE START IN A PROCESS: a start takes the one reservation of the process's one environment on its calling thread, behind its configuration's checks and ahead of its table and its polling thread, and holds it through the bring-up, which takes none of its own. A second start whose configuration passes finds none and returns [`StartError::Started`] there, with nothing allocated or spawned and no native step taken; this module keeps no latch of its own.
//! - THE TABLE'S ENTRIES ARE CHARGED FIRST: the budget the bring-up's stages charge is the one the configuration's checks built and debited the completion table's entries to, their buffers, their records and their waiters in one debit, ahead of the table's allocation, the thread's spawn and every stage. A budget short of that debit is refused as the configuration's, with no stage called and no release to run.
//! - THE POLLING SIDE'S STORAGE IS CHARGED: the polling side's records of the requests it drives, its list of the entries that hold them and the two vectors a turn fills, its work and its reports, are debited to the same budget once, ahead of their allocation and first of what the runtime's body charges. A budget that does not hold them refuses the start at its memory stage, behind the ordered release, and no turn allocates for them.
//! - A STOP ENDS EVERY REQUEST ONCE ITS OUTCOME IS KNOWN: [`Runtime::stop`] closes admission, joins the thread behind the bring-up's ordered release, and ends each request that has no terminal only where that release shows the port's stop proven and its proof accepted by the registration, by a release that ran to its end or a held one that got behind the registration's undo: `Stopped`, or `NotStarted` for a put that still waits in its entry, which no turn started. An unproven stop is the supervisor's: the port asks it to contain, and the parking supervisor holds the polling thread and with it the stop.
//! - THE THREAD'S SLEEP HAS A PERIOD OF ITS OWN: between two turns the thread waits no later than the driver's returned time, and never to that time alone: while it holds a request it turns again within [`OUTSTANDING_PERIOD_US`], and while it holds none within the configuration's `idle_sleep_us`, the period at which an idle runtime services its device. A submit, a cancel and the stop wake it at once. The periods bound what the thread asks of its timed wait; the system's scheduling is not this module's to promise.
//! - ZERO IS THE PRODUCT'S IDLE SLEEP: the service writes `idle_sleep_us`, which has no default, and zero is the value the product runs at: the polling thread holds one core and never sleeps, the form in which the product's latency is measured. A value above zero costs three things. A request that finds the runtime idle waits for one wake of the sleeping thread ahead of its first turn, whatever the value, since a submit signals the thread. While the thread holds a request it asks its timed wait for no more than the smaller of [`OUTSTANDING_PERIOD_US`] and the value, so that sleep adds up to that much to the time a reply waits to be read, beside the kernel's timer slack; it limits the sleep and bounds no reply's latency, to which a turn's own work, the batches received ahead of the reply, a recovery of the port and the system's scheduling add. And the value itself is the longest sleep an idle runtime asks for between two services of its device.
//! - A REFUSAL'S LINE SAYS WHAT THE PROCESS OWES: [`StartError`], [`StageRefusal`] and [`StopReport`] each print as one line for a log, and the two that hold a release end it in one of four ways, by one reading, `held_unproven`, and the stages the held release shows: the release ran to its end; it is held with the port's stop unproven, so the device may still reach the memory it kept and the process is to stay alive until the host or the device is confirmed contained from outside; it is held behind the port's stop and the registration's undo, with no leased device left to reach that memory, and the process may end; or it is held and shows no stop of a port, behind a start refused ahead of the port's attach or an attach that took no lease, and the line says so and gives no leave to end. The reading is the one the client program and the C boundary park by, so a line never tells a process it may end where a start would have parked. The port's stop stage among the stages that ran shows a proof given, and only the registration's undo behind it shows the proof accepted. A hold behind a start refused ahead of the port's attach leased no device. The reading is of the registration's leases alone: it does not show that a device the environment's probe reached ahead of the attach has lost its reach of the memory a held release keeps, so the line of a hold that shows no stop of a port says what the release does not show. The line is for a reader of the log: a service's code decides by the typed value.

use std::cell::{Cell, RefCell};
use std::convert::Infallible;
use std::fmt;
use std::mem::ManuallyDrop;
use std::num::NonZeroU32;
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use spdk_sys as sys;

use super::super::bringup::{
    self, CallerStage, Dataplane, Ended, Release, ReleaseReport, ReleaseStage, Returned, Stages,
    run,
};
#[cfg(test)]
use super::super::burst::BurstReport;
use super::super::burst::{Burst, Port};
use super::super::dataplane::DataplaneError;
use super::super::env::{Environment, Reservation};
use super::super::registration::{ArenaRegistration, DeviceStopped, Unregistered};
use super::super::watchdog::Supervisor;
use super::config::{Charged, Config, ConfigError, MappingsKind, MappingsRefusal, Valid};
#[cfg(test)]
use super::handle::LeftBehind;
use super::handle::{Handle, Shell};
use super::lock::Report;
use super::trust::{client_inventory, outside_proc, owned, private, trust};
use super::worded::{Worded, short_of};
use crate::bind::{Host, MAPPINGS_NAME, Mappings, MappingsError, OwnerLock};
use crate::net::driver::table::{Started, Work};
use crate::net::driver::{
    self, Driver, DriverConfig, DriverError, DriverMemory, OperationId, PeerMemory, routes_needed,
};
#[cfg(test)]
use crate::net::{ClientRequests, FetchCore};
use crate::net::{
    DatagramError, Datagrams, EntropyError, KeyEntry, Outgoing, PacketLease, PacketPool, Received,
    Releases, ShardRoutes, SourcesError, sources,
};
use crate::storage::{
    BufferArena, CpuSet, EngineBudget, EngineBudgetExceeded, LinuxPlatform, Platform, PoolKind,
};

/// The longest the polling thread waits between two turns while it holds a request, in microseconds. No readiness signal tells the thread that the device holds a datagram, so a reply waits for the next turn: this period bounds that wait from the thread's side, beside the driver's own returned time, which is never later than the request's deadline.
pub const OUTSTANDING_PERIOD_US: u64 = 100;

/// A stage of a hosted start: the bring-up's own, and the three the runtime adds around them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// The polling thread itself: the operating system refused it, its core is unreadable, or it is allowed a CPU at or above the native environment's limit on a core's number and none below it.
    Thread,
    /// A stage of the dataplane's bring-up.
    Dataplane(bringup::Stage),
    /// The client's memory over the lent arena and receive view: the polling side's own records and vectors, its release board, its source slots and its shard routes.
    Memory,
    /// The request driver with its engine client, whose construction checks the receive view against the live transport and the fetch boxes: a control reserve below the transport's effective receive ring plus the client's batch is refused here, and so are fetch boxes below the clamped fetch window or above the receive pool's data capacity. The slot list, the client's batch, its session caps' ranges and the session policy's two values are refused ahead of every stage, by the configuration's checks.
    Driver,
}

/// Why a stage of a hosted start refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The operating system refused the polling thread.
    Spawn(std::io::ErrorKind),
    /// The bring-up's own error, which names its stage; an unreadable core names none and reads as the thread's, and so does a thread that is allowed no CPU the native environment can name.
    Dataplane(bringup::StartError<Infallible>),
    /// The start's budget does not hold the polling side's own storage, the release board or the shard routes.
    Budget(EngineBudgetExceeded),
    /// The arena's `ReadResponse` pool gives no source slots: its buffers are shorter than one fragment or are not free, or, with every buffer fit and free, the start's budget does not hold the slots' own records, which is [`SourcesError::Budget`]. That charge grows with the pool's count, so a larger pool does not cure a short budget; a larger `dataplane.engine_bytes` does.
    Sources(SourcesError),
    /// The request driver refused its build over the lent transport: its own refusal of the entries, the slots, the client's batch, the session policy's two values or fetch boxes that pass the receive view's data capacity, a budget that does not hold the driver's table or the client's request table, or the engine client's own refusal, as of a reserve below the live transport's receive ring plus the client's batch, or of fetch boxes below one fetch window.
    Driver(DriverError),
    /// The planted start gave up its wait for an owner's READY.
    #[cfg(test)]
    Awaited,
}

/// Why a start gave no runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError {
    /// The configuration was refused ahead of any native step: by its own checks, by the rule of owner its mappings and their directories are held to, by the lock or the read of its mappings, because the mappings are no client's inventory, which record a storage controller or no network interface, because they record another host's or another boot's devices, or because the running host's own instance ID or boot ID cannot be read, so no mappings can be held to this host and this boot. [`ConfigError::Mappings`] lists the causes of a refused mappings path. The refusal itself spends nothing of the process's one native environment: the corrected start comes up in this process where no earlier start spent or holds that environment, and reads `Started` behind one.
    Config(ConfigError),
    /// An earlier start in the process spent or still holds the process's one native environment: a runtime that ran, a start that failed in or behind the environment's initialization, kept a mapping or unwound, or a start under way. The call took no native step. The checks of the configuration's own value run first, so a second start whose value they refuse reads `Config`. The checks of the mappings' directory, lock, file and inventory run behind the start's reservation, so a second start reads `Started` ahead of them.
    Started,
    /// A stage refused. The polling thread is joined and the bring-up's release ran.
    Stage(Box<StageRefusal>),
}

/// A stage of a start that refused, with what the start left behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageRefusal {
    pub stage: Stage,
    pub cause: Failure,
    /// The bring-up's release: its stages in order, or the stage it is held at.
    pub release: Release<Infallible>,
    /// The microseconds between the completions of the bring-up's stages, in the start's order: each stage's time runs from the completion of the stage before it to its own, so it is no time of that stage's call alone. The first, the arena's, runs from the start of the polling thread's bring-up and holds the bring-up's own steps ahead of the arena's stage, its check of the inventory among them.
    pub times: Vec<(bringup::Stage, u64)>,
}

impl StageRefusal {
    /// Whether the refusal's release is held with the port's stop unproven behind an attempted attach of the port, so the device may still reach the memory the release kept: the process is then to stay alive until the host or the device is confirmed contained from outside. The attach counts as attempted by the stage that refused, since the bring-up runs its stages in one order: `Thread` and the bring-up's stages ahead of the port's attach stand ahead of it, and the attach itself, every later stage of the bring-up, `Memory` and `Driver` stand at or behind it. The reading does not turn on `times`. A release held behind a start refused ahead of the attach leased no device, and reads `false`, as a release that ran to its end does. The reading is of the registration's leases alone: `false` does not show that a device the environment's probe reached ahead of the attach has lost its reach of the memory a held release keeps.
    #[must_use = "where this reads `true` the process is to stay alive"]
    pub fn held_unproven(&self) -> bool {
        use bringup::Stage as Up;
        let ahead = matches!(
            self.stage,
            Stage::Thread
                | Stage::Dataplane(
                    Up::Arena | Up::Environment | Up::Registration | Up::CallerAttach
                )
        );
        held_unproven(!ahead, &self.release)
    }
}

/// The refusal as one line for a log, under A REFUSAL'S LINE SAYS WHAT THE PROCESS OWES: the stage, its cause, and how the release behind it ended. A cause that is the bring-up's own error prints in its `Debug` form, under a stage of the bring-up and under `Thread` for an unreadable core or a thread allowed no CPU the environment can name; every other cause is worded. The line leaves out the stages' times, the stages the release ran and the cause of a hold, which the refusal's fields hold.
impl fmt::Display for StageRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the stage {:?} refused: ", self.stage)?;
        match &self.cause {
            Failure::Spawn(kind) => {
                write!(f, "the operating system gave no polling thread: {kind}")
            }
            Failure::Dataplane(error) => write!(f, "{error:?}"),
            Failure::Budget(exceeded) => short_of(f, "the client's memory", exceeded),
            Failure::Sources(refused) => write!(f, "{}", Worded(refused)),
            Failure::Driver(refused) => write!(f, "{}", Worded(refused)),
            #[cfg(test)]
            Failure::Awaited => f.write_str("the planted start gave up its wait for a READY"),
        }?;
        f.write_str("; the ")?;
        ended(f, &self.release, self.held_unproven())
    }
}

impl std::error::Error for StageRefusal {}

/// The refusal as one line for a log. A refused configuration reads as [`ConfigError`]'s own line, which opens with the field its error names, and a refused stage as [`StageRefusal`]'s; the already-started line says which earlier starts leave a process so.
impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(refused) => fmt::Display::fmt(refused, f),
            Self::Started => f.write_str(
                "an earlier start in this process spent or still holds the process's one native environment: a runtime that ran, a start that failed in or behind the environment's initialization, kept a mapping or unwound, or a start under way; this call took no native step",
            ),
            Self::Stage(refusal) => fmt::Display::fmt(refusal, f),
        }
    }
}

impl std::error::Error for StartError {}

impl StartError {
    /// A refused stage with what its start left.
    pub(crate) fn stage(
        stage: Stage,
        cause: Failure,
        release: Release<Infallible>,
        times: Vec<(bringup::Stage, u64)>,
    ) -> Self {
        Self::Stage(Box::new(StageRefusal {
            stage,
            cause,
            release,
            times,
        }))
    }
}

/// What a stop left.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "the report says whether the process is to stay alive: read `held_unproven`"]
pub struct StopReport {
    /// `Stopped`, the outcome of each request that had no terminal, behind the port's proven stop; a put that still waited in its entry there, which no turn had started, ends `NotStarted` instead. Absent where the release shows no proven stop whose proof the registration accepted: those requests got no outcome of the stop and end at their own deadlines.
    pub outcome: Option<driver::Outcome>,
    /// The bring-up's release: its stages in order where each completed, or the stage it is held at, with its cause and the stages that ran ahead of it. Nothing is held only where this reads a complete release.
    pub release: Release<Infallible>,
}

impl StopReport {
    /// Whether the stop's release is held with the port's stop unproven, so the device may still reach the memory the release kept: the process is then to stay alive until the host or the device is confirmed contained from outside. A stop's report stands behind a start that came up, and so behind the port's attach. A release held behind the port's proven stop, and one that ran to its end, read `false`.
    #[must_use = "where this reads `true` the process is to stay alive"]
    pub fn held_unproven(&self) -> bool {
        held_unproven(true, &self.release)
    }
}

/// The report as one line for a log: how the stop's release ended, in the words a refused stage's line ends with.
impl fmt::Display for StopReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the stop's ")?;
        ended(f, &self.release, self.held_unproven())
    }
}

/// One started hosted client: the one owner of its polling thread, not `Clone`. Dropping it stops it as [`stop`](Self::stop) does and discards the report: a service that wants to read the report calls `stop`.
///
/// Where a stop, the drop's among them, leaves its release held, the process keeps the memory of the held stage and of every stage behind it for its life, and where the port's stop stays unproven the supervisor holds the polling thread and the stop with it. Which hold binds the process turns on the port's stop, as the stop's report answers it: proven where the registration accepted the port's proof, in a release that ran to its end or one held behind the registration's undo. A release held at the undo itself reads as unproven whether or not the registration accepted the proof ahead of the hold, as where the teardown watchdog's thread cannot start or the unregistration refuses: the report errs to the safe side on purpose. A release held with that stop unproven, at a pool or at the undo among them, and a stop the supervisor holds, leave memory the device may still reach: the process and that memory are to stay alive until the host or the device is confirmed contained from outside, and neither the return of a call nor the drop of a handle is that confirmation. A release held behind the port's proven stop, at the port's close or a later stage, leaves the device stopped: its memory stays for the life of the process, and the process may end. The drop discards the report that tells the two apart.
///
/// # A process that ends with no stop
///
/// The stop runs where ordinary code reaches [`stop`](Self::stop) or drops the runtime, and nowhere else. A linked service ends with neither in four ways:
///
/// - a signal whose action ends the process: the process ends with no destructor run. `SIGTERM` under its default disposition is such a signal for a process that is not the first of its PID namespace. A default action that ignores or stops ends nothing, and the first process of a PID namespace takes no default action for a signal it has no handler for, `SIGTERM` among them, so its manager's stop reaches it only through a handler;
/// - [`std::process::exit`], which runs no destructor of a value that is alive, on the calling thread or on another;
/// - a runtime kept in a `static`, which nothing drops when the process ends;
/// - a panic in a build whose panics abort, which unwinds no frame.
///
/// In each the polling thread ends with the process inside the bring-up's call: the ordered release does not run, the port's stop is not proven, no request is given the stop's outcome and no report is read. The host is then left as a death by signal leaves it, which shows no return of its pages.
///
/// So a service is ended through a path on which its manager's stop reaches [`Runtime::stop`] in ordinary code: it takes the signal its manager sends in a handler or a waiting thread of its own, leaves its own loop, and calls `stop` from the frame that owns the runtime, ahead of its return from `main`. The runtime installs no signal handler of its own.
pub struct Runtime {
    shell: Arc<Shell>,
    /// The polling thread, until the stop joins it.
    thread: Option<JoinHandle<Release<Infallible>>>,
    times: Vec<(bringup::Stage, u64)>,
}

impl Runtime {
    /// A handle to the runtime's requests, for any thread.
    pub fn handle(&self) -> Handle {
        self.shell.handle()
    }

    /// The microseconds between the completions of the bring-up's stages, in the start's order, as [`StageRefusal::times`] states them: the first, the arena's, also holds the bring-up's own steps ahead of the arena's stage.
    pub fn stages(&self) -> &[(bringup::Stage, u64)] {
        &self.times
    }

    /// The reports the table refused over the polling thread's finished turns.
    #[cfg(test)]
    pub(crate) fn refused_reports(&self) -> u64 {
        self.shell.refused_reports()
    }

    /// The starts the polling thread's driver did not take and the table took back.
    #[cfg(test)]
    pub(crate) fn returned_starts(&self) -> u64 {
        self.shell.returned_starts()
    }

    /// The records the polling thread's passes read over its turns, as the shell counts them: the listed records each pass read and every record where a turn listed its requests anew. A start's or a cancel's lookup of its own entry is outside the count.
    #[cfg(test)]
    pub(crate) fn visited_records(&self) -> u64 {
        self.shell.visited_records()
    }

    /// Stops the runtime: closes admission, so every later `lend`, `get`, `invalidate` and `put` is refused `Stopped`; lets the polling thread leave the bring-up call, whose ordered release runs with the port handed back; joins the thread; and, where the port's stop was proven, ends each request that has no terminal `Stopped`, or `NotStarted` for a put that still waits in its entry. Completions stay readable through every handle, and a loan held across the stop stays valid, its put refused.
    ///
    /// The call returns behind the release. Where the port's stop stays unproven the port asks the supervisor to contain, and under the parking supervisor the polling thread is held for the life of the process: this call then does not return.
    ///
    /// Nothing calls this for a service: a signal that ends the process, `std::process::exit`, a runtime in a `static` and a panic that aborts each end the process with no stop, as [`Runtime`] states, so a service's own code brings its manager's stop here.
    ///
    /// # Panics
    ///
    /// With the polling thread's own panic, where it unwound.
    pub fn stop(mut self) -> StopReport {
        match self.end() {
            Some(Ok(report)) => report,
            Some(Err(panic)) => std::panic::resume_unwind(panic),
            // The thread stands until this call or the drop joins it, and this call consumes the runtime.
            None => unreachable!("a runtime is stopped once"),
        }
    }

    /// The stop's steps, once: `None` where the thread was joined before.
    fn end(&mut self) -> Option<thread::Result<StopReport>> {
        let thread = self.thread.take()?;
        self.shell.lock.close();
        Some(thread.join().map(|release| {
            // A STOP ENDS EVERY REQUEST ONCE ITS OUTCOME IS KNOWN: only a release that shows the port's stop proven lets the stop end the requests.
            let proven = proven(&release);
            if proven {
                self.shell.lock.stop();
            }
            StopReport {
                outcome: proven.then_some(driver::Outcome::Stopped),
                release,
            }
        }))
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // The drop takes the stop's path; a panic of the polling thread stays with that thread.
        let _ = self.end();
    }
}

/// Whether `release` shows the port's stop proven, which is where the registration accepted its proof. A release that ran to its end through the port's stop shows that, and so does a held release whose stages hold the registration's undo, which refuses while a leased device has not proved its stop. The port's stop stage alone shows a proof given, which a pool or the registration may still refuse. The stop's report and the client program's read of a held release both ask this, so the reading has one copy.
pub(super) fn proven(release: &Release<Infallible>) -> bool {
    match release {
        Ok(report) => report.stages.contains(&ReleaseStage::PortStop),
        Err(held) => held.ran.contains(&ReleaseStage::Undo),
    }
}

/// The one line a start writes on the error stream ahead of holding its thread where its refused stage reads [`held_unproven`](StageRefusal::held_unproven), or its stop's report does: the client program's start and a start through the C boundary pass the same text, so the one state reads as one line.
pub(super) const HELD_IN_REACH: &str =
    "the release of the client's dataplane held with its port's stop unproven";

/// Whether `release` is held with the port's stop unproven behind an attempted attach of the port, `attached`: the release is held and shows no proven stop of the port ([`proven`]), so the device may still reach the memory that release kept. The attach leases the device from the registration, whose undo asks for the device's stop proof from then on, so the reading stands from the attach and not from the port's start. This parks nothing and prints nothing: [`StageRefusal::held_unproven`] and [`StopReport::held_unproven`] each say whether their attach was attempted and ask this, and the client program's park, the C boundary's and the two printed lines read those two methods, so the rule has one copy.
fn held_unproven(attached: bool, release: &Release<Infallible>) -> bool {
    attached && release.is_err() && !proven(release)
}

/// Writes how `release` ended, the words a refused stage's line and a stop's report's line both end with, behind the caller's `the ` or `the stop's `. A REFUSAL'S LINE SAYS WHAT THE PROCESS OWES: the release ran to its end; or it is held with the port's stop unproven, `unproven`, and the process is to stay alive; or it is held behind the port's stop and the registration's undo, with no leased device left to reach the memory it keeps, and the process may end; or it is held and shows no stop of a port, behind a start refused ahead of the port's attach or an attach that took no lease, and the line says what that does not show. The last two are told apart by the port's stop among the stages the held release ran, not by [`proven`] alone: an attach that took no lease runs the registration's undo with no stop of a port.
fn ended(f: &mut fmt::Formatter<'_>, release: &Release<Infallible>, unproven: bool) -> fmt::Result {
    match release {
        Ok(_) => f.write_str("release ran to its end"),
        Err(held) if unproven => write!(
            f,
            "release is held at {:?} with the port's stop unproven: the device may still reach the memory the release kept, and the process is to stay alive until the host or the device is confirmed contained from outside",
            held.stage
        ),
        Err(held) if proven(release) && held.ran.contains(&ReleaseStage::PortStop) => write!(
            f,
            "release is held at {:?} with no leased device left to reach the memory it keeps, and the process may end",
            held.stage
        ),
        Err(held) => write!(
            f,
            "release is held at {:?} with no device leased and no stop of a port made: this does not show that a device the environment's probe reached has lost its reach of the memory it keeps",
            held.stage
        ),
    }
}

/// What the polling thread tells its starter, once: the bring-up stages' times where the driver stands over the lent transport, or why the start gave no runtime.
pub(crate) type Told = Result<Vec<(bringup::Stage, u64)>, StartError>;

/// The polling thread's own frame over its shell, which closes admission where the thread unwinds. No turn runs behind an unwind, so a request admitted then would have no answer but its deadline's; closed, each later `lend`, `get`, `invalidate` and `put` is refused `Stopped`, as behind a stop. A thread that returns leaves admission as it stands: a stop closed it, which is what ended the thread's loop, and a refused start has no handle.
struct Unwound<'s>(&'s Shell);

impl Drop for Unwound<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.lock.close();
        }
    }
}

/// Spawns the polling thread over `polling`, which gets the shell and the channel to its starter and returns the release's outcome, and waits for what it tells. A thread that tells a refusal has run its release by then, and is joined here. ADMISSION CLOSES WITH THE THREAD: a thread that unwinds closes admission as its frames go.
///
/// # Panics
///
/// With the polling thread's own panic, where it unwound ahead of telling.
pub(crate) fn spawn(
    shell: Arc<Shell>,
    polling: impl FnOnce(&Shell, &mpsc::Sender<Told>) -> Release<Infallible> + Send + 'static,
) -> Result<Runtime, StartError> {
    let (tell, told) = mpsc::channel();
    let spawned = {
        let shell = Arc::clone(&shell);
        thread::Builder::new()
            .name("kestrike-client".to_owned())
            .spawn(move || {
                let _unwound = Unwound(&shell);
                polling(&shell, &tell)
            })
    };
    let thread = spawned.map_err(|error| {
        let (cause, release) = (Failure::Spawn(error.kind()), Ok(ReleaseReport::default()));
        StartError::stage(Stage::Thread, cause, release, Vec::new())
    })?;
    match told.recv() {
        Ok(Ok(times)) => Ok(Runtime {
            shell,
            thread: Some(thread),
            times,
        }),
        Ok(Err(error)) => {
            // The release ran before the thread told; the join waits for the thread's last frames.
            let _ = thread.join();
            Err(error)
        }
        Err(mpsc::RecvError) => match thread.join() {
            Err(panic) => std::panic::resume_unwind(panic),
            // The thread tells before it returns, so a silent thread unwound.
            Ok(_) => unreachable!("the polling thread ended without telling its start"),
        },
    }
}

/// What a start's polling thread works with, built on that thread: the bring-up's stages, the arena's platform, the supervisor, the bound devices, the lock of their state directory where the start took one, the transport the thread lends its driver, and the start's observer.
pub(crate) struct Rig<S, P> {
    pub(crate) stages: S,
    pub(crate) platform: P,
    pub(crate) supervisor: Arc<dyn Supervisor>,
    pub(crate) mappings: Mappings,
    pub(crate) guard: Option<OwnerLock>,
    pub(crate) wire: Wire,
    pub(crate) observer: Box<dyn Observer>,
    /// What a case runs on the polling thread between two turns, with the time the thread waits to.
    #[cfg(test)]
    pub(crate) between: Box<dyn FnMut(u64)>,
    /// What a case reads where the body ends: the port's own report, and what crossed the silent transport where the rig lent it.
    #[cfg(test)]
    pub(crate) crossed: Box<dyn FnMut(BurstReport, Option<Tally>)>,
}

/// The transport a start's polling thread lends its driver. The choice is the rig's alone: [`Config`] has no field for it, and [`start`] builds the one rig whose wire is the port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wire {
    /// The port's own transport, the burst the bring-up lends. The public start lends this one, always.
    Port,
    /// A transport no datagram crosses, [`Silent`], for a start that is to open no session on an owner: the client program's, which proves a host's lifecycle and serves no request, and the cases over the scripted stages, whose port has no device behind it.
    Silent,
}

/// What a start's caller in this crate watches on the polling thread. The public start watches nothing.
pub(crate) trait Observer {
    /// Behind each acquisition stage of the bring-up that completed, in the start's order, behind the read of that stage's time and ahead of the clock read the next stage's time runs from.
    fn completed(&mut self, _stage: bringup::Stage) {}

    /// Where the release begins, with everything the start acquired still held; only a start that got behind the caller's attach is told.
    fn release_begins(&mut self) {}

    /// Behind the release, with the environment's native log where the stages kept it for their caller.
    fn released(&mut self, _native_log: Option<String>) {}
}

/// The observer of a start nobody watches.
impl Observer for () {}

/// The rig of the public start over `stages`: the lock of the mappings' directory and the mappings read under it, no observer, and the port's own transport lent to the driver. The mappings' directory, every directory above it and the file itself are held to the client program's rule of owner, [`trust`], ahead of the lock and on the descriptor that is decoded, and the inventory decoded to a client's, [`client_inventory`], ahead of the rig's return and so of every stage. The start holds its reservation of the process's one environment by then, so a second start is answered ahead of the lock, which its own earlier start may hold. [`start`] takes these steps over the process's native stages, and the cases take the same steps over the scripted ones.
///
/// # Errors
///
/// `Config`, naming `mappings`, where the starting thread's user, the kernel's overflow user ID or the mount table cannot be read, where the rule of owner refuses the directory, a directory above it or the file, where the path reads an entry of a proc file system, where the lock of the mappings' directory cannot be taken, where the file cannot be read under it or reads and is no inventory of this build's format, or where the mappings are no client's inventory: they record a storage controller, as an owner's do, or no network interface. Each refusal names the kind of its state. The lock is given back as this returns.
pub(crate) fn public<S, P>(
    config: &Config,
    stages: S,
    platform: P,
    supervisor: Arc<dyn Supervisor>,
) -> Result<Rig<S, P>, StartError>
where
    S: Stages<P>,
    P: Platform,
{
    let refused = |kind: MappingsKind, sentence: String| {
        StartError::Config(ConfigError::Mappings(MappingsRefusal { kind, sentence }))
    };
    let directory = config.mappings.parent().unwrap_or(&config.mappings);
    // ONE RULE OF OWNER: the inventory names the devices and the peers' next hops, so its directory, every directory above it and its own entry are held to the rule ahead of the lock, and the file to the rule on the descriptor whose bytes are decoded.
    let host = Host::system();
    let trusted = trust().map_err(|cause| refused(MappingsKind::Host, cause))?;
    let parent = private(&host, directory, trusted)
        .map_err(|cause| refused(cause.kind, format!("the mappings' directory: {cause}")))?;
    // The entry's refusal goes up whole: the rule's function named its kind and worded its sentence.
    outside_proc(&host, &parent.join(MAPPINGS_NAME))
        .map_err(|cause| StartError::Config(ConfigError::Mappings(cause)))?;
    let guard = OwnerLock::acquire(directory).map_err(|error| {
        refused(
            MappingsKind::Lock,
            format!("the lock of {directory:?}: {error}"),
        )
    })?;
    let mut ruled = true;
    let mappings = guard.mappings_where(|entry| {
        ruled = owned(entry, trusted);
        ruled
    });
    if !ruled {
        let rule =
            "is to be a regular file that root or this user owns and no other user can write";
        let sentence = format!("{:?} {rule}", config.mappings);
        return Err(refused(MappingsKind::File, sentence));
    }
    let mappings = mappings.map_err(|error| {
        let sentence = format!("{:?}: {error}; {BIND_WRITES}", config.mappings);
        refused(read_kind(&error), sentence)
    })?;
    // A CLIENT'S INVENTORY: the role is held here, on the mappings this start decoded, ahead of the rig's return and so of every stage.
    client_inventory(&mappings).map_err(|cause| {
        refused(
            MappingsKind::Role,
            format!("{:?}: {cause}", config.mappings),
        )
    })?;
    Ok(Rig {
        stages,
        platform,
        supervisor,
        mappings,
        guard: Some(guard),
        wire: Wire::Port,
        observer: Box::new(()),
        #[cfg(test)]
        between: Box::new(|_| {}),
        #[cfg(test)]
        crossed: Box::new(|_, _| {}),
    })
}

/// Holds the calling thread, a start's polling thread, to a CPU the native environment can name as its core, ahead of the bring-up's read of that CPU. The environment refuses a core at or above `limit`, its bound on a core's number, and the scheduler puts a new thread on any CPU its affinity allows. So a thread that is allowed a CPU at or above `limit` is bound here to one CPU below it: the one it runs on where that lies below the limit, else the lowest it is allowed below the limit. A thread whose allowed CPUs all lie below the limit is left as it is, and so is one whose affinity cannot be read: the bring-up's own read then decides, and the environment's initialization binds the thread to the core it names.
///
/// # Errors
///
/// A refusal at the thread's stage, with an unreadable core's cause, where the thread is allowed a CPU at or above `limit` and none below it, or where the binding is refused.
pub(super) fn placed(limit: u32) -> Result<(), StartError> {
    let Ok(allowed) = CpuSet::current() else {
        return Ok(());
    };
    let below = |cpu: usize| u32::try_from(cpu).is_ok_and(|cpu| cpu < limit);
    if allowed.cpus().all(below) {
        return Ok(());
    }
    let running = crate::soak::current_cpu().map(|cpu| cpu as usize);
    let running = running.filter(|&cpu| below(cpu) && allowed.contains(cpu));
    let bound = running
        .or_else(|| allowed.cpus().find(|&cpu| below(cpu)))
        .and_then(|core| CpuSet::from_cpus(&[core]))
        .is_some_and(|one| one.apply_current().is_ok());
    if bound {
        return Ok(());
    }
    let cause = Failure::Dataplane(bringup::StartError::Core);
    let release = Ok(ReleaseReport::default());
    Err(StartError::stage(Stage::Thread, cause, release, Vec::new()))
}

/// The process's native rig: [`public`] over the native stages, the running host's platform and the parking supervisor, built on the polling thread once that thread is [`placed`] on a CPU the native environment can name. The stages are the client program's, [`native_stages`](super::native_stages), in the form that keeps the environment's native log: their environment stage runs on the polling thread under the start's lock and with its arena mapped, while the starter waits on that thread with no bound, so it is to wait on no reader of standard error. The public start watches nothing, so the kept log ends with the stages and no line of it is written.
pub(super) fn native(config: &Config) -> Result<Rig<bringup::Native, LinuxPlatform>, StartError> {
    placed(sys::RTE_MAX_LCORE)?;
    let supervisor = Arc::new(super::Parked);
    public(config, super::native_stages(), LinuxPlatform, supervisor)
}

/// Starts one hosted client from `config` and returns once its polling thread holds the dataplane and the driver stands over it. It awaits no session: a request submitted while no owner answers ends `OwnerUnavailable`. The driver opens a session at its first turn, and again by its session policy, whose two values are the configuration's `backoff_ceiling_us` and `silence_floor_us`.
///
/// The checks of `config` run first, on the calling thread, and debit the completion table's entries, their buffers, records and waiters, to the start's budget; a budget short of that debit is refused as `Config`. The start then takes its reservation of the process's one environment, where a second start reads `Started`. The table is then allocated, the polling thread spawned, and the bring-up's stages run on that thread. The engine's client checks the receive view against the live transport, and its fetch boxes, inside its own construction, so those refusals come from the polling thread as the start's `Driver` stage, behind the ordered release of what the start acquired; the client's batch, its session caps' ranges and the session policy's two values are refused ahead of them, by the checks of `config`; the payload pool refuses a zero descriptor count at its own stage the same way.
///
/// A start that fails may be corrected and tried again in this process only where it ended ahead of the point at which the environment's initialization spends the process's one reservation: every `Config` refusal, a refused thread, and a refusal of the arena's stage or of the environment's own configuration whose release ran to its end. Behind that point, and behind a release that kept a mapping, a later start in the process reads [`StartError::Started`], so a retry needs a fresh process; the stage's name alone does not tell the two apart, since the environment's stage refuses on both sides of it.
///
/// The process that calls this owns the runtime: from this call until the process exits it is not to be forked, and every other process a service needs is created before it. Where a refused start's release is held, the process keeps the memory of the held stage and of every stage behind it, and where a port's stop stays unproven the supervisor holds the polling thread, so this call does not return. A hold with the port's stop unproven leaves memory the device may still reach, and the process is to stay alive until the host or the device is confirmed contained from outside; a release held behind the port's proven stop, which its stages show by the port's stop and the registration's undo behind it, leaves the device stopped and binds the process to nothing but that memory. A held release that shows no stop of a port, behind a start refused ahead of the port's attach or an attach that took no lease, leased no device; it does not show that a device the environment's probe reached has lost its reach of that memory.
///
/// # Errors
///
/// `Config` ahead of any native step; `Started` where an earlier start in the process spent or still holds the process's one native environment, a runtime that ran among them, also behind its stop; `Stage` for a stage that refused, behind the thread's join and the release.
///
/// Each is an error a service hands up: [`StartError`] and a handle's [`Refused`](super::Refused) implement [`std::error::Error`], so a function that returns a boxed error takes a refused start and a refused call with `?`, and each prints as one line.
///
/// A service reads `held_unproven` before its process ends behind a refused stage or behind its stop: [`StageRefusal::held_unproven`] on the refusal, [`StopReport::held_unproven`] on the stop's report. Where it reads `true` the device may still reach the memory the release kept, and the process is to stay alive until the host or the device is confirmed contained from outside. A `false` behind a held release is no proof that the memory is out of every device's reach: where the release shows no stop of a port, the refusal's line says that no device was leased and that a device the environment's probe reached is not shown to have lost its reach, and the example returns there, as the client program and a start through the C boundary do. A `start` that returns a refused stage has held no thread for it, and a dropped runtime discards its stop's report, so the example stops its runtime on every path that returns and reads both. Two exits read nothing: an early return or an unwind that drops the runtime, whose drop stops it and discards the report, and a panic of the polling thread, which this call and [`Runtime::stop`] resume on their caller ahead of any refusal or report. Behind such an unwind nothing shows the port's stop: a panic of the polling thread ran no release, and a drop's report is discarded. So the process stays alive as under containment, and the example's `run`, the function that owns the process, catches an unwind out of `serve` and stays alive. The read of a refused stage stands on the typed error, ahead of any conversion of it or context added to it: the `?` boxes the error, and a wrapper around the box hides the refused stage from a downcast of the outermost error, so the example reads it at the call. No print stands between a held result and its park, on the stop's path and on the refused start's: a print can fail and unwind, and the process would end where it is to stay alive. So the example keeps a refused call's error behind the stop and gives its line up where the stop holds.
///
/// ```no_run
/// use kestrike::native::hosted::{Config, Handle, StartError, start};
///
/// type Handed = Result<(), Box<dyn std::error::Error>>;
///
/// fn serve(config: Config, key: [u8; 32]) -> Handed {
///     // The refused stage is read on the typed error, ahead of the `?` that boxes it.
///     let runtime = start(config).inspect_err(owed)?;
///     let got = get(&runtime.handle(), key);
///     // The stay-alive decision comes first; a held release that binds the process to no more than its memory prints behind it.
///     let report = runtime.stop();
///     if report.held_unproven() {
///         stay_alive();
///     }
///     if report.release.is_err() {
///         eprintln!("{report}");
///     }
///     got
/// }
///
/// fn owed(refused: &StartError) {
///     if let StartError::Stage(refusal) = refused {
///         if refusal.held_unproven() {
///             stay_alive();
///         }
///     }
/// }
///
/// fn get(handle: &Handle, key: [u8; 32]) -> Handed {
///     let now_us = handle.now_us();
///     let submitted = handle.get(key, now_us, now_us + 1_000_000)?;
///     // A service reads the request's outcome from what `wait` returns; the example drops it.
///     let _ = handle.wait(submitted.ticket);
///     Ok(())
/// }
///
/// fn run(config: Config, key: [u8; 32]) {
///     // This function owns the process. Behind an unwind out of `serve` nothing shows the port's stop, so it stays alive.
///     let served = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| serve(config, key)));
///     match served {
///         Ok(Ok(())) => {}
///         Ok(Err(error)) => eprintln!("{error}"),
///         Err(_) => stay_alive(),
///     }
/// }
///
/// fn stay_alive() -> ! {
///     loop {
///         std::thread::park();
///     }
/// }
/// ```
///
/// # Panics
///
/// With the polling thread's own panic, where it unwound ahead of telling its starter what the start gave.
pub fn start(config: Config) -> Result<Runtime, StartError> {
    start_launched(start_reserved(config)?)
}

/// The first half of [`start`]: [`reserved`] under the reservation of the process's one environment.
pub(super) fn start_reserved(config: Config) -> Result<HeldStart, StartError> {
    reserved(config, Environment::reserve)
}

/// The second half of [`start`]: [`launched`] over the process's native rig, [`native`].
pub(super) fn start_launched(held: HeldStart) -> Result<Runtime, StartError> {
    launched(held, native)
}

/// [`start`] over the rig `rig` builds on the polling thread, under the reservation of the process's one environment that `reserve` gives: the start's two halves, [`reserved`] and then [`launched`] over what it holds.
pub(crate) fn start_over<S, P>(
    config: Config,
    reserve: impl FnOnce() -> Option<Reservation<'static>>,
    rig: impl FnOnce(&Config) -> Result<Rig<S, P>, StartError> + Send + 'static,
) -> Result<Runtime, StartError>
where
    S: Stages<P>,
    P: Platform,
{
    launched(reserved(config, reserve)?, rig)
}

/// A start between its two halves: the configuration that passed its checks, with the one debit of its table's entries, and the reservation of the process's one environment. No table, no shell and no polling thread stands yet, and no native step was taken. Between [`reserved`] and [`launched`] a caller may only prepare storage of its own. The value is made by [`reserved`] alone, is not `Clone` and has no default, so one validation and one reservation stand behind the one start [`launched`] builds from it. Dropped, it gives the reservation back by the reservation's own drop, and the process's start is unspent.
pub(super) struct HeldStart {
    valid: Valid,
    reservation: Reservation<'static>,
}

/// The first half of a start: the configuration's checks, then the reservation of the process's one environment that `reserve` gives.
///
/// ONE START IN A PROCESS: `reserve` is called once, on the calling thread, behind the configuration's checks and ahead of the table's allocation and the thread's spawn, so a second start reads `Started` with nothing built.
///
/// # Errors
///
/// `Config` for a configuration its checks refuse, with `reserve` not called; `Started` where `reserve` gives no reservation.
pub(super) fn reserved(
    config: Config,
    reserve: impl FnOnce() -> Option<Reservation<'static>>,
) -> Result<HeldStart, StartError> {
    // THE TABLE'S ENTRIES ARE CHARGED FIRST: the checks debited them to the budget the validated value carries, and its one consuming call builds the table from the same entries and caps and hands on what was charged.
    let valid = config.validate().map_err(StartError::Config)?;
    let reservation = reserve().ok_or(StartError::Started)?;
    Ok(HeldStart { valid, reservation })
}

/// The second half of a start: the table, the shell and the polling thread, over the rig `rig` builds on that thread, from what `held` holds. The reservation goes to the polling thread and on to the bring-up, which takes none of its own; it is given back where the thread is refused or `rig` refuses, since nothing is mapped by then.
///
/// # Errors
///
/// `Stage` for a stage that refused, the polling thread's own among them, and whatever `rig` refuses with.
pub(super) fn launched<S, P>(
    held: HeldStart,
    rig: impl FnOnce(&Config) -> Result<Rig<S, P>, StartError> + Send + 'static,
) -> Result<Runtime, StartError>
where
    S: Stages<P>,
    P: Platform,
{
    let HeldStart { valid, reservation } = held;
    let (table, charged) = valid.table();
    let shell = Shell::new(table);
    spawn(shell, move |shell, tell| {
        polling(&charged, reservation, shell, tell, rig)
    })
}

/// The sentence that says which program writes a mappings file, behind each line of a file a start could take no current inventory from: one it could not read or decode, and one written on another instance or during another boot. Each of those is a state of the file, and a bind into a directory that holds no record writes a current one.
const BIND_WRITES: &str =
    "`kestrike-bind` writes this file when it binds this host's network device";

/// The kind of a file the read under the lock gave no inventory of, by the mappings' own error: a file that cannot be read, or one that reads and is no inventory of this build's format. That read holds no file to a host or a boot, so it returns neither of the two errors of a file written elsewhere; both read as `Stale` all the same.
fn read_kind(error: &MappingsError) -> MappingsKind {
    match error {
        MappingsError::Io(_) => MappingsKind::Unread,
        MappingsError::Format(_) | MappingsError::Version => MappingsKind::Format,
        MappingsError::Instance | MappingsError::Boot => MappingsKind::Stale,
    }
}

/// The bring-up's refusal of an inventory as its kind and the text behind the file's path. Its check of the running host names one of three states. The file was written on another instance, or during another boot: each reads as the mappings' own sentence of it, with the sentence on the program that writes the file, and both are one kind, an inventory that is not this host's from this boot. Or the running host's own instance ID or boot ID cannot be read, so no file can be held to this host and this boot: a state of the host, which a new bind does not correct, so that sentence stands alone and the state has a kind of its own. Any other refusal keeps the bring-up's own form under the kind of the two files: the check holds an inventory to this host and this boot and to nothing else.
fn unheld(error: &DataplaneError) -> (MappingsKind, String) {
    match error {
        DataplaneError::Inventory("instance") => (
            MappingsKind::Stale,
            format!("{}; {BIND_WRITES}", MappingsError::Instance),
        ),
        DataplaneError::Inventory("boot") => (
            MappingsKind::Stale,
            format!("{}; {BIND_WRITES}", MappingsError::Boot),
        ),
        DataplaneError::Inventory("host") => (
            MappingsKind::Identity,
            "the running host's own instance ID or boot ID cannot be read, so the file cannot be held to this host and this boot".to_owned(),
        ),
        other => (
            MappingsKind::Stale,
            format!("the bring-up refused the inventory: {other:?}"),
        ),
    }
}

/// The polling thread: builds the rig, runs the bring-up with the runtime's body under the start's `reservation`, tells the starter once, and returns the release's outcome. Behind a held release the lock of the mappings' directory stays with the process: the port may keep its device. It stays with the process as well where the bring-up, a stage, a hook or the body unwinds: the bring-up then runs no release stage and leaves the port, the pools and the arena held, and this thread's caller outlives the unwind.
fn polling<S, P>(
    charged: &Charged,
    reservation: Reservation<'static>,
    shell: &Shell,
    tell: &mpsc::Sender<Told>,
    rig: impl FnOnce(&Config) -> Result<Rig<S, P>, StartError>,
) -> Release<Infallible>
where
    S: Stages<P>,
    P: Platform,
{
    // A starter that is gone has no use for what the thread tells.
    let tell = |told: Told| drop(tell.send(told));
    let mut rig = match rig(&charged.config) {
        Ok(rig) => rig,
        Err(error) => {
            tell(Err(error));
            return Ok(ReleaseReport::default());
        }
    };
    // THE LOCK OUTLIVES AN UNWIND: the lock of the mappings' directory leaves the frames an unwind drops here, ahead of the bring-up, and is given back below only behind a release that ran to its end.
    let guard = ManuallyDrop::new(rig.guard.take());
    let mut timed = Timed {
        clock: Instant::now(),
        times: Vec::new(),
        observer: rig.observer,
    };
    // The one budget of the one build of the runtime's life: it holds the table's entries, and the stages, the client's memory and the driver charge it behind them.
    let mut budget = charged.budget;
    #[cfg(test)]
    let (mut between, mut crossed) = (rig.between, rig.crossed);
    #[cfg(not(test))]
    let between = |_: u64| {};
    let wire = rig.wire;
    let Ended { body, release } = run(
        &mut rig.stages,
        &charged.config.dataplane.config(),
        &rig.mappings,
        Some(reservation),
        rig.supervisor,
        rig.platform,
        &mut budget,
        &mut timed,
        |dataplane, timed| {
            let Dataplane {
                transport,
                view,
                arena,
                budget,
                ..
            } = dataplane;
            // The release board is made here for this one driver, so it carries no lease of an earlier client, and it stands in this frame, which outlives the driver that borrows it.
            let releases = Releases::new(charged.config.clients[0].caps.slots, budget);
            // THE TRANSPORT IS ON LOAN: it stays this frame's, and its port goes back to the release whatever the driver's construction answers.
            let mut burst = transport;
            let served = match &releases {
                Ok(releases) => {
                    let lent = || tell(Ok(timed.times.clone()));
                    let parts = Parts {
                        view,
                        releases,
                        arena,
                    };
                    let between = |until_us| between(until_us);
                    let nonce = crate::entropy::os_entropy;
                    let served = match wire {
                        Wire::Port => {
                            let served = serve(
                                charged,
                                shell,
                                OnLoan::port(&mut burst),
                                parts,
                                budget,
                                nonce,
                                lent,
                                between,
                            );
                            #[cfg(test)]
                            crossed(burst.report(), None);
                            served
                        }
                        // The burst stands in this frame untouched: no datagram of this driver reaches the port, and none of the port's reaches the driver. The silent transport reports the port's receive ring.
                        Wire::Silent => {
                            #[cfg(not(test))]
                            let mut silent = Silent::beside(&burst);
                            #[cfg(test)]
                            let mut silent = Tallied::over(Silent::beside(&burst));
                            let served = serve(
                                charged,
                                shell,
                                OnLoan::plain(&mut silent),
                                parts,
                                budget,
                                nonce,
                                lent,
                                between,
                            );
                            #[cfg(test)]
                            crossed(burst.report(), Some(silent.tally));
                            served
                        }
                    };
                    #[cfg(test)]
                    returned(shell, charged, view, releases);
                    served
                }
                Err(exceeded) => Err((Stage::Memory, Failure::Budget(*exceeded))),
            };
            (Returned::Port(burst.into_port()), served)
        },
    );
    // The release ran, or holds: the stages' native log, where they kept one, goes to the start's observer ahead of what the thread tells.
    (timed.observer).released(Stages::<P>::native_log(&mut rig.stages));
    let failed = match body {
        Ok(Ok(())) => None,
        Ok(Err(failed)) => Some(failed),
        Err(bringup::StartError::Second) => {
            tell(Err(StartError::Started));
            None
        }
        // The inventory is the mappings' own content, judged ahead of every stage; the bring-up gave the start's reservation back behind it.
        Err(bringup::StartError::Inventory(error)) => {
            let path = &charged.config.mappings;
            let (kind, cause) = unheld(&error);
            let sentence = format!("{path:?}: {cause}");
            let refusal = MappingsRefusal { kind, sentence };
            tell(Err(StartError::Config(ConfigError::Mappings(refusal))));
            None
        }
        Err(error) => {
            let stage = error.stage().map_or(Stage::Thread, Stage::Dataplane);
            Some((stage, Failure::Dataplane(error)))
        }
    };
    if let Some((stage, cause)) = failed {
        let refused = StartError::stage(stage, cause, release.clone(), timed.times);
        tell(Err(refused));
    }
    if release.is_ok() {
        drop(ManuallyDrop::into_inner(guard));
    }
    release
}

/// The runtime's own stage beside the port: it leases no device, reads its clock behind each acquisition stage, and tells the start's observer of each stage and of the release's beginning.
struct Timed {
    clock: Instant,
    times: Vec<(bringup::Stage, u64)>,
    observer: Box<dyn Observer>,
}

impl<P: Platform> CallerStage<P> for Timed {
    type Error = Infallible;

    fn attach(&mut self, _: &mut ArenaRegistration<'_>) -> Result<(), Infallible> {
        Ok(())
    }

    fn check(&mut self, _: &ArenaRegistration<'_>, _: &BufferArena<P>) -> Result<(), Infallible> {
        Ok(())
    }

    fn stop(&mut self) -> Result<Option<DeviceStopped>, Infallible> {
        self.observer.release_begins();
        Ok(None)
    }

    fn detach(&mut self, _: &Unregistered<'_>) -> Result<(), Infallible> {
        Ok(())
    }

    fn completed(&mut self, stage: bringup::Stage) {
        let now = Instant::now();
        let took = u64::try_from((now - self.clock).as_micros()).unwrap_or(u64::MAX);
        self.times.push((stage, took));
        self.observer.completed(stage);
        // The next stage's time runs from behind what the observer did.
        self.clock = Instant::now();
    }
}

/// A transport's reclaim in its two halves: the cleanup that returns what the device finished, and the service with the recovery.
type Halves<D> = (fn(&mut D), fn(&mut D));

/// A transport on loan to the driver. The driver's client takes its transport by value and drops it where its construction refuses, and the bring-up's release needs the port back whatever that construction answers, so the polling thread lends the transport and keeps it: the body keeps the loan, and the driver's transport is a shared borrow of it, which reaches the transport for one call at a time.
///
/// AN ANSWER COMES AHEAD OF THE PORT'S RECOVERY: the loan records a reclaim that a poll of the driver asks for, and the body makes it through [`reclaim_owed`](Self::reclaim_owed), behind the turn's publication. Where the transport's reclaim comes in two halves, the poll's ask makes the first at once, the cleanup that returns what the device finished, and the body makes the second, the service that can recover the port.
///
/// A SEND REPORTS WHAT THE DEVICE MAY HOLD: where the transport's send set aside, as one its device may have taken, the frame behind the prefix it reports, the loan reports that frame to the driver as taken. Such a frame is not the driver's to send again: the engine reads a frame no send took as one to offer again, and for an invalidate under a new request number, so the owner could apply one ticket's purge twice. The request behind a frame reported so waits for the owner's reply, and ends at its deadline where the device never sent it.
pub(crate) struct OnLoan<'t, D> {
    /// The transport, borrowed for one call at a time: by the driver's calls, at its build and inside a turn, and by the body between two turns.
    transport: RefCell<&'t mut D>,
    /// Whether the send that just returned its prefix set aside the frame behind it.
    set_aside: fn(&D) -> bool,
    /// Whether a poll asked for a reclaim that the body has not made.
    owed: Cell<bool>,
    /// The transport's reclaim in its two halves, where it has them: the cleanup that returns what the device finished, which each poll's ask makes at once, and the service with the recovery, which the body makes behind the turn. A transport with none has its whole reclaim made behind the turn.
    halves: Option<Halves<D>>,
}

impl<'t, D> OnLoan<'t, D> {
    /// `transport` on loan, with `set_aside` as its word, behind each send that returned a prefix, on whether it set aside the frame behind that prefix as one its device may have taken.
    pub(crate) fn new(transport: &'t mut D, set_aside: fn(&D) -> bool) -> Self {
        Self {
            transport: RefCell::new(transport),
            set_aside,
            owed: Cell::new(false),
            halves: None,
        }
    }

    /// `transport` on loan, for a transport that sets no frame aside: each frame its send does not report taken stays with the driver.
    pub(crate) fn plain(transport: &'t mut D) -> Self {
        Self::new(transport, |_| false)
    }

    /// This loan for a transport whose reclaim comes in two halves: `returns`, the cleanup that returns what the device finished, and `service`, the service with the recovery.
    pub(crate) fn halved(self, returns: fn(&mut D), service: fn(&mut D)) -> Self {
        let halves = Some((returns, service));
        Self { halves, ..self }
    }

    /// Makes one reclaim of the transport where a poll of the driver asked for it since the last call, whatever the count of polls that asked, and returns at once where none asked: the service alone where the reclaim comes in two halves, since each poll's ask made the cleanup, and the whole reclaim where it does not. The body calls it between two turns, where no call of the driver borrows the transport.
    pub(crate) fn reclaim_owed<'a>(&self)
    where
        D: Datagrams<'a>,
    {
        if self.owed.replace(false) {
            let mut transport = self.transport.borrow_mut();
            match self.halves {
                Some((_, service)) => service(&mut transport),
                None => transport.reclaim(),
            }
        }
    }
}

impl<'t, 'b, P: Port> OnLoan<'t, Burst<'b, P>> {
    /// The port's burst on loan. The burst sets aside the first frame of a post its device may have taken and is poisoned by it: it refuses every later send until a recovery settles that frame, so a send that returns a prefix from a poisoned burst is the one that set the frame aside. Its reclaim comes in two halves: the transmit cleanup, which stays inside the driver's poll, and the service that reads a reset and recovers the port, which the body makes behind the turn.
    pub(crate) fn port(burst: &'t mut Burst<'b, P>) -> Self {
        Self::new(burst, Burst::poisoned).halved(Burst::tx_returns, |burst| {
            burst.service();
        })
    }
}

/// The driver's side of the loan: each call borrows the transport for that call alone.
impl<'a, D: Datagrams<'a>> Datagrams<'a> for &OnLoan<'_, D> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        self.transport.borrow_mut().receive(pool, into, meta)
    }

    fn rx_ring(&self) -> u32 {
        self.transport.borrow().rx_ring()
    }

    /// AN ANSWER COMES AHEAD OF THE PORT'S RECOVERY: records that a poll asked, for the body's [`OnLoan::reclaim_owed`] to make the reclaim, and makes at once the cleanup of a transport whose reclaim comes in two halves, so what the device finished returns between the poll's sends and the turn's offers.
    fn reclaim(&mut self) {
        self.owed.set(true);
        if let Some((returns, _)) = self.halves {
            returns(&mut self.transport.borrow_mut());
        }
    }

    fn egress_exceeded(&mut self) -> Option<u64> {
        self.transport.borrow_mut().egress_exceeded()
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        let mut transport = self.transport.borrow_mut();
        let taken = transport.send(batch)?;
        // A SEND REPORTS WHAT THE DEVICE MAY HOLD: the frame behind the prefix is one the device may have taken, so it is reported taken with the prefix.
        let held = (self.set_aside)(&transport) && taken < batch.len();
        Ok(taken + usize::from(held))
    }
}

/// The key function of a runtime with one slot: every key is the one owner's.
fn one_slot(_: &[u8; 32], _: u32) -> u32 {
    0
}

/// A transport no datagram crosses, in the place of a port: its receive hands in none, and its send takes none of what it is offered, which stays with the driver. A driver over it speaks to no peer and hears none, so its session never opens and each request it is given ends `OwnerUnavailable` or at its deadline. It reports the receive ring of the port it stands in for, so the engine's client holds the control reserve to that ring, as it does over the port itself: a start over the silent transport takes no reserve that a start over the port refuses.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Silent {
    rx_ring: u32,
}

impl Silent {
    /// The silent transport in the place of `port`, whose receive ring it reports.
    pub(crate) fn beside<'a>(port: &impl Datagrams<'a>) -> Self {
        Self {
            rx_ring: port.rx_ring(),
        }
    }
}

impl<'a> Datagrams<'a> for Silent {
    fn receive<'p>(
        &mut self,
        _: &'p PacketPool<'a>,
        _: &mut [Option<PacketLease<'p>>],
        _: &mut [Received],
    ) -> Result<usize, DatagramError> {
        Ok(0)
    }

    fn rx_ring(&self) -> u32 {
        self.rx_ring
    }

    fn reclaim(&mut self) {}

    fn send(&mut self, _: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        Ok(0)
    }
}

/// What a case counted across a transport: the datagrams its sends were offered and took, and the datagrams its receives handed in.
#[cfg(test)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    pub(crate) offered: u64,
    pub(crate) taken: u64,
    pub(crate) handed_in: u64,
}

/// A transport with a case's tally of what crosses it: every call goes to the transport as it is, and the tally reads what the transport answered.
#[cfg(test)]
struct Tallied<D> {
    transport: D,
    tally: Tally,
}

#[cfg(test)]
impl<D> Tallied<D> {
    fn over(transport: D) -> Self {
        Self {
            transport,
            tally: Tally::default(),
        }
    }
}

#[cfg(test)]
impl<'a, D: Datagrams<'a>> Datagrams<'a> for Tallied<D> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        let handed_in = self.transport.receive(pool, into, meta)?;
        self.tally.handed_in += handed_in as u64;
        Ok(handed_in)
    }

    fn rx_ring(&self) -> u32 {
        self.transport.rx_ring()
    }

    fn reclaim(&mut self) {
        self.transport.reclaim();
    }

    fn egress_exceeded(&mut self) -> Option<u64> {
        self.transport.egress_exceeded()
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        self.tally.offered += batch.len() as u64;
        let taken = self.transport.send(batch)?;
        self.tally.taken += taken as u64;
        Ok(taken)
    }
}

/// What the transport's owner lends the runtime's body beside the transport: the receive view, the release board, which stands in the owner's frame for the driver's life, and the arena whose `ReadResponse` pool gives the source slots.
pub(crate) struct Parts<'m, P: Platform> {
    pub(crate) view: &'m PacketPool<'m>,
    pub(crate) releases: &'m Releases,
    pub(crate) arena: &'m BufferArena<P>,
}

/// The source slots of the runtime's one uploading client: every `ReadResponse` buffer of the lent arena, up to the 65,536 a frame's slot index names. The count is the pool's, so a service sets it by sizing that pool, and no other field of the configuration names it.
pub(crate) fn source_slots<P: Platform>(arena: &BufferArena<P>) -> u32 {
    (arena.config().pool(PoolKind::ReadResponse).count).min(1 << 16)
}

/// A case's read of what the body left behind its return, noted in the shell: the data leases the receive view still counts, and the receive boxes the release board still counts as reserved, read through a fetch core built over that board once the driver is gone. The call stands behind the body's return, with the driver dropped, and ahead of the release of the pools.
#[cfg(test)]
pub(crate) fn returned(
    shell: &Shell,
    charged: &Charged,
    view: &PacketPool<'_>,
    releases: &Releases,
) {
    let mut budget = EngineBudget::new(usize::MAX);
    let reserved = (charged.endpoint.request_table(&mut budget).ok())
        .and_then(|table| ClientRequests::new(table, releases, &mut budget).ok())
        .and_then(|mut requests| {
            let fetch = charged.config.clients[0].fetch;
            let core = FetchCore::new(fetch, &mut requests, &mut budget).ok()?;
            Some(core.reserved())
        });
    shell.left(LeftBehind {
        data_leases: view.report().data,
        reserved,
    });
}

/// The runtime's body over a lent transport: charges and builds the polling side's storage, builds the source slots, the shard routes and the driver over `transport`, once, under `budget`; calls `lent`; and turns the driver until admission closes, making behind each turn the reclaim its polls asked for and calling `between` with the turn's wake time ahead of the wait. The transport stays the caller's throughout, and the driver is dropped here, with every lease it took returned inside its own turns.
///
/// # Errors
///
/// The memory's or the driver's stage with its refusal; `lent` was then not called.
#[expect(
    clippy::too_many_arguments,
    reason = "what the transport's owner lends, the boot nonce's source, the starter's signal and the hook between two turns"
)]
pub(crate) fn serve<'m, D: Datagrams<'m>, P: Platform>(
    charged: &Charged,
    shell: &Shell,
    transport: OnLoan<'_, D>,
    parts: Parts<'m, P>,
    budget: &mut EngineBudget,
    nonce: impl FnOnce(&mut [u8; 16]) -> Result<(), EntropyError>,
    lent: impl FnOnce(),
    mut between: impl FnMut(u64),
) -> Result<(), (Stage, Failure)> {
    let config = &charged.config;
    let memory = |cause| (Stage::Memory, cause);
    // THE POLLING SIDE'S STORAGE IS CHARGED: its records, its list and its two vectors are debited ahead of their allocation, first of what this body charges.
    let mut polling = Polling::new(config.entries, config.idle_sleep_us, budget)
        .map_err(|exceeded| memory(Failure::Budget(exceeded)))?;
    let slots = source_slots(parts.arena);
    let sources = (sources(parts.arena, slots, budget))
        .map_err(|refused| memory(Failure::Sources(refused)))?;
    // The table holds what the driver's build asks for the configuration's slots and clients: a place for the declared shard, which the driver's build holds as its last refusal, ahead of its first turn, and one spare place, which the first other shard that reaches the table takes.
    let routes = routes_needed(config.slots.len(), config.clients.len());
    let routes = NonZeroU32::new(u32::try_from(routes).unwrap_or(u32::MAX));
    let routes = ShardRoutes::new(routes.unwrap_or(NonZeroU32::MIN), budget)
        .map_err(|exceeded| memory(Failure::Budget(exceeded)))?;
    // The configuration's checks leave one slot that holds endpoint 0 alone under a shard number. A list that holds a zero, which those checks refuse, is no slot list of the driver's.
    let slots = (config.slots()).ok_or((Stage::Driver, Failure::Driver(DriverError::Slots)))?;
    // The start's one fill serves the driver's one client: the driver draws one boot nonce for each client it builds, and its memory here holds one. A second call has no fill left and no nonce's bytes to hand out twice: it is answered as a fill of no byte, which refuses the build at the driver's stage.
    let mut nonce = Some(nonce);
    let nonce = |filled: &mut [u8; 16]| match nonce.take() {
        Some(fill) => fill(filled),
        None => Err(EntropyError::Unavailable { code: 0 }),
    };
    let mut driver = Driver::new(
        DriverConfig {
            clients: &config.clients,
            entries: config.entries,
            limits: config.limits(),
            // THE SLOT'S SHARD IS DECLARED: the list is the configuration's, under its declared number.
            slots: &slots,
            key_function: one_slot,
            // The session policy is the configuration's own two values, which its checks judged ahead of every stage.
            policy: config.policy(),
        },
        DriverMemory {
            receive: parts.view,
            endpoint: charged.endpoint,
            peers: vec![PeerMemory {
                releases: parts.releases,
                sources,
            }],
            routes: Arc::new(routes),
        },
        &transport,
        &[KeyEntry {
            principal: config.principal,
            key: config.key.bytes(),
        }],
        config.key_epoch,
        budget,
        nonce,
    )
    .map_err(|refused| (Stage::Driver, Failure::Driver(refused)))?;
    #[cfg(test)]
    if planted(Plant::AwaitsReady) {
        // The planted wait's turns make their reclaims as the loop's do.
        let mut between = |until_us| {
            transport.reclaim_owed();
            between(until_us);
        };
        polling.await_ready(&mut driver, shell, &mut between)?;
    }
    lent();
    while let Some(until_us) = polling.turn(&mut driver, shell) {
        // AN ANSWER COMES AHEAD OF THE PORT'S RECOVERY: the turn has published what it decided and holds no lock of the table's, so the reclaim its polls asked for runs here, once, ahead of the thread's wait.
        transport.reclaim_owed();
        // A case's witness of the received fragments the engine holds: the receive view's data leases as this turn left them.
        #[cfg(test)]
        shell.leased(parts.view.report().data);
        between(until_us);
        shell.lock.idle(until_us);
    }
    // A control's planted defect: the driver's destructor does not run, so the leases it holds stay out.
    #[cfg(test)]
    if planted(Plant::DriverKept) {
        std::mem::forget(driver);
    }
    Ok(())
}

/// A deliberate defect a negative control plants in the polling side, one at a time on the polling thread.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    /// The start waits for an owner's READY before it tells its starter.
    AwaitsReady,
    /// A terminal the driver decided is stamped with its request's deadline.
    DeadlineStamped,
    /// The stop ends each put the driver holds `NotStarted`: the polling side hands the driver a copy of each put's buffer and keeps the start's own for that terminal.
    StopNotStarted,
    /// The polling side reports each terminal and each retirement under the key of an earlier request of its entry.
    StaleKey,
    /// The driver refuses the first start it is offered, once.
    Untaken,
    /// The driver refuses the first start it is offered, once, and the polling side returns that start under the key of an earlier request of its entry.
    UntakenStale,
    /// The polling side reports each terminal over a buffer of its own in place of its start's.
    OtherBuffer,
    /// The body returns without running its driver's destructor.
    DriverKept,
}

#[cfg(test)]
thread_local! {
    /// The defect planted on this polling thread.
    pub(crate) static PLANT: std::cell::Cell<Option<Plant>> = const { std::cell::Cell::new(None) };
}

/// Whether `plant` stands on this thread.
#[cfg(test)]
fn planted(plant: Plant) -> bool {
    PLANT.get() == Some(plant)
}

/// `terminal` as the driver decided it, or, under the planted defect, stamped with its request's deadline.
#[cfg(test)]
fn stamped(mut terminal: driver::Terminal, deadline_us: u64) -> driver::Terminal {
    if planted(Plant::DeadlineStamped) {
        terminal.decided_us = deadline_us;
    }
    terminal
}

/// `started` as its start carried it, or, under the planted defect, the key of the request its entry held before.
#[cfg(test)]
fn stale(mut started: Started) -> Started {
    if planted(Plant::StaleKey) {
        started.generation -= 1;
    }
    started
}

/// `submit` as its start carried it, or, under the planted stop, a put's submit over a copy of its buffer, with the start's own buffer beside it for the terminal the planted stop writes.
#[cfg(test)]
fn swapped(mut submit: driver::Submit) -> (driver::Submit, Option<Box<[u8]>>) {
    if !planted(Plant::StopNotStarted) || !matches!(submit.request, driver::Request::Put { .. }) {
        return (submit, None);
    }
    let copy = submit.buffer.clone();
    let kept = std::mem::replace(&mut submit.buffer, copy);
    (submit, Some(kept))
}

/// The planted refusal of a start, taken off this thread so that it stands once: `Untaken` or `UntakenStale`, or `None` where neither stands.
#[cfg(test)]
fn untaken() -> Option<Plant> {
    let plant = (PLANT.get()).filter(|plant| matches!(plant, Plant::Untaken | Plant::UntakenStale));
    if plant.is_some() {
        PLANT.set(None);
    }
    plant
}

/// `terminal` as the driver decided it, or, under the planted defect, the same ending over a buffer of the polling side's own; the start's buffer is dropped with the driver's terminal.
#[cfg(test)]
fn rebuffered(terminal: driver::Terminal) -> driver::Terminal {
    if !planted(Plant::OtherBuffer) {
        return terminal;
    }
    let own = driver::Submit {
        key: [0; 32],
        request: driver::Request::Get,
        intended_us: terminal.intended_us,
        attempted_us: terminal.attempted_us,
        deadline_us: 0,
        buffer: vec![0; 1].into_boxed_slice(),
    };
    driver::Terminal::of(own, terminal.outcome, terminal.decided_us)
}

/// What the polling side holds for one entry of the table: the driver's operation behind the entry's request.
struct Driven {
    /// The key the request's start carried, under which this side reports.
    started: Started,
    id: OperationId,
    /// Whether the admission was published.
    admitted: bool,
    /// Whether the terminal was published; the entry then waits for the engine's request to retire.
    ended: bool,
    /// The request's deadline, for the planted defects.
    #[cfg(test)]
    asked: u64,
    /// Under the planted stop, the buffer a put's start came with, while the driver holds a copy of it.
    #[cfg(test)]
    kept: Option<Box<[u8]>>,
}

/// The polling side of one runtime: the operations the driver holds for the table's entries, and the turn that moves requests in and terminals out.
pub(crate) struct Polling {
    /// The driven request of each entry, by the entry's number, which a cancel names.
    driven: Box<[Option<Driven>]>,
    /// The entries whose record in `driven` holds a request, each once, in entry order: what a turn's pass reads.
    outstanding: Vec<u32>,
    work: Vec<Work>,
    reports: Vec<Report>,
    idle_sleep_us: u64,
}

impl Polling {
    /// The bytes the allocator is asked for the polling side of a table of `entries`: one record of a driven request for each entry, one place for each entry in the list of the driven ones, and the room of the two vectors a turn fills, its work at twice the entries and its reports at three times. `None` where the count cannot be formed.
    pub(crate) fn bytes(entries: u32) -> Option<usize> {
        let entries = entries as usize;
        let driven = entries.checked_mul(size_of::<Option<Driven>>())?;
        let outstanding = entries.checked_mul(size_of::<u32>())?;
        let work = (entries.checked_mul(2))?.checked_mul(size_of::<Work>())?;
        let reports = (entries.checked_mul(3))?.checked_mul(size_of::<Report>())?;
        (driven.checked_add(outstanding)?)
            .checked_add(work)?
            .checked_add(reports)
    }

    /// A polling side for a table of `entries`, with room for every entry in its list and for a turn's work and reports, so no turn allocates for them. THE POLLING SIDE'S STORAGE IS CHARGED: [`bytes`](Self::bytes) of `entries` are debited to `budget` once, ahead of the four allocations, which ask the allocator for exactly those bytes.
    ///
    /// # Errors
    ///
    /// The budget's refusal, with `budget` unchanged and nothing allocated: for bytes past what the budget has left, and, as a request of `usize::MAX`, for a count that cannot be formed.
    pub(crate) fn new(
        entries: u32,
        idle_sleep_us: u64,
        budget: &mut EngineBudget,
    ) -> Result<Self, EngineBudgetExceeded> {
        let Some(bytes) = Self::bytes(entries) else {
            return Err(EngineBudgetExceeded {
                limit: budget.limit(),
                used: budget.used(),
                requested: usize::MAX,
            });
        };
        budget.charge(bytes)?;
        let entries = entries as usize;
        Ok(Self {
            driven: (0..entries).map(|_| None).collect(),
            outstanding: Vec::with_capacity(entries),
            work: Vec::with_capacity(2 * entries),
            reports: Vec::with_capacity(3 * entries),
            idle_sleep_us,
        })
    }

    /// The bytes this side's four allocations hold, by their own lengths and capacities.
    #[cfg(test)]
    pub(crate) fn allocated(&self) -> usize {
        self.driven.len() * size_of::<Option<Driven>>()
            + self.outstanding.capacity() * size_of::<u32>()
            + self.work.capacity() * size_of::<Work>()
            + self.reports.capacity() * size_of::<Report>()
    }

    /// One turn: takes the table's work under the lock, submits each started request to `driver` and passes each cancel on, turns the driver at the turn's time with the lock released, records the driver's counters as the turn left them, publishes under the lock what the turn decided, each admission, each terminal and each retirement under its start's key, and then adds the count of the reports the table refused. Returns the time the thread waits to at the latest, or `None` once admission is closed.
    ///
    /// THE THREAD'S SLEEP HAS A PERIOD OF ITS OWN: the returned time is the earlier of the driver's own returned time and this turn's time plus the thread's period, [`OUTSTANDING_PERIOD_US`] while the driver holds an operation and the idle period while it holds none. The driver's time alone is no bound: it sees no datagram behind a receive that returned none and no buffer the device returned.
    pub(crate) fn turn<'m, D: Datagrams<'m>>(
        &mut self,
        driver: &mut Driver<'m, D>,
        shell: &Shell,
    ) -> Option<u64> {
        let (now_us, closed) = shell.lock.drain(&mut self.work);
        if closed {
            #[cfg(test)]
            if planted(Plant::StopNotStarted) {
                self.end_puts_not_started(shell, now_us);
            }
            return None;
        }
        let mut unreturned = 0;
        // The places of the list this turn's starts have moved.
        let mut moved = 0;
        for work in self.work.drain(..) {
            match work {
                Work::Start { started, submit } => {
                    #[cfg(test)]
                    let asked = submit.deadline_us;
                    #[cfg(test)]
                    let (submit, kept) = swapped(submit);
                    // The table judged the request by the driver's own limits, hands on none at or past its deadline at this turn's time, and frees an entry only behind the retirement this side reports once the driver's operation is gone, so the driver's table of as many entries has room and takes what the table started. A start the driver refuses all the same goes back to the table whole, under its key, and waits in its entry for a later turn; where the table refuses the return, which no path of a service reaches, the start is counted with the turn's refused reports and ends here with its buffer, as A REFUSED REPORT ENDS WITH ITS TURN states.
                    #[cfg(not(test))]
                    let (offered, back) = (driver.submit(submit, now_us), started);
                    #[cfg(test)]
                    let (offered, back) = match untaken() {
                        Some(plant) => {
                            let cause = driver::Refusal::Busy;
                            let mut back = started;
                            if plant == Plant::UntakenStale {
                                back.generation -= 1;
                            }
                            (Err(driver::Refused { cause, submit }), back)
                        }
                        None => (driver.submit(submit, now_us), started),
                    };
                    let id = match offered {
                        Ok(id) => id,
                        Err(refused) => {
                            match shell.lock.unstarted(back, refused.submit) {
                                Ok(()) => {
                                    #[cfg(test)]
                                    shell.returned();
                                }
                                Err(_) => unreturned += 1,
                            }
                            continue;
                        }
                    };
                    let driven = Driven {
                        started,
                        id,
                        admitted: false,
                        ended: false,
                        #[cfg(test)]
                        asked,
                        #[cfg(test)]
                        kept,
                    };
                    // A TURN VISITS THE REQUESTS IT DRIVES: an entry joins the list where its record stood empty, at its place in entry order, so the list holds each driven entry once and never more entries than the table has. The entries above it move up one place. A turn's starts move fewer places than the table has entries: a start whose move would reach that count, and each start behind it, writes its record alone, and the turn lists them below.
                    let empty = (self.driven[started.entry as usize].replace(driven)).is_none();
                    if empty && moved < self.driven.len() {
                        let below = |entry: &u32| *entry < started.entry;
                        let at = self.outstanding.partition_point(below);
                        moved += self.outstanding.len() - at;
                        if moved < self.driven.len() {
                            self.outstanding.insert(at, started.entry);
                        }
                    }
                }
                Work::Cancel { started } => {
                    // ONE ANSWER A START, UNDER THE START'S KEY: a cancel names the start whose key it carries, and no later request of its entry.
                    if let Some(driven) = &self.driven[started.entry as usize]
                        && driven.started == started
                    {
                        driver.cancel(driven.id);
                    }
                }
                // The table wrote the expiry and woke its waiters inside the drain.
                Work::Expired { .. } => {}
            }
        }
        #[cfg(test)]
        let mut visited = 0;
        // A turn whose starts would have moved as many places as the table has entries lists what it drives anew, in one read of the records in entry order, so a burst of starts costs a turn's list no more than that read beside its moves and one search for each start it listed.
        if moved >= self.driven.len() {
            #[cfg(test)]
            {
                visited += self.driven.len() as u64;
            }
            self.outstanding.clear();
            let records = self.driven.iter().zip(0..);
            let driven = records.filter_map(|(record, entry)| record.is_some().then_some(entry));
            self.outstanding.extend(driven);
        }
        let due_us = driver.turn(now_us);
        // A TURN VISITS THE REQUESTS IT DRIVES: the pass reads the record of each listed entry, in entry order, and moves down the list, in that order, each entry whose retirement it does not report. It reads the list and the records through slices of its own, whose places and lengths stand across the driver's calls, where a field's are read again at each.
        let (listed, records) = (&mut self.outstanding[..], &mut self.driven[..]);
        let mut kept = 0;
        for at in 0..listed.len() {
            #[cfg(test)]
            {
                visited += 1;
            }
            let entry = listed[at];
            let slot = &mut records[entry as usize];
            // An entry is listed while its record stands; one with no record has nothing to report and leaves the list.
            let Some(driven) = slot else { continue };
            let started = driven.started;
            #[cfg(test)]
            let started = stale(started);
            if !driven.ended {
                if !driven.admitted
                    && let Some(admitted_us) = driver.admitted_us(driven.id)
                {
                    driven.admitted = true;
                    self.reports.push(Report::Admitted {
                        started: driven.started,
                        admitted_us,
                    });
                }
                if let driver::Taken::Done(terminal) = driver.take(driven.id) {
                    #[cfg(test)]
                    let terminal = rebuffered(stamped(terminal, driven.asked));
                    driven.ended = true;
                    self.reports.push(Report::Ended { started, terminal });
                }
            }
            if driven.ended && driver.retired(driven.id) {
                self.reports.push(Report::Retired { started });
                *slot = None;
            } else {
                listed[kept] = entry;
                kept += 1;
            }
        }
        self.outstanding.truncate(kept);
        #[cfg(test)]
        shell.visited(visited);
        // A TURN'S COUNTERS STAND AHEAD OF ITS TERMINALS: the engine's counters as this turn left them are recorded first, with the starts the table would not take back, so a caller that holds a completion this turn publishes reads counters that hold the turn.
        shell.report(driver.counters(), unreturned);
        // ONE ANSWER A START, UNDER THE START'S KEY: the table refuses none of a turn that reports each start once, and takes back every start this turn returned.
        let refused = shell.lock.publish(&mut self.reports);
        // A REFUSED REPORT ENDS WITH ITS TURN: the table handed each refused report back whole. This side reported it under its start's key and holds no other key to report it under, so the count is its record and the report is dropped here, outside the lock; its request ends at its deadline by the table's own write, and its entry stays occupied.
        self.reports.clear();
        if refused > 0 {
            shell.refused(refused);
        }
        let period = if self.outstanding.is_empty() {
            self.idle_sleep_us
        } else {
            OUTSTANDING_PERIOD_US.min(self.idle_sleep_us)
        };
        let within = now_us.saturating_add(period);
        Some(due_us.map_or(within, |due_us| due_us.min(within)))
    }

    /// The planted stop: publishes `NotStarted` for each put the driver holds with no terminal, over the buffer the put's start came with, which this side kept aside.
    #[cfg(test)]
    fn end_puts_not_started(&mut self, shell: &Shell, now_us: u64) {
        for slot in &mut self.driven {
            let Some(driven) = slot else { continue };
            let Some(buffer) = driven.kept.take().filter(|_| !driven.ended) else {
                continue;
            };
            let own = driver::Submit {
                key: [0; 32],
                request: driver::Request::Get,
                intended_us: 0,
                attempted_us: 0,
                deadline_us: 0,
                buffer,
            };
            let terminal = driver::Terminal::of(own, driver::Outcome::NotStarted, now_us);
            let started = driven.started;
            self.reports.push(Report::Ended { started, terminal });
        }
        let refused = shell.lock.publish(&mut self.reports);
        assert_eq!(refused, 0, "the planted stop ends the puts this side holds");
    }

    /// The planted start's wait: turns the driver until its first session is active, and gives up behind 2,000 turns. It reads the driver's count of activations, which rests on the premise that the engine takes no CHALLENGE that echoes a CONFIRM; the control runs it with every owner dark, where no activation exists to miss.
    #[cfg(test)]
    fn await_ready<'m, D: Datagrams<'m>>(
        &mut self,
        driver: &mut Driver<'m, D>,
        shell: &Shell,
        between: &mut impl FnMut(u64),
    ) -> Result<(), (Stage, Failure)> {
        for _ in 0..2_000 {
            if driver.session_generation(0) > 0 {
                return Ok(());
            }
            if let Some(until_us) = self.turn(driver, shell) {
                between(until_us);
            }
        }
        Err((Stage::Driver, Failure::Awaited))
    }
}
