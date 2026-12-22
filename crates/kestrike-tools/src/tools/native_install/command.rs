//! `answer` matches the subcommand as UTF-8 text and passes its operands unchanged to the selected
//! handler.

use std::ffi::OsString;
use std::path::Path;

use super::NAME;
use super::apply::applied;
use super::cleared::cleared;
use super::digest::answered;
use super::outputs::{named_output, tree_word, unnamed_outputs};
use super::prefix::{identity, judged};
use super::register::arm_part;
use super::scratch::scratch;
use super::sums::{archives, patches};
use crate::tools::json_field::document::{Stop, finish};

pub const USAGE: &str = "\
usage: native-install apply ROOT COPY TREE
       native-install archives LIBDIR
       native-install arm-part FILE
       native-install cleared -- COMMAND [ARGUMENT ...]
       native-install digest-prefixes INCLUDEDIR PREFIX LINE
       native-install identity PATH
       native-install image
       native-install named-output RECORD
       native-install patches ROOT
       native-install prefix PREFIX
       native-install scratch
       native-install tree GENERATED
       native-install unnamed-outputs GENERATED RECORD";

/// # Errors
///
/// `image` refuses at exit 1 when `current_exe` fails, or when the path is not UTF-8 or holds a
/// line feed.
fn image() -> Result<String, Stop> {
    let path = std::env::current_exe().map_err(|error| {
        Stop::refused(format!("the tool's executable cannot be named: {error}"))
    })?;
    match path.to_str().filter(|text| !text.contains('\n')) {
        Some(text) => Ok(format!("{text}\n")),
        None => Err(Stop::refused(format!(
            "the tool's executable {path:?} has no name of one line of UTF-8"
        ))),
    }
}

/// # Errors
///
/// `answer` returns `Stop::exit(2, USAGE)` for a missing or unrecognized subcommand or an
/// incorrect operand count. It propagates the selected handler's `Stop` unchanged.
///
/// For `cleared`, `answer` returns only where the start of the command fails: a command that
/// starts replaces this process.
pub fn answer(args: &[OsString]) -> Result<String, Stop> {
    let word = args
        .first()
        .and_then(|word| word.to_str())
        .unwrap_or_default();
    match (word, &args[1.min(args.len())..]) {
        ("apply", [root, copy, tree]) => applied(root, copy, tree),
        ("archives", [libdir]) => archives(libdir),
        ("arm-part", [file]) => arm_part(file),
        ("cleared", [dashes, command, arguments @ ..]) if dashes == "--" => {
            cleared(command, arguments)
        }
        ("digest-prefixes", [includedir, prefix, line]) => answered(includedir, prefix, line),
        ("identity", [path]) => identity(path),
        ("image", []) => image(),
        ("named-output", [record]) => named_output(record),
        ("patches", [root]) => patches(root),
        ("prefix", [prefix]) => judged(prefix),
        ("scratch", []) => scratch(),
        ("tree", [generated]) => tree_word(generated),
        ("unnamed-outputs", [generated, record]) => unnamed_outputs(generated, record),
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
