//! The `saturation_fixtures` command writes the saturation model's directed traces for the replay against the suffix
//! log and the checkpoint's possibly-named set.
//!
//! Each trace follows one recipe of `saturation::REPLAY_TRACES` under `saturation::REPLAY_SEED`, which picks the ends
//! of the suffix steps, and records under `#meta.saturation` its recipe, its seed, its number of steps and the model's
//! digest.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};
use crate::quint_check::saturation::{REPLAY_SEED, REPLAY_TRACES};

pub const NAME: &str = "saturation_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Directed saturation-model traces for the replay against the suffix log and the possibly-named set.",
    name: "saturation",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let traces = fixtures::traces(&MODEL, &REPLAY_TRACES, REPLAY_SEED, &[], 0);
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}
