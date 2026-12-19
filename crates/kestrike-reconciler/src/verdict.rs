//! The run of `kestrike-reconciler verdict`: one read of the zone's volume listing, judged by the zone loop's own
//! volume memory at one observation, with its lines written to the writer [`report`] is handed.
//!
//! The first line reads `kestrike-reconciler: verdict zone=<zone> volumes=<complete|incomplete> observations=1
//! loss_run=<k>`, with ` listed=<n>` behind it for a complete read. `<zone>` is the zone's number, `<k>` is
//! `evidence::loss_run` of the zone's `loss_ticks`, and `<n>` counts the volume lines. A complete read then prints
//! one line for each listed volume, in the order of `VolumeId`:
//! `volume=<id> state=<state> status=<status> verdict=<Available|Impaired|Lost|none>`, each value under its variant
//! name. An incomplete read prints no volume line.
//!
//! - COMPLETE-AS-THE-LOOP: a read is complete as `Completeness::volumes` of `ZoneLoop::observe` is. The source
//!   returned a whole listing, the listing names each volume in one form (`observe::one_form`) and
//!   `VolumeMemory::observe` took it. The verdict of a volume is `VolumeMemory::health` for it. This module holds
//!   no listing code and no verdict rule.
//! - ONE-OBSERVATION: a run makes one observation and keeps no count for the next run. The loop reads `Lost` only
//!   behind `loss_run` consecutive complete `error` observations, two at the least, so a volume in state `error`
//!   prints `Impaired`, or `none` under `InsufficientData`, and no run prints `Lost`.
//! - `InsufficientData` covers two cases: the provider reported that status, or its status listing left the volume
//!   out. The volume source returns one row for both, and the verdict is `none` for both.
//! - SURVEY-WRITES-NOTHING, for a command that makes source reads only: [`report`] reaches the provider through
//!   `VolumeSource::volumes` alone, one call, and its one sink is the writer it is handed. It opens neither the
//!   store nor the service's directory, takes no lock, reads no mark and publishes no status. A case of this
//!   crate holds this file's text free of the names that reach them.

use std::collections::BTreeMap;
use std::io::{self, Write};

use kestrike::failover::attachments::Unlisted;
use kestrike::failover::loss::Health;
use kestrike::failover::records::VolumeId;
use kestrike::failover::zone_loop::evidence::{VolumeCondition, VolumeMemory, loss_run};
use kestrike::failover::zone_loop::observe::one_form;
use kestrike::failover::zone_loop::sources::VolumeSource;

use crate::cli;
use crate::config::Service;

/// The tick number of a run's one observation, the number the loop gives its first tick.
const OBSERVATION: u64 = 1;

/// How a `verdict` run ended.
#[derive(Debug)]
pub enum Exit {
    /// The volume read was complete, whatever the verdicts.
    Complete,
    /// The listing failed or named a volume in two forms, and the run printed no volume line.
    Incomplete,
    /// The boot clock failed to read. The run called no source and printed no line.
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

/// Reads the volumes of `service`'s zone once through `volumes` and writes the run's lines to `out`. `clock` gives
/// the observation's time in microseconds; the binary passes `signal::boot_us`. A write that `out` refuses leaves
/// the returned end as it is.
pub fn report(
    service: &Service,
    volumes: &mut impl VolumeSource,
    clock: impl FnOnce() -> io::Result<u64>,
    out: &mut impl Write,
) -> Exit {
    let now_us = match clock() {
        Ok(now_us) => now_us,
        Err(error) => return Exit::Clock(error),
    };
    let config = service.bounds.config();
    let listed = (volumes.volumes(config.zone))
        .and_then(|listed| one_form(&listed).then_some(listed).ok_or(Unlisted));
    let conditions: Result<Vec<(VolumeId, VolumeCondition)>, Unlisted> =
        listed.map(|listed| listed.iter().map(|v| (v.volume, v.condition)).collect());
    let mut memory = VolumeMemory::new(&service.bounds);
    let usable = memory.observe(
        conditions.as_deref().map_err(|&unlisted| unlisted),
        OBSERVATION,
        now_us,
    );
    let rows: Option<BTreeMap<VolumeId, VolumeCondition>> = (conditions.ok())
        .filter(|_| usable.is_ok())
        .map(BTreeMap::from_iter);
    let (word, exit) = match rows {
        Some(_) => ("complete", Exit::Complete),
        None => ("incomplete", Exit::Incomplete),
    };
    let mut text = format!(
        "kestrike-reconciler: verdict zone={} volumes={word} observations={OBSERVATION} loss_run={}",
        config.zone.0,
        loss_run(config.loss_ticks),
    );
    if let Some(rows) = &rows {
        text.push_str(&format!(" listed={}", rows.len()));
    }
    text.push('\n');
    for (&volume, &condition) in rows.iter().flatten() {
        let verdict = memory.health(volume, OBSERVATION);
        text.push_str(&line(volume, condition, verdict));
    }
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
    exit
}

#[cfg(test)]
#[path = "verdict_tests.rs"]
mod tests;
