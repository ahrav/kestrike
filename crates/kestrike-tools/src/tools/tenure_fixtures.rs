//! Each trace record includes `model_sha256` to identify its source model.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, OutputPolicy, PoolStyle, Pooled, Style};
use crate::quint_check::tenure::replay::fixture_traces;

pub const NAME: &str = "tenure_fixtures";

const MODEL: Model = Model {
    tool: NAME,
    about: "Tenure model traces for the replay against ServingAuthority and the Fencer sequences: directed recipes.",
    name: "tenure",
    style: Style::Format,
    limit: Some(Duration::from_secs(300)),
};

const POOL: Pooled<'static> = Pooled {
    model: &MODEL,
    output: OutputPolicy::Empty,
    style: PoolStyle::Tenure,
    sources: &[],
    invariant: None,
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (handoff, args) = match args.split_first() {
        Some((mode, rest)) if mode == "--handoff" => (true, rest),
        _ => (false, args),
    };
    fixtures::write_pooled(
        &POOL,
        top,
        args,
        |_| fixture_traces(handoff),
        fixtures::accept,
    )
}
