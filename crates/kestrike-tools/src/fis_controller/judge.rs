//! [`judge`] judges a launch's lane receipt in this process with [`judge_launch`], whose registry
//! check over the manifest's `profiles` uses the sole child that [`registry_rows_recorded`] runs
//! under the caller's record and the judgment's limit.

use std::fmt;
use std::path::Path;
use std::time::Duration;

use crate::environ::Environ;
use crate::hardware_host::{Checked, registry_rows_recorded};
use crate::hardware_lane::{self, LaunchError, judge_launch};
use crate::host_stop::{Interrupted, Record};
use crate::json::{self, Value};
use crate::text::Text;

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

/// `judge` reads `record`, parses the receipt as UTF-8 JSON, and runs [`judge_launch`] with the
/// manifest, the receipt, the launch's identity and [`registry_rows_recorded`] in `top` under
/// `record` and `limit`. `judge` reads `record` again only if parsing succeeds and the registry
/// check does not return `Checked::Interrupted`. Between those two reads only the registry check
/// reads `record` or a clock. A signal stored behind the first read of a judgment that returns
/// before the second stays in `record`, which [`Episode::finish`](super::Episode::finish) reads
/// after the judge.
///
/// # Errors
///
/// [`Interrupted`] carries the signal that a read of `record` raised, in `judge` or in the registry
/// check.
pub fn judge(record: &mut Record<'_>, judgment: &Judgment<'_>) -> Result<Judged, Interrupted> {
    record.read()?;
    let receipt = match parsed(judgment.receipt) {
        Ok(receipt) => receipt,
        Err(why) => return Ok(Judged::Unjudged(why)),
    };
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
    Ok(judged)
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
