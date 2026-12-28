//! The `suffix_fixtures` command writes the suffix model's directed traces for the replay against the suffix log and its
//! store steps.
//!
//! Each trace follows the recipe of one run of the suffix family, under a case text that binds the run's bound and
//! its uncertified limit, and records under `#meta.suffix` its recipe, its seed, its number of steps, that limit
//! and the model's digest.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};
use crate::quint_check::suffix;

pub const NAME: &str = "suffix_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Directed suffix-model traces for the replay against the suffix log, its delta region and its store steps.",
    name: "suffix",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    fixtures::write(&MODEL, top, args, &suffix::writer_traces(), fixtures::keep)
}
