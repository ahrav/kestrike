//! The `joins_fixtures` command writes the joins' directed traces for the replay of the capture and the suffix model
//! against one storage.
//!
//! Each trace follows the recipe of one witness of the projection, under a case text that holds the projection's module
//! of `joins.qnt` with its bound set to the recipe's length. It records under `#meta.joins` its recipe, its seed, its
//! number of steps and the SHA-256 of the whole of `joins.qnt` and of both source models, which lie unchanged beside the
//! case text.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{Model, OutputPolicy, PoolStyle, Pooled, Style, accept, write_pooled};
use crate::quint_check::join;

pub const NAME: &str = "joins_fixtures";

const MODEL: Model = Model {
    tool: NAME,
    about: "Joint traces of a projection of the joins: capture with suffix, or coverage with preservation behind `--coverage-preserve`.",
    name: join::MODEL,
    style: Style::Format,
    limit: Some(Duration::from_secs(60)),
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (replay, args) = match args.split_first() {
        Some((mode, rest)) if mode == "--coverage-preserve" => (&join::COVERAGE_PRESERVE, rest),
        _ => (&join::CAPTURE_SUFFIX, args),
    };
    write_pooled(
        &Pooled {
            model: &MODEL,
            output: OutputPolicy::Empty,
            style: PoolStyle::Standard,
            sources: replay.sources,
            invariant: Some(join::Replay::reached),
        },
        top,
        args,
        |joins| replay.writer_traces(joins),
        accept,
    )
}
