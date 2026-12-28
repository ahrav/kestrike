//! The `prefix_fixtures` command writes the prefix model's directed traces for the replay against the checkpoint.
//!
//! Each trace follows one recipe of `prefix::REPLAY_TRACES` under `RECIPE_SEED` and records under `#meta.prefix`
//! its recipe, its seed, its number of steps and the model's digest. Under a recipe the model picks from singleton
//! sets alone, so the seed selects nothing.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style, Trace};
use crate::json::{Object, Value};
use crate::quint_check::prefix;

pub const NAME: &str = "prefix_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Directed prefix-model traces for the replay against the checkpoint's possibly-named set and slot reader.",
    name: "prefix",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

const RECIPE_SEED: u64 = 0xc400;

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let traces = fixtures::traces(&MODEL, &prefix::REPLAY_TRACES, RECIPE_SEED, &[], 0);
    fixtures::write(&MODEL, top, args, &traces, state_objects)
}

/// The writer's hook holds `states` to an array of objects and changes nothing, so a value of another shape
/// with the trace's length gets no record under `#meta.prefix`. It checks the shape alone, not that the
/// states are a run of the model.
fn state_objects(data: &mut Object, _: &Trace) -> Result<(), String> {
    let Some(Value::Array(states)) = data.get("states") else {
        return Err("'states' is a JSON value other than an array".to_owned());
    };
    match states
        .iter()
        .position(|state| !matches!(state, Value::Object(_)))
    {
        Some(at) => Err(format!("state {at}: a JSON value other than an object")),
        None => Ok(()),
    }
}
