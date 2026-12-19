//! The case on the bound volume. It attaches its driver, runs its trials through the steps of `session`, quiesces
//! its table through `session`, so that the last trial holds each terminal the stop returns, writes its record's
//! end and its `RESULT`, ends the driver through the shared proven stop, and only then reports its status. A
//! quiesce that stays unproven within the stop's patience parks the case behind its `RESULT`, with the table,
//! its buffers and its registration held. A bring-up that fails starts no trial: an attach that failed and kept
//! its controller parks, a driver that had attached goes through the shared proven stop, and the case then ends
//! its record behind its header and fails.

use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::super::connect;
use super::super::super::disk::{SpdkConfig, SpdkDisk};
use super::super::super::native::Native;
use super::super::{AbortOnUnwind, CONFIG, Refused, Unreachable, arena_on, attach_as, bound};
use super::pace::Wall;
use super::record::standard_output;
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

/// Opens the side `name` of `form` under `own` on this host, with its lines on a duplicate of descriptor 1
/// that the side's record holds. The case opens its side ahead of its attach, so a descriptor 1 that cannot be
/// duplicated ends the case with nothing attached.
///
/// # Panics
///
/// When the host's boot identifier does not read, when descriptor 1 cannot be duplicated, or as [`inputs`] and
/// [`Side::open`] do.
fn open<'p>(
    (form, name): (Form, &str),
    (own, limits): (Pair, ReservationLimits),
    pace: &'p Wall,
    pairs: &[(&str, Pair)],
) -> Side<'p> {
    let boot = Host::system().instance_and_boot();
    let (_, boot) = boot.expect("the host's instance and boot identifier read");
    let steps = Steps::new(own, limits, pace);
    let lines = standard_output().expect("the side duplicates descriptor 1 ahead of its attach");
    let lines = Box::new(lines);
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
        "the side ends with a landing, a failure or a refused line"
    );
}

/// Fails unless this run selected one test thread, by libtest's `--test-threads` argument or, without one, by
/// the variable `RUST_TEST_THREADS`. With any other count libtest runs its cases beside a thread of its own,
/// which writes to descriptor 1 its notice of a case that has run for a minute. Neither the side's latch nor
/// the signal mask of the case's thread covers that write: where the reader of descriptor 1 is gone, or a
/// file there stands at its limit, it ends the process with the controller attached. The check reads the
/// process's arguments and that one variable and nothing else, so a case runs it ahead of every step that
/// touches the host's binding or the device.
///
/// # Panics
///
/// Where the run selected no count of test threads, or another count than one.
fn serial() {
    let mut arguments = std::env::args();
    let mut threads = std::env::var("RUST_TEST_THREADS").ok();
    while let Some(argument) = arguments.next() {
        if argument == "--test-threads" {
            threads = arguments.next();
        } else if let Some(count) = argument.strip_prefix("--test-threads=") {
            threads = Some(count.to_owned());
        }
    }
    let one = threads.as_deref().map(str::parse::<usize>) == Some(Ok(1));
    assert!(
        one,
        "the case starts with --test-threads=1, and this run selected {threads:?}: nothing is attached"
    );
}

pub(super) fn holder() {
    serial();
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
