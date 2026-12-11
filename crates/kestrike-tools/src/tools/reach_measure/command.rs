//! The words of `reach-measure` and the read of the build's messages.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::Path;

use super::NAME;
use super::batches::batches;
use crate::json::Value;
use crate::python::truthy;
use crate::tools::json_field::document::{Stop, finish, get, members, parse, print, printing};

pub const USAGE: &str = "\
usage: reach-measure campaign-executable
       reach-measure batches SCRATCH PROFILES RECOVERY RESTARTS LONG COMMIT FLAGS LAST WIDTH BUILD";

/// The one executable that the messages of `input`, each line one JSON message, name for the
/// target `campaign`, on a line. A message counts where its reason is `compiler-artifact`, its
/// target's name is `campaign` and it names an executable. A line of `input` ends at a line
/// feed alone.
///
/// # Errors
///
/// `campaign_executable` refuses a line that is no JSON object, a `compiler-artifact` message
/// without a target's `name`, and messages that name none or several such executables.
pub fn campaign_executable(input: &str) -> Result<String, Stop> {
    let mut messages = Vec::new();
    for line in input.split_inclusive('\n') {
        messages.push(parse(line, "a message")?);
    }
    let mut found = Vec::new();
    for message in &messages {
        let artifact = matches!(get(message, "reason")?, Some(Value::String(reason)) if *reason == "compiler-artifact");
        if !artifact
            || !matches!(members(message, &["target", "name"])?, Value::String(name) if *name == "campaign")
        {
            continue;
        }
        if let Some(executable) = get(message, "executable")?.filter(|found| truthy(found)) {
            found.push(executable);
        }
    }
    match found.as_slice() {
        [executable] => printing(|out| print(out, &[executable], " ")),
        _ => Err(Stop::refused(format!(
            "the build names {} executables of the target campaign",
            found.len()
        ))),
    }
}

/// The whole of standard input as UTF-8.
fn input() -> Result<String, Stop> {
    let mut text = String::new();
    io::stdin()
        .read_to_string(&mut text)
        .map_err(|error| Stop::refused(format!("standard input: {error}")))?;
    Ok(text)
}

/// The ending of `reach-measure` for `args`, with `stdin` as the read of standard input and
/// `top` as the directory relative paths start from.
///
/// # Errors
///
/// `answer` returns exit 2 with the usage for a command line of another form, and the word's
/// own ending.
pub fn answer(
    args: &[OsString],
    top: &Path,
    stdin: impl FnOnce() -> Result<String, Stop>,
) -> Result<String, Stop> {
    let word = args.first().and_then(|word| word.to_str());
    match (word, args.get(1..).unwrap_or_default()) {
        (Some("campaign-executable"), []) => campaign_executable(&stdin()?),
        (Some("batches"), operands) => match <&[OsString; 10]>::try_from(operands) {
            Ok(operands) => batches(top, operands),
            Err(_) => Err(Stop::exit(2, USAGE)),
        },
        _ => Err(Stop::exit(2, USAGE)),
    }
}

/// `run` ends as [`finish`] ends [`answer`] on `args`, the working directory and this process's
/// standard input.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    finish(NAME, || answer(args, Path::new("."), input))
}
