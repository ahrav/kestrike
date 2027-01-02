//! `measure`: one counted batch on the cell's volume, between the bind of the cell's measure command and its release.
//!
//! The command reads its inputs, admits the workload's kind word through the cell's gate and binds the volume as the cell's measure command does, from the manifest's read to the bind. The batch then runs inside the cell's own frame, the cell's `tenures`, over the cell's own bench: this module gives the cell's [`Bound`] the batch's [`Bench`], so each stretch of [`run`] takes a rig of its own over the owner lock, where the cell's own bench trait gives one to the five phases, and the draw stands between two stretches.
//!
//! The frame's rules are the cell's, since the frame is the cell's: an early tenure runs under the custody mark, a check that unwinds while a driver may reach the arena aborts the process, a driver whose stop is unproven keeps the environment, the arena and the owner lock, and the soak store is advanced past the last session an open took. The frame holds its tenure's lock to the directory the command's admission lock held and keeps the custody mark in the directory that lock holds, by the path of the lock's descriptor. Behind the close the command releases the volume and publishes the run's record, once and only for a run that ran whole.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::command_unit_test! { $($test)* } };
}

use std::fs::File;
use std::path::{Path, PathBuf};

use super::super::cell::binding::{self, HeldLog, Host, Manifest, OwnerLock};
use super::super::cell::commands::{Var, own_euid};
use super::super::cell::device::{Bound, Spdk};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::measure::{
    Admitted, Claim, Concluded, Device, Kind, MARK_PAUSE, Reads, SHIPPED_INSTALL_RUN, Tenures,
    admitted_alone, approved, begun, bind, clock_us, concluded, device_of, ebs, inside, kind_gate,
    mark_written, parted, queued, release, resealed, settled, stopped_in, tenures, timely, unwound,
};
use super::super::cell::owner::{Cut, OpenRecord, cpus, startable};
use super::super::cell::phases;
use super::super::cell::said::{entered, said};
use super::super::cell::samples::Samples;
use super::super::cell::tools::{Printed, children_awaited, limits_as_errors};
use super::given::{Given, USAGE, given, held_inputs};
use super::record;
use super::run::{self, Bench, Runner, Stretch};
use crate::storage::warm_cycle;

/// The batch's bench over the cell's bench of the bound volume. Each stretch runs over a fresh [`Spdk`] that borrows the owner lock shared, and the draw borrows the lock exclusively between two stretches, through the cell's sessions. The body of `over` is the body of the cell's own `over` for the five phases, over the batch's runner: the cell's guard refuses every further stretch and draw once a stretch left a registration or an unproven driver stop behind, and the rig takes the sessions' queue and hands back what the stretch left of it. The directory the runner works in, the path the bench holds and the draw are the cell's sessions' own.
impl<'a> Bench<'a> for Bound<'a, '_> {
    fn admits(&mut self, dir: &Path) -> Result<PathBuf, Cut> {
        self.sessions.admits(dir)
    }

    fn held(&mut self) -> Option<PathBuf> {
        self.sessions.held()
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        self.stopped()?;
        let (lock, authorities) = self.sessions.lent();
        let mut rig = Spdk {
            lock,
            host: Host::system(),
            env: self.env,
            arena: self.arena,
            registration: None,
            authorities,
            pair: crate::storage::gate_fixture::own(),
            records: None,
            failed: None,
            closed: 0,
            serial: self.serial.clone(),
            run: self.run.clone(),
            cycle: self.cycle,
            bytes: self.bytes,
            depth: self.depth,
            tick: self.tick,
            bounded: self.bounded,
            budget: self.budget,
            unstopped: false,
            io: None,
            started: std::mem::take(&mut self.started),
            limits: None,
        };
        let ended = run.stretch(&mut rig, stretch);
        self.unstopped = !rig.idle();
        let Spdk {
            authorities,
            io,
            started,
            ..
        } = rig;
        self.io = io.or(self.io.take());
        (self.sessions.drawn, self.started) = (authorities, started);
        ended
    }

    fn draw(&mut self, opens: usize) -> Result<(), Cut> {
        self.stopped()?;
        self.sessions.draw(opens)
    }

    fn queue(&mut self, commands: u16) -> u16 {
        std::mem::replace(&mut self.depth, commands)
    }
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

/// What a run leaves for the verdict on its record, read behind the release: the step that cut it or the refusal ahead of it, the open ahead of its counted work or, for a run that reads its fills back, ahead of its gets, the run's first open, the lines it printed, the teardown step that failed, the release's refusal, and whether the limit has passed.
#[derive(Clone, Copy)]
pub(super) struct Closing<'c> {
    pub(super) cut: Option<&'c str>,
    pub(super) open: Option<&'c OpenRecord>,
    pub(super) first: Option<&'c OpenRecord>,
    pub(super) lines: &'c [String],
    pub(super) teardown: Option<&'c str>,
    pub(super) unreleased: Option<&'c str>,
    pub(super) late: bool,
}

/// `sealed` returns the record's line for a run that ran whole, and else the run's flaws, each a line for its reader. A run ran whole where no step cut it, an open stands ahead of its counted work, both lines were printed, with `BLANK` ahead of them and `READ` behind them for a run that reads its fills back, every teardown step ended, the volume was released and the limit has not passed.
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
    let back = closing.first.filter(|_| given.batch.reads_back());
    match (flaws.is_empty(), closing.open, back, closing.lines) {
        (true, Some(open), None, [batch, work]) => {
            Ok(record::line(given, open, (batch, work), shipped_tick))
        }
        (true, Some(open), Some(first), [blank, batch, work, read]) => {
            let (lines, tick) = ([blank, batch, work, read].map(String::as_str), shipped_tick);
            Ok(record::line_read_back(given, (first, open), lines, tick))
        }
        (true, None, ..) => Err(vec!["cut: no open ahead of the counted work".to_owned()]),
        (true, ..) => Err(vec!["cut: a line is unprinted".to_owned()]),
        (false, ..) => Err(flaws),
    }
}

/// `recorded` publishes the line that `sealed` gave a whole run as the record `name` in `dir`, says each flaw of any other run, and returns the command's status: 0 where the record was published and 1 otherwise. `dir` is the state directory that the lock from the cell's `resealed` holds, and `None` where `resealed` gave no lock, as where the state path names another directory than the claimed one by then, or where an entry at one of the claim's names is another than the claim captured; the record is then unpublished.
pub(super) fn recorded(dir: Option<&Path>, name: &str, sealed: Result<String, Vec<String>>) -> i32 {
    let written = sealed.and_then(|line| {
        let published = match dir {
            Some(dir) => record::published(dir, name, &line),
            None => Err(
                "the owner lock does not hold the admitted state directory as the run claimed it"
                    .to_owned(),
            ),
        };
        published.map_err(|refused| vec![format!("the record: {refused}")])
    });
    for flaw in written.as_ref().err().into_iter().flatten() {
        said(format_args!("batch: {flaw}"));
    }
    i32::from(written.is_err())
}

/// The probe of the run's device: the cell's [`device_of`] over `binder` with the serial the caller admitted. It refuses, in the cell's words, a node whose serial reads otherwise than that serial and a bound volume of this boot whose mappings record holds another, so the admission that takes it ends ahead of the identity record, and the command ahead of the retirement of an earlier run's record and of the bind.
pub(super) fn probed<'g>(
    given: &'g Given,
    binder: &'g dyn Reads,
) -> impl FnOnce(&OwnerLock) -> Result<Device, String> + 'g {
    move |lock| device_of(&given.base, Some(&given.admitted_serial), binder, lock)
}

/// `admitted` makes the command's admission as `owner`, under the state directory's lifecycle lock, by the cell's [`admitted_alone`]. Its probe holds the inputs, by [`held_inputs`], to the directory that the admission's owner lock holds, ahead of `device`, the device's read: behind its probe the admission removes an abandoned claim mark of one link, so an input whose one name by then is that mark's, as in a directory that took the state path behind the first check, is refused here with its entry as it stood and with the device unread. The check stands behind the owner lock's own sweep of its staging names, which the lock's acquisition runs, and it does not see a file that moves to the mark's name behind it.
///
/// # Errors
///
/// The command's status behind its usage text, 2: under the reason of `held_inputs` as that function words it, the input's variable or the state directory's, which the admission would put behind the device's variable as it does a probe's error, and else under the admission's own reason.
pub(super) fn admitted(
    given: &Given,
    owner: u32,
    device: impl FnOnce(&OwnerLock) -> Result<Device, String>,
) -> Result<(File, Admitted), i32> {
    let refused = std::cell::Cell::new(None);
    let probe = |lock: &OwnerLock| {
        let held = held_inputs(given, &binding::held_state(lock));
        held.inspect_err(|reason| refused.set(Some(reason.clone())))?;
        device(lock)
    };
    let admitted = admitted_alone(&given.base, owner, probe);
    match refused.take() {
        Some(reason) => Err(usage(&reason)),
        None => admitted.map_err(|reason| usage(&reason)),
    }
}

/// `bound` passes the kind's gate, binds the volume as the cell's measure command does, runs the batch inside the frame, releases the volume and publishes the record of a run that ran whole. It makes its admission under the state directory's lifecycle lock, as the cell's measure command does, by [`admitted`] over the probe [`probed`], which holds the volume's serial to the one the caller admitted, and keeps that lock until its tenure's run holds the owner lock, or until it has handed the device back where no tenure runs. It reads the inputs again, by [`held_inputs`], against the directory the admission lock holds twice: inside the admission's probe, ahead of the device's read and of the admission's removal of an abandoned claim mark, and behind the admission, ahead of the retirement of an earlier run's record and of the removal of the cell's record and samples. Neither check stands ahead of the sweep of staging names that the owner lock's acquisition runs. Between the admission and the claim the admission lock's own descriptor holds that directory: the second check, the retirement and the cell's `begun`, which removes the cell's record and samples, each act through it. Behind `begun`, and still under the admission lock, the command takes the cell's [`Claim`] of the directory, as the cell's measure command does, bound to a name that lives to the run's end: while the claim lives that directory stays open, so its device and inode pass to no other directory, and the claim holds the entry, or the absence of one, at each of its four names as `begun` left it. A claim that cannot be made, where that directory does not open, its device and inode cannot be read, or the entry at one of the claim's four names does not open for another cause than the entry's absence, is the command's refusal under the state directory's variable, with no run made and behind the retirement and the removals of `begun`; an entry that is absent at one of the four names is no refusal. The frame holds the directory of the tenure's lock to the claim's device and inode. The record is published under the lock that the cell's [`resealed`] gives: the tenure's lock where it is in custody, and else a lock taken through the claim's own descriptor where the state path still names the claimed directory, and either one only where it holds the claimed directory and each of the claim's four names holds what the claim captured. Where `resealed` gives no lock, no record is published. A custody lock that `resealed` leaves with the command names the directory for the mark of an unproven stop, by the cell's `stopped_in`. It returns the command's status. The shape of `given` holds the CPUs of the thread that runs the owner, which [`measured`] reads ahead of the inputs' check, which sets them into it: the environment's start refuses a shape that holds none.
pub(super) fn bound(var: Var<'_>, host: Host, given: &Given, kind: Kind<'_>) -> i32 {
    let binder = match kind_gate(var, host, &given.base.state, &given.kind, kind) {
        Ok(binder) => binder,
        Err(status) => return status,
    };
    let manifest = Manifest::read(&given.base.wc_manifest, 0);
    if let Err(reason) = settled(&given.base.state, 0) {
        return usage(&reason);
    }
    let (cycle, Admitted { device, lock, left }) = match admitted(given, 0, probed(given, &*binder))
    {
        Ok(admitted) => admitted,
        Err(status) => return status,
    };
    // The lifecycle lock stays until the tenure's run holds the owner lock, or until the device is handed back where no tenure runs.
    let mut cycle = Some(cycle);
    // Subsequent state-directory operations use the directory held by the admission lock.
    let base = Base {
        state: lock.0.state_dir().to_owned(),
        ..given.base.clone()
    };
    let name = record::name(&base.run, base.cycle);
    // The inputs are read again against the directory the admission lock holds, behind the admission's own check and ahead of the retirement of an earlier run's record and of the removal of the cell's record and samples: an input can move between the two checks.
    if let Err(reason) = held_inputs(given, &binding::held_state(&lock)) {
        return usage(&reason);
    }
    if let Err(reason) = record::retired(&binding::held_state(&lock), &name) {
        return usage(&format!("KESTRIKE_CELL_STATE: {reason}"));
    }
    let began = begun(&binding::held_state(&lock), &device, left);
    // The claim is made behind `begun`: the publication holds each of the claim's four names to what the claim captured, so a claim made ahead of the removal of the cell's record and samples would refuse the record of every run that found either standing.
    let claim = match Claim::of(&lock) {
        Ok(claim) => claim,
        Err(error) => {
            let (variable, kind) = (Reader::name("STATE"), error.kind());
            return usage(&format!(
                "{variable}: the directory the admission lock holds: {kind:?}"
            ));
        }
    };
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
    } = match began
        .and_then(|()| timely(&mut now, limit_us, &device, lock))
        .and_then(|lock| {
            let manifest = approved(&manifest, device.step)?;
            let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, limit_us);
            bind(&device, manifest, &*binder, lock, clock, &base)
        }) {
        Ok(binding) => {
            let of = Tenures {
                state: &base.state,
                admitted: claim.dir(),
                binding: &binding,
                shape: &batch.shape,
                scope: (&base.run, base.cycle),
                limit_us,
                boot: &device.boot,
                binder: &*binder,
            };
            let run = |bench: &mut Bound<'_, '_>| {
                drop(cycle.take());
                let ran = run::sent(bench, &base.state, batch, clock_us, &mut Printed);
                lines = ran.lines;
                // The cell's conclusion reads a run of the five phases: this run hands it its opens and its cut, with no samples.
                phases::Ran {
                    samples: Samples::bounded(0),
                    opens: ran.opens,
                    peaks: Vec::new(),
                    drained: Vec::new(),
                    written: Vec::new(),
                    drive_seconds: Vec::new(),
                    restart_wait_us: None,
                    busy: Vec::new(),
                    concurrency: batch.shape.concurrency,
                    fills: batch.shape.concurrency,
                    journal: Default::default(),
                    lives: Vec::new(),
                    cut: ran.cut,
                }
            };
            let last = |ran: &phases::Ran| ran.opens.iter().filter_map(|open| open.session).max();
            let ran = tenures(&of, &mut io, &mut custody, run, last);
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
    drop(cycle);
    let sealing = resealed(&base.state, &claim, &mut custody);
    let held = sealing.as_ref().map(binding::held_state);
    // The record's open is the run's last one, the open ahead of the counted work. A run that reads its fills back counted them behind its first.
    let closing = Closing {
        cut: match &ran {
            Ok(ran) => ran.cut.as_ref().map(|cut| cut.what.as_str()),
            Err(refused) => Some(refused),
        },
        open: ran.as_ref().ok().and_then(|ran| ran.opens.last()),
        first: ran.as_ref().ok().and_then(|ran| ran.opens.first()),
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
        let sealed_in = held.as_deref().unwrap_or(&base.state);
        let state = stopped_in(custody.as_ref(), sealed_in);
        let boot = || Some(device.boot.clone());
        mark_written(&state, boot, || std::thread::sleep(MARK_PAUSE));
    }
    parted(sealing.or(custody), unstopped);
    exit
}

/// `measured` reads the CPUs of its own thread, which runs the owner, ahead of its first variable and of the environment's start that pins it, checks the inputs on them, and hands the run to [`bound`] as root in the host's PID namespace. Each refusal here returns 2 ahead of any act on the device or the state directory.
pub(super) fn measured(var: Var<'_>, kind: Kind<'_>) -> i32 {
    if let Err(reason) = limits_as_errors().and_then(|()| children_awaited()) {
        return usage(&reason);
    }
    let pair = match cpus().and_then(|pair| startable(&pair).map(|()| pair)) {
        Ok(pair) => pair,
        Err(reason) => return usage(&reason),
    };
    let given = match given(var, pair) {
        Ok(given) => given,
        Err(reason) => return usage(&reason),
    };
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
