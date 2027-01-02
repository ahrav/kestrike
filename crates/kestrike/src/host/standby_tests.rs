use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::fencer::{Fencer, Release};
use super::fencer_tests::{
    commands, connected, host as driver_of, shared_table, stop as stop_table,
};
use super::incarnation::UNVETTED;
use super::plan::Plan;
use super::plan::tests::{configured, cpus};
use super::recover::{Role, Signals, stand_by};
use super::recover_reach_tests::mapped;
use super::recover_tests::{UnwindsAfterSubmit, own_holds, reads_of, two_reads};
use super::wait_tests::keyed;
use super::{Exit, HostGate, Inputs, Rerun, role};
use crate::failover::admission::AdmissionError;
use crate::failover::assignment_tests::record as local_record;
use crate::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use crate::failover::detect::host::Revalidated;
use crate::failover::fresh::tests::registrant;
use crate::failover::fresh::tests::store as store_with_spare;
use crate::failover::identity::Key as ReservationKey;
use crate::failover::reconcile::{Binding, Reconciler, StandbyGate};
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    ERA, Host, Reach, ShardRecord, StatedLimits, VolumeId, VolumeRecord,
};
use crate::failover::report::{Phase, Recovery, RecoveryCheck, RecoveryNext};
use crate::failover::restart;
use crate::failover::restart::tests::{host as owner_host, own, shard_now, store, volume_id};
use crate::failover::retire::Target;
use crate::failover::takeover::tests::{
    a_holds_c_registered, attach_b, b_host, bound_record, c_host, c_pair, card_after_cas, d_host,
    designate, end_of, fence_among, fence_owner, fence_page_zero, holder_of, holder_on,
    instance_of, mark_of, marked, rewrite, rewrite_volume, shard_record, stored_b, stored_c,
    successor_record, taken, takeover_of, volume_now, with_c, with_c_and_b,
};
use crate::failover::takeover::{Check, Next};
use crate::host::cause::Cause;
use crate::host::link::tests::run;
use crate::host::time_namespace::{PROC_TIME_INIT_INO, Refused, Source};
use crate::storage::gate_fixture::Ticking;
use crate::storage::gate_fixture::{Control, ZeroClock, arena_with, bounds_of, limits};
use crate::storage::store::sim::{Arm, MemLog, Recorder, Shared};
use crate::storage::store::{Client, Key};
use crate::storage::store_tests::{client, shard};
use crate::storage::{Dropped, ServingClock};

/// A planted fault of the wait's publications, which a control runs a witness under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Plant {
    /// The wait publishes no status.
    Silent,
    /// The wait publishes each role read's status once and never again within a view period.
    Unrepeated,
}

thread_local! {
    static PLANT: Cell<Option<Plant>> = const { Cell::new(None) };
}

/// The plant set on this thread.
pub(super) fn plant() -> Option<Plant> {
    PLANT.with(Cell::get)
}

/// Runs `body` with `plant` set on this thread.
fn planted<R>(plant: Plant, body: impl FnOnce() -> R) -> R {
    PLANT.with(|cell| cell.set(Some(plant)));
    let result = body();
    PLANT.with(|cell| cell.set(None));
    result
}

/// D's local record, the record of a fresh host the reconciler attached: its key is the key of the attach entry
/// [`record_d`] appends to [`with_c`] (KEY-PER-ATTACH).
pub(super) fn d_record() -> LocalRecord {
    let key = crate::failover::records::attachment_key(with_c().next).unwrap();
    successor_record(d_host(), key.encode(), 0x5d)
}

/// The persist of the unnamed arm, which receives D's attach key and returns D's record under it.
fn persist_d(key: ReservationKey) -> Result<LocalRecord, AdmissionError> {
    assert_eq!(key, d_record().pair().key, "the key of D's live attach");
    Ok(d_record())
}

/// The witness of a nomination of the stored record's `(g, owner, E)`, valid until 1,000.
fn witness_of(store: &Shared) -> Revalidated {
    Revalidated {
        shard: shard(),
        target: Target::of(&shard_now(store)),
        until_us: 1_000,
    }
}

/// What one run of `stand_by` did.
struct Stood {
    exit: Option<Exit>,
    /// The next step a status reads for the class of the takeover refusal the exit carries.
    class: Option<super::recover_tests::Class>,
    /// The target of the tenure the run returned.
    tenure: Option<Target>,
    /// The typed cause the run's end carries.
    cause: Option<super::cause::Cause>,
    /// What the fencer released: `driver`, `outstanding`, `unconnected` or `refused`.
    device: &'static str,
    periods: u32,
    /// Every store request, as `(write, key)`.
    calls: Vec<(bool, Key)>,
    /// The store requests issued when each view period began.
    marks: Vec<usize>,
    /// The store requests issued when each `persist` call ran.
    persists: Vec<usize>,
    vets: Vec<usize>,
    /// `asked` records the view period each time `attached` checks whether the host sees its volume's device.
    asked: Vec<u32>,
    /// The writes of the shard record the store denied.
    denied: u32,
    listings: Vec<usize>,
    /// The part the volume's recovery status reads [`AGE_US`] after the run's last clock reading. Each run starts
    /// from the status its [`Standby::found`] names.
    recovery: crate::failover::report::Recovery,
    /// The reads of the host-local record.
    locals: u32,
    /// The volume's recovery status as the run left it.
    status: crate::failover::report::RecoveryStatus,
}

/// The time past a run's last clock reading at which the run reads the volume's recovery part.
const AGE_US: u64 = 5;

impl Stood {
    /// The store requests of view period `period`, counted from 1.
    fn period(&self, period: usize) -> &[(bool, Key)] {
        let end = self.marks.get(period).copied().unwrap_or(self.calls.len());
        &self.calls[self.marks[period - 1]..end]
    }

    fn took(self) -> Took {
        let part = &self.recovery;
        Took {
            exit: self.exit,
            tenure: self.tenure,
            class: self.class,
            cause: self.cause,
            device: self.device,
            writes: writes(&self.calls),
            recovery: (part.kind, part.outcome, part.check, part.next),
        }
    }
}

/// One view period's script: its number, the stop flag, and the nomination to deliver in it.
type Script<'s> = &'s mut dyn FnMut(u32, &AtomicBool) -> Option<Revalidated>;

/// The host one `stand_by` run holds: its own local record, which the takeover reads and whose pair its driver
/// connects as, the reservation table, the clock nominations are read against, and a host the instance lookup
/// leaves unresolved.
struct Standby<'t> {
    host: Host,
    /// The volume the host is attached to.
    volume: VolumeId,
    local: LocalRecord,
    registry: &'t Control,
    now: &'t Cell<u64>,
    unresolved: Option<Host>,
    /// While set, the client's watermark log fails to record a raise.
    log_fails: Rc<Cell<bool>>,
    /// The fencer's clock; a ticking clock when `None`.
    clock: Option<&'t dyn ServingClock>,
    /// The fencer's state when the arm takes the fencer.
    fencer: Held,
    /// The link whose status cell the wait publishes to; a link of the run's own when `None`.
    link: Option<&'t super::Link>,
    /// The calls of the period signal that return before each view period passed, each after it advances `now` by
    /// the bound it was given.
    slices: u32,
    /// Runs at each call of the period signal with the bound it was given.
    on_wait: Option<&'t dyn Fn(u64)>,
    /// The detector window the wait is told; two status periods unless a case sets it.
    window_us: u64,
    /// A witness the detector sends behind one the arm took: after each call of the source that takes a witness,
    /// the source holds what this returns.
    behind: Option<&'t dyn Fn() -> Option<Revalidated>>,
    sends: Option<&'t dyn Fn(u64) -> Option<Revalidated>>,
    /// The volume's recovery status as the run finds it; no attempt unless a case sets it.
    found: crate::failover::report::RecoveryStatus,
    starts: bool,
    /// Whether the host sees its volume's device in a view period ([`Composition::attached`]); true unless a case
    /// sets it.
    sees: &'t dyn Fn(u32) -> bool,
    /// While set, the store denies each write of the shard record.
    denies: Rc<Cell<bool>>,
    /// The attach error the fencer's connect returns in place of the driver.
    refused: Option<crate::storage::SpdkAttachError>,
    unready: Option<crate::storage::SpdkAttachError>,
    time: Source<'static>,
    /// Each read of the wait's clock advances `now` by `step_us` microseconds.
    step_us: u64,
    unsettled: bool,
    /// The refusal the host-local record's read returns in a view period; the record `local` where it returns
    /// `None`.
    refusal: &'t dyn Fn(u32) -> Option<restart::Local>,
    settling: Option<&'t Cell<super::Settling>>,
    /// Runs at each read of the host's local record.
    on_local: Option<&'t dyn Fn()>,
    listed: Option<&'t dyn Fn() -> Result<Vec<String>, Unlisted>>,
    vet: &'t dyn Fn(&VolumeRecord, &ShardRecord) -> Result<(), String>,
    stated: Option<StatedLimits>,
    /// The process id of the run that the wait publishes its statuses under; 7 unless a case sets it.
    pid: u32,
}

struct Asked<'t> {
    listed: Option<&'t dyn Fn() -> Result<Vec<String>, Unlisted>>,
    volume: VolumeId,
    own: InstanceId,
    issued: &'t dyn Fn() -> usize,
    asked: &'t RefCell<Vec<usize>>,
}

impl ControlPlane for Asked<'_> {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        assert_eq!(*volume, self.volume, "the listed volume");
        self.asked.borrow_mut().push((self.issued)());
        let own = || Ok(vec![self.own.as_str().to_owned()]);
        self.listed.map_or_else(own, |listed| listed())
    }
}

/// The host-local record of one `stand_by` run, read through [`Standby::refusal`] of the view period it falls in.
struct Reading<'r> {
    run: &'r Standby<'r>,
    periods: &'r Cell<u32>,
    reads: &'r Cell<u32>,
}

impl restart::LocalSource for Reading<'_> {
    fn local(&self) -> Result<LocalRecord, restart::Local> {
        self.reads.set(self.reads.get() + 1);
        if let Some(on_local) = self.run.on_local {
            on_local();
        }
        match (self.run.refusal)(self.periods.get()) {
            Some(refusal) => Err(refusal),
            None => Ok(self.run.local.clone()),
        }
    }
}

/// What a fencer holds before the arm's first view period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    /// The connect closure, before its first call.
    Nothing,
    /// The connected driver, before its first command.
    Driver,
    /// A table whose Report the device accepted and left pending.
    Report,
}

fn standby<'t>(
    host: Host,
    local: LocalRecord,
    registry: &'t Control,
    now: &'t Cell<u64>,
) -> Standby<'t> {
    Standby {
        host,
        volume: volume_id(),
        local,
        registry,
        now,
        unresolved: None,
        log_fails: Rc::default(),
        clock: None,
        fencer: Held::Nothing,
        link: None,
        slices: 0,
        on_wait: None,
        window_us: 2 * super::duties::STATUS_US,
        behind: None,
        sends: None,
        found: crate::failover::report::RecoveryStatus::NO_ATTEMPT,
        starts: false,
        sees: &|_| true,
        denies: Rc::default(),
        refused: None,
        unready: None,
        time: Source::INITIAL,
        step_us: 0,
        unsettled: false,
        refusal: &|_| None,
        settling: None,
        on_local: None,
        listed: None,
        vet: &|_, _| Ok(()),
        stated: None,
        pid: 7,
    }
}

fn c_record() -> LocalRecord {
    stored_c().0.unwrap()
}

/// `stand_by` for `run`'s host over `store`. `script` runs at each view period and returns that period's
/// nomination. `persist` answers the unnamed arm.
fn stood(
    store: &Shared,
    run: &Standby<'_>,
    script: Script<'_>,
    persist: &dyn Fn(ReservationKey) -> Result<LocalRecord, AdmissionError>,
) -> Stood {
    let recorder = Recorder::new(store);
    let calls = RefCell::new(Vec::new());
    // The requests issued so far: those recorded before this call and those the recorder holds.
    let issued = || {
        calls.borrow_mut().extend(keyed(&recorder));
        calls.borrow().len()
    };
    let log = MemLog::default();
    let log_fails = log.fail.clone();
    let denied = Rc::new(Cell::new(0));
    let denying = Denying {
        inner: recorder.clone(),
        denies: Rc::clone(&run.denies),
        denied: Rc::clone(&denied),
    };
    let mut traced = Client::open(denying, log).unwrap();
    let arena = arena_with(16, 9);
    let ticking = Ticking::default();
    let pair = run.local.pair();
    let (disk, control) = driver_of(run.registry, pair, 2);
    let reserved = crate::storage::Disk::reservation_limits(&disk).unwrap_or_else(limits);
    let (attaches, refused) = (connected(disk, pair), run.refused.clone());
    let unready = run.unready.clone();
    let connect = move || match (refused, unready) {
        (Some(error), _) => Err(crate::storage::device::connect::ConnectError::Attach(error)),
        (None, Some(error)) => attaches().and_then(|(disk, _)| {
            let install = crate::storage::device::connect::Unready::Install(error);
            let disk = Box::new(disk);
            Err(crate::storage::device::connect::ConnectError::Unready(
                disk, install,
            ))
        }),
        (None, None) => attaches(),
    };
    let clock = run.clock.unwrap_or(&ticking);
    assert!(
        run.refused.is_none() || run.fencer == Held::Nothing,
        "a connect that refuses leaves no driver for the fencer to hold ahead of the wait"
    );
    let mut fencer = Fencer::new(&HostGate::qualified(), connect, reserved, &arena, clock);
    if run.fencer != Held::Nothing {
        restart::Device::start(&mut fencer).unwrap();
    }
    if run.fencer == Held::Report {
        restart::Device::ready(&mut fencer).unwrap();
        assert!(restart::Device::report(&mut fencer).is_err());
    }
    let stop = AtomicBool::new(false);
    let (periods, locals) = (Cell::new(0), Cell::new(0));
    let pending = Cell::new(None);
    let persists = RefCell::new(Vec::new());
    let vets = RefCell::new(Vec::new());
    let marks = RefCell::new(Vec::new());
    let listings = RefCell::new(Vec::new());
    let mut plane = Asked {
        listed: run.listed,
        volume: run.volume,
        own: instance_of(run.host),
        issued: &issued,
        asked: &listings,
    };
    let holder = holder_on(run.volume, run.host, instance_of(run.host));
    let own_link = super::Link::default();
    let link = run.link.unwrap_or(&own_link);
    let slice = Cell::new(0);
    let mut attempts = run.found;
    let recorded = store.0.borrow().current(&Key::Volume(run.volume)).cloned();
    let recorded = recorded.and_then(|item| {
        use crate::failover::records::{Record, VolumeRecord};
        VolumeRecord::decode(&item.value).ok()?.enrolled(run.host)
    });
    if let Some(pair) = recorded.filter(|_| !run.starts) {
        attempts.settle(pair, crate::failover::report::Barrier::Settled);
    }
    let asked = RefCell::new(Vec::new());
    let mut attached = || {
        asked.borrow_mut().push(periods.get());
        (run.sees)(periods.get())
    };
    let inputs = Inputs::new(shard(), holder, bounds_of(limits()), limits(), 4).unwrap();
    let inputs = run.stated.map_or(inputs, |limits| inputs.stating(limits));
    let mut settling = run
        .settling
        .map_or(super::Settling::new(run.unsettled), Cell::get);
    let recovery = stand_by(
        (&HostGate::qualified(), &StandbyGate::qualified(), &run.time),
        (
            &inputs,
            &|peer| (Some(peer) != run.unresolved).then(|| instance_of(peer)),
            &mut |_, _, volume, record| {
                vets.borrow_mut().push(issued());
                (run.vet)(volume, record)
            },
        ),
        (&mut traced, &mut plane),
        &Reading {
            run,
            periods: &periods,
            reads: &locals,
        },
        (
            |key| {
                persists.borrow_mut().push(issued());
                persist(key)
            },
            &mut attached,
        ),
        fencer,
        Box::new(ZeroClock),
        Signals {
            settling: &mut settling,
            stop: &stop,
            period: |bound| {
                if let Some(on_wait) = run.on_wait {
                    on_wait(bound);
                }
                let sliced = slice.get();
                if sliced == 0 {
                    periods.set(periods.get() + 1);
                    assert!(periods.get() < 100, "the wait never ended");
                    marks.borrow_mut().push(issued());
                    // The slot keeps an unread witness; a send replaces it.
                    if let Some(witness) = script(periods.get(), &stop) {
                        pending.set(Some(witness));
                    }
                    log_fails.set(run.log_fails.get());
                }
                let passed = sliced == run.slices;
                slice.set(if passed { 0 } else { sliced + 1 });
                if !passed {
                    run.now.set(run.now.get() + bound);
                }
                passed
            },
            nominations: || {
                let sent = || run.sends.and_then(|sends| sends(run.now.get()));
                let taken = pending.take().or_else(sent);
                if let (Some(_), Some(behind)) = (taken, run.behind) {
                    pending.set(behind());
                }
                taken
            },
            now: || {
                let at = run.now.get();
                run.now.set(at + run.step_us);
                at
            },
            status: &link.status,
            run: crate::host::link::tests::run(run.pid),
            window_us: run.window_us,
            recovery: &mut attempts,
        },
    );
    if let Some(kept) = run.settling {
        kept.set(settling);
    }
    let (exit, tenure, device, class, cause) = match recovery {
        Ok(tenure) => (
            None,
            Some(tenure.authority.session().target()),
            "driver",
            None,
            None,
        ),
        Err(ended) => (
            Some(ended.exit),
            None,
            match ended.device {
                Release::Unconnected => "unconnected",
                Release::Refused => "refused",
                Release::Driver(_) => "driver",
                Release::Outstanding(table) => {
                    stop_table(table, &control);
                    "outstanding"
                }
            },
            super::recover_tests::class_of(ended.refusal),
            ended.cause,
        ),
    };
    // Only a takeover refusal that ends the incarnation carries a class; every other exit of the wait carries none.
    let refused = matches!(cause, Some(super::cause::Cause::Takeover(_)));
    if exit != Some(Exit::Rerun(Rerun::Takeover)) && !refused {
        assert_eq!(class, None, "{exit:?} carries no refusal class");
    }
    Stood {
        exit,
        class,
        tenure,
        cause,
        device,
        periods: periods.get(),
        calls: {
            issued();
            calls.into_inner()
        },
        marks: marks.into_inner(),
        persists: persists.into_inner(),
        vets: vets.into_inner(),
        asked: asked.into_inner(),
        denied: denied.get(),
        listings: listings.into_inner(),
        recovery: attempts.recovery(run.now.get() + AGE_US),
        locals: locals.get(),
        status: attempts,
    }
}

/// A fault fixture: clears coverage page 0's fence by a raw exact-version write, which no record writer admits, so
/// the enrollment precondition refuses `Tenure` in a period and holds in a later one.
fn unfence_page_zero(store: &Shared) {
    use crate::failover::records::{CoveragePage, Record};
    use crate::storage::store::{Outcome, Store, Write};
    let key = Key::Page(shard(), 0);
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let page = CoveragePage {
        fence: 0,
        ..CoveragePage::decode(&item.value).unwrap()
    };
    let write = Write::Exact {
        expect: item.version,
        value: page.encode(),
    };
    let mut raw = store.clone();
    assert!(matches!(
        Store::write(&mut raw, &key, &write),
        Outcome::Committed(_)
    ));
}

/// Records D's attach as a writer before BIND-AT-ATTACH did: an attach entry at `next` that binds no instance, in a
/// format-2 record, by an exact-version replace the successor check admits, so the judges admit D's live attach
/// only through a peer binding.
fn record_d_unbound(store: &Shared) {
    use crate::failover::records::{EventKind, VolumeRecord};
    let mut client = client(store);
    let read = client
        .read::<VolumeRecord>(Key::Volume(volume_id()))
        .unwrap();
    let mut next = read.value().clone();
    next.push(EventKind::Attach, d_host(), ERA).unwrap();
    client.replace(&read, next).unwrap();
}

fn no_persist(_: ReservationKey) -> Result<LocalRecord, AdmissionError> {
    panic!("the standby arm persists nothing")
}

fn writes(calls: &[(bool, Key)]) -> Vec<Key> {
    (calls.iter().filter(|(write, _)| *write))
        .map(|(_, key)| *key)
        .collect()
}

/// The two requests of a takeover's step 1: the shard read, which the compare-and-swap conditions on, then the
/// volume read. The role read takes the same two records in the other order.
fn step_one_reads() -> Vec<(bool, Key)> {
    vec![
        (false, Key::Shard(shard())),
        (false, Key::Volume(volume_id())),
    ]
}

fn standby_role(store: &Shared) -> Role {
    Role::Standby {
        target: Target::of(&shard_now(store)),
    }
}

/// NAMED-STANDBY: C waits one period with one role read. A witness of a stale target then starts a takeover that
/// refuses at step 1 and returns to the wait. A witness for C's shard and target arrives in a period whose role
/// read fails, stays pending, and starts one takeover through the fencer in the next period: Report, Register is
/// skipped for a registered pair, the lineage preempt and Report. The record then names C owner at `E + 1` with no
/// standby, and the arm returns the tenure and the driver.
#[test]
fn a_takeover_refused_unfenced_retries_at_the_role_read_that_finds_the_mark_with_no_new_witness() {
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let witness = witness_of(&store);
    let fenced = store.clone();
    let now = Cell::new(999);
    let stood = stood(
        &store,
        &standby(c_host(), c_record(), &registry, &now),
        &mut |period, stop| match period {
            2 => Some(witness),
            3 => {
                assert_eq!(
                    shard_now(&fenced),
                    shard_record(),
                    "the refused takeover wrote nothing"
                );
                fence_owner(&fenced);
                None
            }
            8 => {
                stop.store(true, Ordering::Release);
                None
            }
            _ => None,
        },
        &no_persist,
    );
    assert_eq!(
        stood.exit, None,
        "the retry at the mark ends the wait in a tenure"
    );
    assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
    assert_eq!(stood.tenure, Some(Target::of(&shard_now(&store))));
}

#[test]
fn a_standby_started_again_inside_the_fence_takes_over_at_its_first_role_read_of_the_mark() {
    for (marked_at, late) in [(1, false), (3, false), (3, true)] {
        let store = store(shard_record(), with_c());
        let registry = own_holds();
        let witness = witness_of(&store);
        let older = Revalidated {
            target: Target {
                attempts: witness.target.attempts - 1,
                ..witness.target
            },
            ..witness
        };
        let now = Cell::new(999);
        let ends = |period, stop: &AtomicBool| {
            if period == 3 {
                end_of(&store, shard());
                stop.store(true, Ordering::Release);
            }
            (period == 2).then_some(witness)
        };
        let waiting = standby(c_host(), c_record(), &registry, &now);
        let first = stood(&store, &waiting, &mut { ends }, &no_persist);
        assert_eq!(first.exit, Some(Exit::Stopped));
        assert_eq!(first.recovery.attempts, Some(1));
        let marks = |period, stop: &AtomicBool| {
            if period == marked_at {
                mark_of(&store, shard());
            }
            stop.store(period == marked_at + 2, Ordering::Release);
            (late && period == marked_at).then_some(older)
        };
        let started = Standby {
            starts: true,
            ..standby(c_host(), c_record(), &registry, &now)
        };
        let again = stood(&store, &started, &mut { marks }, &no_persist);
        assert_eq!(again.exit, None, "mark in period {marked_at}");
        assert_eq!(again.periods, marked_at);
        let first = marked_at as usize;
        for period in 1..first {
            let reads = match period {
                1 => [two_reads().as_slice(), &write_back()].concat(),
                _ => two_reads().to_vec(),
            };
            assert_eq!(again.period(period), reads, "period {period}");
        }
        let first_reads = [two_reads(), step_one_reads()].concat();
        assert!(again.period(first).starts_with(&first_reads));
        assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
        assert_eq!(again.tenure, Some(Target::of(&shard_now(&store))));
        assert_eq!(commands(&registry), ["report", "lineage", "report"]);
    }
}

#[test]
fn a_takeover_at_the_mark_whose_owner_leaves_the_record_ahead_of_its_write_commits_nothing() {
    let store = store(shard_record(), marked(with_c()));
    let registry = own_holds();
    let now = Cell::new(999);
    let next = ShardRecord {
        owner: b_host(),
        attempts: shard_record().attempts + 1,
        ..shard_record()
    };
    let reads = Cell::new(0_u32);
    let moves = || {
        reads.set(reads.get() + 1);
        if reads.get() == 2 {
            rewrite(&store, |_| next);
        }
    };
    let stood = stood(
        &store,
        &Standby {
            on_local: Some(&moves),
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, stop| {
            stop.store(period == 4, Ordering::Release);
            None
        },
        &no_persist,
    );
    assert_eq!(stood.recovery.attempts, Some(1), "one takeover at the mark");
    assert_eq!(stood.recovery.check, Some(RecoveryCheck::TakeOver));
    assert_eq!(writes(&stood.calls), [Key::Shard(shard())]);
    assert_eq!((stood.exit, stood.tenure), (Some(Exit::Stopped), None));
    assert_eq!(shard_now(&store), next);
    assert!(commands(&registry).is_empty());
}

#[test]
fn a_raise_ahead_of_the_write_at_the_mark_refuses_it_and_the_next_role_read_takes_the_present_attempt()
 {
    let store = store(shard_record(), marked(with_c()));
    let registry = own_holds();
    let now = Cell::new(999);
    let raised = ShardRecord {
        attempts: shard_record().attempts + 1,
        ..shard_record()
    };
    let armed = Cell::new(true);
    let raises = || {
        if armed.replace(false) {
            rewrite(&store, |_| raised);
        }
    };
    let stood = stood(
        &store,
        &Standby {
            on_local: Some(&raises),
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, stop| {
            if period == 2 {
                assert_eq!(shard_now(&store), raised, "the first write commits nothing");
                assert!(commands(&registry).is_empty());
            }
            stop.store(period == 4, Ordering::Release);
            None
        },
        &no_persist,
    );
    assert_eq!((stood.exit, stood.periods), (None, 2));
    assert_eq!(stood.recovery.attempts, Some(2));
    assert_eq!(shard_now(&store), taken(&raised, c_host()));
    assert_eq!(stood.tenure, Some(Target::of(&shard_now(&store))));
}

#[test]
fn a_mark_starts_no_takeover_of_an_unenrolled_or_unnamed_host_or_behind_another_owner() {
    let named = |standby| ShardRecord {
        standby,
        ..shard_record()
    };
    let behind = ShardRecord {
        owner: b_host(),
        ..shard_record()
    };
    let both = with_c_and_b();
    let (spare, _) = shard_record().spare.expect("the fixture names a spare");
    let elsewhere = ShardRecord {
        active: spare,
        spare: None,
        checkpoint: None,
        cut: 0,
        ancestry: Default::default(),
        ..shard_record()
    };
    let generation = elsewhere.generation.get() + 1;
    let flipped = ShardRecord {
        generation: crate::net::ownership::ShardGeneration::new(generation).unwrap(),
        ..elsewhere
    };
    let rows = [
        (
            "no enrolled pair",
            named(Some(d_host())),
            with_c(),
            d_host(),
        ),
        ("no standby", named(None), with_c(), c_host()),
        (
            "another standby",
            named(Some(b_host())),
            both.clone(),
            c_host(),
        ),
        ("a mark of an earlier owner", behind, both, c_host()),
        ("a mark on another volume", elsewhere, with_c(), c_host()),
        (
            "a mark of the generation before",
            flipped,
            with_c(),
            c_host(),
        ),
    ];
    for (row, record, volume, host) in rows {
        let store = store(record, marked(volume));
        let local = if host == d_host() {
            record_d_unbound(&store);
            d_record()
        } else {
            c_record()
        };
        let registry = own_holds();
        let now = Cell::new(999);
        let stood = stood(
            &store,
            &standby(host, local, &registry, &now),
            &mut |period, stop| {
                stop.store(period == 4, Ordering::Release);
                None
            },
            &persist_d,
        );
        assert_eq!(stood.exit, Some(Exit::Stopped), "{row}");
        assert_eq!(stood.recovery.attempts, Some(0), "{row}");
        assert_eq!(shard_now(&store), record, "{row}");
        assert_eq!(volume_now(&store).enrolled(d_host()), None, "{row}");
        assert!(commands(&registry).is_empty(), "{row}");
    }
}

#[test]
fn a_retry_at_the_mark_whose_step_one_read_fails_retries_at_the_next_role_read() {
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let witness = witness_of(&store);
    let fenced = store.clone();
    let now = Cell::new(999);
    let stood = stood(
        &store,
        &standby(c_host(), c_record(), &registry, &now),
        &mut |period, stop| match period {
            2 => Some(witness),
            3 => {
                fence_owner(&fenced);
                for arm in [Arm::Pass, Arm::Pass, Arm::Unavailable] {
                    fenced.schedule(arm);
                }
                None
            }
            10 => {
                stop.store(true, Ordering::Release);
                None
            }
            _ => None,
        },
        &no_persist,
    );
    assert_eq!(
        stood.exit, None,
        "the second retry at the mark ends the wait in a tenure"
    );
    assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
    assert_eq!(stood.tenure, Some(Target::of(&shard_now(&store))));
}

#[test]
fn a_witness_of_an_older_target_leaves_the_kept_refusal_armed_before_and_after_the_mark() {
    for before_mark in [true, false] {
        let store = store(shard_record(), with_c());
        let registry = own_holds();
        let witness = witness_of(&store);
        let older = Revalidated {
            target: Target {
                attempts: witness.target.attempts - 1,
                ..witness.target
            },
            ..witness
        };
        let fenced = store.clone();
        let now = Cell::new(999);
        let stood = stood(
            &store,
            &standby(c_host(), c_record(), &registry, &now),
            &mut |period, stop| match (period, before_mark) {
                (2, _) => Some(witness),
                (3, true) | (4, false) => Some(older),
                (4, true) | (3, false) => {
                    fence_owner(&fenced);
                    None
                }
                (9, _) => {
                    stop.store(true, Ordering::Release);
                    None
                }
                _ => None,
            },
            &no_persist,
        );
        assert_eq!(stood.exit, None, "before the mark {before_mark}");
        assert_eq!(
            stood.recovery.attempts,
            Some(2),
            "before the mark {before_mark}: the witness's refused takeover and the one at the mark"
        );
        assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
        assert_eq!(stood.tenure, Some(Target::of(&shard_now(&store))));
    }
}

#[test]
fn a_live_witness_of_a_newer_tenure_takes_over_ahead_of_the_retry_at_the_mark() {
    newer_witness_beside_the_mark(true);
    newer_witness_beside_the_mark(false);
}

fn newer_witness_beside_the_mark(refused: bool) {
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let witness = witness_of(&store);
    let newer = Revalidated {
        target: Target {
            attempts: witness.target.attempts + 1,
            ..witness.target
        },
        ..witness
    };
    let fenced = store.clone();
    let armed = Cell::new(false);
    let bump = || {
        if armed.replace(false) {
            rewrite(&fenced, |record| ShardRecord {
                attempts: record.attempts + 1,
                ..record
            });
        }
        None
    };
    let now = Cell::new(999);
    let stood = stood(
        &store,
        &Standby {
            behind: Some(&bump),
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, stop| match period {
            2 => refused.then_some(witness),
            3 => {
                fence_owner(&fenced);
                armed.set(true);
                Some(newer)
            }
            9 => {
                stop.store(true, Ordering::Release);
                None
            }
            _ => None,
        },
        &no_persist,
    );
    let bumped = ShardRecord {
        attempts: shard_record().attempts + 1,
        ..shard_record()
    };
    assert_eq!(
        stood.exit, None,
        "the newer witness ends the wait in a tenure"
    );
    assert_eq!(stood.periods, 3, "the period that sends the newer witness");
    assert_eq!(shard_now(&store), taken(&bumped, c_host()));
    assert_eq!(stood.tenure, Some(Target::of(&shard_now(&store))));
}

#[test]
fn a_standby_the_loop_fenced_no_owner_for_refuses_unfenced_with_no_write_and_no_retry() {
    use crate::failover::report::{RecoveryCheck, RecoveryOutcome};
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let witness = witness_of(&store);
    let now = Cell::new(999);
    let stood = stood(
        &store,
        &standby(c_host(), c_record(), &registry, &now),
        &mut |period, stop| match period {
            2 => Some(witness),
            8 => {
                stop.store(true, Ordering::Release);
                None
            }
            _ => None,
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert_eq!(shard_now(&store), shard_record(), "no write");
    assert!(writes(&stood.calls).is_empty(), "{:?}", stood.calls);
    assert_eq!(commands(&registry), Vec::<&str>::new(), "no device command");
    let refused = (stood.recovery.outcome, stood.recovery.check);
    assert_eq!(
        refused,
        (
            Some(RecoveryOutcome::Refused),
            Some(RecoveryCheck::Unfenced)
        )
    );
    assert_eq!(
        stood.recovery.attempts,
        Some(1),
        "no retry without the mark"
    );
}

#[test]
fn a_valid_witness_starts_one_takeover_that_ends_in_a_tenure() {
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let witness = witness_of(&store);
    let stale = Revalidated {
        target: Target {
            attempts: witness.target.attempts - 1,
            ..witness.target
        },
        ..witness
    };
    let armed = store.clone();
    let now = Cell::new(999);
    let stood = stood(
        &store,
        &standby(c_host(), c_record(), &registry, &now),
        &mut |period, _| match period {
            2 => Some(stale),
            3 => {
                fence_owner(&store);
                armed.schedule(Arm::Unavailable);
                Some(witness)
            }
            _ => None,
        },
        &no_persist,
    );
    assert_eq!(stood.exit, None);
    assert_eq!(stood.periods, 4);
    assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
    assert_eq!(stood.tenure, Some(Target::of(&shard_now(&store))));
    assert_eq!(commands(&registry), ["report", "lineage", "report"]);
    assert_eq!(stood.period(1), two_reads());
    assert_eq!(
        stood.period(2),
        [two_reads(), step_one_reads()].concat(),
        "the stale step 1"
    );
    assert_eq!(stood.period(3), &two_reads()[..1], "the failed role read");
    let cas = writes(&stood.calls);
    let shard_writes = cas.iter().filter(|key| **key == Key::Shard(shard()));
    assert_eq!(shard_writes.count(), 1, "the one CAS: {cas:?}");
    assert_eq!(
        cas[0],
        Key::Shard(shard()),
        "the CAS precedes the page fences"
    );
    assert!(stood.persists.is_empty());
}

/// A standby with no nomination, with an expired witness, with a witness for another shard and with a witness of
/// a stale target issues one role read a period and the stale takeover's own step-1 reads, no write, no Register
/// and no device command, and stays in the wait until its stop request. The witness of period 2 expires in that
/// period: the clock reads 499 before it and 500, the witness's `until_us`, from it.
#[test]
fn a_waiting_standby_issues_no_write_and_no_device_command() {
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let fresh = witness_of(&store);
    let expired = Revalidated {
        until_us: 500,
        ..fresh
    };
    let elsewhere = Revalidated {
        shard: crate::net::ownership::Shard::new(shard().get() + 1).unwrap(),
        ..fresh
    };
    let stale = Revalidated {
        target: Target {
            attempts: fresh.target.attempts - 1,
            ..fresh.target
        },
        ..fresh
    };
    let now = Cell::new(499);
    let stood = stood(
        &store,
        &standby(c_host(), c_record(), &registry, &now),
        &mut |period, stop| match period {
            2 => {
                now.set(500);
                Some(expired)
            }
            3 => Some(elsewhere),
            4 => Some(stale),
            6 => {
                stop.store(true, Ordering::Release);
                None
            }
            _ => None,
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert_eq!(stood.device, "unconnected", "no device call");
    assert!(commands(&registry).is_empty());
    assert!(writes(&stood.calls).is_empty(), "{:?}", stood.calls);
    // Five role reads, and the two step-1 reads of the stale takeover in period 4, which refused `Stale`.
    let periods = [two_reads().repeat(4), step_one_reads(), two_reads()].concat();
    assert_eq!(stood.calls, periods);
    assert_eq!(stood.period(4), [two_reads(), step_one_reads()].concat());
    assert_eq!(shard_now(&store), shard_record());
}

/// CAS-BEFORE-DEVICE: a takeover write whose reply is lost ends the incarnation `Rerun(Takeover)` with no device
/// command. When the write did not commit the record still names the predecessor and the next role read is
/// `Standby`, so the nomination repeats; when it committed the next role read is `Restart`.
#[test]
fn an_unknown_takeover_write_reruns_with_no_device_command() {
    for commit in [false, true] {
        let store = store(shard_record(), with_c());
        fence_owner(&store);
        let registry = own_holds();
        let witness = witness_of(&store);
        let armed = store.clone();
        let now = Cell::new(0);
        let stood = stood(
            &store,
            &standby(c_host(), c_record(), &registry, &now),
            &mut |_, _| {
                // The period's role read and the takeover's step-1 reads pass; its write times out.
                for arm in [Arm::Pass; 4] {
                    armed.schedule(arm);
                }
                armed.schedule(Arm::Timeout { commit });
                Some(witness)
            },
            &no_persist,
        );
        assert_eq!(stood.exit, Some(Exit::Rerun(Rerun::Takeover)), "{commit}");
        let class = Some((RecoveryCheck::TakeOver, RecoveryNext::Restart));
        assert_eq!(stood.class, class, "{commit}: the takeover refusal's class");
        assert_eq!(stood.periods, 1);
        assert!(stood.device == "unconnected" && commands(&registry).is_empty());
        assert_eq!(writes(&stood.calls), [Key::Shard(shard())], "the one CAS");
        let next = role(&mut client(&store), shard(), &holder_of(c_host()));
        let expected = if commit {
            Role::Restart
        } else {
            standby_role(&store)
        };
        assert_eq!(next, Ok(expected), "{commit}");
    }
}

#[test]
fn a_wait_stepped_a_period_a_call_settles_on_two_records_of_one_target_read_in_two_calls() {
    let stepped = |unsettled: bool, rewritten: bool, retargets: bool| {
        let store = store(shard_record(), with_c());
        let registry = own_holds();
        let now = Cell::new(0);
        let settling = Cell::new(super::Settling::new(unsettled));
        let run = Standby {
            settling: Some(&settling),
            ..standby(c_host(), c_record(), &registry, &now)
        };
        let call = || {
            let mut one = |period, stop: &AtomicBool| {
                stop.store(period > 1, Ordering::Release);
                None
            };
            let stood = stood(&store, &run, &mut one, &no_persist);
            assert!(writes(&stood.calls).is_empty(), "a wait with no witness");
            stood.exit
        };
        assert_eq!(call(), Some(Exit::Stopped), "the first period");
        if rewritten {
            rewrite(&store, |record| ShardRecord {
                cut: record.cut + 1,
                ..record
            });
        }
        if retargets {
            rewrite(&store, |record| ShardRecord {
                attempts: record.attempts + 1,
                ..record
            });
        }
        assert_eq!(call(), Some(Exit::Stopped), "the second period");
        rewrite(&store, |record| taken(&record, c_host()));
        call()
    };
    let changed = Some(Exit::Rerun(Rerun::RoleChanged));
    let unsettled = Some(Exit::Rerun(Rerun::RoleUnsettled));
    assert_eq!(
        stepped(true, true, false),
        changed,
        "a write under the target"
    );
    assert_eq!(stepped(true, false, false), unsettled, "equal reads");
    assert_eq!(
        stepped(true, false, true),
        unsettled,
        "another target alone"
    );
    assert_eq!(
        stepped(false, false, false),
        changed,
        "a run told it is settled"
    );
}

#[test]
fn a_takeover_whose_first_read_names_this_host_owner_writes_nothing_and_ends_as_its_wait_settled() {
    use super::cause::Cause;
    use crate::failover::takeover::Check;
    for (unsettled, rerun) in [(false, Rerun::RoleChanged), (true, Rerun::RoleUnsettled)] {
        let store = store(shard_record(), with_c());
        fence_owner(&store);
        let registry = own_holds();
        let witness = witness_of(&store);
        let (handed, committed) = (Cell::new(false), store.clone());
        let transferred = |_: u64| {
            let first = !handed.replace(true);
            if first {
                rewrite(&committed, |record| taken(&record, c_host()));
            }
            first.then_some(witness)
        };
        let now = Cell::new(0);
        let run = Standby {
            sends: Some(&transferred),
            unsettled,
            ..standby(c_host(), c_record(), &registry, &now)
        };
        let stood = stood(&store, &run, &mut |_, _| None, &no_persist);
        assert_eq!(stood.exit, Some(Exit::Rerun(rerun)), "{unsettled}");
        let restart = Some(Cause::Takeover(Check::Restart));
        assert_eq!(stood.cause, restart, "{unsettled}: the refusal's cause");
        assert!(stood.class.is_some(), "{unsettled}: the refusal's class");
        assert_eq!(stood.periods, 1, "{unsettled}");
        assert_eq!(writes(&stood.calls), [], "{unsettled}: no store write");
        assert!(stood.device == "unconnected" && commands(&registry).is_empty());
        assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
    }
}

/// A takeover whose compare-and-swap was acknowledged and whose first Report then refuses, on a table where nobody
/// holds the reservation, ends the incarnation `Rerun(Takeover)` in the nomination's period with the connected
/// driver released, one device command, and the record naming C owner at `E + 1`, so the next role read is
/// `Restart`.
#[test]
fn a_refusal_after_the_acknowledged_takeover_write_reruns_with_the_driver() {
    let store = store(shard_record(), with_c());
    fence_owner(&store);
    let registry = shared_table(vec![
        registrant(own(), 1, false),
        registrant(c_pair(), 2, false),
    ]);
    let witness = witness_of(&store);
    let now = Cell::new(0);
    let stood = stood(
        &store,
        &standby(c_host(), c_record(), &registry, &now),
        &mut |_, _| Some(witness),
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Rerun(Rerun::Takeover)));
    let class = Some((RecoveryCheck::Holder, RecoveryNext::Restart));
    assert_eq!(stood.class, class, "the takeover refusal's class");
    assert_eq!((stood.periods, stood.tenure), (1, None));
    assert_eq!(stood.device, "driver");
    assert_eq!(commands(&registry), ["report"]);
    assert_eq!(writes(&stood.calls), [Key::Shard(shard())], "the one CAS");
    assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
    let next = role(&mut client(&store), shard(), &holder_of(c_host()));
    assert_eq!(next, Ok(Role::Restart));
}

/// A takeover whose connect returns an attach error, behind its acknowledged compare-and-swap, ends the incarnation
/// `Rerun(Takeover)` with its cause kept and a release that says the connect ran and refused. A driver condition
/// is the takeover's own check,
/// which names it; an error that names none is the cause in place of the ready step that failed behind it.
#[test]
fn a_takeover_s_attach_error_is_its_cause_where_its_check_names_none() {
    use super::cause::Cause;
    use crate::failover::restart::Driver;
    use crate::failover::takeover::Check;
    use crate::storage::{OpenReason, SpdkAttachError};
    let named = Cause::Takeover(Check::Driver(Driver::KernelBinding));
    let kept = Cause::Open(OpenReason::Driver(SpdkAttachError::Connect));
    for (refused, cause, text) in [
        (
            SpdkAttachError::KernelBinding,
            named,
            "takeover::Check::Driver driver=KernelBinding",
        ),
        (SpdkAttachError::Connect, kept, "SpdkAttachError::Connect"),
    ] {
        let store = store(shard_record(), with_c());
        fence_owner(&store);
        let registry = own_holds();
        let witness = witness_of(&store);
        let now = Cell::new(0);
        let run = Standby {
            refused: Some(refused.clone()),
            ..standby(c_host(), c_record(), &registry, &now)
        };
        let stood = stood(&store, &run, &mut |_, _| Some(witness), &no_persist);
        assert_eq!(
            stood.exit,
            Some(Exit::Rerun(Rerun::Takeover)),
            "{refused:?}"
        );
        assert_eq!(stood.cause.as_ref(), Some(&cause), "{refused:?}");
        assert_eq!(cause.to_string(), text);
        assert_eq!(stood.device, "refused", "{refused:?}");
        assert!(commands(&registry).is_empty(), "{refused:?}");
        assert_eq!(writes(&stood.calls), [Key::Shard(shard())], "the one CAS");
    }
}

/// A takeover whose attach refuses for a recorded size or sector size other than the volume's, behind its
/// acknowledged compare-and-swap, asks the same-host restart, and its report alone names the cause: the attempt's
/// recovery part, sealed in an entry and decoded, reads kind `takeover`, the check `geometry-mismatch` and the
/// next step `restart`. The attempt ends in a rerun and not held, no counted row of the catalog fires on its
/// entry, `hold-device` among them, and the next role read is the restart. Controls: a kernel binding reads
/// `driver` and a connect that the transport fails reads `ready`, each with the same next step and no firing. A
/// sequence that reads the size error as no driver condition reports it as `ready`.
#[test]
fn a_takeover_whose_attach_refuses_a_changed_size_reruns_and_its_sealed_entry_names_the_mismatch() {
    use crate::failover::report::alarm_tests::{
        controls, entry_rows, fired_on_entries, view_of_entry,
    };
    use crate::storage::SpdkAttachError;
    let rows = [
        (
            SpdkAttachError::KernelBinding,
            "driver",
            "takeover::Check::Driver driver=KernelBinding",
        ),
        (
            SpdkAttachError::Connect,
            "ready",
            "SpdkAttachError::Connect",
        ),
        (
            SpdkAttachError::Geometry,
            "geometry-mismatch",
            "takeover::Check::Driver driver=GeometryMismatch",
        ),
    ];
    for (refused, check, text) in rows {
        let store = store(shard_record(), with_c());
        fence_owner(&store);
        let registry = own_holds();
        let witness = witness_of(&store);
        let now = Cell::new(0);
        let run = Standby {
            refused: Some(refused.clone()),
            ..standby(c_host(), c_record(), &registry, &now)
        };
        let stood = stood(&store, &run, &mut |_, _| Some(witness), &no_persist);
        assert_eq!(
            stood.exit,
            Some(Exit::Rerun(Rerun::Takeover)),
            "{refused:?}"
        );
        let entry = crate::failover::report::VolumeEntry {
            recovery: stood.recovery,
            ..controls::owner()
        };
        let view = view_of_entry("a refused takeover", entry);
        let part = &view["entries"][0]["recovery"];
        assert_eq!(part["kind"], "takeover", "{refused:?}");
        assert_eq!(part["check"], check, "{refused:?}");
        assert_eq!(part["next"], "restart", "{refused:?}");
        let fired: Vec<String> = (entry_rows().0.into_iter())
            .filter(|id| fired_on_entries(id, &[entry]) != 0)
            .collect();
        assert_eq!(fired, [""; 0], "{refused:?}: no row fires");
        let cause = stood
            .cause
            .as_ref()
            .expect("a refused takeover names its cause");
        assert_eq!(cause.to_string(), text, "{refused:?}");
        let next = role(&mut client(&store), shard(), &holder_of(c_host()));
        assert_eq!(next, Ok(Role::Restart), "{refused:?}");
    }
}

#[test]
fn an_install_s_attach_error_is_the_cause_of_the_takeover_whose_host_id_step_it_fails() {
    use super::cause::Cause;
    use crate::storage::{HostIdFailure, OpenReason, SpdkAttachError};
    let timed_out = SpdkAttachError::HostIdUnconfirmed(HostIdFailure::Timeout);
    let store = store(shard_record(), with_c());
    fence_owner(&store);
    let registry = own_holds();
    let witness = witness_of(&store);
    let now = Cell::new(0);
    let run = Standby {
        unready: Some(timed_out.clone()),
        ..standby(c_host(), c_record(), &registry, &now)
    };
    let stood = stood(&store, &run, &mut |_, _| Some(witness), &no_persist);
    assert_eq!(stood.exit, Some(Exit::Rerun(Rerun::Takeover)));
    assert_eq!(
        stood.recovery.check,
        Some(RecoveryCheck::HostId),
        "the refusal names the host-ID step"
    );
    let cause = Cause::Open(OpenReason::Driver(timed_out));
    assert_eq!(
        stood.cause.as_ref(),
        Some(&cause),
        "the install's attach error is the cause, in place of a host-ID check that carries no value"
    );
    assert_eq!(
        cause.to_string(),
        "SpdkAttachError::HostIdUnconfirmed failure=Timeout"
    );
    assert_eq!(stood.device, "driver", "the attached driver comes back");
    assert_eq!(writes(&stood.calls), [Key::Shard(shard())], "the one CAS");
}

/// A takeover whose compare-and-swap was acknowledged and whose first Report is accepted and never completes ends
/// the incarnation `Rerun(Takeover)` with the fencer's table, which still owns that Report and which the harness
/// ends through a proven stop.
#[test]
fn a_report_withheld_after_the_acknowledged_takeover_write_reruns_with_the_table() {
    let store = store(shard_record(), with_c());
    fence_owner(&store);
    let registry = own_holds();
    registry.borrow_mut().budget = Some(0);
    let witness = witness_of(&store);
    let now = Cell::new(0);
    let stood = stood(
        &store,
        &standby(c_host(), c_record(), &registry, &now),
        &mut |_, _| Some(witness),
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Rerun(Rerun::Takeover)));
    let class = Some((RecoveryCheck::FirstReport, RecoveryNext::Restart));
    assert_eq!(stood.class, class, "the takeover refusal's class");
    assert_eq!((stood.periods, stood.tenure), (1, None));
    assert_eq!(stood.device, "outstanding");
    assert_eq!(commands(&registry), ["report"]);
    assert_eq!(writes(&stood.calls), [Key::Shard(shard())], "the one CAS");
    assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
}

/// A takeover that unwinds after its compare-and-swap was acknowledged and its first Report submitted ends the
/// incarnation `Rerun(Unwound)`. The fencer's table keeps the outstanding Report, also when dropping the unwind's
/// payload panics.
#[test]
fn a_takeover_that_unwinds_reruns_with_the_table_that_owns_its_report() {
    for bomb in [None, Some(Dropped::default())] {
        let store = store(shard_record(), with_c());
        fence_owner(&store);
        let registry = own_holds();
        registry.borrow_mut().budget = Some(0);
        let witness = witness_of(&store);
        let now = Cell::new(0);
        let clock = UnwindsAfterSubmit::over(&registry, bomb.clone());
        let run = Standby {
            clock: Some(&clock),
            ..standby(c_host(), c_record(), &registry, &now)
        };
        let stood = stood(&store, &run, &mut |_, _| Some(witness), &no_persist);
        assert_eq!(stood.exit, Some(Exit::Rerun(Rerun::Unwound)));
        assert_eq!((stood.periods, stood.tenure), (1, None));
        assert_eq!(stood.device, "outstanding");
        assert_eq!(commands(&registry), ["report"]);
        assert_eq!(writes(&stood.calls), [Key::Shard(shard())], "the one CAS");
        assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
        if let Some(dropped) = bomb {
            assert_eq!(*dropped.lock().unwrap(), ["bomb"]);
        }
    }
}

/// A role read whose raised watermark the log fails to record withdraws the store client, which issues no further
/// request. The arm ends `Rerun(Records)` in that period with no write and no device command.
#[test]
fn a_withdrawn_store_client_ends_the_arm() {
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let now = Cell::new(0);
    let run = standby(c_host(), c_record(), &registry, &now);
    let stood = stood(
        &store,
        &run,
        &mut |period, _| {
            if period == 2 {
                // A write that keeps the record's value raises its version, which the role read must log.
                designate(&store, Some(c_host()));
                run.log_fails.set(true);
            }
            None
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Rerun(Rerun::Records)));
    assert_eq!(stood.periods, 2);
    assert_eq!(stood.calls, two_reads().repeat(2));
    assert!(stood.device == "unconnected" && commands(&registry).is_empty());
}

/// A takeover read that withdraws the store client ends the arm at the next view period. The step-1 shard read of
/// period 3 returns a version below the client's watermark, the regression alarm, so the takeover refuses before
/// its compare-and-swap and the arm returns to the wait. Period 4's role read then fails at the withdrawn client
/// with no store request, and the arm ends `Rerun(Records)` with no write and no device command.
#[test]
fn a_takeover_read_that_withdraws_the_client_ends_the_arm_at_the_next_period() {
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let witness = witness_of(&store);
    let now = Cell::new(0);
    let stood = stood(
        &store,
        &standby(c_host(), c_record(), &registry, &now),
        &mut |period, _| match period {
            2 => {
                // A write that keeps the record's value raises its version, which period 2's role read logs.
                designate(&store, Some(c_host()));
                None
            }
            3 => {
                // The role read passes; the step-1 shard read, the takeover's first, returns the earlier version.
                for arm in [Arm::Pass, Arm::Pass, Arm::StaleRead] {
                    store.schedule(arm);
                }
                Some(witness)
            }
            _ => None,
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Rerun(Rerun::Records)));
    assert_eq!(stood.periods, 4);
    let regressed = [two_reads(), step_one_reads()[..1].to_vec()].concat();
    assert_eq!(
        stood.calls,
        [two_reads().repeat(2), regressed.clone()].concat()
    );
    assert_eq!(stood.period(3), regressed, "the regressed step 1");
    assert!(
        stood.period(4).is_empty(),
        "a withdrawn client issues no request"
    );
    assert!(stood.device == "unconnected" && commands(&registry).is_empty());
    assert_eq!(shard_now(&store), shard_record());
}

#[test]
fn a_fencer_connected_at_handoff_ends_the_arm_with_its_device() {
    for held in [Held::Driver, Held::Report] {
        let store = store(shard_record(), with_c());
        let registry = own_holds();
        let (device, issued): (_, &[&str]) = if held == Held::Report {
            registry.borrow_mut().budget = Some(0);
            ("outstanding", &["report"])
        } else {
            ("driver", &[])
        };
        let now = Cell::new(0);
        let stood = stood(
            &store,
            &Standby {
                fencer: held,
                ..standby(c_host(), c_record(), &registry, &now)
            },
            &mut |_, stop| {
                stop.store(true, Ordering::Release);
                Some(witness_of(&store))
            },
            &no_persist,
        );
        assert!(
            matches!(stood.exit, Some(Exit::Fault(_))),
            "{held:?}: {:?}",
            stood.exit
        );
        assert_eq!(stood.periods, 0, "{held:?}: no view period");
        assert!(stood.calls.is_empty(), "{held:?}: no store request");
        assert_eq!(stood.device, device, "{held:?}");
        assert_eq!(commands(&registry), issued, "{held:?}: no device command");
        assert_eq!(shard_now(&store), shard_record(), "{held:?}");
    }
}

/// The arm resolves its peers from the volume record of the nomination's period. D's attach is recorded during
/// C's wait and D stays unenrolled; the witness of a later period then starts a takeover whose step 1 admits D's
/// events and refuses `Unfenced` on D's live attach. D's entry binds its instance (BIND-AT-ATTACH), so step 1
/// admits D's events with its instance unresolved
/// too. When D's entry binds no instance, as in a format-2 record, the peers bind D, and with D's instance unresolved
/// the same takeover refuses `Volume(Events)` at step 1. Both refusal paths perform only store reads and leave the
/// arm waiting.
#[test]
fn an_attach_recorded_during_the_wait_is_bound_by_the_takeover_it_precedes() {
    for (unresolved, bound) in [
        (None, true),
        (Some(d_host()), true),
        (None, false),
        (Some(d_host()), false),
    ] {
        let store = store(shard_record(), with_c());
        fence_page_zero(&store);
        let registry = own_holds();
        let witness = witness_of(&store);
        let attached = store.clone();
        let now = Cell::new(0);
        let stood = stood(
            &store,
            &Standby {
                unresolved,
                ..standby(c_host(), c_record(), &registry, &now)
            },
            &mut |period, stop| {
                match period {
                    2 if bound => record_d(&attached),
                    2 => record_d_unbound(&attached),
                    3 => {
                        fence_among(&store, shard(), |host| host == owner_host());
                        return Some(witness);
                    }
                    4 => stop.store(true, Ordering::Release),
                    _ => {}
                }
                None
            },
            &no_persist,
        );
        assert_eq!(volume_now(&store).enrolled(d_host()), None);
        let admitted = bound || unresolved.is_none();
        let check = match admitted {
            true => RecoveryCheck::Unfenced,
            false => RecoveryCheck::Volume,
        };
        assert_eq!(
            (stood.recovery.outcome, stood.recovery.check),
            (
                Some(crate::failover::report::RecoveryOutcome::Refused),
                Some(check)
            ),
            "{unresolved:?}, bound {bound}"
        );
        assert_eq!(stood.exit, Some(Exit::Stopped));
        assert_eq!(
            stood.period(3),
            [
                two_reads(),
                vec![
                    (false, Key::Shard(shard())),
                    (false, Key::Volume(volume_id()))
                ]
            ]
            .concat(),
            "the role read and the takeover's step-1 reads, the shard record first"
        );
        assert!(writes(&stood.calls).is_empty(), "{:?}", stood.calls);
        assert!(stood.device == "unconnected" && commands(&registry).is_empty());
        assert_eq!(shard_now(&store), shard_record());
    }
}

#[test]
fn a_takeover_refused_for_an_attach_of_the_wait_completes_once_that_host_is_fenced() {
    let store = store(shard_record(), with_c());
    fence_page_zero(&store);
    let registry = own_holds();
    let witness = witness_of(&store);
    let attached = store.clone();
    let now = Cell::new(0);
    let stood = stood(
        &store,
        &standby(c_host(), c_record(), &registry, &now),
        &mut |period, stop| {
            match period {
                2 => record_d(&attached),
                3 => {
                    fence_among(&attached, shard(), |host| host == owner_host());
                    return Some(witness);
                }
                4 => {
                    assert_eq!(shard_now(&attached), shard_record(), "a refused takeover");
                    assert!(volume_now(&attached).live(d_host()).is_some());
                    fence_owner(&attached);
                    assert!(volume_now(&attached).fenced(d_host()));
                }
                9 => stop.store(true, Ordering::Release),
                _ => {}
            }
            None
        },
        &no_persist,
    );
    assert_eq!(stood.exit, None, "no takeover behind the second mark");
    assert_eq!(shard_now(&store).owner, c_host());
    assert_eq!(stood.tenure, Some(Target::of(&shard_now(&store))));
    assert_eq!(stood.recovery.attempts, Some(2));
}

/// A role read that names the host owner ends the arm `Rerun(RoleChanged)` in its first period, whatever the
/// caller read before, with no write and no device command.
#[test]
fn an_owner_role_read_ends_the_arm_in_its_first_period() {
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let now = Cell::new(0);
    let link = super::Link::default();
    let stood = stood(
        &store,
        &Standby {
            link: Some(&link),
            ..standby(owner_host(), local_record(), &registry, &now)
        },
        &mut |_, _| Some(witness_of(&store)),
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Rerun(Rerun::RoleChanged)));
    assert_eq!(stood.calls, two_reads());
    assert!(stood.device == "unconnected" && commands(&registry).is_empty());
    assert_eq!(link.status.take(), None, "an owner read publishes nothing");
}

/// Records D's attach as the reconciler does, with no enrolled pair.
pub(super) fn record_d(store: &Shared) {
    // The fixture instance of every attached host, so the write binds each unbound live entry to it.
    let peers = [owner_host(), c_host(), b_host()].map(|host| crate::failover::attachments::Peer {
        host,
        instance: instance_of(host),
    });
    Reconciler::new(client(store))
        .record_standby(
            &StandbyGate::qualified(),
            shard(),
            volume_id(),
            d_host(),
            ERA,
            &bounds_of(limits()),
            &Binding {
                instance: instance_of(d_host()),
                unbound: &peers,
                listing: None,
                stated: &[],
            },
        )
        .unwrap();
}

/// ENROLL-BEFORE-REGISTER: D is attached with no enrolled pair and named in no role, beside a serving owner. The
/// unnamed arm refuses `Tenure` with no write while the owner's page 0 is unfenced and `Persist` while the local
/// record cannot be written, then makes the local record durable and writes its one enrollment; later periods
/// issue one role read each and no write. No Register or device command is issued. Before its attach is recorded
/// D issues one role read a period and calls neither the enrollment nor the persist.
#[test]
fn an_attached_unnamed_host_persists_then_enrolls_once_and_then_only_waits() {
    let store = store(shard_record(), with_c());
    fence_page_zero(&store);
    let registry = own_holds();
    let now = Cell::new(0);
    let unattached = stood(
        &store,
        &standby(d_host(), d_record(), &registry, &now),
        &mut |period, stop| {
            stop.store(period == 3, Ordering::Release);
            None
        },
        &no_persist,
    );
    assert_eq!(unattached.exit, Some(Exit::Stopped));
    assert_eq!(unattached.calls, two_reads().repeat(2));
    assert!(unattached.device == "unconnected" && commands(&registry).is_empty());

    record_d(&store);
    assert_eq!(volume_now(&store).enrolled(d_host()), None);
    unfence_page_zero(&store);
    let fails = Cell::new(true);
    let fenced = store.clone();
    let stood = stood(
        &store,
        &standby(d_host(), d_record(), &registry, &now),
        &mut |period, stop| {
            match period {
                // Periods 1 and 2 refuse `Tenure`; from 3 the owner's page 0 is fenced.
                3 => fence_page_zero(&fenced),
                // Period 3 refuses `Persist`; from 4 the local record persists.
                4 => fails.set(false),
                8 => stop.store(true, Ordering::Release),
                _ => {}
            }
            None
        },
        &|key| {
            if fails.get() {
                Err(AdmissionError::UNWRITTEN)
            } else {
                persist_d(key)
            }
        },
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert_eq!(
        volume_now(&store).enrolled(d_host()),
        Some(d_record().pair())
    );
    assert_eq!(
        writes(&stood.calls),
        [Key::Volume(volume_id()), Key::Shard(shard())],
        "one enrollment write and its shard write-back"
    );
    let write = stood.calls.iter().position(|(write, _)| *write).unwrap();
    // The enrollment's precondition reads follow the role read in each period that calls it.
    let checked = [two_reads().as_slice(), &precondition()].concat();
    assert_eq!(stood.period(1), checked, "refused `Tenure`");
    assert_eq!(stood.period(2), checked, "refused `Tenure`");
    assert_eq!(stood.period(3), checked, "refused `Persist`");
    assert_eq!(stood.persists, [stood.marks[2] + checked.len(), write]);
    let enrolled = [
        checked.as_slice(),
        &[(true, Key::Volume(volume_id()))],
        &written_back(),
    ]
    .concat();
    assert_eq!(
        stood.period(4),
        enrolled,
        "the write, its shard write-back and the page 0 read"
    );
    for period in 5..=7 {
        assert_eq!(stood.period(period), two_reads(), "period {period}");
    }
    assert!(stood.device == "unconnected" && commands(&registry).is_empty());
}

/// D's enrollment write times out. Where it committed, the next role read shows the pair and that view period
/// writes the shard record back. The shard write-back takes one read and one write; the persist count stays at
/// one. Where the write was lost, the next role read shows no pair and that view period calls the enrollment again.
#[test]
fn a_lost_enrollment_reply_is_settled_by_the_next_role_read() {
    for commit in [false, true] {
        let store = store(shard_record(), with_c());
        fence_page_zero(&store);
        record_d(&store);
        let registry = own_holds();
        let armed = store.clone();
        let now = Cell::new(0);
        let stood = stood(
            &store,
            &standby(d_host(), d_record(), &registry, &now),
            &mut |period, stop| {
                if period == 1 {
                    // The role read and the three precondition reads pass; the enrollment write times out.
                    for arm in [Arm::Pass; 5] {
                        armed.schedule(arm);
                    }
                    armed.schedule(Arm::Timeout { commit });
                }
                stop.store(period == 4, Ordering::Release);
                None
            },
            &persist_d,
        );
        assert_eq!(stood.exit, Some(Exit::Stopped), "{commit}");
        assert_eq!(
            volume_now(&store).enrolled(d_host()),
            Some(d_record().pair()),
            "{commit}"
        );
        let enrollments = if commit { 1 } else { 2 };
        assert_eq!(stood.persists.len(), enrollments, "{commit}");
        assert_eq!(
            writes(&stood.calls),
            [
                vec![Key::Volume(volume_id()); enrollments],
                vec![Key::Shard(shard())]
            ]
            .concat(),
            "{commit}"
        );
        assert_eq!(
            stood.period(1).last(),
            Some(&(true, Key::Volume(volume_id())))
        );
        let settled = match commit {
            true => [two_reads().as_slice(), &write_back()].concat(),
            false => [
                two_reads().as_slice(),
                &precondition(),
                &[(true, Key::Volume(volume_id()))],
                &written_back(),
            ]
            .concat(),
        };
        assert_eq!(stood.period(2), settled, "{commit}");
        assert_eq!(stood.period(3), two_reads(), "{commit}");
        assert!(stood.device == "unconnected" && commands(&registry).is_empty());
    }
}

/// D's enrollment write commits and its shard write-back is lost, so the write-back stays owed. The write of view
/// period 2 times out, committed or lost. In period 3, a higher shard version settles the write-back on the read
/// alone; an unchanged version triggers a shard write-back.
#[test]
fn a_write_back_owed_behind_a_lost_reply_is_settled_by_the_next_read_of_the_shard_record() {
    for commit in [false, true] {
        let store = store(shard_record(), with_c());
        fence_page_zero(&store);
        record_d(&store);
        let registry = own_holds();
        let armed = store.clone();
        let now = Cell::new(0);
        let stood = stood(
            &store,
            &standby(d_host(), d_record(), &registry, &now),
            &mut |period, stop| {
                match period {
                    // The role read, the three precondition reads and the enrollment write pass; the shard
                    // write-back times out uncommitted.
                    1 => {
                        for arm in [Arm::Pass; 6] {
                            armed.schedule(arm);
                        }
                        armed.schedule(Arm::Timeout { commit: false });
                    }
                    // The role read and the write-back's read pass; its write times out.
                    2 => {
                        for arm in [Arm::Pass; 3] {
                            armed.schedule(arm);
                        }
                        armed.schedule(Arm::Timeout { commit });
                    }
                    5 => stop.store(true, Ordering::Release),
                    _ => {}
                }
                None
            },
            &persist_d,
        );
        assert_eq!(stood.exit, Some(Exit::Stopped), "{commit}");
        assert_eq!(stood.persists.len(), 1, "{commit}");
        let owed = [two_reads().as_slice(), &write_back()].concat();
        assert_eq!(stood.period(2), owed, "{commit}");
        let read = [two_reads().as_slice(), &write_back()[..1]].concat();
        let third = if commit { read } else { owed };
        assert_eq!(stood.period(3), third, "{commit}");
        assert_eq!(stood.period(4), two_reads(), "{commit}");
        let pair = d_record().pair();
        let settled = crate::failover::report::Barrier::Settled;
        assert_eq!(stood.status.barrier(pair), settled, "{commit}");
        assert!(stood.device == "unconnected" && commands(&registry).is_empty());
    }
}

#[test]
fn a_named_standby_whose_owed_write_back_retry_refuses_still_takes_over() {
    let store = store(shard_record(), with_c());
    fence_page_zero(&store);
    record_d(&store);
    let registry = own_holds();
    let armed = store.clone();
    let now = Cell::new(0);
    let _no_retry = super::recover::NoRetry::set();
    let stood = stood(
        &store,
        &standby(d_host(), d_record(), &registry, &now),
        &mut |period, stop| match period {
            1 => {
                for arm in [Arm::Pass; 6] {
                    armed.schedule(arm);
                }
                armed.schedule(Arm::Timeout { commit: false });
                None
            }
            // The three passes cover `two_reads()` and the read in `write_back()`; the write in `write_back()`
            // times out before committing.
            2 => {
                designate(&armed, Some(d_host()));
                fence_owner(&armed);
                for arm in [Arm::Pass; 3] {
                    armed.schedule(arm);
                }
                armed.schedule(Arm::Timeout { commit: false });
                None
            }
            3 => Some(witness_of(&armed)),
            4 => {
                stop.store(true, Ordering::Release);
                None
            }
            _ => None,
        },
        &persist_d,
    );
    assert_eq!(
        stood.exit, None,
        "the takeover of the named standby ends the wait in a tenure"
    );
    assert_eq!(stood.tenure.map(|tenure| tenure.owner), Some(d_host()));
    let owed = [two_reads().as_slice(), &write_back()].concat();
    assert_eq!(stood.period(2), owed);
    assert_eq!(
        stood.period(3)[..4],
        [two_reads(), step_one_reads()].concat()
    );
}

#[test]
fn a_nomination_taken_in_a_period_that_owes_a_write_back_starts_its_takeover_ahead_of_the_write() {
    let store = store(shard_record(), with_c());
    fence_page_zero(&store);
    record_d(&store);
    let registry = own_holds();
    let armed = store.clone();
    let now = Cell::new(0);
    let delivered = Cell::new(0_u32);
    let _no_retry = super::recover::NoRetry::set();
    let stood = stood(
        &store,
        &standby(d_host(), d_record(), &registry, &now),
        &mut |period, stop| match period {
            1 => {
                for arm in [Arm::Pass; 6] {
                    armed.schedule(arm);
                }
                armed.schedule(Arm::Timeout { commit: false });
                None
            }
            2 => {
                designate(&armed, Some(d_host()));
                fence_owner(&armed);
                delivered.set(delivered.get() + 1);
                Some(witness_of(&armed))
            }
            3 => {
                stop.store(true, Ordering::Release);
                None
            }
            _ => None,
        },
        &persist_d,
    );
    assert_eq!(stood.exit, None, "the takeover ends the wait in a tenure");
    assert_eq!(stood.tenure.map(|tenure| tenure.owner), Some(d_host()));
    assert_eq!(
        (delivered.get(), stood.persists.len(), stood.marks.len()),
        (1, 1, 2),
        "one witness, the enrollment's one persist, and no third view period"
    );
    let taking = stood.period(2);
    assert_eq!(
        taking[..4],
        [two_reads(), step_one_reads()].concat(),
        "the takeover's step 1 follows the role read"
    );
    let shard_writes = (writes(taking).iter())
        .filter(|key| **key == Key::Shard(shard()))
        .count();
    assert_eq!(
        shard_writes, 1,
        "the takeover's compare-and-swap is the period's one write of the shard record"
    );
    let recovery = stood.recovery;
    assert_eq!(
        (recovery.kind, recovery.attempts, recovery.outcome),
        (
            Some(crate::failover::report::RecoveryKind::Takeover),
            Some(1),
            Some(crate::failover::report::RecoveryOutcome::Completed)
        )
    );
}

/// B is attached with no enrolled pair beside an owner at `E = 0`, where the role read's records fail
/// STANDBY-TENURE: each view period issues one role read and calls neither the enrollment nor the persist. The
/// owner's bump to `E = 1` makes the records pass, and that period's enrollment persists and writes B's pair once.
#[test]
fn an_unnamed_host_calls_no_enrollment_until_the_role_read_passes_its_precondition() {
    let unenrolled = crate::failover::records::VolumeRecord {
        pairs: with_c().pairs,
        ..with_c_and_b()
    };
    let store = store(restart::tests::shard_record(0), unenrolled);
    fence_page_zero(&store);
    let registry = own_holds();
    let now = Cell::new(0);
    // B's record carries the key of its attach entry 2 (KEY-PER-ATTACH).
    let local = successor_record(b_host(), (1 << 32) | 3, 0x5b);
    let stood = stood(
        &store,
        &standby(b_host(), local.clone(), &registry, &now),
        &mut |period, stop| {
            match period {
                3 => rewrite(&store, |record| ShardRecord {
                    attempts: 1,
                    ..record
                }),
                5 => stop.store(true, Ordering::Release),
                _ => {}
            }
            None
        },
        &|_| Ok(local.clone()),
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert_eq!(stood.period(1), two_reads(), "E = 0");
    assert_eq!(stood.period(2), two_reads(), "E = 0");
    assert_eq!(stood.persists.len(), 1);
    assert_eq!(
        stood.persists[0],
        stood.marks[2] + 5,
        "after period 3's reads"
    );
    assert_eq!(
        writes(&stood.calls),
        [Key::Volume(volume_id()), Key::Shard(shard())]
    );
    assert_eq!(volume_now(&store).enrolled(b_host()), Some(local.pair()));
    assert_eq!(stood.period(4), two_reads(), "enrolled");
    assert!(stood.device == "unconnected" && commands(&registry).is_empty());
}

/// The reads `enroll_standby` issues before its persist.
fn precondition() -> [(bool, Key); 3] {
    [
        (false, Key::Volume(volume_id())),
        (false, Key::Shard(shard())),
        (false, Key::Page(shard(), 0)),
    ]
}

fn written_back() -> [(bool, Key); 2] {
    [(true, Key::Shard(shard())), (false, Key::Page(shard(), 0))]
}

/// An attached, unnamed host whose pair is already enrolled writes nothing and calls no persist: one role read a
/// period. A designation moves it to the standby wait in place, where a witness of a stale target starts a takeover
/// that issues its two step-1 reads and refuses.
#[test]
fn an_enrolled_unnamed_host_writes_nothing() {
    let store = store(shard_record(), with_c_and_b());
    let registry = own_holds();
    let designated = store.clone();
    let target = Target::of(&shard_record());
    let stale = Revalidated {
        target: Target {
            attempts: target.attempts - 1,
            ..target
        },
        ..witness_of(&store)
    };
    let now = Cell::new(0);
    let link = super::Link::default();
    let mut named = Vec::new();
    let stood = stood(
        &store,
        &Standby {
            link: Some(&link),
            ..standby(b_host(), stored_b().0.unwrap(), &registry, &now)
        },
        &mut |period, stop| {
            let entry = link.status.take().and_then(|status| status.entry);
            named.extend(entry.map(|entry| (entry.role, entry.named)));
            match period {
                3 => designate(&designated, Some(b_host())),
                4 => return Some(stale),
                5 => stop.store(true, Ordering::Release),
                _ => {}
            }
            None
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    let periods = [two_reads().repeat(4), step_one_reads()].concat();
    assert_eq!(stood.calls, periods);
    assert_eq!(stood.period(3), two_reads());
    assert_eq!(
        stood.period(4),
        [two_reads(), step_one_reads()].concat(),
        "the takeover's step 1"
    );
    assert!(writes(&stood.calls).is_empty());
    assert!(stood.device == "unconnected" && commands(&registry).is_empty());
    use crate::failover::report::RecordedRole::Standby as Enrolled;
    assert_eq!(
        named,
        [
            (Some(Enrolled), Some(false)),
            (Some(Enrolled), Some(false)),
            (Some(Enrolled), Some(true)),
            (Some(Enrolled), Some(true)),
        ],
        "B's entry reads standby while enrolled and named once designated"
    );
}

/// `denied` counts shard writes that return `Refusal::Denied` before they reach `Recorder`.
struct Denying {
    inner: Recorder,
    denies: Rc<Cell<bool>>,
    denied: Rc<Cell<u32>>,
}

impl crate::storage::store::Store for Denying {
    fn read(
        &mut self,
        key: &Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        self.inner.read(key)
    }

    fn write(
        &mut self,
        key: &Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        use crate::storage::store::{Outcome, Refusal};
        if *key == Key::Shard(shard()) && self.denies.get() {
            self.denied.set(self.denied.get() + 1);
            return Outcome::NotCommitted(Refusal::Denied);
        }
        self.inner.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

fn write_back() -> [(bool, Key); 2] {
    [(false, Key::Shard(shard())), (true, Key::Shard(shard()))]
}

/// `no_persist` panics if enrollment calls `persist`.
#[test]
fn a_process_that_starts_over_its_enrolled_pair_writes_the_shard_record_back_once_and_then_reads_its_role_alone()
 {
    use crate::failover::report::Barrier;
    for named in [false, true] {
        let store = store(shard_record(), with_c_and_b());
        if named {
            designate(&store, Some(b_host()));
        }
        let before = client(&store)
            .read::<ShardRecord>(Key::Shard(shard()))
            .unwrap()
            .version();
        let registry = own_holds();
        let now = Cell::new(0);
        let first = stood(
            &store,
            &Standby {
                starts: true,
                ..standby(b_host(), stored_b().0.unwrap(), &registry, &now)
            },
            &mut |period, stop| {
                stop.store(period == 4, Ordering::Release);
                None
            },
            &no_persist,
        );
        assert_eq!(first.exit, Some(Exit::Stopped), "named {named}");
        let written = [two_reads().as_slice(), &write_back()].concat();
        assert_eq!(first.period(1), written, "named {named}");
        for period in 2..=3 {
            assert_eq!(first.period(period), two_reads(), "named {named}, {period}");
        }
        assert!(first.asked.is_empty(), "named {named}: {:?}", first.asked);
        let after = client(&store)
            .read::<ShardRecord>(Key::Shard(shard()))
            .unwrap();
        assert_eq!(after.version().get(), before.get() + 1, "named {named}");
        let pair = stored_b().0.unwrap().pair();
        assert_eq!(first.status.barrier(pair), Barrier::Settled);
        assert_eq!(first.status.barrier(c_record().pair()), Barrier::Unread);
        let again = stood(
            &store,
            &Standby {
                starts: true,
                found: first.status,
                ..standby(b_host(), stored_b().0.unwrap(), &registry, &now)
            },
            &mut |period, stop| {
                stop.store(period == 3, Ordering::Release);
                None
            },
            &no_persist,
        );
        assert_eq!(again.calls, two_reads().repeat(2), "named {named}");
        assert!(first.device == "unconnected" && commands(&registry).is_empty());
    }
}

#[test]
fn a_write_back_owed_at_a_process_end_is_made_by_the_next_start_and_fails_the_write_that_read_ahead_of_it()
 {
    use crate::failover::report::Barrier;
    use crate::storage::store::{Refusal, StoreError};
    for starts in [false, true] {
        let store = store(shard_record(), with_c());
        fence_page_zero(&store);
        record_d(&store);
        let registry = own_holds();
        let now = Cell::new(0);
        let mut flipping = client(&store);
        let ahead = flipping.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let armed = store.clone();
        let first = stood(
            &store,
            &standby(d_host(), d_record(), &registry, &now),
            &mut |period, stop| {
                if period == 1 {
                    for arm in [Arm::Pass; 5] {
                        armed.schedule(arm);
                    }
                    armed.schedule(Arm::Timeout { commit: true });
                }
                stop.store(period == 2, Ordering::Release);
                None
            },
            &persist_d,
        );
        assert_eq!(first.exit, Some(Exit::Stopped), "{starts}");
        let pair = d_record().pair();
        assert_eq!(volume_now(&store).enrolled(d_host()), Some(pair));
        assert_eq!(writes(&first.calls), [Key::Volume(volume_id())]);
        assert_eq!(first.status.barrier(pair), Barrier::Unread, "{starts}");
        let second = stood(
            &store,
            &Standby {
                starts,
                ..standby(d_host(), d_record(), &registry, &now)
            },
            &mut |period, stop| {
                stop.store(period == 3, Ordering::Release);
                None
            },
            &no_persist,
        );
        assert_eq!(second.exit, Some(Exit::Stopped), "{starts}");
        let committed = flipping.replace(&ahead, *ahead.value()).map(drop);
        match starts {
            true => {
                let written = [two_reads().as_slice(), &write_back()].concat();
                assert_eq!(second.period(1), written);
                assert_eq!(second.period(2), two_reads());
                assert_eq!(committed, Err(StoreError::Refused(Refusal::Condition)));
            }
            false => {
                assert!(writes(&second.calls).is_empty());
                assert_eq!(committed, Ok(()));
            }
        }
        assert_eq!(volume_now(&store).enrolled(d_host()), Some(pair));
    }
}

#[test]
fn a_wait_enrolls_only_in_a_view_period_whose_host_sees_its_device_and_its_status_reads_detached_until_then()
 {
    use crate::failover::report::RecordedRole;
    use crate::storage::Readiness;
    for named in [false, true] {
        let store = store(shard_record(), with_c());
        fence_page_zero(&store);
        record_d(&store);
        if named {
            designate(&store, Some(d_host()));
        }
        let registry = own_holds();
        let now = Cell::new(0);
        let link = super::Link::default();
        let entries = RefCell::new(Vec::new());
        let stood = stood(
            &store,
            &Standby {
                link: Some(&link),
                sees: &|period| period >= 3,
                ..standby(d_host(), d_record(), &registry, &now)
            },
            &mut |period, stop| {
                let entry = link.status.take().and_then(|status| status.entry);
                assert!(entry.is_none_or(|entry| entry.encode().is_ok()));
                entries
                    .borrow_mut()
                    .extend(entry.map(|entry| (entry.role, entry.readiness)));
                stop.store(period == 5, Ordering::Release);
                None
            },
            &persist_d,
        );
        assert_eq!(stood.exit, Some(Exit::Stopped), "named {named}");
        for period in 1..=2 {
            assert_eq!(stood.period(period), two_reads(), "named {named}, {period}");
        }
        let enrolling = [
            two_reads().as_slice(),
            &precondition(),
            &[(true, Key::Volume(volume_id()))],
            &written_back(),
        ]
        .concat();
        assert_eq!(stood.period(3), enrolling, "named {named}");
        assert_eq!(stood.period(4), two_reads(), "named {named}");
        assert_eq!(stood.asked, [1, 2, 3], "named {named}");
        assert_eq!(stood.persists, [stood.marks[2] + 5], "named {named}");
        let detached = (Some(RecordedRole::Unrecorded), Some(Readiness::Detached));
        assert_eq!(
            *entries.borrow(),
            [
                detached,
                detached,
                (Some(RecordedRole::Unrecorded), None),
                (Some(RecordedRole::Standby), None)
            ],
            "named {named}"
        );
        assert_eq!(
            volume_now(&store).enrolled(d_host()),
            Some(d_record().pair())
        );
        assert!(stood.device == "unconnected" && commands(&registry).is_empty());
    }
}

#[test]
fn control_a_wait_whose_host_never_sees_its_device_enrolls_nothing() {
    let store = store(shard_record(), with_c());
    fence_page_zero(&store);
    record_d(&store);
    let registry = own_holds();
    let now = Cell::new(0);
    let stood = stood(
        &store,
        &Standby {
            sees: &|_| false,
            ..standby(d_host(), d_record(), &registry, &now)
        },
        &mut |period, stop| {
            stop.store(period == 4, Ordering::Release);
            None
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert_eq!(stood.calls, two_reads().repeat(3));
    assert_eq!(stood.asked, [1, 2, 3]);
    assert_eq!(volume_now(&store).enrolled(d_host()), None);
}

#[test]
fn a_write_back_the_store_denies_is_made_once_is_published_once_and_holds_no_takeover_back() {
    use crate::failover::report::{Barrier, StoreOutcomes};
    let store = store(shard_record(), with_c());
    fence_page_zero(&store);
    let registry = own_holds();
    let now = Cell::new(999);
    let link = super::Link::default();
    let denies = Rc::new(Cell::new(true));
    let lifted = Rc::clone(&denies);
    let outcomes = RefCell::new(Vec::new());
    let _no_retry = super::recover::NoRetry::set();
    let stood = stood(
        &store,
        &Standby {
            starts: true,
            link: Some(&link),
            denies,
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, stop| {
            let entry = link.status.take().and_then(|status| status.entry);
            assert!(entry.is_none_or(|entry| entry.encode().is_ok()));
            outcomes.borrow_mut().extend(entry.map(|entry| entry.store));
            match period {
                4 => {
                    lifted.set(false);
                    fence_owner(&store);
                    Some(witness_of(&store))
                }
                5 => {
                    stop.store(true, Ordering::Release);
                    None
                }
                _ => None,
            }
        },
        &no_persist,
    );
    assert_eq!(stood.exit, None, "the takeover ends the wait in a tenure");
    assert_eq!(stood.tenure, Some(Target::of(&shard_now(&store))));
    assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
    let read = [two_reads().as_slice(), &write_back()[..1]].concat();
    assert_eq!(
        stood.period(1),
        read,
        "the denied write reaches no recorder"
    );
    for period in 2..=3 {
        assert_eq!(stood.period(period), two_reads(), "period {period}");
    }
    assert_eq!(stood.denied, 1);
    assert_eq!(
        stood.period(4)[..4],
        [two_reads(), step_one_reads()].concat()
    );
    let refused = StoreOutcomes {
        refused: Some(1),
        ..StoreOutcomes::UNAVAILABLE
    };
    assert_eq!(
        *outcomes.borrow(),
        [
            refused,
            StoreOutcomes::UNAVAILABLE,
            StoreOutcomes::UNAVAILABLE
        ]
    );
    assert_eq!(stood.status.barrier(c_record().pair()), Barrier::Refused);
}

/// The named standby D enrolls its pair in period 1 and retains that period's witness until the role read of
/// period 2 shows the pair. The stale attempt count stops D's takeover after the two step-1 reads.
#[test]
fn a_named_standby_attached_with_no_pair_enrolls_before_it_reads_a_witness() {
    let store = store(shard_record(), with_c());
    fence_page_zero(&store);
    record_d(&store);
    designate(&store, Some(d_host()));
    let target = Target::of(&shard_now(&store));
    let stale = Revalidated {
        target: Target {
            attempts: target.attempts - 1,
            ..target
        },
        ..witness_of(&store)
    };
    let registry = own_holds();
    let now = Cell::new(0);
    let stood = stood(
        &store,
        &standby(d_host(), d_record(), &registry, &now),
        &mut |period, stop| {
            stop.store(period == 4, Ordering::Release);
            (period == 1).then_some(stale)
        },
        &persist_d,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert_eq!(
        volume_now(&store).enrolled(d_host()),
        Some(d_record().pair())
    );
    assert_eq!(
        writes(&stood.calls),
        [Key::Volume(volume_id()), Key::Shard(shard())]
    );
    assert_eq!(stood.persists.len(), 1);
    let enrolled = [
        two_reads().as_slice(),
        &precondition(),
        &[(true, Key::Volume(volume_id()))],
        &written_back(),
    ]
    .concat();
    assert_eq!(stood.period(1), enrolled, "the enrollment and no takeover");
    assert_eq!(
        stood.period(2),
        [two_reads(), step_one_reads()].concat(),
        "the takeover's step 1"
    );
    assert_eq!(stood.period(3), two_reads());
    assert!(stood.device == "unconnected" && commands(&registry).is_empty());
}

/// The named standby D has no attach entry in period 1, where it issues the two role reads and leaves that period's
/// witness unread. The period-2 callback records D's attach before D enrolls its pair. In period 3 the role read
/// shows the pair and D takes the witness of period 1, whose stale attempt count stops the takeover after the two
/// step-1 reads.
#[test]
fn a_named_standby_with_no_attach_entry_keeps_its_witness_until_it_enrolls() {
    let store = store(shard_record(), with_c());
    fence_page_zero(&store);
    designate(&store, Some(d_host()));
    let target = Target::of(&shard_now(&store));
    let stale = Revalidated {
        target: Target {
            attempts: target.attempts - 1,
            ..target
        },
        ..witness_of(&store)
    };
    let registry = own_holds();
    let now = Cell::new(0);
    let stood = stood(
        &store,
        &standby(d_host(), d_record(), &registry, &now),
        &mut |period, stop| {
            if period == 2 {
                record_d(&store);
            }
            stop.store(period == 5, Ordering::Release);
            (period == 1).then_some(stale)
        },
        &persist_d,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert_eq!(
        stood.period(1),
        two_reads(),
        "no attach entry, no witness read"
    );
    assert_eq!(
        stood.period(2),
        [
            two_reads().as_slice(),
            &precondition(),
            &[(true, Key::Volume(volume_id()))],
            &written_back(),
        ]
        .concat(),
        "the enrollment and no takeover"
    );
    assert_eq!(
        stood.period(3),
        [two_reads(), step_one_reads()].concat(),
        "the retained witness starts the takeover's step 1"
    );
    assert_eq!(stood.period(4), two_reads());
    assert_eq!(stood.persists.len(), 1);
    assert!(stood.device == "unconnected" && commands(&registry).is_empty());
}

/// The named standby D has no attach entry in period 1, whose first call of the period signal returns before the
/// period passed, so the wait takes that period's witness from the source and the period issues two role reads. The
/// period-2 callback records D's attach before D enrolls its pair. In period 3 the role read shows the pair and D
/// uses the witness its wait took in period 1, which the source no longer holds; its stale attempt count stops the
/// takeover after the two step-1 reads. An arm that drops the taken witness at a role read with no enrolled pair
/// issues the two role reads alone in period 3.
#[test]
fn a_named_standby_keeps_the_witness_its_wait_took_until_it_enrolls() {
    let store = store(shard_record(), with_c());
    fence_page_zero(&store);
    designate(&store, Some(d_host()));
    let target = Target::of(&shard_now(&store));
    // Each call of the period signal that returns early advances the clock by its bound, so the witness never
    // expires.
    let stale = Revalidated {
        target: Target {
            attempts: target.attempts - 1,
            ..target
        },
        until_us: u64::MAX,
        ..witness_of(&store)
    };
    let registry = own_holds();
    let now = Cell::new(0);
    let stood = stood(
        &store,
        &Standby {
            slices: 1,
            ..standby(d_host(), d_record(), &registry, &now)
        },
        &mut |period, stop| {
            if period == 2 {
                record_d(&store);
            }
            stop.store(period == 5, Ordering::Release);
            (period == 1).then_some(stale)
        },
        &persist_d,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert_eq!(
        stood.period(1),
        two_reads().repeat(2),
        "the witness ends the first call, and no attach entry starts nothing"
    );
    assert_eq!(
        stood.period(2),
        [
            two_reads().as_slice(),
            &precondition(),
            &[(true, Key::Volume(volume_id()))],
            &written_back(),
        ]
        .concat(),
        "the enrollment and no takeover"
    );
    assert_eq!(
        stood.period(3),
        [two_reads(), step_one_reads()].concat(),
        "the witness the wait took starts the takeover's step 1"
    );
    assert_eq!(stood.period(4), two_reads());
    assert_eq!(stood.persists.len(), 1);
    assert!(stood.device == "unconnected" && commands(&registry).is_empty());
}

/// The named standby D holds an unenrolled live attach while the shard record names B owner, whose pair the volume
/// record lacks, so `records_admit_standby` refuses and period 1 issues the two role reads and leaves its witness
/// pending. The period-2 callback restores the owner and D enrolls its pair. In period 3 the role read shows the pair
/// and D takes the period-1 witness. Its target names B and the restored record A, so the takeover stops after the
/// two step-1 reads.
#[test]
fn a_named_standby_whose_records_refuse_its_enrollment_keeps_its_witness_until_it_enrolls() {
    let store = store(shard_record(), with_c());
    fence_page_zero(&store);
    record_d(&store);
    designate(&store, Some(d_host()));
    let owner = shard_now(&store).owner;
    rewrite(&store, |record| ShardRecord {
        owner: b_host(),
        ..record
    });
    let unadmitted = witness_of(&store);
    let registry = own_holds();
    let now = Cell::new(0);
    let stood = stood(
        &store,
        &standby(d_host(), d_record(), &registry, &now),
        &mut |period, stop| {
            if period == 2 {
                rewrite(&store, |record| ShardRecord { owner, ..record });
            }
            stop.store(period == 5, Ordering::Release);
            (period == 1).then_some(unadmitted)
        },
        &persist_d,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert_eq!(
        stood.period(1),
        two_reads(),
        "refused records, no witness read"
    );
    assert_eq!(
        stood.period(2),
        [
            two_reads().as_slice(),
            &precondition(),
            &[(true, Key::Volume(volume_id()))],
            &written_back(),
        ]
        .concat(),
        "the enrollment and no takeover"
    );
    assert_eq!(
        stood.period(3),
        [two_reads(), step_one_reads()].concat(),
        "the retained witness starts the takeover's step 1"
    );
    assert_eq!(stood.period(4), two_reads());
    assert_eq!(stood.persists.len(), 1);
    assert!(stood.device == "unconnected" && commands(&registry).is_empty());
}

/// Ends D's live attach as the reconciler's end write does: the entry's kind becomes `Ended` by an exact-version
/// replace.
fn end_d(store: &Shared) {
    use crate::failover::records::{EventKind, VolumeRecord};
    let mut client = client(store);
    let read = client
        .read::<VolumeRecord>(Key::Volume(volume_id()))
        .unwrap();
    let mut next = read.value().clone();
    let seq = next.live(d_host()).expect("D's live attach");
    let entry = next.events.iter_mut().find(|event| event.seq == seq);
    entry.expect("the live entry").kind = EventKind::Ended;
    client.replace(&read, next).unwrap();
}

/// The named standby D's attach ended before its designation. Each of three view periods issues the two role reads
/// alone: the witness delivered in period 1 names the stored target and starts no takeover, and the arm calls no
/// persist and issues no write and no device command.
#[test]
fn a_named_standby_whose_attach_ended_starts_no_takeover() {
    let store = store(shard_record(), with_c());
    fence_page_zero(&store);
    record_d(&store);
    end_d(&store);
    designate(&store, Some(d_host()));
    assert!(volume_now(&store).ended(d_host()));
    let named = witness_of(&store);
    let registry = own_holds();
    let now = Cell::new(0);
    let stood = stood(
        &store,
        &standby(d_host(), d_record(), &registry, &now),
        &mut |period, stop| {
            stop.store(period == 4, Ordering::Release);
            (period == 1).then_some(named)
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    for period in 1..=3 {
        assert_eq!(
            stood.period(period),
            two_reads(),
            "an ended attach, no witness read in period {period}"
        );
    }
    assert!(stood.persists.is_empty() && writes(&stood.calls).is_empty());
    assert!(stood.device == "unconnected" && commands(&registry).is_empty());
}

/// The agent of host C over `store`'s shard, owned by A with C named standby, tracking A and the probers 21 and 22
/// in partitions other than A's, with a detector window of 10.
fn c_agent(store: &Shared) -> super::Agent {
    use super::agent::tests::{REPORT_US, directory, keys, reporting};
    use crate::failover::arbiter::Partition;
    use crate::failover::detect::tests::{bounds, clock};
    use crate::failover::sim::host;
    let mut agent = super::Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (c_host(), super::agent::tests::boot_of(c_host()), 500),
        bounds(),
        keys(c_host()),
        reporting(c_host(), REPORT_US),
    )
    .unwrap();
    let placement = [
        (owner_host(), Partition(1)),
        (c_host(), Partition(9)),
        (host(21), Partition(2)),
        (host(22), Partition(3)),
    ];
    let records = [shard_now(store)];
    let out = agent.turn(
        0,
        super::agent::Inputs {
            sync: Some(super::agent::Synced {
                records: &records,
                directory: &directory(1, &placement),
            }),
            clock: clock(0),
            ..super::agent::Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    agent
}

/// One agent window at `now`: C's standby status, DEAD votes from 21 and 22 for every open probe round, and each
/// message the agent addresses to C's process delivered to `link`. Returns the nominations delivered.
fn c_window(agent: &mut super::Agent, link: &super::Link, now: u64) -> usize {
    use crate::failover::report::Phase;
    let statuses = [super::Status::idle(
        shard(),
        volume_id(),
        run(7),
        Phase::Standby,
    )];
    c_window_over(agent, link, now, &statuses)
}

/// [`c_window`] over `statuses` in place of C's fixed standby status.
fn c_window_over(
    agent: &mut super::Agent,
    link: &super::Link,
    now: u64,
    statuses: &[super::Status],
) -> usize {
    use super::agent::tests::{answer, slices};
    use crate::failover::detect::tests::{SILENT, clock};
    let mut delivered = 0;
    for probing in [false, true] {
        let requests: Vec<_> = agent.watch().probes().collect();
        let votes: Vec<_> = (requests.into_iter())
            .filter(|_| probing)
            .flat_map(|r| [21, 22].map(|prober| answer(r, prober, c_host(), SILENT)))
            .collect();
        let out = agent.turn(
            now,
            super::agent::Inputs {
                statuses,
                probes: &slices(&votes),
                clock: clock(now),
                ..super::agent::Inputs::NONE
            },
        );
        for (volume, message) in out.messages {
            assert_eq!(volume, volume_id());
            delivered += usize::from(matches!(message, super::Inbound::Nominate(_)));
            assert!(link.inbox.deliver(message));
        }
    }
    delivered
}

/// The retried takeover of NAMED-STANDBY: C's agent nominates the silent owner A, and C's first takeover refuses at
/// its step-1 record read because the store is unavailable, with no write and no device command. Later windows
/// send the same kept nomination again, revalidated, and the takeover it starts commits. The detector published
/// the target once. Returns the run, the nominations delivered and the detector's nomination count.
fn retried_takeover(registry: &Control) -> (Stood, usize, u64, Option<u32>) {
    let store = store(shard_record(), with_c());
    let mut agent = c_agent(&store);
    let link = super::Link::default();
    let now = Cell::new(0);
    let armed = store.clone();
    let (mut delivered, mut refused) = (0, None);
    let stood = stood(
        &store,
        &standby(c_host(), c_record(), registry, &now),
        &mut |period, stop| {
            let t = u64::from(period) * 10;
            now.set(t);
            let sent = c_window(&mut agent, &link, t);
            delivered += sent;
            if sent > 0 && refused.is_none() {
                refused = Some(period);
                fence_owner(&store);
                // The period's role read passes; the takeover's step-1 shard read, its first, finds the store
                // unavailable.
                for arm in [Arm::Pass, Arm::Pass, Arm::Unavailable] {
                    armed.schedule(arm);
                }
            }
            if period == 12 {
                stop.store(true, Ordering::Release);
            }
            link.inbox.nomination()
        },
        &no_persist,
    );
    let published = agent.watch().census().nominations;
    (stood, delivered, published, refused)
}

#[test]
fn a_takeover_refused_with_no_write_is_nominated_again_and_commits() {
    let registry = own_holds();
    let (stood, delivered, published, refused) = retried_takeover(&registry);
    let refused = refused.expect("a nomination arrived") as usize;
    let mut step_one = two_reads();
    step_one.push((false, Key::Shard(shard())));
    assert_eq!(
        stood.period(refused),
        step_one,
        "the first takeover refused at its step-1 shard read with no write"
    );
    assert_eq!(
        stood.periods as usize,
        refused + 1,
        "the next window's nomination committed"
    );
    assert_eq!(delivered, 2, "one nomination a window");
    assert_eq!(stood.exit, None, "the second takeover returned a tenure");
    assert_eq!(stood.tenure.map(|t| t.owner), Some(c_host()));
    let cas = writes(&stood.calls);
    assert_eq!(
        cas.iter()
            .filter(|key| **key == Key::Shard(shard()))
            .count(),
        1,
        "one CAS: {cas:?}"
    );
    assert_eq!(
        cas[0],
        Key::Shard(shard()),
        "the CAS precedes the fence writes"
    );
    assert_eq!(
        commands(&registry),
        ["report", "lineage", "report"],
        "one takeover's device commands"
    );
    assert_eq!(published, 1, "the detector published the target once");
}

/// The control that sends only the last tick's published values delivers one nomination. The retry at the mark
/// takes the shard after the refusal. Under `NoRetry`, the takeover stops at the refusal.
#[test]
fn the_control_that_sends_only_the_published_values_fails_the_retried_takeover() {
    let registry = own_holds();
    let (stood, delivered, _, _) =
        super::agent::tests::planted("published-only", || retried_takeover(&registry));
    assert_eq!(delivered, 1, "no second nomination arrives");
    assert_eq!(stood.exit, None, "the retry at the mark takes the shard");
    assert!(stood.tenure.is_some());
    let registry = own_holds();
    let (stood, delivered, _, _) = {
        let _no_retry = super::recover::NoRetry::set();
        super::agent::tests::planted("published-only", || retried_takeover(&registry))
    };
    assert_eq!(delivered, 1, "no second nomination arrives");
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert_eq!(stood.tenure, None);
    assert!(writes(&stood.calls).is_empty());
    assert!(commands(&registry).is_empty(), "no device command");
}

/// The reports C's agent seals over what C's own wait publishes: C, the enrolled named standby, waits three view
/// periods with no nomination, and each period's script hands C's agent the status `link`'s cell holds, one report
/// period apart, before the run stops in the fourth. Returns the last report, read under C's report key.
fn reported_while_waiting(
    store: &Shared,
    link: &super::Link,
) -> crate::failover::report::HostReport {
    use super::agent::tests::{REPORT_US, reader_key};
    use crate::failover::detect::tests::clock;
    let registry = own_holds();
    let mut agent = c_agent(store);
    let now = Cell::new(0);
    let mut sealed = None;
    let stood = stood(
        store,
        &Standby {
            link: Some(link),
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, stop| {
            let t = u64::from(period) * REPORT_US;
            now.set(t);
            let statuses: Vec<_> = link.status.take().into_iter().collect();
            let out = agent.turn(
                t,
                super::agent::Inputs {
                    statuses: &statuses,
                    clock: clock(t),
                    ..super::agent::Inputs::NONE
                },
            );
            assert_eq!(out.seal_refused, None);
            sealed = out.report.or(sealed.take());
            if period == 4 {
                stop.store(true, Ordering::Release);
            }
            None
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert!(stood.device == "unconnected" && commands(&registry).is_empty());
    let sealed = sealed.expect("C's agent sealed a report");
    crate::failover::report::Reader::default()
        .accept(&sealed, reader_key)
        .unwrap()
}

/// HEADROOM over a production wait: the census lists C's slot for its shard, and C's report, sealed from the
/// statuses C's wait published, lists that shard in the standby role, so a reservation of another shard counts C's
/// slot as filled and charges C no pending attachment.
#[test]
fn the_census_counts_a_waiting_standby_from_the_report_its_wait_feeds() {
    use crate::failover::standbys::tests::listing;
    use crate::failover::standbys::{ActiveVolume, Entry, Zone, lists_standby};
    let store = store(shard_record(), with_c());
    let link = super::Link::default();
    let report = reported_while_waiting(&store, &link);
    let record = shard_now(&store);
    assert!(
        lists_standby(&report, shard().get(), record.active),
        "the report lists the standby: {:?}",
        report.entries
    );
    let census = listing(
        Zone(1),
        shard(),
        Entry {
            target: Target::of(&record),
            host: c_host(),
        },
    );
    let other = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    let known = |held| (held == shard()).then(|| ActiveVolume::of(&record));
    assert_eq!(
        census.pending(Some(other), &report, known),
        0,
        "C's slot is filled"
    );
    assert_eq!(
        census.pending(Some(other), &report, |_| None),
        1,
        "a caller with no record of the shard keeps the charge"
    );
}

/// HEADROOM after a flip: C's report still holds the standby entry its wait published for the volume the shard
/// record named active before the flip, and the census lists C's slot at the record's new tenure. That entry fills
/// no slot of the new active volume, so a reservation of another shard counts C's slot as a pending attachment,
/// whether its caller holds the record of after the flip or still the one of before it.
#[test]
fn a_standby_entry_for_a_volume_the_record_no_longer_names_active_fills_no_slot() {
    use crate::failover::standbys::tests::listing;
    use crate::failover::standbys::{ActiveVolume, Entry, Zone};
    let store = store_with_spare(shard_record(), with_c());
    let link = super::Link::default();
    let report = reported_while_waiting(&store, &link);
    flip(&store);
    let record = shard_now(&store);
    assert_ne!(
        record.active,
        volume_id(),
        "the flip named the spare active"
    );
    let target = Target {
        attempts: 1,
        ..Target::of(&record)
    };
    let census = listing(
        Zone(1),
        shard(),
        Entry {
            target,
            host: c_host(),
        },
    );
    let other = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    let known = |held| (held == shard()).then(|| ActiveVolume::of(&record));
    assert_eq!(
        census.pending(Some(other), &report, known),
        1,
        "C owes the attach of the new active volume: {:?}",
        report.entries
    );
    // A caller that still holds the record of before the flip reads the entry's volume as the active one, and
    // the census entry's later generation keeps the charge.
    let earlier = shard_record();
    assert_eq!(earlier.active, volume_id());
    assert!(earlier.generation < target.generation);
    let before = |held| (held == shard()).then(|| ActiveVolume::of(&earlier));
    assert_eq!(
        census.pending(Some(other), &report, before),
        1,
        "the census entry is of a later generation than the caller's record"
    );
    let at_the_entry = ActiveVolume {
        generation: target.generation,
        ..ActiveVolume::of(&earlier)
    };
    let credited = |held| (held == shard()).then_some(at_the_entry);
    assert_eq!(
        census.pending(Some(other), &report, credited),
        0,
        "control: the entry fills the slot on the volume it names at the census entry's generation"
    );
}

/// The record names C standby, the active volume record shows C's enrolled pair, and C's report, sealed from the
/// statuses C's wait published, holds an entry for the record's shard and active volume in the standby role.
#[test]
fn a_waiting_standbys_report_holds_a_standby_entry_for_its_shard_and_active_volume() {
    use crate::failover::report::RecordedRole;
    let store = store(shard_record(), with_c());
    let link = super::Link::default();
    let report = reported_while_waiting(&store, &link);
    let record = shard_now(&store);
    assert_eq!(record.standby, Some(c_host()));
    assert!(volume_now(&store).enrolled(c_host()).is_some());
    let listed = (report.entries.iter()).any(|entry| {
        entry.shard == record.shard
            && entry.volume == record.active
            && entry.role == Some(RecordedRole::Standby)
    });
    assert!(listed, "a standby entry: {:?}", report.entries);
}

#[test]
fn a_standby_whose_volume_record_names_another_shard_starts_no_takeover_on_a_valid_witness() {
    use crate::failover::records::{VolumeRecord, VolumeState};
    use crate::failover::report::RecordedRole;
    let another = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    let rows = [
        (None, RecordedRole::Standby, false),
        (Some(shard()), RecordedRole::Standby, true),
        (Some(another), RecordedRole::Unrecorded, false),
    ];
    for (named, role, takes_over) in rows {
        let unfenced = VolumeRecord {
            shard: named,
            ..with_c()
        };
        let held = marked(unfenced.clone());
        let waiting = store(shard_record(), unfenced);
        let report = reported_while_waiting(&waiting, &super::Link::default());
        let entries: Vec<_> = (report.entries.iter())
            .filter(|entry| entry.shard == shard() && entry.volume == volume_id())
            .map(|entry| (entry.role, entry.named, entry.volume_state))
            .collect();
        assert_eq!(
            entries,
            [(Some(role), Some(true), Some(VolumeState::Active))],
            "naming {named:?}"
        );

        let store = store(shard_record(), held.clone());
        let registry = own_holds();
        let witness = witness_of(&store);
        let now = Cell::new(999);
        let stood = stood(
            &store,
            &standby(c_host(), c_record(), &registry, &now),
            &mut |period, stop| match period {
                2 => Some(witness),
                4 => {
                    stop.store(true, Ordering::Release);
                    None
                }
                _ => None,
            },
            &no_persist,
        );
        assert_eq!(volume_now(&store), held, "naming {named:?}");
        assert!(stood.persists.is_empty(), "naming {named:?}");
        if takes_over {
            assert_eq!(stood.exit, None, "naming {named:?}");
            assert_eq!(
                shard_now(&store),
                taken(&shard_record(), c_host()),
                "naming {named:?}"
            );
            assert_eq!(
                stood.tenure,
                Some(Target::of(&shard_now(&store))),
                "naming {named:?}"
            );
            continue;
        }
        assert_eq!(stood.exit, Some(Exit::Stopped), "naming {named:?}");
        assert_eq!(stood.device, "unconnected", "no device call");
        assert!(commands(&registry).is_empty(), "naming {named:?}");
        if named.is_some() {
            assert_eq!(
                stood.calls,
                two_reads().repeat(3),
                "three role reads, no step 1 of a takeover and no write"
            );
        }
        assert_eq!(shard_now(&store), shard_record(), "naming {named:?}");
    }
}

/// NAMED-STANDBY over a production wait: C's agent turns over the statuses C's own wait published, nominates the
/// silent owner A, and the takeover that nomination starts commits.
#[test]
fn a_silent_owners_standby_is_nominated_through_the_status_its_wait_publishes() {
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let mut agent = c_agent(&store);
    let link = super::Link::default();
    let now = Cell::new(0);
    let mut delivered = 0;
    let stood = stood(
        &store,
        &Standby {
            link: Some(&link),
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, stop| {
            let t = u64::from(period) * 10;
            now.set(t);
            let statuses: Vec<_> = link.status.take().into_iter().collect();
            let sent = c_window_over(&mut agent, &link, t, &statuses);
            if delivered == 0 && sent > 0 {
                fence_owner(&store);
            }
            delivered += sent;
            if period == 12 {
                stop.store(true, Ordering::Release);
            }
            link.inbox.nomination()
        },
        &no_persist,
    );
    assert!(delivered >= 1, "C's agent nominated C's process");
    assert_eq!(stood.exit, None, "the takeover returned a tenure");
    assert_eq!(stood.tenure.map(|t| t.owner), Some(c_host()));
    assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
}

/// The status C, the enrolled named standby of `store`'s shard, publishes for a role read of `store`'s records:
/// phase `Standby` at the shard record's target with no tenure, and an entry in the standby role, named, with the
/// volume's state and every other field absent or unavailable.
fn c_standing(store: &Shared) -> super::Status {
    use crate::failover::report::tests::bare;
    use crate::failover::report::{Phase, RecordedRole, VolumeEntry};
    let entry = VolumeEntry {
        volume: volume_id(),
        shard: shard(),
        volume_state: Some(crate::failover::records::VolumeState::Active),
        named: Some(true),
        ..bare(volume_id().as_str(), RecordedRole::Standby)
    };
    super::Status {
        target: Some(Target::of(&shard_now(store))),
        entry: Some(entry),
        ..super::Status::idle(shard(), volume_id(), run(7), Phase::Standby)
    }
}

/// Whether each call of C's period signal found a status in C's link cell, over four view periods of three status
/// periods each: the period signal returns three times, one `STATUS_US` apart, before each period passes, and
/// period 2's role read fails. Every status found is C's, and every call is bounded by `STATUS_US`.
fn found_over_long_periods() -> Vec<bool> {
    use super::duties::STATUS_US;
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let link = super::Link::default();
    let now = Cell::new(0);
    let seen = RefCell::new(Vec::new());
    let on_wait = |bound: u64| {
        seen.borrow_mut()
            .push((bound, now.get(), link.status.take()));
    };
    let armed = store.clone();
    let stood = stood(
        &store,
        &Standby {
            link: Some(&link),
            slices: 3,
            on_wait: Some(&on_wait),
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, stop| {
            if period == 2 {
                armed.schedule(Arm::Unavailable);
            }
            stop.store(period == 4, Ordering::Release);
            None
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert_eq!(stood.period(1), two_reads());
    assert_eq!(stood.period(2), &two_reads()[..1], "the failed role read");
    assert_eq!(stood.period(3), two_reads());
    assert!(stood.device == "unconnected" && commands(&registry).is_empty());
    let standing = c_standing(&store);
    let seen = seen.into_inner();
    assert!(seen.iter().all(|(bound, ..)| *bound == STATUS_US));
    (seen.iter())
        .map(|(_, at, status)| {
            if let Some(status) = status {
                assert_eq!(*status, standing, "at {at}");
            }
            status.is_some()
        })
        .collect()
}

/// STANDBY-PUBLISHES over a view period of three status periods: period 1's read publishes C's status; period 2's
/// calls find it and its republications one and two status periods later, and none once the read is `STALE_US`
/// old. Period 2's role read fails, so period 3 finds nothing to republish; period 3's read publishes again, and
/// period 4's first call finds it. The stop flag set at that call ends the wait there. Each period issues only its
/// role read.
#[test]
fn a_long_view_period_republishes_each_status_period_until_its_read_is_stale() {
    let (none, some) = (false, true);
    assert_eq!(
        found_over_long_periods(),
        [
            &[none; 4][..],
            &[some, some, some, none],
            &[none; 4],
            &[some],
        ]
        .concat(),
        "the stop set at period 4's first call ends the period there"
    );
}

/// The control whose wait publishes each read once and never again within a view period fails the long-period case:
/// each read's status is found once, at the first call after it, and the later calls find the cell empty.
#[test]
fn the_control_that_publishes_once_a_period_fails_the_long_period_case() {
    let found = planted(Plant::Unrepeated, found_over_long_periods);
    let found = found.iter().filter(|some| **some).count();
    assert_eq!(
        found, 2,
        "each read's status is found once and then the cell is empty"
    );
}

/// The control whose wait publishes nothing fails the census case: C's report lists no standby.
#[test]
fn the_control_whose_wait_publishes_nothing_fails_the_census_case() {
    let store = store(shard_record(), with_c());
    let link = super::Link::default();
    let report = planted(Plant::Silent, || reported_while_waiting(&store, &link));
    let active = shard_now(&store).active;
    let listed = crate::failover::standbys::lists_standby(&report, shard().get(), active);
    assert!(!listed, "the control's report lists no standby");
}

/// The status a named standby with no enrolled pair publishes reads `Unrecorded`, and the next period's, after its
/// enrollment committed, reads `Standby`; each names the record's target and carries no tenure and no serving state.
#[test]
fn a_standby_entry_reads_standby_only_while_the_volume_read_lists_the_enrolled_pair() {
    use crate::failover::report::RecordedRole;
    let store = store(shard_record(), with_c());
    fence_page_zero(&store);
    record_d(&store);
    designate(&store, Some(d_host()));
    let registry = own_holds();
    let link = super::Link::default();
    let now = Cell::new(0);
    let mut published = Vec::new();
    let stood = stood(
        &store,
        &Standby {
            link: Some(&link),
            ..standby(d_host(), d_record(), &registry, &now)
        },
        &mut |period, stop| {
            published.extend(link.status.take());
            stop.store(period == 3, Ordering::Release);
            None
        },
        &persist_d,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    let roles: Vec<_> = (published.iter())
        .map(|status| status.entry.and_then(|entry| entry.role))
        .collect();
    assert_eq!(
        roles,
        [Some(RecordedRole::Unrecorded), Some(RecordedRole::Standby)]
    );
    for status in &published {
        let entry = status.entry.unwrap();
        assert_eq!(status.target, Some(Target::of(&shard_now(&store))));
        assert_eq!(
            (status.tenure, entry.tenure, entry.serving),
            (None, None, None)
        );
        assert_eq!(entry.named, Some(true));
    }
}

/// A publication the held cell refuses is retried at the next call of the period signal, and a republication waits
/// one status period after the last accepted one and stops once the read is `STALE_US` old.
#[test]
fn a_refused_publication_is_retried_and_a_stale_read_is_published_no_more() {
    use super::agent::STALE_US;
    use super::duties::STATUS_US;
    use super::recover::Publisher;
    let store = store(shard_record(), with_c());
    let link = super::Link::default();
    let publisher = Publisher {
        cell: &link.status,
        last: Cell::new(None),
        announced: Cell::new(false),
    };
    let standing = c_standing(&store);
    let held = link.status.hold();
    publisher.publish(standing, 100);
    drop(held);
    assert_eq!(link.status.take(), None, "the held cell refused");
    publisher.again(150);
    assert_eq!(link.status.take(), Some(standing), "the retry");
    publisher.again(150 + STATUS_US - 1);
    assert_eq!(link.status.take(), None, "within a status period");
    publisher.again(150 + STATUS_US);
    assert_eq!(link.status.take(), Some(standing));
    publisher.again(100 + STALE_US);
    assert_eq!(link.status.take(), None, "the read is STALE_US old");
}

#[test]
fn a_republished_takeover_attempt_carries_its_age_with_the_clock_reading_of_the_role_read() {
    use super::duties::STATUS_US;
    use super::recover::Publisher;
    use crate::failover::report::{RecoveryKind, RecoveryOutcome};
    let store = store(shard_record(), with_c());
    let link = super::Link::default();
    let publisher = Publisher {
        cell: &link.status,
        last: Cell::new(None),
        announced: Cell::new(false),
    };
    let mut standing = c_standing(&store);
    let target = Target::of(&shard_record());
    let entry = standing.entry.as_mut().unwrap();
    entry.tenure = crate::failover::report::held_tenure(target);
    entry.recovery = Recovery {
        kind: Some(RecoveryKind::Takeover),
        outcome: Some(RecoveryOutcome::Refused),
        attempts: Some(1),
        age_us: Some(1_000),
        ..Recovery::UNAVAILABLE
    };
    publisher.publish(standing, 100);
    let sampled = super::link::Status {
        sampled_us: Some(100),
        ..standing
    };
    assert_eq!(
        link.status.take(),
        Some(sampled),
        "the role read's own sample"
    );
    publisher.again(100 + STATUS_US);
    assert_eq!(link.status.take(), Some(sampled), "one status period later");
}

/// A witness that arrives within a long view period ends the period: the role read and the takeover follow at the
/// next call of the period signal, while the witness is live, where the period's end would find it expired.
#[test]
fn a_witness_within_a_long_view_period_starts_its_takeover_while_it_is_live() {
    use super::duties::STATUS_US;
    let store = store(shard_record(), with_c());
    fence_owner(&store);
    let registry = own_holds();
    let now = Cell::new(0);
    let link = super::Link::default();
    let stood = stood(
        &store,
        &Standby {
            link: Some(&link),
            slices: 3,
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, _| {
            (period == 2).then(|| Revalidated {
                until_us: now.get() + STATUS_US + STATUS_US / 2,
                ..witness_of(&store)
            })
        },
        &no_persist,
    );
    assert_eq!(stood.exit, None, "the takeover returned a tenure");
    assert_eq!(stood.tenure.map(|t| t.owner), Some(c_host()));
    assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
}

/// The latest witness the source sends replaces one the wait took. A live witness ends a call of period 2, and an
/// expired one reaches the source before the arm reads it after the role read. The arm reads the expired witness,
/// which starts nothing, and drops the live one: the rest of period 2 and period 3 issue role reads only and the arm
/// stays in the wait until its stop request. An arm that kept the live witness starts its takeover in the rest of
/// period 2 and ends with a tenure.
#[test]
fn a_newer_witness_replaces_the_one_the_wait_took() {
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let now = Cell::new(999);
    let live = Revalidated {
        until_us: u64::MAX,
        ..witness_of(&store)
    };
    let expired = Cell::new(Some(Revalidated {
        until_us: now.get(),
        ..live
    }));
    let stood = stood(
        &store,
        &Standby {
            slices: 1,
            behind: Some(&|| expired.take()),
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, stop| {
            stop.store(period == 4, Ordering::Release);
            (period == 2).then_some(live)
        },
        &no_persist,
    );
    assert_eq!(expired.get(), None, "the source held the expired witness");
    assert_eq!(stood.exit, Some(Exit::Stopped), "no witness is left");
    assert_eq!(stood.device, "unconnected", "no device call");
    assert!(commands(&registry).is_empty());
    // Four role reads: one in periods 1 and 3 and two in period 2, whose first call the live witness ended.
    assert_eq!(stood.calls, two_reads().repeat(4));
    assert_eq!(stood.period(2), two_reads().repeat(2));
    assert_eq!(shard_now(&store), shard_record());
}

/// A witness of a detector window shorter than the status period, delivered as a bounded call of a long view
/// period begins, starts its takeover while it is live: the call that holds it returns within the window.
#[test]
fn a_witness_of_a_window_shorter_than_the_status_period_starts_its_takeover_while_it_is_live() {
    const WINDOW_US: u64 = 1_000;
    let store = store(shard_record(), with_c());
    fence_owner(&store);
    let registry = own_holds();
    let now = Cell::new(0);
    let link = super::Link::default();
    let stood = stood(
        &store,
        &Standby {
            link: Some(&link),
            slices: 3,
            window_us: WINDOW_US,
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, stop| {
            stop.store(period == 4, Ordering::Release);
            (period == 2).then(|| Revalidated {
                until_us: now.get() + WINDOW_US,
                ..witness_of(&store)
            })
        },
        &no_persist,
    );
    assert_eq!(stood.exit, None, "the takeover returned a tenure");
    assert_eq!(stood.tenure.map(|t| t.owner), Some(c_host()));
    assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
}

/// Each clock read advances `now` by `STEP_US`. For each intermediate slice, `on_wait` records `now.get() + bound` as
/// the expected republication time.
#[test]
fn a_role_read_samples_its_clock_once_for_the_attempt_s_age_and_its_publication() {
    use super::duties::STATUS_US;
    use crate::failover::report::RecoveryStatus;
    const STEP_US: u64 = 1;
    const SLICES: u32 = 2;
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let link = super::Link::default();
    let now = Cell::new(1_000);
    let mut found = RecoveryStatus::NO_ATTEMPT;
    found.start_takeover(Target::of(&shard_record()), 0);
    let calls = Cell::new(0u32);
    let before = Cell::new(None);
    let seen = RefCell::new(Vec::new());
    let on_wait = |bound: u64| {
        let call = calls.get();
        calls.set(call + 1);
        let status = link.status.take();
        if let (Some(status), Some(at)) = (status, before.get()) {
            let age = status.entry.and_then(|entry| entry.recovery.age_us);
            let waited = status.sampled_us.map(|sampled| at - sampled);
            seen.borrow_mut()
                .push((at, age.zip(waited).map(|(age, waited)| age + waited)));
        }
        let passes = call % (SLICES + 1) == SLICES;
        before.set((!passes).then(|| now.get() + bound));
    };
    let stood = stood(
        &store,
        &Standby {
            link: Some(&link),
            slices: SLICES,
            on_wait: Some(&on_wait),
            found,
            step_us: STEP_US,
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, stop| {
            stop.store(period == 3, Ordering::Release);
            None
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    let seen = seen.into_inner();
    assert!(!seen.is_empty(), "no republication");
    assert!(seen.iter().any(|(at, _)| *at >= STATUS_US), "{seen:?}");
    for (at, age) in seen {
        assert_eq!(age, Some(at), "the status republished at {at}");
    }
}

/// A detector window below two status periods bounds each call of the period signal by half the window, and the
/// publications keep the status period's pacing: over a view period of two and a half status periods, period 2's
/// calls find period 1's status and its republications one status period apart, and period 3's first call finds
/// period 2's. Each period issues only its role read.
#[test]
fn a_short_detector_window_bounds_each_call_and_keeps_the_publication_pacing() {
    use super::duties::STATUS_US;
    const WINDOW_US: u64 = 1_000;
    let view_us = 5 * STATUS_US / 2;
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let link = super::Link::default();
    let now = Cell::new(0);
    let seen = RefCell::new(Vec::new());
    let on_wait = |bound: u64| {
        let found = link.status.take().is_some();
        seen.borrow_mut().push((bound, now.get(), found));
    };
    let stood = stood(
        &store,
        &Standby {
            link: Some(&link),
            slices: (view_us / (WINDOW_US / 2)) as u32,
            on_wait: Some(&on_wait),
            window_us: WINDOW_US,
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, stop| {
            stop.store(period == 3, Ordering::Release);
            None
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert_eq!(stood.period(1), two_reads());
    assert_eq!(stood.period(2), two_reads());
    let seen = seen.into_inner();
    assert!(seen.iter().all(|(bound, ..)| *bound == WINDOW_US / 2));
    let found: Vec<u64> = (seen.iter())
        .filter_map(|(_, at, found)| found.then_some(*at))
        .collect();
    assert_eq!(
        found,
        [
            view_us,
            view_us + STATUS_US,
            view_us + 2 * STATUS_US,
            2 * view_us
        ],
        "one publication a status period"
    );
}

/// A detector window of zero or one microsecond gives calls of one microsecond, and a window of two status periods
/// or more gives calls of one status period.
#[test]
fn the_bound_of_a_call_is_half_the_window_within_one_microsecond_and_one_status_period() {
    use super::duties::STATUS_US;
    let bound_of = |window_us: u64| {
        let store = store(shard_record(), with_c());
        let registry = own_holds();
        let now = Cell::new(0);
        let seen = Cell::new(None);
        let on_wait = |bound: u64| seen.set(Some(bound));
        let stood = stood(
            &store,
            &Standby {
                slices: 1,
                on_wait: Some(&on_wait),
                window_us,
                ..standby(c_host(), c_record(), &registry, &now)
            },
            &mut |_, stop| {
                stop.store(true, Ordering::Release);
                None
            },
            &no_persist,
        );
        assert_eq!(stood.exit, Some(Exit::Stopped));
        seen.get()
    };
    assert_eq!(bound_of(0), Some(1));
    assert_eq!(bound_of(1), Some(1));
    assert_eq!(bound_of(2 * STATUS_US - 2), Some(STATUS_US - 1));
    assert_eq!(bound_of(2 * STATUS_US), Some(STATUS_US));
    assert_eq!(bound_of(u64::MAX), Some(STATUS_US));
}

/// A role read that fails publishes the last successful read's status again once its publication is `STATUS_US` old,
/// while that read is less than `STALE_US` old.
#[test]
fn a_failed_role_read_republishes_the_last_read_when_due() {
    use super::duties::STATUS_US;
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let link = super::Link::default();
    let now = Cell::new(0);
    let armed = store.clone();
    let mut found = Vec::new();
    let stood = stood(
        &store,
        &Standby {
            link: Some(&link),
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, stop| {
            found.push(link.status.take().is_some());
            if period == 2 {
                now.set(STATUS_US);
                armed.schedule(Arm::Unavailable);
            }
            stop.store(period == 3, Ordering::Release);
            None
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert_eq!(stood.period(2), &two_reads()[..1], "the failed role read");
    assert_eq!(
        found,
        [false, true, true],
        "period 2's failed read republished"
    );
}

/// INSTANCE-BOUND: a live attach entry bound to another instance than the holder's gives the waiting entry the role
/// `Unrecorded` though the pair is enrolled, and the holder's own instance gives `Standby`.
#[test]
fn a_standby_entry_reads_unrecorded_for_an_attach_bound_to_another_instance() {
    use crate::failover::report::RecordedRole;
    let (record, mut volume) = (shard_record(), with_c());
    assert!(volume.enrolled(c_host()).is_some());
    let live = volume.live(c_host()).unwrap();
    let attach = (volume.events.iter_mut()).find(|event| event.seq == live);
    attach.unwrap().instance = Some(instance_of(c_host()));
    let role = |instance| {
        let holder = holder_on(volume_id(), c_host(), instance);
        let status =
            super::recover::standing((&holder, shard(), run(7)), (&volume, &record), None, false);
        status.entry.and_then(|entry| entry.role)
    };
    assert_eq!(role(instance_of(c_host())), Some(RecordedRole::Standby));
    assert_eq!(role(instance_of(d_host())), Some(RecordedRole::Unrecorded));
}

/// The waiting entry of an enrolled host on the volume the shard record names active reads `Standby` while that
/// volume's record reads neither retired nor deleted: in the state `Active`, and in the state `Fresh`, which a flip
/// leaves on the volume it names active. It reads `Unrecorded` once the record reads retired or deleted. The entry
/// carries the record's own state in each case.
#[test]
fn a_standby_entry_reads_standby_only_on_a_named_volume_neither_retired_nor_deleted() {
    use crate::failover::records::{VolumeRecord, VolumeState};
    use crate::failover::report::RecordedRole;
    let record = shard_record();
    let holder = holder_of(c_host());
    let read = |state| {
        let volume = VolumeRecord { state, ..with_c() };
        assert_eq!(record.active, volume.volume, "the named volume");
        assert!(volume.enrolled(c_host()).is_some());
        let status =
            super::recover::standing((&holder, shard(), run(7)), (&volume, &record), None, false);
        let entry = status.entry.unwrap();
        (entry.role, entry.volume_state)
    };
    for state in [VolumeState::Fresh, VolumeState::Active] {
        assert_eq!(read(state), (Some(RecordedRole::Standby), Some(state)));
    }
    for state in [VolumeState::Retired, VolumeState::Deleted] {
        assert_eq!(read(state), (Some(RecordedRole::Unrecorded), Some(state)));
    }
}

/// The flip of the stored shard record, as the reconciler's client writes it: the spare becomes the active volume
/// under its host at the next generation and `E = 0`.
fn flip(store: &Shared) {
    let mut client = client(store);
    let read = client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    client.flip(&read).unwrap();
}

/// The host of a spare that no flip made active waits as `Unnamed`. Its volume record shows its live attach with
/// no enrolled pair while the shard record names another volume active, so each view period issues one role read
/// and calls neither the enrollment nor the persist. The flip names the spare active under its host at `E = 0`, a
/// fresh role, and the arm ends `Rerun(RoleChanged)` at that period's read with no write and no device command.
#[test]
fn the_spares_host_issues_role_reads_only_until_a_flip_makes_it_fresh() {
    let (spare, spare_host) = shard_record().spare.expect("the fixture names a spare");
    let store = store_with_spare(shard_record(), with_c());
    let unenrolled = client(&store)
        .read::<crate::failover::records::VolumeRecord>(Key::Volume(spare))
        .unwrap()
        .into_value();
    assert!(unenrolled.live(spare_host).is_some() && unenrolled.enrolled(spare_host).is_none());
    let registry = own_holds();
    let now = Cell::new(0);
    let local = bound_record(instance_of(spare_host), spare, (6 << 32) | 4, 0x5e);
    let link = super::Link::default();
    let mut published = Vec::new();
    let stood = stood(
        &store,
        &Standby {
            volume: spare,
            link: Some(&link),
            ..standby(spare_host, local, &registry, &now)
        },
        &mut |period, _| {
            published.push(link.status.take());
            if period == 3 {
                flip(&store);
            }
            None
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Rerun(Rerun::RoleChanged)));
    assert_eq!(stood.periods, 3);
    assert_eq!(stood.calls, reads_of(spare).repeat(3));
    assert!(stood.device == "unconnected" && commands(&registry).is_empty());
    use crate::failover::report::{Phase, RecordedRole};
    let first = published[1].expect("period 1's read published");
    let entry = first.entry.unwrap();
    assert_eq!((first.phase, first.tenure), (Phase::Standby, None));
    assert_eq!(
        (entry.role, entry.named, entry.volume_state),
        (
            Some(RecordedRole::Unrecorded),
            Some(false),
            Some(unenrolled.state)
        ),
        "the spare's host"
    );
    assert_eq!(link.status.take(), None, "the Fresh read publishes nothing");
}

/// STANDBY-PUBLISHES from a retired role: C, the enrolled named standby, waits on the volume a flip displaces. The
/// read before the flip publishes C's standby entry. Each read after it classifies `Retired`, since C's volume
/// record shows active while the shard record names the spare, and publishes phase `Standby` at the flipped
/// record's `(g, owner, E)` with no tenure and an entry in the role `Unrecorded`, not named, though the volume
/// record still enrolls C's pair. The arm waits on with role reads only until the stop flag ends it.
#[test]
fn an_enrolled_standby_on_a_displaced_volume_publishes_unrecorded_from_a_retired_read() {
    use crate::failover::records::VolumeState;
    use crate::failover::report::{Phase, RecordedRole};
    let store = store_with_spare(shard_record(), with_c());
    let before = c_standing(&store);
    let registry = own_holds();
    let link = super::Link::default();
    let now = Cell::new(0);
    let mut published = Vec::new();
    let stood = stood(
        &store,
        &Standby {
            link: Some(&link),
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, stop| {
            published.push(link.status.take());
            if period == 2 {
                flip(&store);
            }
            stop.store(period == 4, Ordering::Release);
            None
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert_eq!(stood.calls, two_reads().repeat(3), "role reads only");
    assert_eq!(stood.device, "unconnected");
    assert!(commands(&registry).is_empty(), "no device command");
    let flipped = shard_now(&store);
    assert_ne!(flipped.active, volume_id(), "the flip named the spare");
    let after = role(&mut client(&store), shard(), &holder_of(c_host()));
    assert_eq!(after, Ok(Role::Retired), "C's role after the flip");
    assert!(volume_now(&store).enrolled(c_host()).is_some());
    assert_eq!(published.len(), 4);
    assert_eq!(published[..2], [None, Some(before)], "before the flip");
    for status in &published[2..] {
        let status = status.expect("a retired read publishes");
        let entry = status.entry.unwrap();
        assert_eq!(
            (status.phase, status.tenure, status.target),
            (Phase::Standby, None, Some(Target::of(&flipped)))
        );
        assert_eq!(
            (entry.role, entry.named, entry.volume_state),
            (
                Some(RecordedRole::Unrecorded),
                Some(false),
                Some(VolumeState::Active)
            ),
            "off the active volume"
        );
        assert_eq!((entry.tenure, entry.serving), (None, None));
    }
}

#[test]
fn a_single_reach_role_read_ends_the_arm_in_its_first_period_and_the_recovery_refuses() {
    use crate::failover::records::Reach;
    for reach in [Reach::Instance, Reach::Attached] {
        let store = store(shard_record(), with_c());
        crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
            spare: None,
            standby: None,
            reach,
            ..record
        });
        let registry = own_holds();
        let now = Cell::new(0);
        let link = super::Link::default();
        let stood = stood(
            &store,
            &Standby {
                link: Some(&link),
                ..standby(owner_host(), local_record(), &registry, &now)
            },
            &mut |_, _| Some(witness_of(&store)),
            &no_persist,
        );
        assert_eq!(
            stood.exit,
            Some(Exit::Rerun(Rerun::RoleChanged)),
            "{reach:?}"
        );
        assert_eq!(stood.periods, 1, "{reach:?}");
        assert_eq!(stood.calls, two_reads(), "{reach:?}");
        assert!(stood.persists.is_empty(), "{reach:?}");
        assert!(
            stood.device == "unconnected" && commands(&registry).is_empty(),
            "{reach:?}"
        );
        assert_eq!(link.status.take(), None, "{reach:?}");

        let holder = holder_on(volume_id(), owner_host(), instance_of(owner_host()));
        let next = role(&mut client(&store), shard(), &holder).unwrap();
        assert_eq!(next, Role::Restart, "{reach:?}");
        let arena = arena_with(16, 9);
        let clock = Ticking::default();
        let pair = super::recover_tests::role_pair(next, &store);
        let disk = super::fencer_tests::host(&registry, pair, 1).0;
        let recovery = super::recover_tests::recovered(next, &store, disk, &arena, &clock);
        let (exit, device) = super::recover_tests::ended(recovery);
        let stored = crate::failover::restart::tests::shard_now(&store);
        assert_eq!(
            exit,
            Exit::Held {
                recovery: crate::failover::retire::Target::of(&stored)
            },
            "{reach:?}"
        );
        assert!(matches!(device, Release::Unconnected), "{reach:?}");
        assert!(commands(&registry).is_empty(), "{reach:?}");
    }
}

/// The recovery part of a takeover attempt with `outcome`, the `attempts`-th of its status, read [`AGE_US`] after
/// its start, with no refusal.
fn takeover_part(
    outcome: crate::failover::report::RecoveryOutcome,
    attempts: u32,
) -> crate::failover::report::Recovery {
    crate::failover::report::Recovery {
        kind: Some(crate::failover::report::RecoveryKind::Takeover),
        outcome: Some(outcome),
        attempts: Some(attempts),
        age_us: Some(AGE_US),
        ..crate::failover::report::Recovery::UNAVAILABLE
    }
}

/// Each takeover the wait runs is one attempt of kind `takeover` on the volume's recovery status, started at the
/// clock reading its nomination was accepted at. C's takeover from a witness of a stale target refuses at step 1
/// and returns to the wait; the takeover a later witness starts acquires the tenure. The status then counts two
/// attempts, and its last one reads completed from the second takeover's start.
#[test]
fn each_takeover_the_wait_runs_is_one_attempt_that_completes_with_its_tenure() {
    use crate::failover::report::RecoveryOutcome;
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let witness = witness_of(&store);
    let stale = Revalidated {
        target: Target {
            attempts: witness.target.attempts - 1,
            ..witness.target
        },
        ..witness
    };
    let now = Cell::new(990);
    let stood = stood(
        &store,
        &standby(c_host(), c_record(), &registry, &now),
        &mut |period, _| match period {
            2 => Some(stale),
            3 => {
                fence_owner(&store);
                now.set(996);
                Some(witness)
            }
            _ => None,
        },
        &no_persist,
    );
    assert_eq!(stood.tenure, Some(Target::of(&shard_now(&store))));
    assert_eq!(stood.recovery, takeover_part(RecoveryOutcome::Completed, 2));
}

#[test]
fn a_waiting_standby_publishes_its_refused_takeover_attempt_at_its_next_role_read() {
    use crate::failover::report::{RecoveryKind, RecoveryOutcome};
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let witness = witness_of(&store);
    let stale = Revalidated {
        target: Target {
            attempts: witness.target.attempts - 1,
            ..witness.target
        },
        ..witness
    };
    let link = super::Link::default();
    let now = Cell::new(0);
    let seen = RefCell::new(Vec::new());
    let on_wait = |_: u64| seen.borrow_mut().extend(link.status.take());
    let waited = stood(
        &store,
        &Standby {
            link: Some(&link),
            on_wait: Some(&on_wait),
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, stop| match period {
            2 => Some(stale),
            4 => {
                stop.store(true, Ordering::Release);
                None
            }
            _ => None,
        },
        &no_persist,
    );
    assert_eq!(waited.exit, Some(Exit::Stopped));
    let entries: Vec<_> = (seen.into_inner().into_iter())
        .map(|status| status.entry.unwrap())
        .collect();
    let parts: Vec<Recovery> = entries.iter().map(|entry| entry.recovery).collect();
    assert_eq!(parts.first(), Some(&Recovery::UNAVAILABLE), "{parts:?}");
    assert_eq!(entries.first().unwrap().tenure, None, "{entries:?}");
    let last = parts.last().unwrap();
    assert_eq!(
        (last.kind, last.outcome, last.attempts),
        (
            Some(RecoveryKind::Takeover),
            Some(RecoveryOutcome::Refused),
            Some(1)
        ),
        "{parts:?}"
    );
    assert!(last.age_us.is_some(), "{parts:?}");
    let aimed = crate::failover::report::held_tenure(stale.target);
    let tenure = entries.last().unwrap().tenure;
    assert!(aimed.is_some(), "{stale:?}");
    assert_eq!(tenure, aimed, "{entries:?}");
    assert_ne!(
        tenure,
        crate::failover::report::held_tenure(witness.target),
        "{entries:?}"
    );
}

/// A refused takeover leaves its attempt refused with the refusal's class. A takeover that refuses at step 1 over a
/// stale target reads next step `stop` while the wait goes on to its stop request, and a takeover whose write has an
/// unknown reply reads next step `restart` as it ends the incarnation.
#[test]
fn a_refused_takeover_reads_refused_with_its_class_where_the_wait_goes_on_and_where_it_ends() {
    use crate::failover::report::{Recovery, RecoveryOutcome, StoreClass};
    let refused = |check, next, store| Recovery {
        check: Some(check),
        next: Some(next),
        store,
        ..takeover_part(RecoveryOutcome::Refused, 1)
    };
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let witness = witness_of(&store);
    let stale = Revalidated {
        target: Target {
            attempts: witness.target.attempts - 1,
            ..witness.target
        },
        ..witness
    };
    let now = Cell::new(0);
    let waited = stood(
        &store,
        &standby(c_host(), c_record(), &registry, &now),
        &mut |period, stop| match period {
            2 => Some(stale),
            4 => {
                stop.store(true, Ordering::Release);
                None
            }
            _ => None,
        },
        &no_persist,
    );
    assert_eq!(waited.exit, Some(Exit::Stopped));
    assert_eq!(
        waited.recovery,
        refused(RecoveryCheck::Stale, RecoveryNext::Stop, None)
    );

    fence_owner(&store);
    let armed = store.clone();
    let ended = stood(
        &store,
        &standby(c_host(), c_record(), &registry, &now),
        &mut |_, _| {
            for arm in [Arm::Pass; 4] {
                armed.schedule(arm);
            }
            armed.schedule(Arm::Timeout { commit: false });
            Some(witness)
        },
        &no_persist,
    );
    assert_eq!(ended.exit, Some(Exit::Rerun(Rerun::Takeover)));
    let cause = ended
        .cause
        .as_ref()
        .expect("a refused takeover names its cause");
    let unknown =
        crate::failover::takeover::Check::TakeOver(crate::storage::store::StoreError::Unknown);
    assert_eq!(*cause, super::cause::Cause::Takeover(unknown));
    assert_eq!(cause.to_string(), "takeover::Check::TakeOver error=Unknown");
    let unknown = Some(StoreClass::Unknown);
    assert_eq!(
        ended.recovery,
        refused(RecoveryCheck::TakeOver, RecoveryNext::Restart, unknown)
    );
}

/// The wait over a takeover that step 1's two last checks refuse. Over a shard record whose named checkpoint lies at
/// the layout's slot count, and over one whose page cap lies one byte below the encoded empty page, each of two
/// nominations starts one takeover, which refuses `named` or `coverage` with the next step `stop`. The wait goes on
/// to its stop request, sends no write to the store and no command to the device, and the record stands as it was.
#[test]
fn a_takeover_refused_for_a_record_it_cannot_complete_on_keeps_the_wait_with_no_write_and_no_device_command()
 {
    use crate::failover::report::{Recovery, RecoveryOutcome};
    let outside = ShardRecord {
        checkpoint: shard_record().checkpoint.map(|named| {
            crate::failover::records::NamedCheckpoint {
                slot: with_c().layout.slots,
                ..named
            }
        }),
        ..shard_record()
    };
    let narrow = ShardRecord {
        page_cap: restart::tests::below_the_empty_page(),
        ..shard_record()
    };
    for (record, check) in [
        (outside, RecoveryCheck::Named),
        (narrow, RecoveryCheck::Coverage),
    ] {
        let store = store(record, with_c());
        let registry = own_holds();
        let witness = witness_of(&store);
        let now = Cell::new(0);
        let waited = stood(
            &store,
            &standby(c_host(), c_record(), &registry, &now),
            &mut |period, stop| match period {
                2 | 3 => Some(witness),
                5 => {
                    stop.store(true, Ordering::Release);
                    None
                }
                _ => None,
            },
            &no_persist,
        );
        assert_eq!(waited.exit, Some(Exit::Stopped), "{check:?}");
        assert_eq!(
            waited.recovery,
            Recovery {
                check: Some(check),
                next: Some(RecoveryNext::Stop),
                ..takeover_part(RecoveryOutcome::Refused, 2)
            },
            "{check:?}: each nomination's takeover is refused"
        );
        assert_eq!(writes(&waited.calls), [], "{check:?}: no write is sent");
        assert!(commands(&registry).is_empty(), "{check:?}");
        assert_eq!(shard_now(&store), record, "{check:?}");
    }
}

/// A wait that runs no takeover marks no attempt: an expired witness and a witness for another shard start none,
/// and the status reads as the run found it. The run finds the status earlier incarnations of the writer's boot
/// left: no attempt, a restart refused at a bump whose reply is unknown, and a takeover left running, as after one
/// that unwound.
#[test]
fn a_wait_that_runs_no_takeover_marks_no_attempt() {
    use crate::failover::report::{RecoveryKind, RecoveryStatus};
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let fresh = witness_of(&store);
    let expired = Revalidated {
        until_us: 500,
        ..fresh
    };
    let elsewhere = Revalidated {
        shard: crate::net::ownership::Shard::new(shard().get() + 1).unwrap(),
        ..fresh
    };
    let mut refused = RecoveryStatus::NO_ATTEMPT;
    refused.start(RecoveryKind::Restart, 100);
    refused.refuse(super::agent::tests::unknown_bump(fresh.target));
    let mut running = refused;
    running.start(RecoveryKind::Takeover, 200);
    for found in [RecoveryStatus::NO_ATTEMPT, refused, running] {
        let now = Cell::new(500);
        let run = Standby {
            found,
            ..standby(c_host(), c_record(), &registry, &now)
        };
        let stood = stood(
            &store,
            &run,
            &mut |period, stop| match period {
                2 => Some(expired),
                3 => Some(elsewhere),
                5 => {
                    stop.store(true, Ordering::Release);
                    None
                }
                _ => None,
            },
            &no_persist,
        );
        assert_eq!(stood.exit, Some(Exit::Stopped), "{found:?}");
        assert_eq!(
            stood.recovery,
            found.recovery(now.get() + AGE_US),
            "{found:?}"
        );
    }
}

/// A takeover that unwinds after its acknowledged compare-and-swap ends the incarnation with no refusal and no
/// tenure, and leaves its attempt running.
#[test]
fn a_takeover_that_unwinds_leaves_its_attempt_running() {
    use crate::failover::report::RecoveryOutcome;
    let store = store(shard_record(), with_c());
    fence_owner(&store);
    let registry = own_holds();
    registry.borrow_mut().budget = Some(0);
    let witness = witness_of(&store);
    let now = Cell::new(0);
    let clock = UnwindsAfterSubmit::over(&registry, None);
    let run = Standby {
        clock: Some(&clock),
        ..standby(c_host(), c_record(), &registry, &now)
    };
    let stood = stood(&store, &run, &mut |_, _| Some(witness), &no_persist);
    assert_eq!(stood.exit, Some(Exit::Rerun(Rerun::Unwound)));
    assert_eq!(stood.recovery, takeover_part(RecoveryOutcome::Running, 1));
}

fn stood_under(time: Source<'static>, fencer: Held) -> (Stood, Vec<&'static str>, Option<Phase>) {
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let now = Cell::new(0);
    let link = super::Link::default();
    let run = Standby {
        link: Some(&link),
        fencer,
        time,
        ..standby(c_host(), c_record(), &registry, &now)
    };
    let stood = stood(
        &store,
        &run,
        &mut |period, stop| {
            stop.store(period == 2, Ordering::Release);
            None
        },
        &no_persist,
    );
    let published = link.status.take().map(|status| status.phase);
    (stood, commands(&registry), published)
}

#[test]
fn a_standby_in_the_initial_time_namespace_reads_its_role_and_publishes_its_wait() {
    for time in [Source::INITIAL, Source::SINGLE] {
        let (stood, commands, published) = stood_under(time, Held::Nothing);
        assert_eq!(stood.exit, Some(Exit::Stopped));
        assert_eq!((stood.periods, stood.cause), (2, None));
        assert_eq!(stood.calls, two_reads());
        assert_eq!(published, Some(Phase::Standby));
        assert!(stood.device == "unconnected" && commands.is_empty());
    }
}

#[test]
fn a_standby_in_another_time_namespace_ends_before_its_first_read_and_status() {
    let other = PROC_TIME_INIT_INO + 1;
    let (stood, commands, published) = stood_under(Source::reading(other), Held::Nothing);
    assert_eq!(stood.exit, Some(Exit::Rerun(Rerun::TimeNamespace)));
    let refused = Refused::Other { inode: other };
    assert_eq!(stood.cause, Some(Cause::TimeNamespace(refused)));
    assert_eq!((stood.periods, stood.calls.len()), (0, 0));
    assert_eq!(published, None);
    assert!(stood.device == "unconnected" && commands.is_empty());
}

#[test]
fn a_standby_whose_time_namespace_is_unread_ends_the_same_way_and_returns_its_driver() {
    let kind = std::io::ErrorKind::PermissionDenied;
    for (held, device) in [(Held::Nothing, "unconnected"), (Held::Driver, "driver")] {
        let (stood, commands, published) = stood_under(Source::unreadable(kind), held);
        assert_eq!(stood.exit, Some(Exit::Rerun(Rerun::TimeNamespace)));
        let refused = Refused::Unverified { kind };
        assert_eq!(stood.cause, Some(Cause::TimeNamespace(refused)));
        assert_eq!((stood.periods, stood.calls.len()), (0, 0));
        assert_eq!(published, None);
        assert!(stood.device == device && commands.is_empty(), "{held:?}");
    }
}

struct Nominated {
    stood: Stood,
    delivered: usize,
    reports: Vec<(u64, crate::failover::report::HostReport)>,
    commands: Vec<&'static str>,
    after: ShardRecord,
}

fn nominated_each_window(
    refusal: Option<restart::Local>,
    local: LocalRecord,
    registry: Control,
    windows: u32,
) -> Nominated {
    use super::agent::tests::{answer, reader_key, slices};
    use crate::failover::detect::tests::{SILENT, clock};
    let store = store(shard_record(), with_c());
    fence_owner(&store);
    let mut agent = c_agent(&store);
    let link = super::Link::default();
    let now = Cell::new(0);
    let (mut delivered, mut reports) = (0, Vec::new());
    let run = Standby {
        link: Some(&link),
        refusal: &|_| refusal,
        ..standby(c_host(), local, &registry, &now)
    };
    let stood = stood(
        &store,
        &run,
        &mut |period, stop| {
            let t = u64::from(period) * 10;
            now.set(t);
            let statuses: Vec<_> = link.status.take().into_iter().collect();
            for probing in [false, true] {
                let requests: Vec<_> = agent.watch().probes().collect();
                let votes: Vec<_> = (requests.into_iter())
                    .filter(|_| probing)
                    .flat_map(|r| [21, 22].map(|prober| answer(r, prober, c_host(), SILENT)))
                    .collect();
                let out = agent.turn(
                    t,
                    super::agent::Inputs {
                        statuses: &statuses,
                        probes: &slices(&votes),
                        clock: clock(t),
                        ..super::agent::Inputs::NONE
                    },
                );
                for (_, message) in out.messages {
                    delivered += usize::from(matches!(message, super::Inbound::Nominate(_)));
                    assert!(link.inbox.deliver(message));
                }
                if let Some(sealed) = out.report {
                    let mut reader = crate::failover::report::Reader::default();
                    reports.push((t, reader.accept(&sealed, reader_key).unwrap()));
                }
            }
            if period == windows {
                stop.store(true, Ordering::Release);
            }
            link.inbox.nomination()
        },
        &no_persist,
    );
    Nominated {
        stood,
        delivered,
        reports,
        commands: commands(&registry),
        after: shard_now(&store),
    }
}

#[test]
fn a_named_standby_whose_local_check_refuses_seals_no_standing_entry_and_takes_nothing_over() {
    use crate::failover::record::RecordError;
    use crate::failover::report::{Health, Phase, RecordedRole, RecoveryKind, RecoveryOutcome};
    use crate::failover::restart::Local;
    const WINDOWS: u32 = 90;
    let repaired = successor_record(c_host(), (4 << 32) | 10, 0x5c);
    assert_ne!(repaired.pair(), c_pair());
    let cases = [
        ("absent", Some(Local::Absent), c_record()),
        ("torn", Some(Local::Invalid(RecordError::Torn)), c_record()),
        ("another pair", None, repaired),
    ];
    let refused = Recovery {
        kind: Some(RecoveryKind::Takeover),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(RecoveryCheck::Local),
        next: Some(RecoveryNext::Stop),
        ..Recovery::UNAVAILABLE
    };
    let (standby, unrecorded) = (RecordedRole::Standby, RecordedRole::Unrecorded);
    let aimed = crate::failover::report::held_tenure(Target::of(&shard_record()));
    let at_the_mark = Recovery {
        attempts: Some(1),
        ..refused
    };
    let standing = (Some(standby), aimed, at_the_mark);
    let refusing = (Some(unrecorded), None, refused);
    for (name, refusal, local) in cases {
        let run = nominated_each_window(refusal, local, own_holds(), WINDOWS);
        let sealed = |report: &crate::failover::report::HostReport| {
            let entries = report.entries.iter();
            let own = entries.filter(|entry| entry.shard == shard() && entry.volume == volume_id());
            own.map(|entry| {
                assert_eq!(
                    (entry.named, entry.phase),
                    (Some(true), Some(Phase::Standby))
                );
                (entry.role, entry.tenure, entry.recovery)
            })
            .collect::<Vec<_>>()
        };
        let (first, later) = run.reports.split_first().unwrap();
        assert_eq!((first.0, sealed(&first.1)), (30, vec![standing]), "{name}");
        assert!(later.len() >= 25, "{name}: {}", later.len());
        for (at, report) in later {
            assert_eq!(sealed(report), [refusing], "{name}: {at}");
        }
        let healthy = |(_, report): &(u64, crate::failover::report::HostReport)| {
            report.host.health == Some(Health::Healthy)
        };
        assert!(run.reports.iter().all(healthy), "{name}");
        assert_eq!(run.stood.exit, Some(Exit::Stopped), "{name}");
        assert_eq!(run.stood.tenure, None, "{name}");
        assert!(writes(&run.stood.calls).is_empty(), "{name}");
        assert_eq!(
            (run.commands.len(), run.stood.device),
            (0, "unconnected"),
            "{name}"
        );
        assert_eq!(run.after, shard_record(), "{name}");
        assert!(
            run.delivered >= WINDOWS as usize - 10,
            "{name}: {}",
            run.delivered
        );
        let part = run.stood.recovery;
        let each =
            "one takeover in each view period that read its role, at the mark or at a nomination";
        assert_eq!(part.attempts, Some(WINDOWS - 1), "{name}: {each}");
        assert_eq!(
            (part.kind, part.outcome, part.check, part.next),
            (refused.kind, refused.outcome, refused.check, refused.next),
            "{name}"
        );
    }
    let twin = nominated_each_window(None, c_record(), own_holds(), WINDOWS);
    assert_eq!(twin.stood.exit, None);
    assert_eq!(twin.stood.tenure.map(|tenure| tenure.owner), Some(c_host()));
    assert_eq!(twin.after, taken(&shard_record(), c_host()));
    assert_eq!(
        twin.delivered, 0,
        "the twin takes over at the mark in its first view period, ahead of a nomination"
    );
    assert_eq!(twin.commands, ["report", "lineage", "report"]);

    let sole = shared_table(vec![registrant(own(), 1, true)]);
    let unregistered = nominated_each_window(None, c_record(), sole, WINDOWS);
    let owner = unregistered.stood.tenure.map(|tenure| tenure.owner);
    assert_eq!((unregistered.stood.exit, owner), (None, Some(c_host())));
    assert_eq!(unregistered.after, taken(&shard_record(), c_host()));
    assert_eq!(
        unregistered.commands,
        ["report", "register", "lineage", "report"]
    );
}

#[test]
fn the_wait_keeps_its_standing_entry_until_its_local_check_refuses_on_three_view_periods_in_a_row()
{
    use crate::failover::report::RecordedRole;
    use crate::failover::restart::Local;
    const PERIODS: u32 = 12;
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let link = super::Link::default();
    let now = Cell::new(0);
    let armed = store.clone();
    let refusal =
        |period: u32| matches!(period, 2 | 3 | 5 | 7 | 8 | 10).then_some(Local::Unreadable);
    let run = Standby {
        link: Some(&link),
        refusal: &refusal,
        ..standby(c_host(), c_record(), &registry, &now)
    };
    let mut published = Vec::new();
    let stood = stood(
        &store,
        &run,
        &mut |period, stop| {
            now.set(u64::from(period) * 10);
            let entry = link.status.take().and_then(|status| status.entry);
            published.extend(entry.map(|entry| (entry.role, entry.recovery.check)));
            match period {
                4 => armed.schedule(Arm::Unavailable),
                PERIODS => stop.store(true, Ordering::Release),
                _ => {}
            }
            None
        },
        &no_persist,
    );
    let standing = (Some(RecordedRole::Standby), None);
    let refusing = (Some(RecordedRole::Unrecorded), Some(RecoveryCheck::Local));
    let mut expected = [standing; 10];
    expected[3] = refusing;
    assert_eq!(published, expected, "periods 1 to 3 and 5 to 11");
    assert_eq!(stood.period(4), &two_reads()[..1], "the failed role read");
    assert_eq!((stood.exit, stood.locals), (Some(Exit::Stopped), 10));
    assert_eq!((stood.calls.len(), stood.device), (21, "unconnected"));
    assert!(writes(&stood.calls).is_empty());
    assert!(commands(&registry).is_empty());
    assert_eq!(stood.recovery.attempts, Some(0));
}

#[test]
fn a_wait_entered_once_in_each_view_period_counts_its_refusals_across_the_calls() {
    use crate::failover::report::{RecordedRole, RecoveryStatus};
    use crate::failover::restart::Local;
    let store = store(shard_record(), with_c_and_b());
    let registry = own_holds();
    let link = super::Link::default();
    let now = Cell::new(0);
    let mut found = RecoveryStatus::NO_ATTEMPT;
    let mut published = Vec::new();
    for call in 1..=4 {
        let refusal = |_| (call != 4).then_some(Local::Absent);
        let run = Standby {
            link: Some(&link),
            refusal: &refusal,
            found,
            ..standby(b_host(), stored_b().0.unwrap(), &registry, &now)
        };
        let stood = stood(
            &store,
            &run,
            &mut |period, stop| {
                stop.store(period == 2, Ordering::Release);
                None
            },
            &no_persist,
        );
        assert_eq!((stood.exit, stood.locals), (Some(Exit::Stopped), 1));
        found = stood.status;
        let entry = link.status.take().and_then(|status| status.entry);
        published.push(entry.map(|entry| (entry.role, entry.named)));
    }
    let (standby, unrecorded) = (RecordedRole::Standby, RecordedRole::Unrecorded);
    let expected =
        [standby, standby, unrecorded, standby].map(|role| Some((Some(role), Some(false))));
    assert_eq!(
        published, expected,
        "an enrolled host the record does not name"
    );
}

#[test]
fn a_local_check_that_unwinds_ends_the_wait_with_the_unwound_rerun() {
    let expired = witness_of(&store(shard_record(), with_c()));
    for (witness, start_us) in [(None, 0), (Some(expired), expired.until_us)] {
        let store = store(shard_record(), with_c());
        let registry = own_holds();
        let now = Cell::new(start_us);
        let run = Standby {
            refusal: &|_| panic!("the local source unwinds"),
            ..standby(c_host(), c_record(), &registry, &now)
        };
        let stood = stood(
            &store,
            &run,
            &mut |period, stop| {
                stop.store(period == 3, Ordering::Release);
                witness
            },
            &no_persist,
        );
        assert_eq!(stood.exit, Some(Exit::Rerun(Rerun::Unwound)), "{witness:?}");
        assert_eq!((stood.periods, stood.locals), (1, 1), "{witness:?}");
        assert_eq!((stood.device, stood.status.refusals()), ("unconnected", 0));
        assert!(writes(&stood.calls).is_empty(), "{witness:?}");
        assert!(commands(&registry).is_empty(), "{witness:?}");
    }
}

#[test]
fn a_nomination_starts_its_takeover_ahead_of_any_local_check_of_the_wait() {
    let store = store(shard_record(), with_c());
    fence_owner(&store);
    let registry = own_holds();
    let witness = witness_of(&store);
    let now = Cell::new(999);
    let slow = |_| {
        now.set(now.get() + 10);
        None
    };
    let run = Standby {
        refusal: &slow,
        ..standby(c_host(), c_record(), &registry, &now)
    };
    let stood = stood(&store, &run, &mut |_, _| Some(witness), &no_persist);
    assert_eq!(witness.until_us, 1_000);
    assert_eq!((stood.exit, stood.periods, stood.locals), (None, 1, 1));
    assert_eq!(stood.tenure, Some(Target::of(&shard_now(&store))));
    assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
}

#[test]
fn a_standby_whose_local_check_refuses_keeps_the_credit_of_its_attach() {
    use crate::failover::standbys::tests::listing;
    use crate::failover::standbys::{ActiveVolume, Entry, Zone};
    let refusal = Some(restart::Local::Absent);
    let run = nominated_each_window(refusal, c_record(), own_holds(), 6);
    let (_, report) = run.reports.last().unwrap();
    let own = |entry: &&crate::failover::report::VolumeEntry| entry.shard == shard();
    assert!(
        report
            .entries
            .iter()
            .filter(own)
            .all(|entry| entry.local_refused())
    );
    assert_eq!(report.entries.iter().filter(own).count(), 1);
    let record = shard_record();
    let census = listing(
        Zone(1),
        shard(),
        Entry {
            target: Target::of(&record),
            host: c_host(),
        },
    );
    let other = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    let known = |held| (held == shard()).then(|| ActiveVolume::of(&record));
    assert_eq!(census.pending(Some(other), report, known), 0);
    assert_eq!(census.pending(Some(other), report, |_| None), 1);
}

#[test]
fn a_retry_at_the_mark_that_refuses_at_its_local_check_counts_its_view_period_once() {
    use crate::failover::report::RecordedRole;
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let witness = witness_of(&store);
    let fenced = store.clone();
    let now = Cell::new(999);
    let link = super::Link::default();
    let mut roles = Vec::new();
    let absent = |period| (period >= 3).then_some(restart::Local::Absent);
    let run = Standby {
        link: Some(&link),
        refusal: &absent,
        ..standby(c_host(), c_record(), &registry, &now)
    };
    let stood = stood(
        &store,
        &run,
        &mut |period, stop| {
            let entry = link.status.take().and_then(|status| status.entry);
            roles.extend(entry.map(|entry| (period - 1, entry.role, entry.local_refused())));
            if period == 3 {
                fence_owner(&fenced);
            }
            stop.store(period == 7, Ordering::Release);
            (period == 2).then_some(witness)
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert_eq!(shard_now(&store), shard_record());
    let (standing, refused) = (Some(RecordedRole::Standby), Some(RecordedRole::Unrecorded));
    let expected = [
        (1, standing, false),
        (2, standing, false),
        (3, standing, false),
        (4, standing, false),
        (5, refused, true),
        (6, refused, true),
    ];
    assert_eq!(roles, expected, "locals {}", stood.locals);
}

#[test]
fn a_takeover_that_passes_its_local_check_and_refuses_unfenced_clears_the_count_of_refused_checks()
{
    use crate::failover::report::{RecordedRole, held_tenure};
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let witness = witness_of(&store);
    let stale = Revalidated {
        target: Target {
            attempts: witness.target.attempts - 1,
            ..witness.target
        },
        ..witness
    };
    let link = super::Link::default();
    let now = Cell::new(0);
    let unreadable = |period: u32| (period <= 4).then_some(restart::Local::Unreadable);
    let run = Standby {
        link: Some(&link),
        refusal: &unreadable,
        ..standby(c_host(), c_record(), &registry, &now)
    };
    let mut published = Vec::new();
    let stood = stood(
        &store,
        &run,
        &mut |period, stop| {
            now.set(u64::from(period) * 10);
            let entry = link.status.take().and_then(|status| status.entry);
            published.extend(entry.map(|entry| (entry.role, entry.recovery.check, entry.tenure)));
            stop.store(period == 8, Ordering::Release);
            match period {
                0..=3 => None,
                4 => Some(stale),
                _ => Some(witness),
            }
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    assert_eq!(shard_now(&store), shard_record(), "no takeover wrote");
    assert!(commands(&registry).is_empty());
    let standing = (Some(RecordedRole::Standby), None, None);
    let refusing = (
        Some(RecordedRole::Unrecorded),
        Some(RecoveryCheck::Local),
        None,
    );
    let nominated = (
        Some(RecordedRole::Standby),
        Some(RecoveryCheck::Unfenced),
        held_tenure(witness.target),
    );
    let expected = [
        standing, standing, refusing, refusing, refusing, nominated, nominated,
    ];
    assert_eq!(published, expected, "periods 1 to 7");
    assert_eq!(stood.status.refusals(), 0);
}

#[test]
fn a_view_period_whose_nomination_ends_ahead_of_a_local_check_runs_the_wait_s_own_check() {
    use crate::failover::report::{RecordedRole, RecoveryOutcome};
    let live = witness_of(&store(shard_record(), with_c()));
    let earlier = Revalidated {
        target: Target {
            attempts: live.target.attempts - 1,
            ..live.target
        },
        ..live
    };
    let refused = |check| (Some(RecoveryOutcome::Refused), Some(check));
    let stale = refused(RecoveryCheck::Stale);
    let cases = [
        ("expired", (live, live), live.until_us, 0, (None, None)),
        ("an earlier target", (earlier, earlier), 0, 5, stale),
        (
            "filtered",
            (live, earlier),
            0,
            1,
            refused(RecoveryCheck::Local),
        ),
    ];
    for (name, (first, later), start_us, attempts, attempt) in cases {
        let store = store(shard_record(), with_c());
        let registry = own_holds();
        let link = super::Link::default();
        let now = Cell::new(start_us);
        let run = Standby {
            link: Some(&link),
            refusal: &|_| Some(restart::Local::Absent),
            ..standby(c_host(), c_record(), &registry, &now)
        };
        let mut published = Vec::new();
        let stood = stood(
            &store,
            &run,
            &mut |period, stop| {
                now.set(start_us + u64::from(period) * 10);
                let entry = link.status.take().and_then(|status| status.entry);
                published.extend(entry.map(|entry| (entry.role, entry.local_refused())));
                stop.store(period == 6, Ordering::Release);
                Some(match period {
                    1 => first,
                    _ => later,
                })
            },
            &no_persist,
        );
        let standing = (Some(RecordedRole::Standby), false);
        let refusing = (Some(RecordedRole::Unrecorded), true);
        let expected = [standing, standing, standing, refusing, refusing];
        assert_eq!(published, expected, "{name}: periods 1 to 5");
        assert_eq!((stood.locals, stood.status.refusals()), (5, 5), "{name}");
        let part = stood.recovery;
        assert_eq!(part.attempts, Some(attempts), "{name}");
        assert_eq!((part.outcome, part.check), attempt, "{name}");
        assert_eq!(stood.exit, Some(Exit::Stopped), "{name}");
        assert_eq!(shard_now(&store), shard_record(), "{name}");
        assert!(writes(&stood.calls).is_empty(), "{name}");
        assert!(commands(&registry).is_empty(), "{name}");
    }
}

#[test]
fn the_wait_s_own_check_behind_a_nomination_that_passes_clears_the_count_of_refused_checks() {
    use crate::failover::report::RecordedRole;
    let live = witness_of(&store(shard_record(), with_c()));
    let earlier = Revalidated {
        target: Target {
            attempts: live.target.attempts - 1,
            ..live.target
        },
        ..live
    };
    let cases = [
        ("expired", live, live.until_us, None),
        ("an earlier target", earlier, 0, Some(RecoveryCheck::Stale)),
    ];
    for (name, witness, start_us, attempt) in cases {
        let store = store(shard_record(), with_c());
        let registry = own_holds();
        let link = super::Link::default();
        let now = Cell::new(start_us);
        let unreadable = |period: u32| (period <= 3).then_some(restart::Local::Unreadable);
        let run = Standby {
            link: Some(&link),
            refusal: &unreadable,
            ..standby(c_host(), c_record(), &registry, &now)
        };
        let mut published = Vec::new();
        let stood = stood(
            &store,
            &run,
            &mut |period, stop| {
                now.set(start_us + u64::from(period) * 10);
                let entry = link.status.take().and_then(|status| status.entry);
                published.extend(entry.map(|entry| (entry.role, entry.recovery.check)));
                stop.store(period == 6, Ordering::Release);
                (period >= 4).then_some(witness)
            },
            &no_persist,
        );
        let standing = (Some(RecordedRole::Standby), None);
        let refusing = (Some(RecordedRole::Unrecorded), Some(RecoveryCheck::Local));
        let cleared = (Some(RecordedRole::Standby), attempt);
        let expected = [standing, standing, refusing, refusing, cleared];
        assert_eq!(published, expected, "{name}: periods 1 to 5");
        assert_eq!((stood.locals, stood.status.refusals()), (5, 0), "{name}");
        assert_eq!(stood.exit, Some(Exit::Stopped), "{name}");
        assert_eq!(shard_now(&store), shard_record(), "{name}");
        assert!(writes(&stood.calls).is_empty(), "{name}");
        assert!(commands(&registry).is_empty(), "{name}");
    }
}

#[test]
fn a_waiting_host_enrolls_and_publishes_standby_only_under_a_record_version_its_build_writes() {
    use crate::failover::report::RecordedRole::{Standby as Listed, Unrecorded};
    use crate::storage::store_tests::{ending_at, narrow_writer};
    let rows = [
        (false, 5, true),
        (true, 6, true),
        (false, 5, false),
        (true, 6, false),
    ];
    for (named, version, planted) in rows {
        let _narrow = planted.then(narrow_writer);
        let store = store(shard_record(), with_c());
        fence_page_zero(&store);
        record_d(&store);
        designate(&store, named.then(d_host));
        let narrow = ending_at(shard_now(&store), 0xFFFF_FFFF);
        let wide = ending_at(narrow, (1 << 32) + 5);
        rewrite(&store, |_| wide);
        let bytes = store.0.borrow().current(&Key::Shard(shard())).cloned();
        assert_eq!(bytes.unwrap().value[4..6], [0, version], "premise");
        let registry = own_holds();
        let link = super::Link::default();
        let now = Cell::new(0);
        let raw = store.clone();
        let mut published = Vec::new();
        let stood = stood(
            &store,
            &Standby {
                link: Some(&link),
                ..standby(d_host(), d_record(), &registry, &now)
            },
            &mut |period, stop| {
                published.extend(link.status.take());
                match period {
                    3 => rewrite(&raw, |_| narrow),
                    5 => rewrite(&raw, |_| wide),
                    7 => stop.store(true, Ordering::Release),
                    _ => {}
                }
                None
            },
            &persist_d,
        );
        assert_eq!(stood.exit, Some(Exit::Stopped), "format {version}");
        let roles: Vec<_> = (published.iter())
            .map(|status| status.entry.and_then(|entry| entry.role).unwrap())
            .collect();
        if !planted {
            assert_eq!(
                roles,
                [Unrecorded, Listed, Listed, Listed, Listed, Listed],
                "format {version}: this build's roles of periods 1 to 6"
            );
            assert_eq!(stood.persists.len(), 1, "format {version}");
            assert!(
                stood.period(1).contains(&(true, Key::Volume(volume_id()))),
                "format {version}: the enrollment follows the first role read of the wide record"
            );
            assert!(commands(&registry).is_empty(), "format {version}");
            continue;
        }
        assert_eq!(
            roles,
            [
                Unrecorded, Unrecorded, Unrecorded, Listed, Unrecorded, Unrecorded
            ],
            "format {version}: the role of periods 1 to 6"
        );
        for period in [1, 2, 5, 6] {
            assert_eq!(
                stood.period(period),
                two_reads(),
                "format {version} period {period}: the role read alone"
            );
        }
        assert_eq!(stood.persists.len(), 1, "format {version}");
        assert_eq!(
            writes(&stood.calls),
            [Key::Volume(volume_id()), Key::Shard(shard())],
            "format {version}: the one enrollment write and its shard write-back"
        );
        assert!(
            stood.period(3).contains(&(true, Key::Volume(volume_id()))),
            "format {version}: the enrollment follows the first role read of a format-{} record",
            version - 3
        );
        assert!(commands(&registry).is_empty(), "format {version}");
    }
}

#[test]
fn a_wait_behind_an_unwound_takeover_publishes_it_running_until_a_witness_starts_the_next() {
    use crate::failover::report::{RecoveryCheck, RecoveryOutcome};
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let witness = witness_of(&store);
    let now = Cell::new(0);
    let before = shard_now(&store);
    let unwound = self::stood(
        &store,
        &Standby {
            on_local: Some(&|| panic!("the local record's read unwinds")),
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |_, _| Some(witness),
        &no_persist,
    );
    assert_eq!(unwound.exit, Some(Exit::Rerun(Rerun::Unwound)));
    assert_eq!(
        shard_now(&store),
        before,
        "the unwind stands ahead of the CAS"
    );
    let found = unwound.status;
    now.set(AGE_US);
    let link = super::Link::default();
    let mut entries = Vec::new();
    let stood = stood(
        &store,
        &Standby {
            link: Some(&link),
            found,
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, stop| {
            entries.extend(link.status.take().and_then(|status| status.entry));
            stop.store(period == 4, Ordering::Release);
            (period == 2).then_some(witness)
        },
        &no_persist,
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    let read = |entry: &crate::failover::report::VolumeEntry| {
        let attempt = entry.recovery;
        (attempt.outcome, attempt.check, attempt.attempts)
    };
    let running = (Some(RecoveryOutcome::Running), None, Some(1));
    let unfenced = Some(RecoveryCheck::Unfenced);
    let refused = (Some(RecoveryOutcome::Refused), unfenced, Some(2));
    assert_eq!(entries.first().map(read), Some(running), "{entries:?}");
    assert_eq!(entries.last().map(read), Some(refused), "{entries:?}");
}

#[test]
fn a_wait_whose_status_the_cell_refused_sends_no_takeover_until_the_cell_takes_one() {
    for held_periods in [0, 1] {
        let store = store(shard_record(), with_c());
        fence_owner(&store);
        let registry = own_holds();
        let witness = witness_of(&store);
        let now = Cell::new(0);
        let link = &super::Link::default();
        let guard = RefCell::new(None);
        let stood = stood(
            &store,
            &Standby {
                link: Some(link),
                ..standby(c_host(), c_record(), &registry, &now)
            },
            &mut |period, _| {
                let held = period <= held_periods;
                *guard.borrow_mut() = held.then(|| link.status.hold());
                (period == 1).then_some(witness)
            },
            &no_persist,
        );
        drop(guard);
        assert!(stood.tenure.is_some(), "held for {held_periods} periods");
        assert_eq!(stood.periods, 1 + held_periods, "the takeover's period");
        let written = writes(&stood.calls);
        assert_eq!(written.first(), Some(&Key::Shard(shard())), "the one CAS");
        let cas = (stood.calls.iter())
            .position(|(write, _)| *write)
            .expect("the takeover's write");
        let behind = stood.marks[held_periods as usize];
        assert!(
            cas >= behind,
            "the write follows the period that took a status"
        );
    }
}

#[test]
fn a_wait_whose_cell_took_one_status_takes_over_in_the_period_whose_refresh_the_cell_refused() {
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let witness = witness_of(&store);
    let now = Cell::new(0);
    let link = &super::Link::default();
    let guard = RefCell::new(None);
    let fenced = store.clone();
    let stood = stood(
        &store,
        &Standby {
            link: Some(link),
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, _| {
            let nominated = period == 2;
            if nominated {
                fence_owner(&fenced);
            }
            *guard.borrow_mut() = nominated.then(|| link.status.hold());
            nominated.then_some(witness)
        },
        &no_persist,
    );
    drop(guard);
    assert!(stood.tenure.is_some(), "the takeover");
    assert_eq!(stood.periods, 2, "the nomination's own period");
    let written = writes(&stood.calls);
    assert_eq!(written.first(), Some(&Key::Shard(shard())), "the one CAS");
    let cas = (stood.calls.iter())
        .position(|(write, _)| *write)
        .expect("the takeover's write");
    assert!(cas >= stood.marks[1], "the write follows the nomination");
}

#[test]
fn a_standing_nomination_s_refusal_stays_within_the_silent_window_under_slow_local_reads() {
    const WINDOW_US: u64 = 1_000_000;
    let silent_us = crate::failover::zone_loop::tests::config::bounds().silent_us();
    let mut oldest = Vec::new();
    for windows in 1..=6 {
        let store = store(shard_record(), with_c());
        let registry = own_holds();
        let witness = witness_of(&store);
        let link = super::Link::default();
        let now = Cell::new(0);
        let (taken, held) = (Cell::new(0), Cell::new(None));
        let ages = RefCell::new(Vec::new());
        let sends = |at: u64| {
            let window = at / WINDOW_US;
            if window <= taken.get() {
                return None;
            }
            taken.set(window);
            let until_us = at + WINDOW_US;
            Some(Revalidated {
                until_us,
                ..witness
            })
        };
        let published = |bound: u64| {
            held.set(link.status.take().or(held.get()));
            let at = now.get() + bound;
            let age = held.get().and_then(|status: super::Status| {
                let entry = status.entry.filter(|entry| entry.waiting_takeover())?;
                let refused = entry.recovery.check == Some(RecoveryCheck::Unfenced);
                refused.then_some(entry.recovery.age_us? + at - status.sampled_us?)
            });
            ages.borrow_mut().extend(age);
        };
        let slow = || {
            for _ in 0..10 * windows {
                published(0);
                now.set(now.get() + WINDOW_US / 10);
            }
        };
        let stood = stood(
            &store,
            &Standby {
                link: Some(&link),
                slices: 5,
                window_us: WINDOW_US,
                on_wait: Some(&published),
                on_local: Some(&slow),
                sends: Some(&sends),
                ..standby(c_host(), c_record(), &registry, &now)
            },
            &mut |_, stop| {
                stop.store(now.get() > 60 * WINDOW_US, Ordering::Release);
                None
            },
            &no_persist,
        );
        assert_eq!(stood.exit, Some(Exit::Stopped), "reads of {windows}");
        let ages = ages.into_inner();
        oldest.push(ages.into_iter().max().expect("a published refusal"));
    }
    let expected: Vec<u64> = (1..=6).map(|reads| (2 * reads + 1) * WINDOW_US).collect();
    assert_eq!(
        oldest, expected,
        "the oldest age of a published status by the length of a read"
    );
    assert!(oldest.iter().all(|&age| age < silent_us));
}

fn lab_plan() -> Plan {
    Plan::of(&configured(), cpus(), None).expect("the lab configuration plans")
}

fn nvme_plan() -> Plan {
    let mapped = mapped(crate::bind::DeviceKind::Nvme);
    Plan::of(&configured(), cpus(), Some(&mapped)).expect("the lab configuration plans on nvme")
}

/// When both records differ from the plan, the wait reports the reach mismatch.
fn differing(store: &Shared, plan: &Plan, planned: Reach) -> String {
    let (recorded, layout) = (shard_now(store).reach, volume_now(store).layout);
    match recorded == planned {
        false => format!(
            "the shard record holds another reach than the plan's: {recorded:?} against {planned:?}"
        ),
        true => format!(
            "the volume record holds another layout than the plan's: {layout:?} against {:?}; no `keys_max` \
             plans the recorded layout at this `object_bytes`; its delta region holds {} blocks",
            plan.layout(),
            crate::failover::records::delta_blocks(&layout)
        ),
    }
}

#[test]
fn a_host_whose_plan_differs_from_the_records_ends_ahead_of_its_enrollment() {
    for (plan, planned) in [(lab_plan(), Reach::Shared), (nvme_plan(), Reach::Instance)] {
        let store = store(shard_record(), with_c());
        fence_page_zero(&store);
        record_d(&store);
        let (before, registry, now) = (volume_now(&store), own_holds(), Cell::new(0));
        assert_ne!(before.layout, plan.layout(), "premise: another layout");
        let stood = stood(
            &store,
            &Standby {
                vet: &|volume, shard| plan.vet(volume, shard),
                ..standby(d_host(), d_record(), &registry, &now)
            },
            &mut |period, stop| {
                stop.store(period == 3, Ordering::Release);
                None
            },
            &|_| panic!("an arm that enrolls ahead of the comparison persists D's record"),
        );
        assert_eq!(stood.exit, Some(unvetted(&store, &plan, planned)));
        assert_eq!((stood.periods, &stood.vets), (1, &vec![2]));
        assert_eq!(stood.calls, two_reads(), "the role read alone");
        assert_eq!(
            volume_now(&store),
            before,
            "an arm that enrolls ahead of the comparison writes the pair"
        );
        assert!(stood.device == "unconnected" && commands(&registry).is_empty());
    }
}

#[test]
fn an_enrolled_standby_whose_plan_differs_from_the_records_ends_ahead_of_its_takeover() {
    for (plan, planned) in [(lab_plan(), Reach::Shared), (nvme_plan(), Reach::Instance)] {
        let store = store(shard_record(), marked(with_c()));
        let (registry, now) = (own_holds(), Cell::new(999));
        let stood = stood(
            &store,
            &Standby {
                vet: &|volume, shard| plan.vet(volume, shard),
                ..standby(c_host(), c_record(), &registry, &now)
            },
            &mut |period, stop| {
                stop.store(period == 3, Ordering::Release);
                None
            },
            &no_persist,
        );
        assert_eq!(stood.exit, Some(unvetted(&store, &plan, planned)));
        assert_eq!((stood.periods, &stood.vets), (1, &vec![2]));
        assert_eq!(stood.calls, two_reads(), "the role read alone");
        assert_eq!(
            stood.recovery.attempts,
            Some(0),
            "an arm that starts the takeover ahead of the comparison counts one attempt"
        );
        assert_eq!(shard_now(&store), shard_record(), "no ownership write");
        assert!(stood.device == "unconnected" && commands(&registry).is_empty());
    }
}

fn unvetted(store: &Shared, plan: &Plan, planned: Reach) -> Exit {
    Exit::Fault(format!("{UNVETTED}: {}", differing(store, plan, planned)))
}

#[test]
fn a_vetting_step_that_unwinds_ends_the_wait_unwound_ahead_of_the_enrollment_and_of_the_takeover() {
    for enrolls in [true, false] {
        let store = match enrolls {
            true => store(shard_record(), with_c()),
            false => store(shard_record(), marked(with_c())),
        };
        let (host, local) = match enrolls {
            true => {
                fence_page_zero(&store);
                record_d(&store);
                (d_host(), d_record())
            }
            false => (c_host(), c_record()),
        };
        let (before, registry, now) = (volume_now(&store), own_holds(), Cell::new(999));
        let stood = stood(
            &store,
            &Standby {
                vet: &|_, _| panic!("the vetting step unwinds"),
                ..standby(host, local, &registry, &now)
            },
            &mut |period, stop| {
                stop.store(period == 3, Ordering::Release);
                None
            },
            &|_| panic!("a step that unwound reaches no enrollment"),
        );
        assert_eq!(
            stood.exit,
            Some(Exit::Rerun(Rerun::Unwound)),
            "enrolls {enrolls}: an arm that calls the step outside a boundary lets its unwind leave the wait"
        );
        assert_eq!(stood.calls, two_reads(), "enrolls {enrolls}");
        assert_eq!(stood.recovery.attempts, Some(0), "enrolls {enrolls}");
        assert_eq!(
            (volume_now(&store), shard_now(&store)),
            (before, shard_record()),
            "enrolls {enrolls}: no write"
        );
        assert!(stood.device == "unconnected" && commands(&registry).is_empty());
    }
}

#[test]
fn a_layout_that_changes_behind_the_wait_s_comparison_refuses_the_takeover_ahead_of_its_write() {
    use crate::failover::report::{RecoveryKind, RecoveryOutcome};
    let plan = lab_plan();
    let store = store(shard_record(), marked(with_c()));
    rewrite_volume(&store, |record| record.layout = plan.layout());
    let other = crate::failover::records::Layout {
        units: plan.layout().units + 1,
        ..plan.layout()
    };
    let (registry, now) = (own_holds(), Cell::new(999));
    let (changing, vetted) = (store.clone(), Cell::new(0_u32));
    let vet = |volume: &VolumeRecord, shard: &ShardRecord| {
        let verdict = plan.vet(volume, shard);
        vetted.set(vetted.get() + 1);
        if vetted.get() == 1 {
            assert_eq!(verdict, Ok(()), "premise: the role read fits the plan");
            rewrite_volume(&changing, |record| record.layout = other);
        }
        verdict
    };
    let stood = stood(
        &store,
        &Standby {
            vet: &vet,
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, stop| {
            stop.store(period == 4, Ordering::Release);
            None
        },
        &no_persist,
    );
    assert_eq!(
        stood.vets,
        [2, 4, 6],
        "behind the role read, behind the takeover's step-1 reads, and behind the next role read"
    );
    let first = [two_reads(), step_one_reads()].concat();
    assert_eq!(stood.period(1), first, "the takeover issued its two reads");
    assert!(
        writes(&stood.calls).is_empty(),
        "a takeover that compares nothing at its own reads writes the shard record: {:?}",
        stood.calls
    );
    assert_eq!(shard_now(&store), shard_record(), "no ownership write");
    assert!(commands(&registry).is_empty(), "no device command");
    let part = stood.recovery;
    assert_eq!(
        (part.kind, part.outcome, part.attempts),
        (
            Some(RecoveryKind::Takeover),
            Some(RecoveryOutcome::Refused),
            Some(1)
        )
    );
    assert_eq!(
        (part.check, part.next, part.store),
        (Some(RecoveryCheck::Records), Some(RecoveryNext::Stop), None),
        "the class of a record of another reach, with no store label"
    );
    assert_eq!(stood.period(2), two_reads(), "the next role read alone");
    assert_eq!(stood.exit, Some(unvetted(&store, &plan, Reach::Shared)));
    assert_eq!(volume_now(&store).layout, other);
}

#[test]
fn a_takeover_whose_plan_differs_from_its_step_one_records_refuses_ahead_of_its_write() {
    for (plan, planned) in [(lab_plan(), Reach::Shared), (nvme_plan(), Reach::Instance)] {
        let store = store(shard_record(), with_c());
        fence_owner(&store);
        let recorder = Recorder::new(&store);
        let mut taking = Client::open(recorder.clone(), MemLog::default()).unwrap();
        let mut card = card_after_cas(&store, c_pair(), c_host(), &a_holds_c_registered());
        let takeover = takeover_of(&store, c_host());
        let refused = takeover
            .run_vetted(&mut taking, &stored_c(), &mut card, |_, volume, shard| {
                plan.vet(volume, shard)
            })
            .unwrap_err();
        let expected = crate::failover::takeover::Refused {
            check: Check::Unvetted(differing(&store, &plan, planned)),
            recovery: None,
        };
        assert_eq!(refused, expected);
        assert_eq!(
            refused.local_check(),
            Some(true),
            "the host-local record's check passed ahead of the step"
        );
        assert!(matches!(takeover.next(&refused), Next::Stop));
        assert_eq!(keyed(&recorder), step_one_reads(), "two reads and no write");
        assert_eq!(shard_now(&store), shard_record(), "no ownership write");
        assert!(card.log.is_empty(), "no device command");
        let taken_over = takeover.run(&mut taking, &stored_c(), &mut card);
        assert!(
            taken_over.is_ok(),
            "the same records take over under a step that admits them"
        );
        assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
    }
}

#[test]
fn a_waiting_role_calls_the_vetting_step_in_no_view_period_that_neither_enrolls_nor_starts_a_takeover()
 {
    let refusing =
        |_: &VolumeRecord, _: &ShardRecord| Err("the step refuses every pair".to_owned());
    let unseen = store(shard_record(), with_c());
    fence_page_zero(&unseen);
    record_d(&unseen);
    let early = store(
        restart::tests::shard_record(0),
        VolumeRecord {
            pairs: with_c().pairs,
            ..with_c_and_b()
        },
    );
    fence_page_zero(&early);
    let retired = store_with_spare(shard_record(), with_c());
    flip(&retired);
    let enrolled = store(shard_record(), with_c_and_b());
    let named = store(shard_record(), with_c());
    let b_early = successor_record(b_host(), (1 << 32) | 3, 0x5b);
    let rows = [
        (
            &unseen,
            (d_host(), d_record()),
            (Role::Unnamed, false),
            "attached with no pair, its device not seen",
        ),
        (
            &enrolled,
            (b_host(), stored_b().0.unwrap()),
            (Role::Unnamed, true),
            "its pair enrolled",
        ),
        (
            &early,
            (b_host(), b_early),
            (Role::Unnamed, true),
            "attached with no pair, beside an owner at E = 0",
        ),
        (
            &retired,
            (c_host(), c_record()),
            (Role::Retired, true),
            "on the volume a flip displaced",
        ),
        (
            &named,
            (c_host(), c_record()),
            (standby_role(&named), true),
            "enrolled, with no witness and no mark",
        ),
    ];
    for (store, (host, local), (waiting, sees), arm) in rows {
        let read = role(&mut client(store), shard(), &holder_of(host));
        assert_eq!(read, Ok(waiting), "{arm}: premise");
        let (registry, now) = (own_holds(), Cell::new(0));
        let stood = stood(
            store,
            &Standby {
                vet: &refusing,
                sees: &|_| sees,
                ..standby(host, local, &registry, &now)
            },
            &mut |period, stop| {
                stop.store(period == 3, Ordering::Release);
                None
            },
            &no_persist,
        );
        assert_eq!(
            (stood.exit, stood.vets.len()),
            (Some(Exit::Stopped), 0),
            "{waiting:?}, {arm}: an arm that calls the step at each role read ends this wait as a fault"
        );
        assert_eq!(stood.calls, two_reads().repeat(2), "{waiting:?}, {arm}");
    }
    let (registry, now) = (own_holds(), Cell::new(0));
    let enrolling = stood(
        &unseen,
        &Standby {
            vet: &refusing,
            ..standby(d_host(), d_record(), &registry, &now)
        },
        &mut |period, stop| {
            stop.store(period == 3, Ordering::Release);
            None
        },
        &|_| panic!("a refused step reaches no enrollment"),
    );
    let fault = Exit::Fault(format!("{UNVETTED}: the step refuses every pair"));
    assert_eq!(
        (enrolling.exit, enrolling.vets),
        (Some(fault), vec![2]),
        "the first row's host under the same step, once it sees its device, makes its one call"
    );
}

fn limits_of(largest: u32) -> StatedLimits {
    use core::num::{NonZeroU32, NonZeroU64};
    StatedLimits {
        slots: NonZeroU64::new(64).unwrap(),
        payload_units: NonZeroU64::new(4096).unwrap(),
        reserve_units: NonZeroU64::new(1).unwrap(),
        chunk_len: NonZeroU32::new(65536).unwrap(),
        encoding: crate::storage::device::BlockWrite::Atomic,
        largest_units: NonZeroU32::new(largest).unwrap(),
        admitted: false,
    }
}

fn admitted(limits: StatedLimits) -> StatedLimits {
    StatedLimits {
        admitted: true,
        ..limits
    }
}

fn state_b(store: &Shared, limits: Option<StatedLimits>) {
    rewrite_volume(store, |volume| {
        let own = |pair: &&mut crate::failover::records::RecordedPair| pair.host == b_host();
        volume.pairs.iter_mut().find(own).unwrap().limits = limits;
    });
}

fn persist_b(key: ReservationKey) -> Result<LocalRecord, AdmissionError> {
    assert_eq!(key, stored_b().0.unwrap().pair().key, "the key of B's pair");
    Ok(stored_b().0.unwrap())
}

fn renewal() -> Vec<(bool, Key)> {
    [
        two_reads().as_slice(),
        &precondition(),
        &[(true, Key::Volume(volume_id()))],
        &written_back(),
    ]
    .concat()
}

#[test]
fn an_enrolled_standby_whose_pair_states_other_limits_writes_those_of_its_process_once() {
    let (small, large) = (limits_of(17), limits_of(62));
    for (what, recorded, stated) in [
        ("a pair enrolled with no limits", None, small),
        (
            "a process started with a lower largest record",
            Some(large),
            small,
        ),
        ("a process started with a larger one", Some(small), large),
    ] {
        for named in [false, true] {
            let store = store(shard_record(), with_c_and_b());
            fence_page_zero(&store);
            state_b(&store, recorded.map(admitted));
            if named {
                designate(&store, Some(b_host()));
            }
            let (registry, now) = (own_holds(), Cell::new(0));
            let stood = stood(
                &store,
                &Standby {
                    stated: Some(stated),
                    ..standby(b_host(), stored_b().0.unwrap(), &registry, &now)
                },
                &mut |period, stop| {
                    stop.store(period == 4, Ordering::Release);
                    None
                },
                &persist_b,
            );
            assert_eq!(stood.exit, Some(Exit::Stopped), "{what}, named {named}");
            let now_stated = volume_now(&store).stated(b_host());
            assert_eq!(now_stated, Some(admitted(stated)), "{what}, named {named}");
            assert_eq!(stood.period(1), renewal(), "{what}, named {named}");
            for period in 2..=3 {
                assert_eq!(
                    stood.period(period),
                    two_reads(),
                    "{what}, {named}, {period}"
                );
            }
            assert_eq!(stood.persists.len(), 1, "{what}, named {named}");
            assert!(stood.device == "unconnected" && commands(&registry).is_empty());
        }
    }
}

#[test]
fn a_standby_whose_pair_states_its_process_s_limits_or_whose_process_states_none_writes_nothing() {
    let small = limits_of(17);
    for (what, recorded, stated) in [
        ("equal limits", Some(admitted(small)), Some(small)),
        ("a process that states none", Some(admitted(small)), None),
    ] {
        let store = store(shard_record(), with_c_and_b());
        fence_page_zero(&store);
        state_b(&store, recorded);
        let (registry, now) = (own_holds(), Cell::new(0));
        let stood = stood(
            &store,
            &Standby {
                stated,
                ..standby(b_host(), stored_b().0.unwrap(), &registry, &now)
            },
            &mut |period, stop| {
                stop.store(period == 4, Ordering::Release);
                None
            },
            &no_persist,
        );
        assert_eq!(stood.exit, Some(Exit::Stopped), "{what}");
        assert_eq!(stood.calls, two_reads().repeat(3), "{what}");
        assert_eq!(volume_now(&store).stated(b_host()), recorded, "{what}");
    }
}

#[test]
fn a_renewal_that_loses_its_version_condition_is_written_at_the_next_role_read_beside_the_other_write()
 {
    let small = limits_of(17);
    let store = store(shard_record(), with_c_and_b());
    fence_page_zero(&store);
    let (registry, now) = (own_holds(), Cell::new(0));
    let (raced, persisted) = (store.clone(), Cell::new(0));
    let stood = stood(
        &store,
        &Standby {
            stated: Some(small),
            ..standby(b_host(), stored_b().0.unwrap(), &registry, &now)
        },
        &mut |period, stop| {
            stop.store(period == 4, Ordering::Release);
            None
        },
        &|key| {
            if persisted.replace(persisted.get() + 1) == 0 {
                rewrite_volume(&raced, |volume| {
                    let attach = crate::failover::records::EventKind::Attach;
                    volume.push(attach, d_host(), ERA).unwrap();
                });
            }
            persist_b(key)
        },
    );
    assert_eq!(stood.exit, Some(Exit::Stopped));
    let lost = [
        two_reads().as_slice(),
        &precondition(),
        &[(true, Key::Volume(volume_id()))],
    ]
    .concat();
    assert_eq!(stood.period(1), lost, "the refused write ends the call");
    assert_eq!(stood.period(2), renewal(), "the next role read's renewal");
    assert_eq!(stood.period(3), two_reads());
    let record = volume_now(&store);
    assert_eq!(record.stated(b_host()), Some(admitted(small)));
    assert!(record.live(d_host()).is_some(), "{record:?}");
}

#[test]
fn a_witness_in_the_period_of_a_renewal_starts_its_takeover_and_the_period_writes_no_limits() {
    let store = store(shard_record(), with_c());
    let registry = own_holds();
    let witness = witness_of(&store);
    let now = Cell::new(999);
    let stood = stood(
        &store,
        &Standby {
            stated: Some(limits_of(17)),
            ..standby(c_host(), c_record(), &registry, &now)
        },
        &mut |period, _| {
            assert_eq!(period, 1, "the takeover ends the wait in its first period");
            fence_owner(&store);
            Some(witness)
        },
        &no_persist,
    );
    assert_eq!(stood.exit, None);
    assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
    assert_eq!(stood.tenure, Some(Target::of(&shard_now(&store))));
    assert_eq!(volume_now(&store).stated(c_host()), None);
}

#[test]
fn a_renewal_whose_vetting_step_refuses_writes_its_limits_unadmitted_once_and_ends_the_wait() {
    type Step<'s> = &'s dyn Fn(&VolumeRecord, &ShardRecord) -> Result<(), String>;
    let (small, large) = (limits_of(17), limits_of(62));
    let refusing: Step<'_> = &|_, _| Err("the step refuses".to_owned());
    let unwinding: Step<'_> = &|_, _| panic!("the vetting step unwinds");
    let fault = Exit::Fault(format!("{UNVETTED}: the step refuses"));
    let store = store(shard_record(), with_c_and_b());
    fence_page_zero(&store);
    state_b(&store, Some(admitted(small)));
    designate(&store, Some(b_host()));
    let rows = [
        (
            "a step that unwinds",
            unwinding,
            Exit::Rerun(Rerun::Unwound),
            admitted(small),
            false,
        ),
        ("the first refusal", refusing, fault.clone(), large, true),
        ("the next start's", refusing, fault, large, false),
    ];
    for (case, vet, exit, stated, writes) in rows {
        let (registry, now) = (own_holds(), Cell::new(0));
        let stood = stood(
            &store,
            &Standby {
                stated: Some(large),
                vet,
                ..standby(b_host(), stored_b().0.unwrap(), &registry, &now)
            },
            &mut |period, stop| {
                stop.store(period == 4, Ordering::Release);
                None
            },
            &persist_b,
        );
        assert_eq!(stood.exit, Some(exit), "{case}");
        assert_eq!(stood.vets, [2], "{case}: one call, behind the role read");
        let issued = match writes {
            true => renewal(),
            false => two_reads(),
        };
        assert_eq!(stood.calls, issued, "{case}");
        assert_eq!(stood.persists.len(), usize::from(writes), "{case}");
        let now_stated = volume_now(&store).stated(b_host());
        assert_eq!(now_stated, Some(stated), "{case}");
        let able = now_stated.is_some_and(|stated| stated.holds(&admitted(large)));
        assert!(
            !able,
            "{case}: an owner of the process's limits reads a target that holds"
        );
    }
}

/// What one takeover through the production wait left, for a case of another module.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Took {
    /// The wait's exit, `None` where the wait returned a tenure.
    pub(super) exit: Option<Exit>,
    /// The target of the tenure the wait returned.
    pub(super) tenure: Option<Target>,
    /// The class of the refusal that ended the wait.
    pub(super) class: Option<super::recover_tests::Class>,
    /// The typed cause of the wait's end.
    pub(super) cause: Option<Cause>,
    /// What the fencer released, as [`Stood::device`] names it.
    pub(super) device: &'static str,
    /// The keys of the wait's store writes, in order.
    pub(super) writes: Vec<Key>,
    /// The kind, the outcome, the check and the next step of the volume's recovery part behind the wait.
    pub(super) recovery: (
        Option<crate::failover::report::RecoveryKind>,
        Option<crate::failover::report::RecoveryOutcome>,
        Option<RecoveryCheck>,
        Option<RecoveryNext>,
    ),
}

/// A fencing clock of one microsecond a reading that runs `hook` once, at its first reading behind the first
/// reservation command of the takeover it times.
struct BehindFirst<'h> {
    registry: &'h Control,
    /// The commands the table had logged ahead of the takeover.
    logged: usize,
    now: Ticking,
    hook: &'h dyn Fn(),
    ran: Cell<bool>,
}

impl ServingClock for BehindFirst<'_> {
    fn now_us(&self) -> Option<u64> {
        let submitted = self.registry.borrow().log.len() > self.logged;
        if submitted && !self.ran.replace(true) {
            (self.hook)();
        }
        self.now.now_us()
    }
}

/// One takeover by the host of `identity` through the production wait over `store` and `registry`, on a
/// nomination of the stored record's `(g, owner, E)` in the first view period. The fencer's connect, behind the
/// takeover's acknowledged compare-and-swap, returns the attach error `refused` where one is given. `behind` runs
/// once, at the fencing clock's first reading behind the takeover's first reservation command. C's wait starts
/// unsettled, as the first run of its supervisor does, and the former owner's settled, behind a tenure of its own that
/// served.
pub(super) fn takes_over(
    (store, registry): (&Shared, &Control),
    identity: super::recover_tests::Identity,
    refused: Option<crate::storage::SpdkAttachError>,
    behind: Option<&dyn Fn()>,
) -> Took {
    let (witness, now) = (witness_of(store), Cell::new(0));
    let clock = behind.map(|hook| BehindFirst {
        registry,
        logged: registry.borrow().log.len(),
        now: Ticking::default(),
        hook,
        ran: Cell::new(false),
    });
    let run = Standby {
        refused,
        unsettled: identity.host == c_host(),
        clock: clock.as_ref().map(|clock| clock as &dyn ServingClock),
        ..standby(identity.host, (identity.local)(), registry, &now)
    };
    stood(store, &run, &mut |_, _| Some(witness), &no_persist).took()
}

/// One production wait of the host of `identity` over `store` and `registry` on the seconds of a case. It publishes
/// to the cell of `link`, takes its nominations from the inbox there, and reads its clock from `now`, which `second`
/// moves. `second` runs once in each view period, ahead of the period's role read, and answers whether the wait
/// stops there. The fencer's connect, behind a takeover's acknowledged compare-and-swap, returns the attach error
/// `refused` where one is given. Beside what the wait left come the nominations that its own calls of
/// [`Signals::nominations`] returned, in order: one that the wait never asks for stays in the inbox and is not
/// among them.
pub(super) fn waits_on(
    (store, registry): (&Shared, &Control),
    identity: super::recover_tests::Identity,
    refused: Option<crate::storage::SpdkAttachError>,
    (link, now): (&super::Link, &Cell<u64>),
    second: &mut dyn FnMut() -> bool,
) -> (Took, Vec<Revalidated>) {
    let handed = RefCell::new(Vec::new());
    let nominations = |_| {
        let witness = link.inbox.nomination();
        handed.borrow_mut().extend(witness);
        witness
    };
    let run = Standby {
        refused,
        link: Some(link),
        sends: Some(&nominations),
        ..standby(identity.host, (identity.local)(), registry, now)
    };
    let mut script = |_, stop: &AtomicBool| {
        stop.store(second(), Ordering::Release);
        None
    };
    let took = stood(store, &run, &mut script, &no_persist).took();
    (took, handed.take())
}

/// What C's wait published, each status at the second its agent takes it, and the second of the wait's end with its
/// exit.
pub(super) type Waited = (Vec<(u64, super::link::Status)>, (u64, Option<Exit>));

/// C's production wait over `store`, with a view period of two seconds and no nomination. It starts unsettled, as the
/// first run of a supervisor does. The seconds count from its first role read, which falls in second 1. `acts` runs
/// behind each role read with the second it falls in and the stop flag.
pub(super) fn waits(store: &Shared, acts: &mut dyn FnMut(u64, &AtomicBool)) -> Waited {
    let (registry, now, link) = (own_holds(), Cell::new(0), super::Link::default());
    // The wait reads its role at the end of each view period, so its first read stands two seconds behind its start.
    let second = || (now.get() / super::duties::STATUS_US).saturating_sub(1);
    let taken = RefCell::new(Vec::new());
    let takes = |_| {
        let status = link.status.take();
        taken
            .borrow_mut()
            .extend(status.map(|status| (second(), status)));
    };
    let run = Standby {
        link: Some(&link),
        slices: 2,
        on_wait: Some(&takes),
        unsettled: true,
        ..standby(c_host(), c_record(), &registry, &now)
    };
    let mut script = |period, stop: &AtomicBool| {
        if period > 1 {
            acts(second(), stop);
        }
        None
    };
    let exit = stood(store, &run, &mut script, &no_persist).exit;
    (taken.into_inner(), (second(), exit))
}

/// The store behind a planned handoff: the restart fixture's owner bumps the takeover fixture's record, which names C
/// standby, and its transfer write hands the shard to C. The record then names C owner at `E = 6` with no standby.
fn handed_off() -> Shared {
    use crate::storage::Session;
    use crate::storage::store::Outgoing;
    let store = store(shard_record(), with_c());
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let session = Session::activate(owner.bump(&read).unwrap()).unwrap();
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let gate = StandbyGate::qualified();
    (owner.transfer(&gate, &read, &Outgoing::of(&session), c_host())).unwrap();
    store
}

/// Names the former owner standby at the target of `store`'s record, through the store client, and marks the record's
/// owner, the handoff's target, as fenced.
fn designate_former_owner(store: &Shared) {
    let mut reconciler = client(store);
    let read = reconciler.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let target = Target::of(read.value());
    (reconciler.designate(&read, target, owner_host())).unwrap();
    fence_owner(store);
}

/// The handoff's target raises the `E` of `store`'s record, which names it owner, as its restart does ahead of its
/// Register; where another host has taken the record since, that host does.
fn target_raises(store: &Shared) {
    let mut target = client(store);
    let read = target.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    target.bump(&read).unwrap();
}

/// One wait of the former owner over `store` and `registry`, as the run of process `pid` on a clock that reads `at`,
/// which finds the volume's recovery status `found` and takes
/// what `nominate` returns in each view period, and the statuses taken from its link's cell, in order. The cell is read
/// once behind the wait's return, as a reader that comes late finds it. With `sampled` it is also taken at each period
/// signal and at each call of the vetting step. That step runs behind a role read's publication and ahead of the
/// takeover the read starts, and once more inside the started takeover, ahead of its write. A status that a later one
/// replaced between two takes is not among them. At its first call the step runs `behind_read`, which so stands between
/// the role read and the takeover's own reads. A stop request in the third period ends a wait that nothing ended
/// before it.
fn former_owner_waits(
    store: &Shared,
    registry: &Control,
    (pid, at): (u32, u64),
    found: crate::failover::report::RecoveryStatus,
    sampled: bool,
    nominate: &dyn Fn() -> Option<Revalidated>,
    behind_read: impl FnOnce(),
) -> (Stood, Vec<super::Status>) {
    let (now, link) = (Cell::new(at), super::Link::default());
    let published = RefCell::new(Vec::new());
    let behind_read = Cell::new(Some(behind_read));
    let take = || published.borrow_mut().extend(link.status.take());
    let sample = || {
        if sampled {
            take();
        }
    };
    let run = Standby {
        link: Some(&link),
        found,
        on_wait: Some(&|_| sample()),
        vet: &|_, _| {
            sample();
            if let Some(behind_read) = behind_read.take() {
                behind_read();
            }
            Ok(())
        },
        pid,
        ..standby(owner_host(), local_record(), registry, &now)
    };
    let mut script = |period: u32, stop: &AtomicBool| {
        stop.store(period == 3, Ordering::Release);
        nominate()
    };
    let waited = stood(store, &run, &mut script, &no_persist);
    take();
    (waited, published.take())
}

/// The former owner's restart over `store` and `registry`, from the volume's recovery status `left`: whether its tenure
/// went through the lineage arm and the tenure's `E`, or the exit of a restart that acquired none; and the status's
/// recovery part [`AGE_US`] behind the restart's start, with whether it holds a recovery slot.
fn former_owner_restarts(
    store: &Shared,
    registry: &Control,
    mut left: crate::failover::report::RecoveryStatus,
) -> (Result<(bool, u32), Exit>, (Recovery, bool)) {
    use super::recover::Recovery as Recovered;
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let (disk, _control) = super::recover_tests::driver(registry);
    let recovered = super::recover_tests::recovered_on(
        Role::Restart,
        store,
        disk,
        &arena,
        &clock,
        Box::new(ZeroClock),
        (&mut left, 150),
    );
    let end = match recovered {
        Recovered::Tenure(tenure) => Ok((tenure.lineage(), tenure.target().attempts)),
        Recovered::Ended(ended) => Err(ended.exit),
        Recovered::Waits => panic!("a restart role waits"),
    };
    (end, (left.recovery(150 + AGE_US), left.holds_slot()))
}

/// The owner, the standby and the `E` of `store`'s shard record.
fn named(store: &Shared) -> (Host, Option<Host>, u32) {
    let record = shard_now(store);
    (record.owner, record.standby, record.attempts)
}

/// Each registrant of the reservation table, in table order, with whether it holds the reservation.
fn registrants(registry: &Control) -> Vec<(crate::failover::evidence::Pair, bool)> {
    (registry.borrow().entries.iter())
        .map(|entry| (entry.pair, entry.holder))
        .collect()
}

/// A recovery part with every field absent, each written out here, so that it rests on no constant of the report's.
const NO_PART: Recovery = Recovery {
    kind: None,
    outcome: None,
    check: None,
    next: None,
    store: None,
    attempts: None,
    age_us: None,
};

/// The former owner of a shard it handed off, designated standby again with the handoff's target marked as fenced
/// behind the designation, takes the shard back through its wait. The arms differ in where the target stopped. In
/// `short` it stopped ahead of its bump, and in `registered` behind its registration, so the former owner's own pair
/// still holds the reservation. Its takeover then writes the record, refuses on its own holder and reruns, and the
/// restart behind it acquires the tenure as the second attempt of one recovery status. In `preempted`, the control, the
/// target holds the reservation, and the takeover itself ends in the tenure.
#[test]
fn a_former_owner_designated_behind_a_handoff_takes_the_shard_back_through_its_wait() {
    use crate::failover::report::{RecoveryKind, RecoveryOutcome, RecoveryStatus};
    let (a, c) = (own(), c_pair());
    for (arm, bumped, table, attempts) in [
        ("short", false, vec![(a, true)], 6),
        ("registered", true, vec![(a, true), (c, false)], 7),
        ("preempted", true, vec![(c, true)], 7),
    ] {
        let store = handed_off();
        if bumped {
            target_raises(&store);
        }
        designate_former_owner(&store);
        let row = |&(pair, holds): &_| registrant(pair, if pair == a { 1 } else { 2 }, holds);
        let registry = shared_table(table.iter().map(row).collect());
        assert_eq!(
            (named(&store), registrants(&registry)),
            ((c_host(), Some(owner_host()), attempts), table.clone()),
            "{arm}: the record and the table ahead of the wait"
        );
        let rows = registrants(&registry);
        let target = rows.iter().find(|(pair, _)| *pair == c);
        let stopped = match arm {
            "short" => None,
            "registered" => Some(false),
            _ => Some(true),
        };
        assert_eq!(
            target.map(|(_, holds)| *holds),
            stopped,
            "premise: {arm}: whether the target is registered, and holds"
        );

        // [`c_standing`] gives the status of the standby that the record names, which is the former owner here.
        let (standing, witness) = (c_standing(&store), witness_of(&store));
        let (waited, published) = former_owner_waits(
            &store,
            &registry,
            (7, 0),
            RecoveryStatus::NO_ATTEMPT,
            true,
            &|| Some(witness),
            || (),
        );
        let refused = arm != "preempted";
        let class = (RecoveryCheck::Holder, RecoveryNext::Restart);
        assert_eq!(
            (
                waited.exit,
                waited.class,
                waited.tenure.map(|tenure| (tenure.owner, tenure.attempts)),
                waited.device
            ),
            (
                refused.then_some(Exit::Rerun(Rerun::Takeover)),
                refused.then_some(class),
                (!refused).then_some((owner_host(), attempts + 1)),
                "driver"
            ),
            "{arm}: the wait's end"
        );
        let issued: &[_] = match refused {
            true => &["report"],
            false => &["report", "register", "lineage", "report"],
        };
        // The two writes of coverage pages that follow the shard record's in the arm `preempted` are not counted here.
        let written = writes(&waited.calls);
        let shard_writes = written.iter().filter(|key| **key == Key::Shard(shard()));
        assert_eq!(
            (commands(&registry), shard_writes.count(), waited.periods),
            (issued.to_vec(), 1, 1),
            "{arm}: the wait's device commands, shard writes and periods"
        );
        let holder = Cause::Takeover(Check::Holder(crate::storage::HolderRefusal::Own));
        let text = "takeover::Check::Holder refusal=Own".to_owned();
        assert_eq!(
            waited.cause.map(|cause| (cause.to_string(), cause)),
            refused.then_some((text, holder)),
            "{arm}: the wait's cause with its text"
        );
        let next = role(&mut client(&store), shard(), &holder_of(owner_host()));
        let behind = if refused {
            table.clone()
        } else {
            vec![(a, true)]
        };
        assert_eq!(
            (named(&store), next, registrants(&registry)),
            (
                (owner_host(), None, attempts + 1),
                Ok(Role::Restart),
                behind
            ),
            "{arm}: the record, the former owner's role and the table behind the wait"
        );
        let part = match refused {
            true => Recovery {
                check: Some(class.0),
                next: Some(class.1),
                ..takeover_part(RecoveryOutcome::Refused, 1)
            },
            false => takeover_part(RecoveryOutcome::Completed, 1),
        };
        assert_eq!(
            (waited.recovery, waited.status.holds_slot()),
            (part, refused),
            "{arm}: the recovery status the wait left"
        );
        assert_eq!(
            published,
            [standing],
            "{arm}: the statuses the link's cell held"
        );
        assert_eq!(
            published[0]
                .entry
                .map(|entry| (entry.tenure, entry.recovery)),
            Some((None, NO_PART)),
            "{arm}: that status's entry holds no tenure and no field of a recovery part"
        );
        if !refused {
            continue;
        }

        let (end, left) = former_owner_restarts(&store, &registry, waited.status);
        assert_eq!(
            (
                end,
                commands(&registry),
                named(&store),
                registrants(&registry)
            ),
            (
                Ok((false, attempts + 2)),
                vec!["report", "report", "preempt", "report"],
                (owner_host(), None, attempts + 2),
                table
            ),
            "{arm}: the restart's end, with the takeover's command ahead of its own"
        );
        let part = Recovery {
            kind: Some(RecoveryKind::Restart),
            ..takeover_part(RecoveryOutcome::Completed, 2)
        };
        assert_eq!(left, (part, false), "{arm}: the restart's recovery status");
    }
}

/// A former owner whose takeover write ends with an unknown outcome leaves in its link's cell the standby's own status
/// with no recovery part, so the alarm row for an unknown recovery write fires on nothing over that status's entry.
/// The expected status takes its part from the report's own constant, so the entry taken from the cell is also read by
/// itself: no tenure, and each field of its recovery part absent, the count of attempts among them.
/// Where the write did not commit, the record still names the handoff's target, which raises its `E` here before the
/// next wait. The recovery status that the first wait left keeps the whole target the takeover aimed at, its owner
/// among it, and the case reads it in every arm ahead of what follows the wait: where the write committed, a read
/// behind the write names the former owner, which is not that target. In one arm that is not the target of the role
/// read: the nomination names B at one `E` above C's, the record moves to B between the role read and the takeover's
/// own reads, and B is the one that raises its `E`. In one arm the record passes from C to B between the two waits, at
/// one `E` above C's, so the target of the next wait's takeover has another owner than the one saved, and not its `E`
/// alone. The next wait is another run on a later reading of the clock: its status names that run by its process and
/// its incarnation, is sampled at that reading, and gives the attempt's age from the first wait's reading, which is
/// another figure. That status carries the unknown write at the target the takeover aimed at, and not at the raised
/// one, and the row fires once over its entry; the wait takes the shard over in the record at the fence's mark, with no
/// nomination, saves the raised target for it and reruns on its own holder as the second attempt. Where the write
/// committed, the record names the former owner, and its restart acquires the tenure as the second attempt; the row
/// fires once over an entry of the owner's role in the phase `Recovering` that carries the attempt's part. Each arm
/// runs with the cell taken through the wait, and the arms in which the record stays once more with the cell read
/// behind its return alone.
///
/// The firings read two kinds of entry. Over a wait's status it is the entry that the status carries, with the status's
/// own phase and exit label stamped on it. Over the committed write it is an entry that this case builds: its phase is
/// the case's, it holds no exit label, and no published status is its source. Neither runs the agent's seal.
#[test]
fn a_takeover_write_of_unknown_outcome_leaves_the_wait_s_entry_without_its_recovery_part() {
    use crate::failover::report::alarm_tests::fired_on_entries;
    use crate::failover::report::tests::bare;
    use crate::failover::report::{
        RecordedRole, RecoveryKind, RecoveryOutcome, RecoveryStatus, StoreClass, VolumeEntry,
    };
    use crate::net::ownership::{ActivatedEpoch, ShardGeneration};
    // The entry of `status` with the phase and the exit label that the status holds beside it.
    let stamped = |status: super::Status| {
        let entry = status
            .entry
            .expect("a waiting standby's status has an entry");
        VolumeEntry {
            phase: Some(status.phase),
            ended: status.ended,
            ..entry
        }
    };
    let fires = |entry: VolumeEntry| fired_on_entries("unknown-recovery-write", &[entry]);
    // The run that a status names, by its two fields, which `Status::idle` writes for the code and for this case alike.
    let ran_as = |status: super::Status| (status.pid, status.incarnation.get());
    for (arm, commit, sampled, moved, passed) in [
        ("lost", false, true, false, false),
        ("landed", true, true, false, false),
        ("lost, read at the end", false, false, false, false),
        ("landed, read at the end", true, false, false, false),
        (
            "lost, at a newer target than the role read's",
            false,
            true,
            true,
            false,
        ),
        (
            "lost, with another owner ahead of the next wait",
            false,
            true,
            false,
            true,
        ),
    ] {
        let store = handed_off();
        designate_former_owner(&store);
        // The handoff's target stopped ahead of its registration, so the former owner's pair is the table's one row.
        let registry = shared_table(vec![registrant(own(), 1, true)]);
        let (standing, read) = (c_standing(&store), witness_of(&store));
        // The role read sees C at `E = 6`. Where the record moves, the nomination names B at `E = 7`, and the record
        // comes to name B so, attached and marked as fenced, between that read and the takeover's own.
        let (owner, attempts) = if moved { (b_host(), 7) } else { (c_host(), 6) };
        let target = Target {
            owner,
            attempts,
            ..read.target
        };
        let witness = Revalidated { target, ..read };
        let (waited, published) = former_owner_waits(
            &store,
            &registry,
            (7, 100),
            RecoveryStatus::NO_ATTEMPT,
            sampled,
            &|| Some(witness),
            || {
                if moved {
                    attach_b(&store);
                    rewrite(&store, |record| ShardRecord {
                        owner,
                        attempts,
                        ..record
                    });
                    fence_owner(&store);
                }
                // The takeover's step-1 reads pass; its write times out.
                for pass in [Arm::Pass; 2] {
                    store.schedule(pass);
                }
                store.schedule(Arm::Timeout { commit });
            },
        );
        let rerun = Some(Exit::Rerun(Rerun::Takeover));
        let class = (RecoveryCheck::TakeOver, RecoveryNext::Restart);
        assert_eq!(
            (
                waited.exit,
                waited.class,
                waited.device,
                commands(&registry)
            ),
            (rerun.clone(), Some(class), "unconnected", vec![]),
            "{arm}: the wait's end"
        );
        let unknown = Recovery {
            check: Some(class.0),
            next: Some(class.1),
            store: Some(StoreClass::Unknown),
            ..takeover_part(RecoveryOutcome::Refused, 1)
        };
        assert_eq!(
            (waited.recovery, waited.status.holds_slot()),
            (unknown, true),
            "{arm}: the recovery status the wait left"
        );
        assert_eq!(
            published,
            [standing],
            "{arm}: the statuses the link's cell held"
        );
        assert_eq!(
            published[0]
                .entry
                .map(|entry| (entry.tenure, entry.recovery)),
            Some((None, NO_PART)),
            "{arm}: that status's entry holds no tenure and no field of a recovery part"
        );
        assert_eq!(
            ran_as(published[0]),
            (7, 8),
            "{arm}: the run that the status names"
        );
        assert_eq!(
            fires(stamped(published[0])),
            0,
            "{arm}: the row over the entry of the wait that ran the takeover"
        );
        let next = role(&mut client(&store), shard(), &holder_of(owner_host()));
        let (record, held) = match commit {
            true => ((owner_host(), None, 7), Role::Restart),
            false => ((owner, Some(owner_host()), attempts), standby_role(&store)),
        };
        assert_eq!(
            (named(&store), next),
            (record, Ok(held)),
            "{arm}: the record and the former owner's role behind the wait"
        );
        // The recovery status keeps the whole target that the takeover aimed at, which is the nomination's: not the one
        // that the role read gave, where the record moved, and not the one that a read behind the write gives, which
        // names the former owner where the write landed. It is read here in every arm: the restart of a landed write
        // replaces the attempt, and the next wait's entry shows that target's `g` and `2E` alone.
        let kept = |status: RecoveryStatus| status.takeover(0).map(|(_, target)| target);
        assert_eq!(
            kept(waited.status),
            Some(target),
            "{arm}: the target that the recovery status kept"
        );
        if commit {
            let carried = VolumeEntry {
                volume: volume_id(),
                shard: shard(),
                phase: Some(Phase::Recovering),
                recovery: waited.recovery,
                ..bare(volume_id().as_str(), RecordedRole::Owner)
            };
            assert_eq!(
                fires(carried),
                1,
                "{arm}: the row over an entry the case builds around the attempt"
            );
            let part = Recovery {
                kind: Some(RecoveryKind::Restart),
                ..takeover_part(RecoveryOutcome::Completed, 2)
            };
            assert_eq!(
                former_owner_restarts(&store, &registry, waited.status),
                (Ok((false, 8)), (part, false)),
                "{arm}: the restart's end"
            );
            continue;
        }

        // Ahead of the next wait the record's `E` rises by one: under the owner that the takeover aimed at, or, where
        // the record passes on, under B, attached and marked as fenced as where the record moves inside the first wait.
        let raised = if passed {
            attach_b(&store);
            rewrite(&store, |record| ShardRecord {
                owner: b_host(),
                attempts: attempts + 1,
                ..record
            });
            fence_owner(&store);
            Target {
                owner: b_host(),
                attempts: attempts + 1,
                ..target
            }
        } else {
            target_raises(&store);
            Target {
                attempts: attempts + 1,
                ..target
            }
        };
        // The next wait is another run, of process 8, and its clock reads 700 where the first wait's read 100.
        let (next, published) = former_owner_waits(
            &store,
            &registry,
            (8, 700),
            waited.status,
            sampled,
            &|| None,
            || (),
        );
        // The status names the target that the wait's own role read gives, the raised one under the owner that the
        // record names by then, and is sampled at that read.
        // Its entry names the target the takeover aimed at by its tenure of `g = 3` and `2E`, and the age of that
        // takeover's attempt, which started at the first wait's reading of 100.
        let entry = VolumeEntry {
            tenure: ShardGeneration::new(3).zip(ActivatedEpoch::new(2 * attempts)),
            recovery: Recovery {
                age_us: Some(600),
                ..unknown
            },
            ..standing.entry.expect("a standby's status has an entry")
        };
        let carrying = super::Status {
            target: Some(raised),
            entry: Some(entry),
            sampled_us: Some(700),
            ..super::Status::idle(shard(), volume_id(), run(8), Phase::Standby)
        };
        assert_eq!(
            published,
            [carrying],
            "{arm}: the next wait's one status, with the unknown write at the target the takeover aimed at"
        );
        assert_eq!(
            ran_as(published[0]),
            (8, 9),
            "{arm}: the run that the next wait's status names"
        );
        assert_eq!(
            fires(stamped(published[0])),
            1,
            "{arm}: the row over that status's entry"
        );
        // A takeover preempts another host's registration only, so one whose first Report shows its own pair holding
        // refuses behind its write, and the wait reruns.
        let class = (RecoveryCheck::Holder, RecoveryNext::Restart);
        let holder = Cause::Takeover(Check::Holder(crate::storage::HolderRefusal::Own));
        assert_eq!(
            (next.exit, next.class, next.cause, next.tenure),
            (rerun, Some(class), Some(holder), None),
            "{arm}: the next wait's end"
        );
        assert_eq!(
            (commands(&registry), next.periods, named(&store)),
            (vec!["report"], 1, (owner_host(), None, attempts + 2)),
            "{arm}: the next wait's commands and periods, and the record behind it"
        );
        let part = Recovery {
            check: Some(class.0),
            next: Some(class.1),
            ..takeover_part(RecoveryOutcome::Refused, 2)
        };
        assert_eq!(
            (next.recovery, next.status.holds_slot()),
            (part, true),
            "{arm}: the recovery status the next wait left"
        );
        assert_eq!(
            kept(next.status),
            Some(raised),
            "{arm}: the target that the next wait's takeover saved"
        );
    }
}

#[path = "standby_listing_tests.rs"]
mod listing;
