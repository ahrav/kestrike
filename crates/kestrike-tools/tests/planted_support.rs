//! Configuration cases use [`WORD`] to mark planted credentials and [`holding`] to find the
//! files that hold one.
#![cfg(target_os = "linux")]

use std::fs;
use std::path::{Path, PathBuf};

/// [`WORD`] marks credential data supplied by configuration cases.
pub const WORD: &str = "marigold";

pub fn token(kind: &str) -> String {
    format!("{WORD}-{kind}")
}

/// [`WORD`] is the password of the URL's authority; `rest` is the host and everything behind it.
pub fn url(scheme: &str, user: &str, rest: &str) -> String {
    [scheme, "://", user, ":", WORD, "@", rest].concat()
}

pub fn note() -> String {
    format!("CARGO_REGISTRY_TOKEN={}", token("note"))
}

/// `holding` returns, in `PathBuf` sort order, the regular files under `directory` whose bytes
/// hold `needle`. Traversal skips symbolic links encountered in directory listings.
pub fn holding(directory: &Path, needle: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![directory.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("the directory lists") {
            let path = entry.expect("the entry is listed").path();
            let kind = fs::symlink_metadata(&path).expect("the entry's status reads");
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() {
                let bytes = fs::read(&path).expect("the file reads");
                if bytes
                    .windows(needle.len())
                    .any(|window| window == needle.as_bytes())
                {
                    found.push(path);
                }
            }
        }
    }
    found.sort();
    found
}
