//! What `readelf -d` lists of an object: the names behind one tag, and the
//! name a shared library records as its own.

use std::path::Path;
use std::process::Command;

use super::{LIBRARY, read};

/// The entries of `dynamic`, `readelf -d`'s listing of an object, under
/// `tag`: the soname of its `(SONAME)` line, the libraries of its
/// `(NEEDED)` lines. A line is of the tag where the tag is its second
/// word, the listing's own column for it, so a run path that holds the
/// tag's word is no such line. An entry is the name between the line's
/// brackets, and the whole line where it holds none, so a line of the tag
/// that is of another form still counts.
pub fn entries<'a>(dynamic: &'a str, tag: &str) -> Vec<&'a str> {
    let named = |line: &'a str| line.split_once('[')?.1.trim_end().strip_suffix(']');
    let tagged = |line: &&str| line.split_whitespace().nth(1) == Some(tag);
    let tagged = dynamic.lines().filter(tagged);
    tagged.map(|line| named(line).unwrap_or(line)).collect()
}

/// Whether the shared object at `library` records [`LIBRARY`] as its own
/// name, and what it records where not.
pub fn recorded(library: &Path) -> Result<(), String> {
    let mut listing = Command::new("readelf");
    let dynamic = read(listing.arg("-d").arg(library).env("LC_ALL", "C"))?;
    match entries(&dynamic, "(SONAME)")[..] {
        [LIBRARY] => Ok(()),
        ref other => Err(format!(
            "{} records {other:?} as its own name, and not `{LIBRARY}`",
            library.display()
        )),
    }
}
