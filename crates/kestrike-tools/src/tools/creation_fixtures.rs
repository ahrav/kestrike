//! `creation_fixtures --quint QUINT --output DIRECTORY`

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style, Trace, case};
use crate::quint_check::creation::replay_traces;

pub const NAME: &str = "creation_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Reconciler-creation model traces for the replay against `Reconciler`: the directed recipes and seeded runs of `step`.",
    name: "creation",
    style: Style::Format,
    limit: Some(Duration::from_secs(120)),
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let traces: Vec<_> = replay_traces()
        .map(|trace| {
            Trace::new(
                trace.name,
                trace.seed,
                trace.recipe,
                trace.steps,
                |steps, recipe| case::bounded(MODEL.name, steps, recipe),
                Vec::new(),
            )
        })
        .collect();
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}
