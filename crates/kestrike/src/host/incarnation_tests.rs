use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use super::{
    Announce, Begun, Composition, Device, Ending, Fell, Held, OPEN, OpenLine, Opening, PassShape,
    Point, REGISTRANT, Retiring, Serving, Stopped, UNANNOUNCED, UNCOMPOSED, UNVETTED, UNWINDOWED,
    Unbegun, Waiting, begin, dutied, incarnate, settle, unserved, written,
};
use crate::failover::admission::AdmissionError;
use crate::failover::arbiter::Partition;
use crate::failover::detect::tests::{bounds as watch_bounds, clock};
use crate::failover::evidence::{Pair, RegistrantDigests};
use crate::failover::fresh::tests::{self as fresh_tests, registrant};
use crate::failover::fresh::{self, Refusals};
use crate::failover::identity::Key as ReservationKey;
use crate::failover::planned::{Deadline, RequestKey};
use crate::failover::poll::Holder;
use crate::failover::reconcile::{Reconciler, StandbyGate};
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    ERA, EXECUTION, EventKind, Execution, Host, Namespace, Reach, ShardRecord, VolumeId,
    VolumeRecord, VolumeState,
};
use crate::failover::report::{
    Ended as Label, FellBack, Metadata, Phase, Reader, Recovery as Part, RecoveryCheck,
    RecoveryKind, RecoveryNext, RecoveryOutcome, RecoveryStatus, StoreClass, VolumeEntry,
};
use crate::failover::restart;
use crate::failover::restart::tests::{own, shard_now};
use crate::failover::retire::Target;
use crate::failover::serving::{Cause as Withdrawal, Event, State};
use crate::failover::sim::host;
use crate::failover::single_reach::{HoldRecords, HoldSource};
use crate::failover::takeover::tests::{
    b_host, c_host, c_pair, instance_of, rewrite, rewrite_volume, stored_c, volume_now,
};
use crate::failover::withhold::Withhold;
use crate::host::agent::tests::{boot_of, directory, keys, reader_key, reporting};
use crate::host::agent::{Agent, Inputs as Turn, RESTART_GRACE_US, STALE_US, Synced};
use crate::host::cause::Cause;
use crate::host::duties::tests::periods;
use crate::host::duties::{Open, Periods, Records, STATUS_US};
use crate::host::fallback::Fallback;
use crate::host::fencer_tests::{Driving, behind_the_look, commands, shared_table};
use crate::host::inputs::Inputs;
use crate::host::lane::{Job, Lane, Plane};
use crate::host::link::tests::run;
use crate::host::link::{Incarnation, Link, Run, Status};
use crate::host::recover::{Recovery, Role, Sources, survey};
use crate::host::recover_tests::{
    BitterClock, CLOCK_THEN_CONNECTOR, SourClock, Watch, WatchedCapture, WatchedClock, fresh_own,
    inputs, own_holds, recovered_on,
};
use crate::host::serve::clock_line_tests::Dropping;
use crate::host::serve::tests::{
    Wire, attachment, earlier_format, endpoint, endpoint_on, host_over, inline, turns,
    warm_volume_with,
};
use crate::host::serve::{
    Attachment, Endpoint, Handover, Rising, bring_up, ended_short, start_up, teardown, turn_up,
};
use crate::host::time_namespace::{PROC_TIME_INIT_INO, Refused, Source};
use crate::host::{Duties, Exit, HostGate, Refusal, Rerun};
use crate::net::link::{Faults, network};
use crate::net::owner_tests::{Mux, collect, keyed_client};
use crate::net::ownership::{ActivatedEpoch, ShardGeneration};
use crate::net::{KEY_LEN, Keys, Outcome as Fetched, Owner, Releases, SessionState};
use crate::storage::checkpoint::Cut;
use crate::storage::device::DeviceStatus;
use crate::storage::device::connect::ConnectError;
use crate::storage::device::sim::{Fault, Media, SimControl, Unwind};
use crate::storage::gate_fixture::{
    Control, Reserving, Ticking, ZeroClock, arena_with, bounds_with, foreign, limits,
};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::portable::{self, Untrusted};
use crate::storage::store::sim::{Arm, AsReconciler, MemLog, Recorder, Request, Shared};
use crate::storage::store::{Client, Item, Key, Outcome, Store, StoreError, Unavailable, Write};
use crate::storage::store_tests::shard;
use crate::storage::test_platform::{Fail, Op, TestPlatform};
use crate::storage::warm_sim::{object_key, storage};
use crate::storage::{
    AttachError, BufferArena, CaptureConfig, EngineBudget, LoadCause, LoadRefusal, OpenReason,
    OsCode, QuiesceProgress, ServingClock, SpdkAttachError, Storage, WarmSource,
};

#[path = "incarnation_program_lock_tests.rs"]
mod program_lock;

#[path = "incarnation_standby_tests.rs"]
mod standby;

#[path = "incarnation_envelope_tests.rs"]
mod envelope;

#[path = "incarnation_early_end_tests.rs"]
pub(crate) mod early_end;

#[path = "incarnation_uncompletable_tests.rs"]
mod uncompletable;

#[path = "incarnation_target_tests.rs"]
mod target;
#[path = "incarnation_unheld_park_tests.rs"]
pub(crate) mod unheld_park;

#[path = "incarnation_drop_record_tests.rs"]
mod drop_record;

#[path = "incarnation_single_reach_tests.rs"]
pub(crate) mod single_reach;

#[path = "incarnation_refused_connect_tests.rs"]
mod refused_connect;

#[path = "incarnation_held_sequence_tests.rs"]
mod held_sequence;

#[path = "incarnation_close_tests.rs"]
mod close;
#[path = "incarnation_refused_starts_tests.rs"]
mod refused_starts;

#[path = "incarnation_owners_tests.rs"]
mod owners;

#[path = "incarnation_owner_body_tests.rs"]
mod owner_body;

#[path = "incarnation_take_back_tests.rs"]
mod take_back;

/// The records, the reservation and the media one incarnation runs over: the warm volume its owner restarts on,
/// or a volume that awaits its fresh first acquisition.
struct World {
    store: Shared,
    registry: Control,
    media: Option<Media>,
    /// The incarnation runs as C, the warm volume's named standby, in place of the volume's owner: it issues as
    /// C's pair, reads C's local record, and its lookup resolves each host's instance, as a takeover's peers need.
    standby: bool,
    /// The local record of another host, as which the incarnation runs in C's place: it reads that record and issues
    /// as its pair.
    other: Option<fn() -> LocalRecord>,
    /// The bytes of a device that awaits its first format, in place of a blank one.
    unformatted: Option<Media>,
}

impl World {
    /// The warm volume at `E = 4`, whose suffix block fails its check when `damaged`.
    fn warm(damaged: bool) -> Self {
        let (store, media, _) = warm_volume_with(damaged);
        Self {
            store,
            registry: own_holds(),
            media: Some(media),
            standby: false,
            other: None,
            unformatted: None,
        }
    }

    /// The warm volume, for an incarnation of C, its named standby.
    fn standby() -> Self {
        Self {
            standby: true,
            ..Self::warm(false)
        }
    }

    fn fenced() -> Self {
        let world = Self::standby();
        crate::failover::takeover::tests::fence_owner(&world.store);
        world
    }

    fn fresh() -> Self {
        Self {
            store: fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record()),
            registry: shared_table(Vec::new()),
            media: None,
            standby: false,
            other: None,
            unformatted: None,
        }
    }

    /// A volume whose record is retired, which reads `Retired` for its owner.
    fn retired() -> Self {
        let retired = VolumeRecord {
            state: VolumeState::Retired,
            ..fresh_tests::volume_record()
        };
        Self {
            store: fresh_tests::store(fresh_tests::shard_record(0), retired),
            ..Self::fresh()
        }
    }

    fn pair(&self) -> Pair {
        match (&self.media, self.other) {
            (Some(_), Some(other)) => other().pair(),
            (Some(_), None) if self.standby => c_pair(),
            (Some(_), None) => own(),
            (None, _) => fresh_own(),
        }
    }

    fn driver(&self) -> (Reserving, SimControl) {
        match &self.media {
            Some(media) => host_over(&self.registry, media, self.pair()),
            None => match &self.unformatted {
                Some(media) => host_over(&self.registry, media, fresh_own()),
                None => crate::host::fencer_tests::host(&self.registry, fresh_own(), 1),
            },
        }
    }

    fn local(&self) -> fresh_tests::Records {
        let log = fresh_tests::Log::default();
        match (&self.media, self.other) {
            (Some(_), Some(other)) => fresh_tests::holding(&log, other()),
            (Some(_), None) if self.standby => {
                let record = stored_c().0.expect("C's local record");
                fresh_tests::holding(&log, record)
            }
            (Some(_), None) => {
                fresh_tests::holding(&log, crate::failover::assignment_tests::record())
            }
            (None, _) => fresh_tests::records(&log),
        }
    }
}

/// The serving inputs of a tenure that takes the link builder alone.
fn linked() -> Serving {
    Serving {
        plane: None,
        bounds: crate::host::lane::tests::bounds(),
        periods: periods(),
        capture: None,
        roll: None,
        spaced: false,
        requests: None,
        status_us: Some(STATUS_US),
        next_start: None,
    }
}

/// How the store lane's start goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    Starts,
    /// Fails with the client left in its place.
    Fails,
    /// Fails with the client left in its place, by an error of another kind that carries a payload whose drop
    /// is quiet.
    Carries,
    /// Unwinds with the client left in its place.
    Unwinds,
    /// Fails with the client left in its place, by an error whose drop unwinds.
    Bursts,
    /// Takes the client, drops it with the lane it started, and fails with another kind of error than a start
    /// that leaves the client.
    Drops,
    /// Takes the client, drops it with the lane it started, and unwinds.
    Loses,
    /// Starts, and hands over a lane with a job outstanding.
    Busy,
    /// Fails with the client left in its place, by an error that unwinds as it drops.
    Sours,
    /// Takes the client, drops it with the lane it started, and fails by an error that unwinds as it drops.
    SoursTaken,
}

/// The payload of the start's error under [`Start::Carries`]: a text, which no part of the incarnation's end
/// holds.
const PAYLOAD: &str = "the start's own words";

/// The payload of the start's error under [`Start::Bursts`]: its drop unwinds.
#[derive(Debug)]
struct Bursting;

impl std::fmt::Display for Bursting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a start's error whose drop unwinds")
    }
}

impl std::error::Error for Bursting {}

impl Drop for Bursting {
    fn drop(&mut self) {
        panic!("the drop of the start's error unwinds");
    }
}

type Reading<'d> = Box<dyn FnMut(u32, &SimControl, &AtomicBool) + 'd>;

/// A case's vetting step: what the caller's closure answers the records of the role read with.
type Vet = Box<
    dyn FnMut(
        &mut Client<Recorder, MemLog>,
        Role,
        &VolumeRecord,
        &ShardRecord,
    ) -> Result<(), String>,
>;

/// The vetting step of a caller with nothing to vet.
fn admitted<S, L>(
    _: &mut Client<S, L>,
    _: Role,
    _: &VolumeRecord,
    _: &ShardRecord,
) -> Result<(), String> {
    Ok(())
}

/// The signals of a standby's wait for a case whose role holds a sequence of its own: `begin` reads none of
/// them for such a role, and each fails the case that calls it.
fn unwaited() -> Waiting<
    'static,
    impl FnMut(u64) -> bool,
    impl FnMut() -> u64,
    impl FnMut(ReservationKey) -> Result<LocalRecord, AdmissionError>,
> {
    static UNSTOPPED: AtomicBool = AtomicBool::new(false);
    Waiting {
        stop: &UNSTOPPED,
        period: |_| panic!("a role that holds a sequence waits out no view period"),
        now: || panic!("a role that holds a sequence reads no witness clock"),
        window_us: 0,
        persist: |_| panic!("a role that holds a sequence persists no local record"),
        attached: Box::leak(Box::new(|| {
            panic!("a role that holds a sequence asks for no device")
        })),
    }
}

/// What a case's hook applies to the authority in a turn, from the state of the duties' open and the withhold's
/// inputs as the turn's duties left them.
type Applying = Box<dyn FnMut(Open, Withhold) -> Vec<Event>>;

/// What a case runs at a reading of the turn clock behind a bring-up that ended short: it takes the device's
/// control and the reading's count.
type Draining = Box<dyn FnMut(&SimControl, u32)>;

/// How a case drives one incarnation.
struct Drive<'d> {
    /// The exit the caller's hook returns from the first serving turn; with `None` that turn sets the stop flag.
    exit: Option<Exit>,
    /// Sets the stop flag in the turn that returns `exit`, so a park behind it begins with the flag set.
    halted: bool,
    /// What the caller's hook returns in each turn, from the state of the duties' open, in place of `exit`: it
    /// sets no stop, so the duties, the owner's state or this hook end the tenure.
    hooked: Option<Box<dyn FnMut(Open) -> Option<Exit> + 'd>>,
    /// The hook of the first serving turn withdraws the authority for a recorded force detach, returns no exit
    /// and sets no stop: the state it leaves the owner in ends the tenure with a request to retire.
    detached: bool,
    /// The hook applies to the authority, in order, the events this returns in a turn, and none in a turn for
    /// which it returns none; the hook returns no exit and sets no stop in any turn.
    applying: Option<Applying>,
    /// Holds the hook back until the owner has an entry to report: its turns return no exit and set no stop
    /// before the first serving turn whose owner holds a recorded view.
    entered: bool,
    start: Start,
    /// Runs in the connect, the sequence's first device step.
    connecting: Box<dyn FnMut()>,
    /// Runs as the store lane starts.
    started: Box<dyn FnMut()>,
    /// Runs in the caller's stop.
    stopping: Box<dyn FnMut()>,
    /// The turn clock invokes `closing` on its first read after the last serving turn.
    closing: Box<dyn FnMut()>,
    /// The attach error the connect returns in place of the driver.
    refused: Option<SpdkAttachError>,
    /// `connect` advances the step clock by `connect_us` microseconds; a drive with a nonzero `connect_us`
    /// starts that clock at [`STEPS_BASE_US`]. When `refused` is `None` and
    /// `connect_us >= ADMIN_LIMIT_US`, `connect` returns its driver unready with
    /// [`SpdkAttachError::HostIdUnconfirmed`].
    connect_us: u64,
    /// Closes the storage ahead of the incarnation, so the volume's attach refuses.
    closed: bool,
    /// Issues the storage's facade ahead of the incarnation, so a tenure's start-up is refused ahead of the
    /// volume's attach, with the driver in its custody.
    issued: bool,
    /// Fills the storage's reader registrations ahead of the incarnation, so the bring-up ends short behind its
    /// attach with the volume in custody.
    crowded: bool,
    /// The drain bound of the incarnation's teardowns.
    patience_us: u64,
    /// The window of the bounds the incarnation's inputs hold, in place of the fixtures' unbounded one.
    window: Option<u64>,
    /// The request limit that the incarnation's store returns.
    request_us: Option<u64>,
    /// Runs at each reading of the turn clock behind the point where the bring-up ended short, with the device's
    /// control and the reading's count from one. The first is the reading a volume's drain starts at.
    drain: Draining,
    /// `reading` runs before each turn-clock reading with the reading's count from one, the device's control and
    /// the stop flag.
    reading: Reading<'d>,
    serving: Serving,
    budget: usize,
    log: MemLog,
    /// Makes the caller's stop refuse every custody it is handed, the driver, a transport alone and the custody
    /// of a refused connect among them, as a stop that is not proven. One custody passes it: a fencer's table
    /// where the case sets `stops_table`, which the stop ends itself.
    unproven: bool,
    /// Runs where [`incarnate`] takes a bring-up that ended short of `Live`, ahead of its fallback.
    short: Box<dyn FnMut()>,
    /// Makes the caller's report of the open unwind.
    report_unwinds: bool,
    /// Sets the stop flag in the connect, so the bring-up begins with the flag set.
    stop_at_connect: bool,
    /// Runs in each call of the caller's `park`.
    park: &'d mut dyn FnMut(),
    /// The calls of `park` one view period takes: each call but the last of a period returns that the period
    /// goes on.
    park_calls: u32,
    /// The harness sets the stop flag when the park's view-period count equals `park_periods`.
    park_periods: u32,
    /// How long the incarnation waits for the agent's take of its `Starting` status ([`Announce::taken_us`]).
    taken_us: u64,
    /// Makes the caller's lookup of a host's instance unwind.
    lookup_unwinds: bool,
    /// The tries of the `Starting` publication and of each hand-over of a final status ([`Announce::tries`]).
    tries: u32,
    /// Sets the stop flag inside this call of `park`, counted from one. A call that ends a view period stores
    /// the flag again behind it, as every such call does, so a case names a call inside a period.
    stops_in_park: Option<u32>,
    /// Makes each call of `park` store the stop flag and answer at once that its period passed, as the park of
    /// a caller that holds no process parked does, in place of the stop at the end of period `park_periods`.
    halts_in_park: bool,
    /// Gives the attachment a physical clock whose one reading is untrusted, so the bring-up holds on a clock
    /// refusal.
    untrusted: bool,
    /// Plants a second write of the open's line (`incarnation::TWICE`). The harness then leaves the judgment
    /// by [`one_line`] to the case.
    twice: bool,
    /// Makes the open writer refuse the open lines it is offered in this way, each of them or the first alone
    /// as the way states.
    opens_refuse: Option<Refusing>,
    /// The run the incarnation is announced with.
    run: Run,
    /// The volume's recovery status that the caller hands the incarnation ([`Composition::recovery`]).
    recovery: RecoveryStatus,
    /// The holder of the incarnation's inputs, whose volume the open line names.
    holder: Holder,
    /// Gives the open writer one whole line of another tag ahead of the incarnation, so the stream holds a
    /// line that is no open beside the open's.
    beside: bool,
    /// The caller's vetting step.
    vet: Vet,
    /// The caller's intake of a restart's request to retire: what it answers a request it is handed. A plain
    /// drive's refuses, as a caller with no supervisor behind it does.
    intake: Box<dyn FnMut(Retiring) -> bool>,
    /// The tenure's serving clock.
    clock: Box<dyn ServingClock>,
    /// The exit label of the volume's last end that the run is started with ([`Announce::ended`]).
    ended: Option<Label>,
    unsettled: bool,
    /// The clock a standby role's wait reads its nominations against ([`Composition::witness_us`]).
    witness_us: Box<dyn FnMut() -> u64>,
    /// The detector window a standby role's wait is told ([`Composition::window_us`]): two status periods in a
    /// plain drive, so the wait bounds each call of the park by one status period, as a park does. The harness
    /// holds each call of the park to the bound this window gives, so a drive of a role that parks leaves it.
    window_us: u64,
    /// The step that persists the local record of a standby role's enrollment ([`Composition::persist`]).
    persist: Box<dyn FnMut(ReservationKey) -> Result<LocalRecord, AdmissionError>>,
    storage: fn() -> Storage<TestPlatform>,
    keyed: Option<(Keys<'d>, [u8; KEY_LEN])>,
    attached: Box<dyn FnMut() -> bool>,
    /// The code with which the arena's platform refuses `lock_program`.
    unlocked: Option<OsCode>,
    /// The attach error of an install that refused on the attached driver: the connect hands the driver back
    /// unready with it, in place of a connected pair.
    unready: Option<SpdkAttachError>,
    /// Makes the caller's stop prove the stop of a fencer's table that still owns a command, where it refuses
    /// such a table otherwise.
    stops_table: bool,
    /// The host-local records the incarnation reads and writes, in the place of the world's own: a case of a
    /// volume's next incarnation gives the record its first start persisted. `None` in a plain drive.
    records: Option<fresh_tests::Records>,
    /// The faults the device clock of a world with no medium of its own gives the commands it sees, in their
    /// order. None in a plain drive.
    faults: Vec<Option<Fault>>,
    /// When `word` is `Some`, the harness uses it as the incarnation's stop word.
    word: Option<&'d AtomicBool>,
    /// When `arena` is `Some`, the incarnation's device and table take their buffers from it.
    arena: Option<&'d BufferArena<TestPlatform>>,
    range: Option<&'d owner_body::Hands<'d>>,
    window_ends: Option<&'d AtomicU64>,
    /// The recorder of the incarnation's store requests, for a case that marks points of its own among them
    /// ([`Recorder::device`]). The harness makes one for a plain drive.
    recorder: Option<Recorder>,
}

/// A whole line of another tag than the open line's, as another writer of the same stream gives beside an open.
const BESIDE: &[u8] = b"another volume=vol-0123456789abcdef0\n";

/// How the harness's open writer refuses an open line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusing {
    /// Answers `BrokenPipe`.
    Errs,
    /// Answers `Interrupted` to its first open line, and takes the line at a later call.
    Interrupted,
    /// Unwinds inside the call.
    Unwinds,
    /// Takes the line but its last two bytes and answers that count, so what it holds begins with the open
    /// line's tag and ends inside the line's last field.
    Part,
    /// Answers an error that unwinds as it drops.
    Sours,
    /// Answers `WouldBlock` to its first open line, and takes the line at a later call.
    Full,
    /// Answers that it took no byte of its first open line, and takes the line at a later call.
    Zero,
}

impl Drive<'_> {
    /// A drive to a stop at the first serving turn. A park ends at its second period, through the stop.
    fn plain() -> Self {
        Self {
            exit: None,
            halted: false,
            hooked: None,
            detached: false,
            applying: None,
            entered: false,
            start: Start::Starts,
            connecting: Box::new(|| {}),
            started: Box::new(|| {}),
            stopping: Box::new(|| {}),
            closing: Box::new(|| {}),
            refused: None,
            connect_us: 0,
            closed: false,
            issued: false,
            crowded: false,
            patience_us: u64::MAX,
            window: None,
            request_us: Some(1),
            drain: Box::new(|_, _| {}),
            reading: Box::new(|_, _, _| {}),
            serving: linked(),
            budget: 1 << 26,
            log: MemLog::default(),
            unproven: false,
            short: Box::new(|| {}),
            report_unwinds: false,
            stop_at_connect: false,
            park: Box::leak(Box::new(|| {})),
            park_calls: 1,
            park_periods: 2,
            taken_us: 0,
            lookup_unwinds: false,
            tries: 1,
            stops_in_park: None,
            halts_in_park: false,
            untrusted: false,
            twice: false,
            opens_refuse: None,
            run: run(2),
            recovery: RecoveryStatus::NO_ATTEMPT,
            holder: *inputs().holder(),
            beside: false,
            vet: Box::new(admitted),
            intake: Box::new(|_| false),
            clock: Box::new(ZeroClock),
            ended: None,
            unsettled: false,
            witness_us: Box::new(|| 0),
            window_us: 2 * STATUS_US,
            persist: Box::new(|_| panic!("an enrolled standby persists no local record")),
            storage: || storage(1),
            keyed: None,
            attached: Box::new(|| true),
            unlocked: None,
            unready: None,
            stops_table: false,
            records: None,
            faults: Vec::new(),
            word: None,
            arena: None,
            range: None,
            window_ends: None,
            recorder: None,
        }
    }
}

/// What one incarnation left: its end, with `()` for a transport that came back; the
/// open its caller was told of; the calls of its caller's closures and the points it passed, in order (`told` for
/// the open's outcome, `turn` for a serving turn, `stop` for the caller's stop, `lane` for the lane's end, `park`
/// for a park period, `short` and `handed` for a bring-up that ended short and a final status handed over); what
/// ran from the lane's start to the open's outcome (`start`, `clock` for a reading of the turn clock, `told`); the
/// volume's recovery status; and the store's recorder.
struct Ran {
    ending: Option<Ending<Recorder, MemLog, (), ()>>,
    opened: Option<Opening>,
    events: Vec<&'static str>,
    opening: Vec<&'static str>,
    /// The incarnation's trace: every entry of `events` in its place among the lane's start (`start`), every
    /// reading of the turn clock (`clock`) and every call of the record writer (`record`) and of the sink
    /// (`sink`), from the incarnation's first reading to its last.
    order: Vec<&'static str>,
    status: RecoveryStatus,
    recorder: Recorder,
    /// The store requests the incarnation issued ahead of the caller's stop, in order; `recorder` holds the
    /// requests behind it. Empty where no stop ran.
    before_stop: Vec<Request>,
    /// What the caller's stop was handed, `None` where no stop ran.
    custody: Option<Handed>,
    /// `readings` counts calls to the turn clock `now`.
    readings: u32,
    /// What the tenure's record writer and the bring-up's sink took.
    lines: (Vec<u8>, Vec<u8>),
    /// The bytes the incarnation's open writer took.
    opens: Vec<u8>,
    /// Each `write` call the open writer was given, in order.
    offered: Vec<Offer>,
    /// The flushes the open writer was given.
    flushes: usize,
    /// The incarnation of the run the incarnation was announced with.
    numbered: Incarnation,
    /// The volume of the inputs the incarnation was composed with.
    volume: VolumeId,
    /// The drops of the errors that unwind as they drop: a souring writer's and a souring start's.
    soured: usize,
    /// For each serving turn whose duties returned an exit, the events that stood at the point of that exit.
    duty_ends: Vec<usize>,
    charged: usize,
    client: Option<(SessionState, Option<Fetched>)>,
    /// The bytes of the client's GET.
    fetched: Vec<u8>,
    /// The first two fields count `lock_program` calls on the arena's platform as of the first turn-clock
    /// reading and the incarnation's end, respectively. The third is true where the first such call follows
    /// the arena's last map or populate call.
    locks: (usize, usize, bool),
    left: Option<owner_body::LeftBehind>,
}

const ADMIN_LIMIT_US: u64 = 30_000_000;
/// Where the step clock of a drive with a `connect_us` starts, so a wait differs from a reading.
const STEPS_BASE_US: u64 = 1 << 40;

struct StepsAhead<'c>(&'c dyn ServingClock, &'c Cell<u64>);

impl ServingClock for StepsAhead<'_> {
    fn now_us(&self) -> Option<u64> {
        Some(self.0.now_us()? + self.1.get())
    }
}

/// The custody a caller's stop was handed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Handed {
    Driver,
    Table,
    /// A volume, with the progress of its last close and the driver calls the device had counted at the stop.
    Volume(Option<QuiesceProgress>, usize),
    Owner,
    Transport,
    /// The transport alone, in the custody that says the connect ran and returned an attach error.
    Refused,
    /// What a release that unwound left: whether the transport came with it, and the driver calls the device had
    /// counted at the stop.
    Unwound(bool, usize),
}

/// Puts back the hook that stood for the points inside an incarnation, that of an incarnation in whose wait this one
/// runs or none, and clears a case's plant of a second write of the open's line, on return and on unwind.
struct Planted(Option<super::Planted>);

impl Drop for Planted {
    fn drop(&mut self) {
        super::AT.with(|at| drop(at.replace(self.0.take())));
        super::TWICE.set(false);
    }
}

/// One `write` call the open writer was given: how many entries of the incarnation's trace ([`Ran::order`])
/// stood at the call, the bytes it carried, whole, and how many of them the writer took.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Offer {
    at: usize,
    bytes: Vec<u8>,
    taken: usize,
}

impl Offer {
    /// A call at `at` whose bytes the writer took whole.
    fn whole(at: usize, bytes: &[u8]) -> Self {
        Self {
            at,
            bytes: bytes.to_vec(),
            taken: bytes.len(),
        }
    }

    /// Whether the call carried text of the open line's tag.
    fn opens(&self) -> bool {
        self.bytes.starts_with(OPEN.as_bytes())
    }
}

/// The open writer of the harness. It keeps each `write` call it was given as an [`Offer`], ahead of its
/// answer, with the count of bytes it took of the call, and the bytes it took. With `refuses` it refuses the offers of its `tag`, the open line's unless a case names another ([`Opens::turning_down`]), in that way, each
/// of them or the first alone as the way states, and takes text of another tag whole. The driver calls no
/// flush: the writer counts each, and [`one_line`] refuses a count above none.
struct Opens {
    bytes: Vec<u8>,
    offered: Vec<Offer>,
    flushes: usize,
    order: Rc<RefCell<Vec<&'static str>>>,
    refuses: Option<Refusing>,
    tag: &'static str,
    /// Counts the drops of the errors a souring writer answered.
    soured: Arc<AtomicUsize>,
}

impl Opens {
    fn new(order: &Rc<RefCell<Vec<&'static str>>>, refuses: Option<Refusing>) -> Self {
        Self {
            bytes: Vec::new(),
            offered: Vec::new(),
            flushes: 0,
            order: Rc::clone(order),
            refuses,
            tag: OPEN,
            soured: Arc::default(),
        }
    }

    /// The writer with its way of refusing turned on the offers of `tag` in the open line's place.
    fn turning_down(self, tag: &'static str) -> Self {
        Self { tag, ..self }
    }
}

impl std::io::Write for Opens {
    fn write(&mut self, line: &[u8]) -> std::io::Result<usize> {
        let offer = Offer {
            at: self.order.borrow().len(),
            bytes: line.to_vec(),
            taken: 0,
        };
        let tag = self.tag.as_bytes();
        let refuses = self.refuses.filter(|_| offer.bytes.starts_with(tag));
        self.offered.push(offer);
        let tagged = |offer: &&Offer| offer.bytes.starts_with(tag);
        let opens = self.offered.iter().filter(tagged).count();
        let part = match refuses {
            Some(Refusing::Errs) => return Err(std::io::ErrorKind::BrokenPipe.into()),
            Some(Refusing::Interrupted) if opens == 1 => {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            Some(Refusing::Full) if opens == 1 => {
                return Err(std::io::ErrorKind::WouldBlock.into());
            }
            Some(Refusing::Zero) if opens == 1 => return Ok(0),
            Some(Refusing::Unwinds) => std::panic::resume_unwind(Box::new("the writer unwound")),
            Some(Refusing::Part) => line.len().saturating_sub(2),
            Some(Refusing::Sours) => {
                let sours = Dropping(Arc::clone(&self.soured));
                return Err(std::io::Error::other(sours));
            }
            Some(Refusing::Interrupted | Refusing::Full | Refusing::Zero) | None => line.len(),
        };
        self.bytes.extend_from_slice(&line[..part]);
        if let Some(offer) = self.offered.last_mut() {
            offer.taken = part;
        }
        Ok(part)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.flushes += 1;
        Ok(())
    }
}

/// The record writer and the sink of the harness. Each takes what it is given whole and adds its name to the
/// incarnation's trace at each `write` call, so the trace orders a call of either among the open's offer and
/// the caller's report.
struct Traced {
    name: &'static str,
    bytes: Vec<u8>,
    order: Rc<RefCell<Vec<&'static str>>>,
}

impl Traced {
    fn new(name: &'static str, order: &Rc<RefCell<Vec<&'static str>>>) -> Self {
        Self {
            name,
            bytes: Vec::new(),
            order: Rc::clone(order),
        }
    }
}

impl std::io::Write for Traced {
    fn write(&mut self, line: &[u8]) -> std::io::Result<usize> {
        self.order.borrow_mut().push(self.name);
        self.bytes.extend_from_slice(line);
        Ok(line.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Gives a closure the signature of an incarnation's hook, so its owner's lifetimes are the incarnation's.
fn as_hook<'s, 'a, 'm, 'l, F>(hook: F) -> F
where
    F: FnMut(
        &mut Owner<'s, 'a, 'm, TestPlatform, Reserving, Mux<'a>>,
        &Duties<'l, Recorder, MemLog, TestPlatform>,
        u64,
    ) -> Option<Exit>,
{
    hook
}

/// One incarnation over `world` that publishes to `link`, through [`incarnate`], with the recovery helpers and
/// the store lane inline. The caller's stop takes a driver, a transport alone or the custody of a refused connect
/// as stopped and refuses every
/// other custody but a fencer's table where the case sets `stops_table`, which it stops itself; where the case
/// sets `unproven` it refuses every custody but that table. Every incarnation that ended is
/// held to [`paired`]. Every run is
/// held to [`one_line`] unless its case planted a second write of the open's line. The rule reads what the
/// driver offered, so it holds a run over a writer that refuses as well; what such a writer took is its case's
/// to hold.
fn built_then_locked(arena: &BufferArena<TestPlatform>) -> bool {
    let calls = arena.platform().log().all();
    let built = calls
        .iter()
        .rposition(|call| matches!(call.op, Op::Map | Op::MapHuge(_) | Op::Populate));
    let locked = calls.iter().position(|call| call.op == Op::LockProgram);
    built.is_some() && locked > built
}

fn incarnation(world: &World, link: &Link, drive: Drive<'_>) -> Ran {
    let volume = (drive.storage)();
    incarnation_over(world, link, drive, &volume)
}

fn incarnation_over(
    world: &World,
    link: &Link,
    drive: Drive<'_>,
    volume: &Storage<TestPlatform>,
) -> Ran {
    let Drive {
        exit,
        halted,
        mut hooked,
        detached,
        mut applying,
        entered,
        start,
        mut connecting,
        mut started,
        mut stopping,
        mut closing,
        refused,
        connect_us,
        closed,
        issued,
        crowded,
        patience_us,
        window,
        request_us,
        mut drain,
        mut reading,
        serving,
        budget,
        log,
        unproven,
        mut short,
        report_unwinds,
        stop_at_connect,
        park,
        park_calls,
        park_periods,
        taken_us,
        lookup_unwinds,
        tries,
        stops_in_park,
        halts_in_park,
        untrusted,
        twice,
        opens_refuse,
        run: announced,
        recovery,
        holder,
        beside,
        vet,
        intake,
        clock,
        ended,
        unsettled,
        mut witness_us,
        window_us,
        mut persist,
        storage: _,
        keyed,
        mut attached,
        unlocked,
        unready,
        stops_table,
        records,
        faults,
        word,
        arena: lent,
        range,
        window_ends,
        recorder,
    } = drive;
    let (disk, control) = world.driver();
    let pair = world.pair();
    let own;
    let arena = match lent {
        Some(lent) => lent,
        None => {
            own = arena_with(16, 9);
            &own
        }
    };
    if let Some(code) = unlocked {
        arena.platform().fail_at(Fail {
            op: Op::LockProgram,
            ordinal: 1,
            code,
            region: None,
        });
    }
    let locks = || arena.platform().log().calls(Op::LockProgram).len();
    let locked_early = Cell::new(0);
    let steps: Box<dyn ServingClock> = match world.media {
        Some(_) => Box::new(Ticking::default()),
        None => Box::new(Driving::new(&control, faults)),
    };
    let ahead = Cell::new(if connect_us == 0 { 0 } else { STEPS_BASE_US });
    let steps = StepsAhead(&*steps, &ahead);
    let mut recorder = recorder.unwrap_or_else(|| Recorder::new(&world.store));
    recorder.request_us = request_us;
    let client = Client::open(recorder.clone(), log).unwrap();
    let local = records.unwrap_or_else(|| world.local());
    let (mut local, mut plane) = (local, fresh_tests::plane_of(&holder));
    let (mut refusals, mut status) = (Refusals::default(), recovery);
    let recorded = (world.store.0.borrow())
        .current(&Key::Volume(holder.volume))
        .cloned();
    let recorded = recorded.and_then(|item| {
        <VolumeRecord as crate::failover::records::Record>::decode(&item.value)
            .ok()?
            .enrolled(holder.host)
    });
    let owned = (world.store.0.borrow())
        .current(&Key::Shard(shard()))
        .and_then(|item| {
            <ShardRecord as crate::failover::records::Record>::decode(&item.value).ok()
        })
        .is_some_and(|record| record.owner == holder.host);
    if let Some(pair) = recorded.filter(|_| !owned) {
        status.settle(pair, crate::failover::report::Barrier::Settled);
    }
    if closed {
        volume.close();
    }
    let _facade = issued.then(|| volume.issue_cache());
    let _readers: Vec<_> = match crowded {
        true => std::iter::from_fn(|| volume.register().ok()).collect(),
        false => Vec::new(),
    };
    let wire = Wire::new();
    let receive = wire.pool();
    let client_wire = Wire::new();
    let client_pool = client_wire.pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).expect("the release board");
    let (endpoint, outside) = match keyed {
        None => (endpoint(&wire, &receive), None),
        Some((keys, held)) => {
            let (client_end, owner_end, net) = network(64, 8400, 21, [Faults::default(); 2]);
            let client = keyed_client(0, &held, &client_pool, &releases, client_end);
            let endpoint = Endpoint {
                keys,
                ..endpoint_on(&wire, &receive, owner_end)
            };
            (endpoint, Some((RefCell::new(client), net)))
        }
    };
    let (asked, fetched, client_end) = (Cell::new(None), RefCell::new(Vec::new()), Cell::new(None));
    let mut budget = EngineBudget::new(budget);
    let own = AtomicBool::new(false);
    let stop = word.unwrap_or(&own);
    let events = Rc::new(RefCell::new(Vec::new()));
    let order = Rc::new(RefCell::new(Vec::new()));
    let (mut record, mut sink) = (Traced::new("record", &order), Traced::new("sink", &order));
    let mut opens = Opens::new(&order, opens_refuse);
    if beside {
        let took = std::io::Write::write(&mut opens, BESIDE);
        assert_eq!(took.ok(), Some(BESIDE.len()), "a line of another tag");
    }
    let soured = Arc::clone(&opens.soured);
    let physical = match untrusted {
        true => {
            let (clock, script) = ScriptedClock::with_script();
            script.queue(&[portable::Reading::untrusted(Untrusted::Missing)]);
            clock
        }
        false => ScriptedClock::trusted(),
    };
    let gate = HostGate::qualified();
    let fixed = inputs();
    let bounds = window.map_or(fixed.bounds(), |window| bounds_with(limits(), window, 0));
    let inputs = Inputs::new(fixed.shard(), holder, bounds, limits(), 4).expect("the inputs");
    let resolves = world.standby;
    let unbound = move |host| {
        if lookup_unwinds {
            std::panic::resume_unwind(Box::new("the lookup unwound"));
        }
        resolves.then(|| instance_of(host))
    };
    let halting = stop;
    let waited = &ahead;
    let connect = move || {
        connecting();
        halting.store(stop_at_connect, Ordering::Release);
        waited.set(waited.get() + connect_us);
        let late = (connect_us >= ADMIN_LIMIT_US).then_some(SpdkAttachError::HostIdUnconfirmed(
            crate::storage::HostIdFailure::Timeout,
        ));
        match (refused, unready.or(late)) {
            (Some(error), _) => Err(ConnectError::Attach(error)),
            (None, Some(error)) => {
                let install = crate::storage::device::connect::Unready::Install(error);
                Err(ConnectError::Unready(Box::new(disk), install))
            }
            (None, None) => Ok((disk, pair)),
        }
    };
    let incarnation = Composition {
        announce: Announce {
            link,
            run: announced,
            ended,
            unsettled,
            tries: NonZeroU32::new(tries).expect("a try"),
            taken_us,
        },
        inputs: &inputs,
        instance: &unbound,
        execution: Execution::new([0; EXECUTION]),
        client,
        local: &mut local,
        state: std::path::Path::new("/srv/state"),
        plane: &mut plane,
        refusals: &mut refusals,
        device: Device {
            connect,
            arena,
            clock: &steps,
            single: None,
        },
        clock,
        recovery: &mut status,
        attachment: Attachment {
            clock: physical,
            ..attachment(volume)
        },
        endpoint,
        budget: &mut budget,
        serving,
        stop,
        witness_us: &mut *witness_us,
        window_us,
        persist: &mut *persist,
        attached: &mut *attached,
        record: &mut record,
        sink: &mut sink,
        opens: &mut opens,
        patience_us,
        time: &Source::INITIAL,
    };
    let opened = RefCell::new(None);
    let opening = RefCell::new(Vec::new());
    let note = |event| {
        events.borrow_mut().push(event);
        order.borrow_mut().push(event);
    };
    let points = (Rc::clone(&events), Rc::clone(&order));
    let duty_ends = Rc::new(RefCell::new(Vec::new()));
    let ends = Rc::clone(&duty_ends);
    let planted = move |point| {
        let event = match point {
            Point::Unbrought => "short",
            Point::Handed => "handed",
            Point::LaneEnds => "lane",
            // The point of a duties' exit is counted apart from the events, which the cases hold in full.
            Point::DutyEnds => return ends.borrow_mut().push(points.0.borrow().len()),
        };
        points.0.borrow_mut().push(event);
        points.1.borrow_mut().push(event);
        if point == Point::Unbrought {
            short();
        }
    };
    let around = super::AT.with(|at| at.replace(Some(Box::new(planted))));
    super::TWICE.set(twice);
    let _planted = Planted(around);
    // The driver limits each `park` call to one status period.
    // A standby's wait bounds each call of its view period by half the window the drive tells it
    // and by one microsecond at the least, which is a status period under a plain drive's window.
    let bound = STATUS_US.min(window_us / 2).max(1);
    let (periods, calls) = (Cell::new(0), Cell::new(0_u32));
    let parking = |bound_us: u64| {
        assert_eq!(bound_us, bound);
        note("park");
        park();
        calls.set(calls.get() + 1);
        assert!(calls.get() < 1_000, "the park or the wait never ended");
        if stops_in_park == Some(calls.get()) {
            stop.store(true, Ordering::Release);
        }
        if halts_in_park {
            stop.store(true, Ordering::Release);
            return true;
        }
        if calls.get() % park_calls != 0 {
            return false;
        }
        periods.set(periods.get() + 1);
        stop.store(periods.get() == park_periods, Ordering::Release);
        true
    };
    let sours = Arc::clone(&soured);
    let lane = |client: &mut Option<Client<Recorder, MemLog>>| {
        opening.borrow_mut().push("start");
        order.borrow_mut().push("start");
        started();
        let mut inline = || Lane::inline(client.take().expect("the client"), volume);
        match start {
            Start::Starts => Ok(inline()),
            Start::Fails => Err(std::io::Error::from(std::io::ErrorKind::WouldBlock)),
            Start::Carries => Err(std::io::Error::new(std::io::ErrorKind::TimedOut, PAYLOAD)),
            Start::Unwinds => panic!("the lane's start unwinds"),
            Start::Bursts => Err(std::io::Error::other(Bursting)),
            Start::Sours => Err(std::io::Error::other(Dropping(sours))),
            Start::SoursTaken => {
                drop(inline());
                Err(std::io::Error::other(Dropping(sours)))
            }
            Start::Drops => {
                drop(inline());
                Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
            }
            Start::Loses => {
                drop(inline());
                panic!("the lane's start unwinds behind its take of the client")
            }
            Start::Busy => {
                let mut lane = inline();
                let (fixed, sent_at) = (crate::host::recover_tests::inputs(), 0);
                let (volume, shard) = (fixed.holder().volume, fixed.shard());
                let view = Job::View {
                    volume,
                    shard,
                    sent_at,
                    paired: false,
                };
                assert!(lane.submit(view).is_ok(), "the lane takes one view");
                Ok(lane)
            }
        }
    };
    let told = |open: &Opening| {
        note("told");
        let mut opening = opening.borrow_mut();
        if opening.last().is_some_and(|last| *last != "told") {
            opening.push("told");
        }
        *opened.borrow_mut() = Some(open.clone());
        drop(opening);
        assert!(!report_unwinds, "the report of the open unwinds");
    };
    let behind = recorder.clone();
    let custody = Cell::new(None);
    let before_stop = RefCell::new(Vec::new());
    let device = control.clone();
    let stopped = |held| {
        note("stop");
        stopping();
        // The recorder then holds the requests issued behind the stop alone.
        *before_stop.borrow_mut() = behind.take();
        custody.set(Some(match &held {
            Held::Driver { .. } => Handed::Driver,
            Held::Table { .. } => Handed::Table,
            Held::Volume { kept, .. } => Handed::Volume(kept.1, device.driver_calls()),
            Held::Owner(_) => Handed::Owner,
            Held::Transport(_) => Handed::Transport,
            Held::Refused(_) => Handed::Refused,
            Held::Unwound(transport) => Handed::Unwound(transport.is_some(), device.driver_calls()),
        }));
        match held {
            Held::Table { table, .. } if stops_table => {
                drop(crate::host::fencer_tests::stop(table, &device));
                Ok(())
            }
            Held::Driver { .. } | Held::Transport(_) | Held::Refused(_) if !unproven => Ok(()),
            Held::Driver { .. }
            | Held::Table { .. }
            | Held::Volume { .. }
            | Held::Owner(_)
            | Held::Transport(_)
            | Held::Refused(_)
            | Held::Unwound(_) => Err(()),
        }
    };
    let mut readings = 0_u32;
    let incarnated = inline(|| {
        let gates = (&gate, StandbyGate::qualified());
        let turned = Cell::new(0_u32);
        // The last serving turn sets `over`; the next clock read consumes it to invoke `closing` once.
        let over = Cell::new(false);
        let hook = as_hook(|owner, duties, now| {
            note("turn");
            if let Some(ends) = window_ends {
                let (_, end, _) = owner.serving_window();
                ends.store(end.unwrap_or(0), Ordering::Release);
            }
            turned.set(turned.get() + 1);
            let ran_on = turned.get() == 100_000;
            let never = ran_on.then(|| Exit::Fault("the tenure never ended".to_owned()));
            if let Some((client, _)) = &outside {
                let mut client = client.borrow_mut();
                let get = match (client.state(), asked.get()) {
                    (SessionState::Idle, _) => {
                        client.session(now);
                        return never;
                    }
                    (SessionState::Opening, _) => return never,
                    (SessionState::Active, None) => {
                        let get = client.get(object_key(1), 1 << 16, 1 << 20, now, 30_000_000);
                        asked.set(Some(get.expect("an admitted GET")));
                        return never;
                    }
                    (SessionState::Active | SessionState::Failed, get) => get,
                };
                if let Some(get) = get {
                    collect(&mut client, get, &mut fetched.borrow_mut());
                }
                let outcome = get.map(|get| client.outcome(get));
                if outcome == Some(None) {
                    return never;
                }
                client_end.set(Some((client.state(), outcome.flatten())));
            }
            if entered && owner.report_entry(now, &duties.observed()).is_none() {
                return never;
            }
            if detached {
                owner.authority_event(Event::Withdraw(Withdrawal::ForceDetach), now);
                return never;
            }
            if let Some(applies) = applying.as_mut() {
                let events = applies(duties.open(), owner.withhold());
                over.set(!events.is_empty());
                for event in events {
                    owner.authority_event(event, now);
                }
                return never;
            }
            if let Some(hooked) = hooked.as_mut() {
                let exit = hooked(duties.open()).or(never);
                over.set(exit.is_some() || duties.ending_status().is_some());
                return exit;
            }
            over.set(true);
            if exit.is_none() || halted {
                stop.store(true, Ordering::Release);
            }
            exit.clone()
        });
        let mut ticks = turns(&control);
        let (short, drained) = (Rc::clone(&events), Cell::new(0_u32));
        let now = || {
            readings += 1;
            if readings == 1 {
                locked_early.set(locks());
            }
            order.borrow_mut().push("clock");
            reading(readings, &control, stop);
            if over.take() {
                closing();
            }
            let mut opening = opening.borrow_mut();
            if opening.last().is_some_and(|last| *last != "told") {
                opening.push("clock");
            }
            drop(opening);
            if short.borrow().contains(&"short") {
                drained.set(drained.get() + 1);
                drain(&control, drained.get());
            }
            let at = ticks();
            if let Some((client, net)) = &outside {
                net.borrow_mut().advance(at / 100);
                client.borrow_mut().poll(at);
            }
            at
        };
        if let Some(hands) = range {
            let ended = crate::host::range_tenure::tenure(
                gates,
                incarnation,
                now,
                (vet, lane, told),
                hook,
                parking,
                hands,
            );
            let left = owner_body::LeftBehind {
                port: ended.port.is_some(),
                proof: ended.proof,
                stuck: ended.stuck,
            };
            return (ended.ending, Some(left));
        }
        let incarnated = incarnate(
            gates,
            incarnation,
            now,
            (vet, lane, told, intake),
            hook,
            stopped,
            parking,
        );
        let ending = Ending {
            exit: incarnated.exit,
            role: incarnated.role,
            left: incarnated.left,
            open: incarnated.open,
            refusal: incarnated.refusal,
            fallback: incarnated.fallback,
            unpublished: incarnated.unpublished,
            stopped: match incarnated.stopped {
                Stopped::Custody(stopped) => Stopped::Custody(stopped),
                Stopped::Nothing(_) => Stopped::Nothing(()),
            },
            client: incarnated.client,
            unreceived: incarnated.unreceived,
            counted: incarnated.counted,
            passes: incarnated.passes,
        };
        (ending, None)
    });
    let (ending, left) = incarnated;
    let ending = Some(ending);
    let events = events.take();
    if let Some(ending) = &ending {
        let short = events.contains(&"short");
        assert_eq!(
            paired(short, ending.fallback.as_ref()),
            Ok(()),
            "{events:?}"
        );
    }
    let ran = Ran {
        ending,
        opened: opened.into_inner(),
        events,
        opening: opening.into_inner(),
        order: order.take(),
        status,
        recorder,
        before_stop: before_stop.into_inner(),
        custody: custody.get(),
        readings,
        lines: (record.bytes, sink.bytes),
        opens: opens.bytes,
        offered: opens.offered,
        flushes: opens.flushes,
        numbered: announced.1,
        volume: inputs.holder().volume,
        soured: soured.load(Ordering::SeqCst),
        duty_ends: duty_ends.take(),
        charged: budget.used(),
        client: client_end.take(),
        fetched: fetched.take(),
        locks: (locked_early.get(), locks(), built_then_locked(arena)),
        left,
    };
    if !twice {
        assert_eq!(one_line(&ran), Ok(()), "{:?}", ran.order);
    }
    ran
}

/// Serving periods validated under a window one microsecond above their sum, with that sum: inputs whose window
/// is the sum do not hold them.
fn periods_past_their_sum() -> (u64, Periods) {
    let (view_us, store_us, listing_us) = (2_500, 500, 1_000);
    // The sum POLL-WITHIN-WINDOW keeps below the window: the Report deadline, the view period, the longer of the
    // listing deadline and two store calls, and the two store calls of a view.
    let sum = limits().report_timeout() + view_us + listing_us.max(2 * store_us) + 2 * store_us;
    let above = bounds_with(limits(), sum + 1, 0);
    let periods = Periods::new(&above, view_us, 50 * view_us, (store_us, listing_us))
        .expect("a window one microsecond above the sum admits the periods");
    (sum, periods)
}

/// Serving periods are checked against the bounds the tenure serves under, the bounds of the incarnation's
/// inputs, ahead of its `Starting` status. Periods validated under a window one microsecond above their sum,
/// composed with inputs whose window equals the sum, start no incarnation: the caller is told of a refused open,
/// no status is published, no store request is issued, nothing connects, no stop and no lane run, and the client
/// returns. The same periods under other bounds that hold them run their incarnation to its stop. The refused
/// run's inputs name another volume than the fixtures', and the open line names that volume, so a line that
/// took its volume from another source than the incarnation's inputs reads otherwise.
#[test]
fn serving_periods_that_pass_the_window_of_the_inputs_bounds_start_no_incarnation() {
    let (sum, periods) = periods_past_their_sum();
    let fixture = *inputs().holder();
    let other = Holder {
        volume: VolumeId::new("vol-0c").expect("a volume"),
        ..fixture
    };
    let [(_, (short, _), _), ..] = refused_serving();
    for (window, holder, bounds) in [
        (Some(sum), other, linked().bounds),
        (Some(sum), other, short.bounds),
        (None, fixture, linked().bounds),
    ] {
        let (world, link) = (World::warm(false), Link::default());
        let connected = Rc::new(Cell::new(false));
        let connecting = Rc::clone(&connected);
        let drive = Drive {
            window,
            holder,
            serving: Serving {
                periods,
                bounds,
                ..linked()
            },
            connecting: Box::new(move || connecting.set(true)),
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let lines: Vec<String> = open_lines(&ran).into_iter().map(str::to_owned).collect();
        let ending = ran.ending.expect("an owner role ends its incarnation");
        if window.is_none() {
            assert_eq!(ending.exit, Exit::Stopped, "bounds that hold the periods");
            assert!(connected.get());
            continue;
        }
        let fault = Exit::Fault(UNWINDOWED.to_owned());
        assert_eq!(
            lines,
            [
                "open volume=vol-0c incarnation=3 refused Exit::Fault incarnation: the serving periods pass \
              the window of the inputs' bounds"
            ]
        );
        assert_eq!(ending.open, Opening::Refused(Cause::Exit(fault.clone())));
        assert_eq!(ran.opened, Some(ending.open));
        assert_eq!(
            (ending.exit, ending.stopped, ending.left),
            (fault, Stopped::Nothing(()), None)
        );
        assert_eq!(ran.events, ["told"], "no stop, no lane and no turn");
        assert!(ran.opening.is_empty(), "the lane did not start");
        assert_eq!(link.status.take(), None, "no Starting status");
        let requests = ran.recorder.take();
        assert!(requests.is_empty(), "no store request: {requests:?}");
        assert!(!connected.get(), "no connect");
        assert!(ending.client.is_some(), "the client returns");
        assert_eq!(ran.status, RecoveryStatus::NO_ATTEMPT);
    }
}

#[test]
fn a_store_whose_request_can_outlast_the_periods_store_deadline_starts_no_incarnation() {
    let stated = linked().periods.store_deadline_us();
    let told = |ran: &Ran| {
        let lines = std::str::from_utf8(&ran.opens)
            .expect("the lines are text")
            .lines();
        lines.map(str::to_owned).collect::<Vec<_>>()
    };
    for (request_us, serves) in [
        (Some(stated), true),
        (Some(stated + 1), false),
        (None, true),
    ] {
        let (world, link) = (World::warm(false), Link::default());
        let connected = Rc::new(Cell::new(false));
        let connecting = Rc::clone(&connected);
        let ran = incarnation(
            &world,
            &link,
            Drive {
                request_us,
                connecting: Box::new(move || connecting.set(true)),
                ..Drive::plain()
            },
        );
        let lines = told(&ran);
        let unstated = format!(
            "store states no longest request, so its store_deadline_us rests on the deployment's word: \
             volume={} incarnation=3 store_deadline_us={stated}",
            inputs().holder().volume.as_str()
        );
        assert_eq!(
            lines.iter().filter(|line| **line == unstated).count(),
            usize::from(request_us.is_none()),
            "{request_us:?}: {lines:?}"
        );
        let ending = ran.ending.expect("an owner role ends its incarnation");
        assert_eq!(connected.get(), serves, "{request_us:?}");
        if serves {
            assert_eq!(ending.exit, Exit::Stopped, "{request_us:?}");
            continue;
        }
        let fault = Exit::Fault(format!(
            "incarnation: a store request can outlast the periods' store deadline: request_us={} \
             store_deadline_us={stated}",
            stated + 1
        ));
        assert_eq!(ending.open, Opening::Refused(Cause::Exit(fault.clone())));
        assert_eq!((ending.exit, ending.left), (fault, None));
        let requests = ran.recorder.take();
        assert!(requests.is_empty(), "no store request: {requests:?}");
        assert_eq!(link.status.take(), None, "no Starting status");
        assert!(ending.client.is_some(), "the client returns");
    }
}

fn named(record: &ShardRecord) -> (Host, Option<Host>, ShardGeneration, u32) {
    let ShardRecord {
        owner,
        standby,
        generation,
        attempts,
        ..
    } = *record;
    (owner, standby, generation, attempts)
}

type Stored = fn() -> Storage<TestPlatform>;

fn under(change: fn(&mut crate::storage::checkpoint::SuffixBounds)) -> Serving {
    let mut bounds = crate::host::lane::tests::bounds();
    change(&mut bounds);
    Serving { bounds, ..linked() }
}

fn role_worlds() -> [(&'static str, World); 3] {
    let unnamed = World::warm(false);
    rewrite(&unnamed.store, |record| ShardRecord {
        owner: c_host(),
        standby: None,
        ..record
    });
    [
        ("fresh", World::fresh()),
        ("retired", World::retired()),
        ("unnamed", unnamed),
    ]
}

fn shard_of(world: &World) -> ShardRecord {
    match world.media {
        Some(_) => shard_now(&world.store),
        None => fresh_tests::shard_now(&world.store),
    }
}

#[test]
fn suffix_bounds_refused_from_the_inputs_alone_start_no_incarnation_of_a_fresh_a_retired_or_an_unnamed_role()
 {
    type Row = (
        &'static str,
        fn(&mut crate::storage::checkpoint::SuffixBounds),
    );
    let rows: [Row; 3] = [
        ("suffix Margin { margin: 4, span: 5 }", |bounds| {
            bounds.margin = 4
        }),
        ("suffix Step { step: 5, span: 5 }", |bounds| bounds.step = 5),
        ("suffix Limits", |bounds| bounds.limits.uncertified = 0),
    ];
    for (text, change) in rows {
        for (role, world) in role_worlds() {
            let case = format!("{role}: {text}");
            let link = Link::default();
            let before = shard_of(&world);
            let connected = Rc::new(Cell::new(false));
            let connecting = Rc::clone(&connected);
            let drive = Drive {
                serving: under(change),
                connecting: Box::new(move || connecting.set(true)),
                ..Drive::plain()
            };
            let ran = incarnation(&world, &link, drive);
            let lines: Vec<String> = open_lines(&ran).into_iter().map(str::to_owned).collect();
            let ending = ran.ending.expect("refused bounds end the incarnation");
            let fault = Exit::Fault(text.to_owned());
            let line = format!(
                "open volume=vol-0123456789abcdef0 incarnation=3 refused Exit::Fault {text}"
            );
            assert_eq!(lines, [line], "{case}");
            assert_eq!(
                (ending.exit, ending.role, ending.stopped, ending.left),
                (fault, None, Stopped::Nothing(()), None),
                "{case}"
            );
            assert_eq!(ran.events, ["told"], "{case}: no stop, no lane, no turn");
            assert_eq!(link.status.take(), None, "{case}: no Starting status");
            let requests = ran.recorder.take();
            assert!(requests.is_empty(), "{case}: store requests {requests:?}");
            assert!(!connected.get(), "{case}: no connect");
            let issued = commands(&world.registry);
            assert!(issued.is_empty(), "{case}: reservation commands {issued:?}");
            assert_eq!(shard_of(&world), before, "{case}: the shard record");
        }
    }
    for (role, world) in role_worlds() {
        let link = Link::default();
        let ran = incarnation(&world, &link, Drive::plain());
        let ended = ran.ending.map(|ending| ending.exit);
        let (exit, events): (Exit, &[&str]) = match role {
            "fresh" => (Exit::Stopped, &["told", "turn", "stop", "lane"]),
            "retired" => (Exit::Retired, &["told", "stop", "park", "park"]),
            _ => (Exit::Stopped, &["park", "park", "told"]),
        };
        assert_eq!(
            (ended, &ran.events[..]),
            (Some(exit), events),
            "{role}: the control"
        );
    }
}

#[test]
fn suffix_bounds_that_the_volume_s_delta_region_refuses_leave_a_restart_role_to_its_sequence_and_its_serving()
 {
    type Change = fn(&mut crate::storage::checkpoint::SuffixBounds, u64);
    let rows: [(&str, Change); 2] = [
        ("a step past the region", |bounds, region| {
            bounds.step = region + 1
        }),
        ("a margin at the region", |bounds, region| {
            bounds.margin = region
        }),
    ];
    let region = 22;
    assert_eq!(crate::storage::warm_sim::region(), region);
    for (case, change) in rows {
        let (world, link) = (World::warm(false), Link::default());
        let mut bounds = crate::host::lane::tests::bounds();
        change(&mut bounds, region);
        assert_eq!(bounds.admitted(), Ok(()), "{case}");
        assert!(bounds.admitted_over(region).is_err(), "{case}");
        let before = shard_now(&world.store);
        let drive = Drive {
            serving: Serving { bounds, ..linked() },
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert!(
            matches!(ending.open, Opening::Warm(..)),
            "{case}: {:?}",
            ending.open
        );
        assert_eq!(ending.exit, Exit::Stopped, "{case}");
        assert_eq!(ran.events, ["told", "turn", "stop", "lane"], "{case}");
        let after = shard_now(&world.store);
        assert_eq!(after.attempts, before.attempts + 1, "{case}");
        assert_eq!(
            after.ancestry, before.ancestry,
            "{case}: a suffix of the tenure is recorded"
        );
    }
}

fn refused_serving() -> [(&'static str, (Serving, Stored), Serving); 11] {
    let plain: Stored = || storage(1);
    let captured = |change: fn(&mut CaptureConfig, &mut EngineBudget)| {
        let mut serving = capturing();
        let (config, headroom, _) = serving
            .capture
            .as_mut()
            .expect("the capture builder's inputs");
        change(config, headroom);
        serving
    };
    [
        (
            "suffix Margin { margin: 4, span: 5 }",
            (under(|bounds| bounds.margin = 4), plain),
            under(|bounds| bounds.margin = 5),
        ),
        (
            "suffix Step { step: 5, span: 5 }",
            (under(|bounds| bounds.step = 5), plain),
            under(|bounds| bounds.step = 6),
        ),
        (
            "suffix Step { step: 0, span: 5 }",
            (under(|bounds| bounds.step = 0), plain),
            under(|bounds| bounds.step = 6),
        ),
        (
            "suffix Limits",
            (under(|bounds| bounds.limits.queue_blocks = 0), plain),
            under(|bounds| bounds.limits.queue_blocks = 1),
        ),
        (
            "capture InvalidConfig",
            (captured(|config, _| config.fast_unit_ns = 0), plain),
            capturing(),
        ),
        (
            "capture Memory(EngineBudgetExceeded { limit: 67108864, used: 0, requested: 69731568 })",
            (captured(|config, _| config.extent_words = 1 << 24), plain),
            capturing(),
        ),
        (
            "capture SequenceArena",
            (capturing(), crate::storage::warm_sim::sequence_storage),
            capturing(),
        ),
        (
            "capture SequenceArena",
            (linked(), crate::storage::warm_sim::sequence_storage),
            linked(),
        ),
        (
            "capture SideList",
            (captured(|config, _| config.q_cap = 4095), plain),
            capturing(),
        ),
        (
            "capture Budget",
            (
                captured(|_, headroom| *headroom = EngineBudget::new(0)),
                plain,
            ),
            capturing(),
        ),
        (
            "next start: a request intake with no composition",
            (
                Serving {
                    next_start: None,
                    ..builder([false, false, true, true])
                },
                plain,
            ),
            builder([false, false, true, true]),
        ),
    ]
}

#[test]
fn serving_inputs_refused_from_the_inputs_alone_start_no_incarnation_of_a_restart_role() {
    use crate::failover::restart::tests::writes;
    for (text, refused, served) in refused_serving() {
        let plain = Drive::plain().storage;
        for ((serving, storage), refuses) in [(refused, true), ((served, plain), false)] {
            let (world, link) = (World::warm(false), Link::default());
            let (before, written) = (shard_now(&world.store), writes(&world.store));
            let connected = Rc::new(Cell::new(false));
            let connecting = Rc::clone(&connected);
            let drive = Drive {
                serving,
                storage,
                connecting: Box::new(move || connecting.set(true)),
                ..Drive::plain()
            };
            let ran = incarnation(&world, &link, drive);
            let lines: Vec<String> = open_lines(&ran).into_iter().map(str::to_owned).collect();
            let ending = ran.ending.expect("an owner role ends its incarnation");
            let (after, issued) = (shard_now(&world.store), commands(&world.registry));
            if !refuses {
                assert_eq!(ending.exit, Exit::Stopped, "{text}: the control serves");
                assert_eq!(ran.events, ["told", "turn", "stop", "lane"], "{text}");
                assert!(connected.get() && !issued.is_empty(), "{text}: {issued:?}");
                let bumped = ShardRecord {
                    attempts: before.attempts + 1,
                    ..before
                };
                assert_eq!(named(&after), named(&bumped), "{text}: the control bumps");
                continue;
            }
            assert_eq!(named(&after), named(&before), "{text}: the shard record");
            assert_eq!(after, before, "{text}: the shard record");
            assert_eq!(writes(&world.store), written, "{text}: no store write");
            assert!(issued.is_empty(), "{text}: reservation commands {issued:?}");
            let fault = Exit::Fault(text.to_owned());
            let line = format!(
                "open volume=vol-0123456789abcdef0 incarnation=3 refused Exit::Fault {text}"
            );
            assert_eq!(lines, [line]);
            assert_eq!(ending.open, Opening::Refused(Cause::Exit(fault.clone())));
            assert_eq!(ran.opened, Some(ending.open));
            assert_eq!(
                (ending.exit, ending.stopped, ending.left),
                (fault, Stopped::Nothing(()), None),
                "{text}"
            );
            assert_eq!(ran.events, ["told"], "{text}: no stop, no lane, no turn");
            assert!(ran.opening.is_empty(), "{text}: the lane did not start");
            assert_eq!(link.status.take(), None, "{text}: no Starting status");
            let requests = ran.recorder.take();
            assert!(requests.is_empty(), "{text}: store requests {requests:?}");
            assert!(!connected.get(), "{text}: no connect");
            assert!(ending.client.is_some(), "{text}: the client returns");
            assert_eq!(ran.status, RecoveryStatus::NO_ATTEMPT, "{text}");
        }
    }
}

/// The restart arm: an incarnation over a record that names its host owner at `E = 4` publishes `Starting`,
/// restarts at `E = 5`, loads warm, tells its caller of the warm open ahead of its first serving turn, serves to the
/// stop, hands its driver to the caller's stop once and returns its store client.
#[test]
fn a_restart_role_runs_to_a_stopped_exit_through_a_warm_open() {
    let (world, link) = (World::warm(false), Link::default());
    let ran = incarnation(&world, &link, Drive::plain());
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(shard_now(&world.store).attempts, 5, "the restart's bump");
    assert_eq!(
        commands(&world.registry)[..3],
        ["report", "preempt", "report"]
    );
    let Opening::Warm(generation, epoch, _) = ending.open else {
        panic!("the open ended {:?}", ending.open);
    };
    assert_eq!(
        (generation, epoch.get()),
        (shard_now(&world.store).generation, 10),
        "the tenure serves at the record's generation and the epoch of attempt 5"
    );
    assert_eq!(ran.opened, Some(ending.open.clone()));
    assert_eq!(
        (ending.exit, ending.left, ending.fallback, ending.refusal),
        (Exit::Stopped, None, None, None)
    );
    assert_eq!(
        (&ran.events[..], ending.stopped),
        (
            &["told", "turn", "stop", "lane"][..],
            Stopped::Custody(Ok(()))
        ),
        "the caller learns of the open once, ahead of the first serving turn, and its stop takes the driver \
         once, ahead of the lane's end"
    );
    assert_eq!(
        ran.opening,
        ["start", "clock", "told"],
        "the duties are built at one reading of the turn clock, behind the lane's start"
    );
    assert!(ending.unpublished.is_none() && ending.client.is_some());
    let recovery = ran.status.recovery(0);
    assert_eq!(recovery.attempts, Some(1), "{recovery:?}");
}

#[test]
fn an_end_of_another_host_s_attach_refuses_the_owner_s_bump_and_the_next_run_opens_warm() {
    let world = World::warm(false);
    rewrite_volume(&world.store, |held| {
        held.push(EventKind::Attach, b_host(), ERA).unwrap();
        held.events.last_mut().unwrap().instance = Some(instance_of(b_host()));
    });
    let read = shard_now(&world.store);
    let store = world.store.clone();
    let ending_b = move || {
        let client = Client::open(AsReconciler(store.clone()), MemLog::default()).unwrap();
        let (seq, _) = volume_now(&store).latest(b_host()).unwrap();
        let gate = StandbyGate::qualified();
        let ended = Reconciler::new(client).end_attach(&gate, shard(), read.active, b_host(), seq);
        assert_eq!(ended.map(|ended| ended.named()), Ok(false));
    };
    let link = Link::default();
    let drive = Drive {
        connecting: Box::new(ending_b),
        ..Drive::plain()
    };
    let ending = (incarnation(&world, &link, drive).ending).expect("a restart role");
    let refused = StoreError::Refused(crate::storage::store::Refusal::Condition);
    assert_eq!(
        ending.exit,
        Exit::Held {
            recovery: Target::of(&read)
        }
    );
    assert_eq!(
        ending.open,
        Opening::Refused(Cause::Restart(restart::Check::Bump(refused)))
    );
    assert_eq!(
        (ending.stopped, ending.left),
        (Stopped::Custody(Ok(())), None),
        "no park"
    );
    assert_eq!(shard_now(&world.store), read);

    let link = Link::default();
    let ending = (incarnation(&world, &link, Drive::plain()).ending).expect("a restart role");
    let Opening::Warm(generation, epoch, _) = ending.open else {
        panic!("the next run's open ended {:?}", ending.open);
    };
    assert_eq!((generation, epoch.get()), (read.generation, 10));
    assert_eq!(ending.exit, Exit::Stopped);
    let expected = ShardRecord {
        attempts: read.attempts + 1,
        ..read
    };
    assert_eq!(shard_now(&world.store), expected);
}

/// The fresh arm: an incarnation over a record at `E = 0` runs the fresh first acquisition, formats, and tells
/// its caller of a fresh open at the tenure of attempt 1.
#[test]
fn a_fresh_role_runs_to_a_stopped_exit_through_a_fresh_open() {
    let (world, link) = (World::fresh(), Link::default());
    let ran = incarnation(&world, &link, Drive::plain());
    let ending = ran.ending.expect("a fresh role runs its sequence");
    assert_eq!(fresh_tests::shard_now(&world.store).attempts, 1);
    assert_eq!(
        commands(&world.registry)[..3],
        ["register", "acquire", "report"]
    );
    let Opening::Fresh(generation, epoch, _) = ending.open else {
        panic!("the open ended {:?}", ending.open);
    };
    assert_eq!(
        (generation, epoch.get()),
        (fresh_tests::shard_now(&world.store).generation, 2),
        "the tenure serves at the record's generation and the epoch of attempt 1"
    );
    assert_eq!(ran.opened, Some(ending.open.clone()));
    assert_eq!((ending.exit, ending.left), (Exit::Stopped, None));
    assert_eq!(
        (&ran.events[..], ending.stopped),
        (
            &["told", "turn", "stop", "lane"][..],
            Stopped::Custody(Ok(()))
        )
    );
    assert!(ending.client.is_some());
}

/// Clearing `record.checkpoint` selects `Opening::Cold` on the next restart.
#[test]
fn a_restart_role_over_a_record_that_names_no_checkpoint_runs_through_a_cold_open() {
    let world = World::warm(true);
    let cleared = incarnation(&world, &Link::default(), Drive::plain());
    let cleared = cleared.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(cleared.fallback, Some(Fell::Back(Fallback::Dropped(_)))),
        "{:?}",
        cleared.fallback
    );
    let record = shard_now(&world.store);
    assert_eq!(
        (record.attempts, record.checkpoint),
        (5, None),
        "the first incarnation's fallback cleared the checkpoint its damaged suffix refused"
    );

    let ran = incarnation(&world, &Link::default(), Drive::plain());
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(shard_now(&world.store).attempts, 6, "the restart's bump");
    let Opening::Cold(generation, epoch, _) = ending.open else {
        panic!("the open ended {:?}", ending.open);
    };
    assert_eq!(
        (generation, epoch.get()),
        (record.generation, 12),
        "the tenure serves at the record's generation and the epoch of attempt 6"
    );
    assert_eq!(ran.opened, Some(ending.open.clone()));
    assert_eq!((ending.exit, ending.left), (Exit::Stopped, None));
    assert_eq!(
        (&ran.events[..], ending.stopped),
        (
            &["told", "turn", "stop", "lane"][..],
            Stopped::Custody(Ok(()))
        ),
        "the caller learns of the cold open once, ahead of the first serving turn"
    );
}

/// What the link's cell held at two moments of an incarnation: its first store read and its connect, the first
/// step of its sequence that can reach the device.
type Seen = Rc<RefCell<Vec<(&'static str, Option<Phase>)>>>;

/// `Watched` invokes `first` once, before forwarding the first read of any key to its [`Shared`] store.
pub(crate) struct Watched {
    pub(crate) inner: Shared,
    pub(crate) first: Option<Box<dyn FnOnce()>>,
    pub(crate) slow: Option<Slow>,
}

pub(crate) struct Slow {
    pub(crate) now_us: u64,
    pub(crate) call_us: u64,
    pub(crate) throttles: u32,
}

impl Watched {
    fn called(&mut self) {
        if let Some(slow) = &mut self.slow {
            slow.now_us += slow.call_us;
        }
    }
}

impl Store for Watched {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if let Some(first) = self.first.take() {
            first();
        }
        self.called();
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.called();
        if let (Some(slow), Key::Page(_, 1)) = (&mut self.slow, key)
            && slow.throttles > 0
        {
            slow.throttles -= 1;
            return Outcome::Throttled;
        }
        self.inner.write(key, write)
    }

    fn pause(&mut self, us: u64) -> Option<u64> {
        let slow = self.slow.as_mut()?;
        slow.now_us += us;
        Some(slow.now_us)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// The rule of the `Starting` order over what the cell held: a status of phase `Starting` at the first store read
/// and at the connect.
fn starting_precedes(seen: &[(&'static str, Option<Phase>)]) -> Result<(), &'static str> {
    let starting = |at: &'static str| seen.contains(&(at, Some(Phase::Starting)));
    match seen.len() == 2 && starting("store read") && starting("connect") {
        true => Ok(()),
        false => Err("Starting precedes recovery"),
    }
}

fn locked(link: &'static Link) -> impl Fn() -> Option<Phase> + Clone {
    move || link.status.hold().map(|status| status.phase)
}

type Noted = Vec<(&'static str, Option<Phase>)>;

/// `begun` runs [`begin`] for a restart on a warm volume and calls `phase` at the first store read and at connect.
/// `drive` runs caller code on the incarnation's client before [`begin`].
fn begun(
    link: &'static Link,
    tries: u32,
    phase: impl Fn() -> Option<Phase> + Clone + 'static,
    drive: impl FnOnce(&mut Client<Watched, MemLog>),
) -> (Noted, Option<Exit>) {
    let (seen, ended, _) = begun_under(&Source::INITIAL, link, tries, phase, drive);
    (seen, ended.map(|(exit, _)| exit))
}

fn begun_under(
    time: &Source<'_>,
    link: &'static Link,
    tries: u32,
    phase: impl Fn() -> Option<Phase> + Clone + 'static,
    drive: impl FnOnce(&mut Client<Watched, MemLog>),
) -> (Noted, Option<(Exit, Cause)>, u32) {
    begun_over(time, link, tries, phase, None, drive)
}

fn begun_over(
    time: &Source<'_>,
    link: &'static Link,
    tries: u32,
    phase: impl Fn() -> Option<Phase> + Clone + 'static,
    slow: Option<Slow>,
    drive: impl FnOnce(&mut Client<Watched, MemLog>),
) -> (Noted, Option<(Exit, Cause)>, u32) {
    let world = World::warm(false);
    let seen = Seen::default();
    let (read, at_read) = (Rc::clone(&seen), phase.clone());
    let noted = move || read.borrow_mut().push(("store read", at_read()));
    let store = Watched {
        inner: world.store.clone(),
        first: Some(Box::new(noted)),
        slow,
    };
    let mut client = Client::open(store, MemLog::default()).unwrap();
    drive(&mut client);
    let (disk, _control) = world.driver();
    let connected = Rc::clone(&seen);
    let connect = move || {
        connected.borrow_mut().push(("connect", phase()));
        Ok((disk, own()))
    };
    let (arena, steps) = (arena_with(16, 9), Ticking::default());
    let (mut local, mut plane) = (world.local(), fresh_tests::plane());
    let (mut refusals, mut status) = (Refusals::default(), RecoveryStatus::NO_ATTEMPT);
    let announce = Announce {
        link,
        run: run(2),
        ended: None,
        unsettled: false,
        tries: NonZeroU32::new(tries).expect("a try"),
        taken_us: 0,
    };
    let unbound = |_| None;
    let reads = Cell::new(0_u32);
    let begun = begin(
        (&HostGate::qualified(), &StandbyGate::qualified(), time),
        &announce,
        (
            &inputs(),
            &unbound,
            Execution::new([0; EXECUTION]),
            admitted,
        ),
        Sources {
            client: &mut client,
            local: &mut local,
            plane: &mut plane,
            refusals: &mut refusals,
        },
        Device {
            connect,
            arena: &arena,
            clock: &steps,
            single: None,
        },
        Box::new(ZeroClock),
        (&mut status, || {
            reads.set(reads.get() + 1);
            0
        }),
        unwaited(),
    );
    let exit = match begun {
        Begun::Tenure { role, .. } => {
            assert_eq!(role, Role::Restart);
            assert_eq!(reads.get(), 1, "a wait of zero reads the turn clock once");
            None
        }
        Begun::Ended(ended) => {
            let Unbegun { exit, cause, .. } = *ended;
            Some((exit, cause))
        }
    };
    (seen.take(), exit, reads.get())
}

/// STARTING-ORDER: the incarnation's `Starting` status, with its run, stands in the cell at its first store read
/// and at its connect.
#[test]
fn an_incarnation_publishes_starting_with_its_run_before_its_first_store_read_and_its_connect() {
    let link: &'static Link = Box::leak(Box::default());
    let (seen, exit) = begun(link, 1, locked(link), |_| {});
    assert_eq!((starting_precedes(&seen), exit), (Ok(()), None), "{seen:?}");
    let starting = link.status.take().expect("the Starting status");
    assert_eq!((starting.phase, starting.run()), (Phase::Starting, run(2)));
}

/// Control of [`starting_precedes`]: a role read ahead of the `Starting` status fails the rule.
#[test]
fn control_a_role_read_ahead_of_the_starting_status_fails_the_starting_order() {
    let link: &'static Link = Box::leak(Box::default());
    let (seen, _) = begun(link, 1, locked(link), |client| {
        let holder = *inputs().holder();
        survey(client, shard(), &holder).expect("the role read");
    });
    assert_eq!(
        starting_precedes(&seen),
        Err("Starting precedes recovery"),
        "{seen:?}"
    );
}

/// [`starting_precedes`] requires `Starting` to precede the first store read, regardless of key.
#[test]
fn control_a_shard_read_ahead_of_the_starting_status_fails_the_starting_order() {
    let link: &'static Link = Box::leak(Box::default());
    let (seen, _) = begun(link, 1, locked(link), |client| {
        let read = client.read::<ShardRecord>(Key::Shard(shard()));
        read.expect("the shard read");
    });
    assert_eq!(
        starting_precedes(&seen),
        Err("Starting precedes recovery"),
        "{seen:?}"
    );
}

#[test]
fn a_restart_whose_fence_fenced_a_page_a_status_period_behind_its_begin_publishes_a_recovering_status_and_a_quicker_one_none()
 {
    for (call_us, phase) in [(STATUS_US, Phase::Recovering), (1, Phase::Starting)] {
        let link: &'static Link = Box::leak(Box::default());
        let slow = Slow {
            now_us: 0,
            call_us,
            throttles: 1,
        };
        let (_, ended, _) = begun_over(&Source::INITIAL, link, 1, || None, Some(slow), |_| {});
        assert_eq!(ended.map(|(exit, _)| exit), None, "calls of {call_us} us");
        let last = link.status.take().expect("a status");
        let read = (last.phase, last.run(), last.ended, last.entry);
        assert_eq!(read, (phase, run(2), None, None), "calls of {call_us} us");
        assert_eq!(link.status.take(), None, "calls of {call_us} us");
    }
}

/// A cell that refuses the `Starting` status on every try ends the incarnation before any store read or connect.
#[test]
fn a_starting_status_the_cell_refuses_ends_the_incarnation_with_no_store_read_and_no_connect() {
    let link: &'static Link = Box::leak(Box::default());
    std::mem::forget(link.status.hold());
    // The leaked hold keeps the cell locked. A store read or connect therefore uses the observer's `None` result
    // and adds an entry to `seen`, which fails the comparison.
    let (seen, exit) = begun(link, 3, || None, |_| {});
    assert_eq!(
        (seen, exit),
        (Vec::new(), Some(Exit::Fault(UNANNOUNCED.to_owned())))
    );
}

/// How long the link side of [`held_across`] keeps the cell once it holds it. An incarnation's first try
/// follows the hold with no wait of its own, and the cases give tries that outlast the hold by far.
const HELD: std::time::Duration = std::time::Duration::from_millis(20);

/// Runs `case` beside a second thread that stands for the link side, as the agent's caller is one. `case` takes
/// a closure: its first call returns once that thread holds `link`'s cell, and the thread frees the cell
/// [`HELD`] later. A publication tried inside that time is refused and one tried behind it is taken, so a
/// publication with tries to spare is taken on a later try, and one with a single try is refused.
fn held_across<R>(link: &'static Link, case: impl FnOnce(Box<dyn FnMut()>) -> R) -> R {
    let (ask, asked) = std::sync::mpsc::channel::<()>();
    let (hold, held) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|threads| {
        let side = threads.spawn(move || {
            // A case that never asks drops its closure, and the link side ends with it.
            let asked = asked.recv().is_ok();
            if asked {
                let cell = link.status.hold();
                hold.send(()).expect("the case waits for the hold");
                std::thread::sleep(HELD);
                drop(cell);
            }
            asked
        });
        let mut waiting = Some((ask, held));
        let ran = case(Box::new(move || {
            if let Some((ask, held)) = waiting.take() {
                ask.send(()).expect("the link side takes the cell");
                held.recv().expect("the link side holds the cell");
            }
        }));
        assert!(
            side.join().expect("the link side ends"),
            "premise: the case asked the link side to hold the cell"
        );
        ran
    })
}

/// The `Starting` publication is tried as often as the caller's tries allow, and a cell that refused the first
/// of them takes the status on a later one. The link side holds the cell as the incarnation begins and frees it
/// behind the first tries: the incarnation publishes `Starting` and goes on to its role read and its connect.
#[test]
fn a_starting_status_the_cell_refuses_at_its_first_tries_is_published_on_a_later_try() {
    let link: &'static Link = Box::leak(Box::default());
    let (seen, exit) = held_across(link, |mut hold| {
        begun(link, u32::MAX, locked(link), move |_| hold())
    });
    assert_eq!((starting_precedes(&seen), exit), (Ok(()), None), "{seen:?}");
    let starting = link.status.take().expect("the Starting status");
    assert_eq!((starting.phase, starting.run()), (Phase::Starting, run(2)));
}

/// The wait for the agent's take ends at the take, and otherwise once one status period passed on the turn clock.
#[test]
fn the_wait_for_the_agent_s_take_ends_at_the_take_or_after_one_status_period() {
    for taken_at in [Some(3_u64), None] {
        let (world, link) = (World::warm(false), Link::default());
        let (disk, _control) = world.driver();
        let (arena, steps) = (arena_with(16, 9), Ticking::default());
        let mut client = Client::open(world.store.clone(), MemLog::default()).unwrap();
        let (mut local, mut plane) = (world.local(), fresh_tests::plane());
        let (mut refusals, mut status) = (Refusals::default(), RecoveryStatus::NO_ATTEMPT);
        let announce = Announce {
            link: &link,
            run: run(2),
            ended: None,
            unsettled: false,
            tries: NonZeroU32::MIN,
            taken_us: u64::MAX,
        };
        let reads = Cell::new(0_u64);
        let expected = taken_at.unwrap_or(5);
        // Each reading advances a quarter of a status period; the agent's caller takes the cell at one of them.
        let now = || {
            reads.set(reads.get() + 1);
            assert!(
                reads.get() <= expected,
                "{taken_at:?}: the wait reads the turn clock past its bound"
            );
            if taken_at == Some(reads.get()) {
                assert!(link.status.take().is_some(), "the Starting status");
            }
            reads.get() * (STATUS_US / 4)
        };
        let unbound = |_| None;
        let begun = begin(
            (
                &HostGate::qualified(),
                &StandbyGate::qualified(),
                &Source::INITIAL,
            ),
            &announce,
            (
                &inputs(),
                &unbound,
                Execution::new([0; EXECUTION]),
                admitted,
            ),
            Sources {
                client: &mut client,
                local: &mut local,
                plane: &mut plane,
                refusals: &mut refusals,
            },
            Device {
                connect: move || Ok((disk, own())),
                arena: &arena,
                clock: &steps,
                single: None,
            },
            Box::new(ZeroClock),
            (&mut status, now),
            unwaited(),
        );
        assert!(matches!(begun, Begun::Tenure { .. }), "{taken_at:?}");
        assert_eq!(
            reads.get(),
            expected,
            "{taken_at:?}: the wait's last reading of the turn clock"
        );
    }
}

/// One row of the exit table: the exit a serving turn returned, what the incarnation made of it, and how many
/// recovery attempts and bumps of `E` the volume shows behind it.
struct Row {
    exit: Exit,
    ending: Exit,
    left: Option<Exit>,
    attempts: Option<u32>,
    bumped: u32,
    /// The status the cell holds behind the incarnation.
    cell: Option<Status>,
    events: Vec<&'static str>,
}

/// The rule of ONE-EXIT over a row: the incarnation's exit is the tenure's; the process parks, and leaves its
/// park, exactly where the exit parks; and the volume shows the one attempt of the incarnation's own sequence.
fn one_exit(row: &Row) -> Result<(), &'static str> {
    if row.ending != row.exit {
        return Err("the incarnation ends through another exit than its tenure's");
    }
    if row.left.is_some() != row.exit.parks() {
        return Err("a park follows exactly the exits that park");
    }
    if row.attempts != Some(1) || row.bumped != 5 {
        return Err("an exit is followed by a second recovery");
    }
    Ok(())
}

/// An incarnation over the warm volume whose hook returns `exit` from the first serving turn at which the owner
/// has an entry to report; the turns ahead of it count as one. A park's first period moves the
/// shard record to another owner, so its next role read ends it. With `again`, the caller runs a second restart
/// behind an exit that parks.
fn row(exit: Exit, again: bool) -> Row {
    let (world, link) = (World::warm(false), Link::default());
    let moved = world.store.clone();
    let mut once = true;
    let mut park = move || {
        if std::mem::take(&mut once) {
            rewrite(&moved, |record| ShardRecord {
                owner: c_host(),
                standby: None,
                ..record
            });
        }
    };
    let drive = Drive {
        exit: Some(exit.clone()),
        entered: true,
        park: &mut park,
        ..Drive::plain()
    };
    let mut ran = incarnation(&world, &link, drive);
    // The serving turns ahead of the one that ended the tenure count as one; no other event is collapsed.
    ran.events
        .dedup_by(|event, before| (*event, *before) == ("turn", "turn"));
    let ending = ran.ending.expect("a restart role runs its sequence");
    if again && exit.parks() {
        let (disk, _control) = world.driver();
        let (arena, steps) = (arena_with(16, 9), Ticking::default());
        let marks = (&mut ran.status, 0);
        let second = (Role::Restart, &world.store, disk, &arena, &steps);
        let (role, store, disk, arena, steps) = second;
        let _ = recovered_on(role, store, disk, arena, steps, Box::new(ZeroClock), marks);
    }
    Row {
        exit,
        ending: ending.exit,
        left: ending.left,
        attempts: ran.status.recovery(0).attempts,
        bumped: shard_now(&world.store).attempts,
        cell: link.status.take(),
        events: ran.events,
    }
}

/// The eight kinds of exit, as a serving turn can return them.
fn exits() -> [Exit; 8] {
    let target = Target::of(&shard_now(&World::warm(false).store));
    [
        Exit::Stopped,
        Exit::Rerun(Rerun::Planned),
        Exit::Held { recovery: target },
        Exit::Deposed,
        Exit::Retire(target),
        Exit::Refused(Refusal::Restart(restart::Check::Unheld)),
        Exit::Retired,
        Exit::Fault("a fault of the caller's turn".to_owned()),
    ]
}

/// ONE-EXIT: each kind of exit ends its incarnation as that exit. The three kinds that park publish the parked
/// status with the exit's label, read the role until it changes and leave with [`Rerun::RoleChanged`], and no kind
/// is followed by a second attempt or a second bump.
#[test]
fn each_kind_of_exit_ends_its_incarnation_once_and_only_a_parking_exit_waits_for_its_role_to_change()
 {
    for exit in exits() {
        let row = row(exit.clone(), false);
        assert_eq!(one_exit(&row), Ok(()), "{exit:?}");
        let parked = row.cell.filter(|status| status.phase == Phase::Parked);
        match exit.parks() {
            true => {
                assert_eq!(row.left, Some(Exit::Rerun(Rerun::RoleChanged)), "{exit:?}");
                let label = parked.and_then(|status| status.ended);
                assert_eq!(label, Some(Label::from(&exit)), "{exit:?}");
                let entry = parked.and_then(|status| status.entry);
                assert!(
                    entry.is_some(),
                    "{exit:?}: the parked status keeps the entry of the turn the hook ended"
                );
                let order = ["told", "turn", "stop", "lane", "park"];
                assert_eq!(row.events, order, "{exit:?}: the stop precedes the park");
            }
            false => {
                assert_eq!(parked, None, "{exit:?}: no parked status");
                assert_eq!(row.events, ["told", "turn", "stop", "lane"], "{exit:?}");
            }
        }
    }
}

/// STOP-BEFORE-WAIT: behind a stop that is not proven the process does not park: it publishes no parked status,
/// reads no role and returns the stop's error.
#[test]
fn a_stop_that_is_not_proven_is_followed_by_no_park() {
    let (world, link) = (World::warm(false), Link::default());
    let drive = Drive {
        exit: Some(Exit::Retired),
        unproven: true,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(
        (ending.exit, ending.left, ending.stopped),
        (Exit::Retired, None, Stopped::Custody(Err(())))
    );
    assert_eq!(ran.events, ["told", "turn", "stop", "lane"]);
    let behind = ran.recorder.take();
    assert!(
        behind.is_empty(),
        "no role read behind the stop: {behind:?}"
    );
    let parked = link
        .status
        .take()
        .filter(|status| status.phase == Phase::Parked);
    assert_eq!(parked, None, "no parked status");
}

/// When `Drive::closing` panics, teardown passes the owner to the caller's stop. The caller's stop refuses
/// custody. The ending preserves `Exit::Retired` when supplied and defaults to `Exit::Stopped`.
#[test]
fn a_teardown_that_keeps_its_owner_hands_the_owner_to_the_caller_s_stop() {
    for exit in [None, Some(Exit::Retired)] {
        let (world, link) = (World::warm(false), Link::default());
        let drive = Drive {
            exit: exit.clone(),
            closing: Box::new(|| panic!("the teardown's close unwinds")),
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        let served = exit.clone().unwrap_or(Exit::Stopped);
        assert_eq!(ending.exit, served, "{exit:?}");
        assert!(
            matches!(ending.open, Opening::Warm(..)),
            "{exit:?}: {:?}",
            ending.open
        );
        assert_eq!(ran.custody, Some(Handed::Owner), "{exit:?}");
        assert_eq!(
            (&ran.events[..], ending.stopped, ending.left),
            (
                &["told", "turn", "stop", "lane"][..],
                Stopped::Custody(Err(())),
                None
            ),
            "{exit:?}: the stop runs once, behind a serving turn and ahead of the lane's end, and refuses its \
             custody, as the harness's stop refuses an owner and takes a driver or a transport; no park \
             follows its error"
        );
        assert!(ending.client.is_some(), "{exit:?}");
        let parked = link
            .status
            .take()
            .filter(|status| status.phase == Phase::Parked);
        assert_eq!(parked, None, "{exit:?}: no parked status");
    }
}

/// A park that begins with the stop flag set ends ahead of its first role read: the process publishes its parked
/// status, no period passes and no store request follows the caller's stop.
#[test]
fn a_park_that_begins_with_the_stop_set_ends_ahead_of_its_first_role_read() {
    let (world, link) = (World::warm(false), Link::default());
    let drive = Drive {
        exit: Some(Exit::Retired),
        halted: true,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(
        (ending.exit, ending.left),
        (Exit::Retired, Some(Exit::Stopped))
    );
    assert_eq!(ran.events, ["told", "turn", "stop", "lane"]);
    let behind = ran.recorder.take();
    assert!(behind.is_empty(), "{behind:?}");
    let parked = link.status.take().map(|status| status.phase);
    assert_eq!(parked, Some(Phase::Parked));
}

/// A park whose first role read fails on a usable client reads its role again a period later.
#[test]
fn a_park_whose_first_role_read_fails_reads_its_role_again_a_period_later() {
    let (world, link) = (World::retired(), Link::default());
    for arm in [Arm::Pass, Arm::Pass, Arm::Unavailable] {
        world.store.schedule(arm);
    }
    let ran = incarnation(&world, &link, Drive::plain());
    let ending = ran.ending.expect("a retired role ends its incarnation");
    assert_eq!(
        (ending.exit, ending.left),
        (Exit::Retired, Some(Exit::Stopped))
    );
    assert_eq!(ran.events, ["told", "stop", "park", "park"]);
    let requests = ran.recorder.take();
    assert!(
        matches!(
            requests[..],
            [
                Request::Read(Key::Volume(_)),
                Request::Read(Key::Volume(_)),
                Request::Read(Key::Shard(_)),
            ]
        ),
        "behind the stop of the transport, the park's failed read and its second read: {requests:?}"
    );
}

/// A restart whose bump reply is lost ends held ahead of its tenure, and [`begin`] hands its held status over:
/// the link's cell takes it, or it returns unpublished where the cell refuses it. The driver the fencer connected
/// goes to the caller's stop, and nothing parks.
#[test]
fn a_restart_held_behind_an_unknown_bump_hands_its_held_status_over() {
    for held in [false, true] {
        let world = World::warm(false);
        let link: &'static Link = Box::leak(Box::default());
        for _ in 0..5 {
            world.store.schedule(Arm::Pass);
        }
        world.store.schedule(Arm::Timeout { commit: true });
        let connecting: Box<dyn FnMut()> = match held {
            true => Box::new(move || std::mem::forget(link.status.hold())),
            false => Box::new(|| {}),
        };
        let drive = Drive {
            connecting,
            ..Drive::plain()
        };
        let ran = incarnation(&world, link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert!(
            matches!(ending.exit, Exit::Held { recovery } if recovery.attempts == 4),
            "{held}: {:?}",
            ending.exit
        );
        let code = first_word(&ending.open);
        assert_eq!(code, "restart::Check::Bump", "{held}");
        assert_eq!(
            (&ran.events[..], ending.stopped, ending.left),
            (&["told", "stop"][..], Stopped::Custody(Ok(())), None),
            "{held}"
        );
        let last = match held {
            true => *(ending.unpublished).expect("the held status returns unpublished"),
            false => {
                assert!(ending.unpublished.is_none());
                link.status.take().expect("the cell took the held status")
            }
        };
        assert_eq!(
            (last.phase, last.ended, last.run()),
            (Phase::Held, Some(Label::Held), run(2)),
            "{held}"
        );
    }
}

/// If the turn clock unwinds while dating a held status, the caller's stop receives custody and the cell takes
/// the held status.
#[test]
fn a_clock_that_unwinds_at_the_reading_of_a_held_status_still_hands_the_custody_to_the_stop() {
    let (world, link) = (World::warm(false), Link::default());
    for _ in 0..5 {
        world.store.schedule(Arm::Pass);
    }
    world.store.schedule(Arm::Timeout { commit: true });
    let unwound = Rc::new(Cell::new(false));
    let unwinding = Rc::clone(&unwound);
    // Reading 1 dates the incarnation's start, and reading 2 dates the held status.
    let reading = move |reading, _: &SimControl, _: &AtomicBool| {
        if reading == 2 {
            unwinding.set(true);
            panic!("the turn clock unwinds");
        }
    };
    let drive = Drive {
        reading: Box::new(reading),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(unwound.get(), "the reading of the held status unwound");
    assert!(
        matches!(ending.exit, Exit::Held { recovery } if recovery.attempts == 4),
        "{:?}",
        ending.exit
    );
    assert_eq!(
        (&ran.events[..], ending.stopped, ending.left),
        (&["told", "stop"][..], Stopped::Custody(Ok(())), None)
    );
    assert!(ending.unpublished.is_none());
    let last = link.status.take().expect("the cell took the held status");
    assert_eq!(
        (last.phase, last.ended, last.run()),
        (Phase::Held, Some(Label::Held), run(2))
    );
}

/// When `FirstReport` returns `Failed(None)`, the restart enters `Held` before incrementing `attempts`, and the
/// fencer retains the report's table. The caller's stop refuses custody.
#[test]
fn a_fencer_that_keeps_a_command_hands_its_table_to_the_caller_s_stop() {
    let (world, link) = (World::warm(false), Link::default());
    world.registry.borrow_mut().budget = Some(0);
    let ran = incarnation(&world, &link, Drive::plain());
    assert_eq!(
        open_lines(&ran),
        [
            "open volume=vol-0123456789abcdef0 incarnation=3 refused restart::Check::FirstReport \
          failed=Failed(None) deadline=passed"
        ],
        "the open line keeps the check's field behind its code, and the passed deadline behind both"
    );
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(ending.exit, Exit::Held { recovery } if recovery.attempts == 4),
        "{:?}",
        ending.exit
    );
    let check = restart::Check::FirstReport(restart::Failed(None));
    let late = Cause::Late(Box::new(Cause::Restart(check)));
    assert_eq!(ending.open, Opening::Refused(late));
    assert_eq!(commands(&world.registry), ["report"]);
    assert_eq!(shard_now(&world.store).attempts, 4, "no bump");
    assert_eq!(ran.custody, Some(Handed::Table));
    assert_eq!(
        (&ran.events[..], ending.stopped, ending.left),
        (&["told", "stop"][..], Stopped::Custody(Err(())), None),
        "the stop runs once, behind the report of the refused open and with no bring-up, and refuses its \
         custody, as the harness's stop refuses a table and takes a driver or a transport"
    );
    assert!(ending.client.is_some() && ending.unpublished.is_none());
}

/// A turn's exit is the duties', ahead of the hook's. The store log unwinds under a job of the duties, which
/// ends the tenure [`Rerun::Unwound`] in a turn whose hook returns a fault.
#[test]
fn a_turn_s_exit_is_the_duties_ahead_of_the_caller_s_hook() {
    let (world, link, log) = (World::warm(false), Link::default(), MemLog::default());
    let (unwinding, settled) = (log.clone(), log.clone());
    let hooked = Rc::new(Cell::new(false));
    let fired = Rc::clone(&hooked);
    let faulted = move |open| {
        (open == Open::Stopped).then(|| {
            settled.unwind.set(false);
            fired.set(true);
            Exit::Fault("the caller's turn".to_owned())
        })
    };
    let drive = Drive {
        log,
        started: Box::new(move || unwinding.unwind.set(true)),
        hooked: Some(Box::new(faulted)),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(ending.exit, Exit::Rerun(Rerun::Unwound));
    assert!(hooked.get(), "the hook returned its fault in that turn");
    assert!(
        matches!(ending.open, Opening::Warm(..)),
        "{:?}",
        ending.open
    );
}

/// Control of [`one_exit`]: a second restart behind an exit that parks fails the rule.
#[test]
fn control_a_second_recovery_behind_a_parking_exit_fails_the_one_exit_rule() {
    for exit in exits().into_iter().filter(Exit::parks) {
        assert_eq!(
            one_exit(&row(exit.clone(), true)),
            Err("an exit is followed by a second recovery"),
            "{exit:?}"
        );
    }
}

/// What a test does at the point where [`settle`](super::settle) takes a bring-up that ended short of `Live`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Short {
    /// Nothing: the fallback's clear commits.
    Clears,
    /// Another writer moves the shard record, so the clear is refused. The cell stays free.
    Moved,
    /// Another writer moves the shard record and the agent's caller holds the cell, so the clear is refused and
    /// the hand-over of the final status fails.
    Denied,
    /// The store client's log unwinds behind the clear.
    Unwinds,
}

/// An incarnation over the warm volume whose suffix block fails its check, so its bring-up holds on a refused warm
/// load whose verdict is a drop. Returns what it left, the shard record's commits and the record behind it.
fn held_load(short: Short) -> (Ran, usize, ShardRecord) {
    held_load_on(Box::leak(Box::default()), short)
}

/// [`held_load`] for an incarnation that publishes to `link`.
fn held_load_on(link: &'static Link, short: Short) -> (Ran, usize, ShardRecord) {
    let world = World::warm(true);
    let log = MemLog::default();
    let (store, unwinding) = (world.store.clone(), log.clone());
    let planted = move || match short {
        Short::Clears => {}
        Short::Moved | Short::Denied => {
            rewrite(&store, |record| ShardRecord {
                standby: None,
                ..record
            });
            if short == Short::Denied {
                std::mem::forget(link.status.hold());
            }
        }
        Short::Unwinds => unwinding.unwind.set(true),
    };
    let drive = Drive {
        log: log.clone(),
        short: Box::new(planted),
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    log.unwind.set(false);
    let commits = (world.store.0.borrow()).commit_count(&Key::Shard(shard()));
    (ran, commits, shard_now(&world.store))
}

/// The rule of FALLBACK-PAIRED over an incarnation's end: a bring-up that ended short of `Live` carries the outcome
/// of its one fallback, and no other end carries one. `short` says the bring-up ended short.
/// `fallback` is the outcome the driver reports, or an effect of the fallback read from the records.
fn paired<F>(short: bool, fallback: Option<F>) -> Result<(), &'static str> {
    match (short, fallback) {
        (true, None) => Err("a bring-up short of Live reached no fall_back"),
        (false, Some(_)) => Err("a fall_back ran behind no bring-up short of Live"),
        _ => Ok(()),
    }
}

/// FALLBACK-PAIRED: a bring-up held on a refused warm load reaches exactly one fallback, whose one clear commits
/// behind the restart's bump; the refused open keeps the load's refusal and cause as its code, and the driver
/// returns through the caller's stop.
#[test]
fn a_bring_up_held_on_a_refused_warm_load_is_followed_by_exactly_one_fall_back() {
    let (ran, commits, record) = held_load(Short::Clears);
    assert_eq!(
        open_lines(&ran),
        [
            "open volume=vol-0123456789abcdef0 incarnation=3 refused LoadRefusal::StaleWrite cause=Saved"
        ],
        "the open line keeps the refusal's cause behind its code"
    );
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(ending.exit, Exit::Held { recovery } if recovery.attempts == 5),
        "{:?}",
        ending.exit
    );
    assert!(
        matches!(ending.fallback, Some(Fell::Back(Fallback::Dropped(_)))),
        "{:?}",
        ending.fallback
    );
    assert_eq!(
        (commits, record.attempts, record.checkpoint),
        (3, 5, None),
        "the seed, the restart's bump and the fallback's one clear"
    );
    // A drop verdict clears the checkpoint, so `cleared` serves as evidence of the fallback.
    let cleared = record.checkpoint.is_none().then_some(());
    assert_eq!(paired(ran.events.contains(&"short"), cleared), Ok(()));
    let cause = Cause::Open(OpenReason::Caused(
        LoadRefusal::StaleWrite,
        LoadCause::Saved,
    ));
    assert_eq!(cause.to_string(), "LoadRefusal::StaleWrite cause=Saved");
    assert_eq!(ending.open, Opening::Refused(cause.clone()));
    assert_eq!(ran.opened, Some(Opening::Refused(cause)));
    assert_eq!(
        (&ran.events[..], ending.stopped),
        (&["short", "told", "stop"][..], Stopped::Custody(Ok(()))),
        "the caller learns of the refused open once, ahead of its stop, and no serving turn runs"
    );
    assert!(
        ending.unpublished.is_none(),
        "a committed clear releases no status"
    );
    let dropped = FellBack {
        refusal: LoadRefusal::StaleWrite,
        cause: LoadCause::Saved,
    };
    assert_eq!(
        ran.status.fallen_back(),
        Some(dropped),
        "the status that the driver's caller lent it records the drop"
    );
    let outcome = ran.status.recovery(0).outcome;
    assert_eq!(outcome, Some(RecoveryOutcome::Completed));
    assert!(!ran.status.holds_slot(), "a completed recovery");
}

/// The test models a single-threaded caller that advances bring-up one turn per call. Over the warm volume whose
/// suffix block fails its check, [`settle`] matches [`incarnate`] on exit, cause, fallback, recovery status and
/// shard record, and returns the disk driver.
#[test]
fn the_phases_stepped_one_turn_a_call_settle_a_held_load_as_the_blocking_driver_does() {
    let (blocking, commits, record) = held_load(Short::Clears);
    let driven = blocking.ending.expect("a restart role runs its sequence");

    let (world, link, gate) = (World::warm(true), Link::default(), HostGate::qualified());
    let (disk, control) = world.driver();
    let (arena, steps) = (arena_with(16, 9), Ticking::default());
    let mut client = Client::open(world.store.clone(), MemLog::default()).unwrap();
    let (mut local, mut plane) = (world.local(), fresh_tests::plane());
    let (mut refusals, mut status) = (Refusals::default(), RecoveryStatus::NO_ATTEMPT);
    let announce = Announce {
        link: &link,
        run: run(2),
        ended: None,
        unsettled: false,
        tries: NonZeroU32::MIN,
        taken_us: 0,
    };
    let (inputs, unbound) = (inputs(), |_| None);
    let (volume, wire) = (storage(1), Wire::new());
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let mut ticks = turns(&control);
    let (settled, turned) = inline(|| {
        let begun = begin(
            (&gate, &StandbyGate::qualified(), &Source::INITIAL),
            &announce,
            (&inputs, &unbound, Execution::new([0; EXECUTION]), admitted),
            Sources {
                client: &mut client,
                local: &mut local,
                plane: &mut plane,
                refusals: &mut refusals,
            },
            Device {
                connect: move || Ok((disk, own())),
                arena: &arena,
                clock: &steps,
                single: None,
            },
            Box::new(ZeroClock),
            (&mut status, &mut ticks),
            unwaited(),
        );
        let Begun::Tenure { tenure, .. } = begun else {
            panic!("the restart acquired no tenure");
        };
        let (attached, ended) = (attachment(&volume), endpoint(&wire, &receive));
        let given = tenure.warm().map(WarmSource::named);
        let started = start_up(&gate, *tenure, attached, ended, &mut budget, None);
        let Ok(mut owner) = started else {
            panic!("the bring-up's setup refused");
        };
        // `at` is the rise's last reading of the turn clock.
        let (mut at, mut turned) = (0, 0_u32);
        let exit = loop {
            turned += 1;
            let now = || {
                at = ticks();
                at
            };
            match turn_up(&gate, &mut owner, None, now) {
                Rising::Initializing => {}
                Rising::Live => panic!("the damaged suffix loaded"),
                Rising::Short(exit) => break exit,
            }
        };
        let handover = Handover {
            holder: *inputs.holder(),
            shard: inputs.shard(),
            run: run(2),
            ended: None,
            status: &link.status,
            recovery: status,
            tries: 1,
            sink: &mut std::io::sink(),
        };
        let unbrought = ended_short(owner, exit, handover, at);
        let handing = (&link.status, NonZeroU32::MIN);
        let bounded = (&mut ticks, u64::MAX);
        let settled = settle(
            &gate,
            unbrought,
            &mut client,
            given,
            &mut status,
            handing,
            bounded,
        );
        (settled, turned)
    });
    assert!(turned > 1, "the rise took {turned} turns, one a call");
    assert!(
        matches!(settled.exit, Exit::Held { recovery } if recovery.attempts == 5),
        "{:?}",
        settled.exit
    );
    let stepped = (
        settled.exit,
        Opening::Refused(settled.cause),
        Some(settled.fallback),
    );
    assert_eq!(stepped, (driven.exit, driven.open, driven.fallback));
    assert!(
        matches!(settled.held, Held::Driver { .. }),
        "the owner tears down to its driver"
    );
    assert!(settled.unpublished.is_none());
    assert_eq!(status, blocking.status);
    let cleared = shard_now(&world.store);
    let stepped = (world.store.0.borrow()).commit_count(&Key::Shard(shard()));
    assert_eq!(
        (stepped, cleared.attempts, cleared.checkpoint),
        (commits, record.attempts, record.checkpoint)
    );
}

/// A clear the store refuses keeps the checkpoint named and releases the held final status, which returns to the
/// caller unpublished where the cell refuses its hand-over.
#[test]
fn a_fall_back_whose_clear_is_refused_returns_the_unpublished_final_status_to_the_caller() {
    let (ran, commits, record) = held_load(Short::Denied);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(
            ending.fallback,
            Some(Fell::Back(Fallback::Refused(StoreError::Refused(_))))
        ),
        "{:?}",
        ending.fallback
    );
    assert_eq!(
        (commits, record.attempts, record.checkpoint.is_some()),
        (3, 5, true),
        "the seed, the restart's bump and the other writer's move"
    );
    let last = ending.unpublished.expect("the held final status");
    assert_eq!(
        (last.phase, last.ended, last.run()),
        (Phase::Held, Some(Label::Held), run(2))
    );
    let recovery = last.entry.expect("the held tenure's entry").recovery;
    assert_eq!(
        (recovery.kind, recovery.attempts),
        (Some(RecoveryKind::Restart), Some(1)),
        "the final status carries the incarnation's recovery status, the restart's one attempt"
    );
    assert_eq!(ran.events, ["short", "told", "stop"]);
}

/// A bring-up held on a clock refusal leaves its one line in the caller's sink, and the tenure's record writer
/// takes nothing: the incarnation keeps its two writers apart. The attachment's physical clock gives an
/// untrusted reading here, so the warm load refuses on the clock and the bring-up holds. The incarnation's
/// trace holds the sink's one call, ahead of the caller's report, and no call of the record writer.
#[test]
fn a_bring_up_held_on_a_clock_refusal_writes_its_line_to_the_sink_and_nothing_to_the_record() {
    let (world, link) = (World::warm(false), Link::default());
    let drive = Drive {
        untrusted: true,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    assert_eq!(
        open_lines(&ran),
        [
            "open volume=vol-0123456789abcdef0 incarnation=3 refused LoadRefusal::Unrestorable cause=Clock \
          reason=MissingInput sub_reason=Missing"
        ],
        "the open writer takes the refused open's line, its fields behind its code"
    );
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(ending.exit, Exit::Held { .. }),
        "{:?}",
        ending.exit
    );
    assert!(
        matches!(
            &ending.open,
            Opening::Refused(Cause::Open(OpenReason::Clocked(
                LoadRefusal::Unrestorable,
                _,
                None
            )))
        ),
        "the load refused on the clock: {:?}",
        ending.open
    );
    let traced = ["record", "sink", "told"];
    let calls = ran.order.iter().filter(|entry| traced.contains(entry));
    assert_eq!(
        calls.collect::<Vec<_>>(),
        [&"sink", &"sink", &"told"],
        "the trace holds the sink's two calls ahead of the report, and no call of the record writer"
    );
    let (record, sink) = ran.lines;
    let lines = String::from_utf8(sink).expect("the lines are text");
    let (wait, line) = lines.split_once('\n').expect("two lines");
    assert!(wait.starts_with("line=connect-wait "), "{wait}");
    assert!(
        line.ends_with(" cause=Clock reason=MissingInput sub_reason=Missing\n"),
        "{line}"
    );
    assert_eq!(line.matches('\n').count(), 1, "one line: {line}");
    assert!(
        record.is_empty(),
        "the record writer takes the recovery line of a served tenure alone"
    );
}

/// When the store refuses the clear, [`settle`] publishes the held final status to the free cell before the
/// caller reports the open.
#[test]
fn a_fall_back_whose_clear_is_refused_hands_the_final_status_over_to_a_free_cell() {
    let link: &'static Link = Box::leak(Box::default());
    let (ran, _, record) = held_load_on(link, Short::Moved);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(
            ending.fallback,
            Some(Fell::Back(Fallback::Refused(StoreError::Refused(_))))
        ),
        "{:?}",
        ending.fallback
    );
    assert!(record.checkpoint.is_some(), "the refused clear");
    assert_eq!(ran.events, ["short", "handed", "told", "stop"]);
    assert!(ending.unpublished.is_none());
    let last = link.status.take().expect("the cell took the final status");
    assert_eq!(
        (last.phase, last.ended, last.run()),
        (Phase::Held, Some(Label::Held), run(2))
    );
}

/// A fallback that unwinds ends the incarnation [`Rerun::Unwound`] with nothing handed over, and the owner still
/// tears down to its driver.
#[test]
fn a_fall_back_that_unwinds_ends_unwound_through_the_teardown_with_the_driver_returned() {
    let (ran, _, record) = held_load(Short::Unwinds);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(
        (ending.exit, ending.fallback),
        (Exit::Rerun(Rerun::Unwound), Some(Fell::Unwound))
    );
    assert_eq!(
        record.checkpoint, None,
        "the clear committed ahead of the log"
    );
    assert!(ending.unpublished.is_none());
    assert_eq!(
        (&ran.events[..], ending.stopped),
        (&["short", "told", "stop"][..], Stopped::Custody(Ok(())))
    );
}

/// A bring-up whose own turn unwinds names no open reason: it is a refused open whose cause is its exit,
/// [`Rerun::Unwound`], in the caller's report and in the ending, whatever its owner's open reason reads at the
/// unwind. The turn clock unwinds at the bring-up's first reading, the one behind the reading that dates the
/// incarnation's start; the fallback, the report and the stop still follow.
#[test]
fn a_bring_up_whose_turn_unwinds_is_a_refused_open_whose_cause_is_its_exit() {
    let (world, link) = (World::warm(false), Link::default());
    let drive = Drive {
        reading: Box::new(|reading, _, _| {
            if reading == 2 {
                std::panic::resume_unwind(Box::new("the turn clock unwound"));
            }
        }),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let unwound = Exit::Rerun(Rerun::Unwound);
    assert_eq!(ending.exit, unwound);
    let refused = Opening::Refused(Cause::Exit(unwound));
    assert_eq!(ending.open, refused);
    assert_eq!(ran.opened, Some(refused));
    assert!(ending.fallback.is_some());
    assert_eq!(ran.events, ["short", "told", "stop"]);
    assert_eq!(ending.left, None);
}

/// Control of [`paired`]: a caller that runs [`begin`] and [`bring_up`] and tears the held owner down with no
/// fallback fails the rule, and leaves the refused checkpoint named.
#[test]
fn control_a_held_bring_up_with_no_fall_back_fails_the_pairing_rule() {
    let (world, link, gate) = (World::warm(true), Link::default(), HostGate::qualified());
    let (disk, control) = world.driver();
    let (arena, steps) = (arena_with(16, 9), Ticking::default());
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let marks = (&mut status, 0);
    let recovered = (Role::Restart, &world.store, disk, &arena, &steps);
    let (role, store, disk, arena, steps) = recovered;
    let recovery = recovered_on(role, store, disk, arena, steps, Box::new(ZeroClock), marks);
    let Recovery::Tenure(tenure) = recovery else {
        panic!("the restart acquired no tenure");
    };
    let (volume, wire) = (storage(1), Wire::new());
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let mut ticks = turns(&control);
    let handover = crate::host::serve::tests::unread(&link);
    let brought = inline(|| {
        let (attached, ended) = (attachment(&volume), endpoint(&wire, &receive));
        bring_up(
            (&gate, &Source::INITIAL),
            *tenure,
            attached,
            ended,
            &mut budget,
            None,
            &mut ticks,
            handover,
        )
    });
    let short = brought.is_err();
    let Err(unbrought) = brought else {
        panic!("the damaged suffix loaded");
    };
    assert!(
        matches!(unbrought.exit, Exit::Held { .. }),
        "{:?}",
        unbrought.exit
    );
    let crate::host::serve::Custody::Owner(owner) = unbrought.custody else {
        panic!("the bring-up returns its owner");
    };
    assert!(teardown(&gate, *owner, ticks, u64::MAX).is_ok());
    // The shard still names the checkpoint that a drop verdict would clear.
    let cleared = shard_now(&world.store).checkpoint.is_none().then_some(());
    assert_eq!(
        paired(short, cleared),
        Err("a bring-up short of Live reached no fall_back")
    );
}

/// [`settle`] is the phase a caller that steps its owners calls behind a bring-up that ended short, so the exit
/// of a release that unwound is the phase's own to report. A bring-up held on a refused warm load is settled
/// here with the pick of its teardown's last shutdown unwinding: the settled bring-up ends [`Rerun::Unwound`]
/// with what the unwind left and no transport, and keeps the load's refusal as its cause and the outcome of its
/// one fallback. A bring-up over a root another build formatted ends with a request to retire and the parked
/// status of that request; settled under the same unwind it ends [`Rerun::Unwound`] too, which does not park,
/// and hands back no parked status.
#[test]
fn settle_ends_unwound_where_the_last_driver_call_of_its_release_unwinds() {
    let foreign = World::warm(false);
    earlier_format(foreign.media.as_ref().expect("the warm volume's media"));
    settled_unwound(World::warm(true), false);
    settled_unwound(foreign, true);
}

/// What a settlement of a short bring-up left, for a case to read behind the bring-up's frame.
struct Left {
    /// The parked status the bring-up built for its request to retire, as [`settle`] received it.
    built: Option<Status>,
    exit: Exit,
    cause: Cause,
    fallback: Fell,
    requested: Option<Status>,
    /// Whether the custody ended [`Held::Unwound`] with no transport.
    dropped: bool,
}

/// A restart's bring-up over `world` that ends short, settled with the pick of its teardown's last shutdown
/// unwinding. `requests` is whether the bring-up ended with the parked status of a request to retire; a
/// bring-up that did not is one held on a refused warm load.
fn settled_unwound(world: World, requests: bool) {
    let left = settled_short(&world, true, |_| ());
    assert_eq!(
        left.built.is_some(),
        requests,
        "premise: the bring-up's request"
    );
    assert_eq!(left.exit, Exit::Rerun(Rerun::Unwound));
    assert_eq!(left.requested, None, "an exit that does not park");
    assert!(
        left.dropped,
        "the owner held the transport, and the unwind dropped it"
    );
    if requests {
        return;
    }
    assert!(
        matches!(left.fallback, Fell::Back(Fallback::Dropped(_))),
        "{:?}",
        left.fallback
    );
    let cause = Cause::Open(OpenReason::Caused(
        LoadRefusal::StaleWrite,
        LoadCause::Saved,
    ));
    assert_eq!(left.cause, cause);
}

/// A restart's bring-up over `world` that ends short, settled behind `change`, an edit of its public exit. With
/// `unwinds`, the pick of the teardown's last shutdown unwinds.
fn settled_short(world: &World, unwinds: bool, change: impl FnOnce(&mut Exit)) -> Left {
    let (link, gate) = (Link::default(), HostGate::qualified());
    let (disk, control) = world.driver();
    let (arena, steps) = (arena_with(16, 9), Ticking::default());
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let marks = (&mut status, 0);
    let recovered = (Role::Restart, &world.store, disk, &arena, &steps);
    let (role, store, disk, arena, steps) = recovered;
    let recovery = recovered_on(role, store, disk, arena, steps, Box::new(ZeroClock), marks);
    let Recovery::Tenure(tenure) = recovery else {
        panic!("the restart acquired no tenure");
    };
    let (volume, wire) = (storage(1), Wire::new());
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let mut ticks = turns(&control);
    let handover = crate::host::serve::tests::unread(&link);
    let mut client = Client::open(world.store.clone(), MemLog::default()).unwrap();
    inline(|| {
        let (attached, ended) = (attachment(&volume), endpoint(&wire, &receive));
        let given = tenure.warm().map(WarmSource::named);
        let brought = bring_up(
            (&gate, &Source::INITIAL),
            *tenure,
            attached,
            ended,
            &mut budget,
            None,
            &mut ticks,
            handover,
        );
        let Err(mut unbrought) = brought else {
            panic!("the bring-up reached Live");
        };
        let built = unbrought.requested;
        change(&mut unbrought.exit);
        // The release's first reading is the teardown's first: its close quiesces with one pick, and the pick
        // of the last shutdown's release unwinds.
        let mut armed = !unwinds;
        let now = || {
            if !std::mem::replace(&mut armed, true) {
                control.unwind_after(1, Some(Unwind::Pick));
            }
            ticks()
        };
        let handing = (&link.status, NonZeroU32::MIN);
        let settled = settle(
            &gate,
            unbrought,
            &mut client,
            given,
            &mut status,
            handing,
            (now, u64::MAX),
        );
        Left {
            built,
            exit: settled.exit,
            cause: settled.cause,
            fallback: settled.fallback,
            requested: settled.requested,
            dropped: matches!(settled.held, Held::Unwound(None)),
        }
    })
}

/// [`settle`] hands back the parked status of a bring-up's request to retire only for the exit that status
/// names. A bring-up over a root another build formatted ends with a request to retire at its tenure's
/// `(g, owner, E)`, the record's behind the restart's bump, and with the parked status of that request. Settled
/// as it ended, the control, it keeps that status. Settled behind a change of the attempt count of its public
/// exit alone, it ends with the request at the other `(g, owner, E)` and hands back no parked status: the status
/// carries the target its own process observed, and a settlement gives it no other.
#[test]
fn settle_hands_back_a_request_s_parked_status_only_for_the_exit_that_status_names() {
    for moved in [false, true] {
        let foreign = World::warm(false);
        earlier_format(foreign.media.as_ref().expect("the warm volume's media"));
        let left = settled_short(&foreign, false, |exit| {
            let Exit::Retire(target) = exit else {
                panic!("premise: the bring-up ended {exit:?}");
            };
            target.attempts += u32::from(moved);
        });
        let target = Target::of(&shard_now(&foreign.store));
        let built = left.built.expect("premise: the bring-up's request");
        assert_eq!(
            (built.phase, built.target),
            (Phase::Parked, Some(target)),
            "premise: the parked status names the tenure's target"
        );
        let named = Target {
            attempts: target.attempts + u32::from(moved),
            ..target
        };
        assert_eq!(left.exit, Exit::Retire(named), "moved: {moved}");
        assert_eq!(left.requested, (!moved).then_some(built), "moved: {moved}");
    }
}

/// [`settle`] hands the fallback the checkpoint its caller gave it and none of its own. A stepped caller reads the
/// checkpoint its tenure's warm source names ahead of the bring-up, as [`incarnate`] does. Behind a bring-up held
/// on a refused warm load, the settlement that is handed that checkpoint commits its one clear and hands no
/// status over; the settlement that is handed another checkpoint, and the one that is handed none, is refused
/// before any store request, the record keeps its checkpoint, the recovery status records no cold fallback, and
/// the held final status, which the bring-up retained under its verdict of drop, reaches the cell.
#[test]
fn settle_hands_the_fallback_the_checkpoint_its_caller_gave_it() {
    use crate::failover::records::NamedCheckpoint;
    use crate::failover::retire::Stale;
    // What the caller hands `settle`, as an edit of the checkpoint its tenure's warm source named.
    type Handed = fn(NamedCheckpoint) -> Option<NamedCheckpoint>;
    let rows: [(&str, Handed); 3] = [
        ("the warm source's checkpoint", Some),
        ("another slot", |named| {
            let slot = named.slot + 1;
            Some(NamedCheckpoint { slot, ..named })
        }),
        ("no value", |_| None),
    ];
    for (row, handed) in rows {
        let (world, link, gate) = (World::warm(true), Link::default(), HostGate::qualified());
        let (disk, control) = world.driver();
        let (arena, steps) = (arena_with(16, 9), Ticking::default());
        let mut status = RecoveryStatus::NO_ATTEMPT;
        let marks = (&mut status, 0);
        let recovered = (Role::Restart, &world.store, disk, &arena, &steps);
        let (role, store, disk, arena, steps) = recovered;
        let recovery = recovered_on(role, store, disk, arena, steps, Box::new(ZeroClock), marks);
        let Recovery::Tenure(tenure) = recovery else {
            panic!("the restart acquired no tenure");
        };
        let given = tenure.warm().map(WarmSource::named);
        let named = given.expect("the restart's record names a checkpoint");
        let handed = handed(named);
        let (volume, wire) = (storage(1), Wire::new());
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let mut ticks = turns(&control);
        let handover = crate::host::serve::tests::unread(&link);
        let mut client = Client::open(world.store.clone(), MemLog::default()).unwrap();
        let asked = || world.store.0.borrow().asked();
        let (settled, record, at) = inline(|| {
            let (attached, ended) = (attachment(&volume), endpoint(&wire, &receive));
            let brought = bring_up(
                (&gate, &Source::INITIAL),
                *tenure,
                attached,
                ended,
                &mut budget,
                None,
                &mut ticks,
                handover,
            );
            let Err(unbrought) = brought else {
                panic!("the damaged suffix loaded");
            };
            let record = shard_now(&world.store);
            let at = asked();
            let handing = (&link.status, NonZeroU32::MIN);
            let bounded = (&mut ticks, u64::MAX);
            let settled = settle(
                &gate,
                unbrought,
                &mut client,
                handed,
                &mut status,
                handing,
                bounded,
            );
            (settled, record, at)
        });
        assert!(
            matches!(settled.exit, Exit::Held { .. }),
            "{:?}",
            settled.exit
        );
        assert!(settled.unpublished.is_none(), "{row}");
        let (asked, after) = (asked(), shard_now(&world.store));
        let handed_over = link.status.take().is_some();
        // The refusal and the cause of the load over the damaged suffix block, which a committed clear records.
        let damaged = crate::failover::report::FellBack {
            refusal: LoadRefusal::StaleWrite,
            cause: LoadCause::Saved,
        };
        if handed == given {
            assert!(
                matches!(settled.fallback, Fell::Back(Fallback::Dropped(_))),
                "settle falls back ahead of the teardown that closes the owner, and a fallback behind that close holds: {:?}",
                settled.fallback
            );
            assert_eq!((asked, after.checkpoint), (at + 1, None), "one clear");
            assert_eq!(status.fallen_back(), Some(damaged), "the clear's record");
            assert!(!handed_over, "a committed clear hands no status over");
        } else {
            let refused = Fallback::Refused(StoreError::Stale(Stale::Target));
            assert_eq!(settled.fallback, Fell::Back(refused), "{row}");
            assert_eq!(asked, at, "{row}: the store received no request");
            assert_eq!(after, record, "{row}: the record as it stood");
            assert_eq!(status.fallen_back(), None, "{row}: no cold fallback");
            assert!(handed_over, "{row}: the held final status reaches the cell");
        }
    }
}

/// The inputs of the builders `mask` names, in the order capture policy, roll cap, request intake and status
/// link.
fn builder(mask: [bool; 4]) -> Serving {
    let capture = CaptureConfig {
        n_max: 1 << 12,
        slot_bound: 1 << 12,
        byte_trigger: u64::MAX,
        time_ceiling_ns: 1 << 40,
        paced_unit_ns: 100_000,
        fast_unit_ns: 100_000,
        decision_ns: 1,
        max_removals_per_second: 1,
        q_cap: 1 << 12,
        extent_words: 1 << 12,
    };
    let cap = Deadline::new(1 << 50).unwrap();
    let composed = (mask[1] || mask[2]).then(|| {
        let composition = crate::storage::next_start_fixture::Composition::fixture((4, 9), 1 << 25);
        Box::new(Fixed(composition)) as Box<dyn crate::host::duties::Composes>
    });
    Serving {
        capture: mask[0].then(|| (capture, EngineBudget::unlimited(), ONE_UNIT)),
        roll: mask[1].then_some((cap, 0)),
        requests: mask[2].then(|| (RequestKey::derive(&[0x42; 32]), cap)),
        status_us: mask[3].then_some(STATUS_US),
        next_start: composed,
        ..linked()
    }
}

/// The inputs of the capture builder alone.
/// A pass of one unit a command and one unit's entries a walk turn.
const ONE_UNIT: PassShape = PassShape {
    run_units: 1,
    walk_slots: crate::failover::records::UNIT_ENTRIES as u32,
    defer_blocks: 0,
    spread_unit_ns: 0,
};

fn capturing() -> Serving {
    builder([true, false, false, false])
}

/// The rule of FOUR-BUILDERS over `build`, which builds a tenure's duties from its serving inputs: for each of
/// the sixteen sets of builders' inputs, none and all four among them, the duties hold exactly the builders whose
/// inputs the caller gave.
fn four_builders(build: impl Fn(Serving) -> [bool; 4]) -> Result<(), &'static str> {
    const MISSING: [&str; 4] = [
        "the duties lack the capture policy",
        "the duties lack the roll cap",
        "the duties lack the request intake",
        "the duties lack the status link",
    ];
    for bits in 0..16_u8 {
        let mask = [0, 1, 2, 3].map(|which| bits >> which & 1 == 1);
        let built = build(builder(mask));
        for (which, missing) in MISSING.into_iter().enumerate() {
            if mask[which] && !built[which] {
                return Err(missing);
            }
        }
        if built != mask {
            return Err("the duties hold a builder whose inputs the caller did not give");
        }
    }
    Ok(())
}

/// `now_us` supplies the turn-clock reading at duty construction.
fn build_at<R>(
    serving: Serving,
    budget: &mut EngineBudget,
    now_us: u64,
    read: impl FnOnce(&Duties<'_, Shared, MemLog, TestPlatform>) -> R,
) -> Result<R, Exit> {
    build_on(storage(1), serving, (budget, now_us), read)
}

fn build_on<R>(
    volume: crate::storage::Storage<TestPlatform>,
    serving: Serving,
    budgeted: (&mut EngineBudget, u64),
    read: impl FnOnce(&Duties<'_, Shared, MemLog, TestPlatform>) -> R,
) -> Result<R, Exit> {
    build_under(&HostGate::qualified(), volume, serving, budgeted, read)
}

fn build_under<R>(
    gate: &HostGate,
    volume: crate::storage::Storage<TestPlatform>,
    serving: Serving,
    (budget, now_us): (&mut EngineBudget, u64),
    read: impl FnOnce(&Duties<'_, Shared, MemLog, TestPlatform>) -> R,
) -> Result<R, Exit> {
    let (store, link) = (Shared::new(), Link::default());
    let client = Client::open(store, MemLog::default()).unwrap();
    let records = Records {
        holder: *inputs().holder(),
        instance: &|_| None,
    };
    let gates = (gate, StandbyGate::qualified());
    let linking = (&link, run(2), RecoveryStatus::NO_ATTEMPT, None);
    let (mut started, mut built) = (Some(Lane::inline(client, &volume)), None);
    let building = (&mut started, &mut built);
    let charged = (budget, Cut::new(), now_us);
    dutied(gates, building, records, serving, linking, charged)?;
    Ok(read(built.as_ref().expect("the build left its duties")))
}

fn build(serving: Serving, budget: &mut EngineBudget) -> Result<[bool; 4], Exit> {
    build_at(serving, budget, 0, |duties| duties.builders())
}

/// [`build`] over an engine budget with no limit.
fn built(serving: Serving) -> [bool; 4] {
    build(serving, &mut EngineBudget::unlimited()).expect("the duties build")
}

/// The capture policy's side list is charged to the engine budget the caller gave, which no other builder
/// charges, and a budget that cannot hold it refuses the duties.
#[test]
fn the_capture_policy_s_side_list_is_charged_to_the_engine_budget() {
    let mut engine = EngineBudget::new(1 << 26);
    assert!(build(capturing(), &mut engine).is_ok());
    assert!(engine.used() > 0, "the policy's side list");
    let mut unused = EngineBudget::new(1 << 26);
    assert!(build(linked(), &mut unused).is_ok());
    assert_eq!(unused.used(), 0, "no other builder charges the engine");
    let refused = build(capturing(), &mut EngineBudget::new(0));
    assert!(
        matches!(&refused, Err(Exit::Fault(text)) if text.starts_with("capture ")),
        "{refused:?}"
    );
}

#[test]
fn a_refused_capture_policy_leaves_the_engine_budget_at_its_old_figure() {
    use crate::storage::warm_sim::sequence_storage;
    const HELD: usize = 4096;
    let (config, headroom, _) = capturing().capture.expect("the capture builder's inputs");
    let under_floor = CaptureConfig {
        q_cap: config.q_cap - 1,
        ..config
    };
    let cases = [
        ("SideList", storage(1), (under_floor, headroom)),
        ("SequenceArena", sequence_storage(), (config, headroom)),
        ("Budget", storage(1), (config, EngineBudget::new(0))),
    ];
    for (cause, volume, (config, headroom)) in cases {
        let mut engine = EngineBudget::new(1 << 26);
        engine.charge(HELD).expect("the budget holds the charge");
        let serving = Serving {
            capture: Some((config, headroom, ONE_UNIT)),
            ..linked()
        };
        let refused = build_on(volume, serving, (&mut engine, 0), |_| ());
        assert_eq!(refused, Err(Exit::Fault(format!("capture {cause}"))));
        assert_eq!(engine.used(), HELD, "{cause}");
    }
    let mut alone = EngineBudget::unlimited();
    crate::storage::CapturePolicy::new(config, 0, &mut alone).expect("the policy's charge");
    let charge = alone.used();
    assert!(charge > 0, "the policy charges its side list");
    let mut engine = EngineBudget::new(HELD + charge);
    engine.charge(HELD).expect("the budget holds the charge");
    assert!(build(capturing(), &mut engine).is_ok());
    assert_eq!(
        (engine.used(), engine.limit()),
        (HELD + charge, HELD + charge)
    );
    let mut short = EngineBudget::new(HELD + charge - 1);
    short.charge(HELD).expect("the budget holds the charge");
    let refused = build(capturing(), &mut short);
    assert!(
        matches!(&refused, Err(Exit::Fault(text)) if text.starts_with("capture Memory(")),
        "{refused:?}"
    );
    assert_eq!((short.used(), short.limit()), (HELD, HELD + charge - 1));
}

/// The capture policy's time ceiling starts at the turn-clock reading the duties were built at, converted from
/// the clock's microseconds to the policy's nanoseconds.
#[test]
fn the_capture_policy_s_time_ceiling_starts_at_the_reading_the_duties_were_built_at() {
    let (built_us, ceiling_us) = (5_000_u64, 3_000_u64);
    let (config, headroom, _) = capturing().capture.expect("the capture builder's inputs");
    let config = CaptureConfig {
        time_ceiling_ns: ceiling_us * 1_000,
        ..config
    };
    let serving = Serving {
        capture: Some((config, headroom, ONE_UNIT)),
        ..linked()
    };
    let due = build_at(
        serving,
        &mut EngineBudget::unlimited(),
        built_us,
        |duties| {
            [built_us + ceiling_us - 1, built_us + ceiling_us].map(|now| duties.capture_due(now))
        },
    );
    assert_eq!(due, Ok([Some(false), Some(true)]));
}

/// FOUR-BUILDERS: the duties take each builder exactly where the caller gave its inputs.
#[test]
fn the_duties_hold_each_of_the_four_builders_whose_inputs_the_caller_gave() {
    assert_eq!(four_builders(built), Ok(()));
    assert_eq!(built(linked()), [false, false, false, true]);
}

struct Fixed(crate::storage::next_start_fixture::Composition);

impl crate::host::duties::Composes for Fixed {
    fn next_start(&mut self) -> crate::storage::NextStart<'_> {
        self.0.start()
    }
}

#[test]
fn the_duties_take_the_next_start_s_composition_only_where_the_caller_gave_one() {
    let composes = |serving: Serving| {
        build_at(serving, &mut EngineBudget::unlimited(), 0, |duties| {
            duties.composes()
        })
    };
    let composition = crate::storage::next_start_fixture::Composition::fixture((4, 9), 1 << 25);
    let given = Serving {
        next_start: Some(Box::new(Fixed(composition))),
        ..linked()
    };
    assert_eq!(composes(given), Ok(true));
    assert_eq!(composes(linked()), Ok(false));
    assert_eq!(composes(builder([true; 4])), Ok(true));
}

#[test]
fn the_duties_take_the_roll_cap_s_least_period_as_the_caller_gave_it() {
    let least = |serving: Serving| {
        build_at(serving, &mut EngineBudget::unlimited(), 0, |duties| {
            duties.roll_least_us()
        })
    };
    let cap = crate::failover::planned::Deadline::new(1 << 40).expect("a roll cap above zero");
    for least_us in [0, 50_000_000, u64::MAX] {
        let given = Serving {
            roll: Some((cap, least_us)),
            ..linked()
        };
        assert_eq!(least(given), Ok(Some(least_us)));
    }
    assert_eq!(least(linked()), Ok(None));
    let spaced = |serving: Serving| {
        build_at(serving, &mut EngineBudget::unlimited(), 0, |duties| {
            duties.roll_spaced()
        })
    };
    for bit in [false, true] {
        let given = Serving {
            roll: Some((cap, 50_000_000)),
            spaced: bit,
            ..linked()
        };
        assert_eq!(spaced(given), Ok(bit));
    }
    let uncapped = Serving {
        spaced: true,
        ..linked()
    };
    assert_eq!(spaced(uncapped), Ok(false));
}

#[test]
fn the_duties_keep_whether_their_host_gate_requires_the_granted_shape() {
    let shaped = |gate: &HostGate| {
        let budget = &mut EngineBudget::unlimited();
        build_under(gate, storage(1), linked(), (budget, 0), |duties| {
            duties.shaped()
        })
    };
    assert_eq!(shaped(&HostGate::serving()), Ok(true));
    assert_eq!(shaped(&HostGate::qualified()), Ok(false));
}

#[test]
fn a_request_intake_with_no_composition_of_the_next_start_is_refused_from_the_serving_inputs() {
    let judged = |serving: &Serving| {
        let unlimited = EngineBudget::unlimited();
        unserved(
            serving,
            (&inputs().bounds(), None),
            unlimited,
            (false, true),
        )
    };
    for mask in [[false, false, true, false], [true; 4]] {
        let uncomposed = Serving {
            next_start: None,
            ..builder(mask)
        };
        let fault = Exit::Fault(UNCOMPOSED.to_owned());
        assert_eq!(judged(&uncomposed), Err(fault), "{mask:?}");
        assert!(judged(&builder(mask)).is_ok(), "{mask:?}");
    }
    for mask in [[true, false, false, true], [true, true, false, true]] {
        let unplanned = Serving {
            next_start: None,
            ..builder(mask)
        };
        assert!(judged(&unplanned).is_ok(), "{mask:?}");
        let composes = build_at(unplanned, &mut EngineBudget::unlimited(), 0, |duties| {
            (duties.builders()[1], duties.composes())
        });
        assert_eq!(composes, Ok((mask[1], false)), "{mask:?}");
    }
}

/// Control of [`four_builders`]: duties built with the roll cap dropped fail the rule on the roll cap's row.
#[test]
fn control_duties_built_with_the_roll_cap_dropped_fail_the_four_builders_rule() {
    let dropped = |serving: Serving| {
        built(Serving {
            roll: None,
            ..serving
        })
    };
    assert_eq!(four_builders(dropped), Err("the duties lack the roll cap"));
}

/// The first word of a refused open's cause, the text ahead of its first space.
fn first_word(open: &Opening) -> String {
    let Opening::Refused(cause) = open else {
        panic!("the open ended {open:?}");
    };
    let text = cause.to_string();
    text.split(' ').next().unwrap_or_default().to_owned()
}

/// A restart its sequence refuses ahead of the attach is a refused open whose first word is the sequence's check
/// with its module. Nobody holds the reservation here, so the restart refuses `Unheld` before its bump and parks.
#[test]
fn a_refused_restart_is_a_refused_open_whose_first_word_is_the_restart_s_check() {
    let (world, link) = (unheld(), Link::default());
    let ran = incarnation(&world, &link, Drive::plain());
    let ending = ran.ending.expect("a restart role runs its sequence");
    let check = restart::Check::Unheld;
    assert_eq!(ending.exit, Exit::Refused(Refusal::Restart(check.clone())));
    assert_eq!(ending.open, Opening::Refused(Cause::Restart(check)));
    assert_eq!(first_word(&ending.open), "restart::Check::Unheld");
    assert_eq!(ran.opened, Some(ending.open));
    let mut recorded = RecoveryStatus::NO_ATTEMPT;
    recorded.start(RecoveryKind::Restart, 0);
    recorded.refuse(ending.refusal.expect("the restart's own refusal"));
    let (class, status) = (recorded.recovery(0), ran.status.recovery(0));
    assert_eq!(
        (class.check, class.next, class.store),
        (status.check, status.next, status.store),
        "the result's refusal is the class the volume's recovery status recorded"
    );
    assert!(status.check.is_some(), "{status:?}");
    assert_eq!(shard_now(&world.store).attempts, 4, "no bump");
    assert_eq!(
        (&ran.events[..], ending.left),
        (&["told", "stop", "park", "park"][..], Some(Exit::Stopped)),
        "the stop takes the fencer's driver ahead of the park, which ends at the stop flag"
    );
    let last = link.status.take().expect("the parked status");
    assert_eq!(
        (last.phase, last.ended),
        (Phase::Parked, Some(Label::Refused))
    );
}

/// A restart that ends with a request to retire ahead of its tenure served no tenure, and its park publishes
/// nothing behind its `Starting` status: the retirement park that publishes is a fresh acquisition's and a short
/// bring-up's. A registrant no record names stands in the reservation here, so the restart refuses behind its
/// first report, with the request and no bump; the stop takes the fencer's driver, and the park waits in the
/// restart role until its stop request.
#[test]
fn a_restart_s_request_to_retire_ahead_of_its_tenure_publishes_nothing_behind_starting() {
    let (mut world, link) = (World::warm(false), Link::default());
    let unrecorded = vec![registrant(own(), 1, true), registrant(foreign(), 2, false)];
    world.registry = shared_table(unrecorded);
    let ran = incarnation(&world, &link, Drive::plain());
    assert_eq!(
        open_lines(&ran),
        [
            "open volume=vol-0123456789abcdef0 incarnation=3 refused restart::Check::NotHolding \
          refusal=ForeignRegistrant"
        ],
        "the open line keeps the check's field behind its code"
    );
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(matches!(ending.exit, Exit::Retire(_)), "{:?}", ending.exit);
    assert_eq!(first_word(&ending.open), "restart::Check::NotHolding");
    assert_eq!(shard_now(&world.store).attempts, 4, "no bump");
    assert_eq!(ran.custody, Some(Handed::Driver));
    assert_eq!(
        (&ran.events[..], ending.left),
        (&["told", "stop", "park", "park"][..], Some(Exit::Stopped))
    );
    let last = link.status.take().expect("the Starting status");
    assert_eq!((last.phase, last.ended), (Phase::Starting, None));
    assert!(ending.unpublished.is_none());
}

/// An attach error that names no driver condition reaches the result as the refused open's cause with its exact
/// text, where the restart's own check names only the ready step that failed behind it. The restart holds before
/// its bump, through an exit that does not park, and the caller's stop runs once with the custody that says the
/// connect ran and refused: the connect may have kept a controller, which the stop alone can settle or prove.
#[test]
fn a_refused_driver_attach_is_a_refused_open_whose_first_word_is_the_attach_error() {
    let (world, link) = (World::warm(false), Link::default());
    let drive = Drive {
        refused: Some(SpdkAttachError::Connect),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(ending.exit, Exit::Held { recovery } if recovery.attempts == 4),
        "{:?}",
        ending.exit
    );
    let cause = Cause::Open(OpenReason::Driver(SpdkAttachError::Connect));
    assert_eq!(ending.open, Opening::Refused(cause));
    assert_eq!(first_word(&ending.open), "SpdkAttachError::Connect");
    assert_eq!(shard_now(&world.store).attempts, 4, "no bump");
    assert_eq!(
        (&ran.events[..], ending.stopped, ending.left),
        (&["told", "stop"][..], Stopped::Custody(Ok(())), None),
        "one stop behind the refused connect, and no park"
    );
    assert_eq!(ran.custody, Some(Handed::Refused));
}

/// A refused volume attach reaches the result as the refused open's cause with its exact text, beside the fault
/// its bring-up ended with. The storage is closed, so the attach refuses `Closed` and hands the driver back.
#[test]
fn a_refused_volume_attach_is_a_refused_open_that_keeps_the_attach_error() {
    let (world, link) = (World::warm(false), Link::default());
    let drive = Drive {
        closed: true,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let fault = "volume attach: Closed".to_owned();
    assert_eq!(ending.exit, Exit::Fault(fault));
    let cause = Cause::Open(OpenReason::Attach(AttachError::Closed));
    assert_eq!(ending.open, Opening::Refused(cause));
    assert_eq!(first_word(&ending.open), "AttachError::Closed");
    assert_eq!(ending.fallback, Some(Fell::Back(Fallback::Kept)));
    assert_eq!(
        (&ran.events[..], ending.stopped),
        (&["short", "told", "stop"][..], Stopped::Custody(Ok(())))
    );
}

/// A refused volume attach leaves the tenure's unused authority with the start-up, which drops it inside an
/// unwind boundary behind the refusal. The storage is closed, so the attach refuses `Closed` ahead of its claim.
/// Under a serving clock that drops in quiet and under one whose drop unwinds, no unwind leaves `incarnate`, the
/// clock drops once while its thread is not panicking, the attach's typed error is the cause the refused open
/// holds, and the caller's stop runs once with the driver. The drop that unwinds is the exit, `Rerun(Unwound)`,
/// where the quiet drop leaves the attach's fault. Where the attach drops the authority in its own frame, the
/// unwind of that drop leaves through `incarnate`; where the start-up writes its fault over the cause, the
/// refused open loses the typed error.
#[test]
fn a_refused_volume_attach_keeps_its_typed_cause_and_its_stop_where_the_unused_authority_s_drop_unwinds()
 {
    for unwinds in [false, true] {
        let (world, link) = (World::warm(false), Link::default());
        let watch = Watch::default();
        let clock = Box::new(WatchedClock {
            watch: Rc::clone(&watch),
            unwinds,
        });
        let drive = Drive {
            closed: true,
            clock,
            ..Drive::plain()
        };
        let run = std::panic::AssertUnwindSafe(|| incarnation(&world, &link, drive));
        let ran = std::panic::catch_unwind(run).unwrap_or_else(|payload| {
            panic!(
                "{unwinds}: an unwind left `incarnate` with {:?} behind the drops {:?}",
                payload.downcast_ref::<&str>(),
                watch.borrow()
            )
        });
        let ending = ran.ending.expect("a restart role runs its sequence");
        let exit = match unwinds {
            true => Exit::Rerun(Rerun::Unwound),
            false => Exit::Fault("volume attach: Closed".to_owned()),
        };
        assert_eq!(ending.exit, exit, "{unwinds}");
        let cause = Cause::Open(OpenReason::Attach(AttachError::Closed));
        assert_eq!(
            ending.open,
            Opening::Refused(cause),
            "{unwinds}: the refused open holds the typed cause"
        );
        assert_eq!(
            *watch.borrow(),
            [("clock", false)],
            "{unwinds}: the authority dropped once, outside an unwind"
        );
        assert_eq!(
            (ending.stopped, ran.custody),
            (Stopped::Custody(Ok(())), Some(Handed::Driver)),
            "{unwinds}: the stop ran with the driver"
        );
        let stops = ran.events.iter().filter(|event| **event == "stop").count();
        assert_eq!(stops, 1, "{unwinds}: {:?}", ran.events);
    }
}

/// The whole lines of the open line's tag among the bytes an incarnation's open writer took, without their
/// line feeds. A line of another tag on the same writer is no open line, whatever bytes it holds, and neither
/// is a part that stands without its line feed: neither fails the read. A whole line of the tag is text, as
/// [`one_line`] holds each call of the driver to, and one that is not fails the read.
fn open_lines(ran: &Ran) -> Vec<&str> {
    let whole = ran.opens.split_inclusive(|byte| *byte == b'\n');
    let lines = whole.filter_map(|line| line.strip_suffix(b"\n"));
    let opens = lines.filter(|line| line.starts_with(OPEN.as_bytes()));
    let texts = opens.map(|line| std::str::from_utf8(line).expect("an open line is text"));
    texts.collect()
}

/// The rule of ONE-LINE over what an incarnation offered its open writer, whatever the writer took. Each
/// `write` call carries one whole line: text, then its one line feed, so a call whose bytes are no text fails
/// as a call with no line feed does. The calls of the open line's tag are one for an incarnation that ended,
/// whose open was accepted or refused; a line of another
/// tag is no open. The caller's reports are as many as those calls. The driver calls no flush. The open's offer stands directly ahead of
/// the caller's report in the incarnation's trace, which holds the lane's start, each reading of the turn
/// clock and each call of the record writer and of the sink beside the calls of the caller's closures, so a
/// call of either writer between the offer and the report fails as a second call of the open writer there
/// does. And its line is the line of the open the result carries, which is the open the caller was told of:
/// the rule states that line itself ([`stated`]) and takes none of it from the driver's formatter. The calls of
/// the registrant line's tag are one for an accepted open that carries its registrants, the call directly
/// ahead of the open's and at the open's place in the trace, with the line the rule states
/// ([`registrant_stated`]), and none for a refused open; an accepted open of this harness that carries no
/// registrants fails the rule, since each comes from a fencer's sequence.
fn one_line(ran: &Ran) -> Result<(), &'static str> {
    let whole = |offer: &Offer| {
        let feeds = offer.bytes.iter().filter(|byte| **byte == b'\n').count();
        let text = std::str::from_utf8(&offer.bytes).is_ok();
        text && feeds == 1 && offer.bytes.len() > 1 && offer.bytes.ends_with(b"\n")
    };
    if !ran.offered.iter().all(whole) {
        return Err("a write call carried another text than one whole line");
    }
    let opens: Vec<&Offer> = ran.offered.iter().filter(|offer| offer.opens()).collect();
    let ends = usize::from(ran.ending.is_some());
    if opens.len() != ends {
        return Err("an open wrote another count of open lines than one");
    }
    let told = ran.order.iter().filter(|entry| **entry == "told");
    if told.count() != ends || ran.opened.iter().count() != ends {
        return Err("the caller was told of another count of opens than the run's result holds");
    }
    if ran.flushes != 0 {
        return Err("the open writer was flushed");
    }
    let copied = |taken: &Vec<u8>| {
        let mut lines = taken.split_inclusive(|byte| *byte == b'\n');
        lines.any(|line| line.starts_with(OPEN.as_bytes()))
    };
    if copied(&ran.lines.0) || copied(&ran.lines.1) {
        return Err("an open line stands in the record writer or in the sink");
    }
    let (Some(ending), [open]) = (&ran.ending, &opens[..]) else {
        return Ok(());
    };
    // No other call stands between the open's call and the report: none behind it at its place in the trace.
    let mut behind = ran
        .offered
        .iter()
        .skip_while(|offer| !offer.opens())
        .skip(1);
    if ran.order.get(open.at) != Some(&"told") || behind.any(|offer| offer.at == open.at) {
        return Err("an open line was offered at another point than the caller's report");
    }
    let line = stated(ran.volume, ran.numbered, &ending.open);
    if open.bytes != line.as_bytes() || ran.opened.as_ref() != Some(&ending.open) {
        return Err("an open line names another open than the result and the caller's report");
    }
    // The calls of the registrant line's tag are the one line of an accepted open that carries its
    // registrants, stated here, in the call directly ahead of the open's call, and none for any other open.
    let tagged = |offer: &&Offer| offer.bytes.starts_with(REGISTRANT.as_bytes());
    let registrants: Vec<&Offer> = ran.offered.iter().filter(tagged).collect();
    let place = ran.offered.iter().position(Offer::opens);
    let ahead = place.and_then(|place| ran.offered[..place].last());
    let expected = registrant_stated(ran.volume, ran.numbered, &ending.open);
    // Each accepted open of this harness comes from a fencer's sequence, which gives its registrants: an
    // accepted open that carries none is owed a line it cannot print. The registrant's call shares the
    // open's place in the trace, so no entry of the trace stands between the two.
    let accepted = !matches!(ending.open, Opening::Refused(_));
    let stands = match (&registrants[..], &expected) {
        ([], None) => !accepted,
        ([one], Some(line)) => {
            one.bytes == line.as_bytes() && ahead == Some(*one) && one.at == open.at
        }
        _ => false,
    };
    match stands {
        true => Ok(()),
        false => Err(
            "an open's registrant line does not stand once, directly ahead of an accepted open's line",
        ),
    }
}

/// The registrant line of an accepted open that carries its registrants, with its line feed, stated here from
/// the form [`Composition::opens`] documents and apart from the formatter the driver prints with: the tag, the
/// volume and the incarnation, then the three digests by their names, each in 64 lowercase hexadecimal digits
/// or `none`. A refused open, and an accepted one whose tenure no fencer's sequence built, has no such line.
fn registrant_stated(volume: VolumeId, incarnation: Incarnation, open: &Opening) -> Option<String> {
    let (Opening::Warm(_, _, registrants)
    | Opening::Cold(_, _, registrants)
    | Opening::Fresh(_, _, registrants)) = open
    else {
        return None;
    };
    let registrants = (*registrants)?;
    let digits = |digest: Option<[u8; 32]>| match digest {
        Some(digest) => digest.iter().map(|byte| format!("{byte:02x}")).collect(),
        None => "none".to_owned(),
    };
    Some(format!(
        "registrant volume={} incarnation={} local={} own={} holder={}\n",
        volume.as_str(),
        incarnation.get(),
        digits(Some(registrants.local)),
        digits(registrants.own),
        digits(registrants.holder)
    ))
}

/// An open's line with its line feed, stated here from the form [`Composition::opens`] documents and apart from
/// the formatter the driver prints with: the volume and the incarnation the run was composed with, then
/// `opened`, the temperature and the tenure's `(g, a)`, or `refused` and the cause as it prints, with each line
/// feed and carriage return of the cause's text written as a space. A line that the driver's formatter prints
/// otherwise differs from this one, so [`one_line`] fails on it.
fn stated(volume: VolumeId, incarnation: Incarnation, open: &Opening) -> String {
    let (volume, incarnation) = (volume.as_str(), incarnation.get());
    let head = format!("open volume={volume} incarnation={incarnation}");
    let (temperature, g, a) = match open {
        Opening::Warm(g, a, _) => ("warm", g, a),
        Opening::Cold(g, a, _) => ("cold", g, a),
        Opening::Fresh(g, a, _) => ("fresh", g, a),
        Opening::Refused(cause) => {
            let cause = cause.to_string().replace(['\n', '\r'], " ");
            return format!("{head} refused {cause}\n");
        }
    };
    format!(
        "{head} opened {temperature} tenure={}.{}\n",
        g.get(),
        a.get()
    )
}

/// The warm volume with nobody holding the reservation, so its restart refuses `Unheld`.
fn unheld() -> World {
    let mut world = World::warm(false);
    let registrants = vec![registrant(own(), 1, false), registrant(c_pair(), 2, false)];
    world.registry = shared_table(registrants);
    world
}

fn ended_attach() -> World {
    let world = World::warm(false);
    let holder = *inputs().holder();
    let key = Key::Volume(holder.volume);
    crate::host::duties::tests::rewrite::<VolumeRecord>(&world.store, key, |mut held| {
        let seq = held.live(holder.host).expect("the owner's live attach");
        let entry = held.events.iter_mut().find(|event| event.seq == seq);
        entry.expect("the live attach's entry").kind = crate::failover::records::EventKind::Ended;
        held
    });
    world
}

/// The warm volume behind an incarnation that cleared its record's checkpoint, so its next restart opens cold.
fn cold() -> World {
    let world = World::warm(true);
    let _cleared = incarnation(&world, &Link::default(), Drive::plain());
    world
}

/// The open line of a refused restart, word for word: its cause's first word is the restart's check with its
/// module.
#[test]
fn the_open_line_of_a_refused_restart_is_exact() {
    let ran = incarnation(&unheld(), &Link::default(), Drive::plain());
    assert_eq!(
        open_lines(&ran),
        ["open volume=vol-0123456789abcdef0 incarnation=3 refused restart::Check::Unheld"]
    );
}

/// The open line of a connect that returned an attach error which names no driver condition, word for word.
#[test]
fn the_open_line_of_an_attach_error_that_names_no_driver_condition_is_exact() {
    let drive = Drive {
        refused: Some(SpdkAttachError::Connect),
        ..Drive::plain()
    };
    let ran = incarnation(&World::warm(false), &Link::default(), drive);
    assert_eq!(
        open_lines(&ran),
        ["open volume=vol-0123456789abcdef0 incarnation=3 refused SpdkAttachError::Connect"]
    );
}

/// The open line of a refused volume attach, word for word: the storage is closed, so the attach refuses
/// `Closed`.
#[test]
fn the_open_line_of_a_refused_volume_attach_is_exact() {
    let drive = Drive {
        closed: true,
        ..Drive::plain()
    };
    let ran = incarnation(&World::warm(false), &Link::default(), drive);
    assert_eq!(
        open_lines(&ran),
        ["open volume=vol-0123456789abcdef0 incarnation=3 refused AttachError::Closed"]
    );
}

/// The open line of an accepted cold open, word for word: the restart over a record that names no checkpoint
/// serves at generation 3 and the activated epoch of attempt 6.
#[test]
fn the_open_line_of_an_accepted_cold_open_is_exact() {
    let ran = incarnation(&cold(), &Link::default(), Drive::plain());
    let ending = ran
        .ending
        .as_ref()
        .expect("a restart role runs its sequence");
    assert!(
        matches!(ending.open, Opening::Cold(..)),
        "{:?}",
        ending.open
    );
    assert_eq!(
        open_lines(&ran),
        ["open volume=vol-0123456789abcdef0 incarnation=3 opened cold tenure=3.12"]
    );
}

/// A warm and a fresh open print their temperature and their tenure the same way.
#[test]
fn the_open_lines_of_a_warm_and_a_fresh_open_are_exact() {
    let ran = incarnation(&World::warm(false), &Link::default(), Drive::plain());
    assert_eq!(
        open_lines(&ran),
        ["open volume=vol-0123456789abcdef0 incarnation=3 opened warm tenure=3.10"]
    );
    let ran = incarnation(&World::fresh(), &Link::default(), Drive::plain());
    assert_eq!(
        open_lines(&ran),
        ["open volume=vol-0123456789abcdef0 incarnation=3 opened fresh tenure=3.2"]
    );
}

/// The pair the line prints is the tenure's session pair: the generation and the activated epoch the tenure's
/// session is derived from, which the result's opening carries, and not the attempt counter. The restart bumps
/// the record to attempt 5, so the session's epoch is 10 and a line that printed the counter would read 3.5.
#[test]
fn the_open_line_s_pair_is_the_generation_and_the_activated_epoch_of_the_tenure_s_session() {
    let world = World::warm(false);
    let ran = incarnation(&world, &Link::default(), Drive::plain());
    let ending = ran.ending.as_ref().expect("a restart role runs");
    let Opening::Warm(generation, epoch, _) = ending.open else {
        panic!("the open ended {:?}", ending.open);
    };
    let record = shard_now(&world.store);
    assert_eq!(
        (generation, epoch.get()),
        (record.generation, 2 * record.attempts),
        "the session pair: the record's generation and the activated epoch of its attempt"
    );
    let lines = open_lines(&ran);
    let (_, pair) = lines[0].rsplit_once("tenure=").expect("an accepted open");
    assert_eq!(pair, format!("{}.{}", generation.get(), epoch.get()));
    assert_ne!(pair, format!("{}.{}", generation.get(), record.attempts));
}

/// The line names the run's incarnation ahead of the tenure's generation and activated epoch. The fixtures'
/// incarnation and generation are both 3, so this line is built from three numbers that differ.
#[test]
fn the_open_line_prints_the_incarnation_the_generation_and_the_epoch_each_in_its_place() {
    let generation = ShardGeneration::new(5).expect("a generation");
    let epoch = ActivatedEpoch::new(4).expect("an even epoch");
    let open = Opening::Warm(generation, epoch, None);
    let line = OpenLine {
        volume: inputs().holder().volume,
        incarnation: crate::host::link::tests::incarnation(6),
        state: std::path::Path::new("/srv/state"),
        open: &open,
    };
    assert_eq!(
        line.to_string(),
        "open volume=vol-0123456789abcdef0 incarnation=7 opened warm tenure=5.4"
    );
}

#[test]
fn a_first_start_kept_from_its_local_record_prints_the_file_s_path_the_failed_step_and_the_cause() {
    use crate::failover::admission::{AdmissionError, IoCause, LocalEntry, LocalStep, Unwritten};
    use crate::failover::fresh::Check;
    let unwritten =
        |entry, step, cause| AdmissionError::DurableWrite(Unwritten { entry, step, cause });
    let full = IoCause::Os(libc::ENOSPC);
    let taken = IoCause::Kind(std::io::ErrorKind::AlreadyExists);
    let head =
        "open volume=vol-0123456789abcdef0 incarnation=3 refused fresh::Check::Persist error=";
    for (error, tail) in [
        (
            unwritten(LocalEntry::Authority, LocalStep::Sync, full),
            "DurableWrite(authority: sync: No space left on device (os error 28)) file=/srv/state/authority",
        ),
        (
            unwritten(LocalEntry::Staged, LocalStep::Write, taken),
            "DurableWrite(another entry at authority.tmp: write: entity already exists) file=/srv/state/authority.tmp",
        ),
        (AdmissionError::Retained, "Retained"),
    ] {
        let line = OpenLine {
            volume: inputs().holder().volume,
            incarnation: run(2).1,
            state: std::path::Path::new("/srv/state"),
            open: &Opening::Refused(Cause::Fresh(Check::Persist(error))),
        };
        assert_eq!(line.to_string(), format!("{head}{tail}"));
    }
}

/// The driver prints the incarnation of the run it was announced with, at its full width. This run's
/// incarnation is above `u32::MAX` and differs from its process id plus one, from the generation and from the
/// epoch, so a line that named another of them, or a narrowed number, reads otherwise.
#[test]
fn the_open_line_of_a_driven_open_names_its_run_s_incarnation_at_full_width() {
    let numbered = Incarnation::new(4_294_967_303).expect("an incarnation");
    let drive = Drive {
        run: (2, numbered),
        ..Drive::plain()
    };
    let ran = incarnation(&World::warm(false), &Link::default(), drive);
    assert_eq!(
        open_lines(&ran),
        ["open volume=vol-0123456789abcdef0 incarnation=4294967303 opened warm tenure=3.10"]
    );
}

/// Each open is offered exactly one open line, the accepted ones and the refused ones, directly ahead of the
/// one report its caller gets, and the line is the outcome that report and the result carry. The harness holds
/// every incarnation of this file to the same rule, but one whose case planted a second write of the line.
#[test]
fn each_open_writes_exactly_one_open_line() {
    let refused = Drive {
        refused: Some(SpdkAttachError::Connect),
        ..Drive::plain()
    };
    let closed = Drive {
        closed: true,
        ..Drive::plain()
    };
    let unstarted = Drive {
        start: Start::Fails,
        ..Drive::plain()
    };
    // Each row builds its world as its turn comes, so one world's media stands at a time.
    type Row<'d> = (&'static str, fn() -> World, Drive<'d>);
    let warm: fn() -> World = || World::warm(false);
    let rows: [Row<'_>; 8] = [
        ("warm", warm, Drive::plain()),
        ("cold", cold, Drive::plain()),
        ("fresh", World::fresh, Drive::plain()),
        ("a refused restart", unheld, Drive::plain()),
        ("a refused driver attach", warm, refused),
        ("a refused volume attach", warm, closed),
        ("a lane that does not start", warm, unstarted),
        ("a retired role", World::retired, Drive::plain()),
    ];
    for (row, world, drive) in rows {
        let ran = incarnation(&world(), &Link::default(), drive);
        assert_eq!(one_line(&ran), Ok(()), "{row}");
        assert!(ran.ending.is_some(), "{row}: the incarnation ended");
        let told = ran.events.iter().filter(|event| **event == "told");
        assert_eq!(told.count(), 1, "{row}");
    }
}

/// The one call of the open line's tag among what an incarnation offered its open writer, whatever calls of
/// another tag stand beside it.
fn open_call(ran: &mut Ran) -> &mut Offer {
    let mut tagged = ran.offered.iter_mut().filter(|offer| offer.opens());
    let open = tagged.next().expect("a call of the open's line");
    assert!(tagged.next().is_none(), "one call of the open's line");
    open
}

/// The one call of the open line's tag among what an open writer was offered, where the writer was offered
/// the open's line once: no second call of the tag, and no call for the rest of the line. A call for the rest
/// stands behind the open's call and carries a tail of the bytes the writer left of that call. A call ahead of
/// the open's call is none, whatever bytes it shares with the line; neither is a call that carries more than
/// the writer left, nor any call behind a line the writer took whole.
fn offered_once(offered: &[Offer]) -> Result<&Offer, &'static str> {
    let mut tagged = offered
        .iter()
        .enumerate()
        .filter(|(_, offer)| offer.opens());
    let (Some((place, open)), None) = (tagged.next(), tagged.next()) else {
        return Err("a writer was offered another count of calls of the open's line than one");
    };
    let left = &open.bytes[open.taken..];
    let rest = |offer: &Offer| !left.is_empty() && left.ends_with(&offer.bytes);
    match offered[place + 1..].iter().any(rest) {
        true => Err("a writer was offered a call for the rest of the open's line"),
        false => Ok(open),
    }
}

/// What a writer that refuses in the way `refusing` was offered and took of one open: one call of the open
/// line's tag, which carried the open's whole line, and no call for the rest of it ([`offered_once`]), whatever
/// whole lines of another tag the stream holds beside it. Of that call the writer took nothing, or for a part
/// taken the line but its last two bytes, which begin with the open line's tag and are no whole line; and an
/// error that unwinds as it drops was dropped once.
fn refused_once(ran: &Ran, refusing: Refusing) {
    let once = offered_once(&ran.offered);
    let open = once.unwrap_or_else(|refused| panic!("{refusing:?}: {refused}"));
    let part = match refusing {
        Refusing::Part => open.bytes.len() - 2,
        Refusing::Errs
        | Refusing::Interrupted
        | Refusing::Unwinds
        | Refusing::Sours
        | Refusing::Full
        | Refusing::Zero => 0,
    };
    assert_eq!(
        open.taken, part,
        "{refusing:?}: what the writer took of the open's call"
    );
    let others = ran.offered.iter().filter(|offer| !offer.opens());
    let mut took: Vec<u8> = others.flat_map(|offer| offer.bytes.clone()).collect();
    took.extend_from_slice(&open.bytes[..part]);
    assert_eq!(
        ran.opens, took,
        "{refusing:?}: the lines of another tag, whole, and the open's part"
    );
    assert_eq!(
        (
            open.bytes[..part].starts_with(OPEN.as_bytes()),
            open_lines(ran).len()
        ),
        (refusing == Refusing::Part, 0),
        "{refusing:?}: a part keeps the tag and counts as no open line"
    );
    assert_eq!(
        ran.soured,
        usize::from(refusing == Refusing::Sours),
        "{refusing:?}"
    );
}

/// A writer that refuses the open's line, by an error, by `Interrupted`, by an unwind, by taking a part of it,
/// by an error that unwinds as it drops, by `WouldBlock` or by taking no byte, is offered it once, in one
/// `write` call. The tenure runs its whole
/// course as it does over a writer that takes the line, and its caller is still told of the open; so does the
/// refused restart, to its stop and its park. The accepted open runs a second time over a stream that holds a
/// whole line of another tag ahead of the open's: the writer takes that line whole, it is no open, and the
/// open's line is still offered once. In each run the writer takes the open's registrant line, a line of
/// another tag that stands ahead of the open's, whole.
#[test]
fn a_writer_that_refuses_the_open_line_is_offered_it_once_and_the_tenure_serves() {
    let ways = [
        Refusing::Errs,
        Refusing::Interrupted,
        Refusing::Unwinds,
        Refusing::Part,
        Refusing::Sours,
        Refusing::Full,
        Refusing::Zero,
    ];
    for (refusing, beside) in ways.into_iter().flat_map(|way| [(way, false), (way, true)]) {
        let drive = Drive {
            opens_refuse: Some(refusing),
            beside,
            ..Drive::plain()
        };
        let world = World::warm(false);
        let ran = incarnation(&world, &Link::default(), drive);
        refused_once(&ran, refusing);
        let registrant = format!(
            "registrant volume=vol-0123456789abcdef0 incarnation=3 local={RESTART_PAIR} \
             own={RESTART_PAIR} holder={RESTART_PAIR}\n"
        );
        let others: Vec<&[u8]> = match beside {
            true => vec![BESIDE, registrant.as_bytes()],
            false => vec![registrant.as_bytes()],
        };
        let calls = ran.offered.iter().filter(|offer| !offer.opens());
        assert_eq!(
            calls.map(|offer| &offer.bytes[..]).collect::<Vec<_>>(),
            others,
            "{refusing:?}: the calls of another tag"
        );
        let ending = ran.ending.as_ref().expect("a restart role runs");
        let Opening::Warm(generation, epoch, _) = ending.open else {
            panic!("{refusing:?}: the open ended {:?}", ending.open);
        };
        assert_eq!(
            (generation, epoch.get()),
            (shard_now(&world.store).generation, 10),
            "{refusing:?}: the session pair of attempt 5"
        );
        drop(world);
        assert_eq!(ran.opened.as_ref(), Some(&ending.open), "{refusing:?}");
        assert_eq!(
            (&ran.events[..], &ending.exit, &ending.left),
            (&["told", "turn", "stop", "lane"][..], &Exit::Stopped, &None),
            "{refusing:?}"
        );
        assert_eq!(
            (&ending.stopped, ran.custody, ending.client.is_some()),
            (&Stopped::Custody(Ok(())), Some(Handed::Driver), true),
            "{refusing:?}: the stop takes the driver and the client returns"
        );
        if beside {
            continue;
        }
        let drive = Drive {
            opens_refuse: Some(refusing),
            ..Drive::plain()
        };
        let ran = incarnation(&unheld(), &Link::default(), drive);
        refused_once(&ran, refusing);
        let ending = ran.ending.as_ref().expect("a restart role runs");
        let check = restart::Check::Unheld;
        let refused = Opening::Refused(Cause::Restart(check.clone()));
        assert_eq!(
            (&ending.open, ran.opened.as_ref()),
            (&refused, Some(&refused)),
            "{refusing:?}"
        );
        assert_eq!(
            (&ending.exit, &ending.left),
            (
                &Exit::Refused(Refusal::Restart(check)),
                &Some(Exit::Stopped)
            ),
            "{refusing:?}"
        );
        assert_eq!(
            (&ran.events[..], &ending.stopped, ran.custody),
            (
                &["told", "stop", "park", "park"][..],
                &Stopped::Custody(Ok(())),
                Some(Handed::Driver)
            ),
            "{refusing:?}: the stop takes the fencer's driver ahead of the park, which ends at the stop flag"
        );
    }
}

/// Control of [`offered_once`], over the record of a run whose writer took the open's line but its last two
/// bytes. A whole line of another tag that equals those two bytes, ahead of the open's call, is no call for the
/// rest, and the check of a writer that refuses passes the record; neither is a call behind the open's call
/// that carries more than the writer left. A call behind the open's call for the bytes the writer left, for a
/// tail of them or for no byte fails the rule, at the caller's report and behind it, and a second call of the
/// tag fails the count. Behind a line the writer took whole, no call is one for the rest.
#[test]
fn control_a_call_for_the_rest_of_the_open_line_fails_the_rule_of_one_offer() {
    let rest = Some("a writer was offered a call for the rest of the open's line");
    let count = Some("a writer was offered another count of calls of the open's line than one");
    let drive = Drive {
        opens_refuse: Some(Refusing::Part),
        ..Drive::plain()
    };
    let mut ran = incarnation(&World::warm(false), &Link::default(), drive);
    let open = open_call(&mut ran).clone();
    let left = &open.bytes[open.taken..];
    assert_eq!(left, b"0\n", "what the writer left of a warm open's line");
    ran.offered.insert(0, Offer::whole(0, left));
    ran.opens = [left, &ran.opens[..]].concat();
    let ahead = "a whole line ahead of the open's call that equals a tail of the open's line";
    assert_eq!(offered_once(&ran.offered), Ok(&open), "{ahead}");
    refused_once(&ran, Refusing::Part);
    let far = ran.order.len();
    ran.offered.push(Offer::whole(far, b"10\n"));
    let more = "a call behind the open's call that carries more than the writer left";
    assert_eq!(offered_once(&ran.offered), Ok(&open), "{more}");
    ran.offered.pop();
    for (at, bytes) in [
        (open.at, left),
        (far, left),
        (far, &left[1..]),
        (far, &left[2..]),
    ] {
        ran.offered.push(Offer::whole(at, bytes));
        let once = offered_once(&ran.offered).err();
        assert_eq!(
            once, rest,
            "a call for {bytes:?} at entry {at} of the trace"
        );
        ran.offered.pop();
    }
    ran.offered.push(open.clone());
    let once = offered_once(&ran.offered).err();
    assert_eq!(once, count, "a second call of the open line's tag");
    ran.offered.pop();
    open_call(&mut ran).taken = open.bytes.len();
    ran.offered.push(Offer::whole(far, left));
    let whole = "a call behind a line the writer took whole";
    assert_eq!(offered_once(&ran.offered).err(), None, "{whole}");
}

/// A fault whose text holds a line feed or a carriage return is still one line of the open writer: each is
/// written as a space, by the line's own form, and the writer is given the line with its line feed in one call.
#[test]
fn a_line_feed_inside_a_fault_s_text_is_written_as_a_space() {
    let open = Opening::Refused(Cause::Exit(Exit::Fault("first\nsecond\rthird".to_owned())));
    let line = OpenLine {
        volume: inputs().holder().volume,
        incarnation: run(2).1,
        state: std::path::Path::new("/srv/state"),
        open: &open,
    };
    let text =
        "open volume=vol-0123456789abcdef0 incarnation=3 refused Exit::Fault first second third";
    assert_eq!(line.to_string(), text);
    let mut opens = Opens::new(&Rc::default(), None);
    written(&mut opens, line);
    let whole = format!("{text}\n");
    let texts = opens.offered.iter();
    let calls: Vec<_> = texts
        .map(|offer| std::str::from_utf8(&offer.bytes))
        .collect();
    assert_eq!(calls, [Ok(&whole[..])]);
    assert_eq!((&opens.bytes[..], opens.flushes), (whole.as_bytes(), 0));
}

/// Control of [`one_line`], a clause at a time. A planted second write of the open's line fails the count, for
/// an accepted open and for a refused one; so does an ended incarnation with no line. A second report of an ended incarnation fails
/// the count of reports. A line and its line feed in two calls, a line without its line feed, a call whose
/// bytes are no text and a flush each fail their clause. An offer behind the report, one ahead of the lane's
/// start and one ahead of the teardown that stands between a failed start and the report fail the clause on
/// its point, and so does a line of another tag that the record writer or the sink takes between the open's
/// offer and the report. A line of another open than the result carries, and a report of another, fail the
/// last clause. A whole line of another tag, ahead of the open's line and behind the report, fails nothing
/// and is no open line, and the reader of the open's lines passes over one whose bytes are no text.
#[test]
fn control_a_planted_second_print_of_the_open_line_fails_the_one_line_rule() {
    let count = Err("an open wrote another count of open lines than one");
    let reports = Err("the caller was told of another count of opens than the run's result holds");
    let whole = Err("a write call carried another text than one whole line");
    let point = Err("an open line was offered at another point than the caller's report");
    let names = Err("an open line names another open than the result and the caller's report");
    let refused = Drive {
        refused: Some(SpdkAttachError::Connect),
        ..Drive::plain()
    };
    for drive in [Drive::plain(), refused] {
        let twice = Drive {
            twice: true,
            ..drive
        };
        let ran = incarnation(&World::warm(false), &Link::default(), twice);
        let opens: Vec<_> = ran.offered.iter().filter(|offer| offer.opens()).collect();
        assert!(
            matches!(&opens[..], [first, second] if first.bytes == second.bytes),
            "the plant writes the open's line a second time: {opens:?}"
        );
        assert_eq!(one_line(&ran), count);
    }
    let ended = |world: World| incarnation(&world, &Link::default(), Drive::plain());
    let mut split = ended(cold());
    let tagged = split.offered.iter().position(Offer::opens);
    let offer = split.offered.remove(tagged.expect("the open's offer"));
    assert_eq!(one_line(&split), count, "an open with no line");
    let (text, feed) = offer.bytes.split_at(offer.bytes.len() - 1);
    let parts = [text, feed].map(|bytes| Offer::whole(offer.at, bytes));
    split.offered = parts.to_vec();
    let halves = "a cold open's line and its line feed in two calls ahead of the report";
    assert_eq!(one_line(&split), whole, "{halves}");
    split.offered.pop();
    assert_eq!(one_line(&split), whole, "a line without its line feed");
    let mut flushed = ended(World::warm(false));
    let mut writer = Opens::new(&Rc::default(), Some(Refusing::Errs));
    std::io::Write::flush(&mut writer).expect("the harness's writer flushes");
    flushed.flushes = writer.flushes;
    assert_eq!(one_line(&flushed), Err("the open writer was flushed"));
    // The writer that refuses takes text of another tag whole and refuses the open line's tag alone.
    let (other, open) = (b"another line\n", b"open line\n");
    let took = std::io::Write::write(&mut writer, other).ok();
    let refused = std::io::Write::write(&mut writer, open).is_err();
    assert_eq!(
        (took, refused, &writer.bytes[..]),
        (Some(13), true, &other[..])
    );
    let mut moved = ended(World::warm(false));
    let told = open_call(&mut moved).at;
    open_call(&mut moved).at = told + 1;
    let late = "a line offered behind the report, ahead of the first serving turn";
    assert_eq!(one_line(&moved), point, "{late}");
    let started = |ran: &Ran| ran.order.iter().position(|entry| *entry == "start");
    open_call(&mut moved).at = started(&moved).expect("the lane's start");
    assert_eq!(
        one_line(&moved),
        point,
        "a line offered ahead of the lane's start"
    );
    open_call(&mut moved).at = told;
    moved.order.push("told");
    let again = "a second report of an ended incarnation";
    assert_eq!(one_line(&moved), reports, "{again}");
    moved.order.pop();
    moved.opened = Some(Opening::Refused(Cause::Exit(Exit::Stopped)));
    assert_eq!(one_line(&moved), names, "a report of another open");
    let unstarted = Drive {
        start: Start::Fails,
        ..Drive::plain()
    };
    let mut early = incarnation(&World::warm(false), &Link::default(), unstarted);
    let torn = started(&early).expect("the lane's start") + 1;
    let reads = "the teardown reads the turn clock between the failed start and the report";
    assert_eq!(early.order[torn], "clock", "{reads}");
    open_call(&mut early).at = torn;
    let ahead = "a line offered ahead of the teardown, with the report behind it";
    assert_eq!(one_line(&early), point, "{ahead}");
    let unbuilt = Drive {
        serving: whole_engine(),
        ..Drive::plain()
    };
    let mut other = incarnation(&World::warm(false), &Link::default(), unbuilt);
    assert!(
        started(&other).is_some(),
        "the duties refuse behind the lane's start"
    );
    let warm = "open volume=vol-0123456789abcdef0 incarnation=3 opened warm tenure=3.10\n";
    open_call(&mut other).bytes = warm.as_bytes().to_vec();
    let provisional = "a warm line for an open the duties went on to refuse";
    assert_eq!(one_line(&other), names, "{provisional}");
    let mut beside = ended(World::warm(false));
    let tagged = BESIDE.to_vec();
    let told = open_call(&mut beside).at;
    let (first, behind) = (Offer::whole(0, BESIDE), Offer::whole(told + 2, BESIDE));
    beside.offered.insert(0, first);
    beside.offered.push(behind);
    beside.opens = [&tagged[..], &beside.opens, &tagged].concat();
    let others = "a whole line of another tag ahead of the open's line and behind the report";
    assert_eq!(one_line(&beside), Ok(()), "{others}");
    assert_eq!(open_lines(&beside), [warm.trim_end()], "{others}");
    // A whole line of another tag whose bytes are no text is no open line and fails no read.
    beside.opens.extend_from_slice(b"another \xC3\n");
    let untexted = "a whole line of another tag whose bytes are no text";
    assert_eq!(open_lines(&beside), [warm.trim_end()], "{untexted}");
    // A part cut inside a character of more bytes than one, at the writer's end, is no line and fails no read.
    beside
        .opens
        .extend_from_slice(&[b'o', b'p', b'e', b'n', b' ', 0xC3]);
    assert_eq!(open_lines(&beside), [warm.trim_end()], "a torn tail");
    let far = beside.order.len();
    let texts: [&[u8]; 6] = [
        b"\n",
        b"another line",
        b"another line\nand one more\n",
        b"\nanother line",
        b"another line\nopen volume=vol-0123456789abcdef0 incarnation=3 opened warm tenure=3.10\n",
        b"another line \xC3\n",
    ];
    for text in texts {
        beside.offered.push(Offer::whole(far, text));
        assert_eq!(one_line(&beside), whole, "a call of another tag: {text:?}");
        beside.offered.pop();
    }
    let after = beside.offered.iter().position(Offer::opens);
    let after = after.expect("the open's call") + 1;
    beside.offered.insert(after, Offer::whole(told, b"0\n"));
    let between = "the rest of a part, offered between the open's call and the report";
    assert_eq!(one_line(&beside), point, "{between}");
    beside.offered.remove(after);
    assert_eq!(one_line(&beside), Ok(()));
    // The record writer and the sink each add an entry to the trace they are given at a call. A line of another
    // tag that either takes between the open's offer and the report stands between the two in the trace.
    for name in ["record", "sink"] {
        let trace = Rc::default();
        let mut writer = Traced::new(name, &trace);
        let took = std::io::Write::write(&mut writer, BESIDE).ok();
        assert_eq!(took, Some(BESIDE.len()), "{name}: a line of another tag");
        beside.order = [&beside.order[..told], &trace.take(), &beside.order[told..]].concat();
        let strays = "took a line of another tag between the open's offer and the report";
        assert_eq!(one_line(&beside), point, "the {name} writer {strays}");
        beside.order.remove(told);
        assert_eq!(one_line(&beside), Ok(()));
    }
    let copy = warm.as_bytes();
    beside.lines.0.extend_from_slice(copy);
    let stray = Err("an open line stands in the record writer or in the sink");
    assert_eq!(
        one_line(&beside),
        stray,
        "a copy of the line in the record writer"
    );
    beside.lines.0.truncate(beside.lines.0.len() - copy.len());
    beside.lines.1.extend_from_slice(copy);
    assert_eq!(one_line(&beside), stray, "a copy of the line in the sink");
    let world = World::warm(false);
    rewrite(&world.store, |record| ShardRecord {
        owner: c_host(),
        standby: None,
        ..record
    });
    let mut waits = incarnation(&world, &Link::default(), Drive::plain());
    let stopped = "open volume=vol-0123456789abcdef0 incarnation=3 refused Exit::Stopped";
    assert_eq!(
        (open_lines(&waits), one_line(&waits)),
        (vec![stopped], Ok(())),
        "an unnamed role's wait ends as one refused open"
    );
    waits.offered.push(offer);
    assert_eq!(one_line(&waits), count, "a wait's end with a second line");
    waits.offered.pop();
    let line = waits.offered.iter().position(Offer::opens);
    waits
        .offered
        .remove(line.expect("the refused open's offer"));
    let unoffered = "a wait's end that told its caller of an open, with no line offered";
    assert_eq!(one_line(&waits), count, "{unoffered}");
    waits.opens = vec![b'o', b'p', b'e', b'n', b' ', 0xC3];
    assert!(open_lines(&waits).is_empty(), "a torn tail alone");
}

fn whole_engine() -> Serving {
    let capture = capturing().capture;
    Serving {
        capture: capture.map(|(config, headroom, run_units)| {
            let config = CaptureConfig {
                extent_words: 8_335_202,
                ..config
            };
            (config, headroom, run_units)
        }),
        ..linked()
    }
}

/// A `Live` owner whose duties are not built is a refused open the caller learns of exactly once, ahead of its
/// stop: a lane that fails to start, duties that refuse their capture policy, a lane whose start unwinds, and
/// a start whose error unwinds as it drops, with the client left in its place or already taken, which ends as
/// a start that unwound. The open writer takes each
/// refusal's line, the fault with its text among them. A start that fails by an error that carries a payload
/// ends with the kind of its error alone, as a start whose error carries none does: its fault and its line
/// hold that kind and no word of the payload.
/// The caller's hook runs in no turn and the owner tears down to its driver. A start that fails or unwinds with the
/// client still in its place leaves it there, and the client returns; a start that took the client and dropped
/// it returns none, whatever its error; duties that refused their policy hold the started lane, which ends behind the caller's stop
/// and returns its client, as every lane the start hands back does.
#[test]
fn a_tenure_whose_duties_are_not_built_is_a_refused_open_told_once_ahead_of_the_stop() {
    let fault = |text: &str| Exit::Fault(text.to_owned());
    let served = incarnation(&World::warm(false), &Link::default(), Drive::plain());
    assert_eq!(served.events, ["told", "turn", "stop", "lane"]);
    let unstarted: &[&str] = &["told", "stop"];
    let started: &[&str] = &["told", "stop", "lane"];
    let unwound = Exit::Rerun(Rerun::Unwound);
    let (failed, rerun) = ("Exit::Fault lane WouldBlock", "Exit::Rerun rerun=Unwound");
    assert!(served.charged > 0, "the bring-up charges the engine budget");
    let memory = format!(
        "capture Memory(EngineBudgetExceeded {{ limit: 67108864, used: {}, requested: 67108864 }})",
        served.charged
    );
    let over = format!("Exit::Fault {memory}");
    for (start, serving, exit, events, cause) in [
        (
            Start::Fails,
            linked(),
            fault("lane WouldBlock"),
            unstarted,
            failed,
        ),
        (
            Start::Carries,
            linked(),
            fault("lane TimedOut"),
            unstarted,
            "Exit::Fault lane TimedOut",
        ),
        (
            Start::Drops,
            linked(),
            fault("lane BrokenPipe"),
            unstarted,
            "Exit::Fault lane BrokenPipe",
        ),
        (
            Start::Starts,
            whole_engine(),
            fault(&memory),
            started,
            &over,
        ),
        (Start::Unwinds, linked(), unwound.clone(), unstarted, rerun),
        (Start::Loses, linked(), unwound.clone(), unstarted, rerun),
        (Start::Sours, linked(), unwound.clone(), unstarted, rerun),
        (Start::SoursTaken, linked(), unwound, unstarted, rerun),
    ] {
        let (world, link) = (World::warm(false), Link::default());
        let drive = Drive {
            start,
            serving,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let line = format!("open volume=vol-0123456789abcdef0 incarnation=3 refused {cause}");
        assert_eq!(open_lines(&ran), [line], "{start:?}");
        let soured = usize::from(matches!(start, Start::Sours | Start::SoursTaken));
        assert_eq!(
            ran.soured, soured,
            "{start:?}: the start's error drops once"
        );
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert_eq!(ending.exit, exit, "{start:?}");
        let refused = Opening::Refused(Cause::Exit(exit));
        assert_eq!(ending.open, refused, "{start:?}");
        assert_eq!(ran.opened, Some(refused), "{start:?}");
        assert_eq!(
            (&ran.events[..], ending.stopped, ending.left),
            (events, Stopped::Custody(Ok(())), None),
            "{start:?}"
        );
        assert_eq!(ran.custody, Some(Handed::Driver), "{start:?}");
        let lost = matches!(start, Start::Drops | Start::Loses | Start::SoursTaken);
        assert_eq!(ending.client.is_some(), !lost, "{start:?}");
        let unread = if events == started { 1 } else { 2 };
        assert_eq!(
            ran.readings + unread,
            served.readings,
            "{start:?}: the turn clock's readings of a served tenure, less its serving turn's and, with no lane \
             started, the duties' charge"
        );
    }
}

/// STOP-BEFORE-WAIT behind a lane that started and no duties were built over: the reading the duties are built
/// at unwinds, or the lane came from its start with a job outstanding. The tenure ends through the owner's
/// teardown and the caller's stop with the started lane kept, so the lane ends behind the stop, as every started
/// lane does, and returns its client. The hook runs in no turn.
#[test]
fn a_started_lane_no_duties_were_built_over_ends_behind_the_stop() {
    let unwound = Exit::Rerun(Rerun::Unwound);
    let outstanding = Exit::Fault(super::OUTSTANDING.to_owned());
    for (start, exit) in [(Start::Starts, unwound), (Start::Busy, outstanding)] {
        let (world, link) = (World::warm(false), Link::default());
        let started = Rc::new(Cell::new(false));
        let (starts, reads) = (Rc::clone(&started), Rc::clone(&started));
        let drive = Drive {
            start,
            started: Box::new(move || starts.set(start == Start::Starts)),
            reading: Box::new(move |_, _, _| {
                assert!(!reads.take(), "the reading behind the lane's start unwinds");
            }),
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert_eq!(ending.exit, exit, "{start:?}");
        let refused = Opening::Refused(Cause::Exit(exit));
        assert_eq!(ending.open, refused, "{start:?}");
        assert_eq!(ran.opened, Some(refused), "{start:?}");
        assert_eq!(
            (&ran.events[..], ending.stopped, ending.left),
            (
                &["told", "stop", "lane"][..],
                Stopped::Custody(Ok(())),
                None
            ),
            "{start:?}: the lane ends behind the stop"
        );
        assert!(
            ending.client.is_some(),
            "{start:?}: the lane's end returns the client"
        );
    }
}

/// STOP-BEFORE-WAIT behind a builder of the duties that unwinds: an unwind planted inside each of the five
/// builders, behind the start of an idle lane, ends the tenure through the owner's teardown and the caller's stop
/// with the lane still started. The stop takes the driver while the lane's client lives: the client holds the
/// store's log, and the log one count of a flag the stop reads, two with the stop's own. The lane ends behind
/// the stop, and its end returns the client. The hook runs in no turn.
#[test]
fn a_builder_of_the_duties_that_unwinds_leaves_its_started_lane_to_end_behind_the_stop() {
    use crate::host::duties::tests::{Builder, unwind_in};
    let unwound = Exit::Rerun(Rerun::Unwound);
    let builders = [
        Builder::New,
        Builder::Capturing,
        Builder::Rolling,
        Builder::Requesting,
        Builder::Linked,
    ];
    // For each builder: the exit; the custody the stop took, the stop's result and the count of the log's flag
    // at the stop; the caller's closures and the lane's end, in order; and whether the lane's end returned the
    // client.
    let seen = builders.map(|planted| {
        let (world, link, log) = (World::warm(false), Link::default(), MemLog::default());
        let held = Rc::clone(&log.fail);
        let at_stop = Rc::new(Cell::new(0));
        let counted = Rc::clone(&at_stop);
        let drive = Drive {
            log,
            serving: builder([true; 4]),
            started: Box::new(move || unwind_in(planted)),
            stopping: Box::new(move || counted.set(Rc::strong_count(&held))),
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        let refused = Opening::Refused(Cause::Exit(unwound.clone()));
        assert_eq!(ending.open, refused, "{planted:?}");
        assert_eq!(ran.opened, Some(refused), "{planted:?}");
        let stopped = (ran.custody, ending.stopped, at_stop.get());
        let returned = ending.client.is_some();
        (planted, ending.exit, stopped, ran.events, returned)
    });
    let kept = builders.map(|planted| {
        let stopped = (Some(Handed::Driver), Stopped::Custody(Ok(())), 2);
        let events = vec!["told", "stop", "lane"];
        (planted, unwound.clone(), stopped, events, true)
    });
    assert_eq!(seen, kept);
}

/// STOP-BEFORE-WAIT behind a lane that does not start: a start that fails, a start that unwinds, and a start
/// that fails by an error whose drop unwinds, each with the client still in the place the incarnation gave it,
/// leaves the client there. The error of a failed start drops inside the start's unwind boundary, so such a
/// start ends as the second does and reaches the teardown and the stop; the table holds it twice, with the
/// payload of [`Start::Bursts`] and with the one of [`Start::Sours`]. The caller's stop takes the driver while
/// the client lives, by the count of the flag its log holds, read inside the stop; no lane ends; and the client
/// returns in the result.
#[test]
fn a_lane_that_does_not_start_leaves_the_client_to_return_behind_the_stop() {
    let fault = Exit::Fault("lane WouldBlock".to_owned());
    let starts = [
        (Start::Fails, fault),
        (Start::Unwinds, Exit::Rerun(Rerun::Unwound)),
        (Start::Bursts, Exit::Rerun(Rerun::Unwound)),
        (Start::Sours, Exit::Rerun(Rerun::Unwound)),
    ];
    // For each start: the exit; the custody the stop took, the stop's result and the count of the log's flag at
    // the stop; the caller's closures, in order; and whether the client returned.
    let seen = starts.clone().map(|(start, _)| {
        let (world, link, log) = (World::warm(false), Link::default(), MemLog::default());
        let held = Rc::clone(&log.fail);
        let at_stop = Rc::new(Cell::new(0));
        let counted = Rc::clone(&at_stop);
        let drive = Drive {
            start,
            log,
            stopping: Box::new(move || counted.set(Rc::strong_count(&held))),
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        let stopped = (ran.custody, ending.stopped, at_stop.get());
        let returned = ending.client.is_some();
        (start, ending.exit, stopped, ran.events, returned)
    });
    let kept = starts.map(|(start, exit)| {
        let stopped = (Some(Handed::Driver), Stopped::Custody(Ok(())), 2);
        (start, exit, stopped, vec!["told", "stop"], true)
    });
    assert_eq!(seen, kept);
}

/// STOP-BEFORE-WAIT for an end that took no custody of a disk and parks: a retired role connects nothing, and a
/// parked process holds no device, so the caller's stop takes the transport alone, once, ahead of the park's
/// first period; the process then parks until its stop request. It served no tenure, so its park publishes
/// nothing behind its `Starting` status. Where that stop is not proven, no park follows.
#[test]
fn a_retired_role_hands_its_transport_to_the_stop_ahead_of_its_park() {
    let (world, link) = (World::retired(), Link::default());
    let ran = incarnation(&world, &link, Drive::plain());
    let ending = ran.ending.expect("a retired role ends its incarnation");
    assert_eq!(ending.open, Opening::Refused(Cause::Exit(Exit::Retired)));
    assert_eq!(ran.opened, Some(ending.open));
    assert_eq!(
        (&ending.exit, ending.stopped, ending.left),
        (
            &Exit::Retired,
            Stopped::Custody(Ok(())),
            Some(Exit::Stopped)
        )
    );
    assert_eq!(ran.events, ["told", "stop", "park", "park"]);
    assert_eq!(ran.custody, Some(Handed::Transport));
    assert!(ending.client.is_some());
    assert!(commands(&world.registry).is_empty());
    let last = link.status.take().expect("the Starting status");
    assert_eq!((last.phase, last.ended), (Phase::Starting, None));
    assert!(ending.unpublished.is_none());

    // A stop of the transport that is not proven: no park call, no role read behind it.
    let (world, link) = (World::retired(), Link::default());
    let drive = Drive {
        unproven: true,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a retired role ends its incarnation");
    assert_eq!(
        (&ending.exit, ending.stopped, ending.left),
        (&Exit::Retired, Stopped::Custody(Err(())), None)
    );
    assert_eq!(ran.events, ["told", "stop"]);
    assert_eq!(ran.custody, Some(Handed::Transport));
    assert!(
        ran.recorder.take().is_empty(),
        "no role read behind the stop"
    );
}

/// A fresh acquisition that ends with a request to retire served no tenure and still publishes: its park
/// publishes a parked status with the exit's label and the entry of its request. The connect refuses here, so
/// the acquisition retires behind its bump with no disk in custody, and its transport goes to the caller's stop
/// in the custody that says the connect ran and refused.
#[test]
fn a_fresh_acquisition_s_request_to_retire_parks_on_a_parked_status_with_its_label_and_its_entry() {
    let (world, link) = (World::fresh(), Link::default());
    let drive = Drive {
        refused: Some(SpdkAttachError::Connect),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a fresh role runs its sequence");
    assert!(matches!(ending.exit, Exit::Retire(_)), "{:?}", ending.exit);
    assert_eq!(ran.custody, Some(Handed::Refused));
    assert_eq!(ending.left, Some(Exit::Stopped));
    let parked = link.status.take().expect("the parked status");
    assert_eq!(parked, refused_connect_request(&world.store));
    assert!(ending.unpublished.is_none());
}

/// A bring-up that ends short of `Live` with a request to retire served no tenure and still publishes, and its
/// park waits in the restart role, since its tenure was acquired and the record names the host owner behind
/// the bump. The warm volume holds an earlier build's format here, so the attach refuses it and the bring-up
/// ends with the request: the fallback and the caller's stop follow, the park publishes a parked status with
/// the exit's label and the entry of the bring-up's tenure, and its role reads, which name the host for a
/// restart, keep it until the stop request.
#[test]
fn a_bring_up_short_of_live_that_asks_to_retire_parks_in_the_restart_role_on_its_tenure_s_entry() {
    let (world, link) = (World::warm(false), Link::default());
    earlier_format(world.media.as_ref().expect("the warm volume's media"));
    let ran = incarnation(&world, &link, Drive::plain());
    let record = shard_now(&world.store);
    let entry = foreign_format_entry(&ran, &record);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(matches!(ending.exit, Exit::Retire(_)), "{:?}", ending.exit);
    assert!(
        matches!(ending.open, Opening::Refused(_)) && ending.fallback.is_some(),
        "a refused open behind its one fallback: {:?}",
        ending.open
    );
    assert_eq!(
        (&ran.events[..], ending.stopped, ending.left),
        (
            &["short", "told", "stop", "park", "park"][..],
            Stopped::Custody(Ok(())),
            Some(Exit::Stopped)
        ),
        "the park's role reads name the host for a restart and keep it to its stop request"
    );
    let parked = link.status.take().expect("the parked status");
    assert_eq!(parked, requested(Target::of(&record), entry));
    assert!(ending.unpublished.is_none());
}

/// The parked status of a request to retire of run 2, for the volume of the incarnation's inputs: the phase
/// `Parked`, the label `retire`, no tenure, `target` and `entry`.
fn requested(target: Target, entry: VolumeEntry) -> Status {
    let fixed = inputs();
    Status {
        target: Some(target),
        entry: Some(entry),
        ended: Some(Label::Retire),
        ..Status::idle(fixed.shard(), entry.volume, run(2), Phase::Parked)
    }
}

/// The entry of a fresh acquisition's request to retire, written out on the report cases' own fixture: the role
/// `owner`, the phase `parked`, the label `retire` and the recovery part of the refusal, kind `fresh`, outcome
/// `refused`, `check`, the next step `flip`, `store`, one attempt, and the 100 microseconds from the turn clock's
/// first reading, which dates the start, to its second, which dates the status. It names no tenure and no
/// serving state and holds no flip flag.
fn fresh_request_entry(check: RecoveryCheck, store: Option<StoreClass>) -> VolumeEntry {
    let refused = Part {
        kind: Some(RecoveryKind::Fresh),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(check),
        next: Some(RecoveryNext::Flip),
        store,
        attempts: Some(1),
        age_us: Some(100),
    };
    let entry = VolumeEntry {
        recovery: refused,
        ..early_end::early(Phase::Parked, Label::Retire)
    };
    assert!(
        entry.tenure.is_none() && entry.serving.is_none() && !entry.flip,
        "premise: the entry written out names no tenure, no serving state and no flip"
    );
    entry
}

/// The parked status of a fresh acquisition whose connect refused, over `store` behind that incarnation: the
/// request names the `(g, owner, E)` the record holds behind the acquisition's bump, and its entry reads the
/// check `host-id`, which carries no store class.
fn refused_connect_request(store: &Shared) -> Status {
    let target = Target::of(&shard_now(store));
    requested(target, fresh_request_entry(RecoveryCheck::HostId, None))
}

/// The entry of the request of a bring-up over the warm volume of an earlier format, behind the incarnation
/// `ran` under `record`, written out on the report cases' own fixture: the role `owner`, the tenure's `(g, 2E)`,
/// the serving state `recovering` of the authority that stood at the refusal, no flip flag and no withdrawal,
/// metadata `foreign-format`, the phase `parked`, the label `retire`, and the recovery part of the restart that
/// acquired the tenure, dated from the turn clock's first reading to the rise's last one at 100 microseconds a
/// reading.
fn foreign_format_entry(ran: &Ran, record: &ShardRecord) -> VolumeEntry {
    // The count of the turn clock's readings up to the point where the driver took the short bring-up.
    let rise = ran.order.iter().take_while(|&&point| point != "short");
    let rose = rise.filter(|&&point| point == "clock").count() as u64;
    assert!(rose > 1, "premise: the rise read the turn clock");
    let epoch = ActivatedEpoch::new(2 * record.attempts).expect("the tenure's epoch");
    let completed = Part {
        kind: Some(RecoveryKind::Restart),
        outcome: Some(RecoveryOutcome::Completed),
        attempts: Some(1),
        age_us: Some((rose - 1) * 100),
        ..Part::UNAVAILABLE
    };
    let entry = VolumeEntry {
        tenure: Some((record.generation, epoch)),
        serving: Some(State::Recovering),
        metadata: Some(Metadata::ForeignFormat),
        recovery: completed,
        ..early_end::early(Phase::Parked, Label::Retire)
    };
    assert!(
        !entry.flip && entry.withdrawal.is_none(),
        "premise: the entry written out holds no flip flag and no withdrawal"
    );
    entry
}

/// A caller's intake of a restart's request to retire, as [`Drive::intake`] takes it.
type Intake = Box<dyn FnMut(Retiring) -> bool>;

/// An intake that counts its calls and refuses each request it is handed, with the count for the case to read.
/// A request the park publishes is handed to no intake, so the count stays at zero where the park takes it.
fn counting_intake() -> (Intake, Rc<Cell<u32>>) {
    let calls = Rc::new(Cell::new(0_u32));
    let called = Rc::clone(&calls);
    let intake = move |_: Retiring| {
        called.set(called.get() + 1);
        false
    };
    (Box::new(intake), calls)
}

/// A fresh acquisition that ends with a request to retire parks on a status that carries the request's entry, and
/// its park offers that status as it begins and ahead of each of its waits. In this case the host's agent holds
/// the one volume and turns once in each call of `park`, a status period apart, over the status the link's cell
/// holds, for eight periods, which pass its staleness bound: each turn takes the parked status, whose target is
/// the exit's, its report has room, and so each report seals the one
/// entry of the volume, written out here on the report cases' own fixture. The entry reads the role `owner`, the
/// phase `parked`, the label `retire` and the recovery part of the refusal, kind `fresh`, outcome `refused`, the
/// check, the next step `flip`, the store class of a check that has one, one attempt, and the 100 microseconds
/// from the turn clock's first reading, which dates the start, to its second, which dates the status. It names
/// no tenure and no serving state and holds no flip flag, at a record the bump moved to `E = 1` and at one it left
/// at `E = 0`. Behind a refused connect, whose check carries no store class, `retirement-parked-fresh` fires once
/// and no other row fires. A bump whose reply is unknown refuses with the store class `unknown` only where the
/// acquisition's settlement of that reply ends unknown. In each row of a bump here every read of the settlement
/// gives no record, so its rounds run out with no second bump sent. Behind such a bump the entry's store class
/// reads `unknown`, and
/// `unknown-recovery-write` fires beside it. The request is the park's to publish and no intake's to take: the
/// caller's intake, which counts its calls and refuses, is never called, and the end holds no unreceived request.
///
/// Behind a bump of unknown reply that committed, the record stands at `E = 1` while the request names the
/// `(g, owner, E)` the acquisition read at `E = 0`: the settlement sends no bump over a record at `E = 1`. The
/// park's first role read returns the restart role and ends
/// the park ahead of its first period: the park offered its status once, as it began, the agent turned in no
/// call of `park`, no report sealed the entry and no row fired.
///
/// The last row repeats that committed bump with the link side holding the cell from the caller's stop on, so
/// the cell refuses the park's one offer. The park ends at the same read, and the request's status is not lost
/// with it: the incarnation hands it back unpublished, with the target the acquisition read at `E = 0` and the
/// entry of the refused bump, for the supervisor's hand-over. The cell still holds the run's `Starting` status,
/// no call of `park` ran and the intake is never called. A park that dropped the status it kept at every end on
/// a changed role, as the park of a repaired record clears its own, would pass the row above and fail this one.
#[test]
fn a_fresh_request_parks_on_an_entry_a_report_seals() {
    let parked_row = ("retirement-parked-fresh".to_owned(), "ticket", 1);
    let unknown_row = ("unknown-recovery-write".to_owned(), "page", 1);
    let unknown = (RecoveryCheck::Bump, Some(StoreClass::Unknown));
    // Each row: the arm the acquisition's bump meets where its reply is unknown, the entry's check and store
    // class, the record's `E` behind the incarnation beside the `E` the request names, the rows that fire,
    // the park's end beside the agent's turns inside the park, and whether the link side holds the cell from
    // the caller's stop on.
    let rows = [
        (
            "a refused connect",
            None,
            (RecoveryCheck::HostId, None),
            (1, 1),
            vec![parked_row.clone()],
            (Exit::Stopped, 8),
            false,
        ),
        (
            "a bump of unknown reply",
            Some(Arm::Unavailable),
            unknown,
            (0, 0),
            vec![unknown_row, parked_row],
            (Exit::Stopped, 8),
            false,
        ),
        (
            "a bump of unknown reply that committed",
            Some(Arm::Timeout { commit: true }),
            unknown,
            (1, 0),
            Vec::new(),
            (Exit::Rerun(Rerun::RoleChanged), 0),
            false,
        ),
        (
            "a bump of unknown reply that committed, under a cell held from the stop on",
            Some(Arm::Timeout { commit: true }),
            unknown,
            (1, 0),
            Vec::new(),
            (Exit::Rerun(Rerun::RoleChanged), 0),
            true,
        ),
    ];
    for (name, bump, (check, store), (attempts, named), fires, (left, took), held) in rows {
        let world = World::fresh();
        if let Some(bump) = bump {
            // The role read takes two store requests, the sequence's step 1 two more and its enrollment one:
            // the sixth is the bump. The acquisition settles a lost reply of that bump by itself, and each read
            // of its settlement gives no record here (`lose_first_bump`), so the reply stays unknown.
            for _ in 1..6 {
                world.store.schedule(Arm::Pass);
            }
            fresh_tests::lose_first_bump(&world.store, bump);
        }
        let link: &'static Link = Box::leak(Box::default());
        let holder = *inputs().holder();
        let (mut turn, turns) = unheld_park::watched(holder.host, &world.store, link);
        let (intake, calls) = counting_intake();
        // The link side's hold of the cell, which the held row takes in the caller's stop and keeps.
        let guard = Rc::new(RefCell::new(None));
        let taken = Rc::clone(&guard);
        let drive = Drive {
            refused: bump.is_none().then_some(SpdkAttachError::Connect),
            stopping: Box::new(move || {
                if held {
                    *taken.borrow_mut() = Some(link.status.hold());
                }
            }),
            intake,
            park: &mut turn,
            park_calls: 4,
            ..Drive::plain()
        };
        let ran = incarnation(&world, link, drive);
        let ending = ran.ending.expect("a fresh role runs its sequence");
        let record = shard_now(&world.store);
        assert_eq!(record.attempts, attempts, "{name}: premise: the bump");
        // The request names the `(g, owner, E)` the acquisition knows of: the record's behind a bump it was told
        // committed, and the one it read behind a bump of unknown reply, whether or not that bump committed.
        let target = Target {
            attempts: named,
            ..Target::of(&record)
        };
        assert_eq!(ending.exit, Exit::Retire(target), "{name}");
        assert_eq!(ending.left, Some(left), "{name}");
        let entry = fresh_request_entry(check, store);
        let parked = requested(target, entry);
        assert_eq!(
            ending.unpublished.as_deref(),
            held.then_some(&parked),
            "{name}: a free cell took the status, and a held one leaves it to come back unpublished"
        );
        assert_eq!(
            (calls.get(), ending.unreceived.as_deref()),
            (0, None),
            "{name}: a fresh request is handed to no intake"
        );
        let turns_read = turns.borrow();
        assert_eq!(turns_read.len(), took, "{name}");
        const { assert!(8 * STATUS_US > STALE_US + STATUS_US) };
        for (at, turn) in turns_read.iter().enumerate() {
            assert_eq!(turn.took, [parked], "{name}: turn {at}");
        }
        drop(turns_read);
        for (at, entries) in unheld_park::sealed(&turns).iter().enumerate() {
            assert_eq!(entries, &[entry], "{name}: report {at}");
        }
        assert_eq!(unheld_park::firings(&turns), fires, "{name}");
        // A park that passed no period offered its status once, as it began. A free cell still holds it; a
        // cell the link side held took no offer and still holds the run's `Starting` status.
        if took == 0 {
            let starting = Status::idle(inputs().shard(), holder.volume, run(2), Phase::Starting);
            let stands = match guard.take() {
                Some(kept) => *kept,
                None => link.status.take(),
            };
            let expected = if held { starting } else { parked };
            assert_eq!(stands, Some(expected), "{name}: what the cell holds");
        }
    }
}

/// A bring-up that ends short of `Live` with a request to retire parks on a status that carries the entry of its
/// own tenure, and its park offers that status as it begins and ahead of each of its waits. The warm volume holds
/// an earlier build's format here, so the attach refuses it under an authority that stands. At the caller's stop
/// the cell still holds the `Starting` status: ahead of this fixture's stop no status of the start's progress was
/// published and no reader took the cell. In another run the last publication ahead of the stop can be a
/// `Recovering` status. The request's status is the park's to publish. In
/// this case the host's agent holds
/// the one volume and turns once in each call of `park`: each of eight
/// turns, a status period apart, takes the parked status, whose target is the exit's, the
/// tenure's `(g, owner, E)`, its report has room, and so each report seals the one entry of the volume: the role
/// `owner`, the tenure's
/// `(g, 2E)`, the serving state `recovering` of the authority that stood at the refusal, no flip flag and no
/// withdrawal, metadata `foreign-format`, the phase `parked`, the label `retire`, and the recovery part of the
/// restart that acquired the tenure, dated from the turn clock's first reading to the rise's last one at 100
/// microseconds a reading. Across the eight reports, the sole firing is one `retirement-by-format` page: the zone loop reads it from its serving state
/// and its metadata. The request is the park's to publish and no intake's to take: the caller's intake, which
/// counts its calls and refuses, is never called, and the end holds no unreceived request.
#[test]
fn a_bring_up_s_request_parks_on_its_own_tenure_s_entry() {
    let world = World::warm(false);
    earlier_format(world.media.as_ref().expect("the warm volume's media"));
    let link: &'static Link = Box::leak(Box::default());
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let (mut turn, turns) = unheld_park::watched(holder.host, &world.store, link);
    let at_stop = Rc::new(Cell::new(None));
    let stopped = Rc::clone(&at_stop);
    let (intake, calls) = counting_intake();
    let drive = Drive {
        stopping: Box::new(move || stopped.set(*link.status.hold())),
        intake,
        park: &mut turn,
        park_calls: 4,
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    let record = shard_now(&world.store);
    let entry = foreign_format_entry(&ran, &record);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let target = Target::of(&record);
    assert_eq!(ending.exit, Exit::Retire(target));
    assert_eq!(
        first_word(&ending.open),
        "MetadataOutcome::ForeignFormat",
        "premise: the root's outcome"
    );
    assert_eq!(ending.left, Some(Exit::Stopped));
    assert!(ending.unpublished.is_none(), "the cell took the status");
    assert_eq!(
        (calls.get(), ending.unreceived.as_deref()),
        (0, None),
        "a bring-up's request is handed to no intake"
    );
    let starting = Status::idle(shard, holder.volume, run(2), Phase::Starting);
    assert_eq!(at_stop.get(), Some(starting), "ahead of the park");
    let parked = requested(target, entry);
    let turns_read = turns.borrow();
    assert_eq!(turns_read.len(), 8);
    for (at, turn) in turns_read.iter().enumerate() {
        assert_eq!(turn.took, [parked], "turn {at}");
    }
    drop(turns_read);
    for (at, entries) in unheld_park::sealed(&turns).iter().enumerate() {
        assert_eq!(entries, &[entry], "report {at}");
    }
    assert_eq!(
        unheld_park::firings(&turns),
        [("retirement-by-format".to_owned(), "page", 1)]
    );
}

/// A standby's takeover whose bring-up ends short of `Live` with a request to retire parks on the request's
/// status, as a restart's bring-up does, and hands nothing to the intake. C, the named standby of the warm
/// volume, accepts a nomination in its wait's first view period. The wait's vetting step passes twice, ahead of
/// the takeover and inside it, each time for the standby role over the record the takeover then replaces; the
/// takeover commits, and the record names C owner one attempt on. The volume holds an earlier build's format,
/// so the bring-up of the successor's tenure ends with the request at that tenure's `(g, owner, E)`. The
/// intake, which counts its calls and refuses, is never called, and the caller's stop runs once. The park
/// waits two periods to its stop request: its role reads name C for a restart, the role a park behind a bring-up
/// waits in, where a park in the standby's role would end at its first read.
/// Its status names the successor's tenure and that tenure's target: the phase `parked`, the label `retire`,
/// the tenure's `(g, 2E)`, the serving state `recovering`, metadata `foreign-format`, no flip flag, and the
/// recovery part of the takeover that acquired the tenure.
#[test]
fn a_standby_s_takeover_whose_bring_up_asks_to_retire_parks_on_the_successor_s_request() {
    let world = World::fenced();
    earlier_format(world.media.as_ref().expect("the warm volume's media"));
    let link: &'static Link = Box::leak(Box::default());
    let witness = standby::witness_of(&world.store);
    let before = shard_now(&world.store);
    let mut deliver = || {
        let _ = link.inbox.deliver(crate::host::Inbound::Nominate(witness));
    };
    let vetted = Rc::new(RefCell::new(Vec::new()));
    let vets = Rc::clone(&vetted);
    let (intake, calls) = counting_intake();
    let vet: Vet = Box::new(move |_, role, _, record| {
        let waits = matches!(role, Role::Standby { .. });
        vets.borrow_mut().push((waits, Target::of(record)));
        Ok(())
    });
    let drive = Drive {
        vet,
        intake,
        park_periods: 3,
        ..standby::nominated(&mut deliver)
    };
    let ran = incarnation(&world, link, drive);
    let ending = ran
        .ending
        .expect("the takeover's bring-up ends the incarnation");
    let record = shard_now(&world.store);
    assert_eq!(
        (record.owner, record.attempts),
        (c_host(), before.attempts + 1),
        "premise: the takeover committed"
    );
    let target = Target::of(&record);
    assert_eq!(ending.exit, Exit::Retire(target));
    let replaced = (true, Target::of(&before));
    assert_eq!(*vetted.borrow(), [replaced, replaced], "both vets");
    assert_eq!(
        (calls.get(), ending.unreceived.as_deref()),
        (0, None),
        "a takeover's bring-up hands its request to no intake"
    );
    assert_eq!(
        (&ran.events[..], ending.left),
        (
            &["park", "short", "told", "stop", "park", "park"][..],
            Some(Exit::Stopped)
        ),
        "one view period of the wait, the short bring-up, one stop, and a park that its role reads keep"
    );
    let parked = link.status.take().expect("the parked status");
    assert_eq!(
        (parked.phase, parked.ended, parked.target),
        (Phase::Parked, Some(Label::Retire), Some(target))
    );
    let entry = parked.entry.expect("the request's entry");
    let epoch = ActivatedEpoch::new(2 * record.attempts).expect("the successor's epoch");
    assert_eq!(
        (entry.tenure, entry.serving, entry.metadata, entry.flip),
        (
            Some((record.generation, epoch)),
            Some(State::Recovering),
            Some(Metadata::ForeignFormat),
            false
        )
    );
    assert_eq!(
        (entry.recovery.kind, entry.recovery.outcome),
        (
            Some(RecoveryKind::Takeover),
            Some(RecoveryOutcome::Completed)
        )
    );
    assert!(ending.unpublished.is_none());
}

/// What a case's intake answers a restart's request to retire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Takes,
    Refuses,
    Unwinds,
}

/// The warm volume whose own pair holds at the first Report and whose reservation the self preempt leaves under
/// type 1, so the restart refuses its second Report, behind its bump, on a reservation that is no type-2 one.
fn another_type_at_the_second_report() -> World {
    let world = World::warm(false);
    world.registry.borrow_mut().preempted_rtype = 1;
    world
}

/// A restart that ends with a request to retire ahead of its tenure hands its caller the request and publishes
/// nothing behind its `Starting` status. A registrant no record names stands in the reservation in the first
/// three rows, so the restart refuses behind its first report, with the request and no bump. The case notes what
/// the cell holds and how many requests the intake holds at the caller's stop, at the intake's call and in each
/// call of `park`: the intake is called once, behind the stop and ahead of the park's first period, with the
/// cell holding the `Starting` status; the first period finds the request in the intake and takes that status
/// from the cell, and the second finds the cell empty. The request names the host, the volume and the shard, the
/// run, the exit's target, the `(g, owner, E)` of the record the role read returned, the refusal's check with no
/// store class, the next step `flip` and the label `retire`. An intake that takes it leaves nothing in the
/// incarnation's end; one that refuses it, and one that unwinds, leave the park and the cell as they are and the
/// request in the end.
///
/// In the fourth row the restart passes its first report, commits its bump and refuses at its second report, behind
/// its self preempt, on a reservation of another type. The request's target is then the record's
/// `(g, owner, E)` behind the bump, and what the role read returned is the record's ahead of it: the two differ
/// in `E`, so the row tells the one field from the other.
///
/// The row behind it runs the same refusal over a record that moved between the two reads of the restart. The
/// vetting step, which stands behind the role read and ahead of the sequence, writes the record one attempt on
/// under the same owner, so the sequence's own read returns `E = 5`, its bump commits `E = 6`, and the second
/// report refuses as before. The request's target is the record's `(g, owner, E)` behind that bump, and what it
/// observed is still what the role read returned, at `E = 4`: the two differ by two, so a value rebuilt from
/// the target and the restart's own bump is told from the role read's.
///
/// In the row behind it the caller's stop fails, as a stop that is not proven, and the intake refuses. The
/// handover does not wait on the stop's answer: the intake is still called once behind the stop. No park follows
/// the stop's error, so the incarnation leaves no park's end, the request comes back in the end and the cell
/// still holds the `Starting` status.
///
/// In the last two rows the named standby takes the record over behind the stop, one attempt on, so the park's
/// first role read no longer names this host for a restart and the park ends ahead of its first period. The
/// intake was handed the request once behind the stop, the exit still names the record the restart read, and
/// the cell holds the `Starting` status alone: no status of the request exists. The park's end reads
/// `RoleUnsettled` in a run announced unsettled and `RoleChanged`, the control, in one announced settled.
#[test]
fn a_restart_s_request_is_handed_over_and_publishes_nothing() {
    // Each row's world, its intake's answer, the refusal's check, the bumps the restart commits, whether the
    // caller's stop fails, where the standby takes the record over behind the stop, whether the run was
    // announced unsettled, and whether the vetting step moves the record one attempt on ahead of the sequence.
    type Row = (
        fn() -> World,
        Answer,
        RecoveryCheck,
        u32,
        bool,
        Option<bool>,
        bool,
    );
    let ahead = unheld_park::unrecorded_registrant;
    let not_holding = RecoveryCheck::NotHolding;
    let rows: [Row; 8] = [
        (ahead, Answer::Takes, not_holding, 0, false, None, false),
        (ahead, Answer::Refuses, not_holding, 0, false, None, false),
        (ahead, Answer::Unwinds, not_holding, 0, false, None, false),
        (
            another_type_at_the_second_report,
            Answer::Takes,
            RecoveryCheck::NotSole,
            1,
            false,
            None,
            false,
        ),
        (
            another_type_at_the_second_report,
            Answer::Takes,
            RecoveryCheck::NotSole,
            1,
            false,
            None,
            true,
        ),
        (ahead, Answer::Refuses, not_holding, 0, true, None, false),
        (
            ahead,
            Answer::Takes,
            not_holding,
            0,
            false,
            Some(true),
            false,
        ),
        (
            ahead,
            Answer::Takes,
            not_holding,
            0,
            false,
            Some(false),
            false,
        ),
    ];
    for (at, (world, answer, check, bumps, unproven, moved, advanced)) in
        rows.into_iter().enumerate()
    {
        let world = world();
        let link: &'static Link = Box::leak(Box::default());
        let (shard, holder) = (inputs().shard(), *inputs().holder());
        let read = Target::of(&shard_now(&world.store));
        let trace = Rc::new(RefCell::new(Vec::new()));
        let held = Rc::new(RefCell::new(Vec::new()));
        let (at_stop, stopped) = (Rc::clone(&trace), Rc::clone(&held));
        let (at_intake, taking) = (Rc::clone(&trace), Rc::clone(&held));
        let cell = move || link.status.hold().map(|status| status.phase);
        let mut park = || {
            let found = link.status.take().map(|status| status.phase);
            trace
                .borrow_mut()
                .push(("park", found, held.borrow().len()));
        };
        let records = world.store.clone();
        let advancing = world.store.clone();
        let vet: Vet = match advanced {
            true => Box::new(move |_, _, _, _| {
                rewrite(&advancing, |record| ShardRecord {
                    attempts: record.attempts + 1,
                    ..record
                });
                Ok(())
            }),
            false => Box::new(admitted),
        };
        let drive = Drive {
            vet,
            stopping: Box::new(move || {
                let seen = ("stop", cell(), stopped.borrow().len());
                at_stop.borrow_mut().push(seen);
                if moved.is_some() {
                    rewrite(&records, |record| ShardRecord {
                        owner: c_host(),
                        attempts: record.attempts + 1,
                        standby: None,
                        ..record
                    });
                }
            }),
            intake: Box::new(move |retiring| {
                let seen = ("intake", cell(), taking.borrow().len());
                at_intake.borrow_mut().push(seen);
                taking.borrow_mut().push(retiring);
                match answer {
                    Answer::Takes => true,
                    Answer::Refuses => false,
                    Answer::Unwinds => std::panic::resume_unwind(Box::new("the intake unwound")),
                }
            }),
            park: &mut park,
            unproven,
            unsettled: moved == Some(true),
            ..Drive::plain()
        };
        let ran = incarnation(&world, link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        // The record behind the incarnation: the step-1 read's `(g, owner, E)` where the restart refused ahead
        // of its bump, and one attempt on where its bump committed. Where the standby took the record over
        // behind the stop, the request names the record the restart read, which no bump of its own moved.
        let after = shard_now(&world.store);
        let target = match moved {
            None => Target::of(&after),
            Some(_) => {
                let taken = (after.owner, after.attempts);
                assert_eq!(taken, (c_host(), 5), "row {at}: premise: the takeover");
                read
            }
        };
        assert_eq!(
            (target.attempts, read.attempts),
            (4 + bumps + u32::from(advanced), 4),
            "row {at}: premise: the bump, behind the vetting step's write where it made one"
        );
        assert_eq!(ending.exit, Exit::Retire(target), "row {at}");
        let retiring = Retiring {
            host: holder.host,
            volume: holder.volume,
            shard,
            run: run(2),
            target,
            observed: read,
            check: Some(check),
            store: None,
            next: Some(RecoveryNext::Flip),
            ended: Label::Retire,
        };
        assert_eq!(*held.borrow(), [retiring], "row {at}: the one request");
        let stopped = match &ending.stopped {
            Stopped::Custody(stopped) => Some(*stopped),
            Stopped::Nothing(_) => None,
        };
        let proven = if unproven { Err(()) } else { Ok(()) };
        assert_eq!(stopped, Some(proven), "row {at}: the caller's stop");
        let starting = Some(Phase::Starting);
        // A stop that failed is followed by no park, and a park whose first role read finds the role changed
        // passes no period, so each of those traces ends at the intake's call.
        let calls = [
            ("stop", starting, 0),
            ("intake", starting, 0),
            ("park", starting, 1),
            ("park", None, 1),
        ];
        let waits = !unproven && moved.is_none();
        let (calls, events) = match waits {
            true => (&calls[..], &["told", "stop", "park", "park"][..]),
            false => (&calls[..2], &["told", "stop"][..]),
        };
        assert_eq!(
            *trace.borrow(),
            calls,
            "row {at}: what the cell and the intake held at each call"
        );
        let kept = (answer != Answer::Takes).then_some(retiring);
        assert_eq!(ending.unreceived.as_deref(), kept.as_ref(), "row {at}");
        let left = match (unproven, moved) {
            (true, _) => None,
            (false, None) => Some(Exit::Stopped),
            (false, Some(true)) => Some(Exit::Rerun(Rerun::RoleUnsettled)),
            (false, Some(false)) => Some(Exit::Rerun(Rerun::RoleChanged)),
        };
        assert_eq!(
            (&ran.events[..], ending.left),
            (events, left),
            "row {at}: the park runs to its stop request or to a changed role, and no park follows a stop that \
             failed"
        );
        assert_eq!(
            cell(),
            (!waits).then_some(Phase::Starting),
            "row {at}: the status no period of a park took still stands in the cell"
        );
        assert!(ending.unpublished.is_none(), "row {at}");
    }
}

/// A request to retire reaches its reader by one road, also where a restart role ends on an attempt of kind
/// `fresh`. A restart that refuses `Unheld` over a volume
/// whose first start ended behind its bump goes on as that start's fresh acquisition; here the resumed attempt's
/// activation write fails behind its own bump, so the sequence ends with a request to retire whose recovery part
/// reads kind `fresh`. The role read is the restart's and the acquisition is a fresh one, so the request parks as a
/// first acquisition's does: on the parked status of the request, which each call of the park finds in the cell.
/// The status is written out here by hand: the phase `parked`, the label `retire`, the target at `E = 2`, the
/// `E` of the resume's own bump, and an entry of the role `owner` with no tenure, no serving state and no flip
/// flag, whose recovery part reads kind `fresh`, outcome `refused`, the check `write`, the next step `flip`, no
/// store class, attempt 2, the restart's refusal being the first, and the 100 microseconds from the turn clock's
/// first reading, which dates the start, to its second, which dates the status. The request goes to no intake as
/// well: the caller's intake, which counts its calls and refuses, is never called, and the end holds no unreceived
/// request. The first start is run here as a fresh role whose connect refuses behind its bump, which leaves the
/// record at `E = 1` with nobody registered. The case fails on a driver that hands this request to the intake,
/// where the calls of the park find the `Starting` status and then nothing, and on one that parks it on a status
/// with no entry.
#[test]
fn a_restart_whose_resumed_fresh_attempt_asks_to_retire_parks_on_the_status_of_its_request_and_hands_nothing_over()
 {
    let world = World::fresh();
    let first = Drive {
        refused: Some(SpdkAttachError::Connect),
        ..Drive::plain()
    };
    let began = incarnation(&world, &Link::default(), first);
    let began = began.ending.expect("a fresh role runs its sequence");
    assert!(matches!(began.exit, Exit::Retire(_)), "{:?}", began.exit);
    let read = shard_now(&world.store);
    assert_eq!(
        (read.attempts, commands(&world.registry).len()),
        (1, 0),
        "premise: the first start ended behind its bump with no reservation command issued"
    );
    let link: &'static Link = Box::leak(Box::default());
    let found = RefCell::new(Vec::new());
    let mut park = || found.borrow_mut().push(link.status.take());
    let (intake, calls) = counting_intake();
    let log = fresh_tests::Log::default();
    let drive = Drive {
        records: Some(fresh_tests::holding(&log, fresh_tests::local_record())),
        faults: behind_the_look([Some(Fault::Status(DeviceStatus::Nvme(0x02 << 1)))]),
        intake,
        park: &mut park,
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let target = Target {
        attempts: 2,
        ..Target::of(&read)
    };
    assert_eq!(ending.exit, Exit::Retire(target));
    assert_eq!(ending.role, Some(Role::Restart), "premise: the role read");
    assert_eq!(
        Target::of(&shard_now(&world.store)),
        target,
        "the resume's own bump"
    );
    let refused = Part {
        kind: Some(RecoveryKind::Fresh),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(RecoveryCheck::Write),
        next: Some(RecoveryNext::Flip),
        store: None,
        attempts: Some(2),
        age_us: Some(100),
    };
    let entry = VolumeEntry {
        recovery: refused,
        ..early_end::early(Phase::Parked, Label::Retire)
    };
    assert!(
        entry.tenure.is_none() && entry.serving.is_none() && !entry.flip,
        "premise: the entry written out names no tenure, no serving state and no flip"
    );
    let parked = requested(target, entry);
    assert_eq!(
        *found.borrow(),
        [Some(parked), Some(parked)],
        "what each call of the park found in the cell"
    );
    assert_eq!(
        (calls.get(), ending.unreceived.as_deref()),
        (0, None),
        "a resumed fresh attempt's request is handed to no intake"
    );
    assert_eq!(
        (&ran.events[..], ending.left),
        (&["told", "stop", "park", "park"][..], Some(Exit::Stopped)),
        "the park runs to its stop request"
    );
    assert!(ending.unpublished.is_none());
}

/// A request to retire whose status its park would offer reaches nobody where the caller's stop fails. The
/// history is the one of the case above, with a stop that is not proven behind each of its two starts: the fresh
/// role whose connect refuses behind its bump, and the restart role's resumed first acquisition, whose
/// activation write fails behind its own bump. Each start ends on a request to retire for which [`begin`] built a
/// parked status, and the exit names the request's target, written out here at `E = 1` and at `E = 2`. No park
/// follows a stop that failed, so nothing offers that status: the caller's park is never called, the cell still
/// holds the run's `Starting` status, and the end hands no status back unpublished. A request with a status of its
/// own goes to no intake either, whatever the stop answered: the caller's intake, which counts its calls and
/// refuses, is never called, and the end holds no unreceived request. The case fails on a driver that parks
/// behind a stop that failed, where the cell holds the request's parked status, and on one that hands such a
/// request to the intake.
#[test]
fn a_request_that_is_its_park_s_reaches_nobody_behind_a_stop_that_is_not_proven() {
    let world = World::fresh();
    let read = Target::of(&shard_now(&world.store));
    assert_eq!(
        read.attempts, 0,
        "premise: no bump ahead of the first start"
    );
    let holder = *inputs().holder();
    let starting = Status::idle(inputs().shard(), holder.volume, run(2), Phase::Starting);
    let log = fresh_tests::Log::default();
    let first = Drive {
        refused: Some(SpdkAttachError::Connect),
        ..Drive::plain()
    };
    let resumed = Drive {
        records: Some(fresh_tests::holding(&log, fresh_tests::local_record())),
        faults: behind_the_look([Some(Fault::Status(DeviceStatus::Nvme(0x02 << 1)))]),
        ..Drive::plain()
    };
    // Each start: the role its records name, its drive, and the `E` its own bump leaves, which its request names.
    for (role, drive, attempts) in [(Role::Fresh, first, 1), (Role::Restart, resumed, 2)] {
        let link = Link::default();
        let (intake, calls) = counting_intake();
        let drive = Drive {
            intake,
            unproven: true,
            ..drive
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("the role runs its sequence");
        let target = Target { attempts, ..read };
        assert_eq!(
            (ending.role, ending.exit),
            (Some(role), Exit::Retire(target)),
            "{role:?}: the exit names the request's target"
        );
        assert_eq!(
            (&ran.events[..], ending.stopped, ending.left),
            (&["told", "stop"][..], Stopped::Custody(Err(())), None),
            "{role:?}: the stop runs once and fails, and no call of the park follows it"
        );
        assert_eq!(
            (link.status.take(), ending.unpublished),
            (Some(starting), None),
            "{role:?}: no status of the request is offered to the cell or handed back"
        );
        assert_eq!(
            (calls.get(), ending.unreceived),
            (0, None),
            "{role:?}: a request with a status of its own is handed to no intake"
        );
    }
}

/// A restart role's resumed first acquisition whose Acquire passes its deadline asks to retire at the tenure of
/// the resume's own bump, and the request is the park's and no intake's, as every request of a fresh acquisition
/// is. The history is the one of the cases above: a fresh role whose connect refuses behind its bump leaves the
/// record at `E = 1` with nobody registered. The registry then answers three commands of the restart's start,
/// its Report, the resume's Report and its Register, and no fourth, so the resume's Acquire ends at its step's
/// deadline: the open's cause reads the fresh check `acquire` under `Cause::Late`, and the fencer keeps its table,
/// which the caller's stop refuses. No park follows a stop that is not proven, and the request goes to no intake:
/// the caller's intake, which counts its calls and refuses, is never called, and the end holds no unreceived
/// request. The case fails on a driver that knows a resumed acquisition by an unwrapped fresh cause alone, which
/// takes this request for a restart's own and hands it to the intake.
#[test]
fn a_resumed_attempt_whose_acquire_passes_its_deadline_asks_to_retire_and_reaches_no_intake() {
    let world = World::fresh();
    let first = Drive {
        refused: Some(SpdkAttachError::Connect),
        ..Drive::plain()
    };
    let began = incarnation(&world, &Link::default(), first);
    let began = began.ending.expect("a fresh role runs its sequence");
    assert!(matches!(began.exit, Exit::Retire(_)), "{:?}", began.exit);
    let read = shard_now(&world.store);
    assert_eq!(
        (read.attempts, commands(&world.registry).len()),
        (1, 0),
        "premise: the first start ended behind its bump with no reservation command issued"
    );
    world.registry.borrow_mut().budget = Some(3);
    let link = Link::default();
    let (intake, calls) = counting_intake();
    let log = fresh_tests::Log::default();
    let drive = Drive {
        records: Some(fresh_tests::holding(&log, fresh_tests::local_record())),
        intake,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let target = Target {
        attempts: 2,
        ..Target::of(&read)
    };
    assert_eq!(
        (ending.role, &ending.exit),
        (Some(Role::Restart), &Exit::Retire(target)),
        "the request names the tenure of the resume's own bump"
    );
    let acquire = fresh::Check::Acquire(crate::failover::restart::Failed(None));
    assert_eq!(
        ending.open,
        Opening::Refused(Cause::Late(Box::new(Cause::Fresh(acquire)))),
        "premise: the Acquire passed its deadline"
    );
    assert_eq!(
        commands(&world.registry),
        ["report", "report", "register", "acquire"]
    );
    assert_eq!(
        (ending.stopped, ending.left),
        (Stopped::Custody(Err(())), None),
        "the stop refuses the fencer's table, and no park follows it"
    );
    assert_eq!(
        (calls.get(), ending.unreceived.as_deref()),
        (0, None),
        "a resumed fresh attempt's request is handed to no intake"
    );
}

/// The control of the restart's handover: a restart refused with no request to retire hands its caller nothing.
/// The owner's attach has ended here, as a handoff's target finds it whose attach ended inside the transfer, so
/// the restart refuses at its record reads and parks. The intake is never called and the end holds no request;
/// the park's first period takes the `Starting` status from the cell and its second finds the cell empty.
#[test]
fn an_ended_handoff_target_that_refuses_its_restart_publishes_nothing_and_hands_over_no_diagnostic()
{
    let (world, link) = (ended_attach(), Link::default());
    let calls = Rc::new(Cell::new(0_u32));
    let called = Rc::clone(&calls);
    let found = RefCell::new(Vec::new());
    let mut park = || {
        let phase = link.status.take().map(|status| status.phase);
        found.borrow_mut().push(phase);
    };
    let drive = Drive {
        intake: Box::new(move |_| {
            called.set(called.get() + 1);
            true
        }),
        park: &mut park,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let check = restart::Check::Local(restart::Local::Ended);
    assert_eq!(ending.exit, Exit::Refused(Refusal::Restart(check)));
    assert_eq!((calls.get(), ending.unreceived), (0, None));
    assert_eq!(*found.borrow(), [Some(Phase::Starting), None]);
    assert_eq!(
        (&ran.events[..], ending.left),
        (&["told", "stop", "park", "park"][..], Some(Exit::Stopped))
    );
    assert!(ending.unpublished.is_none());
}

/// How the drain of a volume in custody goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drain {
    /// The first close quiesces.
    Quiesces,
    /// The turn clock unwinds at the reading the drain starts at, ahead of the first close.
    ClockUnwinds,
    /// The driver unwinds in the pick of the first close.
    CloseUnwinds,
}

/// A bring-up that ends short with its volume in custody releases the volume down to its driver only behind a
/// drain that quiesced: the caller's stop then takes the driver. Where the drain unwinds, at its first clock
/// reading or in the driver under its first close, the stop takes the same volume with no progress, and the
/// incarnation makes no driver call behind the one that unwound: a consuming release would close the volume
/// once more, on a driver that already unwound, outside every unwind boundary.
#[test]
fn a_volume_in_custody_is_released_only_behind_a_drain_that_quiesced() {
    for drain in [Drain::Quiesces, Drain::ClockUnwinds, Drain::CloseUnwinds] {
        let (world, link) = (World::warm(false), Link::default());
        let calls = Rc::new(Cell::new(None));
        let armed = Rc::clone(&calls);
        let drive = Drive {
            crowded: true,
            drain: Box::new(move |control, reading| {
                if reading != 1 {
                    return;
                }
                armed.set(Some(control.driver_calls()));
                match drain {
                    Drain::Quiesces => {}
                    Drain::ClockUnwinds => {
                        std::panic::resume_unwind(Box::new("the turn clock unwound"))
                    }
                    Drain::CloseUnwinds => control.unwind_next(Some(Unwind::Pick)),
                }
            }),
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert!(
            matches!(&ending.exit, Exit::Fault(fault) if fault.starts_with("storage")),
            "{drain:?}: {:?}",
            ending.exit
        );
        assert_eq!(
            ending.fallback,
            Some(Fell::Back(Fallback::Kept)),
            "{drain:?}"
        );
        assert_eq!(ran.events, ["short", "told", "stop"], "{drain:?}");
        let before = calls.get().expect("the drain read its clock");
        let (custody, stopped) = match drain {
            Drain::Quiesces => (Handed::Driver, Ok(())),
            // The clock unwound ahead of every driver call of the drain.
            Drain::ClockUnwinds => (Handed::Volume(None, before), Err(())),
            // The pick that unwound is the drain's one driver call.
            Drain::CloseUnwinds => (Handed::Volume(None, before + 1), Err(())),
        };
        assert_eq!(ran.custody, Some(custody), "{drain:?}");
        assert_eq!(
            (ending.stopped, ending.left),
            (Stopped::Custody(stopped), None),
            "{drain:?}"
        );
    }
}

/// The last driver call of a custody's release runs inside an unwind boundary. The consuming release of a volume
/// behind a drain that quiesced, and the last shutdown of an owner's teardown, each close the volume once more,
/// which picks from the driver. Where that pick unwinds, the incarnation still ends through its one exit,
/// [`Rerun::Unwound`]: the caller is told of its open, its stop runs once with what the unwind left, the
/// transport behind a volume's release and nothing behind an owner's shutdown, the lane ends, the client
/// returns, and no driver call follows the pick that unwound. An owner whose duties were not built tears down
/// the same way, and ends unwound whatever fault kept the duties from their build.
#[test]
fn a_release_whose_last_driver_call_unwinds_ends_unwound_through_the_stop() {
    // A volume in custody: the drain's first close quiesces with one pick, and the pick of the release's close
    // unwinds.
    let (world, link) = (World::warm(false), Link::default());
    let calls = Rc::new(Cell::new(None));
    let armed = Rc::clone(&calls);
    let drive = Drive {
        crowded: true,
        drain: Box::new(move |control, reading| {
            if reading == 1 {
                armed.set(Some(control.driver_calls()));
                control.unwind_after(1, Some(Unwind::Pick));
            }
        }),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(ending.exit, Exit::Rerun(Rerun::Unwound));
    // The refused open keeps the bring-up's cause: the unwind of the release changes the exit alone.
    assert!(
        matches!(&ending.open, Opening::Refused(cause) if *cause != Cause::Exit(ending.exit.clone())),
        "{:?}",
        ending.open
    );
    assert_eq!(ran.opened.as_ref(), Some(&ending.open));
    assert_eq!(ending.fallback, Some(Fell::Back(Fallback::Kept)));
    assert_eq!(ran.events, ["short", "told", "stop"]);
    let before = calls.get().expect("the drain read its clock");
    assert_eq!(ran.custody, Some(Handed::Unwound(true, before + 2)));
    assert_eq!(
        (ending.stopped, ending.left),
        (Stopped::Custody(Err(())), None)
    );
    assert!(ending.client.is_some());

    // An owner behind a served tenure: the teardown's close quiesces with one pick, and the pick of the last
    // shutdown's release unwinds. The reading that arms it is the teardown's first, the first one that reads
    // the stop request set.
    let (world, link) = (World::warm(false), Link::default());
    let calls = Rc::new(Cell::new(None));
    let armed = Rc::clone(&calls);
    let drive = Drive {
        reading: Box::new(move |_, control, stop| {
            if stop.load(Ordering::Acquire) && armed.get().is_none() {
                armed.set(Some(control.driver_calls()));
                control.unwind_after(1, Some(Unwind::Pick));
            }
        }),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(ending.exit, Exit::Rerun(Rerun::Unwound));
    assert!(
        matches!(ending.open, Opening::Warm(..)),
        "{:?}",
        ending.open
    );
    assert_eq!(ran.events, ["told", "turn", "stop", "lane"]);
    let before = calls.get().expect("the teardown read its clock");
    assert_eq!(ran.custody, Some(Handed::Unwound(false, before + 2)));
    assert_eq!(
        (ending.stopped, ending.left),
        (Stopped::Custody(Err(())), None)
    );
    assert!(ending.client.is_some());

    // An owner whose duties were not built, behind a lane that failed to start: the teardown's first reading is
    // the first one behind the lane's start, its close quiesces with one pick, and the pick of the last
    // shutdown's release unwinds. The refused open keeps the lane's fault as its cause, and the exit is the
    // unwind's.
    let (world, link) = (World::warm(false), Link::default());
    let calls = Rc::new(Cell::new(None));
    let armed = Rc::clone(&calls);
    let started = Rc::new(Cell::new(false));
    let starting = Rc::clone(&started);
    let drive = Drive {
        start: Start::Fails,
        started: Box::new(move || starting.set(true)),
        reading: Box::new(move |_, control, _| {
            if started.get() && armed.get().is_none() {
                armed.set(Some(control.driver_calls()));
                control.unwind_after(1, Some(Unwind::Pick));
            }
        }),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(ending.exit, Exit::Rerun(Rerun::Unwound));
    let fault = Exit::Fault("lane WouldBlock".to_owned());
    assert_eq!(ending.open, Opening::Refused(Cause::Exit(fault)));
    assert_eq!(ran.opened.as_ref(), Some(&ending.open));
    assert_eq!(ran.events, ["told", "stop"]);
    let before = calls.get().expect("the teardown read its clock");
    assert_eq!(ran.custody, Some(Handed::Unwound(false, before + 2)));
    assert_eq!(
        (ending.stopped, ending.left),
        (Stopped::Custody(Err(())), None)
    );
    assert!(
        ending.client.is_some(),
        "the client the failed start left in its place returns"
    );
}

/// A park waits in the role its incarnation's outcome implies, and judges its first role read by that role as
/// it judges every later one. A fresh acquisition
/// whose bump was acknowledged waits as a restart role, which is the role its first read names, and stays. Behind
/// a served tenure the park waits as a restart role: a first read that names the host standby or in no role
/// leaves with no period passed.
#[test]
fn a_park_waits_in_the_role_its_outcome_implies_and_judges_its_first_read_by_it() {
    for commit in [true, false] {
        let (world, link) = (World::fresh(), Link::default());
        for _ in 0..5 {
            world.store.schedule(Arm::Pass);
        }
        fresh_tests::lose_first_bump(&world.store, Arm::Timeout { commit });
        let ran = incarnation(&world, &link, Drive::plain());
        let ending = ran.ending.expect("a fresh role runs its sequence");
        let unknown = Cause::Fresh(fresh::Check::Bump(StoreError::Unknown));
        assert_eq!(ending.open, Opening::Refused(unknown), "{commit}");
        assert!(
            matches!(ending.exit, Exit::Retire(target) if target.attempts == 0),
            "{commit}: {:?}",
            ending.exit
        );
        assert_eq!(shard_now(&world.store).attempts, u32::from(commit));
        let (left, periods): (_, &[_]) = match commit {
            true => (Exit::Rerun(Rerun::RoleChanged), &[]),
            false => (Exit::Stopped, &["park", "park"]),
        };
        assert_eq!(ending.left, Some(left), "{commit}");
        assert_eq!(
            ran.events,
            [&["told", "stop"], periods].concat(),
            "{commit}"
        );
    }

    // The bump of unknown reply did not commit, and a commit of the same bump lands inside the park's first
    // period: the park's next read names the host for a restart, and the park leaves behind that one period.
    let (world, link) = (World::fresh(), Link::default());
    for _ in 0..5 {
        world.store.schedule(Arm::Pass);
    }
    fresh_tests::lose_first_bump(&world.store, Arm::Timeout { commit: false });
    let late = world.store.clone();
    let mut lands = move || {
        rewrite(&late, |record| ShardRecord {
            attempts: 1,
            ..record
        });
    };
    let drive = Drive {
        park: &mut lands,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a fresh role runs its sequence");
    assert_eq!(ending.left, Some(Exit::Rerun(Rerun::RoleChanged)));
    assert_eq!(ran.events, ["told", "stop", "park"]);

    let (world, link) = (World::fresh(), Link::default());
    let drive = Drive {
        refused: Some(SpdkAttachError::Connect),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a fresh role runs its sequence");
    assert!(
        matches!(ending.exit, Exit::Retire(target) if target.attempts == 1),
        "an acknowledged bump: {:?}",
        ending.exit
    );
    assert_eq!(ending.left, Some(Exit::Stopped));
    assert_eq!(ran.events, ["told", "stop", "park", "park"]);

    for standby in [false, true] {
        let (world, link) = (World::warm(false), Link::default());
        let moved = world.store.clone();
        let drive = Drive {
            exit: Some(Exit::Retired),
            stopping: Box::new(move || {
                rewrite(&moved, |record| ShardRecord {
                    owner: c_host(),
                    standby: standby.then_some(record.owner),
                    ..record
                });
            }),
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert_eq!(
            (ending.exit, ending.left),
            (Exit::Retired, Some(Exit::Rerun(Rerun::RoleChanged))),
            "{standby}"
        );
        assert_eq!(ran.events, ["told", "turn", "stop", "lane"], "{standby}");
    }
}

/// The serving inputs of a tenure that takes the link builder and a listing that names a foreign attachment on
/// the volume, so the duties' poll retires the tenure.
fn retiring() -> Serving {
    let holder = *inputs().holder();
    let listed = vec![holder.instance.as_str().to_owned(), "i-0foreign".to_owned()];
    let plane = crate::failover::sim::Plane {
        listed: BTreeMap::from([(holder.volume, listed)]),
        down: 0,
    };
    Serving {
        plane: Some(Plane(Box::new(plane))),
        ..linked()
    }
}

/// A tenure its duties retire parks on the status of the turn that ended it, which keeps that turn's entry with
/// its flip flag.
#[test]
fn a_tenure_its_duties_retire_parks_on_the_status_of_its_last_turn() {
    let (world, link) = (World::warm(false), Link::default());
    let drive = Drive {
        hooked: Some(Box::new(|_| None)),
        serving: retiring(),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(matches!(ending.exit, Exit::Retire(_)), "{:?}", ending.exit);
    assert_eq!(ending.left, Some(Exit::Stopped));
    let parked = link.status.take().expect("the parked status");
    assert_eq!(
        (parked.phase, parked.ended),
        (Phase::Parked, Some(Label::from(&ending.exit)))
    );
    let entry = parked
        .entry
        .expect("the parked status keeps its last turn's entry");
    assert_eq!((entry.serving, entry.flip), (Some(State::Withdrawn), true));
}

/// The link side's hold of a status cell, which refuses every publication until it drops.
type Hold = Box<dyn std::ops::Deref<Target = Option<Status>>>;

/// A tenure the caller's hook ends parks on the status of that turn, built behind the hook: its parked status
/// carries the turn's entry, as the owner's state stood when the hook returned. The hook ends the tenure with an
/// exit of its own, or it withdraws the authority and returns none, so the owner's state names the request to
/// retire. The cell takes the parked status, or the link side holds the cell from the lane's start and the parked
/// status returns unpublished with the same entry.
#[test]
fn a_tenure_its_hook_ends_parks_on_the_status_of_that_turn_behind_the_hook() {
    for (detached, held) in [(false, false), (false, true), (true, false), (true, true)] {
        let world = World::warm(false);
        let link: &'static Link = Box::leak(Box::default());
        let hold: Rc<RefCell<Option<Hold>>> = Rc::default();
        let holding = Rc::clone(&hold);
        let drive = Drive {
            exit: (!detached).then_some(Exit::Retired),
            detached,
            entered: true,
            started: Box::new(move || {
                if held {
                    *holding.borrow_mut() = Some(Box::new(link.status.hold()));
                }
            }),
            ..Drive::plain()
        };
        let ran = incarnation(&world, link, drive);
        drop(hold.borrow_mut().take());
        let ending = ran.ending.expect("a restart role runs its sequence");
        let row = (detached, held);
        match detached {
            true => assert!(matches!(ending.exit, Exit::Retire(_)), "{row:?}"),
            false => assert_eq!(ending.exit, Exit::Retired, "{row:?}"),
        }
        assert_eq!(ending.left, Some(Exit::Stopped), "{row:?}");
        let parked = match held {
            true => *(ending.unpublished).expect("the parked status returns unpublished"),
            false => {
                assert!(ending.unpublished.is_none(), "{row:?}");
                link.status.take().expect("the cell took the parked status")
            }
        };
        assert_eq!(
            (parked.phase, parked.ended),
            (Phase::Parked, Some(Label::from(&ending.exit))),
            "{row:?}"
        );
        let entry =
            (parked.entry).expect("the parked status keeps the entry of the turn the hook ended");
        let behind = match detached {
            true => (Some(State::Withdrawn), true),
            false => (Some(State::Serving), false),
        };
        assert_eq!((entry.serving, entry.flip), behind, "{row:?}");
        let read = Target::of(&shard_now(&world.store));
        assert_eq!(
            parked.target,
            Some(read),
            "{row:?}: the record the tenure read"
        );
    }
}

/// A turn the duties ended whose hook then leaves the owner in a state that names another exit ends on that
/// exit, which outranks the duties', and parks on the status of that state: the ending status is built again
/// behind the hook and replaces the one the duties built ahead of it. The store log unwinds under a job of the
/// duties once the owner has an entry to report, which ends that turn [`Rerun::Unwound`] for the duties with a
/// `Serving` entry and no flip flag; the hook of the same turn withdraws the authority for a recorded force
/// detach, so the turn's exit is the request to retire and the park's entry is the withdrawn one, with its flip
/// flag. The cell takes the parked status, or the link side holds the cell from the lane's start and the parked
/// status returns unpublished with the same entry. The job that unwound withdrew the store client, so the park
/// ends at its first role read, behind its first publication. In a third row the link side holds the cell from
/// the lane's start and frees it inside the hook of that turn: the cell refused the status the duties built and
/// takes the one built behind the hook, which leaves no refused copy behind it, so the status the cell holds at
/// the caller's stop is the one of the state the hook left, and no hand-over put the older one in its place.
#[test]
fn a_hook_that_changes_the_exit_of_a_turn_the_duties_ended_parks_on_the_status_behind_the_hook() {
    for (held, freed) in [(false, false), (true, false), (true, true)] {
        let (world, log) = (World::warm(false), MemLog::default());
        let link: &'static Link = Box::leak(Box::default());
        let hold: Rc<RefCell<Option<Hold>>> = Rc::default();
        let (holding, freeing) = (Rc::clone(&hold), Rc::clone(&hold));
        let (unwinding, settled) = (log.clone(), log.clone());
        let ended = Rc::new(Cell::new(false));
        let fired = Rc::clone(&ended);
        let withdraws = move |open, _| {
            if open != Open::Stopped {
                unwinding.unwind.set(true);
                return Vec::new();
            }
            settled.unwind.set(false);
            fired.set(true);
            if freed {
                drop(freeing.borrow_mut().take());
            }
            vec![Event::Withdraw(Withdrawal::ForceDetach)]
        };
        let stopped = Rc::new(Cell::new(None));
        let taking = Rc::clone(&stopped);
        let drive = Drive {
            log,
            entered: true,
            applying: Some(Box::new(withdraws)),
            started: Box::new(move || {
                if held {
                    *holding.borrow_mut() = Some(Box::new(link.status.hold()));
                }
            }),
            stopping: Box::new(move || {
                if freed {
                    taking.set(link.status.take());
                }
            }),
            ..Drive::plain()
        };
        let ran = incarnation(&world, link, drive);
        drop(hold.borrow_mut().take());
        let ending = ran.ending.expect("a restart role runs its sequence");
        let row = (held, freed);
        assert!(
            ended.get(),
            "{row:?}: the duties ended a turn ahead of its hook"
        );
        assert!(
            matches!(ending.exit, Exit::Retire(_)),
            "{row:?}: {:?}",
            ending.exit
        );
        assert_eq!(
            ending.left,
            Some(Exit::Rerun(Rerun::Records)),
            "{row:?}: the park's first role read fails on the withdrawn client"
        );
        if freed {
            let last = stopped.take().expect("the cell holds a status at the stop");
            let entry = last
                .entry
                .expect("the entry of the turn that ended the tenure");
            assert_eq!(
                (last.phase, entry.serving, entry.flip),
                (Phase::Withdrawn, Some(State::Withdrawn), true),
                "{row:?}: the status built behind the hook, which the freed cell took"
            );
        }
        let parked = match held && !freed {
            true => *(ending.unpublished).expect("the parked status returns unpublished"),
            false => {
                assert!(ending.unpublished.is_none(), "{row:?}");
                link.status.take().expect("the cell took the parked status")
            }
        };
        assert_eq!(
            (parked.phase, parked.ended),
            (Phase::Parked, Some(Label::from(&ending.exit))),
            "{row:?}"
        );
        let entry =
            (parked.entry).expect("the parked status keeps the entry built behind the hook");
        assert_eq!(
            (entry.serving, entry.flip),
            (Some(State::Withdrawn), true),
            "{row:?}: the entry of the state the hook left"
        );
    }
}

/// A serving clock that reads what a case set it to.
#[derive(Clone, Default)]
struct Set(Rc<Cell<u64>>);

impl ServingClock for Set {
    fn now_us(&self) -> Option<u64> {
        Some(self.0.get())
    }
}

/// What the status cell held of a tenure whose duties ended a turn unwound while the owner served, with the
/// hook of that turn applying to the authority the events `events` returns for the withhold's inputs as the
/// duties left them: the tenure's exit, the status the hook took from the cell ahead of its events, which is
/// the duties' build, and the status the cell held at the caller's stop, which is a build behind the hook. The
/// serving clock reads zero until the hook arms the unwind and `late_us` from then on, so the duties' last
/// refresh of the withhold is `late_us` old at the turn they end.
fn ended_unwound_applying(
    late_us: u64,
    mut events: impl FnMut(Withhold) -> Vec<Event> + 'static,
) -> (Exit, Option<Status>, Option<Status>) {
    let (world, log) = (World::warm(false), MemLog::default());
    let link: &'static Link = Box::leak(Box::default());
    let (unwinding, settled) = (log.clone(), log.clone());
    let built = Rc::new(Cell::new(None));
    let (taken, stopped) = (Rc::clone(&built), Rc::new(Cell::new(None)));
    let taking = Rc::clone(&stopped);
    let clock = Set::default();
    let late = clock.clone();
    let applies = move |open, withhold| {
        if open != Open::Stopped {
            unwinding.unwind.set(true);
            late.0.set(late_us);
            return Vec::new();
        }
        settled.unwind.set(false);
        taken.set(link.status.take());
        events(withhold)
    };
    let drive = Drive {
        log,
        entered: true,
        applying: Some(Box::new(applies)),
        stopping: Box::new(move || taking.set(link.status.take())),
        clock: Box::new(clock),
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(ending.unpublished.is_none(), "{:?}", ending.unpublished);
    (ending.exit, built.take(), stopped.take())
}

/// [`ended_unwound_applying`] with a hook that withdraws the authority for `withdrawal`, under a serving clock
/// that stands at zero.
fn ended_unwound_under(withdrawal: Option<Withdrawal>) -> (Exit, Option<Status>, Option<Status>) {
    ended_unwound_applying(0, move |_| {
        withdrawal.map(Event::Withdraw).into_iter().collect()
    })
}

/// A hook that withdraws the authority on the turn the duties ended, for a cause that names no exit, leaves the
/// turn's exit the duties' and has the status built again: the duties end the turn unwound while the owner
/// serves, so their status reads `Serving` with no withdrawal, and the hook of that turn withdraws for an unheld
/// registrant, which the owner's state answers with no exit. The status the cell holds at the caller's stop is
/// the one of the state the hook left: `Withdrawn`, with that cause and no flip flag.
#[test]
fn a_hook_that_withdraws_for_no_exit_on_a_turn_the_duties_ended_has_the_status_built_behind_it() {
    let (exit, built, last) = ended_unwound_under(Some(Withdrawal::Unheld));
    assert_eq!(exit, Exit::Rerun(Rerun::Unwound), "the duties' exit");
    let built = built.expect("the cell took the status the duties built");
    let entry = built.entry.expect("the duties' status has an entry");
    assert_eq!(
        (built.phase, entry.serving, entry.withdrawal, entry.flip),
        (Phase::Serving, Some(State::Serving), None, false),
        "the duties' build, ahead of the hook"
    );
    let last = last.expect("the status built behind the hook");
    let entry = last.entry.expect("the status behind the hook has an entry");
    assert_eq!(
        (last.phase, entry.serving, entry.withdrawal, entry.flip),
        (
            Phase::Withdrawn,
            Some(State::Withdrawn),
            Some(Withdrawal::Unheld.into()),
            false
        ),
        "the state the hook left"
    );
}

/// A hook that changes nothing on the turn the duties ended leaves their status as the tenure's last one, built
/// and published once: the hook takes the duties' status from the cell, and the cell holds none at the caller's
/// stop.
#[test]
fn a_hook_that_changes_nothing_on_a_turn_the_duties_ended_leaves_their_status_built_once() {
    let (exit, built, last) = ended_unwound_under(None);
    assert_eq!(exit, Exit::Rerun(Rerun::Unwound), "the duties' exit");
    let built = built.expect("the cell took the status the duties built");
    assert_eq!(built.phase, Phase::Serving);
    assert_eq!(last, None, "no status was built behind the hook");
}

/// A hook that closes the window on the turn the duties ended has the status built again, though the serving
/// machine keeps its state, its withdrawal cause and its flip request: the duties end the turn unwound while
/// the owner serves and its read gate admits, so their entry reads no refusal, and the hook of that turn
/// expires the window at the serving clock's reading. The status the cell holds at the caller's stop is built
/// behind the hook, still `Serving`, and its entry carries the read gate's refusal.
#[test]
fn a_hook_that_expires_the_window_on_a_turn_the_duties_ended_has_the_status_built_behind_it() {
    let (exit, built, last) = ended_unwound_applying(0, |_| vec![Event::Expire { now: 0 }]);
    assert_eq!(exit, Exit::Rerun(Rerun::Unwound), "the duties' exit");
    let built = built.expect("the cell took the status the duties built");
    let entry = built.entry.expect("the duties' status has an entry");
    assert_eq!(
        (built.phase, entry.serving, entry.refusal, entry.withheld),
        (Phase::Serving, Some(State::Serving), None, false),
        "the duties' build, ahead of the hook"
    );
    // The tenure's last status: the one built behind the hook, and the duties' own where none was.
    let last = last.unwrap_or(built);
    let entry = last.entry.expect("the tenure's last status has an entry");
    assert_eq!(
        (last.phase, entry.serving, entry.withdrawal, entry.flip),
        (Phase::Serving, Some(State::Serving), None, false),
        "the hook changed no state, no withdrawal cause and no flip request"
    );
    assert_eq!(
        (entry.refusal, entry.withheld),
        (Some(crate::failover::report::Refusal::Admission), false),
        "the tenure's last entry carries the refusal of the window the hook closed"
    );
}

/// A hook that moves the withhold's inputs on the turn the duties ended has the status built again. The serving
/// clock stands more than `W` past the duties' last refresh at that turn, with no failed read and no peer's read
/// recorded, so the duties' entry is not withheld; the hook records a failed read behind the refresh and a
/// peer's read more than `M` behind that, which withholds at the same reading. The status the cell holds at
/// the caller's stop is built behind the hook and its entry is withheld, with no refusal. In the control row
/// the hook applies the peer's read time the withhold already holds, which changes no input: the duties'
/// status stands, built and published once, under the same clock.
#[test]
fn a_hook_that_moves_the_withhold_s_inputs_on_a_turn_the_duties_ended_has_the_status_built_behind_it()
 {
    use crate::failover::withhold::{M_US, W_US};
    for moves in [true, false] {
        let (exit, built, last) = ended_unwound_applying(2 * W_US, move |withhold| {
            let refreshed = withhold.refreshed_at().expect("the duties' refresh");
            assert_eq!(
                (withhold.failed_at(), withhold.peer_read_at(), refreshed),
                (None, None, 0),
                "premise: a refresh at the clock's zero, no failed read and no peer's read"
            );
            let failed = refreshed + 1;
            match moves {
                true => vec![
                    Event::ReadFailed { sent_at: failed },
                    Event::Peer {
                        read_at: Some(failed + M_US + 1),
                    },
                ],
                false => vec![Event::Peer { read_at: None }],
            }
        });
        assert_eq!(exit, Exit::Rerun(Rerun::Unwound), "{moves}");
        let built = built.expect("the cell took the status the duties built");
        let entry = built.entry.expect("the duties' status has an entry");
        assert_eq!(
            (built.phase, entry.serving, entry.refusal, entry.withheld),
            (Phase::Serving, Some(State::Serving), None, false),
            "{moves}: the duties' build, ahead of the hook"
        );
        if !moves {
            assert_eq!(last, None, "no status was built behind the hook");
            continue;
        }
        // The tenure's last status: the one built behind the hook, and the duties' own where none was.
        let last = last.unwrap_or(built);
        let entry = last.entry.expect("the tenure's last status has an entry");
        assert_eq!(
            (last.phase, entry.serving, entry.refusal, entry.withheld),
            (Phase::Serving, Some(State::Serving), None, true),
            "the tenure's last entry is withheld by the inputs the hook moved"
        );
    }
}

/// The point of a duties' exit runs once for a tenure the duties end, on the serving turn whose duties returned
/// the exit and ahead of the caller's hook on that turn: the store log unwinds under a job of the duties once the
/// owner has an entry to report, and the events that stand at the point are those ahead of that turn's hook. A
/// tenure that its hook's exit ends runs the point on no turn.
#[test]
fn the_point_of_a_duties_exit_runs_once_ahead_of_that_turn_s_hook_and_on_no_turn_the_hook_ends() {
    let (world, log, link) = (World::warm(false), MemLog::default(), Link::default());
    let unwinding = log.clone();
    let hooked = move |open| {
        unwinding.unwind.set(open != Open::Stopped);
        None
    };
    let drive = Drive {
        log,
        entered: true,
        hooked: Some(Box::new(hooked)),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(ending.exit, Exit::Rerun(Rerun::Unwound), "the duties' exit");
    let last = (ran.events.iter()).rposition(|event| *event == "turn");
    let last = last.expect("the tenure served a turn");
    assert_eq!(ran.duty_ends, [last], "{:?}", ran.events);

    let (world, link) = (World::warm(false), Link::default());
    let exit = Exit::Fault("the hook's".to_owned());
    let drive = Drive {
        exit: Some(exit.clone()),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(ending.exit, exit);
    assert!(ran.events.contains(&"turn"), "{:?}", ran.events);
    assert_eq!(ran.duty_ends, [0_usize; 0], "{:?}", ran.events);
}

/// A tenure that ends on its stop request publishes the status of the turn that read the request set, behind
/// the hook. The link side holds the cell from the lane's start, so the cell takes no status of the tenure's
/// turns. Where the hold lasts, that turn's status comes back unpublished with the turn's entry, for the
/// supervisor's hand-over; where the hold ends at the teardown's first reading, the hand-over puts that status
/// into the cell and none comes back. The exit is `Stopped`, and nothing parks.
#[test]
fn a_tenure_that_ends_on_its_stop_request_keeps_the_status_of_that_turn_for_the_hand_over() {
    for held in [true, false] {
        let world = World::warm(false);
        let link: &'static Link = Box::leak(Box::default());
        let hold: Rc<RefCell<Option<Hold>>> = Rc::default();
        let (holding, freeing) = (Rc::clone(&hold), Rc::clone(&hold));
        let drive = Drive {
            entered: true,
            started: Box::new(move || {
                *holding.borrow_mut() = Some(Box::new(link.status.hold()));
            }),
            closing: Box::new(move || {
                if !held {
                    drop(freeing.borrow_mut().take());
                }
            }),
            ..Drive::plain()
        };
        let ran = incarnation(&world, link, drive);
        drop(hold.borrow_mut().take());
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert_eq!(
            (&ending.exit, ending.left),
            (&Exit::Stopped, None),
            "{held}"
        );
        let last = match held {
            true => *(ending.unpublished).expect("the stop turn's status returns unpublished"),
            false => {
                assert!(ending.unpublished.is_none());
                link.status
                    .take()
                    .expect("the hand-over put the stop turn's status into the cell")
            }
        };
        let entry = (last.entry).expect("the status of the turn that read the stop request");
        assert_eq!(
            (last.phase, last.ended, entry.serving),
            (Phase::Serving, None, Some(State::Serving)),
            "{held}"
        );
        assert_eq!(
            (entry.recovery.kind, entry.recovery.attempts),
            (Some(RecoveryKind::Restart), Some(1)),
            "{held}: the status link holds the incarnation's recovery status, the restart's one attempt"
        );
    }
}

/// The held cell refuses the final turn's status until `closing` releases the hold. The tenure then publishes
/// that status to the cell before `stopping`.
#[test]
fn a_tenure_hands_the_status_of_its_last_turn_over_to_a_cell_that_is_free_again() {
    let world = World::warm(false);
    let link: &'static Link = Box::leak(Box::default());
    let held: Rc<RefCell<Option<Hold>>> = Rc::default();
    let (holding, releasing) = (Rc::clone(&held), Rc::clone(&held));
    let handed = Rc::new(Cell::new(None));
    let taking = Rc::clone(&handed);
    let drive = Drive {
        hooked: Some(Box::new(|_| None)),
        serving: retiring(),
        started: Box::new(move || {
            *holding.borrow_mut() = Some(Box::new(link.status.hold()));
        }),
        closing: Box::new(move || drop(releasing.borrow_mut().take())),
        stopping: Box::new(move || taking.set(link.status.take())),
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(matches!(ending.exit, Exit::Retire(_)), "{:?}", ending.exit);
    let last = handed.take().expect("the cell holds a status at the stop");
    assert_eq!((last.phase, last.run()), (Phase::Withdrawn, run(2)));
    let entry = last.entry.expect("the last turn's entry");
    assert_eq!((entry.serving, entry.flip), (Some(State::Withdrawn), true));
    let parked = link.status.take().expect("the parked status");
    assert_eq!(parked, last.parked(&ending.exit));
    assert!(ending.unpublished.is_none());
}

/// Each hand-over of a final status is tried as often as the caller's tries allow: a cell the link side holds at
/// the hand-over's first tries and frees behind them takes the status on a later try, and nothing returns
/// unpublished. The three hand-overs are a restart's held behind a bump of unknown reply, in [`begin`]; a
/// bring-up's held on a refused load whose clear the store refused, in [`settle`]; and a served tenure's, of the
/// status its last turn built behind the hook's exit and the held cell refused.
#[test]
fn a_final_status_the_cell_refuses_at_its_first_tries_is_handed_over_on_a_later_try() {
    for handing in ["held restart", "short bring-up", "served tenure"] {
        let link: &'static Link = Box::leak(Box::default());
        let world = World::warm(handing == "short bring-up");
        let ran = held_across(link, |mut hold| {
            let mut drive = Drive {
                tries: u32::MAX,
                ..Drive::plain()
            };
            match handing {
                "held restart" => {
                    for _ in 0..5 {
                        world.store.schedule(Arm::Pass);
                    }
                    world.store.schedule(Arm::Timeout { commit: true });
                    drive.connecting = hold;
                }
                "short bring-up" => {
                    let store = world.store.clone();
                    drive.short = Box::new(move || {
                        rewrite(&store, |record| ShardRecord {
                            standby: None,
                            ..record
                        });
                        hold();
                    });
                }
                _ => {
                    drive.entered = true;
                    drive.hooked = Some(Box::new(move |_| {
                        hold();
                        Some(Exit::Rerun(Rerun::Planned))
                    }));
                }
            }
            incarnation(&world, link, drive)
        });
        let ending = ran.ending.expect("a restart role runs its sequence");
        let (formed, status) = match handing {
            "held restart" => (
                matches!(ending.exit, Exit::Held { recovery } if recovery.attempts == 4),
                (Phase::Held, Some(Label::Held)),
            ),
            "short bring-up" => (
                matches!(ending.exit, Exit::Held { recovery } if recovery.attempts == 5),
                (Phase::Held, Some(Label::Held)),
            ),
            _ => (
                ending.exit == Exit::Rerun(Rerun::Planned),
                (Phase::Serving, None),
            ),
        };
        assert!(formed, "{handing}: {:?}", ending.exit);
        assert!(ending.unpublished.is_none(), "{handing}");
        let last = link.status.take().expect("the cell took the final status");
        assert_eq!(
            (last.phase, last.ended, last.run()),
            (status.0, status.1, run(2)),
            "{handing}"
        );
    }
}

/// A tenure whose last status the held cell refused returns it unpublished, unless the cell takes the parked
/// status of its park, which is built on that status. The link side holds the cell from the lane's start, and
/// lets it go in the caller's stop, in the park's first period, or never. Taken or returned, the parked status
/// carries the refused last turn's entry with its flip flag.
#[test]
fn a_parked_status_the_cell_takes_leaves_no_final_status_unpublished() {
    for released in [Some("stop"), Some("park"), None] {
        let world = World::warm(false);
        let link: &'static Link = Box::leak(Box::default());
        let held: Rc<RefCell<Option<Hold>>> = Rc::default();
        let (holding, at_stop, at_park) = (Rc::clone(&held), Rc::clone(&held), Rc::clone(&held));
        let mut park = move || {
            if released == Some("park") {
                drop(at_park.borrow_mut().take());
            }
        };
        let drive = Drive {
            hooked: Some(Box::new(|_| None)),
            serving: retiring(),
            started: Box::new(move || {
                *holding.borrow_mut() = Some(Box::new(link.status.hold()));
            }),
            stopping: Box::new(move || {
                if released == Some("stop") {
                    drop(at_stop.borrow_mut().take());
                }
            }),
            park: &mut park,
            ..Drive::plain()
        };
        let ran = incarnation(&world, link, drive);
        drop(held.borrow_mut().take());
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert!(
            matches!(ending.exit, Exit::Retire(_)),
            "{released:?}: {:?}",
            ending.exit
        );
        let parked = (link.status.take()).filter(|status| status.phase == Phase::Parked);
        assert_eq!(
            (ending.unpublished.is_none(), parked.is_some()),
            (released.is_some(), released.is_some()),
            "{released:?}"
        );
        let status = parked
            .or(ending.unpublished.map(|status| *status))
            .expect("the parked status is in the cell or returns unpublished");
        let entry = (status.entry).expect("the parked status keeps its last turn's entry");
        assert_eq!(
            (status.phase, entry.serving, entry.flip),
            (Phase::Parked, Some(State::Withdrawn), true),
            "{released:?}"
        );
    }
}

/// Lands another shard's name on the record of `volume`, by a raw write, as a writer outside this host makes it.
fn name_lands(store: &Shared, volume: VolumeId, another: crate::net::ownership::Shard) {
    let key = Key::Volume(volume);
    crate::host::duties::tests::rewrite::<VolumeRecord>(store, key, |held| VolumeRecord {
        shard: Some(another),
        ..held
    });
}

/// The park of one row of the case of a park's first role read that ends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ends {
    /// Behind a retired role over a retired volume: the park has no parked status.
    Retired,
    /// Behind a retired role whose role read returned another shard's name on the volume this host still owns
    /// as active: the park publishes its parked status from its start.
    Foreign,
    /// Behind a restart that met the name at step 1: the park takes its parked status at the one role read it
    /// judges, its first.
    Named,
    Reach,
}

/// A park whose first role read ends it passes no period. The caller's stop moves the shard record, so the
/// park's first read raises the watermark: with a log whose write unwinds the park ends [`Rerun::Unwound`], and
/// with a log whose write fails the client is withdrawn and the park ends [`Rerun::Records`]. Neither issues a
/// store request behind that read. The caller's stop takes the `Starting` status, so the cell is empty as the
/// park begins and holds behind the park what the park published alone. A retired role's park over a retired
/// volume has no parked status and publishes nothing. A retired role's park behind a role read of another
/// shard's name publishes its parked status as it begins, ahead of the read that ends it. The park of a restart
/// that met the name at step 1 takes its status at its first role read, and this
/// read returned it nothing: it publishes nothing. No status comes back unpublished in any row.
#[test]
fn a_park_whose_first_role_read_unwinds_or_fails_on_a_withdrawn_client_passes_no_period() {
    use crate::failover::single_reach::SingleReachCheck;
    use crate::failover::single_reach::tests::single;
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    let starting = Status::idle(shard, holder.volume, run(2), Phase::Starting);
    let parked = Status {
        ended: Some(Label::Retired),
        ..Status::idle(shard, holder.volume, run(2), Phase::Parked)
    };
    let of_reach = unheld_park::reach_parked(&holder, run(2), RecoveryKind::Fresh);
    let reach = Refusal::SingleReach(SingleReachCheck::Reach(Reach::Attached));
    // Whether the log's write unwinds, where it otherwise fails; the park; and what the cell holds behind it.
    let rows = [
        (true, Ends::Retired, None),
        (false, Ends::Retired, None),
        (true, Ends::Foreign, Some(parked)),
        (false, Ends::Foreign, Some(parked)),
        (true, Ends::Named, None),
        (false, Ends::Named, None),
        (true, Ends::Reach, Some(of_reach)),
        (false, Ends::Reach, Some(of_reach)),
    ];
    for (unwinds, park, published) in rows {
        let world = match park {
            Ends::Retired => World::retired(),
            Ends::Foreign => {
                let owned = ShardRecord {
                    standby: Some(c_host()),
                    ..fresh_tests::shard_record(0)
                };
                let stamped = VolumeRecord {
                    shard: Some(another),
                    ..fresh_tests::volume_record()
                };
                World {
                    store: fresh_tests::store(owned, stamped),
                    ..World::fresh()
                }
            }
            Ends::Named => World::warm(false),
            Ends::Reach => {
                let world = World::fresh();
                rewrite(&world.store, |record| single(record, Reach::Attached));
                world
            }
        };
        let (link, log) = (Rc::new(Link::default()), MemLog::default());
        let (armed, store, lands) = (log.clone(), world.store.clone(), world.store.clone());
        // A restart's vetting step lands the name ahead of step 1; a retired role calls no vetting step.
        let vet: Vet = Box::new(move |_, _, _, _| {
            name_lands(&lands, holder.volume, another);
            Ok(())
        });
        let (at_stop, stood) = (Rc::clone(&link), Rc::new(Cell::new(None)));
        let found = Rc::clone(&stood);
        let drive = Drive {
            log,
            vet,
            stopping: Box::new(move || {
                found.set(at_stop.status.take());
                rewrite(&store, |record| record);
                armed.unwind.set(unwinds);
                armed.fail.set(!unwinds);
            }),
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran
            .ending
            .expect("a retired role ends its incarnation, and a restart its sequence");
        let left = match unwinds {
            true => Rerun::Unwound,
            false => Rerun::Records,
        };
        let row = (unwinds, park);
        match park {
            Ends::Named => {
                assert!(
                    matches!(ending.exit, Exit::Retire(target) if target.attempts == 4),
                    "{row:?}: {:?}",
                    ending.exit
                );
                assert_eq!(
                    first_word(&ending.open),
                    "restart::Check::Volume",
                    "{row:?}: step 1 refuses the volume under the name"
                );
            }
            Ends::Retired | Ends::Foreign => assert_eq!(ending.exit, Exit::Retired, "{row:?}"),
            Ends::Reach => assert_eq!(ending.exit, Exit::Refused(reach.clone()), "{row:?}"),
        }
        assert_eq!(ending.left, Some(Exit::Rerun(left)), "{row:?}");
        assert_eq!(ran.events, ["told", "stop"], "{row:?}: no period passed");
        let requests = ran.recorder.take();
        assert!(
            matches!(
                requests[..],
                [Request::Read(Key::Volume(_)), Request::Read(Key::Shard(_))]
            ),
            "{row:?}: the one role read behind the stop: {requests:?}"
        );
        assert_eq!(
            stood.get(),
            Some(starting),
            "{row:?}: the stop took the Starting status"
        );
        assert_eq!(
            (link.status.take(), ending.unpublished),
            (published, None),
            "{row:?}: what the park published, and nothing unpublished"
        );
    }
}

/// A role read that fails ends the incarnation [`Rerun::Records`] behind its `Starting` status, with no device
/// touched and the store client returned.
#[test]
fn a_failed_role_read_ends_the_incarnation_with_a_rerun_and_no_device_command() {
    let (world, link) = (World::warm(false), Link::default());
    world
        .store
        .schedule(crate::storage::store::sim::Arm::Unavailable);
    let ran = incarnation(&world, &link, Drive::plain());
    let ending = ran.ending.expect("a failed role read ends the incarnation");
    let exit = Exit::Rerun(Rerun::Records);
    assert_eq!(ending.open, Opening::Refused(Cause::Exit(exit.clone())));
    assert_eq!((ending.exit, ending.stopped), (exit, Stopped::Nothing(())));
    assert!(commands(&world.registry).is_empty() && ending.client.is_some());
    let requests = ran.recorder.take();
    assert!(
        matches!(requests[..], [Request::Read(Key::Volume(_))]),
        "{requests:?}"
    );
}

#[test]
fn an_unnamed_role_publishes_starting_reads_its_role_and_waits_in_the_caller_s_park_to_its_stop() {
    let (world, link) = (World::warm(false), Link::default());
    rewrite(&world.store, |record| ShardRecord {
        owner: c_host(),
        standby: None,
        ..record
    });
    let phases = RefCell::new(Vec::new());
    let mut held = || {
        let status = *link.status.hold();
        phases
            .borrow_mut()
            .push(status.map(|status| (status.phase, status.run())));
    };
    let drive = Drive {
        park: &mut held,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let lines: Vec<String> = open_lines(&ran).into_iter().map(str::to_owned).collect();
    let ending = ran.ending.expect("an unnamed role's wait ends");
    assert_eq!(
        (ending.exit.clone(), ending.role, ending.left),
        (Exit::Stopped, Some(Role::Unnamed), None)
    );
    assert_eq!(ending.open, Opening::Refused(Cause::Exit(Exit::Stopped)));
    assert_eq!(ran.opened, Some(ending.open));
    assert_eq!(
        lines,
        ["open volume=vol-0123456789abcdef0 incarnation=3 refused Exit::Stopped"]
    );
    assert_eq!(
        ran.events,
        ["park", "park", "told"],
        "two view periods, then the refused open's report, and no stop"
    );
    assert_eq!((ending.stopped, ran.custody), (Stopped::Nothing(()), None));
    assert!(ending.client.is_some() && ending.unpublished.is_none());
    let numbered = Drive::plain().run;
    assert_eq!(
        phases.take(),
        [
            Some((Phase::Starting, numbered)),
            Some((Phase::Standby, numbered))
        ],
        "one Starting status, then the wait's status under the same run"
    );
    let requests = ran.recorder.take();
    assert!(
        matches!(
            requests[..],
            [
                Request::Read(Key::Volume(_)),
                Request::Read(Key::Shard(_)),
                Request::Read(Key::Volume(_)),
                Request::Read(Key::Shard(_))
            ]
        ),
        "begin's role read and the first view period's: {requests:?}"
    );
    assert!(commands(&world.registry).is_empty());
    let mut confirmed = RecoveryStatus::NO_ATTEMPT;
    confirmed.settle(world.pair(), crate::failover::report::Barrier::Settled);
    assert_eq!(ran.status, confirmed);
}

/// What [`begin`] left of an incarnation that ended ahead of a tenure.
struct Unstarted {
    exit: Exit,
    cause: Cause,
    unconnected: bool,
    /// The readings the turn clock took.
    reads: u32,
    /// The calls of the connect.
    connects: u32,
}

/// [`begin`] over `store` and `local`, with a connect that returns `refused` in place of a driver and a turn
/// clock that counts its readings.
fn started<R: HoldSource + HoldRecords>(
    store: impl crate::storage::store::Store,
    local: &mut R,
    refused: SpdkAttachError,
) -> Unstarted {
    started_under(store, local, refused, false)
}

/// [`started`] under a lookup of a host's instance that unwinds where `lookup_unwinds` says so.
fn started_under<R: HoldSource + HoldRecords>(
    store: impl crate::storage::store::Store,
    local: &mut R,
    refused: SpdkAttachError,
    lookup_unwinds: bool,
) -> Unstarted {
    use crate::storage::device::connect::Connected;
    let (arena, steps) = (arena_with(16, 9), Ticking::default());
    let mut plane = fresh_tests::plane();
    let (mut refusals, mut status) = (Refusals::default(), RecoveryStatus::NO_ATTEMPT);
    let link = Link::default();
    let announce = Announce {
        link: &link,
        run: run(2),
        ended: None,
        unsettled: false,
        tries: NonZeroU32::MIN,
        taken_us: 0,
    };
    let unbound = |_| {
        if lookup_unwinds {
            std::panic::resume_unwind(Box::new("the lookup unwound"));
        }
        None
    };
    let (reads, connects) = (Cell::new(0_u32), Cell::new(0_u32));
    let connect = || -> Connected<Reserving> {
        connects.set(connects.get() + 1);
        Err(ConnectError::Attach(refused))
    };
    let mut client = Client::open(store, MemLog::default()).unwrap();
    let begun = begin(
        (
            &HostGate::qualified(),
            &StandbyGate::qualified(),
            &Source::INITIAL,
        ),
        &announce,
        (
            &inputs(),
            &unbound,
            Execution::new([0; EXECUTION]),
            admitted,
        ),
        Sources {
            client: &mut client,
            local,
            plane: &mut plane,
            refusals: &mut refusals,
        },
        Device {
            connect,
            arena: &arena,
            clock: &steps,
            single: None,
        },
        Box::new(ZeroClock),
        (&mut status, || {
            reads.set(reads.get() + 1);
            0
        }),
        unwaited(),
    );
    let Begun::Ended(ended) = begun else {
        panic!("the incarnation acquired a tenure");
    };
    Unstarted {
        exit: ended.exit.clone(),
        cause: ended.cause.clone(),
        unconnected: matches!(ended.device, crate::host::fencer::Release::Unconnected),
        reads: reads.get(),
        connects: connects.get(),
    }
}

/// An end that builds no status takes no reading of the turn clock to date one: the reading that dates a status
/// is taken for an end that builds one, and for no other. A retired role ends ahead of its sequence with no
/// status of its own to date: with no wait for the initial take, as in this fixture, it takes one reading, the
/// start's, and calls no connect. The two other rows are controls,
/// each of an end that builds a status and takes a second reading to date it. A fresh acquisition whose connect
/// refuses ends with a request to retire, whose parked status the second reading dates. A restart whose connect
/// refuses ends held ahead of its bump, and the second reading dates the held status it hands over.
#[test]
fn an_end_that_builds_no_status_reads_the_turn_clock_at_its_start_alone() {
    let world = World::retired();
    let retired = started(
        world.store.clone(),
        &mut world.local(),
        SpdkAttachError::Connect,
    );
    assert_eq!(retired.exit, Exit::Retired);
    assert_eq!(
        (retired.reads, retired.connects),
        (1, 0),
        "a retired role builds no status: it reads the clock at its start alone, and connects nothing"
    );

    let world = World::fresh();
    let fresh = started(
        world.store.clone(),
        &mut world.local(),
        SpdkAttachError::Connect,
    );
    assert!(matches!(fresh.exit, Exit::Retire(_)), "{:?}", fresh.exit);
    assert_eq!((fresh.reads, fresh.connects), (2, 1));

    let world = World::warm(false);
    let held = started(
        world.store.clone(),
        &mut world.local(),
        SpdkAttachError::Connect,
    );
    assert!(matches!(held.exit, Exit::Held { .. }), "{:?}", held.exit);
    assert_eq!(
        (held.reads, held.connects),
        (2, 1),
        "a held restart reads the clock once more, for the status it hands over"
    );
}

/// A role read that unwinds, in the store or in its watermark log, ends the incarnation through its one exit,
/// [`Rerun::Unwound`], behind its `Starting` status, with no connect and nothing to stop.
#[test]
fn a_role_read_that_unwinds_ends_the_incarnation_unwound_with_no_connect() {
    use crate::storage::store::sim::{Point as At, hooked};
    let world = World::warm(false);
    let volume = Key::Volume(inputs().holder().volume);
    let unwinds = || panic!("the role read unwinds");
    let store = hooked(&world.store, volume, At::AfterRead, unwinds);
    let start = started(store, &mut world.local(), SpdkAttachError::Connect);
    let unwound = Exit::Rerun(Rerun::Unwound);
    assert_eq!(start.cause, Cause::Exit(unwound.clone()));
    assert_eq!(start.exit, unwound);
    assert_eq!((start.connects, start.unconnected), (0, true));
}

/// The caller's code ahead of the sequence that unwinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ahead {
    /// The reading of the turn clock that dates the start.
    Start,
    /// The first reading of the wait for the agent's take.
    Wait,
    /// The lookup of a host's instance.
    Lookup,
}

/// Gives the volume record of `world` the attach of another host, which binds no instance, by a raw
/// exact-version write: a role read's record then names a host the caller's lookup is asked for.
fn another_host_attaches(world: &World) {
    attached_by_another(&world.store);
}

/// Records an attach of another host in the volume record `store` holds, so a role that reads its peers has a
/// host to ask the caller's lookup about.
fn attached_by_another(store: &Shared) {
    use crate::failover::records::{ERA, EventKind, Record};
    let key = Key::Volume(inputs().holder().volume);
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let mut record = VolumeRecord::decode(&item.value).unwrap();
    record.push(EventKind::Attach, c_host(), ERA).unwrap();
    let write = Write::Exact {
        expect: item.version,
        value: record.encode(),
    };
    let committed = Store::write(&mut store.clone(), &key, &write);
    assert!(matches!(committed, Outcome::Committed(_)));
}

/// An unwind of the caller's own code ahead of the sequence ends the incarnation through its one exit,
/// [`Rerun::Unwound`], with no connect and nothing released: the turn clock's reading that dates the start,
/// ahead of the `Starting` status; a reading of the wait for the agent's take; and the lookup of a standby
/// host's instance, over a volume record that holds another host's attach. The readings behind the one that
/// unwound are not taken.
#[test]
fn a_clock_reading_or_an_instance_lookup_that_unwinds_ahead_of_the_sequence_ends_unwound() {
    use crate::storage::device::connect::Connected;
    for ahead in [Ahead::Start, Ahead::Wait, Ahead::Lookup] {
        let world = World::warm(false);
        if ahead == Ahead::Lookup {
            another_host_attaches(&world);
        }
        let store = world.store.clone();
        let (arena, steps) = (arena_with(16, 9), Ticking::default());
        let (mut local, mut plane) = (world.local(), fresh_tests::plane());
        let (mut refusals, mut status) = (Refusals::default(), RecoveryStatus::NO_ATTEMPT);
        let link = Link::default();
        let announce = Announce {
            link: &link,
            run: run(2),
            ended: None,
            unsettled: false,
            tries: NonZeroU32::MIN,
            taken_us: match ahead {
                Ahead::Wait => STATUS_US,
                Ahead::Start | Ahead::Lookup => 0,
            },
        };
        let (reads, lookups, connects) = (Cell::new(0_u32), Cell::new(0_u32), Cell::new(0_u32));
        let instance = |_| {
            lookups.set(lookups.get() + 1);
            match ahead {
                Ahead::Lookup => std::panic::resume_unwind(Box::new("the lookup unwound")),
                Ahead::Start | Ahead::Wait => None,
            }
        };
        let connect = || -> Connected<Reserving> {
            connects.set(connects.get() + 1);
            Err(ConnectError::Attach(SpdkAttachError::Connect))
        };
        let mut client = Client::open(store, MemLog::default()).unwrap();
        let begun = begin(
            (
                &HostGate::qualified(),
                &StandbyGate::qualified(),
                &Source::INITIAL,
            ),
            &announce,
            (
                &inputs(),
                &instance,
                Execution::new([0; EXECUTION]),
                admitted,
            ),
            Sources {
                client: &mut client,
                local: &mut local,
                plane: &mut plane,
                refusals: &mut refusals,
            },
            Device {
                connect,
                arena: &arena,
                clock: &steps,
                single: None,
            },
            Box::new(ZeroClock),
            (&mut status, || {
                reads.set(reads.get() + 1);
                let unwinds = match ahead {
                    Ahead::Start => 1,
                    Ahead::Wait => 2,
                    Ahead::Lookup => 0,
                };
                if reads.get() == unwinds {
                    std::panic::resume_unwind(Box::new("the turn clock unwound"));
                }
                0
            }),
            unwaited(),
        );
        let Begun::Ended(ended) = begun else {
            panic!("{ahead:?}: the incarnation acquired a tenure");
        };
        let unwound = Exit::Rerun(Rerun::Unwound);
        assert_eq!(ended.cause, Cause::Exit(unwound.clone()), "{ahead:?}");
        assert_eq!(ended.exit, unwound, "{ahead:?}");
        assert!(
            matches!(ended.device, crate::host::fencer::Release::Unconnected),
            "{ahead:?}"
        );
        assert!(
            ended.role.is_none() && ended.unpublished.is_none(),
            "{ahead:?}"
        );
        let (readings, looked, published) = match ahead {
            Ahead::Start => (1, 0, false),
            Ahead::Wait => (2, 0, true),
            Ahead::Lookup => (1, 1, true),
        };
        assert_eq!(
            (reads.get(), lookups.get(), connects.get()),
            (readings, looked, 0),
            "{ahead:?}"
        );
        let starting = link.status.take().map(|status| status.phase);
        assert_eq!(starting, published.then_some(Phase::Starting), "{ahead:?}");
    }
}

/// When the volume record names another host's attachment, fresh, retired, and unnamed roles skip the instance
/// lookup. A standby with an empty inbox also skips the lookup.
#[test]
fn a_role_whose_recovery_reads_no_peers_asks_no_lookup_of_an_instance() {
    let world = |role: &str| {
        let world = match role {
            "fresh" => World::fresh(),
            "retired" => World::retired(),
            _ => World::warm(false),
        };
        let own = inputs().holder().host;
        match role {
            "unnamed" => rewrite(&world.store, |record| ShardRecord {
                owner: c_host(),
                standby: None,
                ..record
            }),
            "standby" => rewrite(&world.store, |record| ShardRecord {
                owner: c_host(),
                standby: Some(own),
                ..record
            }),
            _ => {}
        }
        another_host_attaches(&world);
        world
    };
    let mut differing = Vec::new();
    for role in ["fresh", "retired", "standby", "unnamed"] {
        let [answers, unwinds] = [false, true].map(|lookup_unwinds| {
            let (world, link) = (world(role), Link::default());
            let drive = Drive {
                lookup_unwinds,
                ..Drive::plain()
            };
            let ran = incarnation(&world, &link, drive);
            let ending = ran.ending.map(|ending| (ending.exit, ending.left));
            (ending, ran.opened, ran.events)
        });
        match role {
            "fresh" => assert!(answers.0.is_some() && answers.1.is_some(), "{answers:?}"),
            "retired" => assert_eq!(
                answers.0.as_ref().map(|ending| &ending.0),
                Some(&Exit::Retired)
            ),
            _ => assert_eq!(
                (answers.0.as_ref(), &answers.2[..]),
                (Some(&(Exit::Stopped, None)), &["park", "park", "told"][..]),
                "{role}: the wait ends on the stop of its second view period"
            ),
        }
        if unwinds != answers {
            differing.push((role, unwinds, answers));
        }
    }
    assert!(differing.is_empty(), "{differing:?}");
}

/// Through the driver, an unwind of the caller's code ahead of the sequence is a refused open: the caller is
/// told of it once, with the exit as its cause; no custody was taken and the exit does not park, so no stop runs
/// and the transport returns in the result; the store client returns; and no device command was issued. The rows
/// are the reading that dates the start, a reading of the wait for the agent's take, and the lookup of another
/// host's instance.
#[test]
fn an_unwind_ahead_of_the_sequence_is_a_refused_open_that_returns_the_client_and_the_transport() {
    for ahead in [Ahead::Start, Ahead::Wait, Ahead::Lookup] {
        let (world, link) = (World::warm(false), Link::default());
        if ahead == Ahead::Lookup {
            another_host_attaches(&world);
        }
        let unwinds = match ahead {
            Ahead::Start => 1,
            Ahead::Wait => 2,
            Ahead::Lookup => 0,
        };
        let drive = Drive {
            taken_us: match ahead {
                Ahead::Wait => STATUS_US,
                Ahead::Start | Ahead::Lookup => 0,
            },
            lookup_unwinds: ahead == Ahead::Lookup,
            reading: Box::new(move |reading, _, _| {
                if reading == unwinds {
                    std::panic::resume_unwind(Box::new("the turn clock unwound"));
                }
            }),
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran
            .ending
            .expect("the incarnation ends ahead of its sequence");
        let unwound = Exit::Rerun(Rerun::Unwound);
        assert_eq!(ending.exit, unwound, "{ahead:?}");
        let refused = Opening::Refused(Cause::Exit(unwound));
        assert_eq!(ending.open, refused, "{ahead:?}");
        assert_eq!(ran.opened, Some(refused), "{ahead:?}");
        assert_eq!(ran.events, ["told"], "{ahead:?}: one report and no stop");
        assert_eq!(
            (ending.stopped, ending.left, ran.custody),
            (Stopped::Nothing(()), None, None),
            "{ahead:?}"
        );
        assert!(ending.client.is_some(), "{ahead:?}");
        assert!(commands(&world.registry).is_empty(), "{ahead:?}");
    }
}

/// The caller's vetting step stands between the role read and the sequence. For a restart role and for a fresh
/// one it is called once, with the role, the volume record and the shard record that the role read returned and
/// with the client the sequence would go on through, which answers the step's own read. A step that returns a
/// reason ends the incarnation [`Exit::Fault`] with [`UNVETTED`] and that reason, and one that unwinds ends it
/// [`Rerun::Unwound`], each with no write to the store, no operation of the local record, no connect and
/// nothing released.
#[test]
fn a_vetting_step_that_refuses_or_unwinds_ends_the_incarnation_ahead_of_every_write_and_of_the_connect()
 {
    use crate::storage::device::connect::Connected;
    for (fresh, unwinds) in [(false, false), (true, false), (false, true), (true, true)] {
        let world = match fresh {
            true => World::fresh(),
            false => World::warm(false),
        };
        let recorder = Recorder::new(&world.store);
        let log = fresh_tests::Log::default();
        let mut local = match fresh {
            true => fresh_tests::records(&log),
            false => fresh_tests::holding(&log, crate::failover::assignment_tests::record()),
        };
        let (arena, steps) = (arena_with(16, 9), Ticking::default());
        let mut plane = fresh_tests::plane();
        let (mut refusals, mut status) = (Refusals::default(), RecoveryStatus::NO_ATTEMPT);
        let link = Link::default();
        let announce = Announce {
            link: &link,
            run: run(2),
            ended: None,
            unsettled: false,
            tries: NonZeroU32::MIN,
            taken_us: 0,
        };
        let fixed = inputs();
        let mut other = Client::open(world.store.clone(), MemLog::default()).unwrap();
        let (_, volume, record) = survey(&mut other, fixed.shard(), fixed.holder()).unwrap();
        let unbound = |_| None;
        let connects = Cell::new(0_u32);
        let connect = || -> Connected<Reserving> {
            connects.set(connects.get() + 1);
            Err(ConnectError::Attach(SpdkAttachError::Connect))
        };
        let seen = RefCell::new(Vec::new());
        let vet = |client: &mut Client<Recorder, MemLog>,
                   role: Role,
                   volume: &VolumeRecord,
                   record: &ShardRecord| {
            let again = client.read::<ShardRecord>(Key::Shard(record.shard));
            let again = again.map(|read| *read.value()).ok();
            seen.borrow_mut()
                .push((role, volume.clone(), *record, again));
            if unwinds {
                std::panic::resume_unwind(Box::new("the vetting step unwound"));
            }
            Err("the records read otherwise".to_owned())
        };
        let mut client = Client::open(recorder.clone(), MemLog::default()).unwrap();
        let begun = begin(
            (
                &HostGate::qualified(),
                &StandbyGate::qualified(),
                &Source::INITIAL,
            ),
            &announce,
            (&fixed, &unbound, Execution::new([0; EXECUTION]), vet),
            Sources {
                client: &mut client,
                local: &mut local,
                plane: &mut plane,
                refusals: &mut refusals,
            },
            Device {
                connect,
                arena: &arena,
                clock: &steps,
                single: None,
            },
            Box::new(ZeroClock),
            (&mut status, || 0),
            unwaited(),
        );
        let Begun::Ended(ended) = begun else {
            panic!("fresh {fresh}, unwinds {unwinds}: the incarnation acquired a tenure");
        };
        let row = format!("fresh {fresh}, unwinds {unwinds}");
        let role = match fresh {
            true => Role::Fresh,
            false => Role::Restart,
        };
        let (exit, named) = match unwinds {
            true => (Exit::Rerun(Rerun::Unwound), None),
            false => {
                let fault = format!("{UNVETTED}: the records read otherwise");
                (Exit::Fault(fault), Some(role))
            }
        };
        assert!(!exit.parks(), "{row}");
        assert_eq!(ended.cause, Cause::Exit(exit.clone()), "{row}");
        assert_eq!(ended.exit, exit, "{row}");
        assert_eq!(ended.role, named, "{row}");
        assert!(
            matches!(ended.device, crate::host::fencer::Release::Unconnected),
            "{row}"
        );
        assert!(
            ended.refusal.is_none() && ended.unpublished.is_none(),
            "{row}"
        );
        assert_eq!(connects.get(), 0, "{row}");
        assert_eq!(
            seen.take(),
            [(role, volume, record, Some(record))],
            "{row}: one call, with the records of the role read and a client that reads"
        );
        let requests = recorder.take();
        let reads = requests
            .iter()
            .all(|request| matches!(request, Request::Read(_)));
        assert!(reads && !requests.is_empty(), "{row}: {requests:?}");
        assert!(
            log.borrow().is_empty(),
            "{row}: the local record took no operation: {:?}",
            log.borrow()
        );
    }
}

/// Through the driver, records the caller's vetting step refused are a refused open: the caller is told of it
/// once, with the fault as its cause; no custody was taken and the fault does not park, so no stop runs and the
/// transport returns in the result; the store client returns; and no device command was issued. A role that
/// runs no sequence is not vetted: a retired role ends as it does with a step that would refuse.
#[test]
fn records_the_vetting_step_refuses_are_a_refused_open_and_a_role_with_no_sequence_is_not_vetted() {
    let refusing =
        || -> Vet { Box::new(|_, _, _, _| Err("the records read otherwise".to_owned())) };
    for world in [World::warm(false), World::fresh()] {
        let link = Link::default();
        let drive = Drive {
            vet: refusing(),
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran
            .ending
            .expect("the incarnation ends ahead of its sequence");
        let fault = Exit::Fault(format!("{UNVETTED}: the records read otherwise"));
        assert_eq!(ending.exit, fault);
        let refused = Opening::Refused(Cause::Exit(fault));
        assert_eq!(ending.open, refused);
        assert_eq!(ran.opened, Some(refused));
        assert_eq!(ran.events, ["told"], "one report and no stop");
        assert_eq!(
            (ending.stopped, ending.left, ran.custody),
            (Stopped::Nothing(()), None, None)
        );
        assert!(ending.client.is_some());
        assert!(commands(&world.registry).is_empty());
    }

    let (world, link) = (World::retired(), Link::default());
    let drive = Drive {
        vet: refusing(),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a retired role ends its incarnation");
    assert_eq!(ending.exit, Exit::Retired);
}

/// What a case's vetting step holds: it counts its drops, and its drop unwinds where `bursts`.
struct Captured {
    drops: Rc<Cell<u32>>,
    bursts: bool,
}

impl Drop for Captured {
    fn drop(&mut self) {
        self.drops.set(self.drops.get() + 1);
        assert!(
            !self.bursts,
            "the drop of the vetting step's capture unwinds"
        );
    }
}

/// A vetting step that admits and counts its calls, over a capture that counts its drops.
fn capturing_step(calls: &Rc<Cell<u32>>, drops: &Rc<Cell<u32>>, bursts: bool) -> Vet {
    let calls = Rc::clone(calls);
    let captured = Captured {
        drops: Rc::clone(drops),
        bursts,
    };
    Box::new(move |_, _, _, _| {
        let _held = &captured;
        calls.set(calls.get() + 1);
        Ok(())
    })
}

/// A path of an incarnation on which [`begin`] does not call the vetting step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Uncalled {
    /// A retired role, whose end parks.
    Retired,
    /// The incarnation waits with `Role::Unnamed`.
    Waits,
    Alone,
    /// A restart role over a record of another reach, whose refusal parks.
    Reach,
    /// Serving periods that pass the window of the inputs' bounds, refused ahead of [`begin`].
    Periods,
    /// A retired role behind another shard's name on the record of the volume that a restart-shaped shard
    /// record still names this host owner of, as its active one. Its end parks, on a parked status.
    NamedRestart,
    /// The same name under a fresh-shaped shard record.
    NamedFresh,
}

impl Uncalled {
    const ALL: [Self; 7] = [
        Self::Retired,
        Self::Waits,
        Self::Alone,
        Self::Reach,
        Self::Periods,
        Self::NamedRestart,
        Self::NamedFresh,
    ];

    fn cause(self) -> Cause {
        use crate::failover::single_reach::SingleReachCheck;
        match self {
            Self::Retired | Self::NamedRestart | Self::NamedFresh => Cause::Exit(Exit::Retired),
            Self::Waits => Cause::Exit(Exit::Stopped),
            Self::Alone => {
                let check = SingleReachCheck::Reach(Reach::Attached);
                Cause::Exit(Exit::Fault(format!("{}: {check:?}", super::UNSERVED)))
            }
            Self::Reach => {
                let check = SingleReachCheck::Reach(Reach::Attached);
                Cause::Open(OpenReason::SingleReach(check))
            }
            Self::Periods => Cause::Exit(Exit::Fault(UNWINDOWED.to_owned())),
        }
    }

    fn unparked(self) -> &'static [&'static str] {
        match self {
            Self::Waits => &["park", "park", "told"],
            Self::Retired
            | Self::Alone
            | Self::Reach
            | Self::Periods
            | Self::NamedRestart
            | Self::NamedFresh => &["told"],
        }
    }
}

/// What one incarnation on a path that leaves the vetting step uncalled left.
struct Dropped {
    ran: Ran,
    /// The calls of the vetting step and the drops of its capture.
    step: (u32, u32),
    /// The device commands the registry took.
    commands: usize,
}

/// One incarnation on `path`, with a vetting step whose capture's drop unwinds where `bursts`. On the two
/// paths behind another shard's name, the shard record names this host owner of the holder's volume as its
/// active one, past `E = 0` over the warm volume and at `E = 0` over the fresh one, and the volume's record
/// names another shard.
fn uncalled(path: Uncalled, bursts: bool) -> Dropped {
    use crate::failover::single_reach::tests::single;
    let world = match path {
        Uncalled::Retired => World::retired(),
        Uncalled::NamedFresh => World::fresh(),
        Uncalled::Waits
        | Uncalled::Alone
        | Uncalled::Reach
        | Uncalled::Periods
        | Uncalled::NamedRestart => World::warm(false),
    };
    let unnamed = |record| ShardRecord {
        owner: c_host(),
        standby: None,
        ..record
    };
    match path {
        Uncalled::Waits => rewrite(&world.store, unnamed),
        Uncalled::Alone => rewrite(&world.store, |record| {
            single(unnamed(record), Reach::Attached)
        }),
        Uncalled::Reach => rewrite(&world.store, |record| single(record, Reach::Attached)),
        Uncalled::NamedRestart | Uncalled::NamedFresh => {
            let (shard, holder) = (inputs().shard(), *inputs().holder());
            let owned = shard_now(&world.store);
            assert_eq!(
                (owned.owner, owned.active, owned.attempts > 0),
                (holder.host, holder.volume, path == Uncalled::NamedRestart),
                "{path:?}: premise"
            );
            let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
            name_lands(&world.store, holder.volume, another);
        }
        Uncalled::Retired | Uncalled::Periods => {}
    }
    let (calls, drops) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (sum, periods) = periods_past_their_sum();
    let drive = Drive {
        vet: capturing_step(&calls, &drops, bursts),
        ..Drive::plain()
    };
    let drive = match path {
        Uncalled::Periods => Drive {
            window: Some(sum),
            serving: Serving {
                periods,
                ..linked()
            },
            ..drive
        },
        Uncalled::Retired
        | Uncalled::Waits
        | Uncalled::Alone
        | Uncalled::Reach
        | Uncalled::NamedRestart
        | Uncalled::NamedFresh => drive,
    };
    let ran = incarnation(&world, &Link::default(), drive);
    Dropped {
        ran,
        step: (calls.get(), drops.get()),
        commands: commands(&world.registry).len(),
    }
}

/// A vetting step that [`begin`] does not call is dropped inside an unwind boundary of the driver, and a drop
/// that unwinds ends the incarnation [`Rerun::Unwound`] as a refused open, on each path that leaves the step
/// uncalled: a retired role, an unnamed role, a restart role the reach check refuses, and serving periods
/// refused ahead of [`begin`]. No unwind leaves through [`incarnate`]; the caller is told of the refused open
/// once, which keeps the cause of its refusal; the exit does not park
/// and no path took a custody, so no stop, no park and no lane's end run and the transport returns; the store
/// client returns; the step was not called to dispose of it and its capture dropped once; and no device command
/// was issued.
#[test]
fn a_vetting_step_whose_drop_unwinds_uncalled_ends_the_incarnation_unwound_as_a_refused_open() {
    let unwound = Exit::Rerun(Rerun::Unwound);
    let mut left = Vec::new();
    for path in Uncalled::ALL {
        let run = std::panic::AssertUnwindSafe(|| uncalled(path, true));
        let Ok(dropped) = std::panic::catch_unwind(run) else {
            left.push(path);
            continue;
        };
        let Dropped {
            ran,
            step,
            commands,
        } = dropped;
        let ending = ran.ending.expect("an incarnation that ended");
        assert_eq!(ending.exit, unwound, "{path:?}");
        assert_eq!(ending.open, Opening::Refused(path.cause()), "{path:?}");
        assert_eq!(ran.opened, Some(ending.open), "{path:?}");
        assert_eq!(
            ran.events,
            path.unparked(),
            "{path:?}: the view periods of a wait and one report"
        );
        assert_eq!(
            (ending.stopped, ending.left, ran.custody),
            (Stopped::Nothing(()), None, None),
            "{path:?}: no stop and no park behind the end, and the transport returns"
        );
        assert!(ending.client.is_some(), "{path:?}: the client returns");
        assert!(ending.unpublished.is_none(), "{path:?}");
        assert_eq!(step, (0, 1), "{path:?}: no call, and one drop");
        assert_eq!(commands, 0, "{path:?}: no device command");
    }
    assert!(
        left.is_empty(),
        "an unwind left through incarnate on {left:?}"
    );
}

/// The controls of the case above. A vetting step whose capture drops in quiet leaves each path that does not
/// call it as a step that admits leaves it: a retired role, behind another shard's name too, and a refused
/// reach park behind the stop of their transport, an unnamed role ends its wait at its stop request, and the refused periods end on
/// their fault with no stop; the step is not called and its capture drops once. A restart role and a fresh role
/// call the step once, and its capture drops once, with that call.
#[test]
fn a_vetting_step_that_drops_in_quiet_leaves_each_path_as_it_was_and_a_sequence_calls_it_once() {
    for path in Uncalled::ALL {
        let Dropped {
            ran,
            step,
            commands,
        } = uncalled(path, false);
        assert_eq!(step, (0, 1), "{path:?}: no call, and one drop");
        assert_eq!(commands, 0, "{path:?}: no device command");
        let cause = path.cause();
        let ending = ran.ending.expect("an incarnation that ended");
        assert_eq!(ending.open, Opening::Refused(cause.clone()), "{path:?}");
        assert_eq!(ran.opened, Some(ending.open), "{path:?}");
        assert!(ending.client.is_some(), "{path:?}: the client returns");
        let parks = !matches!(path, Uncalled::Waits | Uncalled::Alone | Uncalled::Periods);
        let exit = match cause {
            Cause::Exit(exit) => exit,
            _ => Exit::Refused(Refusal::SingleReach(
                crate::failover::single_reach::SingleReachCheck::Reach(Reach::Attached),
            )),
        };
        assert_eq!(exit.parks(), parks, "{path:?}");
        assert_eq!(ending.exit, exit, "{path:?}");
        let (events, stopped, left, custody) = match parks {
            true => (
                &["told", "stop", "park", "park"][..],
                Stopped::Custody(Ok(())),
                Some(Exit::Stopped),
                Some(Handed::Transport),
            ),
            false => (path.unparked(), Stopped::Nothing(()), None, None),
        };
        assert_eq!(ran.events, events, "{path:?}");
        assert_eq!(
            (ending.stopped, ending.left, ran.custody),
            (stopped, left, custody),
            "{path:?}"
        );
    }

    for world in [World::warm(false), World::fresh()] {
        let (calls, drops) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let drive = Drive {
            vet: capturing_step(&calls, &drops, false),
            ..Drive::plain()
        };
        let ran = incarnation(&world, &Link::default(), drive);
        let ending = ran.ending.expect("an owner role runs its sequence");
        assert_eq!(ending.exit, Exit::Stopped);
        assert_eq!(
            (calls.get(), drops.get()),
            (1, 1),
            "one call, which consumed the step"
        );
    }
}

/// A run carries the exit label its starter gave it in each status it publishes while it runs: the `Starting`
/// status, the ordinary statuses of its duties, and the status of its last turn, whether the cell took it or it
/// returns unpublished. A parked status carries the label of the run's own exit in its place.
#[test]
fn the_statuses_of_a_run_carry_the_exit_label_its_starter_gave_it() {
    let given = Some(Label::Held);
    for held in [false, true] {
        let world = World::warm(false);
        let link: &'static Link = Box::leak(Box::default());
        let seen = Rc::new(RefCell::new(Vec::<(Phase, Option<Label>)>::new()));
        let taken = Rc::clone(&seen);
        let hold: Rc<RefCell<Option<Hold>>> = Rc::default();
        let holding = Rc::clone(&hold);
        let drive = Drive {
            ended: given,
            entered: true,
            reading: Box::new(move |_, _, _| {
                if let Some(status) = (!held).then(|| link.status.take()).flatten() {
                    taken.borrow_mut().push((status.phase, status.ended));
                }
            }),
            started: Box::new(move || {
                if held {
                    *holding.borrow_mut() = Some(Box::new(link.status.hold()));
                }
            }),
            ..Drive::plain()
        };
        let ran = incarnation(&world, link, drive);
        drop(hold.borrow_mut().take());
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert_eq!(ending.exit, Exit::Stopped, "{held}");
        if held {
            let last = (ending.unpublished).expect("the last turn's status returns unpublished");
            assert_eq!((last.phase, last.ended), (Phase::Serving, given), "{held}");
            continue;
        }
        // The readings behind the last turn took its status from the cell, or it still stands there.
        let mut seen = seen.take();
        seen.extend((link.status.take()).map(|status| (status.phase, status.ended)));
        assert_eq!(seen.first(), Some(&(Phase::Starting, given)), "{seen:?}");
        assert_eq!(seen.last(), Some(&(Phase::Serving, given)), "{seen:?}");
        assert!(
            seen.len() > 1 && seen.iter().all(|(_, label)| *label == given),
            "the ordinary statuses of the run: {seen:?}"
        );
    }

    let (world, link) = (World::warm(false), Link::default());
    let drive = Drive {
        ended: given,
        exit: Some(Exit::Retired),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let parked = link.status.take().expect("the parked status");
    assert_eq!(
        (parked.phase, parked.ended),
        (Phase::Parked, Some(Label::from(&ending.exit)))
    );
    assert_ne!(parked.ended, given);
}

/// A restart role over a record of another reach than `Shared` is refused ahead of its sequence: the reserving
/// fencer serves no single reach, and the sequence of single reach would write ahead of the check that refuses
/// it. The incarnation ends with a refusal that parks, the record's reach as its cause, no store write and no
/// connect. The refusal stands ahead of the lookup of the peers, which a refused role does not ask: under a
/// lookup that unwinds, over volume records that hold another host's attach to ask it about, each record ends
/// in the same refusal.
/// `started_under` hands `single: None` and a bare closure, so `begin` refuses each single-reach record.
#[test]
fn a_record_of_another_reach_is_refused_ahead_of_its_sequence_with_no_write_and_no_connect() {
    use crate::failover::single_reach::SingleReachCheck;
    use crate::failover::single_reach::tests::{
        Locals, fresh_store, instance, restart_store, single,
    };
    let restarting = single(restart::tests::shard_record(3), instance());
    let fresh = single(fresh_tests::shard_record(0), Reach::Attached);
    for lookup_unwinds in [false, true] {
        let holding = Locals::holding(crate::failover::assignment_tests::record(), false);
        for (record, store, mut local) in [
            (restarting, restart_store(restarting), holding),
            (fresh, fresh_store(fresh), Locals::default()),
        ] {
            let recorder = Recorder::new(&store);
            if lookup_unwinds {
                attached_by_another(&store);
            }
            let refused = SpdkAttachError::Connect;
            let start = started_under(recorder.clone(), &mut local, refused, lookup_unwinds);
            let reach = (record.reach, lookup_unwinds);
            assert_eq!(
                (local.persists, local.markers, local.stands()),
                (0, 0, false),
                "{reach:?}: the local record and the hold stay unwritten"
            );
            let check = SingleReachCheck::Reach(record.reach);
            assert_eq!(
                start.exit,
                Exit::Refused(Refusal::SingleReach(check.clone())),
                "{reach:?}"
            );
            assert!(start.exit.parks());
            assert_eq!(start.cause, Cause::Open(OpenReason::SingleReach(check)));
            assert_eq!((start.connects, start.unconnected), (0, true), "{reach:?}");
            let requests = recorder.take();
            let reads = requests
                .iter()
                .all(|request| matches!(request, Request::Read(_)));
            assert!(reads && !requests.is_empty(), "{reach:?}: {requests:?}");
        }
    }
}

/// A report of the open that unwinds drops no custody. Behind an accepted open the tenure serves no turn and ends
/// [`Rerun::Unwound`] through its teardown, the caller's stop and the lane's end; behind a refused open the stop
/// still follows and the exit stands.
#[test]
fn a_report_of_the_open_that_unwinds_is_followed_by_the_stop_and_serves_nothing() {
    let (world, link) = (World::warm(false), Link::default());
    let drive = Drive {
        report_unwinds: true,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(ending.exit, Exit::Rerun(Rerun::Unwound));
    assert!(
        matches!(ending.open, Opening::Warm(..)),
        "{:?}",
        ending.open
    );
    assert_eq!(ran.events, ["told", "stop", "lane"]);
    assert_eq!(ending.stopped, Stopped::Custody(Ok(())));
    assert!(
        ending.client.is_some(),
        "the lane ended and returned its client"
    );

    let (world, link) = (World::warm(false), Link::default());
    let drive = Drive {
        closed: true,
        report_unwinds: true,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(ending.exit, Exit::Fault("volume attach: Closed".to_owned()));
    assert_eq!(ran.events, ["short", "told", "stop"]);
    assert_eq!(ending.stopped, Stopped::Custody(Ok(())));
}

#[test]
fn a_stop_request_during_a_stalled_bootstrap_ends_the_bring_up_and_keeps_the_named_checkpoint() {
    let (world, link) = (World::warm(false), Link::default());
    let named = shard_now(&world.store).checkpoint;
    assert!(named.is_some(), "the warm record names a checkpoint");
    // Reading 1 dates the incarnation's start, and the bring-up reads from reading 2 on.
    let stalled = |reading, device: &SimControl, stop: &AtomicBool| {
        device.set_halted((2..=40).contains(&reading));
        if reading == 40 {
            stop.store(true, Ordering::Release);
        }
    };
    let drive = Drive {
        reading: Box::new(stalled),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(ending.exit, Exit::Held { .. }),
        "{:?}",
        ending.exit
    );
    assert!(
        matches!(ending.open, Opening::Refused(_)),
        "{:?}",
        ending.open
    );
    assert_eq!(ran.events, ["short", "told", "stop"]);
    assert_eq!(ending.stopped, Stopped::Custody(Ok(())));
    let held = Fallback::Held(crate::host::fallback::Held::Outcome);
    assert_eq!(ending.fallback, Some(Fell::Back(held)));
    assert_eq!(
        shard_now(&world.store).checkpoint,
        named,
        "the fallback leaves the named checkpoint in place"
    );
}

/// A stop request ends a bring-up: with the flag set at the connect, the bring-up's readings of the turn clock
/// withdraw the storage once it is issued, the owner never turns `Live`, the bring-up ends held as a withdrawn
/// one does and is settled through its one fallback, and the caller's stop takes the driver with no serving turn
/// behind the open.
#[test]
fn a_stop_request_during_the_bring_up_ends_it_short_of_live_with_no_serving_turn() {
    let (world, link) = (World::warm(false), Link::default());
    let drive = Drive {
        stop_at_connect: true,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(ending.exit, Exit::Held { .. }),
        "{:?}",
        ending.exit
    );
    assert!(
        matches!(ending.open, Opening::Refused(_)),
        "{:?}",
        ending.open
    );
    assert_eq!(ran.events, ["short", "told", "stop"]);
    assert_eq!(ending.stopped, Stopped::Custody(Ok(())));
    assert!(ending.fallback.is_some());
}

/// A stop request set inside the bring-up's last reading of the turn clock ends the bring-up as one set
/// earlier does: the wrapper reads the flag behind the caller's clock, so that reading's turn withdraws the
/// storage, the owner never turns `Live`, and no open is accepted and no turn served. The first run counts the
/// readings a served tenure takes ahead of its lane's start; the last of them is the reading that turned the
/// owner `Live`.
#[test]
fn a_stop_request_set_inside_the_bring_up_s_last_reading_ends_it_short_of_live() {
    let counted = Rc::new(Cell::new((0_u32, 0_u32)));
    let (reads, starts) = (Rc::clone(&counted), Rc::clone(&counted));
    let drive = Drive {
        reading: Box::new(move |count, _, _| reads.set((count, reads.get().1))),
        started: Box::new(move || starts.set((starts.get().0, starts.get().0))),
        ..Drive::plain()
    };
    let served = incarnation(&World::warm(false), &Link::default(), drive);
    assert!(
        served.events.contains(&"turn"),
        "premise: {:?}",
        served.events
    );
    let last = counted.get().1;
    assert!(
        last > 1,
        "premise: the bring-up's readings ahead of the lane's start"
    );

    let (world, link) = (World::warm(false), Link::default());
    let drive = Drive {
        reading: Box::new(move |count, _, stop| {
            if count == last {
                stop.store(true, Ordering::Release);
            }
        }),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(ending.open, Opening::Refused(_)),
        "{:?}",
        ending.open
    );
    assert_eq!(ran.events, ["short", "told", "stop"]);
    assert_eq!(ending.stopped, Stopped::Custody(Ok(())));
    assert!(ending.fallback.is_some());
}

/// The agent of the host that owns `world`'s volume, sealing a report a status period at most, with the
/// placement its turns sync over.
fn agent_of(world: &World) -> (Agent, [(Host, Partition); 4]) {
    agent_at(shard_now(&world.store).owner)
}

/// The agent of host `own`, as [`agent_of`] builds it for the host that a world's shard record names owner.
fn agent_at(own: Host) -> (Agent, [(Host, Partition); 4]) {
    agent_on(own, c_host())
}

/// The agent of `own` beside `peer` and two more hosts, sealing a report a status period at most, with the
/// placement its turns sync over.
pub(crate) fn agent_on(own: Host, peer: Host) -> (Agent, [(Host, Partition); 4]) {
    let agent = Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (own, boot_of(own), 1_000),
        watch_bounds(),
        keys(own),
        reporting(own, STATUS_US),
    )
    .unwrap();
    let placement = [own, peer, host(21), host(22)].map(|host| (host, Partition(1)));
    (agent, placement)
}

/// A park with no served tenure publishes nothing behind its `Starting` status, so the host's agent reads the
/// process as it reads one that holds no tenure. The restart is refused here with a standby named on another
/// host, and the agent turns in each call of `park`, half a restart grace apart, over the status the link's cell
/// holds: it takes the `Starting` status at its first turn and no status after it, reads the host healthy inside
/// the grace and unhealthy once the silence passes it. A parked status would keep the host healthy for as long
/// as the park lasts.
#[test]
fn a_park_with_no_served_tenure_reads_silent_to_the_agent_past_the_restart_grace() {
    let world = ended_attach();
    let link: &'static Link = Box::leak(Box::default());
    rewrite(&world.store, |record| ShardRecord {
        standby: Some(c_host()),
        ..record
    });
    let (mut agent, placement) = agent_of(&world);
    let store = world.store.clone();
    let read = Rc::new(RefCell::new(Vec::new()));
    let (reading, mut now) = (Rc::clone(&read), 0);
    let mut turn = move || {
        now += RESTART_GRACE_US / 2;
        let statuses: Vec<Status> = link.status.take().into_iter().collect();
        let synced = Synced {
            records: &[shard_now(&store)],
            directory: &directory(1, &placement),
        };
        let inputs = Turn {
            statuses: &statuses,
            sync: Some(synced),
            clock: clock(now),
            ..Turn::NONE
        };
        drop(agent.turn(now, inputs));
        let phases: Vec<_> = statuses.iter().map(|status| status.phase).collect();
        reading.borrow_mut().push((phases, agent.healthy(now)));
    };
    let drive = Drive {
        park: &mut turn,
        park_calls: 2,
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let check = restart::Check::Local(restart::Local::Ended);
    assert_eq!(ending.exit, Exit::Refused(Refusal::Restart(check)));
    assert_eq!(ending.left, Some(Exit::Stopped));
    let read = read.take();
    let took: Vec<_> = read.iter().map(|(phases, _)| phases.clone()).collect();
    let silent = [vec![Phase::Starting], vec![], vec![], vec![]];
    assert_eq!(took, silent, "the agent took the Starting status alone");
    let healthy: Vec<_> = read.iter().map(|(_, healthy)| *healthy).collect();
    assert_eq!(
        (healthy.first(), healthy.last()),
        (Some(&true), Some(&false)),
        "healthy inside the grace, unhealthy past it: {healthy:?}"
    );
}

/// What the host's agent took of the link's cell in each call of a case's `park`, and the host's health bit behind
/// that turn.
type ParkTurns = Rc<RefCell<Vec<(Vec<Status>, bool)>>>;

/// The `park` of a case that watches a park through this host's agent, with what its turns read. Each call is one
/// turn of the agent of `own`, half a restart grace behind the last, over the status the link's cell holds and the
/// status that the process of `second` sends in that turn, `sends` in order and none behind its last. The agent
/// syncs `record` and a record of `second` that names `own` owner with a standby on another host, and each turn
/// holds that the agent refused nothing of it: a sync the agent refuses, as one that names a host outside its
/// placement, leaves it watching no role, and the health bit behind it says nothing.
fn watching(
    link: &Link,
    own: Host,
    record: ShardRecord,
    second: crate::net::ownership::Shard,
    sends: [Option<Phase>; 4],
) -> (impl FnMut(), ParkTurns) {
    use crate::host::agent::tests::{record as record_of, status as status_of};
    let (mut agent, placement) = agent_at(own);
    let named = record_of(second.get(), own.get(), Some(c_host().get()));
    let read = ParkTurns::default();
    let (reading, mut now, mut sends) = (Rc::clone(&read), 0, sends.into_iter());
    let turn = move || {
        now += RESTART_GRACE_US / 2;
        let took: Vec<Status> = link.status.take().into_iter().collect();
        let sent = (sends.next().flatten()).map(|phase| status_of(second.get(), phase));
        let statuses: Vec<Status> = took.iter().copied().chain(sent).collect();
        let synced = Synced {
            records: &[record, named],
            directory: &directory(1, &placement),
        };
        let inputs = Turn {
            statuses: &statuses,
            sync: Some(synced),
            clock: clock(now),
            ..Turn::NONE
        };
        let taken = agent.turn(now, inputs);
        assert!(
            taken.refused.is_empty(),
            "the agent refused {:?} of its turn",
            taken.refused
        );
        reading.borrow_mut().push((took, agent.healthy(now)));
    };
    (turn, read)
}

/// A known local refusal is no silence on the host's detector. A retired role read behind a volume record that
/// names another shard, while the shard record still names this host owner and that volume active, parks on a
/// parked status with the label `retired` and no tenure, target or entry, so the agent reads the process neither
/// silent nor held, seals no entry of it and reads no flip request. The agent syncs two records here, the
/// offending shard's and a second shard's that names this host owner with a standby on another host, and turns in
/// each call of `park`, half a restart grace apart, over the status the link's cell holds and the status the
/// second shard's process sends in that turn. While the second process serves, the host reads healthy past the
/// grace, under a shard record at `E = 0` and under one past it, where a standby can stand designated. The park
/// hides no silence and no hold of that process: the host reads unhealthy once its last status
/// is older than the grace, and in the turn it reports `Held`. Every other retired role still publishes nothing
/// behind its `Starting` status. A retired volume that the shard record names active, and another shard's name
/// on a volume the shard record does not name active, read silent past the grace. Under a shard record that names
/// another owner the park publishes nothing either, and this host reads healthy: the agent is this host's in
/// every row, and the process of a shard whose record names another host owner is no owner's process here
/// (HOST-HEALTH), so its silence is none of this host's.
#[test]
fn a_park_behind_another_shard_s_name_on_the_owned_active_volume_keeps_the_host_healthy_while_holds_and_silence_count()
 {
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    let owned = ShardRecord {
        standby: Some(c_host()),
        ..fresh_tests::shard_record(0)
    };
    assert_eq!((owned.owner, owned.active), (holder.host, holder.volume));
    let stamped = VolumeRecord {
        shard: Some(another),
        ..fresh_tests::volume_record()
    };
    let retired = VolumeRecord {
        state: VolumeState::Retired,
        ..fresh_tests::volume_record()
    };
    // A peer of the agent's placement, so the agent takes the sync of the row that names another owner.
    let elsewhere = ShardRecord {
        owner: host(21),
        ..owned
    };
    let unnamed = ShardRecord {
        active: VolumeId::new("vol-0c").unwrap(),
        ..owned
    };
    // The same owner past `E = 0`, where a standby can stand designated.
    let later = ShardRecord {
        attempts: 4,
        ..owned
    };
    let (serves, holds) = (Some(Phase::Serving), Some(Phase::Held));
    // What the second process sends in each of the four turns, and the health bit behind each turn. The first
    // status of a process reaches the agent in the first turn, and the fourth turn is the first whose time is
    // more than a grace past it.
    let (serving, falls_silent) = ([serves; 4], [serves, None, None, None]);
    let then_holds = [serves, serves, holds, None];
    let (healthy, silent_at_last) = ([true; 4], [true, true, true, false]);
    let held_at_third = [true, true, false, false];
    // The shard record, the volume record, the second process, whether the park publishes, and the bit.
    let rows = [
        (owned, &stamped, serving, true, healthy),
        (later, &stamped, serving, true, healthy),
        (owned, &stamped, falls_silent, true, silent_at_last),
        (owned, &stamped, then_holds, true, held_at_third),
        (owned, &retired, serving, false, silent_at_last),
        (elsewhere, &stamped, serving, false, healthy),
        (unnamed, &stamped, serving, false, silent_at_last),
    ];
    for (at, (record, volume, sends, publishes, healthy)) in rows.into_iter().enumerate() {
        let world = World {
            store: fresh_tests::store(record, volume.clone()),
            ..World::fresh()
        };
        let link = Link::default();
        // The agent is this host's, which runs the incarnation, whatever owner the row's record names, and the
        // second shard's record names this host owner, so the bit read is this host's.
        let (mut turn, read) = watching(&link, holder.host, record, another, sends);
        let drive = Drive {
            park: &mut turn,
            park_calls: 2,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a retired role ends its incarnation");
        assert_eq!(
            (&ending.exit, ending.left),
            (&Exit::Retired, Some(Exit::Stopped)),
            "row {at}"
        );
        let read = read.take();
        let took: Vec<_> = read.iter().map(|(took, _)| took.clone()).collect();
        let starting = Status::idle(shard, holder.volume, run(2), Phase::Starting);
        let parked = Status {
            ended: Some(Label::Retired),
            ..Status::idle(shard, holder.volume, run(2), Phase::Parked)
        };
        let expected = match publishes {
            true => vec![vec![parked]; 4],
            false => vec![vec![starting], vec![], vec![], vec![]],
        };
        assert_eq!(took, expected, "row {at}: what the agent took of the park");
        let bits: Vec<_> = read.iter().map(|(_, healthy)| *healthy).collect();
        assert_eq!(bits, healthy, "row {at}: the health bit behind each turn");
    }
}

/// What lands on the records behind the role read in one row of the restart's case, and where it lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lands {
    /// Another shard's name on the volume's record, in the vetting step.
    Name,
    /// A retired state on the volume's record, in the vetting step.
    Retired,
    /// A retired state under this shard's own name on the volume's record, in the vetting step.
    OwnRetired,
    /// Another shard's name on the volume's record in the vetting step, and then another active volume on the
    /// shard's record in the caller's stop, between the refusal and the park's first role read.
    NameThenMoved,
    /// Another shard's name on the volume's record in the vetting step, and then another owner on the shard's
    /// record in the caller's stop, between the refusal and the park's first role read.
    NameThenOwned,
    /// Another shard's name on the volume's record in the caller's stop, behind a refusal of the reach check,
    /// which stands ahead of the vetting step and of the sequence: the row's shard record is one of single reach.
    NameBehindReach,
}

/// A restart that meets another shard's name behind its role read parks on a parked status, which its park takes
/// at the first of its own role reads behind the caller's stop. The name lands in the caller's vetting step,
/// which stands behind the role read and ahead of the sequence: the role read returns the restart role over the
/// warm volume's record, and the restart's step 1 refuses the volume at its own read of the record, with a
/// request to retire, no device command and no connect, so it took no custody of a disk and the stop is handed
/// the transport alone.
/// The shard record still names this host owner and the volume active, so the park's first role read returns the
/// name, and the park publishes a parked status with the label `retire` and no tenure, target or entry in each
/// turn. The host's agent, synced on two shards this host owns, reads the host healthy past the restart grace
/// while the second one's process serves, and the park hides no silence and no hold of that process.
///
/// What the park's read returns decides, and not the refusal. The control lands a retired state the same way: the
/// restart refuses with the same check, the park's reads return no name, and it publishes nothing behind its
/// `Starting` status, so the host reads unhealthy past the grace. A retired state under this shard's own name is
/// no name of another shard, and parks as the control does. And where the shard record names another active
/// volume by the park's first read, written in the caller's stop behind a refusal that met the name, the park
/// reads no volume this host still owns as active under that name, and publishes nothing either. Nor does it
/// where the shard record names another host owner by that read, written the same way: the name stands on a
/// volume this host no longer owns, and the process of a shard another host owns is none whose silence the
/// host's agent counts, so the host reads healthy.
/// `NameBehindReach` expects `reach_parked` with `RecoveryKind::Restart` in all four turns.
#[test]
fn a_restart_that_meets_another_shard_s_name_behind_its_role_read_parks_on_a_parked_status() {
    use crate::failover::single_reach::SingleReachCheck;
    use crate::failover::single_reach::tests::{instance, single};
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    let (serves, holds) = (Some(Phase::Serving), Some(Phase::Held));
    let (serving, falls_silent) = ([serves; 4], [serves, None, None, None]);
    let then_holds = [serves, serves, holds, None];
    let (healthy, silent_at_last) = ([true; 4], [true, true, true, false]);
    let held_at_third = [true, true, false, false];
    let (retire, refused) = (Some(Label::Retire), Some(Label::Refused));
    // What lands and where; the second process; the label of the parked status the park publishes, and `None`
    // where it publishes nothing; and the bit. In the last three rows the record the agent syncs decides the bit
    // whatever the park publishes (another active volume, another owner, a record with no standby), so what the
    // agent took holds the park's publication there, and the bit holds the agent's reading of that record.
    let rows = [
        (Lands::Name, serving, retire, healthy),
        (Lands::Name, falls_silent, retire, silent_at_last),
        (Lands::Name, then_holds, retire, held_at_third),
        (Lands::Retired, serving, None, silent_at_last),
        (Lands::OwnRetired, serving, None, silent_at_last),
        (Lands::NameThenMoved, serving, None, silent_at_last),
        (Lands::NameThenOwned, serving, None, healthy),
        (Lands::NameBehindReach, serving, refused, healthy),
    ];
    for (at, (lands, sends, publishes, healthy)) in rows.into_iter().enumerate() {
        let world = World::warm(false);
        if lands == Lands::NameBehindReach {
            rewrite(&world.store, |record| single(record, instance()));
        }
        let record = shard_now(&world.store);
        assert_eq!(
            (record.owner, record.active, record.attempts),
            (holder.host, holder.volume, 4),
            "row {at}: the record names this host owner of the volume past `E = 0`"
        );
        // The shard record as the caller's stop leaves it, which the agent syncs: its turns run in the park.
        let moved = ShardRecord {
            active: VolumeId::new("vol-0c").unwrap(),
            ..record
        };
        // A peer of the agent's placement as the owner, so the agent takes the sync of the record that names it.
        let owned = ShardRecord {
            owner: host(21),
            ..record
        };
        let synced = match lands {
            Lands::NameThenMoved => moved,
            Lands::NameThenOwned => owned,
            _ => record,
        };
        let link = Link::default();
        let (mut turn, read) = watching(&link, holder.host, synced, another, sends);
        let key = Key::Volume(holder.volume);
        let named = move |store: &Shared| name_lands(store, holder.volume, another);
        let retired = move |store: &Shared, names: Option<crate::net::ownership::Shard>| {
            crate::host::duties::tests::rewrite::<VolumeRecord>(store, key, |held| VolumeRecord {
                state: VolumeState::Retired,
                shard: names.or(held.shard),
                ..held
            });
        };
        // What the role read returned, as the vetting step was given it, and the landing behind it.
        let surveyed = Rc::new(RefCell::new(Vec::new()));
        let (seen, store) = (Rc::clone(&surveyed), world.store.clone());
        let vet: Vet = Box::new(move |_, role, volume, _| {
            seen.borrow_mut()
                .push((role, volume.state, volume.shard == Some(another)));
            match lands {
                Lands::Name | Lands::NameThenMoved | Lands::NameThenOwned => named(&store),
                Lands::Retired => retired(&store, None),
                Lands::OwnRetired => retired(&store, Some(shard)),
                Lands::NameBehindReach => {}
            }
            Ok(())
        });
        let behind = world.store.clone();
        let stopping: Box<dyn FnMut()> = Box::new(move || match lands {
            Lands::NameThenMoved => rewrite(&behind, |_| moved),
            Lands::NameThenOwned => rewrite(&behind, |_| owned),
            Lands::NameBehindReach => named(&behind),
            Lands::Name | Lands::Retired | Lands::OwnRetired => {}
        });
        let connects = Rc::new(Cell::new(0_u32));
        let connected = Rc::clone(&connects);
        let drive = Drive {
            park: &mut turn,
            park_calls: 2,
            vet,
            stopping,
            connecting: Box::new(move || connected.set(connected.get() + 1)),
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        if lands == Lands::NameBehindReach {
            assert_eq!(
                surveyed.take(),
                [],
                "row {at}: the reach check refuses ahead of the vetting step"
            );
            let check = SingleReachCheck::Reach(instance());
            assert_eq!(
                ending.exit,
                Exit::Refused(Refusal::SingleReach(check)),
                "row {at}"
            );
        } else {
            assert_eq!(
                surveyed.take(),
                [(Role::Restart, VolumeState::Active, false)],
                "row {at}: the role read saw an active volume with no name of another shard"
            );
            assert!(
                matches!(ending.exit, Exit::Retire(target) if target.attempts == 4),
                "row {at}: {:?}",
                ending.exit
            );
            assert_eq!(
                first_word(&ending.open),
                "restart::Check::Volume",
                "row {at}: step 1 refuses the volume at its own read of the record"
            );
        }
        assert_eq!(
            ending.left,
            Some(Exit::Stopped),
            "row {at}: the park ends on its stop"
        );
        assert_eq!(shard_now(&world.store).attempts, 4, "row {at}: no bump");
        assert_eq!(
            shard_now(&world.store),
            synced,
            "row {at}: the agent synced the shard record the store holds behind the stop"
        );
        assert!(commands(&world.registry).is_empty(), "row {at}");
        assert_eq!(
            (connects.get(), ran.custody),
            (0, Some(Handed::Transport)),
            "row {at}: the connect never ran, and the stop was handed the transport alone"
        );
        // Ahead of the stop stand the role read and, where the sequence ran, step 1: a read of each record each,
        // and no read behind the refusal.
        let pair = [Request::Read(key), Request::Read(Key::Shard(shard))];
        let ahead = match lands {
            Lands::NameBehindReach => pair.to_vec(),
            _ => [&pair[..], &pair[..]].concat(),
        };
        assert_eq!(
            ran.before_stop, ahead,
            "row {at}: the store requests ahead of the stop"
        );
        let read = read.take();
        let took: Vec<_> = read.iter().map(|(took, _)| took.clone()).collect();
        let starting = Status::idle(shard, holder.volume, run(2), Phase::Starting);
        let expected = match publishes {
            Some(Label::Refused) => {
                let restart = RecoveryKind::Restart;
                vec![vec![unheld_park::reach_parked(&holder, run(2), restart)]; 4]
            }
            Some(label) => {
                let parked = Status {
                    ended: Some(label),
                    ..Status::idle(shard, holder.volume, run(2), Phase::Parked)
                };
                vec![vec![parked]; 4]
            }
            None => vec![vec![starting], vec![], vec![], vec![]],
        };
        assert_eq!(took, expected, "row {at}: what the agent took of the park");
        let bits: Vec<_> = read.iter().map(|(_, healthy)| *healthy).collect();
        assert_eq!(bits, healthy, "row {at}: the health bit behind each turn");
    }
}

/// STOP-BEFORE-WAIT: a restart that refuses with its driver connected reads no record between its refusal and the
/// caller's stop, and the park behind that stop reads another shard's name for itself. The name lands in the
/// connect, behind step 1 and ahead of Report #1, so the reread of the volume's record behind that Report refuses
/// the volume with a request to retire while the fencer holds the driver, which goes to the stop. The case takes
/// the store double's requests on the volume's record and on the shard's, and the reservation commands the device
/// double logged, at the connect, in the caller's stop and in each call of `park`, and states each by hand: the
/// stop stands behind the sequence's own requests and commands alone, and each role read of the park behind the
/// stop. The store requests the incarnation issued ahead of the stop are the role read, step 1 and that reread,
/// on any key. The caller's stop takes the `Starting` status, so the cell is empty as the park begins. The park's
/// first read returns the name, and the park publishes a parked status with the label `retire` ahead of each call
/// of `park`.
///
/// In the second row the connect sets the stop request, so the park begins with it set: it reads no role, issues
/// no store request behind the stop and publishes nothing, and no status comes back unpublished.
#[test]
fn a_refused_restart_reaches_its_stop_ahead_of_every_record_read_behind_its_recovery() {
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    let (volume, record) = (Key::Volume(holder.volume), Key::Shard(shard));
    let starting = Status::idle(shard, holder.volume, run(2), Phase::Starting);
    let parked = Status {
        ended: Some(Label::Retire),
        ..Status::idle(shard, holder.volume, run(2), Phase::Parked)
    };
    // Each point of a run with the store's requests on the volume's record and on the shard's, counted from the
    // incarnation's start, and the device's reservation commands. The connect stands behind the role read and
    // step 1, a read of each record each, and ahead of every command. The stop stands behind the landing's write
    // of the volume's record, Report #1 and the reread of the volume's record that refuses: no request and no
    // command stands between that refusal and the stop.
    let refusal = [
        ("connect", (2, 2), vec![]),
        ("stop", (4, 2), vec!["report"]),
    ];
    // Each call of `park` stands behind one more role read of the park, a read of each record.
    let parks = [
        ("park", (5, 3), vec!["report"]),
        ("park", (6, 4), vec!["report"]),
    ];
    let read = [Request::Read(volume), Request::Read(record)];
    // The incarnation's own requests ahead of the stop: the role read, step 1, and the reread behind Report #1.
    let ahead = [&read[..], &read[..], &read[..1]].concat();
    for halts in [false, true] {
        let (world, link) = (World::warm(false), Rc::new(Link::default()));
        let trace = Rc::new(RefCell::new(Vec::new()));
        let counted = {
            let store = world.store.clone();
            move || {
                let store = store.0.borrow();
                (store.requests(&volume), store.requests(&record))
            }
        };
        let from = counted();
        let point = |name: &'static str| {
            let (counted, registry) = (counted.clone(), world.registry.clone());
            let trace = Rc::clone(&trace);
            move || {
                let (volume, record) = counted();
                let requests = (volume - from.0, record - from.1);
                trace
                    .borrow_mut()
                    .push((name, requests, commands(&registry)));
            }
        };
        let (connected, lands) = (point("connect"), world.store.clone());
        let connecting = Box::new(move || {
            connected();
            name_lands(&lands, holder.volume, another);
        });
        let (stopped, at_stop, stood) = (point("stop"), Rc::clone(&link), Rc::new(Cell::new(None)));
        let found = Rc::clone(&stood);
        let stopping = Box::new(move || {
            stopped();
            found.set(at_stop.status.take());
        });
        let (called, took) = (point("park"), RefCell::new(Vec::new()));
        let mut turn = || {
            called();
            took.borrow_mut().push(link.status.take());
        };
        let drive = Drive {
            connecting,
            stopping,
            stop_at_connect: halts,
            park: &mut turn,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert!(
            matches!(ending.exit, Exit::Retire(target) if target.attempts == 4),
            "stop set {halts}: {:?}",
            ending.exit
        );
        assert_eq!(
            first_word(&ending.open),
            "restart::Check::Volume",
            "stop set {halts}: the reread behind Report #1 refuses the volume"
        );
        assert_eq!(shard_now(&world.store).attempts, 4, "stop set {halts}");
        assert_eq!(
            (ran.custody, ending.stopped, ending.left),
            (
                Some(Handed::Driver),
                Stopped::Custody(Ok(())),
                Some(Exit::Stopped)
            ),
            "stop set {halts}: the stop is handed the fencer's driver and proven, and the park ends on its stop"
        );
        assert_eq!(
            ran.before_stop, ahead,
            "stop set {halts}: the store requests ahead of the stop"
        );
        assert_eq!(
            stood.get(),
            Some(starting),
            "stop set {halts}: the stop took the Starting status"
        );
        let (points, reads, statuses) = match halts {
            false => (
                [&refusal[..], &parks[..]].concat(),
                [&read[..], &read[..]].concat(),
                vec![Some(parked); 2],
            ),
            true => (refusal.to_vec(), Vec::new(), Vec::new()),
        };
        assert_eq!(trace.take(), points, "stop set {halts}");
        assert_eq!(
            ran.recorder.take(),
            reads,
            "stop set {halts}: the store requests behind the stop are the park's role reads"
        );
        assert_eq!(
            took.take(),
            statuses,
            "stop set {halts}: what each call of `park` found in the cell"
        );
        assert_eq!(
            (link.status.take(), ending.unpublished),
            (None, None),
            "stop set {halts}: the cell holds nothing behind the park, and nothing comes back unpublished"
        );
    }
}

/// A park's first role read closes its one judgment where it fails on a usable client too: the park stands, reads
/// its role again a period later, and takes no parked status there, whatever that read returns. The name lands in
/// the vetting step and step 1 refuses the volume, as in the restart's case, under a shard record that names a
/// standby on another host. The caller's stop takes the `Starting` status, so the cell is empty as the park
/// begins, and arms the store's next request to fail: the park's first read of the volume's record. The client
/// stays usable, so the park reads its role again a period later, and that read returns the name. A view period
/// takes two calls of `park`, and the host's agent turns in each, half a restart grace apart, over the `Starting`
/// status the stop took and what the call found in the cell. Each call finds nothing, no status comes back
/// unpublished, and the host reads healthy inside the grace and unhealthy in the turn past it, so its standby can
/// be declared. A park that judged the first of its role reads that returned the two records would publish a
/// parked status from the second period on, which the agent exempts from its silence rule: the host would read
/// healthy for the park's life.
#[test]
fn a_park_whose_first_role_read_fails_takes_no_parked_status_at_a_later_read_of_another_shard_s_name()
 {
    use crate::failover::records::Record;
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    let (volume, record) = (Key::Volume(holder.volume), Key::Shard(shard));
    let (world, link) = (World::warm(false), Rc::new(Link::default()));
    rewrite(&world.store, |record| ShardRecord {
        standby: Some(c_host()),
        ..record
    });
    let lands = world.store.clone();
    let vet: Vet = Box::new(move |_, _, _, _| {
        name_lands(&lands, holder.volume, another);
        Ok(())
    });
    let (failing, at_stop, stood) = (
        world.store.clone(),
        Rc::clone(&link),
        Rc::new(Cell::new(None)),
    );
    let stopped = Rc::clone(&stood);
    let (mut agent, placement) = agent_of(&world);
    let (behind, read) = (world.store.clone(), RefCell::new(Vec::new()));
    let mut now = 0;
    let mut turn = || {
        now += RESTART_GRACE_US / 2;
        let (found, call) = (link.status.take(), read.borrow().len());
        // The agent takes the `Starting` status the stop took in its first turn, and what the cell held.
        let first = stood.get().filter(|_| call == 0);
        let statuses: Vec<Status> = first.into_iter().chain(found).collect();
        let synced = Synced {
            records: &[shard_now(&behind)],
            directory: &directory(1, &placement),
        };
        let inputs = Turn {
            statuses: &statuses,
            sync: Some(synced),
            clock: clock(now),
            ..Turn::NONE
        };
        drop(agent.turn(now, inputs));
        read.borrow_mut().push((found, agent.healthy(now)));
    };
    let drive = Drive {
        vet,
        stopping: Box::new(move || {
            stopped.set(at_stop.status.take());
            failing.schedule(Arm::Unavailable);
        }),
        park: &mut turn,
        park_calls: 2,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(ending.exit, Exit::Retire(target) if target.attempts == 4),
        "{:?}",
        ending.exit
    );
    assert_eq!(first_word(&ending.open), "restart::Check::Volume");
    assert_eq!(
        ending.left,
        Some(Exit::Stopped),
        "the park stands behind its failed read and ends on its stop"
    );
    assert_eq!(
        ran.recorder.take(),
        [
            Request::Read(volume),
            Request::Read(volume),
            Request::Read(record)
        ],
        "behind the stop, the park's failed read of the volume's record and its second role read"
    );
    let item = world.store.0.borrow().current(&volume).cloned().unwrap();
    let after = VolumeRecord::decode(&item.value).unwrap();
    assert_eq!(
        after.shard,
        Some(another),
        "the volume's record names the other shard at the park's second role read and behind the park"
    );
    let starting = Status::idle(shard, holder.volume, run(2), Phase::Starting);
    assert_eq!(
        stood.get(),
        Some(starting),
        "the stop took the Starting status"
    );
    let read = read.take();
    let found: Vec<_> = read.iter().map(|(found, _)| *found).collect();
    let healthy: Vec<_> = read.iter().map(|(_, healthy)| *healthy).collect();
    assert_eq!(
        (&found[..], &healthy[..]),
        (&[None; 4][..], &[true, true, true, false][..]),
        "what each call of `park` found in the cell, and the health bit behind each turn"
    );
    assert!(
        ending.unpublished.is_none(),
        "no status comes back unpublished"
    );
}

/// What the first call of `park` does in one row of the case of a park's one judgment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum First {
    /// Lands another shard's name on the volume's record, behind a first role read that returned none.
    Lands,
    /// Nothing, behind a first role read that returned the name: the caller's stop holds the link's cell as the
    /// link side does, from then on.
    Held,
    /// `First::Stays` keeps the other shard's name on the volume's record after the first role read returns it.
    Stays,
    /// Writes another active volume into the shard record, behind a first role read that returned the name.
    Moves,
    /// Takes the name off the volume's record again, behind a first role read that returned the name.
    Leaves,
    /// `First::Fails` restores the original shard on the volume's record and schedules the next store request
    /// to fail, after the first role read returns the other shard's name.
    Fails,
    /// `First::Retires` retires the volume on its original shard after the first role read returns the other
    /// shard's name.
    Retires,
    /// `First::HeldLeaves` holds the cell like `First::Held` and sets `VolumeRecord::shard` to `None`.
    HeldLeaves,
    Owned,
    Unnamed,
    Renamed,
}

/// A park behind a restart's end judges one of its role reads for another shard's name, its first,
/// and keeps a status it took there for its life. The caller's stop takes the `Starting` status,
/// so the cell is empty as the park begins, and a view period takes two calls of `park`.
///
/// After the park takes the status, its first successful read satisfying
/// `volume_state(record, volume) != Err(VolumeMismatch::ForeignShard)` triggers `Rerun::RoleChanged`.
#[test]
fn a_park_judges_one_role_read_for_another_shard_s_name_and_keeps_the_status_it_took() {
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    let starting = Status::idle(shard, holder.volume, run(2), Phase::Starting);
    let retire = Status {
        ended: Some(Label::Retire),
        ..Status::idle(shard, holder.volume, run(2), Phase::Parked)
    };
    let no_holder = unheld_park::unheld_parked(&holder, run(2));
    let (stops, changed) = (Exit::Stopped, Exit::Rerun(Rerun::RoleChanged));
    let rows = [
        (First::Lands, &stops, &[Some(no_holder); 4][..], None),
        (First::Held, &stops, &[None; 4][..], Some(retire)),
        (First::Stays, &stops, &[Some(retire); 4][..], None),
        (First::Moves, &stops, &[Some(retire); 4][..], None),
        (First::Leaves, &changed, &[Some(retire); 2][..], None),
        (First::Fails, &changed, &[Some(retire); 4][..], None),
        (First::Retires, &changed, &[Some(retire); 2][..], None),
        (First::HeldLeaves, &changed, &[None; 2][..], None),
        (First::Owned, &changed, &[Some(retire); 2][..], None),
        (First::Unnamed, &changed, &[Some(retire); 2][..], None),
        (First::Renamed, &stops, &[Some(retire); 4][..], None),
    ];
    for (first, left, found, unpublished) in rows {
        let late = first == First::Lands;
        let world = match late {
            true => unheld(),
            false => World::warm(false),
        };
        let link = Rc::new(Link::default());
        let original = Rc::new(Cell::new(None));
        let (lands, carried) = (world.store.clone(), Rc::clone(&original));
        let vet: Vet = Box::new(move |_, _, volume, _| {
            carried.set(volume.shard);
            if !late {
                name_lands(&lands, holder.volume, another);
            }
            Ok(())
        });
        let (at_stop, stood) = (Rc::clone(&link), Rc::new(Cell::new(None)));
        let stopped = Rc::clone(&stood);
        let (behind, took) = (world.store.clone(), RefCell::new(Vec::new()));
        let mut turn = || {
            took.borrow_mut().push(link.status.take());
            if took.borrow().len() > 1 {
                return;
            }
            match first {
                First::Lands => name_lands(&behind, holder.volume, another),
                First::Held | First::Stays => {}
                First::Moves => rewrite(&behind, |record| ShardRecord {
                    active: VolumeId::new("vol-0c").unwrap(),
                    ..record
                }),
                First::Leaves
                | First::Fails
                | First::Retires
                | First::HeldLeaves
                | First::Owned
                | First::Unnamed
                | First::Renamed => {
                    let key = Key::Volume(holder.volume);
                    let third = crate::net::ownership::Shard::new(shard.get() + 2).unwrap();
                    crate::host::duties::tests::rewrite::<VolumeRecord>(&behind, key, |named| {
                        VolumeRecord {
                            shard: match first {
                                First::Owned => Some(shard),
                                First::Unnamed => None,
                                First::Renamed => Some(third),
                                _ => original.get(),
                            },
                            state: match first {
                                First::Retires => VolumeState::Retired,
                                _ => named.state,
                            },
                            ..named
                        }
                    });
                    if first == First::Fails {
                        behind.schedule(Arm::Unavailable);
                    }
                }
            }
        };
        let drive = Drive {
            vet,
            stopping: Box::new(move || {
                stopped.set(at_stop.status.take());
                if matches!(first, First::Held | First::HeldLeaves) {
                    std::mem::forget(at_stop.status.hold());
                }
            }),
            park: &mut turn,
            park_calls: 2,
            park_periods: if first == First::Fails { 3 } else { 2 },
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        match late {
            true => {
                let check = restart::Check::Unheld;
                assert_eq!(
                    ending.exit,
                    Exit::Refused(Refusal::Restart(check)),
                    "{first:?}"
                );
            }
            false => assert!(
                matches!(ending.exit, Exit::Retire(target) if target.attempts == 4),
                "{first:?}: {:?}",
                ending.exit
            ),
        }
        assert_eq!(
            stood.get(),
            Some(starting),
            "{first:?}: the stop took the Starting status"
        );
        assert_eq!(
            ending.left.as_ref(),
            Some(left),
            "{first:?}: how the park ends"
        );
        assert_eq!(
            took.take(),
            found,
            "{first:?}: what each call of `park` found in the cell"
        );
        assert_eq!(
            ending.unpublished.map(|status| *status),
            unpublished,
            "{first:?}: the status that comes back unpublished"
        );
    }
}

/// What the restart refuses with, and what becomes of the name, in one row of the case of a name that lands
/// behind a park's judged role read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Late {
    /// An ended target: the vetting step ends this host's own entry on the volume's record, as the reconciler's
    /// end write does, so step 1 refuses `Local(Ended)`. The name lands in the first call of `park` and leaves
    /// the record again in the third.
    EndedThenCorrected,
    EndedAndStays,
}

/// A name that lands behind the role read a park judged publishes nothing, so the host reads silent to its agent
/// past the restart grace and its standby can be declared. Each row is a restart that is refused with no flip and
/// no hold, under a shard record that names a standby on another host, and parks. The caller's stop takes the
/// `Starting` status, and the park's first role read returns the two records with no name of another shard:
/// that read is the park's one judgment. The name lands in the first call of `park`, so the park's second role
/// read returns it, and the park takes no status. A view period takes two calls of `park`, and the host's agent
/// turns in each, half a restart grace apart, over the `Starting` status the stop took and what the call found in
/// the cell. Each call finds nothing, no status comes back unpublished, and the host reads healthy inside the
/// grace and unhealthy in the turn past it.
///
/// The first row is the ended target of a handoff, whose refusal stays silent so that its designated standby
/// takes over; the name is corrected in the third call of `park`. In the second the name stays. A park that
/// judged each read until one returned the name would publish a parked status from the second period on in
/// both, which the agent exempts from its silence rule: the host would read healthy for the park's life.
#[test]
fn a_name_that_lands_behind_a_park_s_judged_role_read_publishes_nothing_and_the_host_reads_silent_past_the_restart_grace()
 {
    use crate::failover::records::{EventKind, Record};
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    let (volume, record) = (Key::Volume(holder.volume), Key::Shard(shard));
    let starting = Status::idle(shard, holder.volume, run(2), Phase::Starting);
    let ended = restart::Check::Local(restart::Local::Ended);
    // The restart's refusal, and whether the volume's record names the other shard behind the park: it does not
    // where the name was corrected, and does where it stayed.
    let rows = [
        (
            Late::EndedThenCorrected,
            ended.clone(),
            false,
            3,
            &[true, true, true, false, false, false][..],
        ),
        (
            Late::EndedAndStays,
            ended,
            true,
            2,
            &[true, true, true, false][..],
        ),
    ];
    for (late, check, named, periods, healthy) in rows {
        let world = World::warm(false);
        rewrite(&world.store, |record| ShardRecord {
            standby: Some(c_host()),
            ..record
        });
        let link = Rc::new(Link::default());
        // What the volume's record named at the role read, which the row of the corrected name writes back.
        let original = Rc::new(Cell::new(None));
        let (ends, carried) = (world.store.clone(), Rc::clone(&original));
        let vet: Vet = Box::new(move |_, _, read, _| {
            carried.set(read.shard);
            crate::host::duties::tests::rewrite::<VolumeRecord>(&ends, volume, |mut held| {
                let seq = held.live(holder.host).expect("this host's live attach");
                let entry = held.events.iter_mut().find(|event| event.seq == seq);
                entry.expect("the live entry").kind = EventKind::Ended;
                held
            });
            Ok(())
        });
        let (at_stop, stood) = (Rc::clone(&link), Rc::new(Cell::new(None)));
        let stopped = Rc::clone(&stood);
        let (mut agent, placement) = agent_of(&world);
        let (behind, read) = (world.store.clone(), RefCell::new(Vec::new()));
        let mut now = 0;
        let mut turn = || {
            now += RESTART_GRACE_US / 2;
            let (found, call) = (link.status.take(), read.borrow().len());
            // The agent takes the `Starting` status the stop took in its first turn, and what the cell held.
            let first = stood.get().filter(|_| call == 0);
            let statuses: Vec<Status> = first.into_iter().chain(found).collect();
            let synced = Synced {
                records: &[shard_now(&behind)],
                directory: &directory(1, &placement),
            };
            let inputs = Turn {
                statuses: &statuses,
                sync: Some(synced),
                clock: clock(now),
                ..Turn::NONE
            };
            drop(agent.turn(now, inputs));
            read.borrow_mut().push((found, agent.healthy(now)));
            match (late, call) {
                (_, 0) => name_lands(&behind, holder.volume, another),
                (Late::EndedThenCorrected, 2) => {
                    crate::host::duties::tests::rewrite::<VolumeRecord>(&behind, volume, |held| {
                        VolumeRecord {
                            shard: original.get(),
                            ..held
                        }
                    });
                }
                _ => {}
            }
        };
        let drive = Drive {
            vet,
            stopping: Box::new(move || stopped.set(at_stop.status.take())),
            park: &mut turn,
            park_calls: 2,
            park_periods: periods,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert_eq!(
            (&ending.exit, ending.left),
            (&Exit::Refused(Refusal::Restart(check)), Some(Exit::Stopped)),
            "{late:?}: the restart is refused with no flip and no hold, and its park stays to its stop"
        );
        assert_eq!(
            stood.get(),
            Some(starting),
            "{late:?}: the stop took the Starting status"
        );
        let pair = [Request::Read(volume), Request::Read(record)];
        assert_eq!(
            ran.recorder.take(),
            [&pair[..]].repeat(periods as usize).concat(),
            "{late:?}: behind the stop, one role read of the park a view period, the second behind the name's landing"
        );
        let item = world.store.0.borrow().current(&volume).cloned().unwrap();
        let after = VolumeRecord::decode(&item.value).unwrap();
        assert_eq!(
            after.shard == Some(another),
            named,
            "{late:?}: whether the volume's record names the other shard behind the park"
        );
        let read = read.take();
        let found: Vec<_> = read.iter().map(|(found, _)| *found).collect();
        let bits: Vec<_> = read.iter().map(|(_, healthy)| *healthy).collect();
        assert_eq!(
            (&found[..], &bits[..]),
            (&vec![None; healthy.len()][..], healthy),
            "{late:?}: what each call of `park` found in the cell, and the health bit behind each turn"
        );
        assert!(
            ending.unpublished.is_none(),
            "{late:?}: no status comes back unpublished"
        );
    }
}

/// `Again` selects the `VolumeRecord::shard` value that the second incarnation's stop leaves in the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Again {
    /// The volume's record retains its restored `shard` value through the second incarnation's stop.
    Gone,
    /// The second incarnation's stop sets `VolumeRecord::shard` to `Some(another)`.
    Lands,
}

/// The park publishes a parked status when `VolumeRecord::shard` is `Some(another)` at its first role read.
/// The park returns `Rerun::RoleChanged` on its first later successful role read for which
/// `volume_state(record, volume) != Err(VolumeMismatch::ForeignShard)`.
#[test]
fn a_park_that_took_its_status_for_another_shard_s_name_ends_once_the_name_is_gone_and_the_next_park_judges_afresh()
 {
    use crate::failover::records::{EventKind, Record};
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    let (volume, record) = (Key::Volume(holder.volume), Key::Shard(shard));
    let refused = Exit::Refused(Refusal::Restart(restart::Check::Local(
        restart::Local::Ended,
    )));
    let starting = |pid| Status::idle(shard, holder.volume, run(pid), Phase::Starting);
    let parked = |pid| Status {
        ended: Some(Label::Refused),
        ..Status::idle(shard, holder.volume, run(pid), Phase::Parked)
    };
    let pair = [Request::Read(volume), Request::Read(record)];
    let reads = [&pair[..], &pair[..]].concat();
    let rows = [
        (Again::Gone, [None; 4], [true, true, true, false]),
        (Again::Lands, [Some(parked(3)); 4], [true; 4]),
    ];
    for (again, found, healthy) in rows {
        let world = World::warm(false);
        rewrite(&world.store, |record| ShardRecord {
            standby: Some(c_host()),
            ..record
        });
        crate::host::duties::tests::rewrite::<VolumeRecord>(&world.store, volume, |mut held| {
            let seq = held.live(holder.host).expect("this host's live attach");
            let entry = held.events.iter_mut().find(|event| event.seq == seq);
            entry.expect("the live entry").kind = EventKind::Ended;
            held
        });
        let named = |store: &Shared| {
            let item = store.0.borrow().current(&volume).cloned().unwrap();
            VolumeRecord::decode(&item.value).unwrap().shard
        };
        let original = named(&world.store);
        assert_ne!(original, Some(another), "{again:?}: premise");
        let link = Rc::new(Link::default());
        let (mut agent, placement) = agent_of(&world);
        let (stood, handed) = (Rc::new(RefCell::new(Vec::new())), Rc::new(Cell::new(None)));
        let (behind, read, taken) = (
            world.store.clone(),
            RefCell::new(Vec::new()),
            handed.clone(),
        );
        let mut now = 0;
        let mut turn = || {
            now += RESTART_GRACE_US / 2;
            let found = link.status.take();
            let statuses: Vec<Status> = taken.take().into_iter().chain(found).collect();
            let synced = Synced {
                records: &[shard_now(&behind)],
                directory: &directory(1, &placement),
            };
            let inputs = Turn {
                statuses: &statuses,
                sync: Some(synced),
                clock: clock(now),
                ..Turn::NONE
            };
            drop(agent.turn(now, inputs));
            read.borrow_mut().push((found, agent.healthy(now)));
            if read.borrow().len() == 1 {
                crate::host::duties::tests::rewrite::<VolumeRecord>(&behind, volume, |held| {
                    VolumeRecord {
                        shard: original,
                        ..held
                    }
                });
            }
        };
        let mut ends = Vec::new();
        for (pid, lands) in [(2, true), (3, again == Again::Lands)] {
            let (at_stop, store) = (Rc::clone(&link), world.store.clone());
            let (stood, handed) = (Rc::clone(&stood), Rc::clone(&handed));
            let drive = Drive {
                run: run(pid),
                stopping: Box::new(move || {
                    let took = at_stop.status.take();
                    stood.borrow_mut().push(took);
                    handed.set(took);
                    if lands {
                        name_lands(&store, holder.volume, another);
                    }
                }),
                park: &mut turn,
                park_calls: 2,
                ..Drive::plain()
            };
            let ran = incarnation(&world, &link, drive);
            let ending = ran.ending.expect("a restart role runs its sequence");
            assert_eq!(ending.exit, refused, "{again:?}, run {pid}");
            assert_eq!(
                (&ran.before_stop, ran.recorder.take()),
                (&reads, reads.clone()),
                "{again:?}, run {pid}: the role read and step 1 ahead of the stop, and two role reads behind it"
            );
            assert!(
                ending.unpublished.is_none(),
                "{again:?}, run {pid}: no status comes back unpublished"
            );
            ends.push(ending.left);
        }
        assert_eq!(
            ends,
            [Some(Exit::Rerun(Rerun::RoleChanged)), Some(Exit::Stopped)],
            "{again:?}: the first park ends at the read that shows the name gone, the second on its stop"
        );
        assert_eq!(
            stood.take(),
            [Some(starting(2)), Some(starting(3))],
            "{again:?}: each stop took its incarnation's Starting status"
        );
        assert_eq!(
            (
                shard_now(&world.store).attempts,
                named(&world.store) == Some(another)
            ),
            (4, again == Again::Lands),
            "{again:?}: no bump, and whether the volume's record names the other shard behind the second park"
        );
        let read = read.take();
        let cells: Vec<_> = read.iter().map(|(found, _)| *found).collect();
        let bits: Vec<_> = read.iter().map(|(_, healthy)| *healthy).collect();
        assert_eq!(
            (&cells[..2], &bits[..2]),
            (&[Some(parked(2)); 2][..], &[true; 2][..]),
            "{again:?}: what each call of the first park found in the cell, and the health bit behind each turn"
        );
        assert_eq!(
            (&cells[2..], &bits[2..]),
            (&found[..], &healthy[..]),
            "{again:?}: what each call of the second park found in the cell, and the health bit behind each turn"
        );
    }
}

/// `Unserved` selects whether the case starts with a fresh or retired role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unserved {
    Reach,
    PageCap,
    Retired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stamp {
    Stays,
    Leaves,
    Alone,
}

/// A park that starts with an empty status takes its parked status when its first role read finds another
/// shard's name on the volume.
/// The park returns `Rerun::RoleChanged` on its first later successful read satisfying
/// `volume_state(record, volume) != Err(VolumeMismatch::ForeignShard)`, including when the role is `Role::Retired`.
///
/// For `Unserved::Reach`, all four turns observe the parked refusal entry and the park ends with `Exit::Stopped`.
#[test]
fn a_park_of_a_fresh_or_a_retired_role_takes_its_status_at_its_first_read_of_another_shard_s_name_and_ends_once_the_name_is_gone()
 {
    use crate::failover::records::Record;
    use crate::failover::single_reach::SingleReachCheck;
    use crate::failover::single_reach::tests::single;
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    let volume = Key::Volume(holder.volume);
    let elsewhere = VolumeId::new("vol-0c").unwrap();
    let starting = Status::idle(shard, holder.volume, run(2), Phase::Starting);
    let parked = |label| Status {
        ended: Some(label),
        ..Status::idle(shard, holder.volume, run(2), Phase::Parked)
    };
    let (refused, retired) = (parked(Label::Refused), parked(Label::Retired));
    let of_reach = |pid| unheld_park::reach_parked(&holder, run(pid), RecoveryKind::Fresh);
    let (stops, changed) = (Exit::Stopped, Exit::Rerun(Rerun::RoleChanged));
    let rows = [
        (
            Unserved::Reach,
            Stamp::Stays,
            &stops,
            &[Some(of_reach(2)); 4][..],
        ),
        (
            Unserved::Reach,
            Stamp::Leaves,
            &stops,
            &[Some(of_reach(2)); 4][..],
        ),
        (
            Unserved::PageCap,
            Stamp::Stays,
            &stops,
            &[Some(refused); 4][..],
        ),
        (
            Unserved::PageCap,
            Stamp::Leaves,
            &changed,
            &[Some(refused); 2][..],
        ),
        (
            Unserved::Retired,
            Stamp::Stays,
            &stops,
            &[Some(retired); 4][..],
        ),
        (
            Unserved::Retired,
            Stamp::Leaves,
            &changed,
            &[Some(retired); 2][..],
        ),
        (Unserved::Retired, Stamp::Alone, &stops, &[None; 4][..]),
    ];
    let pair = [Request::Read(volume), Request::Read(Key::Shard(shard))];
    for (end, stamp, left, found) in rows {
        let row = (end, stamp);
        let world = World::fresh();
        rewrite(&world.store, |record| match end {
            Unserved::Reach => single(record, Reach::Attached),
            Unserved::PageCap => ShardRecord {
                page_cap: restart::tests::below_the_empty_page(),
                ..record
            },
            Unserved::Retired => ShardRecord {
                active: elsewhere,
                ..record
            },
        });
        let item = world.store.0.borrow().current(&volume).cloned().unwrap();
        let original = VolumeRecord::decode(&item.value).unwrap().shard;
        assert_ne!(original, Some(another), "{row:?}: premise");
        let link = Rc::new(Link::default());
        let (at_stop, stood) = (Rc::clone(&link), Rc::new(Cell::new(None)));
        let (stopped, lands) = (Rc::clone(&stood), world.store.clone());
        let stopping = Box::new(move || {
            stopped.set(at_stop.status.take());
            if stamp != Stamp::Alone {
                rewrite(&lands, |record| ShardRecord {
                    active: holder.volume,
                    ..record
                });
            }
            name_lands(&lands, holder.volume, another);
        });
        let (behind, took) = (world.store.clone(), RefCell::new(Vec::new()));
        let mut turn = || {
            took.borrow_mut().push(link.status.take());
            if took.borrow().len() > 1 || stamp != Stamp::Leaves {
                return;
            }
            crate::host::duties::tests::rewrite::<VolumeRecord>(&behind, volume, |named| {
                VolumeRecord {
                    shard: original,
                    state: match end {
                        Unserved::Reach | Unserved::PageCap => named.state,
                        Unserved::Retired => VolumeState::Retired,
                    },
                    ..named
                }
            });
        };
        let drive = Drive {
            stopping,
            park: &mut turn,
            park_calls: 2,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran
            .ending
            .expect("a fresh role and a retired role end their incarnation");
        let exit = match end {
            Unserved::Reach => Exit::Refused(Refusal::SingleReach(SingleReachCheck::Reach(
                Reach::Attached,
            ))),
            Unserved::PageCap => Exit::Refused(Refusal::Fresh(fresh::Check::PageCap)),
            Unserved::Retired => Exit::Retired,
        };
        assert_eq!(ending.exit, exit, "{row:?}");
        assert_eq!(
            (ran.recorder.take(), shard_now(&world.store).attempts),
            ([&pair[..], &pair[..]].concat(), 0),
            "{row:?}: behind the stop the park issues its two role reads, and the shard record holds no bump"
        );
        assert_eq!(
            (ran.custody, stood.get()),
            (Some(Handed::Transport), Some(starting)),
            "{row:?}: the stop is handed the transport alone and took the Starting status"
        );
        assert_eq!(
            ending.left.as_ref(),
            Some(left),
            "{row:?}: how the park ends"
        );
        assert_eq!(
            took.take(),
            found,
            "{row:?}: what each call of `park` found in the cell"
        );
        assert!(
            ending.unpublished.is_none(),
            "{row:?}: no status comes back unpublished"
        );
        if stamp != Stamp::Leaves {
            continue;
        }
        let (at_stop, again) = (Rc::clone(&link), RefCell::new(Vec::new()));
        let mut silent = || again.borrow_mut().push(link.status.take());
        let drive = Drive {
            run: run(3),
            stopping: Box::new(move || {
                let _ = at_stop.status.take();
            }),
            park: &mut silent,
            park_calls: 2,
            ..Drive::plain()
        };
        let next = incarnation(&world, &link, drive);
        let ending = next
            .ending
            .expect("a fresh role and a retired role end their incarnation");
        let republished = (end == Unserved::Reach).then(|| of_reach(3));
        assert_eq!(
            (ending.exit, ending.left, again.take()),
            (exit, Some(Exit::Stopped), vec![republished; 4]),
            "{row:?}: the next incarnation ends as the first did, and its park publishes a refusal of single \
             reach alone to its stop"
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Began {
    Stays,
    LeavesInPark,
    LeavesInStop,
    HeldLeavesInStop,
    FailsInPark,
    HeldOwnedInStop,
}

#[test]
fn a_park_that_began_with_its_status_for_another_shard_s_name_ends_once_the_name_is_gone() {
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    let volume = Key::Volume(holder.volume);
    let owned = fresh_tests::shard_record(0);
    assert_eq!((owned.owner, owned.active), (holder.host, holder.volume));
    let stamped = VolumeRecord {
        shard: Some(another),
        ..fresh_tests::volume_record()
    };
    let starting = |pid| Status::idle(shard, holder.volume, run(pid), Phase::Starting);
    let retired = Status {
        ended: Some(Label::Retired),
        ..Status::idle(shard, holder.volume, run(2), Phase::Parked)
    };
    let (stops, changed) = (Exit::Stopped, Exit::Rerun(Rerun::RoleChanged));
    let rows = [
        (Began::Stays, &stops, &[Some(retired); 4][..]),
        (Began::LeavesInPark, &changed, &[Some(retired); 2][..]),
        (Began::LeavesInStop, &changed, &[][..]),
        (Began::HeldLeavesInStop, &changed, &[][..]),
        (Began::FailsInPark, &changed, &[Some(retired); 4][..]),
        (Began::HeldOwnedInStop, &changed, &[][..]),
    ];
    for (began, left, found) in rows {
        let world = World {
            store: fresh_tests::store(owned, stamped.clone()),
            ..World::fresh()
        };
        let leaves = move |store: &Shared| {
            crate::host::duties::tests::rewrite::<VolumeRecord>(store, volume, |named| {
                VolumeRecord {
                    shard: Some(shard),
                    state: match began {
                        Began::HeldOwnedInStop => named.state,
                        _ => VolumeState::Retired,
                    },
                    ..named
                }
            });
        };
        let link = Rc::new(Link::default());
        let (at_stop, stood) = (Rc::clone(&link), Rc::new(Cell::new(None)));
        let (stopped, corrected) = (Rc::clone(&stood), world.store.clone());
        let held = matches!(began, Began::HeldLeavesInStop | Began::HeldOwnedInStop);
        let stopping = Box::new(move || {
            stopped.set(at_stop.status.take());
            if held || began == Began::LeavesInStop {
                leaves(&corrected);
            }
            if held {
                std::mem::forget(at_stop.status.hold());
            }
        });
        let (behind, took) = (world.store.clone(), RefCell::new(Vec::new()));
        let mut turn = || {
            took.borrow_mut().push(link.status.take());
            match (began, took.borrow().len()) {
                (Began::LeavesInPark, 1) | (Began::FailsInPark, 3) => leaves(&behind),
                (Began::FailsInPark, 1) => behind.schedule(Arm::Unavailable),
                _ => {}
            }
        };
        let drive = Drive {
            stopping,
            park: &mut turn,
            park_calls: 2,
            park_periods: if began == Began::FailsInPark { 3 } else { 2 },
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a retired role ends its incarnation");
        assert_eq!(
            (&ending.exit, stood.get()),
            (&Exit::Retired, Some(starting(2))),
            "{began:?}: a retired role whose stop took the Starting status"
        );
        assert_eq!(
            ending.left.as_ref(),
            Some(left),
            "{began:?}: how the park ends"
        );
        assert_eq!(
            took.take(),
            found,
            "{began:?}: what each call of `park` found in the cell"
        );
        assert_eq!(
            (link.status.take(), ending.unpublished.map(|status| *status)),
            (None, None),
            "{began:?}: the cell behind the park, and the status that comes back unpublished"
        );
        assert_eq!(
            shard_now(&world.store),
            owned,
            "{began:?}: the shard record names this host owner of the volume throughout"
        );
        if matches!(began, Began::Stays) || held {
            continue;
        }
        let (at_stop, again) = (Rc::clone(&link), RefCell::new(Vec::new()));
        let mut silent = || again.borrow_mut().push(link.status.take());
        let drive = Drive {
            run: run(3),
            stopping: Box::new(move || {
                let _ = at_stop.status.take();
            }),
            park: &mut silent,
            park_calls: 2,
            ..Drive::plain()
        };
        let next = incarnation(&world, &link, drive);
        let ending = next.ending.expect("a retired role ends its incarnation");
        assert_eq!(
            (ending.exit, ending.left, again.take()),
            (Exit::Retired, Some(Exit::Stopped), vec![None; 4]),
            "{began:?}: the next incarnation reads the retired role, and its park publishes nothing to its stop"
        );
    }
}

#[test]
fn a_park_over_a_name_whose_shard_record_moved_to_another_owner_gives_the_agent_no_word_on_that_shard()
 {
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    let world = World::warm(false);
    rewrite(&world.store, |record| ShardRecord {
        standby: Some(c_host()),
        ..record
    });
    let retire = Status {
        ended: Some(Label::Retire),
        ..Status::idle(shard, holder.volume, run(2), Phase::Parked)
    };
    let link = Rc::new(Link::default());
    let lands = world.store.clone();
    let vet: Vet = Box::new(move |_, _, _, _| {
        name_lands(&lands, holder.volume, another);
        Ok(())
    });
    let (at_stop, stood) = (Rc::clone(&link), Rc::new(Cell::new(None)));
    let stopped = Rc::clone(&stood);
    let (mut agent, placement) = agent_of(&world);
    let (behind, read) = (world.store.clone(), RefCell::new(Vec::new()));
    let mut now = 0;
    let mut turn = || {
        now += RESTART_GRACE_US / 2;
        let (found, call) = (link.status.take(), read.borrow().len());
        let first = stood.get().filter(|_| call == 0);
        let statuses: Vec<Status> = first.into_iter().chain(found).collect();
        let synced = Synced {
            records: &[shard_now(&behind)],
            directory: &directory(1, &placement),
        };
        let inputs = Turn {
            statuses: &statuses,
            sync: Some(synced),
            clock: clock(now),
            ..Turn::NONE
        };
        let out = agent.turn(now, inputs);
        assert!(
            out.refused.is_empty(),
            "the agent refused {:?} of its turn",
            out.refused
        );
        let entry = out.report.as_ref().map(|report| {
            let report = Reader::default().accept(report, reader_key).unwrap();
            report.entries.iter().any(|entry| entry.shard == shard)
        });
        read.borrow_mut().push((found, agent.healthy(now), entry));
        if call == 0 {
            rewrite(&behind, |record| ShardRecord {
                owner: host(21),
                ..record
            });
        }
    };
    let drive = Drive {
        vet,
        stopping: Box::new(move || stopped.set(at_stop.status.take())),
        park: &mut turn,
        park_calls: 2,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(
        (ending.left, shard_now(&world.store).owner),
        (Some(Exit::Stopped), host(21)),
        "the park stays while the name stands, under a shard record that names the other owner"
    );
    let read = read.take();
    let found: Vec<_> = read.iter().map(|(found, ..)| *found).collect();
    let bits: Vec<_> = read.iter().map(|(_, healthy, _)| *healthy).collect();
    let entries: Vec<_> = read.iter().map(|(.., entry)| *entry).collect();
    assert_eq!(
        (found, bits, entries),
        (vec![Some(retire); 4], vec![true; 4], vec![Some(false); 4]),
        "what each call of `park` found in the cell, the health bit, and whether the sealed report holds an entry of the shard"
    );
}

#[test]
fn a_park_on_a_request_to_retire_stays_through_another_shard_s_name_and_its_leaving() {
    use crate::failover::records::Record;
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    let volume = Key::Volume(holder.volume);
    let world = World::fresh();
    let named = |store: &Shared| {
        let item = store.0.borrow().current(&volume).cloned().unwrap();
        VolumeRecord::decode(&item.value).unwrap().shard
    };
    let original = named(&world.store);
    let link = Rc::new(Link::default());
    let (at_stop, lands) = (Rc::clone(&link), world.store.clone());
    let stopping = Box::new(move || {
        let _ = at_stop.status.take();
        name_lands(&lands, holder.volume, another);
    });
    let (behind, took) = (world.store.clone(), RefCell::new(Vec::new()));
    let mut turn = || {
        took.borrow_mut().push((link.status.take(), named(&behind)));
        if took.borrow().len() == 1 {
            crate::host::duties::tests::rewrite::<VolumeRecord>(&behind, volume, |named| {
                VolumeRecord {
                    shard: original,
                    ..named
                }
            });
        }
    };
    let drive = Drive {
        refused: Some(SpdkAttachError::Connect),
        stopping,
        park: &mut turn,
        park_calls: 2,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a fresh role runs its sequence");
    assert!(matches!(ending.exit, Exit::Retire(_)), "{:?}", ending.exit);
    let retire = refused_connect_request(&world.store);
    let named_in = |call: usize| if call == 0 { Some(another) } else { original };
    let expected: Vec<_> = (0..4).map(|call| (Some(retire), named_in(call))).collect();
    assert_eq!(
        (ending.left, took.take()),
        (Some(Exit::Stopped), expected),
        "the park stays to its stop: what each call of `park` found in the cell, and the name on the volume's record"
    );
}

#[test]
fn a_park_on_a_request_to_retire_that_a_name_caused_stays_once_the_name_is_gone() {
    use crate::failover::records::Record;
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    let volume = Key::Volume(holder.volume);
    let world = World::fresh();
    let named = |store: &Shared| {
        let item = store.0.borrow().current(&volume).cloned().unwrap();
        VolumeRecord::decode(&item.value).unwrap().shard
    };
    let original = named(&world.store);
    let link = Rc::new(Link::default());
    let lands = world.store.clone();
    let vet: Vet = Box::new(move |_, _, _, _| {
        name_lands(&lands, holder.volume, another);
        Ok(())
    });
    let at_stop = Rc::clone(&link);
    let (behind, took) = (world.store.clone(), RefCell::new(Vec::new()));
    let mut turn = || {
        took.borrow_mut().push((link.status.take(), named(&behind)));
        if took.borrow().len() == 1 {
            crate::host::duties::tests::rewrite::<VolumeRecord>(&behind, volume, |named| {
                VolumeRecord {
                    shard: original,
                    ..named
                }
            });
        }
    };
    let drive = Drive {
        vet,
        stopping: Box::new(move || {
            let _ = at_stop.status.take();
        }),
        park: &mut turn,
        park_calls: 2,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a fresh role runs its sequence");
    assert!(matches!(ending.exit, Exit::Retire(_)), "{:?}", ending.exit);
    let target = Target::of(&shard_now(&world.store));
    let retire = requested(target, fresh_request_entry(RecoveryCheck::Volume, None));
    let named_in = |call: usize| if call == 0 { Some(another) } else { original };
    let expected: Vec<_> = (0..4).map(|call| (Some(retire), named_in(call))).collect();
    assert_eq!(
        (ending.left, took.take()),
        (Some(Exit::Stopped), expected),
        "the park stays to its stop: what each call of `park` found in the cell, and the name on the volume's record"
    );
}

/// A park keeps its parked status in the host's reports under a view period longer than the agent's staleness
/// bound. The caller's view period is five status periods here. The host's agent turns once in each call of
/// `park`, a status period apart, over the status the link's cell holds, and seals a report a status period:
/// every report it seals, those past the staleness bound among them, carries the retired tenure's entry with its
/// flip request. A parked status published once a view period would be gone from the reports sealed between
/// the staleness bound and the period's end.
#[test]
fn a_park_keeps_its_parked_status_in_the_agent_s_reports_across_the_staleness_bound() {
    let world = World::warm(false);
    let link: &'static Link = Box::leak(Box::default());
    let shard = inputs().shard();
    let (mut agent, placement) = agent_of(&world);
    let store = world.store.clone();
    let sealed = Rc::new(RefCell::new(Vec::new()));
    let (reports, mut now) = (Rc::clone(&sealed), 0);
    let mut turn = move || {
        now += STATUS_US;
        let statuses: Vec<Status> = link.status.take().into_iter().collect();
        let synced = Synced {
            records: &[shard_now(&store)],
            directory: &directory(1, &placement),
        };
        let inputs = Turn {
            statuses: &statuses,
            sync: Some(synced),
            clock: clock(now),
            ..Turn::NONE
        };
        let out = agent.turn(now, inputs);
        if let Some(report) = &out.report {
            let report = Reader::default().accept(report, reader_key).unwrap();
            let mut entries = report.entries.iter().filter(|entry| entry.shard == shard);
            reports
                .borrow_mut()
                .push((now, entries.any(|entry| entry.flip)));
        }
    };
    let drive = Drive {
        hooked: Some(Box::new(|_| None)),
        serving: retiring(),
        park: &mut turn,
        park_calls: 5,
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(matches!(ending.exit, Exit::Retire(_)), "{:?}", ending.exit);
    assert_eq!(ending.left, Some(Exit::Stopped));
    let sealed = sealed.take();
    let late = sealed.iter().filter(|(at, _)| *at > STALE_US + STATUS_US);
    assert!(late.count() >= 2, "reports past the bound: {sealed:?}");
    assert!(
        sealed.iter().all(|(_, flips)| *flips),
        "each report carries the parked tenure's flip request: {sealed:?}"
    );
}

/// A park publishes its parked status as it begins and again before each period, whether the cell took it or
/// not: the agent of this case takes the cell's status in each period and finds a parked status every time, where
/// a status published once would be gone after the first take.
#[test]
fn a_park_publishes_its_parked_status_again_before_each_period() {
    let world = World::warm(false);
    let link: &'static Link = Box::leak(Box::default());
    let taken = Rc::new(Cell::new(0_u32));
    let counted = Rc::clone(&taken);
    let mut agent = move || {
        let parked = link.status.take().map(|status| status.phase);
        if parked == Some(Phase::Parked) {
            counted.set(counted.get() + 1);
        }
    };
    let drive = Drive {
        exit: Some(Exit::Retired),
        park: &mut agent,
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(ending.left, Some(Exit::Stopped));
    let periods = ran.events.iter().filter(|event| **event == "park").count();
    assert_eq!((periods, taken.get()), (2, 2), "{:?}", ran.events);
}

/// The simulated clock treats each `park` call as one status period.
#[test]
fn a_living_park_publishes_through_store_outages_of_90_s_and_120_s_with_no_gap_past_2_7_s() {
    const DEADLINE_US: u64 = 833_333;
    const S: u64 = 1_000_000;
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    for outage_s in [90, 120] {
        let world = World::warm(false);
        rewrite(&world.store, |record| ShardRecord {
            standby: Some(c_host()),
            ..record
        });
        let owned = Link::default();
        let link = &owned;
        let (mut agent, placement) = agent_of(&world);
        let (store, record) = (world.store.clone(), shard_now(&world.store));
        let issued = move |store: &Shared| {
            let sim = store.0.borrow();
            sim.requests(&Key::Volume(holder.volume)) + sim.requests(&Key::Shard(shard))
        };
        let gaps = Rc::new(RefCell::new(Vec::new()));
        let (found, mut calls, mut base, mut last) = (Rc::clone(&gaps), 0, None, None);
        let mut turn = move || {
            calls += 1;
            let requests = issued(&store);
            let now = calls * S + (requests - *base.get_or_insert(requests)) * DEADLINE_US;
            let out = (10 * S..(10 + outage_s) * S).contains(&now);
            let parked = link
                .status
                .take()
                .expect("a park publishes ahead of each call");
            assert_eq!(parked.phase, Phase::Parked, "at {now} us");
            let synced = Synced {
                records: &[record],
                directory: &directory(1, &placement),
            };
            let inputs = Turn {
                statuses: &[parked],
                sync: Some(synced),
                clock: clock(now),
                ..Turn::NONE
            };
            assert!(agent.turn(now, inputs).refused.is_empty());
            let gap = last.replace(now).map(|last| now - last);
            let healthy = agent.healthy(now) && agent.healthy(now + 2_666_666);
            found.borrow_mut().push((gap, healthy));
            if out && calls % 2 == 0 {
                store.schedule(Arm::Unavailable);
            }
        };
        let drive = Drive {
            exit: Some(Exit::Retired),
            park: &mut turn,
            park_calls: 2,
            park_periods: (outage_s as u32 + 30) / 2,
            ..Drive::plain()
        };
        let ran = incarnation(&world, link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert_eq!(
            ending.left,
            Some(Exit::Stopped),
            "{outage_s} s: the park stays to its stop"
        );
        let gaps = gaps.take();
        assert!(gaps.iter().all(|&(_, healthy)| healthy), "{outage_s} s");
        let kinds: std::collections::BTreeSet<u64> =
            gaps.iter().filter_map(|&(gap, _)| gap).collect();
        assert_eq!(
            kinds.into_iter().collect::<Vec<_>>(),
            [S, S + DEADLINE_US, S + 2 * DEADLINE_US],
            "{outage_s} s: the gaps between two publications: inside a view period, across a role read that \
             failed at its first request, and across one that returned"
        );
        let failed = gaps
            .iter()
            .filter(|&&(gap, _)| gap == Some(S + DEADLINE_US));
        assert!(
            failed.count() as u64 >= outage_s / 3,
            "{outage_s} s: the role reads failed for the length of the outage"
        );
    }
}

/// A stop request set between two calls of `park` inside one view period ends the park there. The caller's
/// view period takes five calls here and the request is set inside the second: the park ends behind that call,
/// with no third call, and reads no role behind its first read.
#[test]
fn a_stop_request_set_inside_a_view_period_ends_the_park_between_two_calls_of_park() {
    let (world, link) = (World::warm(false), Link::default());
    let drive = Drive {
        exit: Some(Exit::Retired),
        park_calls: 5,
        stops_in_park: Some(2),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(
        (ending.exit, ending.left),
        (Exit::Retired, Some(Exit::Stopped))
    );
    let calls = ran.events.iter().filter(|event| **event == "park").count();
    assert_eq!(calls, 2, "{:?}", ran.events);
    let requests = ran.recorder.take();
    assert!(
        matches!(
            requests[..],
            [Request::Read(Key::Volume(_)), Request::Read(Key::Shard(_))]
        ),
        "behind the stop, the park's first role read alone: {requests:?}"
    );
}

/// A role read of a park that unwinds ends the park through its one end, [`Rerun::Unwound`], and leaves through
/// no unwind of the incarnation. The park's first period rewrites the shard record and makes the log's write
/// unwind, so the next role read raises the watermark in a log that unwinds.
#[test]
fn a_park_whose_later_role_read_unwinds_ends_unwound() {
    let (world, link) = (World::warm(false), Link::default());
    let log = MemLog::default();
    let (unwinding, store) = (log.clone(), world.store.clone());
    let mut rewritten = move || {
        rewrite(&store, |record| record);
        unwinding.unwind.set(true);
    };
    let drive = Drive {
        exit: Some(Exit::Retired),
        log,
        park: &mut rewritten,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(ending.exit, Exit::Retired);
    assert_eq!(ending.left, Some(Exit::Rerun(Rerun::Unwound)));
    let periods = ran.events.iter().filter(|event| **event == "park").count();
    assert_eq!(periods, 1, "{:?}", ran.events);
}

/// A path of an incarnation that hands the caller's serving clock to no authority, ahead of a tenure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unclocked {
    /// A retired role, whose end parks: `recover` holds the clock.
    Retired,
    /// The incarnation waits with `Role::Unnamed`.
    Waits,
    /// A restart role over a record of another reach, whose refusal parks: `begin` holds the clock.
    Reach,
    /// Serving periods that pass the window of the inputs' bounds: the driver holds the clock.
    Periods,
    /// A role read that fails: `begin` holds the clock.
    RoleRead,
    /// Records the caller's vetting step refuses: `begin` holds the clock.
    Vetted,
    /// A restart role whose lookup of a peer's instance unwinds: `begin` holds the clock.
    Lookup,
    /// The reading of the turn clock that dates the start unwinds: `begin` holds the clock.
    Start,
    /// A reading of the wait for the agent's take unwinds: `begin` holds the clock.
    Take,
    /// The caller's vetting step unwinds: `begin` holds the clock.
    Unvetted,
}

impl Unclocked {
    const ALL: [Self; 10] = [
        Self::Retired,
        Self::Waits,
        Self::Reach,
        Self::Periods,
        Self::RoleRead,
        Self::Vetted,
        Self::Lookup,
        Self::Start,
        Self::Take,
        Self::Unvetted,
    ];

    fn unparked(self) -> &'static [&'static str] {
        match self {
            Self::Waits => &["park", "park", "told"],
            _ => &["told"],
        }
    }
}

/// One incarnation on `path`, under a serving clock whose drop unwinds where `sours`, and the device commands
/// its registry took.
fn unclocked(path: Unclocked, sours: bool) -> (Ran, usize) {
    let clock: Box<dyn ServingClock> = match sours {
        true => Box::new(SourClock),
        false => Box::new(ZeroClock),
    };
    unused(path, clock, Box::new(|| {}))
}

/// One incarnation on `path` under `clock`, with `connecting` held by its connect, which no path of
/// [`Unclocked`] calls, and the device commands its registry took.
fn unused(
    path: Unclocked,
    clock: Box<dyn ServingClock>,
    connecting: Box<dyn FnMut()>,
) -> (Ran, usize) {
    use crate::failover::single_reach::tests::single;
    let world = match path {
        Unclocked::Retired => World::retired(),
        _ => World::warm(false),
    };
    match path {
        Unclocked::Waits => rewrite(&world.store, |record| ShardRecord {
            owner: c_host(),
            standby: None,
            ..record
        }),
        Unclocked::Reach => rewrite(&world.store, |record| single(record, Reach::Attached)),
        Unclocked::RoleRead => world.store.schedule(Arm::Unavailable),
        Unclocked::Lookup => another_host_attaches(&world),
        _ => {}
    }
    let (sum, periods) = periods_past_their_sum();
    let drive = Drive {
        clock,
        connecting,
        ..Drive::plain()
    };
    let drive = match path {
        Unclocked::Periods => Drive {
            window: Some(sum),
            serving: Serving {
                periods,
                ..linked()
            },
            ..drive
        },
        Unclocked::Vetted => Drive {
            vet: Box::new(|_, _, _, _| Err("the records read otherwise".to_owned())),
            ..drive
        },
        Unclocked::Lookup => Drive {
            lookup_unwinds: true,
            ..drive
        },
        Unclocked::Start | Unclocked::Take => {
            let unwinds = 1 + u32::from(path == Unclocked::Take);
            Drive {
                taken_us: u64::from(unwinds - 1) * STATUS_US,
                reading: Box::new(move |reading, _, _| {
                    if reading == unwinds {
                        std::panic::resume_unwind(Box::new("the turn clock unwound"));
                    }
                }),
                ..drive
            }
        }
        Unclocked::Unvetted => Drive {
            vet: Box::new(|_, _, _, _| {
                std::panic::resume_unwind(Box::new("the vetting step unwound"))
            }),
            ..drive
        },
        _ => drive,
    };
    let ran = incarnation(&world, &Link::default(), drive);
    let commands = commands(&world.registry).len();
    (ran, commands)
}

/// An end of an incarnation that handed the caller's serving clock to no authority drops that clock inside an
/// unwind boundary, in the phase that holds it: `recover` for a retired role, `stand_by` for an unnamed role, `begin` for
/// a refused reach, a failed role read, records its vetting step refuses, a lookup that unwinds, a reading of
/// the turn clock that unwinds at the start or in the wait for the take and a vetting step that unwinds, and
/// the driver for serving periods refused ahead of `begin`. Where the clock's drop unwinds, no unwind leaves through
/// `incarnate` and the incarnation ends `Rerun(Unwound)` as a refused open that keeps the cause the same path
/// ends with under a clock that drops in quiet; the exit does not
/// park and no path took a custody, so no stop and no park run, the transport and the store client return, and
/// no device command was issued.
#[test]
fn a_serving_clock_whose_drop_unwinds_unused_ends_the_incarnation_unwound_as_a_refused_open() {
    let unwound = Exit::Rerun(Rerun::Unwound);
    let mut left = Vec::new();
    for path in Unclocked::ALL {
        let (quiet, _) = unclocked(path, false);
        let quiet = quiet.ending.expect("an incarnation that ended").open;
        let run = std::panic::AssertUnwindSafe(|| unclocked(path, true));
        let Ok((ran, commands)) = std::panic::catch_unwind(run) else {
            left.push(path);
            continue;
        };
        let ending = ran.ending.expect("an incarnation that ended");
        assert_eq!(ending.exit, unwound, "{path:?}");
        assert_eq!(ending.open, quiet, "{path:?}: the quiet end's cause");
        assert_eq!(ran.opened, Some(ending.open), "{path:?}");
        assert_eq!(
            ran.events,
            path.unparked(),
            "{path:?}: the view periods of a wait and one report"
        );
        assert_eq!(
            (ending.stopped, ending.left, ran.custody),
            (Stopped::Nothing(()), None, None),
            "{path:?}: no stop and no park behind the end, and the transport returns"
        );
        assert!(ending.client.is_some(), "{path:?}: the client returns");
        assert!(ending.unpublished.is_none(), "{path:?}");
        assert_eq!(commands, 0, "{path:?}: no device command");
    }
    assert!(
        left.is_empty(),
        "an unwind left through incarnate on {left:?}"
    );
}

#[test]
fn an_unnamed_role_whose_unused_clock_s_drop_unwinds_ends_unwound_and_keeps_the_cause_of_its_stopped_wait()
 {
    let stopped = Opening::Refused(Cause::Exit(Exit::Stopped));
    let (quiet, _) = unclocked(Unclocked::Waits, false);
    let ending = quiet.ending.expect("the wait's end");
    assert_eq!((ending.exit, ending.open), (Exit::Stopped, stopped.clone()));
    assert_eq!(quiet.events, ["park", "park", "told"]);

    let run = std::panic::AssertUnwindSafe(|| unclocked(Unclocked::Waits, true));
    let (sour, commands) =
        std::panic::catch_unwind(run).expect("no unwind leaves through incarnate");
    let unwound = Exit::Rerun(Rerun::Unwound);
    let ending = sour.ending.expect("the role's end");
    assert_eq!(ending.open, stopped, "the wait's end keeps its cause");
    assert_eq!((ending.exit, ending.left), (unwound, None));
    assert_eq!(sour.opened, Some(ending.open));
    assert_eq!(sour.events, ["park", "park", "told"]);
    assert_eq!((ending.stopped, sour.custody), (Stopped::Nothing(()), None));
    assert!(ending.client.is_some() && commands == 0);
}

/// No path of [`Unclocked`] calls its connect: `recover` holds the fencer of a retired role and `stand_by` that of an unnamed role, which
/// waits, and every other path ends ahead of a fencer, in `begin` or, for refused periods, in the driver. Each
/// drops the unused serving clock and then the connect, never called, inside an unwind boundary of its own.
/// So beside a connect whose capture unwinds as it drops, under a clock that drops in quiet and under one whose
/// drop unwinds, no unwind leaves through `incarnate`: the clock drops first and neither drops while its thread
/// is panicking, the connect is not called, the incarnation ends `Rerun(Unwound)` as a refused open that keeps
/// the cause the same path ends with where both drop in quiet, told once, no stop and no park run, the
/// transport and the store client return, and no device command was issued. A connect left to the implicit
/// drop of the frame that holds it unwinds through `incarnate` in the place of that end.
#[test]
fn a_connect_whose_drop_unwinds_uncalled_ends_the_incarnation_unwound_as_a_refused_open() {
    let unwound = Exit::Rerun(Rerun::Unwound);
    let mut left = Vec::new();
    let paths = Unclocked::ALL.into_iter();
    for (path, clock_unwinds) in paths.flat_map(|path| [(path, false), (path, true)]) {
        let (quiet, _) = unclocked(path, false);
        let quiet = quiet.ending.expect("an incarnation that ended").open;
        let watch = Watch::default();
        let clock = Box::new(WatchedClock {
            watch: Rc::clone(&watch),
            unwinds: clock_unwinds,
        });
        let held = WatchedCapture {
            watch: Rc::clone(&watch),
            unwinds: true,
        };
        let connected = Rc::new(Cell::new(false));
        let connects = Rc::clone(&connected);
        let connecting = Box::new(move || {
            let _held = &held;
            connects.set(true);
        });
        let run = std::panic::AssertUnwindSafe(|| unused(path, clock, connecting));
        let ran = std::panic::catch_unwind(run);
        let drops = watch.borrow().clone();
        let Ok((ran, commands)) = ran else {
            left.push((path, clock_unwinds, drops));
            continue;
        };
        assert_eq!(drops, CLOCK_THEN_CONNECTOR, "{path:?} {clock_unwinds}");
        assert!(!connected.get(), "{path:?}: the connect was not called");
        let ending = ran.ending.expect("an incarnation that ended");
        assert_eq!(ending.exit, unwound, "{path:?} {clock_unwinds}");
        let cause = quiet;
        // The two ends the driver and `begin` reach first, by their own values: the periods' fault and the
        // failed role read's rerun.
        let named = match path {
            Unclocked::Periods => Some(Exit::Fault(UNWINDOWED.to_owned())),
            Unclocked::RoleRead => Some(Exit::Rerun(Rerun::Records)),
            _ => None,
        };
        if let Some(named) = named {
            assert_eq!(cause, Opening::Refused(Cause::Exit(named)), "{path:?}");
        }
        assert_eq!(ending.open, cause, "{path:?}: the quiet end's cause");
        assert_eq!(ran.opened, Some(ending.open), "{path:?}");
        assert_eq!(
            ran.events,
            path.unparked(),
            "{path:?}: the view periods of a wait and one report"
        );
        assert_eq!(
            (ending.stopped, ending.left, ran.custody),
            (Stopped::Nothing(()), None, None),
            "{path:?}: no stop and no park behind the end, and the transport returns"
        );
        assert!(ending.client.is_some(), "{path:?}: the client returns");
        assert_eq!(commands, 0, "{path:?}: no device command");
    }
    assert!(
        left.is_empty(),
        "an unwind left through incarnate on {left:?}"
    );
}

/// What an incarnation that ended unwound with no custody leaves: `Rerun(Unwound)` as a refused open whose
/// cause is that exit, with no stop and no park, the transport and the store client returned, no status
/// unpublished and no device command issued.
fn ended_unwound(ran: &Ran, commands: usize) -> Result<(), &'static str> {
    let unwound = Exit::Rerun(Rerun::Unwound);
    let Some(ending) = &ran.ending else {
        return Err("the incarnation returned no end");
    };
    if ending.exit != unwound || ending.open != Opening::Refused(Cause::Exit(unwound)) {
        return Err("the end is another than a refused open of the unwind's exit");
    }
    if (ending.stopped, &ending.left, ran.custody) != (Stopped::Nothing(()), &None, None) {
        return Err("a stop or a park ran, or the transport did not return");
    }
    if ending.client.is_none() || ending.unpublished.is_some() {
        return Err("the store client did not return, or a status came back unpublished");
    }
    match commands {
        0 => Ok(()),
        _ => Err("a device command was issued"),
    }
}

/// Where a called vetting step unwinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unwinds {
    /// In its body.
    Body,
    /// In the drop of its capture, behind a body that admitted the records.
    Capture,
}

/// Through the driver, a vetting step that a restart role or a fresh role calls and that unwinds, in its body
/// or in the drop of its capture as the call consumes it, ends the incarnation `Rerun(Unwound)` inside the
/// boundary of that call: no unwind leaves through `incarnate`. The step was called once, with the role of the
/// role read, and its capture dropped once. The caller is told of the refused open once, with the exit as its
/// cause; no custody was taken and the exit does not park, so no stop runs and the transport returns; the store
/// client returns; the store took reads alone, so the sequence wrote nothing; and no device command was issued.
#[test]
fn a_called_vetting_step_that_unwinds_ends_the_incarnation_unwound_with_no_write_and_no_device_command()
 {
    let mut left = Vec::new();
    for row in [
        (Role::Restart, Unwinds::Body),
        (Role::Restart, Unwinds::Capture),
        (Role::Fresh, Unwinds::Body),
        (Role::Fresh, Unwinds::Capture),
    ] {
        let (role, unwinds) = row;
        let world = match role {
            Role::Restart => World::warm(false),
            _ => World::fresh(),
        };
        let (calls, drops) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (called, roles) = (Rc::clone(&calls), Rc::new(RefCell::new(Vec::new())));
        let captured = Captured {
            drops: Rc::clone(&drops),
            bursts: unwinds == Unwinds::Capture,
        };
        let seen = Rc::clone(&roles);
        let vet: Vet = Box::new(move |_, read, _, _| {
            let _held = &captured;
            called.set(called.get() + 1);
            seen.borrow_mut().push(read);
            if unwinds == Unwinds::Body {
                std::panic::resume_unwind(Box::new("the vetting step unwound"));
            }
            Ok(())
        });
        let drive = Drive {
            vet,
            ..Drive::plain()
        };
        let run = std::panic::AssertUnwindSafe(|| incarnation(&world, &Link::default(), drive));
        let Ok(ran) = std::panic::catch_unwind(run) else {
            left.push(row);
            continue;
        };
        let commands = commands(&world.registry).len();
        assert_eq!(ended_unwound(&ran, commands), Ok(()), "{row:?}");
        assert_eq!(ran.events, ["told"], "{row:?}: one report alone");
        assert_eq!(
            (calls.get(), drops.get(), roles.take()),
            (1, 1, vec![role]),
            "{row:?}: one call, with the role of the role read, and one drop"
        );
        let requests = ran.recorder.take();
        let reads = requests
            .iter()
            .all(|request| matches!(request, Request::Read(_)));
        assert!(reads && !requests.is_empty(), "{row:?}: {requests:?}");
    }
    assert!(
        left.is_empty(),
        "an unwind left through incarnate on {left:?}"
    );
}

/// The deploy gate reads no handled exit from the entry that a tenure reports under a transfer request it held
/// pending when a no-holder hold withdrew it. The entry is the product's: the serving loop and the duties publish
/// its status on the transfer harness's stage, the host's agent seals that status into a report, and the report
/// reader decodes it under the owner's key alone. The control reads the entry: it holds the exit `waiting` under
/// the operation the stage sealed its request with, beside the withdrawal `unheld`. A gate rebuilt with the one
/// transfer of the shard under that operation, admitted on the target's report of that time, reads its first tick
/// on the owner's report, over the record the request was sealed for. The owner then reports the shard no more,
/// and a second tick past the window reads the record that a completed transfer leaves: the target at the count
/// of its own bump, served behind a completed lineage recovery with a standby enrolled again. The gate keeps the
/// action unreleased and halts nothing. Over the same report with the planned cause in the hold's place the
/// second tick releases the action, so the entry's cause is the one reading that keeps the slot.
#[test]
fn a_gate_reads_no_handled_exit_from_a_tenure_withdrawn_to_a_no_holder_hold_under_a_pending_transfer()
 {
    use crate::failover::report::{ExitStatus, Withdrawal as Reported};
    use crate::failover::rollout::tests as fixture;
    use crate::failover::rollout::{Action, ActionKind, Gate, Reason, State as Gated};
    let (record, status) = crate::host::duties::transfer_tests::pending_at_a_no_holder_hold();
    let (own, third) = (record.owner, host(21));
    let target = record
        .standby
        .expect("the request's record names its standby");
    // The operation the stage seals its one request under (`transfer_request`).
    let sent = fixture::operation(1);
    let (mut agent, placement) = agent_at(own);
    let synced = Synced {
        records: &[record],
        directory: &directory(1, &placement),
    };
    let inputs = Turn {
        statuses: &[status],
        sync: Some(synced),
        clock: clock(STATUS_US),
        ..Turn::NONE
    };
    let sealed = agent.turn(STATUS_US, inputs).report;
    let sealed = sealed.expect("the agent seals a report on its first turn");
    let owner_key = |writer| reader_key(writer).filter(|_| writer == own);
    let sealed = Reader::default().accept(&sealed, owner_key).unwrap();
    let held = (sealed.entries.iter()).find(|entry| entry.shard == record.shard);
    let held = held.expect("the report holds the shard's entry");
    assert_eq!(
        (held.exit, held.withdrawal),
        (
            fixture::exit(sent, ExitStatus::Waiting),
            Some(Reported::Unheld)
        ),
        "the request's exit and the cause of the hold's entry"
    );
    let mut planned = sealed.clone();
    for entry in &mut planned.entries {
        entry.withdrawal = entry.withdrawal.map(|_| Reported::Planned);
    }
    let read = [&sealed, &planned].map(|report| {
        let mut zone = fixture::World::new();
        let hosted = zone.hosts[&host(1)].clone();
        zone.hosts = [own, target, third]
            .map(|host| (host, hosted.clone()))
            .into();
        zone.records.clear();
        zone.states.clear();
        zone.entries.clear();
        zone.put(record);
        let admission = zone.report(target);
        let action = Action {
            id: sent,
            host: own,
            shard: (record.shard, record.generation, record.attempts),
            volume: record.active,
            kind: ActionKind::Transfer { target },
            seen: Some((admission.writer.boot, admission.sequence)),
            admitted_us: zone.now_us,
            retry: 0,
            saved: record.checkpoint.is_some(),
        };
        let mut gate = Gate::new(fixture::bounds());
        gate.rebuild([action], [], None, zone.now_us).unwrap();
        zone.later(1);
        let mut view = zone.observation();
        let owner = view.hosts.iter_mut().find(|fact| fact.host == own);
        owner.expect("the view lists the owner's host").report = Some(report);
        let first = gate.tick(&view, Vec::new());
        assert_eq!(
            (first.state, first.reason, gate.unreleased().count()),
            (Gated::Verifying, None, 1),
            "the tick that reads the owner's report"
        );
        zone.later(20);
        zone.complete(&action);
        zone.departed.clear();
        zone.records.get_mut(&record.shard).unwrap().standby = Some(third);
        let second = fixture::tick(&mut gate, &mut zone, Vec::new());
        let unreleased = gate.unreleased().count();
        (second.state, second.reason, unreleased, gate.halt())
    });
    let kept = (Gated::Verifying, None, 1, None);
    let released = (Gated::Idle, Some(Reason::NoWave), 0, None);
    assert_eq!(
        read,
        [kept, released],
        "the report as sealed, then with the planned cause"
    );
}

#[test]
fn an_incarnation_in_the_initial_time_namespace_publishes_starting_and_runs_its_sequence() {
    for time in [Source::INITIAL, Source::SINGLE] {
        let link: &'static Link = Box::leak(Box::default());
        let (seen, ended, reads) = begun_under(&time, link, 1, locked(link), |_| {});
        assert_eq!((starting_precedes(&seen), ended), (Ok(()), None));
        assert_eq!(reads, 1);
        let starting = link.status.take().expect("the Starting status");
        assert_eq!(starting.phase, Phase::Starting);
    }
}

#[test]
fn an_incarnation_in_another_time_namespace_ends_ahead_of_its_starting_status() {
    let other = PROC_TIME_INIT_INO + 1;
    let link: &'static Link = Box::leak(Box::default());
    let (seen, ended, reads) = begun_under(&Source::reading(other), link, 1, locked(link), |_| {});
    let cause = Cause::TimeNamespace(Refused::Other { inode: other });
    assert_eq!(ended, Some((Exit::Rerun(Rerun::TimeNamespace), cause)));
    assert_eq!((seen, reads), (Vec::new(), 0));
    assert_eq!(link.status.take(), None);
}

#[test]
fn an_incarnation_whose_time_namespace_is_unread_ends_the_same_way() {
    let kind = std::io::ErrorKind::NotFound;
    let link: &'static Link = Box::leak(Box::default());
    let (seen, ended, reads) =
        begun_under(&Source::unreadable(kind), link, 1, locked(link), |_| {});
    let cause = Cause::TimeNamespace(Refused::Unverified { kind });
    assert_eq!(ended, Some((Exit::Rerun(Rerun::TimeNamespace), cause)));
    assert_eq!((seen, reads), (Vec::new(), 0));
    assert_eq!(link.status.take(), None);
}

#[test]
fn a_start_on_a_drive_that_is_live_under_another_layout_ends_ahead_of_every_write_and_of_the_connect()
 {
    use crate::bind::DeviceKind;
    use crate::host::plan::Plan;
    use crate::host::plan::tests::{configured, cpus, shared_by};
    use crate::host::ranges::one_layout;
    use crate::host::recover_reach_tests::mapped;
    use crate::storage::device::connect::Connected;
    const DRIVE: &str = "vol-0123456789abcd";
    const LAST: &str = "vol-0123456789abcd21";
    let entry = |name: &str| crate::bind::NvmeBinding {
        volume: name.to_owned(),
        capacity: 5_625_000_000_000,
        ..mapped(DeviceKind::Nvme)
    };
    let whole = Plan::of(&configured(), cpus(), Some(&entry(DRIVE))).unwrap();
    let ranged = Plan::of_range(&shared_by(2), cpus(), &entry(LAST)).unwrap();
    for (plan, own, other, epoch, role) in [
        (&whole, DRIVE, LAST, 0, Role::Fresh),
        (&ranged, LAST, DRIVE, 0, Role::Fresh),
        (&whole, DRIVE, LAST, 2, Role::Restart),
        (&ranged, LAST, DRIVE, 2, Role::Restart),
    ] {
        let named = |name: &str| VolumeRecord {
            volume: VolumeId::new(name).unwrap(),
            ..fresh_tests::volume_record()
        };
        let shard = ShardRecord {
            active: VolumeId::new(own).unwrap(),
            ..fresh_tests::shard_record(epoch)
        };
        let store = fresh_tests::store(shard, named(own));
        let live = VolumeRecord {
            shard: None,
            ..named(other)
        };
        let mut seed = Client::open(store.clone(), MemLog::default()).unwrap();
        seed.create(Key::Volume(live.volume), live).unwrap();
        let recorder = Recorder::new(&store);
        let log = fresh_tests::Log::default();
        let mut local = fresh_tests::records(&log);
        let (arena, steps) = (arena_with(16, 9), Ticking::default());
        let mut plane = fresh_tests::plane();
        let (mut refusals, mut status) = (Refusals::default(), RecoveryStatus::NO_ATTEMPT);
        let link = Link::default();
        let announce = Announce {
            link: &link,
            run: run(2),
            ended: None,
            unsettled: false,
            tries: NonZeroU32::MIN,
            taken_us: 0,
        };
        let fixed = inputs();
        let holder = Holder {
            volume: VolumeId::new(own).unwrap(),
            ..*fixed.holder()
        };
        let given = Inputs::new(fixed.shard(), holder, fixed.bounds(), fixed.limits(), 4).unwrap();
        let unbound = |_| None;
        let connects = Cell::new(0_u32);
        let connect = || -> Connected<Reserving> {
            connects.set(connects.get() + 1);
            Err(ConnectError::Attach(SpdkAttachError::Connect))
        };
        let shown = [("", Some(DRIVE)), ("owner.1", Some(LAST))];
        let root = crate::host::ranges::tests::drive_root(&format!("vetted-{own}-{epoch}"), &shown);
        let state = if own == DRIVE {
            root.clone()
        } else {
            root.join("owner.1")
        };
        let vet =
            |client: &mut Client<Recorder, MemLog>,
             role: Role,
             volume: &VolumeRecord,
             _: &ShardRecord| one_layout(plan, client, (role, &state), volume);
        let mut client = Client::open(recorder.clone(), MemLog::default()).unwrap();
        let begun = begin(
            (
                &HostGate::qualified(),
                &StandbyGate::qualified(),
                &Source::INITIAL,
            ),
            &announce,
            (&given, &unbound, Execution::new([0; EXECUTION]), vet),
            Sources {
                client: &mut client,
                local: &mut local,
                plane: &mut plane,
                refusals: &mut refusals,
            },
            Device {
                connect,
                arena: &arena,
                clock: &steps,
                single: None,
            },
            Box::new(ZeroClock),
            (&mut status, || 0),
            unwaited(),
        );
        let Begun::Ended(ended) = begun else {
            panic!("{own}: the incarnation acquired a tenure");
        };
        let fault = format!(
            "{UNVETTED}: the drive is live under another layout: the volume record of {other} is Active"
        );
        assert_eq!(ended.exit, Exit::Fault(fault), "{own}");
        assert_eq!(ended.role, Some(role), "{own}");
        assert!(
            matches!(ended.device, crate::host::fencer::Release::Unconnected),
            "{own}"
        );
        assert_eq!(connects.get(), 0, "{own}");
        let requests = recorder.take();
        let reads = requests
            .iter()
            .all(|request| matches!(request, Request::Read(_)));
        assert!(reads && !requests.is_empty(), "{own}: {requests:?}");
        assert!(log.borrow().is_empty(), "{own}: {:?}", log.borrow());
    }
}

/// The whole lines of the registrant line's tag among the bytes an incarnation's open writer took, without
/// their line feeds.
fn registrant_lines(ran: &Ran) -> Vec<&str> {
    let whole = ran.opens.split_inclusive(|byte| *byte == b'\n');
    let lines = whole.filter_map(|line| line.strip_suffix(b"\n"));
    let tagged = lines.filter(|line| line.starts_with(REGISTRANT.as_bytes()));
    let texts = tagged.map(|line| std::str::from_utf8(line).expect("a registrant line is text"));
    texts.collect()
}

/// The digest of the fresh fixture's pair, as `sha256sum` prints it for the pair's 24 bytes: the identifier
/// of sixteen bytes `09`, then the key `0x0000000100000001` least significant byte first.
const FRESH_PAIR: &str = "e5c34e87c0a15753ef08b9cdae1aaffa933e8583b964e2b312ffa19dd16b1216";
/// The digest of the restart fixtures' pair, as `sha256sum` prints it for the pair's 24 bytes: the identifier
/// of sixteen bytes `09`, then the key `0x0000000100000002` least significant byte first.
const RESTART_PAIR: &str = "ae2be8ba4ab9b9239b1d1498d94340c17a587ac4f7a2b9245c79619ef29a860a";

/// The registrant line of an accepted fresh open, word for word, and the stream it stands in: the line, then
/// the open's line, and nothing else. The digest is the fresh fixture's pair's ([`FRESH_PAIR`]). The fresh
/// acquisition's last Report lists that pair as the one registrant and the reservation's holder, so the three
/// digests are one. A line that printed the identifier or the key, one under the open line's tag, one behind
/// the open's line and a digest of the key most significant byte first each read otherwise.
#[test]
fn the_registrant_line_of_an_accepted_fresh_open_is_exact() {
    let world = World::fresh();
    let pair = world.pair();
    assert_eq!(
        (pair.exhid.bytes(), pair.key.encode()),
        ([9; 16], 0x0000_0001_0000_0001),
        "the fresh fixture's pair"
    );
    let ran = incarnation(&world, &Link::default(), Drive::plain());
    let line = format!(
        "registrant volume=vol-0123456789abcdef0 incarnation=3 local={FRESH_PAIR} own={FRESH_PAIR} \
         holder={FRESH_PAIR}"
    );
    assert_eq!(registrant_lines(&ran), [&line[..]]);
    let open = "open volume=vol-0123456789abcdef0 incarnation=3 opened fresh tenure=3.2";
    assert_eq!(
        String::from_utf8_lossy(&ran.opens),
        format!("{line}\n{open}\n")
    );
}

/// The registrant line of an accepted restart, word for word, for a cold open and for a warm one, each
/// directly ahead of its open's line. The digest is the restart fixtures' pair's ([`RESTART_PAIR`]), under
/// another key than the fresh fixture's: the restart's last Report lists that pair as the reservation's
/// holder.
#[test]
fn the_registrant_line_of_an_accepted_restart_is_exact() {
    let warm: fn() -> World = || World::warm(false);
    for (world, open) in [
        (cold as fn() -> World, "cold tenure=3.12"),
        (warm, "warm tenure=3.10"),
    ] {
        let world = world();
        let pair = world.pair();
        assert_eq!(
            (pair.exhid.bytes(), pair.key.encode()),
            ([9; 16], 0x0000_0001_0000_0002),
            "the restart fixtures' pair"
        );
        let ran = incarnation(&world, &Link::default(), Drive::plain());
        let line = format!(
            "registrant volume=vol-0123456789abcdef0 incarnation=3 local={RESTART_PAIR} \
             own={RESTART_PAIR} holder={RESTART_PAIR}"
        );
        assert_eq!(registrant_lines(&ran), [&line[..]], "{open}");
        assert_eq!(
            String::from_utf8_lossy(&ran.opens),
            format!("{line}\nopen volume=vol-0123456789abcdef0 incarnation=3 opened {open}\n")
        );
    }
}

/// A refused open is offered no line of the registrant line's tag: a refused restart, a refused driver attach,
/// a refused volume attach and a retired role each leave their open's line alone in the stream.
#[test]
fn a_refused_open_is_offered_no_registrant_line() {
    let refused = Drive {
        refused: Some(SpdkAttachError::Connect),
        ..Drive::plain()
    };
    let closed = Drive {
        closed: true,
        ..Drive::plain()
    };
    type Row<'d> = (&'static str, fn() -> World, Drive<'d>);
    let warm: fn() -> World = || World::warm(false);
    let rows: [Row<'_>; 4] = [
        ("a refused restart", unheld, Drive::plain()),
        ("a refused driver attach", warm, refused),
        ("a refused volume attach", warm, closed),
        ("a retired role", World::retired, Drive::plain()),
    ];
    for (row, world, drive) in rows {
        let ran = incarnation(&world(), &Link::default(), drive);
        let ending = ran.ending.as_ref().expect("the incarnation ended");
        assert!(matches!(ending.open, Opening::Refused(_)), "{row}");
        let tagged = |offer: &Offer| offer.bytes.starts_with(REGISTRANT.as_bytes());
        assert!(!ran.offered.iter().any(tagged), "{row}");
        let [open] = open_lines(&ran)[..] else {
            panic!("{row}: one open line");
        };
        assert_eq!(ran.opens, format!("{open}\n").as_bytes(), "{row}");
    }
}

/// The registrant line prints its three digests each in its place and an absent one as `none`, ahead of the
/// open's line and in a call of its own; an accepted open that carries no registrants is offered its open's
/// line alone. The three digests differ here, where the fixtures' are one: a line that printed `own` in
/// `holder`'s place, or the local digest in each place, reads otherwise.
#[test]
fn the_registrant_line_prints_each_digest_in_its_place_and_an_absent_one_as_none() {
    let generation = ShardGeneration::new(5).expect("a generation");
    let epoch = ActivatedEpoch::new(4).expect("an even epoch");
    let calls = |digests: Option<RegistrantDigests>| {
        let open = Opening::Warm(generation, epoch, digests);
        let line = OpenLine {
            volume: inputs().holder().volume,
            incarnation: crate::host::link::tests::incarnation(6),
            state: std::path::Path::new("/srv/state"),
            open: &open,
        };
        let mut opens = Opens::new(&Rc::default(), None);
        written(&mut opens, line);
        let texts = opens.offered.iter();
        let calls: Vec<String> = texts
            .map(|offer| String::from_utf8(offer.bytes.clone()).expect("a line is text"))
            .collect();
        calls
    };
    let open = "open volume=vol-0123456789abcdef0 incarnation=7 opened warm tenure=5.4\n";
    let (local, own, holder) = ("01".repeat(32), "a2".repeat(32), "f3".repeat(32));
    let head = "registrant volume=vol-0123456789abcdef0 incarnation=7";
    let digests = RegistrantDigests {
        local: [0x01; 32],
        own: Some([0xa2; 32]),
        holder: Some([0xf3; 32]),
    };
    assert_eq!(
        calls(Some(digests)),
        [
            format!("{head} local={local} own={own} holder={holder}\n"),
            open.to_owned()
        ]
    );
    let unlisted = RegistrantDigests {
        own: None,
        ..digests
    };
    assert_eq!(
        calls(Some(unlisted)),
        [
            format!("{head} local={local} own=none holder={holder}\n"),
            open.to_owned()
        ]
    );
    let unheld = RegistrantDigests {
        holder: None,
        ..digests
    };
    assert_eq!(
        calls(Some(unheld)),
        [
            format!("{head} local={local} own={own} holder=none\n"),
            open.to_owned()
        ]
    );
    assert_eq!(calls(None), [open.to_owned()]);
}

/// A writer that unwinds at the registrant line is still offered the open's line, and takes it: the
/// registrant line's offer runs inside an unwind boundary of its own. An offer of the two lines under one
/// boundary would end at the first, and the open would have no line. The writer records each call ahead of
/// the unwind, and the calls are exactly two, the registrant line and then the open's: a driver that
/// offered no registrant line, or offered it twice, fails the case.
#[test]
fn a_writer_that_unwinds_at_the_registrant_line_is_still_offered_the_open_line() {
    struct Bursts(Vec<String>);
    impl std::io::Write for Bursts {
        fn write(&mut self, line: &[u8]) -> std::io::Result<usize> {
            self.0.push(String::from_utf8_lossy(line).into_owned());
            if line.starts_with(REGISTRANT.as_bytes()) {
                std::panic::resume_unwind(Box::new("the writer unwound at the registrant line"));
            }
            Ok(line.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let digests = RegistrantDigests {
        local: [0x01; 32],
        own: None,
        holder: None,
    };
    let generation = ShardGeneration::new(5).expect("a generation");
    let epoch = ActivatedEpoch::new(4).expect("an even epoch");
    let open = Opening::Cold(generation, epoch, Some(digests));
    let line = OpenLine {
        volume: inputs().holder().volume,
        incarnation: run(2).1,
        state: std::path::Path::new("/srv/state"),
        open: &open,
    };
    let mut opens = Bursts(Vec::new());
    written(&mut opens, line);
    let registrant = format!(
        "registrant volume=vol-0123456789abcdef0 incarnation=3 local={} own=none holder=none\n",
        "01".repeat(32)
    );
    let taken = "open volume=vol-0123456789abcdef0 incarnation=3 opened cold tenure=5.4\n";
    assert_eq!(opens.0, [registrant, taken.to_owned()]);
}

/// A writer that turns the registrant line down, in each of the seven ways a writer turns the open's line
/// down, is offered the registrant line once and the open's line once behind it, and takes the open's line
/// whole: a driver that offered the registrant line again behind `Interrupted`, a full pipe or a count of
/// zero, or that gave the open's line up with the registrant line, fails the case. In six ways the stream
/// holds the open's line alone. Behind a part taken of the registrant line it holds that part and, on the
/// same line, the open's text: no reader by tag finds that open, which is the loss a part taken of the open's
/// own line is, and the driver offers neither line a second time.
#[test]
fn a_writer_that_turns_the_registrant_line_down_is_offered_each_line_once() {
    let digests = RegistrantDigests {
        local: [0x01; 32],
        own: None,
        holder: None,
    };
    let generation = ShardGeneration::new(5).expect("a generation");
    let epoch = ActivatedEpoch::new(4).expect("an even epoch");
    let open = Opening::Cold(generation, epoch, Some(digests));
    let registrant = format!(
        "registrant volume=vol-0123456789abcdef0 incarnation=3 local={} own=none holder=none\n",
        "01".repeat(32)
    );
    let taken = "open volume=vol-0123456789abcdef0 incarnation=3 opened cold tenure=5.4\n";
    let ways = [
        Refusing::Errs,
        Refusing::Interrupted,
        Refusing::Unwinds,
        Refusing::Part,
        Refusing::Sours,
        Refusing::Full,
        Refusing::Zero,
    ];
    for way in ways {
        let line = OpenLine {
            volume: inputs().holder().volume,
            incarnation: run(2).1,
            state: std::path::Path::new("/srv/state"),
            open: &open,
        };
        let mut opens = Opens::new(&Rc::default(), Some(way)).turning_down(REGISTRANT);
        written(&mut opens, line);
        let calls: Vec<(&[u8], usize)> = (opens.offered.iter())
            .map(|offer| (&offer.bytes[..], offer.taken))
            .collect();
        let part = match way {
            Refusing::Part => registrant.len() - 2,
            _ => 0,
        };
        let offered = [
            (registrant.as_bytes(), part),
            (taken.as_bytes(), taken.len()),
        ];
        assert_eq!(calls, offered, "{way:?}");
        let stream = [&registrant.as_bytes()[..part], taken.as_bytes()].concat();
        assert_eq!(opens.bytes, stream, "{way:?}");
        assert_eq!(opens.flushes, 0, "{way:?}");
    }
}

/// Control of [`one_line`]'s clause on the registrant line, over the record of an accepted warm open and of a
/// refused restart. An accepted open with no registrant line, one with two, one whose registrant line stands
/// ahead of a line of another tag and not directly ahead of the open's, and one whose line holds another
/// digest each fail the clause, and so does a refused open that a registrant line stands ahead of. A
/// registrant line offered one entry of the trace ahead of the open's place fails it, as an offer ahead of
/// a reading of the turn clock would stand, and so does an accepted open whose result carries no
/// registrants and that offered no line. The records as the incarnations left them pass.
#[test]
fn control_a_registrant_line_out_of_its_place_fails_the_one_line_rule() {
    let clause = Err(
        "an open's registrant line does not stand once, directly ahead of an accepted open's line",
    );
    let tagged = |offer: &Offer| offer.bytes.starts_with(REGISTRANT.as_bytes());
    let mut ran = incarnation(&World::warm(false), &Link::default(), Drive::plain());
    assert_eq!(one_line(&ran), Ok(()));
    let at = ran.offered.iter().position(tagged);
    let at = at.expect("the registrant line's call");
    let offer = ran.offered.remove(at);
    assert_eq!(
        one_line(&ran),
        clause,
        "an accepted open with no registrant line"
    );
    ran.offered.insert(at, offer.clone());
    ran.offered.insert(at, offer.clone());
    assert_eq!(one_line(&ran), clause, "a second registrant line");
    ran.offered.remove(at);
    assert_eq!(one_line(&ran), Ok(()));
    ran.offered.insert(at + 1, Offer::whole(offer.at, BESIDE));
    let between = "a line of another tag between the registrant line and the open's";
    assert_eq!(one_line(&ran), clause, "{between}");
    ran.offered.remove(at + 1);
    ran.offered[at].at -= 1;
    let early = "a registrant line offered ahead of the open's place in the trace";
    assert_eq!(one_line(&ran), clause, "{early}");
    ran.offered[at].at += 1;
    assert_eq!(one_line(&ran), Ok(()));
    let mut bare = incarnation(&World::warm(false), &Link::default(), Drive::plain());
    let carried = bare.ending.as_mut().expect("the incarnation's end");
    carried.open = match &carried.open {
        Opening::Warm(generation, epoch, Some(_)) => Opening::Warm(*generation, *epoch, None),
        other => panic!("a warm open with its registrants: {other:?}"),
    };
    bare.opened = Some(carried.open.clone());
    bare.offered.remove(at);
    let unowed = "an accepted open that carries no registrants and offered no line";
    assert_eq!(one_line(&bare), clause, "{unowed}");
    let digit = offer.bytes.len() - 2;
    ran.offered[at].bytes[digit] = match offer.bytes[digit] {
        b'0' => b'1',
        _ => b'0',
    };
    assert_eq!(
        one_line(&ran),
        clause,
        "a registrant line of another digest"
    );
    let mut refused = incarnation(&unheld(), &Link::default(), Drive::plain());
    assert_eq!(one_line(&refused), Ok(()));
    let open = refused.offered.iter().position(Offer::opens);
    let open = open.expect("the refused open's call");
    let ahead = Offer::whole(refused.offered[open].at, &offer.bytes);
    refused.offered.insert(open, ahead);
    assert_eq!(
        one_line(&refused),
        clause,
        "a refused open with a registrant line"
    );
}

/// Which recovery status a caller samples for the host gauges of its reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Samples {
    /// The volume's, handed from each incarnation to the next.
    Kept,
    /// The running incarnation's own.
    Running,
    /// None: it hands in the unavailable sample.
    Nothing,
}

/// A restart that holds at a refused attach, ahead of its bump, holds a recovery slot, and a caller that keeps the
/// volume's recovery status goes on reporting that slot. The test writes the record of the standby's takeover
/// behind the held run, so the host's next incarnation reads no role and waits in its caller's park, which marks
/// no attempt. Three statuses reach the host's agent: the held run's `Starting`, the next run's `Starting` with the
/// label `held`, and the wait's `Standby`. The test seals one report over each, with the recovery status that the
/// run behind it gave back, so a slot held and released inside the wait is not seen. The caller that keeps the
/// status reports 1 of 1 recovery slots in all three, and the standby census refuses this host for want of headroom.
/// The caller that samples the running incarnation reports 0 of 1 from the second on, and the census gives this host
/// the slot. The third caller hands in the unavailable sample itself, which the census refuses as well.
#[test]
fn a_hold_short_of_the_bump_keeps_its_recovery_slot_in_the_reports_of_a_caller_that_keeps_the_status()
 {
    use crate::failover::report::{Barrier, Gauge, Headroom, HeadroomInputs, Health, RecordedRole};
    use crate::failover::standbys::{
        Attach, Census, Entry, Population, Refusal as Unadmitted, Zone,
    };
    use crate::host::agent::HostSample;

    let known = |used| Gauge::known(used, 1);
    let (held, free) = (known(1), known(0));
    let (mut gauges, mut answers) = (Vec::new(), Vec::new());
    for samples in [Samples::Kept, Samples::Running, Samples::Nothing] {
        let world = World::warm(false);
        let link: &'static Link = Box::leak(Box::default());
        let (mut agent, placement) = agent_of(&world);
        let (shard, holder) = (inputs().shard(), *inputs().holder());
        let read = Target::of(&shard_now(&world.store));
        let mut now = 0;
        let mut sealed = |status: Status, recovery: &RecoveryStatus| {
            now += STATUS_US;
            let inputs = HeadroomInputs {
                recovering: crate::failover::report::recovering([Some((recovery, false))]),
                recovery_slots: std::num::NonZeroU64::new(1),
                ..HeadroomInputs::UNAVAILABLE
            };
            let host = match samples {
                Samples::Nothing => HostSample::UNAVAILABLE,
                Samples::Kept | Samples::Running => HostSample {
                    headroom: Headroom::of(Gauge::Unavailable, Gauge::Unavailable, &inputs),
                    recovery_io: Gauge::Unavailable,
                },
            };
            let synced = Synced {
                records: &[shard_now(&world.store)],
                directory: &directory(1, &placement),
            };
            let turn = Turn {
                statuses: &[status],
                sync: Some(synced),
                clock: clock(now),
                host,
                ..Turn::NONE
            };
            let report = agent.turn(now, turn).report.expect("a report a period");
            Reader::default().accept(&report, reader_key).unwrap()
        };

        let drive = Drive {
            refused: Some(SpdkAttachError::Connect),
            ..Drive::plain()
        };
        let first = incarnation(&world, link, drive);
        let ending = first.ending.expect("a restart role runs its sequence");
        assert_eq!(ending.exit, Exit::Held { recovery: read });
        assert_eq!((read.attempts, shard_now(&world.store).attempts), (4, 4));
        let part = first.status.recovery(0);
        assert_eq!(
            (
                part.kind,
                part.outcome,
                part.check,
                part.next,
                part.attempts
            ),
            (
                Some(RecoveryKind::Restart),
                Some(RecoveryOutcome::Refused),
                Some(RecoveryCheck::Ready),
                Some(RecoveryNext::Hold),
                Some(1)
            )
        );
        assert!(first.status.holds_slot() && ending.unpublished.is_none());
        let starting = link.status.take().expect("the held run's first status");
        let idle = Status::idle(shard, holder.volume, run(2), Phase::Starting);
        assert_eq!(starting, idle, "{samples:?}: no exit label");
        let mut reports = vec![sealed(starting, &first.status)];

        rewrite(&world.store, |record| ShardRecord {
            owner: c_host(),
            standby: None,
            attempts: record.attempts + 1,
            ..record
        });
        let given = match samples {
            Samples::Kept => first.status,
            Samples::Running | Samples::Nothing => RecoveryStatus::NO_ATTEMPT,
        };
        let mut took = Vec::new();
        let mut taking = || took.extend(link.status.take());
        let drive = Drive {
            run: run(3),
            ended: Some(Label::from(&ending.exit)),
            recovery: given,
            park: &mut taking,
            ..Drive::plain()
        };
        let second = incarnation(&world, link, drive);
        let ending = second.ending.expect("an unnamed role's wait ends");
        assert_eq!(
            (ending.exit, ending.role),
            (Exit::Stopped, Some(Role::Unnamed))
        );
        let mut waited = given;
        waited.settle(world.pair(), Barrier::Settled);
        assert_eq!(
            second.status, waited,
            "{samples:?}: the wait marks no attempt"
        );
        assert_eq!(second.status.barrier(world.pair()), Barrier::Settled);
        let [labelled, waiting] = took[..] else {
            panic!("{samples:?}: the park took {took:?}");
        };
        let expected = Status {
            ended: Some(Label::Held),
            ..Status::idle(shard, holder.volume, run(3), Phase::Starting)
        };
        assert_eq!(labelled, expected, "{samples:?}");
        reports.push(sealed(labelled, &second.status));
        reports.push(sealed(waiting, &second.status));

        let entries: Vec<_> = (reports.iter())
            .map(|report| {
                let own = (report.entries.iter())
                    .map(|entry| {
                        let part = entry.recovery.outcome;
                        (entry.role, entry.named, entry.phase, entry.ended, part)
                    })
                    .collect::<Vec<_>>();
                (report.host.health, own)
            })
            .collect();
        let healthy = Some(Health::Healthy);
        let standby = Some(RecordedRole::Standby);
        let waits = (standby, Some(false), Some(Phase::Standby), None, None);
        assert_eq!(
            entries,
            [(healthy, vec![]), (healthy, vec![]), (healthy, vec![waits])],
            "{samples:?}: no report but the last holds an entry"
        );
        gauges.push([0, 1, 2].map(|at: usize| reports[at].host.headroom.recovery));
        let (cap, empty) = (Population { cap: 3 }, Census::empty(Zone(1)));
        let record = shard_now(&world.store);
        let admitted = cap.admit(
            &empty,
            &record,
            &reports[2],
            Attach::Live,
            |_| None,
            |_| false,
        );
        answers.push(admitted.map(|census| census.and_then(|census| census.slot(shard))));
    }
    let expected = [[held; 3], [held, free, free], [Gauge::Unavailable; 3]];
    assert_eq!(gauges, expected, "the recovery gauge of each report");
    let refused = Err(Unadmitted::Headroom);
    let slot = Entry {
        target: Target {
            generation: ShardGeneration::new(3).unwrap(),
            owner: c_host(),
            attempts: 5,
        },
        host: inputs().holder().host,
    };
    assert_eq!(
        answers,
        [refused, Ok(Some(slot)), refused],
        "the slot that the census gives this host for the shard it held"
    );
}
