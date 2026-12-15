//! Traces of the fill authority model, `quint/fill.qnt`, for the replay against the fill table.
//!
//! A directed trace follows one recipe of [`RECIPES`]; a seeded trace takes [`STEPS`] steps of the model's
//! own `step` with the corresponding seed from [`SEEDS`].

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};
use crate::quint_check::fill;

pub const NAME: &str = "fill_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Fill authority model traces for the replay against the fill table: the directed recipes and seeded runs of `step`.",
    name: "fill",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

pub const STEPS: usize = 8;
const RECIPE_SEED: u64 = 0x1f10;
#[rustfmt::skip]
pub const SEEDS: [(&str, u64); 4] = [("step_a", 0x1f11), ("step_b", 0x1f12), ("step_c", 0x1f13), ("step_d", 0x1f14)];

#[rustfmt::skip]
pub const RECIPES: [(&str, &[&str]); 5] = [
    ("replacement", fill::REPLACEMENT),
    ("exhausted", fill::EXHAUSTED),
    ("full", &[
        "begin(0)", "revoke(0)", "begin(1)", "begin(0)", "revoke(0)", "depart(2)", "service", "begin(0)", "depart(1)",
        "depart(3)", "service",
    ]),
    ("in_progress", &[
        "service", "revoke(1)", "begin(1)", "begin(1)", "depart(1)", "begin(1)", "revoke(1)", "begin(1)", "service",
        "begin(0)", "begin(0)",
    ]),
    ("second_record", &["begin(0)", "begin(1)", "begin(1)", "revoke(1)", "begin(1)"]),
];

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let traces = fixtures::traces(&MODEL, &RECIPES, RECIPE_SEED, &SEEDS, STEPS);
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}
