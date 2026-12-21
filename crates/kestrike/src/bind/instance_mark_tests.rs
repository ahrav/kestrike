//! The mark a host shows of the function at a PCI address ([`Host::instance_mark`](super::Host::instance_mark)):
//! the inode number of the function's sysfs directory, read through the link of the bus's device list.
//!
//! The expected numbers are the test's own `stat` of the fixture's directories, and the mark's text is its debug
//! form, so no expected value comes from the read under test.

use std::fs;
use std::os::unix::fs::MetadataExt;

use super::fixture::{BDF, Fixture};

/// The mark the fixture's host shows for [`BDF`], in its debug form.
fn shown(fixture: &Fixture) -> String {
    format!("{:?}", fixture.host.instance_mark(BDF))
}

/// A host shows the inode number of the directory that stands at the address, and the same number on a second
/// read. Where the bus's entry is a link to the function's directory, as sysfs lists a function, the number is
/// the directory's and not the link's. Another directory under the same name, as a function that was removed and
/// added again has, shows another number. A host shows no mark where no directory shows: an entry that is a
/// file, no entry, and a directory a mount covers. A read that took the link's own number, or that showed a mark
/// for a covered directory, fails here.
#[test]
fn a_host_shows_the_number_of_the_function_s_directory_and_no_mark_where_none_shows() {
    let fixture = Fixture::new(4096);
    let entry = fixture.host.pci(BDF);
    let number = |path: &std::path::Path| fs::metadata(path).unwrap().ino();
    let some = |number: u64| format!("Some(InstanceMark({number}))");
    let direct = (shown(&fixture), shown(&fixture), some(number(&entry)));
    // The function's directory moves under the device tree, and the bus's entry becomes a link to it.
    let devices = fixture.host.sys.join("devices/pci0000:00");
    fs::create_dir_all(&devices).unwrap();
    let function = devices.join(BDF);
    fs::rename(&entry, &function).unwrap();
    std::os::unix::fs::symlink(&function, &entry).unwrap();
    let link = fs::symlink_metadata(&entry).unwrap().ino();
    let linked = (shown(&fixture), some(number(&function)));
    // Another directory takes the function's name while the first still stands, so its number is another.
    let first = number(&function);
    let aside = devices.join("aside");
    fs::rename(&function, &aside).unwrap();
    fs::create_dir(&function).unwrap();
    let replaced = (shown(&fixture), some(number(&function)));
    let second = number(&function);
    // A mount over the directory hides the kernel's object.
    fixture.mounts(&format!(
        "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\ntmpfs /sys/bus/pci/devices/{BDF} tmpfs rw 0 0\n"
    ));
    let covered = shown(&fixture);
    // A mount over the directory the link leads to hides it as well.
    fixture.mounts(&format!(
        "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\ntmpfs /sys/devices/pci0000:00/{BDF} tmpfs rw 0 0\n"
    ));
    let covered_behind_the_link = shown(&fixture);
    fixture.mounts("/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n");
    let uncovered = shown(&fixture);
    fs::remove_file(&entry).unwrap();
    let absent = shown(&fixture);
    fs::write(&entry, "").unwrap();
    let file = shown(&fixture);
    drop(fixture);
    assert_eq!(
        (&direct.0, &direct.1),
        (&direct.2, &direct.2),
        "a directory"
    );
    assert_eq!(linked.0, linked.1, "through the bus's link");
    assert_ne!(link, first, "premise: the link has a number of its own");
    assert_eq!(replaced.0, replaced.1, "another directory of the name");
    assert_ne!(
        first, second,
        "premise: the replacement's number is another"
    );
    assert_eq!(
        (
            covered.as_str(),
            covered_behind_the_link.as_str(),
            uncovered,
            absent.as_str(),
            file.as_str()
        ),
        ("None", "None", replaced.1, "None", "None"),
        "a directory covered at the bus's entry and at the link's end, the same uncovered, no entry, and a file"
    );
}
