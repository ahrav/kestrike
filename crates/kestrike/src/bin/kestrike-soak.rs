//! ```text
//! KESTRIKE_MAPPINGS=<state dir>/mappings KESTRIKE_SOAK_RECEIPT=<path> \
//!     KESTRIKE_N_REG=<registrants, 1 to 32766> KESTRIKE_N_RESV=2 \
//!     KESTRIKE_T_REPORT=<microseconds, 1 or more> KESTRIKE_T_PA=<microseconds, 1 or more> \
//!     KESTRIKE_N_RETRY=<count, 1 or more> KESTRIKE_SERVING_WINDOW_US=<microseconds> \
//!     KESTRIKE_REPORT_PERIOD_US=<microseconds, 1 or more> KESTRIKE_CLOCK_ERROR_US=<microseconds, 0 or more> \
//!     [KESTRIKE_SOAK_SECONDS=<seconds, 1 or more; 60>] [KESTRIKE_SOAK_SEED=<n; 1>] [KESTRIKE_ALLOW_NO_IOMMU=1] \
//!     kestrike-soak
//! ```
//!
//! `kestrike-soak` requires these eight inputs:
//!
//! - `KESTRIKE_N_REG`: a count of registrants from 1 to 32,766, so the Extended Report of `64 + 64 * (N_REG + 1)`
//!   bytes fits one 2 MiB page. A Report is conclusive for a volume record's pairs when `N_REG >= 8`.
//! - `KESTRIKE_N_RESV`: a count of reservation commands, exactly 2.
//! - `KESTRIKE_T_REPORT`: the Report's deadline, 1 or more microseconds.
//! - `KESTRIKE_T_PA`: the deadline of a Register or an Acquire, 1 or more microseconds, counted from the serving
//!   clock's reading ahead of the command's submit. A missing or falling reading defers the step to a later tick.
//! - `KESTRIKE_N_RETRY`: the serving retry bound, at least 1.
//! - `KESTRIKE_REPORT_PERIOD_US`: the period between Report submissions, 1 or more microseconds.
//! - `KESTRIKE_CLOCK_ERROR_US`: the serving clock's error bound, 0 or more microseconds.
//! - `KESTRIKE_SERVING_WINDOW_US`: the serving window after a Report's submission, in microseconds above the period
//!   plus `T_REPORT` plus the clock error.
//!
//! The five timing inputs use microseconds of `BootClock` (`CLOCK_BOOTTIME`), which counts suspended time and never
//! steps back. For a missing or out-of-bounds input, `kestrike-soak` exits with status 2 and reports the input and
//! its bound. Starting values from the gated owner case (`limits` and its `Bounds::new` in
//! `storage/device/spdk/hardware_tests/gated/owner.rs`): `N_REG` 2, `N_RESV` 2, `T_REPORT` and `T_PA` 1,000,000,
//! `N_RETRY` 1, a window of 10,000,000, a period of 100,000 and a clock error of 0.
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
//! `/var/run`. Two checks refuse a tmpfs or ramfs state directory: the path
//! check, ahead of the owner lock, and the held directory's check, ahead of
//! the mappings read and the soak store's open.
//! Only recorded kinds the driver attaches pass the mappings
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
use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use kestrike::soak::{
    BoundConfig, InForce, Locked, SMOKE, SMOKE_BOUND, SoakConfig, allows_no_iommu, complain,
    device_acceptance, environment_refusal, exit_status, names_mappings, selected, soak_bound,
};

const USAGE: &str = "kestrike-soak: usage: KESTRIKE_MAPPINGS=<state dir>/mappings KESTRIKE_SOAK_RECEIPT=<path> KESTRIKE_N_REG=<registrants, 1 to 32766> KESTRIKE_N_RESV=2 KESTRIKE_T_REPORT=<microseconds, 1 or more> KESTRIKE_T_PA=<microseconds, 1 or more> KESTRIKE_N_RETRY=<count, 1 or more> KESTRIKE_SERVING_WINDOW_US=<microseconds above KESTRIKE_REPORT_PERIOD_US + KESTRIKE_T_REPORT + KESTRIKE_CLOCK_ERROR_US> KESTRIKE_REPORT_PERIOD_US=<microseconds, 1 or more> KESTRIKE_CLOCK_ERROR_US=<microseconds, 0 or more> [KESTRIKE_SOAK_SECONDS=<seconds, 1 or more; 60>] [KESTRIKE_SOAK_SEED=<number; 1>] [KESTRIKE_ALLOW_NO_IOMMU=1] kestrike-soak, or KESTRIKE_DEVICE_ACCEPTANCE=1 KESTRIKE_MAPPINGS=<state dir>/mappings [KESTRIKE_ALLOW_NO_IOMMU=1] kestrike-soak";

const ACCEPTANCE_USAGE: &str = "kestrike-soak: the device acceptance mode runs with KESTRIKE_DEVICE_ACCEPTANCE=1 and KESTRIKE_MAPPINGS naming the state directory's `mappings` file";

fn number(value: Result<String, VarError>, default: u64) -> Option<u64> {
    match value {
        Ok(text) => text.parse().ok(),
        Err(VarError::NotPresent) => Some(default),
        Err(VarError::NotUnicode(_)) => None,
    }
}

fn run_configs(
    read: impl Fn(&'static str) -> Result<String, VarError>,
) -> Option<(SoakConfig, BoundConfig)> {
    let seconds = number(read("KESTRIKE_SOAK_SECONDS"), 60).filter(|&seconds| seconds > 0)?;
    let seed = number(read("KESTRIKE_SOAK_SEED"), 1)?;
    let allow_no_iommu = allows_no_iommu(read("KESTRIKE_ALLOW_NO_IOMMU"));
    Some(configs(seconds, seed, allow_no_iommu))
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

fn read(name: &'static str) -> Option<String> {
    std::env::var(name).ok()
}

fn main() -> ExitCode {
    if let Some(refusal) = environment_refusal(std::env::vars_os().map(|(name, _)| name)) {
        complain(format_args!("kestrike-soak: {refusal}"));
        return ExitCode::from(2);
    }
    let selector = std::env::var_os("KESTRIKE_DEVICE_ACCEPTANCE");
    match selected(selector.as_deref(), soak, acceptance) {
        Ok(status) => status,
        Err(error) => {
            complain(format_args!("kestrike-soak: SIGXFSZ: {error}"));
            ExitCode::from(2)
        }
    }
}

fn configs(seconds: u64, seed: u64, allow_no_iommu: bool) -> (SoakConfig, BoundConfig) {
    let bound = BoundConfig {
        run: Duration::from_secs(seconds),
        allow_no_iommu,
        ..SMOKE_BOUND
    };
    (SoakConfig { seed, ..SMOKE }, bound)
}

fn soak() -> ExitCode {
    let (Some(mappings), Some(receipt_path), Some((config, bound))) = (
        std::env::var_os("KESTRIKE_MAPPINGS"),
        std::env::var_os("KESTRIKE_SOAK_RECEIPT"),
        run_configs(std::env::var),
    ) else {
        complain(USAGE);
        return ExitCode::from(2);
    };
    if !names_mappings(Path::new(&mappings)) {
        complain("kestrike-soak: KESTRIKE_MAPPINGS names the state directory's `mappings` file");
        return ExitCode::from(2);
    }
    let file = |state: &Locked<'_>| {
        let mut file = state.open_receipt(Path::new(&receipt_path))?;
        let taken = InForce::soak(read);
        complain(format_args!("kestrike-soak: {taken}"));
        writeln!(file, "{}", taken.receipt_line())
            .map_err(|error| format!("receipt: the inputs line: {error}"))?;
        Ok(file)
    };
    match soak_bound(mappings.as_ref(), config, bound, file) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_takes_its_seconds_its_seed_and_its_no_iommu_choice_into_the_smoke_shape() {
        for (seconds, seed, allow_no_iommu) in [(7, 9, true), (3600, 0, false)] {
            let (config, bound) = configs(seconds, seed, allow_no_iommu);
            assert_eq!(bound.run, Duration::from_secs(seconds));
            assert_eq!(bound.allow_no_iommu, allow_no_iommu);
            assert_eq!(config.seed, seed);
            assert_eq!(
                (bound.raw_bytes, bound.metadata_units, bound.slots),
                (
                    SMOKE_BOUND.raw_bytes,
                    SMOKE_BOUND.metadata_units,
                    SMOKE_BOUND.slots
                )
            );
            assert_eq!(
                (config.keys, config.body_cap, config.capacity),
                (SMOKE.keys, SMOKE.body_cap, SMOKE.capacity)
            );
            assert_eq!(
                (config.pressure, config.cut_every, config.patience),
                (SMOKE.pressure, SMOKE.cut_every, SMOKE.patience)
            );
        }
    }

    #[test]
    fn a_run_takes_its_configuration_from_the_inputs_given_and_the_defaults_its_inputs_line_prints()
    {
        let absent = |_: &'static str| Err(VarError::NotPresent);
        let (config, bound) = run_configs(absent).unwrap();
        assert_eq!(
            (bound.run, config.seed, bound.allow_no_iommu),
            (Duration::from_secs(60), 1, false)
        );
        assert_eq!(
            InForce::soak(|_| None).to_string(),
            "inputs in force: mode soak; KESTRIKE_SOAK_SECONDS=60 (default); KESTRIKE_SOAK_SEED=1 (default); \
             KESTRIKE_ALLOW_NO_IOMMU=off (default)"
        );
        let given = |name: &'static str| match name {
            "KESTRIKE_SOAK_SECONDS" => Ok("7".to_owned()),
            "KESTRIKE_SOAK_SEED" => Ok("9".to_owned()),
            "KESTRIKE_ALLOW_NO_IOMMU" => Ok("1".to_owned()),
            _ => Err(VarError::NotPresent),
        };
        let (config, bound) = run_configs(given).unwrap();
        assert_eq!(
            (bound.run, config.seed, bound.allow_no_iommu),
            (Duration::from_secs(7), 9, true)
        );
        assert_eq!(
            InForce::soak(|name| given(name).ok()).to_string(),
            "inputs in force: mode soak; KESTRIKE_SOAK_SECONDS=7 (given); KESTRIKE_SOAK_SEED=9 (given); \
             KESTRIKE_ALLOW_NO_IOMMU=on (given)"
        );
        for (name, value) in [
            ("KESTRIKE_SOAK_SECONDS", "0"),
            ("KESTRIKE_SOAK_SECONDS", "a minute"),
            ("KESTRIKE_SOAK_SEED", "-1"),
        ] {
            let refused = |asked: &'static str| match asked == name {
                true => Ok(value.to_owned()),
                false => given(asked),
            };
            assert!(run_configs(refused).is_none(), "{name}={value}");
        }
    }

    #[test]
    fn the_usage_line_names_every_input() {
        for name in [
            "KESTRIKE_MAPPINGS=",
            "KESTRIKE_SOAK_RECEIPT=",
            "KESTRIKE_N_REG=<registrants, 1 to 32766>",
            "KESTRIKE_N_RESV=2",
            "KESTRIKE_T_REPORT=<microseconds, 1 or more>",
            "KESTRIKE_T_PA=<microseconds, 1 or more>",
            "KESTRIKE_N_RETRY=<count, 1 or more>",
            "KESTRIKE_SERVING_WINDOW_US=<microseconds above",
            "KESTRIKE_REPORT_PERIOD_US=<microseconds, 1 or more>",
            "KESTRIKE_CLOCK_ERROR_US=<microseconds, 0 or more>",
            "[KESTRIKE_SOAK_SECONDS=<seconds, 1 or more; 60>]",
            "[KESTRIKE_SOAK_SEED=<number; 1>]",
            "[KESTRIKE_ALLOW_NO_IOMMU=1]",
            "KESTRIKE_DEVICE_ACCEPTANCE=1",
        ] {
            assert!(USAGE.contains(name), "{name}");
        }
    }
}
