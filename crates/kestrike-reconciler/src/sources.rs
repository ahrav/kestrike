//! The zone loop's three sources as one value, and the report source the service runs with.
//!
//! [`NoReports`] answers `Unreachable` for every host, the default the reconciler takes until a report transport
//! reaches it: each host the directory lists as active or draining reads `Unknown`, which no rule reads as lost, a
//! retired host reads `Lost` from its retirement alone, and the report source reads complete only when the directory
//! lists no host in the reconciler's zone.
//!
//! [`Failures`] is the tally of the provider calls that failed during a tick. The store table and the zone listings
//! count into it with the cause each call kept, and the run prints and empties it once per tick.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

use kestrike::failover::attachments::Unlisted;
use kestrike::failover::records::Host;
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::evidence::Instance;
use kestrike::failover::zone_loop::sources::{
    InstanceSource, ListedVolume, ReportSource, Unreachable, VolumeSource,
};

/// The report source that answers `Unreachable` for every host.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoReports;

impl ReportSource for NoReports {
    fn latest(&mut self, _: Host) -> Result<Option<Vec<u8>>, Unreachable> {
        Err(Unreachable)
    }
}

/// The failed provider calls since the last [`Failures::take`], by source name: the count, and the text of the
/// first one. Clones share one tally, so the run reads what the store table and the zone listings counted.
#[derive(Debug, Clone, Default)]
pub struct Failures(Rc<RefCell<BTreeMap<&'static str, (usize, String)>>>);

impl Failures {
    /// Counts one failed call of `source` and keeps `failed`'s text when it is the source's first since the last
    /// [`Failures::take`].
    pub fn note(&self, source: &'static str, failed: &dyn fmt::Display) {
        let mut tally = self.0.borrow_mut();
        let entry = tally
            .entry(source)
            .or_insert_with(|| (0, failed.to_string()));
        entry.0 = entry.0.saturating_add(1);
    }

    /// Empties the tally and returns one line per source, in name order: the source, the first failed call's
    /// text, and the count where more than one call failed.
    pub fn take(&self) -> Vec<String> {
        let tally = std::mem::take(&mut *self.0.borrow_mut());
        tally
            .into_iter()
            .map(|(source, (count, first))| match count {
                1 => format!("{source}: {first}"),
                _ => format!("{source}: {first}; {count} calls of this source failed"),
            })
            .collect()
    }
}

/// The report, instance and volume sources one zone loop reads; each trait call goes to its own field.
#[derive(Debug)]
pub struct Sources<R, I, V> {
    pub reports: R,
    pub instances: I,
    pub volumes: V,
}

impl<R: ReportSource, I, V> ReportSource for Sources<R, I, V> {
    fn latest(&mut self, host: Host) -> Result<Option<Vec<u8>>, Unreachable> {
        self.reports.latest(host)
    }
}

impl<R, I: InstanceSource, V> InstanceSource for Sources<R, I, V> {
    fn instances(&mut self, zone: Zone) -> Result<Vec<Instance>, Unlisted> {
        self.instances.instances(zone)
    }
}

impl<R, I, V: VolumeSource> VolumeSource for Sources<R, I, V> {
    fn volumes(&mut self, zone: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
        self.volumes.volumes(zone)
    }
}

#[cfg(test)]
#[path = "sources_tests.rs"]
mod tests;
