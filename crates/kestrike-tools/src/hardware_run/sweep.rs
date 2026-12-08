use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;

use super::entry::RoleHost;

pub fn sweep(
    top: &Path,
    arguments: &[OsString],
    run: &[OsString],
    host: &RoleHost<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> io::Result<u8> {
    let _ = (top, arguments, run, host, out);
    err.write_all(b"hardware-lane: the sweep is not built\n")?;
    Ok(2)
}
