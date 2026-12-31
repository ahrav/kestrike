//! The lines of the clock words of an owner's executable: the settings of a segment reader, under the names of
//! the words of `kestrike-inspect clock-probe`, and the word `clock-reading`, which prints those settings and
//! one reading of the reader they construct.
//!
//! Invariants this file keeps:
//!
//! - ONE-TEXT: [`ReaderSettings`] prints the six settings for the probe's first line and for the settings line
//!   of each owner's word, so a probe that was given an owner's settings prints that owner's six members.
//! - SETTINGS-AHEAD: the word `clock-reading` hands its settings line to its output ahead of the reader's wait
//!   ([`said`]), so a run that waits has said what it waits on, and the reading's line follows the wait.

use std::fmt;
use std::path::Path;
use std::time::Duration;

use super::clock::{ClockScale, Reading, Trust};
use super::contract::ClockContract;
use super::reason::ClockReason;
use super::recovery::Recovery;
use super::segment_v2::{Host, Reader, SegmentV2, opened_waiting, pause};

/// The settings of a segment reader: the two paths, the scale, the read attempts and the suspend-bracket limit
/// that the reader is constructed with, and the maximum uncertainty that its readings are held to.
///
/// It prints as six members, `segment`, `marker`, `scale`, `read-attempts`, `bracket-limit-ns` and
/// `max-uncertainty-ns`, each under the name of the word of `kestrike-inspect clock-probe` that takes its value,
/// without that word's two hyphens: a path in quotes with its bytes that are not UTF-8 escaped, the scale as
/// `utc-smeared` or `utc-stepped`, each count in decimal. The probe's first line and the first line of
/// `kestrike-soak clock-reading` both hold this text, so a probe that was given a reader's own settings prints
/// the six members that the reader's program prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReaderSettings<'a> {
    pub segment: &'a Path,
    pub marker: &'a Path,
    pub scale: ClockScale,
    pub read_attempts: u32,
    pub bracket_limit_ns: u64,
    pub max_uncertainty_ns: u64,
}

impl fmt::Display for ReaderSettings<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let scale = match self.scale {
            ClockScale::UtcSmeared => "utc-smeared",
            ClockScale::UtcStepped => "utc-stepped",
        };
        write!(
            f,
            "segment={:?} marker={:?} scale={scale} read-attempts={} bracket-limit-ns={} max-uncertainty-ns={}",
            self.segment,
            self.marker,
            self.read_attempts,
            self.bracket_limit_ns,
            self.max_uncertainty_ns,
        )
    }
}

pub(crate) fn line(
    contract: &ClockContract,
    sample: Option<u64>,
    reading: &Reading,
    digest: Option<&[u8; 64]>,
) -> (u8, String) {
    let verdict = Recovery::new(&contract.encode(), contract, reading, sample).verdict();
    let reason = match verdict {
        Ok(()) => "reason=none".to_owned(),
        Err(withheld) => match ClockReason::of(withheld, reading) {
            Some(reason) => reason.to_string(),
            None => format!("reason={withheld:?}"),
        },
    };
    let trust = match reading.trust {
        Trust::Trusted => "trusted",
        Trust::Untrusted(_) => "untrusted",
    };
    let sample = match sample {
        Some(_) => "ahead",
        None => "absent",
    };
    let digest = match digest {
        Some(bytes) => bytes.iter().map(|byte| char::from(*byte)).collect(),
        None => "absent".to_owned(),
    };
    let text = format!(
        "trust={trust} {reason} earliest={} latest={} max_uncertainty_ns={} sample={sample} digest={digest}",
        reading.earliest, reading.latest, contract.max_uncertainty_ns,
    );
    (u8::from(verdict.is_err()), text)
}

/// The word `clock-reading` over `reader`, which stands and has not waited (SETTINGS-AHEAD). The function hands
/// `settings`, the settings line, to `print` ahead of the wait. It then waits as a start's reader does
/// ([`opened_waiting`]): up to `bound`, for a trusted reading no wider than the contract's maximum uncertainty,
/// while `stopped` answers `false`, with `pause` between two readings. Behind the wait it takes `sample`, the
/// monotonic sample, and one reading, and hands the reading's line ([`line`]) to `print`. Each line is handed
/// over without its line feed.
///
/// # Errors
///
/// The error of the `print` that failed. Behind a settings line that `print` refuses the function reads no
/// clock and waits for nothing.
#[expect(
    clippy::too_many_arguments,
    reason = "the word takes the reader and its contract with the wait's bound, pause and stop, the sample and the output"
)]
pub(crate) fn said<H: Host, E>(
    reader: Reader<H>,
    contract: &ClockContract,
    settings: &str,
    bound: Duration,
    pause: impl FnMut(Duration),
    stopped: impl FnMut() -> bool,
    sample: impl FnOnce() -> Option<u64>,
    mut print: impl FnMut(&str) -> Result<(), E>,
) -> Result<u8, E> {
    print(settings)?;
    let mut reader = opened_waiting(reader, bound, pause, stopped, contract.max_uncertainty_ns);
    let sample = sample();
    let reading = reader.read();
    let digest = reader.writer_digest();
    let (status, text) = line(contract, sample, &reading, digest.as_ref());
    print(&text)?;
    Ok(status)
}

/// [`said`] over an owner's reader, with the pause of a start's wait on the host's clock.
///
/// # Errors
///
/// The error of the `print` that failed.
pub(crate) fn clock_reading<E>(
    reader: SegmentV2,
    contract: &ClockContract,
    settings: &str,
    bound: Duration,
    stopped: impl FnMut() -> bool,
    sample: impl FnOnce() -> Option<u64>,
    print: impl FnMut(&str) -> Result<(), E>,
) -> Result<u8, E> {
    said(
        reader.0, contract, settings, bound, pause, stopped, sample, print,
    )
}
