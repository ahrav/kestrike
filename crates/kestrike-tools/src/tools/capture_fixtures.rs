//! The `capture_fixtures` command writes the capture model's directed traces for the storage replay.
//!
//! Each trace follows one recipe of `capture::REPLAY_TRACES` under `RECIPE_SEED` and records under
//! `#meta.capture` its recipe, its seed, its number of steps and the model's digest. The model's actions pick
//! from singleton sets alone under a recipe, so the seed selects nothing.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};
use crate::quint_check::capture;

pub const NAME: &str = "capture_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Directed capture-model traces for the replay against a live `Storage` and its capture pass.",
    name: "capture",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

const RECIPE_SEED: u64 = 0xca00;

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let traces = fixtures::traces(&MODEL, &capture::REPLAY_TRACES, RECIPE_SEED, &[], 0);
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}
