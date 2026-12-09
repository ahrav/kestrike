//! The `keyops_fixtures` command generates key-operation traces for replay.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};
use crate::quint_check::keyops;

pub const NAME: &str = "keyops_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Directed key-operation traces at two units for the storage replay.",
    name: "keyops",
    style: Style::RecipeWithTraceCount,
    limit: Some(Duration::from_secs(60)),
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    fixtures::write(&MODEL, top, args, &keyops::writer_traces(), fixtures::keep)
}
