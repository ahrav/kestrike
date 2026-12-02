//! The digest of each judge's production sources, which the build script computes over the files of
//! `src/<judge>/` and compiles in.
//!
//! A digest is the SHA-256, in lowercase hexadecimal, of one line per hashed file in ascending byte order
//! of the paths: the file's SHA-256, two spaces, the path `src/<judge>/<file>` and a line feed. In the
//! package's directory `LC_ALL=C sha256sum <the paths of files(judge)> | sha256sum` prints it.

include!(concat!(env!("OUT_DIR"), "/judges.rs"));

/// The judges' names, in ascending order of their bytes.
pub const NAMES: [&str; 8] = {
    let mut names = [""; 8];
    let mut at = 0;
    while at < names.len() {
        names[at] = JUDGES[at].0;
        at += 1;
    }
    names
};

/// `digest` gives the judge's digest, 64 lowercase hexadecimal digits, or `None` for a name outside
/// [`NAMES`].
pub fn digest(judge: &str) -> Option<&'static str> {
    entry(judge).map(|(_, digest, _)| *digest)
}

/// `files` gives the judge's hashed paths in the order of the digest's lines, or `None` for a name
/// outside [`NAMES`].
pub fn files(judge: &str) -> Option<&'static [&'static str]> {
    entry(judge).map(|(_, _, files)| *files)
}

fn entry(judge: &str) -> Option<&'static (&'static str, &'static str, &'static [&'static str])> {
    JUDGES.iter().find(|(name, _, _)| *name == judge)
}
