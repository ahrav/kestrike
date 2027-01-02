//! The changes of a fixture host between two calls of the binder: a PCI function leaves its address, a
//! function shows a stated mark, and the host runs another boot. Each is one act on a [`Fixture`]'s tree,
//! so the cases of a changed attachment and the replay of the binder model's `reboot` and `depart` build the
//! same host.
//!
//! A function that leaves takes what the kernel removes with it: its directory, its entry in its IOMMU
//! group and, on `vfio-pci`, its VFIO group device; a controller's class and block entries and its nodes; an
//! interface's class entry and its line of the device listing. The address is then empty, and
//! [`Fixture::controller`] or [`Fixture::netdev`] lays the device that takes it as a new function.

use std::fs;

use super::binder::VFIO;
use super::fixture::{Fixture, group_of, net_dev_line};
use super::host::INSTANCE_MARK;

/// What a function that leaves carries beside its own directory.
#[derive(Clone, Copy)]
pub(super) enum Carried<'a> {
    /// The NVMe controller of this class name, with its one namespace.
    Controller(&'a str),
    /// The network device of this name.
    Interface(&'a str),
}

/// Removes the function at `bdf` with what it carries. If `vfio-pci` drives the function, its VFIO group
/// device goes as well.
pub(super) fn leave(fixture: &Fixture, bdf: &str, carried: Carried<'_>) {
    let host = &fixture.host;
    let on_vfio = host.driver(bdf).as_deref() == Some(VFIO);
    let group = group_of(bdf);
    fs::remove_dir_all(host.pci(bdf)).unwrap();
    fs::remove_file(
        host.sys
            .join(format!("kernel/iommu_groups/{group}/devices/{bdf}")),
    )
    .unwrap();
    match carried {
        Carried::Controller(name) => {
            fs::remove_dir_all(host.sys.join("class/nvme").join(name)).unwrap();
            fs::remove_dir_all(host.sys.join("block").join(format!("{name}n1"))).unwrap();
            fs::remove_dir_all(host.sys.join("class/block").join(format!("{name}n1"))).unwrap();
            fs::remove_file(host.dev.join(format!("{name}n1"))).unwrap();
            fs::remove_file(host.dev.join(name)).unwrap();
        }
        Carried::Interface(name) => {
            fs::remove_dir_all(host.sys.join("class/net").join(name)).unwrap();
            let listing = host.proc.join("thread-self/net/dev");
            let listed = fs::read_to_string(&listing).unwrap();
            fs::write(listing, listed.replace(&net_dev_line(name), "")).unwrap();
        }
    }
    if on_vfio {
        let name = format!("noiommu-{group}");
        fs::remove_file(host.dev.join("vfio").join(&name)).unwrap();
        fs::remove_dir_all(host.sys.join("class/vfio").join(name)).unwrap();
    }
}

/// States `mark` as the mark of the function at `bdf`. A function with no stated mark shows its
/// directory's inode, which a file system can give to the next directory made at the address.
pub(super) fn mark(fixture: &Fixture, bdf: &str, mark: u64) {
    let file = fixture.host.pci(bdf).join(INSTANCE_MARK);
    fs::write(file, format!("{mark}\n")).unwrap();
}

/// Names `boot` as the boot the host runs.
pub(super) fn boot(fixture: &Fixture, boot: &str) {
    fixture.file("proc/sys/kernel/random/boot_id", &format!("{boot}\n"));
}
