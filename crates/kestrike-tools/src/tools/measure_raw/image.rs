//! `Image` holds a copy of the tools binary in an anonymous memory file, and `Taken` holds a
//! copy of bytes the command read. The seals `F_SEAL_WRITE`, `F_SEAL_GROW`, `F_SEAL_SHRINK` and
//! `F_SEAL_SEAL` fix each copy's bytes for every descriptor.

use std::ffi::CStr;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;

use crate::measure::input;

pub(super) const IMAGE_MAX_BYTES: u64 = 1 << 30;
const COMPARED_BYTES: usize = 1 << 16;
const SEALS: libc::c_int =
    libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;

/// Each raw call supplies six `Word` arguments because musl's `syscall` reads all six.
type Word = libc::c_long;

pub(super) struct Image {
    sealed: File,
    sha256: String,
}

/// A child inherits the descriptor of `sealed` at the same number, so `path` names the copy in
/// each process of a step.
pub(super) struct Taken {
    bytes: Vec<u8>,
    sealed: File,
}

fn created(name: &CStr, flags: libc::c_uint) -> io::Result<File> {
    let unused: Word = 0;
    // SAFETY: `memfd_create` dereferences only the pointer to the NUL-terminated `name`.
    let made = unsafe {
        libc::syscall(
            libc::SYS_memfd_create,
            name.as_ptr() as Word,
            flags as Word,
            unused,
            unused,
            unused,
            unused,
        )
    };
    let descriptor = RawFd::try_from(made)
        .ok()
        .filter(|descriptor| *descriptor >= 0)
        .ok_or_else(io::Error::last_os_error)?;
    // SAFETY: `descriptor` is the open descriptor `memfd_create` returned, and the file alone
    // owns it.
    Ok(File::from(unsafe { OwnedFd::from_raw_fd(descriptor) }))
}

/// A kernel older than `MFD_EXEC` refuses the flag with `EINVAL` and gives every memory file the
/// execute right, so `memory_file` then asks once more with the two other flags.
fn memory_file() -> io::Result<File> {
    let flags = libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING;
    match created(c"raw-tools", flags | libc::MFD_EXEC) {
        Err(error) if error.raw_os_error() == Some(libc::EINVAL) => created(c"raw-tools", flags),
        made => made,
    }
}

/// A kernel older than `MFD_NOEXEC_SEAL` refuses the flag with `EINVAL`, so `inherited_file`
/// retries with `MFD_ALLOW_SEALING` alone.
fn inherited_file() -> io::Result<File> {
    let flags = libc::MFD_ALLOW_SEALING;
    match created(c"raw-read", flags | libc::MFD_NOEXEC_SEAL) {
        Err(error) if error.raw_os_error() == Some(libc::EINVAL) => created(c"raw-read", flags),
        made => made,
    }
}

/// `Poured` writes each block it reads from `source` to `copy` and counts the bytes read.
struct Poured<'c, R> {
    source: R,
    copy: &'c File,
    count: u64,
}

impl<R: Read> Read for Poured<'_, R> {
    fn read(&mut self, block: &mut [u8]) -> io::Result<usize> {
        let count = self.source.read(block)?;
        self.copy
            .write_all(block.get(..count).unwrap_or_default())?;
        self.count = self.count.saturating_add(count as u64);
        Ok(count)
    }
}

/// Each `fcntl` call passes a third argument of the width of `unsigned long`, which musl's
/// wrapper reads from its variable arguments for every command.
fn sealed(image: &File) -> io::Result<()> {
    let (added, unused) = (
        libc::c_ulong::from(SEALS.cast_unsigned()),
        0 as libc::c_ulong,
    );
    // SAFETY: `image` keeps its descriptor valid throughout both `fcntl` calls.
    let seals = unsafe {
        match libc::fcntl(image.as_raw_fd(), libc::F_ADD_SEALS, added) {
            0 => libc::fcntl(image.as_raw_fd(), libc::F_GET_SEALS, unused),
            refused => refused,
        }
    };
    match seals {
        seals if seals < 0 => Err(io::Error::last_os_error()),
        seals if seals & SEALS == SEALS => Ok(()),
        _ => Err(io::ErrorKind::PermissionDenied.into()),
    }
}

/// Callers must seal `copy` first: the seals keep its bytes stable across the reads of `holds`.
fn holds(copy: &File, bytes: &[u8]) -> io::Result<bool> {
    let mut chunk = vec![0_u8; COMPARED_BYTES];
    let (mut rest, mut offset) = (bytes, 0_u64);
    loop {
        let read = match copy.read_at(&mut chunk, offset) {
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if read == 0 {
            return Ok(rest.is_empty());
        }
        let Some((ahead, behind)) = rest.split_at_checked(read) else {
            return Ok(false);
        };
        if chunk.get(..read) != Some(ahead) {
            return Ok(false);
        }
        rest = behind;
        offset = offset.saturating_add(read as u64);
    }
}

/// The kernel checks execute permission using the caller's effective credentials, the file's
/// mode, and the mount's `noexec` flag.
fn executable(source: &File) -> io::Result<()> {
    let unused: Word = 0;
    let flags = libc::AT_EMPTY_PATH | libc::AT_EACCESS;
    // SAFETY: `source` keeps its descriptor valid throughout `faccessat2`, which reads the empty
    // NUL-terminated name literal and takes its other words by value.
    let asked = unsafe {
        libc::syscall(
            libc::SYS_faccessat2,
            Word::from(source.as_raw_fd()),
            c"".as_ptr() as Word,
            Word::from(libc::X_OK),
            Word::from(flags),
            unused,
            unused,
        )
    };
    match asked {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

impl Image {
    /// Because `path` can change between lookup and open, `Image::of` checks the opened file's
    /// type and size again.
    pub(super) fn of(path: &Path) -> Result<Image, String> {
        let named = |error: io::Error| format!("KESTRIKE_CELL_TOOLS {path:?}: {error}");
        let fits = |meta: &fs::Metadata| meta.is_file() && meta.len() <= IMAGE_MAX_BYTES;
        let other = || {
            format!(
                "KESTRIKE_CELL_TOOLS {path:?} is no regular file of at most {IMAGE_MAX_BYTES} \
                 bytes"
            )
        };
        if !fits(&fs::metadata(path).map_err(named)?) {
            return Err(other());
        }
        let source = input::open_regular(path).map_err(named)?;
        let meta = source.metadata().map_err(named)?;
        if !fits(&meta) {
            return Err(other());
        }
        if meta.mode() & 0o111 == 0 {
            return Err(format!(
                "KESTRIKE_CELL_TOOLS {path:?} is no executable file"
            ));
        }
        executable(&source).map_err(|error| {
            format!(
                "KESTRIKE_CELL_TOOLS {path:?} is no file the command's user may execute: {error}"
            )
        })?;
        let copied = memory_file().and_then(|image| Image::copied(&source, meta.len(), image));
        copied.map_err(|error| {
            format!("KESTRIKE_CELL_TOOLS {path:?}: its sealed copy is not made: {error}")
        })
    }

    /// `copied` pours `source` into `image`, a memory file with no seal, and takes the SHA-256
    /// of the bytes as it reads them from `source`: `kept` holds the sealed `image` to that
    /// digest.
    fn copied(source: impl Read, length: u64, image: File) -> io::Result<Image> {
        let mut poured = Poured {
            source: source.take(IMAGE_MAX_BYTES + 1),
            copy: &image,
            count: 0,
        };
        let read = crate::guest_binder::sha256(&mut poured)?;
        let copied = poured.count;
        if copied != length {
            return Err(io::Error::other(format!(
                "the file yields {copied} bytes where it reported {length}"
            )));
        }
        Image::kept(image, copied, &read)
    }

    /// A process of the command's user can write to `image` through the descriptor's name under
    /// `/proc` before sealing, so `kept` seals `image` before it holds the copy to `copied`
    /// bytes and to `read`, the SHA-256 of the bytes the command read from the file.
    fn kept(mut image: File, copied: u64, read: &str) -> io::Result<Image> {
        sealed(&image)?;
        if image.metadata()?.len() != copied {
            return Err(io::Error::other("the sealed copy holds another length"));
        }
        let mut magic = [0_u8; 4];
        if image.read_exact_at(&mut magic, 0).is_err() || &magic != b"\x7fELF" {
            return Err(io::Error::other(
                "the file does not start as an ELF program",
            ));
        }
        image.seek(SeekFrom::Start(0))?;
        let sha256 = crate::guest_binder::sha256(&image)?;
        if sha256 != read {
            return Err(io::Error::other(
                "the sealed copy holds other bytes than the command read",
            ));
        }
        Ok(Image {
            sealed: image,
            sha256,
        })
    }

    /// During `execve`, the kernel opens this path before closing close-on-exec descriptors, so
    /// the child starts from the sealed copy.
    pub(super) fn path(&self) -> String {
        format!("/proc/self/fd/{}", self.sealed.as_raw_fd())
    }

    pub(super) fn sha256(&self) -> &str {
        &self.sha256
    }
}

impl Taken {
    pub(super) fn of(bytes: Vec<u8>) -> io::Result<Taken> {
        let mut copy = inherited_file()?;
        copy.write_all(&bytes)?;
        Taken::kept(copy, bytes)
    }

    /// A process of the command's user can write to `copy` through the descriptor's name under
    /// `/proc` before sealing, so `kept` seals `copy` before comparing it with `bytes`.
    fn kept(copy: File, bytes: Vec<u8>) -> io::Result<Taken> {
        sealed(&copy)?;
        match holds(&copy, &bytes)? {
            true => Ok(Taken {
                bytes,
                sealed: copy,
            }),
            false => Err(io::Error::other(
                "the sealed copy holds other bytes than the command read",
            )),
        }
    }

    pub(super) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub(super) fn path(&self) -> String {
        format!("/proc/self/fd/{}", self.sealed.as_raw_fd())
    }
}

#[cfg(test)]
#[path = "image_tests.rs"]
mod tests;
