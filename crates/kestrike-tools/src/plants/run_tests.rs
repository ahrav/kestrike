//! `listed` splits the listing at a form feed as at a line feed, so a worktree path that holds a form
//! feed matches no line of `git worktree list --porcelain`. A progress line waits for room in its
//! stream and a recorded signal ends that wait.

use std::path::Path;

use super::{Halt, Progress, listed, lock_bytes, open_lock, progress, write_lock};
use crate::plants::tests::Opens;
use crate::process_support::polls_refused;
use crate::tla_check::REFUSED_PAUSE;

/// The listing is split at each of Python's line breaks, a form feed included, so a worktree whose path
/// holds a form feed matches no line, while the plain path matches its line.
#[test]
fn a_listed_path_with_a_form_feed_matches_no_line() {
    let plain = Path::new("/work/plants/p-a/tree");
    assert!(listed("worktree /work/plants/p-a/tree\nHEAD 0\n", plain));
    let fed = Path::new("/work/plants/p-\u{c}a/tree");
    assert!(!listed(
        "worktree /work/plants/p-\u{c}a/tree\nHEAD 0\n",
        fed
    ));
}

/// The lockfile check opens a FIFO with no writer without blocking, refuses a link, and reads a file of
/// a tebibyte's length only one byte past the run's lockfile.
#[test]
fn the_lockfile_check_reads_one_regular_file_through_one_descriptor_and_a_bound() {
    crate::plants::tests::sizable(1 << 40);
    let scratch = crate::paths::tests::Scratch::new("lock-check");
    let lock = b"# the run's resolution\n";
    let fifo = scratch.0.join("fifo");
    assert_eq!(mkfifo(&fifo).map_err(|error| error.kind()), Ok(()));
    let (sent, opened) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(open_lock(&fifo).and_then(|file| lock_bytes(file, lock)));
    });
    let read = opened
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the open of a FIFO with no writer returns within 10 s");
    assert_eq!(read.expect("its status reads"), None);
    let regular = scratch.0.join("regular");
    std::fs::write(&regular, lock).expect("written");
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&regular, &link).expect("linked");
    assert_eq!(
        open_lock(&link)
            .expect_err("a link is refused")
            .raw_os_error(),
        Some(libc::ELOOP)
    );
    let read = lock_bytes(open_lock(&regular).expect("opens"), lock).expect("reads");
    assert_eq!(read.as_deref(), Some(&lock[..]));
    let long = scratch.0.join("long");
    std::fs::File::create(&long)
        .and_then(|file| file.set_len(1 << 40))
        .expect("a sparse file is made");
    let read = lock_bytes(open_lock(&long).expect("opens"), lock).expect("reads");
    assert_eq!(read.map(|bytes| bytes.len()), Some(lock.len() + 1));
}

/// Each file is dated 1970 before the call, so a rewrite of the same bytes moves its time; a refused
/// file keeps its inode, time and bytes, and a refused link keeps its destination. The dangling link
/// names the path the no-entry row then writes, so that row shows the refusal made no file there. The
/// mode 0000 row runs where this process cannot open such a file, and the mode 0444 row where it
/// cannot open such a file for writing. When the tree's directory is missing, the rule reports
/// the lockfile creation error with the system's text and leaves the directory absent.
#[test]
fn the_lockfile_rule_takes_a_file_of_the_run_s_bytes_and_refuses_every_other_entry() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    const LOCK: &[u8] = b"# the run's resolution\n";
    const REFUSED: &str = "the planted tree holds another Cargo.lock than the checkout's";
    fn put(tree: &Path) -> Result<(), String> {
        write_lock(tree, LOCK, "the planted tree").map_err(|ending| ending.reason().to_string())
    }
    let scratch = crate::paths::tests::Scratch::new("lock-rule");
    let past = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1);
    let tree = |name: &str, bytes: Option<&[u8]>| {
        let tree = scratch.0.join(name);
        std::fs::create_dir(&tree).expect("made");
        if let Some(bytes) = bytes {
            std::fs::write(tree.join("Cargo.lock"), bytes).expect("written");
            let opened = std::fs::File::options()
                .write(true)
                .open(tree.join("Cargo.lock"));
            opened
                .and_then(|file| file.set_modified(past))
                .expect("the time is set");
        }
        tree
    };
    let refused = Err(REFUSED.to_owned());
    let status = |tree: &Path| {
        let found = std::fs::metadata(tree.join("Cargo.lock")).expect("its status reads");
        let read = std::fs::read(tree.join("Cargo.lock")).expect("reads");
        (found.ino(), found.modified().expect("a time"), read)
    };
    let equal = tree("equal", Some(LOCK));
    let before = status(&equal);
    assert_eq!(put(&equal), Ok(()));
    assert_eq!(status(&equal), before);
    assert_eq!((before.1, &before.2[..]), (past, LOCK));
    let mut flipped = LOCK.to_vec();
    flipped[0] ^= 1;
    let longer = [LOCK, b"\n"].concat();
    let shorter = &LOCK[..LOCK.len() - 1];
    for (name, bytes) in [
        ("flipped", &flipped[..]),
        ("shorter", shorter),
        ("longer", &longer[..]),
        ("empty", b""),
    ] {
        let other = tree(name, Some(bytes));
        let before = status(&other);
        assert_eq!(put(&other), refused, "{name}");
        assert_eq!(status(&other), before, "{name}");
    }
    let to_equal = tree("to-equal", None);
    std::os::unix::fs::symlink(equal.join("Cargo.lock"), to_equal.join("Cargo.lock"))
        .expect("linked");
    assert_eq!(put(&to_equal), refused);
    let destination = std::fs::read_link(to_equal.join("Cargo.lock")).expect("a link");
    assert_eq!(destination, equal.join("Cargo.lock"));
    assert_eq!(status(&equal), before);
    let (absent, linked) = (tree("absent", None), tree("linked", None));
    std::os::unix::fs::symlink(absent.join("Cargo.lock"), linked.join("Cargo.lock"))
        .expect("linked");
    assert_eq!(put(&linked), refused);
    let destination = std::fs::read_link(linked.join("Cargo.lock")).expect("a link");
    assert_eq!(destination, absent.join("Cargo.lock"));
    assert!(std::fs::symlink_metadata(absent.join("Cargo.lock")).is_err());
    assert_eq!(put(&absent), Ok(()));
    assert_eq!(
        std::fs::read(absent.join("Cargo.lock")).expect("reads"),
        LOCK
    );
    let fifo = tree("fifo", None);
    assert_eq!(
        mkfifo(&fifo.join("Cargo.lock")).map_err(|error| error.kind()),
        Ok(())
    );
    let (sent, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || sent.send(put(&fifo)));
    let ended = ended.recv_timeout(std::time::Duration::from_secs(10));
    assert_eq!(
        ended,
        Ok(refused.clone()),
        "a FIFO with no writer is refused within 10 s"
    );
    let closed = tree("closed", Some(LOCK));
    let mode = std::fs::Permissions::from_mode(0o000);
    std::fs::set_permissions(closed.join("Cargo.lock"), mode).expect("the mode is set");
    if std::fs::File::open(closed.join("Cargo.lock")).is_ok() {
        eprintln!("this process opens a file of mode 0000, so the row of such a file is left out");
    } else {
        assert_eq!(put(&closed), refused);
    }
    let read_only = tree("read-only", Some(LOCK));
    let mode = std::fs::Permissions::from_mode(0o444);
    std::fs::set_permissions(read_only.join("Cargo.lock"), mode).expect("the mode is set");
    let writable = std::fs::File::options()
        .write(true)
        .open(read_only.join("Cargo.lock"));
    if writable.is_ok() {
        eprintln!("this process writes a file of mode 0444, so the row of such a file is left out");
    } else {
        let before = status(&read_only);
        assert_eq!(put(&read_only), Ok(()));
        assert_eq!(status(&read_only), before);
    }
    let missing = scratch.0.join("missing");
    let unwritten =
        "the run's Cargo.lock cannot be written into the planted tree: No such file or directory";
    assert_eq!(put(&missing), Err(unwritten.to_owned()));
    assert!(std::fs::symlink_metadata(&missing).is_err());
}

fn mkfifo(path: &Path) -> std::io::Result<()> {
    let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())?;
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    if unsafe { libc::mkfifo(name.as_ptr(), 0o600) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// A signal recorded before a Git step starts no Git: the step returns the interruption, and the watch
/// holds no open of the `git` first on `PATH`. The same step with no signal recorded starts that `git`,
/// which the watch shows first.
#[test]
fn a_signal_recorded_before_a_git_step_starts_no_git() {
    let scratch = crate::paths::tests::Scratch::new("git-signal");
    let git = scratch.0.join("git");
    let opens = Opens::inert(&git);
    let env = vec![(
        std::ffi::OsString::from("PATH"),
        scratch.0.clone().into_os_string(),
    )];
    let interrupt = crate::process::Interrupt::new();
    let args = [std::ffi::OsStr::new("status")];
    let called = super::git::text_until(&env, &scratch.0, &args, &interrupt);
    assert!(
        matches!(called, Ok(ref done) if done.code == 0),
        "{called:?}"
    );
    assert!(opens.any(), "a Git that starts is opened");
    let read = crate::plants::tests::read_elsewhere(&git);
    assert_eq!(read, b"#!/bin/true\n", "another process reads the program");
    interrupt.record(libc::SIGINT);
    let called = super::git::text_until(&env, &scratch.0, &args, &interrupt);
    assert!(
        matches!(
            called,
            Err(super::git::CallError::Interrupted(crate::process::Interrupted(signal)))
                if signal == libc::SIGINT
        ),
        "{called:?}"
    );
    assert!(!opens.any(), "no Git started");
}

/// A FIFO of the scratch directory as a progress stream: `held` keeps both ends open and waits for
/// nothing, and `stream` is the descriptor a progress line is written through.
struct Pipe {
    held: std::fs::File,
    stream: Sink,
}

/// A progress stream over one open file.
struct Sink(std::fs::File);

impl std::io::Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

impl Progress for Sink {
    fn descriptor(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
        Some(std::os::fd::AsFd::as_fd(&self.0))
    }
}

impl Pipe {
    /// `at` makes a FIFO in `scratch` and opens `stream` on it with `flags`, a blocking descriptor
    /// for writing or for reading.
    fn at(
        scratch: &crate::paths::tests::Scratch,
        flags: libc::c_int,
    ) -> (Self, std::path::PathBuf) {
        use std::os::unix::fs::OpenOptionsExt;
        let path = scratch.0.join("pipe");
        let made = mkfifo(&path);
        assert!(made.is_ok(), "{made:?}");
        let held = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
            .expect("a FIFO opens for both ends at once");
        let stream = std::fs::OpenOptions::new()
            .read(flags == libc::O_RDONLY)
            .write(flags == libc::O_WRONLY)
            .open(&path)
            .expect("the FIFO opens for the stream");
        (
            Self {
                held,
                stream: Sink(stream),
            },
            path,
        )
    }

    /// `filled` fills the pipe to its last byte through a descriptor of its own that waits for no
    /// room, and returns the count.
    fn filled(path: &Path) -> usize {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut writer = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
            .expect("the FIFO opens for a writer that does not wait");
        let mut count = 0;
        for size in [4096, 1] {
            loop {
                match writer.write(&[b'x'; 4096][..size]) {
                    Ok(written) => count += written,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(error) => panic!("the pipe is filled: {error}"),
                }
            }
        }
        count
    }

    /// `drained` reads what the pipe holds.
    fn drained(&mut self) -> Vec<u8> {
        use std::io::Read;
        let mut read = Vec::new();
        match self.held.read_to_end(&mut read) {
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => read,
            other => panic!("the pipe is read until it is empty: {other:?}"),
        }
    }

    /// `said` writes the progress line `line` to the stream on a thread of its own and returns its
    /// result, or `None` once 20 s pass; it then drains the pipe and records a signal, so a thread
    /// held in a write or in the wait for room ends.
    fn said(
        &mut self,
        line: &str,
        interrupt: &crate::process::Interrupt,
    ) -> Option<Result<(), Halt>> {
        self.said_behind(line, interrupt, || {})
    }

    /// `said_behind` is [`Pipe::said`] with `ahead` run on the line's thread ahead of the line.
    fn said_behind(
        &mut self,
        line: &str,
        interrupt: &crate::process::Interrupt,
        ahead: impl FnOnce() + Send,
    ) -> Option<Result<(), Halt>> {
        let (sent, received) = std::sync::mpsc::channel();
        let line = crate::text::Text::from(line);
        let stream = &mut self.stream;
        let held = &mut self.held;
        std::thread::scope(|scope| {
            scope.spawn(move || {
                ahead();
                let _ = sent.send(progress(stream, &line, interrupt));
            });
            let said = received
                .recv_timeout(std::time::Duration::from_secs(20))
                .ok();
            if said.is_none() {
                use std::io::Read;
                let _ = held.read_to_end(&mut Vec::new());
                interrupt.record(libc::SIGTERM);
            }
            said
        })
    }
}

/// A progress line whose stream is a pipe full to its last byte, with its reader open and unread,
/// ends on a recorded signal with no byte of the line written; a line whose stream has room is
/// written whole with a signal recorded, since the record is read only while the stream reports no
/// room.
#[test]
fn a_progress_line_waits_for_room_until_a_signal_is_recorded() {
    let scratch = crate::paths::tests::Scratch::new("progress-full");
    let (mut pipe, path) = Pipe::at(&scratch, libc::O_WRONLY);
    let interrupt = crate::process::Interrupt::new();
    interrupt.record(libc::SIGTERM);
    assert_eq!(
        pipe.said("p-first: missed", &interrupt),
        Some(Ok(())),
        "a stream with room takes the line"
    );
    assert_eq!(pipe.drained(), b"p-first: missed\n");
    let fill = Pipe::filled(&path);
    assert_eq!(
        pipe.said("p-second: missed", &interrupt),
        Some(Err(Halt::Interrupted(libc::SIGTERM))),
        "the wait for room ends on the recorded signal"
    );
    assert_eq!(
        pipe.drained(),
        vec![b'x'; fill],
        "the pipe holds the fill alone"
    );
}

/// A progress line whose stream fills behind the `poll` waits again and reads the signal record: no
/// write of it sleeps on the full pipe. The kernel refuses each `poll` of the line's thread, behind
/// which the line is written at once, as behind a `poll` that reported room which another writer took.
/// The pipe is full, nobody reads it and a signal is recorded: the line ends on the signal, with no byte
/// of it written. A line that is written on the stream's own descriptor, which blocks, sleeps there.
#[test]
fn a_progress_line_whose_pipe_fills_behind_the_poll_ends_on_a_recorded_signal() {
    let scratch = crate::paths::tests::Scratch::new("progress-raced");
    let (mut pipe, path) = Pipe::at(&scratch, libc::O_WRONLY);
    let fill = Pipe::filled(&path);
    let interrupt = crate::process::Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let said = pipe.said_behind("p-first: missed", &interrupt, || {
        polls_refused().expect("premise: the kernel refuses each poll of the line's thread");
    });
    assert_eq!(said, Some(Err(Halt::Interrupted(libc::SIGTERM))));
    assert_eq!(pipe.drained(), vec![b'x'; fill]);
}

/// A progress line that a full pipe refuses again and again reaches the reader once and whole. The kernel
/// answers each `poll` of the line's thread with a report of room. Behind the first five the pipe is full
/// still, and behind each later one the case
/// reads a page. A line that goes on past a refused slice loses it, and a slice of more than `PIPE_BUF`
/// bytes, of which a pipe can take a part, would stand there twice in part. The refused slice is tried
/// again behind a pause: no two of the first six reports follow each other sooner. A loaded host can hold
/// back a line that makes no pause as long, and would have to do so five times in a row.
#[test]
fn a_progress_line_whose_slices_a_full_pipe_refuses_is_written_once_and_whole() {
    use std::io::Read;
    const REFUSED: usize = 5;
    if crate::process_support::no_room_reports() {
        return;
    }
    let scratch = crate::paths::tests::Scratch::new("progress-refilled");
    let (mut pipe, path) = Pipe::at(&scratch, libc::O_WRONLY);
    let mut expected = vec![b'x'; Pipe::filled(&path)];
    let line = "p-first: missed ".repeat(1024);
    expected.extend_from_slice(line.as_bytes());
    expected.push(b'\n');
    let mut reader = pipe.held.try_clone().expect("the read end is duplicated");
    let (sent, received) = std::sync::mpsc::channel();
    let said = pipe.said_behind(&line, &crate::process::Interrupt::new(), || {
        crate::process_support::room_reported(move |index| {
            let asked = std::time::Instant::now();
            let mut page = vec![0; if index < REFUSED { 0 } else { libc::PIPE_BUF }];
            let count = reader.read(&mut page).unwrap_or(0);
            let _ = sent.send((asked, page[..count].to_vec()));
        });
    });
    assert_eq!(said, Some(Ok(())));
    let (asked, pages): (Vec<_>, Vec<_>) = received.try_iter().unzip();
    let pauses: Vec<_> = asked[..=REFUSED]
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .collect();
    let paused = pauses.iter().all(|pause| *pause >= REFUSED_PAUSE);
    assert!(paused, "a refused slice is tried again sooner: {pauses:?}");
    let mut held = pages.concat();
    held.extend(pipe.drained());
    assert!(held == expected, "{} of {}", held.len(), expected.len());
}

/// A progress line on a stream that is no pipe, whose own descriptor does not block, waits for room as one
/// on a pipe does. The stream is a socket that took bytes until it refused one, and the kernel refuses
/// each `poll` of the line's thread, so the line's write meets the refusal: a recorded signal ends the
/// line, which is no failed write.
#[test]
fn a_progress_line_that_a_full_socket_refuses_ends_on_a_recorded_signal() {
    use std::io::Write;
    let (_held, mut stream) = std::os::unix::net::UnixStream::pair().expect("the pair is made");
    stream
        .set_nonblocking(true)
        .expect("the socket waits for nothing");
    for size in [4096, 1] {
        while stream.write(&[b'x'; 4096][..size]).is_ok() {}
    }
    let mut stream = Sink(std::os::fd::OwnedFd::from(stream).into());
    let interrupt = crate::process::Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let said = std::thread::spawn(move || {
        polls_refused().expect("premise: the kernel refuses each poll of the line's thread");
        progress(&mut stream, &"p-first: missed".into(), &interrupt)
    });
    assert_eq!(
        said.join().expect("the line's thread returns"),
        Err(Halt::Interrupted(libc::SIGTERM))
    );
}

/// Writing a progress line to a readerless pipe fails the run with `EPIPE`.
#[test]
fn a_progress_line_on_a_pipe_with_no_reader_fails_with_the_write_s_error() {
    use std::os::fd::AsRawFd;
    let (reader, writer) = std::io::pipe().expect("the pipe is made");
    drop(reader);
    let mut polled = libc::pollfd {
        fd: writer.as_raw_fd(),
        events: 0,
        revents: 0,
    };
    // SAFETY: `polled` is one initialized `pollfd` that outlives the call, and the count is 1.
    let ready = unsafe { libc::poll(&raw mut polled, 1, 20_000) };
    assert_eq!((ready, polled.revents), (1, libc::POLLERR), "no reader");
    let mut stream = Sink(std::os::fd::OwnedFd::from(writer).into());
    let line = crate::text::Text::from("p-first: missed");
    assert_eq!(
        progress(&mut stream, &line, &crate::process::Interrupt::new()),
        Err(Halt::Failed(crate::text::Text::from(
            "a progress line cannot be written: Broken pipe"
        )))
    );
}

/// A progress line whose stream is the read end of a pipe, which reports no room however long it is
/// polled, reaches its write at once and fails with the write's error, while the pipe's writer stays
/// open.
#[test]
fn a_progress_line_on_a_stream_opened_for_reading_fails_with_the_write_s_error() {
    let scratch = crate::paths::tests::Scratch::new("progress-read-only");
    let (mut pipe, _) = Pipe::at(&scratch, libc::O_RDONLY);
    let said = pipe.said("p-first: missed", &crate::process::Interrupt::new());
    assert_eq!(
        said,
        Some(Err(Halt::Failed(crate::text::Text::from(
            "a progress line cannot be written: Bad file descriptor"
        ))))
    );
}
