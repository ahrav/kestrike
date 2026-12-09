use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use crate::restart::{rerun, started_again};

const STARTED: &str = "KESTRIKE_CHAOS_HARNESS_ALONE";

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

/// `alone` returns true in the process that runs the case `name` of `module` alone, and starts that
/// process otherwise. A case runs its body in a process with one thread to prevent a concurrent fork
/// from inheriting a descriptor the body holds: a writable descriptor for an executable the body
/// then starts, or a descriptor that holds a file lock the body then takes again.
pub(crate) fn alone(module: &str, name: &str) -> bool {
    if started_again(STARTED).is_some() {
        return true;
    }
    let launcher = Command::new(std::env::current_exe().expect("the test executable"));
    rerun(launcher, module, name, STARTED);
    false
}
