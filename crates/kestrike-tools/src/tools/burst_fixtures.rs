//! Traces of the burst custody model, `quint/burst.qnt`, for the replay against `Burst` over the mock port.
//!
//! A directed trace follows one recipe of [`RECIPES`]; a seeded trace takes [`STEPS`] steps of the model's
//! own `step` under the seed beside its name in [`SEEDS`]. Every trace records under `#meta.burst` its
//! recipe, which is empty for a seeded trace, its seed, its number of steps and the model's digest, and the
//! replay refuses a trace whose digest differs from the model's.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};

pub const NAME: &str = "burst_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Burst custody model traces for the replay against `Burst` over the mock port: the directed recipes and seeded runs of `step`.",
    name: "burst",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

pub const STEPS: usize = 10;
const RECIPE_SEED: u64 = 0xb570;
#[rustfmt::skip]
pub const SEEDS: [(&str, u64); 4] = [("step_a", 0xb60f), ("step_b", 0xb623), ("step_c", 0xb628), ("step_d", 0xb64d)];

/// The model's check runs the first two recipes as checked runs.
#[rustfmt::skip]
pub const RECIPES: [(&str, &[&str]); 10] = [
    ("uncertain_settles", &[
        "send(2, 1, \"untaken\")", "send(1, 1, \"no\")", "reclaim(false, true, \"ok\", true)", "send(1, 1, \"no\")",
        "complete",
    ]),
    ("unproven_holds", &[
        "send(2, 2, \"no\")", "send(2, 1, \"kept\")", "reclaim(true, false, \"ok\", true)",
        "reclaim(true, true, \"ok\", true)", "complete", "close(true)",
    ]),
    ("down", &[
        "send(2, 2, \"no\")", "reclaim(true, true, \"fail\", true)", "send(1, 1, \"no\")",
        "reclaim(true, true, \"ok\", true)", "complete", "close(true)", "complete",
    ]),
    ("lost_after_restart", &[
        "send(1, 1, \"no\")", "reclaim(true, true, \"stale\", false)", "send(2, 2, \"no\")", "close(false)",
    ]),
    ("freed", &[
        "send(2, 0, \"freed\")", "send(1, 1, \"no\")", "reclaim(false, true, \"ok\", true)", "send(2, 0, \"no\")",
        "close(false)",
    ]),
    ("kept_unsettled", &["send(2, 1, \"kept\")", "complete", "close(false)", "send(1, 1, \"no\")", "close(true)"]),
    ("lost_then_settled", &[
        "send(2, 2, \"no\")", "send(2, 1, \"untaken\")", "reclaim(false, false, \"ok\", true)", "complete",
        "close(true)", "reclaim(true, true, \"ok\", true)",
    ]),
    ("unsettled_kept", &["send(2, 1, \"kept\")", "close(false)", "complete"]),
    ("unsettled_untaken", &["send(1, 0, \"untaken\")", "close(false)", "reclaim(true, true, \"ok\", true)"]),
    ("cleanup", &[
        "send(2, 2, \"no\")", "reclaim(false, true, \"ok\", true)", "complete", "reclaim(true, true, \"ok\", true)",
        "send(2, 1, \"kept\")", "reclaim(false, true, \"fail\", false)",
    ]),
];

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let traces = fixtures::traces(&MODEL, &RECIPES, RECIPE_SEED, &SEEDS, STEPS);
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}
