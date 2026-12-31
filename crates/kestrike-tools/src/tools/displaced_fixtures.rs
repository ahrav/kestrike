//! The `displaced_fixtures` command writes the displaced writer model's directed traces for the replay against the
//! suffix log and the possibly named slots.
//!
//! Each trace follows the recipe of one run of the displaced family under that run's bounds and switches, and records
//! under `#meta.displaced` its recipe, its seed, its number of steps, the constants its case binds and the model's
//! digest. Two attempts of one block can lie in flight at once, so the seed picks the one that lands.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};
use crate::quint_check::displaced;

pub const NAME: &str = "displaced_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Directed displaced-model traces for the replay against the suffix log and the checkpoint slots.",
    name: "displaced",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    fixtures::write(
        &MODEL,
        top,
        args,
        &displaced::writer_traces(),
        fixtures::keep,
    )
}
