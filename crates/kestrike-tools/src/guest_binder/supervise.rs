//! QEMU leads a session whose group id stays reserved until the group's last signal. The
//! supervisor trusts the run directory and judges only the console text delivered after a flush.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, PipeReader};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::{
    CONSOLE_BYTES, Kind, Outcome, REPORT_BOUND, Record, Stop, exit_code, exit_value, kind,
    line_report, log_console, ready_facts, summary_line,
};
use crate::json::Value;
use crate::process::{self, GroupStop, GroupStopped, Interrupt, Leader};
use crate::python;
use crate::text::Text;

pub(super) const READER_WAIT: Duration = Duration::from_secs(10);
pub(super) const LINE_WAIT: Duration = Duration::from_millis(100);

/// The caller takes both durations and the record's whole-second bounds from the same checked
/// inputs. Both deadlines count from before the log open and exclude host suspend time.
/// Cleanup can extend the call past `deadline`. `ids` identifies the namespace witnesses
/// required for a passing transcript.
pub struct Supervision<'a> {
    pub handshake: Duration,
    pub deadline: Duration,
    pub ids: &'a [Text],
    pub interrupt: &'a Interrupt,
}

type Drain = (bool, io::Result<()>, Arc<File>);

pub(super) struct Completion {
    result: Receiver<Drain>,
    accepting: Arc<Mutex<bool>>,
}

impl Completion {
    pub(super) fn pair() -> (impl FnOnce(Drain) -> Result<(), Drain>, Self) {
        let (done, result) = mpsc::channel();
        let accepting = Arc::new(Mutex::new(true));
        let gate = accepting.clone();
        let publish = move |drain| {
            let open = gate.lock().unwrap();
            if *open {
                done.send(drain).map_err(|e| e.0)
            } else {
                Err(drain)
            }
        };
        (publish, Self { result, accepting })
    }

    pub(super) fn wait(&self, bound: Duration) -> Result<Drain, RecvTimeoutError> {
        match self.result.recv_timeout(bound) {
            Err(RecvTimeoutError::Timeout) => {
                // The gate orders cancellation against publication. A queued result belongs to
                // the supervisor; once the gate closes, the reader retains the file.
                *self.accepting.lock().unwrap() = false;
                self.result
                    .try_recv()
                    .map_err(|_| RecvTimeoutError::Timeout)
            }
            other => other,
        }
    }
}

pub(super) struct Reader {
    pub(super) lines: Receiver<String>,
    pub(super) end: Completion,
}

type ReaderStart<'a> = dyn Fn(Arc<PipeReader>, Arc<File>, usize) -> io::Result<Reader> + 'a;
type StopGroup<'a> = dyn Fn(&mut Child, &GroupStop<'_>) -> io::Result<GroupStopped> + 'a;

pub(super) struct Settings<'a> {
    pub(super) grace: Duration,
    pub(super) limit: usize,
    pub(super) reader: &'a ReaderStart<'a>,
    pub(super) at_grace: &'a dyn Fn(&Interrupt),
    pub(super) stop: &'a StopGroup<'a>,
    /// `left` checks the leader's state during the grace period after the console closes.
    pub(super) left: &'a dyn Fn(u32, Duration) -> io::Result<Leader>,
    /// `group` returns the process group ID that `getpgid(2)` reports for the PID.
    pub(super) group: &'a dyn Fn(u32) -> io::Result<u32>,
}

pub(super) const NORMAL: Settings<'static> = Settings {
    grace: Duration::from_secs(10),
    limit: CONSOLE_BYTES,
    reader: &read_console,
    at_grace: &|_| {},
    stop: &process::stop_group,
    left: &grace_read,
    group: &group_of,
};

fn grace_read(pid: u32, grace: Duration) -> io::Result<Leader> {
    process::leader_left_within(pid, grace, process::POLL, &|| false)
}

fn group_of(pid: u32) -> io::Result<u32> {
    let id = libc::pid_t::try_from(pid).map_err(io::Error::other)?;
    // SAFETY: `getpgid` takes an integer argument and accesses no caller memory.
    let group = unsafe { libc::getpgid(id) };
    u32::try_from(group).map_err(|_| io::Error::last_os_error())
}

fn console(dir: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(dir.join("console.log"))?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("console.log is not a regular file"));
    }
    file.set_len(0)?;
    Ok(file)
}

fn start(argv: &[OsString]) -> Result<(Child, PipeReader), Stop> {
    let resource = |e: io::Error| Stop::resource(&e);
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| Stop::resource(&"missing QEMU program"))?;
    process::refuse_ignored_sigchld().map_err(Stop::rejected)?;
    let (input, output) = io::pipe().map_err(resource)?;
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(output.try_clone().map_err(resource)?)
        .stderr(output);
    process::session(&mut command);
    process::exec_last(&mut command, process::Environment::Inherited).map_err(resource)?;
    Ok((command.spawn().map_err(resource)?, input))
}

fn read_console(input: Arc<PipeReader>, log: Arc<File>, limit: usize) -> io::Result<Reader> {
    let (send, lines) = mpsc::channel();
    let (publish, end) = Completion::pair();
    thread::Builder::new().spawn(move || {
        let mut following = true;
        let result = log_console(&*input, &*log, limit, |part| {
            if following {
                following = send.send(part.trim_end_matches('\n').to_owned()).is_ok();
            }
        });
        let (cut, read) = result;
        let _ = publish((cut, read, log));
        drop(send);
    })?;
    Ok(Reader { lines, end })
}

fn observe(record: &mut Record, line: &str) {
    if record.summary.len() < 4 && summary_line(line) {
        record.summary.push(line.to_owned());
    }
    let Some(report) = line_report(line) else {
        return;
    };
    match kind(report, record.ready.is_some()) {
        Kind::Ready => record.ready = Some(ready_facts(report).to_owned()),
        Kind::Exit => {
            record.exit_reports = record.exit_reports.saturating_add(1);
            record.guest_exit = if record.exit_reports == 1 {
                exit_value(exit_code(report))
            } else {
                None
            };
        }
        Kind::Report if record.reports.len() < REPORT_BOUND => {
            record.reports.push(report.to_owned())
        }
        Kind::Report => record.reports_overflow = true,
    }
}

fn record_status(record: &mut Record, status: io::Result<ExitStatus>) -> io::Result<()> {
    record.qemu_reaped = Some(false);
    let status = status?;
    if status.code().is_none() && status.signal().is_none() {
        return Err(io::Error::other("QEMU reported a nonterminal wait status"));
    }
    record.qemu_exit = Some(process::exit_code(status));
    record.qemu_reaped = Some(true);
    Ok(())
}

fn stopped(child: &mut Child, settings: &Settings, record: &mut Record) -> Result<(), Stop> {
    let policy = GroupStop::new(settings.grace, None, None, process::POLL);
    let error = match (settings.stop)(child, &policy) {
        Ok(GroupStopped::Reaped(status)) => {
            return record_status(record, Ok(status)).map_err(|e| Stop::resource(&e));
        }
        Ok(GroupStopped::Running) => io::Error::other("QEMU is still running"),
        Ok(GroupStopped::ReapedElsewhere) => {
            record.qemu_reaped = Some(false);
            return Err(Stop::resource(&"QEMU was reaped elsewhere"));
        }
        Err(error) => error,
    };
    let status = child.try_wait().and_then(|status| match status {
        Some(status) => Ok(status),
        None => child.kill().and_then(|()| child.wait()),
    });
    match record_status(record, status) {
        Ok(()) => Err(Stop::resource(&error)),
        Err(cleanup) => Err(Stop::resource(&format_args!(
            "{error}; settling QEMU: {cleanup}"
        ))),
    }
}

impl Supervision<'_> {
    /// Success carries the loop outcome or the completed transcript's judgment. Signaling
    /// each group member requires permission for that member. The reap describes the leader alone.
    /// A pre-start interruption leaves the log and record untouched. The log truncates a regular
    /// file in place, including its other hard links. A failed spawn can leave the log empty.
    ///
    /// The caller gives this run sole wait rights to its child and keeps SIGCHLD at a disposition
    /// that preserves wait status. A caller that needs file-size errors to return catches or
    /// ignores SIGXFSZ. QEMU starts with SIGINT, SIGTERM and SIGHUP unblocked. For each of these,
    /// a caught signal takes its default disposition in QEMU and an ignored signal stays ignored.
    /// The child runs untraced: a trace stop can fill the handle's status cache while the child
    /// still lives. Each attempt needs a fresh `record`, a trusted directory and a log inode
    /// distinct from every active reader's log, including hard-link aliases: a
    /// reader pending after its ten-second wait retains the pipe and log, can write after return,
    /// and leaves the record's console fields unset.
    ///
    /// # Errors
    ///
    /// A resource or console failure refuses the run. EOF and reader I/O errors start the
    /// leader's grace. A leader still running at expiry returns a deadline or interruption stop.
    /// A failed settlement can leave the leader running with `qemu_reaped` false and no exit.
    pub fn supervise(
        &self,
        argv: &[OsString],
        dir: &Path,
        record: &mut Record,
    ) -> Result<Outcome, Stop> {
        self.run(argv, dir, record, &NORMAL)
    }

    pub(super) fn follow(
        &self,
        lines: &Receiver<String>,
        start: Instant,
        record: &mut Record,
    ) -> Option<Outcome> {
        loop {
            if self.interrupt.recorded().is_some() {
                return Some(Outcome::Interrupted);
            }
            if let Some(code) = self.expiry(start.elapsed(), record.ready.is_some()) {
                return Some(code);
            }
            match lines.recv_timeout(LINE_WAIT) {
                Ok(line) => observe(record, &line),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    pub(super) fn expiry(&self, elapsed: Duration, ready: bool) -> Option<Outcome> {
        if !ready && elapsed > self.handshake {
            Some(Outcome::Handshake)
        } else if elapsed > self.deadline {
            Some(Outcome::Deadline)
        } else {
            None
        }
    }

    /// The returned flag is false where the leader is gone from this process's hold: a read state
    /// of `Reaped`, or a failed read behind which `getpgid` of `pid` returns a group other than
    /// `pid`, since QEMU leads its own group.
    fn closed(&self, pid: u32, settings: &Settings) -> (Result<(), Stop>, bool) {
        (settings.at_grace)(self.interrupt);
        match (settings.left)(pid, settings.grace) {
            Ok(Leader::Exited) => (Ok(()), true),
            Ok(Leader::Reaped) => (Ok(()), false),
            Ok(Leader::Running) => (
                Err(Stop::new(
                    if self.interrupt.recorded().is_some() {
                        Outcome::Interrupted
                    } else {
                        Outcome::Deadline
                    },
                    format!(
                        "QEMU outlived the {}-second grace period after the console closed",
                        settings.grace.as_secs_f64()
                    ),
                )),
                true,
            ),
            Err(error) => {
                let other = (settings.group)(pid).is_ok_and(|group| group != pid);
                (Err(Stop::resource(&error)), !other)
            }
        }
    }

    pub(super) fn run(
        &self,
        argv: &[OsString],
        dir: &Path,
        record: &mut Record,
        settings: &Settings,
    ) -> Result<Outcome, Stop> {
        if self.interrupt.recorded().is_some() {
            return Ok(Outcome::Interrupted);
        }
        let began = Instant::now();
        let log = console(dir).map_err(|e| Stop::resource(&e))?;
        let (mut child, pipe) = match start(argv) {
            Ok(pair) => pair,
            Err(stop) => {
                crate::fixtures::close(log).map_err(|e| Stop::resource(&e))?;
                return Err(stop);
            }
        };
        record.qemu_pid = Some(child.id());
        let pipe = Arc::new(pipe);
        let log = Arc::new(log);
        let mut held = true;
        let (mut outcome, end, mut completed_log) =
            match (settings.reader)(pipe.clone(), log.clone(), settings.limit) {
                Err(error) => (
                    Err(Stop::rejected(format!(
                        "the host refused the console reader: {error}"
                    ))),
                    None,
                    Some(log),
                ),
                Ok(Reader { lines, end }) => {
                    drop(log);
                    let code = self.follow(&lines, began, record);
                    drop(lines);
                    let outcome = match code {
                        Some(code) => Ok(Some(code)),
                        None => {
                            let (closed, kept) = self.closed(child.id(), settings);
                            held = kept;
                            closed.map(|()| None)
                        }
                    };
                    (outcome, Some(end), None)
                }
            };
        let stop = if held {
            stopped(&mut child, settings, record)
        } else {
            record.qemu_reaped = Some(false);
            Err(Stop::resource(&"QEMU was reaped elsewhere"))
        };
        // The supervisor's reader keeps QEMU's writes valid during group cleanup.
        drop(pipe);
        if let Some(end) = end {
            match end.wait(READER_WAIT) {
                Ok((cut, result, log)) => {
                    completed_log = Some(log);
                    record.console_truncated = cut;
                    record.console_error = result.err().map(|error| error.to_string());
                }
                Err(RecvTimeoutError::Disconnected) => {
                    outcome = outcome.and(Err(Stop::rejected(
                        "the console reader ended without a result",
                    )));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        record.seconds = Some(seconds(began.elapsed()));
        let close = completed_log.map_or(Ok(()), |log| {
            let log = Arc::try_unwrap(log)
                .map_err(|_| io::Error::other("completed console log is still shared"))?;
            crate::fixtures::close(log)
        });
        stop?;
        self.finish(close, outcome, record)
    }

    pub(super) fn finish(
        &self,
        close: io::Result<()>,
        outcome: Result<Option<Outcome>, Stop>,
        record: &Record,
    ) -> Result<Outcome, Stop> {
        close.map_err(|e| Stop::resource(&e))?;
        let code = outcome?;
        if let Some(error) = &record.console_error {
            return Err(Stop::rejected(format!(
                "the console log refused a write: {error}"
            )));
        }
        Ok(code.unwrap_or_else(|| {
            if self.interrupt.recorded().is_some() {
                Outcome::Interrupted
            } else {
                record.judge(self.ids)
            }
        }))
    }
}

pub(super) fn seconds(elapsed: Duration) -> f64 {
    let Some(Value::Float(s)) = python::round(&Value::Float(elapsed.as_secs_f64()), 3) else {
        unreachable!("rounding a float gives a float")
    };
    s
}
