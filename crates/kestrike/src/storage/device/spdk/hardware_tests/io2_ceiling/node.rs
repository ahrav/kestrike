//! The volume and its kernel node.
//!
//! - PROBED-NODE: the node at the device's name is, at the check, a block device of the number and the serial that the kernel shows for the volume the probe read. The name can lead to another node behind the check, so no writer is handed it: `own_node.rs` makes the one that `fio-run` opens.
//! - HELD-NUMBER: an admitted run holds that node open until it ends, and the kernel gives the number of a device that is held open to no other device. So a number that equals the held one behind the admission is the probed volume's, in the receipt as at the name.

use std::ffi::OsStr;
use std::fs::File;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

use super::super::cell::binding::Host;
use super::super::cell::measure::node_serial;
use super::super::cell::record::Binding;
use super::cell_form;
use super::pinned::{pinned_opened, regular_opened};

/// Refuses each step of the probe that reads a binding on record: a characterization runs on the kernel's node and returns no device.
fn unbound(step: Binding) -> Result<(), String> {
    match step {
        Binding::Bind => Ok(()),
        Binding::Reuse | Binding::RemoveThenBind | Binding::Refuse => Err(
            "KESTRIKE_CELL_DEVICE: the state directory records a binding of the volume, and this entry runs on the kernel node of a volume with none on record"
                .to_owned(),
        ),
    }
}

/// The volume by the probe's step and its size: no binding on record, and room for the span of `bytes` with the cell's margin of one block behind it.
pub(super) fn volume_admitted((step, size): (Binding, u64), bytes: u64) -> Result<(), String> {
    unbound(step)?;
    cell_form::fitted(bytes, size)
}

/// Holds the volume that the probe read to `named`, the serial that the caller names in `KESTRIKE_CELL_ADMITTED_SERIAL`.
pub(super) fn serial_admitted(named: &OsStr, serial: &str) -> Result<(), String> {
    match named == serial {
        true => Ok(()),
        false => Err(format!(
            "KESTRIKE_CELL_DEVICE: the volume's serial reads {serial:?}, and KESTRIKE_CELL_ADMITTED_SERIAL names another"
        )),
    }
}

/// The refusal of a caller that names no serial: nothing else ties the node to the volume that is meant.
pub(super) const UNNAMED: &str = "KESTRIKE_CELL_ADMITTED_SERIAL: this entry writes the volume, so it takes none whose serial the caller does not name";

/// A node's device number, and whether it is a block device.
type Node = (u64, bool);

/// The attributes of the entry at `path` itself, through one descriptor that opens nothing for data (`O_PATH`), so no open of a device's driver runs and none is waited on. The crate is built for gnu targets alone: on musl the standard library takes `O_PATH` out of the flags. A link at the name is read as the link, which is no block device. A policy that refuses an open for data is not looked for here: the admission's own open, [`node_kept`], refuses it. Nor are a mount of the device and another process's exclusive open: `fio-run` refuses each, behind the run's mark.
pub(super) fn node_opened(path: &Path) -> Option<Node> {
    let flags = libc::O_PATH | libc::O_NOFOLLOW;
    let mut options = std::fs::OpenOptions::new();
    let opened = options.read(true).custom_flags(flags).open(path);
    let meta = opened.ok()?.metadata().ok()?;
    Some((meta.rdev(), meta.file_type().is_block_device()))
}

/// The entry at `path`, open for reading, with its number and its type. It is pinned with no link followed at the name, `admits` is asked of the pin's number and type, and the pin is what is then opened: an entry that `admits` refuses is not opened for data, and one that takes the name behind the pin is not the one that is opened. The open takes no exclusive claim of the device, since `fio-run` takes one.
pub(super) fn node_kept(path: &Path, admits: &dyn Fn(Node) -> bool) -> Option<(File, Node)> {
    let node = |file: &File| -> Option<Node> {
        let meta = file.metadata().ok()?;
        Some((meta.rdev(), meta.file_type().is_block_device()))
    };
    let admitted = |pin: &File| node(pin).is_some_and(admits);
    let file = pinned_opened(path, libc::O_NOFOLLOW, admitted)?;
    let node = node(&file)?;
    Some((file, node))
}

/// The attribute at `path` below the sysfs root `sys`, less one final line feed and the spaces that then end it: a regular file of at most 4,096 bytes in UTF-8 on the mount of `sys`, with no link followed at the name, opened by [`regular_opened`] once its mount is compared. `sys` is a directory, and its mount is of sysfs where `sys` is that mount's root. `None` where a check or a read fails.
///
/// Both records of the checks start zeroed, so a call that returns 0 and wrote nothing fails its check. The root stays open to the return, so the ID of its mount passes to no other mount ahead of the comparison.
pub(super) fn serial_shown(sys: &Path, path: &Path) -> Option<String> {
    use std::fs::File;
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    /// `mount` returns the mount ID of `file` and whether `file` is the root of that mount.
    fn mount(file: &File) -> Option<(u64, bool)> {
        let mut found = std::mem::MaybeUninit::<libc::statx>::zeroed();
        let flags = libc::AT_EMPTY_PATH | libc::AT_NO_AUTOMOUNT;
        let (fd, mask) = (file.as_raw_fd(), libc::STATX_MNT_ID);
        // SAFETY: the path is an empty string that ends in NUL, and `found` is writable for one `statx` record.
        let result = unsafe { libc::statx(fd, c"".as_ptr(), flags, mask, found.as_mut_ptr()) };
        if result != 0 {
            return None;
        }
        // SAFETY: the record was zeroed, and all-zero bytes are a valid `statx` record.
        let found = unsafe { found.assume_init() };
        let root = libc::STATX_ATTR_MOUNT_ROOT as u64;
        let known = found.stx_mask & mask != 0 && found.stx_attributes_mask & root != 0;
        known.then_some((found.stx_mnt_id, found.stx_attributes & root != 0))
    }
    fn on_sysfs(file: &File) -> bool {
        let mut found = std::mem::MaybeUninit::<libc::statfs>::zeroed();
        // SAFETY: `found` is writable for one `statfs` record.
        if unsafe { libc::fstatfs(file.as_raw_fd(), found.as_mut_ptr()) } != 0 {
            return false;
        }
        // SAFETY: the record was zeroed, and all-zero bytes are a valid `statfs` record.
        let found = unsafe { found.assume_init() };
        found.f_type == libc::SYSFS_MAGIC
    }
    const LIMIT: u64 = 4096;
    let mut options = std::fs::OpenOptions::new();
    let root = options.read(true).custom_flags(libc::O_DIRECTORY);
    let root = root.open(sys).ok()?;
    let (base, mounted) = mount(&root)?;
    if mounted && !on_sysfs(&root) {
        return None;
    }
    let on_base = |pin: &File| mount(pin).is_some_and(|(id, _)| id == base);
    let file = regular_opened(path, libc::O_NOFOLLOW, on_base)?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    let mut field = String::from_utf8(bytes).ok()?;
    if field.ends_with('\n') {
        field.pop();
    }
    field.truncate(field.trim_end_matches(' ').len());
    Some(field)
}

/// The host's class: the machine's product name as the kernel shows it below the sysfs root `sys`, which is the instance type on the provider's hosts. `None` where it shows none that [`serial_shown`] reads.
pub(super) fn host_class(sys: &Path) -> Option<String> {
    serial_shown(sys, &sys.join("devices/virtual/dmi/id/product_name"))
}

/// The device number of the node `namespace` in the host's device directory, where [PROBED-NODE](self) holds: `open`'s one read of the node gives the number, and the kernel shows that number under the volume's name and `serial` under that number. The serial is compared whole but for one final line feed and the spaces ahead of it.
pub(super) fn node_of(
    host: &Host,
    (serial, namespace): (&str, &str),
    open: &dyn Fn(&Path) -> Option<Node>,
) -> Result<u64, String> {
    let refused = || {
        "KESTRIKE_CELL_DEVICE: the node at the device's name is no block device of the volume the probe read"
            .to_owned()
    };
    let (rdev, block) = open(&host.dev().join(namespace)).ok_or_else(refused)?;
    let sys = host.sys();
    let number = format!("{}:{}", libc::major(rdev), libc::minor(rdev));
    let named = serial_shown(sys, &sys.join("block").join(namespace).join("dev"));
    let shown = serial_shown(sys, &node_serial(sys, rdev));
    match block
        && named.as_deref().map(str::trim) == Some(number.as_str())
        && shown.as_deref() == Some(serial)
    {
        true => Ok(rdev),
        false => Err(refused()),
    }
}

/// The volume's node as the admission left it, open until this value is dropped, as [HELD-NUMBER](self) asks.
pub(super) struct Held {
    /// The serial that the kernel shows under [`rdev`](Self::rdev), read behind the open.
    pub(super) serial: String,
    /// The device number of the open node.
    pub(super) rdev: u64,
    _open: Option<(File, Node)>,
}

/// What opens the entry at a path behind a check of its number and its type, as [`node_kept`] does.
type Kept<'k> = &'k dyn Fn(&Path, &dyn Fn(Node) -> bool) -> Option<(File, Node)>;

/// The node `namespace` in the host's device directory, held open where it is the probed volume's. [`node_of`]'s three comparisons are made of the pin that `open` takes, ahead of its open for data, and once more of the open node. The number can pass to another volume between the two, and to none behind the second.
///
/// # Errors
///
/// The refusal of [`node_of`], where a comparison fails at either, and where `open` gives no node.
pub(super) fn node_held(
    host: &Host,
    (serial, namespace): (&str, &str),
    open: Kept<'_>,
) -> Result<Held, String> {
    let compared = |node: Option<Node>| node_of(host, (serial, namespace), &|_| node);
    let admits = |node| compared(Some(node)).is_ok();
    let opened = open(&host.dev().join(namespace), &admits);
    let rdev = compared(opened.as_ref().map(|&(_, node)| node))?;
    Ok(Held {
        serial: serial.to_owned(),
        rdev,
        _open: opened,
    })
}
