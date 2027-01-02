//! The restart's form on the bound volume: an earlier incarnation's writes outstanding at a proven controller
//! disable, then its successor's same-host restart through the host's fencer, whose self Preempt-and-Abort is the
//! trial's fence, and the scans through the driver the fencer released. The case's check, under its owner lock
//! and ahead of its environment's start, is the admission of the recorded pair, by the owner lock's restart
//! admission and by the state directory's signed assignment, and then the enrollment of the
//! admitted record in the successor's fixture (`enrolled` of the hardware tests' root): a pair that fixture
//! cannot enroll ends the case there, ahead of the earlier incarnation's first write, and every successor runs
//! over that one enrollment.

use std::time::Instant;

use super::super::super::super::connect;
use super::super::super::super::disk::SpdkDisk;
use super::super::super::super::native::{Native, Spdk};
use super::super::super::{
    AbortOnUnwind, Enrolled, PATIENCE, StopFailure, Unready, arena_on, cell::tools::hex,
    check_stopped, diagnose, enrolled, last_look, locked, restart_through_the_fencer, started,
    stop_outstanding, stop_released,
};
use super::super::issue::{Fence, close, watch};
use super::super::pace::Wall;
use super::super::reading::Trial;
use super::super::reserve::{STEP, Table};
use super::super::scan::Scans;
use super::super::session::{Side, held, write_until};
use super::super::stamp::Form;
use super::super::tap::Taps;
use super::super::writer::Writer;
use super::{
    POLICY, STOP, depth, finish, open, recorded_pair, say_refused, start_alone, start_behind,
    writing,
};
use crate::bind::{Host, OwnerLock};
use crate::failover::evidence::Pair;
use crate::failover::restart::{Refused, Restarted};
use crate::host::fencer::Release;
use crate::native::{ArenaRegistration, Environment, RegistrationError, Watchdog};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, CommandTable, QuiesceProgress, Quiesced, ReservationLimits};

/// A writer's driver in its table, with the registration it leased and the count of writes it keeps in flight.
pub(in super::super) type Written<'a, 'l, N> = (
    ArenaRegistration<'a>,
    CommandTable<'a, SpdkDisk<'l, N>>,
    usize,
);

/// What a successor's restart gave: its result, what the fencer released, and what the tap saw.
pub(in super::super) type Restart<'a, 'l, N> = (
    Result<Restarted, Refused>,
    Release<'a, SpdkDisk<'l, N>>,
    Taps,
);

/// The device steps of one trial of the restart's form, in the order a trial takes them. The case on the bound
/// volume takes each from the volume; a case without hardware scripts them, so the trials' own lines run with
/// no device.
pub(in super::super) trait Incarnations<'a, 'l, N: Native> {
    /// The earlier incarnation's bring-up under `own`: its driver in a writer's table.
    fn bring_up(
        &mut self,
        own: Pair,
        limits: ReservationLimits,
    ) -> Result<Written<'a, 'l, N>, Unready>;

    /// The successor's registration of the arena, unmapped.
    fn register(&mut self) -> Result<ArenaRegistration<'a>, RegistrationError>;

    /// The successor's same-host restart through the host's fencer, over its `registration`.
    fn restart(&mut self, registration: &mut ArenaRegistration<'a>) -> Restart<'a, 'l, N>;
}

/// The device steps on the bound volume, over the one enrollment the case's check made.
struct OnVolume<'a, 'l> {
    lock: &'l OwnerLock,
    host: &'a Host,
    env: &'a Environment,
    arena: &'a BufferArena<TestPlatform>,
    clock: &'a crate::storage::BootClock,
    enrolled: &'a Enrolled,
}

impl<'a, 'l> Incarnations<'a, 'l, Spdk> for OnVolume<'a, 'l> {
    fn bring_up(
        &mut self,
        own: Pair,
        limits: ReservationLimits,
    ) -> Result<Written<'a, 'l, Spdk>, Unready> {
        writing((self.lock, self.env, self.arena), (own, limits))
    }

    fn register(&mut self) -> Result<ArenaRegistration<'a>, RegistrationError> {
        ArenaRegistration::register(self.env, self.arena, POLICY)
    }

    fn restart(&mut self, registration: &mut ArenaRegistration<'a>) -> Restart<'a, 'l, Spdk> {
        let over = (self.arena, self.clock);
        restart_through_the_fencer(self.lock, self.host, over, registration, self.enrolled)
    }
}

/// The earlier incarnation of one trial of the restart's form, over `written`, its bring-up under the recorded
/// pair, which the case's start took through `recorded_pair`, ahead of its environment's start, and the side
/// holds. It opens its medium behind a Report that shows that pair holding, and writes as the holder does. The
/// trial's seeded time behind its first completed write it ends as [`ended`] states. An incarnation whose
/// first step failed, or whose trials' regions do not lie whole on the volume, writes nothing and ends the
/// same way.
///
/// Returns the error of the shared proven stop where it failed, as [`ended`] does. A bring-up that failed is
/// returned the same way, as the trial's fault, with no write attempted, whatever it kept: the case ends
/// every failed bring-up of an earlier incarnation by its abort behind its record's end.
fn earlier<'a, N: Native>(
    side: &mut Side<'_>,
    written: Result<Written<'a, '_, N>, Unready>,
    arena: &'a BufferArena<TestPlatform>,
    trial: &mut Trial,
) -> Option<String> {
    let pace = side.steps.pace;
    let (registration, mut table, in_flight) = match written {
        Ok(written) => written,
        Err(unready) => {
            let fault = format!(
                "the earlier incarnation's bring-up failed: {}",
                unready.words
            );
            trial.fault = Some(fault.clone());
            return Some(fault);
        }
    };
    let mut writer = side.writer(trial.number, in_flight);
    let wait = side.inputs.wait(trial.number);
    // The successor scans the trial's region whole, so a plan that does not lie whole on the volume takes no
    // step past the attach: neither the reservation nor the medium is touched, and the trial fails.
    let whole = side.inputs.fits(trial.number, table.geometry().capacity());
    let whole = whole
        .then_some(())
        .ok_or("the trials' regions do not lie whole on the volume");
    let wrote = whole.map_err(str::to_owned).and_then(|()| {
        held(side, &mut table, trial)?;
        writer.start(&mut table, arena, pace);
        let waited = |writer: &Writer| writer.ready.is_some_and(|at| pace.now() >= at + wait);
        let bound = pace.now() + STEP;
        write_until(side, &mut writer, (&mut table, arena), waited, bound)?;
        writer.close();
        writer.round(&mut table, arena, pace).map(drop)
    });
    trial.fault = wrote.err();
    ended(side, (registration, table), arena, trial, writer)
}

/// The fault of a trial that would read `counted` over a table that read a loss, as [`ended`] states.
const LOST: &str =
    "the earlier incarnation's table read a loss of its device behind its proven stop";

/// The end of an earlier incarnation behind its writing, over any native: the proven stop of its table, a
/// controller disable written with the writes of `writer` outstanding, with no shutdown notice, wait or abort
/// ahead of it, proven by CC.EN and CSTS.RDY read as zero, and then the detach. An incarnation with no write
/// outstanding ends through the shared proven stop of its table, and one whose writes were outstanding ends
/// its driver through the shared proven stop behind that disable: every write ended ahead of the stop's call
/// among them, where the stop's first poll returned each one and the shared stop writes the disable. A stop
/// with writes still outstanding that stays unproven leaves the controller able to write every outstanding
/// buffer, so nothing unwinds and nothing returns: the trial's line and the record's end are written with the
/// stop's failure leading the trial's fault, and the case then parks with its table, its registration and
/// every buffer held, as the shared proven stop does. The two other ends go through the shared proven stop
/// alone, which parks by itself where its disable stays unproven, ahead of the trial's line.
///
/// A trial whose table read a loss of its device behind the proven stop takes a fault where its meeting would
/// else count it and its veto names no write, so it reads `failure` and never `counted`. The table reads the
/// loss that its driver reported at a poll, at a submit or ahead of the stop's request, as where a completion
/// poll failed or a callback staged a controller's event. The driver's proven disable discards each status
/// that a poll staged and did not deliver, and the table returns such a write with no status, as it returns a
/// write that the disable alone ended: a write with no end is then no witness of the form. A trial that reads
/// `apart`, as one whose veto names a write that a delivered event ended, keeps its word.
///
/// Returns the error of the shared proven stop where it failed. Such an error follows the proven disable and
/// consumes both of the driver's handles, with the controller attached or the arena registered for the
/// process's life: it leads the trial's fault, and the case ends by its abort behind the record's end.
/// Each stop takes its watchdog's last look where it returned ([`last_look`]), since no later step of the trial
/// runs under that watchdog: a stop that ran to its end behind its deadline returns that as its error, in the
/// same place.
pub(in super::super) fn ended<'a, N: Native>(
    side: &mut Side<'_>,
    (registration, mut table): (ArenaRegistration<'a>, CommandTable<'a, SpdkDisk<'_, N>>),
    arena: &'a BufferArena<TestPlatform>,
    trial: &mut Trial,
    mut writer: Writer,
) -> Option<String> {
    let pace = side.steps.pace;
    let failed = "the earlier incarnation's stop failed behind its proven disable";
    // The time ahead of the stop's call: the disable is written no sooner, and the notes and the writes' rows
    // hold it as the stop's time.
    let (tokens, at) = (writer.tokens(), pace.now());
    let mut out = Vec::with_capacity(tokens.len());
    let (mut unclean, mut lost) = (None, false);
    let note = if tokens.is_empty() {
        // The table may still own a reservation command that passed its deadline, which the shared stop ends.
        if let Err(error) = connect::stop_table(table, registration, STOP).and_then(last_look) {
            unclean = Some(format!("{failed}: {error}"));
        }
        "no write was outstanding at the stop".to_owned()
    } else {
        let patient = || pace.now() - at < PATIENCE.as_nanos() as u64;
        let note = match stop_outstanding(&mut table, arena, &mut out, patient) {
            Ok(stopped) => {
                check_stopped(&stopped, &tokens);
                // The stopped table answers from its own record and calls no driver.
                lost = table.lost();
                let proof = stopped.reports.last().expect("a proving register read");
                let (cc, csts) = (proof.cc, proof.csts);
                format!(
                    "the disable with writes outstanding was proven: CC {cc:#010x}, CSTS {csts:#010x}"
                )
            }
            Err(StopFailure::NotDraining(QuiesceProgress::Quiesced(Quiesced::AllReturned))) => {
                "every write ended ahead of the stop call".to_owned()
            }
            Err(failure) => {
                let fault = format!("the earlier incarnation's stop stayed unproven: {failure:?}");
                trial.notes.push((at, fault.clone()));
                // The terminals the stop's calls delivered are taken, and every write still held was outstanding.
                let taken = writer.stopped(out, at);
                trial.notes.extend(taken.err().map(|fault| (at, fault)));
                // The stop's failure leads the fault, with a fault of the writing behind it.
                trial.fault = Some(match trial.fault.take() {
                    Some(wrote) => format!("{fault}; {wrote}"),
                    None => fault.clone(),
                });
                trial.writes = Some(writer);
                side.record.trial(trial);
                side.end();
                say_refused(side.record.refused().map(str::to_owned));
                connect::hold(&fault)
            }
        };
        let Ok(disk) = table.release_idle() else {
            panic!("a quiesced table holds no pending or abandoned record");
        };
        // The shared stop proves the disable, which the stop above wrote unless its first poll returned every
        // write, and returns what failed behind it as a value: an unwind here would end the case ahead of
        // the trial's line and the record's end.
        if let Err(error) = connect::stop(disk, registration, STOP).and_then(last_look) {
            unclean = Some(format!("{failed}: {error}"));
        }
        note
    };
    trial.notes.push((at, note));
    if let Err(fault) = writer.stopped(out, at) {
        trial.fault.get_or_insert(fault);
    }
    // The writes with no end are no witness over a table that read a loss, so a writer whose meeting would
    // count the trial and whose veto names no write gives it the fault; one that reads `apart`, by its
    // meeting or by its veto, keeps its word.
    if lost && !writer.apart() {
        trial.fault.get_or_insert(LOST.to_owned());
    }
    trial.writes = Some(writer);
    let Some(stop) = unclean else {
        let detached = "the earlier incarnation detached".to_owned();
        trial.notes.push((pace.now(), detached));
        return None;
    };
    // The stop's error leads the fault, with a fault of the writing behind it.
    trial.fault = Some(match trial.fault.take() {
        Some(wrote) => format!("{stop}; {wrote}"),
        None => stop.clone(),
    });
    Some(stop)
}

/// Writes what the restart's device steps showed into `trial`: each Report whole, and the self Preempt-and-Abort
/// as the trial's fence, confirmed where Report #2 shows the own pair as the one holder.
pub(in super::super) fn tapped(side: &Side<'_>, pace: &Wall, trial: &mut Trial, taps: &Taps) {
    let (own, limits, bounds) = (side.steps.own, side.steps.limits, side.steps.bounds);
    let mut sole_registrant = None;
    for (at, (returned, bytes)) in taps.reports.iter().enumerate() {
        let returned = pace.of(*returned);
        match Table::parse(bytes, limits, own) {
            Ok(shown) if at == 0 => trial.reports.push(("report-1", returned, shown)),
            Ok(shown) => {
                sole_registrant =
                    (shown.fenced(own, &bounds)).map(|_| shown.others(own).is_empty());
                trial.reports.push(("report-2", returned, shown));
            }
            Err(refusal) => {
                // A Report the side cannot parse is a failed Report: its bytes are kept and the trial fails.
                let fault = format!("Report #{} refused its parse: {refusal:?}", at + 1);
                let note = format!("{fault}; its bytes: {}", hex(bytes));
                trial.notes.push((returned, note));
                trial.fault.get_or_insert(fault);
            }
        }
    }
    match taps.preempt {
        Some((start, end, ended)) => {
            trial.fence = Some(Fence {
                start: pace.of(start),
                end: pace.of(end),
                ended: ended.map_err(|failed| format!("{failed:?}")),
                sole_registrant,
            });
        }
        None => {
            let fault = "the restart sent no self Preempt-and-Abort".to_owned();
            trial.fault.get_or_insert(fault);
        }
    }
}

pub(in super::super) fn restart() {
    let (lock, host, enrolled, env) = start_alone(|| {
        let (lock, mappings) = locked();
        let host = Host::system();
        let limits = ReservationLimits::new(2, 2, 1_000_000, 1_000_000).unwrap();
        let behind = start_behind(
            || {
                let recorded = recorded_pair(&lock, &host)?;
                enrolled(recorded, limits)
            },
            || started(&mappings),
        );
        let (enrolled, env) = behind.unwrap_or_else(|refusal| panic!("{refusal}"));
        (lock, host, enrolled, env)
    });
    let (own, limits) = (enrolled.record.pair(), enrolled.limits);
    let pace = Wall(Instant::now());
    let names = (Form::Restart, "restart");
    let mut side = open(names, (own, limits), &pace, &[("own", own)]);
    let arena = arena_on(TestPlatform::linux(), 16, depth());
    let clock = crate::storage::BootClock::default();
    // Declared after the arena, so an unwind aborts before a returned buffer is acquired again or a registration ends.
    let guard = AbortOnUnwind;
    let mut devices = OnVolume {
        lock: &lock,
        host: &host,
        env: &env,
        arena: &arena,
        clock: &clock,
        enrolled: &enrolled,
    };
    // SAFETY: `guard` aborts the process on an unwind; a failed scan reads `failure`, which ends the trials, and each driver the trials leave ends through its proven stop below.
    let (mut successor, failed, watched, retained) =
        unsafe { trials(&mut side, (&arena, &pace), &mut devices) };
    if let Some((disk, _)) = &mut successor {
        // SAFETY: as for the trial's scans; `close` scans nothing once a read of a scan of the case failed.
        unsafe { close(&mut side, disk, &arena, &watched) };
    }
    let clean = side.end();
    let refused = side.record.refused().map(str::to_owned);
    let watchdog = last_stop(successor, failed);
    say_refused(refused);
    // The reason to end by the abort behind the record's end: a step that kept the arena registered or the
    // controller attached, or any failed bring-up of an earlier incarnation, whatever it kept. Nothing of the
    // case's finish then runs over what the step may have left. The fault is said once by the bounded writer,
    // as a kept failure of a bring-up is, and no panic stands ahead of the abort, so no panic hook writes to
    // a standard error that takes nothing. The watchdog's work ends here, with no finish under it: its last
    // look parks the thread where its deadline passed, and the case else ends by the abort.
    if let Some(fault) = retained {
        diagnose(format_args!("{fault}"));
        let _ = last_look(watchdog);
        std::process::abort();
    }
    finish(env, watchdog, guard, clean);
}

/// What the trials of the restart's form leave for the case's end, in this order: the driver a restart
/// released with its scans taken, the release of a restart that failed, each trial's scans for the closing
/// scans, and the reason to end the case by its abort. That reason is a successor's registration that failed
/// and kept the arena held, a shared proven stop that failed behind its proven disable, or any failed
/// bring-up of an earlier incarnation: it is no proof that a registration or a controller remains.
pub(in super::super) type Left<'a, 'l, N> = (
    Option<(SpdkDisk<'l, N>, ArenaRegistration<'a>)>,
    Option<(Release<'a, SpdkDisk<'l, N>>, ArenaRegistration<'a>)>,
    Vec<(u32, Scans)>,
    Option<String>,
);

/// The trials of the restart's form, one behind the other, over the device steps of `devices`. Each trial's
/// line is written at its end, with the step that failed where one did: an earlier incarnation's bring-up, a
/// stop of it that returned its failure, or the successor's registration, behind which the trial takes no
/// further step. A stop that parks writes its line only as [`ended`] states. `wall` is the clock the
/// restart's tap reads.
///
/// # Safety
///
/// As for [`watch`], for each driver a restart of `devices` releases: the caller aborts the process on an
/// unwind out of this call, and ends what the trials leave through a proven stop before the arena unmaps.
pub(in super::super) unsafe fn trials<'a, 'l, N: Native>(
    side: &mut Side<'_>,
    (arena, wall): (&'a BufferArena<TestPlatform>, &Wall),
    devices: &mut impl Incarnations<'a, 'l, N>,
) -> Left<'a, 'l, N> {
    let (mut successor, mut failed, mut watched) = (None, None, Vec::new());
    let mut retained = None;
    for number in 0..side.inputs.trials {
        let mut trial = Trial::new(number, side.inputs.region_of(number));
        // The stop of the trial before's successor, with its watchdog's last look: no later step runs under that
        // watchdog. Its error follows the proven disable and stands on this
        // trial, which takes no step.
        if let Some((disk, registration)) = successor.take()
            && let Err(error) = connect::stop(disk, registration, STOP).and_then(last_look)
        {
            let stop =
                "the successor of the trial before failed its stop behind its proven disable";
            trial.fault = Some(format!("{stop}: {error}"));
            retained.clone_from(&trial.fault);
        }
        if trial.fault.is_none() {
            let written = devices.bring_up(side.steps.own, side.steps.limits);
            if let Some(stop) = earlier(side, written, arena, &mut trial) {
                retained = Some(stop);
            }
        }
        let registered = (trial.fault.is_none()).then(|| devices.register());
        if let Some(Err(error)) = &registered {
            // The earlier incarnation's writes are in the trial: its line is written with the failed step.
            let fault = format!("the successor's registration failed: {error:?}");
            retained = error.retained.then(|| fault.clone());
            trial.fault = Some(fault);
        }
        if let Some(Ok(mut registration)) = registered {
            let (restarted, released, taps) = devices.restart(&mut registration);
            tapped(side, wall, &mut trial, &taps);
            match (restarted, released) {
                (Ok(restarted), Release::Driver(mut disk)) => {
                    let fenced = restarted.into_parts().fenced;
                    // SAFETY: the caller's contract is `watch`'s; the fencer released the driver from its idle table; a failed scan reads `failure`, which ends the trials.
                    unsafe { watch(side, &mut disk, arena, &mut trial, &fenced) };
                    successor = Some((disk, registration));
                }
                (restarted, released) => {
                    // The restart's own end leads the fault: what the tap missed stands behind it.
                    let ended = format!("the restart ended {:?}", restarted.map(drop));
                    let fault = match trial.fault.take() {
                        Some(missed) => format!("{ended}; {missed}"),
                        None => ended,
                    };
                    trial.fault = Some(fault);
                    failed = Some((released, registration));
                }
            }
        }
        let word = side.record.trial(&trial);
        watched.extend(trial.scans.take().map(|scans| (number, scans)));
        // A restart that failed keeps its release for the stop below, so no trial follows it, whatever it read.
        if word.stops() || failed.is_some() || side.record.refused().is_some() {
            break;
        }
    }
    (successor, failed, watched, retained)
}

/// The last stop of the restart's form, and the watchdog the form's finish runs under. `successor` is the
/// driver the last trial's restart released and `failed` the release of a restart that failed, each with its
/// registration. The form's end holds one of the two at most: a trial takes the stop of the successor before
/// it ahead of its own restart, and no trial follows a restart that failed. Given both, an end the form's loop
/// does not reach, this parks at its entry with both still held. Either ends through the shared proven stop.
/// The proof of the stop's disable, and ahead of it the quiesce of a table that still owns a command, take
/// [`STOP`] as polling patience and park where they stay unproven; behind the proof the stop arms its
/// teardown watchdog and returns it armed. Over this form's connect a fencer that released neither a driver
/// nor a table, unconnected or with the word that its connect refused, holds no
/// lease of a device: its connect never ran, or its refused attach gave back any lease it took, and an attach
/// that kept its controller parks in the connect. So its registration ends with no stop to prove, under a
/// teardown watchdog of its own. With neither, where the last trial ended behind its earlier incarnation's own
/// stop or at a successor's registration that failed and kept nothing, this arms a teardown watchdog for the
/// finish alone, which there has a deadline of its own behind that stop. Each watchdog returned parks where
/// it expires. So behind a stop's proven disable one deadline bounds its unregistration, its detach, the
/// form's refused line and its finish, and the form arms no watchdog behind it.
///
/// # Panics
///
/// With the error of a stop or of the unregistration, or where a watchdog does not arm. The case calls this
/// under its guard, which aborts.
pub(in super::super) fn last_stop<N: Native>(
    successor: Option<(SpdkDisk<'_, N>, ArenaRegistration<'_>)>,
    failed: Option<(Release<'_, SpdkDisk<'_, N>>, ArenaRegistration<'_>)>,
) -> Watchdog {
    if successor.is_some() && failed.is_some() {
        connect::hold("the restart's form ended with a successor and a failed release");
    }
    let stopped =
        successor.map(|(disk, registration)| connect::stop(disk, registration, STOP).unwrap());
    let released = failed.map(|(released, registration)| match released {
        Release::Unconnected | Release::Refused => {
            let unregistered = connect::unregistered(registration, connect::teardown_watchdog);
            unregistered.unwrap().0
        }
        released @ (Release::Driver(_) | Release::Outstanding(_)) => {
            stop_released(released, registration, STOP).unwrap()
        }
    });
    released
        .or(stopped)
        .unwrap_or_else(|| connect::teardown_watchdog().unwrap())
}
