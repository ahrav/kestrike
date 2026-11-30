//! The module parses paired command-line arguments and reads size-limited regular files.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

/// `flags` reads `args` as pairs `--name value` and returns one entry per name in `names` order,
/// with `None` for an omitted flag. `flags` returns `Err` for a repeated flag, an unknown flag, or
/// a value starting with `--`.
pub fn flags<'a, const N: usize>(
    args: &'a [OsString],
    names: [&str; N],
) -> Result<[Option<&'a OsString>; N], String> {
    let mut values = [None; N];
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let Some(at) = names.iter().position(|name| flag.to_str() == Some(name)) else {
            return Err(format!("unknown argument {flag:?}"));
        };
        if values[at].is_some() {
            return Err(format!("{flag:?} repeats"));
        }
        let value = args
            .next()
            .filter(|value| !value.to_string_lossy().starts_with("--"));
        values[at] = Some(value.ok_or(format!("{flag:?} takes a value"))?);
    }
    Ok(values)
}

/// `file` returns the bytes of the regular file at `path`, or `Err` when the file is longer than
/// `limit` bytes. If `fs::metadata` identifies a FIFO, `file` returns `Err` before `File::open`
/// can block. If the opened file reports a length above `limit`, `file` returns `Err` before
/// reading. `file` then reads at most `limit.saturating_add(1)` bytes and returns `Err` if the
/// byte count exceeds `limit`, for a file that grows after reporting its length.
pub fn file(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let regular = |kind: fs::FileType| match kind.is_file() {
        true => Ok(()),
        false => Err(io::Error::other("the path names no regular file")),
    };
    let longer = || io::Error::other(format!("the file is longer than {limit} bytes"));
    let mut bytes = Vec::new();
    let read = fs::metadata(path)
        .and_then(|meta| regular(meta.file_type()))
        .and_then(|()| File::open(path))
        .and_then(|file| {
            let meta = file.metadata()?;
            regular(meta.file_type())?;
            if meta.len() > limit {
                return Err(longer());
            }
            let length = file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
            match length as u64 > limit {
                true => Err(longer()),
                false => Ok(()),
            }
        });
    read.map(|()| bytes).map_err(|error| error.to_string())
}
