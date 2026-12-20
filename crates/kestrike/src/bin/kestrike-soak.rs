//! ```text
//! KESTRIKE_MAPPINGS=<state dir>/mappings KESTRIKE_SOAK_RECEIPT=<path> \
//!     KESTRIKE_N_REG=<registrants> \
//!     KESTRIKE_N_RESV=2 KESTRIKE_T_REPORT=<positive microseconds> KESTRIKE_T_PA=<positive microseconds> \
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
//!
//! `KESTRIKE_T_REPORT`, `KESTRIKE_T_PA` and the three inputs whose names end in `_US` count microseconds of
//! the boot clock.
//!
//! - `KESTRIKE_N_REG`, 1 to 32766, is the most registrants a Report may list. A Report's buffer takes 64
//!   bytes for each registrant and 128 more, and the attach refuses a buffer above the device's largest
//!   transfer with `volume: Table(ReservationReserve)`: 4094 registrants fit a largest transfer of 262,144
//!   bytes.
//! - The table reserves `KESTRIKE_N_RESV` (2) slots for reservation commands.
//! - `KESTRIKE_T_REPORT` is the deadline of a Report, counted from its submission to its certification. A
//!   Report that is uncertified at its deadline ends the run with `Unserving { refusal: ReportTimeout }`.
//! - `KESTRIKE_T_PA` is the deadline of the attach's Register and of its Acquire. One that is pending at its
//!   deadline ends the attach with `Metadata { outcome: Unfenced(CommandFailed(..)) }`.
//! - `KESTRIKE_N_RETRY` is a positive count. Validation is the run's one use of it.
//! - `KESTRIKE_SERVING_WINDOW_US` is the time one certified Report keeps the volume serving, counted from that
//!   Report's submission. Validation requires
//!   `KESTRIKE_SERVING_WINDOW_US > KESTRIKE_REPORT_PERIOD_US + KESTRIKE_T_REPORT + KESTRIKE_CLOCK_ERROR_US`.
//! - `KESTRIKE_REPORT_PERIOD_US` sets the minimum interval between Report submissions. The run holds one
//!   Report at a time, so the next Report starts at the later of that interval's end and the last Report's
//!   certification. A registration of another host ends the run at the next Report.
//! - `KESTRIKE_CLOCK_ERROR_US` is a term of the window's check, the run's one use of it.
//!
//! A window stays open while each Report takes less than half of it and less than the window minus the
//! period. Under a longer Report the run ends with `Unserving { refusal: Admission(WindowExpired) }`. A Report
//! deadline at or below the period, or a window above twice the Report deadline, keeps the window open
//! through every Report that meets its deadline.
//! `kestrike-soak` checks `AttachShape::EBS` before volume attach. The check returns `Table(DepthExceedsDevice { .. })` for an effective queue depth below 16, then `Transfer { .. }` for a usable largest transfer below 262,144 bytes if the depth check passes. After a proven controller stop, `kestrike-soak` reports the refusal as `kestrike-soak: attach shape: {refusal:?} of {SHAPE:?}` and exits 2. A stop error takes precedence; an unproven stop parks the process.
//!
//! The state directory must be a 0700 directory of the running user under
//! ancestors only root or that user can write, outside `/run` and
//! `/var/run`. Only recorded kinds the driver attaches pass the mappings
//! check. Each run past the mappings check creates or bumps the shard
//! record in the state directory's `soak-store`, so it consumes one attempt
//! even when it fails later. That store stays with the bound volume for the
//! volume's whole life; a store refusal exits 2 before any device access.
//!
//! With 4 KiB reservation buffers, the soak run maps four 2 MiB hugepages on NUMA node 0 for its DMA arena. Larger buffers require additional hugepages when the arena exceeds 8 MiB.
//! In IOMMU mode the arena's registration requires a memlock limit of at least the arena's extent, 8 MiB for four hugepages.
//!
//! ```text
//! KESTRIKE_DEVICE_ACCEPTANCE=1 KESTRIKE_MAPPINGS=<state dir>/mappings [KESTRIKE_ALLOW_NO_IOMMU=1] kestrike-soak
//! ```
//!
//! The device acceptance mode exits 0 when the driver attaches and its
//! record accepts every supply, 1 when the attach or a supply is refused,
//! 2 for a usage or composition error, and 3 when the write or the flush of
//! its standard output returns an error or the write outlasts its bound.
//! The mode ignores `SIGXFSZ`, so a nonempty file write starting at or beyond
//! the process's file size limit returns `EFBIG`. The mode prints the record or
//! the refusal ahead of the stop and the teardown, so the process can still
//! run and hold the device behind a printed verdict. The attach and the
//! stop each run under a deadline of 30 seconds, and the teardown (the
//! unregistration, the detach and the environment finish) under a third.
//! The mode maps one 2 MiB hugepage on NUMA node 0 for its DMA arena, which holds its two reservation buffers of 4 KiB.

use std::env::VarError;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use kestrike::bind::OwnerLock;
use kestrike::soak::{
    BoundConfig, SMOKE, SMOKE_BOUND, SoakConfig, allows_no_iommu, complain, device_acceptance,
    exit_status, names_mappings, open_receipt, selected, soak_bound,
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

fn acceptance(selector: &std::ffi::OsStr) -> ExitCode {
    let mappings = std::env::var_os("KESTRIKE_MAPPINGS")
        .filter(|mappings| selector == "1" && names_mappings(Path::new(mappings)));
    let Some(mappings) = mappings else {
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
    let selector = std::env::var_os("KESTRIKE_DEVICE_ACCEPTANCE");
    match selected(selector.as_deref(), soak, acceptance) {
        Ok(status) => status,
        Err(error) => {
            complain(format_args!("kestrike-soak: SIGXFSZ: {error}"));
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
            match failure.remedy(reach) {
                Some(remedy) => complain(format_args!(
                    "kestrike-soak: {failure:?}\nkestrike-soak: {remedy}"
                )),
                None => complain(format_args!("kestrike-soak: {failure:?}")),
            }
            ExitCode::from(1)
        }
        Err(error) => {
            complain(format_args!("kestrike-soak: {error}"));
            ExitCode::from(2)
        }
    }
}
