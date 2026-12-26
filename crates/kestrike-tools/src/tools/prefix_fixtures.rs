//! The `prefix_fixtures` command writes the prefix model's directed traces for the replay against the checkpoint.
//!
//! Each trace follows one recipe of `prefix::REPLAY_TRACES` under `RECIPE_SEED` and records under `#meta.prefix`
//! its recipe, its seed, its number of steps and the model's digest. Under a recipe the model picks from singleton
//! sets alone, so the seed selects nothing.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};
use crate::quint_check::prefix;

pub const NAME: &str = "prefix_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Directed prefix-model traces for the replay against the checkpoint's possibly-named set and slot reader.",
    name: "prefix",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

const RECIPE_SEED: u64 = 0xc400;

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let traces = fixtures::traces(&MODEL, &prefix::REPLAY_TRACES, RECIPE_SEED, &[], 0);
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}
