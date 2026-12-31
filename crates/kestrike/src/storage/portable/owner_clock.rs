//! The lines of the clock words of an owner's executable: the settings of a segment reader, under the names of
//! the words of `kestrike-inspect clock-probe`, and the word `clock-reading`, which prints those settings and
//! one reading of the reader they construct.
//!
//! Invariants this file keeps:
//!
//! - ONE-TEXT: [`ReaderSettings`] prints the six settings for the probe's first line and for the settings line
//!   of each owner's word, so a probe that was given an owner's settings prints that owner's six members.
//!   [`ReaderFiles`] prints the two files a reader holds open for the same lines, [`width_ns`] the width of a
//!   reading for the probe's third line and for the reading's line of `clock-reading`, and
//!   `ClockWriter::member` the reader's word of its writer for both.
//! - SETTINGS-AHEAD: the word `clock-reading` hands its settings line to its output ahead of the reader's wait
//!   ([`said`]), so a run that waits has said what it waits on, and the reading's line follows the wait.

use std::fmt;
use std::path::Path;
use std::time::Duration;

use super::clock::{ClockScale, Reading, Trust};
use super::clock_writer::{ClockWriter, FileId};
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

/// The two files that a reader holds open, each as its descriptor names it and not as a path does: the file of
/// the segment and the file of the marker device, by the device number and the inode number that the status of
/// the open file gives. A path is a name in one mount view at one instant; these numbers are of the object the
/// reader reads.
///
/// It prints as four members, `segment-dev`, `segment-ino`, `marker-dev` and `marker-ino`, each a decimal
/// number in the form `kestrike-inspect clock-writer` prints the segment's two, and a fifth, `marker-rdev`,
/// behind them where the marker is a character device. An input that did not open prints the word `unopened`
/// in the place of its two numbers, and one whose status cannot be read the word `unread`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReaderFiles {
    /// The segment's file: `None` for an input that did not open, `Some(None)` for one whose status cannot be
    /// read.
    pub segment: Option<Option<FileId>>,
    /// The marker device's file, in the form of `segment`.
    pub marker: Option<Option<FileId>>,
    /// The number of the device that the marker's file stands for, where that file is a character device.
    pub marker_device: Option<u64>,
}

impl fmt::Display for ReaderFiles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let numbers = |file: Option<Option<FileId>>| match file {
            Some(Some(FileId { dev, ino })) => (dev.to_string(), ino.to_string()),
            Some(None) => ("unread".to_owned(), "unread".to_owned()),
            None => ("unopened".to_owned(), "unopened".to_owned()),
        };
        let (segment, marker) = (numbers(self.segment), numbers(self.marker));
        write!(
            f,
            "segment-dev={} segment-ino={} marker-dev={} marker-ino={}",
            segment.0, segment.1, marker.0, marker.1,
        )?;
        match self.marker_device {
            Some(device) => write!(f, " marker-rdev={device}"),
            None => Ok(()),
        }
    }
}

/// The width of `reading` as a line prints it: the nanoseconds between the two bounds of a trusted reading, the
/// word `inverted` for a trusted reading whose bounds stand out of order, and the word `unjudged` for an
/// untrusted reading, whose bounds mean nothing and print as 0.
pub fn width_ns(reading: &Reading) -> String {
    match (reading.trust, reading.latest.checked_sub(reading.earliest)) {
        (Trust::Untrusted(_), _) => "unjudged".to_owned(),
        (Trust::Trusted, Some(width)) => width.to_string(),
        (Trust::Trusted, None) => "inverted".to_owned(),
    }
}

/// The line of one reading of an owner's reader and the exit status it stands for: 0 where a warm load takes
/// the reading by `Recovery::verdict` under `contract` and the monotonic sample `sample`, and 1 otherwise. The
/// line names the trust and the reason, the two bounds, the reading's width ([`width_ns`]) as `width_ns`, the
/// contract's maximum uncertainty, whether the sample stood ahead and the daemon digest the reader parsed, and
/// ends with the reader's word of its writer where the reader rests on a record (`ClockWriter::member`).
pub(crate) fn line(
    contract: &ClockContract,
    sample: Option<u64>,
    reading: &Reading,
    digest: Option<&[u8; 64]>,
    writer: ClockWriter,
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
        "trust={trust} {reason} earliest={} latest={} width_ns={} max_uncertainty_ns={} sample={sample} digest={digest}{}",
        reading.earliest,
        reading.latest,
        width_ns(reading),
        contract.max_uncertainty_ns,
        writer.member(),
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
    let (status, text) = line(contract, sample, &reading, digest.as_ref(), reader.writer());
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
