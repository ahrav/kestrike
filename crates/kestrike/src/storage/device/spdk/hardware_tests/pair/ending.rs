//! Call [`disabled`] before [`detached`] to establish that the driver has stopped.

use std::time::{Duration, Instant};

use super::super::super::connect;
use super::super::super::disk::SpdkDisk;
use super::super::super::native::Native;
use crate::native::ArenaRegistration;
use crate::storage::{Disk, QuiesceStatus};

/// If elapsed time exceeds `patience` while the stop remains unconfirmed, [`connect::hold`] parks the thread to
/// keep the driver, registration, and arena live.
pub(in super::super) fn disabled<N: Native>(disk: &mut SpdkDisk<'_, N>, patience: Duration) {
    let stopping = Instant::now();
    while disk.quiesce() != QuiesceStatus::Stopped {
        if stopping.elapsed() > patience {
            connect::hold("the controller's stop stayed unproven");
        }
    }
}

/// `disk` is stopped ([`disabled`]) and leased from `registration`.
///
/// # Panics
///
/// [`detached`] panics if [`connect::stop`] returns `Err`.
pub(super) fn detached<N: Native>(
    disk: SpdkDisk<'_, N>,
    registration: ArenaRegistration<'_>,
    patience: Duration,
) {
    match connect::stop(disk, registration, patience) {
        Ok(watchdog) => drop(watchdog),
        Err(teardown) => panic!("behind the proven disable, {teardown}"),
    }
}
