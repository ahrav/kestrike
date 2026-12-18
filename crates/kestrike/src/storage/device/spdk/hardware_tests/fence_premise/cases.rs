//! The cases on the bound volume. Each attaches its drivers, runs the trials of its form through the steps of
//! `session` and `issue`, writes its record's end and its `RESULT`, ends every driver through the shared proven
//! stop, and only then reports its status. Behind each trial the issuer records, it hands the holder its word,
//! and the holder's loop starts a trial behind its first only behind that word. The holder quiesces its table
//! through `session` ahead of its record's
//! end, so that its last trial holds each terminal the stop returns; a quiesce that stays unproven within the
//! stop's patience parks the holder behind its `RESULT`, with the table, its buffers and its registration held.
//! A bring-up that fails starts no trial: an attach that failed and kept its controller parks, a driver that had
//! attached goes through the shared proven stop, and the side then ends its record with no trial and fails.
//! `restart_form` holds the restart's form.

use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::super::connect;
use super::super::super::disk::{SpdkConfig, SpdkDisk};
use super::super::super::native::Native;
use super::super::{
    AbortOnUnwind, CONFIG, Refused, Unreachable, arena_on, attach_as, bound, stop_released,
};
use super::issue::{close, fence, recorded};
use super::pace::Wall;
use super::reserve::Steps;
use super::session::{Inputs, Side, holding, limits, pair, settle};
use super::stamp::Form;
use crate::bind::{Host, OwnerLock};
use crate::failover::evidence::Pair;
use crate::host::fencer::Release;
use crate::native::{ArenaRegistration, DmaPolicy, Environment, Watchdog};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, CommandTable, Disk, EngineBudget, ReservationLimits};

mod restart_form;

pub(super) use restart_form::restart;

/// The stamped writes a writer keeps in flight, where its region and its attach grant as many.
const DEPTH: u32 = 64;
const POLICY: DmaPolicy = DmaPolicy {
    allow_no_iommu: true,
};
/// The patience of every proven stop of a case: the holder's quiesce and the stop of its driver share one, and
/// the record's lines between the two are charged to neither.
const STOP: Duration = Duration::from_secs(30);

/// The side's inputs from its `KESTRIKE_FENCE_` variables.
///
/// # Panics
///
/// With the refusal of [`Inputs::read`], which names the variable.
fn inputs() -> Inputs {
    let read = Inputs::read(|name| std::env::var_os(name));
    read.unwrap_or_else(|refusal| panic!("{refusal}"))
}

/// Opens the side `name` of `form` under `own` on this host, with its lines on standard output.
///
/// # Panics
///
/// When the host's boot identifier does not read, or as [`inputs`] and [`Side::open`] do.
fn open<'p>(
    (form, name): (Form, &str),
    (own, limits): (Pair, ReservationLimits),
    pace: &'p Wall,
    pairs: &[(&str, Pair)],
) -> Side<'p> {
    let boot = Host::system().instance_and_boot();
    let (_, boot) = boot.expect("the host's instance and boot identifier read");
    let steps = Steps::new(own, limits, pace);
    let lines = Box::new(std::io::stdout());
    Side::open((form, name), inputs(), steps, (&boot, pairs), lines)
}

/// A writer's driver under `own`, in a table as deep as the attach grants up to [`DEPTH`] writes beside the
/// reservation commands, and the count of writes the table keeps in flight.
///
/// # Errors
///
/// In words, the step of the bring-up that failed: the registration, the attach, a step of the readiness behind
/// it, or the table. No controller of this bring-up is then attached with its disable unproven: an attach that
/// failed and kept its controller parks, and a driver that had attached went through the shared proven stop
/// within [`STOP`], which parks where the disable stays unproven.
fn writing<'a, 'l>(
    (lock, env, arena): (
        &'l OwnerLock,
        &'a Environment,
        &'a BufferArena<TestPlatform>,
    ),
    (own, limits): (Pair, ReservationLimits),
) -> Result<(ArenaRegistration<'a>, CommandTable<'a, SpdkDisk<'l>>, usize), String> {
    let config = SpdkConfig {
        queue_depth: DEPTH.saturating_add(limits.commands()),
        ..CONFIG
    };
    let refused = Refused::Stops(STOP);
    let (registration, disk) =
        attach_as(lock, env, arena, (config, POLICY), (own, limits), refused)?;
    let granted = disk.geometry().queue_depth.min(config.queue_depth);
    tabled(
        (registration, disk),
        arena,
        (granted, limits.commands()),
        refused,
    )
}

/// The table of a writer's attached driver, `granted` commands deep, and the count of writes it keeps in flight
/// beside the `commands` the reservation steps take.
///
/// # Errors
///
/// In words, behind the stop of `refused`: the table's own refusal, whose driver the table hands back. A grant
/// that leaves no write beside the reservation commands is such a refusal, so no writer starts over it.
pub(super) fn tabled<'a, 'l, N: Native>(
    (registration, disk): (ArenaRegistration<'a>, SpdkDisk<'l, N>),
    arena: &'a BufferArena<TestPlatform>,
    (granted, commands): (u32, u32),
    refused: Refused,
) -> Result<
    (
        ArenaRegistration<'a>,
        CommandTable<'a, SpdkDisk<'l, N>>,
        usize,
    ),
    String,
> {
    let depth = u16::try_from(granted).unwrap_or(u16::MAX);
    let in_flight = usize::from(depth).saturating_sub(commands as usize);
    match CommandTable::new(disk, arena, depth, &mut EngineBudget::new(usize::MAX)) {
        Ok(table) => Ok((registration, table, in_flight)),
        Err((refusal, disk)) => {
            Err(refused.stopped(format!("the table: {refusal:?}"), (disk, registration)))
        }
    }
}

/// Finishes the environment behind the case's last proven stop and fails the case unless its side ended clean.
fn finish(env: Environment, guard: AbortOnUnwind, clean: bool) {
    let watchdog = Watchdog::arm(STOP, Arc::new(Unreachable)).unwrap();
    env.finish(&watchdog).unwrap();
    drop(guard);
    assert!(
        clean,
        "the side ends with a landing, a failure, a refused line or a trial it was not admitted to"
    );
}

pub(super) fn holder() {
    let (lock, env) = bound();
    assert!(
        connect::file_size_signal_blocked(),
        "the case blocks the file size signal on its thread"
    );
    let (pace, own, issuer) = (Wall(Instant::now()), pair(1), pair(2));
    let pairs = [("holder", own), ("issuer", issuer)];
    let mut side = open((Form::OtherKeys, "holder"), (own, limits()), &pace, &pairs);
    let arena = arena_on(TestPlatform::linux(), 16, DEPTH);
    let written = writing((&lock, &env, &arena), (own, limits()));
    let (registration, mut table, in_flight) = written.unwrap_or_else(|unready| {
        // No trial on a failed bring-up: the record ends behind its header, and `RESULT` counts nothing.
        side.end();
        panic!("the holder's bring-up failed: {unready}")
    });
    // Declared after the table, so an unwind aborts before the table returns a buffer the controller may still access.
    let guard = AbortOnUnwind;
    let owed = holding(&mut side, &mut table, &arena, in_flight, issuer);
    let quiesced = settle(&mut side, &mut table, owed, STOP.as_nanos() as u64);
    let clean = side.end();
    let refused = side.record.refused().map(str::to_owned);
    let Some(quiesced) = quiesced else {
        // The table still owns a command whose buffer the controller may write: nothing of the case is dropped.
        connect::hold("the holder's table stayed unquiesced")
    };
    let left = STOP.saturating_sub(Duration::from_nanos(quiesced));
    drop(connect::stop_table(table, registration, left).unwrap());
    if let Some(refused) = refused {
        // Behind the proven stop, and dropped where standard error refuses it too.
        let _ = writeln!(std::io::stderr(), "{refused}");
    }
    finish(env, guard, clean);
}

pub(super) fn issuer() {
    let (lock, env) = bound();
    assert!(
        connect::file_size_signal_blocked(),
        "the case blocks the file size signal on its thread"
    );
    let (pace, own, holder) = (Wall(Instant::now()), pair(2), pair(1));
    let pairs = [("issuer", own), ("holder", holder)];
    let mut side = open((Form::OtherKeys, "issuer"), (own, limits()), &pace, &pairs);
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    let attached = attach_as(
        &lock,
        &env,
        &arena,
        (CONFIG, POLICY),
        (own, limits()),
        Refused::Stops(STOP),
    );
    let (registration, disk) = attached.unwrap_or_else(|unready| {
        // No trial on a failed bring-up: the record ends behind its header, and `RESULT` counts nothing.
        side.end();
        panic!("the issuer's bring-up failed: {unready}")
    });
    // Declared after the driver, so an unwind aborts before a returned buffer is acquired again or the registration ends.
    let guard = AbortOnUnwind;
    // The driver between trials, each trial's scans for the closing scans, and whether the last trial took scans.
    let (mut held, mut watched, mut holds) = (Release::Driver(disk), Vec::new(), false);
    for number in 0..side.inputs.trials {
        let Release::Driver(disk) = held else {
            unreachable!("a trial starts only over a released driver")
        };
        // SAFETY: `guard` aborts the process on an unwind; the driver comes from its attach or from the idle table of the trial before, so it holds no command; a failed scan reads `failure`, which ends the trials, and the driver then ends through the proven stop below.
        let (released, mut trial) = unsafe { fence(&mut side, disk, &arena, number, holder) };
        held = released;
        let word = recorded(&mut side, &trial);
        holds = trial.scans.is_some();
        watched.extend(trial.scans.take().map(|scans| (number, scans)));
        if word.stops() || side.record.refused().is_some() || !matches!(held, Release::Driver(_)) {
            break;
        }
    }
    // A last trial that took no scans left the reservation with the holder, whose table refuses the issuer's reads.
    if let (Release::Driver(disk), true) = (&mut held, holds) {
        // SAFETY: as for the trials; `close` scans nothing once a read of a scan of the case failed.
        unsafe { close(&mut side, disk, &arena, &watched) };
    }
    let clean = side.end();
    let refused = side.record.refused().map(str::to_owned);
    drop(stop_released(held, registration, STOP).unwrap());
    say_refused(refused);
    finish(env, guard, clean);
}

/// Says the line a side's record refused on standard error, behind the case's proven stop; it is dropped where
/// standard error refuses it too.
fn say_refused(refused: Option<String>) {
    if let Some(refused) = refused {
        let _ = writeln!(std::io::stderr(), "{refused}");
    }
}
