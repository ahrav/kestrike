//! These tests exercise [`incarnate`] on a single-reach simulated disk.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::super::{
    Announce, Begun, Composition, Device, Held, Opening, Single, Waiting, begin, incarnate, standby,
};
use super::unheld_park::{fired, refused_parked, sealed, watched};
use super::{Wire, attachment, inline, linked};
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::admission::AdmissionError;
use crate::failover::evidence::Pair;
use crate::failover::fresh::Refusals;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::loss::tests::single_reach::{
    evidence_beside_a_failed_volume, evidence_of_an_entry,
};
use crate::failover::loss::{Decision, single_reach};
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{
    Label, LabelState, NamedCheckpoint, Reach, ShardRecord, VolumeRecord,
};
use crate::failover::report::{
    Ended, Metadata, Phase, RecordedRole, RecoveryCheck, RecoveryKind, RecoveryNext,
    RecoveryStatus, StoreClass, VolumeEntry,
};
use crate::failover::restart::Local;
use crate::failover::restart::tests::shard_now;
use crate::failover::retire::Target;
use crate::failover::single_reach::tests::{
    Locals, execution_bytes, first_generation, fresh_store, instance, named_checkpoint, single,
};
use crate::failover::single_reach::{HoldRecords, HoldSource, SingleReachCheck};
use crate::host::cause::Cause;
use crate::host::duties::tests::fill_bytes_until;
use crate::host::duties::{PassEnd, Periods, Unpublished};
use crate::host::fencer::{Admitted, Connect, Connected, Release};
use crate::host::lane::Lane;
use crate::host::link::tests::run;
use crate::host::link::{Link, Run, Status};
use crate::host::recover::{Role, Sources, survey};
use crate::host::recover_reach_tests::{admission_of, admitted, compared, lent, mapped_at};
use crate::host::recover_tests::{Watch, WatchedClock, inputs, role_pair};
use crate::host::serve::loop_tests::TestOwner;
use crate::host::serve::tests::{content, endpoint_on, warm_volume_holding};
use crate::host::time_namespace::Source;
use crate::host::{Duties, Exit, HostGate, Refusal, Rerun};
use crate::net::link::{Faults, LinkEnd, network};
use crate::net::owner_tests::{Mux, collect, sourced_client};
use crate::net::ownership::ActivatedEpoch;
use crate::net::{Client as Peer, Outcome as Fetched, Releases, RequestId, SessionState};
use crate::storage::device::DeviceStatus;
use crate::storage::device::connect::{ConnectError, SingleConnected};
use crate::storage::device::sim::{Fault, Media, SimControl, SimDisk, Stage, media, sim_attached};
use crate::storage::gate_fixture::{ZeroClock, arena_with, bounds_with, limits};
use crate::storage::page_coverage::{FenceRefused, FencingRefusal, Interval};
use crate::storage::store::sim::{Arm, MemLog, Recorder, Request, Shared};
use crate::storage::store::{Client, Key, StoreError};
use crate::storage::store_tests::shard;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{BUFFER, MEDIA, committed_label, config_for, facts};
use crate::storage::warm_sim::{SuffixRecord, invalidation_of, object_key, storage};
use crate::storage::{
    BufferArena, CacheVersion, CaptureConfig, CaptureEntry, Disk, EngineBudget, MetadataOutcome,
    OpenReason, Operation, ServingClock, SpdkAttachError,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Handed {
    Reserving,
    Single(Reach),
    SingleUnsupplied(Reach),
    Elsewhere(Reach),
}

impl Handed {
    fn mapped(self) -> Option<NvmeBinding> {
        match self {
            Self::Reserving => None,
            Self::Single(reach) | Self::SingleUnsupplied(reach) => Some(mapped(reach)),
            Self::Elsewhere(reach) => Some(NvmeBinding {
                volume: "vol-0c".to_owned(),
                ..mapped(reach)
            }),
        }
    }
}

fn mapped(reach: Reach) -> NvmeBinding {
    match reach {
        Reach::Shared => crate::bind::mappings_tests::sample(None).nvme.unwrap(),
        single => mapped_at(single),
    }
}

pub(crate) struct Ran {
    pub(crate) exit: Exit,
    left: Option<Exit>,
    counted: Option<(crate::storage::VolumeReport, crate::net::PutReport)>,
    passes: Vec<PassEnd>,
    pub(crate) open: Opening,
    connects: u32,
    admits: u32,
    requests: Vec<Request>,
    pub(crate) fetched: Vec<(Fetched, Vec<u8>)>,
    /// The first status with an entry that the owner published behind the device's failure.
    served: Option<Status>,
    /// The reads that the device delivered behind its failure, each with an error.
    failed_reads: usize,
    writes_at_fetch: usize,
    /// The device write count behind the incarnation's end.
    writes: usize,
    /// `at_the_end` captures the device write count and shard record on the turn that stops or drops the tenure.
    pub(crate) at_the_end: Option<(usize, ShardRecord)>,
    pub(crate) custody: Option<&'static str>,
    told_ahead: bool,
    healthy: Vec<bool>,
    pub(crate) took: Vec<Vec<Status>>,
    reported: Vec<Vec<VolumeEntry>>,
    fired: BTreeMap<String, (&'static str, u64)>,
    pub(crate) last: Option<Status>,
    recovery: RecoveryStatus,
}

fn as_hook<'w, 'l, D: Disk, F>(hook: F) -> F
where
    F: FnMut(
        &mut TestOwner<'w, D>,
        &Duties<'l, Recorder, MemLog, TestPlatform>,
        u64,
    ) -> Option<Exit>,
{
    hook
}

const WINDOW_US: u64 = 20_000;

const PARK_CALLS: usize = 6;
const LONG_PARK: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Gets(u8),
    Fills(u8),
    Publishes(u8, u8),
    Invalidates(u8),
    Covers(u8),
    Names,
    Captures,
    /// A capture pass runs.
    Passes,
    Drops,
    Cuts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Drive {
    Stops,
    Gets(&'static [u8]),
    Late(&'static [u8]),
    Fails(&'static [u8]),
    LongPark,
    Serves(&'static [Step]),
    Unwindowed,
    Unvetted,
    Window(u64),
}

impl Drive {
    fn steps(self) -> Vec<Step> {
        match self {
            Self::Gets(keys) | Self::Late(keys) | Self::Fails(keys) => {
                keys.iter().copied().map(Step::Gets).collect()
            }
            Self::Serves(steps) => steps.to_vec(),
            Self::Stops | Self::LongPark | Self::Unwindowed | Self::Unvetted | Self::Window(_) => {
                Vec::new()
            }
        }
    }

    fn capture(self) -> Option<(CaptureConfig, EngineBudget, super::PassShape)> {
        let mut steps = self.steps().into_iter();
        let names = steps.any(|step| matches!(step, Step::Names | Step::Captures | Step::Passes));
        names.then(|| {
            let (config, headroom, pass) = super::capturing().capture.expect("a capture policy");
            let config = CaptureConfig {
                time_ceiling_ns: 1_000_000,
                ..config
            };
            (config, headroom, pass)
        })
    }

    fn serving(self) -> (crate::host::Inputs, super::Serving) {
        let fixed = inputs();
        let (window, periods) = match self {
            Self::Unwindowed => super::periods_past_their_sum(),
            Self::Window(window) => (window, linked().periods),
            Self::Late(_) | Self::Serves(_) => {
                let bounds = bounds_with(limits(), WINDOW_US, 0);
                let periods = Periods::new(&bounds, 2_500, 125_000, (500, 1_000));
                (WINDOW_US, periods.expect("periods the window holds"))
            }
            Self::Stops | Self::Gets(_) | Self::Fails(_) | Self::LongPark | Self::Unvetted => {
                return (fixed, linked());
            }
        };
        let limits = limits();
        let bounds = bounds_with(limits, window, 0);
        let narrow = crate::host::Inputs::new(fixed.shard(), *fixed.holder(), bounds, limits, 4);
        let serving = super::Serving {
            periods,
            capture: self.capture(),
            ..linked()
        };
        (narrow.expect("the inputs"), serving)
    }
}

struct Turning(Rc<Cell<u64>>);

impl ServingClock for Turning {
    fn now_us(&self) -> Option<u64> {
        Some(self.0.get() * 100)
    }
}

const UNVETTED: &str = "the case's vetting step refuses";

fn vetting<S, L>(
    refuses: bool,
) -> impl FnMut(&mut Client<S, L>, Role, &VolumeRecord, &ShardRecord) -> Result<(), String> {
    move |_, _, _, _| match refuses {
        true => Err(UNVETTED.to_owned()),
        false => Ok(()),
    }
}

fn admitting(disk: SimDisk, own: Pair, connects: Rc<Cell<u32>>) -> impl Connect<SimDisk> {
    Admitted(move |_| {
        connects.set(connects.get() + 1);
        Ok((disk, own, compared()))
    })
}

fn bare(disk: SimDisk, own: Pair, connects: Rc<Cell<u32>>) -> impl Connect<SimDisk> {
    move || -> Connected<SimDisk> {
        connects.set(connects.get() + 1);
        Ok((disk, own))
    }
}

/// An admitted connector that counts its call and unwinds with the driver in hand: it returns neither a
/// driver nor an attach error.
fn unwinding(disk: SimDisk, _: Pair, connects: Rc<Cell<u32>>) -> impl Connect<SimDisk> {
    Admitted(move |_| -> SingleConnected<SimDisk> {
        let _in_hand = &disk;
        connects.set(connects.get() + 1);
        std::panic::resume_unwind(Box::new("the connect unwound"))
    })
}

struct Sours;

thread_local! {
    /// The drops of [`Sours`] on this thread, each of which unwound.
    static SOURED: Cell<u32> = const { Cell::new(0) };
}

impl Drop for Sours {
    fn drop(&mut self) {
        SOURED.set(SOURED.get() + 1);
        panic!("the drop of the admission's capture unwinds");
    }
}

fn incarnation(
    world: (&Shared, &Media),
    local: &mut Locals,
    handed: (Handed, bool),
    drive: Drive,
) -> Ran {
    incarnation_over(world, local, handed, drive, admitting)
}

fn incarnation_over<C: Connect<SimDisk>>(
    (store, device): (&Shared, &Media),
    local: &mut Locals,
    (handed, sours): (Handed, bool),
    drive: Drive,
    connector: impl FnOnce(SimDisk, Pair, Rc<Cell<u32>>) -> C,
) -> Ran {
    let surveyed = survey(
        &mut crate::storage::store_tests::client(store),
        shard(),
        inputs().holder(),
    );
    let (role, _, record) = surveyed.expect("the role read");
    let own = role_pair(role, store);
    let (disk, control) = sim_attached(config_for(7), Rc::clone(device), facts(BUFFER));
    if record.reach != Reach::Shared {
        control.state_single_reach(own, record.reach);
    }
    let (connects, admits) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let connect = connector(disk, own, Rc::clone(&connects));
    let single = handed.mapped().map(|mapped| {
        let (admitted_at, entry) = (Rc::clone(&admits), mapped.clone());
        let capture = sours.then(|| Sours);
        Single {
            mapped,
            admit: Box::new(move |_| {
                let _held = &capture;
                admitted_at.set(admitted_at.get() + 1);
                Ok(admission_of(entry.clone()))
            }),
        }
    });
    let _supplied = match handed {
        Handed::Single(reach) | Handed::Elsewhere(reach) if reach != Reach::Shared => {
            Some(crate::storage::device::assume_supplies(mapped(reach).kind))
        }
        _ => None,
    };
    let arena = arena_with(16, 9);
    let ran = started(store, local, (connect, single, &arena), drive, &control);
    Ran {
        connects: connects.get(),
        admits: admits.get(),
        ..ran
    }
}

pub(crate) trait Rig<D> {
    fn tick(&self);

    fn writes(&self) -> usize;

    fn stop(&self, disk: D) -> bool;

    /// `reads` counts the reads the device has delivered. [`Drive::Fails`] asks it, and the default panics.
    fn reads(&self) -> usize {
        unimplemented!("a rig under Drive::Fails counts the reads its device delivers")
    }

    /// `fail` marks each command the device holds ready, and the rig's next `tick` ends the marked commands with an
    /// error. [`Drive::Fails`] asks it, and the default panics.
    fn fail(&self) {
        unimplemented!("a rig under Drive::Fails fails the commands its device holds ready")
    }

    fn hold(&self) {
        unimplemented!("a rig under Step::Cuts holds the completions of its device")
    }

    fn cut(&self) -> bool {
        unimplemented!("a rig under Step::Cuts cuts the power of its device")
    }
}

impl Rig<SimDisk> for SimControl {
    fn tick(&self) {
        SimControl::tick(self, 64);
    }

    fn writes(&self) -> usize {
        self.accepted(Operation::Write)
    }

    fn stop(&self, _: SimDisk) -> bool {
        true
    }

    fn reads(&self) -> usize {
        self.delivered(Operation::Read)
    }

    fn fail(&self) {
        for token in self.ready(Stage::Execute) {
            self.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
        }
    }
}

#[derive(Default)]
struct Getting {
    sessioned: bool,
    asked: Option<RequestId>,
    bytes: Vec<u8>,
}

impl Getting {
    fn turn<'m>(
        &mut self,
        peer: &mut Peer<'m, LinkEnd<'m>>,
        n: u8,
        now: u64,
    ) -> Option<(Fetched, Vec<u8>)> {
        let Some(id) = self.asked else {
            if !std::mem::replace(&mut self.sessioned, true) {
                peer.session(now);
            }
            if peer.state() == SessionState::Active {
                let get = peer.get(object_key(n), 1 << 16, 1 << 20, now, 30_000_000);
                self.asked = Some(get.expect("an admitted GET"));
            }
            return None;
        };
        collect(peer, id, &mut self.bytes);
        let outcome = peer.outcome(id)?;
        let _ = peer.retire(id);
        self.asked = None;
        Some((outcome, std::mem::take(&mut self.bytes)))
    }
}

pub(crate) fn started<'x, D, C, R>(
    store: &Shared,
    local: &mut R,
    device: (C, Option<Single<'x>>, &'x BufferArena<TestPlatform>),
    drive: Drive,
    rig: &impl Rig<D>,
) -> Ran
where
    D: Disk,
    C: Connect<D>,
    R: HoldSource + HoldRecords,
{
    started_as(run(2), store, local, device, drive, rig)
}

pub(crate) fn started_as<'x, D, C, R>(
    run: Run,
    store: &Shared,
    local: &mut R,
    (connect, single, arena): (C, Option<Single<'x>>, &'x BufferArena<TestPlatform>),
    drive: Drive,
    rig: &impl Rig<D>,
) -> Ran
where
    D: Disk,
    C: Connect<D>,
    R: HoldSource + HoldRecords,
{
    let (fixed, serving) = drive.serving();
    let steps = drive.steps();
    let late = matches!(drive, Drive::Late(_));
    let fails = matches!(drive, Drive::Fails(_));
    let calls = match drive {
        Drive::LongPark => LONG_PARK,
        _ => PARK_CALLS,
    };
    let recorder = Recorder::new(store);
    let client = Client::open(recorder.clone(), MemLog::default()).expect("a client");
    let (mut plane, mut refusals) = (fresh_tests::plane(), Refusals::default());
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let volume = storage(1);
    let (wire, peer_wire) = (Wire::new(), Wire::new());
    let (receive, peer_pool) = (wire.pool(), peer_wire.pool());
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (peer_end, owner_end, net) = network(64, 8400, 21, [Faults::default(); 2]);
    let nonce = |nonce: &mut [u8; 16]| {
        nonce[0] = 2;
        Ok(())
    };
    let peer = sourced_client(0, &peer_pool, &releases, peer_end, Box::default(), nonce);
    let peer = RefCell::new(peer);
    let mut budget = EngineBudget::new(1 << 26);
    let stop = AtomicBool::new(false);
    let link: &'static Link = Box::leak(Box::default());
    let (mut watch, turns) = watched(fixed.holder().host, store, link);
    let unbound = |_| None;
    let (mut lines, mut sink, mut opens) = (Vec::new(), Vec::new(), Vec::new());
    let turn = Rc::new(Cell::new(0_u64));
    let timed = matches!(drive, Drive::Serves(_));
    let clock: Box<dyn ServingClock> = match late || timed {
        true => Box::new(Turning(Rc::clone(&turn))),
        false => Box::new(ZeroClock),
    };
    let composition = Composition {
        announce: Announce {
            link,
            run,
            ended: None,
            unsettled: false,
            tries: std::num::NonZeroU32::MIN,
            taken_us: 0,
        },
        inputs: &fixed,
        instance: &unbound,
        execution: run.1.execution(),
        client,
        local,
        state: std::path::Path::new("/srv/state"),
        plane: &mut plane,
        refusals: &mut refusals,
        device: Device {
            connect,
            arena,
            clock: &ZeroClock,
            single,
        },
        clock,
        time: &Source::INITIAL,
        recovery: &mut status,
        attachment: attachment(&volume),
        endpoint: endpoint_on(&wire, &receive, owner_end),
        budget: &mut budget,
        serving,
        stop: &stop,
        witness_us: &mut || 0,
        window_us: 0,
        persist: &mut |_| panic!("an owner role persists through its sequence"),
        attached: &mut || panic!("an owner role asks for no device reading"),
        record: &mut lines,
        sink: &mut sink,
        opens: &mut opens,
        patience_us: u64::MAX,
    };
    let (failing, served) = (Cell::new(false), Cell::new(None));
    // The product contains a panic of its clock, so the bound is read once more behind the incarnation's end.
    let unended = Cell::new(false);
    let now = || {
        let at = turn.get() * 100;
        unended.set(unended.get() || turn.get() >= 40_000);
        assert!(!unended.get(), "the incarnation never ended");
        net.borrow_mut().advance(turn.get());
        let _ = peer.borrow_mut().poll(at);
        if failing.get() {
            rig.fail();
        }
        rig.tick();
        turn.set(turn.get() + 1);
        if timed {
            crate::storage::owner_fixture::set_clock(&volume, &[Some(turn.get() * 100_000)]);
        }
        at
    };
    let (fetched, writes_at_fetch) = (RefCell::new(Vec::new()), Cell::new(0));
    let (first, read_ahead) = (Cell::new(None), Cell::new(0));
    let (mut getting, mut filling, mut at) = (Getting::default(), None, 0);
    let mut dropped = false;
    let ends = Cell::new(None);
    let covering = Cell::new(false);
    let hook = as_hook::<D, _>(|owner, duties, now| {
        let since = first.get().unwrap_or(now);
        first.set(Some(since));
        if late && now < since + 2 * WINDOW_US {
            return None;
        }
        let idle = (volume.with_suffix(|log| log.is_open() && log.idle())).unwrap_or(false);
        let waits = volume.with_suffix(|log| log.is_open() && !log.idle());
        let waits = waits.unwrap_or(false);
        let step = steps.get(at).copied();
        let done = match step {
            None => {
                if failing.get() {
                    let status = link.status.take();
                    let behind = std::mem::replace(&mut dropped, true);
                    served.set(status.filter(|status| behind && status.entry.is_some()));
                }
                let drained = failing.get() || !waits;
                let told = (!failing.get() || served.get().is_some()) && drained;
                if told && ends.get().is_none() {
                    ends.set(Some((rig.writes(), shard_now(store))));
                }
                stop.store(told, Ordering::Release);
                false
            }
            Some(Step::Drops) if waits => false,
            Some(Step::Drops) => {
                ends.set(Some((rig.writes(), shard_now(store))));
                std::panic::resume_unwind(Box::new("the owner is dropped"))
            }
            Some(Step::Cuts) => {
                if rig.cut() {
                    ends.set(Some((rig.writes(), shard_now(store))));
                    std::panic::resume_unwind(Box::new("the power is cut"))
                }
                false
            }
            Some(Step::Fills(_) | Step::Publishes(..) | Step::Invalidates(_) | Step::Covers(_))
                if !idle && !covering.get() =>
            {
                false
            }
            Some(step @ (Step::Fills(n) | Step::Publishes(n, _))) => {
                let bytes = match step {
                    Step::Publishes(_, fill) => content(n, fill),
                    _ => content(n, n),
                };
                match fill_bytes_until(owner, &volume, &mut filling, (n, &bytes), u64::MAX) {
                    Some(filled) => filled.map(|()| true).expect("a FILL publishes"),
                    None => false,
                }
            }
            Some(Step::Covers(n)) => {
                let interval = Interval::new(CacheVersion(0), CacheVersion(0)).unwrap();
                if covering.replace(true) {
                    let entry = (object_key(n), interval);
                    let acknowledged = duties.acknowledged().contains(&entry);
                    covering.set(!acknowledged);
                    acknowledged
                } else {
                    let mut work = crate::storage::WorkBudget::new(1 << 20);
                    let held = owner.invalidate_interval(&object_key(n), interval, 4, &mut work);
                    let removal = held.expect("an open owner holds the INVALIDATE").unwrap();
                    assert!(removal.removed.is_some(), "premise: the key was present");
                    false
                }
            }
            Some(Step::Invalidates(n)) => {
                let mut work = crate::storage::WorkBudget::new(1 << 20);
                let ended = owner.invalidate(&object_key(n), 4, &mut work);
                let ended = ended.expect("an open owner invalidates the key");
                assert!(ended.removed.is_some(), "premise: the key was present");
                true
            }
            Some(Step::Names) => shard_now(store).checkpoint.is_some(),
            Some(Step::Passes) => duties.passing(),
            Some(Step::Captures) => {
                let record = shard_now(store);
                let session = owner.tenure().get();
                let named = (record.checkpoint).is_some_and(|named| named.session == session);
                let behind = volume.with_suffix(|log| log.blocks_from(record.cut));
                named && matches!(behind, Ok(Some(0)))
            }
            Some(Step::Gets(n)) => {
                let mut peer = peer.borrow_mut();
                match getting.asked {
                    _ if !fails || failing.get() => {}
                    None => read_ahead.set(rig.reads()),
                    Some(id) if rig.reads() > read_ahead.get() => {
                        assert_eq!(
                            peer.outcome(id),
                            None,
                            "premise: the read ends ahead of the answer"
                        );
                        failing.set(true);
                        read_ahead.set(rig.reads());
                    }
                    Some(_) => {}
                }
                let got = getting.turn(&mut peer, n, now);
                got.map(|got| {
                    let mut fetched = fetched.borrow_mut();
                    if fetched.is_empty() {
                        writes_at_fetch.set(rig.writes());
                    }
                    fetched.push(got);
                })
                .is_some()
            }
        };
        at += usize::from(done);
        if done && steps.get(at) == Some(&Step::Cuts) {
            rig.hold();
        }
        None
    });
    let opened = RefCell::new(None);
    let told = |open: &Opening| *opened.borrow_mut() = Some(open.clone());
    let lane = |client: &mut Option<Client<Recorder, MemLog>>| {
        Ok(Lane::inline(client.take().expect("the client"), &volume))
    };
    let custody = Cell::new(None);
    let told_ahead = Cell::new(false);
    let stopped = |held: Held<'_, '_, '_, TestPlatform, D, Mux<'_>>| {
        let (name, proven) = match held {
            Held::Driver { disk, .. } => ("driver", rig.stop(disk)),
            Held::Transport(_) => ("transport", true),
            Held::Refused(_) => ("refused", true),
            Held::Table { .. } => ("table", false),
            Held::Volume { .. } => ("volume", false),
            Held::Owner(_) => ("owner", false),
            Held::Unwound(Some(_)) => ("unwound", false),
            Held::Unwound(None) => ("unwound, with no transport", false),
        };
        assert!(custody.get().is_none(), "the caller's stop ran twice");
        custody.set(Some(name));
        let status = *link.status.hold();
        told_ahead.set(status.is_some_and(|status| status.phase == Phase::Parked));
        proven.then_some(()).ok_or(())
    };
    let mut parks = 0;
    let park = |_: u64| {
        assert!(parks < calls, "the park outlived its stop");
        watch();
        parks += 1;
        stop.store(parks == calls, Ordering::Release);
        parks % 2 == 0
    };
    let gate = HostGate::qualified();
    let ending = inline(|| {
        incarnate(
            (&gate, StandbyGate::qualified()),
            composition,
            now,
            (vetting(drive == Drive::Unvetted), lane, told, |_| false),
            hook,
            stopped,
            park,
        )
    });
    assert!(!unended.get(), "the incarnation never ended");
    assert_eq!(opened.into_inner().as_ref(), Some(&ending.open));
    let healthy = turns.borrow().iter().map(|turn| turn.healthy).collect();
    Ran {
        exit: ending.exit,
        left: ending.left,
        counted: ending.counted,
        passes: ending.passes,
        open: ending.open,
        connects: 0,
        admits: 0,
        requests: recorder.take(),
        fetched: fetched.into_inner(),
        served: served.get(),
        failed_reads: match failing.get() {
            true => rig.reads() - read_ahead.get(),
            false => 0,
        },
        writes_at_fetch: writes_at_fetch.get(),
        writes: rig.writes(),
        at_the_end: ends.get(),
        custody: custody.get(),
        told_ahead: told_ahead.get(),
        healthy,
        reported: sealed(&turns),
        fired: fired(&turns),
        took: turns.take().into_iter().map(|turn| turn.took).collect(),
        last: std::iter::from_fn(|| link.status.take()).last(),
        recovery: status,
    }
}

fn attached() -> Reach {
    crate::bind::identity_reach(DeviceKind::Hdd, mapped_at(Reach::Attached).pci)
}

#[test]
fn a_fresh_single_reach_incarnation_serves_and_its_restart_behind_a_clean_stop_opens_cold() {
    for reach in [instance(), attached()] {
        let store = fresh_store(first_generation(single(
            fresh_tests::shard_record(0),
            reach,
        )));
        let device = media(MEDIA);
        let mut local = Locals::default();
        let handed = (Handed::Single(reach), false);
        let fresh = incarnation((&store, &device), &mut local, handed, Drive::Stops);
        assert_eq!(fresh.exit, Exit::Stopped, "{reach:?}: {:?}", fresh.open);
        assert_eq!(fresh.custody, Some("driver"), "{reach:?}");
        assert!(
            matches!(&fresh.open, Opening::Fresh(_, a) if a.get() == 2),
            "{reach:?}: the fresh tenure serves at E = 1: {:?}",
            fresh.open
        );
        assert_eq!((fresh.connects, fresh.admits), (1, 1), "{reach:?}");
        let first = shard_now(&store);
        assert_eq!((first.attempts, first.reach), (1, reach), "{reach:?}");
        assert_eq!(
            first.label,
            Some(committed_label(&device)),
            "{reach:?}: the record's label commits the format the open wrote"
        );
        let restart = incarnation((&store, &device), &mut local, handed, Drive::Stops);
        assert_eq!(restart.exit, Exit::Stopped, "{reach:?}: {:?}", restart.open);
        assert_eq!(restart.custody, Some("driver"), "{reach:?}");
        assert!(
            matches!(&restart.open, Opening::Cold(_, a) if a.get() == 4),
            "{reach:?}: the restart serves at E = 2 with no checkpoint named: {:?}",
            restart.open
        );
        assert_eq!(restart.connects, 1, "{reach:?}");
        let second = shard_now(&store);
        assert_eq!(
            (second.attempts, second.reach, second.label),
            (2, reach, first.label),
            "{reach:?}"
        );
    }
}

#[test]
fn an_unavailable_confirm_reread_ends_the_incarnation_and_the_next_start_serves() {
    use crate::storage::store::Write;
    for reach in [instance(), attached()] {
        for commit in [false, true] {
            let (store, mut local) = fresh_at(reach);
            let device = media(MEDIA);
            let world = (&store, &device);
            let handed = (Handed::Single(reach), false);
            let key = Key::Shard(shard());
            let initial_commits = store.0.borrow().commit_count(&key);
            let case = format!("{reach:?}, confirming write commits: {commit}");
            let first = incarnation_over(
                world,
                &mut local,
                handed,
                Drive::Stops,
                |disk, own, connects| {
                    let behind = store.clone();
                    Admitted(move |_| {
                        connects.set(connects.get() + 1);
                        behind.schedule(Arm::Timeout { commit });
                        behind.schedule(Arm::Unavailable);
                        Ok((disk, own, compared()))
                    })
                },
            );
            let check = SingleReachCheck::Reread(StoreError::Unavailable);
            assert_eq!(
                first.open,
                Opening::Refused(Cause::Open(OpenReason::SingleReach(check))),
                "{case}"
            );
            assert_eq!(first.exit, Exit::Rerun(Rerun::Unactivated), "{case}");
            assert_eq!(first.left, None, "{case}: the incarnation never parks");
            assert_eq!(first.custody, Some("driver"), "{case}");
            assert!(
                matches!(first.requests.as_slice(), [.., Request::Write(written, Write::Exact { .. }), Request::Read(read)] if *written == key && *read == key),
                "{case}"
            );
            let part = first.recovery.recovery(0);
            assert_eq!(
                (part.kind, part.check, part.store, part.next),
                (
                    Some(RecoveryKind::Fresh),
                    Some(RecoveryCheck::Confirm),
                    Some(StoreClass::Unavailable),
                    Some(RecoveryNext::Restart)
                ),
                "{case}"
            );
            let bumped = shard_now(&store);
            assert_eq!(bumped.attempts, 1, "{case}");
            let before_restart = initial_commits + 1 + usize::from(commit);
            assert_eq!(
                store.0.borrow().commit_count(&key),
                before_restart,
                "{case}"
            );
            assert_eq!(
                store.0.borrow().acknowledged(&key).last(),
                Some(&(initial_commits + 1)),
                "{case}: only the bump was acknowledged"
            );
            assert!(bumped.label.is_none() && local.stands(), "{case}");
            assert_eq!(first.writes, 0, "{case}: no format before confirmation");

            let drive = Drive::Gets(&[2]);
            let next = incarnation(world, &mut local, handed, drive);
            assert!(
                matches!(&next.open, Opening::Cold(g, a) if *g == bumped.generation && a.get() == 4),
                "{case}: {:?}",
                next.open
            );
            assert_eq!(next.fetched, [(Fetched::Missing, Vec::new())], "{case}");
            assert_eq!(next.exit, Exit::Stopped, "{case}");
            assert!(!local.stands(), "{case}: the restart releases the hold");
            assert!(
                store
                    .0
                    .borrow()
                    .acknowledged(&key)
                    .contains(&(before_restart + 1)),
                "{case}: the restart's bump is acknowledged"
            );
            let served = shard_now(&store);
            assert_eq!(
                (served.attempts, served.active, served.owner),
                (2, bumped.active, bumped.owner),
                "{case}"
            );
        }
    }
}

fn invalidating(replace: SuffixRecord, entries: &[CaptureEntry]) -> Vec<SuffixRecord> {
    let invalidated = (entries.iter()).find(|entry| entry.key == object_key(3));
    vec![
        replace,
        invalidation_of(invalidated.expect("the checkpoint names object 3")),
    ]
}

fn warm_single(reach: Reach) -> (Shared, Media, ShardRecord) {
    let (store, device, _) = warm_volume_holding((1, 1), false, invalidating);
    let label = Some(committed_label(&device));
    crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
        label,
        ..single(record, reach)
    });
    let before = shard_now(&store);
    assert!(
        before.checkpoint.is_some() && !before.ancestry.as_slice().is_empty(),
        "premise: the record names a checkpoint and a suffix behind it"
    );
    (store, device, before)
}

#[test]
fn a_restart_behind_an_owner_that_ended_with_a_suffix_open_opens_warm_and_keeps_its_invalidation() {
    let (store, device, before) = warm_single(instance());
    let mut local = holding();
    let handed = (Handed::Single(instance()), false);
    let gets = Drive::Gets(&[2, 3, 1]);
    let ran = incarnation((&store, &device), &mut local, handed, gets);
    let served_at = 2 * (u64::from(before.attempts) + 1);
    assert!(
        matches!(&ran.open, Opening::Warm(_, a) if u64::from(a.get()) == served_at),
        "{:?}",
        ran.open
    );
    assert_eq!((ran.exit, ran.custody), (Exit::Stopped, Some("driver")));
    assert_eq!(
        ran.fetched,
        [
            (Fetched::Complete, content(2, 0xee)),
            (Fetched::Missing, Vec::new()),
            (Fetched::Complete, content(1, 1)),
        ],
        "object 2 answers its replacement's bytes, the invalidated object 3 misses and object 1 answers the \
         checkpoint's bytes"
    );
    assert_eq!(ran.writes_at_fetch, 0, "the hit stands ahead of any write");
    let after = shard_now(&store);
    assert_eq!(
        (after.attempts, after.reach, after.label),
        (before.attempts + 1, before.reach, before.label)
    );
    assert_eq!(
        (after.checkpoint, after.cut, after.ancestry.as_slice()[0]),
        (before.checkpoint, before.cut, before.ancestry.as_slice()[0]),
        "the restart keeps the checkpoint, the cut and the suffix it loaded"
    );
}

#[test]
fn a_serving_single_reach_tenure_answers_a_hit_behind_the_end_of_its_first_window() {
    let (store, device, _) = warm_single(instance());
    let mut local = holding();
    let handed = (Handed::Single(instance()), false);
    let late = Drive::Late(&[2]);
    let ran = incarnation((&store, &device), &mut local, handed, late);
    assert!(matches!(&ran.open, Opening::Warm(..)), "{:?}", ran.open);
    assert_eq!(
        ran.fetched,
        [(Fetched::Complete, content(2, 0xee))],
        "the GET was asked two windows behind the first serving turn"
    );
    assert_eq!((ran.exit, ran.custody), (Exit::Stopped, Some("driver")));
}

fn holding() -> Locals {
    Locals::holding(crate::failover::assignment_tests::record(), false)
}

fn fresh_at(reach: Reach) -> (Shared, Locals) {
    let record = fresh_tests::shard_record(0);
    let store = match reach {
        Reach::Shared => fresh_tests::store(record, fresh_tests::volume_record()),
        single_reach => fresh_store(first_generation(single(record, single_reach))),
    };
    (store, Locals::default())
}

fn restart_at(reach: Reach) -> (Shared, Locals) {
    use crate::failover::restart::tests as restart_tests;
    let record = restart_tests::shard_record(3);
    let store = match reach {
        Reach::Shared => restart_tests::store(record, restart_tests::volume_record()),
        single_reach => {
            crate::failover::single_reach::tests::restart_store(single(record, single_reach))
        }
    };
    (store, holding())
}

fn named(reach: Reach, standby: bool) -> (Shared, Locals) {
    use crate::failover::restart::tests as restart_tests;
    let (store, local) = restart_at(reach);
    let (own, other) = (
        restart_tests::host(),
        crate::failover::takeover::tests::b_host(),
    );
    crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
        owner: other,
        standby: standby.then_some(own),
        ..record
    });
    (store, local)
}

fn standing_by() -> (Shared, Locals) {
    named(Reach::Shared, true)
}

fn retired() -> (Shared, Locals) {
    let (store, local) = restart_at(instance());
    crate::failover::takeover::tests::rewrite_volume(&store, |volume| {
        volume.state = crate::failover::records::VolumeState::Retired;
    });
    (store, local)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Connector {
    Admitting,
    Bare,
}

fn connected_by(
    (store, device): (&Shared, &Media),
    local: &mut Locals,
    (handed, sours, connector): (Handed, bool, Connector),
    drive: Drive,
) -> Ran {
    let (world, handed) = ((store, device), (handed, sours));
    match connector {
        Connector::Admitting => incarnation_over(world, local, handed, drive, admitting),
        Connector::Bare => incarnation_over(world, local, handed, drive, bare),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    Parks,
    Leaves,
}

fn alarms(kind: RecoveryKind, check: RecoveryCheck) -> BTreeMap<String, (&'static str, u64)> {
    let row = |name: &str, severity, at| (name.to_owned(), (severity, at));
    let fresh = (kind == RecoveryKind::Fresh).then(|| row("fresh-refused", "ticket", 3));
    let suffix = (check == RecoveryCheck::SuffixOnly).then(|| row("suffix-only", "page", 1));
    let parked = matches!(check, RecoveryCheck::Named | RecoveryCheck::Coverage);
    let record =
        (kind == RecoveryKind::Restart && parked).then(|| row("record-uncompletable", "page", 1));
    fresh.into_iter().chain(suffix).chain(record).collect()
}

fn reads_its_entry(
    ran: &Ran,
    (kind, check, store): (RecoveryKind, RecoveryCheck, Option<StoreClass>),
    arm: &str,
) {
    assert_eq!(
        ran.left,
        Some(Exit::Stopped),
        "{arm}: the park's stop ends it"
    );
    let holder = *inputs().holder();
    let parked = refused_parked(&holder, run(2), (kind, check), (RecoveryNext::Stop, store));
    assert_eq!(
        ran.took,
        vec![vec![parked]; PARK_CALLS],
        "{arm}: each wait of the park takes the refusal's entry"
    );
    let entry = VolumeEntry {
        phase: Some(Phase::Parked),
        ended: Some(Ended::Refused),
        ..parked.entry.expect("the status's entry")
    };
    assert_eq!(
        ran.reported,
        vec![vec![entry]; PARK_CALLS],
        "{arm}: each report"
    );
    assert_eq!(ran.fired, alarms(kind, check), "{arm}: the alarm rows");
}

fn parked_in_silence(ran: &Ran, arm: &str) {
    let holder = inputs().holder().volume;
    let starting = Status::idle(shard(), holder, run(2), Phase::Starting);
    let mut took = vec![vec![]; PARK_CALLS];
    took[0] = vec![starting];
    assert_eq!(ran.took, took, "{arm}: the park publishes nothing");
    let refusals = (ran.reported.iter().flatten()).filter(|entry| entry.recovery.check.is_some());
    assert_eq!(refusals.count(), 0, "{arm}: no report holds the refusal");
    assert_eq!(ran.recovery, RecoveryStatus::NO_ATTEMPT, "{arm}");
}

fn refused_with_nothing_written(
    world: (Shared, Locals),
    handed: (Handed, Connector),
    refusal: (SingleReachCheck, Refused),
    arm: &str,
) {
    refused_under(Drive::Stops, world, handed, refusal, arm);
}

fn refused_under(
    drive: Drive,
    (store, mut local): (Shared, Locals),
    (handed, connector): (Handed, Connector),
    (check, refused): (SingleReachCheck, Refused),
    arm: &str,
) {
    let before = shard_now(&store);
    let device = media(MEDIA);
    let untouched = device.borrow().clone();
    let handed = (handed, false, connector);
    let ran = connected_by((&store, &device), &mut local, handed, drive);
    match refused {
        Refused::Parks => {
            let exit = Exit::Refused(Refusal::SingleReach(check.clone()));
            assert_eq!(ran.exit, exit, "{arm}");
            let cause = Cause::Open(OpenReason::SingleReach(check));
            assert_eq!(ran.open, Opening::Refused(cause), "{arm}");
            assert_eq!(ran.left, Some(Exit::Stopped), "{arm}: the park ran");
            assert_eq!(ran.custody, Some("transport"), "{arm}");
            let label = match &ran.exit {
                Exit::Refused(Refusal::SingleReach(
                    SingleReachCheck::Unsupplied | SingleReachCheck::Attach(_),
                )) => RecoveryCheck::Driver,
                Exit::Refused(Refusal::SingleReach(SingleReachCheck::Window(_))) => {
                    RecoveryCheck::Window
                }
                _ => RecoveryCheck::Records,
            };
            match (before.reach, before.attempts) {
                (Reach::Shared, _) => parked_in_silence(&ran, arm),
                (_, 0) => reads_its_entry(&ran, (RecoveryKind::Fresh, label, None), arm),
                (_, _) => reads_its_entry(&ran, (RecoveryKind::Restart, label, None), arm),
            }
        }
        Refused::Leaves => {
            let fault = format!("{}: {check:?}", super::super::UNSERVED);
            assert_eq!(ran.exit, Exit::Fault(fault), "{arm}");
            assert_eq!(ran.recovery, RecoveryStatus::NO_ATTEMPT, "{arm}");
            let cause = Cause::Exit(ran.exit.clone());
            assert_eq!(ran.open, Opening::Refused(cause), "{arm}");
            assert_eq!(ran.left, None, "{arm}: no park runs behind a fault");
            let entry = ran.last.expect("the Starting status").entry;
            assert_eq!((ran.took.len(), entry), (0, None), "{arm}: no entry");
            assert_eq!(ran.custody, None, "{arm}: no stop runs behind a fault");
        }
    }
    assert_eq!((ran.connects, ran.admits), (0, 0), "{arm}: no closure ran");
    let volume = inputs().holder().volume;
    let role_read = [Key::Volume(volume), Key::Shard(shard())].map(Request::Read);
    let role_reads = match refused {
        Refused::Parks => 1 + PARK_CALLS / 2,
        Refused::Leaves => 1,
    };
    let role_reads = role_reads + usize::from(matches!(drive, Drive::Window(_)));
    assert_eq!(
        ran.requests,
        vec![role_read; role_reads].concat(),
        "{arm}: the role reads alone"
    );
    assert_eq!(
        (local.persists, local.markers, local.stands()),
        (0, 0, false),
        "{arm}: the local record and the hold stay unwritten"
    );
    assert_eq!(shard_now(&store), before, "{arm}");
    assert!(*device.borrow() == untouched, "{arm}: the device's bytes");
}

#[test]
fn a_record_and_a_device_of_two_reaches_are_refused_ahead_of_every_write_and_of_the_connect() {
    use Refused::{Leaves, Parks};
    let (shared, one, other) = (Reach::Shared, instance(), attached());
    let rows = [
        (fresh_at(one), Handed::Reserving, Parks, "fresh, no parts"),
        (
            restart_at(one),
            Handed::Reserving,
            Parks,
            "restart, no parts",
        ),
        (
            fresh_at(shared),
            Handed::Single(one),
            Parks,
            "fresh, shared record",
        ),
        (
            restart_at(shared),
            Handed::Single(one),
            Parks,
            "restart, shared record",
        ),
        (
            standing_by(),
            Handed::Single(one),
            Leaves,
            "standby, shared record",
        ),
        (
            fresh_at(one),
            Handed::Single(shared),
            Parks,
            "fresh, shared device",
        ),
        (
            restart_at(other),
            Handed::Single(shared),
            Parks,
            "restart, shared device",
        ),
        (
            fresh_at(one),
            Handed::Single(other),
            Parks,
            "fresh, the other reach",
        ),
        (
            restart_at(other),
            Handed::Single(one),
            Parks,
            "restart, the other reach",
        ),
    ];
    for (world, handed, refused, arm) in rows {
        let check = SingleReachCheck::Reach(shard_now(&world.0).reach);
        let handed = (handed, Connector::Admitting);
        refused_with_nothing_written(world, handed, (check, refused), arm);
    }
}

#[test]
fn a_connector_of_another_kind_than_the_record_s_reach_is_refused_ahead_of_every_write() {
    use Connector::{Admitting, Bare};
    use Refused::{Leaves, Parks};
    let (shared, one) = (Reach::Shared, instance());
    let rows = [
        (
            fresh_at(shared),
            Handed::Single(shared),
            Admitting,
            Parks,
            "fresh, shared entry",
        ),
        (
            standing_by(),
            Handed::Single(shared),
            Admitting,
            Leaves,
            "standby, shared entry",
        ),
        (
            fresh_at(one),
            Handed::Single(one),
            Bare,
            Parks,
            "fresh, a bare closure",
        ),
        (
            fresh_at(shared),
            Handed::Reserving,
            Admitting,
            Parks,
            "fresh, no parts",
        ),
        (
            standing_by(),
            Handed::Reserving,
            Admitting,
            Leaves,
            "standby, no parts",
        ),
        (
            restart_at(one),
            Handed::Single(one),
            Bare,
            Parks,
            "restart, a bare closure",
        ),
        (
            restart_at(shared),
            Handed::Reserving,
            Admitting,
            Parks,
            "restart, no parts",
        ),
        (
            restart_at(shared),
            Handed::Single(shared),
            Bare,
            Parks,
            "restart, unused parts",
        ),
        (
            fresh_at(shared),
            Handed::Single(shared),
            Bare,
            Parks,
            "fresh, unused parts",
        ),
        (
            standing_by(),
            Handed::Single(shared),
            Bare,
            Leaves,
            "standby, unused parts",
        ),
    ];
    for (world, handed, connector, refused, arm) in rows {
        let check = SingleReachCheck::Reach(shard_now(&world.0).reach);
        refused_with_nothing_written(world, (handed, connector), (check, refused), arm);
    }
}

#[test]
fn an_unnamed_role_under_a_single_reach_record_faults_with_the_reach_ahead_of_every_write() {
    use Connector::{Admitting, Bare};
    let (one, other) = (instance(), attached());
    let rows = [
        (
            named(one, false),
            Handed::Single(one),
            Admitting,
            "the record's own parts",
        ),
        (
            named(other, false),
            Handed::Single(other),
            Admitting,
            "the other reach, its own parts",
        ),
        (
            named(one, false),
            Handed::Reserving,
            Bare,
            "a shared device",
        ),
    ];
    for (world, handed, connector, arm) in rows {
        let check = SingleReachCheck::Reach(shard_now(&world.0).reach);
        assert_ne!(check, SingleReachCheck::Reach(Reach::Shared), "{arm}");
        let leaves = (check, Refused::Leaves);
        refused_with_nothing_written(world, (handed, connector), leaves, arm);
    }
}

#[test]
fn a_refused_single_reach_fencer_ends_the_incarnation_with_its_check_and_nothing_written() {
    for reach in [instance(), attached()] {
        let handed = (Handed::SingleUnsupplied(reach), Connector::Admitting);
        let unsupplied = (SingleReachCheck::Unsupplied, Refused::Parks);
        let arm = |role| format!("{role}, {reach:?}");
        refused_with_nothing_written(fresh_at(reach), handed, unsupplied.clone(), &arm("fresh"));
        refused_with_nothing_written(restart_at(reach), handed, unsupplied, &arm("restart"));
    }
}

#[test]
fn a_mapped_entry_that_names_another_volume_is_refused_ahead_of_every_write_and_of_the_connect() {
    for reach in [instance(), attached()] {
        let handed = (Handed::Elsewhere(reach), Connector::Admitting);
        let binding = SpdkAttachError::Authority(AdmissionError::Binding);
        let refused = (SingleReachCheck::Attach(binding), Refused::Parks);
        let arm = |role| format!("{role}, {reach:?}");
        refused_with_nothing_written(fresh_at(reach), handed, refused.clone(), &arm("fresh"));
        refused_with_nothing_written(restart_at(reach), handed, refused, &arm("restart"));
    }
}

#[derive(Clone, Copy)]
enum Meets {
    Nothing,
    Config,
    Behind(fn(&Shared)),
}

fn naming(checkpoint: NamedCheckpoint) -> impl Fn(ShardRecord) -> ShardRecord {
    move |record| ShardRecord {
        checkpoint: Some(checkpoint),
        cut: 5,
        ..record
    }
}

fn restart_over(edit: impl FnOnce(ShardRecord) -> ShardRecord) -> (Shared, Locals) {
    let (store, local) = restart_at(instance());
    crate::failover::takeover::tests::rewrite(&store, edit);
    (store, local)
}

fn suffixed(record: ShardRecord) -> ShardRecord {
    use crate::failover::records::{Ancestry, Suffix};
    let suffix = Suffix {
        session: crate::net::ownership::session_of(record.generation.get() as u32, 2),
        start: 0,
        certified: 3,
        end: 3,
    };
    ShardRecord {
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::new(&[suffix]).expect("one suffix"),
        ..record
    }
}

fn past_the_last_lsn() -> (Shared, Locals) {
    use crate::storage::store_tests::{NARROW_LIMIT, ending_at, plant_chain};
    let label = Label {
        state: LabelState::Committed,
        id: crate::storage::FormatId([0x5a; 16]),
    };
    let (store, local) = restart_over(|record| ShardRecord {
        label: Some(label),
        ..record
    });
    let past = ending_at(shard_now(&store), NARROW_LIMIT + 9);
    plant_chain(&store, &past);
    (store, local)
}

fn raced(store: &Shared) {
    crate::failover::takeover::tests::rewrite(store, naming(named_checkpoint()));
}

fn raced_page_cap(store: &Shared) {
    crate::failover::takeover::tests::rewrite(store, |record| ShardRecord {
        page_cap: record.page_cap.checked_add(1).unwrap(),
        ..record
    });
}

#[test]
fn each_parked_refusal_of_a_single_reach_sequence_reads_its_entry_in_the_host_s_report() {
    use RecoveryKind::{Fresh, Restart};
    use SingleReachCheck as C;
    let _narrow = crate::storage::store_tests::narrow_writer();
    let named = |session| NamedCheckpoint {
        session,
        ..named_checkpoint()
    };
    let another = named(crate::storage::session_at(2, 0).get());
    let own_generation = shard_now(&restart_at(instance()).0).generation.get();
    assert_ne!(another.session >> 32, own_generation, "premise");
    let checkpointed = |checkpoint| restart_over(naming(checkpoint));
    let under_the_hold = || {
        let held = Locals::holding(crate::failover::assignment_tests::record(), true);
        (checkpointed(named_checkpoint()).0, held)
    };
    let capped = |record| ShardRecord {
        page_cap: crate::failover::restart::tests::below_the_empty_page(),
        ..record
    };
    let at_e_zero = || {
        let (store, local) = fresh_at(instance());
        raced(&store);
        (store, local)
    };
    let page_cap = FenceRefused::Fencing(FencingRefusal::PageCap);
    let past = crate::failover::records::PastLimit {
        version: 7,
        ..crate::failover::restart::tests::past_limit(3)
    };
    let successor = StoreError::Successor(crate::failover::records::SuccessorRule::PageCap);
    let rows = [
        (
            restart_over(suffixed),
            Meets::Nothing,
            (C::SuffixOnly, 3, "transport"),
            (Restart, RecoveryCheck::SuffixOnly, None),
        ),
        (
            checkpointed(another),
            Meets::Nothing,
            (C::Named, 3, "transport"),
            (Restart, RecoveryCheck::Named, None),
        ),
        (
            under_the_hold(),
            Meets::Nothing,
            (C::Unconfirmed, 3, "transport"),
            (Restart, RecoveryCheck::Named, None),
        ),
        (
            past_the_last_lsn(),
            Meets::Nothing,
            (C::PastLimit(past), 3, "transport"),
            (Restart, RecoveryCheck::Records, None),
        ),
        (
            (restart_at(instance()).0, Locals::default()),
            Meets::Nothing,
            (C::Local(Local::Absent), 3, "transport"),
            (Restart, RecoveryCheck::Local, None),
        ),
        (
            restart_over(capped),
            Meets::Nothing,
            (C::Coverage(page_cap), 3, "transport"),
            (Restart, RecoveryCheck::Coverage, None),
        ),
        (
            restart_at(instance()),
            Meets::Config,
            (C::Attach(SpdkAttachError::Config), 3, "refused"),
            (Restart, RecoveryCheck::Driver, None),
        ),
        (
            at_e_zero(),
            Meets::Nothing,
            (C::Named, 0, "transport"),
            (Fresh, RecoveryCheck::Named, None),
        ),
        (
            fresh_at(instance()),
            Meets::Behind(raced),
            (C::Named, 1, "driver"),
            (Fresh, RecoveryCheck::Named, None),
        ),
        (
            fresh_at(instance()),
            Meets::Behind(raced_page_cap),
            (C::Reread(successor), 1, "driver"),
            (Fresh, RecoveryCheck::Confirm, Some(StoreClass::Successor)),
        ),
    ];
    for ((store, mut local), meets, (check, attempts, custody), entry) in rows {
        let arm = format!("{check:?} at E = {attempts}");
        let (device, behind) = (media(MEDIA), store.clone());
        let connector = |disk: SimDisk, own: Pair, connects: Rc<Cell<u32>>| {
            Admitted(move |_| {
                connects.set(connects.get() + 1);
                match meets {
                    Meets::Nothing => {}
                    Meets::Config => return Err(ConnectError::Attach(SpdkAttachError::Config)),
                    Meets::Behind(edit) => edit(&behind),
                }
                Ok((disk, own, compared()))
            })
        };
        let handed = (Handed::Single(instance()), false);
        let world = (&store, &device);
        let ran = incarnation_over(world, &mut local, handed, Drive::Stops, connector);
        let exit = Exit::Refused(Refusal::SingleReach(check));
        assert_eq!(ran.exit, exit, "{arm}: {:?}", ran.open);
        assert_eq!(shard_now(&store).attempts, attempts, "{arm}");
        reads_its_entry(&ran, entry, &arm);
        // Each row's stop is handed what its fencer released: the transport alone where the sequence refused
        // ahead of its connect, the custody of a refused connect where the connect returned an attach error,
        // and the driver where the sequence refused behind a connect that attached.
        assert_eq!(
            ran.custody,
            Some(custody),
            "{arm}: the custody the stop was handed"
        );
        // The connector counts each call ahead of its result. The count is the row's own, by what its connect
        // meets, and not read from the custody: none where the sequence refused ahead of its connect, one
        // where the connect refused or attached.
        let connects = match meets {
            Meets::Nothing => 0,
            Meets::Config | Meets::Behind(_) => 1,
        };
        assert_eq!(ran.connects, connects, "{arm}: the connector's calls");
        assert!(
            !ran.told_ahead,
            "{arm}: no parked status stood in the cell as the stop ran"
        );
    }
}

#[test]
#[should_panic(expected = "each wait of the park takes the refusal's entry")]
fn negative_control_a_park_that_publishes_nothing_fails_the_entry_s_rule() {
    struct Silent;
    impl Drop for Silent {
        fn drop(&mut self) {
            super::super::SILENT.set(false);
        }
    }
    let _planted = Silent;
    super::super::SILENT.set(true);
    let (store, mut local) = restart_at(instance());
    let device = media(MEDIA);
    let handed = (Handed::Reserving, false);
    let ran = incarnation((&store, &device), &mut local, handed, Drive::Stops);
    let reach = SingleReachCheck::Reach(instance());
    assert_eq!(ran.exit, Exit::Refused(Refusal::SingleReach(reach)));
    let records = (RecoveryKind::Restart, RecoveryCheck::Records, None);
    reads_its_entry(&ran, records, "a restart whose status is lost");
}

#[test]
fn a_window_above_the_ceiling_parks_a_single_reach_incarnation_and_a_corrected_one_serves() {
    let one = instance();
    let handed = Handed::Single(one);
    let over = |world, arm| {
        let refusal = (SingleReachCheck::Window(10_000_001), Refused::Parks);
        let handed = (handed, Connector::Admitting);
        refused_under(Drive::Window(10_000_001), world, handed, refusal, arm);
    };
    over(restart_at(one), "restart");
    let record = first_generation(single(fresh_tests::shard_record(0), one));
    let store = fresh_store(record);
    over((store.clone(), Locals::default()), "fresh");
    let (device, mut local) = (media(MEDIA), Locals::default());
    let world = (&store, &device);
    let corrected = incarnation(
        world,
        &mut local,
        (handed, false),
        Drive::Window(10_000_000),
    );
    assert_eq!(corrected.exit, Exit::Stopped, "{:?}", corrected.open);
    assert!(
        matches!(&corrected.open, Opening::Fresh(_, a) if a.get() == 2),
        "the same record starts under a window at the ceiling: {:?}",
        corrected.open
    );
}

#[test]
fn a_refused_vetting_step_ends_a_single_reach_restart_ahead_of_its_fencer() {
    let (store, mut local) = restart_at(instance());
    let (before, device) = (shard_now(&store), media(MEDIA));
    let untouched = device.borrow().clone();
    let handed = (Handed::SingleUnsupplied(instance()), false);
    let ran = incarnation((&store, &device), &mut local, handed, Drive::Unvetted);
    let fault = format!("{}: {UNVETTED}", super::super::UNVETTED);
    assert_eq!(ran.exit, Exit::Fault(fault));
    assert_eq!(ran.recovery, RecoveryStatus::NO_ATTEMPT);
    assert_eq!((ran.connects, ran.admits), (0, 0));
    let reads = (ran.requests.iter()).all(|request| matches!(request, Request::Read(_)));
    assert!(reads && !ran.requests.is_empty(), "{:?}", ran.requests);
    assert_eq!((local.persists, local.markers), (0, 0));
    assert_eq!(shard_now(&store), before);
    assert!(*device.borrow() == untouched, "the device's bytes");
}

#[test]
fn an_early_end_keeps_its_cause_where_the_admission_s_drop_unwinds() {
    let (shared, one) = (Reach::Shared, instance());
    let reach = SingleReachCheck::Reach(shared);
    let unserved = format!("{}: {reach:?}", super::super::UNSERVED);
    let unvetted = format!("{}: {UNVETTED}", super::super::UNVETTED);
    let alone = SingleReachCheck::Reach(one);
    let alone = format!("{}: {alone:?}", super::super::UNSERVED);
    let unwound = Exit::Rerun(Rerun::Unwound);
    let rows = [
        (
            fresh_at(shared),
            Drive::Stops,
            Cause::Open(OpenReason::SingleReach(reach)),
            "a refused reach",
        ),
        (
            standing_by(),
            Drive::Stops,
            Cause::Exit(Exit::Fault(unserved)),
            "a standby's refused reach",
        ),
        (
            restart_at(one),
            Drive::Unvetted,
            Cause::Exit(Exit::Fault(unvetted)),
            "a refused vetting step",
        ),
        (
            retired(),
            Drive::Stops,
            Cause::Exit(Exit::Retired),
            "a retired role",
        ),
        (
            named(one, false),
            Drive::Stops,
            Cause::Exit(Exit::Fault(alone)),
            "an unnamed role",
        ),
    ];
    for ((store, mut local), drive, cause, arm) in rows {
        let (before, device) = (shard_now(&store), media(MEDIA));
        let handed = (Handed::Single(one), true);
        let ran = incarnation((&store, &device), &mut local, handed, drive);
        assert_eq!(ran.exit, unwound, "{arm}");
        assert_eq!(ran.open, Opening::Refused(cause), "{arm}");
        assert_eq!((ran.connects, ran.admits), (0, 0), "{arm}");
        assert_eq!((shard_now(&store), local.persists), (before, 0), "{arm}");
    }
}

struct Early {
    end: (Exit, Cause),
    unheld: Option<Status>,
    recovery: RecoveryStatus,
    drops: Vec<(&'static str, bool)>,
    calls: (u32, u32),
}

fn begun_early(
    (store, mut local): (Shared, Locals),
    (mapped, refuses): (NvmeBinding, bool),
    [clock, connector, admission]: [bool; 3],
    mut recovery: RecoveryStatus,
) -> Early {
    let (watch, device) = (Watch::default(), media(MEDIA));
    let (disk, _control) = sim_attached(config_for(7), device, facts(BUFFER));
    let own = role_pair(Role::Unnamed, &store);
    let ((connect, admit), calls) = lent(&watch, (connector, admission), (disk, own), true);
    let arena = arena_with(16, 9);
    let mut client = Client::open(store, MemLog::default()).expect("a client");
    let (link, unbound) = (Link::default(), |_| None);
    let begun: Begun<'_, TestPlatform, SimDisk> = begin(
        (
            &HostGate::qualified(),
            &StandbyGate::qualified(),
            &Source::INITIAL,
        ),
        &Announce {
            link: &link,
            run: run(2),
            ended: None,
            unsettled: false,
            tries: std::num::NonZeroU32::MIN,
            taken_us: 0,
        },
        (&inputs(), &unbound, execution_bytes(), vetting(refuses)),
        Sources {
            client: &mut client,
            local: &mut local,
            plane: &mut fresh_tests::plane(),
            refusals: &mut Refusals::default(),
        },
        Device {
            connect,
            arena: &arena,
            clock: &ZeroClock,
            single: Some(Single { mapped, admit }),
        },
        Box::new(WatchedClock {
            watch: Rc::clone(&watch),
            unwinds: clock,
        }),
        (&mut recovery, || 0),
        super::unwaited(),
    );
    let Begun::Ended(ended) = begun else {
        panic!("an early end takes no tenure");
    };
    Early {
        end: (ended.exit, ended.cause),
        unheld: ended.unheld,
        recovery,
        drops: watch.take(),
        calls: calls.get(),
    }
}

#[test]
fn an_early_end_drops_its_clock_connect_and_admission_in_order_and_counts_on_the_caller_s_status() {
    use RecoveryKind::{Fresh, Restart};
    use SingleReachCheck as C;
    let (shared, one) = (Reach::Shared, instance());
    let elsewhere = Handed::Elsewhere(one).mapped().expect("an entry");
    let binding = C::Attach(SpdkAttachError::Authority(AdmissionError::Binding));
    let refused = |check: C| {
        let cause = Cause::Open(OpenReason::SingleReach(check.clone()));
        (Exit::Refused(Refusal::SingleReach(check)), cause)
    };
    let ended = |exit: Exit| (exit.clone(), Cause::Exit(exit));
    let unvetted = Exit::Fault(format!("{}: {UNVETTED}", super::super::UNVETTED));
    let unserved = Exit::Fault(format!(
        "{}: {:?}",
        super::super::UNSERVED,
        C::Reach(shared)
    ));
    let alone = Exit::Fault(format!("{}: {:?}", super::super::UNSERVED, C::Reach(one)));
    let driver = |kind| Some((kind, RecoveryCheck::Driver));
    let other = || (mapped(attached()), false);
    let own = |refuses| (mapped(one), refuses);
    type World = fn() -> (Shared, Locals);
    let rows: [(World, _, _, _, _); 13] = [
        (
            || fresh_at(instance()),
            other(),
            refused(C::Reach(one)),
            Some((Fresh, RecoveryCheck::Records)),
            "another reach",
        ),
        (
            || restart_at(instance()),
            (elsewhere.clone(), false),
            refused(binding.clone()),
            driver(Restart),
            "another volume",
        ),
        (
            || restart_at(instance()),
            (elsewhere.clone(), true),
            refused(binding),
            driver(Restart),
            "another volume ahead of the vetting step",
        ),
        (
            || restart_at(attached()),
            (elsewhere.clone(), false),
            refused(C::Reach(attached())),
            Some((Restart, RecoveryCheck::Records)),
            "another reach and another volume",
        ),
        (
            retired,
            (elsewhere.clone(), false),
            ended(Exit::Retired),
            None,
            "retired beside another volume",
        ),
        (
            || named(instance(), false),
            (elsewhere, false),
            ended(alone.clone()),
            None,
            "unnamed beside another volume",
        ),
        (
            || fresh_at(instance()),
            own(false),
            refused(C::Unsupplied),
            driver(Fresh),
            "a refused fencer",
        ),
        (
            || restart_at(instance()),
            own(false),
            refused(C::Unsupplied),
            driver(Restart),
            "a refused restart's fencer",
        ),
        (
            || restart_at(Reach::Shared),
            own(false),
            refused(C::Reach(shared)),
            None,
            "a shared record",
        ),
        (
            || restart_at(instance()),
            own(true),
            ended(unvetted),
            None,
            "a refused vetting step",
        ),
        (standing_by, own(false), ended(unserved), None, "a standby"),
        (retired, own(false), ended(Exit::Retired), None, "retired"),
        (
            || named(instance(), false),
            own(false),
            ended(alone),
            None,
            "unnamed",
        ),
    ];
    let mut prior = RecoveryStatus::NO_ATTEMPT;
    prior.start(RecoveryKind::Takeover, 0);
    prior.complete();
    let unwound = Exit::Rerun(Rerun::Unwound);
    for (world, handed, quiet, entry, arm) in rows {
        for sours in [
            [false; 3],
            [true, false, false],
            [false, true, false],
            [false, false, true],
            [true; 3],
        ] {
            let ran = begun_early(world(), handed.clone(), sours, prior);
            let arm = format!("{arm} {sours:?}");
            let in_order = [("clock", false), ("connector", false), ("admission", false)];
            assert_eq!(ran.drops, in_order, "{arm}: the drops");
            assert_eq!(ran.calls, (0, 0), "{arm}: no closure ran");
            let quietly = sours == [false; 3];
            let end = match quietly {
                true => quiet.clone(),
                false => (unwound.clone(), quiet.1.clone()),
            };
            assert_eq!(ran.end, end, "{arm}");
            let Some((kind, check)) = entry else {
                assert_eq!((ran.recovery, ran.unheld), (prior, None), "{arm}");
                continue;
            };
            let holder = *inputs().holder();
            let mut parked =
                refused_parked(&holder, run(2), (kind, check), (RecoveryNext::Stop, None));
            let part = &mut parked.entry.as_mut().expect("an entry").recovery;
            part.attempts = Some(2);
            let counted = ran.recovery.recovery(0);
            assert_eq!(
                crate::failover::report::Recovery {
                    age_us: None,
                    ..counted
                },
                *part,
                "{arm}"
            );
            assert_eq!(ran.unheld, quietly.then_some(parked), "{arm}");
        }
    }
}

/// The mark of a connect that unwound reaches the caller's stop through an end that a second unwind changes.
/// A fresh role of single reach runs an admitted connector that counts its call and unwinds, behind the
/// admission that its sequence called ahead of its bump. The recovery then drops the admission closure inside a
/// boundary of its own, and that capture's drop unwinds too: the end is built again with what it carried. The
/// caller is told of the refused open, and its stop runs once with the custody of an unwind and the transport,
/// on each reach. An incarnation whose fencer marks the connect of a reserving fencer alone, or whose end loses
/// the mark as that second unwind changes it, reads the connect as one that never ran and runs no stop here.
#[test]
fn an_admitted_connect_that_unwinds_reaches_the_stop_beside_an_admission_whose_drop_unwinds() {
    for reach in [instance(), attached()] {
        let (store, mut local) = fresh_at(reach);
        let device = media(MEDIA);
        let handed = (Handed::Single(reach), true);
        let world = (&store, &device);
        let soured = SOURED.get();
        let ran = incarnation_over(world, &mut local, handed, Drive::Stops, unwinding);
        assert_eq!(
            (ran.admits, ran.connects, SOURED.get() - soured),
            (1, 1, 1),
            "{reach:?}: premise: the sequence admitted, its connect ran once, and the admission's capture \
             unwound as it dropped"
        );
        assert_eq!(ran.exit, Exit::Rerun(Rerun::Unwound), "{reach:?}");
        assert_eq!(
            ran.open,
            Opening::Refused(Cause::Exit(Exit::Rerun(Rerun::Unwound))),
            "{reach:?}: the refused open's cause is the exit under both unwinds"
        );
        assert_eq!(
            ran.custody,
            Some("unwound"),
            "{reach:?}: one stop, with the custody of an unwind and the transport"
        );
    }
}

#[test]
fn refused_periods_end_an_incarnation_unwound_where_the_admission_s_drop_unwinds() {
    let (store, mut local) = fresh_at(instance());
    let (before, device) = (shard_now(&store), media(MEDIA));
    let handed = (Handed::Single(instance()), true);
    let ran = incarnation((&store, &device), &mut local, handed, Drive::Unwindowed);
    assert_eq!(ran.exit, Exit::Rerun(Rerun::Unwound));
    let refused = Exit::Fault(super::UNWINDOWED.to_owned());
    assert_eq!(ran.open, Opening::Refused(Cause::Exit(refused)));
    assert_eq!((ran.connects, ran.admits), (0, 0));
    assert_eq!(ran.recovery, RecoveryStatus::NO_ATTEMPT);
    assert!(ran.requests.is_empty(), "{:?}", ran.requests);
    assert_eq!((shard_now(&store), local.persists), (before, 0));
}

#[test]
fn a_retired_role_keeps_its_exit_beside_a_device_the_build_attaches_no_kind_of() {
    let (store, mut local) = retired();
    let (before, device) = (shard_now(&store), media(MEDIA));
    let handed = (Handed::SingleUnsupplied(instance()), false);
    let ran = incarnation((&store, &device), &mut local, handed, Drive::Stops);
    assert_eq!(ran.exit, Exit::Retired, "{:?}", ran.open);
    parked_in_silence(&ran, "a retired role");
    assert_eq!(ran.open, Opening::Refused(Cause::Exit(Exit::Retired)));
    assert_eq!((ran.connects, ran.admits), (0, 0));
    assert_eq!((shard_now(&store), local.persists), (before, 0));
}

struct Stood {
    exit: Exit,
    cause: Option<Cause>,
    unconnected: bool,
    calls: (u32, u32),
    requests: usize,
}

fn standby_alone<C: Connect<SimDisk>>(
    parts: Option<bool>,
    connector: impl FnOnce(SimDisk, Pair, Rc<Cell<u32>>) -> C,
) -> Stood {
    let (store, local) = standing_by();
    let fixed = inputs();
    let (disk, _control) = sim_attached(config_for(7), media(MEDIA), facts(BUFFER));
    let (connects, admits) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let own = role_pair(Role::Unnamed, &store);
    let connect = connector(disk, own, Rc::clone(&connects));
    let single = parts.map(|sours| {
        let (admitted_at, mut admit) = (Rc::clone(&admits), admitted());
        let capture = sours.then(|| Sours);
        Single {
            mapped: mapped(Reach::Shared),
            admit: Box::new(move |reach| {
                let _held = &capture;
                admitted_at.set(admitted_at.get() + 1);
                admit(reach)
            }),
        }
    });
    let arena = arena_with(16, 9);
    let recorder = Recorder::new(&store);
    let mut client = Client::open(recorder.clone(), MemLog::default()).expect("a client");
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let (link, stop) = (Link::default(), AtomicBool::new(false));
    let unbound = |_| None;
    let waiting = Waiting {
        stop: &stop,
        period: |_: u64| -> bool { panic!("a refused branch waits for no period") },
        now: || -> u64 { panic!("a refused branch reads no witness clock") },
        window_us: 0,
        persist: |_| panic!("a refused branch persists nothing"),
        attached: &mut || panic!("a refused branch asks for no device reading"),
    };
    let device = Device {
        connect,
        arena: &arena,
        clock: &ZeroClock,
        single,
    };
    let stood = standby(
        (
            &HostGate::qualified(),
            &StandbyGate::qualified(),
            &Source::INITIAL,
        ),
        (&link, run(2), &mut crate::host::Settling::new(false)),
        (&fixed, &unbound, &mut |_, _, _, _| Ok(())),
        (&mut client, &mut fresh_tests::plane(), &local),
        device,
        Box::new(ZeroClock),
        &mut status,
        waiting,
    );
    assert_eq!(status, RecoveryStatus::NO_ATTEMPT);
    let ended: Box<crate::host::recover::Ended<'_, SimDisk>> = match stood {
        Err(ended) => ended,
        Ok(_) => panic!("a refused branch takes no tenure"),
    };
    Stood {
        exit: ended.exit.clone(),
        cause: ended.cause.clone(),
        unconnected: matches!(ended.device, Release::Unconnected),
        calls: (connects.get(), admits.get()),
        requests: recorder.take().len(),
    }
}

#[test]
fn a_standby_branch_handed_single_reach_parts_faults_ahead_of_its_fencer_and_of_its_wait() {
    let rows = [
        (
            standby_alone(Some(false), bare),
            false,
            "the device's parts",
        ),
        (
            standby_alone(None, admitting),
            false,
            "a connector that takes an admission",
        ),
        (
            standby_alone(Some(true), bare),
            true,
            "parts whose admission unwinds as it drops",
        ),
    ];
    for (stood, sours, arm) in rows {
        let fault = match (&stood.exit, &stood.cause) {
            (exit, None) if !sours => exit,
            (Exit::Rerun(Rerun::Unwound), Some(Cause::Exit(fault))) if sours => fault,
            end => panic!("{arm}: {end:?}"),
        };
        let unserved = Exit::Fault(super::super::UNSERVED.to_owned());
        assert_eq!(fault, &unserved, "{arm}");
        assert!(stood.unconnected, "{arm}");
        assert_eq!(stood.calls, (0, 0), "{arm}: no closure ran");
        assert_eq!(stood.requests, 0, "{arm}: no store request");
    }
}

#[test]
fn an_owner_beside_a_failed_volume_still_answers_so_the_volume_s_error_alone_is_no_evidence() {
    let (store, device, _) = warm_single(attached());
    let mut local = holding();
    let handed = (Handed::Single(attached()), false);
    let gets = Drive::Fails(&[2, 3, 1]);
    let ran = incarnation((&store, &device), &mut local, handed, gets);
    assert_eq!(
        ran.fetched[..2],
        [
            (Fetched::Complete, content(2, 0xee)),
            (Fetched::Missing, Vec::new()),
        ],
        "object 2 was read ahead of the error, and the index alone answers for object 3"
    );
    assert_eq!(ran.exit, Exit::Stopped, "the stop ends the tenure");
    assert_eq!(ran.custody, Some("driver"));
    let failed = Fetched::Failed(crate::net::Status::DeviceError);
    assert_eq!(ran.fetched[2], (failed, Vec::new()));
    assert!(ran.failed_reads > 0, "premise: the device failed a read");
    let status = ran.served.expect("the serving owner's status");
    assert_eq!((status.phase, status.ended), (Phase::Serving, None));
    // The host's agent seals the entry with the status's phase and end.
    let entry = VolumeEntry {
        phase: Some(status.phase),
        ended: status.ended,
        ..status.entry.expect("the serving owner's entry")
    };
    assert_eq!(
        entry.serving,
        Some(crate::failover::serving::State::Serving)
    );
    let record = shard_now(&store);
    let served_at = ActivatedEpoch::new(2 * record.attempts).unwrap();
    assert_eq!(entry.tenure, Some((record.generation, served_at)));
    assert!(
        evidence_beside_a_failed_volume(&record, entry).is_none(),
        "the volume's whole run in error beside the owner that answered"
    );
}

fn device_parked(outcome: MetadataOutcome, tenure: Target) -> Status {
    let holder = *inputs().holder();
    let metadata = match outcome {
        MetadataOutcome::OtherDevice => Metadata::OtherDevice,
        MetadataOutcome::BlankDevice => Metadata::BlankDevice,
        other => panic!("no parked outcome of a device: {other:?}"),
    };
    let epoch = ActivatedEpoch::new(2 * tenure.attempts).expect("an activated epoch");
    let entry = VolumeEntry {
        role: Some(RecordedRole::Owner),
        tenure: Some((tenure.generation, epoch)),
        metadata: Some(metadata),
        phase: Some(Phase::Parked),
        ended: Some(Ended::Refused),
        ..VolumeEntry::unobserved(holder.volume, shard())
    };
    Status {
        target: Some(tenure),
        entry: Some(entry),
        ended: Some(Ended::Refused),
        ..Status::idle(shard(), holder.volume, run(2), Phase::Parked)
    }
}

fn parks_on_the_device(
    (store, device): (&Shared, &Media),
    local: &mut Locals,
    outcome: MetadataOutcome,
    arm: &str,
) {
    let (before, untouched) = (shard_now(store), device.borrow().clone());
    let handed = (Handed::Single(before.reach), false);
    let ran = incarnation((store, device), local, handed, Drive::LongPark);
    let after = shard_now(store);
    let tenure = Target::of(&after);
    assert_eq!(after.attempts, before.attempts + 1, "{arm}: one attempt");
    let refusal = Refusal::Device { outcome, tenure };
    assert_eq!(ran.exit, Exit::Refused(refusal), "{arm}");
    assert_eq!(ran.left, Some(Exit::Stopped), "{arm}: the stop ends it");
    assert_eq!(
        (ran.connects, ran.custody, ran.told_ahead),
        (1, Some("driver"), false),
        "{arm}: the park holds no device, and its entry stands behind the release"
    );
    assert_eq!(ran.writes, 0, "{arm}: no write to the device");
    assert!(*device.borrow() == untouched, "{arm}: the device's bytes");
    let parked = device_parked(outcome, tenure);
    assert_eq!(
        ran.took,
        vec![vec![parked]; LONG_PARK],
        "{arm}: each status period takes the entry"
    );
    let entry = parked.entry.expect("the status's entry");
    assert_eq!(
        ran.reported,
        vec![vec![entry]; LONG_PARK],
        "{arm}: each report"
    );
    assert_eq!(ran.healthy, [true; LONG_PARK], "{arm}: the host's health");
    let row = ("device-refused".to_owned(), ("ticket", 1));
    assert_eq!(
        ran.fired,
        BTreeMap::from([row]),
        "{arm}: the alarm rows over the park's reports"
    );
    let evidence = evidence_of_an_entry(&after, ran.reported[0][0]).expect(arm);
    let decision = single_reach(&after, &evidence);
    let next = after.generation.get() + 1;
    assert!(
        matches!(decision, Decision::Provision(request) if request.generation.get() == next),
        "{arm}: the reported entry proves the tenure lost: {decision:?}"
    );
}

#[test]
fn an_owner_over_another_or_a_blank_device_parks_at_one_attempt_and_the_recorded_device_opens_warm()
{
    for reach in [instance(), attached()] {
        let (elsewhere, other) = (fresh_at(reach), media(MEDIA));
        let (other_store, mut other_local) = elsewhere;
        let handed = (Handed::Single(reach), false);
        let enrolled = incarnation(
            (&other_store, &other),
            &mut other_local,
            handed,
            Drive::Stops,
        );
        assert_eq!(enrolled.exit, Exit::Stopped, "{reach:?}: premise");
        let (store, device, _) = warm_single(reach);
        let mut local = holding();
        for (refused, outcome) in [
            (&media(MEDIA), MetadataOutcome::BlankDevice),
            (&other, MetadataOutcome::OtherDevice),
        ] {
            let arm = format!("{reach:?}: {outcome:?} under a committed label");
            parks_on_the_device((&store, refused), &mut local, outcome, &arm);
        }
        let parked = shard_now(&store);
        let gets = Drive::Gets(&[2]);
        let ran = incarnation((&store, &device), &mut local, handed, gets);
        let served_at = 2 * (u64::from(parked.attempts) + 1);
        assert!(
            matches!(&ran.open, Opening::Warm(_, a) if u64::from(a.get()) == served_at),
            "{reach:?}: {:?}",
            ran.open
        );
        assert_eq!(ran.fetched, [(Fetched::Complete, content(2, 0xee))]);
        assert_eq!(
            (ran.exit, ran.custody),
            (Exit::Stopped, Some("driver")),
            "{reach:?}"
        );

        let (unlabeled, mut first) = fresh_at(reach);
        let arm = format!("{reach:?}: another device under no label");
        parks_on_the_device(
            (&unlabeled, &other),
            &mut first,
            MetadataOutcome::OtherDevice,
            &arm,
        );
    }
}

/// The incarnation's end carries the volume's counters from the owner's shutdown: the root that a fresh tenure wrote is
/// counted and each metadata command that it sent has ended. An end that carried none, or a fresh count, says nothing
/// of the tenure. An incarnation that never served carries none.
#[test]
fn an_incarnation_s_end_carries_the_counters_that_its_owner_s_shutdown_read() {
    let (store, mut local) = fresh_at(attached());
    let device = media(MEDIA);
    let handed = (Handed::Single(attached()), false);
    let served = incarnation((&store, &device), &mut local, handed, Drive::Stops);
    assert_eq!(served.exit, Exit::Stopped, "{:?}", served.open);
    let (counted, _) = served.counted.expect("the owner shut down");
    assert!(counted.metadata_done > 0, "{counted:?}");
    let ended = counted.metadata_done + counted.metadata_failed;
    assert_eq!(counted.metadata_submitted, ended, "{counted:?}");
    let refused = incarnation((&store, &device), &mut local, handed, Drive::Unvetted);
    assert_eq!(refused.counted, None, "{:?}", refused.open);
}

/// A stop on the turn behind a pass's start cuts the pass off, and the incarnation's end says so. The next tenure stops
/// behind its first Publish, and its end names that pass published at the record's cut. An end that carried the
/// published passes alone gives the first tenure none.
#[test]
fn an_incarnation_s_end_carries_the_pass_that_its_stop_cut_off_and_the_one_that_published() {
    let (store, device, before) = warm_single(instance());
    let mut local = holding();
    let handed = (Handed::Single(instance()), false);
    let drive = Drive::Serves(&[Step::Passes]);
    let stopped = incarnation((&store, &device), &mut local, handed, drive);
    let ends = |ran: &Ran| {
        let ends = ran.passes.iter();
        ends.map(|end| (end.capture, end.published, end.began_us_ago > 0))
            .collect::<Vec<_>>()
    };
    assert_eq!(ends(&stopped), [(1, Err(Unpublished::Stopped), true)]);
    assert!(stopped.passes[0].log.is_some(), "{:?}", stopped.passes);
    assert_eq!(shard_now(&store).checkpoint, before.checkpoint);
    let drive = Drive::Serves(&[Step::Captures]);
    let named = incarnation((&store, &device), &mut local, handed, drive);
    assert_eq!(ends(&named), [(1, Ok(()), true)]);
    assert_eq!(named.passes[0].cut, shard_now(&store).cut);
}
