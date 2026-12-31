//! The twenty facts of one host that a hardware lane receipt records under `host`: [`host_facts`]
//! reads them from the `/proc` and `/sys` roots its caller names and from one [`Kernel`] record.
//!
//! `kernel`, `machine` and `uname` all come from the one [`Kernel`] value, so they agree with each
//! other. [`Kernel::read`] calls `uname(2)`, `sysconf(_SC_PAGESIZE)` and `getrlimit64(RLIMIT_MEMLOCK)`
//! once each; [`Kernel::new`] builds the record from supplied values.
//!
//! A device name joins the PCI devices directory as a pure POSIX path: an absolute name replaces the
//! directory and `..` stays, so a name can leave the `/sys` root. The module trusts the roots and the
//! names its caller gives and reads them with the caller's authority.
//!
//! The module's reader also serves the hardware lane's reads of a run's files, a case's
//! transcripts and a role's receipt, and holds the byte budgets of those reads and of the
//! observer's log: [`TRANSCRIPT_BYTES`], [`RECEIPT_BYTES`] and [`LOG_BYTES`]. Each is a guard of
//! the host's memory, and a file past its budget is refused whole, with no prefix of it read
//! as the file.

use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::cpuinfo::{cpu_features, cpu_identity, cpu_model};
use crate::fixtures::close;
use crate::json::{Integer, Object, Value};
use crate::ownership::{Opened, ignored, open_regular, status};
use crate::paths;
use crate::python::{iterated, truthy, type_name};
use crate::text::{Text, newlines};

/// The kernel's values for one host: the five words of `uname(2)` and a processor word, each empty
/// where the kernel gives `unknown`; the page size; and the soft and hard `RLIMIT_MEMLOCK` limits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kernel {
    words: [Text; 6],
    page_size: i64,
    memlock: [i64; 2],
}

impl Kernel {
    /// `uname` holds the system, node, release, version and machine words in that order. `memlock`
    /// holds the soft and hard 64-bit limits in that order. The receipt interprets their bits as
    /// signed integers, so `RLIM64_INFINITY` becomes -1.
    pub fn new(uname: [Text; 5], processor: Text, page_size: i64, memlock: [u64; 2]) -> Self {
        Self {
            words: named(uname, processor),
            page_size,
            memlock: memlock.map(u64::cast_signed),
        }
    }

    /// The processor word is the machine word of `uname(2)`.
    ///
    /// # Errors
    ///
    /// `Kernel::read` returns the error from the first failing call; a page size of `-1` counts as a
    /// failure.
    pub fn read() -> io::Result<Self> {
        let uname = uname()?;
        let processor = uname[4].clone();
        Ok(Self::new(uname, processor, page_size()?, memlock()?))
    }

    pub fn release(&self) -> &Text {
        &self.words[2]
    }

    pub fn machine(&self) -> &Text {
        &self.words[4]
    }

    pub fn processor(&self) -> &Text {
        &self.words[5]
    }

    /// `uname` joins the six words with single spaces, with the processor word last.
    pub fn uname(&self) -> Text {
        Text::join(" ", &self.words)
    }

    /// `words` reads `uname(2)` alone and returns the six words that [`Kernel::read`] holds: the
    /// machine word again as the processor word, and each word `unknown` read as empty.
    ///
    /// # Errors
    ///
    /// `uname(2)` fails.
    pub fn words() -> io::Result<[Text; 6]> {
        let uname = uname()?;
        let processor = uname[4].clone();
        Ok(named(uname, processor))
    }
}

fn named(uname: [Text; 5], processor: Text) -> [Text; 6] {
    let [system, node, release, version, machine] = uname;
    [system, node, release, version, machine, processor]
        .map(|word| if word == "unknown" { Text::new() } else { word })
}

/// `uname` decodes the five `uname(2)` words as UTF-8, keeping each undecodable byte as a surrogate
/// escape.
fn uname() -> io::Result<[Text; 5]> {
    let mut name = MaybeUninit::<libc::utsname>::zeroed();
    // SAFETY: `name.as_mut_ptr()` points to writable `utsname` storage that outlives the call.
    if unsafe { libc::uname(name.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `MaybeUninit::zeroed` made `name` all-zero bytes, a valid `utsname`, and `uname`
    // returned 0 after filling it.
    let name = unsafe { name.assume_init() };
    Ok([
        word(&name.sysname),
        word(&name.nodename),
        word(&name.release),
        word(&name.version),
        word(&name.machine),
    ])
}

fn word(field: &[libc::c_char]) -> Text {
    let bytes: Vec<u8> = field
        .iter()
        .take_while(|&&byte| byte != 0)
        .map(|&byte| u8::from_ne_bytes(byte.to_ne_bytes()))
        .collect();
    Text::from_os(OsStr::from_bytes(&bytes))
}

fn page_size() -> io::Result<i64> {
    // SAFETY: `sysconf` takes a constant name and touches no memory of the caller.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if page == -1 {
        return Err(io::Error::other("sysconf gives no page size"));
    }
    #[allow(clippy::useless_conversion, reason = "c_long width varies by target")]
    Ok(page.into())
}

fn memlock() -> io::Result<[u64; 2]> {
    let mut limit = libc::rlimit64 {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `&mut limit` points to writable `rlimit64` storage that outlives the call.
    if unsafe { libc::getrlimit64(libc::RLIMIT_MEMLOCK, &mut limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok([limit.rlim_cur, limit.rlim_max])
}

/// The error [`host_facts`] and [`device_identities`] return when they cannot build their facts object.
#[derive(Debug)]
pub enum FactsError {
    /// The first line of `meminfo` that starts with `Hugepagesize` holds no colon.
    Hugepage(Text),
    /// `fs::metadata` of the path behind `member` failed with a raw OS error code outside `ENOENT`,
    /// `ENOTDIR`, `EBADF` and `ELOOP`.
    Question {
        member: &'static str,
        path: PathBuf,
        error: io::Error,
    },
    /// Listing the `iommu_groups` directory failed.
    Listing { path: PathBuf, error: io::Error },
    /// `holder` names the row or the envelope, which is truthy; `found` is its Python type name, as
    /// `python::type_name` gives it.
    Shape {
        holder: &'static str,
        found: &'static str,
    },
    /// The envelope's `devices` value is truthy and non-iterable; `found` holds its Python type name.
    Walk { found: &'static str },
    /// An item of `devices` is of a kind other than text; `found` holds the item's Python type name.
    Member { found: &'static str },
    /// A device name holds a NUL or a surrogate outside U+DC80 to U+DCFF, so it spells no path.
    Name(Text),
}

impl FactsError {
    /// Whether the fault is of the kind a caller reports as a refused role. `false` for
    /// [`FactsError::Hugepage`] alone, the kind that ends the caller.
    pub fn handled(&self) -> bool {
        !matches!(self, Self::Hugepage(_))
    }
}

impl fmt::Display for FactsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hugepage(line) => write!(
                f,
                "hugepage_size: the first Hugepagesize line of meminfo holds no colon: {}",
                line.repr()
            ),
            Self::Question {
                member,
                path,
                error,
            } => write!(
                f,
                "{member}: the status of {} cannot be read: {error}",
                path.display()
            ),
            Self::Listing { path, error } => write!(
                f,
                "iommu_groups: {} cannot be listed: {error}",
                path.display()
            ),
            Self::Shape { holder, found } => {
                write!(
                    f,
                    "devices: the {holder} is truthy and of kind {found}, no object"
                )
            }
            Self::Walk { found } => write!(
                f,
                "devices: the envelope's devices is of kind {found}, which cannot be walked"
            ),
            Self::Member { found } => {
                write!(f, "devices: a device name is of kind {found}, no text")
            }
            Self::Name(name) => write!(f, "devices: the name {} names no path", name.repr()),
        }
    }
}

impl std::error::Error for FactsError {}

/// `read` opens `path` in its pure POSIX form, with empty and `.` components dropped, and decodes the
/// bytes as UTF-8, replacing each invalid sequence with U+FFFD. It converts `\r\n` and `\r` to `\n`
/// and strips Python whitespace from both ends. The open follows links in nonblocking mode. `read`
/// returns `None` for an absent path, for a non-regular target, a FIFO or a directory included,
/// and when the open, the read or the close fails. It is [`read_within`] with no bound on the
/// file's length.
pub fn read(path: &Path) -> Option<Text> {
    read_within(path, usize::MAX).unwrap_or(None)
}

/// A file longer than the most bytes [`read_within`] may return.
pub(crate) struct TooLong;

/// The most bytes of the VFIO no-IOMMU parameter that [`host_facts`] reads. The kernel writes the
/// parameter as `Y` or `N` and a line feed; 64 bytes stand well above that, and a longer file is
/// no such parameter and is recorded as unread.
const NOIOMMU_BYTES: usize = 64;

/// `read_within` reads `path` as [`read`] does, through a read that stops one byte past `most`: it
/// returns the text of a regular file of at most `most` bytes, and `Ok(None)` wherever `read`
/// returns `None` for such a file.
///
/// # Errors
///
/// `read_within` returns [`TooLong`] where the read returns more than `most` bytes. It reads no
/// byte behind the first past `most`, so a file whose read would fail only there is refused as
/// too long, where `read` returns `None` for it.
pub(crate) fn read_within(path: &Path, most: usize) -> Result<Option<Text>, TooLong> {
    match text_within(path, most) {
        Err(Unread::TooLong) => Err(TooLong),
        found => Ok(found.unwrap_or(None)),
    }
}

/// Why [`text_within`] has no text of a path that it does not find absent.
enum Unread {
    /// The target is no regular file, its lookup ended in `ELOOP`, or its status, open, read or
    /// close failed.
    Failed,
    TooLong,
    /// The opened file is another than the one the caller holds open.
    Other,
}

/// The file at a path is not read as the file its caller made: it is longer than the caller's
/// budget, or it is another file than the one the caller holds open.
pub(crate) enum Refused {
    TooLong,
    Replaced,
}

/// The most bytes the lane reads of one of a case's two transcripts. The number is a guard of the
/// host's memory and no model of a run: no recorded run of the tree holds a transcript to ground
/// it. A case that prints 35 KiB in every second of the longest deadline the committed manifest
/// declares, 1,800 seconds, stays under it, and the lane holds a transcript some four times at
/// its peak, so the two streams of a case at the budget cost about 512 MiB.
pub const TRANSCRIPT_BYTES: usize = 64 << 20;

/// The most bytes read of an episode's observer log, by the observer under its lock and so by
/// the lane and the fault controller. A guard of the host's memory, as [`TRANSCRIPT_BYTES`] is,
/// with no recorded run of the tree behind it: an event is a line of some hundreds of bytes, so
/// the budget holds more than 100,000 events, against the tens that the roles of an episode of
/// the committed manifest append.
pub const LOG_BYTES: usize = 64 << 20;

/// The most bytes the lane and the fault controller read of a role's receipt. A guard of the
/// host's memory, as [`TRANSCRIPT_BYTES`] is, with no recorded run of the tree behind it: the
/// receipt of the committed manifest's largest role, ten cases with their events, is some
/// 100 KiB by its members, and the budget stands more than 100 times above that.
pub const RECEIPT_BYTES: usize = 16 << 20;

/// `read_made` reads `path` as [`read_within`] does where the regular file it opens is the one
/// `made` holds open: the two descriptors report one device and one inode. A file keeps both
/// numbers for as long as a descriptor of it stays open, so while the caller holds `made` no
/// other file answers for the one it names. It returns `Ok(None)` wherever `read` returns `None`.
///
/// # Errors
///
/// `read_made` returns [`Refused::Replaced`] where the file it opened is another than `made`'s,
/// or the status of either descriptor cannot be read, and reads no byte of such a file; and
/// [`Refused::TooLong`] where the read returns more than `most` bytes.
pub(crate) fn read_made(path: &Path, made: &File, most: usize) -> Result<Option<Text>, Refused> {
    let lookup = |path: &Path| fs::metadata(path).map(drop);
    match text_looked(path, most, lookup, Some(made)) {
        Err(Unread::Other) => Err(Refused::Replaced),
        Err(Unread::TooLong) => Err(Refused::TooLong),
        found => Ok(found.unwrap_or(None)),
    }
}

/// `bytes_within` is [`read_within`] for the bytes as the file holds them, with no decoding: the
/// bytes of a regular file of at most `most` bytes, and `Ok(None)` wherever `read` returns `None`.
///
/// # Errors
///
/// `bytes_within` returns [`TooLong`] where the read returns more than `most` bytes.
pub(crate) fn bytes_within(path: &Path, most: usize) -> Result<Option<Vec<u8>>, TooLong> {
    match bytes_looked(path, most, |path| fs::metadata(path).map(drop), None) {
        Err(Unread::TooLong) => Err(TooLong),
        found => Ok(found.unwrap_or(None)),
    }
}

/// The module's one reader, from which [`read`] and [`read_within`] answer. `Ok(None)` is an
/// absent path: one that holds a NUL byte, which names no file, or one whose lookup fails with
/// an error that [`ignored`] takes and that is not `ELOOP`. The kernel gives `ELOOP` for a chain
/// of links past its bound as for a link to itself, and such a chain can end at a file, so that
/// lookup read no file and its path is unread, as a path is whose lookup fails otherwise. The
/// reader's one lookup decides, by its errno alone: a path whose status it finds goes on to
/// [`open_regular`], and every answer of the opener but an open file is then an unread path,
/// its absent answer included. So a caller tells an absent file from one the reader could not
/// read by what that lookup found, which says nothing of the path at a later time.
fn text_within(path: &Path, most: usize) -> Result<Option<Text>, Unread> {
    text_looked(path, most, |path| fs::metadata(path).map(drop), None)
}

/// [`text_within`] with `lookup` as its one lookup of the path's pure form and, where `made` is
/// given, with [`Unread::Other`] for an opened file that is another than the one `made` names by
/// its device and inode. The text is that of the bytes [`bytes_looked`] returns.
fn text_looked(
    path: &Path,
    most: usize,
    lookup: impl FnOnce(&Path) -> io::Result<()>,
    made: Option<&File>,
) -> Result<Option<Text>, Unread> {
    let bytes = bytes_looked(path, most, lookup, made)?;
    let decoded = |bytes: Vec<u8>| newlines(String::from_utf8_lossy(&bytes).into_owned());
    Ok(bytes.map(|bytes| Text::from(decoded(bytes)).strip()))
}

/// The one open and the one bounded read behind every reader of this module.
fn bytes_looked(
    path: &Path,
    most: usize,
    lookup: impl FnOnce(&Path) -> io::Result<()>,
    made: Option<&File>,
) -> Result<Option<Vec<u8>>, Unread> {
    let pure = paths::pure_bytes(path.as_os_str().as_bytes());
    let pure = Path::new(OsStr::from_bytes(&pure));
    if pure.as_os_str().as_bytes().contains(&0) {
        return Ok(None);
    }
    match lookup(pure) {
        Ok(()) => {}
        Err(error) if ignored(&error) && error.raw_os_error() != Some(libc::ELOOP) => {
            return Ok(None);
        }
        Err(_) => return Err(Unread::Failed),
    }
    let Ok(Opened::File(file)) = open_regular(pure) else {
        return Err(Unread::Failed);
    };
    let identity = |file: &File| file.metadata().map(|status| (status.dev(), status.ino()));
    if let Some(made) = made
        && !matches!((identity(&file), identity(made)), (Ok(opened), Ok(made)) if opened == made)
    {
        return Err(Unread::Other);
    }
    let past = u64::try_from(most).unwrap_or(u64::MAX).saturating_add(1);
    let mut bytes = Vec::new();
    let read = (&file).take(past).read_to_end(&mut bytes);
    let closed = close(file);
    if read.and(closed).is_err() {
        return Err(Unread::Failed);
    }
    if bytes.len() > most {
        return Err(Unread::TooLong);
    }
    Ok(Some(bytes))
}

/// An object from each of `names`, in order, to `<vendor>:<device>` read from the files `vendor` and
/// `device` under `<sys>/bus/pci/devices/<name>`, or to null where either read gives `None` or an
/// empty text. A repeated name keeps its first place. A name joins as a pure POSIX path, so an
/// absolute name or one with `..` can direct reads outside `sys`; callers must supply trusted names.
///
/// # Errors
///
/// [`FactsError::Name`] for a name that holds a NUL or a surrogate outside U+DC80 to U+DCFF.
pub fn device_identities(sys: &Path, names: &[Text]) -> Result<Object, FactsError> {
    let base = paths::join(sys.as_os_str().as_bytes(), b"bus/pci/devices");
    let mut identities = Object::new();
    for name in names {
        let spelled = name
            .to_os()
            .filter(|bytes| !bytes.as_bytes().contains(&0))
            .ok_or_else(|| FactsError::Name(name.clone()))?;
        let device = paths::pure_bytes(&paths::join(&base, spelled.as_bytes()));
        let file = |leaf: &[u8]| read(Path::new(OsStr::from_bytes(&paths::join(&device, leaf))));
        let (vendor, product) = (file(b"vendor"), file(b"device"));
        let identity = match (vendor, product) {
            (Some(mut vendor), Some(product)) if !vendor.is_empty() && !product.is_empty() => {
                vendor.push_str(":");
                vendor.push_text(&product);
                Value::String(vendor)
            }
            _ => Value::Null,
        };
        identities.insert(name.clone(), identity);
    }
    Ok(identities)
}

fn device_names(row: &Value) -> Result<Vec<Text>, FactsError> {
    let Some(envelope) = field_of(row, "envelope", "row")? else {
        return Ok(Vec::new());
    };
    let Some(devices) = field_of(envelope, "devices", "envelope")? else {
        return Ok(Vec::new());
    };
    if !truthy(devices) {
        return Ok(Vec::new());
    }
    let items = iterated(devices).ok_or(FactsError::Walk {
        found: type_name(devices),
    })?;
    let mut names = items
        .iter()
        .map(|item| match item {
            Value::String(name) => Ok(name.clone()),
            other => Err(FactsError::Member {
                found: type_name(other),
            }),
        })
        .collect::<Result<Vec<_>, _>>()?;
    names.sort();
    Ok(names)
}

/// `field_of` gives `value`'s member `key`, or none for a falsy `value`; a truthy `value` that is no
/// object is [`FactsError::Shape`] with `holder`.
fn field_of<'a>(
    value: &'a Value,
    key: &str,
    holder: &'static str,
) -> Result<Option<&'a Value>, FactsError> {
    if !truthy(value) {
        return Ok(None);
    }
    match value {
        Value::Object(object) => Ok(object.get(key)),
        other => Err(FactsError::Shape {
            holder,
            found: type_name(other),
        }),
    }
}

fn found(path: &Path, member: &'static str) -> Result<Option<fs::Metadata>, FactsError> {
    status(path).map_err(|refused| FactsError::Question {
        member,
        path: refused.path().to_owned(),
        error: refused.into_error(),
    })
}

/// The count of the IOMMU groups under `path`: its entries that are directories under a canonical
/// decimal name, one or more ASCII digits with no leading zero but the name `0` itself, as the
/// kernel names a group by its number. Every other entry, as a stray file or a directory of
/// another name, is no group; an entry's own type decides, and a link is none.
fn group_count(path: &Path) -> Result<usize, FactsError> {
    let listing = |error| FactsError::Listing {
        path: path.to_owned(),
        error,
    };
    let mut count = 0;
    for entry in fs::read_dir(path).map_err(listing)? {
        let entry = entry.map_err(listing)?;
        let name = entry.file_name();
        let decimal = match name.as_bytes() {
            [b'0'] => true,
            [first, rest @ ..] => {
                (b'1'..=b'9').contains(first) && rest.iter().all(u8::is_ascii_digit)
            }
            [] => false,
        };
        if decimal && entry.file_type().map_err(listing)?.is_dir() {
            count += 1;
        }
    }
    Ok(count)
}

fn integer(value: i64) -> Integer {
    Integer::from_digits(value < 0, &value.unsigned_abs().to_string())
        .expect("an i64 spells at most twenty digits")
}

fn known(text: Option<Text>) -> Value {
    Value::String(
        text.filter(|text| !text.is_empty())
            .unwrap_or_else(|| Text::from("unreadable")),
    )
}

fn optional(text: Option<Text>) -> Value {
    text.map_or(Value::Null, Value::String)
}

/// `host_facts` returns twenty facts in the order a lane receipt records them under `host`.
///
/// `kernel`, `machine`, `page_size`, `memlock` and `uname` come from `kernel`; `cpu_features`,
/// `cpu_family` and `cpu` from [`read`] of `<proc>/cpuinfo`. `instance_type`, `numa_nodes` and
/// `firmware` hold `unreadable` when [`read`] returns `None` or the empty text and hold the text
/// otherwise; `kernel_cmdline`, `instance` and `vfio_noiommu` hold the text or null. `devices` holds
/// [`device_identities`] of the sorted names of `row.envelope.devices`, empty where the row, the
/// envelope or the devices are falsy. `cpu_family` and `cpu` also read the kernel's machine word, and
/// `cpu` its processor word. `hugepage_size` is the stripped value of the first `Hugepagesize` line of
/// `meminfo`, and `hugepages` every line that starts with `HugePages_` or `Hugepagesize`.
/// `iommu_groups` counts the groups of `<sys>/kernel/iommu_groups` where it is a directory: its
/// entries that are directories under a canonical decimal name;
/// `vfio` is read from `<sys>/module/vfio/parameters/enable_unsafe_noiommu_mode`, through a read of
/// at most [`NOIOMMU_BYTES`] bytes: `noiommu` for a
/// text of `Y`, else `unreadable` where that file could not be read and is not absent, as a
/// missing entry or a link to nothing is, or is longer than that bound, else `iommu` for a count above 0,
/// else `unavailable`. A lookup of the parameter that ends in `ELOOP` did not read it: a link to
/// itself gives that error, and so does a chain of links past the kernel's bound that ends at a
/// file. A null `vfio_noiommu` is an absent or an unread file, and `vfio` tells the
/// two apart. `vfio_pci_loaded` is whether `<sys>/module/vfio_pci` exists.
///
/// `host_facts` normalizes each root lexically: it drops empty and `.` components and preserves `..`
/// and symbolic-link names. Status checks, directory listings and reads use the normalized root, and
/// an error's path shows it.
///
/// # Errors
///
/// `host_facts` checks for errors in the order `iommu_groups`, `hugepage_size`, `devices`,
/// `vfio_pci_loaded` and returns the first [`FactsError`]; [`FactsError::Hugepage`] is the one fault
/// whose `handled()` is false.
pub fn host_facts(
    proc: &Path,
    sys: &Path,
    kernel: &Kernel,
    row: &Value,
) -> Result<Object, FactsError> {
    let pure = |root: &Path| {
        PathBuf::from(OsStr::from_bytes(&paths::pure_bytes(
            root.as_os_str().as_bytes(),
        )))
    };
    let (proc, sys) = (&pure(proc), &pure(sys));
    let meminfo = read(&proc.join("meminfo")).unwrap_or_default();
    let groups = sys.join("kernel/iommu_groups");
    let cpuinfo = read(&proc.join("cpuinfo")).unwrap_or_default();
    let flags = cpu_features(&cpuinfo);
    let parameter = sys.join("module/vfio/parameters/enable_unsafe_noiommu_mode");
    let noiommu = text_within(&parameter, NOIOMMU_BYTES);
    let members = match found(&groups, "iommu_groups")? {
        Some(status) if status.is_dir() => group_count(&groups)?,
        _ => 0,
    };
    let lines = meminfo.splitlines();
    let (sized, counted) = (Text::from("Hugepagesize"), Text::from("HugePages_"));
    let hugepage = match lines.iter().find(|line| line.starts_with(&sized)) {
        Some(line) if !line.as_bytes().contains(&b':') => {
            return Err(FactsError::Hugepage(line.clone()));
        }
        Some(line) => Some(line.partition(b':').1.strip()),
        None => None,
    };
    let (machine, processor) = (kernel.machine(), kernel.processor());
    let mut facts = Object::new();
    let dmi = |name: &str| read(&sys.join("devices/virtual/dmi/id").join(name));
    facts.insert("instance_type", known(dmi("product_name")));
    facts.insert(
        "cpu_features",
        Value::Array(flags.into_iter().map(Value::String).collect()),
    );
    let family = match cpu_identity(&cpuinfo, machine) {
        Some(identity) => {
            let mut lines = Object::new();
            for (name, value) in identity {
                lines.insert(name, Value::String(value));
            }
            Value::Object(lines)
        }
        None => Value::String(Text::from("unreadable")),
    };
    facts.insert("cpu_family", family);
    facts.insert("kernel", Value::String(kernel.release().clone()));
    let vfio = if matches!(&noiommu, Ok(Some(value)) if *value == "Y") {
        "noiommu"
    } else if noiommu.is_err() {
        "unreadable"
    } else if members > 0 {
        "iommu"
    } else {
        "unavailable"
    };
    facts.insert("vfio", Value::String(Text::from(vfio)));
    facts.insert(
        "numa_nodes",
        known(read(&sys.join("devices/system/node/online"))),
    );
    facts.insert("page_size", Value::Integer(integer(kernel.page_size)));
    facts.insert("hugepage_size", known(hugepage));
    let devices = device_identities(sys, &device_names(row)?)?;
    facts.insert("devices", Value::Object(devices));
    facts.insert("machine", Value::String(machine.clone()));
    facts.insert("uname", Value::String(kernel.uname()));
    let cpu = cpu_model(Some(&cpuinfo), proc, machine, processor)
        .unwrap_or_else(|_| unreachable!("cpu_model reads no file when it is given a text"));
    facts.insert("cpu", Value::String(cpu));
    facts.insert("kernel_cmdline", optional(read(&proc.join("cmdline"))));
    facts.insert("instance", optional(dmi("board_asset_tag")));
    facts.insert("firmware", known(dmi("bios_version")));
    let loaded = found(&sys.join("module/vfio_pci"), "vfio_pci_loaded")?.is_some();
    facts.insert("vfio_pci_loaded", Value::Bool(loaded));
    facts.insert("vfio_noiommu", optional(noiommu.unwrap_or(None)));
    facts.insert("iommu_groups", Value::Integer(Integer::from(members)));
    let pages = lines
        .into_iter()
        .filter(|line| line.starts_with(&counted) || line.starts_with(&sized));
    facts.insert(
        "hugepages",
        Value::Array(pages.map(Value::String).collect()),
    );
    facts.insert(
        "memlock",
        Value::Array(
            kernel
                .memlock
                .iter()
                .map(|&limit| Value::Integer(integer(limit)))
                .collect(),
        ),
    );
    Ok(facts)
}

#[cfg(test)]
#[path = "facts_tests.rs"]
mod tests;
