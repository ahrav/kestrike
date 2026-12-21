//! One incarnation over a dataplane that stands: the composition the incarnation function runs over, the
//! closures it calls, and what the body of the bring-up hands back.
//!
//! Invariants this file keeps:
//!
//! - ONE-COMPOSITION: the body calls `kestrike::host::incarnate`, the function generic over the datagram
//!   transport, and composes no recovery, bring-up or serving loop of its own. The gates come to it from
//!   its caller, which built them from the qualification of a verified assignment.
//! - VET-BEFORE-WRITE: the vetting step runs `Plan::vet` through the recovery's one client, ahead of every
//!   write of the sequence: the volume record holds the plan's layout and each coverage page of the shard
//!   reads unsaturated inside its cap. No page is read again at the connect. A page that saturates between
//!   that read and the connect opens a tenure that fences the page with its saturation kept, so a FILL of a
//!   key of that page is refused `Contended` and a GET for the absent entry misses; a page that is gone,
//!   went back or passes its cap refuses the open at the fence. The store is the state directory's file
//!   store under the owner lock, which this process holds from ahead of the client to its end, so no other
//!   process writes a page in that window. The step is a restart's and a fresh acquisition's. The driver
//!   calls none for a standby role, so a takeover serves in this process without it, and what stands on
//!   its road is the library's own: ahead of its write, step 1 of `failover::takeover` (the volume's layout
//!   passes `Layout::check_floor` and holds the checkpoint the shard record names, `restart::layout_holds`;
//!   the record's page cap holds an empty coverage page, `Fencing::page_bytes`); behind its write, the
//!   install's own reads (INSTALL-ONCE and INSTALL-REVALIDATES of the withheld attach), the fence of every
//!   coverage page at its step 9 (`Fencing::fenced`), which keeps a page's saturation and refuses one that
//!   is gone, went back or passes its cap, and the bring-up's check of the attach shape against the
//!   device. Nothing on that road holds the volume record's layout to the plan's: where the two differ, the
//!   takeover's write is made, and what stands behind it is the bring-up's attach and the volume's own read of
//!   its stored format.
//! - WAIT-AS-STAGED: a role read that names this host standby waits inside the incarnation function, and
//!   the controller the stage attached stays as the bring-up left it through that wait: attached, its
//!   medium withheld, the handle in the stage's place. This file gives the wait its clock, its window, the
//!   step that persists the local record and the link the start's producer feeds, and none of them reaches
//!   the handle. An authority is installed on it by a takeover's connect alone, which the driver calls
//!   behind that takeover's acknowledged write; the takeover fences and serves at `E + 1` in this process.
//!   A named standby's wait is told apart from two other ends: an unnamed role returns `Waits` with no wait
//!   run, and a park follows an exit and the stop of what the incarnation left (STOP-ORDER).
//! - INSTALL-BY-ROAD: the connect installs by the road the driver's own calls named ahead of it, and never
//!   by a road it was not told. The vetting step names a fresh acquisition or a restart. The first reading
//!   of the wait's clock names a standby, whose connect is a takeover's: the driver reads that clock for a
//!   standby role alone. A fresh acquisition takes `install_fresh`. A restart and a takeover take
//!   `install_restart`, each over the state directory's record read through the stage's owner lock: the
//!   record the restart's second step checked, and the record the takeover's second step read. A connect
//!   with no road named installs nothing and leaves the handle with the stage. No vetting step of a
//!   restart or a fresh acquisition runs on a takeover's road, and none is claimed.
//! - STOP-ORDER: the stop takes the disk side to its proven stop first, the driver or the fencer's table it
//!   is handed or the controller no connect took, and then the port, whose stop proves its DMA off. Behind
//!   either stop unproven, and behind a custody that holds its driver or dropped it, the process is kept
//!   (`hold`): no later command is issued, nothing is released and no park follows. A park therefore
//!   follows two proven stops, and a parked process holds a stopped controller and a stopped port until
//!   the body returns them to the release.
//! - CYCLE-ENDS-THE-RUN: a serving turn that finds the store client's gain to count a request of unknown
//!   outcome or an unavailable read ends the tenure on that turn, through the owner's teardown and the
//!   stop; the end's tally is read once more from the client the incarnation returns.
//! - LINES-NEVER-WAIT: the open line goes to the handoff in front of standard output, and the recovery line
//!   and the clock line to the one in front of standard error; no write of the owner's thread reaches a
//!   descriptor.

use std::cell::Cell;
use std::convert::Infallible;
use std::num::NonZeroU32;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use kestrike::bind::{FreshRecords, Metadata};
use kestrike::failover::admission::AdmissionError;
use kestrike::failover::attachments::InstanceId;
use kestrike::failover::fresh::Refusals;
use kestrike::failover::planned::Deadline;
use kestrike::failover::reconcile::StandbyGate;
use kestrike::failover::records::{EXECUTION, Execution, Host, ShardRecord, VolumeRecord};
use kestrike::failover::report::{Ended as Label, RecoveryStatus};
use kestrike::failover::restart::LocalSource;
use kestrike::host::config::Config;
use kestrike::host::cycle::CycleEnd;
use kestrike::host::duties::STATUS_US;
use kestrike::host::incarnation::{
    Announce, Composition, Device, Ending, Held, Opening, Serving, Stopped,
};
use kestrike::host::lab::{LabHanded, lab_clock};
use kestrike::host::lane::Plane;
use kestrike::host::link::{Link, Run};
use kestrike::host::plan::{self, Plan};
use kestrike::host::recover::Role;
use kestrike::host::serve::{Attachment, Endpoint};
use kestrike::host::{Duties, Exit, HostGate, Incarnated, Inputs, Lane, incarnate};
use kestrike::native::{Burst, Dataplane, EnaPort, Handoff, Port, Returned};
use kestrike::net::{Keys, Owner};
use kestrike::storage::device::connect::ConnectError;
use kestrike::storage::store::{Client, Store, WatermarkLog};
use kestrike::storage::{BootClock, CpuSet, LinuxPlatform, ServingClock, SpdkAttachError, Storage};

use super::hold::hold;
use super::lines::say;
use super::nominations::{JOIN, Nominations};
use super::stage::Stage;

/// The tries of the `Starting` publication and of each hand-over of a final status: no agent takes a status
/// of this process, so one try is every try.
const TRIES: NonZeroU32 = NonZeroU32::MIN;
/// The drain bound of each teardown, in microseconds of the turn clock.
const PATIENCE_US: u64 = 30_000_000;
/// The cap of a roll at the tenure's bound, in microseconds. A roll starts only under a capture policy, and
/// the duties built here take none, so the cap ends no tenure.
const ROLL_US: u64 = 10_000_000;
/// How often a serving turn reads the store client's gain, in microseconds of the turn clock.
const CHECK_US: u64 = 10_000;
/// The longest one call of a park sleeps, in microseconds, so a stop request ends a park within it.
const SLICE_US: u64 = 50_000;
/// The period of a park's role reads, and of the role reads of a standby's wait, in microseconds.
const PARK_US: u64 = 1_000_000;
/// The detector window a standby's wait is told, in microseconds: two status periods. The wait bounds each
/// call of its view period by half its window and by one status period at the most, so under this window it
/// reads the link's inbox once a status period, the pace of its own publications. On a host with an agent the
/// window is the agent's detector window, the lifetime of a nomination at its mint. This process holds no
/// agent and the configuration states no detector window, so the value is the lab composition's own: a
/// nomination's expiry is its sender's, read against the boot clock.
const WINDOW_US: u64 = 2 * STATUS_US;

/// The sequence whose connect the driver calls, as the driver's own calls named it ahead of that connect
/// (INSTALL-BY-ROAD).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Road {
    /// The driver named none: no vetting step ran and no wait read its clock.
    Unnamed,
    /// The vetting step ran for a fresh first acquisition.
    Fresh,
    /// The vetting step ran for a restart.
    Restart,
    /// A standby's wait read its clock: a connect behind it is a takeover's, behind that takeover's
    /// acknowledged write.
    Takeover,
}

/// What the start hands the body beside the dataplane: the gates, the plan and the configuration it was
/// built from, the run and the label of the volume's last end, the link and the producer of its nominations,
/// the inputs of the sequences, the store's client, the host-local records, the storage, and the process's
/// stop flag and two handoffs.
pub(crate) struct Parts<'p, 'l, S: Store, L: WatermarkLog> {
    pub(crate) gate: &'p HostGate,
    pub(crate) standby: StandbyGate,
    pub(crate) config: &'p Config,
    pub(crate) plan: &'p Plan,
    pub(crate) keys: Keys<'p>,
    pub(crate) run: Run,
    pub(crate) ended: Option<Label>,
    /// The link the incarnation publishes to and whose inbox a standby's wait takes its nominations from.
    pub(crate) link: &'p Link,
    /// The producer that feeds the link's inbox, whose line the body says once it ended.
    pub(crate) nominations: &'p Nominations,
    pub(crate) inputs: Inputs,
    pub(crate) client: Client<S, L>,
    pub(crate) local: FreshRecords<'l>,
    pub(crate) metadata: &'p dyn Metadata,
    pub(crate) storage: &'p Storage<LinuxPlatform>,
    /// The CPUs the store lane runs on, the recovery helpers' set.
    pub(crate) cpus: CpuSet,
    pub(crate) stop: &'p AtomicBool,
    pub(crate) out: &'p Handoff,
    pub(crate) err: &'p Handoff,
}

/// How the body's incarnation ended.
#[derive(Debug)]
pub(crate) enum Outcome {
    /// The records name this host in no role: the incarnation function ran no sequence and no wait. A host
    /// the records name standby never ends so: its wait runs inside the incarnation function and ends
    /// through an exit.
    Waits(Role),
    Ended {
        /// The incarnation's one exit.
        exit: Exit,
        /// How the park behind an exit that parks ended, where one ran.
        left: Option<Exit>,
        /// The end of the store cycle, where a request of the incarnation ended unknown or failed as
        /// unavailable.
        cycle: Option<CycleEnd>,
        /// The refusal of the connect's install, which the fencer does not keep.
        install: Option<String>,
    },
}

/// Runs one incarnation over `dataplane` to its one exit and returns the port for the release beside the
/// outcome: the transport as the incarnation returned it, or the port its stop took and stopped
/// (ONE-COMPOSITION, STOP-ORDER).
pub(crate) fn incarnation<'b, 'e, 'l, S, L>(
    parts: Parts<'_, 'l, S, L>,
    dataplane: Dataplane<'b, 'e, LinuxPlatform>,
    stage: &Stage<'l>,
) -> (Returned<'b, 'e>, Outcome)
where
    S: Store + Send,
    L: WatermarkLog + Send,
{
    let Parts {
        gate,
        standby,
        config,
        plan,
        keys,
        run,
        ended,
        link,
        nominations,
        inputs,
        client,
        mut local,
        metadata,
        storage,
        cpus,
        stop,
        out,
        err,
    } = parts;
    let (arena, registration) = (dataplane.arena, dataplane.registration);
    let volume = inputs.holder().volume;
    let unbound = |_: Host| None::<InstanceId>;
    let (mut listing, mut refusals) = (config.listing(volume), Refusals::default());
    let mut recovery = RecoveryStatus::NO_ATTEMPT;
    // The fencer's clock is borrowed for as long as the arena, a lifetime the bring-up chooses for its
    // body. A process starts once, so the clock is allocated once and stays for the process's life.
    let fencing: &'static BootClock = Box::leak(Box::default());
    let turns = BootClock::default();
    // The turn clock: a reading the boot clock refuses repeats the last one.
    let last = Cell::new(0_u64);
    let now_us = || {
        last.set(turns.now_us().unwrap_or(last.get()));
        last.get()
    };
    // The road the driver's calls named, which the connect installs by (INSTALL-BY-ROAD).
    let road = Cell::new(Road::Unnamed);
    let vet =
        |client: &mut Client<S, L>, named: Role, volume: &VolumeRecord, shard: &ShardRecord| {
            match named {
                Role::Fresh => road.set(Road::Fresh),
                Role::Restart => road.set(Road::Restart),
                // The driver vets a restart and a fresh acquisition alone.
                Role::Standby { .. } | Role::Unnamed | Role::Retired => {}
            }
            plan.vet(client, volume, shard)
        };
    // The wait's clock reads the timeline of the turn clock, and its first reading names the standby's road:
    // the driver reads it for a standby role alone, ahead of each takeover it starts.
    let mut witness = || {
        if road.get() == Road::Unnamed {
            road.set(Road::Takeover);
        }
        now_us()
    };
    // The step a standby's enrollment persists the local record by, under the stage's owner lock, which the
    // host-local records read through as well.
    let mut persist = |key| stage.lock.persist_standby(stage.host, metadata, key);
    let install = Cell::new(None::<String>);
    let connect = || {
        let unconnected = |refused| Err(ConnectError::Attach(SpdkAttachError::Authority(refused)));
        let fresh = match road.get() {
            // No call of the driver named the sequence: nothing is installed, and the handle stays the
            // stage's for its stop.
            Road::Unnamed => return unconnected(AdmissionError::Binding),
            Road::Fresh => true,
            Road::Restart | Road::Takeover => false,
        };
        let Some(pending) = stage.take() else {
            return unconnected(AdmissionError::Binding);
        };
        let connected = match fresh {
            true => pending.install_fresh(metadata, registration),
            // The record the restart's second step checked, or the one the takeover's second step read:
            // the state directory's, through the stage's owner lock, which the install holds it to again.
            false => match LocalSource::local(stage.lock) {
                Ok(record) => pending.install_restart(registration, record),
                Err(_) => {
                    // The handle goes back to the stage for its stop: no install ran on it.
                    stage.put(pending);
                    return unconnected(AdmissionError::Record);
                }
            },
        };
        if let Err(ConnectError::Unready(_, unready)) = &connected {
            install.set(Some(format!("{unready:?}")));
        }
        connected
    };
    let (mut opens, mut record, mut sink) = (out, err, err);
    let composition = Composition {
        announce: Announce {
            link,
            run,
            ended,
            tries: TRIES,
            taken_us: 0,
        },
        inputs: &inputs,
        instance: &unbound,
        execution: Execution::new([0; EXECUTION]),
        client,
        local: &mut local,
        plane: &mut listing,
        refusals: &mut refusals,
        device: Device {
            connect,
            arena,
            clock: fencing,
        },
        clock: Box::new(BootClock::default()),
        recovery: &mut recovery,
        attachment: Attachment {
            storage,
            clock: lab_clock(),
            depth: plan::DEPTH,
            tick: plan::TICK,
        },
        endpoint: Endpoint {
            config: plan.owner(),
            keys,
            transport: dataplane.transport,
            receive: dataplane.view,
        },
        budget: dataplane.budget,
        serving: Serving {
            plane: Some(Plane(Box::new(config.listing(volume)))),
            bounds: plan::SUFFIX,
            periods: config.periods,
            capture: None,
            roll: Deadline::new(ROLL_US).ok(),
            requests: None,
            status_us: None,
        },
        stop,
        witness_us: &mut witness,
        window_us: WINDOW_US,
        persist: &mut persist,
        record: &mut record,
        sink: &mut sink,
        opens: &mut opens,
        patience_us: PATIENCE_US,
    };
    // The port the stop took out of the transport and stopped, for the release.
    let stopped_port = Cell::new(None::<EnaPort<'e>>);
    let cycle = Cell::new(None::<CycleEnd>);
    let (mut checked, mut parked) = (0_u64, 0_u64);
    let incarnated = std::thread::scope(|threads| {
        let lane =
            |client: &mut Option<Client<S, L>>| Lane::start(gate, threads, client, storage, cpus);
        // The library writes the open's line; the binary reports nothing of an open itself.
        let opened = |_: &Opening| {};
        incarnate(
            (gate, standby),
            composition,
            now_us,
            (vet, lane, opened),
            |_: &mut Owner<'_, '_, '_, _, _, _>, duties: &Duties<'_, _, _, _>, now: u64| {
                if now.saturating_sub(checked) < CHECK_US {
                    return None;
                }
                checked = now;
                let end = duties.observed().store.as_ref().and_then(CycleEnd::of)?;
                cycle.set(Some(end));
                Some(end.exit())
            },
            |held: Held<'_, '_, '_, LinuxPlatform, _, Burst<'b, EnaPort<'e>>>| {
                let (handed, transport) = match held {
                    Held::Driver { disk, transport } => (Some(LabHanded::Driver(disk)), transport),
                    Held::Table { table, transport } => (Some(LabHanded::Table(table)), transport),
                    Held::Transport(transport) => (stage.take().map(LabHanded::Pending), transport),
                    Held::Volume { .. } => hold("a volume that did not quiesce keeps its driver"),
                    Held::Owner(_) => hold("an owner that did not shut down keeps its driver"),
                    Held::Unwound(_) => hold("a release that unwound dropped its driver unstopped"),
                };
                if let Some(handed) = handed
                    && let Err(cause) = stage.halt(handed)
                {
                    hold(&cause);
                }
                let mut port = transport.into_port();
                if port.stop().is_err() {
                    hold("the port's stop stayed unproven");
                }
                stopped_port.set(Some(port));
                Ok::<(), Infallible>(())
            },
            |bound_us: u64| {
                // The producer's line, once, where it ended while a wait or a park ran.
                if let Some(line) = nominations.ended() {
                    say(err, line);
                }
                let slice = bound_us.min(SLICE_US);
                std::thread::sleep(Duration::from_micros(slice));
                parked += slice;
                let passed = parked >= PARK_US;
                if passed {
                    parked = 0;
                }
                passed
            },
        )
    });
    let install = install.take();
    // The tenure ended: the producer ends with it, and its line is said where no wait or park said it.
    let (line, joined) = nominations.finish(JOIN);
    if let Some(line) = line {
        say(err, line);
    }
    if !joined {
        say(
            err,
            "the nominations' producer is inside a read of standard input and is kept unjoined",
        );
    }
    let (returned, outcome) = match incarnated {
        Incarnated::Waits {
            role, transport, ..
        } => (Some(transport), Outcome::Waits(role)),
        Incarnated::Ended(ending) => {
            let Ending {
                exit,
                left,
                stopped,
                client,
                ..
            } = ending;
            // The tally of the client's whole life names an end that the serving turns' gain did not
            // show: a request of the role read, of the sequence or of the park.
            let tallied = client.and_then(|client| CycleEnd::of(&client.outcomes()));
            let returned = match stopped {
                Stopped::Nothing(transport) => Some(transport),
                Stopped::Custody(Ok(())) => None,
                Stopped::Custody(Err(never)) => match never {},
            };
            let outcome = Outcome::Ended {
                exit,
                left,
                cycle: cycle.get().or(tallied),
                install,
            };
            (returned, outcome)
        }
    };
    let returned = match (returned, stopped_port.take()) {
        (Some(transport), _) => Returned::Transport(transport),
        (None, Some(port)) => Returned::Port(port),
        // A stop that returned handed its port over first, so no end reaches this arm with a port at
        // large; an end that did would have no port to give the release.
        (None, None) => hold("the incarnation's stop handed no port back"),
    };
    (returned, outcome)
}
