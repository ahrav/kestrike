use std::fs::{self, File};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

use sha2::{Digest, Sha256};

use super::inspect_ahead_tests::Noted;
use super::opened::digest;
use super::{Differs, Identity, Image, Opened, Sha256Value, Stated};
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
        regular.differs(&serial(VOLUME_SERIAL)).expect("no read"),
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
    assert_eq!(opened.differs(&sha256(ABC)).expect("read"), None);
    let other = "0".repeat(64);
    assert_eq!(
        opened.differs(&sha256(&other)).expect("read"),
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
        opened.differs(&sha256(ABC)).expect("read"),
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
            .differs(&sha256(ABC))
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
    let cut = opened.differs(&sha256(ABC)).expect_err("a short image");
    assert_eq!(cut.kind(), std::io::ErrorKind::UnexpectedEof);
    let _ = fs::remove_dir_all(path.parent().expect("the scratch directory"));
}

#[test]
fn a_digest_over_several_reads_is_the_digest_of_the_whole_file() {
    let bytes: Vec<u8> = (0..(2 << 20) + 3).map(|at| (at % 251) as u8).collect();
    let (path, opened) = opened("long", &bytes);
    let whole = Sha256Value(Sha256::digest(&bytes).into());
    assert_eq!(
        opened.differs(&sha256(&whole.to_string())).expect("read"),
        None
    );
    let _ = fs::remove_dir_all(path.parent().expect("the scratch directory"));
}

/// The digest's hints over an image that notes them (HINTED-AHEAD of `inspect`): a file of 5 MiB and three
/// bytes takes 41 hints from byte 0, each of 131,072 bytes and each where the one before it ended, the last
/// of three bytes, and each of its six reads lies below the hints given ahead of it and less than a hint
/// and the lead behind their end. A digest that hints nothing, one that hints the whole file at its start
/// and one that hints past the file's end each fail a comparison here.
#[test]
fn a_digest_hints_each_byte_of_the_file_once_and_ahead_of_its_read() {
    let bytes: Vec<u8> = (0..(5 << 20) + 3).map(|at| (at % 251) as u8).collect();
    let len = bytes.len() as u64;
    let noted = Noted::new(&bytes);
    assert_eq!(
        digest(&noted, len).expect("the image reads"),
        Sha256Value(Sha256::digest(&bytes).into())
    );
    let expected: Vec<(u64, u64)> = (0..41)
        .map(|at| (at * 131_072, if at < 40 { 131_072 } else { 3 }))
        .collect();
    assert_eq!(noted.hints(), expected);
    assert_eq!(
        noted.held(len),
        6,
        "five reads of 1 MiB and one of three bytes"
    );
}

/// How many of the pages `pages` of `file` the page cache holds, by `mincore` over a mapping that no access
/// passes through.
fn resident(file: &File, pages: std::ops::Range<usize>) -> usize {
    use std::os::fd::AsRawFd;
    const PAGE: usize = 4096;
    let len = file.metadata().expect("the image's length").len() as usize;
    let mut held = vec![0u8; len.div_ceil(PAGE)];
    // SAFETY: the mapping is new, covers the file's `len` bytes and is never read or written through; `held`
    // has a byte for each of its pages, which is what `mincore` writes; the mapping ends before the return.
    unsafe {
        let map = libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_NONE,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        );
        assert_ne!(map, libc::MAP_FAILED, "the image maps");
        assert_eq!(libc::mincore(map, len, held.as_mut_ptr()), 0, "mincore");
        assert_eq!(libc::munmap(map, len), 0, "the mapping ends");
    }
    held[pages].iter().filter(|&&page| page & 1 == 1).count()
}

/// A file takes a hint as the kernel's read of the hinted bytes into the page cache. The image is 4 MiB
/// whose pages the case has the kernel drop; a hint of 131,072 bytes at 1 MiB brings those 32 pages in with
/// no read by the case, and leaves out the 256 pages ahead of them. A hint that gave its offset for its
/// length reads at 131,072, and one under another advice reads nothing, so each leaves the 32 pages out.
/// Where the file system keeps the pages against the drop, as one that holds its files in memory does, the
/// kernel has nothing to read and the case holds nothing.
#[test]
fn a_file_takes_a_hint_as_a_read_of_the_hinted_bytes_into_the_page_cache() {
    use std::os::fd::AsRawFd;
    use std::time::{Duration, Instant};
    const PAGE: usize = 4096;
    const MIB: usize = 1_048_576;
    let path = scratch("hint").join("image");
    fs::write(&path, vec![0x5A; 4 * MIB]).expect("the image");
    let file = File::open(&path).expect("the image opens");
    file.sync_all().expect("the image's pages are written");
    // SAFETY: the call takes the open descriptor and integers alone.
    let dropped = unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
    assert_eq!(dropped, 0, "the drop of the image's pages");
    if resident(&file, 0..1024) == 0 {
        let hinted = MIB / PAGE..MIB / PAGE + 32;
        file.ahead(MIB as u64, 131_072);
        let waited = Instant::now();
        while resident(&file, hinted.clone()) < 32 && waited.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(resident(&file, hinted), 32, "the hinted pages are read");
        assert_eq!(
            resident(&file, 0..256),
            0,
            "no page ahead of the hint is read"
        );
    }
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
