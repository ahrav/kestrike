//! A case that closes a standard descriptor, lowers a limit, takes a record lock or installs a signal
//! handler runs as a role: the case starts this executable on the role's one case with a scratch
//! directory, and the role writes what it found to files in that directory.
#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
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
    writer.write_all(text.as_bytes())?;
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
/// directory once the role has exited with success. The role gets `SIGKILL` where it runs past 120 s.
fn played(role: &str) -> Scratch {
    let scratch = Scratch::new("stream");
    let mut command = Command::new(std::env::current_exe().expect("the test executable is named"));
    command.args(role_args(role)).env(ROLE, &scratch.0);
    let output = crate::restart::bounded(command, Duration::from_secs(120));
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

fn errno<T>(result: io::Result<T>) -> Result<T, Option<i32>> {
    result.map_err(|error| error.raw_os_error())
}

#[derive(Clone, Copy)]
enum Limit {
    Descriptors,
    FileSize,
}

/// `RLIM64_INFINITY` means unlimited for either the soft or the hard limit.
///
/// # Panics
///
/// `limits` panics if `setrlimit64` or `getrlimit64` fails.
fn limits(which: Limit, set: Option<libc::rlimit64>) -> libc::rlimit64 {
    let resource = match which {
        Limit::Descriptors => libc::RLIMIT_NOFILE,
        Limit::FileSize => libc::RLIMIT_FSIZE,
    };
    let mut held = libc::rlimit64 {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: each call takes one initialized `rlimit64` that outlives it.
    let (set, read) = unsafe {
        let set = set.map_or(0, |set| libc::setrlimit64(resource, &set));
        (set, libc::getrlimit64(resource, &mut held))
    };
    assert_eq!((set, read), (0, 0), "{}", io::Error::last_os_error());
    held
}

/// `soft_limit` sets the soft limit of `which` to `soft` and returns the soft limit it replaced.
fn soft_limit(which: Limit, soft: u64) -> u64 {
    let held = limits(which, None);
    let lowered = libc::rlimit64 {
        rlim_cur: soft,
        ..held
    };
    limits(which, Some(lowered));
    held.rlim_cur
}

/// `no_free_slot` lowers the soft limit of open descriptors to the process's lowest free slot, so each
/// slot under the limit is taken and the descriptors opened ahead of the call stay open. It returns the
/// soft limit it replaced and the error number of one duplication of descriptor 0 behind the change.
fn no_free_slot() -> (u64, Option<i32>) {
    let held = (0..libc::c_int::MAX)
        // SAFETY: `fcntl` with `F_GETFD` takes a descriptor and touches no memory of the caller.
        .find(|&slot| unsafe { libc::fcntl(slot, libc::F_GETFD) } < 0)
        .expect("a slot is free");
    let held = u64::try_from(held).expect("a slot's number is a limit");
    let replaced = soft_limit(Limit::Descriptors, held);
    // SAFETY: `fcntl` with `F_DUPFD` takes a descriptor and an integer and touches no memory of the
    // caller.
    let duplicate = unsafe { libc::fcntl(0, libc::F_DUPFD, 0) };
    let refused = if duplicate < 0 {
        io::Error::last_os_error().raw_os_error()
    } else {
        None
    };
    (replaced, refused)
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
        format!("closed Ok(()) Ok(()) Ok(()) Ok(()) Ok({})", TEXT.len())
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
    let direct = Unbuffered(io::stdout().as_fd()).write(TEXT.as_bytes());
    found.push(format!("{direct:?}"));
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

/// The role calls `no_free_slot` behind the opens of its files: a duplication fails with `EMFILE`, and
/// each writer puts its text into a file opened ahead of the limit.
#[test]
fn role_with_no_free_descriptor_slot() {
    let Some(scratch) = playing("role_with_no_free_descriptor_slot") else {
        return;
    };
    let files = WRITERS.map(|(name, _)| created(&scratch.join(name)));
    let mut result = created(&scratch.join("result"));
    let (soft, refused) = no_free_slot();
    let wrote: Vec<String> = WRITERS
        .iter()
        .zip(&files)
        .map(|((_, write), file)| format!("{:?}", write(file.as_fd(), TEXT)))
        .collect();
    soft_limit(Limit::Descriptors, soft);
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

/// The role inherits the starter's signal mask, which blocks SIGUSR1, and the role's `blocked` says
/// that the role unblocked the signal itself.
#[test]
fn a_text_longer_than_a_pipes_room_arrives_whole_behind_a_short_write_and_eintr() {
    let blocked = sigusr1(libc::SIG_BLOCK);
    let scratch = played("role_with_an_interrupted_write");
    if !blocked {
        sigusr1(libc::SIG_UNBLOCK);
    }
    assert_eq!(
        read(&scratch.0.join("result")),
        "installed blocked; 2 Ok(()) true; 2 Ok(()) true"
    );
}

/// `sigusr1` applies `how` to SIGUSR1 in the calling thread's signal mask and returns whether the mask
/// held the signal before the call.
fn sigusr1(how: libc::c_int) -> bool {
    // SAFETY: all-zero bytes are a valid `sigset_t`, and `sigemptyset` initializes each set.
    // `pthread_sigmask` reads `set` and writes `old`, and both outlive the call.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        let mut old: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigemptyset(&mut old);
        libc::sigaddset(&mut set, libc::SIGUSR1);
        assert_eq!(libc::pthread_sigmask(how, &set, &mut old), 0);
        libc::sigismember(&old, libc::SIGUSR1) == 1
    }
}

static SIGNALS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn counted(_signal: libc::c_int) {
    SIGNALS.fetch_add(1, Ordering::SeqCst);
}

/// `interrupted` writes a text of four times a pipe's room with `write` on a thread of its own and
/// sends that thread SIGUSR1 twice. The first signal goes out once the pipe is full: the thread's
/// `write(2)` has put a pipe's room of bytes and returns that count, a short write. The second goes out
/// once the handler has run and the thread sleeps again: its next `write(2)` has put no byte and returns
/// `EINTR`. `interrupted` then reads up to 1,000 bytes at a time until EOF or until the reader has
/// collected more bytes than the text, closes the reader and returns the count of signals handled, the
/// result of `write` and whether the bytes read are the text.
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
            assert!(
                Instant::now() < deadline,
                "the writer reaches its wait, which /proc/self/task/{id}/stat shows"
            );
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
    while taken.len() <= text.len() {
        let most = piece.len().min(text.len() + 1 - taken.len());
        let count = reader.read(&mut piece[..most]).expect("the pipe reads");
        if count == 0 {
            break;
        }
        taken.extend_from_slice(&piece[..count]);
    }
    drop(reader);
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
    let blocked = sigusr1(libc::SIG_UNBLOCK);
    let mut found = vec![format!(
        "{} {}",
        if installed == 0 {
            "installed"
        } else {
            "refused"
        },
        if blocked { "blocked" } else { "open" }
    )];
    for (_, write) in WRITERS {
        found.push(interrupted(write));
    }
    noted(&scratch.join("result"), &found.join("; "));
}

#[test]
fn a_write_past_the_soft_file_size_limit_keeps_its_first_bytes_and_returns_efbig() {
    let scratch = played("role_past_the_file_size_limit");
    let refused = Err::<(), _>(Some(libc::EFBIG));
    assert_eq!(
        read(&scratch.0.join("result")),
        format!("Ok(()) {refused:?} {refused:?} Ok(4) {refused:?}")
    );
    for name in ["emit", "unbuffered", "direct"] {
        assert_eq!(read(&scratch.0.join(name)), TEXT[..4], "{name}");
    }
}

/// The role catches SIGXFSZ and lowers its soft file size limit to four bytes. A whole write of a
/// longer text puts four bytes and returns `EFBIG`. One `write` of `Unbuffered` returns 4, the count
/// of that call, and `write_all` of the rest returns `EFBIG` with the file still at four bytes.
#[test]
fn role_past_the_file_size_limit() {
    let Some(scratch) = playing("role_past_the_file_size_limit") else {
        return;
    };
    let caught = super::catch_file_size_signal();
    let files = WRITERS.map(|(name, _)| created(&scratch.join(name)));
    let direct = created(&scratch.join("direct"));
    let soft = soft_limit(Limit::FileSize, 4);
    let mut wrote: Vec<String> = WRITERS
        .iter()
        .zip(&files)
        .map(|((_, write), file)| format!("{:?}", errno(write(file.as_fd(), TEXT))))
        .collect();
    let mut writer = Unbuffered(direct.as_fd());
    wrote.push(format!("{:?}", errno(writer.write(TEXT.as_bytes()))));
    let rest = writer.write_all(&TEXT.as_bytes()[4..]);
    wrote.push(format!("{:?}", errno(rest)));
    soft_limit(Limit::FileSize, soft);
    noted(
        &scratch.join("result"),
        &format!("{caught:?} {}", wrote.join(" ")),
    );
}

type Run = fn(&Path, &[OsString]) -> u8;

/// The commands whose `run` writes the process's descriptors 1 and 2, each under its program name.
const COMMANDS: [(&str, Run); 7] = [
    ("acceptance", crate::acceptance::run),
    ("classify-atomics", crate::classify_atomics::run),
    ("hit-gate", crate::hit_gate::run),
    ("measurement-frame", crate::measurement_frame::run),
    ("readiness", crate::readiness::run),
    ("recovery-packages", crate::recovery_packages::run),
    ("sizing-worksheet", crate::sizing_worksheet::run),
];

#[test]
fn each_commands_run_writes_descriptor_1_and_descriptor_2_with_no_free_descriptor_slot() {
    let scratch = played("role_of_the_commands_on_two_files");
    let mut expected = format!("{:?}", Some(libc::EMFILE));
    for (name, _) in COMMANDS {
        expected.push_str(&format!(
            "\n{name}: help 0 true true; fault 2 true true; reading 120 true true"
        ));
    }
    assert_eq!(read(&scratch.0.join("result")), expected);
}

fn taken(file: &mut File) -> String {
    let mut text = String::new();
    file.rewind().expect("the file seeks");
    file.read_to_string(&mut text).expect("the file reads");
    file.set_len(0).expect("the file empties");
    file.rewind().expect("the file seeks");
    text
}

/// `placed` puts `stream` on the descriptor `slot`, which then shares the offset of `stream`.
fn placed(stream: BorrowedFd<'_>, slot: libc::c_int) {
    // SAFETY: `dup2` takes two descriptors and touches no memory of the caller; this process runs the
    // role alone on one test thread, so no other thread writes to `slot` meanwhile.
    assert_eq!(unsafe { libc::dup2(stream.as_raw_fd(), slot) }, slot);
}

/// The role puts one scratch file on descriptor 1 and another on descriptor 2, calls `no_free_slot`,
/// and starts each command's `run`: help exits 0 with the usage on descriptor 1 alone, and an unknown
/// word exits 2 with the usage and the error line on descriptor 2 alone. With descriptor 1 opened for
/// reading, help exits 120 and descriptor 2 takes the line that names standard output. The role puts
/// the process's first descriptors 1 and 2 back before it returns.
#[test]
fn role_of_the_commands_on_two_files() {
    let Some(scratch) = playing("role_of_the_commands_on_two_files") else {
        return;
    };
    let (mut out, mut err) = (created(&scratch.join("out")), created(&scratch.join("err")));
    let reading = File::open(scratch.join("out")).expect("the file opens for reading");
    let mut result = created(&scratch.join("result"));
    let kept = [io::stdout().as_fd(), io::stderr().as_fd()].map(|stream| {
        stream
            .try_clone_to_owned()
            .expect("the descriptor duplicates")
    });
    placed(out.as_fd(), 1);
    placed(err.as_fd(), 2);
    let (soft, refused) = no_free_slot();
    let mut found = vec![format!("{refused:?}")];
    for (name, run) in COMMANDS {
        let usage = format!("usage: {name} [-h]");
        let help = run(&scratch, &[OsString::from("--help")]);
        let (text, other) = (taken(&mut out), taken(&mut err));
        let mut line = format!(
            "{name}: help {help} {} {}",
            text.starts_with(&usage),
            other.is_empty()
        );
        let fault = run(&scratch, &[OsString::from("frob")]);
        let (other, text) = (taken(&mut out), taken(&mut err));
        line.push_str(&format!(
            "; fault {fault} {} {}",
            text.starts_with(&usage) && text.contains(&format!("\n{name}: error: ")),
            other.is_empty()
        ));
        placed(reading.as_fd(), 1);
        let unwritten = run(&scratch, &[OsString::from("--help")]);
        placed(out.as_fd(), 1);
        let (other, text) = (taken(&mut out), taken(&mut err));
        line.push_str(&format!(
            "; reading {unwritten} {} {}",
            text == format!("{name}: standard output: Bad file descriptor (os error 9)\n"),
            other.is_empty()
        ));
        found.push(line);
    }
    soft_limit(Limit::Descriptors, soft);
    placed(kept[0].as_fd(), 1);
    placed(kept[1].as_fd(), 2);
    result
        .write_all(found.join("\n").as_bytes())
        .expect("the result is written");
}

type Entered = fn(&Path) -> u8;

fn refused() -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::EINVAL))
}

/// Each tool's name, its entry with [`refused`] as the installation step, its diagnostic, and the
/// status the entry returns where the diagnostic's write fails: 120 for the two tools that report
/// a failed write of a stream, and for `measure-pair` and `measure-raw-pair`, which pass over a
/// diagnostic that standard error does not take, the 2 each returns for a SIGXFSZ that cannot be
/// caught.
const ENTRIES: [(&str, Entered, &str, u8); 4] = [
    (
        "measure-pair",
        |_| crate::tools::measure_pair::entered(&[], refused),
        "measure-pair: SIGXFSZ cannot be caught: Invalid argument (os error 22)\n",
        2,
    ),
    (
        "measure-raw-pair",
        |_| crate::tools::measure_raw_pair::entered(&[], refused),
        "measure-raw-pair: SIGXFSZ cannot be caught: Invalid argument (os error 22)\n",
        2,
    ),
    (
        "pre-push-checks",
        |top| crate::tools::pre_push_checks::entered(top, &[], refused),
        "pre-push-checks: the signal handlers: Invalid argument (os error 22)\n",
        120,
    ),
    (
        "scan-weakened-tests",
        |top| crate::tools::scan_weakened_tests::entered(top, &[], refused),
        "scan-weakened-tests: the SIGXFSZ handler: Invalid argument (os error 22)\n",
        120,
    ),
];

/// The variable that names the tool and the arm of [`role_of_an_uncaught_file_size_signal`].
const ARM: &str = "KESTRIKE_STREAM_UNCAUGHT_ARM";

/// The bytes the role's standard error file holds at its start, and the soft file size limit of the
/// arms `blocked` and `default`.
const FULL: usize = 512;

/// The soft and the hard file size limit, in bytes, that a case gives the role in place of the
/// limits this process holds.
type Limits = (u64, u64);

/// `uncaught_role` starts the role for `tool` and `arm` and returns its output and its scratch
/// directory. `Some(limits)` sets the role's file size limits in the forked child ahead of the
/// role's start, and `None` leaves the role the limits of this process. A limit the child cannot
/// set fails the start, and `crate::restart::bounded` panics on a child that does not start, so a
/// failed limit step ends the case ahead of any status of the role.
fn uncaught_role(tool: &str, arm: &str, limits: Option<Limits>) -> (std::process::Output, Scratch) {
    use std::os::unix::process::CommandExt;

    let scratch = Scratch::new("stream");
    let mut command = Command::new(std::env::current_exe().expect("the test executable is named"));
    // The coverage runtime writes its profile at role exit. Directing the profile to `/dev/null`
    // prevents a profile write at the soft file size limit from triggering `SIGXFSZ`.
    command
        .args(role_args("role_of_an_uncaught_file_size_signal"))
        .env(ROLE, &scratch.0)
        .env(ARM, format!("{tool} {arm}"))
        .env("LLVM_PROFILE_FILE", "/dev/null");
    if let Some((soft, hard)) = limits {
        let limit = libc::rlimit64 {
            rlim_cur: soft,
            rlim_max: hard,
        };
        // SAFETY: the closure runs in the child between fork and exec, where it must take no lock
        // and allocate nothing.
        unsafe {
            command.pre_exec(
                move || match libc::setrlimit64(libc::RLIMIT_FSIZE, &limit) {
                    0 => Ok(()),
                    _ => Err(io::Error::last_os_error()),
                },
            );
        }
    }
    let output = crate::restart::bounded(command, Duration::from_secs(120));
    (output, scratch)
}

/// `uncaught_by` starts the role for `tool` and `arm` and returns the role's exit status, the bytes it
/// added to its standard error file, and the result it noted.
fn uncaught_by(tool: &str, arm: &str) -> (std::process::ExitStatus, String, Option<String>) {
    let (output, scratch) = uncaught_role(tool, arm, None);
    left_by(tool, arm, &output, &scratch)
}

fn left_by(
    tool: &str,
    arm: &str,
    output: &std::process::Output,
    scratch: &Scratch,
) -> (std::process::ExitStatus, String, Option<String>) {
    let bytes = fs::read(scratch.0.join("errors")).unwrap_or_else(|error| {
        panic!(
            "{tool} {arm}: the role's standard error file reads: {error}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    });
    let (kept, added) = bytes.split_at(FULL.min(bytes.len()));
    assert_eq!(kept, [b'x'; FULL], "{tool} {arm}: the file keeps its bytes");
    let added = String::from_utf8(added.to_vec()).expect("the added bytes are UTF-8");
    let result = match fs::read_to_string(scratch.0.join("result")) {
        Ok(result) => Some(result),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("{tool} {arm}: the result reads: {error}"),
    };
    (output.status, added, result)
}

/// With its standard error at the soft file size limit, each tool's entry returns the status of
/// [`ENTRIES`] for a diagnostic that is not written, adds no byte and leaves SIGXFSZ pending in its
/// thread. With the soft limit at the hard limit it returns 2 and writes its diagnostic. In both
/// arms SIGTERM retains its default action after the entry returns. The control attempts the same
/// write at the limit with SIGXFSZ unblocked at its default action, and that write ends the role
/// by SIGXFSZ.
#[test]
fn a_tool_without_its_file_size_handler_writes_its_diagnostic_with_the_signal_blocked() {
    use std::os::unix::process::ExitStatusExt;

    for (tool, _, line, unwritten) in ENTRIES {
        let (status, added, result) = uncaught_by(tool, "blocked");
        assert!(status.success(), "{tool}: {status}");
        assert_eq!(
            (added.as_str(), result),
            ("", Some(format!("{unwritten} true false"))),
            "{tool}"
        );
        let (status, added, result) = uncaught_by(tool, "unlowered");
        assert!(status.success(), "{tool}: {status}");
        assert_eq!(
            (added.as_str(), result.as_deref()),
            (line, Some("2 false false")),
            "{tool}"
        );
        let (status, added, result) = uncaught_by(tool, "default");
        assert_eq!(status.signal(), Some(libc::SIGXFSZ), "{tool}: {status}");
        assert_eq!((added.as_str(), result), ("", None), "{tool}");
    }
}

#[test]
fn a_role_below_a_finite_hard_file_size_limit_raises_its_soft_limit_to_it_or_refuses() {
    const ROOM: u64 = 1 << 20;
    let room = limits(Limit::FileSize, None).rlim_max.min(ROOM);
    let full = u64::try_from(FULL).expect("the size is a limit");
    for (tool, _, line, _) in ENTRIES {
        let needed = u64::try_from(FULL + line.len()).expect("the size is a limit");
        for (soft, hard) in [(0, room), (full, needed)] {
            let (output, scratch) = uncaught_role(tool, "unlowered", Some((soft, hard)));
            let (status, added, result) = left_by(tool, "unlowered", &output, &scratch);
            assert!(status.success(), "{tool} {soft} {hard}: {status}");
            assert_eq!(
                (added.as_str(), result.as_deref()),
                (line, Some("2 false false")),
                "{tool} {soft} {hard}"
            );
            assert_eq!(
                read(&scratch.0.join("limits")),
                format!("{hard} {hard}"),
                "{tool} {soft} {hard}"
            );
        }
        let short = needed - 1;
        let (output, scratch) = uncaught_role(tool, "unlowered", Some((0, short)));
        let shown = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.status.code(), Some(101), "{tool}: {shown}");
        let owed = format!("the hard file size limit of {short} bytes is below the {needed} bytes");
        assert!(shown.contains(&owed), "{tool}: {shown}");
        let left = fs::read_dir(&scratch.0).expect("the scratch directory lists");
        assert_eq!(left.count(), 0, "{tool}");
    }
}

/// Each arm starts with the soft file size limit at the hard limit.
///
/// The role sets SIGXFSZ to its default action, unblocks it and sets its core file limit to 0. It
/// puts a file of [`FULL`] bytes, opened for appending, on descriptor 2. Under the arms `blocked` and
/// `default` it lowers the soft file size limit to [`FULL`]. The arms `blocked` and `unlowered` call
/// the tool's entry with [`refused`] as its installation step; the arm `default` attempts to write
/// the tool's diagnostic through [`emit`]. The role restores the soft file size limit in `blocked`.
/// Both `blocked` and `unlowered` restore descriptor 2 and record the entry's return code, whether
/// SIGXFSZ is pending and whether SIGTERM has a handler. In `default`, SIGXFSZ terminates the role
/// during `emit`.
#[test]
fn role_of_an_uncaught_file_size_signal() {
    let Some(scratch) = playing("role_of_an_uncaught_file_size_signal") else {
        return;
    };
    let named = std::env::var(ARM).expect("the role is given its tool and arm");
    let (tool, arm) = named.split_once(' ').expect("a tool and an arm");
    let (_, entered, line, _) = ENTRIES
        .iter()
        .find(|(name, _, _, _)| *name == tool)
        .expect("the tool is listed");
    let needed = u64::try_from(FULL + line.len()).expect("the size is a limit");
    let profile = std::env::var_os("LLVM_PROFILE_FILE");
    assert_eq!(profile.as_deref(), Some("/dev/null".as_ref()));
    let held = limits(Limit::FileSize, None);
    let top = libc::rlimit64 {
        rlim_cur: held.rlim_max,
        ..held
    };
    let raised = limits(Limit::FileSize, Some(top));
    if raised.rlim_max < needed {
        panic!(
            "the hard file size limit of {} bytes is below the {needed} bytes of the role's \
             standard error file with the tool's diagnostic",
            raised.rlim_max
        );
    }
    let shown = |limit: u64| match limit {
        libc::RLIM64_INFINITY => "unlimited".to_owned(),
        bytes => bytes.to_string(),
    };
    noted(
        &scratch.join("limits"),
        &format!("{} {}", shown(raised.rlim_cur), shown(raised.rlim_max)),
    );
    // SAFETY: all-zero bytes are a valid `sigset_t`. `sigemptyset` initializes the set before
    // `sigaddset` and `pthread_sigmask` read it, and a null old set makes `pthread_sigmask` write
    // nothing back. `signal` takes its two arguments by value and sets the default action for the
    // role's whole process, which runs this one case. `setrlimit` reads one initialized `rlimit`.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGXFSZ);
        assert_ne!(libc::signal(libc::SIGXFSZ, libc::SIG_DFL), libc::SIG_ERR);
        assert_eq!(
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut()),
            0
        );
        let core = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        assert_eq!(libc::setrlimit(libc::RLIMIT_CORE, &core), 0);
    }
    let path = scratch.join("errors");
    created(&path)
        .write_all(&[b'x'; FULL])
        .expect("the file is filled");
    let errors = OpenOptions::new()
        .append(true)
        .open(&path)
        .expect("the file opens for appending");
    let kept = io::stderr()
        .as_fd()
        .try_clone_to_owned()
        .expect("the descriptor duplicates");
    placed(errors.as_fd(), 2);
    let full = u64::try_from(FULL).expect("the size is a limit");
    let replaced = (arm != "unlowered").then(|| soft_limit(Limit::FileSize, full));
    let code = if arm == "default" {
        emit(io::stderr().as_fd(), line).map_or(120, |()| 2)
    } else {
        entered(&scratch)
    };
    if let Some(soft) = replaced {
        soft_limit(Limit::FileSize, soft);
    }
    placed(kept.as_fd(), 2);
    // SAFETY: all-zero bytes are a valid `sigset_t` and a valid `sigaction`. `sigpending` writes the
    // calling thread's pending signals into `set`, and `sigaction` with a null new action writes
    // SIGTERM's action into `action`; both outlive the calls.
    let (pending, recording) = unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        assert_eq!(libc::sigpending(&mut set), 0);
        let mut action: libc::sigaction = std::mem::zeroed();
        assert_eq!(
            libc::sigaction(libc::SIGTERM, std::ptr::null(), &mut action),
            0
        );
        (
            libc::sigismember(&set, libc::SIGXFSZ) == 1,
            action.sa_sigaction != libc::SIG_DFL,
        )
    };
    noted(
        &scratch.join("result"),
        &format!("{code} {pending} {recording}"),
    );
}
