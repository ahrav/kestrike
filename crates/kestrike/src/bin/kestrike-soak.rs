//! With no arguments, `kestrike-soak` runs the bound soak when `KESTRIKE_DEVICE_ACCEPTANCE` is unset. Device
//! acceptance requires `KESTRIKE_DEVICE_ACCEPTANCE=1` and `KESTRIKE_MAPPINGS` naming the state directory's `mappings`
//! file. `--help` or `-h` prints `crates/kestrike/help/kestrike-soak.txt`, which lists the variables each mode reads;
//! a command line that holds any other word, or a second word, starts neither mode.

use std::env::VarError;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use kestrike::soak::{
    BoundConfig, Locked, SMOKE, SMOKE_BOUND, Selected, SoakConfig, allows_no_iommu, complain,
    device_acceptance, exit_status, helped, names_mappings, selected, soak_bound,
};

const HELP: &str = include_str!("../../help/kestrike-soak.txt");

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

fn ended((status, error): (u8, Option<String>)) -> ExitCode {
    if let Some(error) = error {
        complain(error);
    }
    ExitCode::from(status)
}

fn acceptance(selector: &std::ffi::OsStr) -> ExitCode {
    let mappings = std::env::var_os("KESTRIKE_MAPPINGS")
        .filter(|mappings| selector == "1" && names_mappings(Path::new(mappings)));
    let Some(mappings) = mappings else {
        complain(ACCEPTANCE_USAGE);
        return ExitCode::from(2);
    };
    ended(exit_status(device_acceptance(
        mappings.as_ref(),
        allow_no_iommu(),
    )))
}

fn main() -> ExitCode {
    let selector = std::env::var_os("KESTRIKE_DEVICE_ACCEPTANCE");
    let words = std::env::args_os().skip(1);
    match selected(words, selector.as_deref(), soak, acceptance) {
        Ok(Selected::Ran(status)) => status,
        Ok(Selected::Help) => ended(helped(HELP.trim_end_matches('\n'))),
        Ok(Selected::Refused(word)) => {
            complain(format_args!(
                "kestrike-soak: the command line holds {word:?}, and it takes --help or -h alone; the program reads its inputs from the environment, which kestrike-soak --help lists"
            ));
            ExitCode::from(2)
        }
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
