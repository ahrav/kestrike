//! The digest of each judge's production sources, which the build script computes over the files of
//! `src/<judge>/` and compiles in.
//!
//! A digest is the SHA-256, in lowercase hexadecimal, of one line per hashed file in ascending byte order
//! of the paths: the file's SHA-256, two spaces, the path `src/<judge>/<file>` and a line feed. In the
//! package's directory `LC_ALL=C sha256sum <the paths of files(judge)> | sha256sum` prints it, followed
//! by two spaces and `-`.

include!(concat!(env!("OUT_DIR"), "/judges.rs"));

/// The judges' names, in ascending order of their bytes.
pub const NAMES: [&str; JUDGES.len()] = {
    let mut names = [""; JUDGES.len()];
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

/// `files` gives the judge's hashed paths, relative to the package's directory, in the order of the
/// digest's lines, or `None` for a name outside [`NAMES`].
pub fn files(judge: &str) -> Option<&'static [&'static str]> {
    entry(judge).map(|(_, _, files)| *files)
}

/// The files of the judges' directories that test code alone reads and that the build script's name rule
/// would hash, which the build script leaves out by this list.
pub const TEST_ONLY: &[&str] = TEST_ONLY_PATHS;

fn entry(judge: &str) -> Option<&'static (&'static str, &'static str, &'static [&'static str])> {
    JUDGES.iter().find(|(name, _, _)| *name == judge)
}
