//! `Reconciler` replay consumes the volume-loss fixtures; `fixtures::loss::left_out` defines which histories qualify.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, OutputPolicy, Pooled, Style, Trace};
use crate::json::{Object, Value};
use crate::quint_check::{LOSS_REPLAY_STYLE, loss_replay_jobs};

pub const NAME: &str = "loss_fixtures";

const MODEL: Model = Model {
    tool: NAME,
    about: "Volume-loss model traces for the replay against `Reconciler`: directed recipes and seeded runs of `step`.",
    name: "loss",
    style: Style::Format,
    limit: Some(Duration::from_secs(300)),
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let pool = Pooled {
        model: &MODEL,
        output: OutputPolicy::EmptyResolved,
        style: LOSS_REPLAY_STYLE,
        sources: &[],
        invariant: None,
    };
    fixtures::write_pooled(
        &pool,
        top,
        args,
        |_| loss_replay_jobs().map_err(|error| error.to_string()),
        replayable,
    )
}

fn replayable(data: &Object, _: &Trace) -> Result<(), String> {
    let Some(Value::Array(states)) = data.get("states") else {
        return Err("the trace holds no loss state: the states are not a list".into());
    };
    match fixtures::loss::left_out(states) {
        Ok(None) => Ok(()),
        Ok(Some(reason)) => Err(format!("the replay leaves this trace out: {reason}")),
        Err(error) => Err(format!("the trace holds no loss state: {error}")),
    }
}
