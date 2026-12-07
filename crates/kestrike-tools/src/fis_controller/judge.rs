//! The controller judges a lane receipt against its launch identity. [`Judgment::limit`] applies
//! to the registry child's output wait.

use std::fmt;
use std::path::Path;
use std::time::Duration;

use crate::environ::Environ;
use crate::hardware_host::registry_rows_under;
use crate::hardware_lane::{Error, LaunchError, judge_launch};
use crate::host_stop::{Interrupted, Record};
use crate::json::{self, Value};
use crate::text::{Text, text};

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

/// `judge` decides credit for the launched identity between two signal checks. The registry child uses
/// the supplied environment. Its caller is its sole waiter and observes the writer's SIGPIPE
/// requirement in [`registry_rows_under`]. The caller keeps the manifest path stable: the type
/// check and the open are separate. Local reads and judgment run outside the registry limit.
///
/// # Errors
///
/// A raised signal takes precedence over the judgment.
pub fn judge(record: &mut Record<'_>, judgment: &Judgment<'_>) -> Result<Judged, Interrupted> {
    judge_with(record, judgment, |record, manifest, receipt| {
        judge_launch(manifest, receipt, judgment.identity, |profiles| {
            registry_rows_under(
                record,
                judgment.environ,
                judgment.limit,
                judgment.top,
                profiles,
            )
            .map_err(RegistryFailure::Signal)?
            .map_err(RegistryFailure::Check)
        })
    })
}

enum RegistryFailure {
    Signal(Interrupted),
    Check(Error),
}

fn judge_with(
    record: &mut Record<'_>,
    judgment: &Judgment<'_>,
    launch: impl FnOnce(
        &mut Record<'_>,
        &Path,
        &Value,
    ) -> Result<Vec<Text>, LaunchError<RegistryFailure>>,
) -> Result<Judged, Interrupted> {
    record.read()?;
    let receipt = std::str::from_utf8(judgment.receipt)
        .map_err(|error| text!("the receipt is not UTF-8 from byte ", error.valid_up_to()))
        .and_then(|bytes| {
            json::parse(bytes)
                .map_err(|error| text!("the receipt is no JSON document: ", error.to_string()))
        });
    let manifest = super::whole::pure(judgment.hardware_manifest);
    let judged = match receipt {
        Err(why) => Judged::Unjudged(why),
        Ok(_) if matches!(crate::ownership::status(&manifest), Ok(Some(kind)) if !kind.is_file()) => {
            Judged::Unjudged(text!(
                "the hardware manifest ",
                manifest.as_path(),
                " is no regular file"
            ))
        }
        Ok(receipt) => match launch(record, &manifest, &receipt) {
            Ok(reasons) => Judged::Reasons(reasons),
            Err(LaunchError::Registry(RegistryFailure::Signal(signal))) => return Err(signal),
            Err(LaunchError::Fault(why)) => Judged::Unjudged(why),
            Err(
                LaunchError::Manifest(error) | LaunchError::Registry(RegistryFailure::Check(error)),
            ) => Judged::Unjudged(match error {
                Error::Refused(sentence) => sentence,
                other => Text::from(other.to_string()),
            }),
        },
    };
    record.read()?;
    Ok(judged)
}

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;
