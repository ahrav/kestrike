//! A holders' FIFO reads its end of file once every writer has closed its descriptor: the stand-in
//! opens the FIFO for writing as descriptor 3 and writes one byte, each process it starts inherits
//! that descriptor, and the case opens the read end without blocking ahead of the stand-in's start,
//! so the end of file that follows the byte comes from the last holder's close or end.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::bounded_start::{Bounds, Ended, start};
use kestrike_tools::json::Integer;
use kestrike_tools::process::Interrupt;
use kestrike_tools::temp_dir::make_temp_dir;

pub(super) const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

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
        let path = self.0.join(name);
        let made = Command::new("/usr/bin/mkfifo")
            .args(["-m", "600"])
            .arg(&path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("mkfifo starts");
        assert!(made.success(), "the FIFO {} is made", path.display());
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
            .expect("the FIFO's read end opens");
        (Holders { file, seen: 0 }, path)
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
        loop {
            match self.file.read(&mut bytes) {
                Ok(0) => return self.seen > 0,
                Ok(count) => self.seen += count,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return false,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => panic!("the holders' FIFO is read: {error}"),
            }
        }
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

/// `started` runs [`start`] on `program` with `args` under a requester pipe whose write end this
/// thread holds for the whole start, and with an interrupt record of its own.
pub(super) fn started(program: &Path, args: &[&str], seconds: u64, bytes: u64) -> Ended {
    let (reader, writer) = io::pipe().expect("the requester's pipe is made");
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let interrupt = Interrupt::new();
    let ended = start(
        program,
        &args,
        &bounds(seconds, bytes),
        reader.as_fd(),
        &interrupt,
    );
    drop(writer);
    ended
}

#[derive(Debug)]
pub(super) struct Ran {
    pub(super) status: ExitStatus,
    pub(super) stdout: Vec<u8>,
    pub(super) stderr: String,
}

/// `finished` reads both piped streams of `child` on two threads and waits up to [`PATIENCE`] for
/// its exit. On timeout, `finished` calls `child.kill()` and `child.wait()` and panics; the case
/// holds the child unreaped up to that kill.
pub(super) fn finished(mut child: Child) -> Ran {
    let out = child.stdout.take().expect("standard output is a pipe");
    let err = child.stderr.take().expect("standard error is a pipe");
    let drained = |mut stream: Box<dyn Read + Send>| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stream.read_to_end(&mut bytes);
            bytes
        })
    };
    let (out, err) = (drained(Box::new(out)), drained(Box::new(err)));
    let begun = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("the child is polled") {
            break status;
        }
        if begun.elapsed() > PATIENCE {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the child ran past {PATIENCE:?}");
        }
        thread::sleep(Duration::from_millis(5));
    };
    Ran {
        status,
        stdout: out.join().expect("the reader returns"),
        stderr: String::from_utf8_lossy(&err.join().expect("the reader returns")).into_owned(),
    }
}

/// `supervisor` returns a `Command` that runs the built binary's `bounded-start` with `args` through
/// `wrapper` when nonempty, in `scratch`, with `scratch` first on `PATH` so the tool
/// `scan-research-artifacts` starts the stand-in `git` there, and with both output streams piped.
pub(super) fn supervisor(scratch: &Scratch, wrapper: &[&str], args: &[&str]) -> Command {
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
        .arg("bounded-start")
        .args(args)
        .env("PATH", path)
        .current_dir(scratch.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}
