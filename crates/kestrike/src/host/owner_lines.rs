//! The line `shape=` that a run writes once behind an owner's open, and the line `tenure:` that it writes once behind
//! the end of a tenure that served. The run of one owner and the run of several take both lines from here; the run of
//! several puts the owner's number ahead.

use std::fmt;

use super::Duties;
use crate::net::{Datagrams, Owner, PutReport};
use crate::storage::store::{Store, WatermarkLog};
use crate::storage::{Absent, Disk, HostGrant, Platform, RunBounds, VolumeReport};

/// The line of what an owner runs its volume under: the bounds read from that volume, the threads that check
/// bodies beside the owner's own, and the two rates its configuration states of the volume, `unstated` for one it
/// leaves out. An owner of a volume with no stated rate runs a small table, and this line shows it.
#[derive(Debug, Clone, Copy)]
pub struct Under {
    pub bounds: RunBounds,
    pub checks: usize,
    pub operations: Option<u64>,
    pub bytes: Option<u64>,
}

impl Under {
    /// What `owner` runs its volume under. `grant` is its plan's.
    pub fn of<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
        owner: &Owner<'_, 'a, '_, P, D, T>,
        grant: &HostGrant,
    ) -> Self {
        Self {
            bounds: owner.run_bounds(),
            checks: owner.body_check_threads(),
            operations: grant.operations,
            bytes: grant.bytes,
        }
    }
}

impl fmt::Display for Under {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let stated =
            |rate: Option<u64>| rate.map_or("unstated".to_owned(), |rate| rate.to_string());
        write!(
            f,
            "shape={} body_check_threads={} volume_iops={} volume_bytes_per_sec={}",
            self.bounds,
            self.checks,
            stated(self.operations),
            stated(self.bytes)
        )
    }
}

/// What a tenure counted over its serving, for the one line behind its end. A record of a measured run takes
/// from it how often the owner read its records, how old its latest read grew, and which device reads and
/// fills no client can count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counted {
    /// The views of the shard and volume records that the duties submitted.
    pub views: u64,
    /// The greatest age, on the serving clock, of the latest view that named the tenure, from its submission.
    pub view_age_us: Option<u64>,
    /// The counts that the owner's shutdown read, `None` where it did not shut down.
    pub last: Option<Last>,
}

/// What the volume counted over the whole tenure, behind its last publication.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Last {
    /// The reads the owner sends on its own behind a short GET.
    pub following_reads: u64,
    /// The read commands that took a record's last bytes from the engine's memory.
    pub kept_reads: u64,
    /// The published fills that the physical clock gave no durable deadline.
    pub undated_fills: u64,
    /// The times a PUT waited for the journal's room, ahead of its payload or ahead of its publication.
    pub journal_waits: u64,
    pub page_waits: u64,
}

impl Counted {
    /// Takes the count of views that stands and keeps the greatest age.
    pub fn take(&mut self, views: u64, view_age_us: Option<u64>) {
        self.views = views;
        self.view_age_us = self.view_age_us.max(view_age_us);
    }

    /// This count behind the tenure's end, with `last` as the incarnation returned it
    /// ([`Ending::counted`](super::incarnation::Ending::counted)).
    pub fn ended(self, last: Option<(VolumeReport, PutReport)>) -> Self {
        let last = last.map(|(volume, puts)| {
            let absent = volume.clock.absent;
            Last {
                following_reads: volume.following_sent,
                kept_reads: volume.reads_kept,
                undated_fills: absent.total() - absent.of(Absent::LiveDeadlinePassed),
                journal_waits: puts.journal_waits + puts.record_waits,
                page_waits: volume.rows_waited,
            }
        });
        Self { last, ..self }
    }
}

impl fmt::Display for Counted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let said = |count: Option<u64>| count.map_or("none".to_owned(), |count| count.to_string());
        let last = |count: fn(Last) -> u64| said(self.last.map(count));
        write!(
            f,
            "tenure: views={} view_age_most_us={} following_reads={} kept_reads={} undated_fills={} journal_waits={} page_waits={}",
            self.views,
            said(self.view_age_us),
            last(|last| last.following_reads),
            last(|last| last.kept_reads),
            last(|last| last.undated_fills),
            last(|last| last.journal_waits),
            last(|last| last.page_waits)
        )
    }
}

/// How often a run of several owners looks at each owner for its lines.
const LOOK_US: u64 = 10_000;

/// The looks of a run of several owners at one tenure, and the counts they took. A look reads no clock and changes
/// nothing of the owner: the authority refuses a reading below its latest one, so a reading for a line alone could end
/// a serving window.
#[derive(Debug, Default)]
pub(super) struct Looks {
    looked: u64,
    counted: Option<Counted>,
}

impl Looks {
    /// Takes the count of views at every call, so that the last one holds each view that was sent. Returns whether a
    /// look is due at `now`; a due look takes the latest view's age as well, at the authority's latest deadline
    /// sample.
    pub(super) fn at<'a, S, L, P, D, T>(
        &mut self,
        now: u64,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        duties: &Duties<'_, S, L, P>,
    ) -> bool
    where
        S: Store,
        L: WatermarkLog,
        P: Platform,
        D: Disk,
        T: Datagrams<'a>,
    {
        let counted = self.counted.get_or_insert_default();
        counted.take(duties.views(), None);
        if now.saturating_sub(self.looked) < LOOK_US {
            return false;
        }
        self.looked = now;
        let age = owner.withhold().read_age(owner.serving_sample());
        counted.take(duties.views(), age);
        true
    }

    /// The counts behind the tenure's end ([`Counted::ended`]), `None` where no turn of it served.
    pub(super) fn ended(self, last: Option<(VolumeReport, PutReport)>) -> Option<Counted> {
        self.counted.map(|counted| counted.ended(last))
    }
}
