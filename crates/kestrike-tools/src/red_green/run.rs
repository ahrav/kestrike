//! A red-green run: the rejections found before any worktree or build, the creation of the build and
//! receipt directories, the legs, the receipt and the lines that report the outcome.
//!
//! Each leg starts [`Facts::program`] as the tool `reproduce-test` in the leg's worktree.
//! Every Git child starts with the environment of [`git::push_environ`] and SIGXFSZ at its
//! default action, in the invoking directory except the overlay's checkout, which starts in the base
//! worktree; the run preserves its process environment. The run catches SIGXFSZ with a handler that
//! does nothing, so a write past the soft file size limit fails with `EFBIG` and reaches the run's
//! refusals, and `execve` resets the signal to its default action in each child. The handlers of SIGINT,
//! SIGTERM and SIGHUP record into the facts' record whatever disposition the process inherited. Until
//! the run directory stands, a recorded signal ends the run at the next check with 128 plus its number
//! and no output, and a Git child that runs then is killed. Once the legs end, the three signals are
//! ignored, and the cleanup's Git children start with them ignored. [`Facts`] holds what a caller may
//! set in the place of the host's own: the user ID the ownership checks judge by, the run directory's
//! name, the maker of the temporary directory, the program each leg starts, the start of a runner and
//! the signal record.
//!
//! [`run`] and [`run_with`] each serve one call per process: the handlers they register stay, the three
//! signals stay unblocked in the calling thread and ignored after the legs, and the record is never
//! cleared, so a second call in the same process reads the first call's signal.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use super::legs::Run;
use super::options::{self, Options};
use super::record::{self, Record};
use super::tree;
use crate::args::Parsed;
use crate::environ::Environ;
use crate::git;
pub(super) use crate::hook::argument as os;
pub(super) use crate::hook::short;
use crate::ownership::{self, PathError};
use crate::paths;
use crate::plants::UNANNOUNCED;
use crate::process::{self, INTERRUPT, Interrupt, Interrupted};
use crate::python;
use crate::temp_dir::{self, TempDirError};
use crate::text::{Text, text};
use crate::tools::record_places::top::{Launch, named};

pub use super::options::TOOL;

const USAGE: &str =
    "usage: red-green [-h] --package PACKAGE --target TARGET --test TEST --expect EXPECT
                 --carry CARRY [CARRY ...] [--base BASE] [--head HEAD]
                 [--watchdog WATCHDOG] [--artifacts ARTIFACTS] [--cargo CARGO]
                 [--release]";

const OPTIONS: &str = "options:
  -h, --help            show this help message and exit
  --package PACKAGE
  --target TARGET       lib or an integration test target name
  --test TEST           the full test ID as the harness lists it
  --expect EXPECT       a substring of the base leg's failing attempt output
                        outside libtest framing and backtraces; choose text
                        specific to the intended failure, such as its
                        assertion message
  --carry CARRY [CARRY ...]
                        test files from the head
  --base BASE           default: the merge base of the head with the
                        remote-tracking ref refs/remotes/origin/main
  --head HEAD
  --watchdog WATCHDOG   seconds per attempt (default 1500)
  --artifacts ARTIFACTS
                        receipt parent directory (default target/red-green)
  --cargo CARGO
  --release             build the release profile
";

/// The prefix of the run's temporary directory.
pub const TEMP_PREFIX: &str = "kestrike-red-green-";

/// The remote-tracking ref whose merge base with the head is the default base.
const MAIN: &str = "refs/remotes/origin/main";

/// The file that holds the kernel's overflow user ID, the owner's ID that `stat` gives for an entry
/// whose owner the process's user namespace leaves unmapped.
const OVERFLOW: &str = "/proc/sys/kernel/overflowuid";

/// `read_as` states, for the line of a refused directory, what was read of the entries the line names.
/// `entries` holds each named entry that `stat` read, with the owner's ID and the mode. The text gives
/// both values of each entry and then `uid`, the ID that judged them. It marks an entry that reads as
/// `uid`'s own with no write bit for its group or other users as one with no fault of its own: the
/// check names such an entry for a link or a directory on the way to it.
///
/// `overflow` holds the kernel's overflow ID and whether root is shown to be unmapped: whether the
/// owner of [`OVERFLOW`], a file of the initial namespace's root, reads as that ID. Where an owner's
/// ID is neither `uid` nor root's and equals the overflow ID, the text says what reads as that ID: the
/// account that holds it and each owner the process's user namespace leaves unmapped. It names root
/// among those owners only where root is shown to be unmapped, since on a host with no user namespace
/// the ID is the account's alone. In a user namespace that leaves root unmapped, each directory of
/// root's reads so, and no directory below one passes. The text is empty for no entry.
fn read_as(entries: &[(Text, u32, u32)], uid: u32, overflow: Option<(u32, bool)>) -> Text {
    let Some(last) = entries.len().checked_sub(1) else {
        return Text::new();
    };
    let mut read = Text::from("; ");
    for (at, (name, owner, mode)) in entries.iter().enumerate() {
        let verb = if at == 0 { " reads as" } else { " as" };
        let way = if *owner == uid && mode & ownership::SHARED == 0 {
            " (no fault of its own: the way to it has one)"
        } else {
            ""
        };
        let behind = match last - at {
            0 => "",
            1 => " and ",
            _ => ", ",
        };
        let values = format!(
            "{verb} owned by the user id {owner} at mode {:04o}{way}{behind}",
            mode & 0o7777
        );
        read = text!(read, name, Text::from(values));
    }
    read = text!(read, Text::from(format!(", and your user id is {uid}")));
    let foreign =
        |owner: u32| ![uid, 0].contains(&owner) && entries.iter().any(|read| read.1 == owner);
    if let Some((id, unmapped)) = overflow.filter(|(id, _)| foreign(*id)) {
        let said = if unmapped {
            format!(
                "; {id} is the kernel's overflow id, which each owner that this process's user \
                 namespace leaves unmapped reads as, root among them"
            )
        } else {
            format!(
                "; {id} is the kernel's overflow id, which the account of that id and each owner \
                 that this process's user namespace leaves unmapped read as"
            )
        };
        read = text!(read, Text::from(said));
    }
    read
}

/// Git prints an object ID as its digits and one line feed. `full_id` accepts that exact form at `len`
/// digits, so a name, an abbreviated ID and an ID of the other hash width each give `None`.
fn full_id(reply: &[u8], len: usize) -> Option<Text> {
    reply
        .strip_suffix(b"\n")
        .and_then(|id| std::str::from_utf8(id).ok())
        .filter(|id| git::is_object_id(id) && id.len() == len)
        .map(Text::from)
}

/// The host facts a caller may replace. The run reads its environment, its working directory, its
/// process ID and the clock itself, so a caller that varies those starts a process of its own.
pub struct Facts<'a> {
    /// The user ID by which the ownership checks and the lock judge an owner.
    pub uid: u32,
    /// The run directory's name, one normal path component; `None` names it `local-SECONDS-PID` from
    /// the wall clock's whole seconds and the process ID. Any other name fails the run with exit 1.
    pub run_name: Option<OsString>,
    /// `make_temp(prefix, parent)` makes the run's temporary directory under `parent`.
    pub make_temp: &'a dyn Fn(&str, &Path) -> Result<PathBuf, TempDirError>,
    /// The program each leg starts as `<program> <worktree> reproduce-test <options>`.
    pub program: &'a Path,
    /// `spawn(command)` starts a leg's runner from `command`, which holds its program, arguments,
    /// directory, environment, streams and session. Under glibc, `command` arrives with a final
    /// `pre_exec` hook whose `execve` image is fixed: the hook starts the program, the arguments and the variables the
    /// run gave, so a spawner's change of one of them, or a hook it registers, stays out of the runner,
    /// while its change of a stream or the directory takes effect. The run's session hook owns the
    /// runner's process group: the runner leads a new session and its group. The child it
    /// returns is unwaited, and the run is its
    /// only waiter: the run sends it SIGTERM by its process ID only while `try_wait` reports it running.
    pub spawn: &'a dyn Fn(&mut Command) -> io::Result<Child>,
    /// The record into which the handlers write the first of the handled signals.
    pub interrupt: &'static Interrupt,
}

impl Facts<'static> {
    /// `host` is the real user ID, a name from the clock, [`temp_dir::make_temp_dir`], the image this
    /// process runs at `/proc/self/exe`, [`Command::spawn`] and [`INTERRUPT`].
    pub fn host() -> Self {
        Self {
            uid: ownership::real_uid(),
            run_name: None,
            make_temp: &temp_dir::make_temp_dir,
            program: Path::new("/proc/self/exe"),
            spawn: &Command::spawn,
            interrupt: &INTERRUPT,
        }
    }
}

/// How a step ends the run when it does not return.
#[derive(Debug)]
pub(super) enum Halt {
    /// Rejected input: exit 2.
    Rejected(Text),
    /// A refusal's reason: exit 1, with a receipt once the run directory stands.
    Refused(Text),
    /// A recorded signal: exit 128 plus its number.
    Interrupted(i32),
    /// A failure outside the run's outcomes: exit 1 and the line `red-green: MESSAGE`.
    Failed(Text),
}

impl From<Interrupted> for Halt {
    fn from(Interrupted(signal): Interrupted) -> Self {
        Self::Interrupted(signal)
    }
}

/// `could_not_run` is the refusal of a step of the legs that fails with a system error.
pub(super) fn could_not_run(error: &impl std::fmt::Display) -> Halt {
    Halt::Refused(text!("a leg could not run: ", error.to_string()))
}

fn escaped(line: &Text) -> String {
    let mut bytes = Vec::new();
    python::say(&mut bytes, line).expect("a write to a vector succeeds");
    String::from_utf8(bytes).expect("`say` writes ASCII escapes and whole UTF-8 characters")
}

/// `warn` writes `line` as one escaped line to standard error.
pub(super) fn warn(line: &Text) -> io::Result<()> {
    crate::stream::emit(io::stderr().as_fd(), &escaped(line))
}

/// `announce` writes `line` escaped as one line to standard output's own descriptor, so a write error
/// such as `EBADF` on a descriptor opened read-only reaches the caller.
fn announce(line: &Text) -> io::Result<()> {
    crate::stream::emit(io::stdout().as_fd(), &escaped(line))
}

/// A finished Git child: its exit code, or the negated signal that ended it, and both streams.
pub(super) struct Done {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Done {
    /// Standard error decoded as file names decode, white space stripped at both ends.
    pub fn error(&self) -> Text {
        Text::from_os(OsStr::from_bytes(&self.stderr)).strip()
    }
}

fn git_started<S: AsRef<OsStr>>(
    env: &Environ,
    args: &[S],
    cwd: Option<&Path>,
) -> io::Result<Child> {
    git::spawned(env, "git", |command| {
        command
            .args(args)
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        Ok(())
    })
}

fn done(output: Output) -> Done {
    Done {
        code: process::exit_code(output.status),
        stdout: output.stdout,
        stderr: output.stderr,
    }
}

/// If the final check finds a recorded signal, `git_step` returns `Interrupted` regardless of the
/// capture result.
///
/// # Errors
///
/// The outer error is a recorded signal; the inner one a start, a read or a wait that fails.
pub(super) fn git_step<S: AsRef<OsStr>>(
    env: &Environ,
    args: &[S],
    cwd: Option<&Path>,
    interrupt: &Interrupt,
) -> Result<io::Result<Done>, Interrupted> {
    let output = match git_started(env, args, cwd) {
        Ok(child) => process::captured(child, interrupt)?,
        Err(error) => Err(error),
    };
    settled(output, interrupt)
}

/// A signal recorded in `interrupt` takes precedence over `output`.
///
/// # Errors
///
/// The outer error is a recorded signal; the inner one the capture's own error.
pub(super) fn settled(
    output: io::Result<Output>,
    interrupt: &Interrupt,
) -> Result<io::Result<Done>, Interrupted> {
    interrupt.check()?;
    Ok(output.map(done))
}

/// `git_whole` collects Git's output in the calling thread and waits for Git to exit.
///
/// # Errors
///
/// `git_whole` propagates errors from the start by [`git::spawned`] and from [`collected`].
pub(super) fn git_whole<S: AsRef<OsStr>>(
    env: &Environ,
    args: &[S],
    cwd: Option<&Path>,
) -> io::Result<Done> {
    collected(git_started(env, args, cwd)?).map(done)
}

/// `collected` reads both output pipes of `child`, started with both piped, in the calling thread
/// until each ends and reaps the child with [`read_both`]. If `read_both` returns an error, `collected`
/// attempts to kill the child and waits for it if the kill succeeds; a child that `read_both` has
/// reaped gets no signal.
///
/// # Errors
///
/// `collected` retries interrupted polls and reads. It returns other poll or read errors, a buffer that
/// cannot grow as an error of kind [`io::ErrorKind::OutOfMemory`], and kill or wait failures.
pub(super) fn collected(mut child: Child) -> io::Result<Output> {
    let pipes = [
        child
            .stdout
            .take()
            .map(|pipe| File::from(OwnedFd::from(pipe))),
        child
            .stderr
            .take()
            .map(|pipe| File::from(OwnedFd::from(pipe))),
    ];
    let mut read = [Vec::new(), Vec::new()];
    let status = match read_both(&mut child, pipes, &mut read) {
        Ok(status) => status,
        Err(error) => {
            return Err(match child.kill().and_then(|()| child.wait()) {
                Ok(_) => error,
                Err(stop) => {
                    io::Error::other(format!("{error}; the child cannot be stopped: {stop}"))
                }
            });
        }
    };
    let [stdout, stderr] = read;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// `read_both` reads both pipes to their end and returns the child's exit status. Polling both pipes
/// lets the child write to either stream while the other stays open and idle. While the child's exit
/// is unread, each poll lasts at most [`process::POLL`] and `try_wait` runs between polls, so the child
/// is reaped once it exits even while another process holds a pipe open. Once the exit is read, the
/// polls have no timeout. The read ends are nonblocking, so a pipe that polls readable and holds no
/// byte makes no progress and leaves the other pipe read.
fn read_both(
    child: &mut Child,
    mut pipes: [Option<File>; 2],
    read: &mut [Vec<u8>; 2],
) -> io::Result<ExitStatus> {
    for pipe in pipes.iter().flatten() {
        nonblocking(pipe)?;
    }
    let pause = libc::c_int::try_from(process::POLL.as_millis()).expect("the pause fits c_int");
    let mut chunk = vec![0u8; 65536];
    let mut status = None;
    loop {
        if status.is_none() {
            status = child.try_wait()?;
        }
        let open: Vec<usize> = (0..pipes.len())
            .filter(|&index| pipes[index].is_some())
            .collect();
        if open.is_empty() {
            return match status {
                Some(status) => Ok(status),
                None => child.wait(),
            };
        }
        let mut fds: Vec<libc::pollfd> = open
            .iter()
            .map(|&index| libc::pollfd {
                fd: pipes[index].as_ref().map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        let count = libc::nfds_t::try_from(fds.len()).expect("two descriptors fit nfds_t");
        let timeout = if status.is_some() { -1 } else { pause };
        // SAFETY: `fds` holds `count` initialized `pollfd` values that outlive the call, each naming a
        // descriptor that `pipes` owns.
        if unsafe { libc::poll(fds.as_mut_ptr(), count, timeout) } == -1 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        for (&index, polled) in open.iter().zip(&fds) {
            if polled.revents == 0 {
                continue;
            }
            let Some(pipe) = pipes[index].as_mut() else {
                continue;
            };
            match pipe.read(&mut chunk) {
                Ok(0) => pipes[index] = None,
                Ok(count) => {
                    read[index].try_reserve(count)?;
                    read[index].extend_from_slice(&chunk[..count]);
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                    ) => {}
                Err(error) => return Err(error),
            }
        }
    }
}

/// `nonblocking` sets `O_NONBLOCK` on the open file description of `pipe`, the run's read end. The
/// child's write end is another description and stays blocking.
fn nonblocking(pipe: &File) -> io::Result<()> {
    let fd = pipe.as_raw_fd();
    // SAFETY: `fcntl` with `F_GETFL` takes a descriptor that `pipe` owns and touches no memory.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fcntl` with `F_SETFL` takes the same descriptor and an integer.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `words` is the text of `args` joined by single spaces.
pub(super) fn words<S: AsRef<OsStr>>(args: &[S]) -> Text {
    let texts: Vec<Text> = args.iter().map(|arg| Text::from_os(arg.as_ref())).collect();
    Text::join(" ", &texts)
}

/// `resolved_by` makes `path` absolute with its links resolved by `resolve`, then reads its status:
/// a path that does not exist yet passes, and any other failure is rejected.
///
/// # Errors
///
/// The rejection `a receipt or build directory cannot be resolved` with the failure's text, for the
/// temporary directory too.
pub fn resolved_by(
    path: &Path,
    resolve: impl Fn(&Path) -> io::Result<PathBuf>,
) -> Result<PathBuf, Text> {
    let rejected = |error: &dyn std::fmt::Display| {
        text!(
            "a receipt or build directory cannot be resolved: ",
            error.to_string()
        )
    };
    let path = resolve(path).map_err(|error| rejected(&error))?;
    match fs::metadata(&path) {
        Ok(_) => Ok(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(path),
        Err(error) => Err(rejected(&PathError::new(&path, error))),
    }
}

/// `temp_root` is `TMPDIR` when it is set and not empty, and `/tmp` otherwise.
pub(super) fn temp_root(value: Option<OsString>) -> PathBuf {
    match value {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => PathBuf::from("/tmp"),
    }
}

/// `absolute` joins `path` to the invoking directory and drops each `.` and each `..` with the name
/// before it, as text.
fn absolute(path: &Text) -> io::Result<Text> {
    let here = std::env::current_dir()?;
    let joined = paths::join(here.as_os_str().as_bytes(), &os(path).into_encoded_bytes());
    Ok(Text::from_os(OsStr::from_bytes(&paths::normalize(&joined))))
}

/// What the checks found: the options with an absolute `--cargo` path, both commits, the carried paths
/// with their blobs, and the resolved receipt parent, build directory and temporary directory.
pub(super) struct Checked {
    pub options: Options,
    pub base: Text,
    pub head: Text,
    pub carried: Vec<(Text, Text)>,
    pub parent: PathBuf,
    pub target_dir: PathBuf,
    pub temp_root: PathBuf,
}

/// The rejection checks, in their order, with the signal record read between them.
struct Checks<'a> {
    facts: &'a Facts<'a>,
    env: &'a Environ,
    launch: &'a Launch,
}

impl Checks<'_> {
    fn stop(&self) -> Result<(), Halt> {
        Ok(self.facts.interrupt.check()?)
    }

    /// `git` runs a check's Git step, which a recorded signal kills.
    fn git(&self, args: &[&OsStr]) -> Result<Done, Halt> {
        let done = git_step(self.env, args, None, self.facts.interrupt)?;
        done.map_err(|error| Halt::Failed(text!("git: ", error.to_string())))
    }

    /// `commit` is the full ID of the commit `rev` names. Git's reply must be one full object ID and
    /// one line feed, of `len` digits where the caller gives a length.
    fn commit(&self, rev: &Text, len: Option<usize>) -> Result<Text, Halt> {
        let spec = os(&text!(rev, "^{commit}"));
        let args = ["rev-parse", "--verify", "--quiet", "--end-of-options"].map(OsStr::new);
        let args = [&args[..], &[spec.as_os_str()]].concat();
        let found = self.git(&args)?;
        if found.code != 0 {
            return Err(Halt::Rejected(text!(rev.repr(), " names no commit")));
        }
        let len = len.unwrap_or(found.stdout.len().saturating_sub(1));
        full_id(&found.stdout, len)
            .ok_or_else(|| Halt::Rejected(text!("git ", words(&args), " printed no object ID")))
    }

    /// `main_id` returns the object ID that [`MAIN`] names. `git show-ref --verify` reads a ref by its
    /// exact name: a loose or packed ref, or a symbolic ref that resolves. The exact read keeps the
    /// default base on the remote-tracking ref alone. After a failed read, `main_id` checks the exit
    /// of a second, quiet read. Exit 1 means Git read no ref of that name: the clone holds none, or
    /// holds one that is unreadable, malformed, a symbolic ref to an absent ref or a chain of symbolic
    /// refs longer than Git follows. Any other exit rejects the run with the first read's standard
    /// error.
    ///
    /// On a file system that folds case, Git opens a loose ref file whose name differs from [`MAIN`]
    /// in case alone.
    ///
    /// The reply must be a full object ID of the length of `head`, the full ID that [`Self::commit`]
    /// returned for the head in this repository. Git reads an ID of the other hash's length as a
    /// name, which a tag or a branch can carry.
    fn main_id(&self, head: &Text) -> Result<Text, Halt> {
        let read = ["show-ref", "--verify", "--hash", "--", MAIN].map(OsStr::new);
        let found = self.git(&read)?;
        if found.code != 0 {
            let probe = ["show-ref", "--verify", "--quiet", "--", MAIN].map(OsStr::new);
            return Err(Halt::Rejected(if self.git(&probe)?.code == 1 {
                text!("Git reads no ref ", MAIN, " in this clone; name --base")
            } else {
                text!("git ", words(&read), ": ", found.error())
            }));
        }
        full_id(&found.stdout, head.len())
            .ok_or_else(|| Halt::Rejected(text!("git ", words(&read), " printed no object ID")))
    }

    /// `main_base` returns the merge base of `head` and the commit [`MAIN`] names, which is the
    /// default base. `main_base` passes `git merge-base` the object ID that [`Self::main_id`] read,
    /// so the base comes from that one read of the ref whatever the clone's refs hold afterward.
    /// `head` is the full object ID that [`Self::commit`] returned, and [`Self::main_id`] uses its
    /// length to validate the ref's object ID.
    ///
    /// Git searches for a ref spelled as a full object ID before it accepts the ID, and an entry of
    /// that spelling can block the search or add a warning. The call runs with
    /// `core.warnAmbiguousRefs` off, which makes Git skip that search for both operands. The reply
    /// must be one full object ID of the head's length and one line feed, and the caller uses that
    /// ID directly as the base.
    fn main_base(&self, head: &Text) -> Result<Text, Halt> {
        let main = self.main_id(head)?;
        let found = self.git(&[
            OsStr::new("-c"),
            OsStr::new("core.warnAmbiguousRefs=false"),
            OsStr::new("merge-base"),
            &os(&main),
            &os(head),
        ])?;
        let call = text!("git merge-base ", short(&main), " ", short(head));
        match found.code {
            0 => full_id(&found.stdout, head.len())
                .ok_or_else(|| Halt::Rejected(text!(call, " printed no object ID"))),
            1 => Err(Halt::Rejected(text!(
                "the head ",
                short(head),
                " has no merge base with ",
                MAIN,
                "; name --base"
            ))),
            _ => Err(Halt::Rejected(text!(call, ": ", found.error()))),
        }
    }

    /// `shared` rejects a run for which `found` names an entry. The line names each entry of `found`,
    /// says `so`, states what [`read_as`] gives of the entries, and ends with `way`. The readings and
    /// the overflow ID word the line alone: `found` decided the rejection.
    fn shared(&self, found: Vec<PathBuf>, so: &str, way: &str) -> Result<(), Halt> {
        use std::os::unix::fs::MetadataExt;
        if found.is_empty() {
            return Ok(());
        }
        let shown: Vec<Text> = found
            .iter()
            .map(|path| Text::from_os(path.as_os_str()))
            .collect();
        let read: Vec<(Text, u32, u32)> = found
            .iter()
            .zip(&shown)
            .filter_map(|(path, name)| {
                let status = fs::metadata(path).ok()?;
                Some((name.clone(), status.uid(), status.mode()))
            })
            .collect();
        let overflow = fs::read_to_string(OVERFLOW)
            .ok()
            .and_then(|id| id.trim_ascii().parse::<u32>().ok())
            .map(|id| {
                (
                    id,
                    fs::metadata(OVERFLOW).is_ok_and(|file| file.uid() == id),
                )
            });
        Err(Halt::Rejected(text!(
            "another user owns or can write ",
            Text::join(", ", &shown),
            so,
            read_as(&read, self.facts.uid, overflow),
            way
        )))
    }

    fn resolved_path(path: &Path) -> Result<PathBuf, Halt> {
        resolved_by(path, paths::resolve).map_err(Halt::Rejected)
    }

    fn failed(error: &PathError) -> Halt {
        Halt::Failed(text!(error.to_string()))
    }

    fn checked(&self, mut options: Options) -> Result<Checked, Halt> {
        if options.cargo.as_bytes().contains(&b'/') {
            options.cargo =
                absolute(&options.cargo).map_err(|error| Halt::Failed(text!(error.to_string())))?;
        }
        options::check_given(&options).map_err(Halt::Rejected)?;
        let overrides: Vec<Text> = git::REPOSITORY_VARIABLES
            .iter()
            .filter(|name| std::env::var_os(name).is_some())
            .map(|name| Text::from(*name))
            .collect();
        if !overrides.is_empty() {
            return Err(Halt::Rejected(text!(
                Text::join(", ", &overrides),
                " would point the leg worktrees at another repository or index; unset them"
            )));
        }
        self.stop()?;
        let temp_root = Self::resolved_path(&temp_root(std::env::var_os("TMPDIR")))?;
        let foreign = ownership::foreign_toolchain_paths_for(&temp_root, self.facts.uid)
            .map_err(|error| Self::failed(&error))?;
        self.shared(
            foreign,
            ", and so can configure Cargo or rustup in the leg worktrees",
            "; set TMPDIR to a directory outside the checkout that only you control, below no \
             directory that another user owns or can write",
        )?;
        process::refuse_ignored_sigchld()
            .map_err(|sentence| Halt::Rejected(Text::from(sentence)))?;
        self.stop()?;
        let level = ["rev-parse", "--show-toplevel"].map(OsStr::new);
        let named_above = self.launch.refused(|given| {
            let read = git_step(given, &level, None, self.facts.interrupt);
            let done = read.ok()?.ok()?;
            (done.code == 0).then_some(done.stdout)
        });
        self.stop()?;
        if let Some(refusal) = named_above {
            return Err(Halt::Rejected(Text::from(refusal)));
        }
        let top = self.git(&level)?;
        if top.code != 0 {
            return Err(Halt::Rejected(Text::from(
                "the invoking directory is not in a Git checkout",
            )));
        }
        let checkout = named(&top.stdout);
        if let Some(refusal) = self.launch.strayed(checkout) {
            return Err(Halt::Rejected(Text::from(refusal)));
        }
        options::check_expect(&options).map_err(Halt::Rejected)?;
        options::check_watchdog(options.watchdog).map_err(Halt::Rejected)?;
        let head = self.commit(&options.head, None)?;
        let base = match &options.base {
            Some(base) => self.commit(base, Some(head.len()))?,
            None => self.main_base(&head)?,
        };
        let ancestor = self.git(&[
            OsStr::new("merge-base"),
            OsStr::new("--is-ancestor"),
            &os(&base),
            &os(&head),
        ])?;
        if base == head || ancestor.code != 0 {
            return Err(Halt::Rejected(text!(
                "the base ",
                short(&base),
                " is not an ancestor of the head ",
                short(&head),
                " other than the head"
            )));
        }
        let carried = self.carried(&head, &options.carry)?;
        self.only_carried(&base, &head, &options.carry)?;
        let parent = match &options.artifacts {
            Some(artifacts) => PathBuf::from(os(artifacts)),
            None => checkout.join("target/red-green"),
        };
        let parent = Self::resolved_path(&parent)?;
        let target_dir = match std::env::var_os("CARGO_TARGET_DIR") {
            Some(inherited) if !inherited.is_empty() => PathBuf::from(inherited).join("red-green"),
            _ => checkout.join("target/red-green/build"),
        };
        let target_dir = Self::resolved_path(&target_dir)?;
        let shared = ownership::shared_directories_for(&target_dir, self.facts.uid)
            .map_err(|error| Self::failed(&error))?;
        self.shared(
            shared,
            ", and so can replace what the legs build and run",
            "; set CARGO_TARGET_DIR to a directory only you control, below no directory that another \
             user owns or can write",
        )?;
        options::check_receipt_directory(&parent).map_err(Halt::Rejected)?;
        self.stop()?;
        Ok(Checked {
            options,
            base,
            head,
            carried,
            parent,
            target_dir,
            temp_root,
        })
    }

    /// `carried` is each carried path with its blob ID at the head.
    fn carried(&self, head: &Text, carry: &[Text]) -> Result<Vec<(Text, Text)>, Halt> {
        let mut blobs = Vec::new();
        for path in carry {
            let words = ["--literal-pathspecs", "ls-tree", "-z", "--full-tree"].map(OsStr::new);
            let (head_os, path_os) = (os(head), os(path));
            let args = [
                &words[..],
                &[head_os.as_os_str(), OsStr::new("--"), &path_os],
            ]
            .concat();
            let found = self.git(&args)?;
            if found.code != 0 {
                return Err(Halt::Rejected(text!(
                    "git ls-tree ",
                    short(head),
                    " ",
                    path.repr(),
                    ": ",
                    found.error()
                )));
            }
            let blob = tree::carried_blob(head.to_str().unwrap_or_default(), path, &found.stdout)
                .map_err(Halt::Rejected)?;
            blobs.push((path.clone(), blob));
        }
        Ok(blobs)
    }

    /// `only_carried` rejects a head whose every change from the base lies in a path the overlay of
    /// `carry` decides.
    fn only_carried(&self, base: &Text, head: &Text, carry: &[Text]) -> Result<(), Halt> {
        let words = ["diff", "--name-only", "-z", "--no-renames", "--no-relative"].map(OsStr::new);
        let (base_os, head_os) = (os(base), os(head));
        let args = [
            &words[..],
            &[base_os.as_os_str(), &head_os, OsStr::new("--")],
        ]
        .concat();
        let found = self.git(&args)?;
        if found.code != 0 {
            return Err(Halt::Rejected(text!(
                "git diff ",
                short(base),
                " ",
                short(head),
                ": ",
                found.error()
            )));
        }
        let all = found
            .stdout
            .split(|&byte| byte == 0)
            .filter(|path| !path.is_empty())
            .all(|path| tree::overlaid(&Text::from_os(OsStr::from_bytes(path)), carry));
        if all {
            return Err(Halt::Rejected(text!(
                "the head ",
                short(head),
                " changes only carried paths, so both legs would run the same tree"
            )));
        }
        Ok(())
    }
}

/// `install` makes SIGINT, SIGTERM and SIGHUP record into `interrupt` whatever disposition the process
/// inherited, and unblocks the three in the calling thread. The three stay blocked while the handlers
/// register, so a signal sent then is recorded at the unblock; the caller starts no thread before.
///
/// # Errors
///
/// A mask change or a registration fails. Once the block succeeds, the unblock is attempted whether the
/// registrations succeed or fail.
fn install(interrupt: &'static Interrupt) -> io::Result<()> {
    let handled = process::handled_set();
    process::mask(libc::SIG_BLOCK, &handled)?;
    let registered = process::SIGNALS.into_iter().try_for_each(|signal| {
        // SAFETY: `Interrupt::record` runs a lock-free compare-exchange and a lock-free bounded increment,
        // so the action is async-signal-safe.
        unsafe { signal_hook::low_level::register(signal, move || interrupt.record(signal)) }
            .map(drop)
    });
    let unblocked = process::mask(libc::SIG_UNBLOCK, &handled);
    registered.and(unblocked)
}

/// `lock_problem` is why a build lock of `status` is refused when `uid` judges it: no regular file, or
/// one that another user owns or that its group or all users can write.
pub fn lock_problem(status: &fs::Metadata, uid: u32) -> Option<&'static str> {
    use std::os::unix::fs::MetadataExt;
    if !status.is_file() {
        return Some("it is not a regular file");
    }
    if status.uid() != uid || status.mode() & ownership::SHARED != 0 {
        return Some("another user owns or can write it");
    }
    None
}

/// `failed` prints `red-green: MESSAGE` on standard error and returns exit 1.
fn failed(message: &Text) -> u8 {
    let _ = warn(&text!(TOOL, ": ", message));
    1
}

/// `refused` prints the refusal on standard output and returns exit 1, or 120 where the line cannot be
/// written, after it names the failure on standard error.
fn refused(reason: &Text) -> u8 {
    said(&text!(TOOL, " refused: ", reason), 1)
}

/// `said` prints `line` on standard output and returns `code`, or 120 where the line cannot be written,
/// after it names the failure on standard error.
fn said(line: &Text, code: u8) -> u8 {
    match announce(line) {
        Ok(()) => code,
        Err(error) => {
            let _ = warn(&text!(TOOL, ": standard output: ", error.to_string()));
            UNANNOUNCED
        }
    }
}

/// `interrupted` is the exit of a recorded signal.
fn interrupted(signal: i32) -> u8 {
    u8::try_from(128 + signal).unwrap_or(u8::MAX)
}

/// `executable` is the SHA-256 of the running image, read once and whole through `/proc/self/exe`, or
/// `None` where that read fails. The image is the tool the starter built.
fn executable() -> Option<String> {
    let mut data = Vec::new();
    fs::File::open("/proc/self/exe")
        .and_then(|mut file| file.read_to_end(&mut data))
        .ok()?;
    Some(python::hexdigest(&data))
}

pub(super) fn write_new(
    path: &Path,
    data: &[u8],
    close: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let wrote = file.write_all(data);
    let closed = close(file);
    wrote.and(closed)
}

/// `run` is the tool's entry with the host's facts.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    run_with(top, args, &Facts::host())
}

/// `run_with` runs the tool in the invoking directory with `args` and `facts`, prints its lines and
/// returns its exit code. It installs the signal handlers once the arguments read, so the caller holds
/// no thread of its own then.
///
/// `run_with` requires a SIGCHLD disposition that leaves children waitable, with `SA_NOCLDWAIT` clear.
/// `Facts::spawn` requires the run to be the runner's only waiter. Once installed, the SIGXFSZ handler
/// stays for the life of the process, through help and argument errors too.
pub fn run_with(top: &Path, args: &[OsString], facts: &Facts<'_>) -> u8 {
    if let Err(error) = crate::stream::catch_file_size_signal() {
        return failed(&text!("SIGXFSZ cannot be caught: ", error.to_string()));
    }
    let help = format!("{USAGE}\n\n{}\n{OPTIONS}", include_str!("help.md"));
    let options = match options::read(args, TOOL, USAGE, &help) {
        Parsed::Run(options) => options,
        Parsed::Help(text) => {
            return match crate::stream::emit(io::stdout().as_fd(), &text) {
                Ok(()) => 0,
                Err(error) => failed(&text!("standard output: ", error.to_string())),
            };
        }
        Parsed::Refused { code, text } => {
            let _ = crate::stream::emit(io::stderr().as_fd(), &text);
            return code;
        }
    };
    if let Err(error) = install(facts.interrupt) {
        return failed(&text!("the signal handlers: ", error.to_string()));
    }
    let launch = match Launch::new(top, git::push_environ()) {
        Ok(launch) => launch,
        Err(sentence) => {
            return match warn(&text!(TOOL, " rejected: ", sentence)) {
                Ok(()) => 2,
                Err(_) => 1,
            };
        }
    };
    let env = launch.environ();
    let checks = Checks {
        facts,
        env,
        launch: &launch,
    };
    let checked = checks.checked(options);
    if let Err(Interrupted(signal)) = facts.interrupt.check() {
        return interrupted(signal);
    }
    match checked {
        Ok(checked) => finish(&checked, facts, env),
        Err(Halt::Rejected(reason)) => match warn(&text!(TOOL, " rejected: ", reason)) {
            Ok(()) => 2,
            Err(_) => 1,
        },
        Err(Halt::Interrupted(signal)) => interrupted(signal),
        Err(Halt::Failed(message) | Halt::Refused(message)) => failed(&message),
    }
}

/// `run_name` is `local-SECONDS-PID`, from the wall clock's whole seconds since the epoch and this
/// process's ID.
fn run_name() -> OsString {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    OsString::from(format!("local-{seconds}-{}", std::process::id()))
}

/// `create_receipt_directory` creates `directory` exclusively, and its missing ancestors first where
/// its parent is missing, each with mode 0777 under the umask.
fn create_receipt_directory(directory: &Path) -> io::Result<()> {
    match DirBuilder::new().create(directory) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let parent = directory.parent().unwrap_or(Path::new("/"));
            DirBuilder::new().recursive(true).create(parent)?;
            DirBuilder::new().create(directory)
        }
        done => done,
    }
}

/// `finish` creates the build directory and the run directory, runs the legs, removes the worktrees and
/// writes the receipt and the result line.
fn finish(checked: &Checked, facts: &Facts<'_>, env: &Environ) -> u8 {
    let name = facts.run_name.clone().unwrap_or_else(run_name);
    let mut parts = Path::new(&name).components();
    let (Some(Component::Normal(leaf)), None) = (parts.next(), parts.next()) else {
        return failed(&text!(
            "the run directory's name ",
            Text::from_os(&name).repr(),
            " is not one path component"
        ));
    };
    let directory = checked.parent.join(leaf);
    let target_dir = &checked.target_dir;
    let stopped = || {
        facts
            .interrupt
            .check()
            .err()
            .map(|Interrupted(signal)| interrupted(signal))
    };
    if let Some(code) = stopped() {
        return code;
    }
    // The build directory comes first: in the default layout the receipt directory's parent is one of its
    // ancestors, so it takes the build directory's mode 0700.
    let exists = |path: &Path| Ok(ownership::status(path)?.is_some());
    let made = ownership::make_private_with(target_dir, facts.uid, &exists);
    if let Some(code) = stopped() {
        return code;
    }
    if let Err(error) = made {
        return refused(&text!(
            "the build directory ",
            target_dir,
            " could not be created: ",
            error.to_string()
        ));
    }
    if let Some(code) = stopped() {
        return code;
    }
    let made = create_receipt_directory(&directory);
    if let Some(code) = stopped() {
        return code;
    }
    if let Err(error) = made {
        return refused(&text!(
            "the receipt directory ",
            &directory,
            " could not be created: ",
            error.to_string()
        ));
    }
    if let Some(code) = stopped() {
        return code;
    }
    let mut run = Run::new(facts, env, checked, &directory);
    let outcome = run.legs();
    let ignored = process::ignore_signals();
    let removed = run.remove_trees();
    if let Err(error) = ignored {
        return failed(&text!("the signal handlers: ", error.to_string()));
    }
    if let Err(message) = removed {
        return failed(&message);
    }
    let reason = match outcome {
        Ok(reason) => reason,
        Err(Halt::Refused(reason)) => Some(reason),
        Err(Halt::Interrupted(signal)) => return interrupted(signal),
        Err(Halt::Failed(message) | Halt::Rejected(message)) => return failed(&message),
    };
    receipt(checked, &run, &directory, reason)
}

/// `receipt` writes `receipt.json` exclusively in the run directory and prints its lines: a receipt
/// that cannot be written turns the result into a refusal that names it.
fn receipt(checked: &Checked, run: &Run<'_>, directory: &Path, reason: Option<Text>) -> u8 {
    let options = &checked.options;
    let executable = executable();
    let command = options::repeat(options, &checked.base, &checked.head, directory);
    let record = Record {
        options,
        base: &checked.base,
        head: &checked.head,
        carried: &checked.carried,
        cargo_target_dir: &checked.target_dir,
        executable: executable.as_deref(),
        legs: run.recorded(),
        reason: reason.as_ref(),
        command: &command,
    };
    let written = match record::record(&record) {
        Ok(written) => written,
        Err(error) => {
            return failed(&text!(format!(
                "the receipt holds a value that is not finite: {}",
                error.value()
            )));
        }
    };
    let result = record::result(reason.as_ref());
    let path = directory.join("receipt.json");
    let wrote = write_new(&path, written.as_bytes(), crate::fixtures::close);
    let reason = match wrote {
        Err(error) => Some(text!(
            "the receipt ",
            &path,
            " could not be written: ",
            error.to_string(),
            "; ",
            result
        )),
        Ok(()) => {
            if warn(&text!("receipt: ", &path)).is_err() {
                return 1;
            }
            reason
        }
    };
    if let Some(reason) = reason {
        return refused(&reason);
    }
    let line = text!(
        TOOL,
        ": ",
        &options.test,
        " failed on ",
        short(&checked.base),
        " with \"",
        &options.expect,
        "\" and passed on ",
        short(&checked.head)
    );
    said(&line, 0)
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
