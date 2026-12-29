//! The child's terminal wait supplies its exit status and peak resident memory together.

use std::ffi::{OsStr, OsString};
use std::os::unix::{
    ffi::OsStrExt,
    fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    process::{CommandExt, ExitStatusExt},
};
use std::{
    env,
    fs::{self, File, OpenOptions, Permissions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus},
};

use crate::{
    paths, plants::files::strerror, process, selector, temp_dir::make_temp_dir, text::Text,
};

use super::hold::{self, Held};

pub(super) const OWN: &str = "PEAK_RSS_OWN";
pub(super) const RUNNER: &str = "PEAK_RSS_RUNNER";
pub(super) const OUTCOMES: &str = "PEAK_RSS_OUTCOMES";
/// `<target>=<count>` gives the test program of `<target>` that many test threads.
pub(super) const THREADS: &str = "PEAK_RSS_THREADS";
const LOG: &str = "log";

struct Place {
    directory: PathBuf,
    path: PathBuf,
    file: File,
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_file(self.directory.join(LOG));
        let _ = fs::remove_dir(&self.directory);
    }
}

pub(super) fn scratch_parent(named: Option<OsString>) -> Result<PathBuf, String> {
    let named = named.filter(|directory| !directory.is_empty());
    let named = named.unwrap_or_else(|| "/tmp".into());
    fs::canonicalize(&named)
        .map_err(|e| format!("{}: {}", Text::from_os(&named).repr(), strerror(&e)))
}

fn place() -> Result<Place, String> {
    let base = scratch_parent(env::var_os("TMPDIR"))?;
    let directory = make_temp_dir("peak-rss-own-", &base).map_err(|e| e.to_string())?;
    let path = directory.join("own");
    let made = fs::set_permissions(&directory, Permissions::from_mode(0o700))
        .and_then(|()| {
            OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
        })
        .and_then(|file| {
            file.set_permissions(Permissions::from_mode(0o600))?;
            Ok(file)
        });
    match made {
        Ok(file) => Ok(Place {
            directory,
            path,
            file,
        }),
        Err(e) => {
            let _ = fs::remove_file(&path);
            let _ = fs::remove_dir(&directory);
            Err(strerror(&e).to_string())
        }
    }
}

pub(super) fn own_peak(text: &[u8]) -> Result<Option<u64>, ()> {
    let Some((b'\n', digits)) = text.split_last() else {
        return if text.is_empty() { Ok(None) } else { Err(()) };
    };
    let digits = str::from_utf8(digits).map_err(|_| ())?;
    super::check::kib(digits).map(Some).ok_or(())
}

fn left(place: &Place, tree: libc::c_long) -> Option<u64> {
    let mut text = Vec::new();
    let read = (&place.file).take(21).read_to_end(&mut text);
    let reason = match read.map(|_| own_peak(&text)) {
        Ok(Ok(Some(peak))) if u64::try_from(tree).is_ok_and(|tree| peak > tree) => {
            format!("holds {peak} KiB, above the wait's {tree} KiB")
        }
        Ok(Ok(peak)) => return peak,
        Ok(Err(())) => format!("holds {}", Text::from_os(OsStr::from_bytes(&text)).repr()),
        Err(e) => strerror(&e).to_string(),
    };
    let _ = writeln!(
        io::stderr().lock(),
        "peak-rss: no own peak read from {}: {reason}",
        Text::from_os(place.path.as_os_str()).repr()
    );
    None
}

/// `logged` returns false for a `name` outside the form `<target>-<hash>`, whose hash is lowercase
/// hexadecimal digits, and for a target that a `[[test]]` table of `manifest` gives `harness = false`.
/// It returns true for every other name.
pub(super) fn logged(name: &str, manifest: Option<&OsStr>) -> Result<bool, String> {
    let hex = |hash: &str| hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let Some((target, _)) = name
        .rsplit_once('-')
        .filter(|(_, hash)| !hash.is_empty() && hex(hash))
    else {
        return Ok(false);
    };
    let Some(manifest) = manifest else {
        return Ok(true);
    };
    let own = selector::harnesses_at(Path::new(manifest)).map_err(|e| e.to_string())?;
    Ok(!selector::runs_custom_harness(&own, &Text::from(target)))
}

fn threads<'a>(name: &str, setting: &'a OsStr) -> Option<&'a OsStr> {
    let (named, _) = name.rsplit_once('-')?;
    let count = setting.as_bytes().strip_prefix(named.as_bytes())?;
    count.strip_prefix(b"=").map(OsStr::from_bytes)
}

/// `publish` returns `AlreadyExists` if `directory` already contains `<name>.<process ID>.outcomes`.
pub(super) fn publish(log: &Path, directory: &OsStr, name: &str) -> io::Result<()> {
    let mut log = File::open(log)?;
    let record = format!("{name}.{}.outcomes", std::process::id());
    let record = Path::new(directory).join(record);
    let mut created = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&record)?;
    let copied = io::copy(&mut log, &mut created).and_then(|_| crate::fixtures::close(created));
    if copied.is_err() {
        let _ = fs::remove_file(&record);
    }
    copied
}

fn start(
    binary: &OsStr,
    args: &[OsString],
    held: Option<Held>,
    own: Option<&Path>,
    log: Option<(&Path, &str)>,
) -> io::Result<Child> {
    let mut command = Command::new(binary);
    crate::environ::give(command.env_clear(), &env::vars_os().collect::<Vec<_>>());
    // The record destination and hold request configure only the runner.
    if let Some((log, name)) = log {
        command.arg("--logfile").arg(log);
        let setting = env::var_os(THREADS).unwrap_or_default();
        if let Some(count) = threads(name, &setting) {
            command.arg("--test-threads").arg(count);
        }
    }
    command
        .args(args)
        .env_remove("PEAK_RSS_RECORD")
        .env_remove("PEAK_RSS_HOLD")
        .env_remove(OUTCOMES)
        .env_remove(THREADS);
    match own {
        Some(path) => command
            .env(OWN, path)
            .env(RUNNER, std::process::id().to_string()),
        None => command.env_remove(OWN).env_remove(RUNNER),
    };
    // SAFETY: libc::syscall receives the number and six c_long arguments. CLOSE_RANGE_CLOEXEC
    // keeps the error pipe open until exec. signal takes constant operands and is async-signal-safe.
    // Held::restrict calls prctl, syscall and write without allocating, and the hold that made
    // `held` stays open in `run` until the start returns.
    unsafe {
        command.pre_exec(move || {
            if libc::syscall(
                libc::SYS_close_range,
                3 as libc::c_long,
                u32::MAX as libc::c_long,
                libc::CLOSE_RANGE_CLOEXEC as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
            ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            if libc::signal(libc::SIGPIPE, libc::SIG_DFL) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            process::file_size_signal_default()?;
            held.map_or(Ok(()), |held| held.restrict())
        });
    }
    process::exec_last(&mut command, process::Environment::Cleared)?;
    command.spawn()
}

fn leave_group() -> io::Result<()> {
    // SAFETY: `getsid(0)` queries the caller's session. `setpgid(0, 0)` sets the caller's group ID to its PID.
    unsafe {
        // Linux requires a session leader to keep its process group.
        let session = libc::getsid(0);
        if session < 0 || (session != libc::getpid() && libc::setpgid(0, 0) < 0) {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub(super) fn terminal(status: i32, peak: libc::c_long) -> io::Result<(i32, libc::c_long)> {
    if !hold::ended_status(status) {
        return Err(io::Error::other(format!("nonterminal status {status}")));
    }
    if peak < 0 {
        return Err(io::Error::other("missing peak resident memory"));
    }
    Ok((process::exit_code(ExitStatus::from_raw(status)), peak))
}

pub(super) fn waited(pid: libc::pid_t) -> io::Result<(i32, libc::c_long)> {
    // SAFETY: zero initializes the integer counters and timeval fields of rusage.
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    usage.ru_maxrss = -1;
    let mut status = 0;
    // SAFETY: the status and usage buffers remain writable throughout wait4.
    if unsafe { libc::wait4(pid, &raw mut status, 0, &raw mut usage) } != pid {
        return Err(io::Error::last_os_error());
    }
    terminal(status, usage.ru_maxrss)
}

pub(super) fn collected<T>(
    moved: io::Result<()>,
    mut wait: impl FnMut() -> io::Result<T>,
) -> Result<T, String> {
    let result = loop {
        match wait() {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            result => break result,
        }
    };
    moved.map_err(|e| format!("process group: {}", strerror(&e)))?;
    result.map_err(|e| format!("wait4: {}", strerror(&e)))
}

const NULL_DEVICE: u64 = libc::makedev(1, 3);

pub(super) fn open_record(record: &OsStr) -> io::Result<std::fs::File> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(record)?;
    let status = file.metadata()?;
    let null = status.file_type().is_char_device() && status.rdev() == NULL_DEVICE;
    if status.is_file() || null {
        Ok(file)
    } else {
        Err(io::Error::other("not a regular file"))
    }
}

/// A positive short write leaves the row prefix in the record without its final line feed.
/// The caller reports the append error and propagates the child's end.
pub(super) fn append<W: Write>(
    mut file: W,
    close: impl FnOnce(W) -> io::Result<()>,
    name: &[u8],
    (end, peak): (i32, libc::c_long),
    own: Option<u64>,
) -> io::Result<()> {
    let label = if end < 0 { "signal" } else { "exit" };
    let own = own.map_or_else(String::new, |own| format!("\t{own}"));
    let suffix = format!("\t{label} {}\t{peak}{own}\n", end.abs());
    let row = [name, suffix.as_bytes()].concat();
    // Retrying a short write could put another process's row between the prefix and its suffix.
    let written = loop {
        match file.write(&row) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Ok(n) if n != row.len() => {
                break Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "short record write",
                ));
            }
            result => break result.map(|_| ()),
        }
    };
    written.and(close(file))
}

/// `recorded` appends the row of `name` to the opened record and returns the append's result. For a
/// `name` outside UTF-8 it closes the opened record with `close` and returns the refusal where that
/// close succeeds. `recorded` returns open and close errors as `Ok(Err(e))`; where both the write
/// and the close fail, the write error takes precedence.
pub(super) fn recorded<W: Write>(
    opened: io::Result<W>,
    close: impl FnOnce(W) -> io::Result<()>,
    name: &[u8],
    ended: (i32, libc::c_long),
    own: Option<u64>,
) -> Result<io::Result<()>, String> {
    let file = match opened {
        Ok(file) => file,
        Err(e) => return Ok(Err(e)),
    };
    if str::from_utf8(name).is_err() {
        return match close(file) {
            Ok(()) => Err("binary basename is not UTF-8".into()),
            Err(e) => Ok(Err(e)),
        };
    }
    Ok(append(file, close, name, ended, own))
}

fn finish(end: i32) -> io::Result<u8> {
    if end >= 0 {
        return Ok(end as u8);
    }
    let sig = -end;
    // SAFETY: `sig` comes from the child's wait status. The target of the signal is this process.
    unsafe {
        // Only signals with a mutable disposition need a reset before delivery.
        if !matches!(sig, libc::SIGKILL | libc::SIGSTOP)
            && libc::signal(sig, libc::SIG_DFL) == libc::SIG_ERR
        {
            return Err(io::Error::last_os_error());
        }
        if libc::kill(libc::getpid(), sig) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok((128 + sig) as u8)
}

pub(super) fn run(binary: &OsStr, args: &[OsString]) -> Result<u8, String> {
    let record = env::var_os("PEAK_RSS_RECORD");
    let directory = env::var_os("PEAK_RSS_HOLD").filter(|directory| !directory.is_empty());
    let name = paths::parts_os(binary.as_bytes())
        .1
        .last()
        .copied()
        .unwrap_or_default();
    if name.iter().any(|b| matches!(b, b'\t' | b'\n')) {
        return Err(format!(
            "{}: binary name contains a record separator",
            Text::from_os(binary).repr()
        ));
    }
    process::refuse_ignored_sigchld()?;
    let hold = match &directory {
        Some(directory) => match hold::hold(directory.as_bytes()) {
            Some(hold) => Some(hold),
            None => return Ok(1),
        },
        None => None,
    };
    let place = place().map_err(|e| {
        let _ = writeln!(
            io::stderr().lock(),
            "peak-rss: no file for the binary's own peak: {e}"
        );
    });
    let own = place.as_ref().ok().map(|place| place.path.as_path());
    let outcomes = env::var_os(OUTCOMES).filter(|directory| !directory.is_empty());
    let manifest = env::var_os("CARGO_MANIFEST_PATH");
    let log = match (&outcomes, &place, str::from_utf8(name)) {
        (Some(_), Ok(place), Ok(name)) if logged(name, manifest.as_deref())? => {
            Some((place.directory.join(LOG), name))
        }
        _ => None,
    };
    let held = hold.as_ref().map(hold::Hold::held);
    let started = start(
        binary,
        args,
        held,
        own,
        log.as_ref().map(|(log, name)| (log.as_path(), *name)),
    );
    let refused = hold.is_some_and(hold::start_refused);
    let child = match started {
        Err(_) if refused => return Ok(1),
        started => {
            started.map_err(|e| format!("{}: {}", Text::from_os(binary).repr(), strerror(&e)))?
        }
    };
    // The binary inherits the original group. The runner owns its wait even if the move fails.
    let pid = libc::pid_t::try_from(child.id()).expect("a child PID fits pid_t");
    drop(child);
    let ended = collected(leave_group(), || waited(pid))?;
    if refused {
        return Ok(1);
    }
    if let (Some(directory), Some((log, name))) = (&outcomes, &log)
        && let Err(e) = publish(log, directory, name)
    {
        let _ = writeln!(
            io::stderr().lock(),
            "peak-rss: no outcome record of {name} in {OUTCOMES}={}: {}",
            Text::from_os(directory).repr(),
            strerror(&e)
        );
    }
    let own = place
        .ok()
        .and_then(|place| left(&place, ended.1))
        .filter(|_| ended.0 >= 0);
    // If opening the record fails, the runner skips the UTF-8 check of `name`, reports the
    // recording error, and preserves the child's exit status.
    let opened = open_record(record.as_deref().unwrap_or_default());
    let appended = recorded(opened, crate::fixtures::close, name, ended, own)?;
    if let Err(e) = appended {
        let label = record
            .as_deref()
            .map_or_else(|| "None".into(), |s| Text::from_os(s).repr());
        let _ = writeln!(
            io::stderr().lock(),
            "peak-rss: recording to PEAK_RSS_RECORD={label} failed: {}",
            strerror(&e)
        );
    }
    finish(ended.0).map_err(|e| format!("child signal: {}", strerror(&e)))
}
