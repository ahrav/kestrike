//! [`judge`] judges a launch's lane receipt in this process with [`judge_launch`], whose registry
//! check over the manifest's `profiles` uses the sole child that [`registry_rows_recorded`] runs
//! under the caller's record and the judgment's limit.
//!
//! [`judge_launch`] runs on a thread of its own. The calling thread waits for it one [`SLICE`] at a
//! time and reads the record and the clock in each turn, so a signal or the limit ends the wait
//! while the judgment is still running.

use std::fmt;
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use crate::environ::Environ;
use crate::hardware_host::{Checked, registry_rows_recorded};
use crate::hardware_lane::{self, LaunchError, judge_launch};
use crate::host_stop::{Interrupted, Record, SLICE};
use crate::json::{self, Value};
use crate::text::Text;

/// The stack of the judgment's thread: 8 MiB, the default stack limit of a Linux process's first
/// thread. A receipt and a manifest nested to [`json::MAX_DEPTH`] levels, the reader's depth
/// bound, require at most 256 KiB of stack to judge at optimization level 1.
const STACK: usize = 8 << 20;

/// A message from the judgment's thread to [`judge_at`].
enum Step {
    /// The manifest's `profiles`. The thread waits for [`judge_at`] to admit them.
    Registry(Value),
    Judged(Judged),
}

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

/// `judge` calls [`judge_at`] with the monotonic clock. A worker thread that `judge` leaves
/// running at a signal or at the limit owns its copies of the manifest's path, the receipt and
/// the identity, and ends at its next message or when the process exits.
///
/// # Errors
///
/// `judge` propagates [`Interrupted`] when a read of `record` raises a signal.
pub fn judge(record: &mut Record<'_>, judgment: &Judgment<'_>) -> Result<Judged, Interrupted> {
    judge_at(record, judgment, Instant::now)
}

/// `judge_at` reads `record` and then the clock `now`. Under a `limit` of zero it returns the
/// timeout message before starting a worker. Otherwise it starts a thread that parses its own
/// copy of the receipt as UTF-8 JSON and runs [`judge_launch`] with its own copies of the
/// manifest's path and the launch's identity. Each turn, `judge_at` waits at most one [`SLICE`]
/// for the thread's next message, then reads `record`, then reads `now`:
///
/// - When the thread ended with no result, `judge_at` joins it and resumes its panic.
/// - When `now` is at least `limit` past its initial reading, `judge_at` returns
///   [`Judged::Unjudged`] with the hardware judge's timeout message for `limit`, whatever message
///   the turn took.
/// - For the manifest's profiles, `judge_at` calls [`registry_rows_recorded`] on the calling
///   thread with `record`, `environ`, `left`, `top`, and `&profiles`, where `left` is the time
///   remaining at the turn's reading of `now`; the registry's own timeout message names `left`.
///   On refusal or fault, `judge_at` returns [`Judged::Unjudged`] with the registry's sentence;
///   an admission lets the thread go on.
/// - For the thread's result, `judge_at` returns the reasons, or [`Judged::Unjudged`] with the
///   parse error's sentence, the manifest error's sentence or the fault text.
///
/// After spawning the worker, `judge_at` can return while the worker is still running. The worker
/// detects channel closure at its next message and ends. The worker owns its copies of the
/// manifest path and identity. After parsing succeeds, the worker drops `bytes`. During the
/// manifest read, the worker holds the parsed receipt and the manifest's descriptor.
///
/// # Errors
///
/// [`Interrupted`] carries the signal that a read of `record` raised, in `judge_at` or in the
/// registry check.
pub fn judge_at(
    record: &mut Record<'_>,
    judgment: &Judgment<'_>,
    mut now: impl FnMut() -> Instant,
) -> Result<Judged, Interrupted> {
    record.read()?;
    let begun = now();
    let limit = judgment.limit;
    if limit.is_zero() {
        return Ok(outlasted(limit));
    }
    let (steps, stepped) = mpsc::channel();
    let (admits, admitted) = mpsc::channel::<()>();
    let bytes = judgment.receipt.to_vec();
    let manifest = judgment.hardware_manifest.to_owned();
    let identity = judgment.identity.clone();
    let judging = move || {
        let judged = parsed(&bytes).map(|receipt| {
            drop(bytes);
            judge_launch(&manifest, &receipt, &identity, |profiles| {
                steps.send(Step::Registry(profiles.clone())).map_err(drop)?;
                admitted.recv().map_err(drop)
            })
        });
        let judged = match judged {
            Err(why) => Judged::Unjudged(why),
            Ok(Ok(reasons)) => Judged::Reasons(reasons),
            Ok(Err(LaunchError::Manifest(error))) => Judged::Unjudged(sentence(&error)),
            Ok(Err(LaunchError::Fault(fault))) => Judged::Unjudged(fault),
            Ok(Err(LaunchError::Registry(()))) => return,
        };
        let _ = steps.send(Step::Judged(judged));
    };
    let worker = match thread::Builder::new().stack_size(STACK).spawn(judging) {
        Ok(worker) => worker,
        Err(error) => {
            return Ok(unjudged(format_args!(
                "the hardware judge's thread did not start: {error}"
            )));
        }
    };
    loop {
        let step = stepped.recv_timeout(SLICE);
        record.read()?;
        let left = limit.saturating_sub(now().saturating_duration_since(begun));
        match step {
            Err(RecvTimeoutError::Disconnected) => {
                if let Err(panic) = worker.join() {
                    std::panic::resume_unwind(panic);
                }
                return Ok(unjudged("the hardware judge's thread ended with no result"));
            }
            _ if left.is_zero() => return Ok(outlasted(limit)),
            Ok(Step::Judged(judged)) => return Ok(judged),
            Ok(Step::Registry(profiles)) => {
                let (environ, top) = (judgment.environ, judgment.top);
                match registry_rows_recorded(record, environ, left, top, &profiles) {
                    Ok(()) => drop(admits.send(())),
                    Err(Checked::Interrupted(raised)) => return Err(raised),
                    Err(Checked::Refused(said) | Checked::Fault(said)) => {
                        return Ok(Judged::Unjudged(said));
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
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
