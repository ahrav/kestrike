use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use super::{BINARY, PASS, REFUSED, refusing, text};
use crate::chaos_receipt_replay::streams::{polling, sleeps_and_wakes, watchable};
use crate::links::support::{ALL, Tree};
use crate::pre_push_checks::push::{Run, Tool, finished, subreaper, waited};
use crate::process_support::{Pinned, Stat, marker, records};

fn fifo(tree: &Tree) -> Vec<String> {
    tree.write_answers();
    let path = tree.scratch.0.join("answers");
    let answers = fs::read_to_string(&path).expect("the answers read");
    fs::remove_file(&path).expect("the answers file is removed");
    let named = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("a path");
    // SAFETY: `mkfifo` reads the NUL-terminated `named`, which outlives the call.
    assert_eq!(unsafe { libc::mkfifo(named.as_ptr(), 0o600) }, 0);
    answers.split_inclusive('\n').map(str::to_owned).collect()
}

/// A write-only open of a FIFO without `O_NONBLOCK` blocks until a reader opens it, so `writer` opens
/// with `O_NONBLOCK`, retries on `ENXIO` until a reader opens the FIFO or `waited` gives up, and then
/// clears `O_NONBLOCK` so each write blocks until the pipe takes it.
fn writer(path: &Path) -> File {
    let mut opened = None;
    waited(|| {
        let open = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path);
        match open {
            Ok(file) => opened = Some(file),
            Err(error) if error.raw_os_error() == Some(libc::ENXIO) => {}
            Err(error) => panic!("{}: {error}", path.display()),
        }
        opened.is_some()
    });
    let file = opened.expect("the stand-in opens its answers");
    // SAFETY: both `fcntl` calls take the open descriptor of `file`, and `F_SETFL` takes the integer
    // flags as its third argument; neither touches memory of the caller.
    let set = unsafe {
        let flags = libc::fcntl(file.as_raw_fd(), libc::F_GETFL);
        flags >= 0 && libc::fcntl(file.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK) == 0
    };
    assert!(set, "{}: {}", path.display(), io::Error::last_os_error());
    file
}

/// Where an arm stops feeding answers: while the stand-in holds the answer to the first request, or the
/// answer to the last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    First,
    Last,
}

/// What the check of an arm's tree gives: a pass, or the refusal of each row in `REFUSED`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Passes,
    Refuses,
}

/// A tool that runs the check on a tree whose stand-in reads its answers from a FIFO the case feeds.
struct Fed {
    tree: Tree,
    tool: Tool,
    pin: Pinned,
    stand_in: Pinned,
    answers: File,
    rest: Vec<String>,
    asked: usize,
}

fn feed(answers: &mut File, rest: &mut Vec<String>, count: usize) {
    for line in rest.drain(..count) {
        answers
            .write_all(line.as_bytes())
            .expect("an answer is written");
    }
}

impl Fed {
    fn feed(&mut self, count: usize) {
        feed(&mut self.answers, &mut self.rest, count);
    }

    fn ended(self) -> (Tree, Pinned, Run) {
        drop(self.answers);
        (self.tree, self.stand_in, finished(self.tool))
    }
}

/// `fed` starts the tool with `errors` as its standard error and feeds it answers up to the one `at`
/// names, then waits until the stand-in has read the request behind them. `env` starts the tool with
/// SIGINT, SIGHUP and SIGTERM at their default actions and execs it in place, so the pinned child is the
/// tool. `fed` pins the stand-in using its published id and the case's token. The stand-in's stat record
/// names the pinned process, the tool as its parent and the tool's group.
fn fed(verdict: Verdict, at: Held, errors: Stdio) -> Fed {
    subreaper();
    let mut tree = Tree::new("tool-signal");
    if verdict == Verdict::Refuses {
        refusing(&tree);
    }
    tree.models("runner", &ALL);
    let mut rest = fifo(&tree);
    let asked = match at {
        Held::First => 1,
        Held::Last => rest.len() - 1,
    };
    let child = Command::new("/usr/bin/env")
        .arg("--default-signal=INT,HUP,TERM")
        .arg(BINARY)
        .arg(&tree.scratch.0)
        .args(["model-links", "check", "--root"])
        .arg(&tree.root)
        .env_clear()
        .envs(tree.env.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(errors)
        .spawn()
        .expect("env starts");
    let tool = Tool::from(child);
    let pin = tool.pinned();
    let mut answers = writer(&tree.scratch.0.join("answers"));
    feed(&mut answers, &mut rest, asked);
    assert!(
        waited(|| tree.requests().len() == asked),
        "request {asked} is read"
    );
    let pid = marker(&tree.scratch.0.join("pid")).expect("the stand-in's id reads");
    let pid: libc::pid_t = text(&pid).trim().parse().expect("a process id");
    let stand_in = Pinned::carrying(pid, "LINKS_CASE", tree.scratch.0.as_os_str())
        .expect("the stand-in is pinned");
    let own = records(&tree.scratch.0.join("stat")).expect("the stand-in's record reads");
    assert!(
        stand_in
            .wrote(&own[0])
            .expect("the stand-in's record is read"),
        "the stat record is the pinned stand-in's own"
    );
    let group = Stat::read(pin.pid)
        .expect("the tool's record reads")
        .expect("the tool stands")
        .group;
    assert_eq!(
        (own[0].parent, own[0].group),
        (pin.pid, group),
        "the stand-in is the tool's child in the tool's group"
    );
    Fed {
        tree,
        tool,
        pin,
        stand_in,
        answers,
        rest,
        asked,
    }
}

/// The tool is single-threaded while it waits for an answer, so a signal the case sends before it
/// writes that answer runs the tool's handler before the tool reads it. Held at the first answer, the
/// tool sends no second request, reaps the stand-in and exits 143 with both streams empty; the control
/// arm sends no signal and the check passes.
#[test]
fn a_sigterm_while_the_stand_in_holds_its_first_answer_exits_143_and_reaps_the_child() {
    arm(None, Held::First, Verdict::Passes);
    arm(Some(libc::SIGTERM), Held::First, Verdict::Passes);
}

/// Held at the last answer, `check` returns its pass or its refusals, and the tool prints neither: it
/// exits 128 plus the signal's number with both streams empty and the stand-in reaped. Each signalled
/// arm has a control that builds a fresh tree with the same verdict and prints the expected pass or
/// refusals.
#[test]
fn a_signal_while_the_stand_in_holds_its_last_answer_prints_no_line_and_exits_128_plus_its_number()
{
    arm(None, Held::Last, Verdict::Passes);
    arm(Some(libc::SIGINT), Held::Last, Verdict::Passes);
    arm(None, Held::Last, Verdict::Refuses);
    arm(Some(libc::SIGHUP), Held::Last, Verdict::Refuses);
}

/// `arm` sends `signal` when present while the stand-in holds the answer `at` names, feeds that one
/// answer and closes the FIFO. Without a signal it feeds every answer.
fn arm(signal: Option<i32>, at: Held, verdict: Verdict) {
    let mut fed = fed(verdict, at, Stdio::piped());
    let asked = fed.asked;
    match signal {
        Some(signal) => {
            assert_eq!(fed.pin.signal(signal).ok(), Some(true));
            fed.feed(1);
        }
        None => fed.feed(fed.rest.len()),
    }
    let (tree, stand_in, run) = fed.ended();
    if let Some(signal) = signal {
        assert_eq!(run.code, Some(128 + signal), "{signal}: {}", run.stderr);
        assert_eq!((run.stdout.as_str(), run.stderr.as_str()), ("", ""));
        assert_eq!(
            tree.requests().len(),
            asked,
            "no request follows the signal"
        );
        assert!(
            tree.ended_at_input_end(),
            "the stand-in read the end of its input"
        );
        assert!(stand_in.reaped(), "the tool reaped the stand-in");
    } else if verdict == Verdict::Refuses {
        assert_eq!(run.code, Some(2));
        assert_eq!(run.stdout, "");
        assert_eq!(run.stderr, REFUSED.concat());
        tree.asked();
    } else {
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        assert_eq!(run.stdout, PASS);
        tree.asked();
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
/// `watchable(tool)` succeeds, the test waits for a one-descriptor poll, which is the tool's wait for
/// room in its stream: the wait for an answer of the child polls two. When it fails, the test waits for
/// `sleeps_and_wakes(tool)`. A SIGTERM then ends the tool with exit 143 and the pipe holds the filler
/// alone. In the control the case reads the filler, and the tool writes both refusals and exits 2.
#[test]
fn a_sigterm_while_a_line_waits_for_a_full_pipe_exits_143_with_the_line_unwritten() {
    for signalled in [true, false] {
        let (mut reader, writer, size) = one_page();
        let mut fed = fed(Verdict::Refuses, Held::Last, Stdio::from(writer));
        fed.feed(fed.rest.len());
        let tool = u32::try_from(fed.pin.pid).expect("a process id is positive");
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
            (fed.pin.ended(), queued(&reader)),
            (false, size),
            "{signalled}: the first line waits for the full pipe"
        );
        let filler = vec![b'x'; size];
        let expected = if signalled {
            assert_eq!(fed.pin.signal(libc::SIGTERM).ok(), Some(true));
            assert!(
                waited(|| fed.pin.ended()),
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
        let (tree, _, run) = fed.ended();
        assert_eq!(
            (run.code, left),
            (Some(expected.0), expected.1),
            "{signalled}"
        );
        assert_eq!(run.stdout, "", "{signalled}");
        tree.asked();
    }
}

#[test]
fn a_start_with_sigchld_ignored_is_refused_before_the_child_starts() {
    for (disposition, ignored) in [
        ("--default-signal=CHLD", false),
        ("--ignore-signal=CHLD", true),
    ] {
        let mut tree = Tree::new("tool-sigchld");
        tree.models("runner", &ALL);
        tree.write_answers();
        let output = Command::new("/usr/bin/env")
            .arg(disposition)
            .arg(BINARY)
            .arg(&tree.scratch.0)
            .args(["model-links", "check", "--root"])
            .arg(&tree.root)
            .env_clear()
            .envs(tree.env.iter().map(|(key, value)| (key, value)))
            .stdin(Stdio::null())
            .output()
            .expect("env starts");
        if ignored {
            assert_eq!(output.status.code(), Some(2));
            assert_eq!(text(&output.stdout), "");
            assert_eq!(
                text(&output.stderr),
                "model-links: SIGCHLD is ignored, so the child's exit cannot be read\n"
            );
            assert!(!tree.started(), "no child starts");
        } else {
            assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
            assert!(tree.started(), "the child starts");
        }
    }
}
