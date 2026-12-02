//! A case that closes a standard descriptor, lowers a limit, takes a record lock or installs a signal
//! handler runs as a role: the case starts this executable on the role's one case with a scratch
//! directory, and the role writes what it found to files in that directory.
#![cfg(target_os = "linux")]

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::thread::JoinHandleExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::{Unbuffered, emit};
use crate::paths::tests::Scratch;

const ROLE: &str = "KESTRIKE_STREAM_ROLE";
const ANSWER: &str = "KESTRIKE_STREAM_ANSWER";
const TEXT: &str = "a line of the tool\n";

type Writer = fn(BorrowedFd<'_>, &str) -> io::Result<()>;

/// Each case checks the same behavior for both writers.
const WRITERS: [(&str, Writer); 2] = [("emit", emit), ("unbuffered", unbuffered)];

fn unbuffered(stream: BorrowedFd<'_>, text: &str) -> io::Result<()> {
    let mut writer = Unbuffered(stream);
    let wrote = writer.write(text.as_bytes())?;
    assert_eq!(wrote, text.len(), "`write` returns the slice's length");
    writer.flush()
}

fn role_args(role: &str) -> [String; 3] {
    [
        "--exact".to_owned(),
        format!("stream::tests::{role}"),
        "--test-threads=1".to_owned(),
    ]
}

/// `played` starts this executable on the one case `role` with a new scratch directory and returns the
/// directory once the role has exited with success.
fn played(role: &str) -> Scratch {
    let scratch = Scratch::new("stream");
    let output = Command::new(std::env::current_exe().expect("the test executable is named"))
        .args(role_args(role))
        .env(ROLE, &scratch.0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("the role starts");
    assert!(
        output.status.success(),
        "{role}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    scratch
}

/// `playing` returns the scratch directory of a process that `played` or a role started as `role`.
fn playing(role: &str) -> Option<PathBuf> {
    let started: Vec<String> = std::env::args().skip(1).collect();
    if started != role_args(role) {
        return None;
    }
    std::env::var_os(ROLE).map(PathBuf::from)
}

fn created(path: &Path) -> File {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn noted(path: &Path, text: &str) {
    created(path)
        .write_all(text.as_bytes())
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn errno(result: io::Result<()>) -> Result<(), Option<i32>> {
    result.map_err(|error| error.raw_os_error())
}

#[test]
fn a_descriptor_opened_for_reading_or_as_a_path_returns_ebadf() {
    let scratch = Scratch::new("stream");
    let path = scratch.0.join("file");
    drop(created(&path));
    let reading = File::open(&path).expect("the file opens for reading");
    let named = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH)
        .open(&path)
        .expect("the file opens as a path");
    let writing = OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("the file opens for writing");
    for (name, write) in WRITERS {
        for refusing in [&reading, &named] {
            assert_eq!(
                errno(write(refusing.as_fd(), TEXT)),
                Err(Some(libc::EBADF)),
                "{name}"
            );
        }
        assert_eq!(errno(write(writing.as_fd(), TEXT)), Ok(()), "{name}");
    }
    assert_eq!(read(&path), TEXT.repeat(2));
}

#[test]
fn a_write_to_a_descriptor_on_a_directory_returns_ebadf() {
    let scratch = Scratch::new("stream");
    let directory = File::open(&scratch.0).expect("the directory opens for reading");
    for (name, write) in WRITERS {
        assert_eq!(
            errno(write(directory.as_fd(), TEXT)),
            Err(Some(libc::EBADF)),
            "{name}"
        );
    }
}

#[test]
fn a_closed_descriptor_takes_every_byte_and_returns_ok() {
    let scratch = played("role_with_closed_descriptors");
    assert_eq!(
        read(&scratch.0.join("result")),
        "closed Ok(()) Ok(()) Ok(()) Ok(())"
    );
}

#[test]
fn role_with_closed_descriptors() {
    let Some(scratch) = playing("role_with_closed_descriptors") else {
        return;
    };
    // SAFETY: `close` takes no pointer, and this process runs this case alone on one test thread, so
    // no other thread opens a descriptor or writes to descriptors 1 and 2 before the result is noted.
    let closed = unsafe { (libc::close(1), libc::close(2)) };
    let mut found = vec![if closed == (0, 0) { "closed" } else { "open" }.to_owned()];
    for (_, write) in WRITERS {
        found.push(format!("{:?}", write(io::stdout().as_fd(), TEXT)));
        found.push(format!("{:?}", write(io::stderr().as_fd(), TEXT)));
    }
    noted(&scratch.join("result"), &found.join(" "));
}

#[test]
fn a_write_with_no_free_descriptor_slot_puts_every_byte_in_its_file() {
    let scratch = played("role_with_no_free_descriptor_slot");
    assert_eq!(
        read(&scratch.0.join("result")),
        format!("{:?} Ok(()) Ok(())", Some(libc::EMFILE))
    );
    for (name, _) in WRITERS {
        assert_eq!(read(&scratch.0.join(name)), TEXT, "{name}");
    }
}

/// The role lowers its soft limit of open descriptors to its lowest free slot, so each slot under the
/// limit is taken: a duplication fails with `EMFILE`, and the files opened ahead of the limit stay open.
#[test]
fn role_with_no_free_descriptor_slot() {
    let Some(scratch) = playing("role_with_no_free_descriptor_slot") else {
        return;
    };
    let files = WRITERS.map(|(name, _)| created(&scratch.join(name)));
    let mut result = created(&scratch.join("result"));
    let held = (0..libc::c_int::MAX)
        // SAFETY: `fcntl` with `F_GETFD` takes a descriptor and touches no memory of the caller.
        .find(|&slot| unsafe { libc::fcntl(slot, libc::F_GETFD) } < 0)
        .expect("a slot is free");
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is one initialized `rlimit` that outlives both calls.
    let soft = unsafe {
        assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit), 0);
        let soft = limit.rlim_cur;
        limit.rlim_cur = libc::rlim_t::try_from(held).expect("a slot's number is a limit");
        assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &limit), 0);
        soft
    };
    // SAFETY: `fcntl` with `F_DUPFD` takes a descriptor and an integer and touches no memory of the
    // caller.
    let duplicate = unsafe { libc::fcntl(files[0].as_raw_fd(), libc::F_DUPFD, 0) };
    let refused = if duplicate < 0 {
        io::Error::last_os_error().raw_os_error()
    } else {
        None
    };
    let wrote: Vec<String> = WRITERS
        .iter()
        .zip(&files)
        .map(|((_, write), file)| format!("{:?}", write(file.as_fd(), TEXT)))
        .collect();
    limit.rlim_cur = soft;
    // SAFETY: `limit` is one initialized `rlimit` that outlives the call.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) }, 0);
    write!(result, "{refused:?} {}", wrote.join(" ")).expect("the result is written");
}

#[test]
fn a_record_lock_on_the_streams_file_stands_behind_a_write() {
    let scratch = played("role_that_holds_a_record_lock");
    assert_eq!(
        read(&scratch.0.join("result")),
        "locked Ok(()) held Ok(()) held free"
    );
}

/// `whole_file_lock` is a write lock from the file's start to its end, whatever its length.
fn whole_file_lock() -> libc::flock {
    // SAFETY: all-zero bytes are a valid `flock`.
    let mut lock: libc::flock = unsafe { std::mem::zeroed() };
    lock.l_type = libc::c_short::try_from(libc::F_WRLCK).expect("the lock type fits");
    lock.l_whence = libc::c_short::try_from(libc::SEEK_SET).expect("the origin fits");
    lock
}

/// `holder` starts the asking role in a process of its own and returns `held` where that process finds
/// this one holding a lock on the scratch file, and the role's answer otherwise.
fn holder(scratch: &Path, answer: &str) -> String {
    let status = Command::new(std::env::current_exe().expect("the test executable is named"))
        .args(role_args("role_that_asks_who_holds_the_lock"))
        .env(ROLE, scratch)
        .env(ANSWER, answer)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("the asking role starts");
    assert!(status.success(), "{answer}: {status}");
    let found = read(&scratch.join(answer));
    if found == format!("held by {}", std::process::id()) {
        return "held".to_owned();
    }
    found
}

/// The role locks its file, writes to the file through each writer and has a second process ask for
/// the lock's holder behind each write. The last answer is the control: behind the close of a duplicate
/// of the descriptor the second process finds the file free.
#[test]
fn role_that_holds_a_record_lock() {
    let Some(scratch) = playing("role_that_holds_a_record_lock") else {
        return;
    };
    let file = created(&scratch.join("locked"));
    // SAFETY: `fcntl` with `F_SETLK` reads the one `flock`, which outlives the call.
    let locked = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &whole_file_lock()) };
    let mut found = vec![if locked == 0 { "locked" } else { "unlocked" }.to_owned()];
    for (name, write) in WRITERS {
        found.push(format!("{:?}", write(file.as_fd(), TEXT)));
        found.push(holder(&scratch, name));
    }
    drop(
        file.as_fd()
            .try_clone_to_owned()
            .expect("the descriptor duplicates"),
    );
    found.push(holder(&scratch, "duplicate"));
    noted(&scratch.join("result"), &found.join(" "));
}

#[test]
fn role_that_asks_who_holds_the_lock() {
    let Some(scratch) = playing("role_that_asks_who_holds_the_lock") else {
        return;
    };
    let Some(answer) = std::env::var_os(ANSWER) else {
        return;
    };
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(scratch.join("locked"))
        .expect("the locked file opens");
    let mut lock = whole_file_lock();
    // SAFETY: `fcntl` with `F_GETLK` reads and writes the one `flock`, which outlives the call.
    let asked = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut lock) };
    let found = if asked != 0 {
        format!("unknown: {}", io::Error::last_os_error())
    } else if libc::c_int::from(lock.l_type) == libc::F_UNLCK {
        "free".to_owned()
    } else {
        format!("held by {}", lock.l_pid)
    };
    noted(&scratch.join(answer), &found);
}

#[test]
fn a_text_longer_than_a_pipes_room_arrives_whole_behind_a_short_write_and_eintr() {
    let scratch = played("role_with_an_interrupted_write");
    assert_eq!(
        read(&scratch.0.join("result")),
        "installed; 2 Ok(()) true; 2 Ok(()) true"
    );
}

static SIGNALS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn counted(_signal: libc::c_int) {
    SIGNALS.fetch_add(1, Ordering::SeqCst);
}

/// `interrupted` writes a text of four times a pipe's room with `write` on a thread of its own and
/// sends that thread SIGUSR1 twice. The first signal goes out once the pipe is full: the thread's
/// `write(2)` has put a pipe's room of bytes and returns that count, a short write. The second goes out
/// once the handler has run and the thread sleeps again: its next `write(2)` has put no byte and returns
/// `EINTR`. `interrupted` then reads the pipe to its end in pieces of 1,000 bytes and returns the count
/// of signals handled, the result of `write` and whether the bytes read are the text.
fn interrupted(write: Writer) -> String {
    let (mut reader, writer) = io::pipe().expect("a pipe opens");
    // SAFETY: `fcntl` with `F_GETPIPE_SZ` takes a descriptor and touches no memory of the caller.
    let room = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_GETPIPE_SZ) };
    let room = usize::try_from(room).expect("the pipe reports its room");
    let text: String = (0..room * 4)
        .map(|at| char::from(b'a' + u8::try_from(at % 23).expect("a remainder of 23 fits")))
        .collect();
    let (sent, before) = (text.clone(), SIGNALS.load(Ordering::SeqCst));
    let (named, name) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        // SAFETY: `gettid` takes no argument and touches no memory of the caller.
        let _ = named.send(unsafe { libc::gettid() });
        let result = write(writer.as_fd(), &sent);
        drop(writer);
        result
    });
    let id = name.recv().expect("the writer names its thread");
    let deadline = Instant::now() + Duration::from_secs(60);
    let wait = |ready: &dyn Fn() -> bool| {
        while !ready() && !thread.is_finished() {
            assert!(Instant::now() < deadline, "the writer reaches its wait");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let full = || {
        let mut held: libc::c_int = 0;
        // SAFETY: `ioctl` with `FIONREAD` writes one `c_int`, which outlives the call.
        let asked = unsafe { libc::ioctl(reader.as_raw_fd(), libc::FIONREAD, &mut held) };
        asked == 0 && usize::try_from(held) == Ok(room)
    };
    let asleep = || {
        fs::read_to_string(format!("/proc/self/task/{id}/stat"))
            .ok()
            .and_then(|stat| {
                stat.rsplit_once(") ")
                    .map(|(_, state)| state.starts_with('S'))
            })
            .unwrap_or(false)
    };
    let signal = || {
        if !thread.is_finished() {
            // SAFETY: the thread is not joined, so its handle names it, and `pthread_kill` touches no
            // memory of the caller.
            unsafe { libc::pthread_kill(thread.as_pthread_t(), libc::SIGUSR1) };
        }
    };
    let handled = |count: usize| SIGNALS.load(Ordering::SeqCst) == before + count;
    wait(&full);
    signal();
    wait(&|| handled(1) && asleep());
    signal();
    wait(&|| handled(2));
    let (mut taken, mut piece) = (Vec::new(), [0_u8; 1000]);
    loop {
        let count = reader.read(&mut piece).expect("the pipe reads");
        if count == 0 {
            break;
        }
        taken.extend_from_slice(&piece[..count]);
    }
    let result = thread.join().expect("the writer returns");
    let signals = SIGNALS.load(Ordering::SeqCst) - before;
    format!("{signals} {result:?} {}", taken == text.as_bytes())
}

#[test]
fn role_with_an_interrupted_write() {
    let Some(scratch) = playing("role_with_an_interrupted_write") else {
        return;
    };
    // SAFETY: all-zero bytes are a valid `sigaction`, and `sigemptyset` initializes its mask. The handler
    // adds to an atomic, which is async-signal-safe. `sigaction` reads the action, which outlives the
    // call, and accepts a null old action.
    let installed = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = counted as extern "C" fn(libc::c_int) as libc::sighandler_t;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGUSR1, &action, std::ptr::null_mut())
    };
    let mut found = vec![
        if installed == 0 {
            "installed"
        } else {
            "refused"
        }
        .to_owned(),
    ];
    for (_, write) in WRITERS {
        found.push(interrupted(write));
    }
    noted(&scratch.join("result"), &found.join("; "));
}

#[test]
fn a_write_past_the_soft_file_size_limit_keeps_its_first_bytes_and_returns_efbig() {
    let scratch = played("role_past_the_file_size_limit");
    assert_eq!(
        read(&scratch.0.join("result")),
        format!("Ok(()) {0:?} {0:?}", Err::<(), _>(Some(libc::EFBIG)))
    );
    for (name, _) in WRITERS {
        assert_eq!(read(&scratch.0.join(name)), TEXT[..4], "{name}");
    }
}

/// The role catches SIGXFSZ and lowers its soft file size limit to four bytes. A write of a longer
/// text puts four bytes, a short write, and its next `write(2)` fails with `EFBIG`.
#[test]
fn role_past_the_file_size_limit() {
    let Some(scratch) = playing("role_past_the_file_size_limit") else {
        return;
    };
    let caught = super::catch_file_size_signal();
    let files = WRITERS.map(|(name, _)| created(&scratch.join(name)));
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is one initialized `rlimit` that outlives both calls.
    let soft = unsafe {
        assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit), 0);
        let soft = limit.rlim_cur;
        limit.rlim_cur = 4;
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
        soft
    };
    let wrote: Vec<String> = WRITERS
        .iter()
        .zip(&files)
        .map(|((_, write), file)| format!("{:?}", errno(write(file.as_fd(), TEXT))))
        .collect();
    limit.rlim_cur = soft;
    // SAFETY: `limit` is one initialized `rlimit` that outlives the call.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) }, 0);
    noted(
        &scratch.join("result"),
        &format!("{caught:?} {}", wrote.join(" ")),
    );
}
