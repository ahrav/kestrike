//! The module compares two `cargo tree` listings made with `--prefix none --format '{p} [{f}]'`
//! for the same edges: one of the whole workspace and one of a part of it.
//!
//! A package line holds a name, `v` and a version, each note in parentheses, then the features
//! in brackets. `packages` strips Cargo's ` (*)` repeat marker and yields only matching package
//! lines. It skips the empty line between two members' trees and each line Cargo writes of its
//! own, such as its wait for the lock on the package cache.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::sync::LazyLock;

use regex::Regex;

use crate::tools::json_field::document::{Stop, read};

static PACKAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[^ ]+ v[^ ]+ (\([^)]*\) )*\[[^\]]*\]\z").expect("the pattern compiles")
});

fn packages(listing: &str) -> impl Iterator<Item = &str> {
    listing
        .lines()
        .map(|line| line.strip_suffix(" (*)").unwrap_or(line))
        .filter(|line| PACKAGE.is_match(line))
}

/// `differing` returns the distinct package lines in the `part`-minus-`whole` difference, in
/// first-occurrence order, separated by `; ` and terminated by a newline.
///
/// # Errors
///
/// When `part` contains zero matching package lines, `differing` returns a `Stop` with exit
/// code 1 and the line `the listing names no package` on standard output.
pub fn differing(whole: &str, part: &str) -> Result<String, Stop> {
    let held: HashSet<&str> = packages(whole).collect();
    let mut shown = HashSet::new();
    let mut lines = 0_usize;
    let mut other = Vec::new();
    for line in packages(part) {
        lines += 1;
        if !held.contains(line) && shown.insert(line) {
            other.push(line);
        }
    }
    if lines == 0 {
        return Err(Stop::exit(1, "").after("the listing names no package\n".to_owned()));
    }
    Ok(format!("{}\n", other.join("; ")))
}

/// # Errors
///
/// `other_features` propagates `Stop` from file I/O, UTF-8 decoding, or [`differing`].
pub fn other_features(whole: &OsStr, part: &OsStr) -> Result<String, Stop> {
    differing(&read(whole)?, &read(part)?)
}

#[cfg(test)]
#[path = "listed_tests.rs"]
mod tests;
