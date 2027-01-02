//! Rounds that stop an owner's volume while its writes stand at the device (STOP-TAKES-TERMINALS).
//!
//! A round attaches a volume, opens it and holds the write commands of its fills at the device. It then uses a
//! served owner's stop procedure: it arms the volume with the bring-up's bound and calls `Volume::close_for_terminals`
//! until the volume quiesces. The round reads the commands its table holds at the stop, the terminals the table
//! shows taken at a reading of the stop's clock under the bound, the reading that first showed the last
//! terminal taken and the commands the table held ahead of the close that asked the driver's stop. The
//! counts are the table's, each read ahead of a close, and once more behind the last close of a stop that every
//! command returned to: the round reads nothing of what the controller holds, and its stop's time ends at the
//! table's quiesce, ahead of the controller's disable.
//!
//! INSIDE-BY-READING: a terminal counts as taken inside the bound where a reading of the stop's clock under
//! the bound shows it taken. The close at or past the bound still makes its one pick, and a terminal that pick
//! takes stands outside the count: the reading that first shows it taken is the last terminal's time.
//!
//! The device case runs `KESTRIKE_FENCE_TRIALS` rounds on one attachment, 12 where the variable is unset, each
//! with `KESTRIKE_FENCE_DEPTH` writes open. Each round attaches directly after the round before detached, and
//! the case prints each round's reading with the time its attach took. The first round's attach stands ahead
//! of every stop, so a run of N rounds times N - 1 attaches behind a stop. The case without a device runs the
//! round's body over the simulated device.
//!
//! A volume whose attach is refused hands its driver back, and the device case ends that driver with its
//! registration through the shared proven stop before it fails. A round that panics behind its attach still
//! unwinds with its controller enabled and its arena dropped: an open that is refused or outlasts the patience,
//! a fill that is refused or does not take its payload, fills that hold another count of commands than the
//! round's depth, a stop that does not quiesce inside the patience and a quiesced volume that keeps its driver.
//! The case therefore runs on a host that holds nothing else, and that host boots anew behind such a failure.

use std::time::{Duration, Instant};

use super::{CONFIG, PATIENCE, Unreachable, bound, start_under, stop, teardown, volume_of};
use crate::host::serve::STOP_WAIT_US;
use crate::native::{DmaPolicy, Watchdog};
use crate::storage::owner_fixture::{HARDWARE_UNIT, TestPlatform, hardware_storage_filling};
use crate::storage::volume_fixture::open_stepping;
use crate::storage::{
    AttachError, BufferArena, CacheVersion, Decision, Disk, EngineBudget, QuiesceProgress,
    Quiesced, ServingAuthority, Storage, TickConfig, Volume, WorkBudget,
};

/// The table slots a round's volume holds beside its writes: the storage's read commands, its metadata command
/// and the reservation commands.
const BESIDE: u32 = 16;

const TICK: TickConfig = TickConfig {
    submit_burst: 8,
    terminal_burst: 8,
    validate_bytes: 1 << 20,
};

const METADATA: usize = 40;

/// The write commands of one fill: its object lies in one extent, which holds 15 commands of [`HARDWARE_UNIT`]
/// bytes at the most.
const PER_FILL: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stopped {
    /// The data commands the table held at the stop's first close.
    pub(super) open: u32,
    /// The terminals the table showed taken at a reading of the stop's clock under the bound
    /// (INSIDE-BY-READING).
    pub(super) taken: u32,
    /// The stop clock's first reading that showed the last terminal taken, in microseconds from the first
    /// close; `None` where the stop took no terminal. A reading at or past the bound is a terminal that
    /// `taken` leaves out.
    pub(super) last_us: Option<u64>,
    /// The data commands the table held ahead of the close that asked the driver's stop; zero where no close
    /// asked it.
    pub(super) left: u32,
    /// The microseconds from the first close to the close that quiesced.
    pub(super) waited_us: u64,
    pub(super) proof: Quiesced,
}

/// The storage of a round: a key and a fill record for each fill of [`PER_FILL`] write commands that `depth`
/// commands take, and payload room for twice their bytes.
pub(super) fn storage_for(depth: u32) -> Storage<TestPlatform> {
    let body = PER_FILL as usize * HARDWARE_UNIT as usize;
    let fills = depth.div_ceil(PER_FILL) as usize;
    hardware_storage_filling(2 * fills * body + (1 << 20), body, METADATA, fills)
}

pub(super) fn table_depth(depth: u32) -> u16 {
    u16::try_from(depth + BESIDE).expect("a depth of at most 1,024 writes")
}

/// The data commands `volume`'s table holds: its pending commands less the reservation commands among them.
fn data_commands<D: Disk>(volume: &mut Volume<'_, '_, TestPlatform, D>) -> u32 {
    let table = volume.table_mut().report();
    table.pending.saturating_sub(table.reservations)
}

/// The rounds the device case runs: the count `value` holds, the value of `KESTRIKE_FENCE_TRIALS`, or 12 where
/// the variable is unset.
///
/// # Errors
///
/// In words that name the variable, for a value that is no whole number from 1 to 1,000.
pub(super) fn rounds_of(value: Option<std::ffi::OsString>) -> Result<u32, String> {
    let Some(value) = value else {
        return Ok(12);
    };
    let count = value.to_str().and_then(|text| text.parse::<u32>().ok());
    count
        .filter(|count| (1..=1_000).contains(count))
        .ok_or("KESTRIKE_FENCE_TRIALS is a whole number from 1 to 1000".to_owned())
}

/// Attaches `disk` under `authority` with a table of `table` slots, opens the volume, starts fills of
/// [`PER_FILL`] write commands until `depth` commands stand at the device, and stops the volume as a served
/// owner's stop does. `now_us` reads the stop's clock and `step` lets the device move between two polls.
///
/// # Errors
///
/// The attach's refusal, with the driver the attach handed back: nothing of the round ran over that driver,
/// and the caller ends it with the registration it leased.
///
/// # Panics
///
/// Where the open refuses, where a fill is refused or the fills hold another count than `depth`
/// commands open, and where the stop is not quiesced inside `patience_us`.
pub(super) fn stopped_with_writes_open<D: Disk>(
    storage: &Storage<TestPlatform>,
    arena: &BufferArena<TestPlatform>,
    (disk, authority): (D, ServingAuthority),
    (depth, table): (u32, u16),
    mut now_us: impl FnMut() -> u64,
    mut step: impl FnMut(),
    patience_us: u64,
) -> Result<(Stopped, D), (AttachError, D)> {
    let mut volume = Volume::attach(
        storage,
        arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        authority,
        table,
        TICK,
        &mut EngineBudget::new(1 << 26),
    )?;
    let mut out = Vec::with_capacity(16);
    let opened = now_us();
    open_stepping(
        &mut volume,
        |_| now_us().saturating_sub(opened) < patience_us,
        |volume| {
            let _ = volume.poll_storage(0, &mut out);
            out.clear();
            step();
        },
    );

    // Each fill's object is two units short of its commands' bytes, so its record's header and payload fill
    // exactly that many commands. The fills' writes stay at the device: no poll takes a terminal here.
    let mut budget = WorkBudget::new(1 << 16);
    let (mut fills, mut sent) = (Vec::new(), 0);
    while sent < depth {
        let commands = PER_FILL.min(depth - sent);
        let body = commands as usize * HARDWARE_UNIT as usize - 2 * 4096;
        let payload = vec![0x5A_u8; METADATA + body];
        let key = [fills.len() as u8 + 1; 32];
        let attempt = storage
            .begin_fill(&key, CacheVersion(0), 4, &mut budget)
            .expect("an attempt");
        let Decision::Admit(admit) = storage.decide_admission(Some(METADATA), Some(body)) else {
            panic!("an open storage admits the round's fill");
        };
        let mut fill = attempt
            .reserve_storage(admit, Some(METADATA), Some(body), 4, &mut budget)
            .expect("a reservation");
        let (mut taken, mut tries) = (0, 0);
        while taken < payload.len() && tries < 4 * PER_FILL {
            let mut io = WorkBudget::with_io(0, usize::MAX, usize::MAX);
            if let Ok(count) = fill.receive(&mut volume, &payload[taken..], &mut io) {
                taken += count;
            }
            tries += 1;
        }
        assert_eq!(taken, payload.len(), "the fill takes its payload");
        fills.push(fill);
        sent += commands;
    }
    let open = data_commands(&mut volume);
    assert_eq!(
        open, depth,
        "the fills hold {depth} write commands at the device"
    );

    volume.take_terminals_at_close(STOP_WAIT_US);
    let first = now_us();
    // The data commands the table held ahead of the close that asked the driver's stop: the first close at or
    // past the bound that left a command open behind its pick, or an earlier one whose answer shows the device
    // stopped. A close whose pick empties the table answers `AllReturned` and asks no stop.
    let mut left = None;
    // INSIDE-BY-READING: the commands the last reading showed in the table, the terminals shown taken at a
    // reading under the bound and the first reading that showed the last terminal taken.
    let (mut shown, mut taken, mut last_us) = (open, 0, None);
    let mut read = |waited: u64, held: u32| {
        if held < shown {
            shown = held;
            last_us = Some(waited);
            if waited < STOP_WAIT_US {
                taken = open - held;
            }
        }
    };
    let (proof, waited_us) = loop {
        let now = now_us();
        let waited = now.saturating_sub(first);
        let held = data_commands(&mut volume);
        // Behind the ask of the driver's stop the table hands out the terminals of the stop itself.
        if left.is_none() {
            read(waited, held);
        }
        storage.platform.ticks(&[Some(now.saturating_mul(1_000))]);
        let progress = volume.close_for_terminals();
        let returned = QuiesceProgress::Quiesced(Quiesced::AllReturned);
        let stopped = QuiesceProgress::Quiesced(Quiesced::DeviceStopped);
        let asked = waited >= STOP_WAIT_US
            || matches!(progress, QuiesceProgress::Delivering { .. })
            || progress == stopped;
        if asked && progress != returned {
            left.get_or_insert(held);
        }
        if let QuiesceProgress::Quiesced(proof) = progress {
            break (proof, waited);
        }
        assert!(waited < patience_us, "the stop quiesced: {waited} us");
        let _ = volume.poll_storage(now, &mut out);
        out.clear();
        step();
    };
    drop(fills);
    // The last close's own pick can take a terminal. Where every command returned, a reading behind that close
    // shows the table empty.
    if proof == Quiesced::AllReturned {
        read(now_us().saturating_sub(first), 0);
    }
    let left = left.unwrap_or(0);
    let (_, disk) = volume
        .release_driver()
        .map_err(|_| "quiesced")
        .expect("a quiesced volume hands its driver back");
    let stopped = Stopped {
        open,
        taken,
        last_us,
        left,
        waited_us,
        proof,
    };
    Ok((stopped, disk))
}

/// The stops of an owner's volume on the bound volume. Each round attaches under the soak store's next session,
/// holds `KESTRIKE_FENCE_DEPTH` write commands at the device, stops as a served owner's stop does, disables
/// the controller and detaches, and the next round attaches directly behind that detach. Each round prints
/// one line: the commands in the table at the stop, the terminals a reading under the bound showed taken
/// (INSIDE-BY-READING), the reading that first showed the last terminal taken, the commands in the
/// table ahead of the close that asked the driver's stop, the time to the table's quiesce and the time its
/// attach took. The case fails at the first attach that takes
/// [`PATIENCE`] or longer. A run needs a volume whose head is zeroed: over a volume that holds an earlier
/// session the first round's bootstrap ends `StaleSession`.
pub(super) fn stops() {
    let depth = super::fence_premise::depth_of(std::env::var_os("KESTRIKE_FENCE_DEPTH"))
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    let rounds = rounds_of(std::env::var_os("KESTRIKE_FENCE_TRIALS"))
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    let (mut lock, env) = bound();
    let arena = super::arena_on(TestPlatform::linux(), 16, depth + 8);
    let config = super::SpdkConfig {
        queue_depth: depth + BESIDE + 2,
        ..CONFIG
    };
    let policy = DmaPolicy {
        allow_no_iommu: true,
    };
    let clock = Instant::now();
    let patience = PATIENCE.as_micros() as u64;
    for round in 0..rounds {
        let authority = crate::soak::tenure_authority(&mut lock);
        let storage = storage_for(depth);
        let began = Instant::now();
        let (registration, disk) = start_under(&lock, &env, &arena, config, policy);
        let attach = began.elapsed();
        // A driver that keeps fewer commands than the round asks holds the table to its queue: with the read
        // share lent, the writes then take every slot but the metadata command's and the reservation commands'.
        let granted = u16::try_from(disk.geometry().queue_depth).unwrap_or(u16::MAX);
        let table = table_depth(depth).min(granted);
        let now_us = || clock.elapsed().as_micros() as u64;
        let held = (disk, authority);
        let counts = (depth, table);
        let attached =
            stopped_with_writes_open(&storage, &arena, held, counts, now_us, || {}, patience);
        // A refused attach hands its driver back: it ends with its registration through the shared proven
        // stop, and the case then fails.
        let (registration, (stopped, mut disk)) = volume_of(attached, registration);
        stop(&mut disk);
        teardown(registration, disk);
        let behind = match round {
            0 => "ahead of every stop",
            _ => "behind a stop",
        };
        let last = match stopped.last_us {
            Some(last) => format!("the last terminal shown taken at {last} us"),
            None => "no terminal taken".to_owned(),
        };
        eprintln!(
            "observe: round {round}: commands in the table at the stop {}, terminals shown taken under the \
             bound of {STOP_WAIT_US} us {}, {last}, commands in the table ahead of the close that asked the \
             driver's stop {}, the table quiesced in {} us ({:?}), the attach {behind} took {} us",
            stopped.open,
            stopped.taken,
            stopped.left,
            stopped.waited_us,
            stopped.proof,
            attach.as_micros()
        );
        assert!(
            attach < PATIENCE,
            "round {round}: the attach took {attach:?}"
        );
    }
    let watchdog =
        Watchdog::arm(Duration::from_secs(30), std::sync::Arc::new(Unreachable)).unwrap();
    env.finish(&watchdog).unwrap();
}

#[cfg(test)]
#[path = "stops_tests.rs"]
mod tests;
