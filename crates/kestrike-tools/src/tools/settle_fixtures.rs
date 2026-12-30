//! Traces of the settle-rule model, `quint/settle.qnt`, for the replay against `Namespace`.
//!
//! A directed trace follows one recipe of [`RECIPES`]; a seeded trace takes [`STEPS`] steps of the model's
//! own `step` under the seed its name carries, in the order of [`SEEDS`]. Every trace records under
//! `#meta.settle`, after Quint's `format`, its recipe, which is empty for a seeded trace, its seed, its
//! number of steps and the model's digest. The replay refuses a trace whose digest differs from the model's
//! or whose states number other than its recorded steps plus one.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style, Trace, case};

pub const NAME: &str = "settle_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Settle-rule model traces for the replay against `Namespace`: the directed recipes and seeded runs of `step`.",
    name: "settle",
    style: Style::FormatRecord,
    limit: Some(Duration::from_secs(120)),
};

pub const STEPS: usize = 24;
const RECIPE_SEED: u64 = 0x5e77;
pub const SEEDS: [u64; 4] = [0x5e771e, 0xa11ce, 0xddba11, 0x7e57];

/// The model's check runs the five recipes as checked runs.
#[rustfmt::skip]
pub const RECIPES: [(&str, &[&str]); 5] = [
    ("refused_order", &[
        "admit(1, 1)", "settle(3, false)", "settle(2, false)", "refuse(3)", "end", "unbind", "refuse(3)", "refuse(2)",
    ]),
    ("free_slot", &[
        "settle(2, true)", "refuse(2)", "refuse(1)", "route(2)", "admit(3, 1)", "settle(2, true)", "end", "release(1)",
    ]),
    ("pressure", &[
        "admit(1, 1)", "end", "unbind", "admit(2, 2)", "end", "unbind", "refuse(3)", "refuse(4)", "settle(4, false)",
        "route(1)", "release(1)", "release(2)",
    ]),
    ("replaced", &[
        "admit(2, 1)", "settle(3, true)", "replace", "settle(1, false)", "end", "release(1)", "refuse(1)",
        "admit(2, 1)", "settle(3, true)", "end", "unbind", "route(3)",
    ]),
    ("superseded", &[
        "admit(1, 1)", "replace", "supersede(1)", "admit(1, 2)", "settle(3, false)", "supersede(2)", "refuse(2)",
        "release(1)", "release(2)",
    ]),
];

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let directed = RECIPES
        .iter()
        .map(|&(name, recipe)| trace(name.to_owned(), RECIPE_SEED, Some(recipe)));
    let seeded = SEEDS
        .iter()
        .map(|&seed| trace(format!("step_{seed:x}"), seed, None));
    let traces: Vec<Trace> = directed.chain(seeded).collect();
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}

fn trace(name: String, seed: u64, recipe: Option<&'static [&'static str]>) -> Trace {
    Trace::new(name, seed, recipe, STEPS, case::settle, Vec::new())
}
