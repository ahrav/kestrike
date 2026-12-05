//! [`check`] validates the kernel, the initrd and `--qemu` by their paths' status and `access(2)`.
//! The version's capture uses a signal record of its own, so the run's later steps handle a signal that
//! arrives during the capture.

use std::ffi::CString;
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::inputs::{Accel, Args, BOUNDS};
use super::outcome::{Ended, RunFault, Stop};
use crate::json::Integer;
use crate::process::{self, Interrupt, Interrupted};
use crate::python;
use crate::text::{self, text};

/// The version's capture ends its child by SIGKILL once this long has passed on the monotonic clock.
pub const VERSION_LIMIT: Duration = Duration::from_secs(10);

const KVM: &str = "/dev/kvm";

#[derive(Debug)]
pub struct Checked {
    pub(super) version: String,
    pub(super) backing_bytes: u64,
}

impl Checked {
    /// The first line of the stripped standard output of `<qemu> --version`, or the empty text.
    /// QEMU prints its copyright on the later lines.
    pub fn version(&self) -> &str {
        &self.version
    }
}

/// `check` tests the bounded values in [`BOUNDS`] order and rejects a value outside its inclusive
/// range or a handshake deadline above the run deadline. It then checks the kernel before the initrd;
/// each must be a regular file the real user can read. `--qemu` must name a regular file the real user
/// can execute. `kvm` requires read and write access to `/dev/kvm`. `check` rejects a SIGCHLD
/// disposition that ignores the signal or enables automatic child reaping. It also rejects a
/// `<qemu> --version` that does not start, exits other than 0 or runs past [`VERSION_LIMIT`]. When
/// `--qemu` contains no slash, `posix_spawnp` searches `PATH`, passes over a candidate whose start
/// fails with `EACCES`, `ENOENT`, `ESTALE` or `ENOTDIR`, and stops at the first candidate whose start
/// fails with another error, such as `ENOEXEC` or the `ELOOP` of a link loop.
///
/// From the disposition check to the reap of the version's child, SIGCHLD keeps its disposition and
/// `check` is the child's sole waiter: the capture and its cleanup poll and signal the child by its
/// id.
///
/// # Errors
///
/// A [`Stop`] with the refusal's sentence, or [`RunFault::VersionText`] for a version capture whose
/// standard output or standard error contains invalid UTF-8.
pub fn check(args: &Args) -> Result<Checked, Ended> {
    for ((name, low, high), value) in BOUNDS.into_iter().zip(args.bounded()) {
        if *value < Integer::from(u64::from(low)) || *value > Integer::from(u64::from(high)) {
            let flag = name.replace('_', "-");
            return Err(
                Stop::rejected(format!("--{flag} {value} is outside {low}..{high}")).into(),
            );
        }
    }
    if args.handshake_seconds > args.deadline_seconds {
        return Err(Stop::rejected("the handshake deadline exceeds the run deadline").into());
    }
    readable("--kernel", &args.kernel)?;
    readable("--initrd", &args.initrd)?;
    let program = fs::metadata(&args.qemu).is_ok_and(|status| status.is_file());
    if !program || !access(&args.qemu, libc::X_OK) {
        return Err(
            Stop::rejected(text!("--qemu ", args.qemu, " is not an executable file")).into(),
        );
    }
    if args.accel == Accel::Kvm && !access(Path::new(KVM), libc::R_OK | libc::W_OK) {
        return Err(Stop::rejected("--accel kvm needs read and write access to /dev/kvm").into());
    }
    process::refuse_ignored_sigchld().map_err(Stop::rejected)?;
    let version = version(&args.qemu)?;
    let backing_mib: u64 = args
        .backing_mib
        .to_string()
        .parse()
        .expect("a backing within its bound fits a u64");
    Ok(Checked {
        version,
        backing_bytes: backing_mib << 20,
    })
}

/// `readable` admits `path` where its status names a regular file and `access(2)` gives the real user
/// read access.
fn readable(flag: &str, path: &Path) -> Result<(), Stop> {
    if fs::metadata(path).is_ok_and(|status| status.is_file()) && access(path, libc::R_OK) {
        return Ok(());
    }
    Err(Stop::rejected(text!(
        flag,
        " ",
        path,
        " is not a readable file"
    )))
}

/// `access(2)` answers for the real user and group and follows a link; a path that holds a NUL byte
/// makes `access` return `false`.
pub(super) fn access(path: &Path, mode: libc::c_int) -> bool {
    let Ok(named) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `named` is a NUL-terminated string that outlives the call, and `access` only reads it.
    unsafe { libc::access(named.as_ptr(), mode) == 0 }
}

fn version(qemu: &Path) -> Result<String, Ended> {
    let failed = |what: String| Stop::rejected(text!("--qemu ", qemu, " --version failed: ", what));
    let mut child = Command::new(qemu)
        .arg("--version")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| failed(format!("it did not start: {error}")))?;
    let unrecorded = Interrupt::new();
    let output = match process::captured_from(&mut child, VERSION_LIMIT, &unrecorded) {
        Ok(Ok(captured)) => {
            if let Err(error) = settled(child) {
                return Err(failed(format!("it stopped, and its end failed: {error}")).into());
            }
            let Some(output) = captured else {
                let limit = VERSION_LIMIT.as_secs();
                return Err(failed(format!("it ran past {limit} seconds")).into());
            };
            output
        }
        Ok(Err(error)) => return Err(failed(capture_failed(child, &error)).into()),
        Err(Interrupted(signal)) => {
            return Err(failed(ended(child, &format!("signal {signal}"))).into());
        }
    };
    let stdout =
        String::from_utf8(output.stdout).map_err(|_| RunFault::VersionText("standard output"))?;
    std::str::from_utf8(&output.stderr).map_err(|_| RunFault::VersionText("standard error"))?;
    if !output.status.success() {
        let code = python::returncode(output.status);
        return Err(failed(format!("it exited {code}")).into());
    }
    let first = text::strip_str(&stdout)
        .split(|c: char| text::is_line_break(u32::from(c)))
        .next()
        .unwrap_or_default();
    Ok(first.to_owned())
}

/// A poll that fails with `ECHILD`, or a kill that fails with `ESRCH`, shows that another waiter
/// reaped the version's child, so its id may name another process. `capture_failed` then returns that
/// diagnostic at once, and hands every other error to [`ended`]. `capture_failed` consumes `child`,
/// since a reap by the raw id leaves the handle's cached status behind.
pub(super) fn capture_failed(child: Child, error: &io::Error) -> String {
    if matches!(error.raw_os_error(), Some(libc::ECHILD | libc::ESRCH)) {
        return format!("its capture failed: {error}");
    }
    ended(child, error)
}

/// A failed capture can leave `child` unreaped. `ended` ends it through [`settled`] and reports a
/// failed poll, kill or wait. `ended` consumes `child`, since a reap by the raw id leaves the handle's
/// cached status behind.
pub(super) fn ended(child: Child, cause: &dyn std::fmt::Display) -> String {
    match settled(child) {
        Ok(()) => format!("its capture failed: {cause}"),
        Err(error) => format!("its capture failed: {cause}, and its end failed: {error}"),
    }
}

/// `settled` consumes `child`, since a reap by the raw id leaves the handle's cached status behind.
fn settled(mut child: Child) -> io::Result<()> {
    let id = child.id();
    let polled = child.try_wait();
    settled_after(polled, id, || {
        child.kill().and_then(|()| child.wait()).map(drop)
    })
}

/// `polled` must come from polling the child `id`. Where the poll returns `Ok(None)`,
/// `settled_after` calls `end`. A trace stop leaves the child unreaped while `Child` caches the stop
/// as its status, so `settled_after` sends SIGKILL by `id` and waits by `id` until the child exits or
/// a signal ends it. `settled_after` returns a poll's error at once.
pub(super) fn settled_after(
    polled: io::Result<Option<ExitStatus>>,
    id: u32,
    end: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    match polled {
        Ok(Some(status)) if status.stopped_signal().is_some() => killed_by_id(id),
        Ok(Some(_)) => Ok(()),
        Ok(None) => end(),
        Err(error) => Err(error),
    }
}

/// The caller keeps the child `id` unreaped until the wait of `killed_by_id` reaps it, so `id` still
/// names that child when `kill` runs. `killed_by_id` refuses an `id` of 0 with `InvalidInput` ahead
/// of `kill`, because `kill(0, SIGKILL)` would signal every process in the caller's process group.
fn killed_by_id(id: u32) -> io::Result<()> {
    let pid = libc::pid_t::try_from(id).map_err(io::Error::other)?;
    if pid < 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("the id {id} names no child"),
        ));
    }
    // SAFETY: `kill` takes two integers, and `pid` names this process's own unreaped child.
    if unsafe { libc::kill(pid, libc::SIGKILL) } != 0 {
        return Err(io::Error::last_os_error());
    }
    loop {
        let mut status = 0;
        // SAFETY: `waitpid` writes one `c_int` into `status`, a live local.
        if unsafe { libc::waitpid(pid, &raw mut status, 0) } == -1 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        } else if libc::WIFEXITED(status) || libc::WIFSIGNALED(status) {
            return Ok(());
        }
    }
}

/// `sha256` reads up to 1 MiB at a time and returns the SHA-256 digest in hexadecimal.
///
/// # Errors
///
/// `sha256` retries an `Interrupted` read and returns every other read error.
pub fn sha256(mut reader: impl Read) -> io::Result<String> {
    let mut digest = Sha256::new();
    let mut block = vec![0; 1 << 20];
    loop {
        let count = match reader.read(&mut block) {
            Ok(0) => return Ok(python::hex(&digest.finalize())),
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        digest.update(&block[..count]);
    }
}
