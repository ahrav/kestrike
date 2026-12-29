//! The words of `measure-compare`, the read of its three files and its exit status.

use std::ffi::OsString;
use std::io;
use std::os::fd::AsFd;
use std::path::Path;

use super::NAME;
use crate::stream::emit;

/// Refuses every call.
pub fn run(_top: &Path, _args: &[OsString]) -> u8 {
    let _ = emit(
        io::stderr().as_fd(),
        &format!("{NAME}: the tool is not written\n"),
    );
    1
}
