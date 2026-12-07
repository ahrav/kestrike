//! A holders' FIFO reads its end of file once every writer has closed its descriptor: the stand-in
//! opens the FIFO for writing as descriptor 3 and writes one byte, each process it starts inherits
//! that descriptor, and the case opens the read end without blocking ahead of the stand-in's start,
//! so the end of file that follows the byte comes from the last holder's close or end.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::bounded_start::{Bounds, Ended, start};
use kestrike_tools::json::Integer;
use kestrike_tools::process::Interrupt;
use kestrike_tools::temp_dir::make_temp_dir;

use crate::pre_push_checks::push::{BINARY, Tool, finished};
use crate::process_support::Pinned;
use crate::restart::{Start, started_again};

/// The longest wait of a case for a process it watches.
pub(super) const PATIENCE: Duration = Duration::from_secs(60);

/// `Scratch` removes its directory on drop.
pub(super) struct Scratch(PathBuf);

impl Scratch {
    /// `new` makes a directory of mode 0700 under the scratch root and keeps the path that the
    /// kernel gives for an open descriptor of it, so a link in the root's path stands resolved.
    pub(super) fn new() -> Self {
        let made = make_temp_dir("bounded-start-", crate::scratch_support::scratch_root())
            .expect("the scratch directory is made");
        let opened = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&made)
            .expect("the scratch directory opens");
        let place = fs::read_link(format!("/proc/self/fd/{}", opened.as_raw_fd()))
            .expect("the kernel names the scratch directory");
        Self(place)
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }

    pub(super) fn stand_in(&self, name: &str, body: &str) -> PathBuf {
        let path = self.0.join(name);
        crate::restart::executable(&path, &format!("#!/bin/sh\n{body}"));
        path
    }

    /// `holders` makes the FIFO `name` with mode 0600 and opens its read end.
    pub(super) fn holders(&self, name: &str) -> (Holders, PathBuf) {
        let path = self.fifo(name);
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
            .expect("the FIFO's read end opens");
        (Holders { file, seen: 0 }, path)
    }

    pub(super) fn fifo(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        let made = Command::new("/usr/bin/mkfifo")
            .args(["-m", "600"])
            .arg(&path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("mkfifo starts");
        assert!(made.success(), "the FIFO {} is made", path.display());
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `Holders` owns the FIFO's read end and counts the bytes it has read.
pub(super) struct Holders {
    file: File,
    seen: usize,
}

impl Holders {
    /// `read` takes what the FIFO holds and returns `true` at its end of file behind a byte.
    fn read(&mut self) -> bool {
        let mut bytes = [0; 64];
        for _ in 0..64 {
            match self.file.read(&mut bytes) {
                Ok(0) => return self.seen > 0,
                Ok(count) => self.seen += count,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return false,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => panic!("the holders' FIFO is read: {error}"),
            }
        }
        false
    }

    /// `started` waits up to [`PATIENCE`] for a holder's byte.
    pub(super) fn started(&mut self) -> bool {
        let begun = Instant::now();
        while begun.elapsed() < PATIENCE {
            let ended = self.read();
            if self.seen > 0 || ended {
                return true;
            }
            thread::sleep(Duration::from_millis(2));
        }
        false
    }

    /// `ended` waits up to [`PATIENCE`] for the end of file behind a holder's byte.
    pub(super) fn ended(&mut self) -> bool {
        let begun = Instant::now();
        while begun.elapsed() < PATIENCE {
            if self.read() {
                return true;
            }
            thread::sleep(Duration::from_millis(2));
        }
        false
    }

    /// `held` returns `true` when `seen` is positive and the FIFO's read stops with `WouldBlock`.
    pub(super) fn held(&mut self) -> bool {
        !self.read() && self.seen > 0
    }
}

pub(super) fn bounds(seconds: u64, bytes: u64) -> Bounds {
    Bounds::new(&Integer::from(seconds), &Integer::from(bytes)).expect("the bounds hold")
}

/// The variable that names the directory of a started role, which holds its request and its end.
const PLACE: &str = "BOUNDED_START_PLACE";

const PLANTED: &str = "exec 9</dev/null; exec \"$0\" \"$@\"";

pub(super) const SCRATCH: &str = "BOUNDED_START_SCRATCH";

const ROLE: &str = "bounded_start::support::a_started_role_supervises_the_start_its_request_names";

/// The supervisor runs [`start`] in a separate test process, so only the supervisor's descendants
/// inherit the start's pipes.
pub(super) struct Isolated {
    child: Child,
    start: Start,
}

impl Isolated {
    /// `new` starts the role on `program` with `args` under `seconds` and `bytes`, with `input` as
    /// the role's standard input, which [`start`] watches as the requester's descriptor.
    pub(super) fn new(
        program: &Path,
        args: &[&str],
        seconds: u64,
        bytes: u64,
        input: Stdio,
    ) -> Self {
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", PLANTED])
            .arg(std::env::current_exe().expect("the test executable"))
            .args(["--exact", ROLE, "--test-threads", "1"])
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let start = Start::of(&mut command, PLACE);
        let mut request = format!("{seconds}\n{bytes}\n{}\n", program.display());
        for arg in args {
            request.push_str(arg);
            request.push('\n');
        }
        written(&start.place().join("request"), request.as_bytes());
        let child = command.spawn().expect("the role starts");
        Self { child, start }
    }

    pub(super) fn input(&mut self) -> Option<ChildStdin> {
        self.child.stdin.take()
    }

    pub(super) fn pinned(&self) -> Pinned {
        Pinned::child(&self.child)
    }

    /// `ended` waits for the role through [`finished`] and reads the end it wrote.
    pub(super) fn ended(self) -> Ended {
        self.timed().0
    }

    pub(super) fn timed(self) -> (Ended, Duration) {
        let ran = finished(Tool::from(self.child));
        let shown = format!("{ran:?}");
        assert_eq!(ran.code, Some(0), "the role ran: {shown}");
        let place = self.start.place();
        let read = |name: &str| {
            fs::read(place.join(name)).unwrap_or_else(|error| panic!("{name}: {error}: {shown}"))
        };
        let text = |name: &str| String::from_utf8(read(name)).expect("the role writes UTF-8");
        let elapsed = Duration::from_millis(text("elapsed").parse().expect("milliseconds"));
        let kind = text("kind");
        let ended = match kind.split_once(' ') {
            Some(("clean", code)) => Ended::Clean {
                code: code.parse().expect("an exit code"),
                stdout: read("stdout"),
                stderr: read("stderr"),
            },
            _ if kind == "refused" => Ended::Refused(text("reason")),
            _ if kind == "stopped" => Ended::Stopped(text("reason")),
            _ => panic!("the role wrote the end {kind:?}"),
        };
        (ended, elapsed)
    }
}

fn written(path: &Path, bytes: &[u8]) {
    File::create_new(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `started` runs [`start`] in a role on `program` with `args` under a requester pipe whose write
/// end this thread holds for the whole start.
pub(super) fn started(program: &Path, args: &[&str], seconds: u64, bytes: u64) -> Ended {
    let mut isolated = Isolated::new(program, args, seconds, bytes, Stdio::piped());
    let input = isolated.input();
    let ended = isolated.ended();
    drop(input);
    ended
}

/// In a process started by [`Isolated::new`], the role reads its request, runs [`start`] with
/// its own standard input as the requester's descriptor and writes the end; in every other process
/// it returns at once.
#[test]
fn a_started_role_supervises_the_start_its_request_names() {
    let Some(place) = started_again(PLACE) else {
        return;
    };
    let request = fs::read_to_string(place.join("request")).expect("the request reads");
    let mut lines = request.lines();
    let mut number = || {
        lines
            .next()
            .and_then(|line| line.parse().ok())
            .expect("a number")
    };
    let (seconds, bytes) = (number(), number());
    let program = PathBuf::from(lines.next().expect("a program"));
    let args: Vec<OsString> = lines.map(OsString::from).collect();
    assert!(
        fs::metadata("/proc/self/fd/9").is_ok(),
        "the role holds the planted descriptor 9"
    );
    let interrupt = Interrupt::new();
    let stdin = io::stdin();
    let begun = Instant::now();
    let ended = start(
        &program,
        &args,
        bounds(seconds, bytes),
        stdin.as_fd(),
        &interrupt,
    );
    let elapsed = begun.elapsed().as_millis().to_string();
    let (kind, reason, stdout, stderr) = match ended {
        Ended::Clean {
            code,
            stdout,
            stderr,
        } => (format!("clean {code}"), String::new(), stdout, stderr),
        Ended::Refused(reason) => ("refused".to_owned(), reason, Vec::new(), Vec::new()),
        Ended::Stopped(reason) => ("stopped".to_owned(), reason, Vec::new(), Vec::new()),
    };
    written(&place.join("stdout"), &stdout);
    written(&place.join("stderr"), &stderr);
    written(&place.join("reason"), reason.as_bytes());
    written(&place.join("elapsed"), elapsed.as_bytes());
    written(&place.join("kind"), kind.as_bytes());
}

/// `tool` returns a `Command` that runs the built binary's tool `words[0]` with the words behind
/// it, through `wrapper` when nonempty, in `scratch`, with `scratch` first on `PATH` so the tool
/// `scan-research-artifacts` starts the stand-in `git` there, with `scratch` as the value of
/// [`SCRATCH`], and with both output streams piped.
pub(super) fn tool(scratch: &Scratch, wrapper: &[&str], words: &[&str]) -> Command {
    let mut path = scratch.path().as_os_str().to_owned();
    if let Some(host) = std::env::var_os("PATH") {
        path.push(":");
        path.push(host);
    }
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut command = match wrapper.split_first() {
        Some((program, words)) => {
            let mut command = Command::new(program);
            command.args(words).arg(BINARY);
            command
        }
        None => Command::new(BINARY),
    };
    command
        .arg(top)
        .args(words)
        .env("PATH", path)
        .env(SCRATCH, scratch.path())
        .current_dir(scratch.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

pub(super) fn supervisor(scratch: &Scratch, wrapper: &[&str], args: &[&str]) -> Command {
    tool(scratch, wrapper, &[&["bounded-start"], args].concat())
}
