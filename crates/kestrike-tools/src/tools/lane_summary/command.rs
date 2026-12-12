//! The words of `lane-summary` and the summary each one writes.

use std::ffi::OsString;
use std::path::Path;

use super::NAME;
use super::scans::{barriers, tag_compare};
use crate::text::Text;
use crate::tools::json_field::document::{Stop, finish};

pub const USAGE: &str = "\
usage: lane-summary barriers REPORT SUMMARY CODE
       lane-summary tag-compare REPORT SUMMARY CODE";

/// The ending of `lane-summary` for `args`.
///
/// # Errors
///
/// `answer` returns exit 2 with the usage for a command line of another form, and the refusal
/// of the summary's own read or write.
pub fn answer(args: &[OsString]) -> Result<String, Stop> {
    let word = args.first().and_then(|word| word.to_str());
    match (word, args.get(1..).unwrap_or_default()) {
        (Some("barriers"), [report, summary, code]) => {
            barriers(report, summary, &Text::from_os(code))
        }
        (Some("tag-compare"), [report, summary, code]) => {
            tag_compare(report, summary, &Text::from_os(code))
        }
        _ => Err(Stop::exit(2, USAGE)),
    }
}

/// `run` ends as [`finish`] ends [`answer`] on `args`.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    finish(NAME, || answer(args))
}
