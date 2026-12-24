use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::opened::shown;
use super::{Differs, Opened, Part, Sha256Value, Stated};
use crate::bind::Host;

const CONTROLLER: &str = "devices/pci0000:00/0000:00:1f.0/nvme/nvme1";
const VOLUME_SERIAL: &str = "vol0123456789abcdef0";
const UNLISTED: &str = "the device hangs under no controller that class/nvme lists";
const UNSTATED: &str = "no sysfs entry states the device number";
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

fn scratch(name: &str) -> PathBuf {
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    crate::scratch::own_dir(
        &crate::scratch::temp_base(owner),
        &format!("opened-{name}"),
        0o700,
    )
}

fn put(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("the directory");
    fs::write(path, text).expect("the attribute");
}

fn link(target: &str, path: &Path) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("the directory");
    symlink(target, path).expect("the link");
}

fn sysfs(name: &str, serial: Option<&str>) -> PathBuf {
    let sys = scratch(name).join("sys");
    let controller = sys.join(CONTROLLER);
    if let Some(serial) = serial {
        put(&controller.join("serial"), serial);
    }
    put(&controller.join("nvme1n1/dev"), "259:5\n");
    link("../../nvme1", &controller.join("nvme1n1/device"));
    put(&controller.join("nvme1n1/nvme1n1p1/dev"), "259:6\n");
    put(&controller.join("nvme1n1/nvme1n1p1/partition"), "1\n");
    link(
        &format!("../../{CONTROLLER}"),
        &sys.join("class/nvme/nvme1"),
    );
    link(
        &format!("../../{CONTROLLER}/nvme1n1"),
        &sys.join("dev/block/259:5"),
    );
    link(
        &format!("../../{CONTROLLER}/nvme1n1/nvme1n1p1"),
        &sys.join("dev/block/259:6"),
    );
    put(&sys.join("devices/virtual/block/loop0/dev"), "7:0\n");
    link(
        "../../devices/virtual/block/loop0",
        &sys.join("dev/block/7:0"),
    );
    sys
}

fn removed(sys: &Path) {
    let _ = fs::remove_dir_all(sys.parent().expect("the scratch directory"));
}

fn device(part: Result<Part, &'static str>, serial: Result<&str, &'static str>) -> Opened {
    Opened::Device {
        number: libc::makedev(259, 5),
        part,
        serial: serial.map(str::to_owned),
        len: 1 << 30,
    }
}

fn file_of(name: &str, bytes: &[u8]) -> (PathBuf, File) {
    let path = scratch(name).join("image");
    fs::write(&path, bytes).expect("the image");
    let file = File::open(&path).expect("the image opens");
    (path, file)
}

fn serial(stated: &str) -> Stated {
    Stated::Serial(stated.to_owned())
}

fn sha256(digits: &str) -> Stated {
    Stated::Sha256(Sha256Value::stated(digits).expect("64 digits"))
}

#[test]
fn a_whole_namespace_reads_whole_with_its_controller_s_serial_less_its_padding() {
    for (written, read) in [
        ("vol0123456789abcdef0\n", VOLUME_SERIAL),
        ("AWS1234567890ABCDEF \n", "AWS1234567890ABCDEF"),
        ("S4EWNX0R1\n", "S4EWNX0R1"),
    ] {
        let sys = sysfs("whole", Some(written));
        assert_eq!(
            shown(&sys, (259, 5)),
            (Ok(Part::Whole), Ok(read.to_owned())),
            "{written:?}"
        );
        removed(&sys);
    }
}

#[test]
fn a_partition_reads_as_a_partition_with_the_serial_of_its_namespace_s_controller() {
    let sys = sysfs("partition", Some("vol0123456789abcdef0\n"));
    assert_eq!(
        shown(&sys, (259, 6)),
        (Ok(Part::Partition), Ok(VOLUME_SERIAL.to_owned()))
    );
    removed(&sys);
}

#[test]
fn a_controller_with_no_serial_or_an_empty_one_reads_whole_with_the_serial_unread() {
    let unread = Err("the controller's serial attribute is unreadable");
    for written in [None, Some("\n"), Some("    \n")] {
        let sys = sysfs("no-serial", written);
        assert_eq!(
            shown(&sys, (259, 5)),
            (Ok(Part::Whole), unread.clone()),
            "{written:?}"
        );
        removed(&sys);
    }
}

#[test]
fn a_device_under_no_listed_controller_reads_its_serial_unread() {
    let sys = sysfs("unlisted", Some("vol0123456789abcdef0\n"));
    assert_eq!(shown(&sys, (7, 0)), (Ok(Part::Whole), Err(UNLISTED)));
    fs::remove_file(sys.join("class/nvme/nvme1")).expect("the class entry");
    assert_eq!(
        shown(&sys, (259, 5)),
        (Ok(Part::Whole), Err(UNLISTED)),
        "a controller the class does not list"
    );
    let other = sys.join("devices/pci0000:00/0000:00:1e.0/nvme/nvme1");
    put(&other.join("serial"), "vol0123456789abcdef0\n");
    link(
        "../../devices/pci0000:00/0000:00:1e.0/nvme/nvme1",
        &sys.join("class/nvme/nvme1"),
    );
    assert_eq!(
        shown(&sys, (259, 5)),
        (Ok(Part::Whole), Err(UNLISTED)),
        "the class lists another controller under the same name"
    );
    removed(&sys);
}

#[test]
fn a_number_with_no_entry_or_an_entry_of_another_number_shows_neither_part_nor_serial() {
    let sys = sysfs("unstated", Some("vol0123456789abcdef0\n"));
    assert_eq!(shown(&sys, (259, 7)), (Err(UNSTATED), Err(UNSTATED)));
    put(&sys.join(CONTROLLER).join("nvme1n1/dev"), "259:9\n");
    assert_eq!(shown(&sys, (259, 5)), (Err(UNSTATED), Err(UNSTATED)));
    removed(&sys);
}

#[test]
fn a_stated_serial_holds_for_a_whole_namespace_of_that_serial_alone() {
    let (path, file) = file_of("serial", b"abc");
    let differs = |opened: &Opened, stated: &str| {
        opened
            .differs(&file, &serial(stated))
            .expect("no read fails")
    };
    let whole = device(Ok(Part::Whole), Ok(VOLUME_SERIAL));
    assert_eq!(differs(&whole, VOLUME_SERIAL), None);
    assert_eq!(
        differs(&whole, "vol0123456789abcdef1"),
        Some(Differs::Serial {
            read: VOLUME_SERIAL.to_owned(),
            stated: "vol0123456789abcdef1".to_owned(),
        })
    );
    assert_eq!(
        differs(
            &device(Ok(Part::Partition), Ok(VOLUME_SERIAL)),
            VOLUME_SERIAL
        ),
        Some(Differs::SerialOfPartition),
        "a partition under the stated serial's controller"
    );
    assert_eq!(
        differs(&device(Ok(Part::Whole), Err(UNLISTED)), VOLUME_SERIAL),
        Some(Differs::SerialUnread(UNLISTED))
    );
    assert_eq!(
        differs(&device(Err(UNSTATED), Err(UNSTATED)), VOLUME_SERIAL),
        Some(Differs::SerialUnread(UNSTATED))
    );
    let regular = Opened::of(&file, &Host::system()).expect("a regular file");
    assert_eq!(
        differs(&regular, VOLUME_SERIAL),
        Some(Differs::SerialOfFile)
    );
    assert_eq!(
        whole.differs(&file, &sha256(ABC)).expect("no read fails"),
        Some(Differs::DigestOfDevice)
    );
    let _ = fs::remove_dir_all(path.parent().expect("the scratch directory"));
}

#[test]
fn each_difference_prints_its_own_cause_and_both_values_where_two_were_read() {
    let zeros = Sha256Value([0; 32]);
    let stated = Sha256Value::stated(ABC).expect("64 digits");
    let cases = [
        (
            Differs::SerialOfFile,
            "--serial states a device's serial and the image is a regular file".to_owned(),
        ),
        (
            Differs::SerialOfPartition,
            "--serial states a whole namespace's serial and the image is a partition".to_owned(),
        ),
        (
            Differs::SerialUnread(UNLISTED),
            format!("the serial of the image's controller is unread: {UNLISTED}"),
        ),
        (
            Differs::Serial {
                read: "vol0a".to_owned(),
                stated: "vol0b".to_owned(),
            },
            "the image's controller reads serial vol0a and --serial states vol0b".to_owned(),
        ),
        (
            Differs::DigestOfDevice,
            "--sha256 states a file's digest and the image is a block device".to_owned(),
        ),
        (
            Differs::Digest {
                read: zeros,
                stated,
            },
            format!(
                "the image reads sha256 {} and --sha256 states {ABC}",
                "0".repeat(64)
            ),
        ),
    ];
    for (differs, sentence) in cases {
        assert_eq!(differs.to_string(), sentence);
    }
}

#[test]
fn a_stated_digest_holds_for_the_first_len_bytes_read_through_the_descriptor() {
    let (path, file) = file_of("digest", b"abc");
    let opened = Opened::of(&file, &Host::system()).expect("a regular file");
    let meta = fs::metadata(&path).expect("the image's metadata");
    assert_eq!(
        opened,
        Opened::File {
            device: meta.dev(),
            inode: meta.ino(),
            len: 3,
        }
    );
    assert_eq!(opened.differs(&file, &sha256(ABC)).expect("read"), None);
    let other = "0".repeat(64);
    assert_eq!(
        opened.differs(&file, &sha256(&other)).expect("read"),
        Some(Differs::Digest {
            read: Sha256Value::stated(ABC).expect("64 digits"),
            stated: Sha256Value([0; 32]),
        })
    );
    opened.unmoved(&file).expect("the length stands");
    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .and_then(|mut image| image.write_all(b"def"))
        .expect("the append");
    assert_eq!(
        opened.differs(&file, &sha256(ABC)).expect("read"),
        None,
        "the digest covers the length the descriptor had when it was opened"
    );
    let moved = opened.unmoved(&file).expect_err("the length moved");
    assert_eq!(
        moved.to_string(),
        "the image's length moved from 3 to 6 bytes behind its digest"
    );
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|image| image.set_len(2))
        .expect("the cut");
    let cut = opened
        .differs(&file, &sha256(ABC))
        .expect_err("a short image");
    assert_eq!(cut.kind(), std::io::ErrorKind::UnexpectedEof);
    let _ = fs::remove_dir_all(path.parent().expect("the scratch directory"));
}

#[test]
fn a_digest_over_several_reads_is_the_digest_of_the_whole_file() {
    let bytes: Vec<u8> = (0..(2 << 20) + 3).map(|at| (at % 251) as u8).collect();
    let (path, file) = file_of("long", &bytes);
    let opened = Opened::of(&file, &Host::system()).expect("a regular file");
    let whole = Sha256Value(Sha256::digest(&bytes).into());
    assert_eq!(
        opened.differs(&file, &Stated::Sha256(whole)).expect("read"),
        None
    );
    let _ = fs::remove_dir_all(path.parent().expect("the scratch directory"));
}

#[test]
fn an_opened_image_is_a_stream_of_its_own_inode_or_device_number_alone() {
    let (path, file) = file_of("stream", b"abc");
    let opened = Opened::of(&file, &Host::system()).expect("a regular file");
    let beside = path.with_file_name("beside");
    fs::write(&beside, b"abc").expect("a second file");
    fs::hard_link(&path, path.with_file_name("linked")).expect("a second name");
    let meta = |path: &Path| fs::metadata(path).expect("metadata");
    assert!(opened.is(&meta(&path)));
    assert!(opened.is(&meta(&path.with_file_name("linked"))));
    assert!(!opened.is(&meta(&beside)));
    let directory = File::open(path.parent().expect("the directory")).expect("the directory opens");
    let refused = Opened::of(&directory, &Host::system()).expect_err("a directory");
    assert_eq!(refused.to_string(), "not a regular file or block device");
    let _ = fs::remove_dir_all(path.parent().expect("the scratch directory"));
}

#[test]
fn the_image_line_names_a_file_by_device_inode_and_length_and_a_device_by_number_part_and_serial() {
    let file = Opened::File {
        device: libc::makedev(259, 1),
        inode: 77,
        len: 4096,
    };
    assert_eq!(
        file.to_string(),
        "regular file, device 259:1 inode 77, 4096 bytes"
    );
    assert_eq!(
        device(Ok(Part::Whole), Ok(VOLUME_SERIAL)).to_string(),
        "block device 259:5, whole namespace, controller serial vol0123456789abcdef0, 1073741824 bytes"
    );
    assert_eq!(
        device(Ok(Part::Partition), Ok(VOLUME_SERIAL)).to_string(),
        "block device 259:5, partition, controller serial vol0123456789abcdef0, 1073741824 bytes"
    );
    assert_eq!(
        device(Ok(Part::Whole), Err(UNLISTED)).to_string(),
        format!(
            "block device 259:5, whole namespace, controller serial unread ({UNLISTED}), 1073741824 bytes"
        )
    );
    assert_eq!(
        device(Err(UNSTATED), Err(UNSTATED)).to_string(),
        format!(
            "block device 259:5, part unread ({UNSTATED}), controller serial unread ({UNSTATED}), 1073741824 bytes"
        )
    );
}

#[test]
fn a_stated_value_prints_its_kind_and_its_value() {
    assert_eq!(
        serial(VOLUME_SERIAL).to_string(),
        "serial vol0123456789abcdef0"
    );
    assert_eq!(sha256(ABC).to_string(), format!("sha256 {ABC}"));
}

#[test]
fn a_stated_digest_is_64_lowercase_hexadecimal_digits() {
    assert_eq!(
        Sha256Value::stated(ABC)
            .map(|value| value.to_string())
            .as_deref(),
        Some(ABC)
    );
    assert_eq!(
        Sha256Value::stated(ABC).map(|value| value.0[..4].to_vec()),
        Some(vec![0xba, 0x78, 0x16, 0xbf])
    );
    let upper = ABC.to_uppercase();
    let signed = format!("+{}", &ABC[1..]);
    let spaced = format!(" {}", &ABC[1..]);
    for refused in [
        &ABC[1..],
        &format!("{ABC}0"),
        &upper,
        &signed,
        &spaced,
        "",
        "g",
    ] {
        assert_eq!(Sha256Value::stated(refused), None, "{refused:?}");
    }
}
