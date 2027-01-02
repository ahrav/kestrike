//! A PCI function's first memory region, read and written by 32-bit words through a mapping of the function's `resource0`, with no driver of this crate on the function.
//!
//! This is the route to a function's registers that stands open while another driver holds the function; the function's VFIO device file (`device_file.rs`) is the route that maps nothing. A kernel in lockdown, and one built to refuse a mapping of a region that a driver claimed, refuses this route, and the caller then has no word ([`Refused::Open`], [`Refused::Unmapped`]).
//!
//! - LENGTH-FIRST: ahead of each mapping the file's length is read, and a region that ends ahead of the last word asked for is refused with nothing mapped. The bytes of a mapping behind a file's end read as zeros within its last page, and a page wholly behind it faults the process.
//! - WORDS: each register is read or written once, as one little-endian 32-bit word. A 64-bit register is two words, the low one at its offset and the high one four bytes behind it, each its own read or write: no call gives or takes a 64-bit value in one access.
//! - NO-COMMAND: a read sends the function no command and opens it through neither a library nor VFIO. What the function makes of a write is the next read's to tell.

use std::fmt;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;

use crate::bind::Host;

/// Why a region gave no word and took none.
#[derive(Debug)]
pub(crate) enum Refused {
    /// The file does not open as a regular file.
    Open(io::Error),
    /// The open file shows no length.
    Unmeasured(io::Error),
    /// The file holds `holds` bytes, fewer than the `needs` that the last word asked for ends at.
    Short { holds: u64, needs: usize },
    /// The kernel refuses the mapping.
    Unmapped(io::Error),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open(error) => write!(f, "does not open: {error}"),
            Self::Unmeasured(error) => write!(f, "shows no length: {error}"),
            Self::Short { holds, needs } => {
                write!(f, "holds {holds} bytes, fewer than the {needs} asked for")
            }
            Self::Unmapped(error) => write!(f, "does not map: {error}"),
        }
    }
}

/// The words at `offsets` of the memory region file at `resource`, each read once, in the order of `offsets`, through one read-only shared mapping (LENGTH-FIRST, WORDS, NO-COMMAND). Each offset is a multiple of four.
///
/// # Errors
///
/// [`Refused`], with nothing mapped where the file does not open, shows no length or ends ahead of the last word.
pub(crate) fn read<const N: usize>(
    resource: &Path,
    offsets: [usize; N],
) -> Result<[u32; N], Refused> {
    let file = Host::regular(resource).map_err(Refused::Open)?;
    let length = ends(&offsets);
    // SAFETY: the mapping holds `length` readable bytes from a page-aligned base, and each offset is four-byte
    // aligned and ends inside it. Each volatile read takes its word once.
    mapped(&file, libc::PROT_READ, length, |base| {
        offsets
            .map(|offset| unsafe { u32::from_le(base.add(offset).cast::<u32>().read_volatile()) })
    })
}

/// Writes each `(offset, word)` of `words` to the memory region file at `resource`, once, in their order, through one shared mapping (LENGTH-FIRST, WORDS). Each offset is a multiple of four. It reads no word.
///
/// # Errors
///
/// [`Refused`], with nothing mapped and nothing written.
pub(crate) fn write(resource: &Path, words: &[(usize, u32)]) -> Result<(), Refused> {
    use std::os::unix::fs::OpenOptionsExt as _;
    // As `Host::regular` opens for a read: `O_NONBLOCK` has the open of a FIFO return at once, and the type is
    // read through the descriptor, so a replacement of the path behind the open changes nothing.
    let opened = File::options()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(resource);
    let file = opened
        .and_then(|file| match file.metadata()?.is_file() {
            true => Ok(file),
            false => Err(io::ErrorKind::InvalidInput.into()),
        })
        .map_err(Refused::Open)?;
    let offsets: Vec<usize> = words.iter().map(|(offset, _)| *offset).collect();
    // SAFETY: the mapping holds `length` writable bytes from a page-aligned base, and each offset is four-byte
    // aligned and ends inside it. Each volatile write stores its word once.
    mapped(
        &file,
        libc::PROT_READ | libc::PROT_WRITE,
        ends(&offsets),
        |base| {
            for (offset, word) in words {
                unsafe { base.add(*offset).cast::<u32>().write_volatile(word.to_le()) };
            }
        },
    )
}

/// The length that the words at `offsets` end at.
///
/// # Panics
///
/// Where `offsets` is empty or an offset is no multiple of four: the caller's own mistake, which would map nothing or read or write across two registers.
fn ends(offsets: &[usize]) -> usize {
    assert!(
        offsets.iter().all(|offset| offset % 4 == 0),
        "each register stands at a multiple of four"
    );
    let last = offsets.iter().max().expect("a call names one word or more");
    last + 4
}

/// Runs `act` over a shared mapping of the first `length` bytes of `file` under `protection`, and unmaps it (LENGTH-FIRST).
fn mapped<T>(
    file: &File,
    protection: libc::c_int,
    length: usize,
    act: impl FnOnce(*mut u8) -> T,
) -> Result<T, Refused> {
    let holds = file.metadata().map_err(Refused::Unmeasured)?.len();
    if holds < length as u64 {
        let needs = length;
        return Err(Refused::Short { holds, needs });
    }
    // SAFETY: maps `length` bytes of the open file, shared, at an address the kernel picks, so the call replaces
    // no mapping of this process.
    let base = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            length,
            protection,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        )
    };
    if base == libc::MAP_FAILED {
        return Err(Refused::Unmapped(io::Error::last_os_error()));
    }
    let done = act(base.cast::<u8>());
    // SAFETY: unmaps the mapping made above, which nothing else refers to.
    unsafe { libc::munmap(base, length) };
    Ok(done)
}
