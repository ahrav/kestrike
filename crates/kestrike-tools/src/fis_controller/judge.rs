use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::command::TOOL;
use crate::environ::{self, Environ};
use crate::hardware_host::{Checked, registry_rows_recorded};
use crate::hardware_lane::{self, LaunchError, judge_launch};
use crate::host_stop::{Delivered, Interrupted, Record, SLICE};
use crate::json::{self, Value};
use crate::process::{
    FIRST_PAUSE, GroupStop, GroupStopped, Leader, leader, refuse_ignored_sigchld, stop_group,
};
use crate::python::returncode;
use crate::text::Text;

/// With `WORD` as the first argument of the controller's command line, [`entry`](super::entry)
/// runs [`child`].
pub(crate) const WORD: &str = "--judge-child-of-the-controller";

/// [`child`] refuses a standard input that does not open with `HANDED`, which [`judge_at`] writes
/// ahead of the receipt.
const HANDED: &[u8] = b"kestrike hardware judge input\n";

/// The child's answer may hold `ANSWER_BASE` bytes and `ANSWER_FACTOR` more for each byte of the
/// receipt and of the identity's text. A reason quotes a value of either through `repr` and JSON
/// with at most 4.5 bytes for each byte it quotes, beside its own words and the manifest's names.
const ANSWER_BASE: usize = 16 << 20;
const ANSWER_FACTOR: usize = 64;

/// [`judge_at`] waits at most `REAP` to reap the child after the group's SIGKILL.
const REAP: Duration = Duration::from_secs(2);

const STOP: GroupStop<'static> = GroupStop::new(Duration::ZERO, None, Some(REAP), SLICE);

#[derive(Clone, Copy)]
pub struct Judgment<'a> {
    pub top: &'a Path,
    pub hardware_manifest: &'a Path,
    pub identity: &'a Value,
    pub receipt: &'a [u8],
    pub limit: Duration,
    pub environ: &'a Environ,
}

impl fmt::Debug for Judgment<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Judgment")
            .field("top", &self.top)
            .field("hardware_manifest", &self.hardware_manifest)
            .field("identity", &self.identity)
            .field("receipt_bytes", &self.receipt.len())
            .field("limit", &self.limit)
            .field("environ_variables", &self.environ.len())
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Judged {
    /// An empty list credits the receipt.
    Reasons(Vec<Text>),
    /// The text describes the failure that prevented [`judge`] from accepting a result.
    Unjudged(Text),
}

/// # Errors
///
/// `judge` propagates [`Interrupted`] when a read of `record` raises a signal.
pub fn judge(
    record: &mut Record<'_>,
    image: &Path,
    judgment: &Judgment<'_>,
) -> Result<Judged, Interrupted> {
    judge_at(record, image, judgment, Instant::now)
}

pub fn judge_at(
    record: &mut Record<'_>,
    image: &Path,
    judgment: &Judgment<'_>,
    mut now: impl FnMut() -> Instant,
) -> Result<Judged, Interrupted> {
    record.read()?;
    let begun = now();
    let judged = if judgment.limit.is_zero() {
        outlasted(judgment.limit)
    } else {
        started(record, image, judgment, begun, &mut now)?
    };
    record.read()?;
    Ok(judged)
}

fn started(
    record: &mut Record<'_>,
    image: &Path,
    judgment: &Judgment<'_>,
    begun: Instant,
    now: &mut dyn FnMut() -> Instant,
) -> Result<Judged, Interrupted> {
    let (mut child, bound) = match spawned(image, judgment) {
        Ok(spawned) => spawned,
        Err(judged) => return Ok(judged),
    };
    let stdout = child.stdout.take().expect("a piped standard output");
    let mut answer = Vec::new();
    let limit = (begun, judgment.limit);
    let waited = waited(record, child.id(), stdout, (&mut answer, bound), limit, now);
    let stopped = stop_group(&mut child, &STOP);
    Ok(ended(waited?, stopped, &answer))
}

/// `spawned` starts the child with three descriptors open across its exec: the memory file that
/// holds [`HANDED`] and the receipt as standard input, the answer's pipe as standard output and the
/// null device as standard error. The child's hook marks every descriptor from 3 up close-on-exec.
fn spawned(image: &Path, judgment: &Judgment<'_>) -> Result<(Child, usize), Judged> {
    if let Err(error) = environ::check(judgment.environ) {
        let reason = format_args!("the registry's check gave no answer: {error}");
        return Err(unjudged(reason));
    }
    if let Err(reason) = refuse_ignored_sigchld() {
        let reason = format_args!("the hardware judge gave no answer: {reason}");
        return Err(unjudged(reason));
    }
    let input = handed(judgment.receipt).map_err(|error| {
        unjudged(format_args!(
            "the receipt's copy for the hardware judge failed: {error}"
        ))
    })?;
    let (limit, identity) = (judgment.limit, json::text(judgment.identity));
    let mut command = Command::new(image);
    command
        .arg(judgment.top)
        .args([TOOL, WORD])
        .arg(judgment.hardware_manifest)
        .arg(&identity)
        .arg(format!("{}.{:09}", limit.as_secs(), limit.subsec_nanos()))
        .env_clear()
        .process_group(0)
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    environ::give(&mut command, judgment.environ);
    // SAFETY: the hook runs in the forked child before `exec`. It calls `close_range`, an
    // async-signal-safe system call that takes integers, and on its failure reads `errno` through
    // `io::Error::last_os_error`.
    unsafe {
        command.pre_exec(|| {
            if libc::close_range(
                3,
                libc::c_uint::MAX,
                libc::CLOSE_RANGE_CLOEXEC.cast_signed(),
            ) == -1
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command
        .spawn()
        .map_err(|error| unjudged(format_args!("the hardware judge did not start: {error}")))?;
    let bound = (judgment.receipt.len().saturating_add(identity.len()))
        .saturating_mul(ANSWER_FACTOR)
        .saturating_add(ANSWER_BASE);
    Ok((child, bound))
}

fn ended(waited: Option<Judged>, stopped: io::Result<GroupStopped>, answer: &[u8]) -> Judged {
    match (waited, stopped) {
        (Some(judged), Ok(GroupStopped::Reaped(_))) => judged,
        (None, Ok(GroupStopped::Reaped(status))) => answered(answer, status),
        (_, Ok(GroupStopped::Running)) => unjudged(format_args!(
            "the hardware judge outlived the reap's {REAP:?} behind its group's SIGKILL"
        )),
        (_, Ok(GroupStopped::ReapedElsewhere)) => {
            unjudged("another waiter reaped the hardware judge")
        }
        (_, Err(error)) => unjudged(format_args!(
            "the hardware judge's group was not stopped: {error}"
        )),
    }
}

/// `waited` returns `Ok(None)` once `stdout` has reached its end and the leader has exited or been
/// reaped with `answer` within `bound` and time left, `Err` for a signal `record` raised, and
/// `Ok(Some(judged))` for each other end.
fn waited(
    record: &mut Record<'_>,
    pid: u32,
    mut stdout: ChildStdout,
    (answer, bound): (&mut Vec<u8>, usize),
    (begun, limit): (Instant, Duration),
    now: &mut dyn FnMut() -> Instant,
) -> Result<Option<Judged>, Interrupted> {
    let fault = |error: io::Error| {
        let reason = format_args!("the hardware judge gave no answer: {error}");
        Ok(Some(unjudged(reason)))
    };
    if let Err(error) = nonblocking(&stdout) {
        return fault(error);
    }
    let (mut pause, mut ended) = (FIRST_PAUSE, false);
    loop {
        let read = if ended {
            Ok(true)
        } else {
            drained(&mut stdout, answer, bound)
        };
        let state = leader(pid);
        record.read()?;
        let left = limit.saturating_sub(now().saturating_duration_since(begun));
        if left.is_zero() {
            return Ok(Some(outlasted(limit)));
        }
        ended = match read {
            Ok(ended) => ended,
            Err(error) => return fault(error),
        };
        match state {
            Err(error) => return fault(error),
            Ok(_) if answer.len() > bound => {
                let reason = format_args!("the hardware judge's answer passed {bound} bytes");
                return Ok(Some(unjudged(reason)));
            }
            Ok(Leader::Exited | Leader::Reaped) if ended => return Ok(None),
            Ok(_) => {}
        }
        thread::sleep(pause.min(left));
        pause = (pause * 2).min(SLICE);
    }
}

/// `drained` returns true once a read of `stdout` returns 0 bytes, and false once a read would
/// block or `answer` holds more than `bound` bytes.
fn drained(stdout: &mut ChildStdout, answer: &mut Vec<u8>, bound: usize) -> io::Result<bool> {
    let mut chunk = [0; 8192];
    while answer.len() <= bound {
        match stdout.read(&mut chunk) {
            Ok(0) => return Ok(true),
            Ok(read) => answer.extend_from_slice(&chunk[..read]),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

fn nonblocking(stdout: &ChildStdout) -> io::Result<()> {
    let fd = stdout.as_raw_fd();
    // SAFETY: `stdout` holds `fd` open across both `fcntl` calls, and each takes integers alone.
    let set = unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        flags != -1 && libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) != -1
    };
    if set {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn handed(receipt: &[u8]) -> io::Result<File> {
    // SAFETY: `memfd_create` reads the NUL-terminated literal name, which outlives the call.
    let fd = unsafe { libc::memfd_create(c"kestrike-judge".as_ptr(), libc::MFD_CLOEXEC) };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is the open descriptor that `memfd_create` returned, and `input` owns it alone.
    let mut input = unsafe { File::from_raw_fd(fd) };
    input.write_all(HANDED)?;
    input.write_all(receipt)?;
    input.rewind()?;
    Ok(input)
}

fn answered(answer: &[u8], status: ExitStatus) -> Judged {
    let code = returncode(status);
    if code != 0 {
        return unjudged(format_args!("the hardware judge exited {code}"));
    }
    let read = std::str::from_utf8(answer)
        .ok()
        .and_then(|answer| json::parse(answer).ok());
    let reasons = match read {
        Some(Value::String(why)) => return Judged::Unjudged(why),
        Some(Value::Array(items)) => items
            .into_iter()
            .map(|item| match item {
                Value::String(reason) => Some(reason),
                _ => None,
            })
            .collect(),
        _ => None,
    };
    reasons.map_or_else(
        || unjudged("the hardware judge's answer holds neither its reasons nor its sentence"),
        Judged::Reasons,
    )
}
pub(crate) fn child(
    top: &Path,
    words: &[OsString],
    environ: &Environ,
    (out, err): (&mut dyn Write, &mut dyn Write),
    delivered: &Delivered,
) -> u8 {
    let started = Instant::now();
    let Some((manifest, identity, limit, receipt)) = input(words) else {
        let _ = writeln!(err, "{TOOL}: {WORD} takes the controller's input alone");
        return 2;
    };
    let mut record = Record::new(delivered);
    let judged = parsed(&receipt).map(|receipt| {
        judge_launch(manifest, &receipt, &identity, |profiles| {
            let left = limit.saturating_sub(started.elapsed());
            registry_rows_recorded(&mut record, environ, left, top, profiles)
        })
    });
    let answer = match judged {
        Err(why) | Ok(Err(LaunchError::Fault(why))) => Value::String(why),
        Ok(Ok(reasons)) => Value::Array(reasons.into_iter().map(Value::String).collect()),
        Ok(Err(LaunchError::Manifest(error))) => Value::String(sentence(&error)),
        Ok(Err(LaunchError::Registry(Checked::Refused(said) | Checked::Fault(said)))) => {
            Value::String(said)
        }
        Ok(Err(LaunchError::Registry(Checked::Interrupted(raised)))) => {
            Value::String(Text::from(raised.to_string()))
        }
    };
    let written = out.write_all(json::text(&answer).as_bytes());
    u8::from(written.and_then(|()| out.flush()).is_err())
}

fn input(words: &[OsString]) -> Option<(&Path, Value, Duration, Vec<u8>)> {
    let [manifest, identity, limit] = words else {
        return None;
    };
    let (seconds, nanoseconds) = limit.to_str()?.split_once('.')?;
    let limit = Duration::from_secs(seconds.parse().ok()?)
        .checked_add(Duration::from_nanos(nanoseconds.parse().ok()?))?;
    let identity = json::parse(identity.to_str()?).ok()?;
    let held = fs::read_link("/proc/self/fd/0").ok()?;
    let mut bytes = Vec::new();
    if held != Path::new("/memfd:kestrike-judge (deleted)")
        || io::stdin().lock().read_to_end(&mut bytes).is_err()
        || !bytes.starts_with(HANDED)
    {
        return None;
    }
    bytes.drain(..HANDED.len());
    Some((Path::new(manifest), identity, limit, bytes))
}

fn unjudged(words: impl fmt::Display) -> Judged {
    Judged::Unjudged(Text::from(words.to_string()))
}

fn outlasted(limit: Duration) -> Judged {
    unjudged(format_args!(
        "the hardware judge gave no answer: timed out after {limit:?}"
    ))
}

fn parsed(receipt: &[u8]) -> Result<Value, Text> {
    let text = std::str::from_utf8(receipt)
        .map_err(|error| Text::from(format!("the lane receipt is no UTF-8: {error}")))?;
    json::parse(text).map_err(|error| Text::from(format!("the lane receipt is no JSON: {error}")))
}

fn sentence(error: &hardware_lane::Error) -> Text {
    error
        .sentence()
        .cloned()
        .unwrap_or_else(|| Text::from(error.to_string()))
}
