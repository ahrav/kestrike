//! The replay runs traces from `quint/visit.qnt` through the storage facade.
//!
//! Each directed trace runs one recipe from `visit::recipes` with `RECIPE_SEED`.
//! Each named seed in [`SEEDS`] drives [`STEPS`] executions of the model's `step`.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};
use crate::quint_check::visit;

pub const NAME: &str = "visit_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Visit model traces for the replay through the storage facade: the directed recipes and seeded runs of `step`.",
    name: "visit",
    style: Style::Record,
    limit: Some(Duration::from_secs(120)),
};

pub const STEPS: usize = 16;
const RECIPE_SEED: u64 = 0x7100;
#[rustfmt::skip]
pub const SEEDS: [(&str, u64); 4] = [("step_a", 0x23fd), ("step_b", 0x23f5), ("step_c", 0x23c5), ("step_d", 0x23bd)];

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let traces = fixtures::traces(&MODEL, &visit::recipes(), RECIPE_SEED, &SEEDS, STEPS);
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}
