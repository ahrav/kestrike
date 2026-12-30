//! The count of a namespace's open files, judged by the kernel at the
//! binder's last open before the controller leaves its kernel driver.
//!
//! The kernel counts the open files of a block device, with those of its
//! partitions, on the whole device. No interface returns the count for an
//! NVMe namespace, but every open acts on it: an open that finds the count
//! at 0, and no other, sets the device's soft block size to the size its
//! geometry gives ([`first_open_size`]). A fork, an `unshare`, a `dup`, a
//! ring's registration, a descriptor sent over a socket and a mapping each
//! add a reference to an open file and open nothing, so none of them moves
//! the count, and the count falls only when the last reference to an open
//! file is gone.
//!
//! [`recount`] therefore sets another size, the canary, through the
//! binder's exclusive claim, closes the claim and opens it again. While
//! nothing else sets the size between that close and that open, neither an
//! open afresh nor another process's set, the size the new claim reads
//! tells what the kernel found at that open: the first
//! open's size where the count stood at 0, the canary where an open file
//! of the device or of a partition stood, whichever tables, rings, sockets
//! and mappings held its references.
//!
//! Invariant owned by this module: [`recount`] returns a claim only when
//! the open that returned it read the first open's size. But for an open
//! afresh between the close and that open, or a set of that size by
//! another process there, that open found no open file of the device and
//! none of its partitions. But for such a set, an open file that exists
//! from the canary's set to that open is counted.
//! A process that opens the device afresh between the
//! close and that open resets the size itself and is not counted, and the
//! two character nodes of the namespace are no open files of the block
//! device: the check's walk stays their guard.

use std::fs::{File, Metadata};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;

use super::host::Kernel;
use super::identity::IdentityError;

/// A block device request `_IOC(direction, 0x12, number, size)`, in the
/// encoding x86-64 and aarch64 share.
const fn block_request(direction: u32, number: u32, size: u32) -> libc::Ioctl {
    ((direction << 30) | (size << 16) | (0x12 << 8) | number) as libc::Ioctl
}
/// `BLKSSZGET`: the logical block size, an `int`.
const LOGICAL_SIZE: libc::Ioctl = block_request(0, 104, 0);
/// `BLKBSZGET`: the soft block size, which the kernel writes as an `int`.
const SOFT_SIZE: libc::Ioctl = block_request(2, 112, 8);
/// `BLKBSZSET`: sets the soft block size, which the kernel reads as an
/// `int`.
const SET_SOFT_SIZE: libc::Ioctl = block_request(1, 113, 8);
/// `BLKGETSIZE64`: the device's size in bytes, a `u64`.
const BYTES: libc::Ioctl = block_request(2, 114, 8);

/// Makes the request `request` on `device`, which reads or writes one
/// `T` at `value`.
fn request<T>(device: &File, request: libc::Ioctl, value: &mut T) -> io::Result<()> {
    // SAFETY: `device` is an open descriptor, and each request of this
    // module reads or writes at most `size_of::<T>()` bytes at `value`,
    // which the borrow keeps valid and exclusive for the call.
    let answer = unsafe { libc::ioctl(device.as_raw_fd(), request, std::ptr::from_mut(value)) };
    if answer == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The logical block size and the size in bytes of the block device
/// `device` is open on.
///
/// # Errors
///
/// The request's error, or `InvalidData` for a negative block size.
pub(super) fn geometry(device: &File) -> io::Result<(u32, u64)> {
    let (mut logical, mut bytes) = (0 as libc::c_int, 0u64);
    request(device, LOGICAL_SIZE, &mut logical)?;
    request(device, BYTES, &mut bytes)?;
    let logical = u32::try_from(logical).map_err(|_| io::ErrorKind::InvalidData)?;
    Ok((logical, bytes))
}

/// The soft block size of the block device `device` is open on.
///
/// # Errors
///
/// The request's error, or `InvalidData` for a negative size.
pub(super) fn soft_size(device: &File) -> io::Result<u32> {
    let mut size: libc::c_int = 0;
    request(device, SOFT_SIZE, &mut size)?;
    u32::try_from(size).map_err(|_| io::ErrorKind::InvalidData.into())
}

/// Sets the soft block size of the block device `device` claims.
///
/// # Errors
///
/// The request's error: `EACCES` without `CAP_SYS_ADMIN`, `EINVAL` for a
/// size the device does not take, `EBUSY` for a descriptor without the
/// claim while another holder claims the device.
pub(super) fn set_soft_size(device: &File, size: u32) -> io::Result<()> {
    let mut size = libc::c_int::try_from(size).map_err(|_| io::ErrorKind::InvalidInput)?;
    request(device, SET_SOFT_SIZE, &mut size)
}

/// The host's page size in bytes.
pub(super) fn page_size() -> io::Result<u32> {
    // SAFETY: `sysconf` reads a constant of the running system.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    u32::try_from(page).map_err(|_| io::ErrorKind::Unsupported.into())
}

/// The soft block size the kernel sets at the first open of a block device
/// of `bytes` bytes and `logical`-byte logical blocks on `page`-byte
/// pages: the logical block size, doubled while it is below the page size
/// and the device holds an even count of blocks of it. `logical` is a
/// power of two.
pub(super) fn first_open_size(logical: u32, bytes: u64, page: u32) -> u32 {
    let mut size = logical;
    while size < page && bytes & u64::from(size) == 0 {
        size <<= 1;
    }
    size
}

/// Whether `opened` is the device `claim` is open on: a block device of
/// the claim's device number, or, for a claim on any other file, that file.
fn same_device(claim: &Metadata, opened: &Metadata) -> bool {
    if claim.file_type().is_block_device() {
        opened.file_type().is_block_device() && opened.rdev() == claim.rdev()
    } else {
        (opened.dev(), opened.ino()) == (claim.dev(), claim.ino())
    }
}

/// Counts the open files of `namespace`, whose node is `node` and whose
/// exclusive claim `claim` the check took, and returns the claim the move
/// holds: a second exclusive open that read the first open's size, which
/// found no open file unless a file was opened afresh, or another process
/// set that size, between the two claims.
///
/// The steps, each one call of `kernel` but the two identity reads: the
/// geometry and the size as found, through `claim`; the canary set through
/// `claim`; a control open beside `claim`, which must read the canary, so
/// a kernel that set the size at any other open than a first one is never
/// taken for an unused device; `claim` closed; the second claim, which
/// must be the same device and read the first open's size; and a sync of
/// the device through it, so every page the kernel accepted before it is
/// written while the device has its size.
///
/// A refusal behind the canary's set that still holds a descriptor of the
/// device sets the size as found again through it. Where it holds none
/// (the second claim is refused, or is another file) or that request
/// fails, the canary stays until the next open that finds no open file.
///
/// The count can cost a holder it finds a store: each set that changes the
/// size writes the device's dirty pages back and then drops its page
/// cache, and a store that holder makes through a shared mapping between
/// the two is lost with no error ([`Kernel::set_block_size`]).
///
/// # Errors
///
/// `OpenFile` when the second claim reads the canary: an open file of the
/// device or of a partition stood at that open. `InUse` when the second
/// claim is refused. `Substituted` when the control open or the second
/// claim is another device than `claim`'s. `Unverifiable("blocksize")`
/// when the geometry or a size cannot be read, the logical block size is
/// no power of two, or the second claim reads neither the canary nor the
/// first open's size; `Unverifiable("canary")` when the kernel refuses the
/// canary, as it does without `CAP_SYS_ADMIN`, with nothing set;
/// `Unverifiable("control")` when the control open fails or reads another
/// size than the canary; `Unverifiable("devices")` when a descriptor's
/// identity cannot be read; `Unverifiable("sync")` when the sync fails.
pub(super) fn recount<K: Kernel>(
    kernel: &K,
    node: &Path,
    namespace: &str,
    claim: File,
) -> Result<(File, (u32, u64)), IdentityError> {
    let unverifiable = |what| move |_: io::Error| IdentityError::Unverifiable(what);
    let found = claim.metadata().map_err(unverifiable("devices"))?;
    let (logical, bytes) = kernel
        .device_geometry(&claim)
        .map_err(unverifiable("blocksize"))?;
    let as_found = kernel
        .block_size(&claim)
        .map_err(unverifiable("blocksize"))?;
    let page = page_size().map_err(unverifiable("blocksize"))?;
    // Twice the logical block size is valid wherever the logical block
    // size is, up to the kernel's greatest block size, which the kernel
    // judges at the set.
    let canary = match logical.checked_mul(2) {
        Some(twice) if logical.is_power_of_two() => twice,
        _ => return Err(IdentityError::Unverifiable("blocksize")),
    };
    let first = first_open_size(logical, bytes, page);
    let canary = if first > logical { logical } else { canary };
    kernel
        .set_block_size(&claim, canary)
        .map_err(unverifiable("canary"))?;
    // The refusal stands whatever the request answers: a failed one leaves
    // the canary, which the next first open replaces.
    let restored = |device: &File, refusal| {
        let _ = kernel.set_block_size(device, as_found);
        refusal
    };
    let control = || {
        let control = kernel
            .open_device(node, false)
            .map_err(unverifiable("control"))?;
        let opened = control.metadata().map_err(unverifiable("devices"))?;
        if !same_device(&found, &opened) {
            return Err(IdentityError::Substituted(namespace.to_owned()));
        }
        match kernel.block_size(&control) {
            Ok(size) if size == canary => Ok(()),
            _ => Err(IdentityError::Unverifiable("control")),
        }
    };
    if let Err(refusal) = control() {
        return Err(restored(&claim, refusal));
    }
    // The second claim's open is the count: it must find no open file of
    // the binder's own.
    drop(claim);
    let claim = kernel
        .open_device(node, true)
        .map_err(|_| IdentityError::InUse(namespace.to_owned()))?;
    let opened = claim.metadata().map_err(unverifiable("devices"))?;
    if !same_device(&found, &opened) {
        return Err(IdentityError::Substituted(namespace.to_owned()));
    }
    match kernel.block_size(&claim) {
        Ok(size) if size == first => {}
        Ok(size) if size == canary => {
            return Err(restored(
                &claim,
                IdentityError::OpenFile(namespace.to_owned()),
            ));
        }
        _ => return Err(restored(&claim, IdentityError::Unverifiable("blocksize"))),
    }
    kernel.sync_device(&claim).map_err(unverifiable("sync"))?;
    Ok((claim, (logical, bytes)))
}

#[cfg(test)]
#[path = "count_tests.rs"]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod tests;
