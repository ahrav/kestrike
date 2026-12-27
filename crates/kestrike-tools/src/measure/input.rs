//! The module parses `--name value` pairs, gates argument parsing on Linux x86-64 or aarch64, and
//! enforces byte limits on regular-file reads.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// Opening a FIFO read-only with `O_NONBLOCK` lets the caller check the file type before a writer
/// connects.
pub(crate) const O_NONBLOCK: i32 = 0o4000;

/// Opening a terminal device with `O_NOCTTY` preserves the process's controlling-terminal state.
pub(crate) const O_NOCTTY: i32 = 0o400;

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

pub fn supported(os: &str, arch: &str) -> bool {
    target(os, arch, usize::BITS)
}

pub fn target(os: &str, arch: &str, pointer_bits: u32) -> bool {
    os == "linux" && matches!(arch, "x86_64" | "aarch64") && pointer_bits == 64
}

pub fn admit<T>(
    os: &str,
    arch: &str,
    args: &[OsString],
    arguments: fn(&[OsString]) -> Result<T, String>,
) -> Result<T, String> {
    match supported(os, arch) {
        true => arguments(args),
        false => Err("the tool runs on 64-bit Linux for x86-64 and aarch64 alone".to_owned()),
    }
}

pub fn helps(os: &str, arch: &str, args: &[OsString]) -> bool {
    supported(os, arch) && matches!(args, [word] if word == "--help")
}

/// `fault` returns `"{name}: {reason}"`, a line feed and the usage lines of the subcommand that
/// `args` begins with. The usage lines of `usage` are its leading lines that begin with
/// `usage: ` or seven spaces; a line with more spaces continues the line before it. When no
/// usage line names the first argument as its subcommand, `fault` returns every usage line.
pub fn fault(name: &str, usage: &str, args: &[OsString], reason: &str) -> String {
    let leading = |line: &&str| line.starts_with("usage: ") || line.starts_with("       ");
    let stated: Vec<&str> = usage
        .lines()
        .take_while(leading)
        .map(|line| &line[7..])
        .collect();
    let word = args.first().and_then(|word| word.to_str());
    let mut within = false;
    let mut own = Vec::new();
    for line in &stated {
        if !line.starts_with(' ') {
            within = word.is_some() && line.split(' ').nth(1) == word;
        }
        own.extend(within.then_some(*line));
    }
    let lines = if own.is_empty() { stated } else { own };
    format!("{name}: {reason}\nusage: {}\n", lines.join("\n       "))
}

fn regular(meta: fs::Metadata, refusal: &'static str) -> io::Result<()> {
    match meta.is_file() {
        true => Ok(()),
        false => Err(io::Error::other(refusal)),
    }
}

pub fn open_regular(path: &Path) -> io::Result<File> {
    open_on(path, std::env::consts::OS, std::env::consts::ARCH)
}

fn open_on(path: &Path, os: &str, arch: &str) -> io::Result<File> {
    if !supported(os, arch) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "the open flags are those of 64-bit Linux on x86-64 and aarch64 alone",
        ));
    }
    let mut options = OpenOptions::new();
    let flags = O_NONBLOCK | O_NOCTTY;
    let file = options.read(true).custom_flags(flags).open(path)?;
    let opened = file.metadata();
    opened
        .and_then(|meta| regular(meta, "the opened file is no regular file"))
        .map(|()| file)
}

/// `file` returns the bytes of the regular file at `path`, or `Err` when the file is longer than
/// `limit` bytes. `file` attempts the open only if `path` resolves to a regular file during the
/// metadata check, and `open_regular` checks the type of the opened file again. If the opened
/// file reports a length above `limit`, `file` returns `Err` before reading. `file` then reads at
/// most one byte more than the reported length and returns `Err` if that byte arrives: the file
/// grew after reporting its length, or its file system reports a length below its content.
pub fn file(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let longer = || io::Error::other(format!("the file is longer than {limit} bytes"));
    let read = fs::metadata(path)
        .and_then(|meta| regular(meta, "the path names no regular file"))
        .and_then(|()| open_regular(path))
        .and_then(|file| {
            let length = file.metadata()?.len();
            if length > limit {
                return Err(longer());
            }
            let bytes = reserved(usize::try_from(length).map_err(|_| longer())?)?;
            filled(file, bytes, length)
        });
    read.map_err(|error| error.to_string())
}

/// `filled` reads up to one extra byte to detect a source that yields more than `length` bytes.
pub(crate) fn filled(source: impl Read, bytes: Vec<u8>, length: u64) -> io::Result<Vec<u8>> {
    let held = bytes.len();
    let bytes = bounded_into(source, bytes, length).map_err(|unfilled| match unfilled {
        Unfilled::Unread(error) => error,
        Unfilled::Longer => {
            io::Error::other("the file yields more bytes than the length it reported")
        }
    })?;
    if ((bytes.len() - held) as u64) < length {
        let fewer = "the file yields fewer bytes than the length it reported";
        return Err(io::Error::other(fewer));
    }
    Ok(bytes)
}

/// `Unfilled` tells why a bounded read returned no bytes: `Unread` holds the error of the read, and
/// `Longer` means that the source yielded a byte past the limit.
pub(crate) enum Unfilled {
    Unread(io::Error),
    Longer,
}

/// `bounded` reads up to one byte past `limit` to tell a source of `limit` bytes from a longer one.
pub(crate) fn bounded(source: impl Read, limit: u64) -> Result<Vec<u8>, Unfilled> {
    bounded_into(source, Vec::new(), limit)
}

fn bounded_into(source: impl Read, mut bytes: Vec<u8>, limit: u64) -> Result<Vec<u8>, Unfilled> {
    let read = source
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(Unfilled::Unread)?;
    match read as u64 > limit {
        true => Err(Unfilled::Longer),
        false => Ok(bytes),
    }
}

/// `reserved` returns an empty buffer with room for `length` bytes and the probe byte of
/// `bounded_into`, or `ErrorKind::OutOfMemory` where the capacity check or the allocator refuses
/// that room.
pub(crate) fn reserved(length: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length.saturating_add(1))
        .map(|()| bytes)
        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod tests;
