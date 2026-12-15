//! The words of `hardware-gate`.

use std::ffi::OsString;
use std::path::Path;

use super::NAME;
use super::admission::admission;
use super::revision::{Job, revision};
use crate::text::Text;
use crate::tools::json_field::document::{Stop, finish};

pub const USAGE: &str = "\
usage: hardware-gate admission JOBS
       hardware-gate revision (hardware | fis)";

/// The standard output of `hardware-gate` for `args`, with `top` as the checked-out revision's
/// directory and `env` as the environment.
///
/// # Errors
///
/// `answer` returns exit 2 with the usage for a command line of another form, and the refusal
/// of the word's own read or write.
pub fn answer(
    args: &[OsString],
    top: &Path,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Result<String, Stop> {
    let words: Vec<Option<&str>> = args.iter().map(|word| word.to_str()).collect();
    match (words.as_slice(), args) {
        ([Some("admission"), _], [_, jobs]) => {
            let attempt = env("RUN_ATTEMPT").map(|attempt| Text::from_os(&attempt));
            admission(jobs, attempt.as_ref())
        }
        ([Some("revision"), Some("hardware")], _) => revision(Job::Hardware, top, env),
        ([Some("revision"), Some("fis")], _) => revision(Job::Fis, top, env),
        _ => Err(Stop::exit(2, USAGE)),
    }
}

/// `run` ends as [`finish`] ends [`answer`] on `args`, the working directory and this process's
/// environment.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    finish(NAME, || {
        answer(args, Path::new("."), &|name| std::env::var_os(name))
    })
}
