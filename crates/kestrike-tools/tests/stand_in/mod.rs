//! Only the writer process holds a writable descriptor for the staged executable.

use std::io::{self, Read, Write};
#[cfg(not(target_os = "linux"))]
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

/// `executable` writes `text` to `path` through [`install`] at mode 0755, replacing an entry that
/// stands at `path` by rename, and panics where the write fails.
pub fn executable(path: &Path, text: &str) {
    executable_mode(path, text, 0o755);
}

/// `executable_private` is [`executable`] at mode 0700.
pub(crate) fn executable_private(path: &Path, text: &str) {
    executable_mode(path, text, 0o700);
}

/// `executable_mode` is [`executable`] at `mode`.
pub(crate) fn executable_mode(path: &Path, text: impl AsRef<[u8]>, mode: u32) {
    assert_written(path, install(path, text.as_ref(), mode, |_| {}));
}

pub(crate) fn assert_written(path: &Path, result: io::Result<()>) {
    if let Err(error) = result {
        panic!("{} is not written: {error}", path.display());
    }
}

/// `install` is [`install_with`] with the writer script `COPY` and the limit [`LIMIT`]. The caller
/// must control the parent directory of `path` and its ancestors.
///
/// # Errors
///
/// `install` returns the errors of [`install_with`].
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

/// `install_with` stages `bytes` in a new directory of mode 0700 beside `path` and starts
/// `/bin/sh -c script` there with an empty environment, the staged bytes as its standard input
/// and the null device as its standard output.
/// On each target the writer works in the directory this process holds open, whatever stands at
/// the directory's name by then.
///
/// - On Linux the writer's working directory is `Stage::anchor`, the entry of the staging
///   directory's descriptor under `/proc/self/fd`. The writer works in the held directory only
///   where a genuine procfs stands at `/proc`. The start fails with the error of that lookup,
///   `NotFound`, where no entry stands at the path, and a tree at `/proc` that is no procfs can
///   hold another directory there. The start registers no `pre_exec` hook, so the standard
///   library can start the writer through `posix_spawn`, which copies no page table of this
///   process; a hook would make it `fork`, whose cost grows with the anonymous memory this
///   process holds. The library forks all the same where `posix_spawn` takes no working
///   directory, as under a glibc before 2.29 or a statically linked glibc, and the entry names
///   the directory to the forked child as well. A writer started without `fork` runs no fork
///   handler: in the library's test executable the watcher of `restart::watcher` holds no
///   record of it and it carries no parent-death signal. Neither ends it behind an end of this
///   process that runs no destructor, as by `SIGKILL`, and its script alone ends it then: `COPY`
///   ends with its copy, and the writer of `restart::install_beside` ends at its gate, a pipe of
///   this process that is the writer's standard output at its start, once no process holds the
///   gate's writing end. A writer whose script waits for anything else can outlive this
///   process; a signal to its process group still reaches it.
/// - On every other target, where no procfs need stand at `/proc`, a `pre_exec` hook calls
///   `fchdir` on a copy of the staging directory's descriptor (`Stage::directory`), so the
///   standard library starts the writer through `fork`.
///
/// It calls `started` with the running writer and waits up to `limit` for the writer's exit; the
/// script writes the file `executable` in its working directory. Behind an exit of 0 it sets
/// `mode` on that file and renames it to `path`, which replaces an entry other than a directory
/// that stands there and leaves every other link of that entry's file as it was. The staging
/// directory goes at the end. Where this process ends ahead of that and runs no destructor, the
/// staging directory stays with the files in it: the writer removes nothing.
/// The caller must control the parent directory of `path` and its ancestors.
///
/// # Errors
///
/// `install_with` returns `InvalidInput` for a `path` whose last component is no file name, as one
/// that ends in `/`, `.` or `..`, `EFBIG` for `bytes` past the soft file size limit, and an error
/// where `SIGCHLD` would let the kernel reap the writer. It returns the error of the staging, of
/// the writer's start, `TimedOut` for a writer still running at `limit`, which it stops and reaps,
/// the error of a wait for the writer that fails, behind the writer's stop, an error with the
/// writer's diagnostic for a writer that ends otherwise than with 0, the error of the read of that
/// diagnostic, and the error of the step that sets the mode and renames the file.
pub(crate) fn install_with(
    path: &Path,
    bytes: &[u8],
    mode: u32,
    script: &str,
    limit: Duration,
    started: impl FnOnce(&Child) -> io::Result<()>,
) -> io::Result<()> {
    install_with_output(path, bytes, mode, script, Stdio::null(), limit, started)
}

/// `install_with_output` is [`install_with`] with `output` in the null device's place as the
/// writer's standard output at its start. A start with no hook gives the writer its three
/// standard streams alone, and the standard output is the one that the writer's script does not
/// take as it is given: the script opens the staged file in its place. So a caller that hands
/// the writer a descriptor of its own hands it over here, and the script moves it ahead of
/// that open.
///
/// # Errors
///
/// `install_with_output` returns the errors of [`install_with`].
pub(crate) fn install_with_output(
    path: &Path,
    bytes: &[u8],
    mode: u32,
    script: &str,
    output: Stdio,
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
        .stdout(output)
        .stderr(log.try_clone()?);
    work_in(&mut command, &stage)?;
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

/// `work_in` gives the child of `command` the directory that `stage` holds open as its working
/// directory, in the target's form that [`install_with`] states: by that directory's descriptor
/// and by no name of the directory, so the child works there whatever stands at the directory's
/// name when it starts. `stage` must live until the child has started.
fn work_in(command: &mut Command, stage: &Stage) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    command.current_dir(stage.anchor());
    #[cfg(not(target_os = "linux"))]
    {
        let dir = stage.directory().try_clone()?;
        // SAFETY: the child inherits the directory fd and fchdir is async-signal-safe.
        unsafe {
            command.pre_exec(move || rustix::process::fchdir(&dir).map_err(Into::into));
        }
    }
    Ok(())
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
