use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use super::super::AbortOnUnwind;
use super::super::cell::binding::{
    Binder, HeldLog, Host, Manifest, OwnerLock, Recorded, Resolved, Unbound,
};
use super::super::cell::commands::{
    self, Hand, Kind, Owner, Put, Var, held_last, open_published, own_euid, refusal, relinquished,
    taken, told,
};
use super::super::cell::device::{
    Spdk, Teardown, arena, finish, no_iommu_allowed, reported, unbound,
};
use super::super::cell::exercise::{Exercise, USAGE, composing, in_host_time, last_start};
use super::super::cell::inputs::Base;
use super::super::cell::measure::{
    Ahead, Left, Reads, Steps, Stopped, Unlocated, Untenured, clock_us, kernel_node,
};
use super::super::cell::ops::Op;
use super::super::cell::owner::{Cpus, OpenRecord, Opened, Refused, Shape};
use super::super::cell::rules::Composition;
use super::super::cell::tools::sha256_of;
use super::super::cell::units::{Systemd, unit_name};
use super::instants::{self, Armed, Given};
use super::owner::{BOUNDS, Direct, Gated, Tenured, boot_ticks, limits};
use super::sizing::{self, Pattern};
use crate::failover::evidence::Pair;
use crate::failover::record::Binding;
use crate::failover::restart::LocalSource;
use crate::native::Environment;
use crate::net::serving::Serving;
use crate::storage::owner_fixture::TestPlatform;

const VERSION_BYTES: usize = 8;

pub(crate) const OWNER_CASE: &str = "storage::device::spdk::hardware_tests::gated::commands::owner";

pub(super) fn usage(why: &str) -> i32 {
    told(format_args!("{why}\n{USAGE}"));
    2
}

/// `Cased` is the binder of the gated cases with what its start was given of the cycle's crash, which the start
/// hands its owner's unit.
pub(crate) struct Cased(pub(crate) Binder, pub(crate) Given);

pub(crate) fn ebs(binder: Binder, _: Option<&str>) -> Result<Box<dyn Owner>, String> {
    Ok(Box::new(Cased(binder, Given::default())))
}

/// The pair a gated open demands of the state directory's host-local record, and issues its reservation commands
/// as: the gate fixture's own pair.
pub(crate) fn demanded() -> Pair {
    crate::storage::gate_fixture::own()
}

impl Reads for Cased {
    fn host(&self) -> &Host {
        Reads::host(&self.0)
    }

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String> {
        Reads::held(&self.0, lock, pair)
    }

    fn resolved(&self, serial: &str) -> Result<Resolved, String> {
        Reads::resolved(&self.0, serial)
    }

    fn located(&self, serial: &str) -> Result<Resolved, Unlocated> {
        Reads::located(&self.0, serial)
    }
}

impl Steps for Cased {
    fn attached(&self, kind: &str) -> Result<(), String> {
        Steps::attached(&self.0, kind)
    }

    fn state_dir(&self) -> &Path {
        Steps::state_dir(&self.0)
    }

    fn bind(
        &self,
        serial: &str,
        manifest: &Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<Recorded>, Unbound> {
        Steps::bind(&self.0, serial, manifest, allow_no_iommu)
    }

    fn bound(
        &self,
        state: &Path,
        binding: &Recorded,
        boot: &str,
        cpus: Option<Cpus>,
    ) -> Result<(OwnerLock, Environment), Untenured> {
        Steps::bound(&self.0, state, binding, boot, cpus)
    }

    fn release(
        &self,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
    ) -> Result<Recorded, String> {
        Steps::release(&self.0, serial, whole, left)
    }
}

impl Owner for Cased {
    fn admitted(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
        serial: &str,
        whole: Option<&Recorded>,
    ) -> Result<Recorded, Refused> {
        Owner::admitted(&self.0, lock, pair, serial, whole)
    }

    fn case(&self) -> &'static str {
        OWNER_CASE
    }

    fn passed(&self) -> Vec<(String, String)> {
        let mut passed = Owner::passed(&self.0);
        passed.extend(self.1.passed());
        passed
    }

    fn read_names(&self) -> Vec<String> {
        let mut names = Owner::read_names(&self.0);
        names.extend(Given::names());
        names
    }

    fn recorded_serial(&self) -> Result<Option<String>, String> {
        Owner::recorded_serial(&self.0)
    }

    fn release_within(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
        ahead: Ahead<'_>,
    ) -> Result<Recorded, String> {
        Owner::release_within(&self.0, lock, serial, whole, left, ahead)
    }

    fn waits_behind_its_bind(&self) -> bool {
        Owner::waits_behind_its_bind(&self.0)
    }
}

pub(crate) struct Records<'r> {
    pub(crate) host: &'r crate::bind::Host,
    pub(crate) metadata: &'r dyn crate::bind::Metadata,
}

struct Unanswered;

impl crate::bind::Metadata for Unanswered {
    fn get(&self, _: &str) -> std::io::Result<String> {
        Err(std::io::ErrorKind::NotConnected.into())
    }
}

/// The local source of a gated tenure over `lock`. Its read refuses a record whose binding differs from the
/// one [`local_binding`] gives, or whose key's incarnation differs from the demanded pair's; the tenure's
/// preflight compares the whole pair.
pub(crate) fn local_records<'r>(
    lock: &'r crate::bind::OwnerLock,
    records: &Records<'r>,
) -> crate::bind::FreshRecords<'r> {
    crate::bind::FreshRecords {
        lock,
        host: records.host,
        metadata: records.metadata,
        binding: local_binding(lock),
        key: demanded().key,
    }
}

/// The binding a gated tenure demands of the local record: the record's own, its attachment included, where
/// the record reads and its instance and volume are the locked mappings file's; else the mappings file's
/// instance and volume, each empty where the file gives none, with an empty attachment, which no record holds.
/// So the tenure compares a record's attachment with nothing but itself.
pub(crate) fn local_binding(lock: &crate::bind::OwnerLock) -> Binding {
    let mappings = lock.mappings().ok();
    let volume = (mappings
        .as_ref()
        .and_then(|mappings| mappings.nvme.as_ref()))
    .map(|nvme| nvme.volume.clone());
    let mapped = Binding {
        instance: (mappings.map(|mappings| mappings.instance)).unwrap_or_default(),
        volume: volume.unwrap_or_default(),
        attachment: String::new(),
    };
    match LocalSource::local(lock) {
        Ok(record)
            if (
                record.binding().instance.as_str(),
                record.binding().volume.as_str(),
            ) == (mapped.instance.as_str(), mapped.volume.as_str()) =>
        {
            record.binding().clone()
        }
        _ => mapped,
    }
}

pub(crate) fn counted(pattern: &super::super::cell::pattern::Pattern) -> Pattern {
    let count = |op| pattern.steps().filter(|act| act.op == op).count() as u64;
    Pattern {
        fills: count(Op::Fill),
        invalidations: count(Op::Invalidate),
    }
}

/// `carried` returns the tenure's pattern once the sizing and the storage carry it: the workload's acts, and beside
/// `streaming` the stream's refills that `crash` counts.
pub(crate) fn carried(
    exercise: &Exercise,
    workload_sha256: &str,
    crash: &Given,
    cpus: Option<Cpus>,
) -> Result<Pattern, String> {
    exercise.supported_under(Composition::Cache { named: None })?;
    let workload = commands::admitted_workload(exercise)?;
    if sha256_of(&workload) != workload_sha256 {
        return Err(format!(
            "{}: the workload changed behind its first read",
            super::super::cell::inputs::Reader::name("WORKLOAD")
        ));
    }
    let (acts, shape) = exercise.shaped(&workload, cpus)?;
    if let Some(short) = (shape.classes.iter()).find(|class| class.staged() < VERSION_BYTES) {
        return Err(format!(
            "the sizing: a class of {} bytes; a gated class holds at least {VERSION_BYTES}",
            short.staged()
        ));
    }
    let pattern = (crash.refills(&acts))
        .and_then(|refills| counted(&acts).refilling(refills))
        .ok_or("the sizing: the stream's refills pass u64")?;
    let sized =
        sizing::sized(&shape, pattern, &BOUNDS).map_err(|why| format!("the sizing: {why}"))?;
    sizing::storage(&shape, pattern, &sized.layout).map_err(|why| format!("the sizing: {why}"))?;
    Ok(pattern)
}

fn owner_command(var: Var<'_>) -> i32 {
    owner_of(var, &ebs)
}

pub(crate) fn owner_of(var: Var<'_>, kind: Kind<'_>) -> i32 {
    let host = crate::bind::Host::system();
    let imds = crate::bind::Imds::connect(60);
    let metadata: &dyn crate::bind::Metadata = match &imds {
        Ok(imds) => imds,
        Err(error) => {
            told(format_args!("the instance metadata: {:?}", error.kind()));
            &Unanswered
        }
    };
    let records = Records {
        host: &host,
        metadata,
    };
    let caller = (0, (own_euid(), &Host::system()));
    owner_under(var, caller, kind, &records)
}

pub(crate) fn owner_under(
    var: Var<'_>,
    caller: (u32, (u32, &Host)),
    kind: Kind<'_>,
    records: &Records<'_>,
) -> i32 {
    let crash = match Given::read(var) {
        Ok(crash) => crash,
        Err(why) => return usage(&why),
    };
    commands::owner_by(var, caller, kind, |exercise, given, binder| {
        served(exercise, given, binder, (records, &crash))
    })
}

/// `served` runs the tenure of start `ordinal` under the watch of its instant. The unit's variables state the
/// instant, and the state directory's open records state whether an earlier start of the cycle stands. It lodges
/// the start's armed record ahead of the tenure and exits 2 where that record is not confirmed, so no accepted
/// open of a start with an instant stands without its armed record.
pub(crate) fn served(
    exercise: &Exercise,
    (ordinal, loaded, shape): (u64, (&str, &str), &Shape),
    binder: &dyn Owner,
    (records, crash): (&Records<'_>, &Given),
) -> i32 {
    let pattern = match carried(exercise, loaded.1, crash, shape.cpus) {
        Ok(pattern) => pattern,
        Err(why) => return usage(&why),
    };
    let (base, of) = (&exercise.base, (ordinal, exercise.keys));
    let watch = instants::Watch::of(&base.state, base, of, crash.instant, instants::parked());
    let watch = match watch {
        Ok(watch) => watch,
        Err(why) => return usage(&why),
    };
    if let Err(why) = Armed::lodged(&base.state, base, ordinal, crash) {
        return usage(&why);
    }
    let _composed = composing(Composition::Cache { named: None });
    // SAFETY: `HeldLog::begin` runs before `tenure` starts the owner's SPDK environment.
    let held = unsafe { HeldLog::begin() };
    let serving = Serving::start(std::time::Duration::MAX);
    let watching = instants::watching(watch);
    let exit = commands::owned(&exercise.base, ordinal, |lock| {
        tenure(
            exercise,
            (ordinal, lock),
            loaded,
            (shape, pattern),
            binder,
            records,
        )
    });
    drop(watching);
    drop(held);
    drop(serving);
    exit
}

fn tenure(
    exercise: &Exercise,
    (ordinal, lock): (u64, OwnerLock),
    (serial, workload_sha256): (&str, &str),
    (shape, pattern): (&Shape, Pattern),
    binder: &dyn Owner,
    records: &Records<'_>,
) -> bool {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let noted = |record: &OpenRecord| open_published(base, ordinal, record, &mut commands::put);
    let hand = Hand {
        base,
        ordinal,
        serial,
        binder,
        early: no_iommu_allowed(),
        clock: &clock_us,
        read: &kernel_node,
        wait: &super::super::cell::measure::read_within,
        stop_asked: &Serving::requested,
        pause: &super::super::cell::measure::pause_node,
    };
    let binding = (binder.host().instance_and_boot())
        .ok_or_else(|| Refused::new("host"))
        .and_then(|(instance, boot)| {
            let admitted = binder.admitted(&lock, (&instance, &boot), serial, None);
            admitted.map(|binding| (binding, boot))
        });
    let (binding, boot) = match binding {
        Ok(binding) => binding,
        Err(refused) => {
            noted(&refusal(&refused.code));
            hand.back(lock, None, false);
            return false;
        }
    };
    drop(lock);
    let Some((lock, env)) = hand.attached(binder.bound(dir, &binding, &boot, shape.cpus), &binding)
    else {
        return false;
    };
    let Some((lock, env)) = held_last(base, ordinal, (lock, env), unbound) else {
        return false;
    };
    if let Err(refused) = taken(dir, ordinal, &boot, hand.early) {
        told(format_args!("{}", refused.why()));
        noted(&refusal("custody"));
        match relinquished(dir, (ordinal, &boot, hand.early), &refused, unbound(env)) {
            true => hand.back(lock, Some(&binding), false),
            false => drop(lock),
        }
        return false;
    }
    let placed = arena(shape, TestPlatform::linux())
        .and_then(|arena| limits().map(|limits| (arena, (Direct::new(limits), limits))));
    let (arena, (mut direct, limits)) = match placed {
        Ok(placed) => placed,
        Err(refused) => {
            noted(&refusal(&refused.code));
            if let Err(unfinished) = unbound(env) {
                told(format_args!("{unfinished}"));
            }
            hand.back(lock, Some(&binding), true);
            return false;
        }
    };
    let guard = AbortOnUnwind;
    let parting = hand.looked();
    let readying = std::cell::RefCell::new(None);
    let ready_dir = std::cell::RefCell::new(Some(Readying::held(&lock)));
    let (requested, stop) = (AtomicBool::new(false), Arc::new(AtomicBool::new(false)));
    let ticks = || {
        if hand.asked(&parting) {
            requested.store(true, Ordering::Release);
        }
        boot_ticks()
    };
    let opened = || {
        let Some(held) = ready_dir.borrow_mut().take() else {
            return;
        };
        let published = (base, ordinal, workload_sha256);
        let publish = Box::new(commands::put);
        let started = Readying::start(held, published, publish, Arc::clone(&stop));
        *readying.borrow_mut() = Some(started);
    };
    let intake = || (readying.borrow().as_ref()).is_some_and(Readying::confirmed);
    let timed = || in_host_time(Path::new("/proc")).unwrap_or(false);
    let mut rig = Spdk {
        lock: &lock,
        host: Host::system(),
        env: &env,
        arena: &arena,
        registration: None,
        authorities: std::collections::VecDeque::new(),
        pair: demanded(),
        records: None,
        failed: None,
        closed: 0,
        serial: serial.to_owned(),
        run: base.run.clone(),
        cycle: base.cycle,
        bytes: shape.bytes,
        depth: shape.values().table_depth,
        unstopped: false,
        io: None,
        started: Vec::new(),
        limits: Some(limits),
    };
    let gated = Gated {
        ordinal,
        pair: demanded(),
        local: local_records(&lock.0, records),
        shape,
        pattern,
        seed: exercise.seed,
        keys: exercise.keys,
        requested: &requested,
        stop: &stop,
        stop_asked: &Serving::requested,
        limit_s: base.limit_s,
        patience_us: u64::try_from(super::super::PATIENCE.as_micros()).unwrap_or(u64::MAX),
        opened: &opened,
        intake: &intake,
        ticks_ns: &ticks,
        clock_us: &clock_us,
        timed: &timed,
        publish: &commands::put,
        launch: base.launch.as_ref().map(|launch| launch.id.clone()),
    };
    let tenured = super::owner::tenure(&mut rig, &mut direct, gated);
    if let Some(readying) = readying.borrow().as_ref() {
        readying.withdraw();
    }
    reported(&mut rig.started);
    let idle = rig.idle();
    drop(rig);
    drop(guard);
    let stopped = tenure_stopped_by(idle, &tenured.stopped, (env, arena), |(env, arena)| {
        finish(env, arena)
    });
    let accepted = ended_clean(&tenured);
    let clean = stopped == Stopped::Clean;
    let until = hand.until(&parting);
    let parted = hand.parted(boot, &binding, stopped, (lock, until));
    let readied = (readying.into_inner()).map(Readying::reported);
    let served = tenure_served(&tenured, clean, readied.as_ref());
    for why in tenured.reason.iter().chain(&tenured.ended) {
        told(format_args!("{why}"));
    }
    match readied {
        Some(Ok(notes) | Err(notes)) => notes.iter().for_each(|note| told(format_args!("{note}"))),
        None if accepted => told(format_args!("the tenure wrote no ready record")),
        None => {}
    }
    parted && served
}

/// `tenure_stopped_by` passes the pair to [`commands::tenure_stopped_by`] as idle only where `idle` is true and `ended` is `Clean` or `Unfinished`. Clean teardown preserves `ended`. If both teardown and `ended` report `Unproven`, the reason from `ended` takes precedence.
pub(crate) fn tenure_stopped_by(
    idle: bool,
    ended: &Stopped,
    pair: Teardown,
    finish: impl FnOnce(Teardown) -> Result<(), String>,
) -> Stopped {
    let proven = matches!(ended, Stopped::Clean | Stopped::Unfinished(_));
    match (
        commands::tenure_stopped_by(idle && proven, pair, finish),
        ended,
    ) {
        (Stopped::Clean, ended) => ended.clone(),
        (Stopped::Unproven(_), Stopped::Unproven(why)) => Stopped::Unproven(why.clone()),
        (stopped, _) => stopped,
    }
}

pub(crate) type Publishing = Box<dyn FnMut(&Path, &str, &[u8], Put) -> std::io::Result<()> + Send>;

#[cfg(test)]
thread_local! {
    /// `ADMITTED` runs once on the ready record's writer, between a granted admission and the confirmed
    /// publication. `Readying::start` takes it on the thread that starts the writer.
    pub(crate) static ADMITTED: std::cell::RefCell<Option<Box<dyn FnOnce() + Send>>> =
        const { std::cell::RefCell::new(None) };
    /// `STARTING` runs once on the ready record's writer, ahead of its pending publication. `Readying::start`
    /// takes it on the thread that starts the writer.
    pub(crate) static STARTING: std::cell::RefCell<Option<Box<dyn FnOnce() + Send>>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) struct Readying {
    done: mpsc::Receiver<Result<Vec<String>, Vec<String>>>,
    #[cfg(test)]
    writer: Option<std::thread::JoinHandle<()>>,
    unstarted: Option<Vec<String>>,
    confirmed: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
}

impl Readying {
    /// `held` opens the directory `lock` holds for the ready record's writer. `tenure` opens it before the
    /// serving turn, and the `opened` hook passes the saved result to [`Readying::start`].
    pub(crate) fn held(lock: &OwnerLock) -> std::io::Result<std::fs::File> {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY)
            .open(super::super::cell::binding::held_state(lock))
    }

    /// `start` spawns the writer of the ready record in the directory `held` opened.
    pub(crate) fn start(
        held: std::io::Result<std::fs::File>,
        (base, ordinal, workload_sha256): (&Base, u64, &str),
        mut publish: Publishing,
        stop: Arc<AtomicBool>,
    ) -> Self {
        let (report, done) = mpsc::channel();
        let (base, digest) = (base.clone(), workload_sha256.to_owned());
        let raised = Arc::clone(&stop);
        let (confirmed, cancelled) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let (readied, withdrawn) = (Arc::clone(&confirmed), Arc::clone(&cancelled));
        #[cfg(test)]
        let (ahead, mut between) = (STARTING.take(), ADMITTED.take());
        let writer = move |held: std::fs::File| {
            move || {
                #[cfg(test)]
                if let Some(ahead) = ahead {
                    ahead();
                }
                let within = commands::pinned(&held);
                let mut notes = Vec::new();
                let published = (&base, ordinal, digest.as_str());
                let admitted = std::cell::Cell::new(false);
                let mut guarded = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
                    if !admitted.get() && withdrawn.load(Ordering::Acquire) {
                        return Err(commands::withdrawal());
                    }
                    publish(dir, name, bytes, form)
                };
                let mut admission = || {
                    let granted = !withdrawn.load(Ordering::Acquire);
                    admitted.set(granted);
                    #[cfg(test)]
                    if let Some(between) = between.take().filter(|_| granted) {
                        between();
                    }
                    granted
                };
                let write = || {
                    let writer: (commands::Publish<'_>, commands::Admission<'_>) =
                        (&mut guarded, &mut admission);
                    commands::ready_confirmed(&within, published, writer, &mut notes)
                };
                let written = std::panic::catch_unwind(std::panic::AssertUnwindSafe(write));
                let confirmed = matches!(written, Ok(true));
                let result = match written {
                    Ok(true) => Ok(notes),
                    Ok(false) => Err(notes),
                    Err(_) => Err(vec!["the ready record's writer panicked".to_owned()]),
                };
                drop(report.send(result));
                if confirmed {
                    readied.store(true, Ordering::Release);
                } else {
                    raised.store(true, Ordering::Release);
                }
            }
        };
        let spawned = (held.map_err(|error| format!("the ready record: {:?}", error.kind())))
            .and_then(|held| {
                let thread = std::thread::Builder::new().name("ready-record-writer".to_owned());
                (thread.spawn(writer(held)))
                    .map_err(|error| format!("the ready record's writer: {:?}", error.kind()))
            });
        let (writer, unstarted) = match spawned {
            Ok(writer) => (Some(writer), None),
            Err(why) => {
                stop.store(true, Ordering::Release);
                (None, Some(vec![why]))
            }
        };
        #[cfg(not(test))]
        drop(writer);
        Self {
            done,
            #[cfg(test)]
            writer,
            unstarted,
            confirmed,
            cancelled,
        }
    }

    pub(crate) fn confirmed(&self) -> bool {
        self.confirmed.load(Ordering::Acquire)
    }

    /// `withdraw` requests cancellation and returns immediately.
    pub(crate) fn withdraw(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub(crate) fn reported(self) -> Result<Vec<String>, Vec<String>> {
        if let Some(notes) = self.unstarted {
            return Err(notes);
        }
        self.done.try_recv().unwrap_or_else(|error| {
            Err(vec![format!(
                "the ready record's writer has no answer: {error}"
            )])
        })
    }

    /// `finished` returns `unstarted` notes immediately as an error. Otherwise, it waits until the writer
    /// answers or the channel disconnects, then joins the writer's thread.
    #[cfg(test)]
    pub(crate) fn finished(self) -> Result<Vec<String>, Vec<String>> {
        if let Some(notes) = self.unstarted {
            return Err(notes);
        }
        let lost = |_| {
            Err(vec![
                "the ready record's writer ended with no answer".to_owned(),
            ])
        };
        let mut answer = self.done.recv().unwrap_or_else(lost);
        let joined = self.writer.map(std::thread::JoinHandle::join);
        if let Some(Err(_)) = joined {
            let (Ok(notes) | Err(notes)) = &mut answer;
            notes.push("the ready record's writer panicked behind its answer".to_owned());
        }
        answer
    }
}

pub(crate) fn ended_clean(tenured: &Tenured) -> bool {
    let accepted = matches!(tenured.open, Opened::Warm | Opened::Cold);
    accepted && tenured.ended.is_none() && tenured.record == super::owner::Recorded::Written
}

pub(crate) fn tenure_served(
    tenured: &Tenured,
    stopped_clean: bool,
    readied: Option<&Result<Vec<String>, Vec<String>>>,
) -> bool {
    ended_clean(tenured) && stopped_clean && matches!(readied, Some(Ok(_)))
}

fn start_command(var: Var<'_>) -> i32 {
    let micros = |clock| crate::storage::os::clock_ticks(clock).map(|ticks| ticks / 1_000);
    let clocks = (
        clock_us(),
        micros(libc::CLOCK_BOOTTIME),
        micros(libc::CLOCK_REALTIME),
    );
    let host_time = in_host_time(Path::new("/proc")).unwrap_or(false);
    let host = Host::system();
    start_under(
        var,
        (0, (own_euid(), &host)),
        |base| Systemd::new(base.limit_s),
        |exercise, held, manifest, units, binder, workload_sha256| {
            commands::launched(
                var,
                held,
                binder,
                (exercise, manifest, workload_sha256),
                units,
                (clocks, host_time),
                (0, &host),
            )
        },
    )
}

/// `start_under` launches the owner of a cycle whose crash `var` names. It exits 2 ahead of the launch where
/// [`Given::read`] refuses a variable and where [`ahead_of_launch`] refuses the crash. Its binder hands the owner's
/// unit what `var` names. Behind the launch it exits as [`behind_launch`] does.
pub(crate) fn start_under<U: super::super::cell::units::Units>(
    var: Var<'_>,
    caller: (u32, (u32, &Host)),
    units: impl FnOnce(&super::super::cell::inputs::Base) -> U,
    launch: impl FnOnce(&Exercise, &std::fs::File, &Manifest, &mut U, &dyn Owner, &str) -> i32,
) -> i32 {
    let crash = match Given::read(var) {
        Ok(crash) => crash,
        Err(why) => return usage(&why),
    };
    let kind =
        |binder: Binder, _: Option<&str>| Ok(Box::new(Cased(binder, crash)) as Box<dyn Owner>);
    commands::start_by(
        var,
        caller,
        &kind,
        units,
        |exercise, held, manifest, units, binder, workload_sha256| {
            if let Err(why) = ahead_of_launch(exercise, workload_sha256, &crash) {
                return usage(&why);
            }
            let exit = launch(exercise, held, manifest, units, binder, workload_sha256);
            behind_launch(exit, exercise, &crash)
        },
    )
}

/// `ahead_of_launch` is the start's own refusal of `crash` ahead of its launch.
///
/// # Errors
///
/// `ahead_of_launch` returns [`carried`]'s refusal, where the sizing refuses the pattern with the stream's
/// refills, and [`instants::same_stream`]'s, where the start stands behind an earlier start of its cycle that was
/// armed with another stream.
pub(super) fn ahead_of_launch(
    exercise: &Exercise,
    workload_sha256: &str,
    crash: &Given,
) -> Result<(), String> {
    carried(exercise, workload_sha256, crash, None)?;
    instants::same_stream(&exercise.base.state, &exercise.base, crash)
}

/// `behind_launch` is the start's exit behind a launch that returned `exit`: [`armed`]'s exit behind a launch that
/// returned 0, and `exit` behind every other, which writes no armed record.
pub(super) fn behind_launch(exit: i32, exercise: &Exercise, crash: &Given) -> i32 {
    match exit {
        0 => armed(exercise, crash),
        _ => exit,
    }
}

/// `armed` lodges the armed record of the start that just launched, the state directory's last start, where
/// `crash` names an instant, as [`Armed::lodged`] does. The owner's command lodged the record ahead of its tenure,
/// so the start finds it standing and counts it as written where it reads as the record this start writes.
///
/// It exits 0 behind the record and for a start that was given no instant. Where the record is not confirmed it
/// exits 1 and tells that it did not stop the owner's unit, which stays active with its instant until `stop` or
/// `kill` ends it.
pub(super) fn armed(exercise: &Exercise, crash: &Given) -> i32 {
    if crash.instant.is_none() {
        return 0;
    }
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let unread = |error: std::io::Error| (0, format!("the start history: {:?}", error.kind()));
    let recorded = (last_start(dir).map_err(unread)).and_then(|ordinal| match ordinal {
        0 => Err((0, "the launch left no start record".to_owned())),
        _ => Armed::lodged(dir, base, ordinal, crash).map_err(|why| (ordinal, why)),
    });
    match recorded {
        Ok(()) => 0,
        Err((ordinal, why)) => {
            told(format_args!("{why}"));
            let unit = match ordinal {
                0 => "of this start".to_owned(),
                _ => unit_name(base, ordinal),
            };
            told(format_args!(
                "the armed record of the owner's unit {unit} is not confirmed and this start did not stop the unit: it stays active with its instant until stop or kill ends it"
            ));
            1
        }
    }
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that gated start bound, a state directory whose host-local record holds the fixture pair and the KESTRIKE_CELL_* variables of the usage text; gated start runs it as a unit"]
fn owner() {
    commands::run(owner_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that is bound or bindable, a state directory whose host-local record holds the fixture pair and the KESTRIKE_CELL_* variables of the usage text"]
fn start() {
    commands::run(start_command);
}

#[test]
#[ignore = "needs a cell: root, a state directory that holds no host-local record, and the variables KESTRIKE_CELL_STATE, KESTRIKE_CELL_INSTANCE, KESTRIKE_CELL_VOLUME and KESTRIKE_CELL_ATTACHMENT of the gated guide; the exercise's step prepare runs it once a cycle, ahead of the first gated start"]
fn prepare() {
    commands::run(super::authority::prepare_command);
}
