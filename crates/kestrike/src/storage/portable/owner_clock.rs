use std::fmt;
use std::path::Path;

use super::clock::{ClockScale, Reading, Trust};
use super::contract::ClockContract;
use super::reason::ClockReason;
use super::recovery::Recovery;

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
