//! ```text
//! KESTRIKE_MAPPINGS=<state dir>/mappings KESTRIKE_SOAK_RECEIPT=<path> \
//!     KESTRIKE_N_REG=<registrants> \
//!     KESTRIKE_N_RESV=2 KESTRIKE_T_REPORT=<positive owner-clock units> KESTRIKE_T_PA=<positive owner-clock units> \
//!     KESTRIKE_N_RETRY=<positive count> KESTRIKE_SERVING_WINDOW_US=<microseconds> \
//!     KESTRIKE_REPORT_PERIOD_US=<positive microseconds> KESTRIKE_CLOCK_ERROR_US=<microseconds> \
//!     [KESTRIKE_SOAK_SECONDS=<n>] [KESTRIKE_SOAK_SEED=<n>] [KESTRIKE_ALLOW_NO_IOMMU=1] \
//!     kestrike-soak
//! ```
//!
//! The soak run exits 0 when the soak drained with no failure, 1 when it
//! recorded a failure, a failed receipt write included, or ended
//! inconclusive, and 2 for a usage error, a receipt it cannot create, a
//! composition error, a stop, unregistration or detach error, or a drain,
//! environment finish or arena release error of a run that recorded no
//! failure. A stop that stays unproven keeps the process parked with its
//! mappings and outstanding commands held.
//! An unregistration, a detach or an environment finish that ends at or
//! past the teardown's deadline of 30 seconds keeps the process parked too,
//! with no exit status.
//!
//! The state directory must be a 0700 directory of the running user under
//! ancestors only root or that user can write, outside `/run` and
//! `/var/run`. Only recorded kinds the driver attaches pass the mappings
//! check. Each run past the mappings check creates or bumps the shard
//! record in the state directory's `soak-store`, so it consumes one attempt
//! even when it fails later. That store stays with the bound volume for the
//! volume's whole life; a store refusal exits 2 before any device access.
//!
//! ```text
//! KESTRIKE_DEVICE_ACCEPTANCE=1 KESTRIKE_MAPPINGS=<state dir>/mappings [KESTRIKE_ALLOW_NO_IOMMU=1] kestrike-soak
//! ```
//!
//! The device acceptance mode exits 0 when the driver attaches and its
//! record accepts every supply, 1 when the attach or a supply is refused,
//! and 2 for a usage or composition error. The mode prints the record or
//! the refusal ahead of the stop and the teardown, so the process can still
//! run and hold the device behind a printed verdict. The attach and the
//! stop each run under a deadline of 30 seconds, and the teardown (the
//! unregistration, the detach and the environment finish) under a third.
//! An attach, a stop or a teardown that outlives its deadline keeps the
//! process parked with no exit status and with the custody it holds at that
//! point. An attach that expires ahead of the device lock's acquisition
//! parks without the lock, and so does a teardown that expires behind a
//! detach that ended on time. A parked thread makes at most one attempt at
//! a notice on standard error, and a standard error that refuses the notice
//! drops it.

use std::env::VarError;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use kestrike::bind::OwnerLock;
use kestrike::soak::{
    BoundConfig, SMOKE, SMOKE_BOUND, SoakConfig, allows_no_iommu, device_acceptance, exit_status,
    names_mappings, open_receipt, soak_bound,
};

const ACCEPTANCE_USAGE: &str = "kestrike-soak: the device acceptance mode runs with KESTRIKE_DEVICE_ACCEPTANCE=1 and KESTRIKE_MAPPINGS naming the state directory's `mappings` file";

fn number(name: &str, default: u64) -> Option<u64> {
    match std::env::var(name) {
        Ok(text) => text.parse().ok(),
        Err(VarError::NotPresent) => Some(default),
        Err(VarError::NotUnicode(_)) => None,
    }
}

fn allow_no_iommu() -> bool {
    allows_no_iommu(std::env::var("KESTRIKE_ALLOW_NO_IOMMU"))
}

fn complain(line: impl std::fmt::Display) {
    let _ = writeln!(std::io::stderr().lock(), "{line}");
}

fn acceptance() -> ExitCode {
    let Some(mappings) = std::env::var_os("KESTRIKE_MAPPINGS")
        .filter(|mappings| names_mappings(Path::new(mappings)))
    else {
        complain(ACCEPTANCE_USAGE);
        return ExitCode::from(2);
    };
    let (status, error) = exit_status(device_acceptance(mappings.as_ref(), allow_no_iommu()));
    if let Some(error) = error {
        complain(error);
    }
    ExitCode::from(status)
}

fn main() -> ExitCode {
    match std::env::var_os("KESTRIKE_DEVICE_ACCEPTANCE") {
        None => soak(),
        Some(value) if value == "1" => acceptance(),
        Some(_) => {
            complain(ACCEPTANCE_USAGE);
            ExitCode::from(2)
        }
    }
}

fn soak() -> ExitCode {
    let (Some(mappings), Some(receipt_path), Some(seconds), Some(seed)) = (
        std::env::var_os("KESTRIKE_MAPPINGS"),
        std::env::var_os("KESTRIKE_SOAK_RECEIPT"),
        number("KESTRIKE_SOAK_SECONDS", 60).filter(|&seconds| seconds > 0),
        number("KESTRIKE_SOAK_SEED", 1),
    ) else {
        complain(
            "kestrike-soak: set KESTRIKE_MAPPINGS and KESTRIKE_SOAK_RECEIPT, and give numbers, KESTRIKE_SOAK_SECONDS above zero",
        );
        return ExitCode::from(2);
    };
    if !names_mappings(Path::new(&mappings)) {
        complain("kestrike-soak: KESTRIKE_MAPPINGS names the state directory's `mappings` file");
        return ExitCode::from(2);
    }
    let bound = BoundConfig {
        run: Duration::from_secs(seconds),
        allow_no_iommu: allow_no_iommu(),
        ..SMOKE_BOUND
    };
    let file = |state: &OwnerLock| open_receipt(Path::new(&receipt_path), state);
    match soak_bound(mappings.as_ref(), SoakConfig { seed, ..SMOKE }, bound, file) {
        Ok(None) => ExitCode::SUCCESS,
        Ok(Some((failure, reach))) => {
            complain(format_args!("kestrike-soak: {failure:?}"));
            if let Some(remedy) = failure.remedy(reach) {
                complain(format_args!("kestrike-soak: {remedy}"));
            }
            ExitCode::from(1)
        }
        Err(error) => {
            complain(format_args!("kestrike-soak: {error}"));
            ExitCode::from(2)
        }
    }
}
