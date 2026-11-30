//! [`mapped_volume`] reads the target volume from the mappings file `KESTRIKE_MAPPINGS` names, and
//! returns it only where the same read records a kind and PCI pair of `VOLUME_ID_BINDINGS`.

use std::ffi::OsStr;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::error::Rejected;
use super::failure::SystemError;
use crate::fixtures::close;
use crate::host_stop_controller::list_repr;
use crate::text::{Text, text};

/// The binder's byte bound on a mappings file: 65,535 peers' next hops of at most 34 bytes each, plus 1 MiB.
pub const MAPPINGS_BYTES: usize = 65535 * 34 + (1 << 20);

/// `VOLUME_ID_BINDINGS` accepts `ebs` and `hdd` on the EBS controller `1d0f:8061`.
const VOLUME_ID_BINDINGS: [(&str, &str); 2] = [("ebs", "1d0f:8061"), ("hdd", "1d0f:8061")];

/// `mapped_volume` checks the binding against the same bounded read that supplies the volume.
/// The first `=` separates key and value; a line with no `=` yields an empty value.
/// The reader counts `nvme.kind` and `nvme.pci` keys only at the start of the input or immediately
/// after LF.
/// It returns the value of the first `nvme.volume` line when the read also holds exactly one
/// `nvme.kind` line and exactly one `nvme.pci` line whose values, compared as text, are a pair of
/// `VOLUME_ID_BINDINGS`.
/// `mappings` is the value of `KESTRIKE_MAPPINGS`.
/// The file opens with `O_NONBLOCK`, so a FIFO opens at once and the regular-file check refuses it.
/// The read takes the open descriptor to its end or to one byte past [`MAPPINGS_BYTES`], and the
/// extra byte lets `mapped_volume` detect overflow.
///
/// # Errors
///
/// `mapped_volume` first rejects a missing or empty path, then reports open, metadata, file-type, or read failures.
/// `mapped_volume` rejects a read that returns more than [`MAPPINGS_BYTES`] bytes. Otherwise, it rejects the input if the returned bytes contain no line keyed by `nvme.volume`.
/// For a read that holds `nvme.volume`, it reports `the mappings record kind <kinds> on <pairs>,
/// which is no EBS volume` if either of `nvme.kind` and `nvme.pci` occurs other than once or the two
/// values match no `VOLUME_ID_BINDINGS` entry.
/// `<kinds>` contains the `nvme.kind` values; `<pairs>` contains the `nvme.pci` values.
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
    record(&data)
}

fn record(data: &[u8]) -> Result<Text, Rejected> {
    if data.len() > MAPPINGS_BYTES {
        return Err(Rejected::new(text!(
            "the mappings file is larger than ",
            MAPPINGS_BYTES,
            " bytes"
        )));
    }
    let decoded = String::from_utf8_lossy(data);
    let (mut kinds, mut pairs) = (Vec::new(), Vec::new());
    for line in decoded.split_inclusive('\n') {
        let line = line
            .strip_suffix("\r\n")
            .or_else(|| line.strip_suffix('\n'))
            .unwrap_or(line);
        match line.split_once('=').unwrap_or((line, "")) {
            ("nvme.kind", value) => kinds.push(Text::from(value)),
            ("nvme.pci", value) => pairs.push(Text::from(value)),
            _ => {}
        }
    }
    let mut volume = None;
    for line in Text::from(decoded.into_owned()).splitlines() {
        let line = line
            .to_str()
            .expect("a line of bytes decoded with replacement holds no surrogate");
        let (key, value) = line.split_once('=').unwrap_or((line, ""));
        if key == "nvme.volume" {
            volume = Some(Text::from(value));
            break;
        }
    }
    let Some(volume) = volume else {
        return Err(Rejected::new(Text::from("the mappings record no volume")));
    };
    let bound = match (kinds.as_slice(), pairs.as_slice()) {
        ([kind], [pair]) => VOLUME_ID_BINDINGS
            .iter()
            .any(|(admitted, on)| *kind == *admitted && *pair == *on),
        _ => false,
    };
    if !bound {
        return Err(Rejected::new(text!(
            "the mappings record kind ",
            list_repr(&kinds),
            " on ",
            list_repr(&pairs),
            ", which is no EBS volume"
        )));
    }
    Ok(volume)
}

fn read(path: &Path) -> Result<Vec<u8>, SystemError> {
    read_closing(path, File::metadata, close)
}

/// `read_closing` opens `path`, reads it through the open descriptor and then hands the file to `close`.
/// A failed close takes the place of the read's outcome, its error naming no file.
fn read_closing(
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

/// `contents` checks the open descriptor's file type, so that [`fill`] reads a regular file alone.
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
    fill(file).map_err(|error| SystemError::of(&error, &[]))
}

/// `fill` accumulates short reads, so that `record` sees every line of a file within [`MAPPINGS_BYTES`].
/// The extra byte past [`MAPPINGS_BYTES`] tells an oversized file from one of exactly that length.
fn fill(reader: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut data = vec![0; MAPPINGS_BYTES + 1];
    let mut length = 0;
    while length < data.len() {
        match reader.read(&mut data[length..]) {
            Ok(0) => break,
            Ok(read) => length += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    data.truncate(length);
    Ok(data)
}

#[cfg(test)]
#[path = "mappings_tests.rs"]
mod tests;
