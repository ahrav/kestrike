//! [`check`] opens the kernel and the initrd once each and validates the opened files. Digest
//! computation reads from those same descriptors. [`check`] validates and starts QEMU by path. The
//! version's capture uses a signal record of its own, so the run's later steps handle a signal that
//! arrives during the capture.

use std::ffi::CString;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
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

/// What [`check`] admitted: QEMU's version line and the kernel and the initrd, each opened once.
#[derive(Debug)]
pub struct Checked {
    pub(super) version: String,
    pub(super) kernel: File,
    pub(super) initrd: File,
    pub(super) backing_bytes: u64,
}

impl Checked {
    /// The first line of the stripped standard output of `<qemu> --version`, or the empty text.
    pub fn version(&self) -> &str {
        &self.version
    }
}

/// `check` tests the bounded values in [`BOUNDS`] order and rejects a value outside its inclusive
/// range or a handshake deadline above the run deadline. It then checks the kernel before the initrd;
/// each must be a regular file the real user can read. `--qemu` must name a regular file the real user
/// can execute. `kvm` requires read and write access to `/dev/kvm`. `check` rejects a SIGCHLD
/// disposition that ignores the signal or enables automatic child reaping. It also rejects a
/// `<qemu> --version` that does not start, exits other than 0 or runs past [`VERSION_LIMIT`].
///
/// The caller is the only waiter for the version's child, and SIGCHLD keeps its disposition from the
/// child's start to its reap: the capture and its cleanup poll and signal the child by its id.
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
    let kernel = readable("--kernel", &args.kernel)?;
    let initrd = readable("--initrd", &args.initrd)?;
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
        kernel,
        initrd,
        backing_bytes: backing_mib << 20,
    })
}

/// `readable` opens `path` only after `access(2)` and the path's status show a regular file the real
/// user may read, and then judges the opened file again.
fn readable(flag: &str, path: &Path) -> Result<File, Stop> {
    let refused = || Stop::rejected(text!(flag, " ", path, " is not a readable file"));
    let regular = |status: fs::Metadata| status.is_file();
    if !access(path, libc::R_OK) || !fs::metadata(path).is_ok_and(regular) {
        return Err(refused());
    }
    let file = File::open(path).map_err(|_| refused())?;
    if !file.metadata().is_ok_and(regular) {
        return Err(refused());
    }
    Ok(file)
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
        Ok(Ok(Some(output))) => output,
        Ok(Ok(None)) => {
            let limit = VERSION_LIMIT.as_secs();
            return Err(failed(format!("it ran past {limit} seconds")).into());
        }
        Ok(Err(error)) => return Err(failed(ended(&mut child, &error)).into()),
        Err(Interrupted(signal)) => {
            return Err(failed(ended(&mut child, &format!("signal {signal}"))).into());
        }
    };
    let stdout =
        String::from_utf8(output.stdout).map_err(|_| RunFault::VersionText("standard output"))?;
    std::str::from_utf8(&output.stderr).map_err(|_| RunFault::VersionText("standard error"))?;
    if !output.status.success() {
        let code = python::returncode(output.status);
        return Err(failed(format!("it exited {code}")).into());
    }
    let stripped = text::newlines(stdout);
    let first = text::strip_str(&stripped)
        .split(|c: char| text::is_line_break(u32::from(c)))
        .next()
        .unwrap_or_default();
    Ok(first.to_owned())
}

/// A failed capture can leave `child` unreaped. `ended` sends SIGKILL and waits only where a poll
/// shows `child` still unreaped, and reports a failed poll, kill or wait.
pub(super) fn ended(child: &mut Child, cause: &dyn std::fmt::Display) -> String {
    let end = match child.try_wait() {
        Ok(Some(_)) => Ok(()),
        Ok(None) => child.kill().and_then(|()| child.wait()).map(drop),
        Err(error) => Err(error),
    };
    match end {
        Ok(_) => format!("its capture failed: {cause}"),
        Err(error) => format!("its capture failed: {cause}, and its end failed: {error}"),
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
