//! A held start lets a range into a device's reach only from a named file of its directory, and lists
//! each range it lets in.
//!
//! On a host with no IOMMU a device goes on writing the frames it was given behind the end of the
//! process. The kernel keeps those frames from every other use while they are pages of a file that
//! keeps a name, and a page of a shared mapping of such a file is the file's page. [`Check`] reads
//! that of each range where the pin holds it, ahead of the read of the range's frame, and the pin
//! refuses a range that fails it. A start that holds no directory makes no check.
//!
//! Invariants:
//!
//! - KERNEL'S-ACCOUNT: the check reads the process's table of mappings, through one descriptor that
//!   [`Check::over`] opens, and asks the start's directory, through the descriptor that holds it, for
//!   the entry under the mapping's name, in the directory itself or in a directory whose name begins
//!   with `owner.`, opened below it with no link followed. A mapping passes where it is shared and that
//!   entry is a regular file on the directory's device whose device and inode are the mapping's. The
//!   text of a path chooses the entry to ask for and decides nothing.
//! - BOUNDED-READ: one check reads the table from its start to the mapping that holds the range's last
//!   byte. A table that does not read, that holds no mapping at a byte of the range or that passes
//!   [`TABLE`] bytes ahead of that mapping refuses the range.
//! - LAID-FIRST: [`Check::over`] takes the list's page and writes its first line ahead of every range.
//! - LISTED-AHEAD-OF-THE-ANSWER: [`Check::list`] writes a range's lines whole or writes none, and the
//!   pin lets a range in only behind a write that took them. The check does not shut the list's own
//!   file out; no road hands its mapping to a hold.
//!
//! What the check does not hold: a name that a later unlink, rename or truncation takes away, since
//! nothing seals a file; a second mapping or a second name of the file; and a frame that the host
//! moves behind the end of the process.

use std::ffi::OsStr;
use std::fmt::{self, Write as _};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek};
use std::os::unix::ffi::OsStrExt;
use std::ptr::NonNull;

use crate::bind::HeldMemory;
use crate::storage::{HugepageSize, LinuxPlatform, Platform};

/// The name of the start's list in its directory.
pub const LIST: &str = "held-pages";

/// The bytes of the table of mappings that one check reads at most: 256 bytes for each of 65,536
/// mappings, which is above the kernel's default bound on the mappings of one process.
pub(crate) const TABLE: usize = 16 << 20;

const MAPPINGS: &str = "/proc/self/maps";

/// A file's device by the major and minor numbers that the table of mappings gives, in one word as
/// the kernel packs them, so that a refusal stays a small value.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DeviceNumber(u32);

impl DeviceNumber {
    const MINOR_BITS: u32 = 20;

    /// `None` for a major number above 12 bits or a minor above 20, which no device number holds.
    #[must_use]
    pub const fn of(major: u32, minor: u32) -> Option<Self> {
        if major >> 12 != 0 || minor >> Self::MINOR_BITS != 0 {
            return None;
        }
        Some(Self(major << Self::MINOR_BITS | minor))
    }

    #[must_use]
    pub const fn major(self) -> u32 {
        self.0 >> Self::MINOR_BITS
    }

    #[must_use]
    pub const fn minor(self) -> u32 {
        self.0 & ((1 << Self::MINOR_BITS) - 1)
    }
}

impl fmt::Display for DeviceNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:x}:{:x}", self.major(), self.minor())
    }
}

/// The two numbers print in hexadecimal: a start's line prints this form.
impl fmt::Debug for DeviceNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceNumber({self})")
    }
}

/// What refused a range: the kernel's reading of it, or the read or the list that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    /// The table of mappings did not read: the read's error number, or `EBADMSG` for a line that
    /// is no mapping's.
    Unread(i32),
    /// The table passed [`TABLE`] bytes ahead of the mapping that holds the range's last byte.
    Long,
    /// The table holds no mapping at this address of the range. An empty range reads so at its own
    /// address.
    Unmapped(usize),
    /// A mapping of no file.
    Anonymous,
    /// A private mapping of the file with this device and inode: a page written through it is the
    /// process's own copy.
    Private { device: DeviceNumber, inode: u64 },
    /// A shared mapping of the file with this device and inode, which the start's directory does
    /// not name, or whose entry the directory could not be asked for.
    Unnamed { device: DeviceNumber, inode: u64 },
    /// The start's list took no line for the range, with the error number: `ENOSPC` for a full list.
    Unlisted(i32),
}

impl fmt::Display for Reading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unread(code) => {
                write!(
                    f,
                    "the process's table of mappings did not read (error {code})"
                )
            }
            Self::Long => write!(
                f,
                "the process's table of mappings passed {TABLE} bytes ahead of the range"
            ),
            Self::Unmapped(at) => write!(f, "the kernel reads no mapping at {at:#x}"),
            Self::Anonymous => write!(f, "the kernel reads there a mapping of no file"),
            Self::Private { device, inode } => write!(
                f,
                "the kernel reads there a private mapping of inode {inode} on device {device}, whose written pages are the process's own"
            ),
            Self::Unnamed { device, inode } => write!(
                f,
                "the kernel reads there a shared mapping of inode {inode} on device {device}, and the start's directory names no such file"
            ),
            Self::Unlisted(libc::ENOSPC) => write!(
                f,
                "the start's list, the file {LIST} of its directory, is full and takes no line for it"
            ),
            Self::Unlisted(code) => write!(
                f,
                "the start's list, the file {LIST} of its directory, took no line for it (error {code})"
            ),
        }
    }
}

/// A range that a held start did not let in. `library` tells whose it is: a page the native library
/// mapped, which its hold refused inside or behind the library's initialization, or a range of the
/// start's own, as its arena, which was refused ahead of any frame read.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Outside {
    pub va: usize,
    pub len: usize,
    pub library: bool,
    pub reading: Reading,
}

/// The range prints as its two addresses in hexadecimal: a start's line prints this form.
impl fmt::Debug for Outside {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (start, end) = (self.va, self.va.saturating_add(self.len));
        f.debug_struct("Outside")
            .field("range", &format_args!("{start:#x}..{end:#x}"))
            .field("library", &self.library)
            .field("reading", &self.reading)
            .finish()
    }
}

impl fmt::Display for Outside {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            va,
            len,
            library,
            reading,
        } = *self;
        let whose = if library {
            "the native library's page"
        } else {
            "the start's range"
        };
        write!(
            f,
            "on a host with no IOMMU a start lets a range into a device's reach only from a named file of its \
             directory, and {whose} {va:#x}..{:#x} is refused: {reading}",
            va.saturating_add(len)
        )
    }
}

/// One line of the table of mappings.
struct Mapping<'l> {
    start: usize,
    end: usize,
    shared: bool,
    offset: u64,
    device: DeviceNumber,
    inode: u64,
    path: &'l [u8],
}

/// Reads a line of the table: the range, the four flags, the offset, the device as major and
/// minor, the inode, each behind one space, and the path behind the padding that follows the inode.
fn parsed(line: &[u8]) -> Option<Mapping<'_>> {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let mut fields = line.splitn(6, |byte| *byte == b' ');
    let mut field = || std::str::from_utf8(fields.next()?).ok();
    let (range, flags, offset, device, inode) = (field()?, field()?, field()?, field()?, field()?);
    let (start, end) = range.split_once('-')?;
    let (major, minor) = device.split_once(':')?;
    let path = fields.next().unwrap_or_default();
    let padding = path.iter().take_while(|byte| **byte == b' ').count();
    let major = u32::from_str_radix(major, 16).ok()?;
    let minor = u32::from_str_radix(minor, 16).ok()?;
    Some(Mapping {
        start: usize::from_str_radix(start, 16).ok()?,
        end: usize::from_str_radix(end, 16).ok()?,
        shared: flags.as_bytes().get(3)? == &b's',
        offset: u64::from_str_radix(offset, 16).ok()?,
        device: DeviceNumber::of(major, minor)?,
        inode: inode.parse().ok()?,
        path: &path[padding..],
    })
}

/// The start's list: the first bytes of one page of the file [`LIST`] in the start's directory,
/// written through a shared mapping, since a file of the hugepage pool takes no write call. The text
/// ends at the file's first zero byte.
struct List {
    base: NonNull<u8>,
    len: usize,
    at: usize,
}

// SAFETY: the mapping is the list's alone from its making to its drop, and `append` writes it through
// `&mut self`, so the list moves between threads as an owned buffer does.
unsafe impl Send for List {}

impl List {
    /// Makes the file at one page of the pool, maps it and faults the page in, so that a pool or a
    /// limit that has no page for it refuses here, with the file's name taken out again.
    fn laid(directory: &HeldMemory) -> Result<Self, i32> {
        let page = directory.page_bytes().ok_or(libc::EINVAL)?;
        let len = usize::try_from(page).map_err(|_| libc::EINVAL)?;
        let sizes = [HugepageSize::TwoMiB, HugepageSize::OneGiB];
        let size = sizes.into_iter().find(|size| size.bytes() == len);
        let size = size.ok_or(libc::EINVAL)?;
        let base = directory.mapped(LIST, page, |file| {
            let base = LinuxPlatform.map_held_hugepages(file, len, size);
            let base = base.map_err(|code| code.0)?;
            // SAFETY: `base..base + len` is the mapping the call above made, whole, which nothing else reaches.
            let written = unsafe {
                let writable = LinuxPlatform.protect_read_write(base, len);
                writable.and_then(|()| LinuxPlatform.populate_write(base, len))
            };
            written.map(|()| base).map_err(|code| {
                // SAFETY: the base and the full extent of that mapping, which no caller has seen.
                let _ = unsafe { LinuxPlatform.unmap(base, len) };
                code.0
            })
        })?;
        Ok(Self { base, len, at: 0 })
    }

    /// Writes `lines` behind the text the list holds, whole, or writes nothing where they do not fit.
    fn append(&mut self, lines: &str) -> Result<(), i32> {
        if lines.len() > self.len - self.at {
            return Err(libc::ENOSPC);
        }
        // SAFETY: `at + lines.len() <= len`, so the bytes lie in the list's own writable mapping, which `lines` does not overlap.
        unsafe {
            let free = self.base.as_ptr().add(self.at);
            std::ptr::copy_nonoverlapping(lines.as_ptr(), free, lines.len());
        }
        self.at += lines.len();
        Ok(())
    }
}

impl Drop for List {
    fn drop(&mut self) {
        // SAFETY: the base and the full extent of the mapping `laid` made, which no reference reaches.
        let _ = unsafe { LinuxPlatform.unmap(self.base, self.len) };
    }
}

/// What [`Check::over`] could not lay, with the error number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unlaid {
    /// The process's table of mappings did not open.
    Mappings(i32),
    /// The list's file was not made, mapped or given its first line.
    List(i32),
}

/// A held start's check of its ranges and its list of those it let in.
pub(crate) struct Check {
    directory: HeldMemory,
    table: File,
    list: List,
}

impl Check {
    /// Opens the process's table of mappings, which every check reads through this one descriptor
    /// from the table's start, so the read of the table needs no later open. The lookup of a
    /// mapping's entry opens it below the directory's descriptor at each check, and a refused open
    /// refuses the range.
    /// It then lays the list in `directory`, ahead of every range, and writes the list's first
    /// line: that it speaks for a held start, with the process and the directory.
    pub(crate) fn over(directory: &HeldMemory) -> Result<Self, Unlaid> {
        let code = |error: std::io::Error| error.raw_os_error().unwrap_or(libc::EIO);
        let table = File::open(MAPPINGS).map_err(|error| Unlaid::Mappings(code(error)))?;
        Self::reading(directory, table)
    }

    /// [`over`](Self::over) with the opened table given: the process's own, or a file of a case's
    /// making.
    pub(crate) fn reading(directory: &HeldMemory, table: File) -> Result<Self, Unlaid> {
        let mut list = List::laid(directory).map_err(Unlaid::List)?;
        let (process, at) = (std::process::id(), directory.path().display());
        let head = format!("held start {process} {at}\n");
        list.append(&head).map_err(Unlaid::List)?;
        Ok(Self {
            directory: directory.clone(),
            table,
            list,
        })
    }

    /// The list's lines for `va..va + len`, one for each mapping that holds a part of it: the part,
    /// its offset in its file and the file's name below the directory.
    ///
    /// # Errors
    ///
    /// The [`Reading`] of the first byte of the range that no shared mapping of a file the directory
    /// names holds, or of the read that failed.
    pub(crate) fn placed(&mut self, va: usize, len: usize) -> Result<String, Reading> {
        let unread = |error: std::io::Error| {
            let code = error.raw_os_error().unwrap_or(libc::EIO);
            Reading::Unread(code)
        };
        let end = va.checked_add(len).filter(|end| *end > va);
        let end = end.ok_or(Reading::Unmapped(va))?;
        (&self.table).rewind().map_err(unread)?;
        let bounded = (&self.table).take(TABLE as u64 + 1);
        let mut table = BufReader::with_capacity(1 << 16, bounded);
        let (mut at, mut read) = (va, 0usize);
        let (mut lines, mut line) = (String::new(), Vec::new());
        while at < end {
            line.clear();
            let took = table.read_until(b'\n', &mut line).map_err(unread)?;
            read += took;
            if read > TABLE {
                return Err(Reading::Long);
            }
            if took == 0 {
                return Err(Reading::Unmapped(at));
            }
            let mapping = parsed(&line).ok_or(Reading::Unread(libc::EBADMSG))?;
            if mapping.end <= at {
                continue;
            }
            if mapping.start > at {
                return Err(Reading::Unmapped(at));
            }
            let name = self.named(&mapping)?;
            let part = mapping.end.min(end);
            let offset = mapping.offset + (at - mapping.start) as u64;
            let _ = writeln!(lines, "{at:x}-{part:x} {offset:x} {name}");
            at = part;
        }
        Ok(lines)
    }

    /// The name below the directory of the file that `mapping` maps shared: the last component of
    /// the path the kernel prints, behind the component ahead of it where that names a range.
    fn named(&self, mapping: &Mapping<'_>) -> Result<String, Reading> {
        let (device, inode) = (mapping.device, mapping.inode);
        if inode == 0 {
            return Err(Reading::Anonymous);
        }
        if !mapping.shared {
            return Err(Reading::Private { device, inode });
        }
        let mut parts = mapping.path.rsplit(|byte| *byte == b'/');
        let name = parts.next().unwrap_or_default();
        let range = parts.next().filter(|part| HeldMemory::range_named(part));
        let file = (libc::makedev(device.major(), device.minor()), inode);
        let (entry, below) = (OsStr::from_bytes(name), range.map(OsStr::from_bytes));
        let stands = self.directory.names(below, entry, file);
        let text = |part: &[u8]| std::str::from_utf8(part).ok().map(str::to_owned);
        match (stands, text(name), range.map(text)) {
            (Ok(true), Some(name), None) => Ok(name),
            (Ok(true), Some(name), Some(Some(range))) => Ok(format!("{range}/{name}")),
            _ => Err(Reading::Unnamed { device, inode }),
        }
    }

    /// Writes a range's `lines` into the list, whole, ahead of the answer that lets the range in.
    pub(crate) fn list(&mut self, lines: &str) -> Result<(), Reading> {
        self.list.append(lines).map_err(Reading::Unlisted)
    }
}
