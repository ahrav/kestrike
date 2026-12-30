use std::fs::{self, File};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

use sha2::{Digest, Sha256};

use super::{Differs, Identity, Opened, Sha256Value, Stated};
use crate::bind::{Host, Part};

const VOLUME_SERIAL: &str = "vol0123456789abcdef0";
const UNLISTED: &str = "the controller's serial attribute is unreadable or outside a serial's form";
const UNSTATED: &str = "no sysfs entry names the device number";
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

pub(super) fn scratch(name: &str) -> PathBuf {
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    crate::scratch::own_dir(
        &crate::scratch::temp_base(owner),
        &format!("opened-{name}"),
        0o700,
    )
}

fn device(part: Result<Part, &'static str>, serial: Result<&str, &'static str>) -> Identity {
    Identity::Device {
        number: libc::makedev(259, 5),
        part,
        serial: serial.map(str::to_owned),
        len: 1 << 30,
    }
}

fn opened(name: &str, bytes: &[u8]) -> (PathBuf, Opened) {
    let path = scratch(name).join("image");
    fs::write(&path, bytes).expect("the image");
    let file = File::open(&path).expect("the image opens");
    let opened = Opened::of(file, &Host::system()).expect("a regular file");
    (path, opened)
}

fn unread(_: u64) -> std::io::Result<Sha256Value> {
    panic!("a comparison of a device reads no digest")
}

fn serial(stated: &str) -> Stated {
    Stated::serial(stated).expect("a serial in its form")
}

fn sha256(digits: &str) -> Stated {
    Stated::sha256(digits).expect("64 digits")
}

#[test]
fn a_stated_serial_holds_for_a_whole_namespace_of_that_serial_alone() {
    let differs = |identity: &Identity, stated: &str| {
        identity
            .differs(&serial(stated), unread)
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
    assert_eq!(
        whole.differs(&sha256(ABC), unread).expect("no read fails"),
        Some(Differs::DigestOfDevice)
    );
    let (path, regular) = opened("serial", b"abc");
    assert_eq!(
        regular
            .differs(&serial(VOLUME_SERIAL), |_| ())
            .expect("no read"),
        Some(Differs::SerialOfFile)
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
        (
            Differs::Length { at_open: 3, now: 6 },
            "the image's length moved from 3 to 6 bytes behind its digest".to_owned(),
        ),
        (
            Differs::Changed,
            "the image's modification or change time moved behind its digest".to_owned(),
        ),
    ];
    for (differs, sentence) in cases {
        assert_eq!(differs.to_string(), sentence);
    }
}

#[test]
fn a_stated_digest_holds_for_the_first_len_bytes_read_through_the_opened_descriptor() {
    let (path, opened) = opened("digest", b"abc");
    let meta = fs::metadata(&path).expect("the image's metadata");
    assert_eq!(
        *opened.identity(),
        Identity::File {
            device: meta.dev(),
            inode: meta.ino(),
            len: 3,
        }
    );
    assert_eq!(opened.identity().bytes(), 3);
    assert_eq!(opened.differs(&sha256(ABC), |_| ()).expect("read"), None);
    let other = "0".repeat(64);
    assert_eq!(
        opened.differs(&sha256(&other), |_| ()).expect("read"),
        Some(Differs::Digest {
            read: Sha256Value::stated(ABC).expect("64 digits"),
            stated: Sha256Value([0; 32]),
        })
    );
    assert_eq!(opened.moved().expect("fstat"), None);

    let beside = path.with_file_name("beside");
    fs::write(&beside, b"abd").expect("another file");
    fs::rename(&beside, &path).expect("the name moves to the other file");
    assert_eq!(
        opened.differs(&sha256(ABC), |_| ()).expect("read"),
        None,
        "the digest is of the opened descriptor, whatever its name opens now"
    );
    let mut read = [0; 3];
    std::os::unix::fs::FileExt::read_exact_at(opened.file(), &mut read, 0).expect("a read");
    assert_eq!(
        &read, b"abc",
        "the scan reads the descriptor the digest read"
    );
    let _ = fs::remove_dir_all(path.parent().expect("the scratch directory"));
}

#[test]
fn a_file_appended_cut_or_rewritten_behind_its_digest_has_moved() {
    let (path, opened) = opened("moved", b"abc");
    let writer = || {
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("the image opens for writing")
    };
    let at_open = fs::metadata(&path).expect("metadata");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        std::os::unix::fs::FileExt::write_all_at(&writer(), b"abd", 0).expect("a rewrite");
        let now = fs::metadata(&path).expect("metadata");
        if (now.mtime(), now.mtime_nsec()) != (at_open.mtime(), at_open.mtime_nsec()) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "premise: a rewrite moves the file's modification time"
        );
    }
    assert_eq!(
        opened.moved().expect("fstat"),
        Some(Differs::Changed),
        "a rewrite of the same length moves no length"
    );
    assert_eq!(
        opened
            .differs(&sha256(ABC), |_| ())
            .expect("read")
            .map(|differs| differs.to_string()),
        Some(format!(
            "the image reads sha256 {} and --sha256 states {ABC}",
            "a52d159f262b2c6ddb724a61840befc36eb30c88877a4030b65cbe86298449c9"
        )),
        "premise: the rewritten bytes have another digest, here that of `abd`"
    );

    std::io::Write::write_all(
        &mut fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("the image opens for appending"),
        b"def",
    )
    .expect("the append");
    assert_eq!(
        opened.moved().expect("fstat"),
        Some(Differs::Length { at_open: 3, now: 6 })
    );
    writer().set_len(2).expect("the cut");
    assert_eq!(
        opened.moved().expect("fstat"),
        Some(Differs::Length { at_open: 3, now: 2 })
    );
    let (failed, cut) = opened
        .differs(&sha256(ABC), |_| ())
        .expect_err("a short image");
    assert_eq!(
        (failed, cut.kind()),
        ((0, 3), std::io::ErrorKind::UnexpectedEof),
        "the digest's one read, at offset 0 and of the 3 bytes the image had at its open"
    );
    let _ = fs::remove_dir_all(path.parent().expect("the scratch directory"));
}

/// The digest reads its image a mebibyte at a time, and a read of it that fails is handed up with its own
/// offset and length. The image is two mebibytes and 3 bytes; cut behind its open to one byte past the second
/// mebibyte, it fails the digest's third read, of the 3 bytes behind the second mebibyte: a digest that
/// handed up the image's length, a whole read's length or the offset behind the failed read fails the pair.
/// Cut again to one byte past the first mebibyte, it fails the second read, a whole mebibyte of which the
/// image gives one byte: a digest that worked the failed read's place out of the image's length, or that
/// read on behind a failed read and handed up the last one that failed, names the third read there and fails
/// the pair.
///
/// The digest tells its caller the offset of each read ahead of that read: over the whole image the three
/// offsets 0, 1,048,576 and 2,097,152 in that order, and over each cut image the offsets up to the read that
/// fails, that read's among them. A digest that told its reads behind them leaves the failed read out of
/// each cut image's list, one that told the offset behind a read opens its list at 1,048,576, and one that
/// told its first read alone, or none, fails the whole image's list.
#[test]
fn a_digest_over_several_reads_is_the_digest_of_the_whole_file() {
    let bytes: Vec<u8> = (0..(2 << 20) + 3).map(|at| (at % 251) as u8).collect();
    let (path, opened) = opened("long", &bytes);
    let whole = Sha256Value(Sha256::digest(&bytes).into());
    let mut told = Vec::new();
    assert_eq!(
        opened
            .differs(&sha256(&whole.to_string()), |offset| told.push(offset))
            .expect("read"),
        None
    );
    assert_eq!(told, [0, 1 << 20, 2 << 20], "the whole image's three reads");
    let cut_to = |len: u64| {
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("the image opens for writing")
            .set_len(len)
            .expect("the cut");
        let mut told = Vec::new();
        let (failed, cut) = opened
            .differs(&sha256(&whole.to_string()), |offset| told.push(offset))
            .expect_err("a cut image");
        (failed, cut.kind(), told)
    };
    assert_eq!(
        cut_to((2 << 20) + 1),
        (
            (2 << 20, 3),
            std::io::ErrorKind::UnexpectedEof,
            vec![0, 1 << 20, 2 << 20]
        ),
        "the third read, of the image's last 3 bytes"
    );
    assert_eq!(
        cut_to((1 << 20) + 1),
        (
            (1 << 20, 1 << 20),
            std::io::ErrorKind::UnexpectedEof,
            vec![0, 1 << 20]
        ),
        "the second read, of a whole mebibyte"
    );
    let _ = fs::remove_dir_all(path.parent().expect("the scratch directory"));
}

#[test]
fn sizing_an_image_leaves_its_descriptor_at_the_offset_it_had() {
    use std::io::{Read, Seek, SeekFrom};
    let dir = scratch("offset");
    let path = dir.join("image");
    fs::write(&path, b"abcdef").expect("the image");
    let mut file = File::open(&path).expect("the image opens");
    file.seek(SeekFrom::Start(2)).expect("a seek");
    let opened = Opened::of(file, &Host::system()).expect("a regular file");
    assert_eq!(opened.identity().bytes(), 6);
    let mut rest = String::new();
    opened
        .file()
        .read_to_string(&mut rest)
        .expect("a sequential read");
    assert_eq!(
        rest, "cdef",
        "a read behind the sizing starts at the offset the descriptor had, 2, and not at its end"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_descriptor_that_is_no_regular_file_or_block_device_is_refused() {
    let dir = scratch("kind");
    let directory = File::open(&dir).expect("the directory opens");
    let refused = Opened::of(directory, &Host::system()).expect_err("a directory");
    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(refused.to_string(), "not a regular file or block device");
    let null = File::open("/dev/null").expect("the null device");
    let refused = Opened::of(null, &Host::system()).expect_err("a character device");
    assert_eq!(refused.to_string(), "not a regular file or block device");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_image_line_names_a_file_by_device_inode_and_length_and_a_device_by_number_part_and_serial() {
    let file = Identity::File {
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
            "block device 259:5, whole device, controller serial unread ({UNLISTED}), 1073741824 bytes"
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
fn a_stated_value_is_built_in_its_form_alone() {
    let long = "a".repeat(21);
    for refused in ["", "vol 0", "vol=0", "vol0\n", long.as_str(), "vol0\u{e9}"] {
        assert_eq!(Stated::serial(refused), None, "{refused:?}");
    }
    assert!(Stated::serial(&"a".repeat(20)).is_some_and(|stated| !stated.is_digest()));
    let upper = ABC.to_uppercase();
    for refused in [&ABC[1..], upper.as_str(), ""] {
        assert_eq!(Stated::sha256(refused), None, "{refused:?}");
    }
    assert!(sha256(ABC).is_digest());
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
