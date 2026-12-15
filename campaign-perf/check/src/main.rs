//! `check build` and `check verify` expect the checkout root as their working directory.

mod building;
mod measuring;
mod recipe;
mod samples;

#[cfg(test)]
mod building_tests;
#[cfg(test)]
mod measuring_tests;
#[cfg(test)]
mod recipe_tests;
#[cfg(test)]
mod samples_tests;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
usage: check build <recipe>
       check verify --bytes <n> --seed <n> --limit-s <n>
Run from the root of the checkout. `build` reads the measure build line of the recipe's section
\"A later build of the kind\"; `verify` reads CAMPAIGN_PERF_DEVICE, CAMPAIGN_PERF_WC_MANIFEST and
CAMPAIGN_PERF_STATE_ROOT from its environment.";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let top = match std::env::current_dir() {
        Ok(top) => top,
        Err(error) => return usage(&format!("the working directory cannot be read: {error}")),
    };
    match arguments.split_first() {
        Some((command, rest)) if command == "build" => match rest {
            [recipe] => building::build(&top, &PathBuf::from(recipe)),
            _ => usage("build takes one recipe"),
        },
        Some((command, rest)) if command == "verify" => match measuring::Options::parse(rest) {
            Ok(options) => measuring::verify(&top, &options),
            Err(reason) => usage(&reason),
        },
        _ => usage("a command of build or verify"),
    }
}

fn usage(reason: &str) -> ExitCode {
    eprintln!("check: {reason}\n{USAGE}");
    ExitCode::from(2)
}
