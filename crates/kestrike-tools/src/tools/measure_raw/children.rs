//! `supervised` starts one `measure-judge` word under `lane-supervise --drain`, and `swept` reaps
//! this process's children and sends SIGKILL to each running one.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use crate::environ::Environ;
use crate::tools::{lane_supervise, measure_judge};

const IMAGE: &str = "/proc/self/exe";
pub(super) const LINES_MAX_BYTES: u64 = 1 << 16;
const STAT_MAX_BYTES: u64 = 4096;
const PAUSE: Duration = Duration::from_millis(10);

pub(super) struct Ended {
    pub(super) code: u8,
    pub(super) output: Vec<u8>,
}

pub(super) fn supervised(
    tools: &File,
    top: &Path,
    seconds: u64,
    words: &[&OsStr],
    capture: bool,
) -> Result<Ended, String> {
    let step = words
        .first()
        .map_or_else(String::new, |word| word.to_string_lossy().into_owned());
    let environ: Environ = std::env::vars_os().collect();
    let held = format!("/proc/self/fd/{}", tools.as_raw_fd());
    let mut child = crate::git::spawned(&environ, &held, |command| {
        command
            .arg(top)
            .arg(lane_supervise::NAME)
            .arg("--drain")
            .arg(seconds.to_string())
            .arg(IMAGE)
            .arg(top)
            .arg(measure_judge::NAME)
            .args(words)
            .stdin(Stdio::null());
        match capture {
            true => command.stdout(Stdio::piped()),
            false => command.stdout(Stdio::from(io::stderr())),
        };
        Ok(())
    })
    .map_err(|error| format!("the supervisor of {step} does not start: {error}"))?;
    let mut output = Vec::new();
    let read = match child.stdout.take() {
        Some(pipe) => pipe
            .take(LINES_MAX_BYTES + 1)
            .read_to_end(&mut output)
            .map(drop),
        None => Ok(()),
    };
    let status = child
        .wait()
        .map_err(|error| format!("the exit of the supervisor of {step} is not read: {error}"))?;
    read.map_err(|error| format!("the standard output of {step} is not read: {error}"))?;
    if output.len() as u64 > LINES_MAX_BYTES {
        return Err(format!(
            "{step} wrote more than {LINES_MAX_BYTES} bytes to standard output"
        ));
    }
    match status.code().and_then(|code| u8::try_from(code).ok()) {
        Some(code) => Ok(Ended { code, output }),
        None => Err(format!("the supervisor of {step} ended with {status}")),
    }
}

pub(super) fn adopting() -> io::Result<()> {
    let (on, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `prctl` reads its arguments by value for `PR_SET_CHILD_SUBREAPER`.
    match unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, on, unused, unused, unused) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// `running_child` reads a `/proc/<pid>/stat` record. It returns `Some(true)` for a process whose
/// parent is `parent` and whose state is neither `Z` nor `X`, and `None` for a malformed record.
pub(super) fn running_child(stat: &[u8], parent: u32) -> Option<bool> {
    let close = stat.iter().rposition(|byte| *byte == b')')?;
    let rest = std::str::from_utf8(&stat[close + 1..]).ok()?;
    let mut fields = rest.split_ascii_whitespace();
    let (state, of) = (fields.next()?, fields.next()?.parse::<u32>().ok()?);
    Some(of == parent && state != "Z" && state != "X")
}

fn running_children(own: u32) -> Result<Vec<libc::pid_t>, String> {
    let unlisted = |error: io::Error| format!("/proc is not listed: {error}");
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc").map_err(unlisted)? {
        let name = entry.map_err(unlisted)?.file_name();
        let id = name
            .to_str()
            .and_then(|name| name.parse::<libc::pid_t>().ok());
        let Some(id) = id.filter(|id| *id > 1) else {
            continue;
        };
        let record = format!("/proc/{id}/stat");
        let mut stat = Vec::new();
        let read =
            File::open(&record).and_then(|file| file.take(STAT_MAX_BYTES).read_to_end(&mut stat));
        match read {
            Ok(_) => {}
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    || error.raw_os_error() == Some(libc::ESRCH) =>
            {
                continue;
            }
            Err(error) => return Err(format!("{record} is unread: {error}")),
        }
        match running_child(&stat, own) {
            Some(true) => found.push(id),
            Some(false) => {}
            None => return Err(format!("{record} holds no process record")),
        }
    }
    Ok(found)
}

pub(super) fn swept(patience: Duration) -> Result<usize, String> {
    let own = std::process::id();
    let begun = Instant::now();
    let mut ended = BTreeSet::new();
    loop {
        let mut status: libc::c_int = 0;
        // SAFETY: `status` is a live `c_int` that `waitpid` may write.
        let reaped = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
        if reaped > 0 {
            continue;
        }
        if reaped == -1 {
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::ECHILD) => return Ok(ended.len()),
                Some(libc::EINTR) => continue,
                _ => return Err(format!("the run's processes are not reaped: {error}")),
            }
        }
        if begun.elapsed() >= patience {
            return Err(format!(
                "processes of the run still run {} s behind their SIGKILL: {ended:?}",
                patience.as_secs()
            ));
        }
        for id in running_children(own)? {
            // SAFETY: `kill` takes its arguments by value. `id` is above 1 and names an unreaped
            // child of this process, so the kernel has not reassigned it.
            if unsafe { libc::kill(id, libc::SIGKILL) } != 0 {
                let error = io::Error::last_os_error();
                return Err(format!("process {id} of the run is not ended: {error}"));
            }
            ended.insert(id);
        }
        std::thread::sleep(PAUSE);
    }
}

#[cfg(test)]
#[path = "children_tests.rs"]
mod tests;
