use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use crate::process::{Held, answered};
use crate::restart::{fork_handlers_registered, rerun, started_again, watcher_answered};

pub(crate) const STARTED: &str = "KESTRIKE_CHAOS_HARNESS_ALONE";

/// [`alone`] uses this panic message when the process that claims the start gets `false` from
/// `watcher_answered()`.
pub(crate) const UNWATCHED: &str = "no watcher answered at the start of the process that runs the \
                                    case alone, so no process ends the commands the case leaves";

/// [`alone`] uses this panic message when the process that claims the start gets `false` from
/// `fork_handlers_registered()`.
pub(crate) const UNHANDLED: &str = "the fork handlers did not register at the start of the process \
                                    that runs the case alone, so a command the case forks reaches \
                                    no watcher";

/// `built` uses the digest from the case's judge table as a stand-in for a source-derived digest.
pub(crate) fn built(_top: &Path, judge: &super::Judge<'_>) -> Result<String, crate::json::Text> {
    Ok(judge.digest.to_owned())
}

/// `absent` returns false for an unreaped zombie because the kernel retains its `/proc` entry.
pub(crate) fn absent(pid: &str) -> bool {
    match fs::read(Path::new("/proc").join(pid.trim()).join("stat")) {
        Ok(_) => false,
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => true,
        Err(error) => panic!("the record of process {pid}: {error}"),
    }
}

/// Whether the process at `pid` ended: it is absent, or a zombie that its parent has yet to reap.
pub(crate) fn gone(pid: &str) -> bool {
    let stat = fs::read(Path::new("/proc").join(pid.trim()).join("stat"));
    let zombie = |stat: Vec<u8>| {
        let state = stat.windows(2).rposition(|pair| pair == b") ");
        state.is_some_and(|at| stat.get(at + 2) == Some(&b'Z'))
    };
    absent(pid) || stat.is_ok_and(zombie)
}

/// `wait_gone` checks `gone(pid)` once more after polling stops, so it can report an exit after the
/// 30 s cutoff.
pub(crate) fn wait_gone(pid: &str) -> bool {
    let cutoff = Instant::now() + Duration::from_secs(30);
    while !gone(pid) && Instant::now() < cutoff {
        std::thread::sleep(Duration::from_millis(20));
    }
    gone(pid)
}

pub(crate) fn childless() -> bool {
    let any = answered(libc::P_ALL, 0, libc::WNOHANG | libc::__WNOTHREAD);
    matches!(any, Ok(Held::Gone))
}

pub(crate) fn uptime(text: &str) -> Option<Duration> {
    let (whole, cents) = text.split_once('.')?;
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if !digits(whole) || !digits(cents) || cents.len() != 2 {
        return None;
    }
    let cents: u32 = cents.parse().ok()?;
    Some(Duration::new(whole.parse().ok()?, cents * 10_000_000))
}

pub(crate) fn up() -> Duration {
    let read = fs::read_to_string("/proc/uptime").expect("the kernel's uptime");
    let first = read.split(' ').next().and_then(uptime);
    first.unwrap_or_else(|| panic!("/proc/uptime holds {read:?}"))
}

pub(crate) fn occupied(directory: &Path) -> bool {
    occupied_in(Path::new("/proc"), directory)
}

/// `occupied_in` returns whether a numbered entry of `table` holds a `cwd` link to `directory`.
/// It follows a link only where the link's text is the canonical path of `directory`, and
/// counts the link where it leads to the device and inode of `directory`. `occupied_in` skips
/// the entry when `read_link` returns `NotFound`, `ESRCH`, `PermissionDenied`, or
/// `ENAMETOOLONG`.
///
/// # Panics
///
/// `occupied_in` panics if metadata lookup or canonicalization fails for `directory`, if opening
/// `table` fails, or if iteration yields an entry error. It panics on every other `read_link`
/// error, and on a metadata error other than `NotFound` and `ESRCH` for a followed link.
pub(crate) fn occupied_in(table: &Path, directory: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let place = |path: &Path| fs::metadata(path).map(|found| (found.dev(), found.ino()));
    let here = place(directory).expect("the directory");
    let named = fs::canonicalize(directory).expect("the directory's path");
    let ended = |error: &io::Error| {
        error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
    };
    let within = |id: u32| {
        let link = table.join(id.to_string()).join("cwd");
        match fs::read_link(&link) {
            Ok(text) if text == named => {}
            Ok(_) => return false,
            Err(error) if ended(&error) => return false,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return false,
            Err(error) if error.raw_os_error() == Some(libc::ENAMETOOLONG) => return false,
            Err(error) => panic!("the working directory of process {id}: {error}"),
        }
        match place(&link) {
            Ok(there) => there == here,
            Err(error) if ended(&error) => false,
            Err(error) => panic!("the working directory of process {id}: {error}"),
        }
    };
    let listed = fs::read_dir(table).expect("the process table");
    let mut ids = listed.filter_map(|entry| {
        let name = entry.expect("the process table").file_name();
        name.to_str()?.parse::<u32>().ok()
    });
    ids.any(within)
}

/// `vacated` checks `occupied(directory)` once more after polling stops, so it can report a
/// directory that emptied after the 30 s cutoff.
pub(crate) fn vacated(directory: &Path) -> bool {
    let cutoff = Instant::now() + Duration::from_secs(30);
    while occupied(directory) && Instant::now() < cutoff {
        std::thread::sleep(Duration::from_millis(20));
    }
    !occupied(directory)
}

/// `alone` returns true in the process that runs the case `name` of `module` alone, and starts that
/// process otherwise. A case runs its body in a process to prevent a concurrent fork
/// from inheriting a descriptor the body holds: a writable descriptor for an executable the body
/// then starts, or a descriptor that holds a file lock the body then takes again.
///
/// # Panics
///
/// In the process that claims the start, `alone` panics with [`UNWATCHED`] when
/// `watcher_answered()` returns `false`.
pub(crate) fn alone(module: &str, name: &str) -> bool {
    if started_again(STARTED).is_some() {
        assert!(watcher_answered(), "{UNWATCHED}");
        assert!(fork_handlers_registered(), "{UNHANDLED}");
        return true;
    }
    let launcher = Command::new(std::env::current_exe().expect("the test executable"));
    rerun(launcher, module, name, STARTED);
    false
}

/// A `Tracer` owns a thread of this process that traces one process.
pub(crate) struct Tracer {
    release: std::sync::mpsc::Sender<()>,
    thread: std::thread::JoinHandle<String>,
}

impl Tracer {
    /// `attach` starts a thread that reads the process id a stand-in writes as one line into
    /// `file`, polls `/proc/<id>/stat` until it names the program `sleep` in the state `S`, then
    /// attaches to the process with `PTRACE_ATTACH`, which stops it by SIGSTOP, and traces it
    /// until [`Tracer::release`]. A wait of any thread of this process on that id then reports
    /// the stop. `sleep` is the program the stand-in ends in, and it sleeps once its `execve` is
    /// done: an attach ahead of that would queue the SIGTRAP of an `execve` under a tracer
    /// beside the SIGSTOP.
    ///
    /// # Panics
    ///
    /// The thread panics where the id or the sleeping program has not come within 30 seconds and
    /// where the attach fails.
    pub(crate) fn attach(file: std::path::PathBuf) -> Self {
        let (release, held) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            let cutoff = Instant::now() + Duration::from_secs(30);
            let id = loop {
                match fs::read_to_string(&file) {
                    Ok(line) if line.ends_with('\n') => break line.trim().to_owned(),
                    _ if Instant::now() >= cutoff => panic!("the stand-in wrote no id"),
                    _ => std::thread::sleep(Duration::from_millis(5)),
                }
            };
            let record = Path::new("/proc").join(&id).join("stat");
            let sleeps = |stat: String| stat.contains(" (sleep) S ");
            while !fs::read_to_string(&record).is_ok_and(sleeps) {
                assert!(Instant::now() < cutoff, "the stand-in started no sleep");
                std::thread::sleep(Duration::from_millis(5));
            }
            let pid: libc::pid_t = id.parse().expect("a process id");
            // SAFETY: `PTRACE_ATTACH` takes the process id and reads no memory of the caller.
            let attached = unsafe {
                let unused = std::ptr::null_mut::<libc::c_void>();
                libc::ptrace(libc::PTRACE_ATTACH, pid, unused, unused)
            };
            assert_eq!(attached, 0, "{}", io::Error::last_os_error());
            let _ = held.recv();
            id
        });
        Self { release, thread }
    }

    /// `release` ends the tracing thread and returns the process id it traced.
    pub(crate) fn release(self) -> String {
        drop(self.release);
        self.thread.join().expect("the tracer attached")
    }
}
