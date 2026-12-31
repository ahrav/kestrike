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
    about: "Joint capture and suffix traces for the replay against a `Storage`, its capture pass, its suffix log and its store record.",
    name: join::MODEL,
    style: Style::Format,
    limit: Some(Duration::from_secs(60)),
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    write_pooled(
        &Pooled {
            model: &MODEL,
            output: OutputPolicy::Empty,
            style: PoolStyle::Standard,
            sources: join::CAPTURE_SUFFIX.sources,
            invariant: Some(join::Replay::reached),
        },
        top,
        args,
        |joins| join::CAPTURE_SUFFIX.writer_traces(joins),
        accept,
    )
}
