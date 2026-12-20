//! The `verdict` command over this process's own boot clock and standard streams: what the binary runs once it
//! has built the zone's volume listing.
//!
//! [`verdict`] hands `verdict::report` the zone's bounds, the volume listing it is given, the boot clock
//! ([`signal::boot_us`]) and standard output, names a boot clock that failed to read on standard error, and returns
//! the run's exit code. The volume listing is its one input beside the bounds: the binary passes the listing
//! `aws::listings` builds, and a case passes a listing of its own, so a case runs every statement of the command
//! behind the listing's construction and reaches no provider. It opens neither the state directory nor the store
//! table, as `verdict::report` opens neither (SURVEY-WRITES-NOTHING in `verdict`).

use kestrike::failover::zone_loop::config::ZoneBounds;
use kestrike::failover::zone_loop::sources::VolumeSource;

use crate::verdict::{Exit, report};
use crate::{cli, signal};

/// Runs `verdict` for the zone of `bounds` over `volumes`: one read, its lines on standard output, and the exit
/// code of `verdict::Exit::code`. A boot clock that fails to read is named on standard error as
/// `the boot clock: <error>`, and the run then calls no source and prints no line on standard output.
pub fn verdict(bounds: &ZoneBounds, volumes: &mut impl VolumeSource) -> u8 {
    let exit = report(bounds, volumes, signal::boot_us, &mut std::io::stdout());
    if let Exit::Clock(error) = &exit {
        cli::report(format_args!("the boot clock: {error}"));
    }
    exit.code()
}
