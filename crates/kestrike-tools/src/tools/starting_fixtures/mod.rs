//! This module writes fixture traces for `quint/starting.qnt`.
//!
//! A directed trace follows one recipe of [`RECIPES`] under [`RECIPE_SEED`]. A seeded trace takes [`STEPS`]
//! steps of the model's `step` for one seed from [`SEEDS`].

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};

pub const NAME: &str = "starting_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Starting-order model traces for the replay against the supervisor core, the status cell and the agent's turn: the directed recipes and seeded runs of `step`.",
    name: "starting",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

pub const STEPS: usize = 16;
pub const RECIPE_SEED: u64 = 0x5a00;
#[rustfmt::skip]
pub const SEEDS: [(&str, u64); 6] = [
    ("step_a", 0x5ad5), ("step_b", 0x5b09), ("step_c", 0x5b1d), ("step_d", 0x5b70), ("step_e", 0x5b75), ("step_f", 0x5bb8),
];

#[rustfmt::skip]
pub const RECIPES: [(&str, &[&str]); 8] = [
    ("kill_restart", &[
        "tick(1)", "announce", "take", "serve", "kill", "tick(0)", "tick(1)", "announce", "take",
    ]),
    ("hand_over_then_start", &[
        "tick(1)", "announce", "take", "leave(false)", "handOver(false)", "handOver(true)", "take", "tick(1)",
        "announce", "take",
    ]),
    ("abandoned_hand_over", &[
        "tick(1)", "announce", "leave(false)", "tick(1)", "handOver(false)", "handOver(false)", "tick(0)", "announce",
    ]),
    ("stop_forwarded", &[
        "tick(0)", "tick(1)", "announce", "stop", "serve", "stop", "leave(false)", "tick(1)", "take",
    ]),
    ("stop_in_hand_over", &["tick(1)", "announce", "serve", "leave(false)", "take", "stop", "tick(1)"]),
    ("published_leave", &[
        "tick(1)", "announce", "leave(true)", "take", "tick(0)", "tick(1)", "announce", "stop", "kill",
    ]),
    ("stop_at_once", &["tick(0)", "stop", "tick(1)"]),
    ("stop_published_leave", &["tick(1)", "announce", "stop", "leave(true)", "take"]),
];

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let traces = fixtures::traces(&MODEL, &RECIPES, RECIPE_SEED, &SEEDS, STEPS);
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}
