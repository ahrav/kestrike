//! `measure`: one counted batch on the cell's volume, between the bind of the cell's measure command and its release.
//!
//! The command reads its inputs, admits the workload's kind word through the cell's gate and binds the volume as the cell's measure command does, from the manifest's read to the bind. [`tenures`] and [`driven`] then make the calls of the cell's frame of those names in their order, around the stretches of [`run`] in place of the five phases. The cell's bench gives a rig to the five-phase runner alone, so [`Rigs`] gives each stretch a rig of its own over the owner lock, and the draw stands between two stretches.
//!
//! The frame's rules stay the cell's: an early tenure runs under the custody mark, a check that unwinds while a driver may reach the arena aborts the process, a driver whose stop is unproven keeps the environment, the arena and the owner lock, and the soak store is advanced past the last session an open took. The frame keeps the custody mark in the directory its owner lock holds, by the path of the lock's descriptor, where the cell's frame goes by the directory's name. Behind the close the command releases the volume and publishes the run's record, once and only for a run that ran whole.

use std::collections::VecDeque;
use std::fs::File;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::super::AbortOnUnwind;
use super::super::cell::binding::{self, HeldLog, Host, Manifest, OwnerLock};
use super::super::cell::commands::{Var, own_euid};
use super::super::cell::device::{
    Queued, Sessions, Spdk, arena, drawn, finish, held_dir, no_iommu_allowed, reported, unbound,
};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::measure::{
    Admitted, Advance, Concluded, Kind, MARK_PAUSE, SHIPPED_INSTALL_RUN, Stopped, Tenures,
    Untenured, admit, advanced, approved, begun, bind, clock_us, closed, concluded, custody_begun,
    device, ebs, inside, kind_gate, mark_written, parted, queued, release, settled, stopped,
    timely, unwound,
};
use super::super::cell::owner::{
    Cut, OpenRecord, Refused, cpus, recover_held_store, recover_store, startable,
};
use super::super::cell::phases;
use super::super::cell::said::{Deferred, entered, said};
use super::super::cell::samples::Samples;
use super::super::cell::tools::{Printed, children_awaited, limits_as_errors};
use super::given::{Given, USAGE, given, held_inputs};
use super::kept::{self, Identity};
use super::record;
use super::run::{self, Bench, Runner, Stretch};
use crate::native::{DmaReport, Environment};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, warm_cycle};

/// The rigs of a batch over the bound volume. Each stretch runs over a fresh [`Spdk`] that borrows the owner lock shared, and the draw borrows the lock exclusively between two stretches. `unstopped` is set once a stretch left a registration or an unproven driver stop behind; the rigs then refuse every further stretch and draw. A draw behind the guard clears the queue first, as the cell's sessions do, so one that is refused leaves no session of an earlier draw queued.
pub(super) struct Rigs<'a, 'l> {
    pub(super) lock: &'l mut OwnerLock,
    pub(super) env: &'a Environment,
    pub(super) arena: &'a BufferArena<TestPlatform>,
    pub(super) drawn: VecDeque<Result<Queued, Refused>>,
    pub(super) serial: String,
    pub(super) run: String,
    pub(super) cycle: u64,
    pub(super) bytes: u64,
    pub(super) depth: u16,
    pub(super) unstopped: bool,
    pub(super) io: Option<serde_json::Value>,
    pub(super) started: Vec<DmaReport>,
}

impl Rigs<'_, '_> {
    fn stopped(&self) -> Result<(), Cut> {
        match self.unstopped {
            true => Err(Cut::unproven("a driver's stop is unproven")),
            false => Ok(()),
        }
    }
}

impl<'a> Bench<'a> for Rigs<'a, '_> {
    fn admits(&mut self, dir: &Path) -> Result<PathBuf, Cut> {
        Sessions::new(self.lock).admits(dir)
    }

    fn held(&mut self) -> Option<PathBuf> {
        Sessions::new(self.lock).held()
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        self.stopped()?;
        let mut rig = Spdk {
            lock: &*self.lock,
            host: Host::system(),
            env: self.env,
            arena: self.arena,
            registration: None,
            authorities: std::mem::take(&mut self.drawn),
            pair: crate::storage::gate_fixture::own(),
            records: None,
            failed: None,
            closed: 0,
            serial: self.serial.clone(),
            run: self.run.clone(),
            cycle: self.cycle,
            bytes: self.bytes,
            depth: self.depth,
            unstopped: false,
            io: None,
            started: std::mem::take(&mut self.started),
            limits: None,
        };
        let ended = run.stretch(&mut rig, stretch);
        let Spdk {
            registration,
            authorities,
            unstopped,
            io,
            started,
            ..
        } = rig;
        self.unstopped = unstopped || registration.is_some();
        self.io = io.or(self.io.take());
        (self.drawn, self.started) = (authorities, started);
        ended
    }

    fn draw(&mut self, opens: usize) -> Result<(), Cut> {
        self.stopped()?;
        self.drawn.clear();
        let mut sessions = Sessions::new(self.lock);
        sessions.draw(opens)?;
        self.drawn = sessions.drawn;
        Ok(())
    }
}

/// The state directory that the admission lock held, which the inputs were read against: a descriptor of that directory, and its device and inode. While the value lives the directory stays open, so its two numbers pass to no other directory, and a directory that reads them is this one.
pub(super) struct Admission {
    _held: File,
    pub(super) numbers: Identity,
}

impl Admission {
    /// Reads the device and inode of the directory that `lock` holds, through the lock's own descriptor, and opens that directory again by the same descriptor.
    ///
    /// # Errors
    ///
    /// The name of the state directory's variable with the kind of the error that kept the directory from being read or opened, `InvalidData` where the directory opened reads other numbers than the lock's.
    pub(super) fn of(lock: &OwnerLock) -> Result<Self, String> {
        let directory = lock.0.directory();
        let read = directory.metadata().and_then(|meta| {
            let numbers = (meta.dev(), meta.ino());
            let held = kept::directory(&directory.anchored())?;
            let again = held.metadata()?;
            match (again.dev(), again.ino()) == numbers {
                true => Ok(Self {
                    _held: held,
                    numbers,
                }),
                false => Err(std::io::ErrorKind::InvalidData.into()),
            }
        });
        read.map_err(|error| {
            let (name, kind) = (Reader::name("STATE"), error.kind());
            format!("{name}: the directory the admission lock holds: {kind:?}")
        })
    }
}

/// Holds the directory that the tenure's `lock` holds to `admitted`, the device and inode of the directory the admission lock held. The cell's bind drops the admission lock, and the binder takes the tenure's lock by the state path's name: a directory that took that name between the two locks was never read against the inputs, and every later step of the frame would act in it.
///
/// # Errors
///
/// Under the name of the state directory's variable: that another directory took the state path behind the admission, or the kind of the error that kept the held directory from being read.
pub(super) fn admitted_held(lock: &OwnerLock, admitted: Identity) -> Result<(), String> {
    let name = Reader::name("STATE");
    match lock.0.directory().metadata() {
        Ok(meta) if (meta.dev(), meta.ino()) == admitted => Ok(()),
        Ok(_) => Err(format!(
            "{name}: another directory took the state path behind the admission"
        )),
        Err(error) => Err(format!(
            "{name}: the directory the tenure's lock holds: {:?}",
            error.kind()
        )),
    }
}

/// The directory a run's record is published in: the one that `sealing` holds, by the path of that lock's descriptor, where it is the directory of `admitted` by device and inode, the one the inputs were read against. It is `None` where no lock is held, and where the lock holds another directory by now: the publication's lock is taken by the state path's name, as the tenure's is.
pub(super) fn sealed_dir(sealing: Option<&OwnerLock>, admitted: Identity) -> Option<PathBuf> {
    sealing
        .filter(|lock| admitted_held(lock, admitted).is_ok())
        .map(binding::held_state)
}

/// `tenures` makes the calls of the cell's `tenures` in their order: the limit's reading, the binder's bound environment under the owner lock, the held state directory, the custody mark of an early tenure, [`driven`] and the cell's `closed`. Each refusal behind the environment's start carries the environment's end.
///
/// Two things differ from the cell's `tenures`. Behind the binder's bound environment and ahead of `held_dir`, [`admitted_held`] holds the directory of the tenure's lock to `admitted`, the device and inode of the directory that the command's admission lock held and its inputs were read against: a tenure whose lock holds another directory is refused under the state directory's variable, behind the environment's end, ahead of any act in that directory. The numbers travel beside the cell's `Tenures`, which is the cell's struct. And behind `held_dir`, which admits the state directory for the lock, the frame's state path is that of `binding::held_state`: the path of the lock's own descriptor in the binding file's head form, and the lock's state path in its start form. `custody_begun` and `closed` take that path, as the store's recovery in [`driven`] and the mark behind the close do, so the custody mark is read, written and removed in the directory the lock holds, whatever that directory's name leads to by then. The path leads there while the lock lives, which `driven` returns to `closed` or moves into `custody`.
pub(super) fn tenures<T>(
    of: &Tenures<'_>,
    admitted: Identity,
    io: &mut Option<serde_json::Value>,
    custody: &mut Option<OwnerLock>,
    run: impl FnOnce(&mut Rigs<'_, '_>) -> T,
    last: impl FnOnce(&T) -> Option<u64>,
) -> Result<(T, Stopped), Untenured> {
    if !inside(clock_us(), of.limit_us) {
        let late = "the limit passed ahead of the first tenure".to_owned();
        return Err(Untenured::refused(late));
    }
    let (lock, env) = of
        .binder
        .bound(of.state, of.binding, of.boot, of.shape.cpus)?;
    if let Err(taken) = admitted_held(&lock, admitted) {
        return Err(Untenured::refused(taken).behind(unbound(env)));
    }
    let held = match held_dir(&lock, of.state) {
        Ok(_) => binding::held_state(&lock),
        Err(cut) => return Err(Untenured::refused(cut.what).behind(unbound(env))),
    };
    let of = &Tenures {
        state: &held,
        ..*of
    };
    let early = no_iommu_allowed();
    if let Err(why) = custody_begun(of.state, of.boot, early) {
        return Err(why.behind(unbound(env)));
    }
    let driven = driven(of, io, (lock, env), custody, run, last);
    closed(of.state, of.boot, early, driven)
}

/// `driven` makes the calls of the cell's `driven` in their order around `run`, which takes the [`Rigs`] of the bound volume in place of the cell's bench. A store that an earlier process left aside is put back first, `run` draws directly behind its zeroing, and behind the run the store is advanced past the last session an open took. The bench stands inside a [`Deferred`] scope behind the unwind guard: where a check unwinds there, the scope's drop writes the lines `said` queued, and the guard's drop then aborts the process. `driven` returns the tenure's owner lock, or moves it into `custody` where a driver's stop is unproven.
fn driven<T>(
    of: &Tenures<'_>,
    io: &mut Option<serde_json::Value>,
    (mut lock, env): (OwnerLock, Environment),
    custody: &mut Option<OwnerLock>,
    run: impl FnOnce(&mut Rigs<'_, '_>) -> T,
    last: impl FnOnce(&T) -> Option<u64>,
) -> (Option<OwnerLock>, Result<(T, Stopped), Untenured>) {
    let unset = |why: String, env| Err(Untenured::refused(why).behind(unbound(env)));
    // In the binding file's head form `held` is the path of the lock's descriptor, and `recover_held_store` resolves every name of the recovery in the directory the lock holds. In the start form `held` is the lock's state path.
    let held = binding::held_state(&lock);
    let recovered = match held == lock.0.state_dir() {
        true => recover_store(&held),
        false => recover_held_store(&held),
    };
    if let Err(cut) = recovered {
        return (Some(lock), unset(cut.what, env));
    }
    let arena = match arena(of.shape, TestPlatform::linux()) {
        Ok(arena) => arena,
        Err(refused) => return (Some(lock), unset(refused.code, env)),
    };
    let guard = AbortOnUnwind;
    let unwound = Deferred::begin();
    let mut bench = Rigs {
        lock: &mut lock,
        env: &env,
        arena: &arena,
        drawn: VecDeque::new(),
        serial: of.binding.serial().to_owned(),
        run: of.scope.0.to_owned(),
        cycle: of.scope.1,
        bytes: of.shape.bytes,
        depth: of.shape.values().table_depth,
        unstopped: false,
        io: None,
        started: Vec::new(),
    };
    let ran = run(&mut bench);
    reported(&mut bench.started);
    *io = bench.io.take();
    let idle = !bench.unstopped;
    drop(bench);
    drop(unwound);
    drop(guard);
    if !idle {
        // A driver whose stop is unproven may still reach the arena, so the environment stays unfinished and the arena mapped until the process ends.
        std::mem::forget((env, arena));
        *custody = Some(lock);
        let unproven = "a driver's stop is unproven".to_owned();
        return (None, Ok((ran, Stopped::Unproven(unproven))));
    }
    let last = last(&ran);
    let advance = last.map_or(Advance::Passed, |last| {
        let tries = usize::try_from(last).map_or(usize::MAX, |last| last.saturating_add(2));
        let timely = || inside(clock_us(), of.limit_us);
        advanced(|| drawn(&mut lock), timely, last, tries)
    });
    let stopped = stopped(finish(env, arena), advance);
    (Some(lock), Ok((ran, stopped)))
}

thread_local! {
    /// The reason of the calling thread's last refusal with the usage text, for a case that holds which refusal a command returned with its exit 2.
    pub(super) static REFUSAL: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

fn usage(why: &str) -> i32 {
    REFUSAL.set(Some(why.to_owned()));
    said(format_args!("batch: {why}\n{USAGE}"));
    2
}

/// What a run leaves for the verdict on its record, read behind the release: the step that cut it or the refusal ahead of it, the open ahead of its counted work, the lines it printed, the teardown step that failed, the release's refusal, and whether the limit has passed.
#[derive(Clone, Copy)]
pub(super) struct Closing<'c> {
    pub(super) cut: Option<&'c str>,
    pub(super) open: Option<&'c OpenRecord>,
    pub(super) lines: &'c [String],
    pub(super) teardown: Option<&'c str>,
    pub(super) unreleased: Option<&'c str>,
    pub(super) late: bool,
}

/// `sealed` returns the record's line for a run that ran whole, and else the run's flaws, each a line for its reader. A run ran whole where no step cut it, an open stands ahead of its counted work, both lines were printed, every teardown step ended, the volume was released and the limit has not passed.
pub(super) fn sealed(
    given: &Given,
    closing: &Closing<'_>,
    shipped_tick: bool,
) -> Result<String, Vec<String>> {
    let cut = closing.cut.map(|step| format!("cut: {step}"));
    let teardown = closing.teardown.map(|step| format!("teardown: {step}"));
    let release = closing.unreleased;
    let release = release.map(|refused| format!("release: {refused}"));
    let limit = (closing.late).then(|| "the command passed its limit".to_owned());
    let flaws: Vec<String> = [cut, teardown, release, limit]
        .into_iter()
        .flatten()
        .collect();
    match (flaws.is_empty(), closing.open, closing.lines) {
        (true, Some(open), [batch, work]) => {
            Ok(record::line(given, open, (batch, work), shipped_tick))
        }
        (true, None, _) => Err(vec!["cut: no open ahead of the counted work".to_owned()]),
        (true, ..) => Err(vec!["cut: a line is unprinted".to_owned()]),
        (false, ..) => Err(flaws),
    }
}

/// `recorded` publishes the line that `sealed` gave a whole run as the record `name` in `dir`, says each flaw of any other run, and returns the command's status: 0 where the record was published and 1 otherwise. `dir` is the state directory the owner lock holds, and `None` where no lock is held behind the release or the lock holds another directory than the admitted one; the record is then unpublished.
pub(super) fn recorded(dir: Option<&Path>, name: &str, sealed: Result<String, Vec<String>>) -> i32 {
    let written = sealed.and_then(|line| {
        let published = match dir {
            Some(dir) => record::published(dir, name, &line),
            None => Err("the owner lock is not held on the admitted state directory".to_owned()),
        };
        published.map_err(|refused| vec![format!("the record: {refused}")])
    });
    for flaw in written.as_ref().err().into_iter().flatten() {
        said(format_args!("batch: {flaw}"));
    }
    i32::from(written.is_err())
}

/// `bound` passes the kind's gate, binds the volume as the cell's measure command does, runs the batch inside the frame, releases the volume and publishes the record of a run that ran whole. Behind the admission it opens the directory the admission lock holds, as an [`Admission`] that lives to the run's end, and ahead of its first removal there it reads the inputs again, by [`held_inputs`], against that directory. The frame holds the directory of the tenure's lock, and the publication the directory of the lock it publishes under, to that directory's device and inode. It returns the command's status. The shape of `given` holds the CPUs of the thread that runs the owner, which [`measured`] reads into it: the environment's start refuses a shape that holds none.
pub(super) fn bound(var: Var<'_>, host: Host, given: &Given, kind: Kind<'_>) -> i32 {
    let binder = match kind_gate(var, host, &given.base.state, &given.kind, kind) {
        Ok(binder) => binder,
        Err(status) => return status,
    };
    let manifest = Manifest::read(&given.base.wc_manifest, 0);
    if let Err(reason) = settled(&given.base.state, 0) {
        return usage(&reason);
    }
    let probe = |lock: &OwnerLock| device(&given.base, &*binder, lock);
    let Admitted { device, lock, left } = match admit(&given.base, 0, probe) {
        Ok(admitted) => admitted,
        Err(reason) => return usage(&reason),
    };
    // Subsequent state-directory operations use the directory held by the admission lock.
    let base = Base {
        state: lock.0.state_dir().to_owned(),
        ..given.base.clone()
    };
    let name = record::name(&base.run, base.cycle);
    // The directory the admission lock holds stays open to the run's end: its device and inode then pass to no other directory, and the tenure's lock and the publication's are held to them.
    let admitted = match Admission::of(&lock) {
        Ok(admitted) => admitted,
        Err(reason) => return usage(&reason),
    };
    // The inputs are read again against the directory the admission lock holds, ahead of the first removal there.
    if let Err(reason) = held_inputs(given, &binding::held_state(&lock)) {
        return usage(&reason);
    }
    if let Err(reason) = record::retired(&binding::held_state(&lock), &name) {
        return usage(&format!("KESTRIKE_CELL_STATE: {reason}"));
    }
    let (batch, limit_us) = (&given.batch, given.batch.limit_us);
    let mut now = clock_us;
    let mut custody: Option<OwnerLock> = None;
    let (mut io, mut lines) = (None, Vec::new());
    let Concluded {
        ran,
        released,
        teardown,
        unstopped,
        unproven,
    } = match begun(&binding::held_state(&lock), &device, left)
        .and_then(|()| timely(&mut now, limit_us, &device, lock))
        .and_then(|lock| {
            let manifest = approved(&manifest, device.step)?;
            let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, limit_us);
            bind(&device, manifest, &*binder, lock, clock, &base)
        }) {
        Ok(binding) => {
            let of = Tenures {
                state: &base.state,
                binding: &binding,
                shape: &batch.shape,
                scope: (&base.run, base.cycle),
                limit_us,
                boot: &device.boot,
                binder: &*binder,
            };
            let run = |bench: &mut Rigs<'_, '_>| {
                let ran = run::sent(bench, &base.state, batch, clock_us, &mut Printed);
                lines = ran.lines;
                // The cell's conclusion reads a run of the five phases: this run hands it its opens and its cut, with no samples.
                phases::Ran {
                    samples: Samples::bounded(0),
                    opens: ran.opens,
                    drained: Vec::new(),
                    cut: ran.cut,
                }
            };
            let last = |ran: &phases::Ran| ran.opens.iter().filter_map(|open| open.session).max();
            let ran = tenures(&of, admitted.numbers, &mut io, &mut custody, run, last);
            concluded(ran, || {
                release(&device.serial, Some(&binding), &*binder, || limit_us)
            })
        }
        Err((why, standing)) => Concluded {
            ran: Err(why),
            released: unwound(&device, standing, &*binder, limit_us),
            teardown: None,
            unstopped: false,
            unproven: false,
        },
    };
    let sealing = custody.or_else(|| OwnerLock::acquire(&base.state).ok());
    // The record is published in the directory the inputs were read against alone: a lock that holds another directory by now publishes none.
    let held = sealed_dir(sealing.as_ref(), admitted.numbers);
    // The record's open is the run's last one, the open ahead of the counted work.
    let closing = Closing {
        cut: match &ran {
            Ok(ran) => ran.cut.as_ref().map(|cut| cut.what.as_str()),
            Err(refused) => Some(refused),
        },
        open: ran.as_ref().ok().and_then(|ran| ran.opens.last()),
        lines: &lines,
        teardown: teardown.as_deref(),
        unreleased: released.as_ref().err().map(String::as_str),
        late: !inside(clock_us(), limit_us),
    };
    let shipped_tick = warm_cycle::install_run() == SHIPPED_INSTALL_RUN;
    if let Some(io) = &io {
        said(format_args!("batch: io: {io}"));
    }
    let exit = recorded(
        held.as_deref(),
        &name,
        sealed(given, &closing, shipped_tick),
    );
    if unproven {
        let state = held.unwrap_or_else(|| base.state.clone());
        let boot = || Some(device.boot.clone());
        mark_written(&state, boot, || std::thread::sleep(MARK_PAUSE));
    }
    parted(sealing, unstopped);
    exit
}

/// `measured` checks the inputs, reads the CPUs of its own thread, which runs the owner, ahead of the environment's start that pins it, and hands the run to [`bound`] as root in the host's PID namespace. Each refusal here returns 2 ahead of any act on the device or the state directory.
pub(super) fn measured(var: Var<'_>, kind: Kind<'_>) -> i32 {
    if let Err(reason) = limits_as_errors().and_then(|()| children_awaited()) {
        return usage(&reason);
    }
    let mut given = match given(var) {
        Ok(given) => given,
        Err(reason) => return usage(&reason),
    };
    match cpus().and_then(|pair| startable(&pair).map(|()| pair)) {
        Ok(pair) => given.batch.shape.cpus = Some(pair),
        Err(reason) => return usage(&reason),
    }
    let host = Host::system();
    if own_euid() != 0 || !host.in_initial_pid_namespace().is_ok_and(|own| own) {
        return usage("measure runs as root in the host's PID namespace");
    }
    bound(var, host, &given, kind)
}

fn command(var: Var<'_>, kind: Kind<'_>) -> i32 {
    // SAFETY: A process started with `--exact` runs this case alone, and `command` holds ahead of the environment's start, so this thread alone reaches SPDK's log callback and DPDK's log stream during callback installation.
    let held = unsafe { HeldLog::begin() };
    let exit = queued(|| measured(var, kind));
    drop(held);
    exit
}

/// The batch measure on a bound EBS volume; it ends the process with the command's status, since libtest's own failure status is 101.
#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that is bound or bindable, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the batch measure's usage text"]
fn measure() {
    entered();
    std::process::exit(command(&|name| std::env::var_os(name), &ebs));
}
