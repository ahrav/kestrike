//! `answer` matches the subcommand as UTF-8 text and passes its operands unchanged to the selected
//! handler.

use std::ffi::OsString;
use std::path::Path;

use super::NAME;
use super::cleared::cleared;
use super::digest::answered;
use super::prefix::{identity, judged};
use super::register::arm_part;
use super::scratch::scratch;
use crate::tools::json_field::document::{Stop, finish};

pub const USAGE: &str = "\
usage: native-install arm-part FILE
       native-install cleared -- COMMAND [ARGUMENT ...]
       native-install digest-prefixes INCLUDEDIR PREFIX LINE
       native-install identity PATH
       native-install prefix PREFIX
       native-install scratch";

/// # Errors
///
/// `answer` returns `Stop::exit(2, USAGE)` for a missing or unrecognized word, for an operand
/// count other than one behind `arm-part`, `identity` or `prefix`, for an operand count other
/// than three behind `digest-prefixes`, for an operand behind `scratch`, and for a `cleared`
/// whose first operand is other than `--` or that names no command behind it. It propagates the
/// selected word's `Stop` unchanged.
///
/// For `cleared`, `answer` returns only where the start of the command fails: a command that
/// starts replaces this process.
pub fn answer(args: &[OsString]) -> Result<String, Stop> {
    let word = args
        .first()
        .and_then(|word| word.to_str())
        .unwrap_or_default();
    match (word, &args[1.min(args.len())..]) {
        ("arm-part", [file]) => arm_part(file),
        ("cleared", [dashes, command, arguments @ ..]) if dashes == "--" => {
            cleared(command, arguments)
        }
        ("digest-prefixes", [includedir, prefix, line]) => answered(includedir, prefix, line),
        ("identity", [path]) => identity(path),
        ("prefix", [prefix]) => judged(prefix),
        ("scratch", []) => scratch(),
        _ => Err(Stop::exit(2, USAGE)),
    }
}

/// `run` takes the word's answer ahead of [`finish`], which installs a SIGXFSZ handler for the
/// tool's own writes. `execve` resets a caught signal to its default action, so a `cleared` that
/// started its command behind the handler would start it with SIGXFSZ at the default action where
/// the tool's caller ignores the signal.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let answered = answer(args);
    finish(NAME, || answered)
}
