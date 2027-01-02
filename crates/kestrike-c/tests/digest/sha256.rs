//! The SHA-256 of a file, as `sha256sum` reads it from its standard input.

use std::fs::File;
use std::path::Path;
use std::process::Command;

use crate::shipped;

/// The SHA-256 of `file` as `sha256sum` prints it: sixty-four hexadecimal
/// digits. The tool reads the file as its standard input and is given no
/// name, since it marks its line and escapes the name where a name holds a
/// backslash or a line feed, as a directory of the tests can.
pub fn sha256(file: &Path) -> String {
    let opened = File::open(file);
    let opened = opened.unwrap_or_else(|error| panic!("{} did not open: {error}", file.display()));
    let printed = shipped::output(Command::new("sha256sum").stdin(opened));
    let digest = printed.split(' ').next().unwrap_or_default();
    let whole = digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit());
    assert!(whole, "sha256sum printed {printed:?}");
    digest.to_owned()
}
