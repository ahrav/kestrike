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
        assert!(matches!(refused, ReadError::Irregular(_)), "{refused:?}");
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
