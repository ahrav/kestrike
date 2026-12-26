//! The `coverage_fixtures` command writes the coverage model's directed traces for the replay against the coverage
//! client.
//!
//! Each trace follows the recipe of one run of the coverage family, under a case text that binds the run's three
//! constants: its bound, two tenures and an unfenced start. It records under `#meta.coverage` its recipe, its seed,
//! its number of steps and the model's digest. The model's actions pick from singleton sets alone under a recipe, so
//! the seed selects nothing.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};
use crate::quint_check::coverage;

pub const NAME: &str = "coverage_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Directed coverage-model traces for the replay against the coverage client of two tenures over one store.",
    name: "coverage",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    fixtures::write(
        &MODEL,
        top,
        args,
        &coverage::writer_traces(),
        fixtures::keep,
    )
}
