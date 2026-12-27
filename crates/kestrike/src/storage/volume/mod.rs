//! The owner-thread device volume: one command table, fixed arrays of read operations and write sets, and a bounded tick.
//!
//! Invariants owned by this module:
//!
//! - ONE-WRITER: a storage attaches one [`Volume`] over its life; attach claims the storage's set-once bit only after every check passed, so a refused attach builds nothing and leaves the bit, the budget and the driver as they were.
//!   The volume is neither `Send` nor `Sync` and keeps its borrows of the storage and the arena to the end of its scope.
//! - Tick bounds: one [`Volume::poll_storage`] call applies at most `terminal_burst` terminals and only while its output has two spare slots, folds at most `validate_bytes` bytes of arrived reads into their running header and chunk checksums in `serve`, submits at most `submit_burst` commands, never grows its output and allocates nothing outside the warm bootstrap, whose ticks start the attempt's recovery helpers and adopt at most `adopt` helper terminals, whose marks and allocator hold do whole-load work in one tick, whose install ticks take at most the `warm` module's run per lane and whose publication ticks that run per destination, and whose parallel stages start and join at most one scoped worker per lane within the tick; and outside a suffix log's delta stage, for an open log and for a closed one whose sealed blocks still drain, which encodes and checksums one sealed block into the buffer of each write attempt, whose sealed and written blocks grow the log's two block queues and its spare-payload list, each when its occupancy passes the capacity it holds, within the queue bound, and whose persisted write returns the block's payload to the log, where it serves a later block while the log is open.
//!   Attach allocates and charges every array, the ready set, the token map and the terminal scratch vector; the scratch vector holds `terminal_burst` terminals, which also bounds the terminals one `close` takes.
//!   A tick can submit one joined command per open run in addition to the commands covered by `submit_burst`.
//! - Exposure: a read hands off payload bytes only as a [`ValidatedChunk`] covering chunks that verified, after its header verified, with the verified checksum of each window it spans kept in the volume's row for its buffer ([`Volume::chunk_crcs`]) while the chunk lives; header bytes, a buffer with unverified chunks and the buffer of a failed, short or quiesced command are never exposed.
//!   Each admitted read ends with exactly one `Done` once ticks apply its terminal, reach its deadline or follow a proven stop, and no `Chunk` follows it; releasing the volume drops outcomes no tick delivered.
//!   Every `Chunk` and the `Done` of a read whose header verified carry its [`VerifiedReadInfo`], so an empty payload's success names its record with no `Chunk`, and a read that failed before its header verified carries none.
//! - Progression: [`Volume::read`] returns `PoolExhausted` if the response buffer pool is empty or `OpsExhausted` if every operation record is in use. On admission, the read takes a response buffer and an operation record. It returns the buffer and retains its grant if the read share, table, or device queue is full, another read is marked as waiting for the read share, or a sequence read's first extent locator is unavailable. Otherwise, it submits the first command. The command starts at the record's first byte and reads as many whole windows as fit, up to the locator's record end rounded up to a device block boundary. Its capacity covers every window of the largest admissible local header plus one chunk. Each later command requires one [`Volume::grant_read`]. A waiting read uses the grant to submit its next command. While the current command is outstanding or verifying, a read with read-ahead enabled uses the grant to submit the next command if more of the record remains and fewer than `read_ahead` commands are ahead. This rule applies both before and after header verification. Otherwise, the read retains the grant for the tick that verifies the current command. If the pool, read share, table, or device queue is full at submission, the read retains the grant, and a later tick's waiting pass or a later grant retries the submit. Each retained grant admits one command. Submissions stop when the read ends.
//!   Commands ahead submitted before the header verified each start at the previous command's end window and take their chunk ranges, in order, from the verified header; when the header fails, each command ahead's buffer returns uninspected after its terminal.
//!   A command ahead's bytes wait unverified until the current command hands off its chunks, then become the current command, so chunks still reach the caller in payload order. A cancel or a deadline quarantines every command the read holds, and the record frees after every terminal.
//!   A read waiting for a grant holds no buffer and no table slot; a tick ends it at its deadline, the ticks after `close` end it `Quiesced`, and a lost volume ends it `Lost`.
//! - Drain: `read_drained` is true for a handle once its record freed, which happens only after its `Done` was delivered and its last command reached its terminal, or, for a submit whose driver call unwound, at the first tick after the proven stop; a delivered `Done` alone proves no drain.
//! - Custody: a submitted buffer, its token, and the read operation or write set it serves stay held until the command's terminal event or a proven stop; cancel detaches the command in the table, and the next tick with output room delivers `Done { Cancelled }` while the record waits for that terminal; a tick at or past a read's deadline does the same with `Done { TimedOut }`, and cancels the command only while the table holds it pending with admission open or lost; an unmapped terminal is counted stale and changes nothing.
//!   Cancelled commands stay quarantined against the table's depth until their terminals; a table they fill with pending commands refuses submits `TableFull` with the abandoned count, and nothing waits.
//! - Loss: a table admission of `Lost` or unwinding from a tick or `close` permanently loses the volume. A lost volume returns `Lost` from `read` and `receive`, and [`WritableFill::publish`](super::WritableFill::publish) refuses a fill's publication on it with `Lost` at its precheck, whether or not the fill's writes ended, and with `Closed` for a loss it first reads inside the visibility bracket. Operations end `Lost` at the next tick with output room when nothing is outstanding or bytes are under verification, including while a command ahead is outstanding. Operations awaiting their current command end `Lost` at that command's terminal. A read whose driver call unwound during submission stays held until a proven stop.
//!   A write whose submit's driver call unwound stays counted in its set, so the set keeps its right until the first tick or `release` after the proven stop fails the set and releases the right.
//! - Early drop: dropping the volume before a proven quiesce frees nothing, so every buffer a command holds stays owned, the arena refuses release, and each operation's right stays counted, which keeps finalization blocked; a new storage, whose attach writes a new, higher tenure session, is the recovery.
//!   Reads occupy at most `read_commands` table slots in total, one token per slot. Writes retain at least `depth - read_commands - metadata_commands - report_commands` slots and can use unclaimed metadata slots (WRITE-ROOM, `write` module). `read_ops` bounds the number of read records, which can exceed `depth`.
//!   The `ebs` kind uses `ReadShare::Lent`: when all reads are idle and all metadata cells are unclaimed, writes may borrow up to `read_free.saturating_sub(1)` read slots, preserving the last free slot for an arriving read. The `nvme` and `hdd` kinds use `ReadShare::Kept` and reserve the full read share for reads.
//! - ResponseInIncarnation and NoStaleEpochWriteLands: serving admission checks the current token and Report window before reads, fills, metadata submissions and replies. Serving outside the window preserves writer state and command custody; Withdrawn refuses every admission and medium command and preserves command custody; after a deposing status it submits only the Reports of STATUS-REJUDGE, and after a lapsed deferral's withdrawal (`Cause::Unverified`) only its periodic Reports, while the flip stays open.
//! - Bootstrap: authority-admitted ticks after attach pass the attach gate (the `fence` module) on a restart's fencing-boundary value or, under a serving machine that holds a token, through its Register, Acquire and Report, whose pass admits the driver's medium commands, then probe both root slots and RESET both slots before any payload write, as the `metadata` module states, or install a guarded slot load and commit allocation readiness with no root write (the `warm` module); fills refuse `Bootstrapping` until the readiness reaches `Live`, at `begin_replay` over no restored binding or at `complete_replay` after a warm bootstrap, and every record a fill writes carries the tenure's session.
//! - A write set counts units complete only at a `Written` terminal; any other terminal fails the set, and a failed set never becomes ready.
//! - In-flight rights: a write set holds one right in its slot's count while any of its commands is outstanding, installed from a zero count before the submit that finds none outstanding and released at the terminal that leaves none; a read operation made by [`Volume::read`] or [`Volume::read_key`] holds the right its lease or its lookup reserved from its admission until its record frees, after its last terminal. A refused first read submit that ends the read releases the read's right, and a refused write submit releases the right it installed, before returning.
//! - Storage callers: [`WritableFill::receive`](super::WritableFill::receive) drives a fill's write set and [`WritableFill::publish`](super::WritableFill::publish) checks that the volume is not lost, then its serving authority, then the set's readiness; a hit's [`ExtentLease`](super::ExtentLease) is consumed by [`Volume::read`].
//! - `close` closes admission and advances quiesce; `release` consumes the volume only once the quiesce is proven, and a proven stop ends device access to host memory only: writes outstanding at the stop have unknown outcomes, and their sets fail.

pub(crate) mod activation;
crate::outside_net_unit! {
#[cfg(test)]
mod activation_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod ahead_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod arm_tests;
}
mod attach;
crate::outside_net_unit! {
#[cfg(test)]
mod attach_claim_order_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod attach_gate_tests;
}
mod authority;
#[cfg(test)]
mod authority_tests;
crate::outside_net_unit! {
#[cfg(test)]
mod reclaim_tests;
}
#[cfg(test)]
pub(crate) use authority::fault_plant;
#[cfg(test)]
pub(crate) use authority::lapse_plant;
#[cfg(test)]
pub(crate) use authority::reclaim_plant;
pub use authority::{
    AuthorityRefusal, AuthorityReport, BootClock, HoldState, PolledRefusal, PolledReport,
    RegistrantJudgment, ServingAuthority, ServingClock,
};
#[cfg(test)]
mod bootstrap_deadline_tests;
#[cfg(test)]
pub(crate) use bootstrap_deadline_tests::{
    COUNT as REMOVAL_TENURE_OBJECTS, REMOVED as REMOVAL_TENURE_REMOVED, removal_tenure,
};
#[cfg(test)]
mod bootstrap_tests;
pub(crate) mod checkpoint;
crate::outside_net_unit! {
#[cfg(test)]
mod checkpoint_run_tests;
}
mod clock;
crate::outside_net_unit! {
#[cfg(test)]
mod clock_step_back_tests;
}
#[cfg(test)]
mod clock_tests;
crate::outside_net_unit! {
#[cfg(test)]
mod closed_cursor_tests;
}
mod composed;
mod config;
crate::outside_net_unit! {
#[cfg(test)]
mod config_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod coverage_tests;
}
mod cpus;
crate::outside_net_unit! {
#[cfg(test)]
mod cursor_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod deadline_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod detached_gate_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod effect_clock_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod ended_read_custody_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod ended_read_sweep_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod expired_report_tests;
}
mod fence;
crate::outside_net_unit! {
#[cfg(test)]
mod first_attach_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod first_format_tests;
}
#[cfg(test)]
mod label_tests;
#[cfg(test)]
pub(crate) use fence::gated;
#[cfg(test)]
pub(crate) use label_tests::place_lower_root;
crate::outside_net_unit! {
#[cfg(test)]
mod fenced_invalidation_tests;
}
mod following;
crate::outside_net_unit! {
#[cfg(test)]
mod following_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod format_clear_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod gate_command_wait_tests;
}
#[cfg(any(test, feature = "measure"))]
pub(crate) mod gate_fixture;
crate::outside_net_unit! {
#[cfg(test)]
mod generation_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod generation_wait_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod grant_exhausted_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod grant_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod handoff_span_tests;
}
mod helpers;
crate::outside_net_unit! {
#[cfg(test)]
mod helpers_adoption_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod helpers_cancel_tests;
}
crate::outside_net_unit! {
#[cfg(all(test, loom))]
mod helpers_model;
}
#[cfg(test)]
mod helpers_tests;
#[cfg(test)]
mod journal_tests;
#[cfg(test)]
mod lifecycle_tests;
mod loaded_ends;
pub use loaded_ends::LoadedEnds;
crate::outside_net_unit! {
#[cfg(test)]
mod loss_grant_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod lost_volume_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod lost_waiting_read_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod maintain_below_live_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod medium_admission_tests;
}
mod metadata;
crate::outside_net_unit! {
#[cfg(test)]
mod metadata_submit_clock_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod metadata_tests;
}
#[cfg(test)]
pub(crate) use metadata::{Forwarded, PLANT, Plant};
mod next_start;
pub(crate) use next_start::Counted;
pub use next_start::{
    ChainMember, ChainShort, MemberCount, NextStart, PlanMember, PlanShort, RecordShort,
    StartRefusal,
};
#[cfg(test)]
pub(crate) mod next_start_tests;
crate::outside_net_unit! {
#[cfg(test)]
mod no_room_order_tests;
}
mod open;
pub(crate) use open::Coded;
pub use open::OpenReason;
mod placement;
pub use placement::PlacementRefusal;
pub(crate) use placement::place;
#[cfg(test)]
mod placement_tests;
crate::outside_net_unit! {
#[cfg(test)]
mod queue_full_tick_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod raw_read_damage_tests;
}
mod read;
crate::outside_net_unit! {
#[cfg(test)]
mod read_ahead_bound_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod read_ahead_hold_bound_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod read_ahead_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod read_closed_refusal_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod read_drained_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod read_end_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod read_refused_submit_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
pub(crate) mod read_replay_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod read_share_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod read_tests;
}
mod readiness;
crate::outside_net_unit! {
#[cfg(test)]
mod readiness_tests;
}
mod ready;
#[cfg(kani)]
mod ready_kani;
crate::outside_net_unit! {
#[cfg(test)]
mod release_driver_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod removed_slot_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod replay_subscription_tests;
}
mod report;
crate::outside_net_unit! {
#[cfg(test)]
mod report_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod reuse_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod root_area_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod sealed_bounds_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod sealed_older_root_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod sealed_older_slot_b_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod sealed_probe_states_tests;
}
#[cfg(test)]
mod sealed_sim_tests;
#[cfg(test)]
pub(crate) use sealed_sim_tests::wide_root;
crate::outside_net_unit! {
#[cfg(test)]
mod single_reach_gate_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod suffix_closed_end_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod suffix_failed_tail_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod suffix_remove_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod suffix_retry_tests;
}
#[cfg(test)]
mod suffix_rewrite_tests;
crate::outside_net_unit! {
#[cfg(test)]
mod terminal_burst_tests;
}
mod tick;
crate::outside_net_unit! {
#[cfg(test)]
mod tick_room_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod tick_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod unit_command_failure_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod unit_staging_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod unwound_submit_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod unwritten_tests;
}
#[cfg(test)]
mod volume_tests;
crate::outside_net_unit! {
#[cfg(test)]
mod waiting_cursor_tests;
}
mod warm;
pub use warm::WarmSource;
#[cfg(any(test, feature = "measure"))]
pub(crate) use warm::cycle_tests as warm_cycle;
#[cfg(test)]
pub(crate) use warm::sim_tests as warm_sim;
crate::outside_net_unit! {
#[cfg(test)]
mod warm_encoding_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod warm_helper_panic_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod warm_intact_unit_tests;
}
crate::outside_net_unit! {
#[cfg(all(test, loom))]
mod warm_model;
}
crate::outside_net_unit! {
#[cfg(test)]
mod warm_named_capture_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod withheld_report_gate_tests;
}
mod write;
crate::outside_net_unit! {
#[cfg(test)]
mod write_charge_tests;
}
#[cfg(test)]
pub(crate) mod write_guard;
crate::outside_net_unit! {
#[cfg(test)]
mod write_guard_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod write_join_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod write_room_metadata_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod write_room_read_share_tests;
}
crate::outside_net_unit! {
#[cfg(test)]
mod write_tests;
}

#[cfg(test)]
pub(crate) use attach::Bound;
pub(crate) use attach::ReadShape;
pub use attach::{TickReport, Volume, VolumeReport};
pub use config::{
    AttachError, GeometryRefusal, TickConfig, VolumeConfig, VolumeGeometry, VolumeWatermarks,
};
#[cfg(test)]
pub(crate) use config::{TEST_CLOCK, TEST_FEED, TEST_METADATA_UNITS, test_recovery, test_volume};
#[cfg(any(test, feature = "measure"))]
pub(crate) use config::{test_volume_on, test_volume_with};
pub use cpus::{CpuSet, MAX_CPUS};
pub use fence::{Basis, Fenced, GateRefusal, GateStep};
#[cfg(test)]
pub(crate) use helpers::ENCODE_PANIC;
pub use helpers::RecoveryLimits;
pub(crate) use helpers::contain;
#[cfg(test)]
pub(crate) use helpers::{INLINE as INLINE_RECOVERY, PARK as PARK_RECOVERY};
#[cfg(all(test, not(loom)))]
pub(crate) use helpers_tests::helpers_run_on_one_thread;
#[cfg(test)]
pub(crate) use helpers_tests::{Bomb, Dropped};
#[cfg(test)]
pub(crate) use read::RawRead;
pub(crate) use read::ReadSpan;
pub use read::{
    ControlRefusal, Grant, KeyReadError, MAX_READ_AHEAD, ReadEvent, ReadOp, ReadRefusal,
    ReadRefused, ReadStatus, ValidatedChunk, VerifiedReadInfo,
};
pub(crate) use read::{Holder, JoinedRefusal, KeyRead};
pub use report::{
    PhaseReport, RECOVERY_PHASES, RECOVERY_TRANSITIONS, RecoveryPhase, RecoveryReport, Transition,
};
pub use write::WriteProgress;
pub(crate) use write::WriteSet;
