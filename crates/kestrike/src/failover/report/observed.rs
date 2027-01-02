//! The values an owner's driver holds and the owner does not, which [`Owner::report_entry`] reads beside the owner's
//! own state, and conversions into the entry's labels and counts from both: the driver's alarm, tally and enumeration
//! check, and the owner's registrant judgment, hold, unit damage, recovery report, suffix backlog, read counts and
//! the volume domain's members, free slots and free units. A
//! part the driver lacks reads unavailable (NO-INVENTED-VALUES).
//!
//! [`Owner::report_entry`]: crate::net::owner::Owner::report_entry

use super::{
    Backlog, Captures, DISPUTED_MOST, Damage, EXPIRED_MOST, Enumeration, Exceeded, Gauge,
    GetRefusals, Hold, Holdings, PutRefusals, RecoveryStatus, RecoveryTimes, Registrants,
    Retention, StoreOutcomes, Watermark, wide_count,
};
use crate::failover::attachments::Mismatch;
use crate::net::{ParkedReport, PressureRefusals, PutReport, ServeReport};
use crate::storage::checkpoint::UnitDamage;
use crate::storage::portable::{Absent, AbsentCounts};
use crate::storage::store::{Alarm, Tallied, Tally};
use crate::storage::{
    DomainReport, EbsCounters, HoldState, RecoveryPhase, RecoveryReport, RegistrantJudgment,
    SuffixBacklog, VolumeReport,
};

/// The driver's part of one owner's entry.
///
/// [`Owner::report_entry`]: crate::net::owner::Owner::report_entry
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observed {
    /// The last enumeration outcome: the `failover::attachments::check` result of a listing the call returned, an
    /// empty listing included; `Unlisted` when the last listing call returned no listing; `Unavailable` when the driver
    /// holds no outcome.
    pub enumeration: Enumeration,
    /// The store client's alarm.
    pub alarm: Option<Alarm>,
    /// The store client's tally over the tenure's calls: the tally since `Client::open` for a driver that opens its
    /// owner's client at the tenure's activation, or the gain over a baseline the driver takes at the tenure's start
    /// (`Tally::since`).
    pub store: Option<Tally>,
    /// `store_silent` measures the increase in `Client::silent` from the tenure baseline used for `store`.
    pub store_silent: Option<u64>,
    /// The owner process's recovery status, its attempts started on the owner's microsecond turn clock, which
    /// `now_us` of [`Owner::report_entry`] ages: [`RecoveryStatus::NO_ATTEMPT`] before any attempt, which reads a known
    /// zero attempt count, and `None` when the driver holds no status, which reads every recovery field unavailable.
    ///
    /// [`Owner::report_entry`]: crate::net::owner::Owner::report_entry
    pub recovery: Option<RecoveryStatus>,
    /// The tenure's capture refusals and abandonments.
    pub captures: Captures,
    /// The tenure's possibly-named set, as [`super::Pressure::unresolved`] reads it.
    pub quarantine: Gauge,
    /// The tenure owes a checkpoint publication. True while the driver holds one due that no Publish has settled: a
    /// suffix store step sampled the log's publication signal raised, the tenure's suffix reservation was refused,
    /// which leaves the log closed until a Publish commits, the tenure opened cold, over a record that names no
    /// checkpoint, and owes its first publication from that open, a capture start found the volume replacing a
    /// lost unit, holding its fills for a Publish, or taking fills while the units its load left out stay held
    /// until one settles, or that start's reading of the log ahead found one due while
    /// the set held a spare slot. Otherwise the publication bit of the signal the
    /// last suffix store step sampled before its writes. `None` when the driver holds neither, no publication due
    /// and no sampled signal: before the first step of a tenure whose open set none due, between the settlement
    /// of a cold tenure's first Publish and the first step behind it, and after a step that found the capture
    /// mutex held or poisoned, or the storage in finalization.
    pub publication_due: Option<bool>,
    /// The tenure stands at a bound that asks for a planned same-host restart: the suffix handoff signal, no free
    /// checkpoint slot, or a stage refused for placement. The driver sets it for each cause.
    pub roll_due: Option<bool>,
    /// A planned same-host restart runs.
    pub roll_active: Option<bool>,
    /// `spent` is `true` once the tenure's suffix open stands stopped behind an opening's decision that the record
    /// leaves no LSN for a suffix of the tenure: on `WriteRefused::Spent`, or on a stop that followed a certification
    /// write that failed under that decision.
    pub spent: bool,
    /// The commands of the tenure's table that its device held with no answer for the bound of a command or
    /// longer, each counted at most once by the driver's status turns: a known count from the driver's link on, 0
    /// until a status turn counts a command, and `None` for a driver that holds no link. A command that is
    /// answered behind its thirtieth second and ahead of a status turn that qualifies to count it is never
    /// counted.
    pub unanswered: Option<u32>,
}

impl Observed {
    pub const UNAVAILABLE: Self = Self {
        enumeration: Enumeration::Unavailable,
        alarm: None,
        store: None,
        store_silent: None,
        recovery: None,
        captures: Captures {
            refused: None,
            abandoned: None,
            side_list: false,
        },
        quarantine: Gauge::Unavailable,
        publication_due: None,
        roll_due: None,
        roll_active: None,
        spent: false,
        unanswered: None,
    };
}

impl From<SuffixBacklog> for Backlog {
    /// The blocks of the queue bound and the age in whole microseconds. The source's age is 0 when it holds no block,
    /// so a positive age beside no block contradicts the source and the lag reads unavailable. The result is one the
    /// entry codec accepts.
    fn from(backlog: SuffixBacklog) -> Self {
        Self {
            blocks: Gauge::known(backlog.blocks, backlog.limit),
            flush_lag_us: (backlog.age_ns)
                .filter(|age| backlog.blocks != 0 || *age == 0)
                .map(|age| age / 1_000),
        }
    }
}

impl From<Alarm> for Watermark {
    fn from(alarm: Alarm) -> Self {
        match alarm {
            Alarm::Clear => Self::Clear,
            Alarm::Regression => Self::Regression,
            Alarm::Checkpoint => Self::Checkpoint,
            Alarm::Log => Self::Log,
            Alarm::Namespace => Self::Namespace,
        }
    }
}

impl From<&Result<(), Mismatch>> for Enumeration {
    fn from(checked: &Result<(), Mismatch>) -> Self {
        match checked {
            Ok(()) => Self::Matches,
            Err(Mismatch::Foreign(_)) => Self::Foreign,
            Err(Mismatch::Duplicate) => Self::Duplicate,
            Err(Mismatch::Missing) => Self::Missing,
        }
    }
}

impl From<Tally> for StoreOutcomes {
    fn from(tally: Tally) -> Self {
        Self {
            unknown: Some(tally.total(Tallied::Unknown)),
            unavailable: Some(tally.total(Tallied::Unavailable)),
            refused: Some(tally.total(Tallied::Refused)),
            log: Some(tally.total(Tallied::Log)),
        }
    }
}

impl From<RegistrantJudgment> for Registrants {
    fn from(judgment: RegistrantJudgment) -> Self {
        match judgment {
            RegistrantJudgment::Sole => Self::Sole,
            RegistrantJudgment::Recorded => Self::Recorded,
            RegistrantJudgment::Ended => Self::EndedRegistrant,
            RegistrantJudgment::Refused(refusal) => Self::from(refusal),
        }
    }
}

impl From<HoldState> for Hold {
    fn from(hold: HoldState) -> Self {
        match hold {
            HoldState::Clear => Self::Clear,
            HoldState::Held => Self::Held,
            HoldState::Pending => Self::Pending,
            HoldState::Superseded => Self::Superseded,
        }
    }
}

impl From<&UnitDamage> for Damage {
    fn from(damage: &UnitDamage) -> Self {
        match damage {
            UnitDamage::Header { .. } => Self::Header,
            UnitDamage::Chunk { .. } => Self::Chunk,
            UnitDamage::Content { .. } => Self::Content,
            UnitDamage::Units { .. } => Self::Units,
            UnitDamage::Unread { .. } => Self::Unread,
        }
    }
}

impl Retention {
    /// The warm load's account in `report`: its entry, unit and suffix counts and the units its allocator holds
    /// restored.
    pub fn of(report: &RecoveryReport) -> Self {
        let warm = &report.warm;
        let disputed = |count: u64| {
            Some(u16::try_from(count).map_or(DISPUTED_MOST, |count| count.min(DISPUTED_MOST)))
        };
        let expired = warm.expired.min(EXPIRED_MOST);
        Self {
            first_damage: warm.first_damage.as_ref().map(Damage::from),
            installed: Some(warm.installed),
            omitted: Some(warm.omitted),
            expired: Some(expired),
            held_units: report.held_units,
            failed_units: warm.failed_units,
            unread_units: warm.unread_units,
            disputed_units: disputed(warm.disputed_units.into()),
            disputed_blocks: disputed(warm.disputed_blocks),
            suffix_damage: warm.suffix_damage,
            suffix_tails: warm.suffix_tails,
            suffix_dropped: warm.suffix_dropped,
            suffix_unread: warm.suffix_unread,
            suffix_wide: Some(warm.suffix_wide.min(EXPIRED_MOST)),
            slot_superseded: warm.slot_superseded,
            slot_withheld: warm.slot_withheld,
        }
    }
}

impl Holdings {
    pub fn of(domain: &DomainReport) -> Self {
        let payload_units = domain.used_units.saturating_add(domain.free_units);
        Self {
            members: Some(wide_count(domain.members as u64)),
            free_slots: Some(wide_count(domain.free_slots as u64)),
            free_units: Gauge::known(domain.free_units, payload_units),
            slots_floor: Some(domain.free_slots <= domain.min_free_slots),
        }
    }
}

impl Exceeded {
    pub fn of(counters: &EbsCounters) -> Self {
        Self {
            volume_iops_us: counters.volume_exceeded_iops_us,
            volume_throughput_us: counters.volume_exceeded_throughput_us,
            instance_iops_us: counters.instance_exceeded_iops_us,
            instance_throughput_us: counters.instance_exceeded_throughput_us,
        }
    }
}

impl GetRefusals {
    pub fn of(serve: &ServeReport, parked: &ParkedReport) -> Self {
        let PressureRefusals {
            busy,
            peer,
            table,
            reads,
        } = serve.refused_pressure;
        let count = |refusals| Some(wide_count(refusals));
        Self {
            busy: count(busy),
            peer: count(peer),
            // The serve report counts a refusal at the read-backed limit under `table` and in its part `reads`; the entry states `table` as the refusals at a full request table alone, as its contract words the field, so each refusal stands in one field.
            table: count(table - reads),
            reads: count(reads),
            deadline: count(serve.refused_deadline),
            followers: count(parked.refused()),
        }
    }
}

impl PutRefusals {
    pub fn of(puts: &PutReport) -> Self {
        let sum = |counts: &[u64]| {
            counts
                .iter()
                .fold(0, |sum: u64, count| sum.saturating_add(*count))
        };
        let unreserved = sum(&[puts.refused_journal, puts.reserve_refused_history_full]);
        let class = puts.refused_class;
        let slots = puts.reserve_refused_slots;
        let payload = puts.reserve_refused_payload;
        let retired = puts.reserve_refused_retired;
        let named = sum(&[unreserved, class, slots, payload, retired]);
        let other = sum(&[
            puts.refused_live.saturating_sub(puts.refused_peer_share),
            puts.refused_namespace,
            puts.refused_fill_slots,
            puts.refused_in_progress,
            puts.refused_other,
            puts.reserve_refused.saturating_sub(named),
        ]);
        let journal = sum(&[unreserved, puts.record_refused]);
        let runs = sum(&[payload, puts.run_wait_refused]);
        let [journal, class, slots, runs, retired, client, other] = [
            journal,
            class,
            slots,
            runs,
            retired,
            puts.refused_peer_share,
            other,
        ]
        .map(|count| Some(wide_count(count)));
        Self {
            journal,
            class,
            slots,
            runs,
            retired,
            client,
            other,
        }
    }
}

impl RecoveryTimes {
    /// The milestones in `report`, each counted from the start of its initialization, which is the attach's first
    /// tick when the report has an origin (`Volume::recovery_timed`). `report`'s ticks are the owner's microsecond turn
    /// clock, which the owner's poll passes the volume; the conversion subtracts them as they are and rescales none. A
    /// milestone out of the recorder's order, as a backward clock step leaves it, reads unavailable: live, retained
    /// readiness, first hit and fill each follow the load, the first hit and the fill follow live, and retained
    /// readiness equals live, so it reads unavailable while live does. The result is one the entry codec accepts. The
    /// conversion is its own function, so the builder of the entry that calls it (`Owner::report_entry_at`) holds
    /// none of the milestones' ticks in its registers.
    #[inline(never)]
    pub fn of(report: &RecoveryReport) -> Self {
        let Some(base) = report.phase(RecoveryPhase::Initialization).start else {
            return Self::UNAVAILABLE;
        };
        let since = |at: Option<u64>| at.and_then(|at| at.checked_sub(base));
        let start = |phase| since(report.phase(phase).start);
        let after = |earlier: Option<u64>, at: Option<u64>| {
            at.filter(|at| earlier.is_none_or(|earlier| earlier <= *at))
        };
        let live = report
            .transitions
            .iter()
            .flatten()
            .find(|transition| transition.to == crate::storage::Readiness::Live);
        let loaded_us = since(report.phase(RecoveryPhase::Initialization).end);
        let live_us = after(loaded_us, since(live.map(|transition| transition.at)));
        let retained_us =
            start(RecoveryPhase::RetainedReadiness).filter(|retained| live_us == Some(*retained));
        let floor = live_us.or(loaded_us);
        Self {
            loaded_us,
            live_us,
            first_hit_us: after(floor, start(RecoveryPhase::FirstSafeHit)),
            retained_us,
            fill_us: after(floor, start(RecoveryPhase::FillReadiness)),
        }
    }
}

/// The reads in `reads` that failed their identity or checksum check: every header mismatch and every chunk
/// mismatch. A first extent's key mismatch, which the owner answers `Missing`, counts among the header mismatches:
/// the extent's header verifies as the header of another key's record of the extent's own length and the object's
/// count of extents, or the device answered the read from another extent, or the lease is on an object of another
/// key with an equal fingerprint, and such a collision counts as one.
pub fn read_defects(reads: &VolumeReport) -> u64 {
    reads.header_mismatch.saturating_add(reads.chunk_mismatch)
}

const fn of_the_clock(cause: Absent) -> bool {
    match cause {
        Absent::Untrusted
        | Absent::WidthExceeded
        | Absent::EarliestZero
        | Absent::MonotonicUnavailable
        | Absent::Overflow => true,
        Absent::LiveDeadlinePassed => false,
    }
}

/// Every cause of an absent pair, in [`Absent`]'s order.
const CAUSES: [Absent; Absent::Overflow as usize + 1] = [
    Absent::Untrusted,
    Absent::WidthExceeded,
    Absent::EarliestZero,
    Absent::MonotonicUnavailable,
    Absent::LiveDeadlinePassed,
    Absent::Overflow,
];

/// `absent_pairs` counts clock-related portable expiry pair omissions, saturating at `u64::MAX`.
pub fn absent_pairs(absent: &AbsentCounts) -> u64 {
    CAUSES
        .into_iter()
        .filter(|cause| of_the_clock(*cause))
        .fold(0, |sum, cause| sum.saturating_add(absent.of(cause)))
}

#[cfg(test)]
#[path = "observed_tests.rs"]
mod tests;
