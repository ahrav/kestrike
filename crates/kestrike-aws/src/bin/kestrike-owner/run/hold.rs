//! Keeping the process behind a stop that stays unproven.
//!
//! A controller or a port whose stop is not proven may still write the memory it was given, so nothing it
//! could reach is released and the process does not end: [`hold`] parks the calling thread for good, with
//! what it was handed still allocated, with the arena mapped and with the owner lock held. That holds on
//! every host, with an IOMMU or without one: this build keeps no mark of the boot that a next start could
//! refuse on, so the process itself is what keeps a second owner from the volume's controller until the
//! host is contained. A held process ends by no stop request; containing the host is its operator's.

use std::io::Write;

use kestrike::native::Supervisor;

/// Writes `why` once on standard error and parks the calling thread for good. A line standard error
/// refuses is dropped: the write signals are ignored for the process ahead of the first custody, so the
/// write fails as a write.
pub(crate) fn hold(why: &str) -> ! {
    let _ = writeln!(
        std::io::stderr().lock(),
        "kestrike-owner: run: {why}; the process keeps its custody until the host is contained"
    );
    loop {
        std::thread::park();
    }
}

/// The supervisor of the dataplane's port, of its recoveries and of its teardown watchdog: asked to contain,
/// it keeps the process ([`hold`]) and observes no containment.
pub(crate) struct Parked;

impl Supervisor for Parked {
    fn contain(&self) {
        hold("a stop of the dataplane stayed unproven or passed its deadline");
    }
}
