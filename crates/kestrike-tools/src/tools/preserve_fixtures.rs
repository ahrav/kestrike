//! The `preserve_fixtures` command writes the preservation model's directed traces for the replay against the first
//! tenure of a takeover history.
//!
//! Each trace follows the recipe of one run of the preservation family and records under `#meta.preserve` its recipe,
//! its seed, its number of steps and the model's digest.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};
use crate::quint_check::preserve;

pub const NAME: &str = "preserve_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Directed preservation-model traces for the replay against a takeover history's first tenure.",
    name: "preserve",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let traces = preserve::writer_traces();
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}
