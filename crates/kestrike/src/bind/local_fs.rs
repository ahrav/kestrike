//! KERNEL-LOCAL: [`local`] accepts only tmpfs, ext2/3/4, XFS, Btrfs, F2FS,
//! bcachefs and overlayfs. For the first six, `fstat` reports the owner and
//! mode of the kernel's own inode. A FUSE file system takes each entry's
//! owner and mode from the daemon that serves it, and a network file system
//! from its server.
//!
//! An overlay reports the owner and mode of the layer that backs each entry,
//! served layers included, and only an account privileged in the mount
//! namespace that holds the overlay can mount one there. A 9P2000.L mount
//! reports the `f_type` its server answers, and mounting 9P takes
//! `CAP_SYS_ADMIN` in the initial user namespace.

use std::io;
use std::os::fd::{AsRawFd, BorrowedFd};

/// A file system type as `statfs` reports it in `f_type`.
pub(crate) type Magic = libc::c_long;

pub(crate) const LOCAL: [Magic; 7] = [
    libc::TMPFS_MAGIC,
    libc::EXT4_SUPER_MAGIC,
    libc::XFS_SUPER_MAGIC,
    libc::BTRFS_SUPER_MAGIC,
    libc::F2FS_SUPER_MAGIC,
    libc::BCACHEFS_SUPER_MAGIC,
    libc::OVERLAYFS_SUPER_MAGIC,
];

/// `type_of` returns the `f_type` that `fstatfs` reports for `file`, which
/// may be an `O_PATH` descriptor.
///
/// # Errors
///
/// `type_of` propagates the OS error from `fstatfs`.
pub(crate) fn type_of(file: BorrowedFd<'_>) -> io::Result<Magic> {
    kind_and_block(file).map(|(kind, _)| kind)
}

pub(crate) fn kind_and_block(file: BorrowedFd<'_>) -> io::Result<(Magic, u64)> {
    let mut found = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: the borrow keeps `file` open through the call, and `found` is
    // writable for one `statfs` record.
    if unsafe { libc::fstatfs(file.as_raw_fd(), found.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `statfs` holds integers alone, so the zeroed record is
    // initialized whatever the call wrote.
    let found = unsafe { found.assume_init() };
    let block = u64::try_from(found.f_bsize).map_err(io::Error::other)?;
    Ok((found.f_type, block))
}

pub(crate) fn local(kind: Magic) -> bool {
    LOCAL.contains(&kind)
}
