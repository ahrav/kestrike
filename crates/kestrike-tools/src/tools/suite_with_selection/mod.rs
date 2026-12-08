//! Runs the workspace suite, then judges the selection that run made.
//!
//! Usage: `suite-with-selection [CARGO-ARGUMENT...] [-- TEST-ARGUMENT...]`
//!
//! A caller runs this tool where it would run `cargo test --workspace --no-fail-fast`, from the checkout's
//! root, with the environment it would give that command: the tool changes no variable, so the target
//! directory, the profile and the toolchain are the caller's. It runs four commands in order, each with the
//! caller's standard input:
//!
//! 1. `cargo test --workspace --no-fail-fast` with the tool's own arguments behind it. Both of the suite's
//!    streams are one file, which Cargo and the test binaries write directly, and the tool copies what
//!    stands in that file to its standard output every tenth of a second while the suite runs and once
//!    more when it has ended. A caller's log therefore holds the suite's text as the suite wrote it, the
//!    two streams in the order of their writes, and holds the lines a hung suite printed. The tool reads
//!    the file 65,536 bytes at a time, so its memory does not grow with what the suite prints.
//! 2. `cargo test --workspace -- --list`, both streams into a second file.
//! 3. `cargo test --workspace -- --list --ignored`, both streams into a third file. Each listing gets the
//!    arguments the caller gave ahead of `--`, so that it reads the build the suite ran and builds
//!    nothing, and none of those behind `--`: a filter on the run is then no filter on the listing, and
//!    the judge refuses the run for the tests it filtered out. A test filter ahead of `--` filters the
//!    listings as it filters the run, and the judge refuses that run too: each target's summary counts the
//!    tests a filter left out, and the judge takes no count but 0. A listing that ends nonzero is printed
//!    on standard error.
//! 4. The selector's `run --cfg ordinary --arch ARCH`, judged in this process, over the three files and
//!    the suite's status, ARCH being what `uname -m` prints. The judge's report goes to standard output as
//!    one line behind the suite's text, and its own lines go to standard error.
//!
//! Behind the judge's lines the tool writes one line on standard error that names the four statuses and
//! the status they give, `exit N`. A status is a command's exit status, or 128 plus the number of the
//! signal that ended it. N is the first of the four that is nonzero, in the order above, and 0 where each
//! is 0: a failed suite gives the suite's status whatever the judge says, and a suite that passed gives a
//! nonzero status where a listing failed or the judge refused or could not judge. The tool ends with N
//! where it then removes its directory.
//!
//! The three files and the judge's two outputs stand in a directory that the tool makes under `TMPDIR`,
//! or under `/tmp` where `TMPDIR` is unset or empty, and the tool removes the directory before it ends. A
//! removal that fails ends the tool 1 behind a line that names the directory and the error. That line
//! stands behind the line of the four statuses, which the tool wrote ahead of the removal, so a run
//! whose statuses are each 0 then ends 1 with `exit 0` in its second to last line. The tool
//! reaches its files by their names under that parent, so before it makes its directory it judges the
//! parent, as [`refused`] states: the parent's owner is the tool's effective user or root, and where its
//! group or other users can write it, it is sticky. Under such a parent the tool's user and root alone
//! can rename the tool's directory. The tool refuses another parent with one line and exit 1, having
//! started no command. It trusts the directories above the parent, and a link at the parent's own name
//! is judged by the directory it names. It takes the owner's id as the kernel reports it in the tool's
//! own user namespace, and it does not read how the parent's file system is mounted: an owner that a
//! user namespace or an ID-mapped mount shows as the tool's user or as root passes as that user.
//!
//! The tool starts children and reads their exits, so it refuses a start with SIGCHLD ignored or set to
//! `SA_NOCLDWAIT`, under which the kernel reaps each child and every wait fails: one line and exit 1.
//! The tool is the one waiter of each command it starts, so a command's process id names that command
//! until the tool's wait reads its end. The tool sends a command a signal at two points alone, each
//! ahead of a wait that has not yet read the command's end: a stop signal at the head of a pass over the
//! running command, ahead of that pass's look at it, and SIGTERM behind a write that failed, ahead of
//! the wait for the command. Where a look or a wait fails, the tool ends 1 with a line and sends the
//! command nothing further, since its process id may by then name another process; a signal sent ahead
//! of that look stays sent. The tool catches SIGXFSZ, ahead of the stop signals' handlers, so a write
//! past the caller's file size limit is a write that fails, with the end stated below.
//!
//! On
//! SIGTERM, SIGINT or SIGHUP it sends that signal once to the command that runs, or to the next one it
//! starts where none runs, waits for that command, removes the directory and ends with 128 plus the
//! signal's number, with no report. It signals the one child it has not yet reaped and no other process:
//! a test binary that outlives a stopped Cargo is left to the caller, as it is when the caller stops a
//! plain `cargo test`.
//!
//! A caller that has stopped reading does not hold a stop back. The tool writes to its two streams in
//! pieces of at most `PIPE_BUF` bytes, each once `poll` reports that the stream takes data, so a write to
//! a pipe does not wait, and it looks for a stop signal ahead of each piece and every 20 ms while the
//! stream takes none, through the crate's [`writable`](crate::stream::writable). A stop then gives up
//! what is left to write: it reaches the command that runs as above, and where it arrives behind the last
//! command it ends the tool the same way. The tool reads the stop record at those two places alone, a
//! pass over a running command and a write. A stop that arrives behind the tool's last write, while it
//! removes its directory, changes nothing: the four commands have ended and their line is written, and
//! the tool ends with the status that line names. A stream that reports an error or a hang-up, a `poll`
//! that fails, and a stream opened for reading alone do not wait: the write that follows fails, with the
//! end stated below.
//!
//! The one line of a refusal, of a stop, of a fault and of a failed removal is written to standard error
//! in pieces of at most `PIPE_BUF` bytes, each where the stream takes data at once. Where it takes none,
//! the rest of the line is dropped and the tool's exit status alone states the end.
//!
//! A write that fails, as one does when the caller has closed standard output, ends the tool 1 behind a
//! line that names the error. The tool first sends SIGTERM to the command that runs, waits for it and
//! removes the directory. A command that cannot be started ends the tool the same way, and so does a
//! `uname` whose output is no UTF-8 text: the tool then starts no judge.
//!
//! The judgment is a caller's own and credits no record: only a lane's receipt does. Here a process of the
//! suite holds a descriptor of the suite's file and the listings stand behind the run, where
//! `scripts/rust-lane.sh workspace` judges its listings ahead of the suite and copies the suite's output
//! through a pipe of its own.
//!
//! The tool runs on Linux. On another target `run` writes that to standard error and returns 2.

pub const NAME: &str = "suite-with-selection";

#[cfg(target_os = "linux")]
pub use linux::{refused, run};

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::{OsStr, OsString};
    use std::fs::{self, File};
    use std::io::{self, Read};
    use std::os::fd::AsFd;
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::process::ExitStatusExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::NAME;
    use crate::ownership::SHARED;
    use crate::process::{INTERRUPT, Interrupted, install_handlers, refuse_ignored_sigchld};
    use crate::stream::{catch_file_size_signal, writable};
    use crate::temp_dir::make_temp_dir;

    /// The sticky bit of a directory's mode, under which an entry is renamed or removed by its own owner,
    /// by the directory's owner and by root alone.
    const STICKY: u32 = 0o1000;

    /// The descriptors of the caller's two streams.
    const OUT: libc::c_int = 1;
    const ERR: libc::c_int = 2;
    /// The most bytes of a file that the tool holds at once while it copies the file to a stream.
    const PIECE: usize = 1 << 16;
    /// The time between two looks at a running command's file and at the stop record.
    const TICK: Duration = Duration::from_millis(100);
    /// The pause between two polls of a running command inside one [`TICK`].
    const PAUSE: Duration = Duration::from_millis(5);
    const PREFIX: &str = "suite-with-selection.";

    /// Why the tool ends ahead of its last line.
    #[derive(Debug)]
    enum End {
        /// A stop signal arrived, and the command that ran then has ended or no command ran.
        Stop(i32),
        /// A write to a caller's stream failed; a command did not start, or the look at a running command
        /// failed; `uname` printed no UTF-8 text; or a file of the work directory could not be made, opened,
        /// read or shared with a command.
        /// The text is the tool's line without its name.
        Fault(String),
    }

    /// The exit status of an ended command: its code, or 128 plus the number of the signal that ended it.
    fn status_of(status: ExitStatus) -> i32 {
        status
            .code()
            .or_else(|| status.signal().map(|signal| 128 + signal))
            .expect("an ended command has a code or a signal")
    }

    /// Sends `signal` to `child`, which this process has not reaped, and to no other process.
    fn send(child: &Child, signal: i32) {
        let Ok(pid) = libc::pid_t::try_from(child.id()) else {
            return;
        };
        // SAFETY: `pid` is the id of a child that this process started and has not waited for, so the id names
        // that child until the wait; `kill` reads its two arguments by value.
        unsafe { libc::kill(pid, signal) };
    }

    /// `ended` runs `command`, calling `waiting` every [`TICK`] while it runs, and returns its status. The first stop
    /// signal to arrive is sent to the command once, and [`End::Stop`] is returned when the command has ended.
    /// Where `waiting` returns a fault, the command is sent SIGTERM and waited for ahead of the fault.
    ///
    /// Each signal goes out ahead of a wait that has not read the command's end: the stop signal at the head
    /// of a pass, ahead of that pass's look at the command, and SIGTERM ahead of the wait behind a fault. The
    /// calling process is the command's one waiter, so the command's id names it at both. Where a pass's look
    /// at the command fails, a fault is returned and the command is sent nothing further.
    fn ended(
        command: &mut Command,
        mut waiting: impl FnMut() -> Result<(), End>,
    ) -> Result<i32, End> {
        let program = command.get_program().to_string_lossy().into_owned();
        let mut child = command
            .spawn()
            .map_err(|error| End::Fault(format!("cannot start {program}: {error}")))?;
        let mut sent = false;
        let mut next = Instant::now() + TICK;
        loop {
            let stopped = INTERRUPT.recorded();
            if let (Some(signal), false) = (stopped, sent) {
                send(&child, signal);
                sent = true;
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    return stopped.map_or(Ok(status_of(status)), |signal| Err(End::Stop(signal)));
                }
                Ok(None) => {}
                // The failed look leaves the child's state unknown: where the kernel has reaped it, its
                // id may name another process, so the command is sent nothing behind this look. A stop
                // signal that this pass sent went out ahead of the look.
                Err(error) => {
                    return Err(End::Fault(format!("cannot wait for {program}: {error}")));
                }
            }
            if Instant::now() < next {
                thread::sleep(PAUSE);
                continue;
            }
            next = Instant::now() + TICK;
            match waiting() {
                // The stop that ended the write is sent to the command at the loop's head.
                Ok(()) | Err(End::Stop(_)) => {}
                Err(fault) => {
                    send(&child, libc::SIGTERM);
                    let _ = child.wait();
                    return Err(fault);
                }
            }
        }
    }

    /// Whether standard error takes data at once.
    fn takes() -> bool {
        let mut polled = libc::pollfd {
            fd: ERR,
            events: libc::POLLOUT,
            revents: 0,
        };
        // SAFETY: `polled` is one initialized `pollfd` that outlives the call, and the count is 1.
        let ready = unsafe { libc::poll(&mut polled, 1, 0) };
        ready > 0
    }

    /// Waits until `sink`, the descriptor of one of the caller's two streams, can take a write, as
    /// [`writable`] waits, and returns [`End::Stop`] where a stop signal arrives first. A stream that
    /// reports an error or a hang-up, a failed poll and a stream opened for reading alone return at once,
    /// and the write that follows reports the failure.
    fn ready(sink: libc::c_int) -> Result<(), End> {
        let check = || INTERRUPT.check();
        let waited = if sink == OUT {
            writable(io::stdout().as_fd(), check)
        } else {
            writable(io::stderr().as_fd(), check)
        };
        waited.map_err(|Interrupted(signal)| End::Stop(signal))
    }

    /// Writes `data` to the descriptor `sink`, and returns [`End::Stop`] where a stop signal has arrived before
    /// the sink took all of it. A piece is at most `PIPE_BUF` bytes and is written once [`ready`] returns: a
    /// pipe that takes data takes that many bytes whole, so the write does not wait, and a stop that
    /// arrives behind the look for one is seen ahead of the next piece.
    fn put(sink: libc::c_int, data: &[u8]) -> Result<(), End> {
        let mut left = data;
        while !left.is_empty() {
            if let Some(signal) = INTERRUPT.recorded() {
                return Err(End::Stop(signal));
            }
            ready(sink)?;
            let piece = &left[..left.len().min(libc::PIPE_BUF)];
            // SAFETY: `piece` is a live slice, and the call reads at most `piece.len()` bytes from its start.
            let wrote = unsafe { libc::write(sink, piece.as_ptr().cast(), piece.len()) };
            match usize::try_from(wrote) {
                Ok(wrote) => left = &left[wrote..],
                Err(_) => {
                    let error = io::Error::last_os_error();
                    if !matches!(
                        error.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                    ) {
                        return Err(End::Fault(format!(
                            "cannot write to descriptor {sink}: {error}"
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    /// Writes what `source` holds from its position onward to the descriptor `sink`, with at most [`PIECE`]
    /// bytes of it in memory at a time.
    fn copy(source: &mut File, sink: libc::c_int) -> Result<(), End> {
        let mut piece = vec![0; PIECE];
        loop {
            let read = match source.read(&mut piece) {
                Ok(0) => return Ok(()),
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    return Err(End::Fault(format!("cannot read the work file: {error}")));
                }
            };
            put(sink, &piece[..read])?;
        }
    }

    fn made(path: &Path) -> Result<File, End> {
        File::create(path)
            .map_err(|error| End::Fault(format!("cannot make {}: {error}", path.display())))
    }

    fn opened(path: &Path) -> Result<File, End> {
        File::open(path)
            .map_err(|error| End::Fault(format!("cannot read {}: {error}", path.display())))
    }

    /// `command` with `sink` as both of its streams.
    fn into(command: &mut Command, sink: &File) -> Result<(), End> {
        let cloned = |file: &File| {
            file.try_clone()
                .map(Stdio::from)
                .map_err(|error| End::Fault(format!("cannot share a work file: {error}")))
        };
        command.stdout(cloned(sink)?).stderr(cloned(sink)?);
        Ok(())
    }

    /// What `uname -m` prints, without the space around it. Output that is no UTF-8 is a fault: the judge
    /// is asked for the architecture `uname` printed and for no other.
    fn architecture() -> Result<String, End> {
        let printed = Command::new("uname")
            .arg("-m")
            .stderr(Stdio::inherit())
            .output()
            .map_err(|error| End::Fault(format!("cannot start uname: {error}")))?;
        let text = String::from_utf8(printed.stdout)
            .map_err(|error| End::Fault(format!("uname printed no UTF-8 text: {error}")))?;
        Ok(text.trim().to_owned())
    }

    /// Runs the suite, the listings and the judge with their files under `work`, and returns the tool's status.
    fn judged(top: &Path, work: &Path, arguments: &[OsString]) -> Result<i32, End> {
        let [output, listing, ignored, report, lines] = [
            "run.txt",
            "list.txt",
            "ignored.txt",
            "report.json",
            "judge.txt",
        ]
        .map(|name| work.join(name));
        let cut = arguments
            .iter()
            .position(|argument| argument == "--")
            .unwrap_or(arguments.len());
        let mut statuses = Vec::with_capacity(4);
        {
            let sink = made(&output)?;
            let mut written = opened(&output)?;
            let mut suite = Command::new("cargo");
            suite
                .args(["test", "--workspace", "--no-fail-fast"])
                .args(arguments);
            into(&mut suite, &sink)?;
            statuses.push(ended(&mut suite, || copy(&mut written, OUT))?);
            copy(&mut written, OUT)?;
        }
        for (path, last) in [(&listing, None), (&ignored, Some("--ignored"))] {
            let sink = made(path)?;
            let mut listed = Command::new("cargo");
            listed
                .args(["test", "--workspace"])
                .args(&arguments[..cut])
                .args(["--", "--list"])
                .args(last);
            into(&mut listed, &sink)?;
            let status = ended(&mut listed, || Ok(()))?;
            statuses.push(status);
            if status != 0 {
                copy(&mut opened(path)?, ERR)?;
            }
        }
        let arch = architecture()?;
        {
            let words: Vec<OsString> = [
                "run".into(),
                "--cfg".into(),
                "ordinary".into(),
                "--arch".into(),
                arch.into(),
                "--list".into(),
                listing.clone().into_os_string(),
                "--ignored".into(),
                ignored.clone().into_os_string(),
                "--output".into(),
                output.clone().into_os_string(),
                "--exit".into(),
                statuses[0].to_string().into(),
            ]
            .into();
            let (mut judged, mut said) = (made(&report)?, made(&lines)?);
            statuses.push(i32::from(crate::selector::serve(
                top,
                &words,
                &mut judged,
                &mut said,
            )));
        }
        for (path, sink) in [(&report, OUT), (&lines, ERR)] {
            copy(&mut opened(path)?, sink)?;
        }
        let code = statuses
            .iter()
            .copied()
            .find(|&status| status != 0)
            .unwrap_or(0);
        put(
        ERR,
        format!(
            "{NAME}: exit {code}: the suite ended {}, the listing {}, the ignored listing {}, the selection \
             judge {}\n",
            statuses[0], statuses[1], statuses[2], statuses[3]
        )
        .as_bytes(),
    )?;
        Ok(code)
    }

    /// Why a directory with the owner `owner` and the mode `mode` holds no work directory of a tool whose
    /// effective user is `user`, or `None` where it may. The tool reaches its work directory by its name in
    /// that parent, and whoever can rename an entry of the parent can put another directory under the name:
    /// the parent's owner, and each account that can write the parent unless the parent is sticky. So the
    /// owner is `user` or root, and a parent that its group or other users can write is sticky.
    pub fn refused(owner: u32, mode: u32, user: u32) -> Option<&'static str> {
        if owner != user && owner != 0 {
            Some("is owned by another user, who can rename the tool's directory there")
        } else if mode & SHARED != 0 && mode & STICKY == 0 {
            Some(
                "can be written by its group or by other users and is not sticky, so another user can \
                 rename the tool's directory there",
            )
        } else {
            None
        }
    }

    /// The refusal of the work directory's parent `parent`, or `None` where the tool may make its
    /// directory there: the parent is a directory that [`refused`] passes for the tool's effective user.
    fn parent_refusal(parent: &Path) -> Option<String> {
        let shown = parent.display();
        let found = match fs::metadata(parent) {
            Ok(found) => found,
            Err(error) => {
                return Some(format!(
                    "the work directory's parent {shown} cannot be read: {error}"
                ));
            }
        };
        if !found.is_dir() {
            return Some(format!(
                "the work directory's parent {shown} is no directory"
            ));
        }
        // SAFETY: `geteuid` takes no argument, touches no memory of the caller and always succeeds.
        let user = unsafe { libc::geteuid() };
        refused(found.uid(), found.mode(), user).map(|why| {
            format!("the work directory's parent {shown} {why}; name another directory in TMPDIR")
        })
    }

    /// Writes `line` to standard error in pieces of at most `PIPE_BUF` bytes, each where the stream takes
    /// data at once, as [`put`] writes its pieces: a pipe that takes data takes such a piece whole, so no
    /// write waits. Where the stream takes no data, or a write fails or moves no byte, the rest of the line
    /// is dropped.
    fn say(line: &str) {
        let mut left = line.as_bytes();
        while !left.is_empty() && takes() {
            let piece = &left[..left.len().min(libc::PIPE_BUF)];
            // SAFETY: `piece` is a live slice, and the call reads at most `piece.len()` bytes from its start.
            let wrote = unsafe { libc::write(ERR, piece.as_ptr().cast(), piece.len()) };
            match usize::try_from(wrote) {
                Ok(0) => return,
                Ok(wrote) => left = &left[wrote..],
                Err(_) if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return,
            }
        }
    }

    /// The directory the work directory is made in: `TMPDIR` where it is set and not empty, else `/tmp`.
    fn parent(tmpdir: Option<&OsStr>) -> PathBuf {
        tmpdir
            .filter(|path| !path.is_empty())
            .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
    }

    /// The tool's exit code for the status `code`: a status is 0 to 255, and any other reads 1.
    fn exit(code: i32) -> u8 {
        u8::try_from(code).unwrap_or(1)
    }

    pub fn run_tool(top: &Path, arguments: &[OsString], tmpdir: Option<&OsStr>) -> u8 {
        if let Err(error) = catch_file_size_signal() {
            say(&format!("{NAME}: cannot catch SIGXFSZ: {error}\n"));
            return 1;
        }
        if let Err(error) = install_handlers() {
            say(&format!(
                "{NAME}: cannot handle the stop signals: {error}\n"
            ));
            return 1;
        }
        if let Err(reason) = refuse_ignored_sigchld() {
            say(&format!("{NAME}: {reason}\n"));
            return 1;
        }
        let parent = parent(tmpdir);
        if let Some(refusal) = parent_refusal(&parent) {
            say(&format!("{NAME}: {refusal}\n"));
            return 1;
        }
        let work = match make_temp_dir(PREFIX, &parent) {
            Ok(work) => work,
            Err(error) => {
                say(&format!("{NAME}: {error}\n"));
                return 1;
            }
        };
        let ended = judged(top, &work, arguments);
        let removed = fs::remove_dir_all(&work);
        let code = match ended {
            Ok(code) => exit(code),
            Err(End::Stop(signal)) => {
                say(&format!("{NAME}: stopped by signal {signal}\n"));
                exit(128 + signal)
            }
            Err(End::Fault(fault)) => {
                say(&format!("{NAME}: {fault}\n"));
                1
            }
        };
        match removed {
            Ok(()) => code,
            Err(error) => {
                say(&format!(
                    "{NAME}: cannot remove the work directory {}: {error}\n",
                    work.display()
                ));
                1
            }
        }
    }

    /// Runs the tool over the checkout at `top` with the arguments `args` and returns its exit code.
    ///
    /// `run` is meant to run once, in a process of its own. It installs handlers of SIGXFSZ, SIGTERM,
    /// SIGINT and SIGHUP that stay behind its return, unblocks the three stop signals in the calling
    /// thread, and keeps a stop signal that the process ignored at its start ignored. The calling
    /// process has no other waiter while `run` runs: no other code of it waits for any child, so each
    /// command `run` starts stays unreaped, and its id its own, until `run`'s wait reads its end.
    pub fn run(top: &Path, args: &[OsString]) -> u8 {
        run_tool(top, args, std::env::var_os("TMPDIR").as_deref())
    }
}

/// On a target other than Linux, `run` writes the Linux requirement to standard error and returns 2.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"suite-with-selection: error: the tool needs Linux\n");
    2
}
