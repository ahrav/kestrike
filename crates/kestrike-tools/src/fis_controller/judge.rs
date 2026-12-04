//! [`judge`] judges a launch's lane receipt in this process with [`judge_launch`], whose registry
//! check over the manifest's `profiles` uses the sole child that [`registry_rows_recorded`] runs
//! under the caller's record and the judgment's limit.
//!
//! Receipt evaluation runs to completion on the calling thread, so [`judge`] returns
//! [`Judged::Unjudged`] before the registry check when the receipt's event count exceeds
//! [`EVENTS`] and replaces [`Judged::Reasons`] that arrive at or after the limit with a timeout.

use std::fmt;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::environ::Environ;
use crate::hardware_host::{Checked, registry_rows_recorded};
use crate::hardware_lane::{self, LaunchError, judge_launch};
use crate::host_stop::{Interrupted, Record};
use crate::json::{self, Value};
use crate::python::{len, truthy};
use crate::text::Text;

/// The most events a receipt's cases hold in sum for [`judge_at`] to judge it. The order pass of
/// [`judge_launch`] compares each event that names a frontier with every event kept, so its time
/// grows with the square of the count. On an aarch64 host at optimization level 1, [`judge`] took
/// 3.0 s for a receipt with 16,000 observed events of one role and 4.6 s for one with 20,000.
const EVENTS: usize = 20_000;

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
pub fn judge(record: &mut Record<'_>, judgment: &Judgment<'_>) -> Result<Judged, Interrupted> {
    judge_at(record, judgment, Instant::now)
}

/// `judge_at` reads `record` and then the clock `now`, parses the receipt as UTF-8 JSON and counts
/// its events as the order pass reads them: for each case object in the `cases` array of its
/// `hardware` object, the items of `observed` (an array's items, an object's keys or a string's
/// code points) and one each for a truthy `killed` and a truthy `ready`; a value of another kind
/// adds zero. If the count exceeds [`EVENTS`], `judge_at` returns [`Judged::Unjudged`] with a
/// message giving both counts, before any read of the manifest and any child. Otherwise it runs
/// [`judge_launch`] with the manifest, the receipt, the launch's identity and a registry callback
/// that calls [`registry_rows_recorded`] with `record`, `environ`, `limit`, `top` and the
/// manifest's profiles, and reads `record` again unless the registry check returned
/// `Checked::Interrupted`. Between those two reads the registry check reads `record` and its own
/// clock; receipt evaluation can delay signal handling and the timeout check until it finishes.
/// A signal queued after the first read of a judgment that returns before the second stays in
/// `record`, which [`Episode::finish`](super::Episode::finish) reads after the judge.
///
/// After the second read, if [`judge_launch`] returned reasons, `judge_at` reads `now` once more:
/// if the clock readings differ by at least `limit`, it returns [`Judged::Unjudged`] with the
/// hardware judge's timeout message for `limit`. A judgment that the registry check or a fault
/// left unjudged keeps its own sentence.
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
    let receipt = match parsed(judgment.receipt) {
        Ok(receipt) => receipt,
        Err(why) => return Ok(Judged::Unjudged(why)),
    };
    let held = events(&receipt);
    if held > EVENTS {
        return Ok(Judged::Unjudged(Text::from(format!(
            "the lane receipt's cases hold {held} events, above the {EVENTS} that the controller \
             judges"
        ))));
    }
    let judged = judge_launch(
        judgment.hardware_manifest,
        &receipt,
        judgment.identity,
        |profiles| {
            registry_rows_recorded(
                record,
                judgment.environ,
                judgment.limit,
                judgment.top,
                profiles,
            )
        },
    );
    let judged = match judged {
        Ok(reasons) => Judged::Reasons(reasons),
        Err(LaunchError::Registry(Checked::Interrupted(raised))) => return Err(raised),
        Err(LaunchError::Registry(Checked::Refused(said) | Checked::Fault(said))) => {
            Judged::Unjudged(said)
        }
        Err(LaunchError::Manifest(error)) => Judged::Unjudged(sentence(&error)),
        Err(LaunchError::Fault(fault)) => Judged::Unjudged(fault),
    };
    record.read()?;
    if matches!(judged, Judged::Reasons(_))
        && now().saturating_duration_since(begun) >= judgment.limit
    {
        let limit = judgment.limit;
        return Ok(Judged::Unjudged(Text::from(format!(
            "the hardware judge gave no answer: timed out after {limit:?}"
        ))));
    }
    Ok(judged)
}

/// `events` sums, over the objects of `hardware.cases`, the item count of `observed` and one for
/// each truthy `killed` or `ready`. The total saturates at `usize::MAX`.
fn events(receipt: &Value) -> usize {
    let mut held = 0_usize;
    if let Value::Object(receipt) = receipt
        && let Some(Value::Object(hardware)) = receipt.get("hardware")
        && let Some(Value::Array(cases)) = hardware.get("cases")
    {
        for case in cases {
            let Value::Object(case) = case else {
                continue;
            };
            let marks = ["killed", "ready"].map(|key| case.get(key).is_some_and(truthy));
            let observed = case.get("observed").and_then(len).unwrap_or(0);
            held = held
                .saturating_add(observed)
                .saturating_add(marks.into_iter().filter(|&mark| mark).count());
        }
    }
    held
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
