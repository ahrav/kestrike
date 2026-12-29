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
//!   waits for a first trusted reading no wider than the contract's maximum uncertainty, under the bound
//!   [`WAIT`] and the caller's stop flag, and states each end of that wait. An untrusted reading at the wait's
//!   end and a stop request that ended it are no refusal: the function returns both readers. The restart's
//!   reader opens with no wait.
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

/// The bound on the wait for the attachment reader's first trusted reading (WAIT-BOUNDED): 5 s. The
/// supervisor's policy gives a start 10 s up to its first status (`START_US`), and the wait stands inside
/// that start, ahead of the bring-up, so it takes half of those 10 s at the most.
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
/// attachment's reader waits for its first trusted reading within the contract's maximum uncertainty, for
/// [`WAIT`] at the most and while `stop` reads unset (WAIT-BOUNDED).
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
            // On AArch64 the reading that first admits the daemon's process sets the reader's floor behind
            // itself, so that reading is never trusted, also under a healthy daemon. The restart's judgment
            // takes one reading and never waits, so without this reading, which is let go, the first planned
            // restart would be refused under a healthy daemon.
            let _ = restart.read();
            Clocks {
                restart: Box::new(restart),
                attachment: Box::new(attachment),
            }
        }
    })
}
