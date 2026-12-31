use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{Model, OutputPolicy, PoolStyle, Pooled, Style, accept, write_pooled};
use crate::quint_check::endbind;

pub const NAME: &str = "endbind_fixtures";

const MODEL: Model = Model {
    tool: NAME,
    about: "Binding-end model traces for the replay against `Reconciler`: directed recipes and seeded runs of `step`.",
    name: endbind::NAME,
    style: Style::Format,
    limit: Some(Duration::from_secs(300)),
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    write_pooled(
        &Pooled {
            model: &MODEL,
            output: OutputPolicy::Existing,
            style: PoolStyle::Standard,
            sources: &[],
            invariant: None,
        },
        top,
        args,
        |_| Ok(endbind::traces()),
        accept,
    )
}
