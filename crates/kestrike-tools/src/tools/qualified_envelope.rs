//! The checkout and caller-named files are trusted inputs to `qualified-envelope`.

use std::env;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;

use crate::qualified_envelope::{Run, command};
use crate::stream::catch_file_size_signal;
use crate::text::Text;

pub const NAME: &str = "qualified-envelope";

/// `run` catches SIGXFSZ before writing so the command receives a write error when a write exceeds the file size limit.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let mut err = io::stderr().lock();
    if let Err(error) = catch_file_size_signal() {
        return writeln!(err, "{NAME}: SIGXFSZ cannot be caught: {error}").map_or(120, |()| 2);
    }
    let identity = Run {
        attempt: env::var_os("GITHUB_RUN_ATTEMPT")
            .as_deref()
            .map(Text::from_os),
        id: env::var_os("GITHUB_RUN_ID").as_deref().map(Text::from_os),
    };
    command(args, top, &identity, &mut io::stdout().lock(), &mut err)
}
