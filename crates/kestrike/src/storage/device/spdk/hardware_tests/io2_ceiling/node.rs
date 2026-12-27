//! The volume and its kernel node.
//!
//! - PROBED-NODE: the node a run hands `fio-run` is, at the check, a block device of the number and the serial that the kernel shows for the volume the cell's probe read. `fio-run` opens the name again, so the check prevents no write to a node put there behind it.

use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

use super::super::cell::binding::Host;
use super::super::cell::measure::{node_serial, shown_attribute};
use super::super::cell::record::Binding;
use super::cell_form;

/// Refuses each step of the cell's probe that reads a binding on record: a characterization runs on the kernel's node and returns no device.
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

/// A node's device number, and whether it is a block device.
type Node = (u64, bool);

/// The attributes of the node at `path` by one open that follows no link at the name. The open asks for no wait, and it can still wait on the device, which no clock ends. No byte of the node is read, and the descriptor closes ahead of the return. A mount of the device or another process's exclusive open is not looked for here: `fio-run` refuses it.
pub(super) fn node_opened(path: &Path) -> Option<Node> {
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let mut options = std::fs::OpenOptions::new();
    let opened = options.read(true).custom_flags(flags).open(path);
    let meta = opened.ok()?.metadata().ok()?;
    Some((meta.rdev(), meta.file_type().is_block_device()))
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
    let named = shown_attribute(sys, &sys.join("block").join(namespace).join("dev"));
    let shown = cell_form::serial_shown(sys, &node_serial(sys, rdev));
    match block && named.as_deref() == Some(number.as_str()) && shown.as_deref() == Some(serial) {
        true => Ok(rdev),
        false => Err(refused()),
    }
}
