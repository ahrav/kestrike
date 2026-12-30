//! The last step of a VFIO group guard, over a fixture host tree: once the
//! group file is open and its status read, the guard is accepted only while
//! the device's `iommu_group` link still names the group the guard holds. A
//! link retargeted to another group, removed or made non-numeric during the
//! status request refuses the guard at the step `group`, with the group
//! device named `<group>` or `noiommu-<group>`. And what a host reads of
//! a function's own protection by an IOMMU from that name.

use std::cell::Cell;
use std::fs::{self, File};
use std::io;
use std::net::Ipv4Addr;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::super::fixture::{BDF, Fixture, group_of};
use super::super::host::{Census, Kernel, Started};
use super::{GroupError, VIABLE};

/// What happens to the device's `iommu_group` link while the status request runs.
#[derive(Clone, Copy, Debug)]
enum Change {
    Unchanged,
    /// The link is replaced by one that reaches the same group directory
    /// through another path.
    SameGroup,
    /// The link is replaced by one whose target names another group number.
    Retargeted,
    Removed,
    /// The link is replaced by one whose target is a non-numeric name.
    NotANumber,
}

/// A kernel that opens the group file it is given and reports the group
/// viable with no container. Its first status request, which the guard
/// makes with the group file open, applies `change` to `link` before it
/// answers.
struct ChangingKernel {
    link: PathBuf,
    change: Change,
    /// Whether a status request ran, and so applied the change.
    applied: Cell<bool>,
}

impl Kernel for ChangingKernel {
    fn write(&self, _: &Path, _: &str) -> io::Result<()> {
        unreachable!("a guard writes nothing")
    }

    fn start<'k>(&'k self, _: &str, _: &[&str]) -> io::Result<Box<dyn Started + 'k>> {
        unreachable!("a guard runs no command")
    }

    fn start_settled_listing<'k>(
        &'k self,
        _: &str,
        _: &[&str],
        _: Option<Box<Census<'k>>>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        unreachable!(
            "Kernel::start_settled_listing: a guard runs no command, so it reads no listing"
        )
    }

    fn solicit(&self, _: &str, _: Ipv4Addr) -> io::Result<()> {
        unreachable!("a guard solicits nothing")
    }

    fn settle(&self, _: Duration) {
        unreachable!("a guard waits for nothing")
    }

    fn now(&self) -> Instant {
        unreachable!("a guard reads no clock")
    }

    fn open_group(&self, path: &Path) -> io::Result<File> {
        File::options().read(true).write(true).open(path)
    }

    fn group_status(&self, _: &File) -> io::Result<u32> {
        if self.applied.replace(true) {
            return Ok(VIABLE);
        }
        // The fixture links a group by its path under `Host::sys`; this
        // reaches the same group directories from the device's directory.
        let groups = self
            .link
            .parent()
            .unwrap()
            .join("../../../../kernel/iommu_groups");
        let relink = |target: PathBuf| {
            fs::remove_file(&self.link).unwrap();
            symlink(target, &self.link).unwrap();
        };
        let held = group_of(BDF);
        match self.change {
            Change::Unchanged => {}
            Change::SameGroup => relink(groups.join(held.to_string())),
            Change::Retargeted => relink(groups.join((held + 1).to_string())),
            Change::Removed => fs::remove_file(&self.link).unwrap(),
            Change::NotANumber => relink(groups.join("abc")),
        }
        Ok(VIABLE)
    }

    fn open_device(&self, _: &Path, _: bool) -> io::Result<File> {
        unreachable!("a guard opens no block device")
    }

    fn device_geometry(&self, _: &File) -> io::Result<(u32, u64)> {
        unreachable!("a guard reads no block device")
    }

    fn block_size(&self, _: &File) -> io::Result<u32> {
        unreachable!("a guard reads no block device")
    }

    fn set_block_size(&self, _: &File, _: u32) -> io::Result<()> {
        unreachable!("a guard sets no block size")
    }

    fn sync_device(&self, _: &File) -> io::Result<()> {
        unreachable!("a guard syncs no block device")
    }
}

/// The guard's outcome for the fixture volume's controller, put on
/// `vfio-pci` with its group device named `<prefix><group>`: `Ok` when
/// accepted, otherwise the step it was refused at, or `in use` for a busy
/// group file. `change` happens during the first status request.
fn guard_after(change: Change, prefix: &str) -> Result<(), &'static str> {
    let fixture = Fixture::new(4096);
    let pci = fixture.host.pci(BDF);
    fs::remove_file(pci.join("driver")).unwrap();
    symlink(
        fixture.host.sys.join("bus/pci/drivers/vfio-pci"),
        pci.join("driver"),
    )
    .unwrap();
    assert_eq!(
        fixture.host.driver(BDF).as_deref(),
        Some("vfio-pci"),
        "the guard is taken for a device on vfio-pci"
    );
    let link = pci.join("iommu_group");
    let started = fs::read_link(&link).unwrap();
    let group = group_of(BDF);
    assert_eq!(
        fixture.host.iommu_group(BDF),
        Some(group.to_string()),
        "the device starts in its fixture group"
    );
    // A dangling link reads as one a mount covers, so the directories a
    // retargeted or non-numeric link names exist: each replaced link
    // resolves, and the guard reads the name of its target.
    for other in [(group + 1).to_string(), "abc".to_owned()] {
        fs::create_dir_all(fixture.host.sys.join("kernel/iommu_groups").join(other)).unwrap();
    }
    let name = format!("{prefix}{group}");
    fixture.file(&format!("sys/class/vfio/{name}/dev"), "1:3\n");
    symlink("/dev/null", fixture.host.dev.join("vfio").join(&name)).unwrap();
    let kernel = ChangingKernel {
        link,
        change,
        applied: Cell::new(false),
    };
    let outcome = fixture.host.guard_group(&kernel, BDF);
    assert!(
        kernel.applied.get(),
        "{change:?}: the group file was open and its status requested, which changed the link"
    );
    if let Change::SameGroup = change {
        assert_ne!(
            fs::read_link(&kernel.link).unwrap(),
            started,
            "the link was replaced"
        );
        assert_eq!(
            fs::canonicalize(&kernel.link).unwrap(),
            fs::canonicalize(&started).unwrap(),
            "the replaced link reaches the group directory the device started in"
        );
    }
    if let Change::Retargeted | Change::NotANumber = change {
        assert!(
            fs::canonicalize(&kernel.link).is_ok(),
            "{change:?}: the replaced link resolves"
        );
    }
    match outcome {
        Ok(_guard) => Ok(()),
        Err(GroupError::Unverifiable(step)) => Err(step),
        Err(GroupError::InUse) => Err("in use"),
    }
}

/// A guard is accepted when the device's `iommu_group` link, read again
/// after the status request, names the group the guard holds: the link
/// untouched, or replaced by one that reaches the same group directory
/// through another path, with the group device named `<group>` or
/// `noiommu-<group>`.
#[test]
fn a_guard_whose_device_still_names_its_group_is_accepted() {
    for prefix in ["", "noiommu-"] {
        for change in [Change::Unchanged, Change::SameGroup] {
            assert_eq!(
                guard_after(change, prefix),
                Ok(()),
                "{change:?}, group device {prefix}<group>"
            );
        }
    }
}

/// A device whose `iommu_group` link names another group, is gone or names
/// a non-numeric target once the status request returns has left the group
/// the guard holds, so the guard is refused at the step `group`, with the
/// group device named `<group>` or `noiommu-<group>`.
#[test]
fn a_guard_whose_device_left_its_group_during_the_status_request_is_refused() {
    for prefix in ["", "noiommu-"] {
        for change in [Change::Retargeted, Change::Removed, Change::NotANumber] {
            assert_eq!(
                guard_after(change, prefix),
                Err("group"),
                "{change:?}, group device {prefix}<group>: the link no longer names the group the guard holds"
            );
        }
    }
}

/// What a row's host shows of the fixture volume's controller: the driver
/// its `driver` link names, `None` for no link; whether its IOMMU class
/// lists a unit; whether the device's `iommu_group` link stands; and the
/// prefixes of the group devices sysfs names.
type Shown = (Option<&'static str>, bool, bool, &'static [&'static str]);

/// What [`Host::under_iommu`] reads of the fixture volume's controller on a
/// host that shows `driver` at its `driver` link, whose IOMMU class lists a
/// unit where `unit` says so, with the device's `iommu_group` link standing
/// where `linked` says so and a group device in sysfs for each prefix of
/// `named`.
///
/// [`Host::under_iommu`]: super::super::host::Host::under_iommu
fn protection(driver: Option<&str>, unit: bool, linked: bool, named: &[&str]) -> Option<bool> {
    let fixture = Fixture::new(4096);
    let pci = fixture.host.pci(BDF);
    fs::remove_file(pci.join("driver")).unwrap();
    if let Some(driver) = driver {
        let drivers = fixture.host.sys.join("bus/pci/drivers");
        symlink(drivers.join(driver), pci.join("driver")).unwrap();
    }
    assert_eq!(
        fixture.host.driver_link(BDF),
        Some(driver.map(str::to_owned)),
        "the premise: the function's driver link reads as the row says"
    );
    if unit {
        fs::create_dir(fixture.host.sys.join("class/iommu/dmar0")).unwrap();
    }
    let group = group_of(BDF);
    for prefix in named {
        fixture.file(&format!("sys/class/vfio/{prefix}{group}/dev"), "1:3\n");
    }
    if !linked {
        fs::remove_file(pci.join("iommu_group")).unwrap();
    }
    fixture.host.under_iommu(BDF)
}

/// A function reads as under an IOMMU by its own driver and its own group
/// alone: where it stands on `vfio-pci`, the kernel's IOMMU class lists a
/// unit and sysfs names the function's group device `<group>`. A unit that
/// stands for another device shows nothing of a function whose group
/// device is `noiommu-<group>`, which reads as under none. A group that
/// cannot be read, or whose device sysfs names in neither form or in both,
/// reads as unknown. A class that lists no unit reads as under none,
/// whatever the group device's name. A
/// function on another driver than `vfio-pci`, or on none, reads as
/// unknown beside a unit and a group device named `<group>`: another
/// member of the group can give the group that device.
///
/// The case rejects a reading by the IOMMU class alone: it takes a
/// function in a no-IOMMU group for one under an IOMMU wherever the kernel
/// lists a unit for any device, and reads an unknown group the same way.
/// The row with no unit and a group device named `<group>` rejects a
/// reading by the group device's name alone.
/// Its last two rows reject a reading by the class and the group alone,
/// which takes a function that stands on no VFIO driver for one under an
/// IOMMU.
#[test]
fn a_function_reads_as_under_an_iommu_by_its_own_group_alone() {
    let vfio = Some("vfio-pci");
    let rows: [(&str, Shown, Option<bool>); 9] = [
        (
            "a unit, and the function's group device named <group>",
            (vfio, true, true, &[""]),
            Some(true),
        ),
        (
            "a unit for another device, and the function's group device named noiommu-<group>",
            (vfio, true, true, &["noiommu-"]),
            Some(false),
        ),
        (
            "a unit, and no group device named",
            (vfio, true, true, &[]),
            None,
        ),
        (
            "a unit, and the group device named in both forms",
            (vfio, true, true, &["", "noiommu-"]),
            None,
        ),
        (
            "a unit, and no group link",
            (vfio, true, false, &[""]),
            None,
        ),
        (
            "no unit, and the function's group device named noiommu-<group>",
            (vfio, false, true, &["noiommu-"]),
            Some(false),
        ),
        (
            "no unit, and the function's group device named <group>",
            (vfio, false, true, &[""]),
            Some(false),
        ),
        (
            "a unit and a group device named <group>, and the function on another driver",
            (Some("nvme"), true, true, &[""]),
            None,
        ),
        (
            "a unit and a group device named <group>, and the function on no driver",
            (None, true, true, &[""]),
            None,
        ),
    ];
    let read = rows.map(|(row, (driver, unit, linked, named), _)| {
        (row, protection(driver, unit, linked, named))
    });
    assert_eq!(read, rows.map(|(row, _, protected)| (row, protected)));
}
