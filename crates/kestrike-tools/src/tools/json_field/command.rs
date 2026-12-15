//! The command line of `json-field` and the two forms of its answer.

use std::ffi::OsString;
use std::path::Path;

use super::NAME;
use super::document::{Stop, finish, join, load, member, shown, utf8};
use crate::text::Text;

pub const USAGE: &str = "usage: json-field [--lines] FILE KEY [KEY ...]";

/// The standard output of `json-field` for `args`: the member of the file's document that the
/// keys name in order, as [`shown`] writes it or, behind `--lines`, with [`join`]'s items a
/// line each, and a line feed.
///
/// # Errors
///
/// `answer` returns exit 2 with the usage for a command line of another form, and the refusal
/// of the read, of a key or of the value's form.
pub fn answer(args: &[OsString]) -> Result<String, Stop> {
    let (joined, rest) = match args.split_first() {
        Some((first, rest)) if first == "--lines" => (true, rest),
        _ => (false, args),
    };
    let [file, keys @ ..] = rest else {
        return Err(Stop::exit(2, USAGE));
    };
    if keys.is_empty() || file.as_encoded_bytes().starts_with(b"--") {
        return Err(Stop::exit(2, USAGE));
    }
    let document = load(file)?;
    let value = keys
        .iter()
        .try_fold(&document, |value, key| member(value, &Text::from_os(key)))?;
    let text = if joined {
        utf8(&join("\n", value, "the member")?)?
    } else {
        shown(value)?
    };
    Ok(format!("{text}\n"))
}

/// `run` ends as [`finish`] ends [`answer`] on `args`.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    finish(NAME, || answer(args))
}
