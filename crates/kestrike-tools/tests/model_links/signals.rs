use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{BINARY, PASS, REFUSED, command, refusing, text};
use crate::chaos_receipt_replay::streams::{
    polling, reopened, sleeps_and_wakes, status_flags, waits_on_a_second_open, watchable,
};
use crate::links::support::{Tree, abstraction_row, rows};
use crate::pre_push_checks::push::{Tool, finished, waited};
use crate::process_support::{argument_answered, polls_refused};

/// What the check of an arm's tree gives: a pass, or the refusal of each row in `REFUSED`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Passes,
    Refuses,
}

fn tree(verdict: Verdict) -> Tree {
    let tree = Tree::declared("tool-signal");
    if verdict == Verdict::Refuses {
        refusing(&tree);
    }
    tree
}

/// `held` starts `sh` with SIGINT, SIGHUP and SIGTERM at their default actions and `blocked` blocked.
/// The shell makes the file `held` in the scratch directory, which `held` waits for, then waits for
/// a line or EOF and execs the tool in place, so the pinned child is the tool, and a signal the case
/// sends once `held` returns stays pending across the exec until the tool's handlers unblock it.
fn held(tree: &Tree, blocked: &str) -> Tool {
    let marker = tree.scratch.0.join("held");
    let child = Command::new("/usr/bin/env")
        .arg("--default-signal=INT,HUP,TERM")
        .arg(format!("--block-signal={blocked}"))
        .args(["/bin/sh", "-c", ": > \"$0\"; read -r go; exec \"$@\""])
        .arg(&marker)
        .arg(BINARY)
        .arg(&tree.scratch.0)
        .args(["model-links", "check", "--root"])
        .arg(&tree.root)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("env starts");
    let tool = Tool::from(child);
    assert!(waited(|| marker.exists()), "the shell reaches its read");
    tool
}

/// The tool's handlers record a signal that is pending at their installation: the tool prints
/// neither a pass nor a refusal and exits 128 plus the signal's number. Each signalled arm has a
/// matching control that prints the expected verdict on a fresh tree.
#[test]
fn a_signal_pending_at_the_start_prints_no_line_and_exits_128_plus_its_number() {
    let arms = [
        (libc::SIGTERM, "TERM", Verdict::Passes),
        (libc::SIGINT, "INT", Verdict::Passes),
        (libc::SIGHUP, "HUP", Verdict::Refuses),
    ];
    for (signal, name, verdict) in arms {
        for sent in [true, false] {
            let tree = tree(verdict);
            let tool = held(&tree, name);
            let pin = tool.pinned();
            if sent {
                assert_eq!(pin.signal(signal).ok(), Some(true), "{name}");
            }
            let run = finished(tool);
            pin.released();
            let expected = match (sent, verdict) {
                (true, _) => (Some(128 + signal), String::new(), String::new()),
                (false, Verdict::Passes) => (Some(0), PASS.to_owned(), String::new()),
                (false, Verdict::Refuses) => (Some(2), String::new(), REFUSED.concat()),
            };
            assert_eq!(
                (run.code, run.stdout, run.stderr),
                expected,
                "{name} {sent}"
            );
        }
    }
}

fn queued(reader: &io::PipeReader) -> usize {
    let mut count: libc::c_int = 0;
    // SAFETY: `FIONREAD` writes one `c_int` through the pointer, which names a local that outlives the
    // call, and `reader` keeps the descriptor open.
    let read = unsafe { libc::ioctl(reader.as_raw_fd(), libc::FIONREAD, &raw mut count) };
    assert_eq!(read, 0, "{}", io::Error::last_os_error());
    usize::try_from(count).expect("a count of bytes")
}

/// `one_page` is a pipe of one buffer slot, filled whole, with the count of bytes it holds.
fn one_page() -> (io::PipeReader, io::PipeWriter, usize) {
    let (reader, mut writer) = io::pipe().expect("the pipe is made");
    // SAFETY: `sysconf` takes an integer; `fcntl` with `F_SETPIPE_SZ` takes the open descriptor of
    // `writer` and an integer. Neither touches memory of the caller.
    let size = unsafe {
        let page = libc::c_int::try_from(libc::sysconf(libc::_SC_PAGESIZE)).expect("a page size");
        libc::fcntl(writer.as_raw_fd(), libc::F_SETPIPE_SZ, page)
    };
    assert!(size > 0, "{}", io::Error::last_os_error());
    let size = usize::try_from(size).expect("a pipe size");
    writer
        .write_all(&vec![b'x'; size])
        .expect("the pipe takes its size in bytes");
    (reader, writer, size)
}

/// `drained` sets the reading end non-blocking and reads it to its end under the bound of `waited`.
fn drained(reader: &mut io::PipeReader) -> Vec<u8> {
    // SAFETY: both `fcntl` calls take the open descriptor of `reader`, and `F_SETFL` takes the integer
    // flags as its third argument; neither touches memory of the caller.
    let set = unsafe {
        let flags = libc::fcntl(reader.as_raw_fd(), libc::F_GETFL);
        flags >= 0 && libc::fcntl(reader.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) == 0
    };
    assert!(set, "{}", io::Error::last_os_error());
    let mut bytes = Vec::new();
    let ended = waited(|| {
        let mut chunk = [0; 4096];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => return true,
                Ok(count) => bytes.extend_from_slice(&chunk[..count]),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return false,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => panic!("the pipe reads: {error}"),
            }
        }
    });
    assert!(ended, "the pipe reaches its end");
    bytes
}

/// The tool's standard error is a pipe that the case filled, so the first refusal waits. When
/// `watchable(id)` succeeds, the test waits for a one-descriptor poll, which is the tool's wait for
/// room in the pipe, and holds it to a second open of the pipe that does not block. If `watchable(id)` returns `Err`, the test waits for `sleeps_and_wakes(id)`. A
/// SIGTERM then ends the tool with exit 143 and the pipe holds the filler alone. In the control the
/// case reads the filler, and the tool writes both refusals and exits 2. In both the descriptor that
/// the case gave the tool keeps its file status flags.
#[test]
fn a_sigterm_while_a_line_waits_for_a_full_pipe_exits_143_with_the_line_unwritten() {
    for signalled in [true, false] {
        let (mut reader, writer, size) = one_page();
        let kept = writer.try_clone().expect("the write end is duplicated");
        let flags = status_flags(&kept);
        let tree = tree(Verdict::Refuses);
        let child = Command::new("/usr/bin/env")
            .arg("--default-signal=INT,HUP,TERM")
            .arg(BINARY)
            .arg(&tree.scratch.0)
            .args(["model-links", "check", "--root"])
            .arg(&tree.root)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(writer))
            .spawn()
            .expect("env starts");
        let tool = Tool::from(child);
        let pin = tool.pinned();
        let id = tool.id();
        match watchable(id) {
            Ok(polls) => {
                assert!(
                    waited(|| polling(id, polls).expect("the tool's system call reads")),
                    "{signalled}: the tool polls one descriptor, as its wait for room in the pipe does"
                );
                waits_on_a_second_open(id, 2);
            }
            Err(reason) => {
                eprintln!("the look at the tool's system call is passed over: {reason}");
                assert!(
                    waited(|| sleeps_and_wakes(id)),
                    "{signalled}: the tool sleeps and wakes, as its wait for room in the pipe does"
                );
            }
        }
        assert_eq!(status_flags(&kept), flags, "{signalled}");
        drop(kept);
        assert_eq!(
            (pin.ended(), queued(&reader)),
            (false, size),
            "{signalled}: the first line waits for the full pipe"
        );
        let filler = vec![b'x'; size];
        let expected = if signalled {
            assert_eq!(pin.signal(libc::SIGTERM).ok(), Some(true));
            assert!(
                waited(|| pin.ended()),
                "the signal ends the tool while its first line waits"
            );
            (128 + libc::SIGTERM, filler)
        } else {
            let mut read = vec![0; size];
            reader.read_exact(&mut read).expect("the filler reads");
            assert_eq!(read, filler);
            (2, REFUSED.concat().into_bytes())
        };
        let left = drained(&mut reader);
        let run = finished(tool);
        assert_eq!(
            (run.code, left),
            (Some(expected.0), expected.1),
            "{signalled}"
        );
        assert_eq!(run.stdout, "", "{signalled}");
    }
}

/// `outrun` starts the tool over a tree of two refusals, with a full pipe that nobody reads as its standard
/// error, and has the kernel refuse each `poll` of it. The tool then writes at once, as behind a `poll` that
/// reported room which another writer took. `outrun` returns once the tool has opened that pipe again and
/// sleeps in short turns: no `poll` of it waits, so it pauses behind a write that the full pipe refused. A
/// tool that tries again with no pause does not sleep, and one that writes on the descriptor it was given,
/// which blocks, sleeps in one turn.
fn outrun() -> (Tool, io::PipeReader, usize, Tree) {
    use std::os::unix::process::CommandExt;
    let (reader, writer, size) = one_page();
    let tree = tree(Verdict::Refuses);
    let mut command = Command::new("/usr/bin/env");
    command
        .arg("--default-signal=INT,HUP,TERM")
        .arg(BINARY)
        .arg(&tree.scratch.0)
        .args(["model-links", "check", "--root"])
        .arg(&tree.root)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(writer));
    // SAFETY: `polls_refused` makes three system calls, and it neither formats nor allocates. Where the kernel
    // refuses its filter, `spawn` returns that error.
    unsafe { command.pre_exec(polls_refused) };
    let tool = Tool::from(command.spawn().expect("env starts"));
    let id = tool.id();
    assert!(
        waited(|| reopened(id, 2)),
        "the tool opens its full pipe again"
    );
    assert!(
        waited(|| sleeps_and_wakes(id)),
        "the tool pauses behind each write that the full pipe refuses"
    );
    (tool, reader, size, tree)
}

/// The first refusal's pipe fills behind the `poll`, and no write of it sleeps there: a SIGTERM ends the
/// tool with exit 143, and the pipe holds the filler alone.
#[test]
fn a_sigterm_behind_a_poll_that_another_writer_outran_exits_143_with_the_line_unwritten() {
    let (tool, reader, size, _tree) = outrun();
    let pin = tool.pinned();
    assert_eq!(pin.signal(libc::SIGTERM).ok(), Some(true));
    assert!(waited(|| pin.ended()), "the signal ends the tool");
    assert_eq!(finished(tool).code, Some(128 + libc::SIGTERM));
    assert_eq!(queued(&reader), size, "the pipe holds the filler alone");
}

/// A refusal longer than its pipe reaches the reader once and whole. The tool tries a whole slice again
/// behind `EAGAIN`, so a slice of more than `PIPE_BUF` bytes, of which a pipe can take a part, would stand
/// there twice in part.
#[test]
fn a_refusal_longer_than_the_pipe_is_written_once_and_whole_behind_each_wait_for_room() {
    let (mut reader, writer, size) = one_page();
    reader
        .read_exact(&mut vec![0; size])
        .expect("the filler reads");
    let tree = Tree::declared("tool-long-refusal");
    let name = "Planted".repeat(size);
    let mut registry = tree.registry();
    rows(&mut registry).push(abstraction_row("tla/NotEnrolled.fixture", &name));
    tree.write_registry(&registry);
    let root = tree.root.clone().into_os_string();
    let args = ["check".as_ref(), "--root".as_ref(), root.as_os_str()];
    let mut tool = command(&tree.scratch.0, &args);
    tool.stdout(Stdio::null()).stderr(Stdio::from(writer));
    let started = Tool::from(tool.spawn().expect("the tool starts"));
    drop(tool);
    waits_on_a_second_open(started.id(), 2);
    let written = drained(&mut reader);
    assert_eq!(finished(started).code, Some(2));
    let line = format!(
        "model-links: tla/NotEnrolled.fixture action {name}: the row's model is not enrolled\n"
    );
    assert!(
        written == line.as_bytes(),
        "{} of {}",
        written.len(),
        line.len()
    );
}

/// The line that a full pipe refused is written whole and once when the pipe is read: the tool writes both
/// refusals behind the filler and exits 2. A tool that drops the slice of a refused write, or writes it
/// twice, leaves other bytes.
#[test]
fn a_line_that_a_full_pipe_refused_is_written_whole_once_the_pipe_is_read() {
    let (tool, mut reader, size, _tree) = outrun();
    let read = drained(&mut reader);
    assert_eq!(finished(tool).code, Some(2));
    let expected = [vec![b'x'; size], REFUSED.concat().into_bytes()].concat();
    assert_eq!(
        String::from_utf8_lossy(&read),
        String::from_utf8_lossy(&expected)
    );
}

/// A check whose catch of SIGXFSZ the kernel refuses exits 2 and writes no line: under that signal's default
/// action a write past the file size limit would end the tool by the signal and leave a cut line. The tree
/// holds two refusals, which a check that goes on behind the refused catch would print.
#[test]
fn a_check_that_cannot_catch_sigxfsz_exits_2_and_writes_no_line() {
    use std::os::unix::process::CommandExt;
    let tree = tree(Verdict::Refuses);
    let args = ["check".as_ref(), "--root".as_ref(), tree.root.as_os_str()];
    let mut tool = command(&tree.scratch.0, &args);
    let refused = || {
        let signal = libc::SIGXFSZ.cast_unsigned();
        argument_answered(libc::SYS_rt_sigaction, 0, signal, libc::EPERM)
    };
    // SAFETY: `argument_answered` makes system calls alone, and it neither formats nor allocates. Where the
    // kernel refuses its filter, the start returns that error.
    unsafe { tool.pre_exec(refused) };
    let run = tool.output().expect("the tool starts");
    let said = (text(&run.stdout), text(&run.stderr));
    assert_eq!((run.status.code(), said), (Some(2), ("", "")));
}

/// The tool performs the check entirely in its own process, so the default and ignored SIGCHLD
/// dispositions yield the same exit status and output.
#[test]
fn a_start_with_sigchld_ignored_checks_as_one_with_the_default_action() {
    for disposition in ["--default-signal=CHLD", "--ignore-signal=CHLD"] {
        let tree = Tree::declared("tool-sigchld");
        let output = Command::new("/usr/bin/env")
            .arg(disposition)
            .arg(BINARY)
            .arg(&tree.scratch.0)
            .args(["model-links", "check", "--root"])
            .arg(&tree.root)
            .env_clear()
            .stdin(Stdio::null())
            .output()
            .expect("env starts");
        assert_eq!(
            (
                output.status.code(),
                text(&output.stdout),
                text(&output.stderr)
            ),
            (Some(0), PASS, ""),
            "{disposition}"
        );
    }
}

/// The value of `F_SETSIG` in Linux's `fcntl.h`.
const F_SETSIG: libc::c_int = 10;

/// The case holds a write lease on the cited Rust file, so the tool's open of it fails with
/// `EWOULDBLOCK` and the check waits, asking its probe at each retry. A SIGTERM in that wait ends
/// the tool with exit 143 and both streams empty while the lease still stands. In the control the
/// case gives the lease up, and the tool prints the pass. The kernel sends the lease's break signal
/// as SIGURG, which the test process ignores by default.
#[test]
fn a_sigterm_while_a_cited_rust_file_is_under_a_write_lease_exits_143_with_no_line() {
    use std::os::unix::fs::OpenOptionsExt;
    for signalled in [true, false] {
        let tree = Tree::declared("tool-lease");
        let cited = tree.path("crates/planted/item.rs");
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&cited)
            .expect("the cited file opens");
        // SAFETY: `file` owns the descriptor, and F_SETSIG takes an integer signal number.
        assert_eq!(
            unsafe { libc::fcntl(file.as_raw_fd(), F_SETSIG, libc::SIGURG) },
            0
        );
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            // SAFETY: `file` owns the descriptor, and F_SETLEASE takes an integer lease type.
            if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLEASE, libc::F_WRLCK) } == 0 {
                break;
            }
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::EOPNOTSUPP | libc::EINVAL) => {
                    eprintln!("the filesystem does not support write leases: {error}");
                    return;
                }
                Some(libc::EAGAIN) if Instant::now() < end => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                _ => panic!("the write lease could not be acquired: {error}"),
            }
        }
        // SAFETY: `file` keeps the descriptor open, and `F_GETLEASE` takes no argument.
        let breaking =
            || unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLEASE) } != libc::F_WRLCK;
        let child = Command::new("/usr/bin/env")
            .arg("--default-signal=INT,HUP,TERM")
            .arg(BINARY)
            .arg(&tree.scratch.0)
            .args(["model-links", "check", "--root"])
            .arg(&tree.root)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("env starts");
        let tool = Tool::from(child);
        let pin = tool.pinned();
        assert!(
            waited(breaking),
            "{signalled}: the tool's open breaks the lease"
        );
        assert!(!pin.ended(), "{signalled}: the tool waits under the lease");
        let expected = if signalled {
            assert_eq!(pin.signal(libc::SIGTERM).ok(), Some(true));
            assert!(waited(|| pin.ended()), "the signal ends the tool's wait");
            let second = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&cited);
            assert_eq!(
                second.map(drop).map_err(|error| error.raw_os_error()),
                Err(Some(libc::EWOULDBLOCK)),
                "the lease still stands at the tool's end"
            );
            (Some(128 + libc::SIGTERM), String::new(), String::new())
        } else {
            // SAFETY: `file` keeps the descriptor open, and the command takes an integer argument.
            let given_up =
                unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLEASE, libc::F_UNLCK) };
            assert_eq!(given_up, 0, "{}", io::Error::last_os_error());
            (Some(0), PASS.to_owned(), String::new())
        };
        let run = finished(tool);
        pin.released();
        assert_eq!((run.code, run.stdout, run.stderr), expected, "{signalled}");
    }
}
