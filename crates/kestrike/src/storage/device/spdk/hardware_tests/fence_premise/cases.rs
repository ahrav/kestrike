//! The cases on the bound volume. Each attaches its drivers, runs the trials of its form through the steps of
//! `session` and `issue`, writes its record's end and its `RESULT`, ends every driver through the shared proven
//! stop, and only then reports its status. `restart_form` holds the restart's form.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::super::connect;
use super::super::super::disk::{SpdkConfig, SpdkDisk};
use super::super::{AbortOnUnwind, CONFIG, Unreachable, arena_on, attach_as, bound, stop_released};
use super::issue::{close, fence};
use super::pace::{Pace, Wall};
use super::reserve::Steps;
use super::session::{Inputs, Side, hold, limits, pair};
use super::stamp::{Form, UNIT};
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
/// The patience of every proven stop of a case.
const STOP: Duration = Duration::from_secs(30);

/// The side's inputs from its `KESTRIKE_FENCE_` variables.
///
/// # Panics
///
/// With the variable's name, when one is missing or no whole number, and when the region is no positive count of
/// whole units or the interval or the trial count is zero.
fn inputs() -> Inputs {
    let number = |name: &str, default: Option<u64>| {
        let name = format!("KESTRIKE_FENCE_{name}");
        match (std::env::var(&name), default) {
            (Ok(text), _) => text
                .parse()
                .unwrap_or_else(|_| panic!("{name} is a whole number")),
            (Err(_), Some(default)) => default,
            (Err(_), None) => panic!("set {name}; see the module documentation"),
        }
    };
    let record = std::env::var_os("KESTRIKE_FENCE_RECORD");
    let inputs = Inputs {
        record: record.expect("set KESTRIKE_FENCE_RECORD").into(),
        region: number("REGION", None),
        seed: number("SEED", None),
        region_bytes: number("REGION_BYTES", Some(1 << 20)),
        trials: u32::try_from(number("TRIALS", Some(1))).expect("a trial count"),
        window: number("WINDOW_MS", Some(120_000)) * 1_000_000,
        interval: number("INTERVAL_MS", Some(100)) * 1_000_000,
    };
    let whole = |bytes: u64| bytes.is_multiple_of(u64::from(UNIT));
    assert!(
        whole(inputs.region) && whole(inputs.region_bytes) && inputs.region_bytes > 0,
        "the region is a positive count of whole {UNIT}-byte units"
    );
    assert!(inputs.interval > 0 && inputs.trials > 0);
    inputs
}

/// Opens the side `name` of `form` under `own` on this host, with its lines on standard output.
fn open<'p>(
    (form, name): (Form, &str),
    (own, limits): (Pair, ReservationLimits),
    pace: &'p Wall,
    pairs: &[(&str, Pair)],
) -> Side<'p> {
    let boot = Host::system().instance_and_boot();
    let boot = boot.map_or(String::new(), |(_, boot)| boot);
    let steps = Steps::new(own, limits, pace);
    let lines = Box::new(std::io::stdout());
    Side::open((form, name), inputs(), steps, (&boot, pairs), lines)
}

/// A writer's driver under `own`, in a table as deep as the attach grants up to [`DEPTH`] writes beside the
/// reservation commands, and the count of writes the table keeps in flight.
fn writing<'a, 'l>(
    (lock, env, arena): (
        &'l OwnerLock,
        &'a Environment,
        &'a BufferArena<TestPlatform>,
    ),
    (own, limits): (Pair, ReservationLimits),
) -> (ArenaRegistration<'a>, CommandTable<'a, SpdkDisk<'l>>, usize) {
    let config = SpdkConfig {
        queue_depth: DEPTH + limits.commands(),
        ..CONFIG
    };
    let (registration, disk) = attach_as(lock, env, arena, (config, POLICY), own, limits);
    let granted = disk.geometry().queue_depth.min(config.queue_depth);
    let depth = u16::try_from(granted).expect("a table's depth");
    let table = CommandTable::new(disk, arena, depth, &mut EngineBudget::new(usize::MAX));
    let table = table.map_err(|(refusal, _)| refusal).unwrap();
    let in_flight = usize::from(depth) - limits.commands() as usize;
    (registration, table, in_flight)
}

/// Finishes the environment behind the case's last proven stop and fails the case unless its side ended clean.
fn finish(env: Environment, guard: AbortOnUnwind, clean: bool) {
    let watchdog = Watchdog::arm(STOP, Arc::new(Unreachable)).unwrap();
    env.finish(&watchdog).unwrap();
    drop(guard);
    assert!(clean, "the side ends with a landing or a failure");
}

pub(super) fn holder() {
    let (lock, env) = bound();
    let (pace, own, issuer) = (Wall(Instant::now()), pair(1), pair(2));
    let pairs = [("holder", own), ("issuer", issuer)];
    let mut side = open((Form::OtherKeys, "holder"), (own, limits()), &pace, &pairs);
    let arena = arena_on(TestPlatform::linux(), 16, DEPTH);
    let (registration, mut table, in_flight) = writing((&lock, &env, &arena), (own, limits()));
    // Declared after the table, so an unwind aborts before the table returns a buffer the controller may still access.
    let guard = AbortOnUnwind;
    for number in 0..side.inputs.trials {
        let trial = hold(&mut side, &mut table, &arena, (number, in_flight), issuer);
        let met = trial.writes.as_ref().and_then(|writer| writer.met);
        let word = side.record.trial(&trial);
        let Some(met) = met.filter(|_| !word.stops()) else {
            break;
        };
        if number + 1 < side.inputs.trials {
            pace.until(met.at + side.inputs.window + 5_000_000_000);
        }
    }
    let clean = side.end();
    drop(connect::stop_table(table, registration, STOP).unwrap());
    finish(env, guard, clean);
}

pub(super) fn issuer() {
    let (lock, env) = bound();
    let (pace, own, holder) = (Wall(Instant::now()), pair(2), pair(1));
    let pairs = [("issuer", own), ("holder", holder)];
    let mut side = open((Form::OtherKeys, "issuer"), (own, limits()), &pace, &pairs);
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    let (registration, disk) = attach_as(&lock, &env, &arena, (CONFIG, POLICY), own, limits());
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
        let word = side.record.trial(&trial);
        holds = trial.scans.is_some();
        watched.extend(trial.scans.take().map(|scans| (number, scans)));
        if word.stops() || !matches!(held, Release::Driver(_)) {
            break;
        }
    }
    // A last trial that took no scans left the reservation with the holder, whose table refuses the issuer's reads.
    if let (Release::Driver(disk), true) = (&mut held, holds) {
        // SAFETY: as for the trials; `close` scans nothing once a scan of the case failed.
        unsafe { close(&mut side, disk, &arena, &watched) };
    }
    let clean = side.end();
    drop(stop_released(held, registration, STOP).unwrap());
    finish(env, guard, clean);
}
