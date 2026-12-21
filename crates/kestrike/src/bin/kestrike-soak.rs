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
//! `KESTRIKE_SOAK_RECEIPT` names the line-oriented receipt file.
//! The soak run opens the receipt after it acquires the state directory's owner lock and before it accesses a device.
//! `open_receipt` preserves the contents of an existing regular file.
//! A run refused before its first receipt write therefore keeps the receipt of an earlier run.
//! When the path names no entry, the open creates the receipt with `O_TMPFILE` and links it at the name after its checks, so a refusal before the link leaves no entry.
//! When the destination file system rejects `O_TMPFILE`, the error directs the user to precreate the receipt or choose a receipt path on a file system that supports `O_TMPFILE`.
//! Receipt creation requests mode `0666`. The umask clears permission bits unless the directory has a default ACL, in which case the receipt inherits that ACL with permissions limited by `0666`.
//! `/dev/stdout` and `/dev/stderr` open when they name a regular file, a pipe with a reader, or a terminal.
//! The open refuses `/dev/stdout` and `/dev/stderr` when they name a socket, as under a service manager that connects the stream to its journal.
//! With `/dev/stderr` as the receipt, receipt records share a stream with any diagnostics written to standard error.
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

use kestrike::soak::{
    BoundConfig, Locked, SMOKE, SMOKE_BOUND, SoakConfig, allows_no_iommu, complain,
    device_acceptance, exit_status, names_mappings, selected, soak_bound,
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
    let file = |state: &Locked<'_>| state.open_receipt(Path::new(&receipt_path));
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
