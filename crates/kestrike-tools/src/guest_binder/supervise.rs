//! QEMU leads a session whose group id stays reserved until the group's last signal. The
//! supervisor trusts the run directory and judges only the console text delivered after a flush.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, PipeReader};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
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

const READER_WAIT: Duration = Duration::from_secs(10);
const LINE_WAIT: Duration = Duration::from_millis(100);

/// Both deadlines count from the same instant, before the log opens. `ids` names the inventory's
/// namespace cases used to judge a closed console.
pub struct Supervision<'a> {
    pub handshake: Duration,
    pub deadline: Duration,
    pub ids: &'a [Text],
    pub interrupt: &'a Interrupt,
}

pub(super) struct Reader {
    lines: Receiver<String>,
    end: Receiver<(bool, io::Result<()>)>,
}

pub(super) struct Settings {
    pub(super) grace: Duration,
    pub(super) limit: usize,
    pub(super) reader: fn(PipeReader, File, usize) -> io::Result<Reader>,
    pub(super) at_grace: fn(&Interrupt),
    pub(super) stop: fn(&mut Child, &GroupStop<'_>) -> io::Result<GroupStopped>,
}

pub(super) const NORMAL: Settings = Settings {
    grace: Duration::from_secs(10),
    limit: CONSOLE_BYTES,
    reader: read_console,
    at_grace: |_| {},
    stop: process::stop_group,
};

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

fn start(argv: &[OsString]) -> io::Result<(Child, PipeReader)> {
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| io::Error::other("missing QEMU program"))?;
    process::refuse_ignored_sigchld().map_err(io::Error::other)?;
    let (input, output) = io::pipe()?;
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(output);
    let handled = process::handled_set();
    // SAFETY: The forked child owns `handled`. The hook calls only async-signal-safe session and
    // signal operations and reads errno on failure.
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            process::child_defaults(&handled)?;
            process::file_size_signal_default()
        });
    }
    process::exec_last(&mut command, process::Environment::Inherited)?;
    Ok((command.spawn()?, input))
}

fn read_console(input: PipeReader, log: File, limit: usize) -> io::Result<Reader> {
    let (send, lines) = mpsc::channel();
    let (done, end) = mpsc::channel();
    thread::Builder::new().spawn(move || {
        let result = log_console(input, log, limit, |part| {
            let _ = send.send(part.trim_end_matches('\n').to_owned());
        });
        drop(send);
        let _ = done.send(result);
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

fn stopped(child: &mut Child, settings: &Settings, record: &mut Record) -> Result<(), Stop> {
    let policy = GroupStop::new(settings.grace, None, None, process::POLL);
    let error = match (settings.stop)(child, &policy) {
        Ok(GroupStopped::Reaped(status)) => {
            record.qemu_exit = Some(process::exit_code(status));
            record.qemu_reaped = Some(true);
            return Ok(());
        }
        Ok(GroupStopped::Running) => io::Error::other("QEMU is still running"),
        Ok(GroupStopped::ReapedElsewhere) => io::Error::other("QEMU was reaped elsewhere"),
        Err(error) => error,
    };
    let status = child.try_wait().and_then(|status| match status {
        Some(status) => Ok(status),
        None => child.kill().and_then(|()| child.wait()),
    });
    record.qemu_reaped = Some(status.is_ok());
    match status {
        Ok(status) => {
            record.qemu_exit = Some(process::exit_code(status));
            Err(Stop::resource(&error))
        }
        Err(cleanup) => Err(Stop::resource(&format_args!(
            "{error}; settling QEMU: {cleanup}"
        ))),
    }
}

impl Supervision<'_> {
    /// The caller gives this run sole wait rights to its child and keeps SIGCHLD at a disposition
    /// that preserves wait status. A caller that needs file-size errors to return catches or
    /// ignores SIGXFSZ. QEMU starts with SIGINT, SIGTERM and SIGHUP unblocked. For each of these,
    /// a caught signal takes its default disposition in QEMU and an ignored signal stays ignored.
    /// `dir` is the trusted directory of a fresh `record`.
    ///
    /// # Errors
    ///
    /// A resource or console failure refuses the run. A leader that outlives the closed console's
    /// grace returns a stop with the deadline or interruption outcome.
    pub fn supervise(
        &self,
        argv: &[OsString],
        dir: &Path,
        record: &mut Record,
    ) -> Result<Outcome, Stop> {
        self.run(argv, dir, record, &NORMAL)
    }

    fn follow(
        &self,
        lines: &Receiver<String>,
        start: Instant,
        record: &mut Record,
    ) -> Option<Outcome> {
        loop {
            if self.interrupt.recorded().is_some() {
                return Some(Outcome::Interrupted);
            }
            let elapsed = start.elapsed();
            if record.ready.is_none() && elapsed > self.handshake {
                return Some(Outcome::Handshake);
            }
            if elapsed > self.deadline {
                return Some(Outcome::Deadline);
            }
            match lines.recv_timeout(LINE_WAIT) {
                Ok(line) => observe(record, &line),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    fn closed(&self, pid: u32, settings: &Settings) -> Result<Option<Outcome>, Stop> {
        (settings.at_grace)(self.interrupt);
        match process::leader_left_within(pid, settings.grace, process::POLL, &|| false) {
            Ok(Leader::Exited) => Ok(None),
            Ok(Leader::Reaped) => Err(Stop::resource(&"QEMU was reaped elsewhere")),
            Ok(Leader::Running) => Err(Stop::new(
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
            Err(error) => Err(Stop::resource(&error)),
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
        let (mut child, pipe) = start(argv).map_err(|e| Stop::resource(&e))?;
        record.qemu_pid = Some(child.id());
        let reader = (settings.reader)(pipe, log, settings.limit);
        let outcome = match &reader {
            Err(error) => Err(Stop::rejected(format!(
                "the host refused the console reader: {error}"
            ))),
            Ok(reader) => match self.follow(&reader.lines, began, record) {
                Some(code) => Ok(Some(code)),
                None => self.closed(child.id(), settings),
            },
        };
        let stop = stopped(&mut child, settings, record);
        if let Ok(reader) = reader {
            match reader.end.recv_timeout(READER_WAIT) {
                Ok((cut, result)) => {
                    record.console_truncated = cut;
                    record.console_error = result.err().map(|error| error.to_string());
                }
                Err(RecvTimeoutError::Disconnected) => {
                    record.console_error = Some("console reader ended without a result".into())
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        let elapsed = Value::Float(began.elapsed().as_secs_f64());
        let Some(Value::Float(seconds)) = python::round(&elapsed, 3) else {
            unreachable!("rounding a float gives a float")
        };
        record.seconds = Some(seconds);
        stop?;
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
