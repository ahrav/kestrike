//! The `siblings_fixtures` command writes one trace of `quint/siblings.qnt` for each directed run of the siblings
//! family.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};
use crate::quint_check::siblings::RUNS;

pub const NAME: &str = "siblings_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Directed traces of the model of two owners on one controller for the replay against a scripted `Drive`.",
    name: "siblings",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

const RECIPE_SEED: u64 = 0x51b5;

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let traces = fixtures::traces(&MODEL, &RUNS.map(|(run, _)| run), RECIPE_SEED, &[], 0);
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}
