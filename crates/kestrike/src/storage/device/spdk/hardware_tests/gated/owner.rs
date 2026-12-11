//! The module runs one cache-owner tenure on a cell rig.
//!
//! Invariants:
//!
//! - CAP-RETURNS: On a clean stop, the rig receives the capped driver back from [`Inside`] and calls `stop_driver`
//!   once.
//! - PAIR-BEFORE-CONNECT (I3): the connect hands out the rig's driver only when the host-local record holds the
//!   caller's whole pair.
//! - SEED-ONCE: The owner seeds an empty store with shard and volume records and refuses a half-seeded store.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use super::super::cell::measure::Stopped;
use super::super::cell::owner::{CellRig, Cut, FORM, Opened, Refused, Shape, variant};
use super::super::cell::state;
use super::sizing::{self, Pattern, Sized};
use crate::bind::FreshRecords;
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::InstanceId;
use crate::failover::bounds::Bounds;
use crate::failover::evidence::Pair;
use crate::failover::fresh::Refusals;
use crate::failover::poll::Holder;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{
    Ancestry, AttachmentEvent, CreationSource, ERA, EXECUTION, EventKind, Execution, Lineage,
    Namespace, Reach, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::report::RecoveryStatus;
use crate::failover::restart::LocalSource;
use crate::host::duties::{Open, Periods, Records};
use crate::host::fencer::{Fencer, Release};
use crate::host::recover::{Reached, Recovery, Role, Sources};
use crate::host::serve::{Attachment, Custody, Endpoint, Handover, Served, Unbrought, teardown};
use crate::host::{Duties, Exit, HostGate, Inputs, Lane};
use crate::net::link::Faults;
use crate::net::ownership::{Shard, ShardGeneration};
use crate::net::{Keys, PacketPool};
use crate::storage::checkpoint::SuffixBounds;
use crate::storage::device::spdk::connect::ConnectError;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::recovery::suffix::SuffixLimits;
use crate::storage::store::{Client, Key, Store, StoreError, WatermarkLog};
use crate::storage::{
    BootClock, CaptureConfig, CapturePolicy, CpuSet, Disk, EngineBudget, OpenReason, PoolKind,
    QuiesceProgress, ReservationLimits, ServingAuthority, ServingClock, SpdkAttachError,
};

const START_FORM: u64 = 1;
pub(crate) const WHY: &str = "the fixture owner is the measured command's executor and the only form the start \
                              commit can build; the gated owner runs the cache's own sequences for the other exercises";
const PLAYED: [&str; 1] = ["attachment-listing"];
const INTERVALS: usize = 4;
const WINDOW_US: u64 = 10_000_000;
const REPORT_PERIOD_US: u64 = 100_000;
const VIEW_US: u64 = 50_000;
const LISTING_US: u64 = 1_000_000;
const STORE_DEADLINE_US: u64 = 5_000;
const LISTING_DEADLINE_US: u64 = 5_000;
const TIME_CEILING_NS: u64 = 1_000_000;
const PACED_UNIT_NS: u64 = 100_000;
const BUDGET: usize = 1 << 26;

const CAPTURE: CaptureConfig = CaptureConfig {
    n_max: 1 << 12,
    slot_bound: 1 << 12,
    byte_trigger: u64::MAX,
    time_ceiling_ns: TIME_CEILING_NS,
    paced_unit_ns: PACED_UNIT_NS,
    fast_unit_ns: PACED_UNIT_NS,
    decision_ns: 1,
    max_removals_per_second: 1,
    q_cap: 1 << 12,
    extent_words: 1 << 12,
};

pub(crate) const BOUNDS: SuffixBounds = SuffixBounds {
    limits: SuffixLimits {
        flush_ns: 1,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 16,
    },
    step: 2,
    margin: 1,
};

pub(crate) trait Inside<'a, R: CellRig<'a>> {
    type Disk: Disk;

    fn limits(&self) -> ReservationLimits;

    /// `issued(caller)` identifies the pair under which the driver returned by `wrap(capped, caller)` issues
    /// reservation commands.
    fn issued(&self, caller: Pair) -> Pair;

    fn wrap(&mut self, capped: R::Disk, pair: Pair) -> Self::Disk;

    fn unwrap(&mut self, disk: Self::Disk) -> R::Disk;
}

pub(crate) struct Direct {
    pub(crate) limits: ReservationLimits,
    pub(crate) pair: Pair,
}

impl<'a, R: CellRig<'a>> Inside<'a, R> for Direct {
    type Disk = R::Disk;

    fn limits(&self) -> ReservationLimits {
        self.limits
    }

    fn issued(&self, _: Pair) -> Pair {
        self.pair
    }

    fn wrap(&mut self, capped: R::Disk, _: Pair) -> R::Disk {
        capped
    }

    fn unwrap(&mut self, disk: R::Disk) -> R::Disk {
        disk
    }
}

pub(crate) fn admitted(authority: &ServingAuthority, pair: Pair) -> Result<Pair, Refused> {
    match crate::storage::gate_fixture::fenced_pair(authority) {
        Some(fenced) if fenced == pair => Ok(pair),
        _ => Err(Refused::new("pair")),
    }
}

pub(crate) struct Gated<'g> {
    pub(crate) dir: &'g Path,
    pub(crate) ordinal: u64,
    pub(crate) pair: Pair,
    pub(crate) local: FreshRecords<'g>,
    pub(crate) shape: &'g Shape,
    pub(crate) pattern: Pattern,
    pub(crate) stop: &'g AtomicBool,
    pub(crate) patience_us: u64,
    pub(crate) opened: &'g dyn Fn(),
}

#[derive(Debug)]
pub(crate) struct Tenured {
    pub(crate) open: Opened,
    pub(crate) code: String,
    pub(crate) reason: Option<String>,
    pub(crate) stopped: Stopped,
    pub(crate) installed: u64,
}

struct Ending {
    code: String,
    reason: Option<String>,
    stopped: Stopped,
}

impl Ending {
    fn clean(code: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            reason: None,
            stopped: Stopped::Clean,
        }
    }

    fn named(code: &str) -> impl FnOnce(String) -> Self {
        move |reason| Self {
            reason: Some(reason),
            ..Self::clean(code)
        }
    }

    fn behind(code: impl Into<String>, stop: Result<(), Cut>) -> Self {
        Self {
            stopped: stopped(stop),
            ..Self::clean(code)
        }
    }
}

fn stopped(stop: Result<(), Cut>) -> Stopped {
    match stop {
        Ok(()) => Stopped::Clean,
        Err(cut) if cut.unproven => Stopped::Unproven(cut.what),
        Err(cut) => Stopped::Unfinished(cut.what),
    }
}

/// `read` services the rig when `try_borrow_mut` succeeds. Each successful clock read supplies the storage's next
/// raw tick sample. On clock failure, `read` sets `failed` and `stop` and returns `None`; `now` returns the last
/// value.
struct Turns<'r, 'm, R> {
    rig: &'r RefCell<&'m mut R>,
    platform: &'r TestPlatform,
    last: Cell<u64>,
    failed: Cell<bool>,
    stop: &'r AtomicBool,
}

impl<'a, R: CellRig<'a>> Turns<'_, '_, R> {
    fn read(&self) -> Option<u64> {
        if let Ok(mut rig) = self.rig.try_borrow_mut() {
            rig.service();
        }
        let Some(ticks) = crate::storage::os::clock_ticks(libc::CLOCK_BOOTTIME) else {
            self.failed.set(true);
            self.stop.store(true, Ordering::Release);
            return None;
        };
        self.platform.ticks(&[Some(ticks)]);
        let now = (ticks / 1_000).max(self.last.get());
        self.last.set(now);
        Some(now)
    }

    fn now(&self) -> u64 {
        self.read().unwrap_or_else(|| self.last.get())
    }
}

impl<'a, R: CellRig<'a>> ServingClock for Turns<'_, '_, R> {
    fn now_us(&self) -> Option<u64> {
        self.read()
    }
}

struct Scope<'d> {
    dir: &'d Path,
    run: String,
    cycle: u64,
    ordinal: u64,
}

impl Scope<'_> {
    fn start(&self, named: bool, seeded: &[String], first: Value) -> std::io::Result<()> {
        let value = json!({
            "form": START_FORM,
            "run": self.run,
            "cycle": self.cycle,
            "ordinal": self.ordinal,
            "owner": "gated",
            "why": WHY,
            "checkpoint_named": named,
            "seeded": seeded,
            "played": PLAYED,
            "first_publish": first,
        });
        let name = format!("cell-gated.{}", self.ordinal);
        state::publish(self.dir, &name, format!("{value}\n").as_bytes())
    }

    fn open(&self, open: Opened, code: &str, session: Option<(u64, u64)>) -> std::io::Result<()> {
        let value = json!({
            "open": open.word(),
            "reason_code": code,
            "format_version": crate::storage::recovery::BLOCK_VERSION,
            "generation": session.map(|(generation, _)| generation),
            "session": session.map(|(_, session)| session),
            "owner_file": false,
            "fallback": Value::Null,
            "authority": "gated",
            "coverage": "store",
            "form": FORM,
            "run": self.run,
            "cycle": self.cycle,
            "ordinal": self.ordinal,
        });
        let name = format!("cell-open.{}", self.ordinal);
        state::publish(self.dir, &name, format!("{value}\n").as_bytes())
    }
}

fn store_code(error: &StoreError) -> String {
    format!("StoreError::{}", variant(error))
}

fn exit_code(exit: &Exit) -> String {
    match exit {
        Exit::Refused(refusal) => format!("Exit::Refused {refusal:?}"),
        exit => format!("Exit::{}", variant(exit)),
    }
}

fn exit_reason(exit: &Exit) -> Option<String> {
    match exit {
        Exit::Fault(text) => Some(text.clone()),
        _ => None,
    }
}

pub(super) fn records(
    (shard, holder, namespace): (Shard, &Holder, Namespace),
    sized: &Sized,
) -> (ShardRecord, VolumeRecord) {
    let record = ShardRecord {
        shard,
        generation: ShardGeneration::new(1).expect("generation 1"),
        active: holder.volume,
        owner: holder.host,
        attempts: 0,
        spare: None,
        checkpoint: None,
        cut: 0,
        pages: sized.pages,
        page_cap: sized.page_cap,
        namespace,
        ancestry: Ancestry::default(),
        standby: None,
        reach: Reach::Shared,
        label: None,
        binding: None,
    };
    let volume = VolumeRecord {
        volume: holder.volume,
        state: VolumeState::Active,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout: sized.layout,
        next: 1,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: vec![AttachmentEvent {
            seq: 0,
            kind: EventKind::Attach,
            host: holder.host,
            era: ERA,
            instance: Some(holder.instance),
        }],
        shard: None,
    };
    (record, volume)
}

fn seed<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    (record, volume): (ShardRecord, VolumeRecord),
) -> Result<Vec<String>, Ending> {
    let refused = |error: StoreError| Ending::clean(store_code(&error));
    let seeded = vec![
        format!("shard-{}", record.shard.get()),
        format!("volume-{}", volume.volume.as_str()),
    ];
    client.create_shard(record).map_err(refused)?;
    client
        .create(Key::Volume(volume.volume), volume)
        .map_err(refused)?;
    Ok(seeded)
}

pub(crate) fn tenure<'a, R, W>(rig: &mut R, inside: &mut W, gated: Gated<'_>) -> Tenured
where
    R: CellRig<'a>,
    W: Inside<'a, R>,
{
    let (run, cycle) = rig.scope();
    let scope = Scope {
        dir: gated.dir,
        run: run.to_owned(),
        cycle,
        ordinal: gated.ordinal,
    };
    match opened(rig, inside, gated, &scope) {
        Ok(tenured) => tenured,
        Err(ending) => {
            let written = scope.open(Opened::Refused, &ending.code, None);
            let stopped = match (written, ending.stopped) {
                (Err(error), Stopped::Clean) => {
                    Stopped::Unfinished(format!("open record {:?}", error.kind()))
                }
                (_, stopped) => stopped,
            };
            Tenured {
                open: Opened::Refused,
                code: ending.code,
                reason: ending.reason,
                stopped,
                installed: 0,
            }
        }
    }
}

struct Prepared<S, L> {
    client: Client<S, L>,
    holder: Holder,
    shard: Shard,
    role: Role,
    reached: Reached,
    recorded: VolumeRecord,
    named: bool,
    seeded: Vec<String>,
}

fn prepared(
    gated: &Gated<'_>,
    scope: &Scope<'_>,
) -> Result<Prepared<impl Store + Send + use<>, impl WatermarkLog + Send + use<>>, Ending> {
    let (mut client, (shard, host, namespace)) =
        crate::soak::gated_client(gated.local.lock).map_err(Ending::named("store"))?;
    let binding = &gated.local.binding;
    let volume = VolumeId::new(&binding.volume).ok_or_else(|| Ending::clean("binding"))?;
    let instance = InstanceId::new(&binding.instance).ok_or_else(|| Ending::clean("binding"))?;
    let holder = Holder {
        volume,
        host,
        instance,
    };
    let sized = sizing::sized(gated.shape, gated.pattern, &BOUNDS)
        .map_err(Ending::named("sizing-pattern"))?;
    let started = |seeded: &[String], named: bool| {
        let written = scope.start(named, seeded, Value::Null);
        written.map_err(|error| Ending::named("record")(format!("{:?}", error.kind())))
    };
    let (named, seeded) = match client.read::<ShardRecord>(Key::Shard(shard)) {
        Ok(read) => {
            let named = read.value().checkpoint.is_some();
            started(&[], named)?;
            (named, Vec::new())
        }
        Err(StoreError::Absent) => {
            started(&[], false)?;
            let seeded = seed(&mut client, records((shard, &holder, namespace), &sized))?;
            started(&seeded, false)?;
            (false, seeded)
        }
        Err(error) => return Err(Ending::clean(store_code(&error))),
    };
    let (role, recorded, record) = crate::host::survey(&mut client, shard, &holder)
        .map_err(|error| Ending::clean(store_code(&error)))?;
    sizing::carried(&recorded.layout, &sized.layout).map_err(Ending::named("sizing-carried"))?;
    if record.pages != sized.pages || record.page_cap < sized.page_cap {
        let why = format!(
            "pattern: the shard record's {} pages of {} bytes carry no tenure that needs {} of {}",
            record.pages, record.page_cap, sized.pages, sized.page_cap
        );
        return Err(Ending::named("sizing-pages")(why));
    }
    Ok(Prepared {
        client,
        holder,
        shard,
        role,
        reached: Reached::of(&record, Execution::new([0; EXECUTION])),
        recorded,
        named,
        seeded,
    })
}

fn kept<'a, R: CellRig<'a>, T>(rig: &RefCell<&mut R>, held: T, what: &str) -> Result<(), Cut> {
    rig.borrow_mut().contain(held);
    Err(Cut::unproven(what))
}

fn opened<'a, R, W>(
    rig: &mut R,
    inside: &mut W,
    mut gated: Gated<'_>,
    scope: &Scope<'_>,
) -> Result<Tenured, Ending>
where
    R: CellRig<'a>,
    W: Inside<'a, R>,
{
    let gate = HostGate::qualified();
    let Prepared {
        mut client,
        holder,
        shard,
        role,
        reached,
        recorded,
        named,
        seeded,
    } = prepared(&gated, scope)?;
    let storage =
        sizing::storage(gated.shape, &recorded.layout).map_err(Ending::named("sizing-storage"))?;
    let limits = inside.limits();
    let bounded = |error: &dyn std::fmt::Debug| Ending::named("bounds")(format!("{error:?}"));
    let bounds = Bounds::new(
        limits.registrants(),
        1,
        WINDOW_US,
        limits.report_timeout(),
        REPORT_PERIOD_US,
        0,
    )
    .map_err(|error| bounded(&error))?;
    let inputs = Inputs::new(shard, holder, bounds, limits, INTERVALS)
        .ok_or_else(|| bounded(&"the limits disagree with the bounds"))?;
    let periods = Periods::new(
        &bounds,
        VIEW_US,
        LISTING_US,
        (STORE_DEADLINE_US, LISTING_DEADLINE_US),
    )
    .map_err(|error| bounded(&error))?;
    let peers = crate::host::inputs::peers(&holder, &recorded, |_| None).unwrap_or_default();
    let planner = rig.planner();
    let arena = rig.arena();
    let rig = RefCell::new(rig);
    let inside = RefCell::new(inside);
    let turns = Turns {
        rig: &rig,
        platform: &storage.platform,
        last: Cell::new(0),
        failed: Cell::new(false),
        stop: gated.stop,
    };
    let clocked = |ending: Ending| match turns.failed.get() {
        true => Ending {
            reason: Some(ending.code),
            code: "clock".to_owned(),
            ..ending
        },
        false => ending,
    };
    let packets = crate::net::owner_tests::packet_arena(32, 16_384);
    let receive = PacketPool::new(&packets, PoolKind::PacketReceive, 8)
        .map_err(|error| Ending::named("packets")(format!("{error:?}")))?;
    let entries = crate::net::owner_tests::entries();
    let (_near, owner_end, _net) = crate::net::link::network(64, 8384, 21, [Faults::default(); 2]);
    let principals = &crate::net::owner_tests::PRINCIPALS[..1];
    let endpoint = Endpoint {
        config: crate::net::owner_tests::OWNER,
        keys: Keys {
            principals,
            entries: &entries[..1],
            epoch: 1,
            put: principals,
        },
        transport: owner_end,
        receive: &receive,
    };
    let barred: RefCell<Option<Ending>> = RefCell::new(None);
    let (pair, lock) = (gated.pair, gated.local.lock);
    let connect = || {
        let barring = match LocalSource::local(lock).map(|record| record.pair()) {
            Err(error) => Some(Ending::named("local")(format!("{error:?}"))),
            Ok(held) if held != pair || inside.borrow().issued(pair) != pair => {
                Some(Ending::clean("pair"))
            }
            Ok(_) => None,
        };
        if let Some(barring) = barring {
            *barred.borrow_mut() = Some(barring);
            let refused = SpdkAttachError::Authority(AdmissionError::Key);
            return Err(ConnectError::Attach(refused));
        }
        match rig.borrow_mut().driver() {
            Ok(capped) => Ok((inside.borrow_mut().wrap(capped, pair), pair)),
            Err(refused) => {
                let stop = refused.stop.map_or(Ok(()), |what| {
                    Err(Cut {
                        what,
                        unproven: refused.unproven,
                    })
                });
                *barred.borrow_mut() = Some(Ending {
                    reason: refused.reason,
                    ..Ending::behind(refused.code, stop)
                });
                Err(ConnectError::Attach(SpdkAttachError::Connect))
            }
        }
    };
    let fencer = Fencer::new(&gate, connect, limits, arena, &turns);
    let mut plane = crate::failover::sim::Plane {
        listed: BTreeMap::from([(holder.volume, vec![holder.instance.as_str().to_owned()])]),
        down: 0,
    };
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let started = turns.now();
    let sources = Sources {
        client: &mut client,
        local: &mut gated.local,
        plane: &mut plane,
        refusals: &mut Refusals::default(),
    };
    let recovered = crate::host::recover(
        &gate,
        (role, reached),
        (&inputs, &peers),
        sources,
        fencer,
        Box::new(BootClock::default()),
        (&mut status, started),
    );
    let stop = |disk| {
        let capped = inside.borrow_mut().unwrap(disk);
        rig.borrow_mut().stop_driver(capped)
    };
    let tenure = match recovered {
        Recovery::Tenure(tenure) => tenure,
        Recovery::Waits => return Err(Ending::clean("Recovery::Waits")),
        Recovery::Ended(ended) => {
            let released = match ended.device {
                Release::Driver(disk) => stop(disk),
                Release::Outstanding(table) => kept(&rig, table, "fencer-table"),
                Release::Unconnected => Ok(()),
            };
            let ending = barred.borrow_mut().take().unwrap_or_else(|| Ending {
                reason: (exit_reason(&ended.exit))
                    .or_else(|| ended.refusal.map(|refusal| format!("{refusal:?}"))),
                ..Ending::clean(exit_code(&ended.exit))
            });
            let stopped = match (released, ending.stopped) {
                (Ok(()), stopped) => stopped,
                (released, _) => self::stopped(released),
            };
            return Err(clocked(Ending { stopped, ..ending }));
        }
    };
    let warm = tenure.warm().is_some();
    let link = crate::host::link::Link::default();
    let handover = Handover {
        holder,
        shard,
        run: crate::host::link::tests::run(std::process::id()),
        status: &link.status,
        recovery: status,
        tries: 1,
    };
    let attachment = Attachment {
        storage: &storage,
        clock: ScriptedClock::trusted(),
        depth: planner.table_depth,
        tick: planner.tick,
    };
    let mut budget = EngineBudget::new(BUDGET);
    let withdrawn = Cell::new(false);
    let brought = crate::host::bring_up(
        &gate,
        *tenure,
        attachment,
        endpoint,
        &mut budget,
        None,
        || {
            if gated.stop.load(Ordering::Acquire) && !withdrawn.replace(true) {
                storage.withdraw();
            }
            turns.now()
        },
        handover,
    );
    let owner = match brought {
        Ok(owner) => owner,
        Err(unbrought) => {
            let Unbrought { exit, custody, .. } = *unbrought;
            let coded = |outcome| Ending {
                reason: exit_reason(&exit),
                ..match exit {
                    Exit::Fault(_) => Ending::clean(exit_code(&exit)),
                    _ => Ending::clean(OpenReason::Metadata(outcome).to_string()),
                }
            };
            let (ending, released) = match custody {
                Custody::Driver { disk, .. } => {
                    let ending = Ending {
                        reason: exit_reason(&exit),
                        ..Ending::clean(exit_code(&exit))
                    };
                    (ending, stop(disk))
                }
                Custody::Volume { volume, .. } => {
                    let ending = coded(volume.metadata_outcome());
                    let patience = gated.patience_us;
                    (ending, released(&rig, &turns, *volume, &stop, patience))
                }
                Custody::Owner(owner) => {
                    let ending = coded(owner.volume_metadata_outcome());
                    let ended = teardown(&gate, *owner, || turns.now(), gated.patience_us);
                    let released = match ended {
                        Ok(shutdown) => stop(shutdown.disk),
                        Err(owner) => kept(&rig, owner, "shutdown"),
                    };
                    (ending, released)
                }
            };
            return Err(clocked(Ending {
                stopped: self::stopped(released),
                ..ending
            }));
        }
    };
    let (open, code) = match (warm, role) {
        (true, _) => (Opened::Warm, OpenReason::OpenedWarm),
        (false, Role::Fresh) => (Opened::Cold, OpenReason::OpenedFresh),
        (false, _) => (Opened::Cold, OpenReason::OpenedCold),
    };
    let code = code.to_string();
    let installed = owner.recovery_report().warm.installed;
    let session = (owner.tenure().generation().get(), owner.tenure().get());
    let (served, published) = std::thread::scope(|threads| {
        let lane = CpuSet::current()
            .and_then(|cpus| Lane::start(&gate, threads, client, &storage, cpus))
            .map_err(|error| format!("lane {:?}", error.kind()));
        let mut duties = lane.and_then(|lane| {
            let policy = CapturePolicy::new(
                CAPTURE,
                turns.now().saturating_mul(1_000),
                &mut EngineBudget::unlimited(),
            )
            .map_err(|error| format!("capture {error:?}"))?;
            let records = Records {
                holder,
                instance: &|_| None,
            };
            let standby = StandbyGate::qualified();
            Duties::new((&gate, standby), lane, records, None, BOUNDS, periods)
                .capturing(policy, EngineBudget::unlimited())
                .map_err(|uncaptured| format!("capture {:?}", uncaptured.cause))
        });
        let mut published = false;
        let mut recovery = Vec::new();
        let served = crate::host::serve(
            &gate,
            owner,
            gated.stop,
            || turns.now(),
            |owner, now| {
                let duties = match &mut duties {
                    Ok(duties) => duties,
                    Err(why) => return Some(Exit::Fault(why.clone())),
                };
                let exit = duties.turn(owner, now);
                let checkpoint = (duties.open() == Open::Opened)
                    .then(|| owner.report_entry(now, &duties.observed()))
                    .flatten()
                    .and_then(|entry| entry.checkpoint);
                if published || !checkpoint.is_some_and(|named| named.session == session.1) {
                    return exit;
                }
                let first = json!({"cause": "time-ceiling", "turn_us": now});
                let written = scope
                    .start(named, &seeded, first)
                    .and_then(|()| scope.open(open, &code, Some(session)));
                if let Err(error) = written {
                    return Some(Exit::Fault(format!("open record {:?}", error.kind())));
                }
                published = true;
                (gated.opened)();
                exit
            },
            &mut recovery,
            gated.patience_us,
        );
        if let Ok(duties) = duties {
            drop(duties.end());
        }
        (served, published)
    });
    let (exit, released) = match served {
        Served::Ended { exit, shutdown } => {
            let crate::net::Shutdown { disk, .. } = *shutdown;
            (exit, stop(disk))
        }
        Served::Kept {
            ending,
            kept: owner,
        } => (ending, kept(&rig, owner, "shutdown")),
    };
    if !published {
        return Err(clocked(Ending {
            reason: exit_reason(&exit),
            ..Ending::behind(exit_code(&exit), released)
        }));
    }
    Ok(Tenured {
        open,
        code,
        reason: None,
        stopped: self::stopped(released),
        installed,
    })
}

fn released<'a, R, D, P>(
    rig: &RefCell<&mut R>,
    turns: &Turns<'_, '_, R>,
    mut volume: crate::storage::Volume<'_, '_, P, D>,
    stop: &dyn Fn(D) -> Result<(), Cut>,
    patience_us: u64,
) -> Result<(), Cut>
where
    R: CellRig<'a>,
    D: Disk,
    P: crate::storage::Platform,
{
    let mut out = Vec::with_capacity(16);
    let first = turns.now();
    let mut progress = volume.close();
    while !matches!(progress, QuiesceProgress::Quiesced(_))
        && turns.now().saturating_sub(first) <= patience_us
    {
        let _ = volume.poll_storage(turns.now(), &mut out);
        out.clear();
        progress = volume.close();
    }
    if !matches!(progress, QuiesceProgress::Quiesced(_)) {
        let what = format!("close {progress:?}");
        return kept(rig, volume, &what);
    }
    match volume.release_driver() {
        Ok((_, disk)) => stop(disk),
        Err(held) => {
            let what = format!("release-driver {:?}", held.1);
            kept(rig, held, &what)
        }
    }
}
