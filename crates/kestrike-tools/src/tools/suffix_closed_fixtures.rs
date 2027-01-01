//! The `suffix_closed_fixtures` command writes the directed traces of `suffixClosed`, the second module of `suffix.qnt`,
//! for the replay against one storage.
//!
//! Each trace follows the recipe of one witness of the module, under a case text that imports it. It records under
//! `#meta.suffix` its recipe, its seed, its number of steps, the two bounds that the module binds and the SHA-256 of the
//! whole of `suffix.qnt`, which lies unchanged beside the case text.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{Model, OutputPolicy, PoolStyle, Pooled, Style, accept, write_pooled};
use crate::quint_check::suffix;

pub const NAME: &str = "suffix_closed_fixtures";

const MODEL: Model = Model {
    tool: NAME,
    about: "Directed traces of the closed-admission module of the suffix model for the replay against one storage.",
    name: "suffix",
    style: Style::Format,
    limit: Some(Duration::from_secs(60)),
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    write_pooled(
        &Pooled {
            model: &MODEL,
            output: OutputPolicy::Empty,
            style: PoolStyle::Standard,
            sources: &[],
            invariant: Some(suffix::closed_reached),
        },
        top,
        args,
        |_| Ok(suffix::closed_writer_traces()),
        accept,
    )
}
