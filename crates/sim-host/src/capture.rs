//! Short-lived helper children whose output the caller reads: `aws`, `tar`,
//! `git`, `cargo` and the `campaign` commands that report or check. Each
//! child runs in its own process group with both pipes drained on threads
//! and capped, and ends by a deadline: at the deadline, or when the
//! caller's [`Halt`] fires, the whole group gets SIGKILL and is reaped
//! before the call returns. A leader that exits on its own gets 5 seconds
//! more for its pipes to close, and then its group gets SIGKILL too, so a
//! descendant left in the group ends when the call returns. A process that
//! called `setsid` or `setpgid` has left the group and keeps running. A
//! child also gets SIGKILL when the thread that started it ends, so no
//! helper outlives its runner.
//!
//! The exit poll and the group kill rely on the unreaped leader keeping
//! its pid and group id reserved. That holds while SIGCHLD has its default
//! disposition without `SA_NOCLDWAIT` until the child is reaped, and while
//! no other code reaps the child. [`crate::signal::install`] restores that
//! disposition; every entry point calls it before its first helper, and
//! [`run`] relies on that without checking it.
//!
//! No handle of a reader thread drops unjoined: a dropped handle detaches
//! its thread, and in glibc 2.34 to 2.42 `pthread_detach` reads the
//! thread's descriptor after it has marked the thread detached, when a
//! thread that exits in between has already freed it. A call that has both
//! streams joins both readers. A call that returns before a stream ended,
//! or because the operating system refused its second reader, keeps the
//! readers it started in [`LATE`], where a later such call joins them once
//! their threads have finished.

use std::io::Read;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kept_threads::Kept;

const POLL: Duration = Duration::from_millis(20);
const DRAIN: Duration = Duration::from_secs(5);

/// When a helper's caller gives up on it besides its deadline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Halt {
    /// When the process received SIGTERM or SIGINT.
    OnStop,
    /// At this instant, also during a stop.
    At(Instant),
}

impl Halt {
    pub fn halted(self) -> bool {
        match self {
            Self::OnStop => crate::signal::stopping(),
            Self::At(at) => Instant::now() >= at,
        }
    }
}

/// A helper that exited on its own.
#[derive(Debug)]
pub struct Output {
    /// The exit code, or 128 plus the signal for a signalled child.
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Output {
    pub fn success(&self) -> bool {
        self.code == 0
    }

    /// The last non-blank line of standard error, at most 512 characters.
    pub fn reason(&self) -> String {
        let text = String::from_utf8_lossy(&self.stderr);
        let line = text
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("");
        line.chars().take(512).collect()
    }
}

/// The readers of calls that returned while a process still held a pipe
/// open. Such a reader ends when the pipe closes, which a process that left
/// the child's group can put off for as long as it lives.
static LATE: Kept<()> = Kept::new();

/// Keeps `readers` for a later join and joins the kept readers whose
/// threads have finished. Such a join waits only for a thread's exit.
fn keep_late(readers: impl IntoIterator<Item = JoinHandle<()>>) {
    LATE.keep_and_join_finished(readers, drop);
}

/// Starts a thread that reads `pipe` to its end and sends the first
/// `bound` bytes and one more. The caller joins the returned handle or
/// keeps it with [`keep_late`].
///
/// # Errors
///
/// The operating system's refusal of the thread. `pipe` is closed then.
fn reader(
    mut pipe: impl Read + Send + 'static,
    bound: u64,
) -> std::io::Result<(mpsc::Receiver<Vec<u8>>, JoinHandle<()>)> {
    let (sender, receiver) = mpsc::channel();
    let thread = std::thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        let _ = (&mut pipe)
            .take(bound.saturating_add(1))
            .read_to_end(&mut bytes);
        // The pipe stays drained past the bound, so the child never blocks
        // on a full pipe; the extra bytes are dropped.
        let _ = std::io::copy(&mut pipe, &mut std::io::sink());
        let _ = sender.send(bytes);
    })?;
    Ok((receiver, thread))
}

fn kill_group(pid: u32) {
    if let Ok(pid) = libc::pid_t::try_from(pid) {
        // SAFETY: `kill` with a negative pid signals the process group the
        // child leads. Every caller runs before `wait` reaps the child, and
        // SIGCHLD keeps its default disposition without `SA_NOCLDWAIT`, so
        // the kernel has not reaped it either: the unreaped leader keeps
        // the group id reserved.
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    }
}

fn exited(pid: u32) -> std::io::Result<bool> {
    let id = libc::id_t::try_from(pid).map_err(std::io::Error::other)?;
    // SAFETY: an all-zero `siginfo_t` is a valid value for the call to
    // fill.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is valid for writes, and `WNOWAIT` leaves the child
    // waitable, so its pid stays reserved for the later `wait` while
    // SIGCHLD keeps its default disposition without `SA_NOCLDWAIT`.
    let waited = unsafe {
        libc::waitid(
            libc::P_PID,
            id,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if waited != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `waitid` returned 0 and filled `info` for a `P_PID` wait.
    Ok(unsafe { info.si_pid() } != 0)
}

/// Runs `command` to its exit, at most `wait`, reading at most `bound`
/// bytes of each output stream.
///
/// # Errors
///
/// A failed spawn or wait, a reader thread that the operating system
/// refuses, a child that outlives `wait` or meets `halt`, output pipes
/// that stay open 5 seconds after the child exits, or a stream longer
/// than `bound`. The 5 seconds start when the child exits
/// and run past `wait` and `halt`. The message names `name`.
pub fn run(
    name: &str,
    command: &mut Command,
    wait: Duration,
    bound: u64,
    halt: Halt,
) -> Result<Output, String> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    crate::child::die_with_parent(command, libc::SIGKILL);
    let mut child = command
        .spawn()
        .map_err(|error| format!("{name} did not start: {error}"))?;
    let pid = child.id();
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    // A call without both readers ends as a late child's does: the group
    // is killed, the child reaped, and the reader that did start kept.
    let unread = |child: &mut Child, started: Option<JoinHandle<()>>, error: std::io::Error| {
        kill_group(pid);
        let _ = child.wait();
        keep_late(started);
        format!("{name} got no thread to read its output: {error}")
    };
    let (out, out_reader) = match reader(stdout, bound) {
        Ok(started) => started,
        Err(error) => return Err(unread(&mut child, None, error)),
    };
    let (err, err_reader) = match reader(stderr, bound) {
        Ok(started) => started,
        Err(error) => return Err(unread(&mut child, Some(out_reader), error)),
    };
    let readers = [out_reader, err_reader];
    let deadline = Instant::now().checked_add(wait);
    let ended = loop {
        match exited(pid) {
            Ok(true) => break Ok(()),
            Ok(false) if halt.halted() => {
                break Err(match halt {
                    Halt::OnStop => format!("{name} stopped at a stop request"),
                    Halt::At(_) => format!("{name} reached its time limit"),
                });
            }
            Ok(false) if deadline.is_some_and(|deadline| Instant::now() >= deadline) => {
                break Err(format!("{name} outlived {} seconds", wait.as_secs()));
            }
            Ok(false) => std::thread::sleep(POLL),
            Err(error) => break Err(format!("waiting for {name}: {error}")),
        }
    };
    if let Err(error) = ended {
        kill_group(pid);
        let _ = child.wait();
        keep_late(readers);
        return Err(error);
    }
    let drained = Instant::now() + DRAIN;
    let mut streams = Vec::new();
    for receiver in [out, err] {
        let left = drained.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(left) {
            Ok(bytes) => streams.push(bytes),
            Err(_) => {
                kill_group(pid);
                let _ = child.wait();
                keep_late(readers);
                return Err(format!("{name} left a process holding its output"));
            }
        }
    }
    // Both readers have sent their bytes and are ending, so each join waits
    // only for a thread's exit.
    for reader in readers {
        let _ = reader.join();
    }
    kill_group(pid);
    let status = child
        .wait()
        .map_err(|error| format!("waiting for {name}: {error}"))?;
    let code = status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0));
    let stderr = streams.pop().unwrap_or_default();
    let stdout = streams.pop().unwrap_or_default();
    for (stream, bytes) in [("output", &stdout), ("error output", &stderr)] {
        if bytes.len() as u64 > bound {
            return Err(format!(
                "{name} printed more than {bound} bytes of {stream}"
            ));
        }
    }
    Ok(Output {
        code,
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::time::{Duration, Instant};

    use super::{Halt, LATE, keep_late, run};
    use kept_threads::detaches::detaches;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    /// A call that has both streams joins its two readers, and a call that
    /// returns at its deadline keeps them: the calling thread detaches no
    /// thread in either.
    #[test]
    fn a_call_detaches_no_reader_thread() {
        let before = detaches();
        let output = run(
            "sh",
            &mut shell("echo out; echo err >&2"),
            Duration::from_secs(10),
            64,
            Halt::OnStop,
        )
        .expect("it runs");
        assert_eq!(output.stdout, b"out\n");
        assert_eq!(detaches() - before, 0);
        let late = run(
            "sh",
            &mut shell("sleep 30"),
            Duration::from_millis(200),
            64,
            Halt::OnStop,
        )
        .expect_err("a late child");
        assert!(late.contains("outlived"), "{late}");
        assert_eq!(detaches() - before, 0);
    }

    /// The counter the cases of this executable read counts here: a handle
    /// that drops unjoined counts once for the thread that drops it, and a
    /// joined one for none. Without this, a count of zero would also be
    /// what an executable reads whose calls reach the C library directly.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn a_dropped_handle_counts_once_for_its_dropper_and_a_joined_one_never() {
        kept_threads::detaches::assert_counts_a_thread();
    }

    /// `keep_late` keeps the reader that still runs and joins the kept
    /// reader that has finished: the calling thread detaches neither, the
    /// list holds the first, and it no longer holds the second.
    #[test]
    fn a_kept_reader_stays_while_it_runs_and_is_joined_once_it_has_finished() {
        let held = |thread: std::thread::ThreadId| LATE.holds(thread);
        let (release, holds) = std::sync::mpsc::channel::<()>();
        let running = std::thread::spawn(move || {
            let _ = holds.recv_timeout(Duration::from_secs(10));
        });
        let ended = std::thread::spawn(|| ());
        let until = Instant::now() + Duration::from_secs(10);
        while !ended.is_finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(ended.is_finished());
        let (runs, done) = (running.thread().id(), ended.thread().id());
        let before = detaches();
        keep_late([running, ended]);
        assert_eq!(detaches() - before, 0);
        assert!(held(runs));
        assert!(!held(done));
        drop(release);
    }

    /// This executable refuses a thread start: an armed refusal lets the
    /// starts before it pass and refuses one start of the arming thread.
    /// Without this, a case that refuses a start would read a start that
    /// succeeded in an executable whose starts reach the C library
    /// directly.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn an_armed_refusal_refuses_one_start_of_the_arming_thread() {
        kept_threads::starts::assert_refuses_a_start();
    }

    /// A reader thread that the operating system refuses ends the call
    /// with an error under the child's name, for the first reader and for
    /// the second. By then the child is killed and reaped, so its pid
    /// names no process, and the calling thread has detached no thread:
    /// the reader that did start is kept.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn a_refused_reader_thread_ends_the_call_with_the_child_reaped_and_no_thread_detached() {
        for passed in [0, 1] {
            let written = std::env::temp_dir().join(format!(
                "sim-host-capture-pid-{}-{passed}",
                std::process::id()
            ));
            let _ = std::fs::remove_file(&written);
            let pid = {
                let written = written.clone();
                move || std::fs::read_to_string(&written).unwrap_or_default()
            };
            // The refusal waits for the child's pid, so the child is
            // running when the call learns that it has no reader.
            let awaited = pid.clone();
            kept_threads::starts::refuse_start_after(passed, move || {
                let until = Instant::now() + Duration::from_secs(10);
                while !awaited().ends_with('\n') && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(1));
                }
            });
            let before = detaches();
            let refused = run(
                "sh",
                &mut shell(&format!("echo $$ > {}; exec sleep 30", written.display())),
                Duration::from_secs(30),
                64,
                Halt::OnStop,
            )
            .expect_err("a call without a reader");
            assert!(
                refused.starts_with("sh got no thread to read its output"),
                "{refused}"
            );
            assert_eq!(detaches() - before, 0, "after {passed} started readers");
            let pid: libc::pid_t = pid().trim().parse().expect("the child wrote its pid");
            // SAFETY: signal 0 sends nothing; the call only reports whether
            // `pid` names a process.
            let found = unsafe { libc::kill(pid, 0) };
            assert_eq!(
                (found, std::io::Error::last_os_error().raw_os_error()),
                (-1, Some(libc::ESRCH)),
                "the child is killed and reaped after {passed} started readers"
            );
            let _ = std::fs::remove_file(&written);
        }
    }

    #[test]
    fn a_child_ends_by_its_deadline_its_halt_or_its_output_bound() {
        let output = run(
            "sh",
            &mut shell("echo out; echo err >&2; exit 3"),
            Duration::from_secs(10),
            64,
            Halt::OnStop,
        )
        .expect("it runs");
        assert_eq!(output.code, 3);
        assert_eq!(output.stdout, b"out\n");
        assert_eq!(output.reason(), "err");
        let marker = std::env::temp_dir()
            .canonicalize()
            .expect("the temporary directory")
            .join(format!("sim-host-capture-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let started = Instant::now();
        let late = run(
            "sh",
            &mut shell(&format!("(sleep 1; touch {}) & sleep 30", marker.display())),
            Duration::from_millis(200),
            64,
            Halt::OnStop,
        )
        .expect_err("a late child");
        assert!(late.contains("outlived"), "{late}");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the leader was killed"
        );
        std::thread::sleep(Duration::from_secs(2));
        assert!(!marker.exists(), "the whole group was killed");
        let halted = run(
            "sh",
            &mut shell("sleep 30"),
            Duration::from_secs(30),
            64,
            Halt::At(Instant::now()),
        )
        .expect_err("a halted child");
        assert!(halted.contains("time limit"), "{halted}");
        let before = detaches();
        let held = run(
            "sh",
            &mut shell(&format!("(sleep 7; touch {}) & exit 0", marker.display())),
            Duration::from_secs(30),
            64,
            Halt::OnStop,
        )
        .expect_err("a child whose descendant holds its output");
        assert!(held.contains("holding its output"), "{held}");
        assert_eq!(detaches() - before, 0, "the readers' handles are kept");
        std::thread::sleep(Duration::from_secs(3));
        assert!(!marker.exists(), "the holder was killed");
        let detached = run(
            "sh",
            &mut shell(&format!(
                "(sleep 1; touch {}) >/dev/null 2>&1 & exit 0",
                marker.display()
            )),
            Duration::from_secs(30),
            64,
            Halt::OnStop,
        )
        .expect("a leader that exits with its descendant's output redirected");
        assert_eq!(detached.code, 0);
        std::thread::sleep(Duration::from_secs(2));
        assert!(
            !marker.exists(),
            "the descendant left in the group was killed"
        );
        let loud = run(
            "sh",
            &mut shell("head -c 200000 /dev/zero >&2; echo {}"),
            Duration::from_secs(10),
            1024,
            Halt::OnStop,
        )
        .expect_err("a child past its bound");
        assert!(
            loud.contains("more than 1024 bytes of error output"),
            "{loud}"
        );
    }
}
