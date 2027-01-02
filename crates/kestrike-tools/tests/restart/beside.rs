//! The stand-in writer waits at its installer's [`Gate`] with the staged file open for writing, and
//! `beside` runs before the installer's byte lets the writer copy. A waiting writer ends by itself
//! once no process holds the gate's writing end; one that somebody else stopped ends once it is
//! continued and no process holds that end.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write as _};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use super::own_proc;
use crate::process_support::report;
use crate::stand_in::{LIMIT, install_with_output};

/// The writer starts with the gate's reading end as its standard output ([`Gate::output`]). The
/// shell moves that end to descriptor 3 and holds the staged file open as standard output across
/// its read of one line from the gate, and `cat` inherits the staged file and not the gate. The
/// shell copies behind the installer's byte. It exits with status 1 and copies nothing where the
/// read ends without a byte, which it does once no process holds the gate's writing end.
pub(super) const WAITS_AT_ITS_OPEN: &str =
    "set -C; umask 077; exec 3<&1 > executable; read go <&3 || exit 1; exec /bin/cat 3<&-";

const PAUSE: Duration = Duration::from_millis(2);

/// The least number of a gate's descriptor: above the standard streams.
const FLOOR: RawFd = 3;

/// `install_beside` installs `path` through the stand-in writer and calls `beside` once, while
/// the writer waits at the gate with the staged file open for writing as its standard output.
/// The writer copies `bytes` after `beside` returns.
///
/// # Errors
///
/// If [`Gate::holds`] fails, `install_beside` skips `beside` and returns that error, and
/// [`install_with_output`] ends before publication. If the gate takes no byte, `install_beside`
/// returns the error of that write. Otherwise `install_beside` returns the result of
/// [`install_with_output`].
pub(crate) fn install_beside(
    path: &Path,
    bytes: &[u8],
    mode: u32,
    beside: impl FnOnce(),
) -> io::Result<()> {
    install_beside_with(path, bytes, mode, WAITS_AT_ITS_OPEN, LIMIT, beside)
}

/// `install_beside_with` is [`install_beside`] with `script` as the writer's command. `limit`
/// bounds both the wait for the writer to reach the gate and [`install_with_output`]'s wait for
/// the writer's exit. `beside` itself runs unbounded. The calling thread must be the writer's
/// only waiter, because [`Gate::holds`] reads the writer by process id.
pub(super) fn install_beside_with(
    path: &Path,
    bytes: &[u8],
    mode: u32,
    script: &str,
    limit: Duration,
    beside: impl FnOnce(),
) -> io::Result<()> {
    own_proc();
    let gate = Gate::new()?;
    let output = gate.output()?;
    install_with_output(path, bytes, mode, script, output, limit, |child| {
        gate.holds(child, limit, Instant::now)?;
        beside();
        gate.released()
    })
}

/// `Gate` is the pipe a writer waits at. This process holds both ends, each with its close-on-exec
/// flag, so a program it starts holds neither but the writer, whose start gives it the reading
/// end.
///
/// The writer's read ends without a byte once every copy of the writing end is closed. This
/// process's copy closes with the gate and at this process's end, whatever ends it. A child
/// forked from this process while the gate lives holds a copy until it starts a program or ends,
/// so the writer's end waits for that child's as well.
pub(super) struct Gate {
    read: io::PipeReader,
    write: io::PipeWriter,
}

impl Gate {
    /// `new` makes the gate with both ends at [`FLOOR`] or above. In a process with closed
    /// standard descriptors the kernel gives the pipe their numbers, and a line that a step
    /// writes to such a number would end the writer's read ahead of [`Gate::released`].
    pub(super) fn new() -> io::Result<Self> {
        let (mut read, mut write) = io::pipe()?;
        if read.as_raw_fd() < FLOOR {
            read = rustix::io::fcntl_dupfd_cloexec(&read, FLOOR)?.into();
        }
        if write.as_raw_fd() < FLOOR {
            write = rustix::io::fcntl_dupfd_cloexec(&write, FLOOR)?.into();
        }
        Ok(Self { read, write })
    }

    /// `output` is a copy of the reading end for the writer's start, which makes it the writer's
    /// standard output.
    pub(super) fn output(&self) -> io::Result<Stdio> {
        Ok(self.read.try_clone()?.into())
    }

    /// `holds` waits until `writer` has the gate as its standard input and then requires
    /// descriptor 1 of `writer` to target a path with basename `executable` and have access mode
    /// `O_WRONLY`. The writer's script must put the gate on its standard input by the redirection
    /// of its one read and nowhere else, as [`WAITS_AT_ITS_OPEN`] does; for another script the
    /// look shows no read. A shell that started on the staged bytes has the gate as its standard
    /// input only across that read, and that read ends only with
    /// [`Gate::released`] or with the last copy of the writing end, so neither procfs read races
    /// the writer.
    ///
    /// `WNOWAIT` leaves each report for the writer's next waiter. The caller must leave `writer`
    /// unreaped so its process id identifies the writer throughout polling and the procfs reads.
    /// `holds` reads `clock` ahead of each look at the writer: once before the first look and once
    /// behind the pause that follows each look that finds the writer away from the gate. A writer
    /// that reaches the gate between a look and the next reading is found by the look behind that
    /// reading.
    ///
    /// # Errors
    ///
    /// `holds` propagates errors from [`report`] and the procfs reads, but for a read of the
    /// writer's standard input that finds no entry or is refused with `EACCES` or `ESRCH`: the
    /// kernel gives the descriptors of a process that has given up its memory to root, so such a
    /// look finds the writer away from the gate and the next report names its end. A writer exit
    /// report produces an error. The function returns `TimedOut` when a look finds the writer away
    /// from the gate behind a reading of `clock` that exceeds the first reading by more than
    /// `limit`, and the error names the refusal where that look was refused.
    /// A standard output of the waiting writer other than the one required produces an error.
    pub(super) fn holds(
        &self,
        writer: &Child,
        limit: Duration,
        clock: impl FnMut() -> Instant,
    ) -> io::Result<()> {
        let input = |id: u32| fs::metadata(format!("/proc/{id}/fd/0"));
        self.holds_by(writer, limit, clock, input)
    }

    /// `holds_by` is [`Gate::holds`] with `input` as the read of the standard input of the writer
    /// with the process id it is given.
    pub(super) fn holds_by(
        &self,
        writer: &Child,
        limit: Duration,
        mut clock: impl FnMut() -> Instant,
        mut input: impl FnMut(u32) -> io::Result<fs::Metadata>,
    ) -> io::Result<()> {
        let (id, asked) = (writer.id(), libc::WEXITED | libc::WNOWAIT);
        let gate = fs::metadata(format!("/proc/self/fd/{}", self.read.as_raw_fd()))?;
        let begun = clock();
        let mut late = false;
        loop {
            if let Some((code, status)) = report(id, asked)? {
                let ended = matches!(code, libc::CLD_EXITED | libc::CLD_KILLED | libc::CLD_DUMPED);
                let status = ended.then(|| format!(", status {status}"));
                let status = status.unwrap_or_default();
                return Err(io::Error::other(format!(
                    "the writer ended ahead of its wait: code {code}{status}"
                )));
            }
            // A writer that ends behind the report leaves no entry, or one that the kernel
            // refuses, and the next report names its end.
            let refused = match input(id) {
                Ok(input) if (input.dev(), input.ino()) == (gate.dev(), gate.ino()) => break,
                Ok(_) => None,
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) if matches!(error.raw_os_error(), Some(libc::EACCES | libc::ESRCH)) => {
                    Some(format!(", its standard input refused: {error}"))
                }
                Err(error) => return Err(error),
            };
            if late {
                let refused = refused.unwrap_or_default();
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("the writer ran {limit:?} without its wait{refused}"),
                ));
            }
            std::thread::sleep(PAUSE);
            late = clock().saturating_duration_since(begun) > limit;
        }
        let output = fs::read_link(format!("/proc/{id}/fd/1"))?;
        let status = fs::read_to_string(format!("/proc/{id}/fdinfo/1"))?;
        let flags = status
            .lines()
            .find_map(|line| line.strip_prefix("flags:"))
            .and_then(|octal| libc::c_int::from_str_radix(octal.trim(), 8).ok());
        let writes = flags.is_some_and(|flags| flags & libc::O_ACCMODE == libc::O_WRONLY);
        if output.file_name() == Some(OsStr::new("executable")) && writes {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "the waiting writer's standard output is {} with the flags {flags:?}",
                output.display()
            )))
        }
    }

    /// `released` writes the byte that ends the writer's read and closes both ends.
    pub(super) fn released(self) -> io::Result<()> {
        (&self.write).write_all(b"\n")
    }
}
