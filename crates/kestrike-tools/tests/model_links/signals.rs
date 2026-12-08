use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::process::{Command, Stdio};

use super::{BINARY, REFUSED, refusing};
use crate::chaos_receipt_replay::streams::{polling, sleeps_and_wakes, watchable};
use crate::links::support::Tree;
use crate::pre_push_checks::push::{Tool, finished, waited};

#[path = "lease.rs"]
mod lease;

fn after_signal_defaults(tree: &Tree) -> Command {
    let mut start = Command::new("/usr/bin/env");
    start
        .arg("--default-signal=INT,HUP,TERM")
        .arg(BINARY)
        .arg(&tree.root)
        .args(["model-links", "check"])
        .env_clear()
        .env("PATH", &tree.scratch.0)
        .stdin(Stdio::null());
    start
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
/// `watchable(tool)` succeeds, the test waits for a one-descriptor poll, which is the tool's wait for
/// room in its stream. When it fails, the test waits for
/// `sleeps_and_wakes(tool)`. A SIGTERM then ends the tool with exit 143 and the pipe holds the filler
/// alone. In the control the case reads the filler, and the tool writes both refusals and exits 2.
#[test]
fn a_sigterm_while_a_line_waits_for_a_full_pipe_exits_143_with_the_line_unwritten() {
    for signalled in [true, false] {
        let (mut reader, writer, size) = one_page();
        let tree = Tree::declared("tool-signal");
        refusing(&tree);
        let child = after_signal_defaults(&tree)
            .stdout(Stdio::piped())
            .stderr(Stdio::from(writer))
            .spawn()
            .expect("the tool starts");
        let handle = Tool::from(child);
        let pin = handle.pinned();
        let tool = u32::try_from(pin.pid).expect("a process id is positive");
        match watchable(tool) {
            Ok(polls) => assert!(
                waited(|| polling(tool, polls).expect("the tool's system call reads")),
                "{signalled}: the tool polls one descriptor, as its wait for room in the pipe does"
            ),
            Err(reason) => {
                eprintln!("the look at the tool's system call is passed over: {reason}");
                assert!(
                    waited(|| sleeps_and_wakes(tool)),
                    "{signalled}: the tool sleeps and wakes, as its wait for room in the pipe does"
                );
            }
        }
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
        let run = finished(handle);
        assert_eq!(
            (run.code, left),
            (Some(expected.0), expected.1),
            "{signalled}"
        );
        assert_eq!(run.stdout, "", "{signalled}");
    }
}
