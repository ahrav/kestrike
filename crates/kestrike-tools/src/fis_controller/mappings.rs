//! [`mapped_volume`] reads the target volume from the mappings file `KESTRIKE_MAPPINGS` names, and
//! returns it only where the same read records exactly one `nvme.kind` and one `nvme.pci` whose values
//! form a pair of `VOLUME_ID_BINDINGS`.
//!
//! The module holds the tools crate's copy of the byte bound of a mappings file,
//! [`MAPPINGS_BYTES`], and the bounded `fill` that reads at most one byte past it. The hardware
//! lane's reader of the same file, `hardware_host::mappings_read`, takes both from here, so the
//! two readers hold one bound.

use std::ffi::OsStr;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read, Seek};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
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

/// The most `nvme.kind` and `nvme.pci` values, counted together, that a refusal lists.
const LISTED_VALUES: usize = 8;

/// Combined byte limit for listed `nvme.kind` and `nvme.pci` values. If a record exceeds this limit
/// or [`LISTED_VALUES`], the refusal reports its line counts.
const LISTED_BYTES: usize = 256;

/// `mapped_volume` checks the binding against the same bounded read that supplies the volume.
/// The first `=` separates key and value; a line with no `=` yields an empty value.
/// The reader counts `nvme.kind` and `nvme.pci` keys only at the start of the input or immediately
/// after LF.
/// It returns the value of the first `nvme.volume` line when the read also holds exactly one
/// `nvme.kind` line and exactly one `nvme.pci` line whose values, compared as text, are a pair of
/// `VOLUME_ID_BINDINGS`.
/// The first matching `str::lines` line supplies the volume. A line equal to `nvme.volume` yields
/// an empty value. A line that holds `nvme.volume=` matches at its first `Text::splitlines` part
/// whose text ahead of the first `=` is `nvme.volume`, and the value is the rest of that part.
/// `mappings` is the value of `KESTRIKE_MAPPINGS`.
/// The file opens with `O_NONBLOCK`, so a FIFO opens at once and the regular-file check refuses it.
/// The read takes the open descriptor to its end or to one byte past [`MAPPINGS_BYTES`], and the
/// extra byte lets `mapped_volume` detect overflow.
/// `mapped_volume` rejects a mixed-version record if an in-place rewrite changes the descriptor's
/// size, mtime, or ctime across the read, or if the two reads differ or end short of the reported
/// size.
///
/// # Errors
///
/// `mapped_volume` rejects a missing or empty path. For other paths, it reports open, metadata, file-type, or read errors, including `EBUSY` if size, mtime, or ctime differs across the read, or if the two reads differ or end short of the reported size.
/// `mapped_volume` rejects a read that returns more than [`MAPPINGS_BYTES`] bytes. Otherwise, it rejects a read in which no line supplies the volume by the rule above.
/// For a read that holds `nvme.volume`, it reports `the mappings record kind <kinds> on <pairs>,
/// which is no EBS volume` if either of `nvme.kind` and `nvme.pci` occurs other than once or the two
/// values match no `VOLUME_ID_BINDINGS` entry.
/// `<kinds>` contains the `nvme.kind` values; `<pairs>` contains the `nvme.pci` values.
/// When the two lists hold more than [`LISTED_VALUES`] values or more than [`LISTED_BYTES`] bytes,
/// the diagnostic gives separate line counts for `nvme.kind` and `nvme.pci`.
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
    for line in decoded.lines() {
        match line.split_once('=').unwrap_or((line, "")) {
            ("nvme.kind", value) => kinds.push(Text::from(value)),
            ("nvme.pci", value) => pairs.push(Text::from(value)),
            _ => {}
        }
    }
    let mut volume = None;
    'lines: for line in decoded.lines() {
        if line == "nvme.volume" {
            volume = Some(Text::new());
            break;
        }
        if !line.contains("nvme.volume=") {
            continue;
        }
        for part in Text::from(line).splitlines() {
            let part = part
                .to_str()
                .expect("a line of bytes decoded with replacement holds no surrogate");
            if let Some(("nvme.volume", value)) = part.split_once('=') {
                volume = Some(Text::from(value));
                break 'lines;
            }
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
        let bytes: usize = kinds
            .iter()
            .chain(&pairs)
            .map(|value| value.as_bytes().len())
            .sum();
        if kinds.len() + pairs.len() > LISTED_VALUES || bytes > LISTED_BYTES {
            return Err(Rejected::new(text!(
                "the mappings record ",
                kinds.len(),
                " nvme.kind and ",
                pairs.len(),
                " nvme.pci lines whose values are too many or too long to list, which is no EBS volume"
            )));
        }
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

/// `contents` reads the bytes twice, first from the descriptor's current offset and then from
/// offset 0 after a rewind, and reads the metadata before the first read and after the second. It refuses the read as changed if the two reads differ in length or in
/// a byte, if size, mtime, or ctime differs between the two metadata reads, or if the read holds
/// fewer bytes than the lesser of the reported size and one byte past `MAPPINGS_BYTES`.
/// A ctime change alone refuses the read even where the file's bytes stay the same; an unlink of
/// the path, or a rename of another file over it, during the read can move the open file's ctime.
/// The bytes are one version when the writer publishes a new file by rename.
fn contents<S: Read + Seek>(
    file: &mut S,
    path: &Path,
    mut metadata: impl FnMut(&S) -> io::Result<Metadata>,
) -> Result<Vec<u8>, SystemError> {
    let mut stat = |file: &S| loop {
        match metadata(file) {
            Ok(metadata) => break Ok(metadata),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => break Err(SystemError::of(&error, &[])),
        }
    };
    let before = stat(file)?;
    if !before.is_file() {
        return Err(SystemError::worded(
            Some(libc::EINVAL),
            "not a regular file",
            &[path],
        ));
    }
    let data = fill(file).map_err(|error| SystemError::of(&error, &[]))?;
    file.rewind()
        .map_err(|error| SystemError::of(&error, &[]))?;
    let again = fill(file).map_err(|error| SystemError::of(&error, &[]))?;
    let after = stat(file)?;
    let least = usize::try_from(after.len())
        .unwrap_or(usize::MAX)
        .min(MAPPINGS_BYTES + 1);
    if data != again || version(&before) != version(&after) || data.len() < least {
        return Err(SystemError::worded(
            Some(libc::EBUSY),
            "changed while it was read",
            &[path],
        ));
    }
    Ok(data)
}

fn version(metadata: &Metadata) -> (u64, i64, i64, i64, i64) {
    (
        metadata.len(),
        metadata.mtime(),
        metadata.mtime_nsec(),
        metadata.ctime(),
        metadata.ctime_nsec(),
    )
}

/// `fill` reads `reader` from its present position to its end or to one byte past
/// [`MAPPINGS_BYTES`], whichever comes first, and returns the bytes read. It joins short reads and
/// retries an interrupted read. A result of `MAPPINGS_BYTES + 1` bytes tells an oversized source
/// from one of exactly the limit: the bytes past that one stay unread, and each caller makes its
/// own refusal. The buffer grows with the bytes read, so the limit caps the bytes read and is not
/// the size of the first allocation. `fill` returns the bytes as the reads gave them and does not
/// show that they are one version of a file.
///
/// # Errors
///
/// `fill` returns the first read error other than [`io::ErrorKind::Interrupted`] and drops the
/// bytes read ahead of it.
pub(crate) fn fill(reader: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    reader
        .take(MAPPINGS_BYTES as u64 + 1)
        .read_to_end(&mut data)?;
    Ok(data)
}

#[cfg(test)]
#[path = "mappings_tests.rs"]
mod tests;
