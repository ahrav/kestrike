//! One incarnation over a dataplane that stands: the composition the incarnation function runs over, the
//! closures it calls, and what the body of the bring-up hands back.
//!
//! Invariants this file keeps:
//!
//! - ONE-COMPOSITION: the body calls `kestrike::host::incarnate`, the function generic over the datagram
//!   transport, and composes no recovery, bring-up or serving loop of its own. The gates come to it from
//!   its caller, which built them from the qualification of a verified assignment, and the endpoint's caps
//!   from the plan over the storage the caller initialized (`Plan::owner`). The serving values are the
//!   plan's (`Plan::serving`), over the configured listing and the configuration's periods. The body builds
//!   no clock provider of its own: the judgment of a planned restart's next start and the volume's
//!   attachment each take one of the two providers that the start built from the configuration's key
//!   `clock` (`clock`), the fixture's fixed reading under `fixture` and a reader of the bounded-clock
//!   daemon's segment under `segment`.
//! - VET-COMPARES-LAYOUT: For `Role::Restart` and `Role::Fresh`, `Plan::vet` runs before the sequence's first write.
//!   `Plan::vet` requires `shard.reach == self.reach` and `volume.layout == self.layout`.
//! - STANDBY-WAITS: a host the records name standby, or name in no role, waits in the incarnation
//!   function's standby arm. That function calls `park` for two callers: the view period of such a wait,
//!   ahead of every stop; and the park behind an exit, behind the composition's stop. One cell tells them
//!   apart, and each call waits its bound or the rest of its period, whichever is shorter. The wait's first
//!   call stands ahead of the wait's first role read and first status: it takes the handle of the withheld
//!   attach from the stage and stops the controller to its proven stop, so a waiting role holds no disk
//!   handle. Its controller stands stopped and still attached under its device lock, with no reservation
//!   command, no read and no write sent; a stop that stays unproven keeps the process (`hold`). The wait
//!   holds its port, and on a host with no IOMMU the mark of the boot, until the run's release. Each call
//!   of the wait's period then looks once for a witness in the state directory and delivers it into the
//!   link's inbox, where the arm reads its nominations (`bind::supervise::delivered`); a look that
//!   returned an error is the run's last, since a second could deliver a witness twice. The wait's
//!   enrollment makes the local record durable through the owner lock (`OwnerLock::persist_standby`), its
//!   witness clock is the turn clock, and its detector window is a lab witness's lifetime. A takeover the
//!   arm runs commits its write and then finds no handle at the connect, which refuses: the incarnation
//!   ends `Rerun::Takeover`, the run ends through its stop and release with the status of a rerun, and
//!   the next start, which reads a record that names this host owner, runs the same-host restart, whose
//!   lineage arm preempts the former owner's registration. Between that write and that preempt the
//!   former owner's registration holds the reservation.
//! - STOP-ORDER: the stop takes the disk side to its proven stop first, the driver or the fencer's table it
//!   is handed or the controller no connect took, and then the port, whose stop proves its DMA off. A custody
//!   that says the connect ran and refused names that same controller: the connect returns an attach error
//!   only where it took no handle from the stage: where the stage held one it still holds it, and where it
//!   held none the connect kept none. A park therefore
//!   follows two proven stops, and a parked process holds a stopped controller and a stopped port until
//!   the body returns them to the release.
//! - CYCLE-ENDS-THE-RUN: a store request that ended unknown or failed as unavailable ends the cycle, also
//!   where a retry of it succeeded. The duties' gain, which a serving turn reads, starts at the tally the
//!   client holds as the lane starts, so the body reads the client's own tally three times: ahead of the
//!   lane's start, for the requests of the role read, the sequence and the bring-up, where an end starts
//!   no lane and the tenure ends through its teardown and the stop ([`lane_behind`]); on a serving turn,
//!   as the duties' gain, at most every 10 ms of the turn clock, where an end ends the tenure on the turn
//!   that reads it; and once more on the client the incarnation returns. So an owner can serve up to 10 ms
//!   behind a completion that ends the cycle, and every value of those turns is reset with the cycle. A
//!   park behind an exit holds the client inside the incarnation function, so an end a parked
//!   incarnation's requests name is read only when that park ends. What the library's reading of a tally
//!   leaves to the tenure's caller is decided here ([`Cycle::read`]): an incarnation that returns no store
//!   client, an exit of the incarnation or of its park that unwound, and a process that kept a panic, a
//!   store job's on the lane's thread among them, behind each of which a store call may stand that no
//!   tally counted, hold no proof that the cycle named no end, and the run ends as behind an end of the
//!   cycle. The client's alarm behind a failed watermark write follows a request whose own outcome the
//!   client knows, and its run ends by its exit. The vetting step reads the tally as well
//!   ([`vetted`]). The incarnation function calls it ahead of a start's sequence and, for a waiting role,
//!   ahead of each enrollment, of each takeover and of
//!   the takeover's compare-and-swap: behind a tally that names an end the step refuses with the end's
//!   words, the end is kept for the run's status, and no enrollment and no takeover is written in that
//!   cycle. The library answers a refused step of a renewal by enrolling the pair's limits as not
//!   admitted, so the persist step, which every enrollment calls ahead of its first write, refuses once
//!   an end is kept ([`persisted`]): that renewal asks its reads and writes nothing. A wait that neither
//!   enrolls nor takes over calls no vetting step, and the shard's write-back behind an enrollment stands
//!   behind no step. The wait ends with the cycle all the same: the start asks for it where it builds the
//!   incarnation's inputs (`Inputs::ending_with_cycle`, in `start`), and the library's wait then reads its
//!   client's tally by the one reading, `CycleEnd::of`, behind each role read, ahead of the shard's
//!   write-back and behind each period's acts (CYCLE-ENDS-THE-WAIT of the kernel crate's `stand_by`). An
//!   end that the tally names ends the wait as a fault with the end's words, in the period whose request
//!   made it: no write follows it, and the run reads the end from the client that its incarnation
//!   returns.
//! - TABLE-STAYS: a serving owner's session, its watermark log and its volume's records are one table's, the
//!   shard's record names the owner by its host's number, and the owner's mappings, its assignment and its
//!   watermark log stand in one state directory. Where the shard's record names no standby, the duties have
//!   the reread configuration judged ahead of a roll, and its reader loads the file once
//!   and refuses, ahead of the plan, a file that names another table or Region than the one the tenure
//!   serves over, a file that names another host than the serving one, a file that names another instance
//!   for its own host, a file that names another state
//!   directory, a file that names another clock source, and a file whose settings the store client does not take ([`reread`]). So no such roll ends a
//!   tenure for a start that would find no record of the volume in the file's table, that would hold the
//!   volume under another host's number than the one the shard's record names its owner, that would read
//!   its listing with another instance in the host's place, that would read
//!   another directory's mappings, assignment and watermark log, or none, that would read the kept
//!   volume's deadlines under another clock source than the one they were written under, or whose open of the table would
//!   refuse the file. The refusals are of the reread file alone: they hold nothing of what that table's
//!   records or either directory state, the two directories are compared as the two configurations hold
//!   their paths, with no read of the file system, and the judgment behind them is the plan of a start
//!   with no record.
//! - TURNS-GO-ON: the turn clock is boot time in microseconds and never stands still ([`Turns`]). A suspend
//!   the boot clock detects is acknowledged at the reading that meets it, so the clock goes on with the
//!   suspended time counted. A clock that gives no reading behind that is failed for the incarnation's
//!   life: each reading then sets the stop request, sleeps one step and counts it, so the clock goes on at
//!   about the rate of real time, a live turn sees no jump, and a teardown that waits on a blocker polls
//!   through its patience and ends. The clock keeps whether its failure raised a stop request that did not
//!   stand: where it did, a stopped end of the incarnation or of its park reads as the clock's fault, and a
//!   stop that stood ahead of the failure stays a stop.
//! - LINES-NEVER-WAIT: the open line goes to the handoff in front of standard output, and the recovery line,
//!   the clock line, the line of the connect's wait and each line of the port's reset log to the one in
//!   front of standard error, which the
//!   start lends the bring-up for its port. The reset log is what DPDK's log stream took while the driver's
//!   re-initialization ran, captured in memory, whichever library wrote a line of it; each of its lines is
//!   offered to the handoff, which can refuse one. No write of the composition's, on an incarnation that
//!   goes on, reaches a descriptor from the owner's thread, and a recovery of the port inside the owner's
//!   poll writes its reset log to none. The one line that thread writes itself is the line of a kept
//!   process (`hold`), behind which it never returns. The native libraries' lines outside that capture
//!   reach no descriptor from that thread either: DPDK writes each such line, and SPDK each line of its
//!   own, on the thread that makes the native call, and the owner's poll makes such calls, but to the
//!   stream of the native log's destination, which the environment's first pre-init hook sets up and
//!   which takes each line without a wait or drops and counts it. Where the capture's memory stream did
//!   not open, the re-initialization's lines are such lines too, and the reset log is empty. The ENA
//!   driver's watchdog runs inside the port's service on that thread, outside the capture, and its
//!   `Keep alive timeout` and `Trigger reset is on` lines go the same way, so a write of one waits on no
//!   reader. The body formats no open line: the library writes each open's one line.
//! - COUNT-APART: the thread that rereads the configuration ahead of a planned restart also makes each read of
//!   the network card's count of packets past the bandwidth allowance, for which the card's driver holds the
//!   calling thread. The body lends it the port's read ahead of the incarnation, so no turn of the owner makes
//!   one. A run whose thread did not start says so once, and its owner's egress is not shaped.
//! - STATUSES-RELAYED: a run that was given a status descriptor publishes through the incarnation
//!   function's link with the status period, its `Starting` status first, and a relay on a thread of the
//!   incarnation's scope takes each status of the link's cell and writes it to the descriptor as one frame
//!   of the link codec, whole or not at all (`kestrike::bind::supervise::frames`). The incarnation waits a
//!   status period at the most for the relay's take of its `Starting` status, so that status is on its way
//!   to the supervisor ahead of the role read. The relay places itself on the recovery CPUs ahead of its
//!   first take: a thread the owner's thread starts inherits the owner's one CPU, where a relay would wake
//!   beside the owner's poll. A relay whose start or placement fails relays nothing, and the body says so
//!   once, ahead of the incarnation. The incarnation
//!   holds a sender for as long as it runs, and the relay ends when that sender drops, at the
//!   incarnation's return and where it unwinds. Each status the cell still holds and the final status the
//!   incarnation returned unpublished are then written from the body's thread, so the run's last frame
//!   rests on no ordering between the two threads. A run with no descriptor starts no relay, publishes to a
//!   cell that nothing takes from, and its tenure publishes no status.
//! - PAGES-IN-TURN: a request of the lab word `page` is served on the owner's thread, by the hook the
//!   incarnation function runs behind the duties of each serving turn. The hook runs the page ask
//!   (`kestrike::storage::device::page_reading`) ahead of its own early return, with the owner's service of
//!   its driver as the ask's service call, at the one place of this file whose code names that call, and
//!   with a boot clock of its own. The turn that takes a request makes one such call, or two behind an ask
//!   that ended with no answer, and reads the clock twice ahead of its request and once behind its call;
//!   every later turn of the request makes one call and reads the clock once behind it; and the ask sends
//!   the driver nothing else. A turn with no request open and the helper's flag clear pays the test of
//!   one value of the hook's own and one relaxed load of the flag, and reads no channel. A turn that finds
//!   the flag set with no request open looks into the channel first and clears the flag only where it
//!   received a request or the helper's end is gone: over an empty channel the flag stays set and the next
//!   turn looks again, so no helper waits for an answer to a request that no turn took. The files of the
//!   page exchange (`kestrike::bind::supervise::page`) are a helper thread's alone, which stands in the
//!   incarnation's scope as the status relay does and places itself on the recovery CPUs ahead of its first
//!   look: it takes a request from the state directory, hands it to the hook through a channel of one and
//!   sets the flag, hands on no other until the hook's answer to it came, and writes each answer. The hook
//!   offers an answer without a wait and writes to no
//!   descriptor (LINES-NEVER-WAIT). The helper ends when the scope's body drops the hook's side, at the
//!   incarnation's return and where it unwinds, behind every answer it was handed. A helper whose start,
//!   placement or directory fails serves nothing: the body says so once, ahead of the incarnation, and
//!   the owner answers no page.

use std::cell::Cell;
use std::convert::Infallible;
use std::fs::File;
use std::io;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use kestrike::bind::supervise::page::{Exchange, OWNER_LOOK, Request};
use kestrike::bind::supervise::{WITNESS_US, delivered, frames};
use kestrike::bind::{FreshRecords, NvmeBinding};
use kestrike::failover::admission::AdmissionError;
use kestrike::failover::attachments::InstanceId;
use kestrike::failover::fresh::Refusals;
use kestrike::failover::identity::Key;
use kestrike::failover::reconcile::StandbyGate;
use kestrike::failover::records::{Host, ShardRecord, VolumeRecord};
use kestrike::failover::report::{Ended as Label, RecoveryStatus};
use kestrike::failover::restart::LocalSource;
use kestrike::host::cause::Cause;
use kestrike::host::config::Config;
use kestrike::host::cycle::CycleEnd;
use kestrike::host::duties::{NamedVersion, STATUS_US, StoppedFills, StrayedRoll};
use kestrike::host::fencer::{Admitted, Connect, Kept};
use kestrike::host::incarnation::{
    Announce, Composition, Device, Ending, Held, Opening, Serving, Single, Stopped,
};
use kestrike::host::lab::{LabHanded, LabPending};
use kestrike::host::lane::Plane;
use kestrike::host::link::{Link, Run, Status};
use kestrike::host::panic_note;
use kestrike::host::plan::{self, Hosted, Plan};
use kestrike::host::recover::Role;
use kestrike::host::serve::{Attachment, Endpoint};
use kestrike::host::time_namespace::Source;
use kestrike::host::{Duties, Exit, HostGate, Inputs, Lane, Rerun, incarnate};
use kestrike::native::{Burst, Dataplane, EnaPort, Handoff, Port, Returned};
use kestrike::net::{Keys, Owner, OwnerConfig};
use kestrike::storage::device::connect::{ConnectError, Connected};
use kestrike::storage::device::page_reading::{Ask, Step};
use kestrike::storage::device::{Exclusion, exclusion};
use kestrike::storage::portable::Absent;
use kestrike::storage::store::{Client, Store, WatermarkLog};
use kestrike::storage::{
    BootClock, CpuSet, DeviceNotes, LinuxPlatform, ServingClock, SpdkAttachError, SpdkDisk,
    StatisticsHandle, Storage,
};

use super::clock::Clocks;
use super::hold::Unproven;
use super::lines::{Counted, Last, Under, offered, said, tell, tell_passes};
use super::stage::Stage;

/// The tries of the `Starting` publication and of each hand-over of a final status. The one taker of this
/// process's statuses is the relay of its status pipe, which holds the cell for one copy of a status, so a
/// second try follows a take it met. With no relay nothing takes from the cell and the first try holds.
const TRIES: NonZeroU32 = NonZeroU32::new(3).unwrap();
/// The drain bound of each teardown, in microseconds of the turn clock.
const PATIENCE_US: u64 = 30_000_000;
/// How often a serving turn reads the store client's gain, in microseconds of the turn clock. The hook judges
/// the period on the turn's sample, the one reading of the turn clock its turn hands it, so a read can come
/// one turn late.
const CHECK_US: u64 = 10_000;
/// The longest one sleep of a park, in microseconds, so a stop request ends a park's call within it.
const SLICE_US: u64 = 50_000;

/// The period of a park's role reads, in microseconds. The configuration's view period has no reader on
/// its type, so a park reads its role at this period of the word's own.
const PARK_US: u64 = 1_000_000;

/// What the start hands the body beside the dataplane: the gates, the plan and the configuration it was
/// built from, the endpoint's caps the plan gave over the storage, the run and the label of the volume's
/// last end, the inputs of the sequences, the store's client, the host-local records, the storage, the two
/// clock providers the start built from the configuration's word, and the process's stop flag and two
/// handoffs, and the write end of its supervisor's status pipe where it was given one.
pub(crate) struct Parts<'p, 'l, S: Store, L: WatermarkLog> {
    pub(crate) gate: &'p HostGate,
    pub(crate) standby: StandbyGate,
    pub(crate) config: &'p Config,
    /// The reader rereads the configuration from `path`.
    pub(crate) path: &'p Path,
    pub(crate) plan: &'p Plan,
    pub(crate) mapped: NvmeBinding,
    pub(crate) owner: OwnerConfig,
    pub(crate) keys: Keys<'p>,
    pub(crate) run: Run,
    pub(crate) ended: Option<Label>,
    pub(crate) unsettled: bool,
    pub(crate) inputs: Inputs,
    pub(crate) client: Client<S, L>,
    pub(crate) local: FreshRecords<'l>,
    pub(crate) storage: &'p Storage<LinuxPlatform>,
    /// The two clock providers, of the kind the configuration's key `clock` names: one for the judgment of a
    /// planned restart's next start and one for the volume's attachment.
    pub(crate) clocks: Clocks,
    /// The CPUs the store lane runs on, the recovery helpers' set.
    pub(crate) cpus: CpuSet,
    pub(crate) stop: &'p AtomicBool,
    pub(crate) out: &'p Handoff,
    pub(crate) err: &'p Handoff,
    /// The write end of the supervisor's status pipe, where the run was given one (STATUSES-RELAYED).
    pub(crate) status: Option<&'p File>,
    pub(crate) unproven: &'p Unproven,
}

/// How the body's incarnation ended.
#[derive(Debug)]
pub(crate) enum Outcome {
    Ended {
        /// The incarnation's one exit, or the turn clock's fault where the stop of a failed clock ended it.
        exit: Exit,
        /// How the park behind an exit that parks ended, where one ran.
        left: Option<Exit>,
        /// What the run holds of its store cycle.
        cycle: Cycle,
        /// The refusal of the connect's install, of either kind. The fencer keeps an install's attach error for
        /// the open's cause and nothing of a readiness sample that failed.
        install: Option<String>,
        /// The cause of a refused open whose fencer timed a command out at its step's deadline, as it prints.
        late: Option<String>,
    },
}

/// What a run holds of its store cycle at its incarnation's end (CYCLE-ENDS-THE-RUN).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cycle {
    /// The returned client's whole tally names no end, no exit unwound and the process kept no panic: the
    /// cycle goes on.
    Whole,
    /// A request of the incarnation ended unknown or failed as unavailable.
    Ended(CycleEnd),
    /// No proof stands that the cycle named no end: no client came back, an exit unwound, or the process
    /// kept a panic. A panic that stood in no store call ends the cycle the same way, on the safe side: the
    /// kept text does not say where a panic stood.
    Unproven,
}

impl Cycle {
    /// The reading at an incarnation's end. `seen` is the end the lane's start or a serving turn read;
    /// `tallied` is the reading of the returned client's whole tally, `None` where the incarnation returned
    /// no client; `exit` and `left` are its exit and its park's end. The whole tally is read first: it
    /// holds every request the client returned, a turn's reading among them. Where neither names an end,
    /// the cycle is whole only behind a client that came back, exits that did not unwind and a process
    /// that kept no panic (`panicked`). A fallback that unwound ends its incarnation unwound as well. A
    /// store job that panicked on the lane's thread is contained there and counts nothing in the tally,
    /// and its incarnation can end by a stop request or by an exit the owner's state names first, so the
    /// exit alone does not show it: the process's kept panic does.
    pub(crate) fn read(
        seen: Option<CycleEnd>,
        tallied: Option<Option<CycleEnd>>,
        exit: &Exit,
        left: Option<&Exit>,
        panicked: bool,
    ) -> Self {
        let unwound = |ended: &Exit| matches!(ended, Exit::Rerun(Rerun::Unwound));
        let unproven = tallied.is_none() || unwound(exit) || left.is_some_and(unwound) || panicked;
        match tallied.flatten().or(seen) {
            Some(end) => Self::Ended(end),
            None if unproven => Self::Unproven,
            None => Self::Whole,
        }
    }
}

/// Which of its two callers a call of `park` has (STANDBY-WAITS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Parking {
    /// No stop of the composition has run and no park was called.
    Unstopped,
    /// A park was called ahead of every stop: the wait of a standby or an unnamed role runs.
    Standby,
    /// The composition's stop has run: a park behind it is an exit's.
    Stopped,
}

/// The reader's judgment of the configuration file at `path`, reread while an owner serves over the table
/// and the Region, under the host's number and from the state directory of `serving` (TABLE-STAYS). The
/// file is loaded once, and the one loaded configuration meets seven judgments in this order: the refusal
/// of a file that names another table or Region, the refusal of a file that names another host, the
/// refusal of a file that names another instance for its own host (its `attachment`, which the loader
/// holds equal to the own `host.<n>` line), the
/// refusal of a file that names another state directory, the refusal of a file that names another clock
/// source, the word of its key `clock` or `fixture` where it holds none, the store client's settings for the file
/// (`table::settings`), which the next start's open of the table builds its client from and whose refusal
/// is given as it reads, and the plan of a start with no record (`plan::judged`), in that plan's words.
/// The state directories are compared as the loader holds them, the paths of the two files' `state`
/// values by their components, so two texts that differ by a separator at the end are one directory and
/// a link to the serving directory is another. The reader's own five lines name the serving table,
/// Region, host, instance and state directory and no value of the reread file.
pub(crate) fn reread(
    path: &Path,
    cpus: CpuSet,
    mapped: &NvmeBinding,
    serving: &Config,
) -> Result<(), String> {
    let (table, region) = (&serving.table, &serving.region);
    let (host, state) = (&serving.host, &serving.state);
    let file = Config::load(path).map_err(|refused| format!("{refused:?}"))?;
    if (&file.table, &file.region) != (table, region) {
        return Err(format!(
            "the file names another table or Region than the serving owner's, {table} in {region}: a \
             move to another table needs a stopped owner and a seed of that table"
        ));
    }
    if file.host != *host {
        return Err(format!(
            "the file names another host than the serving owner's, {}: the next start would hold the \
             volume under the file's number",
            host.get()
        ));
    }
    if file.attachment != serving.attachment {
        return Err(format!(
            "the file names another instance for its own host than the serving owner's, {}: the next \
             start's listing would name the file's instance in its place",
            serving.attachment.as_str()
        ));
    }
    if file.state != *state {
        return Err(format!(
            "the file names another state directory than the serving owner's, {}: the next start would \
             read another directory's mappings, assignment and watermark log, or none",
            state.display()
        ));
    }
    if file.clock != serving.clock {
        let line = "the file names another clock source than the serving owner's: a change of the key \
                    `clock` needs a stopped owner and a new cycle on a wiped volume";
        return Err(line.to_owned());
    }
    crate::table::settings(&file)?;
    plan::judged(&file, cpus, Some(mapped))
}

/// The step of a failed turn clock, in microseconds: each reading of one sleeps the step and counts it.
const STEP_US: u64 = 1_000;

/// The fault of an incarnation whose turn clock failed and whose end was the stop that clock requested.
pub(crate) const CLOCK: &str = "clock: the boot clock gave no reading";

/// One reading of `clock` for the turn clock (TURNS-GO-ON): its reading, and behind a suspend it detected
/// the reading that follows its acknowledgment, which counts the suspended time. `None` where the clock
/// still gives no reading.
pub(crate) fn reading(clock: &mut dyn ServingClock) -> Option<u64> {
    clock.now_us().or_else(|| {
        clock.clear_suspend();
        clock.now_us()
    })
}

/// The turn clock of one incarnation (TURNS-GO-ON): the last reading, whether the clock failed, and whether
/// its failure raised a stop request that did not stand.
#[derive(Debug, Default)]
pub(crate) struct Turns {
    last: Cell<u64>,
    failed: Cell<bool>,
    own: Cell<bool>,
}

impl Turns {
    /// The turn clock's value at one reading `read` of its clock, never below the value before it. A clock
    /// that gave no reading is failed from then on, whatever it reads later: each call then sets `stop`,
    /// calls `pause` for [`STEP_US`] and answers that step past the value before it, so the value goes on
    /// with the time the pauses take.
    pub(crate) fn turn(
        &self,
        read: Option<u64>,
        stop: &AtomicBool,
        pause: impl FnOnce(Duration),
    ) -> u64 {
        let now = match read.filter(|_| !self.failed.get()) {
            Some(now) => now.max(self.last.get()),
            None => {
                let stood = stop.swap(true, Ordering::AcqRel);
                if !self.failed.replace(true) && !stood {
                    self.own.set(true);
                }
                pause(Duration::from_micros(STEP_US));
                self.last.get().saturating_add(STEP_US)
            }
        };
        self.last.set(now);
        now
    }

    /// The exit and the park's end of an incarnation that ended `exit`, and left its park `left`, under
    /// this clock: the fault [`CLOCK`] in the place of each stop where the clock's failure raised the stop
    /// request, since that stop is the clock's own, and both as they are otherwise.
    pub(crate) fn ended(&self, exit: Exit, left: Option<Exit>) -> (Exit, Option<Exit>) {
        let own = |ended: Exit| match ended {
            Exit::Stopped if self.own.get() => Exit::Fault(CLOCK.to_owned()),
            ended => ended,
        };
        (own(exit), left.map(own))
    }
}

/// Starts the store lane through `start` behind a client whose own tally names no end of the cycle, and
/// starts none behind one that does (CYCLE-ENDS-THE-RUN): the end is kept in `cycle`, the client stays in
/// its place for the incarnation's end, and the error holds the end's words.
pub(crate) fn lane_behind<S: Store, L: WatermarkLog, T>(
    cycle: &Cell<Option<CycleEnd>>,
    client: &mut Option<Client<S, L>>,
    start: impl FnOnce(&mut Option<Client<S, L>>) -> io::Result<T>,
) -> io::Result<T> {
    let tallied = client.as_ref().map(Client::outcomes);
    match tallied.as_ref().and_then(CycleEnd::of) {
        Some(end) => {
            cycle.set(Some(end));
            Err(io::Error::other(end.to_string()))
        }
        None => start(client),
    }
}

/// The vetting step `vet` behind a client whose own tally names no end of the cycle, and no step behind
/// one that does (CYCLE-ENDS-THE-RUN): the end is kept in `cycle` and the refusal holds the end's words,
/// so a waiting role writes no enrollment and no takeover in a cycle that a store outcome ended.
pub(crate) fn vetted<S: Store, L: WatermarkLog>(
    cycle: &Cell<Option<CycleEnd>>,
    client: &mut Client<S, L>,
    vet: impl FnOnce(&mut Client<S, L>) -> Result<(), String>,
) -> Result<(), String> {
    match CycleEnd::of(&client.outcomes()) {
        Some(end) => {
            cycle.set(Some(end));
            Err(end.to_string())
        }
        None => vet(client),
    }
}

/// The persist step `persist` of a waiting role's enrollment in a cycle with no end, and no step behind
/// an end that a vetting step kept in `cycle` (CYCLE-ENDS-THE-RUN). The library answers a renewal's
/// refused vetting step by enrolling the pair's limits as not admitted, and that enrollment calls this
/// step ahead of its first write: behind such an end it reads the records and writes none, neither the
/// local record nor one of the table. The refusal is the one a persist step gives ahead of any write,
/// and the renewal drops it: the run ends with the cycle's status.
pub(crate) fn persisted<R>(
    cycle: &Cell<Option<CycleEnd>>,
    persist: impl FnOnce() -> Result<R, AdmissionError>,
) -> Result<R, AdmissionError> {
    match cycle.get() {
        Some(_) => Err(AdmissionError::Retained),
        None => persist(),
    }
}

/// One call of the composition's `park` with the bound `bound_us`, under `parking` (STANDBY-WAITS). A call
/// ahead of every stop marks the wait of a standby or an unnamed role, and a call behind the stop is an
/// exit's park; both wait as the incarnation function asks of its `park`: until the view period
/// passed or `bound_us` of it passed, whichever comes first, and the call answers whether the period passed.
/// It sleeps in slices of at most [`SLICE_US`], counts each in `parked`, reads the period as passed once
/// [`PARK_US`] are counted, and returns ahead of its bound only where `stop` stands behind a slice, which
/// the driver reads next.
pub(crate) fn park(
    parking: &Cell<Parking>,
    stop: &AtomicBool,
    parked: &Cell<u64>,
    bound_us: u64,
    sleep: impl Fn(Duration),
) -> bool {
    if parking.get() == Parking::Unstopped {
        parking.set(Parking::Standby);
    }
    let mut left = bound_us;
    loop {
        // The count stands below the period between two calls, so a slice is never empty behind a bound.
        let slice = left.min(SLICE_US).min(PARK_US - parked.get());
        sleep(Duration::from_micros(slice));
        left -= slice;
        let slept = parked.get() + slice;
        if slept >= PARK_US {
            parked.set(0);
            return true;
        }
        parked.set(slept);
        if left == 0 || stop.load(Ordering::Acquire) {
            return false;
        }
    }
}

/// The cells of the composition's `park`: which caller a call has, the stop request, and the sleep counted
/// in the current period.
pub(crate) struct Waited<'w> {
    pub(crate) parking: &'w Cell<Parking>,
    pub(crate) stop: &'w AtomicBool,
    pub(crate) parked: &'w Cell<u64>,
}

impl Waited<'_> {
    /// One call of the composition's `park` with the bound `bound_us`, with what a waiting role's wait does
    /// around it (STANDBY-WAITS). The first call ahead of every stop runs `quiesce` ahead of its sleep, so
    /// the wait's first role read stands behind it. Each call ahead of every stop runs `look` once behind
    /// its sleep. A call behind the composition's stop, an exit's park, runs neither.
    pub(crate) fn period(
        &self,
        bound_us: u64,
        sleep: impl Fn(Duration),
        quiesce: impl FnOnce(),
        look: impl FnOnce(),
    ) -> bool {
        let waits = self.parking.get() != Parking::Stopped;
        if self.parking.get() == Parking::Unstopped {
            quiesce();
        }
        let passed = park(self.parking, self.stop, self.parked, bound_us, sleep);
        if waits {
            look();
        }
        passed
    }
}

/// What a wait's first period does ahead of its sleep (STANDBY-WAITS): `take` gives the handle of the
/// withheld attach out of its place, and `halt` takes that handle to its proven stop. A place that holds
/// no handle halts nothing. A halt that returns an error goes to `keep` with its cause, which for a run
/// keeps the process: the handle is neither dropped nor left in its place unstopped.
pub(crate) fn quiesced<H>(
    take: impl FnOnce() -> Option<H>,
    halt: impl FnOnce(H) -> Result<(), String>,
    keep: impl FnOnce(&str),
) {
    if let Some(pending) = take()
        && let Err(cause) = halt(pending)
    {
        keep(&cause);
    }
}

/// One look for a witness behind a period's sleep (STANDBY-WAITS), while `looks` stands: `deliver` looks
/// once. A look that returned an error is the run's last: `looks` falls, `tell` is given the run's line
/// of it once, and no later call looks, since a second look could deliver a witness twice.
pub(crate) fn looked(
    looks: &Cell<bool>,
    deliver: impl FnOnce() -> io::Result<bool>,
    tell: impl FnOnce(std::fmt::Arguments<'_>),
) {
    if looks.get()
        && let Err(error) = deliver()
    {
        looks.set(false);
        tell(format_args!(
            "the witness file: {error}; this run looks for no further witness"
        ));
    }
}

/// An answer of the page ask on its way to the helper: the request's `ID`, and its lines or `None` for a
/// request that ended with no answer.
type Answer = (String, Option<String>);

/// The hook's side of the page ask (PAGES-IN-TURN): the requests the helper hands on, the answers it takes,
/// the request the ask holds open, and the ask with a boot clock of its own.
pub(crate) struct Paging<'w> {
    /// Set by the helper behind each request it handed on; a turn that receives the request clears it.
    waiting: &'w AtomicBool,
    requests: mpsc::Receiver<Request>,
    answers: mpsc::Sender<Answer>,
    /// The `ID` of the request the ask holds open.
    asked: Option<String>,
    /// The ask, from the first request behind a connect that held.
    ask: Option<Ask>,
    clock: BootClock,
}

impl<'w> Paging<'w> {
    /// The hook's side over the helper's flag `waiting` and the two channels' ends: no request open, no
    /// ask yet, and a boot clock of its own.
    pub(crate) fn over(
        waiting: &'w AtomicBool,
        requests: mpsc::Receiver<Request>,
        answers: mpsc::Sender<Answer>,
    ) -> Self {
        Self {
            waiting,
            requests,
            answers,
            asked: None,
            ask: None,
            clock: BootClock::default(),
        }
    }

    /// Whether the ask holds a request open: the hook's test of its own value.
    pub(crate) fn asked(&self) -> bool {
        self.asked.is_some()
    }

    /// One turn of the ask on the owner's thread: it takes a request the helper handed on where none is
    /// open, runs one step of the ask over `service`, the driver's service call, and offers the answer the
    /// step left to the helper. Where no request is open the turn looks into the channel first and clears
    /// the helper's flag only where it received a request or the helper's end is gone: a turn that finds
    /// the channel empty leaves the flag set, so the next turn looks again and the helper is never left
    /// waiting for an answer to a request that no turn took. The offer never waits: the channel holds each
    /// answer until the helper takes it, and one that the helper's end left behind is dropped. `paged`
    /// holds the statistics handle of a connect that held; a request with no such handle gets no answer.
    pub(crate) fn turn(&mut self, paged: &Cell<Option<StatisticsHandle>>, service: impl FnMut()) {
        let request = match self.asked {
            Some(_) => None,
            None => match self.requests.try_recv() {
                Ok(request) => {
                    self.waiting.store(false, Ordering::Relaxed);
                    Some(request)
                }
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.waiting.store(false, Ordering::Relaxed);
                    None
                }
            },
        };
        if self.ask.is_none() {
            self.ask = paged.take().map(Ask::new);
        }
        self.asked = self
            .asked
            .take()
            .or(request.as_ref().map(|request| request.id.clone()));
        let clock = &mut self.clock;
        let step = self.ask.as_mut().map_or(Step::Unanswered, |ask| {
            ask.step(request.as_ref(), service, || reading(clock))
        });
        let answer = match step {
            Step::Answered(lines) => Some(lines),
            Step::Unanswered => None,
            Step::Idle | Step::Open => return,
        };
        if let Some(id) = self.asked.take() {
            let _ = self.answers.send((id, answer));
        }
    }
}

/// The helper of the page ask, on its own thread: the owner's side of the page exchange `served`, which
/// does every read and write of the exchange's files. Each [`OWNER_LOOK`] it looks for a request, hands
/// one on to the hook and sets `waiting`, and hands on no other until the hook's answer to it came; it
/// writes each answer it is handed and returns once the hook's sender dropped, behind the answers the
/// channel still held.
fn page_helper(
    served: &Exchange,
    waiting: &AtomicBool,
    requests: &mpsc::SyncSender<Request>,
    answers: &mpsc::Receiver<Answer>,
) {
    let mut handed = false;
    loop {
        match answers.recv_timeout(OWNER_LOOK) {
            // An answer that cannot be written leaves its word with none, which the word says at its end.
            Ok((id, lines)) => {
                let _ = lines.map(|lines| served.answer(&id, &lines));
                handed = false;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        if !handed
            && let Some(request) = served.take()
            && requests.try_send(request).is_ok()
        {
            waiting.store(true, Ordering::Relaxed);
            handed = true;
        }
    }
}

/// Starts the helper of the page ask on a thread of `threads`, placed on the recovery CPUs `cpus` as the
/// status relay is, over the state directory `state`, and returns the hook's side. Where the helper does
/// not start, is not placed or refuses the exchange's directory, this thread says so in one line on `err`,
/// no request is ever handed on, and the owner answers no page.
fn paging<'scope, 'env>(
    threads: &'scope std::thread::Scope<'scope, 'env>,
    (cpus, state): (CpuSet, &'env Path),
    waiting: &'env AtomicBool,
    err: &Handoff,
) -> Paging<'env> {
    let (handing, requests) = mpsc::sync_channel(1);
    let (answers, handed) = mpsc::channel();
    let (placed, placement) = mpsc::sync_channel(1);
    let started = std::thread::Builder::new().spawn_scoped(threads, move || {
        let placing = cpus.apply_current();
        let placing =
            placing.map_err(|error| format!("is not placed on the recovery CPUs: {error}"));
        let begun = placing.and_then(|()| {
            Exchange::begin(state).map_err(|error| format!("refuses its directory: {error}"))
        });
        let _ = placed.send(begun.as_ref().map(drop).map_err(Clone::clone));
        if let Ok(served) = begun {
            page_helper(&served, waiting, &handing, &handed);
        }
    });
    match started.map(|_| placement.recv()) {
        Err(error) => said(
            err,
            format_args!("the page helper did not start and no page is answered: {error}"),
        ),
        Ok(Ok(Err(refused))) => said(
            err,
            format_args!("the page helper {refused}, and no page is answered"),
        ),
        Ok(_) => {}
    }
    Paging::over(waiting, requests, answers)
}

/// A connect that hands the hook's cell the statistics handle of the driver it connected, which the page
/// ask reads that driver through (PAGES-IN-TURN). It runs the connect it wraps, of either reach, with what
/// the fencer kept, and sets the cell where that connect held.
struct Paged<'p, C>(C, &'p Cell<Option<StatisticsHandle>>);

impl<'l, C: Connect<SpdkDisk<'l>>> Connect<SpdkDisk<'l>> for Paged<'_, C> {
    const TAKES_ADMITTED: bool = C::TAKES_ADMITTED;

    fn connect(self, kept: Option<Kept>) -> Connected<SpdkDisk<'l>> {
        let Self(connect, paged) = self;
        let connected = connect.connect(kept);
        match &connected {
            Ok((disk, _)) => paged.set(Some(disk.statistics())),
            Err(_) => {
                // A connect that did not hold hands the cell nothing.
            }
        }
        connected
    }
}

/// Runs one incarnation over `dataplane` to its one exit and returns the port for the release beside the
/// outcome: the transport as the incarnation returned it, or the port its stop took and stopped
/// (ONE-COMPOSITION, STOP-ORDER).
pub(crate) fn incarnation<'b, 'e, 'l, S, L>(
    parts: Parts<'_, 'l, S, L>,
    dataplane: Dataplane<'b, 'e, LinuxPlatform>,
    stage: &'b Stage<'l>,
) -> (Returned<'b, 'e>, Outcome)
where
    S: Store + Send,
    L: WatermarkLog + Send,
{
    let (role, install) = (Cell::new(None::<Role>), Cell::new(None::<String>));
    let (registration, metadata, err) = (dataplane.registration, parts.local.metadata, parts.err);
    let unconnected = |refused| ConnectError::Attach(SpdkAttachError::Authority(refused));
    // A restart's record is read ahead of the handle's take: a read that refuses or unwinds leaves the
    // handle with the stage for its stop.
    let recorded =
        || LocalSource::local(stage.lock).map_err(|_| unconnected(AdmissionError::Record));
    let mapped = parts.mapped.clone();
    match exclusion(mapped.kind.name(), mapped.pci) {
        Some(Exclusion::SingleReach(reach)) => {
            let connect = Admitted(|kept| match kept {
                Kept::Admission(admission) => connected(stage, &install, err, |pending| {
                    pending.install_single_fresh(metadata, registration, (admission, reach))
                }),
                Kept::Built(built) => {
                    let record = recorded()?;
                    connected(stage, &install, err, |pending| {
                        pending.install_single_restart(registration, (record, reach, &built))
                    })
                }
            });
            let admit = Box::new(move |reach| {
                let admitted = stage.lent(|pending| pending.admit(metadata, reach));
                admitted.unwrap_or(Err(SpdkAttachError::Authority(AdmissionError::Binding)))
            });
            let single = Some(Single { mapped, admit });
            tenure(
                parts,
                dataplane,
                stage,
                (&role, &install),
                (connect, single),
            )
        }
        Some(Exclusion::Reservations) | None => {
            let connect = || match role.get() {
                Some(Role::Fresh) => connected(stage, &install, err, |pending| {
                    pending.install_fresh(metadata, registration)
                }),
                _ => {
                    let record = recorded()?;
                    connected(stage, &install, err, |pending| {
                        pending.install_restart(registration, record)
                    })
                }
            };
            tenure(parts, dataplane, stage, (&role, &install), (connect, None))
        }
    }
}

fn connected<'l, D, T>(
    stage: &Stage<'l>,
    install: &Cell<Option<String>>,
    err: &Handoff,
    installed: impl FnOnce(LabPending<'l>) -> Result<T, ConnectError<D>>,
) -> Result<T, ConnectError<D>> {
    let Some(pending) = stage.take() else {
        let refused = SpdkAttachError::Authority(AdmissionError::Binding);
        return Err(ConnectError::Attach(refused));
    };
    let ((pairs, granted), (depth, kept)) = pending.queues();
    said(
        err,
        format_args!(
            "the controller granted {granted} of the {pairs} queue pairs the plan asked, and its driver \
             keeps {kept} of the {depth} commands: this owner serves over {granted} and {kept}"
        ),
    );
    if let Some(((read, write), commands)) = pending.part_grant() {
        said(
            err,
            format_args!(
                "read_part_bytes={read} write_part_bytes={write}: a large read and a large write beside another leave \
                 in parts of about these lengths as far as the queue's free commands hold them, and one queue pair \
                 holds {commands} commands"
            ),
        );
    }
    let connected = installed(pending);
    // The run's last line names either refusal of an install. The fencer keeps an install's attach error
    // for the open's cause, and nothing of a readiness sample that failed.
    match &connected {
        Err(ConnectError::Unready(_, unready)) => install.set(Some(format!("{unready:?}"))),
        Err(ConnectError::Controller(_)) => {
            install.set(Some("the controller's readiness sample failed".to_owned()));
        }
        Ok(_) | Err(ConnectError::Attach(_)) => {}
    }
    connected
}

fn tenure<'b, 'e, 'l, S, L, C>(
    parts: Parts<'_, 'l, S, L>,
    mut dataplane: Dataplane<'b, 'e, LinuxPlatform>,
    stage: &Stage<'l>,
    (role, install): (&Cell<Option<Role>>, &Cell<Option<String>>),
    (connect, single): (C, Option<Single<'b>>),
) -> (Returned<'b, 'e>, Outcome)
where
    S: Store + Send,
    L: WatermarkLog + Send,
    C: Connect<SpdkDisk<'l>>,
{
    let Parts {
        gate,
        standby,
        config,
        path,
        plan,
        mapped,
        owner,
        keys,
        run,
        ended,
        unsettled,
        inputs,
        client,
        mut local,
        storage,
        clocks,
        cpus,
        stop,
        out,
        err,
        status,
        unproven,
    } = parts;
    let panics = panic_note::mark(panic_note::owner().unwrap_or(0));
    let arena = dataplane.arena;
    let volume = inputs.holder().volume;
    let link = Link::default();
    let unbound = |_: Host| None::<InstanceId>;
    let (mut listing, mut refusals) = (config.listing(volume), Refusals::default());
    let mut recovery = RecoveryStatus::NO_ATTEMPT;
    // The fencer's clock is borrowed for as long as the arena, a lifetime the bring-up chooses for its
    // body. A process starts once, so the clock is allocated once and stays for the process's life.
    let fencing: &'static BootClock = Box::leak(Box::default());
    let mut boot = BootClock::default();
    let turns = Turns::default();
    let now_us = || turns.turn(reading(&mut boot), stop, std::thread::sleep);
    // The role the vetting step was called with, which the connect installs its authority for.
    let cycle = Cell::new(None::<CycleEnd>);
    let vet =
        |client: &mut Client<S, L>, named: Role, volume: &VolumeRecord, shard: &ShardRecord| {
            role.set(Some(named));
            vetted(&cycle, client, |client| {
                kestrike::host::ranges::vet(plan, client, (named, &config.state), volume, shard)
            })
        };
    let late = Cell::new(None::<String>);
    // The statistics handle of a connect that held, which the page ask reads its driver through.
    let paged = Cell::new(None::<StatisticsHandle>);
    // A waiting role's wait (STANDBY-WAITS). Its witness clock is the turn clock, read anew at each call; its
    // enrollment makes the local record durable through the owner lock; and the volume's controller is this
    // host's, since the stage attached the mapped controller under its bound claim ahead of this body.
    let mut witnessing = BootClock::default();
    let mut witness_us = || turns.turn(reading(&mut witnessing), stop, std::thread::sleep);
    let (lock, host, metadata) = (local.lock, local.host, local.metadata);
    let mut persist = |key: Key| persisted(&cycle, || lock.persist_standby(host, metadata, key));
    let mut attached = || true;
    // Whether the wait still looks for a witness: a look that returned an error is its last.
    let looks = Cell::new(true);
    let (mut opens, mut record, mut sink) = (out, err, err);
    let time = Source::host();
    let (hosted, reader) = Hosted::read_at_once(
        clocks.restart,
        LinuxPlatform,
        Box::new(BootClock::default()),
        *dataplane.budget,
    )
    .rereading(&mut dataplane.transport);
    let file = path.to_path_buf();
    let serving = config.clone();
    let reads = std::thread::Builder::new().spawn(move || {
        let placed = cpus.apply_current();
        reader.run(|| match &placed {
            Ok(()) => reread(&file, cpus, &mapped, &serving),
            Err(error) => Err(format!(
                "the reader of the configuration is not placed on the recovery CPUs: {error}"
            )),
        });
    });
    if let Err(error) = reads {
        said(
            err,
            format_args!(
                "the reader of the configuration did not start, and the owner's egress is not shaped: {error}"
            ),
        );
    }
    said(
        err,
        format_args!(
            "the owner lends an upload's fragments to its fill: {}",
            plan.lends()
        ),
    );
    said(
        err,
        format_args!(
            "the owner writes the forms of a shared page (record header 4, journal kinds 4 and 5, checkpoint \
             version 4): {}",
            plan.writes_tails()
        ),
    );
    let composition = Composition {
        announce: Announce {
            link: &link,
            run,
            ended,
            unsettled,
            tries: TRIES,
            // A relayed run waits for the relay's take of its `Starting` status (STATUSES-RELAYED).
            taken_us: status.map_or(0, |_| STATUS_US),
        },
        inputs: &inputs,
        instance: &unbound,
        execution: run.1.execution(),
        client,
        local: &mut local,
        state: &config.state,
        plane: &mut listing,
        refusals: &mut refusals,
        device: Device {
            connect: Paged(connect, &paged),
            arena,
            clock: fencing,
            single,
        },
        clock: Box::new(BootClock::default()),
        recovery: &mut recovery,
        attachment: Attachment {
            storage,
            clock: clocks.attachment,
            depth: plan.depth(),
            grant: plan.grant(),
            tick: plan.tick(),
        },
        endpoint: Endpoint {
            config: owner,
            keys,
            transport: dataplane.transport,
            receive: dataplane.view,
            body_check_cpus: plan.body_check_cpus().to_vec(),
        },
        budget: dataplane.budget,
        serving: Serving {
            status_us: status.map(|_| STATUS_US),
            ..plan.serving(
                Plane(Box::new(config.listing(volume))),
                config.periods,
                hosted,
            )
        },
        stop,
        witness_us: &mut witness_us,
        window_us: WITNESS_US,
        persist: &mut persist,
        attached: &mut attached,
        record: &mut record,
        sink: &mut sink,
        opens: &mut opens,
        patience_us: PATIENCE_US,
        time: &time,
    };
    // The port the stop took out of the transport and stopped, for the release.
    let stopped_port = Cell::new(None::<EnaPort<'e>>);
    let (parking, parked) = (Cell::new(Parking::Unstopped), Cell::new(0_u64));
    let mut checked = 0_u64;
    let mut held = None::<(&'static str, Option<String>)>;
    let mut rolling = None::<StrayedRoll>;
    let mut stopped = None::<StoppedFills>;
    let mut told = None::<NamedVersion>;
    let mut passed = None::<u32>;
    let mut noted = DeviceNotes::default();
    let mut shaped = false;
    let mut counted = None::<Counted>;
    let grant = plan.grant();
    // The relay runs for as long as the incarnation holds this sender, which it drops at its return and
    // where it unwinds (STATUSES-RELAYED).
    let (publishing, published) = mpsc::channel::<Infallible>();
    let waiting = AtomicBool::new(false);
    let ending = std::thread::scope(|threads| {
        if let Some(mut pipe) = status {
            let cell = &link.status;
            let (placed, placement) = mpsc::sync_channel(1);
            let started = std::thread::Builder::new().spawn_scoped(threads, move || {
                let applied = cpus.apply_current();
                let relays = applied.is_ok();
                let _ = placed.send(applied);
                if relays {
                    frames::relay(cell, &mut pipe, published);
                }
            });
            // The handoff is this thread's own, so this thread says what the relay's start or its placement
            // refused.
            match started.map(|_| placement.recv()) {
                Err(error) => said(
                    err,
                    format_args!("the status relay did not start and relays nothing: {error}"),
                ),
                Ok(Ok(Err(error))) => said(
                    err,
                    format_args!(
                        "the status relay is not placed on the recovery CPUs and relays nothing: {error}"
                    ),
                ),
                Ok(_) => {}
            }
        }
        let _publishing = publishing;
        // The helper runs for as long as this side stands, which the scope's body drops at its end, behind
        // the incarnation's return and where it unwinds (PAGES-IN-TURN).
        let mut paging = paging(threads, (cpus, &config.state), &waiting, err);
        let lane = |client: &mut Option<Client<S, L>>| {
            let start = |client: &mut Option<Client<S, L>>| {
                Lane::start(gate, threads, client, storage, cpus)
            };
            lane_behind(&cycle, client, start)
        };
        // The library writes the open's line. The binary keeps the cause of a refused open whose command
        // passed its deadline for the run's last line.
        let opened = |opening: &Opening| {
            if let Opening::Refused(cause @ Cause::Late(_)) = opening {
                late.set(Some(cause.to_string()));
            }
        };
        // This build keeps no restart's request to retire: the intake refuses, and the request comes back in the
        // incarnation's end.
        incarnate(
            (gate, standby),
            composition,
            now_us,
            (vet, lane, opened, |_| false),
            |owner: &mut Owner<'_, '_, '_, _, _, _>, duties: &Duties<'_, _, _, _>, now: u64| {
                if paging.asked() || waiting.load(Ordering::Relaxed) {
                    paging.turn(&paged, || owner.service_disk());
                }
                if now.saturating_sub(checked) < CHECK_US {
                    return None;
                }
                checked = now;
                let strayed = duties.strayed_roll(owner);
                if strayed != rolling {
                    rolling = strayed;
                    if let Some(roll) = strayed {
                        said(err, format_args!("{roll}"));
                    }
                }
                let fills = duties.stopped_fills(owner);
                if fills != stopped {
                    stopped = fills;
                    if let Some(fills) = fills {
                        said(err, format_args!("{fills}"));
                    }
                }
                if !shaped {
                    let under = Under {
                        bounds: owner.run_bounds(),
                        checks: owner.body_check_threads(),
                        operations: grant.operations,
                        bytes: grant.bytes,
                    };
                    shaped = offered(out, under);
                }
                tell(out, &mut told, duties.named_version(owner));
                tell_passes(err, &mut passed, duties.pass_ends());
                let age = owner.authority_report().freshness_age_us;
                counted.get_or_insert_default().take(duties.views(), age);
                let notes = owner.device_notes();
                if notes != noted {
                    for line in notes.since(&noted) {
                        said(err, line);
                    }
                    noted = notes;
                }
                if duties.start_changed(&mut held)
                    && let Some(refusal) = duties.start_refused()
                {
                    let words = duties.start_words().map(|words| format!(": {words}"));
                    said(
                        err,
                        format_args!(
                            "a planned restart is held: the next start is refused at its stage \
                             {}: {refusal:?}{}",
                            refusal.stage(),
                            words.as_deref().unwrap_or("")
                        ),
                    );
                }
                let end = duties.observed().store.as_ref().and_then(CycleEnd::of)?;
                cycle.set(Some(end));
                Some(end.exit())
            },
            |held: Held<'_, '_, '_, LinuxPlatform, _, Burst<'b, EnaPort<'e>>>| {
                parking.set(Parking::Stopped);
                let (handed, transport) = match held {
                    Held::Driver { disk, transport } => (Some(LabHanded::Driver(disk)), transport),
                    Held::Table { table, transport } => (Some(LabHanded::Table(table)), transport),
                    // Behind a connect that ran and refused, as where no connect ran, the handle the stage
                    // holds is the controller to stop: the connect returns an attach error only where it
                    // took no handle from the stage, and a refused install hands its driver back. Where
                    // the stage held a handle it still holds it, and where it held none the connect kept
                    // none.
                    Held::Transport(transport) | Held::Refused(transport) => {
                        (stage.take().map(LabHanded::Pending), transport)
                    }
                    Held::Volume { .. } => {
                        unproven.hold("a volume that did not quiesce keeps its driver")
                    }
                    Held::Owner(_) => {
                        unproven.hold("an owner that did not shut down keeps its driver")
                    }
                    Held::Unwound(_) => {
                        unproven.hold("a release that unwound dropped its driver unstopped")
                    }
                };
                if let Some(handed) = handed
                    && let Err(cause) = stage.halt(handed)
                {
                    unproven.hold(&cause);
                }
                let mut port = transport.into_port();
                if port.stop().is_err() {
                    unproven.hold("the port's stop stayed unproven");
                }
                stopped_port.set(Some(port));
                Ok::<(), Infallible>(())
            },
            |bound_us: u64| {
                // The wait's first call takes the controller no connect took to its proven stop.
                let quiesce = || {
                    let halt = |pending| stage.halt(LabHanded::Pending(pending));
                    quiesced(|| stage.take(), halt, |cause| unproven.hold(cause));
                };
                let look = || {
                    looked(
                        &looks,
                        || delivered(lock, &link.inbox),
                        |told| said(err, told),
                    )
                };
                let waited = Waited {
                    parking: &parking,
                    stop,
                    parked: &parked,
                };
                waited.period(bound_us, std::thread::sleep, quiesce, look)
            },
        )
    });
    let (install, late) = (install.take(), late.take());
    // The relay has returned: each status the cell still holds and, behind them, the final status the
    // incarnation returned unpublished are the run's last frames (STATUSES-RELAYED).
    let last_frames = |unpublished: Option<&Status>| {
        if let Some(mut pipe) = status {
            frames::finish(&link.status, &mut pipe, unpublished);
        }
    };
    let Ending {
        exit,
        left,
        stopped,
        client,
        unpublished,
        counted: last,
        passes,
        ..
    } = ending;
    last_frames(unpublished.as_deref());
    tell_passes(err, &mut passed, passes);
    if let Some(mut counted) = counted {
        counted.last = last.map(|(volume, puts)| {
            let absent = volume.clock.absent;
            Last {
                following_reads: volume.following_sent,
                kept_reads: volume.reads_kept,
                undated_fills: absent.total() - absent.of(Absent::LiveDeadlinePassed),
                journal_waits: puts.journal_waits + puts.record_waits,
                page_waits: volume.rows_waited,
            }
        });
        said(err, counted);
    }
    // The tally of the client's whole life names an end that the serving turns' gain did not
    // show: a request of the role read, of the sequence or of the park.
    let tallied = client.map(|client| CycleEnd::of(&client.outcomes()));
    let returned = match stopped {
        Stopped::Nothing(transport) => Some(transport),
        Stopped::Custody(Ok(())) => None,
        Stopped::Custody(Err(never)) => match never {},
    };
    let (exit, left) = turns.ended(exit, left);
    let outcome = Outcome::Ended {
        cycle: Cycle::read(cycle.get(), tallied, &exit, left.as_ref(), panics.struck()),
        exit,
        left,
        install,
        late,
    };
    let returned = match (returned, stopped_port.take()) {
        (Some(transport), _) => Returned::Transport(transport),
        (None, Some(port)) => Returned::Port(port),
        // A stop that returned handed its port over first, so no end reaches this arm with a port at
        // large; an end that did would have no port to give the release.
        (None, None) => unproven.hold("the incarnation's stop handed no port back"),
    };
    (returned, outcome)
}
