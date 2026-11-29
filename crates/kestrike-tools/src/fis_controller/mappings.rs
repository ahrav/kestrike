//! [`mapped_volume`] reads the target volume from the mappings file `KESTRIKE_MAPPINGS` names.

use std::ffi::OsStr;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::error::Rejected;
use super::failure::SystemError;
use crate::fixtures::close;
use crate::text::{Text, text};

/// The binder's byte bound on a mappings file: 65,535 peers' next hops of at most 34 bytes each, plus 1 MiB.
pub const MAPPINGS_BYTES: usize = 65535 * 34 + (1 << 20);

/// `mapped_volume` returns the value from the first line keyed by `nvme.volume`.
/// The first `=` separates key and value; a bare `nvme.volume` yields an empty value.
/// `mappings` is the value of `KESTRIKE_MAPPINGS`.
/// The file opens with `O_NONBLOCK`, so a FIFO opens at once and the regular-file check refuses it.
/// The extra byte lets `mapped_volume` detect overflow when the read fills the buffer. A short read limits parsing to the returned bytes.
///
/// # Errors
///
/// `mapped_volume` first rejects a missing or empty path, then reports open, metadata, file-type, or read failures.
/// `mapped_volume` rejects a read that returns more than [`MAPPINGS_BYTES`] bytes. Otherwise, it rejects the input if the returned bytes contain no line keyed by `nvme.volume`.
pub fn mapped_volume(mappings: Option<&OsStr>) -> Result<Text, Rejected> {
    let Some(path) = mappings.filter(|path| !path.is_empty()) else {
        return Err(Rejected::new(Text::from(
            "KESTRIKE_MAPPINGS names no mappings file",
        )));
    };
    let path = Path::new(path);
    let data = read(path).map_err(|error| {
        Rejected::new(text!(
            "the mappings file cannot be read: ",
            error.to_string()
        ))
    })?;
    if data.len() > MAPPINGS_BYTES {
        return Err(Rejected::new(text!(
            "the mappings file is larger than ",
            MAPPINGS_BYTES,
            " bytes"
        )));
    }
    let decoded = String::from_utf8_lossy(&data);
    for line in Text::from(decoded.into_owned()).splitlines() {
        let (key, value) = partition(&line);
        if key == "nvme.volume" {
            return Ok(value);
        }
    }
    Err(Rejected::new(Text::from("the mappings record no volume")))
}

fn read(path: &Path) -> Result<Vec<u8>, SystemError> {
    read_closing(path, close)
}

/// `read_closing` opens `path`, reads it through the open descriptor and then hands the file to `close`.
/// A failed close takes the place of the read's outcome, its error naming no file.
fn read_closing(
    path: &Path,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Result<Vec<u8>, SystemError> {
    read_by(path, File::metadata, close)
}

fn read_by(
    path: &Path,
    metadata: impl FnMut(&File) -> io::Result<Metadata>,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Result<Vec<u8>, SystemError> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| SystemError::of(&error, &[path]))?;
    let read = contents(&mut file, path, metadata);
    close(file).map_err(|error| SystemError::of(&error, &[]))?;
    read
}

/// `contents` refuses a file that is no regular file by its open descriptor, then makes one read of up to
/// [`MAPPINGS_BYTES`] plus one bytes.
fn contents(
    file: &mut File,
    path: &Path,
    mut metadata: impl FnMut(&File) -> io::Result<Metadata>,
) -> Result<Vec<u8>, SystemError> {
    let regular = loop {
        match metadata(file) {
            Ok(metadata) => break metadata.is_file(),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(SystemError::of(&error, &[])),
        }
    };
    if !regular {
        return Err(SystemError::worded(
            Some(libc::EINVAL),
            "not a regular file",
            &[path],
        ));
    }
    let mut data = vec![0; MAPPINGS_BYTES + 1];
    let length = loop {
        match file.read(&mut data) {
            Ok(length) => break length,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(SystemError::of(&error, &[])),
        }
    };
    data.truncate(length);
    Ok(data)
}

fn partition(line: &Text) -> (String, Text) {
    let decoded = line
        .to_str()
        .expect("a line of bytes decoded with replacement holds no surrogate");
    match decoded.split_once('=') {
        Some((key, value)) => (key.to_owned(), Text::from(value.to_owned())),
        None => (decoded.to_owned(), Text::new()),
    }
}

#[cfg(test)]
#[path = "mappings_tests.rs"]
mod tests;
