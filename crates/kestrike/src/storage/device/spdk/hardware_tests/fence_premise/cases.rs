//! The case on the bound volume. It attaches its driver, runs its trials through the steps of `session`, quiesces
//! its table through `session`, so that the last trial holds each terminal the stop returns, writes its record's
//! end and its `RESULT`, ends the driver through the shared proven stop, and only then reports its status. A
//! quiesce that stays unproven within the stop's patience parks the case behind its `RESULT`, with the table,
//! its buffers and its registration held.

use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::super::connect;
use super::super::super::disk::{SpdkConfig, SpdkDisk};
use super::super::{AbortOnUnwind, CONFIG, Unreachable, arena_on, attach_as, bound};
use super::pace::Wall;
use super::reserve::Steps;
use super::session::{Inputs, Side, holding, limits, pair, settle};
use super::stamp::Form;
use crate::bind::{Host, OwnerLock};
use crate::failover::evidence::Pair;
use crate::native::{ArenaRegistration, DmaPolicy, Environment, Watchdog};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, CommandTable, Disk, EngineBudget, ReservationLimits};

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
    assert!(
        clean,
        "the side ends with a landing, a failure or a refused line"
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
    let (registration, mut table, in_flight) = writing((&lock, &env, &arena), (own, limits()));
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
