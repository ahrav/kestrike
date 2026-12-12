//! A hold puts a started process in a Landlock domain (landlock(7)) that the process and all its
//! descendants inherit. The domain handles the rights of [`CHANGES`] and grants them below each entry
//! beside the held directory and beside each directory above it, as those entries stood when the hold
//! was built. The kernel denies a held process those rights under the held directory, on the names
//! along its path and for a new entry directly in a directory above it; reads keep the user's
//! permissions. The kernel checks a write or a truncation at the open, so a descriptor opened before
//! the domain keeps its access, the standard streams among them. The held process keeps its user, its
//! groups and its mounts, and starts with `no_new_privs` set. The domain handles file rights alone:
//! a held process writes the user's files outside the held directory and its path, signals the
//! user's processes, and changes a second mount of the held directory. The kernel keys each rule to
//! the inode of the entry the hold opened, so where an entry beside the path is the held directory,
//! a directory above it or a file in it, that directory or file stays writable under the name the
//! caller held: a parent that folds case lists a directory of the path under another spelling, a
//! second mount of such a directory can stand beside the path, and a hard link beside the path can
//! name a file in the held directory.
//!
//! A hold requires Linux 6.2 with Landlock among its security modules. It refuses a directory that
//! differs from its physical path, one equal to the temporary directory or one of its ancestors, one
//! below the temporary directory, and one equal to the home directory or one of its ancestors. The
//! caller trusts the directory it names and each directory above it: the hold opens every entry beside
//! them by name.

use std::{
    env,
    ffi::{CStr, CString, OsStr, OsString},
    fs,
    io::{self, PipeReader, PipeWriter, Read, Write},
    os::{
        fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{
            ffi::{OsStrExt, OsStringExt},
            fs::OpenOptionsExt,
        },
    },
    path::Path,
    time::{Duration, Instant},
};

use crate::{chaos_replay::opened_at, paths, plants::files::strerror, process, python, text::Text};

/// The seconds [`holds`] gives the process that tries the hold.
pub(super) const PROBE_SECONDS: u64 = 10;

/// WRITE_FILE, the REMOVE and MAKE rights of every file type, REFER and TRUNCATE. A kernel before
/// Linux 6.2 refuses a ruleset that handles TRUNCATE.
const CHANGES: u64 = 1 << 1 | 0x1FF << 4 | 1 << 13 | 1 << 14;
/// WRITE_FILE and TRUNCATE, the rights of [`CHANGES`] that the kernel accepts on a rule for a file
/// other than a directory.
const FILE_CHANGES: u64 = 1 << 1 | 1 << 14;
/// LANDLOCK_RULE_PATH_BENEATH.
const PATH_BENEATH: libc::c_int = 1;
const NO_NEW_PRIVS: u32 = 0;
const RESTRICT: u32 = 1;
/// The calls a held child reports, by index.
const CALLS: [&str; 2] = ["prctl(PR_SET_NO_NEW_PRIVS)", "landlock_restrict_self"];
/// The report index of a trying step's error.
const TRIED: u32 = CALLS.len() as u32;
const PROBE_NAME: &[u8] = b"peak-rss.holds.";
const _: () = assert!(CHANGES == 0x7FF2 && FILE_CHANGES == 0x4002);

/// The layout of `struct landlock_ruleset_attr`.
#[repr(C)]
struct RulesetAttr {
    handled_access_fs: u64,
}

/// The layout of `struct landlock_path_beneath_attr`.
#[repr(C, packed)]
struct PathBeneathAttr {
    allowed_access: u64,
    parent_fd: i32,
}

pub(super) struct Hold {
    ruleset: OwnedFd,
    reader: PipeReader,
    writer: PipeWriter,
    directory: Vec<u8>,
}

/// Descriptor numbers of a [`Hold`], copied into the closure that runs in the forked child. They
/// name the hold's ruleset and report pipe while the [`Hold`] that made them stays open.
#[derive(Clone, Copy)]
pub(super) struct Held {
    ruleset: RawFd,
    report: RawFd,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Reported {
    Nothing,
    Call(u32, i32),
    Garbled(usize),
}

/// The answer of a probe's trying step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tried {
    /// The kernel refused the new file with `EACCES` or `EPERM`.
    Refused,
    /// The step created the file and then removed it.
    Made,
    /// The step failed with this `errno`.
    Failed(i32),
}

/// A probe's trying step, which runs in the forked child between the fork and its `_exit`.
pub type Step = fn(&CStr) -> Tried;

fn joined(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn system(call: &str, error: &io::Error) -> Vec<u8> {
    format!("{call}: {}", strerror(error)).into_bytes()
}

fn at(error: &io::Error, path: &OsStr) -> Vec<u8> {
    format!("{}: {}", strerror(error), Text::from_os(path).repr()).into_bytes()
}

/// `parents` yields each directory above the normalized absolute `path`, nearest first, with the
/// name of the entry in it that lies on `path`, both as slices of `path`.
pub(super) fn parents(path: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let root = paths::root(path).len();
    let mut rest = path;
    std::iter::from_fn(move || {
        let slash = rest.iter().rposition(|&byte| byte == b'/')?;
        let name = &rest[slash + 1..];
        if name.is_empty() {
            return None;
        }
        rest = &path[..slash.max(root)];
        Some((rest, name))
    })
}

fn real(path: &[u8]) -> Result<Vec<u8>, Vec<u8>> {
    paths::realpath(Path::new(OsStr::from_bytes(path)))
        .map(|real| real.into_os_string().into_vec())
        .map_err(|error| strerror(&error).into_bytes())
}

fn set(value: Option<&OsStr>) -> Option<&OsStr> {
    value.filter(|value| !value.is_empty())
}

fn grounds(
    directory: &[u8],
    temporary: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Result<(), Vec<u8>> {
    // `rules` walks the names of `directory`'s path, so a link on that path would leave the
    // physical directory below an entry that gets a rule.
    let resolved = real(directory)?;
    if resolved != directory {
        return Err(joined(&[
            b"the path is not the directory's physical path, ",
            &resolved,
        ]));
    }
    let temporary = real(set(temporary).map_or(b"/tmp", OsStr::as_bytes))?;
    let place = |kind: &[u8], path: &[u8], how: &[u8]| {
        joined(&[
            b"the ",
            kind,
            b" directory ",
            path,
            b" is ",
            how,
            b" it, where a held process makes no entry",
        ])
    };
    if parents(directory).any(|(parent, _)| parent == temporary) {
        return Err(place(b"temporary", &temporary, b"above"));
    }
    let within = |path: &[u8]| path == directory || parents(path).any(|(p, _)| p == directory);
    if within(&temporary) {
        return Err(place(b"temporary", &temporary, b"in"));
    }
    if let Some(home) = set(home) {
        let home = real(home.as_bytes())?;
        if within(&home) {
            return Err(place(b"home", &home, b"in"));
        }
    }
    Ok(())
}

fn ruleset() -> io::Result<OwnedFd> {
    let attr = RulesetAttr {
        handled_access_fs: CHANGES,
    };
    // SAFETY: `attr` is a live `RulesetAttr` of the size passed beside it, which the kernel reads
    // during the call. A nonnegative result is a new descriptor that this function alone owns.
    unsafe {
        let made = libc::syscall(
            libc::SYS_landlock_create_ruleset,
            (&raw const attr) as libc::c_long,
            size_of::<RulesetAttr>() as libc::c_long,
            0 as libc::c_long,
            0 as libc::c_long,
            0 as libc::c_long,
            0 as libc::c_long,
        );
        if made < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedFd::from_raw_fd(made as RawFd))
    }
}

fn add_rule(ruleset: &OwnedFd, file: &fs::File, allowed: u64) -> io::Result<()> {
    let attr = PathBeneathAttr {
        allowed_access: allowed,
        parent_fd: file.as_raw_fd(),
    };
    // SAFETY: both descriptors are open for the call's length and `attr` is a live
    // `PathBeneathAttr`, which the kernel reads during the call.
    let added = unsafe {
        libc::syscall(
            libc::SYS_landlock_add_rule,
            ruleset.as_raw_fd() as libc::c_long,
            PATH_BENEATH as libc::c_long,
            (&raw const attr) as libc::c_long,
            0 as libc::c_long,
            0 as libc::c_long,
            0 as libc::c_long,
        )
    };
    if added != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `report_pipe` makes the report pipe with both ends close-on-exec and nonblocking.
fn report_pipe() -> io::Result<(PipeReader, PipeWriter)> {
    let mut ends: [libc::c_int; 2] = [-1; 2];
    // SAFETY: `ends` is writable for the two descriptors `pipe2` stores. On success each is a new
    // descriptor that this function alone owns.
    unsafe {
        if libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((
            OwnedFd::from_raw_fd(ends[0]).into(),
            OwnedFd::from_raw_fd(ends[1]).into(),
        ))
    }
}

fn listed(directory: &OsStr) -> io::Result<Vec<OsString>> {
    fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect()
}

fn c_path(path: &[u8]) -> Result<CString, Vec<u8>> {
    CString::new(path).map_err(|error| error.to_string().into_bytes())
}

/// `rules` adds one rule to `ruleset` for each entry beside `directory` and beside each directory
/// above it, nearest first: [`CHANGES`] for a directory and [`FILE_CHANGES`] for any other entry,
/// each on the entry itself, opened with `O_NOFOLLOW`. An entry that leaves between the listing and
/// its open gets no rule. One entry's descriptor is open at a time.
fn rules(ruleset: &OwnedFd, directory: &[u8]) -> Result<(), Vec<u8>> {
    for (above, name) in parents(directory) {
        let shown = OsStr::from_bytes(above);
        let names = listed(shown).map_err(|error| at(&error, shown))?;
        let parent = fs::File::options()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
            .open(shown)
            .map_err(|error| at(&error, shown))?;
        for entry in names.iter().filter(|entry| entry.as_bytes() != name) {
            // With `O_NOFOLLOW` a link's rule stands on the link, so a link to the held directory
            // grants nothing beneath it.
            let flags = libc::O_PATH | libc::O_NOFOLLOW;
            let file = match opened_at(parent.as_fd(), &c_path(entry.as_bytes())?, flags) {
                Err(error) if error.raw_os_error() == Some(libc::ENOENT) => continue,
                opened => fs::File::from(opened.map_err(|error| at(&error, entry))?),
            };
            let metadata = file
                .metadata()
                .map_err(|error| strerror(&error).into_bytes())?;
            let allowed = if metadata.is_dir() {
                CHANGES
            } else {
                FILE_CHANGES
            };
            add_rule(ruleset, &file, allowed)
                .map_err(|error| system("landlock_add_rule", &error))?;
        }
    }
    Ok(())
}

impl Hold {
    /// `build` makes the hold of `directory`, with `tmpdir` and `home` the values of `TMPDIR` and
    /// `HOME` that its grounds read.
    ///
    /// # Errors
    ///
    /// `build` returns the refusal's reason as the bytes to write after
    /// `no Landlock domain holds <directory>: `.
    pub(super) fn build(
        directory: &[u8],
        tmpdir: Option<&OsStr>,
        home: Option<&OsStr>,
    ) -> Result<Self, Vec<u8>> {
        grounds(directory, tmpdir, home)?;
        let ruleset = ruleset().map_err(|error| system("landlock_create_ruleset", &error))?;
        rules(&ruleset, directory)?;
        let (reader, writer) = report_pipe().map_err(|error| system("pipe", &error))?;
        Ok(Self {
            ruleset,
            reader,
            writer,
            directory: directory.to_vec(),
        })
    }

    pub(super) fn held(&self) -> Held {
        Held {
            ruleset: self.ruleset.as_raw_fd(),
            report: self.writer.as_raw_fd(),
        }
    }

    /// `started` closes the ruleset and the runner's writer; the caller calls it once the child holds
    /// its own copies. The returned reader is nonblocking, so the caller reads it only once the child
    /// has exec'd or ended, when the pipe holds the whole report.
    pub(super) fn started(self) -> PipeReader {
        self.reader
    }

    #[cfg(test)]
    pub(super) fn descriptors(&self) -> [RawFd; 3] {
        [
            self.ruleset.as_raw_fd(),
            self.reader.as_raw_fd(),
            self.writer.as_raw_fd(),
        ]
    }
}

impl Held {
    /// `restrict` sets `no_new_privs` and enters the ruleset's domain. On a failure it writes the
    /// call's index and `errno` to the report pipe and returns the error. It calls `prctl`, `syscall`
    /// and `write` without allocating, so a child may call `restrict` between `fork` and `exec`.
    ///
    /// # Errors
    ///
    /// `restrict` returns the OS error of the first failed call.
    ///
    /// # Safety
    ///
    /// The [`Hold`] that made `self` is open in the calling process, so both numbers name its
    /// ruleset and its report pipe.
    pub(super) unsafe fn restrict(self) -> io::Result<()> {
        let zero: libc::c_ulong = 0;
        // SAFETY: `prctl` takes its option and four integer arguments by value. `syscall` passes the
        // ruleset's descriptor number, a zero flag and four zero words, the six words the variadic
        // call reads, all by value.
        let failed = unsafe {
            if libc::prctl(
                libc::PR_SET_NO_NEW_PRIVS,
                1 as libc::c_ulong,
                zero,
                zero,
                zero,
            ) != 0
            {
                Some(NO_NEW_PRIVS)
            } else if libc::syscall(
                libc::SYS_landlock_restrict_self,
                self.ruleset as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
            ) != 0
            {
                Some(RESTRICT)
            } else {
                None
            }
        };
        let Some(call) = failed else {
            return Ok(());
        };
        let error = io::Error::last_os_error();
        self.report(call, error.raw_os_error().unwrap_or(0));
        Err(error)
    }

    /// `report` writes the 8 bytes of `call` and `errno` in one `write`; a short or failed write
    /// leaves the reader a report of another length or none.
    fn report(self, call: u32, errno: i32) {
        let [a, b, c, d] = call.to_ne_bytes();
        let [e, f, g, h] = errno.to_ne_bytes();
        let bytes = [a, b, c, d, e, f, g, h];
        // SAFETY: `bytes` is readable for its 8 bytes during the call, and `report` is a descriptor
        // number passed by value.
        unsafe {
            libc::write(self.report, bytes.as_ptr().cast(), bytes.len());
        }
    }
}

/// `reported` reads the bytes `reader` holds and decodes them as a report. `WouldBlock` ends the
/// read, which holds the whole report once the child that writes it has exec'd or ended.
pub(super) fn reported(mut reader: PipeReader) -> io::Result<Reported> {
    let mut bytes = Vec::new();
    match reader.read_to_end(&mut bytes) {
        Err(error) if error.kind() != io::ErrorKind::WouldBlock => return Err(error),
        _ => {}
    }
    Ok(match <[u8; 8]>::try_from(bytes.as_slice()) {
        _ if bytes.is_empty() => Reported::Nothing,
        Ok([a, b, c, d, e, f, g, h]) => Reported::Call(
            u32::from_ne_bytes([a, b, c, d]),
            i32::from_ne_bytes([e, f, g, h]),
        ),
        Err(_) => Reported::Garbled(bytes.len()),
    })
}

fn say(line: &[u8]) {
    let _ = io::stderr().lock().write_all(line);
}

fn refusal(directory: &[u8], reason: &[u8]) -> Vec<u8> {
    joined(&[
        b"peak-rss: no Landlock domain holds ",
        directory,
        b": ",
        reason,
        b"\n",
    ])
}

/// `refused` returns `false` for an empty report. For any other report or a read that fails with an
/// error other than `WouldBlock` it writes the refusal of `directory` to standard error and returns
/// `true`.
fn refused(directory: &[u8], report: io::Result<Reported>) -> bool {
    let Some(reason) = reason(report) else {
        return false;
    };
    say(&refusal(directory, &reason));
    true
}

pub(super) fn reason(report: io::Result<Reported>) -> Option<Vec<u8>> {
    Some(match report {
        Ok(Reported::Nothing) => return None,
        Ok(Reported::Call(call, errno)) => match CALLS.get(call as usize) {
            Some(name) => system(name, &io::Error::from_raw_os_error(errno)),
            None => format!("the report names no call, {call}").into_bytes(),
        },
        Ok(Reported::Garbled(length)) => {
            format!("a report of {length} bytes names no call").into_bytes()
        }
        Err(error) => system("the report", &error),
    })
}

/// `hold` builds the hold of `directory` with this process's `TMPDIR` and `HOME`, or writes the
/// refusal to standard error and returns `None`.
pub(super) fn hold(directory: &[u8]) -> Option<Hold> {
    Hold::build(
        directory,
        env::var_os("TMPDIR").as_deref(),
        env::var_os("HOME").as_deref(),
    )
    .map_err(|reason| say(&refusal(directory, &reason)))
    .ok()
}

/// `start_refused` writes a refusal of the held directory to standard error where the report of a
/// start under `hold` is nonempty or its read fails, and returns whether it wrote one. The caller
/// calls it once the start has returned.
pub(super) fn start_refused(mut hold: Hold) -> bool {
    let directory = std::mem::take(&mut hold.directory);
    refused(&directory, reported(hold.started()))
}

fn token() -> io::Result<[u8; 16]> {
    let mut bytes = [0u8; 16];
    let mut filled = 0;
    while filled < bytes.len() {
        let left = &mut bytes[filled..];
        // SAFETY: `left` is writable for its length during the call.
        let got = unsafe { libc::getrandom(left.as_mut_ptr().cast(), left.len(), 0) };
        match usize::try_from(got) {
            Ok(got) => filled += got,
            Err(_) => {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error);
                }
            }
        }
    }
    Ok(bytes)
}

/// `probe_path` joins `PROBE_NAME` and 32 hexadecimal digits of the system's random source to
/// `directory`. The random source is the kernel's `getrandom`, a precondition of the probe: `token`
/// retries `getrandom` on `EINTR` and propagates any other error to the probe.
fn probe_path(directory: &[u8]) -> io::Result<Vec<u8>> {
    let name = joined(&[PROBE_NAME, python::hex(&token()?).as_bytes()]);
    Ok(paths::join(directory, &name))
}

/// `try_create` is the trying step of [`holds`]: it creates `path` exclusively, closes the file and
/// removes it. It returns [`Tried::Refused`] when `open` fails with `EACCES` or `EPERM`, and
/// [`Tried::Failed`] when `open` fails otherwise, when `close` fails, which leaves the file, or when
/// `unlink` fails. It calls `open`, `close` and `unlink`, each async-signal-safe, and allocates
/// nothing.
pub fn try_create(path: &CStr) -> Tried {
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC;
    // SAFETY: `path` is NUL-terminated and outlives the calls, and `close` takes `made`, the
    // descriptor `open` returned, once.
    unsafe {
        let made = libc::open(path.as_ptr(), flags, 0o777 as libc::c_uint);
        if made < 0 {
            return match io::Error::last_os_error().raw_os_error().unwrap_or(0) {
                libc::EACCES | libc::EPERM => Tried::Refused,
                errno => Tried::Failed(errno),
            };
        }
        if libc::close(made) != 0 || libc::unlink(path.as_ptr()) != 0 {
            return Tried::Failed(io::Error::last_os_error().raw_os_error().unwrap_or(0));
        }
    }
    Tried::Made
}

/// `tried` runs in the child of [`probe`]'s fork and ends it: 1 where the restriction or the trying
/// step fails, each reported on the pipe, else 0 for [`Tried::Refused`] and 3 for [`Tried::Made`].
fn tried(held: Held, path: &CStr, step: Step) -> ! {
    // SAFETY: the child is a copy of `probe`'s process, in which the hold that made `held` is open.
    if unsafe { held.restrict() }.is_ok() {
        match step(path) {
            // SAFETY: `_exit` ends the process at once and runs no handler of the parent's.
            Tried::Refused => unsafe { libc::_exit(0) },
            // SAFETY: as above.
            Tried::Made => unsafe { libc::_exit(3) },
            Tried::Failed(errno) => held.report(TRIED, errno),
        }
    }
    // SAFETY: as above.
    unsafe { libc::_exit(1) }
}

/// `ended` returns the status of `pid` once `waitpid` reports an exit or a death by signal, and
/// passes over any other status. Its polling delay starts at [`process::FIRST_PAUSE`] and doubles up
/// to [`process::POLL`]; each sleep takes the lesser of that delay and the time left to `bound`.
/// `ended` polls before checking the clock. If the poll returns `None` and at least `bound` has
/// elapsed since `forked`, `ended` returns what [`stopped`] returns for `pid`, a `SIGKILL` and a
/// second `bound`. An error carries the name of the call that failed.
fn ended(
    pid: libc::pid_t,
    forked: Instant,
    bound: Duration,
) -> Result<Option<i32>, (&'static str, io::Error)> {
    if let Some(status) = polled(pid, forked, bound)? {
        return Ok(Some(status));
    }
    stopped(
        pid,
        |pid| {
            // SAFETY: the unreaped child retains `pid`, so `kill` targets that child.
            if unsafe { libc::kill(pid, libc::SIGKILL) } == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        },
        bound,
    )
}

/// `polled` polls `pid` with `WNOHANG` and returns the status of an exit or a death by signal.
/// After a poll yields `None`, `polled` returns `None` if at least `bound` has elapsed since `from`.
fn polled(
    pid: libc::pid_t,
    from: Instant,
    bound: Duration,
) -> Result<Option<i32>, (&'static str, io::Error)> {
    let mut pause = process::FIRST_PAUSE;
    loop {
        if let Some(status) = waited(pid, libc::WNOHANG).map_err(|error| ("waitpid", error))? {
            return Ok(Some(status));
        }
        let left = bound.saturating_sub(from.elapsed());
        if left.is_zero() {
            return Ok(None);
        }
        paused(left.min(pause));
        pause = (pause * 2).min(process::POLL);
    }
}

/// `stopped` calls `kill` once with `pid`. Where the send succeeds, it waits for the child's end
/// with no bound and returns `Ok(None)` once the child is reaped. Where the send fails, the child
/// may still run, so `stopped` passes `grace` to [`polled`] and returns the send's error under
/// `kill`. Each poll checks the child before checking elapsed time, so even a poll after `grace`
/// can reap the child. A wait error takes precedence under `waitpid`.
pub(super) fn stopped(
    pid: libc::pid_t,
    kill: impl FnOnce(libc::pid_t) -> io::Result<()>,
    grace: Duration,
) -> Result<Option<i32>, (&'static str, io::Error)> {
    if let Err(error) = kill(pid) {
        polled(pid, Instant::now(), grace)?;
        return Err(("kill", error));
    }
    while waited(pid, 0)
        .map_err(|error| ("waitpid", error))?
        .is_none()
    {}
    Ok(None)
}

/// `waited` calls `waitpid` with `pid` and `flags`, retries on `EINTR`, and returns the status of
/// an exit or a death by signal, or `None` for a child that has not changed or has stopped.
pub(crate) fn waited(pid: libc::pid_t, flags: libc::c_int) -> io::Result<Option<i32>> {
    let mut status = 0;
    loop {
        // SAFETY: `status` is writable, and `pid` is this process's child, unreaped until a call
        // returns its end.
        match unsafe { libc::waitpid(pid, &raw mut status, flags) } {
            got if got == pid && ended_status(status) => return Ok(Some(status)),
            got if got >= 0 => return Ok(None),
            _ => {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error);
                }
            }
        }
    }
}

/// `paused` sleeps once for `length`; a signal ends the sleep early, and the caller's clock decides
/// whether to poll again.
fn paused(length: Duration) {
    let request = libc::timespec {
        tv_sec: length.as_secs() as libc::time_t,
        tv_nsec: length.subsec_nanos() as libc::c_long,
    };
    // SAFETY: `request` is a live `timespec` that the kernel reads, and `nanosleep` accepts a null
    // remainder pointer.
    unsafe { libc::nanosleep(&raw const request, std::ptr::null_mut()) };
}

pub(super) fn ended_status(status: i32) -> bool {
    libc::WIFEXITED(status) || libc::WIFSIGNALED(status)
}

fn failed(call: &str, error: &io::Error) -> u8 {
    say(&joined(&[b"peak-rss: ", &system(call, error), b"\n"]));
    1
}

fn answer(directory: &[u8], path: &[u8], bound: u64, ended: Option<i32>, report: PipeReader) -> u8 {
    let held = b"peak-rss: a process started with ";
    let Some(status) = ended else {
        let seconds = format!(" held did not end in {bound} seconds\n");
        say(&joined(&[held, directory, seconds.as_bytes()]));
        return 1;
    };
    match libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status)) {
        Some(0) => 0,
        Some(3) => {
            say(&joined(&[held, directory, b" held made a file in it\n"]));
            1
        }
        Some(1) => {
            match reported(report) {
                Ok(Reported::Call(TRIED, errno)) => {
                    let error = io::Error::from_raw_os_error(errno);
                    say(&joined(&[
                        b"peak-rss: ",
                        &at(&error, OsStr::from_bytes(path)),
                        b"\n",
                    ]));
                }
                other => {
                    refused(
                        directory,
                        other.map(|report| match report {
                            Reported::Nothing => Reported::Garbled(0),
                            report => report,
                        }),
                    );
                }
            }
            1
        }
        _ => 1,
    }
}

/// `probe` answers whether a process in the hold of `directory` is refused a new file there: it
/// builds the hold, forks, and the child restricts itself and runs `step` on a path of `directory`
/// named `peak-rss.holds.` and 32 hexadecimal digits. It returns 0 where the step answers
/// [`Tried::Refused`]. Otherwise it returns 1, with one line on standard error for a refusal of the
/// start, a file the step made, the step's error, and a child whose poll shows no exit when the
/// deadline expires `bound` seconds after the fork, which it kills and reaps; a child that ends by a
/// signal or with another code gives no line. Where the kernel refuses the `SIGKILL`, `probe` polls
/// the child with `bound` as the grace period, checking the child before checking elapsed time.
/// It returns 1 with the line `peak-rss: kill: <error>`, or `peak-rss: waitpid: <error>` where a
/// poll of that grace period fails. Where that grace period ends with the child running, `probe`
/// returns without reaping it.
///
/// # Safety
///
/// `step` runs in a child forked from a process that may hold other threads. It calls only
/// async-signal-safe functions, allocates nothing, takes no lock, runs no destructor and does not
/// panic. From the call to its return, the caller keeps SIGCHLD waitable and makes no other wait
/// that can reap the forked child, so the id `probe` signals stays that child's. A child that
/// `probe` returns without reaping stays the caller's to reap.
pub unsafe fn probe(directory: &OsStr, bound: u64, step: Step) -> u8 {
    let directory = directory.as_bytes();
    if let Err(reason) = process::refuse_ignored_sigchld() {
        say(format!("peak-rss: {reason}\n").as_bytes());
        return 1;
    }
    let path = match probe_path(directory) {
        Ok(path) => path,
        Err(error) => return failed("getrandom", &error),
    };
    let Some(hold) = hold(directory) else {
        return 1;
    };
    let Ok(named) = c_path(&path) else {
        say(&refusal(directory, b"the path holds a NUL byte"));
        return 1;
    };
    let held = hold.held();
    // SAFETY: the child of `fork` holds one thread, the caller's, and a copy of memory in which
    // another thread of this process may hold a lock of the allocator or of the C library. The
    // child runs `tried` alone, which calls `prctl`, `syscall`, `write` and `_exit` and the caller's
    // `step`, all async-signal-safe by this function's contract, on `held` and `named`, which stood
    // before the fork. It allocates nothing, takes no lock, runs no destructor and ends by `_exit`
    // without returning into the caller's code.
    let pid = unsafe { libc::fork() };
    if pid == 0 {
        tried(held, &named, step);
    }
    let forked = Instant::now();
    if pid < 0 {
        return failed("fork", &io::Error::last_os_error());
    }
    let report = hold.started();
    match ended(pid, forked, Duration::from_secs(bound)) {
        Ok(ended) => answer(directory, &path, bound, ended, report),
        Err((call, error)) => failed(call, &error),
    }
}

pub(super) fn holds(directory: &OsStr) -> u8 {
    // SAFETY: `try_create` calls `open`, `close` and `unlink`, each async-signal-safe, allocates
    // nothing and holds no call that panics. The caller of [`super::entry`] keeps SIGCHLD waitable
    // and this process the sole waiter of its children, as that function's doc requires.
    unsafe { probe(directory, PROBE_SECONDS, try_create) }
}
