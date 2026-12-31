//! The two clock providers of one owner process, built from the word its configuration names, and the word
//! `clock-settings`, which prints the settings of the readers that a start builds.
//!
//! An incarnation reads a physical clock in two places: the judgment of a planned restart's next start
//! (`Hosted::read_at_once`) and the volume's attachment, from which the warm load takes its reading and each
//! fill its expiry pair. Each place takes a boxed provider by value, and the provider's trait is sealed in
//! the kernel crate, so the two cannot share one value: [`clocks`] builds one provider for each, and the
//! incarnation takes both from its result.
//!
//! Invariants this file keeps:
//!
//! - ONE-WORD: both providers are of the kind the word names. Under `fixture` each is the lab clock
//!   (`lab_clock`), the fixture's fixed trusted reading. Under `segment` each is a reader of the bounded-clock
//!   daemon's segment (`SegmentV2`) with the settings [`clocks`] is handed: the same two paths, scale, read
//!   attempts and suspend-bracket limit.
//! - ONE-VALUE: the settings of a start's readers are the one value [`settings`] returns: the default paths of
//!   the segment and of the marker device, the scale and the maximum uncertainty of the plan's clock
//!   contract, and the soak's read attempts and suspend-bracket limit, which this file names and does not
//!   copy. A start of one owner and a start of several each hand that value to [`clocks`], and the word
//!   `clock-settings` prints it, so the word's line names what a start constructs its readers with.
//! - NO-STAND-IN: no reading changes the kind. A segment that is absent, that nobody writes or that reads
//!   untrusted leaves both providers its readers: the volume and the restart's judgment take or refuse their
//!   readings by their own rules, and the fixture stands in for neither.
//! - WAIT-BOUNDED: under `segment` the attachment's reader opens through `SegmentV2::open_waiting`, which
//!   polls for a first trusted reading no wider than the contract's maximum uncertainty: it reads, sleeps
//!   10 ms and reads again while less than the budget [`WAIT`] has passed and the caller's stop flag reads
//!   unset, so the wait can end one read and one sleep past that budget. An input that cannot be awaited
//!   ends the wait at its first reading, and an idle timer ends it once 1 s has passed with no new
//!   generation of the segment or with no writer that the reader admits. An untrusted reading at the
//!   wait's end and a stop request that ended it are no refusal: the function returns both readers. The
//!   restart's reader opens with no wait.
//! - REFUSALS-RETURNED: a construction the reader refuses, for its target or for a setting, is returned as
//!   the reader's own error, and the caller ends its start on it.
//!
//! `clock-settings --config FILE` loads the configuration as a start does (`lab_provision`) and answers for the
//! word its key `clock` names. Under `segment` it constructs one reader as a start constructs the reader of
//! its restart's judgment ([`opened`]) and prints one line on standard output: `clock-settings`, the six
//! members of [`settings`] as `ReaderSettings` prints them, each under the name of the word of
//! `kestrike-inspect clock-probe` that takes its value, and the two files that reader holds open, by the
//! device number and the inode number of each (`SegmentV2::files`). It ends 0. The numbers are of this run's
//! reader: a start constructs readers of its own, which open the two paths again. Under `fixture` a start
//! constructs no reader of a segment: the word says so in one line on standard error, prints nothing on
//! standard output and ends 1. Another command line and a configuration the loader or the admission of its
//! places refuses end 2, and a reader that refuses its construction and a line that standard output refuses
//! end 1. The word opens the two paths for reading, takes no lock and no gate and writes no file.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use kestrike::bind::supervise::START_US;
use kestrike::host::config::ClockSource;
use kestrike::host::lab::lab_clock;
use kestrike::host::plan;
use kestrike::soak::{CLOCK_BRACKET_NS, CLOCK_READ_ATTEMPTS};
use kestrike::storage::portable::{
    DEFAULT_MARKER, DEFAULT_SEGMENT, PhysicalClock, ReaderSettings, SegmentV2, SegmentV2Error,
};

use crate::lab::{DONE, FAILED, REFUSED};
use crate::supervise::{loaded, said};

/// The command line of the word `clock-settings`.
const USAGE: &str = "usage: kestrike-owner clock-settings --config FILE";

/// The polling budget of the wait for the attachment reader's first trusted reading (WAIT-BOUNDED): 5 s.
/// The wait stands inside a start, ahead of the bring-up, and is no reserved share of that start. The
/// supervisor's policy gives a start 10 s up to its first status (`START_US`, itself a working value), and
/// the assertion below compares the two constants and nothing else: the wait can end one read and one
/// sleep of 10 ms past its budget, and no run measured a start's time to its first status with the wait in
/// it. Under a writer that publishes readings wider than the contract for the whole budget, the start is
/// later by up to that budget, and a start that then passes `START_US` lengthens a restart past the sum
/// that the supervisor's policy states. The wait's short ends: an input that cannot be awaited ends it at
/// once, as does every other reading that no wait changes (`SegmentV2::settled`), and the idle timers end
/// it after 1 s with no new generation or no admitted writer.
pub(crate) const WAIT: Duration = Duration::from_secs(5);
const _: () = assert!(WAIT.as_micros() < START_US as u128);

/// The two providers of one incarnation, each for the one place that takes it by value.
pub(crate) struct Clocks {
    /// The clock of the judgment of a planned restart's next start.
    pub(crate) restart: Box<dyn PhysicalClock>,
    /// The clock of the volume's attachment.
    pub(crate) attachment: Box<dyn PhysicalClock>,
}

/// The settings of the readers that a start builds under the word `segment` (ONE-VALUE).
pub(crate) fn settings() -> ReaderSettings<'static> {
    ReaderSettings {
        segment: Path::new(DEFAULT_SEGMENT),
        marker: Path::new(DEFAULT_MARKER),
        scale: plan::CLOCK.scale,
        read_attempts: CLOCK_READ_ATTEMPTS,
        bracket_limit_ns: CLOCK_BRACKET_NS,
        max_uncertainty_ns: plan::CLOCK.max_uncertainty_ns,
    }
}

/// A reader with `settings`, opened with no wait: the reader of a restart's judgment, and the reader whose
/// files the word `clock-settings` prints.
fn opened(settings: &ReaderSettings<'_>) -> Result<SegmentV2, SegmentV2Error> {
    SegmentV2::open(
        settings.segment,
        settings.marker,
        settings.scale,
        settings.read_attempts,
        settings.bracket_limit_ns,
    )
}

/// Builds both providers of the kind `source` names (ONE-WORD, NO-STAND-IN): two lab clocks, or two readers
/// with `settings`. The attachment's reader polls for its first trusted reading within the settings' maximum
/// uncertainty, within the budget [`WAIT`] and while `stop` reads unset (WAIT-BOUNDED).
///
/// # Errors
///
/// The reader's refusal of its construction (REFUSALS-RETURNED). An input that does not open and a reading
/// that is untrusted are none.
pub(crate) fn clocks(
    source: ClockSource,
    settings: &ReaderSettings<'_>,
    stop: &AtomicBool,
) -> Result<Clocks, SegmentV2Error> {
    Ok(match source {
        ClockSource::Fixture => Clocks {
            restart: lab_clock(),
            attachment: lab_clock(),
        },
        ClockSource::Segment => {
            let mut restart = opened(settings)?;
            let attachment = SegmentV2::open_waiting(
                settings.segment,
                settings.marker,
                settings.scale,
                settings.read_attempts,
                settings.bracket_limit_ns,
                WAIT,
                || stop.load(Ordering::Acquire),
                settings.max_uncertainty_ns,
            )?;
            // The restart's judgment takes one reading and never waits. On AArch64 a reader sets its floor at
            // its first ordered snapshot that is judged with a usable bracket, and trusts a snapshot whose
            // `as_of` lies at or after that floor. This reading, which is let go, gives the restart's reader
            // the chance to set its floor ahead of that one judgment. It needs no audited writer to run, and
            // it makes no later reading trusted.
            let _ = restart.read();
            Clocks {
                restart: Box::new(restart),
                attachment: Box::new(attachment),
            }
        }
    })
}

/// The process's own invocation, whose words behind its name are `words`: the status of `clock-settings`, or
/// `None` where the first word is another. The word prints through a duplicate of the standard output's
/// descriptor, whose write returns the error that the process's own handle hides for a descriptor open for
/// reading alone.
pub(crate) fn invoked(words: &[OsString]) -> Option<u8> {
    let (word, rest) = words.split_first()?;
    if word != "clock-settings" {
        return None;
    }
    let mut err = io::stderr();
    let file = match rest {
        [flag, file] if flag == "--config" => Path::new(file),
        _ => {
            let _ = writeln!(err, "{USAGE}");
            return Some(REFUSED);
        }
    };
    let source = match loaded("clock-settings", file, &mut err) {
        Ok(config) => config.clock,
        Err(status) => return Some(status),
    };
    let out = io::stdout().as_fd().try_clone_to_owned().map(File::from);
    Some(answered(source, &settings(), out, &mut err))
}

/// The answer of `clock-settings` for a configuration whose key `clock` names `source`, where a start's
/// readers take `settings`: under `segment` the one line on `out`, of the settings and of the files a reader
/// with them holds open, and [`DONE`]; under `fixture` the sentence on `err` that a start constructs no reader
/// of a segment, nothing on `out`, and [`FAILED`]. A reader that refuses its construction and a line that
/// `out` refuses are named on `err` and end [`FAILED`], so no caller takes a status of 0 for a line it did not
/// get.
pub(crate) fn answered(
    source: ClockSource,
    settings: &ReaderSettings<'_>,
    out: io::Result<File>,
    err: &mut dyn Write,
) -> u8 {
    match source {
        ClockSource::Fixture => {
            said(
                err,
                "clock-settings: the configuration's clock is the fixture: a start constructs no reader of a \
                 segment, and the word prints no settings",
            );
            FAILED
        }
        ClockSource::Segment => {
            let written = opened(settings)
                .map_err(|refused| format!("the clock's reader is refused: {refused:?}"))
                .and_then(|reader| {
                    let line = format!("clock-settings {settings} {}\n", reader.files());
                    out.and_then(|mut out| out.write_all(line.as_bytes()))
                        .map_err(|error| format!("standard output: {error}"))
                });
            match written {
                Ok(()) => DONE,
                Err(failed) => {
                    said(err, format_args!("clock-settings: {failed}"));
                    FAILED
                }
            }
        }
    }
}
