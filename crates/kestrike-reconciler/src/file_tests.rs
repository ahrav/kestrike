use std::ffi::CString;
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use super::{Access, FileError, key, passed, read, read_passed, trusted};
use crate::fixture::Scratch;

fn mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

const UNSHARE: libc::c_uint = libc::CLOSE_RANGE_UNSHARE;

#[test]
fn a_file_of_the_limit_reads_and_one_byte_more_is_too_large() {
    let scratch = Scratch::new("limit");
    let path = scratch.write("input", "abcd");
    assert_eq!(read(&path, 4, Access::Readable).unwrap(), b"abcd");
    assert!(matches!(
        read(&path, 3, Access::Readable),
        Err(FileError::TooLarge(3))
    ));
}

#[test]
fn a_relative_path_and_a_directory_are_refused() {
    let scratch = Scratch::new("shape");
    assert!(matches!(
        read(Path::new("input"), 4, Access::Readable),
        Err(FileError::Relative)
    ));
    assert!(matches!(
        read(scratch.path(), 4, Access::Readable),
        Err(FileError::NotRegular)
    ));
}

/// `O_NONBLOCK` opens a FIFO with no writer at once, so the type check refuses it without the read waiting. The
/// five-second timeout turns a blocking FIFO open into a test failure.
#[test]
fn a_fifo_without_a_writer_is_refused_at_once() {
    let scratch = Scratch::new("fifo");
    let path = scratch.path().join("fifo");
    let name = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (send, receive) = mpsc::channel();
    let reader = path.clone();
    std::thread::spawn(move || {
        let _ = send.send(read(&reader, 4, Access::Readable));
    });
    let result = receive
        .recv_timeout(Duration::from_secs(5))
        .expect("the read of a FIFO without a writer returns within 5 s");
    assert!(matches!(result, Err(FileError::NotRegular)), "{result:?}");
}

/// Whether an inotify watch on `path` receives `IN_OPEN` while `act` runs. The kernel queues `IN_OPEN` for an
/// open of the watched inode for reading or writing; an `O_PATH` pin takes a reference to the inode alone.
fn data_opened(path: &Path, act: impl FnOnce()) -> bool {
    // SAFETY: `inotify_init1` takes flags alone.
    let watch = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    assert!(watch >= 0, "{}", io::Error::last_os_error());
    // SAFETY: a nonnegative result is a new descriptor that no other value owns.
    let watch = unsafe { OwnedFd::from_raw_fd(watch) };
    let name = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated path that outlives the call, and `watch` is an open inotify descriptor.
    let added = unsafe { libc::inotify_add_watch(watch.as_raw_fd(), name.as_ptr(), libc::IN_OPEN) };
    assert!(added >= 0, "{}", io::Error::last_os_error());
    act();
    let mut events = [0; 4096];
    match io::Read::read(&mut fs::File::from(watch), &mut events) {
        Ok(read) => read > 0,
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => false,
        Err(error) => panic!("the watch's read: {error}"),
    }
}

/// A writer's open of a FIFO waits for a data open of its read end, so a read that makes none leaves a waiting
/// writer blocked. The watch reports the case's own read open of the FIFO, and none while `read` refuses it.
#[test]
fn a_fifo_is_refused_with_no_data_open_so_a_waiting_writer_stays_blocked() {
    let scratch = Scratch::new("fifo-writer");
    let path = scratch.path().join("fifo");
    let name = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let mut reader = fs::OpenOptions::new();
    reader.read(true).custom_flags(libc::O_NONBLOCK);
    let control = data_opened(&path, || drop(reader.open(&path).unwrap()));
    assert!(control, "the watch reports a data open of the FIFO");
    let mut result = None;
    let opened = data_opened(&path, || result = Some(read(&path, 4, Access::Readable)));
    assert!(
        matches!(result, Some(Err(FileError::NotRegular))),
        "{result:?}"
    );
    assert!(!opened, "the read opened the FIFO for data");
}

/// `read` must reopen the pin through the calling thread's descriptor table. The reader thread has a table of
/// its own, in which it fills every number below the one where the leader's table holds a second file, so the
/// pin takes that number: a reopen through the leader's table reaches the second file.
#[test]
fn a_thread_with_its_own_descriptor_table_reads_the_file_its_path_names() {
    let scratch = Scratch::new("own-table");
    let path = scratch.write("input", "abcd");
    let decoy = fs::File::open(scratch.write("decoy", "wxyz")).unwrap();
    let (number, numbered) = mpsc::channel();
    let (placed, place) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        // SAFETY: `close_range` takes integers alone. On success, `CLOSE_RANGE_UNSHARE` gives the calling
        // thread a private descriptor table that retains only the descriptors open below 3.
        let own = unsafe { libc::syscall(libc::SYS_close_range, 3_u32, u32::MAX, UNSHARE) };
        assert_eq!(own, 0, "{}", io::Error::last_os_error());
        let lowest_free = || fs::File::open("/dev/null").unwrap().as_raw_fd();
        number.send(lowest_free()).unwrap();
        let second = place.recv().unwrap();
        let mut below = Vec::new();
        while lowest_free() < second {
            below.push(fs::File::open("/dev/null").unwrap());
        }
        assert_eq!(
            lowest_free(),
            second,
            "the pin takes the number of the second file"
        );
        read(&path, 4, Access::Readable)
    });
    let free = numbered.recv().unwrap();
    // SAFETY: `decoy` is an open descriptor, and `F_DUPFD_CLOEXEC` takes an integer argument.
    let held = unsafe { libc::fcntl(decoy.as_raw_fd(), libc::F_DUPFD_CLOEXEC, free) };
    assert!(held >= free, "{}", io::Error::last_os_error());
    // SAFETY: `fcntl` returned `held` as a new descriptor that no other value owns.
    let held = unsafe { OwnedFd::from_raw_fd(held) };
    placed.send(held.as_raw_fd()).unwrap();
    let result = reader.join().unwrap();
    drop(held);
    assert_eq!(result.unwrap(), b"abcd");
}

/// A writer renames a new file over the path without pause, as an operator's `mv` of a new directory file
/// does once. Each read returns one of the two files whole. A read that opens the path and then resolves it a
/// second time finds the other file at the second end and fails.
#[test]
fn a_file_renamed_over_the_path_during_a_read_reads_as_one_of_the_two_files() {
    let scratch = Scratch::new("renamed");
    let path = scratch.write("input", "old!");
    let stop = AtomicBool::new(false);
    let reads = std::thread::scope(|scope| {
        scope.spawn(|| {
            for turn in 0.. {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                scratch.write("input", ["new!", "old!"][turn % 2]);
            }
        });
        let reads: Vec<_> = (0..2000)
            .map(|_| read_passed(&path, 4, Access::Readable).map(|(bytes, _)| bytes))
            .collect();
        stop.store(true, Ordering::Relaxed);
        reads
    });
    for (turn, read) in reads.into_iter().enumerate() {
        let bytes = read.unwrap_or_else(|error| panic!("read {turn}: {error}"));
        assert!(
            bytes == b"old!" || bytes == b"new!",
            "read {turn}: {bytes:?}"
        );
    }
}

/// The kernel refuses `..` behind a name that is no directory, and a link whose target ends in a separator
/// behind such a name, with `ENOTDIR`; `fs::metadata` shows it for each path. The walk refuses each the same
/// way.
#[test]
fn a_walk_fails_as_the_kernel_does_where_a_name_it_passes_is_no_directory() {
    let scratch = Scratch::new("no-directory");
    let input = scratch.write("input", "abcd");
    let link = scratch.path().join("link");
    symlink("input/", &link).unwrap();
    for path in [input.join("..").join("input"), link] {
        let kernel = fs::metadata(&path).unwrap_err();
        assert_eq!(kernel.kind(), io::ErrorKind::NotADirectory, "{path:?}");
        let walk = passed(&path).map(drop);
        assert!(
            matches!(&walk, Err(FileError::Io(error)) if error.kind() == io::ErrorKind::NotADirectory),
            "{path:?}: {walk:?}"
        );
    }
}

/// The kernel follows 40 symbolic links in one resolution and answers `ELOOP` at the next; `fs::metadata` shows
/// both for a chain of links that ends at a file. The walk has the same bound.
#[test]
fn a_walk_follows_forty_links_and_fails_at_the_next_as_the_kernel_does() {
    let scratch = Scratch::new("links");
    let mut last = scratch.write("input", "abcd");
    let mut chain = Vec::new();
    for number in 1..=41 {
        let link = scratch.path().join(format!("link-{number}"));
        symlink(&last, &link).unwrap();
        chain.push(link.clone());
        last = link;
    }
    let (forty, next) = (&chain[39], &chain[40]);
    assert!(fs::metadata(forty).is_ok());
    assert!(passed(forty).is_ok());
    let kernel = fs::metadata(next).unwrap_err();
    assert_eq!(kernel.raw_os_error(), Some(libc::ELOOP));
    let walk = passed(next).map(drop);
    assert!(
        matches!(&walk, Err(FileError::Io(error)) if error.raw_os_error() == Some(libc::ELOOP)),
        "{walk:?}"
    );
}

/// Five relative links, each over four directories whose names are 240 bytes long: the path names the five
/// links and a file, and the directories it passes spell 5 * 4 * 241 = 4,820 bytes, above the 4,095 bytes the
/// kernel takes in one path. The kernel opens the file, since it resolves a name at a time, and so does the
/// read.
#[test]
fn a_short_path_whose_resolved_spelling_passes_the_kernel_s_path_limit_reads() {
    let scratch = Scratch::new("long");
    let mut path = scratch.path().to_owned();
    for level in 0..5 {
        let target: PathBuf = (0..4)
            .map(|part| format!("{level}{part}").repeat(120))
            .collect();
        fs::create_dir_all(path.join(&target)).unwrap();
        path.push("l");
        symlink(&target, &path).unwrap();
    }
    path.push("input");
    fs::write(&path, "abcd").unwrap();
    mode(&path, 0o600);
    assert_eq!(fs::read(&path).unwrap(), b"abcd");
    let (bytes, _) = read_passed(&path, 4, Access::Readable).unwrap();
    assert_eq!(bytes, b"abcd");
}

/// A file system can give a removed directory's inode number to a later one, so a walk's result holds each
/// directory it passed open, and the numbers the guard compares stay that directory's own. The process's
/// descriptor table shows the held directory while the result lives and no longer behind its drop.
#[test]
fn a_walk_s_result_holds_each_directory_it_passed_open_until_it_drops() {
    let scratch = Scratch::new("held");
    let within = scratch.path().join("within");
    fs::create_dir(&within).unwrap();
    let input = within.join("input");
    fs::write(&input, "abcd").unwrap();
    let held = || {
        let table = fs::read_dir("/proc/self/fd").unwrap().flatten();
        let mut targets = table.filter_map(|descriptor| fs::read_link(descriptor.path()).ok());
        targets.any(|target| target == within)
    };
    assert!(!held());
    let walk = passed(&input).unwrap();
    assert!(held());
    drop(walk);
    assert!(!held());
}

#[test]
fn an_input_others_may_write_is_refused_and_a_key_file_must_be_private() {
    let scratch = Scratch::new("modes");
    let path = scratch.write("input", "abcd");
    mode(&path, 0o644);
    assert_eq!(read(&path, 4, Access::Readable).unwrap(), b"abcd");
    assert!(matches!(
        read(&path, 4, Access::Private),
        Err(FileError::Shared)
    ));
    mode(&path, 0o620);
    assert!(matches!(
        read(&path, 4, Access::Readable),
        Err(FileError::Writable)
    ));
    mode(&path, 0o602);
    assert!(matches!(
        read(&path, 4, Access::Readable),
        Err(FileError::Writable)
    ));
    mode(&path, 0o600);
    assert_eq!(read(&path, 4, Access::Private).unwrap(), b"abcd");
}

#[test]
fn an_input_of_root_or_the_process_user_is_trusted_and_one_of_a_third_user_is_not() {
    assert!(trusted(0, 1000));
    assert!(trusted(1000, 1000));
    assert!(!trusted(1001, 1000));
}

#[test]
fn a_key_is_64_lowercase_hexadecimal_digits() {
    let digits = "0f".repeat(32);
    assert_eq!(key(&digits), Some([0x0f; 32]));
    assert_eq!(key(&digits.to_uppercase()), None);
    assert_eq!(key(&digits[..62]), None);
    assert_eq!(key(&format!("{digits}0")), None);
    assert_eq!(key(&"0g".repeat(32)), None);
}

/// Distinct expected bytes expose any reordering; asymmetric digit pairs expose reversed nibble order.
#[test]
fn a_key_decodes_each_digit_pair_to_the_byte_at_its_position() {
    let digits: String = (0u8..32)
        .map(|byte| format!("{:02x}", byte * 7 + 3))
        .collect();
    let expected: [u8; 32] = std::array::from_fn(|at| at as u8 * 7 + 3);
    assert_eq!(key(&digits), Some(expected));
}
