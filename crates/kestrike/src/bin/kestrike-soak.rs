//! With no arguments, `kestrike-soak` runs the bound soak when `KESTRIKE_DEVICE_ACCEPTANCE` is unset. Device
//! acceptance requires `KESTRIKE_DEVICE_ACCEPTANCE=1` and `KESTRIKE_MAPPINGS` naming the state directory's `mappings`
//! file.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use kestrike::failover::rollout::Family;
use kestrike::soak::{
    BoundConfig, Given, InForce, SMOKE, SMOKE_BOUND, Selected, SoakConfig, complain,
    device_acceptance, environment_refusal, exit_status, helped, names_mappings, no_iommu,
    none_given, owner_clock_reading, selected, soak_bound, soak_status, startup_notice,
};
use kestrike::version::{self, Access, Format};

const REVISION: Option<&str> = version::revision(option_env!("KESTRIKE_SOURCE_REVISION"));

const FORMATS: [Format; 9] = [
    Format::Family(Family::ShardRecord, Access::Both),
    Format::Family(Family::CoveragePage, Access::Both),
    Format::Family(Family::HostRecord, Access::Reads),
    Format::Family(Family::RecordHeader, Access::Both),
    Format::Family(Family::RecoveryBlock, Access::Both),
    Format::Family(Family::Watermark, Access::Both),
    Format::Family(Family::Assignment, Access::Reads),
    Format::Family(Family::ClockContract, Access::Writes),
    Format::Family(Family::Mappings, Access::Reads),
];

const HELP: &str = include_str!("../../help/kestrike-soak.txt");

const USAGE: &str = "kestrike-soak: usage: KESTRIKE_MAPPINGS=<state dir>/mappings KESTRIKE_SOAK_RECEIPT=<path> KESTRIKE_N_REG=<registrants, 1 to 4094> KESTRIKE_N_RESV=2 KESTRIKE_T_REPORT=<microseconds, 1 or more> KESTRIKE_T_PA=<microseconds, 1 or more> KESTRIKE_N_RETRY=<count, 1 to 4294967295> KESTRIKE_SERVING_WINDOW_US=<microseconds above max(KESTRIKE_REPORT_PERIOD_US, KESTRIKE_T_REPORT) + KESTRIKE_T_REPORT + KESTRIKE_CLOCK_ERROR_US> KESTRIKE_REPORT_PERIOD_US=<microseconds, 1 or more> KESTRIKE_CLOCK_ERROR_US=<microseconds, 0 or more> [KESTRIKE_SOAK_SECONDS=<seconds, 1 or more; 60>] [KESTRIKE_SOAK_SEED=<number; 1>] [KESTRIKE_ALLOW_NO_IOMMU=1] kestrike-soak, or KESTRIKE_DEVICE_ACCEPTANCE=1 KESTRIKE_MAPPINGS=<state dir>/mappings [KESTRIKE_ALLOW_NO_IOMMU=1] kestrike-soak";

const ACCEPTANCE_USAGE: &str = "kestrike-soak: the device acceptance mode runs with KESTRIKE_DEVICE_ACCEPTANCE=1 and KESTRIKE_MAPPINGS naming the state directory's `mappings` file";

fn number(value: Option<OsString>, default: u64) -> Option<Given<u64>> {
    let value = match value {
        None => {
            return Some(Given {
                value: default,
                given: false,
            });
        }
        Some(text) => kestrike::bind::canonical_number(text.as_encoded_bytes())?,
    };
    Some(Given { value, given: true })
}

fn ended((status, error): Ran) -> u8 {
    if let Some(error) = error {
        complain(error);
    }
    status
}

fn acceptance(selector: &OsStr) -> u8 {
    let mappings = std::env::var_os("KESTRIKE_MAPPINGS")
        .filter(|mappings| selector == "1" && names_mappings(Path::new(mappings)));
    let Some(mappings) = mappings else {
        complain(ACCEPTANCE_USAGE);
        return 2;
    };
    let allow_no_iommu = no_iommu(std::env::var_os("KESTRIKE_ALLOW_NO_IOMMU").as_deref());
    ended(exit_status(device_acceptance(
        mappings.as_ref(),
        allow_no_iommu,
    )))
}

fn main() -> ExitCode {
    ExitCode::from(status())
}

fn named(run: impl FnOnce() -> u8) -> u8 {
    let names = std::env::vars_os().map(|(name, _)| name);
    match environment_refusal(names) {
        Some(refusal) => ended((2, Some(format!("kestrike-soak: {refusal}")))),
        None => run(),
    }
}

fn clock_reading() -> u8 {
    match owner_clock_reading() {
        Ok((status, line)) => match helped(&line) {
            (0, None) => status,
            undelivered => ended(undelivered),
        },
        Err(error) => {
            complain(format_args!("kestrike-soak: {error}"));
            2
        }
    }
}

fn status() -> u8 {
    let selector = || std::env::var_os("KESTRIKE_DEVICE_ACCEPTANCE");
    let words = std::env::args_os().skip(1);
    let run = || named(|| soak(std::env::var_os, REVISION, ran));
    let accept = |selector: &OsStr| named(|| acceptance(selector));
    match selected(words, selector, run, accept) {
        Ok(Selected::Ran(status)) => status,
        Ok(Selected::Version) => version::answer("kestrike-soak", REVISION, &FORMATS),
        Ok(Selected::Help) => ended(helped(HELP.trim_end_matches('\n'))),
        Ok(Selected::Clock) => named(clock_reading),
        Ok(Selected::FormatSet) => kestrike::failover::rollout::print::word("kestrike-soak"),
        Ok(Selected::Refused(word)) => {
            complain(format_args!(
                "kestrike-soak: the command line holds {word:?}, and it takes --help, -h or format-set alone, or --version or -V, or clock-reading alone; the program reads its inputs from the environment, which kestrike-soak --help lists"
            ));
            2
        }
        Err(error) => {
            complain(format_args!("kestrike-soak: SIGXFSZ: {error}"));
            2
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

struct Run<'r> {
    mappings: &'r Path,
    receipt: &'r Path,
    config: SoakConfig,
    bound: BoundConfig,
    taken: InForce,
}

type Ran = (u8, Option<String>);

fn ran(run: Run<'_>) -> Ran {
    let Run { receipt, taken, .. } = &run;
    let outcome = soak_bound(run.mappings, run.config, run.bound, |state| {
        let file = state.open_receipt(receipt, taken)?;
        startup_notice(format_args!("kestrike-soak: {taken}"));
        Ok(file)
    });
    soak_status(outcome, receipt)
}

fn inputs(
    read: &impl Fn(&'static str) -> Option<OsString>,
) -> Result<(OsString, OsString, Given<u64>, Given<u64>), String> {
    let path = |name| read(name).ok_or_else(|| format!("missing {name}"));
    let count = |name, default, least, bound| {
        number(read(name), default)
            .filter(|number| number.value >= least)
            .ok_or_else(|| format!("invalid {name}: {bound}"))
    };
    let seconds = "1 to 18446744073709551615 seconds";
    let seed = "a number of 0 to 18446744073709551615";
    Ok((
        path("KESTRIKE_MAPPINGS")?,
        path("KESTRIKE_SOAK_RECEIPT")?,
        count("KESTRIKE_SOAK_SECONDS", 60, 1, seconds)?,
        count("KESTRIKE_SOAK_SEED", 1, 0, seed)?,
    ))
}

fn soak(
    read: impl Fn(&'static str) -> Option<OsString>,
    revision: Option<&'static str>,
    ran: impl FnOnce(Run<'_>) -> Ran,
) -> u8 {
    if none_given(&read) {
        complain(USAGE);
        return 2;
    }
    let (mappings, receipt, seconds, seed) = match inputs(&read) {
        Ok(inputs) => inputs,
        Err(refused) => {
            complain(format_args!("kestrike-soak: soak inputs: {refused}"));
            return 2;
        }
    };
    let mappings = Path::new(&mappings);
    if !names_mappings(mappings) {
        complain("kestrike-soak: KESTRIKE_MAPPINGS names the state directory's `mappings` file");
        return 2;
    }
    let allow_no_iommu = no_iommu(read("KESTRIKE_ALLOW_NO_IOMMU").as_deref());
    let (config, bound) = configs(seconds.value, seed.value, allow_no_iommu.value);
    ended(ran(Run {
        mappings,
        receipt: Path::new(&receipt),
        config,
        bound,
        taken: InForce::soak(revision, seconds, seed, allow_no_iommu, &read),
    }))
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
        asked_over(("/state/mappings", "/receipt"), given, outcome)
    }

    fn asked_over(
        (mappings, receipt): (&str, &str),
        given: &[(&'static str, &str)],
        outcome: Ran,
    ) -> (u8, Option<(Duration, u64, bool, String)>) {
        let mut handed = None;
        let read = |name: &'static str| match name {
            "KESTRIKE_MAPPINGS" => Some(mappings.into()),
            "KESTRIKE_SOAK_RECEIPT" => Some(receipt.into()),
            _ => (given.iter())
                .find(|(given, _)| *given == name)
                .map(|(_, value)| value.into()),
        };
        let status = soak(read, None, |run| {
            assert_eq!(
                (run.mappings, run.receipt),
                (Path::new(mappings), Path::new(receipt)),
                "the run gets each path as it was given"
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
        let paths = "; KESTRIKE_MAPPINGS=\"/state/mappings\" (given); KESTRIKE_SOAK_RECEIPT=\"/receipt\" (given)";
        let defaults = (
            Duration::from_secs(60),
            1,
            false,
            "inputs in force: mode soak; KESTRIKE_SOAK_SECONDS=60 (default); KESTRIKE_SOAK_SEED=1 (default); \
             KESTRIKE_ALLOW_NO_IOMMU=off (default)"
                .to_owned()
                + paths,
        );
        assert_eq!(asked(&[], (0, None)), (0, Some(defaults)));
        let relative = asked_over(("state/mappings", "receipt"), &[], (0, None));
        assert!(matches!(relative, (0, Some(_))), "{relative:?}");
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
                .to_owned()
                + paths,
        );
        for outcome in [
            (0, None),
            (1, Some("kestrike-soak: Receipt".to_owned())),
            (2, Some("kestrike-soak: arena: refused".to_owned())),
        ] {
            let status = outcome.0;
            assert_eq!(
                asked(&given, outcome),
                (status, Some(stated.clone())),
                "an outcome of status {status}"
            );
        }
        for refused in [(SECONDS, "0"), (SECONDS, "a minute"), (SEED, "-1")] {
            assert_eq!(asked(&[refused], (0, None)), (2, None), "{refused:?}");
        }
    }

    #[test]
    fn a_run_s_inputs_for_its_receipt_hold_the_revision_its_build_recorded() {
        const BUILT: &str = "0123456789abcdef0123456789abcdef01234567";
        fn default<T>(value: T) -> Given<T> {
            Given {
                value,
                given: false,
            }
        }
        let read = |name: &'static str| match name {
            "KESTRIKE_MAPPINGS" => Some("state/mappings"),
            "KESTRIKE_SOAK_RECEIPT" => Some("receipt"),
            _ => None,
        };
        let taken = |revision| {
            InForce::soak(revision, default(60), default(1), default(false), |name| {
                read(name).map(OsString::from)
            })
        };
        assert_ne!(
            taken(Some(BUILT)),
            taken(None),
            "premise: the inputs of two builds differ"
        );
        for revision in [Some(BUILT), None] {
            let mut handed = None;
            let status = soak(
                |name| read(name).map(OsString::from),
                revision,
                |run| {
                    handed = Some(run.taken);
                    (0, None)
                },
            );
            assert_eq!((status, handed), (0, Some(taken(revision))), "{revision:?}");
        }
    }

    #[test]
    fn the_seconds_and_the_seed_take_the_one_decimal_spelling_of_their_number() {
        const SECONDS: &str = "KESTRIKE_SOAK_SECONDS";
        const SEED: &str = "KESTRIKE_SOAK_SEED";
        const GREATEST: &str = "18446744073709551615";
        for name in [SECONDS, SEED] {
            for value in ["+3", "003", "00", "18446744073709551616"] {
                let refused = [(name, value)];
                assert_eq!(asked(&refused, (0, None)), (2, None), "{refused:?}");
            }
            let (status, handed) = asked(&[(name, GREATEST)], (0, None));
            let (run, seed, ..) = handed.expect("a run with the greatest number");
            let taken = match name {
                SECONDS => run.as_secs(),
                _ => seed,
            };
            assert_eq!((status, taken), (0, u64::MAX), "{name}");
        }
        let (status, handed) = asked(&[(SEED, "0")], (0, None));
        assert_eq!(
            (status, handed.map(|(_, seed, ..)| seed)),
            (0, Some(0)),
            "a seed of zero"
        );
    }
}
