//! ```text
//! KESTRIKE_MAPPINGS=<state dir>/mappings KESTRIKE_SOAK_RECEIPT=<path> \
//!     KESTRIKE_N_REG=<registrants, 1 to 32766, and at most 4094 for an ebs volume> KESTRIKE_N_RESV=2 \
//!     KESTRIKE_T_REPORT=<microseconds, 1 or more> KESTRIKE_T_PA=<microseconds, 1 or more> \
//!     KESTRIKE_N_RETRY=<count, 1 to 4294967295> KESTRIKE_SERVING_WINDOW_US=<microseconds> \
//!     KESTRIKE_REPORT_PERIOD_US=<microseconds, 1 or more> KESTRIKE_CLOCK_ERROR_US=<microseconds, 0 or more> \
//!     [KESTRIKE_SOAK_SECONDS=<seconds, 1 or more; 60>] [KESTRIKE_SOAK_SEED=<n; 1>] [KESTRIKE_ALLOW_NO_IOMMU=1] \
//!     kestrike-soak
//! ```
//!
//! The soak run requires these eight inputs:
//!
//! - `KESTRIKE_N_REG`: a count of registrants from 1 to 32,766, so the Extended Report of `64 + 64 * (N_REG + 1)`
//!   bytes fits one 2 MiB page. A Report is conclusive for a volume record's pairs when `N_REG >= 8`. The attach of an
//!   `ebs` volume also refuses a Report larger than the device's largest transfer. That transfer is at most 262,144
//!   bytes, the Report of 4,094 registrants.
//! - `KESTRIKE_N_RESV`: a count of reservation commands, exactly 2.
//! - `KESTRIKE_T_REPORT`: the Report's deadline, 1 or more microseconds.
//! - `KESTRIKE_T_PA`: the deadline of a Register or an Acquire, 1 or more microseconds, counted from the serving
//!   clock's reading ahead of the command's submit. A missing or falling reading defers the step to a later tick.
//! - `KESTRIKE_N_RETRY`: the `N_retry` count of the serving bounds, from 1 to 4,294,967,295. The soak validates and
//!   stores the count; its value changes no retry of this binary.
//! - `KESTRIKE_REPORT_PERIOD_US`: the period between Report submissions, 1 or more microseconds.
//! - `KESTRIKE_CLOCK_ERROR_US`: the serving clock's error bound, 0 or more microseconds.
//! - `KESTRIKE_SERVING_WINDOW_US`: the serving window after a Report's submission, in microseconds above the period
//!   plus `T_REPORT` plus the clock error.
//!
//! The five timing inputs are 64-bit counts of microseconds of `BootClock` (`CLOCK_BOOTTIME`), whose readings are
//! nondecreasing and include suspended time. `kestrike-soak` exits with status 2 on a missing input, which it names,
//! and on an input that does not parse or is out of bounds, which it names with its bound. Starting values, under
//! which no run on a device has measured a soak pass, from the gated owner case (`limits` and its `Bounds::new` in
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

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use kestrike::failover::records::Reach;
use kestrike::soak::{
    BoundConfig, Given, InForce, SMOKE, SMOKE_BOUND, SoakConfig, SoakFailure, complain,
    device_acceptance, environment_refusal, exit_status, limits_as_errors, names_mappings,
    no_iommu, selected, soak_bound, startup_notice,
};

const USAGE: &str = "kestrike-soak: usage: KESTRIKE_MAPPINGS=<state dir>/mappings KESTRIKE_SOAK_RECEIPT=<path> KESTRIKE_N_REG=<registrants, 1 to 32766, and at most 4094 for an ebs volume> KESTRIKE_N_RESV=2 KESTRIKE_T_REPORT=<microseconds, 1 or more> KESTRIKE_T_PA=<microseconds, 1 or more> KESTRIKE_N_RETRY=<count, 1 to 4294967295> KESTRIKE_SERVING_WINDOW_US=<microseconds above KESTRIKE_REPORT_PERIOD_US + KESTRIKE_T_REPORT + KESTRIKE_CLOCK_ERROR_US> KESTRIKE_REPORT_PERIOD_US=<microseconds, 1 or more> KESTRIKE_CLOCK_ERROR_US=<microseconds, 0 or more> [KESTRIKE_SOAK_SECONDS=<seconds, 1 or more; 60>] [KESTRIKE_SOAK_SEED=<number; 1>] [KESTRIKE_ALLOW_NO_IOMMU=1] kestrike-soak, or KESTRIKE_DEVICE_ACCEPTANCE=1 KESTRIKE_MAPPINGS=<state dir>/mappings [KESTRIKE_ALLOW_NO_IOMMU=1] kestrike-soak";

const ACCEPTANCE_USAGE: &str = "kestrike-soak: the device acceptance mode runs with KESTRIKE_DEVICE_ACCEPTANCE=1 and KESTRIKE_MAPPINGS naming the state directory's `mappings` file";

fn number(value: Option<OsString>, default: u64) -> Option<Given<u64>> {
    let value = match value {
        None => {
            return Some(Given {
                value: default,
                given: false,
            });
        }
        Some(text) => text.to_str()?.parse().ok()?,
    };
    Some(Given { value, given: true })
}

fn acceptance(selector: &OsStr) -> u8 {
    let mappings = std::env::var_os("KESTRIKE_MAPPINGS")
        .filter(|mappings| selector == "1" && names_mappings(Path::new(mappings)));
    let Some(mappings) = mappings else {
        complain(ACCEPTANCE_USAGE);
        return 2;
    };
    let allow_no_iommu = no_iommu(std::env::var_os("KESTRIKE_ALLOW_NO_IOMMU").as_deref());
    let (status, error) = exit_status(device_acceptance(mappings.as_ref(), allow_no_iommu));
    if let Some(error) = error {
        complain(error);
    }
    status
}

fn main() -> ExitCode {
    ExitCode::from(status())
}

fn status() -> u8 {
    let unset = |error: std::io::Error| {
        complain(format_args!("kestrike-soak: SIGXFSZ: {error}"));
        2
    };
    if let Err(error) = limits_as_errors() {
        return unset(error);
    }
    if let Some(refusal) = environment_refusal(std::env::vars_os().map(|(name, _)| name)) {
        complain(format_args!("kestrike-soak: {refusal}"));
        return 2;
    }
    let selector = std::env::var_os("KESTRIKE_DEVICE_ACCEPTANCE");
    let run = || soak(std::env::var_os, ran);
    selected(selector.as_deref(), run, acceptance).unwrap_or_else(unset)
}

fn configs(seconds: u64, seed: u64, allow_no_iommu: bool) -> (SoakConfig, BoundConfig) {
    let bound = BoundConfig {
        run: Duration::from_secs(seconds),
        allow_no_iommu,
        ..SMOKE_BOUND
    };
    (SoakConfig { seed, ..SMOKE }, bound)
}

struct Run<'r> {
    mappings: &'r Path,
    receipt: &'r Path,
    config: SoakConfig,
    bound: BoundConfig,
    taken: InForce,
}

type Ran = Result<Option<(SoakFailure, Reach)>, String>;

fn ran(run: Run<'_>) -> Ran {
    let Run { receipt, taken, .. } = &run;
    soak_bound(run.mappings, run.config, run.bound, |state| {
        let file = state.open_receipt(receipt, taken.receipt_line())?;
        startup_notice(format_args!("kestrike-soak: {taken}"));
        Ok(file)
    })
}

fn soak(read: impl Fn(&'static str) -> Option<OsString>, ran: impl FnOnce(Run<'_>) -> Ran) -> u8 {
    let (Some(mappings), Some(receipt), Some(seconds), Some(seed)) = (
        read("KESTRIKE_MAPPINGS"),
        read("KESTRIKE_SOAK_RECEIPT"),
        number(read("KESTRIKE_SOAK_SECONDS"), 60).filter(|seconds| seconds.value > 0),
        number(read("KESTRIKE_SOAK_SEED"), 1),
    ) else {
        complain(USAGE);
        return 2;
    };
    let mappings = Path::new(&mappings);
    if !names_mappings(mappings) {
        complain("kestrike-soak: KESTRIKE_MAPPINGS names the state directory's `mappings` file");
        return 2;
    }
    let allow_no_iommu = no_iommu(read("KESTRIKE_ALLOW_NO_IOMMU").as_deref());
    let (config, bound) = configs(seconds.value, seed.value, allow_no_iommu.value);
    let stated = |name| read(name)?.into_string().ok();
    match ran(Run {
        mappings,
        receipt: Path::new(&receipt),
        config,
        bound,
        taken: InForce::soak(seconds, seed, allow_no_iommu, stated),
    }) {
        Ok(None) => 0,
        Ok(Some((failure, reach))) => {
            match failure.remedy(reach) {
                Some(remedy) => complain(format_args!(
                    "kestrike-soak: {failure:?}\nkestrike-soak: {remedy}"
                )),
                None => complain(format_args!("kestrike-soak: {failure:?}")),
            }
            1
        }
        Err(error) => {
            complain(format_args!("kestrike-soak: {error}"));
            2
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

    fn asked(
        given: &[(&'static str, &str)],
        outcome: Ran,
    ) -> (u8, Option<(Duration, u64, bool, String)>) {
        let mut handed = None;
        let read = |name: &'static str| match name {
            "KESTRIKE_MAPPINGS" => Some("state/mappings".into()),
            "KESTRIKE_SOAK_RECEIPT" => Some("receipt".into()),
            _ => (given.iter())
                .find(|(given, _)| *given == name)
                .map(|(_, value)| value.into()),
        };
        let status = soak(read, |run| {
            assert_eq!(
                (run.mappings, run.receipt),
                (Path::new("state/mappings"), Path::new("receipt"))
            );
            handed = Some((
                run.bound.run,
                run.config.seed,
                run.bound.allow_no_iommu,
                run.taken.to_string(),
            ));
            outcome
        });
        (status, handed)
    }

    #[test]
    fn a_run_is_handed_the_inputs_given_and_the_defaults_and_exits_by_its_outcome() {
        const SECONDS: &str = "KESTRIKE_SOAK_SECONDS";
        const SEED: &str = "KESTRIKE_SOAK_SEED";
        let defaults = (
            Duration::from_secs(60),
            1,
            false,
            "inputs in force: mode soak; KESTRIKE_SOAK_SECONDS=60 (default); KESTRIKE_SOAK_SEED=1 (default); \
             KESTRIKE_ALLOW_NO_IOMMU=off (default)"
                .to_owned(),
        );
        assert_eq!(asked(&[], Ok(None)), (0, Some(defaults)));
        let given = [
            (SECONDS, "7"),
            (SEED, "9"),
            ("KESTRIKE_ALLOW_NO_IOMMU", "1"),
        ];
        let stated = (
            Duration::from_secs(7),
            9,
            true,
            "inputs in force: mode soak; KESTRIKE_SOAK_SECONDS=7 (given); KESTRIKE_SOAK_SEED=9 (given); \
             KESTRIKE_ALLOW_NO_IOMMU=on (given)"
                .to_owned(),
        );
        for (outcome, status) in [
            (Ok(None), 0),
            (Ok(Some((SoakFailure::Inconclusive, Reach::Shared))), 1),
            (Ok(Some((SoakFailure::Receipt, Reach::Shared))), 1),
            (Err("arena: refused".to_owned()), 2),
        ] {
            let case = format!("{outcome:?}");
            assert_eq!(
                asked(&given, outcome),
                (status, Some(stated.clone())),
                "{case}"
            );
        }
        for refused in [(SECONDS, "0"), (SECONDS, "a minute"), (SEED, "-1")] {
            assert_eq!(asked(&[refused], Ok(None)), (2, None), "{refused:?}");
        }
    }
}
