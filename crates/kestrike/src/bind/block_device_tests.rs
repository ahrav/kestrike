use std::fs;
use std::os::unix::fs::symlink;

use super::block_device::Part;
use super::fixture::{Fixture, make_fifo};

const DEVICES: &str = "devices/pci0000:00/0000:00:1f.0/nvme";
const TABLE: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";
const SERIAL: &str = "vol0123456789abcdef0";
const FOREIGN: &str = "the device is no namespace of a controller that class/nvme lists";
const UNNAMED: &str = "no sysfs entry names the device number";
const OTHER: &str = "the sysfs entry of the device's name states another device number";
const SEVERAL: &str =
    "the controller holds more than one namespace, and a serial names the controller";
const UNREAD: &str = "the controller's serial attribute is unreadable or outside a serial's form";

fn named(fixture: &Fixture, number: &str, name: &str, target: &str) {
    let link = fixture.host.sys.join("dev/block").join(number);
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    fs::create_dir_all(fixture.host.sys.join(target)).unwrap();
    symlink(fixture.host.sys.join(target), link).unwrap();
    fixture.file(
        &format!("sys/class/block/{name}/dev"),
        &format!("{number}\n"),
    );
}

fn planted() -> Fixture {
    let fixture = Fixture::new(4096);
    named(
        &fixture,
        "259:5",
        "nvme1n1",
        &format!("{DEVICES}/nvme1/nvme1n1"),
    );
    named(
        &fixture,
        "259:0",
        "nvme0n1",
        &format!("{DEVICES}/nvme0/nvme0n1"),
    );
    let partition = format!("{DEVICES}/nvme0/nvme0n1/nvme0n1p1");
    named(&fixture, "259:1", "nvme0n1p1", &partition);
    fixture.file("sys/class/block/nvme0n1p1/partition", "1\n");
    fixture.file("sys/class/nvme/nvme0/serial", "vol0aaaaaaaaaaaaaaaa\n");
    named(&fixture, "7:0", "loop0", "devices/virtual/block/loop0");
    fixture.file("sys/devices/virtual/block/loop0/size", "0\n");
    fixture
}

fn whole(serial: &str) -> super::block_device::Shown {
    (Ok(Part::Whole), Ok(serial.to_owned()))
}

fn unread(cause: &'static str) -> super::block_device::Shown {
    (Err(cause), Err(cause))
}

#[test]
fn a_namespace_reads_whole_and_a_partition_as_one_each_with_its_controller_s_serial() {
    let fixture = planted();
    assert_eq!(fixture.host.block_device((259, 5)), whole(SERIAL));
    assert_eq!(
        fixture.host.block_device((259, 0)),
        whole("vol0aaaaaaaaaaaaaaaa")
    );
    assert_eq!(
        fixture.host.block_device((259, 1)),
        (Ok(Part::Partition), Ok("vol0aaaaaaaaaaaaaaaa".to_owned()))
    );
    fixture.file("sys/class/nvme/nvme1/serial", "AWS1234567890ABCDEF \n");
    assert_eq!(
        fixture.host.block_device((259, 5)),
        whole("AWS1234567890ABCDEF"),
        "the field's padding is no part of the serial"
    );
}

#[test]
fn a_device_that_is_no_listed_controller_s_namespace_shows_neither_part_nor_serial() {
    let fixture = planted();
    assert_eq!(fixture.host.block_device((7, 0)), unread(FOREIGN));
    assert_eq!(fixture.host.block_device((259, 9)), unread(UNNAMED));
    named(
        &fixture,
        "259:7",
        "nvme1n9",
        &format!("{DEVICES}/nvme1/nvme1n9"),
    );
    assert_eq!(
        fixture.host.block_device((259, 7)),
        unread(FOREIGN),
        "a device with a namespace's name that its controller's listing does not hold is none of its \
         namespaces: a lookup by the name alone gives it the controller's serial"
    );
    fs::remove_file(fixture.host.sys.join("dev/block/259:5")).unwrap();
    named(
        &fixture,
        "259:5",
        "nvme1c1n1",
        &format!("{DEVICES}/nvme1/nvme1c1n1"),
    );
    assert_eq!(
        fixture.host.block_device((259, 5)),
        unread(FOREIGN),
        "a path device of a multipath head is no namespace by its name"
    );
}

#[test]
fn a_name_whose_entry_states_another_number_or_a_number_outside_its_form_is_unread() {
    for stated in [
        "259:6\n",
        "+259:5\n",
        "0259:5\n",
        "259:05\n",
        "259\n",
        "259:5:1\n",
        "",
    ] {
        let fixture = planted();
        fixture.file("sys/class/block/nvme1n1/dev", stated);
        assert_eq!(
            fixture.host.block_device((259, 5)),
            unread(OTHER),
            "{stated:?}"
        );
    }
    let fixture = planted();
    let dev = fixture.host.sys.join("class/block/nvme1n1/dev");
    fs::remove_file(&dev).unwrap();
    make_fifo(&dev);
    assert_eq!(
        fixture.host.block_device((259, 5)),
        unread(OTHER),
        "a pipe in the attribute's place is read as no attribute, at once"
    );
    let fixture = planted();
    fixture.file(
        "sys/class/block/nvme1n1/dev",
        &format!("259:5{}\n", " ".repeat(64)),
    );
    assert_eq!(fixture.host.block_device((259, 5)), unread(OTHER));
}

#[test]
fn a_partition_without_its_marker_or_with_one_outside_its_form_is_unread() {
    for marker in [None, Some("0\n"), Some("+1\n"), Some("01\n"), Some("x\n")] {
        let fixture = planted();
        let path = fixture.host.sys.join("class/block/nvme0n1p1/partition");
        fs::remove_file(&path).unwrap();
        if let Some(marker) = marker {
            fs::write(&path, marker).unwrap();
        }
        assert_eq!(
            fixture.host.block_device((259, 1)),
            unread(FOREIGN),
            "{marker:?}"
        );
    }
}

#[test]
fn a_serial_names_a_controller_of_one_namespace_alone() {
    let fixture = planted();
    fixture.file("sys/class/nvme/nvme1/nvme1n2/nsid", "2\n");
    assert_eq!(
        fixture.host.block_device((259, 5)),
        (Ok(Part::Whole), Err(SEVERAL))
    );
    let fixture = planted();
    for beside in [
        "nvme1c1n1",
        "nvme1n",
        "nvme1nx",
        "nvme10n1",
        "hwmon2",
        "nvme1n1p1",
    ] {
        fixture.file(&format!("sys/class/nvme/nvme1/{beside}/x"), "\n");
    }
    assert_eq!(
        fixture.host.block_device((259, 5)),
        whole(SERIAL),
        "an entry that is no namespace of the controller's name is none"
    );
}

#[test]
fn a_serial_that_is_missing_covered_or_outside_a_serial_s_form_is_unread() {
    let serial = |fixture: &Fixture| fixture.host.sys.join("class/nvme/nvme1/serial");
    let written = [
        "\n",
        "                    \n",
        "vol 0123\n",
        "vol0123\nimage \"x\"\n",
        "vol=0123\n",
        "vol0123456789abcdef01\n",
        "vol0123\u{e9}\n",
    ];
    for text in written {
        let fixture = planted();
        fs::write(serial(&fixture), text).unwrap();
        assert_eq!(
            fixture.host.block_device((259, 5)),
            (Ok(Part::Whole), Err(UNREAD)),
            "{text:?}"
        );
    }
    let fixture = planted();
    fs::remove_file(serial(&fixture)).unwrap();
    assert_eq!(
        fixture.host.block_device((259, 5)),
        (Ok(Part::Whole), Err(UNREAD))
    );
    make_fifo(&serial(&fixture));
    assert_eq!(
        fixture.host.block_device((259, 5)),
        (Ok(Part::Whole), Err(UNREAD)),
        "a pipe in the serial's place"
    );

    let fixture = planted();
    fixture.mounts(&format!(
        "{TABLE}tmpfs /sys/class/nvme/nvme1/serial tmpfs rw 0 0\n"
    ));
    assert_eq!(
        fixture.host.block_device((259, 5)),
        (Ok(Part::Whole), Err(UNREAD)),
        "a mount over the serial shows its own text in the kernel's place"
    );
}

#[test]
fn a_serial_that_a_second_controller_reports_or_hides_is_no_one_controller_s() {
    let fixture = planted();
    fixture.file("sys/class/nvme/nvme0/serial", &format!("{SERIAL}\n"));
    assert_eq!(
        fixture.host.block_device((259, 5)),
        (
            Ok(Part::Whole),
            Err("another controller reports the same serial")
        ),
        "a serial two controllers report names neither"
    );
    let hidden = Err(
        "another controller's serial is unreadable, so the serial is not shown to be one controller's",
    );
    fs::remove_file(fixture.host.sys.join("class/nvme/nvme0/serial")).unwrap();
    assert_eq!(
        fixture.host.block_device((259, 5)),
        (Ok(Part::Whole), hidden)
    );
    fixture.file("sys/class/nvme/nvme0/serial", "S4EW NX0R 1\n");
    assert_eq!(
        fixture.host.block_device((259, 5)),
        whole(SERIAL),
        "another controller's serial outside a caller's form is read, and differs"
    );
}

#[test]
fn a_mount_over_a_read_entry_or_an_unreadable_mount_table_leaves_the_device_unread() {
    let covered: [(&str, &'static str); 4] = [
        ("/sys/dev/block", UNNAMED),
        ("/sys/class/block/nvme1n1", OTHER),
        ("/sys/class/nvme/nvme1", FOREIGN),
        ("/sys/class", OTHER),
    ];
    for (cover, cause) in covered {
        let fixture = planted();
        fixture.mounts(&format!("{TABLE}tmpfs {cover} tmpfs rw 0 0\n"));
        assert_eq!(
            fixture.host.block_device((259, 5)),
            unread(cause),
            "{cover}"
        );
    }
    let fixture = planted();
    fixture.mounts(&format!(
        "{TABLE}tmpfs /sys/class/block/nvme0n1p1/partition tmpfs rw 0 0\n"
    ));
    assert_eq!(
        fixture.host.block_device((259, 1)),
        unread(FOREIGN),
        "a mount over a partition's marker"
    );
    let fixture = planted();
    fs::remove_file(fixture.host.proc.join("thread-self/mountinfo")).unwrap();
    assert_eq!(
        fixture.host.block_device((259, 5)),
        unread("the mount table that judges sysfs is unreadable")
    );
}
