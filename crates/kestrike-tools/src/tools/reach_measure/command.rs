//! The words of `reach-measure` and the read of the build's messages.

use std::ffi::OsString;
use std::io::{self, BufRead};
use std::path::Path;

use super::NAME;
use super::batches::batches;
use crate::json::Value;
use crate::python::truthy;
use crate::tools::json_field::document::{Stop, finish, get, members, parse, print, printing};

pub const USAGE: &str = "\
usage: reach-measure campaign-executable
       reach-measure batches SCRATCH PROFILES RECOVERY RESTARTS LONG EXTENT COMMIT FLAGS LAST WIDTH BUILD
       reach-measure hold [--group] STOP STATUS COMMAND [ARGUMENT ...]";

pub const HELD: &str =
    "reach-measure: hold starts from the main function of the tool's own process alone";

/// The one executable that the messages of `lines`, each line one JSON message, name for the
/// target `campaign`, on a line. A message counts where its reason is `compiler-artifact`, its
/// target's name is `campaign` and it names an executable. Each message is read and judged
/// before the next line is taken, so a line that ends the read ends it at once.
///
/// # Errors
///
/// `campaign_executable` returns the first error of `lines`, and refuses a line that is no JSON
/// object, a `compiler-artifact` message without a target's `name`, and messages that name none
/// or several such executables.
pub fn campaign_executable(
    lines: impl IntoIterator<Item = Result<String, Stop>>,
) -> Result<String, Stop> {
    let mut found = Vec::new();
    for line in lines {
        let message = parse(&line?, "a message")?;
        let artifact = matches!(get(&message, "reason")?, Some(Value::String(reason)) if *reason == "compiler-artifact");
        if !artifact
            || !matches!(members(&message, &["target", "name"])?, Value::String(name) if *name == "campaign")
        {
            continue;
        }
        if let Some(executable) = get(&message, "executable")?.filter(|found| truthy(found)) {
            found.push(executable.clone());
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

/// The lines of standard input as UTF-8, each with its line feed, read one at a time. A line
/// ends at a line feed alone.
fn input() -> impl Iterator<Item = Result<String, Stop>> {
    let mut input = io::stdin().lock();
    std::iter::from_fn(move || {
        let mut line = Vec::new();
        let read = input.read_until(b'\n', &mut line).and_then(|count| {
            String::from_utf8(line)
                .map(|line| (count, line))
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        });
        match read {
            Ok((0, _)) => None,
            Ok((_, line)) => Some(Ok(line)),
            Err(error) => Some(Err(Stop::refused(format!("standard input: {error}")))),
        }
    })
}

/// The ending of `reach-measure` for `args`, with `stdin` as the lines of standard input and
/// `top` as the directory relative paths start from.
///
/// # Errors
///
/// `answer` returns exit 2 with the usage for a command line of another form, and the word's
/// own ending.
pub fn answer<Lines: IntoIterator<Item = Result<String, Stop>>>(
    args: &[OsString],
    top: &Path,
    stdin: impl FnOnce() -> Lines,
) -> Result<String, Stop> {
    let word = args.first().and_then(|word| word.to_str());
    match (word, args.get(1..).unwrap_or_default()) {
        (Some("campaign-executable"), []) => campaign_executable(stdin()),
        (Some("batches"), operands) => match <&[OsString; 11]>::try_from(operands) {
            Ok(operands) => batches(top, operands),
            Err(_) => Err(Stop::exit(2, USAGE)),
        },
        (Some("hold"), _) => Err(Stop::exit(2, HELD)),
        _ => Err(Stop::exit(2, USAGE)),
    }
}

/// `run` ends as [`finish`] ends [`answer`] on `args`, the working directory and this process's
/// standard input.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    #[cfg(not(target_os = "linux"))]
    if args.first().is_some_and(|word| word == "hold") {
        let _ = io::Write::write_all(&mut io::stderr(), b"reach-measure: hold needs Linux\n");
        return 125;
    }
    finish(NAME, || answer(args, Path::new("."), input))
}
