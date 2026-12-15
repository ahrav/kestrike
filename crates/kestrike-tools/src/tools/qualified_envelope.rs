//! `asan`, `qemu` and `minutes` trust the checkout and caller-named files.

use std::env;
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::Path;

use crate::qualified_envelope::{Run, command};
use crate::stream::{Unbuffered, block_file_size_signal, catch_file_size_signal};
use crate::text::Text;

pub const NAME: &str = "qualified-envelope";

/// If SIGXFSZ setup fails, `run` returns 2 after reporting the error, or 120 if masking the signal
/// or writing the diagnostic fails.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let mut err = Unbuffered(stderr.as_fd());
    if let Err(error) = catch_file_size_signal() {
        if block_file_size_signal().is_err() {
            return 120;
        }
        return writeln!(err, "{NAME}: SIGXFSZ cannot be caught: {error}").map_or(120, |()| 2);
    }
    let identity = Run {
        attempt: env::var_os("GITHUB_RUN_ATTEMPT")
            .as_deref()
            .map(Text::from_os),
        id: env::var_os("GITHUB_RUN_ID").as_deref().map(Text::from_os),
    };
    command(
        args,
        top,
        &identity,
        &mut Unbuffered(stdout.as_fd()),
        &mut err,
    )
}
