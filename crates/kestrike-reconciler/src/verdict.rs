//! The run of `kestrike-reconciler verdict`: one read of the zone's volume listing, judged by the zone loop's own
//! volume memory at one observation, with its lines written to the writer [`report`] is handed.
//!
//! The first line reads `kestrike-reconciler: verdict zone=<zone> name=<name> volumes=<complete|incomplete>
//! observations=1 loss_run=<k>`. A complete read appends ` listed=<n>`. `<zone>` is the zone's number, `<name>` is
//! `ZoneConfig::name`, `<k>` is
//! `evidence::loss_run` of the zone's `loss_ticks`, and `<n>` counts the volume lines. A complete read then prints
//! one line for each listed volume, in the order of `VolumeId`, which puts a shorter ID first and orders IDs of
//! one length by their bytes:
//! `volume=<id> state=<state> status=<status> verdict=<Available|Impaired|Lost|none>`, each value under its variant
//! name. An incomplete read prints no volume line.
//!
//! - COMPLETE-AS-THE-LOOP: a run makes the loop's own volume read, `observe::volume_read`, the one function that
//!   feeds a listing to a volume memory, for `ZoneLoop::observe` and for this module. A read is therefore complete as
//!   `Completeness::volumes` of a tick is: the source returned a whole listing, the listing names each volume in
//!   one form and the volume memory took it. The verdict of a volume is `VolumeMemory::health` for it. This
//!   module holds no listing code, no one-form test and no verdict rule.
//! - ONE-OBSERVATION: a run makes one observation, on a volume memory it makes for that observation (`observe`),
//!   and keeps no count for the next run. The loop reads `Lost` only behind `loss_run` consecutive complete
//!   observations of state `error` with a status value, two at the least, so a volume in state `error` prints
//!   `Impaired`, or `none` under `InsufficientData`, and no run prints `Lost`.
//! - `InsufficientData` covers two cases: the provider reported that status, or its status listing left the volume
//!   out. The volume source returns one row for both, and the verdict is `none` for both.
//! - SURVEY-WRITES-NOTHING, for a command that makes source reads only: [`report`] reaches the provider through
//!   `VolumeSource::volumes` alone, one call, and its one sink is the writer it is handed. Of the configuration it
//!   takes the zone's bounds alone, which hold neither the state directory's path nor the store table's name, so
//!   it opens neither; it takes no lock, reads no watermark and publishes no status. A case of this crate holds
//!   this file's text free of the names that reach them, and a second holds its `use` lines whole and `io` and
//!   the exit codes of `cli` as the only modules its code names.

use std::collections::BTreeMap;
use std::io::{self, Write};

use kestrike::failover::attachments::Unlisted;
use kestrike::failover::loss::Health;
use kestrike::failover::records::VolumeId;
use kestrike::failover::zone_loop::config::ZoneBounds;
use kestrike::failover::zone_loop::evidence::{VolumeCondition, VolumeMemory, loss_run};
use kestrike::failover::zone_loop::observe::volume_read;
use kestrike::failover::zone_loop::sources::{ListedVolume, VolumeSource};

use crate::cli;

/// The tick number of a run's one observation, the number the loop gives its first tick.
const OBSERVATION: u64 = 1;

/// How a `verdict` run ended.
#[derive(Debug)]
pub enum Exit {
    /// The volume read was complete, whatever the verdicts.
    Complete,
    /// The listing failed or named a volume in two forms, and the run printed no volume line.
    Incomplete,
    /// The boot clock failed to read. The run called no source and wrote no line to its writer;
    /// `process::verdict` names the error on standard error, in the words of [`Exit::diagnostic`].
    Clock(io::Error),
}

impl Exit {
    /// The process exit code of this end: [`cli::EXIT_OK`], [`cli::EXIT_INCOMPLETE`] or [`cli::EXIT_OPEN`].
    pub fn code(&self) -> u8 {
        match self {
            Self::Complete => cli::EXIT_OK,
            Self::Incomplete => cli::EXIT_INCOMPLETE,
            Self::Clock(_) => cli::EXIT_OPEN,
        }
    }

    /// What this method gives for standard error, without the program's prefix: `the boot clock: <error>` for a
    /// boot clock that failed to read, and nothing for a read that was made, complete or incomplete. Behind an
    /// incomplete read the caller prints the first failure its listing names, where it names one.
    pub fn diagnostic(&self) -> Option<String> {
        match self {
            Self::Complete | Self::Incomplete => None,
            Self::Clock(error) => Some(format!("the boot clock: {error}")),
        }
    }
}

/// One listed volume's line, with a line feed.
fn line(volume: VolumeId, condition: VolumeCondition, verdict: Option<Health>) -> String {
    let VolumeCondition { state, status } = condition;
    let verdict = verdict.map_or_else(|| "none".to_owned(), |health| format!("{health:?}"));
    format!(
        "volume={} state={state:?} status={status:?} verdict={verdict}\n",
        volume.as_str()
    )
}

/// A run's one observation: a volume memory made here and fed `listed` once, as observation [`OBSERVATION`] at
/// loop time `now_us`, with the condition of each volume the memory took; `None` for an incomplete read, whose
/// memory holds nothing to print.
/// ONE-OBSERVATION rests on the memory being new: no run before this one fed it, so a volume's `error` run counts
/// this listing alone.
fn observe(
    bounds: &ZoneBounds,
    listed: Result<Vec<ListedVolume>, Unlisted>,
    now_us: u64,
) -> Option<(VolumeMemory, BTreeMap<VolumeId, VolumeCondition>)> {
    let mut memory = VolumeMemory::new(bounds);
    let taken = volume_read(&mut memory, listed, OBSERVATION, now_us).ok()?;
    let rows = BTreeMap::from_iter(taken.iter().map(|v| (v.volume, v.condition)));
    Some((memory, rows))
}

/// Reads the volumes of the zone of `bounds` once through `volumes` and writes the run's lines to `out`. A write
/// that `out` refuses leaves the returned end as it is.
///
/// `clock` gives the observation's time in microseconds on the loop's clock; `process::verdict` passes
/// `signal::boot_us`.
/// The volume memory keeps the time for the gap test of a later observation, and a run makes none, so no line
/// depends on its value. A read of it that fails ends the run ahead of the source's call.
pub fn report(
    bounds: &ZoneBounds,
    volumes: &mut impl VolumeSource,
    clock: impl FnOnce() -> io::Result<u64>,
    out: &mut impl Write,
) -> Exit {
    let now_us = match clock() {
        Ok(now_us) => now_us,
        Err(error) => return Exit::Clock(error),
    };
    let config = bounds.config();
    let observed = observe(bounds, volumes.volumes(config.zone), now_us);
    let (word, tail, exit) = match &observed {
        Some((memory, rows)) => {
            let lines: String = (rows.iter())
                .map(|(&volume, &condition)| {
                    line(volume, condition, memory.health(volume, OBSERVATION))
                })
                .collect();
            let tail = format!(" listed={}\n{lines}", rows.len());
            ("complete", tail, Exit::Complete)
        }
        None => ("incomplete", "\n".to_owned(), Exit::Incomplete),
    };
    let text = format!(
        "kestrike-reconciler: verdict zone={} name={} volumes={word} observations=1 loss_run={}{tail}",
        config.zone.0,
        config.name,
        loss_run(config.loss_ticks),
    );
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
    exit
}

#[cfg(test)]
#[path = "verdict_tests.rs"]
mod tests;
