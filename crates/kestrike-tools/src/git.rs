//! These functions pass argument vectors to Git and read its output. Every function takes the environment
//! its Git child starts in as an [`Environ`] value, built by [`caller_environ`] or [`push_environ`], and
//! every Git child of this module also gets `GIT_NO_REPLACE_OBJECTS=1` whatever the value holds, so Git
//! reads each object as the repository stores it and no `refs/replace` entry stands in for one. Nothing here
//! changes the process's own environment.
//! [`REPOSITORY_VARIABLES`] names the variables that redirect Git to another repository.

use std::collections::TryReserveError;
use std::ffi::OsStr;
use std::fmt;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
#[cfg(target_os = "linux")]
use std::{
    fs::File,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    os::unix::process::ExitStatusExt,
};

use crate::environ::{Environ, first_of_each, remove, set};
#[cfg(target_os = "linux")]
use crate::process::Held;
use crate::text::{Text, strip_str};
use crate::tools::chaos_validate_contract::fallible;

/// The variables that point Git at another repository, work tree, index or object store than the one the
/// working directory names, in the order a refusal lists them.
pub const REPOSITORY_VARIABLES: [&str; 5] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
];

/// The variables that set Git's pathspec mode: each makes Git read a pathspec's magic, such as `:(top)`,
/// otherwise than its manual's default, and Git refuses the literal mode beside any other.
pub const PATHSPEC_MODES: [&str; 4] = [
    "GIT_LITERAL_PATHSPECS",
    "GIT_GLOB_PATHSPECS",
    "GIT_NOGLOB_PATHSPECS",
    "GIT_ICASE_PATHSPECS",
];

const PATHSPEC_AND_DIFF_VARIABLES: [&str; 3] =
    ["GIT_ICASE_PATHSPECS", "GIT_GLOB_PATHSPECS", "GIT_DIFF_OPTS"];

/// `Display` writes the text a tool prints after its own name.
#[derive(Debug)]
pub enum GitError {
    /// Git did not start, or the wait for its output failed:
    /// `git: ` and the system's error.
    Start(io::Error),
    /// A batch read returns this error if a batch write fails with an error other than a closed pipe, the
    /// writer thread fails to start, or reading the child's output or status fails:
    /// `git cat-file --batch: ` and the system's error.
    Io(io::Error),
    /// Git exited with a failure: the command as `git <arguments>`, `: ` and Git's standard error with white
    /// space stripped at both ends and each byte sequence that is not UTF-8 replaced by U+FFFD.
    Failed(String),
    /// Git's output is not UTF-8: the decoder's message, after the command or the request's name where the
    /// function names one.
    NotUtf8(String),
    /// `Truncated` identifies the request for an incomplete or malformed reply of `git cat-file --batch`, or
    /// one that answers an object id with another. It also reports trailing bytes after the final reply,
    /// with the number of answers read.
    Truncated(String),
    /// A batch read returns `Name` for a name that contains a line feed or NUL or ends in a carriage return.
    /// Git reads a line feed in a batch name as a request separator, reads a name up to a NUL, and strips a
    /// final carriage return.
    Name(String),
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Start(error) => write!(f, "git: {error}"),
            Self::Io(error) => write!(f, "git cat-file --batch: {error}"),
            Self::Failed(text) | Self::NotUtf8(text) | Self::Truncated(text) | Self::Name(text) => {
                f.write_str(text)
            }
        }
    }
}

impl std::error::Error for GitError {}

/// `caller_environ` is this process's environment with `GIT_NO_REPLACE_OBJECTS=1` set.
pub fn caller_environ() -> Environ {
    let mut environ: Environ = std::env::vars_os().collect();
    set(&mut environ, "GIT_NO_REPLACE_OBJECTS", "1".into());
    environ
}

/// `push_environ` is [`caller_environ`] with the first variable of each name alone, the value a lookup of
/// the name in this process's environment reads, and without the [`PATHSPEC_MODES`] variables, so a child
/// reads each pathspec with its magic whatever pathspec mode the caller set.
pub fn push_environ() -> Environ {
    without_pathspec_modes(first_of_each(caller_environ()))
}

/// `without_pathspec_modes` is `environ` without the [`PATHSPEC_MODES`] variables, the others kept in order.
pub(crate) fn without_pathspec_modes(mut environ: Environ) -> Environ {
    for name in PATHSPEC_MODES {
        remove(&mut environ, name);
    }
    environ
}

/// `spawned` starts `program` in `environ` and returns its child: the child's environment starts
/// as the names of `environ`, each with its first value, the one [`crate::environ::get`] reads,
/// so a raw entry of this process's own block, such as one with an empty name, reaches no child.
/// `spawned` calls `set` on the command ahead of its start. On Linux it calls `set` once on each
/// candidate's command the search reaches, once where the search path gives no candidate, and
/// never for an empty `program`; on another target it calls `set` once, and the C library then
/// searches. `set` gives the command its arguments, streams, working directory and process group
/// and may add, replace and remove variables; it leaves the command's `arg0` and the clearing of
/// its environment as they are, and its `PATH` too where `program` is nonempty and holds no `/`.
/// The library uses `fork` and `execvp` if `set` registers a `pre_exec` hook or sets a user ID,
/// group ID, supplementary groups, or root directory.
///
/// On Linux the start is `process::spawned`: a nonempty `program` without a `/` is searched along
/// the first `PATH` of `environ`, each candidate an entry joined with `program` and tried in the
/// entries' order by one start of the standard library on a command named by that candidate's
/// path, with `program` as `argv[0]`, and the kernel reads a relative or an empty entry against
/// the working directory `set` gives the child. The library starts such a command through
/// `posix_spawn`. Under
/// a glibc below 2.28, below 2.29 with a working directory, with a working directory in a
/// glibc linked statically by the `crt-static` target feature, and on a target whose
/// `target_env` is neither `gnu` nor `musl`, `process::spawned` starts the command named by
/// `program` behind the hook of `process::exec_last`, which tries the same candidates by
/// `execve` after `fork`. The hook preserves the kernel's `ENOEXEC` error. On glibc,
/// both `execvp` and the `posix_spawnp` of versions 2.24 through 2.27 pass a file
/// the kernel refuses with `ENOEXEC` to `/bin/sh`. On the hook path the start calls `set` once,
/// reports a pre-`execve` error once, including failure to enter the working directory, and
/// returns an error where SIGCHLD is ignored. A candidate that is
/// missing, is denied or is a script whose interpreter is missing passes the search on to the
/// next entry, and the search ends at the first candidate the kernel refuses with `ENOEXEC`, as
/// it refuses an executable text file with no `#!` line: the start fails with `Exec format
/// error` and no shell runs the file. A `program` that holds a `/` is the one file the start
/// attempts, and an empty one fails with `ENOENT`. Under musl the search is the same: the
/// candidates of `process::candidates`, one start a candidate, along
/// `/usr/local/bin:/bin:/usr/bin` for a child without `PATH`, and a start behind a tool's own
/// hook tries the same candidates. Nothing was run under musl: these sentences are by the code
/// and the C library's source.
///
/// Under an ignored SIGCHLD or `SA_NOCLDWAIT`, where the library starts the command through
/// `posix_spawn`, the start is made and a wait on the child then fails with `ECHILD`, which a
/// caller can propagate. [`communicated`] represents `ECHILD` with `status` set to `None`.
///
/// On a target other than Linux the standard library starts the command of `prepared` and
/// searches the child's `PATH`. Where this process holds `PATH` once with the child's value, or
/// both hold none, the command keeps this process's environment with the changes that turn it
/// into `environ`, none of them to `PATH`, and stays eligible for `posix_spawn`; the child's
/// block then starts as the names of `environ` while this process's environment stays as the
/// call read it. Where the two values differ or this process holds `PATH` twice, a `program`
/// that is empty or holds a `/` keeps the environment too, with `PATH` set or removed among
/// the changes: a program with a `/` stays eligible for `posix_spawn`, and the library forks for
/// an empty one. Any other program gets a cleared command there, and the library forks for a
/// cleared command under a bare name. On Apple's systems the library also forks for a relative
/// path with a working directory, whatever the environment. Behind a fork, under an ignored SIGCHLD or `SA_NOCLDWAIT`, the library's own
/// wait for the child of a failed start fails, and the library panics. The `posix_spawnp` and `execvp` of Apple's C library hand a file
/// the kernel refuses with `ENOEXEC` to `/bin/sh`.
///
/// # Errors
///
/// `spawned` returns the error of `set` and the error of the start. On Linux an empty `program`
/// fails with `ENOENT` ahead of `set` and of each check below. `spawned` returns `InvalidInput`
/// for a variable the command sets whose name holds `=` behind its first byte, whatever the
/// program. On Linux it returns the other refusals of `process::spawned`. Two are `InvalidInput`,
/// for a nonempty `program` without a `/`: a `PATH` that `set` changed, and a `PATH` entry of
/// `PATH_MAX` bytes or more ahead of the last. On the hook path it returns an error of kind
/// `Other` with the sentence `process::SIGCHLD_IGNORED` where SIGCHLD is ignored, and the errors
/// of `process::exec_last`. On another target it returns `InvalidInput` for a `PATH` that `set`
/// set or removed on a command that keeps this process's environment, for such a program. A
/// caller reports each as it reports a failed start.
pub fn spawned(
    environ: &Environ,
    program: impl AsRef<OsStr>,
    mut set: impl FnMut(&mut Command) -> io::Result<()>,
) -> io::Result<Child> {
    #[cfg(target_os = "linux")]
    return crate::process::spawned(program.as_ref(), environ, &mut set);
    #[cfg(not(target_os = "linux"))]
    {
        let own: Environ = std::env::vars_os().collect();
        started(environ, program.as_ref(), &own, &mut set)
    }
}

/// `started` starts the command of [`prepared`] for a process whose environment is `own`: it
/// calls `set` on the command, checks the command by [`settled`] and starts it through the
/// standard library.
///
/// # Errors
///
/// `started` returns the error of `set`, the refusals of [`settled`] and the error of the start,
/// in that order, and starts nothing behind the first two.
#[cfg(any(test, not(target_os = "linux")))]
fn started(
    environ: &Environ,
    program: &OsStr,
    own: &Environ,
    set: &mut dyn FnMut(&mut Command) -> io::Result<()>,
) -> io::Result<Child> {
    let mut command = prepared(environ, program, own);
    set(&mut command)?;
    settled(&command)?;
    command.spawn()
}

/// `settled` checks a command of [`prepared`] behind its settings.
///
/// # Errors
///
/// `settled` returns `InvalidInput` for a variable the command sets whose name holds `=` behind
/// its first byte, and for a command that keeps the process's environment, with a nonempty
/// program without a `/`, whose `PATH` the settings set or removed, which would move the
/// library's start to `execvp`.
#[cfg(any(test, not(target_os = "linux")))]
fn settled(command: &Command) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let (mut kept, mut path) = (false, false);
    for (name, value) in command.get_envs() {
        match value {
            None if name == REBUILT => kept = true,
            Some(_) => crate::environ::named(name)?,
            None => {}
        }
        path |= name == "PATH";
    }
    let program = command.get_program().as_bytes();
    if kept && path && !program.is_empty() && !program.contains(&b'/') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            crate::environ::PATH_CHANGED,
        ));
    }
    Ok(())
}

/// A name no variable of this process holds, since the standard library's reading of the
/// environment block ends a name at the first `=` behind its first byte. [`prepared`] removes it
/// on a command that keeps this process's environment. The removal records a change, so the
/// library builds the child's block from the variables it read and a raw entry of this process's
/// block reaches no child.
#[cfg(any(test, not(target_os = "linux")))]
const REBUILT: &str = "==";

/// `prepared` is the command a target other than Linux starts for `program` in `environ`, for a
/// process whose environment is `own`. Where `own` holds `PATH` once with the value `environ`
/// gives, or both hold none, the command keeps the process's environment and records the
/// removals and sets that turn it into `environ`, none of them to `PATH`, so the library's start
/// stays eligible for `posix_spawn`. Where the two values differ or `own` holds `PATH` twice, a
/// `program` that is empty or holds a `/` keeps the environment too, and the recorded changes
/// set or remove `PATH`; the library forks for an empty program with such a change. Any other
/// program then gets a cleared command that holds the names of `environ`, each with its first
/// value, and the library searches the child's `PATH`.
#[cfg(any(test, not(target_os = "linux")))]
fn prepared(environ: &Environ, program: &OsStr, own: &Environ) -> Command {
    use std::collections::{HashMap, HashSet};
    use std::os::unix::ffi::OsStrExt;
    let mut wanted: HashMap<&OsStr, &OsStr> = HashMap::new();
    for (name, value) in environ {
        wanted.entry(name).or_insert(value);
    }
    let mut current: HashMap<&OsStr, &OsStr> = HashMap::new();
    let mut repeated: HashSet<&OsStr> = HashSet::new();
    for (name, value) in own {
        if current.contains_key(name.as_os_str()) {
            repeated.insert(name);
        } else {
            current.insert(name, value);
        }
    }
    let path = OsStr::new("PATH");
    let searched = wanted.get(path) != current.get(path) || repeated.contains(path);
    let named = program.as_bytes().contains(&b'/') || program.is_empty();
    let mut command = Command::new(program);
    if searched && !named {
        command.env_clear();
        crate::environ::give(&mut command, environ);
        return command;
    }
    command.env_remove(REBUILT);
    for name in current.keys() {
        if !wanted.contains_key(name) {
            command.env_remove(name);
        }
    }
    // The standard library gives a child the last value of each name this process repeats, so the loop
    // sets each repeated name and each name whose value differs.
    for (name, value) in wanted {
        if repeated.contains(name) || current.get(name) != Some(&value) {
            command.env(name, value);
        }
    }
    command
}

/// `git_spawned` is [`spawned`] for Git with `GIT_NO_REPLACE_OBJECTS=1`, set ahead of `set`.
pub(crate) fn git_spawned(
    environ: &Environ,
    mut set: impl FnMut(&mut Command) -> io::Result<()>,
) -> io::Result<Child> {
    spawned(environ, "git", |git| {
        set(git.env("GIT_NO_REPLACE_OBJECTS", "1"))
    })
}

/// `ran` runs `git args` in `environ` without the variables `without` names, with the null device
/// as its standard input, and returns its exit status and both streams.
fn ran<S: AsRef<OsStr>>(environ: &Environ, args: &[S], without: &[&str]) -> io::Result<Output> {
    let started = git_spawned(environ, |git| {
        git.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for name in without {
            git.env_remove(name);
        }
        Ok(())
    });
    collected(started?)
}

/// `git` returns the standard output of `git args` in `environ`. Git that does not start is
/// [`GitError::Start`], a failed command is [`GitError::Failed`], and its [`GitError::NotUtf8`] holds the
/// decoder's message verbatim.
pub fn git<S: AsRef<OsStr>>(environ: &Environ, args: &[S]) -> Result<String, GitError> {
    let output = captured(environ, args, &[])?;
    String::from_utf8(output).map_err(|error| GitError::NotUtf8(error.utf8_error().to_string()))
}

/// `git_text` returns the standard output of `git args` in `environ` without `GIT_ICASE_PATHSPECS`,
/// `GIT_GLOB_PATHSPECS` and `GIT_DIFF_OPTS`. Git that does not start is [`GitError::Start`], a failed command
/// is [`GitError::Failed`], and output that is not UTF-8 is [`GitError::NotUtf8`] after the command.
pub fn git_text<S: AsRef<OsStr>>(environ: &Environ, args: &[S]) -> Result<String, GitError> {
    let output = captured(environ, args, &PATHSPEC_AND_DIFF_VARIABLES)?;
    String::from_utf8(output)
        .map_err(|error| GitError::NotUtf8(format!("{}: {}", label(args), error.utf8_error())))
}

/// `output` returns the exit status and both streams of `git args` in `environ`, whatever the status. Git
/// that does not start is [`GitError::Start`].
pub fn output<S: AsRef<OsStr>>(environ: &Environ, args: &[S]) -> Result<Output, GitError> {
    ran(environ, args, &[]).map_err(GitError::Start)
}

/// `merge_base` returns the output of `git merge-base one other` in `environ` with white space stripped at
/// both ends, and `None` when Git exits 1 with no output, as it does for two commits that share no history.
/// Git that does not start is [`GitError::Start`], any other failed exit is [`GitError::Failed`], and output
/// that is not UTF-8 is [`GitError::NotUtf8`].
pub fn merge_base<S: AsRef<OsStr>>(
    environ: &Environ,
    one: S,
    other: S,
) -> Result<Option<String>, GitError> {
    let args = [OsStr::new("merge-base"), one.as_ref(), other.as_ref()];
    let output = output(environ, &args)?;
    if output.status.code() == Some(1) && output.stdout.is_empty() {
        return Ok(None);
    }
    if !output.status.success() {
        return Err(failed(&args, &output.stderr));
    }
    let found = String::from_utf8(output.stdout)
        .map_err(|error| GitError::NotUtf8(error.utf8_error().to_string()))?;
    Ok(Some(strip_str(&found).to_owned()))
}

/// `blob_texts` returns the text of each `<rev>:<path>` name of `specs` in order, read by one
/// `git cat-file --batch` in `environ`: a blob's bytes, and an empty text for a name Git reports missing and
/// for an object other than a blob. A name that holds a line feed or a NUL, or that ends in a carriage
/// return, is [`GitError::Name`] before Git starts. Git that does not start is [`GitError::Start`], a failed
/// write or read is [`GitError::Io`], a failed exit is [`GitError::Failed`], a reply that leaves the batch
/// framing is [`GitError::Truncated`], and a blob that is not UTF-8 is [`GitError::NotUtf8`] after its name.
pub fn blob_texts(environ: &Environ, specs: &[String]) -> Result<Vec<String>, GitError> {
    let data = batch(environ, specs)?;
    batch_texts(&data, specs)
}

/// `blob_bytes` returns the bytes of each object `names` names, in order, read by one
/// `git cat-file --batch` in `environ`: `Some` with a blob's bytes, and `None` for a name Git reports
/// missing, reports ambiguous or answers as a submodule, and for an object other than a blob. A name that
/// holds a line feed or a NUL, or that ends in a carriage return, is [`GitError::Name`] before Git starts.
/// Git that does not start is [`GitError::Start`], a failed write or read is [`GitError::Io`], a failed exit
/// is [`GitError::Failed`], and a reply that leaves the batch framing, or that answers an object id with
/// another, is [`GitError::Truncated`].
pub fn blob_bytes(environ: &Environ, names: &[String]) -> Result<Vec<Option<Vec<u8>>>, GitError> {
    let data = batch(environ, names)?;
    batch_bytes(&data, names)
}

/// `batch_bytes` maps both bodyless replies and replies with a non-blob kind to `None`.
pub(crate) fn batch_bytes(data: &[u8], names: &[String]) -> Result<Vec<Option<Vec<u8>>>, GitError> {
    let bodies = replies(data, names, Bodyless::Absent, |_, kind, body| {
        Ok((kind == b"blob").then(|| body.to_vec()))
    })?;
    Ok(bodies.into_iter().map(Option::flatten).collect())
}

/// `batch` writes each of `names` and a line feed to one `git cat-file --batch` in `environ` and returns its
/// standard output. The first name that holds a line feed or a NUL, or that ends in a carriage return, is
/// refused before Git starts, since Git would read it as another name.
fn batch(environ: &Environ, names: &[String]) -> Result<Vec<u8>, GitError> {
    for name in names {
        let misread = if name.contains('\n') {
            "holds a line feed"
        } else if name.contains('\0') {
            "holds a NUL"
        } else if name.ends_with('\r') {
            "ends in a carriage return"
        } else {
            continue;
        };
        return Err(GitError::Name(format!(
            "git cat-file --batch: the name {} {misread}",
            Text::from(name.as_str()).repr()
        )));
    }
    let input: String = names.iter().map(|name| format!("{name}\n")).collect();
    let started = git_spawned(environ, |git| {
        git.args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    });
    let child = started.map_err(GitError::Start)?;
    let output = fed(child, input.as_bytes()).map_err(GitError::Io)?;
    if !output.status.success() {
        return Err(failed(&["cat-file", "--batch"], &output.stderr));
    }
    Ok(output.stdout)
}

/// `fed` writes `input` to the standard input of `child`, which was spawned with all three streams piped,
/// from a thread of its own while it collects both output streams, and waits for the child. A child that
/// closes its input before reading all of it ends the write without an error.
///
/// # Errors
///
/// The writer thread cannot start, the write fails otherwise, or the wait fails.
pub(crate) fn fed(mut child: Child, input: &[u8]) -> io::Result<Output> {
    let mut stdin = child
        .stdin
        .take()
        .expect("the child's standard input is piped");
    std::thread::scope(|scope| {
        let writer =
            std::thread::Builder::new().spawn_scoped(scope, move || match stdin.write_all(input) {
                Err(error) if error.kind() != io::ErrorKind::BrokenPipe => Err(error),
                _ => Ok(()),
            });
        let output = collected(child);
        let written = writer.and_then(|handle| handle.join().expect("the writer thread returns"));
        written.and(output)
    })
}

#[derive(Debug)]
pub(crate) struct Communicated {
    /// `None` where the wait failed with `ECHILD`, as it does where SIGCHLD is ignored: Python's
    /// `subprocess` reads such a child's exit as 0.
    pub(crate) status: Option<ExitStatus>,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

#[derive(Debug)]
pub(crate) enum Uncommunicated {
    /// A poll, a read, the kill or a wait failed.
    Io(io::Error),
    /// The allocator refused a reservation for the child's output; Python raises `MemoryError`
    /// in this case.
    Memory,
}

/// A `Reserve` callback runs the supplied reservation and returns whether that reservation
/// succeeded.
type Reserve<'a> = &'a mut dyn FnMut(&mut dyn FnMut() -> Result<(), TryReserveError>) -> bool;

/// `Pieces` stores one buffer per read from a single stream, in read order.
type Pieces = Vec<Vec<u8>>;

/// The C library's locale archive, which it maps for a locale other than `C` and `POSIX`.
#[cfg(target_os = "linux")]
const ARCHIVE: &str = "/usr/lib/locale/locale-archive";

/// The kibibytes of address space the frozen validator's interpreter held where its first Git
/// child started: the `VmSize` of Python 3.9.25 under `LC_ALL=C` with the ledger and the
/// project file of the recorded rows, read on the recorder's host, aarch64 Linux with 4 KiB
/// pages.
const INTERPRETER_KIB: u64 = 26_136;

/// The kibibytes by which that `VmSize` stood higher under `C.UTF-8` than under `C`, above the
/// size of the locale archive's mapping.
const BESIDE_ARCHIVE_KIB: u64 = 340;

/// The kibibytes the interpreter took while it collected, beyond the objects [`Room`] counts.
/// The figure is fit to the two output sizes at which the script's result changed on the
/// recorder's host: between 142,213,120 and 142,278,656 bytes under 524,288 KiB and `C.UTF-8`,
/// and between 120,127,488 and 120,193,024 bytes under 262,144 KiB and `C`.
const COLLECTING_KIB: u64 = 1_024;

/// The bytes the script's list of chunks holds for one chunk: one pointer.
const SLOT: u64 = 8;

/// `Room` holds the bytes of address space the script's interpreter has left for a Git child's
/// output under this process's address space limit, and `None` in a process without such a
/// limit. [`communicated_by`] takes from it what the script's `subprocess` allocates for the
/// same reads: the buffer of each read, one `bytes` object and one list slot for each chunk,
/// and the joined copy of each stream. A request the room cannot hold is the reservation the
/// interpreter's allocator refused under the same limit, so the tool gives the script's
/// `MemoryError` at the output size the script gave it, whatever this process's own mappings
/// hold.
struct Room(Option<u64>);

impl Room {
    /// `measured` reads the soft address space limit and subtracts the interpreter's share:
    /// [`INTERPRETER_KIB`] and [`COLLECTING_KIB`], and under a mapped locale archive the
    /// mapping's size and [`BESIDE_ARCHIVE_KIB`]. The archive's size is the sum of the mappings
    /// of [`ARCHIVE`] in this process, which maps it for the locale the interpreter maps it for.
    ///
    /// # Errors
    ///
    /// Under an address space limit, `measured` returns the error of reading `/proc/self/maps`.
    fn measured() -> io::Result<Self> {
        let mut held = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `getrlimit` writes one `rlimit` through the pointer, which names `held` for
        // the length of the call.
        let read = unsafe { libc::getrlimit(libc::RLIMIT_AS, &raw mut held) };
        if read != 0 || held.rlim_cur == libc::RLIM_INFINITY {
            return Ok(Self(None));
        }
        let mut share = (INTERPRETER_KIB + COLLECTING_KIB) << 10;
        let archive = archive_mapped()?;
        if archive > 0 {
            share = share
                .saturating_add(archive)
                .saturating_add(BESIDE_ARCHIVE_KIB << 10);
        }
        Ok(Self(Some(held.rlim_cur.saturating_sub(share))))
    }

    /// `holds` returns whether the room has `bytes` left.
    fn holds(&self, bytes: u64) -> bool {
        self.0.is_none_or(|left| bytes <= left)
    }

    /// `take` removes `bytes` from the room and returns whether the room held them.
    fn take(&mut self, bytes: u64) -> bool {
        let Some(left) = self.0 else {
            return true;
        };
        let rest = left.checked_sub(bytes);
        self.0 = Some(rest.unwrap_or(0));
        rest.is_some()
    }
}

/// `archive_mapped` sums the sizes in bytes of the mappings of [`ARCHIVE`] that
/// `/proc/self/maps` lists for this process.
///
/// # Errors
///
/// `archive_mapped` returns the error of reading `/proc/self/maps`, and `InvalidData` for a
/// line of the archive whose address range does not parse.
#[cfg(target_os = "linux")]
fn archive_mapped() -> io::Result<u64> {
    let maps = std::fs::read_to_string("/proc/self/maps")?;
    let mut mapped = 0_u64;
    for line in maps.lines().filter(|line| line.ends_with(ARCHIVE)) {
        let span = line.split_once(' ').and_then(|(range, _)| {
            let (start, end) = range.split_once('-')?;
            let start = u64::from_str_radix(start, 16).ok()?;
            u64::from_str_radix(end, 16).ok()?.checked_sub(start)
        });
        let span = span.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "/proc/self/maps: a mapping's address range does not parse",
            )
        })?;
        mapped = mapped.saturating_add(span);
    }
    Ok(mapped)
}

/// On a target other than Linux the C library maps no locale archive.
#[cfg(not(target_os = "linux"))]
fn archive_mapped() -> io::Result<u64> {
    Ok(0)
}

/// `wide` is `count` as a `u64`, saturated.
fn wide(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

/// `object` gives the bytes the C library's allocator takes for a `bytes` object of `length`
/// bytes: the object's header and terminator, 33 bytes, and the allocator's 8, rounded up to
/// a multiple of 16.
fn object(length: u64) -> u64 {
    length.saturating_add(33 + 8 + 15) & !15
}

/// `copy` gives the bytes the script's `b''.join` takes for a stream of `count` chunks and
/// `total` bytes: nothing for fewer than two chunks, where the join returns the one chunk or
/// the empty object, and otherwise the [`object`] of the joined copy with the 8 bytes a mapped
/// request adds, rounded up to a 4 KiB page.
fn copy(count: usize, total: u64) -> u64 {
    if count < 2 {
        return 0;
    }
    object(total).saturating_add(8 + 4095) & !4095
}

/// `communicated` collects the standard output and the standard error of `child`, each to its
/// end where it is piped, waits for the child and then joins each stream, as `Popen.communicate`
/// does under `subprocess.run`. It opens the child's process descriptor by [`identified`] and
/// closes a piped standard input unwritten. It polls both pipes with no timeout, reads a ready
/// pipe once, up to 32,768 bytes, and keeps the bytes of each read in a buffer of their length,
/// as the script keeps one `bytes` object for each read. Behind the wait it copies the buffers
/// of each stream into one buffer of the stream's length. Each buffer of a read, each growth of a
/// stream's list of buffers and each joined copy is a reservation that runs inside [`fallible`],
/// so a reservation the allocator refuses returns to `communicated` in the chaos validator's
/// binary too.
///
/// The caller is the one waiter of `child` from its spawn until `communicated` returns. Where
/// SIGCHLD is ignored or has `SA_NOCLDWAIT` set when `child` exits, the kernel releases the
/// child's id at its exit, and the caller must start no other child of this process from the
/// spawn until `communicated` returns: the check of [`identified`] shows that a descriptor
/// names a child of this process, and that child is `child` under this condition.
///
/// # Errors
///
/// `communicated` retries interrupted polls. If any other poll error, read error, or
/// reservation failure occurs while reading the pipes, or [`Room`] cannot be measured or
/// cannot hold a read, `communicated` calls [`stopped`] and returns that failure, or the error
/// of [`stopped`]. [`stopped`] kills and reaps the child under every action of SIGCHLD.
/// `communicated` returns the error of the wait
/// other than `ECHILD`, and [`Uncommunicated::Memory`] for a joined copy the allocator refuses
/// or [`Room`] cannot hold behind the wait, where the child is reaped already.
pub(crate) fn communicated(child: Child) -> Result<Communicated, Uncommunicated> {
    communicated_by(child, &mut |reservation| fallible(reservation).is_ok())
}

/// `communicated_by` behaves like [`communicated`] and passes each reservation to `reserve`.
fn communicated_by(mut child: Child, reserve: Reserve<'_>) -> Result<Communicated, Uncommunicated> {
    let identity = identified(&child);
    drop(child.stdin.take());
    let read = Room::measured()
        .map_err(Uncommunicated::Io)
        .and_then(|mut room| Ok((gathered(&mut child, reserve, &mut room)?, room)));
    let ((out, err), mut room) = match read {
        Ok(held) => held,
        Err(failed) => {
            stopped(&mut child, &identity).map_err(Uncommunicated::Io)?;
            return Err(failed);
        }
    };
    let status = ended(&mut child, &identity).map_err(Uncommunicated::Io)?;
    let stdout = joined(&out, reserve, &mut room)?;
    let stderr = joined(&err, reserve, &mut room)?;
    Ok(Communicated {
        status,
        stdout,
        stderr,
    })
}

/// `collected` reads the standard output and the standard error of `child` to their ends in one poll
/// loop, then waits for `child`. A failed read kills `child` ahead of that wait. A wait status that is
/// neither an exit nor a signal's end calls [`reaped`] before `child` is dropped.
///
/// # Errors
///
/// Either output pipe is missing, a pipe cannot be made nonblocking, a poll or a read fails, the
/// kill behind a failed read fails, the wait fails, or [`reaped`] fails.
#[cfg(target_os = "linux")]
pub(crate) fn collected(mut child: Child) -> io::Result<Output> {
    drop(child.stdin.take());
    let read = match child.stdout.take().zip(child.stderr.take()) {
        None => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the child's standard output and standard error are not both piped",
        )),
        Some((out, err)) => drained_pipes([
            File::from(OwnedFd::from(out)),
            File::from(OwnedFd::from(err)),
        ]),
    };
    if read.is_err() {
        child.kill()?;
    }
    let status = child.wait()?;
    if status.code().is_none() && status.signal().is_none() {
        reaped(&child)?;
    }
    let [stdout, stderr] = read?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// `gathered` takes both output pipes from `child` and reads each to its end. It returns the
/// buffers of each stream in the order of the reads.
fn gathered(
    child: &mut Child,
    reserve: Reserve<'_>,
    room: &mut Room,
) -> Result<(Pieces, Pieces), Uncommunicated> {
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut chunk = [0_u8; 1 << 15];
    while out.is_some() || err.is_some() {
        let mut fds = [
            out.as_ref().map_or(-1, AsRawFd::as_raw_fd),
            err.as_ref().map_or(-1, AsRawFd::as_raw_fd),
        ]
        .map(|fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
        // SAFETY: `fds` points to two initialized `pollfd` entries, which `poll` writes only for
        // the call's duration; an entry with a negative descriptor takes no part.
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(Uncommunicated::Io(error));
        }
        if let Some(pipe) = out.as_mut().filter(|_| fds[0].revents != 0)
            && took(pipe, &mut chunk, &mut stdout, reserve, room)?
        {
            out = None;
        }
        if let Some(pipe) = err.as_mut().filter(|_| fds[1].revents != 0)
            && took(pipe, &mut chunk, &mut stderr, reserve, room)?
        {
            err = None;
        }
    }
    Ok((stdout, stderr))
}

/// `took` reads `pipe` once into `chunk`, copies the bytes into a buffer of their length and
/// appends that buffer to `held`. It returns `Ok(true)` at the pipe's end; a read that a signal
/// interrupts takes no bytes. Ahead of the read, `room` must hold the [`object`] of a full
/// `chunk`, the buffer the script's `os.read` allocates; behind it, `took` takes from `room`
/// the [`object`] of the bytes read and one [`SLOT`].
fn took(
    pipe: &mut dyn Read,
    chunk: &mut [u8],
    held: &mut Pieces,
    reserve: Reserve<'_>,
    room: &mut Room,
) -> Result<bool, Uncommunicated> {
    if !room.holds(object(wide(chunk.len()))) {
        return Err(Uncommunicated::Memory);
    }
    match pipe.read(chunk) {
        Ok(0) => Ok(true),
        Ok(count) => {
            let mut piece = Vec::new();
            if !reserve(&mut || piece.try_reserve_exact(count))
                || !reserve(&mut || held.try_reserve(1))
                || !room.take(object(wide(count)).saturating_add(SLOT))
            {
                return Err(Uncommunicated::Memory);
            }
            piece.extend_from_slice(&chunk[..count]);
            held.push(piece);
            Ok(false)
        }
        Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok(false),
        Err(error) => Err(Uncommunicated::Io(error)),
    }
}

/// `joined` copies `pieces` in order into one buffer of their summed length, as the script's
/// `b''.join` makes one `bytes` object of a stream's chunks. `pieces` stays held across the
/// copy. Ahead of the copy, `joined` takes from `room` the [`copy`] of the stream.
fn joined(
    pieces: &[Vec<u8>],
    reserve: Reserve<'_>,
    room: &mut Room,
) -> Result<Vec<u8>, Uncommunicated> {
    let mut total = 0_usize;
    for piece in pieces {
        total = total
            .checked_add(piece.len())
            .ok_or(Uncommunicated::Memory)?;
    }
    let mut whole = Vec::new();
    if !room.take(copy(pieces.len(), wide(total)))
        || !reserve(&mut || whole.try_reserve_exact(total))
    {
        return Err(Uncommunicated::Memory);
    }
    for piece in pieces {
        whole.extend_from_slice(piece);
    }
    Ok(whole)
}

/// How [`communicated_by`] names its child for a signal and a wait.
enum Identity {
    /// The descriptor identifies the process that `waitid` recognized as a child of this
    /// process, regardless of which process the child's id names later.
    #[cfg(target_os = "linux")]
    Held(OwnedFd),
    /// `pidfd_open` returned `ESRCH`, or the subsequent `waitid` returned `ECHILD`.
    #[cfg(target_os = "linux")]
    Gone,
    /// The caller identifies the child by its process id.
    Unheld,
}

/// `identified` opens a process descriptor on the id of `child` and asks `waitid` through the
/// descriptor, with `WNOHANG` and `WNOWAIT`, whether it names a child of this process. The
/// caller passes a child it spawned and has not waited for, and is the one waiter of `child`.
/// Under an action of SIGCHLD that keeps an ended child for a wait, the id names `child` at the
/// open. Under an ignored SIGCHLD or `SA_NOCLDWAIT` the kernel reaps `child` at its end and can
/// give the id to another process: an open that fails with `ESRCH` and a `waitid` that fails with
/// `ECHILD` give [`Identity::Gone`]. A descriptor that passes the check names a child of this
/// process, which is `child` where this process started no other child since the spawn. Every
/// other failure, as on a kernel without `pidfd_open`, gives [`Identity::Unheld`].
#[cfg(target_os = "linux")]
fn identified(child: &Child) -> Identity {
    named(child.id(), crate::process::pidfd)
}

/// `named` is [`identified`] for the process id `pid`, with `open` as the call that opens the
/// process descriptor. If `open` returns descriptor 0, `named` preserves it and returns
/// [`Identity::Unheld`]: this process holds its standard input there, so a call that returns 0
/// returned the existing standard input descriptor.
#[cfg(target_os = "linux")]
fn named(pid: u32, open: impl FnOnce(u32) -> io::Result<OwnedFd>) -> Identity {
    use std::os::fd::IntoRawFd as _;

    let held = match open(pid) {
        Ok(held) if held.as_raw_fd() == 0 => {
            let _ = held.into_raw_fd();
            return Identity::Unheld;
        }
        Ok(held) => held,
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => return Identity::Gone,
        Err(_) => return Identity::Unheld,
    };
    match awaited(&held, libc::WNOHANG) {
        Ok(Held::Gone) => Identity::Gone,
        Ok(Held::Running | Held::Ended(_)) => Identity::Held(held),
        Err(_) => Identity::Unheld,
    }
}

/// On non-Linux targets, `identified` returns [`Identity::Unheld`] so the caller identifies the
/// child by its process id.
#[cfg(not(target_os = "linux"))]
fn identified(_child: &Child) -> Identity {
    Identity::Unheld
}

/// `awaited` asks `process::answered` for the process `descriptor` names, with `WEXITED`,
/// `WNOWAIT` and `wait`, and asks again where a signal interrupts the call. `WNOWAIT` leaves an
/// ended child for a later wait. With `WNOHANG` as `wait` the answer comes at once. With
/// `wait == 0`, `awaited` returns once the child has an end or a ptrace stop to report.
/// [`Held::Gone`] is `ECHILD`: the process is not a child of the caller, which includes a child
/// the kernel reaped at its exit.
///
/// # Errors
///
/// `awaited` returns the error of `waitid` other than `EINTR` and `ECHILD`.
#[cfg(target_os = "linux")]
fn awaited(descriptor: &OwnedFd, wait: libc::c_int) -> io::Result<Held> {
    let id = libc::id_t::try_from(descriptor.as_raw_fd()).map_err(io::Error::other)?;
    loop {
        match crate::process::answered(libc::P_PIDFD, id, wait) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            answer => return answer,
        }
    }
}

/// `unkept` reads the action of SIGCHLD and returns whether the kernel reaps a child of this
/// process automatically at exit: the action specifies `SIG_IGN` or carries `SA_NOCLDWAIT`.
fn unkept() -> io::Result<bool> {
    let mut found = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: a null new action makes `sigaction` only write the current disposition into
    // `found`, writable storage for one `sigaction` that outlives the call.
    let status = unsafe { libc::sigaction(libc::SIGCHLD, std::ptr::null(), found.as_mut_ptr()) };
    if status != 0 {
        return Err(io::Error::last_os_error());
    }
    let read = found.as_ptr();
    // SAFETY: `read` points at the storage the call filled, and the handler and the flags are
    // integers the call wrote.
    let (handler, flags) = unsafe {
        (
            (&raw const (*read).sa_sigaction).read(),
            (&raw const (*read).sa_flags).read(),
        )
    };
    Ok(handler == libc::SIG_IGN || flags & libc::SA_NOCLDWAIT != 0)
}

/// `ended` waits for `child` to exit and reaps it. It returns the child's status, or `None`
/// where a wait fails with `ECHILD`, as under an ignored SIGCHLD, where Python's `subprocess`
/// reads the exit as 0. Under [`Identity::Held`] it first waits through the descriptor with
/// `WNOWAIT`: when the descriptor wait succeeds, the child retains its id until `child.wait()`
/// reaps it. Under [`Identity::Gone`], `ended` returns `Ok(None)` immediately. The caller must
/// be the sole waiter for `child`.
///
/// # Errors
///
/// `awaited` retries interrupted `waitid` calls. `ended` propagates errors that `awaited` or
/// `child.wait()` returns, except `ECHILD`, which yields `Ok(None)`.
fn ended(child: &mut Child, identity: &Identity) -> io::Result<Option<ExitStatus>> {
    let gone = |error: &io::Error| error.raw_os_error() == Some(libc::ECHILD);
    match identity {
        #[cfg(target_os = "linux")]
        Identity::Held(descriptor) => {
            if awaited(descriptor, 0)? == Held::Gone {
                return Ok(None);
            }
        }
        #[cfg(target_os = "linux")]
        Identity::Gone => return Ok(None),
        Identity::Unheld => {}
    }
    match child.wait() {
        Ok(status) => Ok(Some(status)),
        Err(error) if gone(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// `stopped` attempts to terminate `child` after a communication error, as `subprocess.run`
/// kills a child whose `communicate` raised and waits for it. Under [`Identity::Held`] it asks
/// the descriptor first: it calls [`ended`] directly for an ended child, and sends a
/// running child SIGKILL through the descriptor by `process::killed_through` and reaps it by
/// [`ended`]. If `process::killed_through` returns `ESRCH`, `stopped` returns `Ok(())`. After
/// another send error, `stopped` checks the descriptor again. If the check reports
/// `Held::Ended`, `stopped` calls [`ended`] and propagates any reaping error. If cleanup yields
/// no reaping error, `stopped` returns the send error. Under [`Identity::Gone`], `stopped`
/// returns `Ok(())` immediately.
/// Under [`Identity::Unheld`], `stopped` calls [`kept`] first, so that from then on the kernel
/// keeps an ended child for a wait whatever the action of SIGCHLD was, then [`stopped_by_id`],
/// which kills a running child by its id and reaps it, and then [`restored`], which puts the
/// replaced action back. While the default action stands, another child of this process that
/// ends stays for a wait of the process. The caller must be the sole waiter for `child`.
///
/// # Errors
///
/// `stopped` returns the error of [`kept`], of [`stopped_by_id`] and of [`restored`], in that
/// order, of the signal through a descriptor other than `ESRCH`, and of [`ended`].
fn stopped(child: &mut Child, identity: &Identity) -> io::Result<()> {
    let gone = |error: &io::Error, code| error.raw_os_error() == Some(code);
    match identity {
        #[cfg(target_os = "linux")]
        Identity::Held(descriptor) => match awaited(descriptor, libc::WNOHANG)? {
            Held::Gone => return Ok(()),
            Held::Ended(_) => {}
            Held::Running => match crate::process::killed_through(descriptor) {
                Ok(()) => {}
                Err(error) if gone(&error, libc::ESRCH) => return Ok(()),
                Err(error) => {
                    if matches!(awaited(descriptor, libc::WNOHANG), Ok(Held::Ended(_))) {
                        ended(child, identity)?;
                    }
                    return Err(error);
                }
            },
        },
        #[cfg(target_os = "linux")]
        Identity::Gone => return Ok(()),
        Identity::Unheld => {
            let replaced = kept()?;
            let stop = stopped_by_id(child);
            return stop.and(restored(replaced));
        }
    }
    ended(child, identity).map(drop)
}

/// `stopped_by_id` stops `child` by its process id under an action of SIGCHLD that keeps an
/// ended child for a wait, which [`kept`] installs. A `child.try_wait()` that returns
/// `Ok(None)` finds the child running: it keeps its id until a wait of the caller reaps it, so
/// SIGKILL to that id reaches it, and [`ended`] reaps it. A child that ended since [`kept`]
/// is reaped by the look, and a child the kernel reaped ahead of [`kept`] gives `ECHILD`.
///
/// # Errors
///
/// `stopped_by_id` returns the error of `child.try_wait()` other than `ECHILD`, of the signal
/// other than `ESRCH`, and of [`ended`].
fn stopped_by_id(child: &mut Child) -> io::Result<()> {
    let gone = |error: &io::Error, code| error.raw_os_error() == Some(code);
    match child.try_wait() {
        Ok(Some(_)) => return Ok(()),
        Ok(None) => {}
        Err(error) if gone(&error, libc::ECHILD) => return Ok(()),
        Err(error) => return Err(error),
    }
    match child.kill() {
        Ok(()) => {}
        Err(error) if gone(&error, libc::ESRCH) => return Ok(()),
        Err(error) => return Err(error),
    }
    ended(child, &Identity::Unheld).map(drop)
}

/// `kept` makes the kernel keep an ended child of this process for a wait. Where [`unkept`]
/// holds, it installs the default action of SIGCHLD and returns the action it replaced;
/// otherwise it returns `None` and changes nothing. The caller passes the result to
/// [`restored`].
///
/// # Errors
///
/// `kept` returns the error of [`unkept`] and of `sigaction`.
fn kept() -> io::Result<Option<libc::sigaction>> {
    if !unkept()? {
        return Ok(None);
    }
    // SAFETY: all-zero bytes are a valid `sigaction`, whose handler is `SIG_DFL`.
    let mut default: libc::sigaction = unsafe { std::mem::zeroed() };
    default.sa_sigaction = libc::SIG_DFL;
    let mut found = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: `sigemptyset` writes the mask of `default`, a live local. `sigaction` reads
    // `default`, whose handler is `SIG_DFL`, so the kernel calls no function of this process,
    // and writes the replaced action into `found`, writable storage for one `sigaction`.
    let set = unsafe {
        libc::sigemptyset(&raw mut default.sa_mask);
        libc::sigaction(libc::SIGCHLD, &raw const default, found.as_mut_ptr())
    };
    if set != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the successful call filled `found`.
    Ok(Some(unsafe { found.assume_init() }))
}

/// `restored` installs the action of SIGCHLD that [`kept`] replaced, and does nothing for
/// `None`.
///
/// # Errors
///
/// `restored` returns the error of `sigaction`.
fn restored(replaced: Option<libc::sigaction>) -> io::Result<()> {
    let Some(action) = replaced else {
        return Ok(());
    };
    // SAFETY: `action` is the action a call of `sigaction` reported for SIGCHLD in this
    // process, so installing it again restores a handler the process already ran under.
    if unsafe { libc::sigaction(libc::SIGCHLD, &raw const action, std::ptr::null_mut()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `collected` drops the standard input handle of `child`, reads its standard output on a thread of
/// its own and its standard error on the calling thread, each to its end, then waits for `child`. A
/// failed read kills `child` ahead of that wait.
///
/// # Errors
///
/// Either output pipe is missing, the reader thread cannot start, a read fails, the kill behind a
/// failed read fails, or the wait fails.
#[cfg(not(target_os = "linux"))]
pub(crate) fn collected(mut child: Child) -> io::Result<Output> {
    use std::io::Read as _;
    drop(child.stdin.take());
    let read = match child.stdout.take().zip(child.stderr.take()) {
        None => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the child's standard output and standard error are not both piped",
        )),
        Some((mut out, mut err)) => std::thread::scope(|scope| {
            let reader = std::thread::Builder::new().spawn_scoped(scope, move || {
                let mut bytes = Vec::new();
                out.read_to_end(&mut bytes).map(|_| bytes)
            });
            let mut errors = Vec::new();
            let errored = err.read_to_end(&mut errors).map(|_| errors);
            if errored.is_err() {
                child.kill()?;
            }
            let outed = reader.and_then(|handle| handle.join().expect("the reader thread returns"));
            Ok::<_, io::Error>((outed, errored))
        })
        .and_then(|(outed, errored)| Ok((outed?, errored?))),
    };
    if read.is_err() {
        child.kill()?;
    }
    let status = child.wait()?;
    let (stdout, stderr) = read?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// `drained_pipes` reads both `pipes` to their ends in one poll loop and returns each one's bytes. A
/// read returning `Interrupted` or `WouldBlock` leaves its pipe open for another poll; `Ok(0)`
/// closes it.
///
/// # Errors
///
/// A pipe cannot be made nonblocking, a poll or a read fails, or a buffer cannot reserve room for the
/// bytes read, which reports [`io::ErrorKind::OutOfMemory`].
#[cfg(target_os = "linux")]
fn drained_pipes(pipes: [File; 2]) -> io::Result<[Vec<u8>; 2]> {
    let mut pipes = pipes.map(Some);
    for pipe in pipes.iter().flatten() {
        nonblocking(pipe.as_fd())?;
    }
    let mut held = [Vec::new(), Vec::new()];
    let mut chunk = Vec::new();
    reserved(&mut chunk, 1 << 16)?;
    chunk.resize(1 << 16, 0);
    while pipes.iter().any(Option::is_some) {
        let mut fds = pipes.each_ref().map(|pipe| libc::pollfd {
            fd: pipe.as_ref().map_or(-1, AsRawFd::as_raw_fd),
            events: libc::POLLIN,
            revents: 0,
        });
        if polled(&mut fds, -1)?.is_none() {
            continue;
        }
        for ((pipe, fd), bytes) in pipes.iter_mut().zip(&fds).zip(&mut held) {
            let Some(file) = pipe.as_mut().filter(|_| fd.revents != 0) else {
                continue;
            };
            match file.read(&mut chunk) {
                Ok(0) => *pipe = None,
                Ok(count) => {
                    reserved(bytes, count)?;
                    bytes.extend_from_slice(&chunk[..count]);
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
    Ok(held)
}

#[cfg(target_os = "linux")]
fn reserved(bytes: &mut Vec<u8>, more: usize) -> io::Result<()> {
    bytes
        .try_reserve(more)
        .map_err(|error| io::Error::new(io::ErrorKind::OutOfMemory, error))
}

/// `drained` reads the standard output and the standard error of `child`, started with both piped,
/// and returns the status that `look` or the last wait gives with each stream's bytes. The caller
/// passes [`Child::try_wait`] as `look`.
///
/// Each turn calls `look` while no status is known; an `ECHILD` from `look` marks the status lost,
/// and no later turn calls `look`. The turn then polls the pipes still open, with a timeout of 50
/// milliseconds while the status is pending and of zero once the status is known or lost, and reads
/// each ready pipe once, up to 65,536 bytes; a read of no bytes closes that pipe, and a read that a
/// signal interrupts or that finds the pipe empty takes no bytes and leaves it open. A poll that a
/// signal interrupts ends the turn; the next turn calls `look` only while the status is pending, then
/// polls again. Once the status is known or lost, the first turn that finds no pipe ready ends the
/// read, whatever process still holds a pipe open. Where both pipes close while the status is pending,
/// one [`Child::wait`] reads it, and an `ECHILD` from that wait marks it lost. The status is `None`
/// where it is lost. The function takes both pipes from `child` and closes them on return. `drained`
/// can run indefinitely: 50 milliseconds bounds one poll, and the final wait can block indefinitely.
/// The returned vectors hold every byte read from both pipes.
/// Where `look` or the wait reports a status that is neither an exit nor a signal's end, `drained`
/// calls [`reaped`] and returns its error or that status with the bytes already read.
/// The caller is the one waiter of `child` from its spawn until `drained` returns, and such a status
/// from `look` is the report of a wait on `child` that left it unreaped.
///
/// # Errors
///
/// If either output pipe is missing, `drained` returns `InvalidInput` and leaves `child.stdout` and
/// `child.stderr` unchanged. `drained` propagates other errors from `look`, the wait, `fcntl`,
/// `poll`, or a read. On error, the caller terminates and reaps a child that still runs; after a look
/// returned `ECHILD`, the child's pid can name another process, and the caller sends it no signal.
/// The returned error is the same whether or not `look` returned `ECHILD` earlier, so a caller that
/// sends a signal on error records that `ECHILD` in the `look` it passes.
#[cfg(target_os = "linux")]
pub(crate) fn drained(
    child: &mut Child,
    look: &mut dyn FnMut(&mut Child) -> io::Result<Option<ExitStatus>>,
) -> io::Result<(Option<ExitStatus>, Vec<u8>, Vec<u8>)> {
    if child.stdout.is_none() || child.stderr.is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the child's standard output and standard error are not both piped",
        ));
    }
    let mut pipes = [
        child
            .stdout
            .take()
            .map(|pipe| File::from(OwnedFd::from(pipe))),
        child
            .stderr
            .take()
            .map(|pipe| File::from(OwnedFd::from(pipe))),
    ];
    for pipe in pipes.iter().flatten() {
        nonblocking(pipe.as_fd())?;
    }
    let mut held = [Vec::new(), Vec::new()];
    // `None` while the status is pending, `Some(None)` once it is lost, `Some(Some(status))` once known.
    let mut settled: Option<Option<ExitStatus>> = None;
    let mut chunk = vec![0; 1 << 16];
    let unended = |status: ExitStatus| status.code().is_none() && status.signal().is_none();
    while pipes.iter().any(Option::is_some) {
        if settled.is_none() {
            match look(child) {
                Ok(None) => {}
                Ok(Some(status)) if unended(status) => {
                    reaped(child)?;
                    settled = Some(Some(status));
                    break;
                }
                Ok(Some(status)) => settled = Some(Some(status)),
                Err(error) if error.raw_os_error() == Some(libc::ECHILD) => settled = Some(None),
                Err(error) => return Err(error),
            }
        }
        let mut fds = pipes.each_ref().map(|pipe| libc::pollfd {
            fd: pipe.as_ref().map_or(-1, AsRawFd::as_raw_fd),
            events: libc::POLLIN,
            revents: 0,
        });
        let Some(found) = polled(&mut fds, if settled.is_some() { 0 } else { 50 })? else {
            continue;
        };
        for ((pipe, fd), bytes) in pipes.iter_mut().zip(&fds).zip(&mut held) {
            if fd.revents == 0 {
                continue;
            }
            let Some(file) = pipe.as_mut() else {
                continue;
            };
            match file.read(&mut chunk) {
                Ok(0) => *pipe = None,
                Ok(count) => bytes.extend_from_slice(&chunk[..count]),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                    ) => {}
                Err(error) => return Err(error),
            }
        }
        if found == 0 && settled.is_some() {
            break;
        }
    }
    let status = match settled {
        Some(status) => status,
        None => match child.wait() {
            Ok(waited) if unended(waited) => {
                reaped(child)?;
                Some(waited)
            }
            Ok(waited) => Some(waited),
            Err(error) if error.raw_os_error() == Some(libc::ECHILD) => None,
            Err(error) => return Err(error),
        },
    };
    let [stdout, stderr] = held;
    Ok((status, stdout, stderr))
}

/// `nonblocking` sets `O_NONBLOCK` on the open file description of `fd` and keeps its other status
/// flags.
#[cfg(target_os = "linux")]
fn nonblocking(fd: BorrowedFd<'_>) -> io::Result<()> {
    // SAFETY: `fd` is open for the borrow's lifetime, and `F_GETFL` reads no third argument.
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    if flags == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is open for the borrow's lifetime, and `F_SETFL` reads its third argument as an
    // `int` of status flags.
    let set = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) };
    if set == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `polled` calls `poll` once on the two entries of `fds` with `timeout` in milliseconds and returns
/// the count of entries whose `revents` it set, or `None` where a signal interrupts the call. An entry
/// whose descriptor is negative takes no part.
#[cfg(target_os = "linux")]
fn polled(fds: &mut [libc::pollfd; 2], timeout: libc::c_int) -> io::Result<Option<usize>> {
    // SAFETY: `fds` points to two initialized `pollfd` entries, which `poll` writes only for the
    // call's duration.
    let found = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout) };
    if let Ok(found) = usize::try_from(found) {
        return Ok(Some(found));
    }
    let error = io::Error::last_os_error();
    if error.kind() == io::ErrorKind::Interrupted {
        return Ok(None);
    }
    Err(error)
}

/// `reaped` sends SIGKILL to `child`'s process id, then calls `waitpid` on that id until it reports an
/// exit or a signal's end, retries it on `EINTR`, and returns `Ok(())` on `ECHILD`. An `ESRCH` from the
/// kill returns `Ok(())` with no wait.
#[cfg(target_os = "linux")]
fn reaped(child: &Child) -> io::Result<()> {
    let pid = libc::pid_t::try_from(child.id()).map_err(io::Error::other)?;
    // SAFETY: `kill` reads two integers and no memory. `drained` and `collected` call `reaped` only
    // behind a wait of `child` that reported a status other than an exit or a signal's end, and each
    // caller is the one waiter of `child`, so no wait has reaped `pid` and the id still names `child`.
    if unsafe { libc::kill(pid, libc::SIGKILL) } == -1 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ESRCH) {
            return Ok(());
        }
        return Err(error);
    }
    loop {
        let mut status: libc::c_int = 0;
        // SAFETY: `status` is a live, writable `c_int` for the whole `waitpid` call.
        if unsafe { libc::waitpid(pid, &raw mut status, 0) } == -1 {
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::EINTR) => continue,
                Some(libc::ECHILD) => return Ok(()),
                _ => return Err(error),
            }
        }
        if libc::WIFEXITED(status) || libc::WIFSIGNALED(status) {
            return Ok(());
        }
    }
}

/// `batch_texts` reads the reply of [`blob_texts`] for `specs`: a blob's text, and an empty text for a missing
/// name and for an object other than a blob.
pub(crate) fn batch_texts(data: &[u8], specs: &[String]) -> Result<Vec<String>, GitError> {
    replies(data, specs, Bodyless::Refused, |spec, kind, body| {
        if kind != b"blob" {
            return Ok(String::new());
        }
        std::str::from_utf8(body)
            .map(str::to_owned)
            .map_err(|error| GitError::NotUtf8(format!("{spec}: {error}")))
    })
    .map(|texts| texts.into_iter().map(Option::unwrap_or_default).collect())
}

/// How [`replies`] reads the two answers with no body beside `missing` that Git's manual gives:
/// `<name> ambiguous` and `<id> submodule`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bodyless {
    /// Each reads as an absent object.
    Absent,
    /// Each is a reply of another form.
    Refused,
}

/// `replies` reads one reply for each name of `names`, in order: `<id> <type> <size>`, a line feed, `size`
/// bytes and a line feed, which `found` turns into a value, or `<name> missing` and a line feed, `None`.
/// Under [`Bodyless::Absent`], `<name> ambiguous` and `<id> submodule`, `id` a full object id, each with a
/// line feed, are `None` too. A name that is a full object id must be answered with that id. Bytes after the
/// last reply are refused.
pub(crate) fn replies<T>(
    data: &[u8],
    names: &[String],
    bodyless: Bodyless,
    mut found: impl FnMut(&str, &[u8], &[u8]) -> Result<T, GitError>,
) -> Result<Vec<Option<T>>, GitError> {
    let mut values = Vec::with_capacity(names.len());
    let mut rest = data;
    for name in names {
        let ends = || {
            GitError::Truncated(format!(
                "git cat-file --batch: the reply ends before its answer for {name}"
            ))
        };
        let other = || {
            GitError::Truncated(format!(
                "git cat-file --batch: the answer for {name} has another form"
            ))
        };
        let at = rest
            .iter()
            .position(|&byte| byte == b'\n')
            .ok_or_else(ends)?;
        let (header, after) = (&rest[..at], &rest[at + 1..]);
        let absent = header == format!("{name} missing").as_bytes()
            || bodyless == Bodyless::Absent
                && (header == format!("{name} ambiguous").as_bytes()
                    || header.strip_suffix(b" submodule").is_some_and(|id| {
                        std::str::from_utf8(id)
                            .is_ok_and(|id| is_object_id(id) && (!is_object_id(name) || id == name))
                    }));
        if absent {
            values.push(None);
            rest = after;
            continue;
        }
        let fields: Vec<&[u8]> = header.split(|&byte| byte == b' ').collect();
        let [id, kind, size] = fields.as_slice() else {
            return Err(other());
        };
        if id.is_empty()
            || kind.is_empty()
            || size.is_empty()
            || !size.iter().all(u8::is_ascii_digit)
            || (is_object_id(name) && *id != name.as_bytes())
        {
            return Err(other());
        }
        let size = std::str::from_utf8(size)
            .expect("ASCII digits are UTF-8")
            .parse::<usize>()
            .map_err(|_| ends())?;
        match after.get(size) {
            Some(b'\n') => {}
            Some(_) => return Err(other()),
            None => return Err(ends()),
        }
        let body = &after[..size];
        rest = &after[size + 1..];
        values.push(Some(found(name, kind, body)?));
    }
    if !rest.is_empty() {
        return Err(GitError::Truncated(format!(
            "git cat-file --batch: the reply goes on after its {} answers",
            names.len()
        )));
    }
    Ok(values)
}

/// `is_object_id` holds for a name of 40 or 64 lowercase hexadecimal digits, the full form of a SHA-1 or a
/// SHA-256 object id.
pub(crate) fn is_object_id(name: &str) -> bool {
    matches!(name.len(), 40 | 64)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn captured<S: AsRef<OsStr>>(
    environ: &Environ,
    args: &[S],
    without: &[&str],
) -> Result<Vec<u8>, GitError> {
    let Output {
        status,
        stdout,
        stderr,
    } = ran(environ, args, without).map_err(GitError::Start)?;
    if status.success() {
        Ok(stdout)
    } else {
        Err(failed(args, &stderr))
    }
}

pub(crate) fn failed<S: AsRef<OsStr>>(args: &[S], stderr: &[u8]) -> GitError {
    GitError::Failed(format!(
        "{}: {}",
        label(args),
        strip_str(&String::from_utf8_lossy(stderr))
    ))
}

pub(crate) fn label<S: AsRef<OsStr>>(args: &[S]) -> String {
    let mut line = String::from("git");
    for arg in args {
        line.push(' ');
        line.push_str(&Text::from_os(arg.as_ref()).to_string());
    }
    line
}

#[cfg(test)]
#[path = "git_tests.rs"]
mod tests;
