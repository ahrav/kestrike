//! The replay checks `BufferArena` against traces from `quint/pool.qnt`.
//!
//! Each directed trace runs one recipe from `pool::recipes` with `RECIPE_SEED`.
//! Each named seed in [`SEEDS`] drives [`STEPS`] executions of the model's `step`.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};
use crate::quint_check::pool;

pub const NAME: &str = "pool_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Buffer-pool model traces for the replay against `BufferArena`: the directed recipes and seeded runs of `step`.",
    name: "pool",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

pub const STEPS: usize = 16;
const RECIPE_SEED: u64 = 0x9b00;
#[rustfmt::skip]
pub const SEEDS: [(&str, u64); 6] = [
    ("step_a", 0x9b01), ("step_b", 0x9b02), ("step_c", 0x9b03), ("step_d", 0x9b04), ("step_e", 0x9b05),
    ("step_f", 0x9b06),
];

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let traces = fixtures::traces(&MODEL, &pool::recipes(), RECIPE_SEED, &SEEDS, STEPS);
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}
