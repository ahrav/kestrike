//! A hold puts a started process in a Landlock domain (landlock(7)) that the process and all its
//! descendants inherit. The domain handles the rights of [`CHANGES`] and grants them below each entry
//! beside the held directory and beside each directory above it, as those entries stood when the hold
//! was built. The kernel denies a held process those rights under the held directory, on the names
//! along its path and for a new entry directly in a directory above it; reads keep the user's
//! permissions. The kernel checks a write or a truncation at the open, so a descriptor opened before
//! the domain keeps its access, the standard streams among them. The held process keeps its user, its
//! groups and its mounts, and starts with `no_new_privs` set.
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
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::ffi::{OsStrExt, OsStringExt},
    },
    path::Path,
    thread,
    time::{Duration, Instant},
};

use crate::{paths, plants::files::strerror, process, text::Text};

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
/// The calls a held child reports, by index.
const CALLS: [&str; 2] = ["prctl(PR_SET_NO_NEW_PRIVS)", "landlock_restrict_self"];
/// The report index of a trying step's error.
const TRIED: u32 = 2;
const PROBE_NAME: &[u8] = b"peak-rss.holds.";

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
}

/// Descriptor numbers of a [`Hold`], copied into the closure that runs in the forked child.
#[derive(Clone, Copy)]
pub(super) struct Held {
    ruleset: RawFd,
    report: RawFd,
}

enum Reported {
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

fn parents(path: &[u8]) -> Vec<Vec<u8>> {
    let (root, names) = paths::parts_os(path);
    (0..names.len())
        .rev()
        .map(|kept| match joined(&[root, &names[..kept].join(&b'/')]) {
            empty if empty.is_empty() => b".".to_vec(),
            parent => parent,
        })
        .collect()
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
    let resolved = real(directory)?;
    if resolved != directory {
        return Err(joined(&[
            b"the path is not the directory's physical path, ",
            &resolved,
        ]));
    }
    let temporary = real(set(temporary).map_or(b"/tmp", OsStr::as_bytes))?;
    let above = parents(directory);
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
    if above.contains(&temporary) {
        return Err(place(b"temporary", &temporary, b"above"));
    }
    let within = |path: &[u8]| path == directory || parents(path).iter().any(|p| p == directory);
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

fn add_rule(ruleset: &OwnedFd, file: &OwnedFd, allowed: u64) -> io::Result<()> {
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

fn opened(directory: Option<&OwnedFd>, path: &CStr, flags: libc::c_int) -> io::Result<OwnedFd> {
    let base = directory.map_or(libc::AT_FDCWD, AsRawFd::as_raw_fd);
    // SAFETY: `path` is a NUL-terminated string that outlives the call and `base` is open or
    // `AT_FDCWD`. A nonnegative result is a new descriptor that this function alone owns.
    unsafe {
        let made = libc::openat(
            base,
            path.as_ptr(),
            flags | libc::O_CLOEXEC,
            0 as libc::c_uint,
        );
        if made < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedFd::from_raw_fd(made))
    }
}

fn is_directory(file: &OwnedFd) -> io::Result<bool> {
    // SAFETY: zero is a valid bit pattern of every field of `stat`.
    let mut status: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: the descriptor is open and `status` is writable for the call's length.
    if unsafe { libc::fstat(file.as_raw_fd(), &raw mut status) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(status.st_mode & libc::S_IFMT == libc::S_IFDIR)
}

fn nonblocking(reader: &PipeReader) -> io::Result<()> {
    let fd = reader.as_raw_fd();
    // SAFETY: `fd` is open while `reader` lives, and `fcntl` takes integer arguments by value.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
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
    let mut below = directory.to_vec();
    for above in parents(directory) {
        let name = paths::parts_os(&below).1.last().map(|name| name.to_vec());
        let shown = OsStr::from_bytes(&above);
        let names = listed(shown).map_err(|error| at(&error, shown))?;
        let parent = opened(None, &c_path(&above)?, libc::O_PATH | libc::O_DIRECTORY)
            .map_err(|error| at(&error, shown))?;
        for entry in names {
            if name.as_deref() == Some(entry.as_bytes()) {
                continue;
            }
            let file = match opened(
                Some(&parent),
                &c_path(entry.as_bytes())?,
                libc::O_PATH | libc::O_NOFOLLOW,
            ) {
                Err(error) if error.raw_os_error() == Some(libc::ENOENT) => continue,
                opened => opened.map_err(|error| at(&error, &entry))?,
            };
            let allowed = if is_directory(&file).map_err(|error| strerror(&error).into_bytes())? {
                CHANGES
            } else {
                FILE_CHANGES
            };
            add_rule(ruleset, &file, allowed)
                .map_err(|error| system("landlock_add_rule", &error))?;
        }
        below = above;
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
        let (reader, writer) = io::pipe().map_err(|error| system("pipe", &error))?;
        nonblocking(&reader).map_err(|error| system("fcntl", &error))?;
        Ok(Self {
            ruleset,
            reader,
            writer,
        })
    }

    pub(super) fn held(&self) -> Held {
        Held {
            ruleset: self.ruleset.as_raw_fd(),
            report: self.writer.as_raw_fd(),
        }
    }

    /// `started` closes the ruleset and the runner's writer; the caller calls it once the child holds
    /// its own copies, and the returned reader meets its end when the child's copy closes.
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
    pub(super) fn restrict(self) -> io::Result<()> {
        let zero: libc::c_ulong = 0;
        // SAFETY: `prctl` takes its option and four integer arguments by value. `syscall` passes the
        // ruleset's descriptor number and a zero flag, both by value.
        let failed = unsafe {
            if libc::prctl(
                libc::PR_SET_NO_NEW_PRIVS,
                1 as libc::c_ulong,
                zero,
                zero,
                zero,
            ) != 0
            {
                Some(0)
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
                Some(1)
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

fn reported(mut reader: PipeReader) -> io::Result<Reported> {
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

/// `refused` returns `false` for an empty report. For any other report or a failed read it writes
/// the refusal of `directory` to standard error and returns `true`.
fn refused(reader: PipeReader, directory: &[u8]) -> bool {
    let Some(reason) = reason(reported(reader)) else {
        return false;
    };
    say(&refusal(directory, &reason));
    true
}

fn reason(report: io::Result<Reported>) -> Option<Vec<u8>> {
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

/// `start_refused` writes a refusal of `directory` to standard error where the report of a start
/// under `hold` is nonempty or its read fails, and returns whether it wrote one. The caller calls it
/// once the start has returned.
pub(super) fn start_refused(hold: Hold, directory: &[u8]) -> bool {
    refused(hold.started(), directory)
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
/// `directory`.
fn probe_path(directory: &[u8]) -> io::Result<Vec<u8>> {
    let digits: String = token()?.iter().map(|byte| format!("{byte:02x}")).collect();
    let name = joined(&[PROBE_NAME, digits.as_bytes()]);
    Ok(match directory {
        [] => name,
        [.., b'/'] => joined(&[directory, &name]),
        _ => joined(&[directory, b"/", &name]),
    })
}

/// `try_create` is the trying step of [`holds`]: it creates `path` exclusively and removes the file
/// it made. It returns [`Tried::Refused`] when `open` fails with `EACCES` or `EPERM`, and
/// [`Tried::Failed`] when `open` fails otherwise or `unlink` fails. It calls `open` and `unlink`,
/// both async-signal-safe, and allocates nothing.
pub fn try_create(path: &CStr) -> Tried {
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC;
    // SAFETY: `path` is NUL-terminated and outlives both calls.
    unsafe {
        let made = libc::open(path.as_ptr(), flags, 0o777 as libc::c_uint);
        if made < 0 {
            return match io::Error::last_os_error().raw_os_error().unwrap_or(0) {
                libc::EACCES | libc::EPERM => Tried::Refused,
                errno => Tried::Failed(errno),
            };
        }
        libc::close(made);
        if libc::unlink(path.as_ptr()) != 0 {
            return Tried::Failed(io::Error::last_os_error().raw_os_error().unwrap_or(0));
        }
    }
    Tried::Made
}

/// `tried` runs in the child of [`probe`]'s fork and ends it: 1 where the restriction or the trying
/// step fails, each reported on the pipe, else 0 for [`Tried::Refused`] and 3 for [`Tried::Made`].
fn tried(held: Held, path: &CStr, step: Step) -> ! {
    if held.restrict().is_ok() {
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

/// `ended` returns the status of `pid` as `waitpid` gives it, polling with each sleep capped at
/// [`process::POLL`] and checking for the child's exit before reading the clock. Where `waitpid`
/// returns 0 and `bound` has elapsed since `forked`, it sends one `SIGKILL`, waits for the child with
/// no bound and returns `None`.
fn ended(pid: libc::pid_t, forked: Instant, bound: Duration) -> io::Result<Option<i32>> {
    let mut status = 0;
    loop {
        // SAFETY: `status` is writable, and `pid` is this process's child, unreaped until this call
        // returns it.
        match unsafe { libc::waitpid(pid, &raw mut status, libc::WNOHANG) } {
            0 => {}
            got if got == pid && ended_status(status) => return Ok(Some(status)),
            got if got == pid => {}
            _ => {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
        }
        let left = bound.saturating_sub(forked.elapsed());
        if left.is_zero() {
            break;
        }
        thread::sleep(left.min(process::POLL));
    }
    // SAFETY: the unreaped child retains `pid`, so `kill` targets that child.
    if unsafe { libc::kill(pid, libc::SIGKILL) } != 0 {
        return Err(io::Error::last_os_error());
    }
    loop {
        // SAFETY: as for the poll above, without `WNOHANG`.
        if unsafe { libc::waitpid(pid, &raw mut status, 0) } == pid {
            if ended_status(status) {
                return Ok(None);
            }
            continue;
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

fn ended_status(status: i32) -> bool {
    libc::WIFEXITED(status) || libc::WIFSIGNALED(status)
}

fn answer(
    directory: &[u8],
    path: &[u8],
    bound: Duration,
    ended: Option<i32>,
    report: PipeReader,
) -> u8 {
    let held = b"peak-rss: a process started with ";
    let Some(status) = ended else {
        let seconds = format!(" held did not end in {} seconds\n", bound.as_secs());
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
                    if let Some(reason) = reason(other) {
                        say(&refusal(directory, &reason));
                    }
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
/// start, a file the step made, the step's error, and a child that has not ended `bound` after the
/// fork, which it kills and reaps; a child that ends by a signal or with another code gives no line.
///
/// # Safety
///
/// `step` runs in a child forked from a process that may hold other threads. It calls only
/// async-signal-safe functions, allocates nothing, takes no lock, runs no destructor and does not
/// panic. From the call to its return, the caller keeps SIGCHLD waitable and makes no other wait
/// that can reap the forked child, so the id `probe` signals stays that child's.
pub unsafe fn probe(directory: &OsStr, bound: Duration, step: Step) -> u8 {
    let directory = directory.as_bytes();
    if let Err(reason) = process::refuse_ignored_sigchld() {
        say(format!("peak-rss: {reason}\n").as_bytes());
        return 1;
    }
    let path = match probe_path(directory) {
        Ok(path) => path,
        Err(error) => {
            say(&joined(&[
                b"peak-rss: ",
                &system("getrandom", &error),
                b"\n",
            ]));
            return 1;
        }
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
        let error = io::Error::last_os_error();
        say(&joined(&[b"peak-rss: ", &system("fork", &error), b"\n"]));
        return 1;
    }
    let report = hold.started();
    match ended(pid, forked, bound) {
        Ok(ended) => answer(directory, &path, bound, ended, report),
        Err(error) => {
            say(&joined(&[b"peak-rss: ", &system("waitpid", &error), b"\n"]));
            1
        }
    }
}

pub(super) fn holds(directory: &OsStr) -> u8 {
    // SAFETY: `try_create` calls `open` and `unlink`, both async-signal-safe, and allocates nothing.
    unsafe { probe(directory, Duration::from_secs(PROBE_SECONDS), try_create) }
}
