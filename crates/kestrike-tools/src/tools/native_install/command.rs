//! `answer` matches the subcommand as UTF-8 text and passes its operands unchanged to the selected
//! handler.

use std::ffi::OsString;
use std::path::Path;

use super::NAME;
use super::digest::answered;
use super::prefix::judged;
use super::register::arm_part;
use crate::tools::json_field::document::{Stop, finish};

pub const USAGE: &str = "\
usage: native-install arm-part FILE
       native-install digest-prefixes INCLUDEDIR PREFIX LINE
       native-install prefix PREFIX";

/// # Errors
///
/// `answer` returns `Stop::exit(2, USAGE)` for a missing or unrecognized word or a count of
/// operands other than the word's, and propagates the selected word's `Stop` unchanged.
pub fn answer(args: &[OsString]) -> Result<String, Stop> {
    let word = args
        .first()
        .and_then(|word| word.to_str())
        .unwrap_or_default();
    match (word, &args[1.min(args.len())..]) {
        ("arm-part", [file]) => arm_part(file),
        ("digest-prefixes", [includedir, prefix, line]) => answered(includedir, prefix, line),
        ("prefix", [prefix]) => judged(prefix),
        _ => Err(Stop::exit(2, USAGE)),
    }
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    finish(NAME, || answer(args))
}
