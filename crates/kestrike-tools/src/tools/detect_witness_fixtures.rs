use std::ffi::OsString;
use std::path::Path;

use super::detect_route_fixtures::{LIMIT, STYLE, traces};
use crate::fixtures::{self, Model};
use crate::quint_check::detect_witness_recipes;

pub const NAME: &str = "detect_witness_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Detect model traces for the witness replay: one for each replayable reach recipe and one exhausted \
            then observed.",
    name: "detect",
    style: STYLE,
    limit: Some(LIMIT),
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let traces = traces(MODEL.name, detect_witness_recipes());
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}
