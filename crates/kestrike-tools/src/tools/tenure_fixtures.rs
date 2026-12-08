use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, OutputPolicy, PoolStyle, Pooled, Style, Trace};
use crate::json::Value;
use crate::quint_check::tenure::replay::{as_text, replay_case_text, replay_declaration};

pub const NAME: &str = "tenure_fixtures";

const MODEL: Model = Model {
    tool: NAME,
    about: "Tenure model traces for the replay against ServingAuthority and the Fencer sequences: directed recipes.",
    name: "tenure",
    style: Style::Format,
    limit: Duration::from_secs(300),
};

const POOL: Pooled<'static> = Pooled {
    model: &MODEL,
    output: OutputPolicy::Empty,
    style: PoolStyle::Tenure,
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    fixtures::write_pooled(&POOL, top, args, traces, fixtures::keep)
}

fn traces() -> Result<Vec<Trace>, String> {
    let declared = replay_declaration().map_err(|error| error.to_string())?;
    declared
        .traces()
        .iter()
        .map(|trace| {
            let metadata = trace.metadata();
            let invalid =
                |member| format!("{}: the declaration has no valid {member}", trace.name());
            let root = metadata
                .get("root")
                .cloned()
                .ok_or_else(|| invalid("root"))?;
            let seed = metadata
                .get("seed")
                .and_then(as_text)
                .and_then(|seed| seed.strip_prefix("0x"))
                .and_then(|seed| u64::from_str_radix(seed, 16).ok())
                .ok_or_else(|| invalid("seed"))?;
            let Some(Value::Array(actions)) = metadata.get("recipe") else {
                return Err(invalid("recipe"));
            };
            if actions.is_empty() {
                return Err(invalid("recipe"));
            }
            let recipe = actions
                .iter()
                .map(|action| as_text(action).map(str::to_owned))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| invalid("action"))?;
            let frame = replay_case_text(trace).map_err(|error| error.to_string())?;
            Ok(Trace::directed(
                trace.name().to_owned(),
                seed,
                recipe,
                frame,
                vec![("root", root)],
            ))
        })
        .collect()
}
