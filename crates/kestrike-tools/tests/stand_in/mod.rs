//! Only the writer process holds a writable descriptor for the staged executable.

use std::io::{self, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

#[path = "../restart/sigchld.rs"]
mod sigchld;
mod stage;

mod cases;

pub(crate) use sigchld::waitable;
use stage::Stage;

const COPY: &str = "set -C; umask 077; exec /bin/cat > executable";
pub(crate) const LIMIT: Duration = Duration::from_secs(10);
const REAP_LIMIT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(2);
const DIAGNOSTIC_LIMIT: u64 = 16 * 1024;

pub fn executable(path: &Path, text: &str) {
    executable_mode(path, text, 0o755);
}

pub(crate) fn executable_private(path: &Path, text: &str) {
    executable_mode(path, text, 0o700);
}

pub(crate) fn executable_mode(path: &Path, text: impl AsRef<[u8]>, mode: u32) {
    assert_written(path, install(path, text.as_ref(), mode, |_| {}));
}

pub(crate) fn assert_written(path: &Path, result: io::Result<()>) {
    if let Err(error) = result {
        panic!("{} is not written: {error}", path.display());
    }
}

/// The caller must control the parent directory of `path` and its ancestors.
pub(crate) fn install(
    path: &Path,
    bytes: &[u8],
    mode: u32,
    started: impl FnOnce(&Child),
) -> io::Result<()> {
    install_with(path, bytes, mode, COPY, LIMIT, |child| {
        started(child);
        Ok(())
    })
}

pub(crate) fn install_with(
    path: &Path,
    bytes: &[u8],
    mode: u32,
    script: &str,
    limit: Duration,
    started: impl FnOnce(&Child) -> io::Result<()>,
) -> io::Result<()> {
    waitable().map_err(io::Error::other)?;
    let leaf = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let last = path
        .as_os_str()
        .as_encoded_bytes()
        .rsplit(|byte| *byte == b'/')
        .next();
    if last != Some(leaf.as_encoded_bytes()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if let Some(max) = rustix::process::getrlimit(rustix::process::Resource::Fsize).current
        && u64::try_from(bytes.len()).is_ok_and(|len| len > max)
    {
        return Err(io::Error::from_raw_os_error(libc::EFBIG));
    }
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    let stage = Stage::beside(parent.unwrap_or_else(|| Path::new(".")))?;
    let mut input = stage.create("input")?;
    input.write_all(bytes)?;
    drop(input);
    let input = stage.read("input")?;
    let log = stage.create("diagnostic")?;
    let diagnostic = stage.read("diagnostic")?;
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", script])
        .env_clear()
        .stdin(input)
        .stdout(Stdio::null())
        .stderr(log.try_clone()?);
    let dir = stage.directory().try_clone()?;
    // SAFETY: the child inherits the directory fd and fchdir is async-signal-safe.
    unsafe {
        command.pre_exec(move || rustix::process::fchdir(&dir).map_err(Into::into));
    }
    let mut child = Writer(Some(command.spawn()?));
    drop(command);
    started(child.running())?;
    // The limit bounds the wait that follows the writer's start and the callback's return.
    let cutoff = Instant::now() + limit;
    let status = child.finish(cutoff, limit)?;
    if !status.success() {
        let mut bytes = Vec::new();
        diagnostic.take(DIAGNOSTIC_LIMIT).read_to_end(&mut bytes)?;
        return Err(io::Error::other(format!(
            "writer ended with {status}: {}",
            String::from_utf8_lossy(&bytes)
        )));
    }
    stage.publish(leaf, mode)
}

struct Writer(Option<Child>);

impl Writer {
    fn running(&self) -> &Child {
        self.0
            .as_ref()
            .expect("the writer is owned until its exit is collected")
    }

    fn finish(&mut self, cutoff: Instant, limit: Duration) -> io::Result<ExitStatus> {
        let child = self.0.as_mut().expect("the writer is owned");
        match polled(child, cutoff) {
            Ok(Some(status)) => {
                self.0.take();
                Ok(status)
            }
            Ok(None) => {
                let cleanup = self.stop();
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("writer exceeded {limit:?}; cleanup: {cleanup:?}"),
                ))
            }
            Err(error) => {
                let cleanup = self.stop();
                Err(io::Error::new(
                    error.kind(),
                    format!("wait for writer: {error}; cleanup: {cleanup:?}"),
                ))
            }
        }
    }

    fn stop(&mut self) -> io::Result<ExitStatus> {
        let mut child = self.0.take().expect("the writer is owned");
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        let killed = child.kill();
        match polled(&mut child, Instant::now() + REAP_LIMIT)? {
            Some(status) => Ok(status),
            None => {
                killed?;
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "writer exit could not be collected",
                ))
            }
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if self.0.is_some() {
            let _ = self.stop();
        }
    }
}

fn polled(child: &mut Child, cutoff: Instant) -> io::Result<Option<ExitStatus>> {
    sampled(|| child.try_wait(), Instant::now, cutoff)
}

/// `sampled` returns the first state that `poll` reports of a child that no longer runs, and
/// `None` once a poll that began at or behind `cutoff` still finds the child running.
///
/// The clock is read ahead of each poll, so a child that ends between its last sample ahead of
/// the cutoff and the cutoff is reported as ended. An interrupted poll is no sample.
fn sampled<T>(
    mut poll: impl FnMut() -> io::Result<Option<T>>,
    mut now: impl FnMut() -> Instant,
    cutoff: Instant,
) -> io::Result<Option<T>> {
    loop {
        let remaining = cutoff.saturating_duration_since(now());
        match poll() {
            Ok(None) if remaining.is_zero() => return Ok(None),
            Ok(None) => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            result => return result,
        }
        std::thread::sleep(remaining.min(POLL_INTERVAL));
    }
}
