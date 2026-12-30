//! One PCI function's device file, opened through its VFIO group: the route to a function's memory registers that maps nothing.
//!
//! A caller that must read a function's registers ahead of any driver has two routes. A mapping of the function's `resource0` reaches them, and a kernel in lockdown refuses that mapping. The function's VFIO device file reaches them by `pread` and `pwrite` at the region's offset, which lockdown leaves open, so this module takes the device file.
//!
//! - GROUP-FORMS: the group is opened and judged by the bind module's guard ([`Host::guard_group`]): the one group device sysfs names for the function, viable, with no container set, and still the function's group once it is held. The requests behind it are the classic group and container interface's: the container is set on the group, the container takes VFIO's no-IOMMU driver, and the group gives the device file by the function's address.
//! - NO-IOMMU: the container takes the no-IOMMU driver alone, which the kernel refuses for a group in an IOMMU's domain. A function with an IOMMU behind it therefore ends at [`Unopened::Refused`] with `set-iommu`, and nothing of it is read.
//! - THE KERNEL'S ACTS: the kernel acts on the function at the open of its device file and again at its close, by its own rules: at the open it clears bus mastering and tries a reset of the function. This module asks for neither and reads back neither, so a caller takes nothing as shown from an open that returned.
//! - REGION: every read and write is four bytes at an offset inside the function's first region, which the kernel reported readable and writable. That this region is memory and no port space is the controller's kind's, as an NVMe controller's registers are, and is not checked here: the kernel reports a region of either kind readable and writable. An access that would end past the region is refused ahead of the kernel. Each is one positioned access, made again only where a signal interrupted it ahead of any byte: a count other than four is refused and the access is not continued, so no register is written in two parts beneath one call.
//!
//! [`DeviceFile::close`] closes the device file, the group and the container and returns the first close that failed, since the kernel's release of the function runs at the device file's last close.

use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;

use super::pci::closed;
use crate::bind::{GroupError, Host, Kernel, vfio_request};

/// `VFIO_SET_IOMMU`, on a container.
const SET_IOMMU: libc::Ioctl = vfio_request(2);
/// `VFIO_GROUP_SET_CONTAINER`.
const GROUP_SET_CONTAINER: libc::Ioctl = vfio_request(4);
/// `VFIO_GROUP_GET_DEVICE_FD`.
const GROUP_GET_DEVICE_FD: libc::Ioctl = vfio_request(6);
/// `VFIO_DEVICE_GET_INFO`.
#[cfg(any(test, kestrike_lab))]
const DEVICE_GET_INFO: libc::Ioctl = vfio_request(7);
/// `VFIO_DEVICE_FLAGS_RESET`: the device file's information advertises reset support.
#[cfg(any(test, kestrike_lab))]
const RESET: u32 = 1 << 0;
/// `VFIO_DEVICE_GET_REGION_INFO`.
const DEVICE_GET_REGION_INFO: libc::Ioctl = vfio_request(8);
/// `VFIO_NOIOMMU_IOMMU`: the driver of a container whose groups have no IOMMU behind them.
const NOIOMMU_IOMMU: libc::c_ulong = 8;
/// `VFIO_REGION_INFO_FLAG_READ` and `VFIO_REGION_INFO_FLAG_WRITE`.
const READ_WRITE: u32 = 0b11;
/// `VFIO_PCI_BAR0_REGION_INDEX`: the function's first memory region.
const FIRST_REGION: u32 = 0;

/// `struct vfio_region_info`.
#[repr(C)]
struct RegionInfo {
    argsz: u32,
    flags: u32,
    index: u32,
    cap_offset: u32,
    size: u64,
    offset: u64,
}

/// `struct vfio_device_info`.
#[cfg(any(test, kestrike_lab))]
#[repr(C)]
#[derive(Default)]
struct DeviceInfo {
    argsz: u32,
    flags: u32,
    num_regions: u32,
    num_irqs: u32,
    cap_offset: u32,
    pad: u32,
}

/// Why a function's device file did not open.
#[derive(Debug)]
pub(crate) enum Unopened {
    /// Another holder has the group file or one of the group's devices.
    Busy,
    /// The step named did not pass. `group`, `node` and `status` are the steps of the bind module's guard, which hands on no error. `container`, `set-container`, `set-iommu`, `device` and `region` are this module's own open and requests, with the kernel's error where the kernel refused one: a `device` whose address holds a NUL byte and a `region` that is not readable and writable or ends past a `u64` carry none.
    Refused(&'static str, Option<io::Error>),
    #[cfg(any(test, kestrike_lab))]
    Exchanged,
}

impl std::fmt::Display for Unopened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => f.write_str("the group has another holder"),
            Self::Refused(step, None) => write!(f, "{step} was refused"),
            Self::Refused(step, Some(error)) => write!(f, "{step} was refused: {error}"),
            #[cfg(any(test, kestrike_lab))]
            Self::Exchanged => f.write_str(
                "the function behind the open shows another instance mark than its bind recorded",
            ),
        }
    }
}

/// A span of a file that holds a function's memory region: `size` bytes from `at`. `at + size` fits a `u64`, which [`DeviceFile::open`] holds a region to, so the place of every access inside the region does too.
#[derive(Debug)]
struct Region {
    file: File,
    at: u64,
    size: u64,
}

impl Region {
    /// The place in the file of four bytes at `offset` of the region.
    ///
    /// # Errors
    ///
    /// `InvalidInput` where the four bytes would end past the region.
    fn place(&self, offset: u64) -> io::Result<u64> {
        match offset.checked_add(4) {
            Some(end) if end <= self.size => Ok(self.at + offset),
            _ => Err(io::ErrorKind::InvalidInput.into()),
        }
    }

    fn read_u32(&self, offset: u64) -> io::Result<u32> {
        let (mut bytes, place) = ([0; 4], self.place(offset)?);
        whole(|| self.file.read_at(&mut bytes, place))?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn write_u32(&self, offset: u64, value: u32) -> io::Result<()> {
        let (bytes, place) = (value.to_le_bytes(), self.place(offset)?);
        whole(|| self.file.write_at(&bytes, place))
    }
}

/// One register's four bytes by one positioned access. `access` is made again where a signal interrupted it, which moved no byte, and behind nothing else: a count other than four is refused with `UnexpectedEof` and not continued, since an access that moved part of a register is no access of the register, and any other error stands as the access gave it.
fn whole(mut access: impl FnMut() -> io::Result<usize>) -> io::Result<()> {
    loop {
        match access() {
            Ok(4) => return Ok(()),
            Ok(_) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// The device file of one PCI function with the group and the container it was opened through, and the place of the function's first memory region in it.
#[derive(Debug)]
pub(crate) struct DeviceFile {
    region: Region,
    group: File,
    container: File,
}

impl DeviceFile {
    /// Opens the device file of the function at `bdf`, which stands on `vfio-pci` with no IOMMU behind it, through its group, and reads where its first memory region lies.
    ///
    /// `bdf` is not judged here. In the proof step 1's open of `config` judges the address ahead of this open; a caller outside the proof judges it first.
    ///
    /// # Errors
    ///
    /// [`Unopened`] at the first step that does not pass, in this order: the bind module's guard of the group (`Busy` where it reads another holder), the container's open, the container set on the group, the no-IOMMU driver set on the container, the device file, then the first region's place, which must be readable and writable and must end inside a `u64`. Every descriptor opened by then is dropped.
    pub(crate) fn open(host: &Host, kernel: &impl Kernel, bdf: &str) -> Result<Self, Unopened> {
        let group = host.guard_group(kernel, bdf).map_err(|error| match error {
            GroupError::InUse => Unopened::Busy,
            GroupError::Unverifiable(step) => Unopened::Refused(step, None),
        })?;
        let failed = |step| move |error| Unopened::Refused(step, Some(error));
        let container = (File::options().read(true).write(true))
            .open(host.dev.join("vfio/vfio"))
            .map_err(failed("container"))?;
        let held = container.as_raw_fd();
        // SAFETY: the request reads one `int`, the container's descriptor, which `held` keeps for the call, on a descriptor `group` owns.
        let set = unsafe { libc::ioctl(group.as_raw_fd(), GROUP_SET_CONTAINER, &raw const held) };
        answered(set).map_err(failed("set-container"))?;
        // SAFETY: the request takes its driver's number by value, on a descriptor `container` owns.
        let set = unsafe { libc::ioctl(container.as_raw_fd(), SET_IOMMU, NOIOMMU_IOMMU) };
        answered(set).map_err(failed("set-iommu"))?;
        let name = CString::new(bdf).map_err(|_| Unopened::Refused("device", None))?;
        // SAFETY: the request reads the NUL-terminated `name`, which lives through the call, on a descriptor `group` owns.
        let device = unsafe { libc::ioctl(group.as_raw_fd(), GROUP_GET_DEVICE_FD, name.as_ptr()) };
        answered(device).map_err(failed("device"))?;
        // SAFETY: the request returned `device` as a new descriptor, which nothing else owns.
        let device = File::from(unsafe { OwnedFd::from_raw_fd(device) });
        let mut info = RegionInfo {
            argsz: size_of::<RegionInfo>() as u32,
            flags: 0,
            index: FIRST_REGION,
            cap_offset: 0,
            size: 0,
            offset: 0,
        };
        // SAFETY: `info` is a writable `vfio_region_info` whose `argsz` names its size, for the call's duration, on a descriptor `device` owns.
        let read =
            unsafe { libc::ioctl(device.as_raw_fd(), DEVICE_GET_REGION_INFO, &raw mut info) };
        answered(read).map_err(failed("region"))?;
        if info.flags & READ_WRITE != READ_WRITE || info.offset.checked_add(info.size).is_none() {
            return Err(Unopened::Refused("region", None));
        }
        let region = Region {
            file: device,
            at: info.offset,
            size: info.size,
        };
        Ok(Self {
            region,
            group,
            container,
        })
    }

    /// The device file over the ordinary file at `path`, whose bytes stand for the function's first memory region: the file-backed device file of the unit cases. The group and the container are further handles of that file.
    ///
    /// # Errors
    ///
    /// The I/O error of opening `path`, of reading its length or of a further handle.
    #[cfg(test)]
    pub(crate) fn file_backed(path: &std::path::Path) -> io::Result<Self> {
        let file = File::options().read(true).write(true).open(path)?;
        let (group, container) = (file.try_clone()?, file.try_clone()?);
        let size = file.metadata()?.len();
        let region = Region { file, at: 0, size };
        Ok(Self {
            region,
            group,
            container,
        })
    }

    /// Reads the four bytes at `offset` of the function's first memory region, little-endian.
    ///
    /// # Errors
    ///
    /// `InvalidInput` where the bytes would end past the region, `UnexpectedEof` where the one read gave another count than four, or the read's I/O error.
    pub(crate) fn read_u32(&self, offset: u64) -> io::Result<u32> {
        self.region.read_u32(offset)
    }

    /// Writes `value`, little-endian, to the four bytes at `offset` of the function's first memory region.
    ///
    /// # Errors
    ///
    /// `InvalidInput` where the bytes would end past the region, `UnexpectedEof` where the one write took another count than four, or the write's I/O error.
    pub(crate) fn write_u32(&self, offset: u64, value: u32) -> io::Result<()> {
        self.region.write_u32(offset, value)
    }

    /// Reports whether the kernel advertises reset support in the device file's information.
    ///
    /// # Errors
    ///
    /// If `VFIO_DEVICE_GET_INFO` fails, `reset_flag` returns the kernel error.
    #[cfg(any(test, kestrike_lab))]
    pub(crate) fn reset_flag(&self) -> io::Result<bool> {
        let mut info = DeviceInfo {
            argsz: size_of::<DeviceInfo>() as u32,
            ..DeviceInfo::default()
        };
        let device = self.region.file.as_raw_fd();
        // SAFETY: `info` is a writable `vfio_device_info` whose `argsz` names its size, for the call's duration, on a descriptor the region's file owns.
        let read = unsafe { libc::ioctl(device, DEVICE_GET_INFO, &raw mut info) };
        answered(read)?;
        Ok(info.flags & RESET != 0)
    }

    /// Closes the device file, then the group, then the container, each by [`closed`].
    ///
    /// # Errors
    ///
    /// The first close that failed, with all three made.
    pub(crate) fn close(self) -> io::Result<()> {
        let closes = [self.region.file, self.group, self.container].map(closed);
        closes.into_iter().collect()
    }
}

/// The result of a request that answers a negative number for a failure, and zero or a new descriptor's number for a success.
fn answered(result: libc::c_int) -> io::Result<()> {
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
#[path = "device_file_tests.rs"]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod tests;
