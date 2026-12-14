//! The words of `lane-summary` and the summary each one writes.

use std::ffi::OsString;
use std::path::Path;

use super::NAME;
use super::report::{Host, command, report};
use super::scans::{barriers, tag_compare};
use crate::environ::Environ;
use crate::text::Text;
use crate::tools::json_field::document::{Stop, finish};

pub const USAGE: &str = "\
usage: lane-summary barriers REPORT SUMMARY CODE
       lane-summary tag-compare REPORT SUMMARY CODE
       lane-summary report LANE EVIDENCE MODULE";

/// The ending of `lane-summary` for `args`, with `host` as the surroundings of a lane's
/// summary.
///
/// # Errors
///
/// `answer` returns exit 2 with the usage for a command line of another form, and the ending
/// of the summary's own read or write.
pub fn answer(args: &[OsString], host: &Host<'_>) -> Result<String, Stop> {
    let word = args.first().and_then(|word| word.to_str());
    match (word, args.get(1..).unwrap_or_default()) {
        (Some("barriers"), [report, summary, code]) => {
            barriers(report, summary, &Text::from_os(code))
        }
        (Some("tag-compare"), [report, summary, code]) => {
            tag_compare(report, summary, &Text::from_os(code))
        }
        (Some("report"), [lane, evidence, module]) => {
            report(host, &Text::from_os(lane), evidence, &Text::from_os(module))
        }
        _ => Err(Stop::exit(2, USAGE)),
    }
}

/// `run` ends as [`finish`] ends [`answer`] on `args`, with the working directory, this
/// process's environment and the commands of its `PATH` as the summary's surroundings.
///
/// An empty [`Host::top`] preserves relative paths, so lookups resolve from the working directory.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let environ: Environ = std::env::vars_os().collect();
    let host = Host {
        top: Path::new(""),
        env: &|name| std::env::var_os(name),
        run: &|words| command(Path::new("."), &environ, words),
    };
    finish(NAME, || answer(args, &host))
}
