//! The program interpreter's library resolution. The interpreter's
//! `--list` mode maps an executable's libraries and prints where it found
//! each one without running the executable. It runs with every `LD_*`
//! variable and `GLIBC_TUNABLES` removed from the environment and with
//! the library path the caller names. Every listing refuses active system
//! preload entries, whose load order a name-to-path map cannot represent.
//! Diagnostics on standard error refuse the listing too.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use super::run::{Failure, Stderr};
use super::{Invalid, LIBRARY_BOUND};
use crate::store::Pinned;

/// The longest a listing may run; one maps a few libraries in
/// milliseconds.
const DEADLINE: Duration = Duration::from_secs(60);

/// The libraries the pinned `interpreter` resolves for the pinned
/// `executable`, by name, each with the path the interpreter found it at.
/// The listing's process starts the interpreter and opens the executable
/// by their descriptors. The interpreter's `argv[0]` is `loader`, the
/// path the executable requests it by: an interpreter prints `argv[0]` as
/// its own name in its listing, so the listing reads as that of an
/// interpreter started at `loader`. `library_path` is its library search
/// path, `LD_LIBRARY_PATH`; `None` lists under no search path of the
/// caller's.
///
/// # Errors
///
/// [`Invalid::Io`] when the interpreter cannot run or its listing passes
/// its deadline, [`Invalid::Unreadable`] when `/etc/ld.so.preload` cannot
/// be read, and [`Invalid::Resolution`] for an active system preload, a
/// listing that exits nonzero, writes to standard error or passes its
/// output bound, or one [`libraries`] refuses.
pub(super) fn resolve(
    interpreter: &Pinned,
    loader: &str,
    executable: &Pinned,
    library_path: Option<&OsStr>,
) -> Result<BTreeMap<String, String>, Invalid> {
    let listing = Listing {
        start: interpreter.path(),
        loader,
        executable: executable.path(),
        passed: &[interpreter, executable],
    };
    listing.resolve(library_path, DEADLINE, None)
}

/// [`resolve`] with the interpreter started at `loader`, its own path,
/// the executable at its path and `deadline` as the longest the listing
/// may run.
#[cfg(test)]
pub(super) fn resolve_before(
    loader: &str,
    executable: &Path,
    library_path: Option<&OsStr>,
    deadline: Duration,
) -> Result<BTreeMap<String, String>, Invalid> {
    let listing = Listing {
        start: Path::new(loader),
        loader,
        executable,
        passed: &[],
    };
    listing.resolve(library_path, deadline, None)
}

/// [`resolve`] for a publication: the pinned `interpreter` lists the
/// build's `executable` at its path, so the interpreter resolves a
/// library search path relative to the executable's origin as it does
/// for a start at that path when the final component names the
/// executable directly.
pub(super) fn resolve_publishing(
    interpreter: &Pinned,
    loader: &str,
    executable: &Path,
    library_path: Option<&OsStr>,
    context: Option<&super::command::Context>,
) -> Result<BTreeMap<String, String>, Invalid> {
    let listing = Listing {
        start: interpreter.path(),
        loader,
        executable,
        passed: &[interpreter],
    };
    listing.resolve(library_path, DEADLINE, context)
}

/// One listing: the path its interpreter starts at, the interpreter's
/// `argv[0]`, the path it lists, and the pinned files its process
/// inherits.
struct Listing<'a> {
    start: &'a Path,
    loader: &'a str,
    executable: &'a Path,
    passed: &'a [&'a Pinned],
}

impl Listing<'_> {
    fn resolve(
        &self,
        library_path: Option<&OsStr>,
        deadline: Duration,
        context: Option<&super::command::Context>,
    ) -> Result<BTreeMap<String, String>, Invalid> {
        let preload = crate::store::read_host(Path::new("/etc/ld.so.preload"), 1 << 20)
            .map_err(|why| Invalid::Unreadable("/etc/ld.so.preload".to_owned(), why))?;
        system_preload(preload.as_deref().unwrap_or_default())?;
        let mut command = command(self.start, library_path, std::env::vars_os());
        command.arg0(self.loader).arg("--list").arg(self.executable);
        let mut command = crate::sys::Passed::from(command);
        for pinned in self.passed {
            pinned.carry(&mut command);
        }
        let result = super::run::execute(command, Stderr::Capture, Some(deadline), context);
        listed(result, self.loader)
    }
}

/// The libraries the finished listing `result` of the interpreter named
/// `loader` resolves.
fn listed(
    result: Result<super::run::Ran, Failure>,
    loader: &str,
) -> Result<BTreeMap<String, String>, Invalid> {
    let listed = match result {
        Ok(listed) => listed,
        Err(Failure::Deadline) => {
            return Err(Invalid::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the listing exceeded its deadline",
            )));
        }
        Err(Failure::Io(error)) => return Err(Invalid::Io(error)),
        Err(failure) => {
            return Err(Invalid::Resolution(format!(
                "the listing failed: {failure}"
            )));
        }
    };
    if !listed.status.success() || !listed.stderr.is_empty() {
        let why = String::from_utf8_lossy(&listed.stderr);
        return Err(Invalid::Resolution(format!(
            "the listing exited {}: {why}",
            listed.status
        )));
    }
    libraries(&String::from_utf8_lossy(&listed.stdout), loader)
}

/// A command running `program` with the environment `vars` minus every
/// `LD_*` variable and `GLIBC_TUNABLES`, `library_path` as its whole
/// `LD_LIBRARY_PATH` when given, and the null device as its standard
/// input.
pub(super) fn command(
    program: &Path,
    library_path: Option<&OsStr>,
    vars: impl Iterator<Item = (OsString, OsString)>,
) -> Command {
    let mut command = Command::new(program);
    command
        .env_clear()
        .envs(vars.filter(|(name, _)| {
            let name = name.as_encoded_bytes();
            !(name.starts_with(b"LD_") || name == b"GLIBC_TUNABLES")
        }))
        .stdin(Stdio::null());
    if let Some(path) = library_path {
        command.env("LD_LIBRARY_PATH", path);
    }
    command
}

/// Whether a name the listing prints with no path is the vDSO, which maps
/// no file: `linux-vdso.so.1` on 64-bit machines, `linux-gate.so.1` on
/// 32-bit x86.
fn vdso(name: &str) -> bool {
    matches!(name, "linux-vdso.so.1" | "linux-gate.so.1")
}

/// The libraries a `--list` output `listing` resolves by name, each with
/// its path. The vDSO maps no file and `loader`, the interpreter, is
/// pinned by its own digest, so both are left out.
///
/// # Errors
///
/// [`Invalid::Resolution`] for a library the loader maps by its path, as
/// a preload named by path is, finds nowhere, or lists twice, for any other line, and
/// for more than [`LIBRARY_BOUND`] libraries: an archive holds only
/// libraries the loader resolves by name.
pub(super) fn libraries(listing: &str, loader: &str) -> Result<BTreeMap<String, String>, Invalid> {
    let mut found = BTreeMap::new();
    for line in listing.lines() {
        let line = line.trim();
        if line == "statically linked" {
            return Err(Invalid::Resolution(
                "the executable names an interpreter and needs no library".to_owned(),
            ));
        }
        let Some((name, rest)) = line.split_once(" => ") else {
            let mapped = line.rsplit_once(" (").map_or(line, |(mapped, _)| mapped);
            if line.is_empty() || mapped == loader || vdso(mapped) {
                continue;
            }
            let why = if mapped.contains('/') {
                "is mapped by its path"
            } else {
                "is listed at no path"
            };
            return Err(Invalid::Resolution(format!("{mapped} {why}")));
        };
        let path = rest.rsplit_once(" (").map_or(rest, |(path, _)| path).trim();
        if path.is_empty() && vdso(name) {
            continue;
        }
        if !path.starts_with('/') {
            return Err(Invalid::Resolution(format!("{name} is found nowhere")));
        }
        if found.insert(name.to_owned(), path.to_owned()).is_some() {
            return Err(Invalid::Resolution(format!("{name} is listed twice")));
        }
        if found.len() > LIBRARY_BOUND {
            return Err(Invalid::Resolution(format!(
                "more than {LIBRARY_BOUND} libraries"
            )));
        }
    }
    Ok(found)
}

pub(super) fn system_preload(bytes: &[u8]) -> Result<(), Invalid> {
    let active = bytes.split(|&byte| byte == b'\n').any(|line| {
        line.iter()
            .take_while(|&&byte| byte != b'#')
            .any(|byte| !byte.is_ascii_whitespace())
    });
    if active {
        return Err(Invalid::Resolution(
            "the host names a system preload".to_owned(),
        ));
    }
    Ok(())
}
