//! Each catalog row's control and clean twin: the shared values that the real deciding code produces on an injected
//! fault and on its matched clean history (`controls::<row>()`), and the sealed histories the table test builds
//! from them with the thresholds and windows the row states.

use core::num::NonZeroU64;
use std::collections::BTreeMap;

use serde_json::Value;

use crate::failover::loss::Health;
use crate::failover::records::{Host, NamedCheckpoint};
use crate::failover::report::form_tests::sealed_as;
use crate::failover::report::status::{
    self, ALARMS, ATTACHES, Alarmed, AttachOutcome, CLASSES, Class, ExceptionRow, HoldAlarm,
    RECEIPTS, REFUSED, ReceiptCount, Refused, STANDBYS, Standby, StatusReader, StoreAlarm,
    ZonePart, verdict_at,
};
use crate::failover::report::tests::{bare, view};
use crate::failover::report::{
    Backlog, Captures, ClockClass, Damage, ENTRY_12, ENTRY_13, ENTRY_15, Ended, EndedExit,
    Enumeration, Envelope, Exit, ExitOperation, ExitStatus, Gauge, Holdings, HostState,
    LoadRefusal, Members, Metadata, Phase, Reader, RecordedRole, Recovery, RecoveryCheck,
    RecoveryKind, RecoveryNext, RecoveryOutcome, Refusal, Registrants, ReportKey, Restart,
    Retention, StoreClass, VolumeEntry, Watermark, Withdrawal, Writer, WriterId, command_errors,
};
use crate::failover::rollout::{Reason as GateReason, State as GateState};
use crate::failover::serving::State;
use crate::failover::sim::host;
use crate::failover::standbys::Need;
use crate::failover::standbys::Zone;
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::status::Blocker;
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};
use crate::storage::LoadCause;

use super::Input;

/// A control value and its clean twin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Twin<T> {
    pub(crate) fault: T,
    pub(crate) clean: T,
}

impl<T: Copy> Twin<T> {
    pub(crate) fn pick(self, fault: bool) -> T {
        if fault { self.fault } else { self.clean }
    }
}

const KEY: [u8; 32] = [0x5C; 32];
const PERIOD: NonZeroU64 = NonZeroU64::new(1_000).unwrap();
/// The first record's seal time and the time between records, in microseconds.
const START: u64 = 1_750_000_000_000_000;
const STEP: u64 = 10_000_000;

fn members(used: u64, limit: u64) -> Members {
    Members::Known { used, limit }
}

/// A refused recovery attempt of `kind` with `check`, `next` and `store`.
fn refused(
    kind: RecoveryKind,
    check: RecoveryCheck,
    next: RecoveryNext,
    store: Option<StoreClass>,
) -> Recovery {
    Recovery {
        kind: Some(kind),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(check),
        next: Some(next),
        store,
        attempts: Some(1),
        age_us: Some(50),
    }
}

/// A completed restart, the clean twin of every refused attempt.
pub(crate) fn completed() -> Recovery {
    Recovery {
        kind: Some(RecoveryKind::Restart),
        outcome: Some(RecoveryOutcome::Completed),
        attempts: Some(1),
        age_us: Some(50),
        ..Recovery::UNAVAILABLE
    }
}

pub(crate) fn store_regression() -> Twin<Watermark> {
    Twin {
        fault: Watermark::Regression,
        clean: Watermark::Clear,
    }
}

pub(crate) fn store_instance_change() -> Twin<Watermark> {
    Twin {
        fault: Watermark::Namespace,
        clean: Watermark::Clear,
    }
}

/// The flip request and withdrawal a recorded force detach leaves, and the serving entry's.
pub(crate) fn retirement_requested() -> Twin<(bool, Option<Withdrawal>)> {
    Twin {
        fault: (true, Some(Withdrawal::ForceDetach)),
        clean: (false, None),
    }
}

pub(crate) fn hold_recorded_holder() -> Twin<Recovery> {
    let fault = refused(
        RecoveryKind::Lineage,
        RecoveryCheck::RecordedHolder,
        RecoveryNext::Hold,
        None,
    );
    Twin {
        fault,
        clean: completed(),
    }
}

pub(crate) fn hold_no_holder() -> Twin<Recovery> {
    let fault = refused(
        RecoveryKind::Restart,
        RecoveryCheck::Unheld,
        RecoveryNext::Hold,
        None,
    );
    Twin {
        fault,
        clean: completed(),
    }
}

/// A restart whose ready wait failed holds the volume, as a failure of each of its device commands does.
pub(crate) fn hold_device() -> Twin<Recovery> {
    let fault = refused(
        RecoveryKind::Restart,
        RecoveryCheck::Ready,
        RecoveryNext::Hold,
        None,
    );
    Twin {
        fault,
        clean: completed(),
    }
}

/// A restart whose bump the store refused holds the volume with the refused class.
pub(crate) fn hold_store() -> Twin<Recovery> {
    let store = Some(StoreClass::Refused);
    let fault = refused(
        RecoveryKind::Restart,
        RecoveryCheck::Bump,
        RecoveryNext::Hold,
        store,
    );
    Twin {
        fault,
        clean: completed(),
    }
}

/// The recovery part of a restart that a volume record read again under another layout than its step 1 admitted
/// turned down behind its first Report: it asks for the flip with the store class `successor`, and the host parks
/// that request and publishes its entry. The clean twin's is that of a restart that read the record again under
/// the admitted layout and completed. The lineage arm's two forms of the turn-down read the check
/// `recorded-holder` beside the same class and next step.
pub(crate) fn restart_relaid() -> Twin<Recovery> {
    let fault = refused(
        RecoveryKind::Restart,
        RecoveryCheck::Records,
        RecoveryNext::Flip,
        Some(StoreClass::Successor),
    );
    Twin {
        fault,
        clean: completed(),
    }
}

/// A restart whose bump reply was lost holds with the unknown class.
pub(crate) fn unknown_recovery_write() -> Twin<Recovery> {
    let store = Some(StoreClass::Unknown);
    let fault = refused(
        RecoveryKind::Restart,
        RecoveryCheck::Bump,
        RecoveryNext::Hold,
        store,
    );
    Twin {
        fault,
        clean: completed(),
    }
}

/// A restart over a record that names certified suffixes and no checkpoint stops at step 1.
pub(crate) fn suffix_only() -> Twin<Recovery> {
    let fault = refused(
        RecoveryKind::Restart,
        RecoveryCheck::SuffixOnly,
        RecoveryNext::Stop,
        None,
    );
    Twin {
        fault,
        clean: completed(),
    }
}

/// Load limits with an empty payload area refuse the warm load.
pub(crate) fn load_refused() -> Twin<Option<LoadRefusal>> {
    Twin {
        fault: Some(LoadRefusal::Limits),
        clean: None,
    }
}

/// A warm load's refusal, its cause and the clock's class, as an entry reads them.
pub(crate) type LoadLabels = (Option<LoadRefusal>, Option<LoadCause>, Option<ClockClass>);

/// The `load-refused-clock` alarm matches `LoadCause::Clock`, here with the class `missing-input`; the clean case
/// exercises a refusal with `LoadCause::Saved`, which names no class.
pub(crate) fn load_refused_clock() -> Twin<LoadLabels> {
    Twin {
        fault: (
            Some(LoadRefusal::Unrestorable),
            Some(LoadCause::Clock),
            Some(ClockClass::MissingInput),
        ),
        clean: (Some(LoadRefusal::StaleWrite), Some(LoadCause::Saved), None),
    }
}

pub(crate) fn enumeration_foreign() -> Twin<Enumeration> {
    Twin {
        fault: Enumeration::Foreign,
        clean: Enumeration::Matches,
    }
}

pub(crate) fn registrant_foreign() -> Twin<(Option<Registrants>, Option<Withdrawal>)> {
    Twin {
        fault: (Some(Registrants::ForeignHolder), Some(Withdrawal::Report)),
        clean: (Some(Registrants::Sole), None),
    }
}

pub(crate) fn registrant_deferred() -> (Option<Registrants>, Option<Withdrawal>) {
    (Some(Registrants::ForeignRegistrant), None)
}

/// An ended registrant on every report of the window, and one whose reports read the own pair sole from the
/// window's last report on, as a Report with the ended key removed reads.
pub(crate) fn registrant_ended() -> Twin<Option<Registrants>> {
    Twin {
        fault: Some(Registrants::EndedRegistrant),
        clean: Some(Registrants::Sole),
    }
}

/// A warm load with one slot unit whose content check failed, and the same load intact.
pub(crate) fn retention_damage() -> Twin<Option<Retention>> {
    let intact = Retention {
        first_damage: None,
        installed: Some(12),
        omitted: Some(0),
        expired: Some(0),
        held_units: 48,
        failed_units: 0,
        unread_units: 0,
        disputed_units: Some(0),
        disputed_blocks: Some(0),
        suffix_damage: 0,
        suffix_tails: 0,
        suffix_dropped: 0,
        suffix_unread: 0,
        suffix_wide: Some(0),
        slot_superseded: 0,
        slot_withheld: 0,
    };
    let damaged = Retention {
        first_damage: Some(Damage::Content),
        installed: Some(11),
        failed_units: 1,
        ..intact
    };
    Twin {
        fault: Some(damaged),
        clean: Some(intact),
    }
}

pub(crate) fn unit_disputed() -> Twin<Option<Retention>> {
    let failed = Retention {
        first_damage: Some(Damage::Unread),
        unread_units: 1,
        ..retention_damage().clean.unwrap()
    };
    let disputed = Retention {
        disputed_units: Some(1),
        ..failed
    };
    Twin {
        fault: Some(disputed),
        clean: Some(failed),
    }
}

pub(crate) fn block_disputed() -> Twin<Option<Retention>> {
    let failed = Retention {
        suffix_unread: 1,
        ..retention_damage().clean.unwrap()
    };
    let disputed = Retention {
        disputed_blocks: Some(1),
        ..failed
    };
    Twin {
        fault: Some(disputed),
        clean: Some(failed),
    }
}

/// The read-defect counts of two successive reports.
pub(crate) fn read_defect() -> Twin<[u64; 2]> {
    Twin {
        fault: [0, 1],
        clean: [0, 0],
    }
}

pub(crate) fn chain_at_cap() -> Twin<Gauge> {
    Twin {
        fault: Gauge::known(4, 4),
        clean: Gauge::known(1, 4),
    }
}

pub(crate) fn handoff_due() -> Twin<Option<bool>> {
    Twin {
        fault: Some(true),
        clean: Some(false),
    }
}

/// An exit whose planned transfer the store refused restarts, and one whose successor record arrived exits.
pub(crate) fn exit_restarting() -> Twin<ExitStatus> {
    Twin {
        fault: ExitStatus::Restarting(Restart::TransferRefused),
        clean: ExitStatus::Exited,
    }
}

/// An exit that waits on its successor record after the withdrawal, and one that exited. The history starts both at
/// `withdrawn`.
pub(crate) fn exit_stuck() -> Twin<ExitStatus> {
    Twin {
        fault: ExitStatus::Waiting,
        clean: ExitStatus::Exited,
    }
}

/// One saturated coverage page of two, and none.
pub(crate) fn coverage_saturated() -> Twin<Gauge> {
    Twin {
        fault: Gauge::known(1, 2),
        clean: Gauge::known(0, 2),
    }
}

pub(crate) const NEAR_CAP_ENTRIES: usize = 36;
pub(crate) const NEAR_CAP_BYTES: u32 = 1_941;

pub(crate) fn coverage_page_near_cap() -> Twin<Gauge> {
    let used = crate::storage::page_coverage::page_len(NEAR_CAP_ENTRIES) as u64;
    let capacity = u64::from(NEAR_CAP_BYTES);
    Twin {
        fault: Gauge::known(used, capacity),
        clean: Gauge::known(used - 1, capacity),
    }
}

/// `fault` represents a full backlog of 4,096 invalidations; `clean` represents an empty backlog.
pub(crate) fn mutation_backlog_full() -> Twin<Gauge> {
    let bound = 4096;
    Twin {
        fault: Gauge::known(bound, bound),
        clean: Gauge::known(0, bound),
    }
}

pub(crate) fn suffix_backlog_full() -> Twin<Gauge> {
    Twin {
        fault: Gauge::known(16, 16),
        clean: Gauge::known(2, 16),
    }
}

pub(crate) fn publication_stuck() -> Twin<Option<bool>> {
    Twin {
        fault: Some(true),
        clean: Some(false),
    }
}

/// Only the fault twin produces the one-report increase in `captures.refused` that the `replacement-refused` alarm
/// requires.
pub(crate) fn replacement_refused() -> Twin<[u64; 2]> {
    Twin {
        fault: [0, 1],
        clean: [0, 0],
    }
}

/// Both twins have one abandoned pass so the capture-side-list alarm test isolates `captures.side_list`.
pub(crate) fn capture_side_list() -> Twin<Captures> {
    let clean = Captures {
        refused: Some(0),
        abandoned: Some(1),
        side_list: false,
    };
    Twin {
        fault: Captures {
            side_list: true,
            ..clean
        },
        clean,
    }
}

pub(crate) fn enumeration_unlisted() -> Twin<Enumeration> {
    Twin {
        fault: Enumeration::Unlisted,
        clean: Enumeration::Matches,
    }
}

/// The detector's self-suspicion dwell: five seconds left, and none.
pub(crate) fn self_suspect_host() -> Twin<Option<u64>> {
    Twin {
        fault: Some(5_000_000),
        clean: Some(0),
    }
}

/// One of two assigned volumes without a fresh entry, and none.
pub(crate) fn producer_missing() -> Twin<Members> {
    Twin {
        fault: members(1, 2),
        clean: members(0, 2),
    }
}

/// One shard past the standby target with no standby, and none.
pub(crate) fn no_standby_past_target() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

/// One shard whose enrollment has stood past the zone loop's attach stuck bound, and none.
pub(crate) fn enrolling_past_stuck_bound() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

/// One shard the full census leaves without a slot, and none.
pub(crate) fn census_refused_full() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

/// A census cap below the zone's shard count, and a cap at it.
pub(crate) fn census_cap_below_shards() -> Twin<bool> {
    Twin {
        fault: true,
        clean: false,
    }
}

/// One shard whose active volume admits no attach, and none.
pub(crate) fn attach_closed() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

/// One held replacement receipt, and none.
pub(crate) fn replacement_held() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

pub(crate) fn replacement_issued() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

/// One shard lost at its last generation, and none.
pub(crate) fn replacement_exhausted() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

/// One shard whose lost owner's standby cannot gather a detector quorum, and none.
pub(crate) fn quorum_unreachable() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

/// One shard whose named standby no accepted report shows waiting, and none.
pub(crate) fn standby_silent() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

/// The fault twin counts one shard whose owner reads as lost at an unfenced generation; the clean twin counts zero.
pub(crate) fn owner_lost_unfenced() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

/// One lost active volume, and none.
pub(crate) fn volume_lost() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

/// One listed cache volume that reads impaired or lost and that no shard names, and none.
pub(crate) fn volume_unnamed() -> Twin<Option<u64>> {
    Twin {
        fault: Some(1),
        clean: Some(0),
    }
}

pub(crate) fn volume_unjudged() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

/// The tag refusals of two successive statuses: one forged report between them, and none.
pub(crate) fn report_forged() -> Twin<[u32; 2]> {
    Twin {
        fault: [0, 1],
        clean: [0, 0],
    }
}

/// The schema refusals of two successive statuses: one schema-2 report between them, and none.
pub(crate) fn report_schema() -> Twin<[u32; 2]> {
    Twin {
        fault: [0, 1],
        clean: [0, 0],
    }
}

/// The flag refusals of two successive statuses: one report with a label above the reader's table between them, and
/// none.
pub(crate) fn report_label() -> Twin<[u32; 2]> {
    Twin {
        fault: [0, 1],
        clean: [0, 0],
    }
}

/// One stale serving entry, and none.
pub(crate) fn stale_serving() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

/// One blocked shard, and none.
pub(crate) fn shard_blocked() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

pub(crate) fn shard_recovering() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

/// One silent shard, and none.
pub(crate) fn shard_silent() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

/// The fault case reports one `StoreUnavailable` blocker at every status; the clean case reports one at the first
/// status and zero thereafter.
pub(crate) fn store_unread() -> Twin<[u32; 2]> {
    Twin {
        fault: [1, 1],
        clean: [1, 0],
    }
}

/// The reports, instances, volumes and store flags of a tick that read none of its sources, and of one that read
/// all four.
pub(crate) fn sources_unread() -> Twin<[bool; 4]> {
    Twin {
        fault: [false; 4],
        clean: [true; 4],
    }
}

/// One shard that needs a fresh host, and none.
pub(crate) fn need_fresh() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

/// A census at 58 of 64 slots, above 0.9 of a cap below the zone's shard count, and one at 57.
pub(crate) fn census_near_cap() -> Twin<Members> {
    Twin {
        fault: members(58, 64),
        clean: members(57, 64),
    }
}

/// The failed attach steps of two successive statuses: one failure between them, and none.
pub(crate) fn attach_failed() -> Twin<[u32; 2]> {
    Twin {
        fault: [0, 1],
        clean: [0, 0],
    }
}

/// Between successive statuses, `fault` records one new `Foreign` step alarm and `clean` records zero.
pub(crate) fn fence_foreign() -> Twin<[u32; 2]> {
    Twin {
        fault: [0, 1],
        clean: [0, 0],
    }
}

/// Between successive statuses, `fault` records one new `Fence` step alarm and `clean` records zero.
pub(crate) fn fence_overdue() -> Twin<[u32; 2]> {
    Twin {
        fault: [0, 1],
        clean: [0, 0],
    }
}

pub(crate) fn shard_unserved() -> Twin<[u32; 2]> {
    Twin {
        fault: [0, 1],
        clean: [0, 0],
    }
}

/// One self-suspecting host, and none.
pub(crate) fn self_suspect_zone() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

/// One silent host of three, and none.
pub(crate) fn host_silent() -> Twin<Members> {
    Twin {
        fault: members(1, 3),
        clean: members(0, 3),
    }
}

fn nine_tenths(limit: u64) -> Twin<Members> {
    let at = (limit * 9).div_ceil(10);
    Twin {
        fault: members(at, limit),
        clean: members(at - 1, limit),
    }
}

pub(crate) fn budget_attempts() -> Twin<Members> {
    nine_tenths(u64::from(crate::failover::records::ATTEMPTS_MAX))
}

pub(crate) fn budget_generation() -> Twin<Members> {
    nine_tenths(u64::from(u32::MAX) - 1)
}

pub(crate) fn budget_lsn() -> Twin<Members> {
    nine_tenths(crate::storage::LSN_LIMIT + 1)
}

pub(crate) fn store_regression_reconciler() -> Twin<StoreAlarm> {
    Twin {
        fault: StoreAlarm::Regression,
        clean: StoreAlarm::Clear,
    }
}

pub(crate) fn store_instance_change_reconciler() -> Twin<StoreAlarm> {
    Twin {
        fault: StoreAlarm::Namespace,
        clean: StoreAlarm::Clear,
    }
}

/// An owner withdrawn by a lapsed deferral, which requests no flip, and a serving owner.
pub(crate) fn withdrawn_unverified() -> Twin<Option<Withdrawal>> {
    Twin {
        fault: Some(Withdrawal::Unverified),
        clean: None,
    }
}

/// A gate halted on an action past its progress bound, and one verifying.
pub(crate) fn wave_halted() -> Twin<(GateState, Option<GateReason>)> {
    Twin {
        fault: (GateState::Halted, Some(GateReason::ProgressUnverified)),
        clean: (GateState::Verifying, None),
    }
}

pub(crate) fn wave_held() -> Twin<HoldAlarm> {
    Twin {
        fault: HoldAlarm::Raised,
        clean: HoldAlarm::Clear,
    }
}

/// A fresh-host need under the zone host hold, and the same need with the hold clear.
pub(crate) fn fresh_held_zone_host() -> Twin<bool> {
    Twin {
        fault: true,
        clean: false,
    }
}

/// A fresh-host need under the operator hold, and the same need with the hold clear.
pub(crate) fn fresh_held_operator() -> Twin<bool> {
    Twin {
        fault: true,
        clean: false,
    }
}

/// One shard whose record names an owner with an ended attach of the active volume, and none.
pub(crate) fn owner_attach_ended() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

pub(crate) fn moved_unserved() -> Twin<u32> {
    Twin { fault: 1, clean: 0 }
}

pub(crate) fn surveys_late() -> Twin<[u32; 3]> {
    Twin {
        fault: [1, 2, 3],
        clean: [1, 2, 0],
    }
}

/// A tick whose instance listing failed while its other sources read, and one that read all four.
pub(crate) fn instances_unread() -> Twin<bool> {
    Twin {
        fault: false,
        clean: true,
    }
}

/// Both ticks read reports and instances. Only the clean tick reads the volume listing.
pub(crate) fn volumes_unread() -> Twin<bool> {
    Twin {
        fault: false,
        clean: true,
    }
}

/// The warm-up flag after a zone part's first status: a loop that stays in warm-up, and one whose warm-up ends at its
/// second status.
pub(crate) fn warm_up_unended() -> Twin<bool> {
    Twin {
        fault: true,
        clean: false,
    }
}

/// The recovery part of a fresh acquisition whose first check refused a volume of foreign creation, ahead of its
/// bump, which requests the flip at `E = 0`, and of one that acquired its tenure.
pub(crate) fn retirement_parked_fresh() -> Twin<Recovery> {
    let fault = refused(
        RecoveryKind::Fresh,
        RecoveryCheck::Origin,
        RecoveryNext::Flip,
        None,
    );
    let clean = Recovery {
        kind: Some(RecoveryKind::Fresh),
        ..completed()
    };
    Twin { fault, clean }
}

/// The recovery part of a fresh acquisition whose record read the store failed, ahead of its bump and with no flip
/// request, and of one whose coverage fence refused a malformed page behind its acknowledged bump: the sequence
/// names the same-host restart at `E = 1` as its next step, and the host parks that refusal. A page cap that the
/// record checks refuse ahead of the bump is no clean twin: it reads check `fencing` with next `stop`, and the row
/// fires on it.
pub(crate) fn fresh_refused() -> Twin<Recovery> {
    let fault = refused(
        RecoveryKind::Fresh,
        RecoveryCheck::Records,
        RecoveryNext::Stop,
        Some(StoreClass::Unavailable),
    );
    let clean = refused(
        RecoveryKind::Fresh,
        RecoveryCheck::Fence,
        RecoveryNext::Restart,
        None,
    );
    Twin { fault, clean }
}

/// The served counts of two successive reports of one tenure: no read completed between them, and one did.
pub(crate) fn owner_stalled() -> Twin<[u64; 2]> {
    Twin {
        fault: [1, 1],
        clean: [0, 1],
    }
}

/// The label of an incarnation that ended on a fault, and of one that ended for a rerun.
pub(crate) fn owner_ended_fault() -> Twin<Option<Ended>> {
    Twin {
        fault: Some(Ended::Fault),
        clean: Some(Ended::Rerun),
    }
}

/// The metadata outcome of an attach that found a block of another encoding version, which this build reads as
/// foreign: a root whose version field was damaged, or a whole root of another version beside a valid root of
/// this one. The clean twin's is that of an attach that opened.
pub(crate) fn metadata_unsupported() -> Twin<Option<Metadata>> {
    Twin {
        fault: Some(Metadata::Unsupported),
        clean: Some(Metadata::Open),
    }
}

/// The first report uses the absent-pair count at index 0; each later report uses the count at index 1.
pub(crate) fn absent_pair() -> Twin<[u64; 2]> {
    Twin {
        fault: [0, 1],
        clean: [0, 0],
    }
}

/// The first report uses the `other_version_frames` count at index 0; each later report uses the count at index 1.
pub(crate) fn frames_other_version() -> Twin<[u64; 2]> {
    Twin {
        fault: [3, 4],
        clean: [3, 3],
    }
}

pub(crate) fn read_failed() -> Twin<[u32; 2]> {
    Twin {
        fault: [0, 1],
        clean: [0, 0],
    }
}

pub(crate) fn write_failed() -> Twin<[u32; 2]> {
    Twin {
        fault: [0, 1],
        clean: [0, 0],
    }
}

pub(crate) fn read_failed_byte() -> Twin<[u8; 2]> {
    Twin {
        fault: [0, 1],
        clean: [0, 0],
    }
}

pub(crate) fn write_failed_byte() -> Twin<[u8; 2]> {
    Twin {
        fault: [0, 1],
        clean: [0, 0],
    }
}

pub(crate) fn holds_refused() -> Twin<[u32; 2]> {
    Twin {
        fault: [0, 1],
        clean: [0, 0],
    }
}

pub(crate) fn command_unanswered() -> Twin<[u32; 2]> {
    Twin {
        fault: [0, 1],
        clean: [0, 0],
    }
}

/// The twins isolate the 10% `free_units` boundary at the 64-slot floor: `fault` reaches the threshold and `clean`
/// falls one unit short.
pub(crate) fn volume_slot_bound() -> Twin<Holdings> {
    let bound = Holdings {
        members: Some(131_008),
        free_slots: Some(64),
        free_units: Gauge::known(100_000, 1_000_000),
        slots_floor: Some(true),
    };
    Twin {
        fault: bound,
        clean: Holdings {
            free_units: Gauge::known(99_999, 1_000_000),
            ..bound
        },
    }
}

pub(crate) fn statuses_other_version() -> Twin<[u64; 2]> {
    Twin {
        fault: [3, 4],
        clean: [3, 3],
    }
}

pub(crate) fn owner_unstarted() -> Twin<u64> {
    Twin { fault: 1, clean: 0 }
}

pub(crate) fn first_format_held() -> Twin<Option<Metadata>> {
    Twin {
        fault: Some(Metadata::Unformatted),
        clean: Some(Metadata::Open),
    }
}

pub(crate) fn device_refused() -> Twin<Option<Metadata>> {
    Twin {
        fault: Some(Metadata::OtherDevice),
        clean: Some(Metadata::Open),
    }
}

pub(crate) fn retirement_by_format() -> Twin<Option<Metadata>> {
    Twin {
        fault: Some(Metadata::ForeignFormat),
        clean: Some(Metadata::Open),
    }
}

pub(crate) fn hold_no_holder_serving() -> Twin<(Option<Withdrawal>, Option<Registrants>)> {
    Twin {
        fault: (Some(Withdrawal::Unheld), Some(Registrants::NotHolder)),
        clean: (None, Some(Registrants::Sole)),
    }
}

/// The recovery part of a restart that refused its shard record's named checkpoint, which the volume's layout
/// cannot hold: it stops with no flip and no recovery hint, and the host parks that refusal and publishes its
/// entry, whose part carries no age. The clean twin's is that of the restart the next incarnation completes
/// behind the record's repair. A
/// page cap below the encoded empty page is refused the same way and reads check `coverage` with next `hold`.
pub(crate) fn record_uncompletable() -> Twin<Recovery> {
    let fault = Recovery {
        age_us: None,
        ..refused(
            RecoveryKind::Restart,
            RecoveryCheck::Named,
            RecoveryNext::Stop,
            None,
        )
    };
    Twin {
        fault,
        clean: completed(),
    }
}

/// The two causes for which a coverage page withdraws the owner's authority: a store regression and a newer fence.
pub(crate) fn withdrawn_regression() -> Twin<Option<Withdrawal>> {
    Twin {
        fault: Some(Withdrawal::Regression),
        clean: Some(Withdrawal::NewerFence),
    }
}

/// One record of a history.
#[derive(Debug, Clone)]
pub(crate) enum Step {
    Report {
        host: u64,
        state: Box<HostState>,
        entries: Vec<VolumeEntry>,
    },
    /// `Former` seals schema 12 reports using a separate sequence counter for each `(host, boot)` pair.
    Former {
        host: u64,
        state: Box<HostState>,
        entries: Vec<VolumeEntry>,
    },
    Wide {
        schema: u16,
        host: u64,
        state: Box<HostState>,
        entries: Vec<VolumeEntry>,
    },
    /// The previous report of `host`, delivered again.
    Again {
        host: u64,
    },
    /// Later reports of `host` come from its writer of boot `boot`, which starts at sequence 1 the first time.
    Boot {
        host: u64,
        boot: u8,
    },
    Status(Vec<ZonePart>),
    /// Later statuses come from the status writer of boot `boot`, which starts at sequence 1 the first time.
    StatusBoot(u8),
    /// An evaluation instant with no record.
    Tick,
}

/// The base owner entry: shard 1 at `(1, 2)`, serving, with a clear watermark and matching enumeration.
pub(crate) fn owner() -> VolumeEntry {
    VolumeEntry {
        shard: Shard::new(1).unwrap(),
        tenure: Some((
            ShardGeneration::new(1).unwrap(),
            ActivatedEpoch::new(2).unwrap(),
        )),
        serving: Some(State::Serving),
        enumeration: Enumeration::Matches,
        watermark: Watermark::Clear,
        ..bare("vol-0a", RecordedRole::Owner)
    }
}

pub(crate) use crate::failover::zone_loop::tests::observe::host_state;

/// `n` reports of host 1, each holding the owner entry `edit` changes at its index.
fn entries(n: u64, edit: impl Fn(u64, &mut VolumeEntry)) -> Vec<Step> {
    (0..n)
        .map(|at| {
            let mut entry = owner();
            edit(at, &mut entry);
            Step::Report {
                host: 1,
                state: Box::new(host_state()),
                entries: vec![entry],
            }
        })
        .collect()
}

fn former_entries(n: u64, edit: impl Fn(u64, &mut VolumeEntry)) -> Vec<Step> {
    (0..n)
        .map(|at| {
            let mut entry = owner();
            edit(at, &mut entry);
            Step::Former {
                host: 1,
                state: Box::new(host_state()),
                entries: vec![entry],
            }
        })
        .collect()
}

/// `n` reports of host 1 with no entry and the host part `edit` changes.
fn hosts(n: u64, edit: impl Fn(u64, &mut HostState)) -> Vec<Step> {
    (0..n)
        .map(|at| {
            let mut state = host_state();
            edit(at, &mut state);
            Step::Report {
                host: 1,
                state: Box::new(state),
                entries: Vec::new(),
            }
        })
        .collect()
}

/// `n` statuses of zone 1 from ticks that read the census and every shard's records, each holding a part `edit`
/// changes at its index.
fn zones(n: u64, edit: impl Fn(u64, &mut ZonePart)) -> Vec<Step> {
    (0..n)
        .map(|at| {
            let mut part = ZonePart {
                tick: at + 1,
                ..ZonePart::blank(Zone(1))
            };
            part.flags.store = true;
            edit(at, &mut part);
            Step::Status(vec![part])
        })
        .collect()
}

/// The records a row needs to meet its window: its report count, and one more under `flat`, or enough records one
/// step apart to span its duration, and at least three.
fn span(row: &Value) -> u64 {
    let reports = super::records_to_fire(row);
    let us = row["window"]["us"].as_u64();
    reports.or(us.map(|us| us / STEP + 2)).unwrap_or(1).max(3)
}

fn number(row: &Value, key: &str) -> u64 {
    row["condition"][key].as_u64().unwrap()
}

type Build = fn(&Value, bool) -> Vec<Step>;

/// The history builder of each row's control, keyed by the name the row's `control` field holds; its clean twin is
/// the same builder under the name the row's `clean` field holds.
pub(crate) fn builders() -> BTreeMap<&'static str, Build> {
    let rows: [(&'static str, Build); 115] = [
        ("store_regression", |row, f| {
            entries(span(row), |_, e| e.watermark = store_regression().pick(f))
        }),
        ("store_instance_change", |row, f| {
            entries(span(row), |_, e| {
                e.watermark = store_instance_change().pick(f)
            })
        }),
        ("retirement_requested", |row, f| {
            entries(span(row), |_, e| {
                let (flip, withdrawal) = retirement_requested().pick(f);
                if flip {
                    e.serving = Some(State::Withdrawn);
                }
                (e.flip, e.withdrawal) = (flip, withdrawal);
            })
        }),
        ("hold_recorded_holder", |row, f| {
            entries(span(row), |_, e| {
                e.recovery = hold_recorded_holder().pick(f)
            })
        }),
        ("hold_no_holder", |row, f| {
            entries(span(row), |_, e| e.recovery = hold_no_holder().pick(f))
        }),
        ("hold_device", |row, f| {
            entries(span(row), |_, e| e.recovery = hold_device().pick(f))
        }),
        ("hold_store", |row, f| {
            entries(span(row), |_, e| e.recovery = hold_store().pick(f))
        }),
        ("unknown_recovery_write", |row, f| {
            entries(span(row), |_, e| {
                e.recovery = unknown_recovery_write().pick(f)
            })
        }),
        ("suffix_only", |row, f| {
            entries(span(row), |_, e| e.recovery = suffix_only().pick(f))
        }),
        ("load_refused", |row, f| {
            entries(span(row), |_, e| e.load_refusal = load_refused().pick(f))
        }),
        ("load_refused_clock", |row, f| {
            entries(span(row), |_, e| {
                (e.load_refusal, e.load_cause, e.clock_class) = load_refused_clock().pick(f)
            })
        }),
        ("enumeration_foreign", |row, f| {
            entries(span(row), |_, e| {
                e.enumeration = enumeration_foreign().pick(f)
            })
        }),
        ("registrant_foreign", |row, f| {
            entries(span(row), |_, e| {
                (e.registrants, e.withdrawal) = registrant_foreign().pick(f);
                if e.withdrawal.is_some() {
                    (e.serving, e.flip) = (Some(State::Withdrawn), true);
                }
            })
        }),
        ("retention_damage", |_, f| {
            entries(6, |_, e| e.retention = retention_damage().pick(f))
        }),
        ("unit_disputed", |_, f| {
            entries(6, |_, e| e.retention = unit_disputed().pick(f))
        }),
        ("block_disputed", |_, f| {
            entries(6, |_, e| e.retention = block_disputed().pick(f))
        }),
        ("read_defect", |row, f| {
            let counts = read_defect().pick(f);
            entries(span(row), |at, e| {
                e.read_defects = Some(counts[(at as usize).min(1)])
            })
        }),
        ("owner_report_stale", |row, f| {
            let age = number(row, "value") + u64::from(f);
            entries(span(row), |_, e| e.report_age_us = Some(age))
        }),
        ("serving_window_closed", |row, f| {
            entries(span(row), |_, e| {
                e.refusal = f.then_some(Refusal::ReportTimeout)
            })
        }),
        ("chain_at_cap", |row, f| {
            entries(span(row), |_, e| {
                e.pressure.ancestry = chain_at_cap().pick(f)
            })
        }),
        ("handoff_due", |row, f| {
            entries(span(row), |_, e| e.roll_due = handoff_due().pick(f))
        }),
        ("exit_restarting", |row, f| {
            let operation = ExitOperation::new([7; 16]).unwrap();
            let status = exit_restarting().pick(f);
            entries(span(row), |_, e| {
                e.ended_exit = e.tenure.map(|tenure| EndedExit {
                    exit: Exit { operation, status },
                    tenure,
                    withdrawal: Some(Withdrawal::Planned),
                })
            })
        }),
        ("exit_stuck", |row, f| {
            let operation = ExitOperation::new([8; 16]).unwrap();
            entries(span(row), |at, e| {
                let status = match at {
                    0 => ExitStatus::Withdrawn,
                    _ => exit_stuck().pick(f),
                };
                e.exit = Some(Exit { operation, status })
            })
        }),
        ("coverage_page_near_cap", |row, f| {
            entries(span(row), |_, e| {
                e.coverage.largest = coverage_page_near_cap().pick(f)
            })
        }),
        ("coverage_saturated", |row, f| {
            entries(span(row), |_, e| {
                e.coverage.saturated = coverage_saturated().pick(f)
            })
        }),
        ("first_hit_slow", |row, f| {
            let at = number(row, "value") + u64::from(f);
            entries(6, |_, e| e.times.first_hit_us = Some(at))
        }),
        ("connect_slow", |row, f| {
            let waited = number(row, "value") + u64::from(f);
            entries(6, |_, e| e.connect_us = Some(waited))
        }),
        ("recovery_stuck", |row, f| {
            let age = number(row, "value") + u64::from(f);
            entries(span(row), |_, e| {
                e.recovery = Recovery {
                    kind: Some(RecoveryKind::Takeover),
                    outcome: Some(RecoveryOutcome::Running),
                    attempts: Some(1),
                    age_us: Some(age),
                    ..Recovery::UNAVAILABLE
                }
            })
        }),
        ("store_unknown_rate", |row, f| {
            let rise = number(row, "at_least") - u64::from(!f);
            entries(span(row), |at, e| {
                e.store.unknown = Some(if at == 0 { 0 } else { rise });
            })
        }),
        ("store_refused_rate", |row, f| {
            let rise = number(row, "at_least") - u64::from(!f);
            entries(span(row), |at, e| {
                e.store.refused = Some(if at == 0 { 0 } else { rise });
            })
        }),
        ("store_unavailable_rate", |row, f| {
            let rise = number(row, "at_least") - u64::from(!f);
            entries(span(row), |at, e| {
                e.store.unavailable = Some(if at == 0 { 0 } else { rise });
            })
        }),
        ("mutation_backlog_full", |row, f| {
            entries(span(row), |_, e| {
                e.invalidations = mutation_backlog_full().pick(f)
            })
        }),
        ("suffix_backlog_full", |row, f| {
            entries(span(row), |_, e| {
                e.suffix.blocks = suffix_backlog_full().pick(f)
            })
        }),
        ("suffix_flush_lag", |row, f| {
            // Both twins hold one block that is not yet durable: a known backlog of no block carries no positive lag.
            let lag = number(row, "value") + u64::from(f);
            entries(span(row), |_, e| {
                e.suffix = Backlog {
                    blocks: Gauge::known(1, 16),
                    flush_lag_us: Some(lag),
                }
            })
        }),
        ("publication_stuck", |row, f| {
            entries(span(row), |_, e| {
                e.publication_due = publication_stuck().pick(f)
            })
        }),
        ("replacement_refused", |row, f| {
            let counts = replacement_refused().pick(f);
            entries(span(row), |at, e| {
                e.publication_due = Some(true);
                e.retention = unit_disputed().clean;
                e.captures = Captures {
                    refused: Some(counts[(at as usize).min(1)]),
                    ..capture_side_list().clean
                }
            })
        }),
        ("capture_side_list", |row, f| {
            entries(span(row), |_, e| e.captures = capture_side_list().pick(f))
        }),
        ("checkpoint_stale", |row, f| {
            let age = number(row, "value") + u64::from(f);
            entries(span(row), |_, e| {
                e.checkpoint = Some(NamedCheckpoint {
                    slot: 1,
                    session: (1 << 32) | 2,
                    capture: 1,
                    units: 1,
                });
                e.checkpoint_age_us = Some(age);
            })
        }),
        ("enumeration_unlisted", |row, f| {
            entries(span(row), |_, e| {
                e.enumeration = enumeration_unlisted().pick(f)
            })
        }),
        ("self_suspect_host", |row, f| {
            hosts(span(row), |_, h| {
                h.detector.self_suspect_us = self_suspect_host().pick(f)
            })
        }),
        ("producer_missing", |row, f| {
            hosts(span(row), |_, h| {
                h.producer_missing = producer_missing().pick(f)
            })
        }),
        ("no_standby_past_target", |row, f| {
            let past = no_standby_past_target().pick(f);
            zones(span(row), |_, z| {
                z.standby[slot(STANDBYS, Standby::Past)] = past
            })
        }),
        ("census_refused_full", |row, f| {
            let full = census_refused_full().pick(f);
            zones(span(row), |_, z| {
                z.blockers[Blocker::CensusFull.position()] = full
            })
        }),
        ("census_cap_below_shards", |row, f| {
            let below = census_cap_below_shards().pick(f);
            zones(span(row), |_, z| z.flags.cap_below = below)
        }),
        ("attach_closed", |row, f| {
            let closed = attach_closed().pick(f);
            zones(span(row), |_, z| {
                z.blockers[Blocker::AttachClosed.position()] = closed
            })
        }),
        ("replacement_held", |row, f| {
            let held = replacement_held().pick(f);
            zones(span(row), |_, z| {
                z.receipts[slot(RECEIPTS, ReceiptCount::Held)] = held
            })
        }),
        ("replacement_issued", |row, f| {
            let issued = replacement_issued().pick(f);
            zones(span(row), |_, z| {
                z.receipts[slot(RECEIPTS, ReceiptCount::Issued)] = issued
            })
        }),
        ("replacement_exhausted", |row, f| {
            let exhausted = replacement_exhausted().pick(f);
            let at = Blocker::ReplacementExhausted.position();
            zones(span(row), |_, z| z.blockers[at] = exhausted)
        }),
        ("quorum_unreachable", |row, f| {
            let unreachable = quorum_unreachable().pick(f);
            let at = Blocker::QuorumUnreachable.position();
            // Both twins read every report and the instance listing, so each completeness flag the row guards on
            // is true and a gap tick holds by its own flag alone.
            zones(span(row), |_, z| {
                (z.flags.reports, z.flags.instances) = (true, true);
                z.blockers[at] = unreachable
            })
        }),
        ("volume_lost", |row, f| {
            let lost = volume_lost().pick(f);
            zones(span(row), |_, z| {
                z.volumes[status::health_at(Some(Health::Lost))] = lost
            })
        }),
        ("volume_unnamed", |row, f| {
            let unnamed = volume_unnamed().pick(f);
            zones(span(row), |_, z| {
                (z.flags.volumes, z.unnamed_volumes) = (true, unnamed)
            })
        }),
        ("volume_unjudged", |row, f| {
            let unknown = volume_unjudged().pick(f);
            zones(span(row), |_, z| {
                (z.flags.reports, z.flags.instances, z.flags.volumes) = (true, true, true);
                z.volumes[status::health_at(None)] = unknown;
            })
        }),
        ("report_forged", |row, f| {
            let counts = report_forged().pick(f);
            zones(span(row), |at, z| {
                z.events.refused[slot(REFUSED, Refused::Tag)] = counts[(at as usize).min(1)]
            })
        }),
        ("report_schema", |row, f| {
            let counts = report_schema().pick(f);
            zones(span(row), |at, z| {
                z.events.refused[slot(REFUSED, Refused::Schema)] = counts[(at as usize).min(1)]
            })
        }),
        ("report_label", |row, f| {
            let counts = report_label().pick(f);
            zones(span(row), |at, z| {
                z.events.refused[slot(REFUSED, Refused::Flag)] = counts[(at as usize).min(1)]
            })
        }),
        ("stale_serving", |row, f| {
            let stale = stale_serving().pick(f);
            zones(span(row), |_, z| {
                z.stale_serving = stale;
                z.stale_oldest_us = (stale > 0).then_some(1);
            })
        }),
        ("shard_blocked", |row, f| {
            let blocked = shard_blocked().pick(f);
            zones(span(row), |_, z| {
                z.flags.volumes = true;
                z.classes[slot(CLASSES, Class::Blocked)] = blocked
            })
        }),
        ("shard_recovering", |row, f| {
            // Alternating shard IDs distinguish a run of positive zone counts from a run of `Class::Recovering` for
            // one shard.
            let recovering = shard_recovering().pick(f);
            zones(span(row), |at, z| {
                z.classes[slot(CLASSES, Class::Recovering)] = recovering;
                if recovering > 0 {
                    z.rows = vec![ExceptionRow {
                        shard: Shard::new(1 + at as u32 % 2).unwrap(),
                        class: Class::Recovering,
                        standby: Standby::Named,
                        age_us: 0,
                    }];
                }
            })
        }),
        ("shard_silent", |row, f| {
            let silent = shard_silent().pick(f);
            zones(span(row), |_, z| {
                z.classes[slot(CLASSES, Class::Silent)] = silent
            })
        }),
        ("store_unread", |row, f| {
            let unread = store_unread().pick(f);
            zones(span(row), |at, z| {
                let blocked = unread[(at as usize).min(1)];
                z.blockers[Blocker::StoreUnavailable.position()] = blocked;
                (z.flags.warm_up, z.flags.store) = (true, blocked == 0);
            })
        }),
        ("sources_unread", |row, f| {
            let [reports, instances, volumes, store] = sources_unread().pick(f);
            zones(span(row), |_, z| {
                z.flags.warm_up = true;
                (z.flags.reports, z.flags.instances) = (reports, instances);
                (z.flags.volumes, z.flags.store) = (volumes, store);
            })
        }),
        ("need_fresh", |row, f| {
            let fresh = need_fresh().pick(f);
            zones(span(row), |_, z| {
                z.needs[status::need_at(Need::Fresh)] = fresh
            })
        }),
        ("census_near_cap", |row, f| {
            let census = census_near_cap().pick(f);
            zones(span(row), |_, z| {
                z.census = census;
                z.flags.cap_below = true;
            })
        }),
        ("fence_foreign", |row, f| {
            let counts = fence_foreign().pick(f);
            zones(span(row), |at, z| {
                z.events.begun[slot(ALARMS, Alarmed::Foreign)] = counts[(at as usize).min(1)]
            })
        }),
        ("fence_overdue", |row, f| {
            let counts = fence_overdue().pick(f);
            zones(span(row), |at, z| {
                z.events.begun[slot(ALARMS, Alarmed::Fence)] = counts[(at as usize).min(1)]
            })
        }),
        ("shard_unserved", |row, f| {
            let counts = shard_unserved().pick(f);
            zones(span(row), |at, z| {
                z.events.begun[slot(ALARMS, Alarmed::Unserved)] = counts[(at as usize).min(1)]
            })
        }),
        ("attach_failed", |row, f| {
            let counts = attach_failed().pick(f);
            zones(span(row), |at, z| {
                z.events.attaches[slot(ATTACHES, AttachOutcome::Failed)] =
                    counts[(at as usize).min(1)]
            })
        }),
        ("self_suspect_zone", |row, f| {
            let suspecting = self_suspect_zone().pick(f);
            zones(span(row), |_, z| z.hosts.self_suspect = suspecting)
        }),
        ("host_silent", |row, f| {
            let silent = host_silent().pick(f);
            zones(span(row), |_, z| z.hosts.silent = silent)
        }),
        ("status_absent", |row, f| {
            let window = row["window"]["us"].as_u64().unwrap();
            let mut steps = zones(2, |_, _| {});
            let ticks = window / STEP + 2;
            for at in 0..ticks {
                steps.push(match f {
                    true => Step::Tick,
                    false => zones(1, |_, z| z.tick = at + 3).remove(0),
                });
            }
            steps
        }),
        ("status_late", |row, f| {
            let window = row["window"]["us"].as_u64().unwrap();
            let mut steps = zones(2, |_, _| {});
            let silent = window / STEP - 1 + u64::from(f);
            steps.extend((0..silent).map(|_| Step::Tick));
            steps.extend(zones(1, |_, z| z.tick = 3));
            steps
        }),
        ("budget_attempts", |row, f| {
            let attempts = budget_attempts().pick(f);
            zones(span(row), |_, z| z.budgets.attempts = attempts)
        }),
        ("budget_generation", |row, f| {
            let generation = budget_generation().pick(f);
            zones(span(row), |_, z| z.budgets.generation = generation)
        }),
        ("budget_lsn", |row, f| {
            let lsn = budget_lsn().pick(f);
            zones(span(row), |_, z| z.budgets.lsn = lsn)
        }),
        ("store_regression_reconciler", |row, f| {
            let alarm = store_regression_reconciler().pick(f);
            zones(span(row), |_, z| z.store.alarm = alarm)
        }),
        ("store_instance_change_reconciler", |row, f| {
            let alarm = store_instance_change_reconciler().pick(f);
            zones(span(row), |_, z| z.store.alarm = alarm)
        }),
        ("store_unknown_rate_reconciler", |row, f| {
            let rise = u32::try_from(number(row, "at_least")).unwrap() - u32::from(!f);
            zones(span(row), |at, z| {
                z.store.outcomes[0] = if at == 0 { 0 } else { rise }
            })
        }),
        ("withdrawn_unverified", |row, f| {
            entries(span(row), |_, e| {
                let withdrawal = withdrawn_unverified().pick(f);
                if withdrawal.is_some() {
                    e.serving = Some(State::Withdrawn);
                }
                e.withdrawal = withdrawal;
            })
        }),
        ("wave_halted", |row, f| {
            let (state, reason) = wave_halted().pick(f);
            zones(span(row), |_, z| {
                (z.gate_state, z.gate_reason) = (Some(state), reason)
            })
        }),
        ("wave_held", |row, f| {
            let alarm = wave_held().pick(f);
            zones(span(row), |_, z| {
                (z.gate_state, z.gate_reason) =
                    (Some(GateState::Held), Some(GateReason::Authorization));
                z.gate_hold_alarm = alarm;
            })
        }),
        ("fresh_held_zone_host", |row, f| {
            let held = fresh_held_zone_host().pick(f);
            zones(span(row), |_, z| {
                z.needs[status::need_at(Need::Fresh)] = 1;
                z.flags.zone_host = held;
            })
        }),
        ("fresh_held_operator", |row, f| {
            let held = fresh_held_operator().pick(f);
            zones(span(row), |_, z| {
                z.needs[status::need_at(Need::Fresh)] = 1;
                z.flags.operator = held;
            })
        }),
        ("owner_attach_ended", |row, f| {
            let ended = owner_attach_ended().pick(f);
            zones(span(row), |_, z| z.owners_ended = ended)
        }),
        ("moved_unserved", |row, f| {
            let moved = moved_unserved().pick(f);
            zones(span(row), |_, z| z.moved_unserved = moved)
        }),
        ("surveys_late", |row, f| {
            let late = surveys_late().pick(f);
            zones(span(row), |at, z| {
                z.surveys_late = late[(at as usize).min(2)]
            })
        }),
        ("instances_unread", |row, f| {
            let read = instances_unread().pick(f);
            zones(span(row), |_, z| {
                (z.flags.reports, z.flags.volumes) = (true, true);
                z.flags.instances = read;
            })
        }),
        ("volumes_unread", |row, f| {
            let read = volumes_unread().pick(f);
            zones(span(row), |_, z| {
                (z.flags.reports, z.flags.instances) = (true, true);
                z.flags.volumes = read;
            })
        }),
        ("warm_up_unended", |row, f| {
            let warm = warm_up_unended().pick(f);
            zones(span(row), |at, z| z.flags.warm_up = at == 0 || warm)
        }),
        ("registrant_ended", |row, f| {
            // The clean twin clears one report short of the row's window, whatever the padded length.
            let clears = row["window"]["reports"].as_u64().unwrap() - 1;
            entries(span(row), |at, e| {
                e.registrants = match at >= clears {
                    true => registrant_ended().pick(f),
                    false => registrant_ended().fault,
                }
            })
        }),
        ("enrolling_past_stuck_bound", |row, f| {
            // Both histories hold one shard that reads enrolling; the clean twin's stands inside the bound.
            let past = enrolling_past_stuck_bound().pick(f);
            zones(span(row), |_, z| {
                z.standby[slot(STANDBYS, Standby::Enrolling)] = 1;
                z.enrolling_past = past;
            })
        }),
        ("standby_silent", |row, f| {
            let silent = standby_silent().pick(f);
            let at = Blocker::StandbySilent.position();
            zones(span(row), |_, z| {
                (z.flags.reports, z.flags.instances) = (true, true);
                z.blockers[at] = silent
            })
        }),
        ("retirement_parked_fresh", |row, f| {
            // Both histories read the label of a request to retire on a parked entry of a fresh acquisition. The
            // control's acquisition refused with a request for the flip, so it served nothing and its entry holds no
            // serving state and no flag. The clean twin's acquired its tenure, and its serving authority requested
            // the flip, which `retirement-requested` reads.
            entries(span(row), |_, e| {
                e.recovery = retirement_parked_fresh().pick(f);
                (e.phase, e.ended) = (Some(Phase::Parked), Some(Ended::Retire));
                match f {
                    true => (e.tenure, e.serving) = (None, None),
                    false => {
                        e.serving = Some(State::Withdrawn);
                        (e.flip, e.withdrawal) = retirement_requested().fault;
                    }
                }
            })
        }),
        ("fresh_refused", |row, f| {
            entries(span(row), |_, e| {
                e.recovery = fresh_refused().pick(f);
                (e.tenure, e.serving) = (None, None);
            })
        }),
        ("owner_stalled", |row, f| {
            // A baseline report and the row's window of reports behind it. The control's count never rises; the
            // clean twin's rises on the report that would fill the window.
            let records = super::records_to_fire(row).unwrap();
            let counts = owner_stalled().pick(f);
            entries(records, |at, e| {
                e.phase = Some(Phase::Serving);
                e.served = Some(counts[usize::from(at + 1 == records)]);
            })
        }),
        ("owner_ended_fault", |row, f| {
            entries(span(row), |_, e| e.ended = owner_ended_fault().pick(f))
        }),
        ("metadata_unsupported", |row, f| {
            entries(span(row), |_, e| {
                e.metadata = metadata_unsupported().pick(f);
                (e.serving, e.phase) = (Some(State::Recovering), Some(Phase::Recovering));
            })
        }),
        ("owner_lost_unfenced", |row, f| {
            let unfenced = owner_lost_unfenced().pick(f);
            zones(span(row), |_, z| {
                (z.flags.instances, z.flags.volumes) = (true, true);
                z.classes[slot(CLASSES, Class::Fresh)] = 1;
                z.hosts.verdicts[verdict_at(HostEvidence::Lost)] = 1;
                z.owners_lost_unfenced = unfenced
            })
        }),
        ("absent_pair", |row, f| {
            let counts = absent_pair().pick(f);
            entries(span(row), |at, e| {
                e.absent_pairs = Some(counts[(at as usize).min(1)])
            })
        }),
        ("frames_other_version", |row, f| {
            let counts = frames_other_version().pick(f);
            hosts(span(row), |at, h| {
                h.other_version_frames = Some(counts[(at as usize).min(1)])
            })
        }),
        ("read_failed", |row, f| {
            let counts = read_failed().pick(f);
            entries(span(row), |at, e| {
                let count = counts[(at as usize).min(1)];
                (e.read_failed, e.read_errors) = (Some(count), Some(command_errors(count.into())));
            })
        }),
        ("write_failed", |row, f| {
            let counts = write_failed().pick(f);
            entries(span(row), |at, e| {
                let count = counts[(at as usize).min(1)];
                (e.write_failed, e.write_errors) =
                    (Some(count), Some(command_errors(count.into())));
            })
        }),
        ("read_failed_byte", |row, f| {
            let counts = read_failed_byte().pick(f);
            former_entries(span(row), |at, e| {
                e.read_errors = Some(counts[(at as usize).min(1)])
            })
        }),
        ("write_failed_byte", |row, f| {
            let counts = write_failed_byte().pick(f);
            former_entries(span(row), |at, e| {
                e.write_errors = Some(counts[(at as usize).min(1)])
            })
        }),
        ("holds_refused", |row, f| {
            let counts = holds_refused().pick(f);
            entries(span(row), |at, e| {
                e.holds_refused = Some(counts[(at as usize).min(1)])
            })
        }),
        ("command_unanswered", |row, f| {
            let counts = command_unanswered().pick(f);
            entries(span(row), |at, e| {
                e.unanswered = Some(counts[(at as usize).min(1)])
            })
        }),
        ("volume_slot_bound", |row, f| {
            entries(span(row), |_, e| e.holdings = volume_slot_bound().pick(f))
        }),
        ("statuses_other_version", |row, f| {
            let counts = statuses_other_version().pick(f);
            hosts(span(row), |at, h| {
                h.other_version_statuses = Some(counts[(at as usize).min(1)])
            })
        }),
        ("owner_unstarted", |row, f| {
            let count = owner_unstarted().pick(f);
            hosts(span(row), |_, h| h.unstarted_owners = Some(count))
        }),
        ("first_format_held", |row, f| {
            entries(span(row), |_, e| {
                e.metadata = first_format_held().pick(f);
                (e.serving, e.phase) = (Some(State::Recovering), Some(Phase::Recovering));
            })
        }),
        ("device_refused", |row, f| {
            entries(span(row), |_, e| {
                (e.metadata, e.phase) = (device_refused().pick(f), Some(Phase::Serving));
                if f {
                    *e = VolumeEntry {
                        role: Some(RecordedRole::Owner),
                        tenure: e.tenure,
                        metadata: e.metadata,
                        phase: Some(Phase::Parked),
                        ended: Some(Ended::Refused),
                        ..VolumeEntry::unobserved(e.volume, e.shard)
                    };
                }
            })
        }),
        ("retirement_by_format", |row, f| {
            entries(span(row), |_, e| {
                (e.metadata, e.phase) = (retirement_by_format().pick(f), Some(Phase::Serving));
                if f {
                    *e = VolumeEntry {
                        role: Some(RecordedRole::Owner),
                        tenure: e.tenure,
                        serving: Some(State::Recovering),
                        metadata: e.metadata,
                        recovery: completed(),
                        phase: Some(Phase::Parked),
                        ended: Some(Ended::Retire),
                        ..VolumeEntry::unobserved(e.volume, e.shard)
                    };
                }
            })
        }),
        ("hold_no_holder_serving", |row, f| {
            entries(span(row), |_, e| {
                (e.withdrawal, e.registrants) = hold_no_holder_serving().pick(f);
                (e.serving, e.phase) = (Some(State::Serving), Some(Phase::Serving));
                if f {
                    (e.serving, e.phase) = (Some(State::Withdrawn), Some(Phase::Withdrawn));
                    e.hold = Some(crate::failover::report::Hold::Held);
                }
            })
        }),
        ("record_uncompletable", |row, f| {
            // The control's entry is the park's, which observed no device: the role, the park's phase, the label
            // of the refusal and the refusal's recovery part, with no tenure and every other field unobserved.
            // The clean twin's is the serving entry of the tenure the repaired record gave.
            entries(span(row), |_, e| {
                e.recovery = record_uncompletable().pick(f);
                if f {
                    *e = VolumeEntry {
                        role: Some(RecordedRole::Owner),
                        recovery: e.recovery,
                        phase: Some(Phase::Parked),
                        ended: Some(Ended::Refused),
                        ..VolumeEntry::unobserved(e.volume, e.shard)
                    };
                }
            })
        }),
        ("withdrawn_regression", |row, f| {
            entries(span(row), |_, e| {
                e.serving = Some(State::Withdrawn);
                e.withdrawal = withdrawn_regression().pick(f);
            })
        }),
        ("restart_relaid", |row, f| {
            // The control's entry is the park's, which acquired no tenure: the role, the park's phase, the label
            // of the request and the refusal's recovery part, with every other field unobserved. The clean
            // twin's is the serving entry of the tenure a restart acquired under the admitted layout.
            entries(span(row), |_, e| {
                e.recovery = restart_relaid().pick(f);
                if f {
                    *e = VolumeEntry {
                        role: Some(RecordedRole::Owner),
                        recovery: e.recovery,
                        phase: Some(Phase::Parked),
                        ended: Some(Ended::Retire),
                        ..VolumeEntry::unobserved(e.volume, e.shard)
                    };
                }
            })
        }),
    ];
    rows.into_iter().collect()
}

/// The count slot of `value` in `table`.
pub(crate) fn slot<T: PartialEq>(table: &[T], value: T) -> usize {
    table.iter().position(|listed| *listed == value).unwrap()
}

/// The names of every registered history: each builder's control and its clean twin.
pub(crate) fn names() -> std::collections::BTreeSet<String> {
    builders()
        .keys()
        .flat_map(|name| [(*name).to_owned(), format!("{name}.clean")])
        .collect()
}

/// The history a row's `control` or `clean` name selects.
pub(crate) fn history(row: &Value, name: &str) -> Vec<Step> {
    let (base, fault) = match name.strip_suffix(".clean") {
        Some(base) => (base, false),
        None => (name, true),
    };
    (builders()[base])(row, fault)
}

fn report_key(_: Host) -> Option<ReportKey> {
    Some(ReportKey::derive(&KEY))
}

/// A report writer for `host` under boot nonce `boot`.
fn writer(host: Host, boot: u8) -> Writer {
    let boot = [boot; 16];
    Writer {
        key: ReportKey::derive(&KEY),
        envelope: Envelope::new(WriterId { host, boot }, PERIOD),
        carried: Vec::new(),
    }
}

/// What a history's records give the evaluator, and the readers' refusals: each step sealed one `STEP` after the
/// last, a report by its host's writer and a status by the status writer, then accepted, with a repeated delivery
/// refused as a duplicate and dropped.
pub(crate) fn sealed(steps: &[Step]) -> (Vec<Input>, Vec<crate::failover::report::ReportError>) {
    let mut writers: BTreeMap<(u64, u8), Writer> = BTreeMap::new();
    let mut boots: BTreeMap<u64, u8> = BTreeMap::new();
    let mut statuses_by_boot: BTreeMap<u8, status::StatusWriter> = BTreeMap::new();
    let mut status_boot = 0;
    let (mut reports, mut statuses) = (Reader::default(), StatusReader::default());
    let mut last: BTreeMap<u64, Vec<u8>> = BTreeMap::new();
    let mut former: BTreeMap<(u64, u8), u64> = BTreeMap::new();
    let (mut inputs, mut refused) = (Vec::new(), Vec::new());
    for (at, step) in steps.iter().enumerate() {
        let at_us = START + at as u64 * STEP;
        let elapsed = at as u64 * STEP;
        let (source, accepted) = match step {
            Step::Report {
                host: number,
                state,
                entries,
            } => {
                let boot = *boots.get(number).unwrap_or(&(*number as u8));
                let writer = writers
                    .entry((*number, boot))
                    .or_insert_with(|| writer(host(*number), boot));
                let bytes = writer.seal(state, entries, at_us, elapsed).unwrap();
                last.insert(*number, bytes.clone());
                let accepted = reports.accept(&bytes, report_key);
                ("report", accepted.map(|report| view(&report)))
            }
            Step::Former {
                host: number,
                state,
                entries,
            }
            | Step::Wide {
                host: number,
                state,
                entries,
                ..
            } => {
                let boot = *boots.get(number).unwrap_or(&(*number as u8));
                let sequence = former.entry((*number, boot)).or_default();
                *sequence += 1;
                let id = (host(*number), &KEY, [boot; 16]);
                let slot = (*sequence, at_us);
                let bytes = match step {
                    Step::Wide { schema: 15, .. } => {
                        sealed_as::<ENTRY_15>(15, id, state, entries, slot)
                    }
                    Step::Wide { schema, .. } => {
                        sealed_as::<ENTRY_13>(*schema, id, state, entries, slot)
                    }
                    _ => sealed_as::<ENTRY_12>(12, id, state, entries, slot),
                };
                last.insert(*number, bytes.clone());
                let accepted = reports.accept(&bytes, report_key);
                ("report", accepted.map(|report| view(&report)))
            }
            Step::Again { host } => {
                let accepted = reports.accept(&last[host], report_key);
                ("report", accepted.map(|report| view(&report)))
            }
            Step::Boot { host, boot } => {
                boots.insert(*host, *boot);
                continue;
            }
            Step::StatusBoot(boot) => {
                status_boot = *boot;
                continue;
            }
            Step::Status(parts) => {
                let status =
                    statuses_by_boot
                        .entry(status_boot)
                        .or_insert_with(|| match status_boot {
                            0 => status::tests::writer(),
                            boot => status::tests::writer_at([boot; 16]),
                        });
                let bytes = status.seal(parts, at_us, elapsed).unwrap();
                let accepted = statuses.accept(&bytes, status::tests::key_of);
                ("status", accepted.map(|s| status::tests::view(&s)))
            }
            Step::Tick => {
                inputs.push(Input::Tick { at_us });
                continue;
            }
        };
        match accepted {
            Ok(view) => inputs.push(Input::Record {
                at_us,
                source,
                view,
            }),
            Err(error) => refused.push(error),
        }
    }
    (inputs, refused)
}
