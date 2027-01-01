//! [`mapped_volume`] reads the target volume from the mappings file `KESTRIKE_MAPPINGS` names, and
//! returns it only where the same read records exactly one `nvme.kind` and one `nvme.pci` whose values
//! form a pair of `VOLUME_ID_BINDINGS`. [`mapped_facts`] makes the same read and the same check for
//! the launch and returns the launch identity's facts of the bytes that passed both.
//!
//! [`fields`] is the tools crate's one rule for the keys and values of a mappings text, and it ends
//! a line and a key where the binder's reader does. The check's record rule takes its kinds, pairs
//! and volume through it, and `hardware_host::facts` its functions, volume and address.
//!
//! The module holds the tools crate's copy of the byte bound of a mappings file,
//! [`MAPPINGS_BYTES`], and the bounded `fill` that reads at most one byte past it. The hardware
//! lane's reader of the same file, `hardware_host::mappings_read`, takes both from here and splits
//! the bytes it reads through `facts`, so the two readers hold one bound and one split.

use std::ffi::OsStr;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read, Seek};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use super::error::Rejected;
use super::failure::SystemError;
use crate::fixtures::close;
use crate::hardware_host::facts;
use crate::host_stop_controller::list_repr;
use crate::json::Object;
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

/// The fields of a mappings text, each a key and its value, in the text's order, by the boundaries
/// of the binder's reader (`parse_under` of `crates/kestrike/src/bind/mappings.rs`), through which
/// a hardware case finds its device. A line ends at LF or CRLF, as `str::lines` ends it. A line's
/// key is the text ahead of its first `=` and its value the text behind that `=`; a line with no
/// `=` is a key with an empty value. A lone CR, U+000B, U+000C, U+001C to U+001E, U+0085, U+2028
/// and U+2029 are ordinary text wherever they stand, and white space stays, so an assignment
/// behind one of them inside another field's value is a part of that value.
///
/// The binder refuses a line with no `=` and a key that stands twice, and this rule yields both: a
/// caller says what it takes of a repeated key.
pub(crate) fn fields(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.lines()
        .map(|line| line.split_once('=').unwrap_or((line, "")))
}

/// `mapped_volume` checks the binding against the same bounded read that supplies the volume.
/// The read's bytes decode with each undecodable sequence replaced and split into fields by the
/// crate's one rule, `fields`.
/// It returns the value of the first `nvme.volume` field when the read also holds exactly one
/// `nvme.kind` field and exactly one `nvme.pci` field whose values, compared as text, are a pair of
/// `VOLUME_ID_BINDINGS`. A line equal to `nvme.volume` is such a field with an empty value.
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
/// `mapped_volume` rejects a read that returns more than [`MAPPINGS_BYTES`] bytes. Otherwise, it rejects a read in which no field is keyed `nvme.volume`.
/// For a read that holds `nvme.volume`, it reports `the mappings record kind <kinds> on <pairs>,
/// which is no EBS volume` if either of `nvme.kind` and `nvme.pci` occurs other than once or the two
/// values match no `VOLUME_ID_BINDINGS` entry.
/// `<kinds>` contains the `nvme.kind` values; `<pairs>` contains the `nvme.pci` values.
/// When the two lists hold more than [`LISTED_VALUES`] values or more than [`LISTED_BYTES`] bytes,
/// the diagnostic gives separate line counts for `nvme.kind` and `nvme.pci`.
pub fn mapped_volume(mappings: Option<&OsStr>) -> Result<Text, Rejected> {
    let (_, data) = named(mappings)?;
    record(&data)
}

/// `mapped_facts` is the launch's reader of the mappings file: the read and the check of
/// [`mapped_volume`], then the launch identity's facts of the bytes that passed both, as
/// `hardware_host::mappings_facts` states them, recorded under the caller's spelling of `mappings`.
/// One open descriptor and one set of bytes serve the read's refusals, the record rule and the
/// facts, so the facts and the verdict are of the same bytes. The facts' `volume` is the volume
/// [`mapped_volume`] returns for those bytes: both are the first `nvme.volume` of [`fields`].
///
/// The hardware lane's reader, `hardware_host::mappings_read`, reads once and refuses each count
/// of bytes other than the one its descriptor reported. This reader holds two passes to one another
/// and to the metadata read ahead of the first and behind the second, and refuses a pass shorter
/// than the reported size; two equal passes that are longer than a size both metadata reads report
/// pass it.
///
/// # Errors
///
/// Each refusal of [`mapped_volume`], with its sentence.
pub(super) fn mapped_facts(mappings: Option<&OsStr>) -> Result<Object, Rejected> {
    let (path, data) = named(mappings)?;
    record(&data)?;
    Ok(facts(path, &data))
}

/// The path `mappings` names, as the caller spelled it, and the bytes of one checked read of the
/// file there: the half [`mapped_volume`] and [`mapped_facts`] share ahead of the record rule.
fn named(mappings: Option<&OsStr>) -> Result<(&OsStr, Vec<u8>), Rejected> {
    let Some(path) = mappings.filter(|path| !path.is_empty()) else {
        return Err(Rejected::new(Text::from(
            "KESTRIKE_MAPPINGS names no mappings file",
        )));
    };
    let data = read(Path::new(path)).map_err(|error| {
        Rejected::new(text!(
            "the mappings file cannot be read: ",
            error.to_string()
        ))
    })?;
    Ok((path, data))
}

/// The record rule of [`mapped_volume`] over the bytes of one read: the first `nvme.volume`, or
/// the rule's refusal.
///
/// The scan counts the `nvme.kind` and `nvme.pci` lines and the bytes of their values as it meets
/// them, and copies a value only while a refusal can still list it: while the lines of the two
/// keys number at most [`LISTED_VALUES`] and their values hold at most [`LISTED_BYTES`] bytes.
/// Past either limit it copies no further value and holds the ones it copied to its end. A
/// record with a volume is then refused with the two counts, and one with no volume with the
/// sentence of no volume, whatever its lines. So the field values the call copies number at
/// most [`LISTED_VALUES`] and hold at most [`LISTED_BYTES`] bytes, whatever the file holds, and
/// it copies the volume only where it returns it. The decoded text beside them is `data` itself
/// where `data` is valid UTF-8, and a copy of `data` where it is not.
fn record(data: &[u8]) -> Result<Text, Rejected> {
    if data.len() > MAPPINGS_BYTES {
        return Err(Rejected::new(text!(
            "the mappings file is larger than ",
            MAPPINGS_BYTES,
            " bytes"
        )));
    }
    let decoded = String::from_utf8_lossy(data);
    let listable = |lines: usize, bytes: usize| lines <= LISTED_VALUES && bytes <= LISTED_BYTES;
    let (mut kinds, mut pairs, mut volume) = (Vec::new(), Vec::new(), None);
    let (mut kind_lines, mut pair_lines, mut bytes) = (0_usize, 0_usize, 0_usize);
    for (key, value) in fields(&decoded) {
        let (lines, values) = match key {
            "nvme.kind" => (&mut kind_lines, &mut kinds),
            "nvme.pci" => (&mut pair_lines, &mut pairs),
            "nvme.volume" if volume.is_none() => {
                volume = Some(value);
                continue;
            }
            _ => continue,
        };
        *lines += 1;
        bytes += value.len();
        if listable(kind_lines + pair_lines, bytes) {
            values.push(Text::from(value));
        }
    }
    let Some(volume) = volume else {
        return Err(Rejected::new(Text::from("the mappings record no volume")));
    };
    // While both limits hold, `kinds` and `pairs` hold every value of their keys.
    let listed = listable(kind_lines + pair_lines, bytes);
    let bound = listed
        && match (kinds.as_slice(), pairs.as_slice()) {
            ([kind], [pair]) => VOLUME_ID_BINDINGS
                .iter()
                .any(|(admitted, on)| *kind == *admitted && *pair == *on),
            _ => false,
        };
    if !bound {
        if !listed {
            return Err(Rejected::new(text!(
                "the mappings record ",
                kind_lines,
                " nvme.kind and ",
                pair_lines,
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
    Ok(Text::from(volume))
}

fn read(path: &Path) -> Result<Vec<u8>, SystemError> {
    read_closing(path, File::metadata, close)
}

/// `read_closing` opens `path`, reads it through the open descriptor and then hands the file to `close`.
/// A failed close takes the place of the read's outcome, its error naming no file.
///
/// The open is the function's own, for its error: a failed open is the system error of that
/// open with its number and `path`, which the crate's opener does not carry for a path that
/// holds no entry. It holds the opener's rule: `O_NONBLOCK`, so the open of a FIFO waits for no
/// writer, `O_NOCTTY`, so a terminal at the path does not become the controlling terminal of a
/// controller that leads a session and has none, and [`contents`] reads the bytes only where
/// the opened descriptor names a regular file.
fn read_closing(
    path: &Path,
    metadata: impl FnMut(&File) -> io::Result<Metadata>,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Result<Vec<u8>, SystemError> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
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
