//! `answer` matches the subcommand as UTF-8 text and passes its operands unchanged to the selected
//! handler.

use std::ffi::OsString;
use std::path::Path;

use super::NAME;
use super::apply::applied;
use super::destinations::destinations;
use super::prefix::judged;
use super::publish::published;
use super::register::arm_part;
use super::sums::{archives, patches};
use crate::tools::json_field::document::{Stop, finish};

pub const USAGE: &str = "\
usage: native-install apply ROOT COPY TREE
       native-install archives LIBDIR
       native-install arm-part FILE
       native-install destinations
       native-install patches ROOT
       native-install prefix PREFIX
       native-install publish FILE DIRECTORY";

/// # Errors
///
/// `answer` returns `Stop::exit(2, USAGE)` for a missing or unrecognized subcommand or an
/// incorrect operand count. It propagates the selected handler's `Stop` unchanged.
pub fn answer(args: &[OsString]) -> Result<String, Stop> {
    let word = args
        .first()
        .and_then(|word| word.to_str())
        .unwrap_or_default();
    match (word, &args[1.min(args.len())..]) {
        ("apply", [root, copy, tree]) => applied(root, copy, tree),
        ("archives", [libdir]) => archives(libdir),
        ("arm-part", [file]) => arm_part(file),
        ("destinations", []) => destinations(),
        ("patches", [root]) => patches(root),
        ("prefix", [prefix]) => judged(prefix),
        ("publish", [file, directory]) => published(file, directory),
        _ => Err(Stop::exit(2, USAGE)),
    }
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    finish(NAME, || answer(args))
}
