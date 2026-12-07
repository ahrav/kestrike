//! The receipt and launch identity belong to the same controller judgment. Only the registry
//! check runs under the child deadline.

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

/// Reads the receipt between two checks of the caller's signal record. The registry child uses
/// the supplied environment; its caller remains its sole waiter and keeps SIGPIPE ignored.
///
/// # Errors
///
/// A raised signal takes precedence over the judgment.
pub fn judge(record: &mut Record<'_>, judgment: &Judgment<'_>) -> Result<Judged, Interrupted> {
    record.read()?;
    let receipt = std::str::from_utf8(judgment.receipt)
        .map_err(|error| {
            text!(
                "the receipt is not UTF-8 from byte ",
                error.valid_up_to().to_string()
            )
        })
        .and_then(|bytes| {
            json::parse(bytes)
                .map_err(|error| text!("the receipt is no JSON document: ", error.to_string()))
        });
    let judged = match receipt {
        Err(why) => Judged::Unjudged(why),
        Ok(receipt) => match judge_launch(
            judgment.hardware_manifest,
            &receipt,
            judgment.identity,
            |profiles| {
                registry_rows_under(
                    record,
                    judgment.environ,
                    judgment.limit,
                    judgment.top,
                    profiles,
                )
                .map_err(Err)?
                .map_err(Ok)
            },
        ) {
            Ok(reasons) => Judged::Reasons(reasons),
            Err(LaunchError::Registry(Err(signal))) => return Err(signal),
            Err(LaunchError::Fault(why)) => Judged::Unjudged(why),
            Err(LaunchError::Manifest(error) | LaunchError::Registry(Ok(error))) => {
                Judged::Unjudged(match error {
                    Error::Refused(sentence) => sentence,
                    other => Text::from(other.to_string()),
                })
            }
        },
    };
    record.read()?;
    Ok(judged)
}
