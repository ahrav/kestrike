//! The `verdict` command over this process's own boot clock and standard streams: what the binary runs once it
//! has built the zone's volume listing.
//!
//! [`verdict`] hands `verdict::report` the zone's bounds, the volume listing it is given, the boot clock
//! ([`signal::boot_us`]) and a buffer. `verdict` buffers the report before writing it to standard output. It
//! writes the diagnostic from `verdict::Exit::diagnostic` to standard error and, after an incomplete read,
//! prints the first failure the listing names, and returns
//! the run's exit code. The volume listing is its one input beside the
//! bounds: the binary passes the listing `aws::listings` builds, and a case passes a listing of its own and
//! reaches no provider. Such a case runs the hand-over, the read of the process's clock, the lines on standard
//! output and the exit code. It does not run the branch for a boot clock that fails to read, since the clock is
//! the process's own; the words of that branch's line are `verdict::Exit::diagnostic`'s. The function opens
//! neither the state directory nor the store table, as `verdict::report` opens neither (SURVEY-WRITES-NOTHING in
//! `verdict`).

use kestrike::failover::zone_loop::config::ZoneBounds;
use kestrike::failover::zone_loop::sources::VolumeSource;

use crate::sources::Refused;
use crate::verdict::{Exit, report};
use crate::{cli, signal};

/// Runs `verdict` for the zone of `bounds` over `volumes`: one read, its lines on standard output, and the exit
/// code of `verdict::Exit::code`. A boot clock that fails to read is named on standard error as
/// `kestrike-reconciler: the boot clock: <error>`, and the run then calls no source and prints no line on
/// standard output. An incomplete read whose listing names its first failure prints that failure on standard
/// error as `kestrike-reconciler: the volume listing: <failure>`; a listing that returned its rows and that the
/// loop's volume read refused names none, and the run then prints no such line.
/// On report write failure the run prints `kestrike-reconciler: standard output: <error>` on standard error
/// before the exit diagnostic and any listing failure line. If the report write fails after a complete read,
/// the run exits with [`cli::EXIT_OPEN`].
pub fn verdict(bounds: &ZoneBounds, volumes: &mut (impl VolumeSource + Refused)) -> u8 {
    let mut lines = Vec::new();
    let exit = report(bounds, volumes, signal::boot_us, &mut lines);
    let code = cli::reported(&lines, exit.code(), format_args!(""));
    if let Some(diagnostic) = exit.diagnostic() {
        cli::report(format_args!("{diagnostic}"));
    }
    if let (Exit::Incomplete, Some(refused)) = (&exit, volumes.refused()) {
        cli::report(format_args!("the volume listing: {refused}"));
    }
    code
}
