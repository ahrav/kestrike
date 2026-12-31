use std::ffi::CString;
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use super::{Access, FileError, key, passed, read, read_passed, shape, trusted};
use crate::fixture::Scratch;

fn mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

type Word = libc::c_long;
const UNSHARE: Word = libc::CLOSE_RANGE_UNSHARE as Word;
const LAST: Word = libc::c_uint::MAX as Word;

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
    let walk = read_passed(Path::new("input"), 4, Access::Readable).map(drop);
    assert!(matches!(walk, Err(FileError::Relative)), "{walk:?}");
    let walk = passed(Path::new("input")).map(drop);
    assert!(matches!(walk, Err(FileError::Relative)), "{walk:?}");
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
pub(crate) fn data_opened(path: &Path, act: impl FnOnce()) -> bool {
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
        // SAFETY: the C library's `syscall` reads six long words behind the call's number, and the kernel reads
        // the first three as integers. On success, `CLOSE_RANGE_UNSHARE` gives the calling thread a private
        // descriptor table that retains only the descriptors open below 3.
        let own = unsafe {
            libc::syscall(
                libc::SYS_close_range,
                3 as Word,
                LAST,
                UNSHARE,
                0 as Word,
                0 as Word,
                0 as Word,
            )
        };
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
///
/// During mount activity, a lookup through exactly 40 symbolic links can return `ELOOP`.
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
    assert!((0..1_000).any(|_| fs::metadata(forty).is_ok()));
    assert!((0..1_000).any(|_| passed(forty).is_ok()));
    let kernel = fs::metadata(next).unwrap_err();
    assert_eq!(kernel.raw_os_error(), Some(libc::ELOOP));
    let walk = passed(next).map(drop);
    assert!(
        matches!(&walk, Err(FileError::Io(error)) if error.raw_os_error() == Some(libc::ELOOP)),
        "{walk:?}"
    );
}

/// The kernel takes a path of at most 4,095 bytes: `fs::metadata` reads the file by a spelling of that length,
/// padded with separators at its start, and answers `ENAMETOOLONG` for one byte more. Each tick rereads the
/// directory file by its configured path, so the walk refuses the same spelling the kernel refuses.
#[test]
fn a_walk_takes_a_path_of_4095_bytes_and_refuses_one_of_4096_as_the_kernel_does() {
    let scratch = Scratch::new("spelled");
    let input = scratch.write("input", "abcd");
    let spelled = |length: usize| {
        let name = input.as_os_str().as_bytes();
        let mut bytes = vec![b'/'; length - name.len()];
        bytes.extend_from_slice(name);
        PathBuf::from(std::ffi::OsString::from_vec(bytes))
    };
    let (fits, long) = (spelled(4095), spelled(4096));
    assert!(fs::metadata(&fits).is_ok());
    assert!(passed(&fits).is_ok());
    let (bytes, _) = read_passed(&fits, 4, Access::Readable).unwrap();
    assert_eq!(bytes, b"abcd");
    let kernel = fs::metadata(&long).unwrap_err();
    assert_eq!(kernel.raw_os_error(), Some(libc::ENAMETOOLONG));
    for walk in [
        passed(&long).map(drop),
        read_passed(&long, 4, Access::Readable).map(drop),
    ] {
        assert!(
            matches!(&walk, Err(FileError::Io(error)) if error.raw_os_error() == Some(libc::ENAMETOOLONG)),
            "{walk:?}"
        );
    }
}

/// `..` behind a link to a directory names that directory's parent, where the kernel stands, and not the
/// directory that holds the link. The link's target is relative, and a file of the same name with other bytes
/// stands beside the link. The walk reads the file the kernel reads.
#[test]
fn a_walk_takes_the_parent_of_a_link_s_target_as_the_kernel_does() {
    let scratch = Scratch::new("parent");
    let beside = scratch.write("input", "near");
    fs::create_dir_all(scratch.path().join("far/inner")).unwrap();
    let far = scratch.path().join("far/input");
    fs::write(&far, "away").unwrap();
    mode(&far, 0o600);
    symlink("far/inner", scratch.path().join("link")).unwrap();
    let path = scratch.path().join("link/../input");
    assert_eq!(fs::read(&path).unwrap(), b"away");
    let (bytes, _) = read_passed(&path, 4, Access::Readable).unwrap();
    assert_eq!(bytes, b"away");
    assert_eq!(fs::read(beside).unwrap(), b"near");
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

thread_local! {
    pub(super) static AS_USER: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

#[test]
fn a_read_refuses_an_input_that_a_third_user_owns() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new("third-user");
    let path = scratch.write("input", "abcd");
    let owner = fs::metadata(&path).unwrap().uid();
    if owner == 0 {
        let reason = "root owns the case's file, and every user trusts a file of root's";
        return crate::state::tests::not_run(reason);
    }
    let accesses = [Access::Readable, Access::Private];
    for access in accesses {
        assert_eq!(
            read(&path, 4, access).unwrap(),
            b"abcd",
            "premise: the file's owner reads it under {access:?}"
        );
    }
    let third = owner.checked_add(1).unwrap_or(1);
    AS_USER.set(Some(third));
    let refused = accesses.map(|access| read(&path, 4, access));
    AS_USER.set(None);
    for (access, refused) in accesses.into_iter().zip(refused) {
        assert!(
            matches!(refused, Err(FileError::Owner)),
            "{access:?}, read as user {third} of a file that user {owner} owns: {refused:?}"
        );
    }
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

/// A data error that can quote a value reads as its kind at the place the parser names, and no kind holds the
/// parser's own words for it, which the runbooks read as the mark of a line that can quote a value. Each
/// column is the last byte of the refused value: the closing quote of a string, the last digit of a number.
#[test]
fn a_data_error_reads_as_its_kind_and_holds_none_of_the_parser_s_words_for_it() {
    #[derive(Debug, serde::Deserialize)]
    enum Word {
        One,
    }
    #[derive(Debug, serde::Deserialize)]
    struct Probe {
        word: Word,
        count: u8,
    }
    let cases = [
        (
            r#"{"word": "0f1e", "count": 1}"#,
            "a word its field does not take at line 1 column 15",
        ),
        (
            r#"{"word": "One", "count": "0f1e"}"#,
            "a value of the wrong type at line 1 column 31",
        ),
        (
            r#"{"word": "One", "count": 256}"#,
            "a value its field does not take at line 1 column 28",
        ),
        (
            r#"{"word": "One", "count": -1}"#,
            "a value its field does not take at line 1 column 27",
        ),
    ];
    for (text, expected) in cases {
        let error = serde_json::from_str::<Probe>(text).unwrap_err();
        for names in [false, true] {
            let shaped = shape(&error, names);
            assert_eq!(shaped, expected, "{text}");
            for word in ["invalid type", "invalid value", "unknown variant"] {
                assert!(!shaped.contains(word), "{text}: {shaped}");
            }
        }
    }
    let read = serde_json::from_str::<Probe>(r#"{"word": "One", "count": 1}"#).unwrap();
    assert!(matches!(read.word, Word::One) && read.count == 1);
}
