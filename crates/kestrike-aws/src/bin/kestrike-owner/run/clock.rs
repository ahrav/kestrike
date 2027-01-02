//! The two clock providers of one owner process, built from the word its configuration names.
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
//!   daemon's segment (`SegmentV2`) over the same two paths, on the contract's scale, with the soak's read
//!   attempts and suspend-bracket limit, which this file names and does not copy.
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

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use kestrike::bind::supervise::START_US;
use kestrike::host::config::ClockSource;
use kestrike::host::lab::lab_clock;
use kestrike::soak::{CLOCK_BRACKET_NS, CLOCK_READ_ATTEMPTS};
use kestrike::storage::portable::{ClockContract, PhysicalClock, SegmentV2, SegmentV2Error};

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

/// Builds both providers of the kind `source` names (ONE-WORD, NO-STAND-IN): two lab clocks, or two readers
/// of the segment at `segment` beside the marker device at `marker`, on the scale of `contract`. The
/// attachment's reader polls for its first trusted reading within the contract's maximum uncertainty, within
/// the budget [`WAIT`] and while `stop` reads unset (WAIT-BOUNDED).
///
/// # Errors
///
/// The reader's refusal of its construction (REFUSALS-RETURNED). An input that does not open and a reading
/// that is untrusted are none.
pub(crate) fn clocks(
    source: ClockSource,
    (segment, marker): (&Path, &Path),
    contract: &ClockContract,
    stop: &AtomicBool,
) -> Result<Clocks, SegmentV2Error> {
    let (attempts, bracket_ns) = (CLOCK_READ_ATTEMPTS, CLOCK_BRACKET_NS);
    Ok(match source {
        ClockSource::Fixture => Clocks {
            restart: lab_clock(),
            attachment: lab_clock(),
        },
        ClockSource::Segment => {
            let mut restart =
                SegmentV2::open(segment, marker, contract.scale, attempts, bracket_ns)?;
            let attachment = SegmentV2::open_waiting(
                segment,
                marker,
                contract.scale,
                attempts,
                bracket_ns,
                WAIT,
                || stop.load(Ordering::Acquire),
                contract.max_uncertainty_ns,
            )?;
            // The restart's judgment takes one reading and never waits. On AArch64 a reader sets its floor at
            // its first ordered snapshot that is judged with a usable bracket, and trusts a snapshot whose
            // `as_of` lies at or after that floor. On every host that reading also sets the reader's second
            // floor, and the reader trusts neither the snapshot judged there nor one dated before that
            // bracket. This reading, which is let go, gives the restart's reader the chance to set both ahead
            // of that one judgment. It needs no audited writer to run, and it makes no later reading trusted.
            let _ = restart.read();
            Clocks {
                restart: Box::new(restart),
                attachment: Box::new(attachment),
            }
        }
    })
}
