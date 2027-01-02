use std::ffi::OsString;
use std::path::Path;

use crate::fixtures::{self, Model, Style, Trace};
use crate::quint_check::{binder_recipes, binder_trace_case};

pub const NAME: &str = "binder_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Binder model traces for the replay against two binder processes: the campaign, the lock-gap prefix and the trace of a boot's change.",
    name: "binder",
    style: Style::Recipe,
    limit: None,
};

const SEED: u64 = 0x915;

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let traces: Vec<Trace> = binder_recipes()
        .iter()
        .map(|(name, recipe)| {
            let recipe: Vec<&str> = recipe.iter().map(String::as_str).collect();
            Trace::new(
                (*name).to_owned(),
                SEED,
                Some(&recipe),
                0,
                |_, recipe| binder_trace_case(recipe.unwrap_or_default()),
                Vec::new(),
            )
        })
        .collect();
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}
