//! A launch's identity: the checkout's revision and the facts of the mappings file a case binds.
//!
//! The reader of the mappings file owns the hardware lane's bound on that file: it gives facts of
//! at most the format's byte limit, and of exactly the count of bytes its opened descriptor
//! reported. The limit, `MAPPINGS_BYTES`, and the bounded `fill` it reads through are the fault
//! controller's, which holds its own reader of the same file.

use std::convert::Infallible;
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Child, Stdio};
use std::thread::{self, JoinHandle};

use crate::environ::{self, Environ};
use crate::fis_controller::{MAPPINGS_BYTES, fields, fill};
use crate::fixtures::close;
use crate::json::{Object, Value};
use crate::ownership::{Opened, open_regular};
use crate::paths;
use crate::process::{FIRST_PAUSE, POLL, drain, joined};
use crate::python::{self, hexdigest};
use crate::text::{Text, newlines, strip_str};

/// Why [`git_revision`] gave no revision.
#[derive(Debug)]
pub enum RevisionError {
    /// `git` or a reader thread of its streams could not be started, `git` could not be waited
    /// on, or an environment variable name contains `=` after its first byte. A `git` that
    /// started can still run.
    Start(io::Error),
    /// `git` exited with `code`, the signal's number negated for a signal, and `stderr`, stripped.
    Exited { code: i32, stderr: String },
    /// A stream of `git` is no UTF-8.
    Undecodable,
}

impl fmt::Display for RevisionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Start(error) => write!(f, "git rev-parse HEAD cannot start: {error}"),
            Self::Exited { code, stderr } => {
                write!(f, "git rev-parse HEAD exited {code}: {stderr}")
            }
            Self::Undecodable => f.write_str("git rev-parse HEAD wrote output that is no UTF-8"),
        }
    }
}

impl std::error::Error for RevisionError {}

/// Why [`mappings_read`] refuses a mappings file it opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MappingsRefusal {
    /// The descriptor reports more than [`MAPPINGS_BYTES`] bytes, and the file is not read.
    TooLong,
    /// The read returns at most [`MAPPINGS_BYTES`] bytes, and another count of bytes than the
    /// descriptor reported ahead of it. A regular file whose descriptor reports a size that is
    /// not its byte count, as a file of `/proc` does, is refused here too, though no writer
    /// changed it.
    Changed,
    /// The descriptor reports at most [`MAPPINGS_BYTES`] bytes and the read returns more than
    /// that: the read gave another count than the reported one, and the file is past the limit.
    Grown,
}

/// The refusal as the words that follow the file's name in a sentence.
impl fmt::Display for MappingsRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLong => write!(f, "is longer than {MAPPINGS_BYTES} bytes"),
            Self::Changed => f.write_str("changed while it was read"),
            Self::Grown => write!(
                f,
                "changed while it was read and is longer than {MAPPINGS_BYTES} bytes"
            ),
        }
    }
}

/// What [`mappings_read`] gives of a path whose file it does not refuse.
#[derive(Debug, PartialEq)]
pub(crate) enum MappingsRead {
    /// The facts of the file's bytes, as [`mappings_facts`] states them.
    Facts(Object),
    /// No entry stands at the path as `paths::pure_bytes` spells it: the lookup that follows links
    /// found none, and neither did the lookup of that spelling's own last name. An unlink of the
    /// file leaves this.
    Absent,
    /// Every other read that gives no facts: an empty path, a lookup that fails with another
    /// error, a link whose target is gone, an entry that is no regular file, and an open, a
    /// metadata read, a read or a close that fails.
    Failed,
}

impl MappingsRead {
    /// The facts of a read that gave them, and `None` for each other read.
    pub(crate) fn facts(self) -> Option<Object> {
        match self {
            Self::Facts(facts) => Some(facts),
            Self::Absent | Self::Failed => None,
        }
    }
}

type Reader = JoinHandle<io::Result<Vec<u8>>>;

/// The revision of the checkout at `top`: `git -C <top>/scripts rev-parse HEAD` started with exactly
/// the variables of `environ`, the program found on the `PATH` it holds, standard input inherited, both
/// streams captured and the exit awaited with no limit. Where a reader thread cannot start, the
/// call waits for `git` if SIGKILL succeeds and polls `git` once if SIGKILL fails.
/// Each stream reads `\r\n` and `\r` as `\n`, and
/// the revision is the standard output stripped of Python's whitespace.
///
/// A name of `environ` that holds `=` after its first byte, which Python's `subprocess` refuses with
/// `ValueError`, is [`RevisionError::Start`] with [`io::ErrorKind::InvalidInput`], and no `git` starts.
///
/// `git_revision` returns [`RevisionError::Start`] before the spawn when descriptor 0, 1 or 2 of the
/// caller is closed or close-on-exec, or when the caller ignores `SIGCHLD` or sets `SA_NOCLDWAIT` on
/// it.
///
/// # Errors
///
/// A refused name, a start or a wait that fails, an exit other than 0, and a stream that is no UTF-8.
pub fn git_revision(top: &Path, environ: &Environ) -> Result<String, RevisionError> {
    match git_revision_until(top, environ, || Ok::<(), Infallible>(())) {
        Ok(revision) => revision,
        Err(never) => match never {},
    }
}

/// `git_revision_until` reads the revision as [`git_revision`] does and calls `raised` on every
/// turn of its wait. Each turn first samples whether `git` has exited and both streams have ended,
/// then calls `raised`, and returns the read only where that sample was complete. An error from
/// `raised` therefore takes precedence over a completed read whenever the signal was recorded
/// before the wait observed the completion; a signal recorded after the last call of `raised` is
/// left for the caller's next read of its record. When `raised` returns an error, or a reader
/// thread cannot start, `git_revision_until` sends SIGKILL to a `git` it has not reaped and waits
/// for that exit with no bound. Where the kill fails, it looks at `git` once without blocking and
/// returns the error of `raised` or of the reader's start at once; a `git` that still runs
/// remains this process's child, unreaped by this call. Reader threads that started end
/// when their streams end, which a descendant of `git` that holds a stream can delay. A failed
/// poll makes `git_revision_until` return [`RevisionError::Start`] directly. The caller must remain
/// the sole child waiter throughout the call and keep `SIGCHLD` at `SIG_DFL` or use a handler,
/// in either case with `SA_NOCLDWAIT` cleared.
///
/// # Errors
///
/// The outer error is the one `raised` returned. The inner error is [`git_revision`]'s.
pub fn git_revision_until<E>(
    top: &Path,
    environ: &Environ,
    raised: impl FnMut() -> Result<(), E>,
) -> Result<Result<String, RevisionError>, E> {
    let admitted = environ::check(environ).and_then(|()| super::start::admitted());
    if let Err(error) = admitted {
        return Ok(Err(RevisionError::Start(error)));
    }
    let environ = match crate::kani::top::bounded(top, environ) {
        Ok(environ) => environ,
        Err(reason) => return Ok(Err(RevisionError::Start(io::Error::other(reason)))),
    };
    let started = crate::git::spawned(&environ, "git", |command| {
        command
            .arg("-C")
            .arg(top.join("scripts"))
            .args(["rev-parse", "HEAD"])
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    });
    let child = match started {
        Ok(child) => child,
        Err(error) => return Ok(Err(RevisionError::Start(error))),
    };
    waited(child, raised, readers, Child::kill)
}

fn readers(child: &mut Child) -> io::Result<(Reader, Reader)> {
    drain(child.stdout.take()).and_then(|out| Ok((out, drain(child.stderr.take())?)))
}

/// `waited` polls `child` to its exit and returns the revision it wrote. `start_readers` returns
/// the reader of standard output first and the reader of standard error second. Behind an `Ok`
/// of `kill`, `waited` waits for `child` with no bound.
fn waited<E>(
    mut child: Child,
    mut raised: impl FnMut() -> Result<(), E>,
    start_readers: impl FnOnce(&mut Child) -> io::Result<(Reader, Reader)>,
    kill: impl Fn(&mut Child) -> io::Result<()>,
) -> Result<Result<String, RevisionError>, E> {
    let (out, err) = match start_readers(&mut child) {
        Ok(readers) => readers,
        Err(error) => {
            let stop_result = stopped(&mut child, &kill);
            return Ok(Err(RevisionError::Start(
                stop_result.err().unwrap_or(error),
            )));
        }
    };
    let mut exited = None;
    let mut pause = FIRST_PAUSE;
    let status = loop {
        if exited.is_none() {
            match child.try_wait() {
                Ok(status) => exited = status,
                Err(error) => return Ok(Err(RevisionError::Start(error))),
            }
        }
        let completed = exited.filter(|_| out.is_finished() && err.is_finished());
        if let Err(stop) = raised() {
            if exited.is_none() {
                let _ = stopped(&mut child, &kill);
            }
            return Err(stop);
        }
        if let Some(status) = completed {
            break status;
        }
        thread::sleep(pause);
        pause = (pause * 2).min(POLL);
    };
    let streams = joined(out).and_then(|stdout| Ok((stdout, joined(err)?)));
    let (stdout, stderr) = match streams {
        Ok(streams) => streams,
        Err(error) => return Ok(Err(RevisionError::Start(error))),
    };
    let decoded = |bytes: Vec<u8>| {
        String::from_utf8(bytes)
            .map(newlines)
            .map_err(|_| RevisionError::Undecodable)
    };
    let (stdout, stderr) = match decoded(stdout).and_then(|out| Ok((out, decoded(stderr)?))) {
        Ok(texts) => texts,
        Err(error) => return Ok(Err(error)),
    };
    let code = python::returncode(status);
    if code != 0 {
        return Ok(Err(RevisionError::Exited {
            code,
            stderr: strip_str(&stderr).to_owned(),
        }));
    }
    Ok(Ok(strip_str(&stdout).to_owned()))
}

/// `stopped` calls `kill` and waits for `child` behind a kill that succeeded. Behind a kill that
/// failed it looks at `child` once without blocking, which reaps a child that has ended.
fn stopped(child: &mut Child, kill: impl FnOnce(&mut Child) -> io::Result<()>) -> io::Result<()> {
    match kill(child) {
        Ok(()) => child.wait().map(drop),
        Err(_) => {
            let _ = child.try_wait();
            Ok(())
        }
    }
}

/// The facts of the mappings file at `path` from one read of its bytes: `path`, the `sha256` of the
/// bytes, the `format` after the first line that starts with `format=`, the sorted `functions` of
/// the fields keyed `nvme.bdf` or `eni.bdf`, and the first `volume` keyed `nvme.volume` and `address`
/// keyed `eni.ipv4`, each null when no field names it. The bytes decode with each undecodable sequence
/// replaced. The fault controller's `fields` splits them into keys and values at the binder's
/// boundaries: a line ends at LF or CRLF alone, a line's key is the text before its first `=`, and
/// a line with no `=` is a key with an empty value. The `format` is read over the same lines by its
/// prefix, so a line `format` with no `=` gives none.
/// The recorded `path` is the caller's spelling, each byte outside UTF-8 held as the surrogate U+DC00
/// plus the byte, the text Python reads under a UTF-8 filesystem encoding.
///
/// `mappings_facts` returns `None` for an empty path, for a path or an opened descriptor that
/// refers to no regular file, where the lookup, the open, the metadata read, a read or the close
/// fails, for a file longer than [`MAPPINGS_BYTES`] bytes, and for a read that returns another
/// count of bytes than the opened descriptor reported. The hardware lane's reader of the file,
/// `mappings_read`, tells the last two, its refusals, from the rest, and among the rest a path
/// with no entry from each other read.
pub fn mappings_facts(path: &OsStr) -> Option<Object> {
    mappings_read(path).ok().and_then(MappingsRead::facts)
}

/// `mappings_read` is the hardware lane's one reader of the mappings file, and [`mappings_facts`]
/// states the facts it returns.
///
/// Both lookups and the open take the path as `paths::pure_bytes` spells it, with its empty and
/// `.` components dropped and each `..` kept; the facts record the caller's spelling.
/// The metadata lookup follows symbolic links. Only regular-file targets proceed to `regular_bytes`.
/// `mappings_read` returns [`MappingsRead::Absent`] where that lookup finds no entry and the
/// lookup of that spelling's own last name, which follows no link there, finds none either, so a
/// link whose target is gone is an entry at the path. It returns [`MappingsRead::Failed`] for an
/// empty path, for a lookup that fails otherwise and for a path that names no regular file.
/// Another process's write lease causes the open to fail, and
/// `mappings_read` returns [`MappingsRead::Failed`] for an open that fails.
/// If the path changes after lookup, `regular_bytes` opens the replacement through the crate's
/// opener, [`open_regular`], with `O_NONBLOCK | O_NOCTTY`. `mappings_read` returns
/// [`MappingsRead::Failed`] if the opener gives no regular file, where the metadata read or a
/// read fails, and where
/// the close fails behind a read the bound admits.
///
/// The reader opens the path once and judges the descriptor it opened: the read goes through the
/// fault controller's [`fill`], which stops one byte past [`MAPPINGS_BYTES`], and the count of
/// bytes read is held to the size the descriptor reported ahead of the read.
/// The reader keeps no descriptor between two calls: two calls on one path can read two files,
/// and a caller that needs the same bytes at both compares the two digests.
///
/// # Errors
///
/// `mappings_read` returns [`MappingsRefusal::TooLong`] where the opened regular file reports
/// more than [`MAPPINGS_BYTES`] bytes, [`MappingsRefusal::Changed`] where the read returns,
/// within that limit, another count of bytes than the descriptor reported, and
/// [`MappingsRefusal::Grown`] where the read returns more than the limit behind a reported size
/// within it.
pub(crate) fn mappings_read(path: &OsStr) -> Result<MappingsRead, MappingsRefusal> {
    if path.is_empty() {
        return Ok(MappingsRead::Failed);
    }
    let pure = paths::pure_bytes(path.as_bytes());
    let pure = OsStr::from_bytes(&pure);
    match fs::metadata(pure) {
        Ok(named) if named.is_file() => {}
        Ok(_) => return Ok(MappingsRead::Failed),
        Err(error) => {
            let gone = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
            let absent = gone(&error) && fs::symlink_metadata(pure).is_err_and(|own| gone(&own));
            return Ok(if absent {
                MappingsRead::Absent
            } else {
                MappingsRead::Failed
            });
        }
    }
    let read = regular_bytes(pure)?.map(|data| MappingsRead::Facts(facts(path, &data)));
    Ok(read.unwrap_or(MappingsRead::Failed))
}

fn regular_bytes(path: &OsStr) -> Result<Option<Vec<u8>>, MappingsRefusal> {
    // The path can name a different object between `fs::metadata` and the open, so the opener
    // asks the descriptor it opened and waits for no writer of a FIFO. Its open of a file under
    // another process's write lease fails with `EWOULDBLOCK`, where a blocking
    // read-only open waits until the lease holder or the kernel downgrades or removes the write
    // lease. The file's owner, or a process with `CAP_LEASE`, can hold a lease.
    let Ok(Opened::File(file)) = open_regular(Path::new(path)) else {
        return Ok(None);
    };
    opened_bytes(file)
}

fn opened_bytes(mut file: File) -> Result<Option<Vec<u8>>, MappingsRefusal> {
    let Some(data) = source_bytes(&mut file, File::metadata)? else {
        return Ok(None);
    };
    let Ok(()) = close(file) else {
        return Ok(None);
    };
    Ok(Some(data))
}

/// `source_bytes` returns the bytes of `source` where `metadata` reports a regular file of at
/// most [`MAPPINGS_BYTES`] bytes and the read returns exactly the reported count, and `Ok(None)`
/// where `metadata` reports another object than a regular file or the metadata read or a read
/// fails. The read goes through [`fill`], and the count that decides is the count of bytes read:
/// a read that ends with another count than the metadata read reported is refused. A change that
/// leaves the count equal, such as a rewrite of the same length or a truncation behind the bytes
/// already read, is not detected here.
/// The reader and the metadata read are arguments, so a case hands in a reader whose bytes differ
/// from the file its metadata describes.
///
/// # Errors
///
/// `source_bytes` returns [`MappingsRefusal::TooLong`] where the reported size passes
/// [`MAPPINGS_BYTES`], [`MappingsRefusal::Changed`] where the reported size and the count of
/// bytes read both stand within the limit and differ, and [`MappingsRefusal::Grown`] where the
/// count of bytes read passes the limit behind a reported size within it: every read of
/// another count than the reported one is refused as changed.
fn source_bytes<S: Read>(
    source: &mut S,
    metadata: impl FnOnce(&S) -> io::Result<Metadata>,
) -> Result<Option<Vec<u8>>, MappingsRefusal> {
    let Ok(described) = metadata(source) else {
        return Ok(None);
    };
    if !described.is_file() {
        return Ok(None);
    }
    let reported = usize::try_from(described.len()).unwrap_or(usize::MAX);
    if reported > MAPPINGS_BYTES {
        return Err(MappingsRefusal::TooLong);
    }
    let Ok(data) = fill(source) else {
        return Ok(None);
    };
    if data.len() > MAPPINGS_BYTES {
        return Err(MappingsRefusal::Grown);
    }
    if data.len() != reported {
        return Err(MappingsRefusal::Changed);
    }
    Ok(Some(data))
}

/// The facts of a mappings file whose bytes are `data`, recorded under `path`, as [`mappings_facts`]
/// states them. The scan for the format stops at its line, and one walk of the fields keeps the
/// functions, the first volume and the first address as it meets them: beside `data` and its
/// decoded text, the call holds copies of the values it returns and nothing for any other line.
pub(crate) fn facts(path: &OsStr, data: &[u8]) -> Object {
    let text = String::from_utf8_lossy(data);
    let version = text
        .lines()
        .find_map(|line| line.strip_prefix("format="))
        .map(Text::from);
    let (mut functions, mut volume, mut address) = (Vec::new(), None, None);
    for (key, value) in fields(&text) {
        match key {
            "nvme.bdf" | "eni.bdf" => functions.push(Text::from(value)),
            "nvme.volume" if volume.is_none() => volume = Some(Text::from(value)),
            "eni.ipv4" if address.is_none() => address = Some(Text::from(value)),
            _ => {}
        }
    }
    functions.sort();
    let or_null = |value: Option<Text>| value.map_or(Value::Null, Value::String);
    let mut facts = Object::new();
    facts.insert("path", Value::String(Text::from_os(path)));
    facts.insert("sha256", Value::String(Text::from(hexdigest(data))));
    facts.insert("format", or_null(version));
    facts.insert(
        "functions",
        Value::Array(functions.into_iter().map(Value::String).collect()),
    );
    facts.insert("volume", or_null(volume));
    facts.insert("address", or_null(address));
    facts
}

#[cfg(test)]
#[path = "launch_tests.rs"]
mod tests;
