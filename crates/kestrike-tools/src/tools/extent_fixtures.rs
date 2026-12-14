//! The replay checks `ExtentAllocator` against traces from `quint/extent.qnt`.
//!
//! A directed trace follows one recipe of `extent::recipes` under the seed `RECIPE_SEED`.
//! Each named seed in [`SEEDS`] drives [`STEPS`] executions of the model's `step`.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};
use crate::quint_check::extent;

pub const NAME: &str = "extent_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Extent-allocator model traces for the replay against `ExtentAllocator`: the directed recipes and seeded runs of `step`.",
    name: "extent",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

pub const STEPS: usize = 24;
const RECIPE_SEED: u64 = 0xe700;
#[rustfmt::skip]
pub const SEEDS: [(&str, u64); 6] = [
    ("step_a", 0xe701), ("step_b", 0xe702), ("step_c", 0xe703), ("step_d", 0xe704), ("step_e", 0xe705),
    ("step_f", 0xe706),
];

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let traces = fixtures::traces(&MODEL, &extent::recipes(), RECIPE_SEED, &SEEDS, STEPS);
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}
