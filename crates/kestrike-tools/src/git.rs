//! These functions pass argument vectors to Git and read its output. Every function takes the environment
//! its Git child starts in as an [`Environ`] value, built by [`caller_environ`] or [`push_environ`], and
//! every Git child of this module also gets `GIT_NO_REPLACE_OBJECTS=1` whatever the value holds, so Git
//! reads each object as the repository stores it and no `refs/replace` entry stands in for one. Nothing here
//! changes the process's own environment.
//! [`REPOSITORY_VARIABLES`] names the variables that redirect Git to another repository.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fmt;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::process::{Child, Command, Output, Stdio};
#[cfg(target_os = "linux")]
use std::{
    fs::File,
    io::Read,
    os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
    os::unix::process::ExitStatusExt,
    process::ExitStatus,
};

use crate::environ::{Environ, first_of_each, remove, set};
use crate::text::{Text, strip_str};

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
    /// `Start` wraps an error from [`ready`], `Command::output` or `Command::spawn`, including a failure to launch Git:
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

/// A name no variable of this process holds, since the standard library's reading of the
/// environment block ends a name at the first `=` behind its first byte. [`prepared`] removes it on
/// a command whose program the standard library starts. The removal records a change, so the
/// library builds the child's block, and [`ready`] reads it as the mark of such a command. A
/// cleared command never holds the mark, since a removal on a cleared command records nothing, and
/// `env_clear` on a marked command drops the mark, so `ready` reads it as a cleared command. A set of this
/// name, by a variable of `environ` or by a caller, replaces the removal, and `ready` refuses the
/// command for its illegal variable name.
const LIBRARY_START: &str = "==";

/// `command` prepares `program` to start in `environ`: the child's environment holds exactly the names
/// of `environ`, each with its first value, the one [`crate::environ::get`] reads. For every command
/// it returns, the child's environment block is built from the environment handed in, so a raw entry
/// of this process's own block, such as one with an empty name, reaches no child. On a command the
/// standard library starts, the block is this process's variables at the start with the changes
/// `command` recorded against the variables it read, so it holds the names of `environ` while this
/// process's environment stays as `command` read it. Such a command holds the mark. A cleared
/// command that the standard library starts itself, as on a target other than Linux, gets a block
/// that holds the names of `environ` alone.
///
/// The caller adds arguments, streams, a working directory and `pre_exec` hooks of its own, then calls
/// [`ready`] on the finished command and starts it. The caller hands the child's `PATH` to `command`
/// and sets no `arg0`: `ready` refuses a `PATH` the caller set or removed on a searched command
/// the library starts, and `exec_last` refuses a command with an `arg0` of its own. The start searches the child's `PATH`
/// for a nonempty `program` without a `/`, in the child, behind the child's change of working
/// directory: each candidate is an entry of that `PATH` joined with `program`, tried in the entries'
/// order, and the kernel reads a relative or an empty entry against the child's working directory.
///
/// - If this process's environment holds `PATH` exactly once, with the child's value, or both
///   environments omit `PATH`, the standard library searches and starts `program`. That start stays
///   eligible for `posix_spawn`, where a cleared command or a hook makes the library `fork`, and a
///   `fork` costs by the memory this process holds.
///   A `program` that is empty or holds a `/` is of this kind whatever the two `PATH`s hold: its
///   command keeps the mark.
/// - Otherwise, for a nonempty `program` without a `/`, `command` clears the environment and gives
///   it the names of `environ`, and on Linux with glibc the hook [`ready`] registers searches the
///   child's own `PATH`.
///
/// On Linux with glibc, in both, a candidate that is missing, is denied or is a script whose
/// interpreter is missing passes the search on to the next entry, and the search ends at the first
/// candidate the kernel refuses with `ENOEXEC`, as it refuses an executable text file with no `#!`
/// line: the start fails with `Exec format error` and no shell runs the file. A `program` that is
/// empty or holds a `/` is the one file the start attempts.
///
/// The standard library reports `ENOEXEC` as `Exec format error` when it uses `posix_spawn`: on
/// glibc 2.24 or later, and for a command with a working directory on glibc 2.29 or later, for a
/// caller that adds arguments, standard streams, a process group and a working directory alone. A
/// `pre_exec` hook, a user ID, a group ID, supplementary groups and a root directory each move the
/// library's start to `execvp`, which in glibc hands a file the kernel refuses with `ENOEXEC` to
/// `/bin/sh`. On a target other than Linux the standard library starts both kinds of command, and
/// the `posix_spawnp` and `execvp` of Apple's C library hand such a file to `/bin/sh`.
pub fn command(environ: &Environ, program: impl AsRef<OsStr>) -> Command {
    let own: Environ = std::env::vars_os().collect();
    prepared(environ, program.as_ref(), &own)
}

/// `prepared` is [`command`] for a process whose environment is `own`.
fn prepared(environ: &Environ, program: &OsStr, own: &Environ) -> Command {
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
    command.env_remove(LIBRARY_START);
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

/// `ready` finishes a command of [`command`] for its start and returns it. On a command whose
/// program the standard library searches for or starts by its path, `ready` registers nothing. On a
/// command with a cleared environment, on Linux, it calls `process::exec_last`, whose hook starts
/// the program in the child behind every hook the caller registered before the call, each in its
/// order, with the program as the caller named it for `argv[0]`.
///
/// The image that hook starts holds the program, the arguments and the environment the command held
/// at the call, so the caller calls `ready` last. Behind the call a caller may set the command's
/// streams, working directory and process group. A program, an argument or a variable set behind
/// the call stays out of the image, and a hook registered behind the call never runs. Under musl
/// `exec_last` registers no hook and the standard library's start searches the child's `PATH`, or
/// musl's default `/usr/local/bin:/bin:/usr/bin` for a child without one. On a target other than
/// Linux the standard library starts the cleared command and searches the child's `PATH`.
///
/// # Errors
///
/// `ready` returns `InvalidInput` for a variable the command sets whose name holds `=` behind its
/// first byte, and for a marked command with a nonempty program without a `/` whose `PATH` the
/// caller set or removed, which would move the library's start to `execvp`. On a cleared command, on
/// Linux, it returns `InvalidInput`, except under musl, for a `PATH` that holds an entry of
/// `PATH_MAX` bytes or more ahead of its last, for which the hook's search would try the program's
/// bare name in the working directory; the check reads the command's `PATH`, whatever the program;
/// an error of kind `Other` with the sentence `process::SIGCHLD_IGNORED` where SIGCHLD is ignored,
/// under which the kernel reaps a failed start's child before the standard library's start behind
/// a hook reads its status; and the errors of `process::exec_last`. A caller reports each as it
/// reports a failed start.
///
/// Under a SIGCHLD action with `SA_NOCLDWAIT`, and where the disposition cannot be read, `ready`
/// calls `process::exec_last` as under the default action. Under `SA_NOCLDWAIT` a start that then
/// fails behind the hook panics inside the standard library's `Command::spawn`. `execve` resets the
/// flags of every action, so a tool holds `SA_NOCLDWAIT` only where its own code sets the flag.
pub fn ready(command: &mut Command) -> io::Result<&mut Command> {
    let refused = |reason: &str| io::Error::new(io::ErrorKind::InvalidInput, reason.to_owned());
    let mut library = false;
    let mut path = None;
    for (name, value) in command.get_envs() {
        match value {
            None if name == LIBRARY_START => library = true,
            Some(_) if name.as_bytes().iter().skip(1).any(|&byte| byte == b'=') => {
                return Err(refused("illegal environment variable name"));
            }
            _ if name == "PATH" => path = Some(value.map(OsStr::to_owned)),
            _ => {}
        }
    }
    let program = command.get_program().as_bytes();
    if library && path.is_some() && !program.is_empty() && !program.contains(&b'/') {
        return Err(refused(
            "the command's PATH was changed behind git::command, which takes the child's PATH",
        ));
    }
    #[cfg(target_os = "linux")]
    if !library {
        let mut entries = path.iter().flatten().flat_map(|path| {
            let mut entries = path.as_bytes().rsplit(|&byte| byte == b':');
            entries.next();
            entries
        });
        let overlong = entries.any(|entry| entry.len() >= libc::PATH_MAX as usize);
        if overlong && cfg!(not(target_env = "musl")) {
            return Err(refused(
                "the child's PATH holds an entry of PATH_MAX bytes or more ahead of its last",
            ));
        }
        let reading = crate::process::refuse_ignored_sigchld();
        if reading.is_err_and(|sentence| sentence == crate::process::SIGCHLD_IGNORED) {
            return Err(io::Error::other(crate::process::SIGCHLD_IGNORED));
        }
        crate::process::exec_last(command, crate::process::Environment::Cleared)?;
    }
    Ok(command)
}

/// `git_command` prepares Git to start in `environ` with `GIT_NO_REPLACE_OBJECTS=1`.
pub(crate) fn git_command(environ: &Environ) -> Command {
    let mut git = command(environ, "git");
    git.env("GIT_NO_REPLACE_OBJECTS", "1");
    git
}

/// `git` returns the standard output of `git args` in `environ`. Git that does not start is
/// [`GitError::Start`], a failed command is [`GitError::Failed`], and its [`GitError::NotUtf8`] holds the
/// decoder's message verbatim.
pub fn git<S: AsRef<OsStr>>(environ: &Environ, args: &[S]) -> Result<String, GitError> {
    let output = captured(git_command(environ).args(args), args)?;
    String::from_utf8(output).map_err(|error| GitError::NotUtf8(error.utf8_error().to_string()))
}

/// `git_text` returns the standard output of `git args` in `environ` without `GIT_ICASE_PATHSPECS`,
/// `GIT_GLOB_PATHSPECS` and `GIT_DIFF_OPTS`. Git that does not start is [`GitError::Start`], a failed command
/// is [`GitError::Failed`], and output that is not UTF-8 is [`GitError::NotUtf8`] after the command.
pub fn git_text<S: AsRef<OsStr>>(environ: &Environ, args: &[S]) -> Result<String, GitError> {
    let mut git = git_command(environ);
    git.args(args);
    for name in PATHSPEC_AND_DIFF_VARIABLES {
        git.env_remove(name);
    }
    let output = captured(&mut git, args)?;
    String::from_utf8(output)
        .map_err(|error| GitError::NotUtf8(format!("{}: {}", label(args), error.utf8_error())))
}

/// `output` returns the exit status and both streams of `git args` in `environ`, whatever the status. Git
/// that does not start is [`GitError::Start`].
pub fn output<S: AsRef<OsStr>>(environ: &Environ, args: &[S]) -> Result<Output, GitError> {
    ready(git_command(environ).args(args))
        .and_then(|git| git.output())
        .map_err(GitError::Start)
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
    let mut git = git_command(environ);
    git.args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = ready(&mut git)
        .and_then(|git| git.spawn())
        .map_err(GitError::Start)?;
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
        let output = child.wait_with_output();
        let written = writer.and_then(|handle| handle.join().expect("the writer thread returns"));
        written.and(output)
    })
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
    // SAFETY: `kill` reads two integers and no memory. `drained` calls `reaped` only behind a wait of
    // `child` that reported a status other than an exit or a signal's end, and its caller is the one
    // waiter of `child`, so no wait has reaped `pid` and the id still names `child`.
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

fn captured<S: AsRef<OsStr>>(command: &mut Command, args: &[S]) -> Result<Vec<u8>, GitError> {
    let Output {
        status,
        stdout,
        stderr,
    } = ready(command)
        .and_then(|git| git.output())
        .map_err(GitError::Start)?;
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
