//! `Image` holds a copy of the tools binary in an anonymous memory file. The seals
//! `F_SEAL_WRITE`, `F_SEAL_GROW`, `F_SEAL_SHRINK` and `F_SEAL_SEAL` fix the copy's bytes for
//! every descriptor.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;

use crate::measure::input;

pub(super) const IMAGE_MAX_BYTES: u64 = 1 << 30;
const SEALS: libc::c_int =
    libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;

/// Each raw call supplies six `Word` arguments because musl's `syscall` reads all six.
type Word = libc::c_long;

pub(super) struct Image {
    sealed: File,
    sha256: String,
}

fn created(flags: libc::c_uint) -> io::Result<File> {
    let unused: Word = 0;
    // SAFETY: `memfd_create` dereferences only the pointer to the NUL-terminated name literal.
    let made = unsafe {
        libc::syscall(
            libc::SYS_memfd_create,
            c"raw-tools".as_ptr() as Word,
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
    match created(flags | libc::MFD_EXEC) {
        Err(error) if error.raw_os_error() == Some(libc::EINVAL) => created(flags),
        made => made,
    }
}

fn sealed(image: &File) -> io::Result<()> {
    // SAFETY: `image` keeps its descriptor valid throughout both `fcntl` calls.
    let seals = unsafe {
        match libc::fcntl(image.as_raw_fd(), libc::F_ADD_SEALS, SEALS) {
            0 => libc::fcntl(image.as_raw_fd(), libc::F_GET_SEALS),
            refused => refused,
        }
    };
    match seals {
        seals if seals < 0 => Err(io::Error::last_os_error()),
        seals if seals & SEALS == SEALS => Ok(()),
        _ => Err(io::ErrorKind::PermissionDenied.into()),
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
        Image::copied(&source, meta.len()).map_err(|error| {
            format!("KESTRIKE_CELL_TOOLS {path:?}: its sealed copy is not made: {error}")
        })
    }

    fn copied(source: &File, length: u64) -> io::Result<Image> {
        let mut image = memory_file()?;
        let copied = io::copy(&mut source.take(IMAGE_MAX_BYTES + 1), &mut image)?;
        if copied != length {
            return Err(io::Error::other(format!(
                "the file yields {copied} bytes where it reported {length}"
            )));
        }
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

#[cfg(test)]
#[path = "image_tests.rs"]
mod tests;
