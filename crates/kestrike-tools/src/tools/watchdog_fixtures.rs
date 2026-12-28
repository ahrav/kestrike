//! Traces of the rearmable-watchdog model, `quint/watchdog.qnt`, for the replay against `Rearmable`.
//!
//! A directed trace follows one recipe of [`RECIPES`]; a seeded trace takes [`STEPS`] steps of the model's
//! own `step` under the seed beside its name in [`SEEDS`]. Every trace records under `#meta.watchdog` its
//! recipe, which is empty for a seeded trace, its seed, its number of steps and the model's digest, and the
//! replay refuses a trace whose digest differs from the model's.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};

pub const NAME: &str = "watchdog_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Rearmable-watchdog model traces for the replay against `Rearmable`: the directed recipes and seeded runs of `step`.",
    name: "watchdog",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

pub const STEPS: usize = 10;
const RECIPE_SEED: u64 = 0x7a00;
#[rustfmt::skip]
pub const SEEDS: [(&str, u64); 6] = [
    ("step_a", 0x7a01), ("step_b", 0x7a02), ("step_c", 0x7a03), ("step_d", 0x7a04), ("step_e", 0x7a05), ("step_f", 0x7a06),
];

#[rustfmt::skip]
pub const RECIPES: [(&str, &[&str]); 5] = [
    ("idle_then_full_deadline", &["wake(3)", "rearm", "wake(1)", "wake(1)", "disarm", "rearm"]),
    ("disarm_then_rearm", &["rearm", "disarm", "wake(3)", "rearm", "pass(3)", "disarm", "wake(0)"]),
    ("partial_then_expiry", &[
        "rearm", "wake(0)", "wake(1)", "pass(1)", "wake(0)", "wake(2)", "disarm", "rearm", "disarm",
    ]),
    ("three_episodes", &[
        "rearm", "wake(1)", "disarm", "pass(3)", "rearm", "wake(1)", "disarm", "wake(3)", "rearm", "wake(3)",
    ]),
    ("disarm_at_deadline", &["rearm", "pass(2)", "disarm", "disarm"]),
];

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let traces = fixtures::traces(&MODEL, &RECIPES, RECIPE_SEED, &SEEDS, STEPS);
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}
