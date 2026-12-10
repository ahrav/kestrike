#![cfg(target_os = "linux")]

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::{AsFd as _, AsRawFd as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{OpenOptionsExt as _, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use super::{ReadError, read_regular};
use crate::json::Text;
use crate::paths::tests::Scratch;

fn written(directory: &Path, name: &OsStr, bytes: &[u8]) {
    use std::io::Write as _;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(directory.join(name))
        .and_then(|mut file| file.write_all(bytes))
        .expect("a scratch file");
}

fn fifo(path: &Path) {
    let made = Command::new("/usr/bin/mkfifo")
        .arg("-m")
        .arg("600")
        .arg(path)
        .output()
        .expect("mkfifo starts");
    assert!(made.status.success(), "{made:?}");
}

/// `both` reads `name` by its joined path and through the open `directory`, each result beside the path
/// text its sentence names.
fn both(directory: &Path, name: &OsStr, bound: u64) -> [(Text, Result<Vec<u8>, ReadError>); 2] {
    let opened = File::open(directory).expect("the scratch directory opens");
    let joined = directory.join(name);
    [
        (
            Text::from_os(joined.as_os_str()),
            read_regular(None, &joined, bound),
        ),
        (
            Text::from_os(name),
            read_regular(Some(opened.as_fd()), Path::new(name), bound),
        ),
    ]
}

#[test]
fn read_regular_takes_a_file_at_its_bound_and_refuses_one_byte_past_it() {
    let scratch = Scratch::new("chaos-judges-read");
    let directory = &scratch.0;
    let past = OsStr::from_bytes(b"past\xff");
    written(directory, OsStr::new("at"), &[b'x'; 16]);
    written(directory, past, &[b'x'; 17]);
    for (_, read) in both(directory, OsStr::new("at"), 16) {
        assert_eq!(read.expect("16 bytes under a bound of 16"), [b'x'; 16]);
    }
    for (path, read) in both(directory, past, 16) {
        let refused = read.expect_err("17 bytes under a bound of 16");
        assert!(matches!(refused, ReadError::Large(_, 16)), "{refused:?}");
        assert_eq!(
            refused.sentence(),
            crate::text::text!(path, " holds more than 16 bytes")
        );
        assert!(
            refused
                .to_string()
                .ends_with("past\\udcff holds more than 16 bytes"),
            "{refused}"
        );
    }
}

#[test]
fn read_regular_holds_the_bytes_read_to_the_bound_where_the_reported_size_is_zero() {
    let status = Path::new("/proc/self/status");
    let reported = fs::metadata(status).expect("the status file");
    assert!(reported.is_file());
    assert_eq!(reported.len(), 0);
    for (_, read) in both(Path::new("/proc/self"), OsStr::new("status"), 0) {
        let refused = read.expect_err("a status file holds bytes");
        assert!(matches!(refused, ReadError::Large(_, 0)), "{refused:?}");
    }
}

#[test]
fn read_regular_refuses_a_link_at_the_last_name_and_follows_none_to_its_target() {
    let scratch = Scratch::new("chaos-judges-read");
    let directory = &scratch.0;
    written(directory, OsStr::new("target"), b"{}");
    symlink("target", directory.join("link")).expect("a link");
    for (_, read) in both(directory, OsStr::new("target"), 16) {
        assert_eq!(read.expect("the target itself reads"), b"{}");
    }
    for (_, read) in both(directory, OsStr::new("link"), 16) {
        let refused = read.expect_err("a link at the last name");
        let ReadError::System(error) = &refused else {
            panic!("the open refuses the link, not {refused:?}");
        };
        assert_eq!(error.raw_os_error(), Some(libc::ELOOP));
    }
}

#[test]
fn read_regular_returns_at_a_fifo_without_a_writer_and_refuses_it_and_a_directory() {
    let scratch = Scratch::new("chaos-judges-read");
    let directory: PathBuf = scratch.0.clone();
    fifo(&directory.join("fifo"));
    fs::create_dir(directory.join("inner")).expect("a directory");
    let (sent, received) = mpsc::channel();
    std::thread::spawn(move || {
        for name in ["fifo", "inner"] {
            for read in both(&directory, OsStr::new(name), 16) {
                if sent.send(read).is_err() {
                    return;
                }
            }
        }
    });
    for _ in 0..4 {
        let (path, read) = received
            .recv_timeout(Duration::from_secs(30))
            .expect("each open returns within 30 seconds");
        let refused = read.expect_err("no regular file");
        let irregular = matches!(refused, ReadError::Irregular(_) | ReadError::Directory(_));
        assert!(irregular, "{refused:?}");
        assert_eq!(
            refused.sentence(),
            crate::text::text!(path, " is no regular file")
        );
    }
    for (_, read) in both(&scratch.0, OsStr::new("missing"), 16) {
        assert!(
            matches!(read, Err(ReadError::System(ref error)) if error.kind() == io::ErrorKind::NotFound)
        );
    }
}

#[test]
fn read_regular_refuses_a_socket_at_its_open() {
    let scratch = Scratch::new("chaos-judges-read");
    let opened = File::open(&scratch.0).expect("the scratch directory opens");
    let short = format!("/proc/self/fd/{}/socket", opened.as_raw_fd());
    let _listener = UnixListener::bind(short).expect("a socket");
    for (_, read) in both(&scratch.0, OsStr::new("socket"), 16) {
        let refused = read.expect_err("a socket");
        let ReadError::System(error) = &refused else {
            panic!("the open refuses the socket, not {refused:?}");
        };
        assert_eq!(error.raw_os_error(), Some(libc::ENXIO));
    }
}

#[test]
fn a_read_through_an_open_directory_reaches_that_directory_after_another_takes_its_name() {
    let scratch = Scratch::new("chaos-judges-read");
    let (run, moved) = (scratch.0.join("run"), scratch.0.join("moved"));
    fs::create_dir(&run).expect("a directory");
    written(&run, OsStr::new("file"), b"first");
    let opened = File::open(&run).expect("the directory opens");
    fs::rename(&run, &moved).expect("the directory moves");
    fs::create_dir(&run).expect("another directory takes the name");
    written(&run, OsStr::new("file"), b"second");
    let through = |name: &str| read_regular(Some(opened.as_fd()), Path::new(name), 16);
    assert_eq!(
        through("file").expect("the opened directory's file"),
        b"first"
    );
    let named = read_regular(None, &run.join("file"), 16);
    assert_eq!(named.expect("the name's file"), b"second");
    fs::remove_file(moved.join("file")).expect("the file goes");
    fs::remove_dir(&moved).expect("the opened directory goes");
    let gone = through("file").expect_err("a removed directory holds no file");
    assert!(
        matches!(&gone, ReadError::System(error) if error.raw_os_error() == Some(libc::ENOENT)),
        "{gone:?}"
    );
}

#[test]
fn a_read_through_an_open_directory_takes_an_empty_name_as_missing_and_an_absolute_one_from_the_root()
 {
    let scratch = Scratch::new("chaos-judges-read");
    let inner = scratch.0.join("inner");
    fs::create_dir(&inner).expect("a directory");
    written(&scratch.0, OsStr::new("beside"), b"{}");
    let opened = File::open(&inner).expect("the directory opens");
    let empty = read_regular(Some(opened.as_fd()), Path::new(""), 16).expect_err("no name");
    assert!(
        matches!(&empty, ReadError::System(error) if error.raw_os_error() == Some(libc::ENOENT)),
        "{empty:?}"
    );
    let absolute = read_regular(Some(opened.as_fd()), &scratch.0.join("beside"), 16);
    assert_eq!(absolute.expect("an absolute name"), b"{}");
}

/// The frozen `read_regular` under Python 3.9.25 reads a relative name of 4,089 and of 4,095 bytes
/// below the directory's descriptor and raises `[Errno 36] File name too long` for one of 4,097.
#[test]
fn a_relative_name_as_long_as_the_kernel_takes_reads_below_the_directory() {
    let scratch = Scratch::new("chaos-judges-read");
    written(&scratch.0, OsStr::new("a"), b"{}");
    let opened = File::open(&scratch.0).expect("the directory opens");
    for steps in [2044, 2047] {
        let name = format!("{}a", "./".repeat(steps));
        let read = read_regular(Some(opened.as_fd()), Path::new(&name), 16);
        assert_eq!(read.expect("a long relative name"), b"{}", "{steps}");
    }
    let name = format!("{}a", "./".repeat(2048));
    let long = read_regular(Some(opened.as_fd()), Path::new(&name), 16).expect_err("too long");
    let (class, words) = long.raised(&Text::from("n"), 3);
    let said = "[Errno 36] File name too long: 'n'";
    assert_eq!((class, words.to_string().as_str()), ("OSError", said));
}

/// The frozen `read_regular` under Python 3.9.25 raises `FileNotFoundError: [Errno 2] No such file
/// or directory: 'absent-name'` for a name that fails to open, and `OSError: [Errno 5] Input/output
/// error` for `/proc/self/mem`, which opens as a regular file and fails its first read; both by
/// the path and below the descriptor of `/proc/self`.
#[test]
fn a_failed_open_names_the_file_and_a_failure_behind_the_open_names_none() {
    let here = File::open("/proc/self").expect("the directory opens");
    let named = Text::from("absent-name");
    for directory in [None, Some(here.as_fd())] {
        let absent = read_regular(directory, Path::new("absent-name"), 100).expect_err("absent");
        assert!(matches!(absent, ReadError::System(_)), "{absent:?}");
        let (class, words) = absent.raised(&named, 3);
        let said = "[Errno 2] No such file or directory: 'absent-name'";
        assert_eq!(
            (class, words.to_string().as_str()),
            ("FileNotFoundError", said)
        );
    }
    for (directory, path) in [(None, "/proc/self/mem"), (Some(here.as_fd()), "mem")] {
        let unread = read_regular(directory, Path::new(path), 100).expect_err("a failed read");
        assert!(matches!(unread, ReadError::Opened(_)), "{unread:?}");
        let (class, words) = unread.raised(&Text::from(path), 3);
        let said = "[Errno 5] Input/output error";
        assert_eq!(
            (class, words.to_string().as_str()),
            ("OSError", said),
            "{path}"
        );
    }
}

#[test]
fn a_refused_reservation_for_the_bytes_read_is_a_memory_error_without_words() {
    let scratch = Scratch::new("chaos-judges-read");
    written(&scratch.0, OsStr::new("wide"), &vec![b'x'; 1 << 20]);
    let path = scratch.0.join("wide");
    let refused = crate::heap::limited(1 << 16, || read_regular(None, &path, 1 << 24));
    let refused = refused.expect_err("a refused reservation");
    assert!(matches!(refused, ReadError::Memory), "{refused:?}");
    let (class, words) = refused.raised(&Text::from("wide"), 3);
    assert_eq!((class, words.to_string().as_str()), ("MemoryError", ""));
    let read = read_regular(None, &path, 1 << 24).expect("reads");
    assert_eq!(read.len(), 1 << 20);
}

#[test]
fn a_unit_allocator_refusal_of_the_shrink_keeps_the_bytes_address_and_capacity() {
    let mut data = Vec::with_capacity(2048);
    data.extend_from_slice(b"the bytes read");
    let (address, capacity) = (data.as_ptr(), data.capacity());
    let data = crate::heap::limited(data.len() - 1, || super::fit(data))
        .expect_err("the test allocator refuses the shrink");
    assert_eq!(data.as_slice(), b"the bytes read");
    assert_eq!((data.as_ptr(), data.capacity()), (address, capacity));
    let fitted = super::fit(data).expect("the shrink fits without the limit");
    assert_eq!(fitted.as_slice(), b"the bytes read");
    assert_eq!(fitted.capacity(), fitted.len());
}

#[test]
fn the_listing_reads_each_entry_s_kind_through_the_open_descriptor() {
    use super::{Kind, listed_under};
    let scratch = Scratch::new("chaos-judges-read");
    let inner = scratch.0.join("inner");
    fs::create_dir(&inner).expect("a directory");
    written(&inner, OsStr::new("file"), b"{}");
    symlink("file", inner.join("link")).expect("a link");
    symlink("absent", inner.join("dangling")).expect("a link");
    fs::create_dir(inner.join("folder")).expect("a directory");
    fifo(&inner.join("pipe"));
    written(&inner, OsStr::from_bytes(b"not-\xff-utf8"), b"");
    let opened = File::open(&inner).expect("the directory opens");
    let moved = scratch.0.join("moved");
    fs::rename(&inner, &moved).expect("the directory moves");
    fs::create_dir(&inner).expect("another directory takes the name");
    for _ in 0..2 {
        let mut listed = listed_under(opened.as_fd()).expect("the listing");
        listed.sort_by(|left, right| left.0.cmp(&right.0));
        let names: Vec<(&[u8], Option<Kind>)> = listed
            .iter()
            .map(|(name, kind)| (name.as_bytes(), *kind))
            .collect();
        let expected: [(&[u8], Option<Kind>); 6] = [
            (b"dangling", Some(Kind::Link)),
            (b"file", Some(Kind::Regular)),
            (b"folder", Some(Kind::Other)),
            (b"link", Some(Kind::Link)),
            (b"not-\xff-utf8", Some(Kind::Regular)),
            (b"pipe", Some(Kind::Other)),
        ];
        assert_eq!(names, expected);
    }
    let file = File::open(moved.join("file")).expect("the file opens");
    let refused = listed_under(file.as_fd()).expect_err("a file is no directory");
    assert_eq!(refused.raw_os_error(), Some(libc::ENOTDIR));
    let unreserved = crate::heap::limited(4, || listed_under(opened.as_fd()));
    let kind = unreserved.map_err(|error| error.kind()).err();
    assert_eq!(kind, Some(io::ErrorKind::OutOfMemory));
}
