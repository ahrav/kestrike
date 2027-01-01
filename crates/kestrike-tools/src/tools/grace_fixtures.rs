//! Traces of the grace model, `quint/grace.qnt`, for the replay against the `grace` module.
//!
//! A directed trace follows one recipe of [`RECIPES`]; a seeded trace takes [`STEPS`] steps of the model's
//! own `step` under the seed beside its name in [`SEEDS`] or, with `--seeds=LIST`, under a seed of that list.
//! Every trace records under `#meta.grace` its recipe, which is empty for a seeded trace, its seed, its number
//! of steps and the model's digest, and the replay refuses a trace whose digest differs from the model's.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};

pub const NAME: &str = "grace_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Grace model traces for the replay against the `grace` module: the directed recipes and seeded runs of `step`, or, with --seeds=LIST, one seeded run named seed_HEX for each comma-separated seed 0xHEX.",
    name: "grace",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

pub const STEPS: usize = 16;
const RECIPE_SEED: u64 = 0x6a00;
#[rustfmt::skip]
pub const SEEDS: [(&str, u64); 6] = [
    ("step_a", 0x6a01), ("step_b", 0x6a02), ("step_c", 0x6a03), ("step_d", 0x6a04), ("step_e", 0x6a05), ("step_f", 0x6a06),
];

/// The model's check runs the first four recipes as checked runs.
#[rustfmt::skip]
pub const RECIPES: [(&str, &[&str]); 7] = [
    ("readerBeforePass", &[
        "pin(0)", "observe(0)", "remove", "retire", "begin", "visit", "visit", "complete", "release",
    ]),
    ("passBeforeReader", &[
        "begin", "visit", "pin(0)", "observe(0)", "visit", "remove", "retire", "complete", "release",
    ]),
    ("releaseAfterUnpin", &[
        "pin(0)", "observe(0)", "remove", "retire", "begin", "visit", "visit", "complete", "release", "unpin(0)",
        "begin", "visit", "visit", "complete", "release", "reuse",
    ]),
    ("terminalRefusesPins", &["pin(0)", "elsewhere", "elsewhere", "pin(1)", "pin(0)"]),
    ("refusals", &[
        "pin(0)", "pin(0)", "observe(0)", "unpin(0)", "unpin(1)", "remove", "pin(1)", "observe(1)", "begin",
    ]),
    ("keptCertificate", &[
        "begin", "visit", "visit", "complete", "begin", "pin(0)", "visit", "visit", "complete", "unpin(0)",
    ]),
    ("closingRetirement", &[
        "elsewhere", "pin(1)", "remove", "retire", "begin", "visit", "visit", "complete", "release", "elsewhere",
        "pin(0)",
    ]),
];

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let mut args = args.to_vec();
    let Some(seeds) = listed(&mut args) else {
        let traces = fixtures::traces(&MODEL, &RECIPES, RECIPE_SEED, &SEEDS, STEPS);
        return fixtures::write(&MODEL, top, &args, &traces, fixtures::keep);
    };
    let names: Vec<String> = seeds.iter().map(|seed| format!("seed_{seed:x}")).collect();
    let named: Vec<(&str, u64)> = names.iter().map(String::as_str).zip(seeds).collect();
    let traces = fixtures::traces(&MODEL, &[], RECIPE_SEED, &named, STEPS);
    fixtures::write(&MODEL, top, &args, &traces, fixtures::keep)
}

/// `listed` takes the first argument that opens with `--seeds=` out of `args` and returns the seeds it lists.
/// It returns `None` where no argument opens so and where that one holds another form. Each such argument
/// that stays is cut ahead of its first blank, since the writer's parser reads a word with a blank as a
/// value, so as the output's path behind `--output`, and refuses the word without one as an unknown option.
fn listed(args: &mut Vec<OsString>) -> Option<Vec<u64>> {
    let opens = |arg: &OsString| arg.as_encoded_bytes().starts_with(b"--seeds=");
    let first = args.iter().position(opens)?;
    let seeds = distinct(&args[first]);
    if seeds.is_some() {
        args.remove(first);
    }
    for arg in args.iter_mut().filter(|arg| opens(arg)) {
        let word = arg.to_string_lossy().into_owned();
        *arg = word.split(' ').next().unwrap_or_default().into();
    }
    seeds
}

/// The comma-separated distinct seeds of a `--seeds=LIST`, or `None` for another form.
fn distinct(arg: &OsStr) -> Option<Vec<u64>> {
    let list = arg.to_str()?.strip_prefix("--seeds=")?;
    let mut seeds = Vec::new();
    for word in list.split(',') {
        let digits = word.strip_prefix("0x")?;
        // `from_str_radix` takes a sign, which no seed has.
        if !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
            return None;
        }
        let seed = u64::from_str_radix(digits, 16).ok()?;
        if seeds.contains(&seed) {
            return None;
        }
        seeds.push(seed);
    }
    Some(seeds)
}
