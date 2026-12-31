//! Key-operation histories: each family reaches one refusal of the storage's
//! per-key operations through the owner's local fill path and the storage
//! the owner serves from, and judges that the key is left as the refusal's
//! property states. Its steps call the owner and the storage as a local
//! integrator does beside the owner's requests. Each family holds the
//! refused history, a sibling that runs its steps without the fault, and a
//! control.
//!
//! K1 refuses a local fill's publication five ways. `k1-publish-revoked`
//! starts from REVOKE (`storage` module documentation; obligation record
//! `fill-end-disposes-then-departs-under-revocation-and-loss`): an
//! acknowledged invalidation revokes the written fill beside the resident it
//! removes, the fill's publication is refused `Superseded`, and a GET misses.
//! `k1-publish-expired` starts from the deadline rule (`storage::slot`
//! documentation of `expires_at_s`: no object is served at or after its
//! deadline): a publication whose deadline has passed is refused `Expired`
//! and the incumbent stays exact. `k1-publish-incomplete` starts from
//! PUBLISH-COMPLETE (`storage` module documentation; obligation record
//! `write-counts-tile-extent-gate-publish`): a publication while the fill's
//! write is outstanding is refused `Incomplete` and the incumbent stays
//! exact. `k1-publish-admitted` runs the fill and its publication with no
//! fault and reads the replacement exactly. Each of these faulted histories
//! then fills, publishes and reads a second replacement exactly.
//! `k1-publish-partial` starts from PUBLISH-COMPLETE as well: a fill that
//! holds a prefix of its payload, with no write command outstanding and no
//! unit failed, is refused `Incomplete` at its publication, and a GET reads
//! the incumbent exactly. Its judgment's control is
//! `k1-publish-partial-judged-leased`, which reads the refusal as a lease;
//! `k1-publish-incomplete-written` is the control of the rule's other
//! judgment.
//! `k1-publish-failed-write` starts from the oracle's rule for a publication
//! before every write of its attempt delivered success: it holds the owner's
//! write commands and fills a replacement longer than one write buffer,
//! which submits two or more write commands. It fails the fill's first held
//! write at the device with an I/O error that moves no byte, releases that
//! write alone and, once its terminal applied, the others, so a write that
//! succeeds ends after the failed one. Once the device delivered the
//! terminal of every one of the fill's writes, its event log must hold no
//! byte moved for the faulted write, bytes moved for each other write, and
//! the faulted write's terminal ahead of each of theirs. The history reads
//! this premise from the device and not from the fill's write progress,
//! which the publication consults, and then publishes the
//! fill. The publication is refused `Incomplete` and the incumbent stays
//! exact; a lease fails the run with the oracle's rule, and another refusal
//! ends it unsuccessful. `k1-publish-after-held-writes` runs
//! the same hold and release with no fault: the fill publishes and is read
//! exactly. Each history's judgment has a control that runs the other
//! history's steps under it: `k1-publish-held-writes-judged-failed` judges
//! the unfaulted fill's publication as one after a failed write, and
//! `k1-publish-failed-write-judged-published` judges the faulted fill's
//! refused publication as one that must publish.
//! `k1-publish-closed-judged-failed-write` closes the owner ahead of the
//! faulted fill's publication, which the closed owner refuses `Closed`: the
//! refusal is not the failed write's, so the judgment's premise stays
//! unformed and the run ends unsuccessful.
//! `k1-publish-one-held-write-judged-several` runs the faulted history's
//! steps over the short replacement, whose fill submits one write command:
//! the premise that the fill held two or more stays unformed, and the run
//! ends unsuccessful ahead of the fault.
//!
//! K2 starts from the eviction commit's rule (`storage::evict`
//! documentation: a victim whose fingerprint has a current, undeparted
//! attempt is refused `Replacing`, attempt intact, incumbent visible):
//! `k2-evict-beside-fill` runs one eviction step while a fill of the
//! resident's key is current, and the incumbent stays exact and is then
//! replaced by that fill. `k2-evict-beside-written-fill` runs the step twice
//! beside one fill, as the script's next step after the fill's grant, where
//! the fill's write may or may not have completed, and again once its write
//! completed with the fill still unpublished: each is refused `Replacing`,
//! the incumbent stays exact and the fill then replaces it.
//! `k2-evict-alone` runs the step with no fill, which removes the unleased
//! resident.
//!
//! K3 starts from the fill grant's rule (`storage::attempt` documentation: at
//! most one live attempt per full key per index shard):
//! `k3-second-fill-in-progress` begins a second fill of the key while the
//! first is current, which is refused `InProgress`, and the first publishes.
//! `k3-second-fill-after-publication` begins it after the first published,
//! which is granted. `k3-second-fill-beside-written-fill` begins the second
//! fill twice beside one fill, as the script's next step after the fill's
//! grant, where the fill's write may or may not have completed, and again
//! once its write completed with the fill still unpublished: each is
//! refused `InProgress`, and the first fill then publishes and is read
//! exactly. `k3-second-fill-at-publication` runs the same steps with the
//! later begin's fault removed: the fill publishes once its write
//! completed and ahead of that begin, in one step, and the begin is
//! granted. `k3-second-fill-written-judged-late` is the control of the
//! later begin: it publishes ahead of the begin as the sibling does, and
//! the granted begin is judged as one beside a written fill.
//!
//! K4 starts from REUSE (`storage` module documentation; obligation record
//! `mc-event-derived-return-oracle`): an extent returns to the allocator only
//! after service observes its slot's count at zero. Its histories run over
//! the two-slot storage, where the owner's maintenance evicts the resident or the
//! first replacement's publication displaces it.
//! `k4-reserve-beside-held-slots` publishes a
//! replacement under its publisher's lease, fills a second replacement, and
//! reserves a fill of a second key while the lease holds one slot and the
//! current fill the other: the reservation is refused for space, the leased
//! replacement reads exactly, and the second replacement then publishes and
//! reads exactly. `k4-reserve-with-room` reserves for the second key before
//! the second fill, while one slot is free, which is granted.
//!
//! K5 starts from the admission cutoff (`storage` module documentation:
//! after close, admission refuses and every existing owner stays valid; the
//! oracle's rules for a publication, a fill and a lookup after the cache
//! closed): `k5-closed-admits-nothing` closes the storage's admission while
//! a written fill is kept, and the fill's publication, a fill of a second
//! key and a lookup on a reader registered before the close are each refused
//! `Closed`; close service then returns every slot and frees every fill
//! record. `k5-open-admits` runs the same three operations with admission
//! open, and each is admitted. `k5-closed-admits-nothing` begins the fill
//! behind either answer to the publication. Its control admits both on a
//! storage whose history marks no close, and ends at the publication's
//! rule, as does each other answer to the fill behind an admitted
//! publication. Where the history marks the close, an admission of both
//! ends at the fill's rule; no registered control reaches that end.
//! `k5-open-fill-judged-closed` is a second control: the owner closes, the
//! storage's admission stays open, and the check fails the admitted fill
//! through the rule `a fill admitted after the cache closed`.
//! `k5-lookup-after-close` judges the lookup alone: it closes admission
//! with no fill begun, and a lookup of the resident key on
//! a reader registered before the close is refused `Closed`; close service
//! then returns every slot. `k5-lookup-open-leased` runs the same steps
//! with the close skipped: the open storage leases the lookup.
//! `k5-lookup-judged-open` is the control: it skips the close as the
//! sibling does, and the check of the closed storage's answer fails the
//! lease through the lookup's rule. `k5-closed-receives-nothing` starts from the
//! refusals of `WritableFill::receive` (`ReceiveError` documentation: each
//! copies no byte of the input; the oracle's rule for a receive after the
//! cache closed): it closes admission once a current fill holds the first
//! half of its payload, and the receive of the second half takes no byte
//! and answers `Closed`; the fill is aborted and close service drains.
//! `k5-open-receives` offers the second half with admission open, and the
//! fill publishes and reads exactly.
//!
//! K6 starts from the right limit (`storage::lookup` documentation of
//! `RetainLimit`: the object already holds `C` external rights; the
//! `storage::acquire` module documentation): `k6-lookup-at-right-limit`
//! leases every right of the resident, and one more lookup is refused
//! `RetainLimit`; the rights are then released and a GET reads the resident
//! exactly. `k6-lookup-below-right-limit` leaves one right free, and the
//! lookup is leased.
//!
//! K7 starts from the owner's invalidation after its close (`Owner::invalidate`
//! documentation: `Closed` after `Owner::close`, with the mapping unchanged;
//! the oracle's rule for an invalidation after the cache closed):
//! `k7-invalidate-after-close` closes the owner and then asks it to
//! invalidate key 1, which is refused `Closed` with the storage's count of
//! visible keys unchanged. `k7-invalidate-before-close` asks before the
//! close: the invalidation is acknowledged with the key's mapping removed and
//! one key fewer visible, and the owner closes afterwards. The mapping is
//! judged by the shards' visible-key counts, which `Storage::shard_report`
//! reads without a registration, a lease or the volume, so a closed owner's
//! storage is read as an open one's is.
//!
//! K8 starts from the join's rule (`storage::join` module documentation: a
//! departed publication is joinable only while its object is still the
//! key's mapping; the oracle's rule for a hit after a recorded removal of
//! its label in the same tenure): `k8-search-after-eviction` publishes a
//! fill, drops its publisher's lease, evicts the published version and
//! searches the key with `Registration::lookup_or_join`, all in one step
//! with no owner poll inside it, so the fill's departed record is still
//! unfreed when the search runs. Until the owner's service runs, the
//! evicted version's slot also still counts a right on its incarnation, so
//! a follower joined to the departed record would lease the version: the
//! join's walk of the key's mapping alone refuses it. The search leases
//! nothing, through neither a hit nor a joined follower, and a GET then
//! misses.
//! `k8-search-after-publication` runs the step without the eviction: the
//! search leases the version the fill published and a GET reads it exactly.
//! `k8-get-after-eviction-cancelled` cancels the GET at its issue. The GET
//! ends `Failed(Cancelled)`, leaving presence undetermined, and the run ends
//! unsuccessful.
//! K8 uses `k8-search-judged-after-eviction` and
//! `k8-get-judged-after-eviction` as controls.
//!
//! K9 starts from the cutoff of a closed cache (`storage::writable` module
//! documentation: close refuses new receives, reservations and
//! publications; the oracle's rule for a fill after the cache closed). Its
//! histories run over the sequence storage, where a fill of
//! [`SEQUENCED_METADATA`] metadata bytes and one body byte spans two extents
//! and claims them through a promised placement.
//! `k9-placement-across-close` promises such a fill of key 2 with no extent
//! placed, closes the owner, then places both extents and takes the shard
//! hold, and the closed owner must refuse the placement or the hold
//! `Closed`. The owner's close closes its volume's readiness and leaves the
//! storage's cutoff open; each placement reads the readiness word under the
//! pool gate, so the closed owner refuses the placement `Closed` with no
//! extent placed, and the history passes. The oracle's rule judges a fill
//! row invoked after an acknowledged close; K9's check judges the answer to
//! the placement, which comes after the close.
//! `k9-placement-across-storage-close` runs the first history's steps with the
//! storage's own close, which leaves the readiness word `Live`: the
//! placement places both extents, the shard hold reads the cutoff, the
//! closed storage refuses the kept placement `Closed`, and the history
//! passes.
//! The hold reads the cutoff before it claims the key's index place
//! (`storage::writable` module documentation: the claims follow the record
//! check), so the check also requires the storage's additional-key claims
//! after a `Closed` to equal those before the step, and fails a `Closed`
//! that kept a claim through the same rule.
//! `k9-promise-after-close` closes the owner before the promise, which a
//! closed cache refuses `Closed` at the begin, the decision or the promise.
//! A refusal other than `Closed` leaves either check's premise unformed.
//! `k9-revoked-placement-judged-closed` revokes the kept placement with an
//! invalidation of its key, so its hold is refused `Superseded`, and
//! `k9-stale-promise-judged-closed` promises under a decision made for
//! another body, which is refused `Superseded`; both runs end unsuccessful
//! under the check's witness.
//! `k9-promise-judged-open` is a control of `k9-promise-after-close`'s
//! check: it skips the close, the open owner keeps the promise, and the
//! check fails it through the rule.
//!
//! K10 starts from the deadline rule `k1-publish-expired` starts from, for a
//! lookup (the oracle's rule for a hit at or past the deadline):
//! `k10-lookup-at-deadline` publishes the replacement with a deadline at a
//! whole second, leases it under a storage sample one second below the
//! deadline, and then looks it up under a sample equal to the deadline and
//! under one a second past it. Each lookup is refused `Expired`, and a GET
//! served under the held sample misses. `k10-lookup-below-deadline` takes
//! its sample one tick below the deadline: the lookup is leased and the
//! GET reads the replacement exactly. Each K10 control gives one judged
//! step the check of the other side of the deadline:
//! `k10-lookup-below-judged-at-deadline` judges the lookup one tick below
//! the deadline as one at it, `k10-get-below-judged-past-deadline` judges
//! the GET served one tick below the deadline as one past it,
//! `k10-get-bytes-judged-missed-past-deadline` judges that GET's bytes as
//! those of a GET past the deadline that ended `Missing`,
//! `k10-get-ending-judged-past-deadline` judges that GET's `Complete`
//! ending as that of a GET past the deadline that delivered no byte,
//! `k10-lookup-at-judged-below-deadline` judges the lookup at the deadline
//! as one below it, and `k10-lookup-below-judged-after-invalidation`
//! judges the lookup one tick below the deadline after an acknowledged
//! invalidation removed the version.
//!
//! Each control runs its history's check where the fault never formed, so
//! the outcome the check forbids happens and the check fails it through its
//! rule: an invalidation skipped, a live deadline, a publication after the
//! write's terminal, an eviction after the fill ended, a second fill begun
//! after the first published, a reservation made while a slot is free, a
//! publication with admission open, a lookup with admission open, a
//! receive with admission open, a
//! lookup with one right free, an invalidation the open owner
//! acknowledges, a search and a GET of a published version that stays
//! the key's mapping, a kept placement the open owner grants, a
//! placement the open owner promised, judged as the answer to a promise
//! after the close, a granted placement that keeps its claim, judged
//! as a `Closed` answer, a lookup and a GET one tick below the deadline,
//! judged as at or past it, a lookup at the deadline, judged as one
//! below it, and a lookup of a version an invalidation removed, judged as
//! one of the live version.

use crate::index::ShardIndex;
use crate::storage::device::sim::Fault;
use crate::storage::owner_fixture::Commit;
use crate::storage::{
    AllocationId, BeginError, CacheVersion, Decision, DeviceStatus, FillPublishError,
    FillReserveError, InvalidateError, JoinedReadError, LookupError, PlacingFill, ReceiveError,
    ShardReport, Sought, SoughtError, WriteProgress,
};

use super::super::SEQUENCED_METADATA;

use super::incidents::incumbent_kept;
use super::*;

const REVOKED_REFUSED: &str = "the revoked fill's publication was refused";
const LATE_REFUSED: &str = "the publication past its deadline was refused";
const EARLY_REFUSED: &str = "the publication before its write's terminal was refused";
const PREFIX_TAKEN: &str = "the owner took a prefix of the replacement";
const PARTIAL_IDLE: &str = "the fill held fewer bytes than its length and no outstanding command";
const PARTIAL_REFUSED: &str = "the partial fill's publication refused Incomplete";
const WRITES_ARMED: &str = "owner write commands held";
const WRITES_HELD: &str = "the fill's write commands held at the device";
const SEVERAL_HELD: &str = "the fill held two or more writes";
const WRITE_FAULTED: &str = "the device accepted an I/O error for the fill's write";
const FIRST_RELEASED: &str = "the fill's first held write released alone";
const WRITES_RELEASED: &str = "the held writes released";
const TERMINALS_DELIVERED: &str = "the device delivered the terminal of every fill write";
const FAILED_AHEAD: &str =
    "the device delivered the failed write's terminal ahead of the written ones";
const FAILED_REFUSED: &str = "the failed fill's publication refused";
const EVICTION_REFUSED: &str = "the eviction refused the current fill's incumbent";
const WRITTEN_REFUSED: &str = "the eviction refused the written fill's incumbent";
const EVICTION_REMOVED: &str = "the eviction removed the unleased resident";
const SECOND_REFUSED: &str = "the second fill was refused in progress";
const SECOND_WRITTEN_REFUSED: &str = "the second fill beside the written fill was refused";
const LATER_GRANTED: &str = "a fill after the publication was granted";
const SPACE_REFUSED: &str = "the reservation beside the held slots was refused";
const ROOM_GRANTED: &str = "a reservation beside one held slot was granted";
const READER_REGISTERED: &str = "a reader registered";
const STORAGE_CLOSED: &str = "the storage's admission closed";
const CLOSED_DRAINED: &str = "the closed storage returned every slot and fill record";
const RIGHTS_LEASED: &str = "the resident's rights were leased";
const LIMIT_REFUSED: &str = "the lookup at the right limit was refused";
const BELOW_LEASED: &str = "a lookup below the right limit was leased";
const CLOSED_REFUSED: &str = "the closed storage refused a publication, a fill and a lookup";
const LOOKUP_REFUSED: &str = "the closed storage refused the lookup";
const LOOKUP_LEASED: &str = "the open storage leased the lookup";
const OPEN_ADMITTED: &str = "the open storage admitted a publication, a fill and a lookup";
const HALF_RECEIVED: &str = "the fill took the first half of its payload";
const RECEIVE_REFUSED: &str = "the closed storage's receive took no byte and answered Closed";
const REST_RECEIVED: &str = "the open storage's receive took the rest of the payload";
const KEY_RESIDENT: &str = "the storage maps the resident key";
const OWNER_CLOSED: &str = "the owner closed";
const INVALIDATE_REFUSED: &str = "the closed owner refused Closed";
const MAPPING_STAYS: &str = "the mapping stays after the refusal";
const INVALIDATE_ACKNOWLEDGED: &str = "the open owner acknowledged";
const MAPPING_REMOVED: &str = "the acknowledgment removed the mapping";
const VERSION_REMOVED: &str = "the eviction removed the version the fill published";
const NOTHING_LEASED: &str = "the search after the eviction leased nothing";
const REPLACEMENT_LEASED: &str = "the search leased the version the fill published";
const SEARCHED: &str = "the search of key 1 ran to an answer";
const REMOVED_HIT: &str = "a hit after a recorded removal of its label in the same tenure";
const PLACEMENT_PROMISED: &str = "a two-extent placement was promised";
const PLACEMENT_REVOKED: &str = "an invalidation revoked the placement";
const PLACEMENT_REFUSED: &str = "the closed owner refused the placement";
const PROMISE_REFUSED: &str = "the closed owner refused the promise";
const EXPIRING_PUBLISHED: &str = "replacement published with a deadline at a whole second";
const LEASED_BEFORE: &str = "a lookup a second below the deadline leased the version";
const NO_LEASE_AT: &str = "a lookup at the deadline returned no lease";
const NO_LEASE_PAST: &str = "a lookup a second past the deadline returned no lease";
const LEASED_ONE_BELOW: &str = "a lookup one tick below the deadline leased the version";
const LIVE_GET_DELIVERED: &str = "the GET one tick below the deadline completed with bytes";
const OWNER_SAMPLED_PAST: &str = "an owner turn took its last sample a second past the deadline";
const OWNER_SAMPLED_BELOW: &str = "an owner turn took its last sample one tick below the deadline";

/// The obligation each key-operation check's mark judges.
pub(super) const CHECKS: [(&str, Obligation); 28] = [
    (INVALIDATE_REFUSED, Obligation::History),
    (INVALIDATE_ACKNOWLEDGED, Obligation::History),
    (LIMIT_REFUSED, Obligation::History),
    (BELOW_LEASED, Obligation::History),
    (CLOSED_REFUSED, Obligation::History),
    (LOOKUP_REFUSED, Obligation::History),
    (LOOKUP_LEASED, Obligation::History),
    (OPEN_ADMITTED, Obligation::History),
    (NO_LEASE_AT, Obligation::History),
    (NO_LEASE_PAST, Obligation::History),
    (LEASED_ONE_BELOW, Obligation::Bytes),
    (RECEIVE_REFUSED, Obligation::History),
    (SPACE_REFUSED, Obligation::Custody),
    (ROOM_GRANTED, Obligation::Custody),
    (REVOKED_REFUSED, Obligation::History),
    (LATE_REFUSED, Obligation::History),
    (EARLY_REFUSED, Obligation::History),
    (PARTIAL_REFUSED, Obligation::History),
    (FAILED_REFUSED, Obligation::History),
    (EVICTION_REFUSED, Obligation::History),
    (WRITTEN_REFUSED, Obligation::History),
    (EVICTION_REMOVED, Obligation::History),
    (SECOND_REFUSED, Obligation::History),
    (SECOND_WRITTEN_REFUSED, Obligation::History),
    (LATER_GRANTED, Obligation::History),
    (NOTHING_LEASED, Obligation::History),
    (PLACEMENT_REFUSED, Obligation::History),
    (PROMISE_REFUSED, Obligation::History),
];

/// What the kept fill's publication answered.
enum Answer {
    /// The refusal the history's fault requires.
    Refused,
    Published,
    /// Another refusal: the fault's premise did not form.
    Other,
}

/// Publishes the kept fill under `deadline` and classifies the answer
/// against `refused`, the refusal the fault requires. The refused fill's
/// record and unit return through the owner's maintenance, so the history
/// waits out the owner's maintenance rest before its second replacement.
fn publication(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    deadline: u64,
    refused: FillPublishError,
) -> Answer {
    let fill = world.history.fill.take().expect("a kept fill");
    let answer = world
        .scene
        .owner
        .publish_fill(fill, deadline, 2, &mut budget());
    rest(world, now);
    match answer {
        Ok(_) => Answer::Published,
        Err(error) if error == refused => Answer::Refused,
        Err(_) => Answer::Other,
    }
}

/// World time past the owner's maintenance rest.
const REST_US: u64 = 10 * super::super::super::owner::MAINTAIN_REST_US;

/// Makes the owner due at `now` and wakes the run once its maintenance rest
/// has passed.
pub(super) fn rest(world: &mut Mixed<'_, '_, '_>, now: u64) {
    world.owner_due = now;
    world.history.released_at = now;
    world.history.wake = Some(now + REST_US);
}

pub(super) fn rested(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    now >= world.history.released_at + REST_US
}

/// Ends the run unsuccessful: the premise behind `witness` did not form.
fn unformed(world: &mut Mixed<'_, '_, '_>, witness: &'static str) -> u64 {
    world.first.record(Failure::Unsuccessful(witness));
    0
}

/// A deadline one minute past `now`, as the replacement's publication takes.
fn live_deadline(now: u64) -> u64 {
    ticks(now + 60 * super::super::SECOND_US)
}

fn publish_revoked(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match publication(world, now, live_deadline(now), FillPublishError::Superseded) {
        Answer::Refused => mark(world, REVOKED_REFUSED),
        Answer::Published => fail(
            world,
            Obligation::History,
            rule!("a fill revoked by an invalidation or a tenure change published"),
        ),
        Answer::Other => unformed(world, REVOKED_REFUSED),
    }
}

/// Judges the kept fill's publication under `deadline` as one at or past its
/// deadline: `Expired` marks `refused`, a lease is the violation, and
/// another refusal leaves the premise behind `refused` unformed.
pub(super) fn judge_reached(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    deadline: u64,
    refused: &'static str,
) -> u64 {
    match publication(world, now, deadline, FillPublishError::Expired) {
        Answer::Refused => mark(world, refused),
        Answer::Published => fail(
            world,
            Obligation::History,
            rule!("a publication at or past its deadline"),
        ),
        Answer::Other => unformed(world, refused),
    }
}

fn judge_expired(world: &mut Mixed<'_, '_, '_>, now: u64, deadline: u64) -> u64 {
    judge_reached(world, now, deadline, LATE_REFUSED)
}

/// The deadline is the timeline's first tick, which every sample has reached.
fn publish_expired(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judge_expired(world, now, 1)
}

/// A control: the publication carries a live deadline and is judged as one
/// past its deadline.
fn publish_live_as_expired(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judge_expired(world, now, live_deadline(now))
}

/// Fills the replacement and publishes it in the same step, while its one
/// write command is outstanding. A refused fill repeats the step, and a
/// write that is no longer outstanding leaves the premise unformed.
fn publish_incomplete(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if fill_b(world, now) == STAY {
        return STAY;
    }
    let outstanding = world
        .history
        .fill
        .as_ref()
        .is_some_and(|fill| world.scene.owner.fill_progress(fill).outstanding_commands == 1);
    if !outstanding {
        return unformed(world, EARLY_REFUSED);
    }
    publish_written_as_incomplete(world, now)
}

/// Judges the kept fill's publication as one before its write's terminal; a
/// control runs it once the write completed.
fn publish_written_as_incomplete(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match publication(world, now, live_deadline(now), FillPublishError::Incomplete) {
        Answer::Refused => mark(world, EARLY_REFUSED),
        Answer::Published => fail(
            world,
            Obligation::History,
            rule!("a publication before its writes completed"),
        ),
        Answer::Other => unformed(world, EARLY_REFUSED),
    }
}

/// Bytes of the replacement `k1-publish-partial` streams, fewer than the 1200
/// its fill reserves.
const PREFIX: usize = 500;

/// Reserves the local fill of the replacement and streams its first `len`
/// bytes through the owner in one call. Returns the bytes the fill then
/// holds, or `None` when storage refused the reservation.
fn stream(world: &mut Mixed<'_, '_, '_>, len: usize) -> Option<u64> {
    let object = version_b();
    let mut fill = fill(world.storage(), &key(1), object.len())?;
    world
        .registry
        .borrow_mut()
        .register(key(1), LABEL_B, 0, object.clone());
    let io = &mut crate::storage::WorkBudget::with_io(0, usize::MAX, usize::MAX);
    let taken = world
        .scene
        .owner
        .receive_fill(&mut fill, &object[..len], io);
    let held = fill.received();
    world.history.fill = Some(fill);
    Some(if taken.is_ok() { held } else { u64::MAX })
}

/// The fault of `k1-publish-partial`: the fill receives a prefix of its
/// payload and nothing more.
fn fill_prefix(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some(held) = stream(world, PREFIX) else {
        return STAY;
    };
    premised(world, held == PREFIX as u64, PREFIX_TAKEN)
}

/// The bytes the kept fill holds and its write progress on the owner's
/// volume.
fn held(world: &Mixed<'_, '_, '_>) -> Option<(u64, crate::storage::WriteProgress)> {
    let fill = world.history.fill.as_ref()?;
    Some((fill.received(), world.scene.owner.fill_progress(fill)))
}

/// The kept fill has no write command outstanding.
fn no_write_outstanding(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    held(world).is_some_and(|(_, progress)| progress.outstanding_commands == 0)
}

/// Judges the publication of a fill that holds part of its payload, with no
/// write outstanding and none failed: a lease is the violation, `Incomplete`
/// marks the check, and any other refusal leaves the premise unformed. With
/// no command outstanding the write set holds no in-flight right, so the
/// readiness precheck alone stands between the fill and the index. A
/// control passes `planted`, the answer its judgment reads in place of the
/// owner's; the publication and the premise are the owner's own.
fn publish_partial_judged(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    planted: Option<Result<(), FillPublishError>>,
) -> u64 {
    let len = version_b().len() as u64;
    let partial = held(world).is_some_and(|(received, progress)| {
        received < len
            && !progress.failed
            && progress.completed_units < progress.len_units
            && progress.outstanding_commands == 0
    });
    if premised(world, partial, PARTIAL_IDLE) == 0 {
        return 0;
    }
    let fill = world.history.fill.take().expect("a fill");
    let answer = world
        .scene
        .owner
        .publish_fill(fill, live_deadline(now), 2, &mut budget());
    world.owner_due = now;
    match planted.unwrap_or(answer.map(|_| ())) {
        Ok(()) => fail(
            world,
            Obligation::History,
            rule!("a publication before its writes completed"),
        ),
        Err(FillPublishError::Incomplete) => mark(world, PARTIAL_REFUSED),
        Err(_) => unformed(world, PARTIAL_REFUSED),
    }
}

fn publish_partial(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    publish_partial_judged(world, now, None)
}

/// A control: the owner's answer to the partial fill's publication is read
/// as a lease, as an owner that publishes a fill short of its payload
/// would answer.
fn publish_partial_leased(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    publish_partial_judged(world, now, Some(Ok(())))
}

/// Fills the second replacement. A refused fill that departed unrevoked
/// stays the key's attempt until the owner's fill service frees its record,
/// so a refused grant, admission or reservation repeats the step after
/// another maintenance rest.
pub(super) fn fill_second(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    fill_later(world, now, &version_c(), LABEL_C)
}

/// Fills a later replacement of key 1; a refused fill rests the owner
/// again and repeats the step.
pub(super) fn fill_later(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    object: &[u8],
    label: Label,
) -> u64 {
    let filled = fill_with(world, object, label);
    if filled == STAY {
        rest(world, now);
    }
    filled
}

fn fresh_exact_c(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fresh_exact_of(world, &version_c())
}

/// The second replacement a faulted history fills, publishes and reads
/// exactly once its refusal was judged.
const HEALED: [Step; 5] = [
    step("fill-second", rested, fill_second),
    step("publish-second", fill_written, publish_fill),
    step("qualified-get", active_put, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_c),
    JUDGE,
];

const K1_ADMITTED: [Step; 5] = [
    step("fill-replacement", always, fill_b),
    step("publish-replacement", fill_written, publish_fill),
    step("qualified-get", active_put, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

const K1_REVOKED: [Step; 10] = joined(
    [
        step("fill-replacement", always, fill_b),
        step("invalidate", fill_written, invalidate),
        step("publish-revoked", fill_written, publish_revoked),
        step("fresh-get", active_put, fresh_get),
        step("fresh-miss", fresh_decided, fresh_missed),
    ],
    HEALED,
);

const K1_REVOKED_UNINVALIDATED: [Step; 10] = replaced(
    K1_REVOKED,
    "invalidate",
    step("invalidate-skipped", fill_written, removed_step),
);

const K1_EXPIRED: [Step; 9] = joined(
    [
        step("fill-replacement", always, fill_b),
        step("publish-expired", fill_written, publish_expired),
        step("incumbent-get", active_put, fresh_get),
        step("incumbent-read", fresh_decided, incumbent_kept),
    ],
    HEALED,
);

const K1_EXPIRED_LIVE: [Step; 9] = replaced(
    K1_EXPIRED,
    "publish-expired",
    step(
        "publish-live-as-expired",
        fill_written,
        publish_live_as_expired,
    ),
);

const K1_INCOMPLETE: [Step; 8] = joined(
    [
        step("publish-incomplete", always, publish_incomplete),
        step("incumbent-get", active_put, fresh_get),
        step("incumbent-read", fresh_decided, incumbent_kept),
    ],
    HEALED,
);

const K1_INCOMPLETE_WRITTEN: [Step; 9] = joined(
    [
        step("fill-replacement", always, fill_b),
        step(
            "publish-written-as-incomplete",
            fill_written,
            publish_written_as_incomplete,
        ),
        step("incumbent-get", active_put, fresh_get),
        step("incumbent-read", fresh_decided, incumbent_kept),
    ],
    HEALED,
);

/// The fill holds a prefix of its payload; its publication is refused and
/// the incumbent stays.
const K1_PARTIAL: [Step; 5] = [
    step("fill-prefix", always, fill_prefix),
    step(
        "publish-partial-fill",
        no_write_outstanding,
        publish_partial,
    ),
    step("qualified-get", active_put, fresh_get),
    step("incumbent-read", fresh_decided, incumbent_exact),
    JUDGE,
];

/// The control of the partial fill's publication: the same steps, with the
/// owner's refusal judged as a lease.
const K1_PARTIAL_LEASED: [Step; 5] = replaced(
    K1_PARTIAL,
    "publish-partial-fill",
    step(
        "publish-partial-fill-leased",
        no_write_outstanding,
        publish_partial_leased,
    ),
);

/// Holds every write command the owner's device accepts from here on.
fn hold_writes(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.hold_writes = true;
    mark(world, WRITES_ARMED)
}

/// Starts the fill of the long replacement, which spans more than one
/// write buffer and so submits several write commands, after noting how
/// many writes the history held before it, so the writes held from here on
/// are the fill's.
fn fill_under_hold(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.supplied_at = world.history.writes.len();
    fill_long(world, now)
}

/// The fill of the history that holds one write: the short replacement,
/// which fits one write buffer and submits one write command.
fn fill_short_under_hold(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.supplied_at = world.history.writes.len();
    fill_b(world, now)
}

/// The write commands the history held since the fill began.
fn fill_writes<'w>(world: &'w Mixed<'_, '_, '_>) -> &'w [CommandToken] {
    &world.history.writes[world.history.supplied_at..]
}

/// The kept fill's write progress on the owner's volume.
fn progress(world: &Mixed<'_, '_, '_>) -> Option<WriteProgress> {
    let fill = world.history.fill.as_ref()?;
    Some(world.scene.owner.fill_progress(fill))
}

/// The fill submitted every unit, and the history holds at least as many
/// writes as the fill has outstanding.
fn writes_held(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    progress(world).is_some_and(|progress| {
        progress.submitted_units == progress.len_units
            && progress.outstanding_commands > 0
            && fill_writes(world).len() >= progress.outstanding_commands as usize
    })
}

/// The device holds exactly the fill's outstanding write commands, each
/// still pending.
fn held_exactly(world: &Mixed<'_, '_, '_>) -> bool {
    let outstanding = progress(world).map_or(0, |progress| progress.outstanding_commands);
    let tokens = fill_writes(world);
    let control = &world.scene.control;
    tokens.len() == outstanding as usize
        && tokens.iter().all(|&token| control.try_hold(token).is_ok())
}

/// The premises of the fault, and the whole step in the fault's place:
/// the device holds exactly the fill's outstanding write commands, and they
/// are two or more, so the set has a write beside the one the fault fails.
fn held_several(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let held = held_exactly(world);
    if premised(world, held, WRITES_HELD) == 0 {
        return 0;
    }
    let several = fill_writes(world).len() >= 2;
    premised(world, several, SEVERAL_HELD)
}

/// Fails the fill's first held write at the device: it moves no byte and
/// reports an I/O error.
fn fault_write(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if held_several(world, now) == 0 {
        return 0;
    }
    let token = fill_writes(world)[0];
    let status = Fault::Status(DeviceStatus::Kernel(-libc::EIO));
    let faulted = world.scene.control.try_fault(token, status).is_ok();
    premised(world, faulted, WRITE_FAULTED)
}

/// Releases the fill's first held write alone, the one the faulted history
/// failed, and keeps the hold on the rest.
fn release_first_write(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let first = fill_writes(world)[0];
    world.scene.control.release(first);
    mark(world, FIRST_RELEASED)
}

/// The fill's write set counts fewer outstanding commands than the history
/// held for it: the terminal of the write released alone has applied, and
/// the device still holds the others, so each of their terminals applies
/// after it.
fn first_write_ended(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    progress(world)
        .is_some_and(|progress| (progress.outstanding_commands as usize) < fill_writes(world).len())
}

/// Ends the hold. The history keeps the tokens to read their terminals from
/// the device.
fn release_writes(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.hold_writes = false;
    for &token in &world.history.writes {
        world.scene.control.release(token);
    }
    mark(world, WRITES_RELEASED)
}

/// The fill has no write command outstanding.
fn writes_ended(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    progress(world).is_some_and(|progress| progress.outstanding_commands == 0)
}

/// The device's event log holds the delivery of every fill write's terminal
/// to the driver. The premise is read from the device and not from the
/// fill's progress, which is what the terminal's accounting reports.
fn terminals_delivered(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let events = world.scene.control.events();
    let delivered = fill_writes(world).iter().all(|&token| {
        events
            .iter()
            .any(|event| matches!(*event, DiskEvent::Delivered(done) if done == token))
    });
    premised(world, delivered, TERMINALS_DELIVERED)
}

/// A device log that holds a failed write ahead of written ones: the
/// device moved no byte for the first of `tokens`, moved bytes for each
/// other one, of which there is at least one, and delivered the first
/// one's terminal ahead of each of theirs.
fn failed_ahead_of_written(events: &[DiskEvent], tokens: &[CommandToken]) -> bool {
    let moved = |token| {
        events.iter().any(|event| {
            matches!(*event, DiskEvent::Executed { token: done, len, .. } if done == token && len > 0)
        })
    };
    let delivered = |token| {
        events
            .iter()
            .position(|event| *event == DiskEvent::Delivered(token))
    };
    let Some((&failed, written)) = tokens.split_first() else {
        return false;
    };
    let Some(first) = delivered(failed) else {
        return false;
    };
    !written.is_empty()
        && !moved(failed)
        && written
            .iter()
            .all(|&token| moved(token) && delivered(token).is_some_and(|later| later > first))
}

/// The premise of the faulted fill's publication: the device failed the
/// fill's first held write, wrote the others and delivered the failed
/// terminal first. The premise is read from the device's event log and
/// not from the fill's progress: the publication refuses from that
/// progress, so a defect in the terminal's accounting must reach the
/// judged publication and not end the run here.
fn failed_write_ahead(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let events = world.scene.control.events();
    let ahead = failed_ahead_of_written(&events, fill_writes(world));
    premised(world, ahead, FAILED_AHEAD)
}

/// Publishes the kept fill through the owner and returns the publication's
/// answer with its lease dropped: the judgments need whether one was
/// returned and, for a refusal, which. The step calls the owner directly
/// and sets no maintenance rest, which the family's later steps do not
/// wait on.
fn published_after_hold(world: &mut Mixed<'_, '_, '_>, now: u64) -> Result<(), FillPublishError> {
    let fill = world.history.fill.take().expect("a kept fill");
    let published = world
        .scene
        .owner
        .publish_fill(fill, live_deadline(now), 2, &mut budget())
        .map(drop);
    world.owner_due = now;
    published
}

/// Judges the kept fill's publication as one after a write the device
/// failed: `Incomplete` marks the refusal, a lease is the violation, and
/// another refusal leaves the premise behind the mark unformed.
fn publish_failed_write(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match published_after_hold(world, now) {
        Err(FillPublishError::Incomplete) => mark(world, FAILED_REFUSED),
        Ok(()) => fail(
            world,
            Obligation::History,
            rule!("a publication before every write of its attempt delivered success"),
        ),
        Err(_) => unformed(world, FAILED_REFUSED),
    }
}

/// A fill whose every write delivered success publishes.
fn publish_after_held_writes(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if published_after_hold(world, now).is_err() {
        return fail(
            world,
            Obligation::Progress,
            rule!("the replacement never published"),
        );
    }
    mark(world, "replacement published")
}

/// The GET after the refused publication reads the incumbent exactly.
fn incumbent_exact(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fresh_exact_of(world, &version_a())
}

/// The GET after the long replacement's publication reads it exactly.
fn long_replacement_exact(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fresh_exact_of(world, &long_b())
}

/// One of the fill's several writes fails at the device and its terminal
/// applies ahead of the others, which succeed; the publication is refused
/// and the incumbent stays.
const K1_FAILED_WRITE: [Step; 11] = [
    step("hold-writes", always, hold_writes),
    step("fill-replacement", always, fill_under_hold),
    step("fault-write", writes_held, fault_write),
    step("release-first-write", always, release_first_write),
    step("release-writes", first_write_ended, release_writes),
    step("write-terminals", writes_ended, terminals_delivered),
    step("failed-ahead", always, failed_write_ahead),
    step("publish-failed-write", always, publish_failed_write),
    step("qualified-get", active_put, fresh_get),
    step("incumbent-read", fresh_decided, incumbent_exact),
    JUDGE,
];

/// The same hold, release and publication with no fault; the replacement
/// publishes and is read.
const K1_AFTER_HELD_WRITES: [Step; 10] = [
    step("hold-writes", always, hold_writes),
    step("fill-replacement", always, fill_under_hold),
    step("keep-write", writes_held, held_several),
    step("release-first-write", always, release_first_write),
    step("release-writes", first_write_ended, release_writes),
    step("write-terminals", writes_ended, terminals_delivered),
    step(
        "publish-after-held-writes",
        always,
        publish_after_held_writes,
    ),
    step("qualified-get", active_put, fresh_get),
    step("replacement-read", fresh_decided, long_replacement_exact),
    JUDGE,
];

/// A control: every write of the fill delivered success, and its
/// publication is judged as one after a failed write.
const K1_HELD_WRITES_JUDGED_FAILED: [Step; 10] = replaced(
    K1_AFTER_HELD_WRITES,
    "publish-after-held-writes",
    step("publish-judged-failed", always, publish_failed_write),
);

/// A control: the device failed one write of the fill, and its refused
/// publication is judged as one that must publish.
const K1_FAILED_WRITE_JUDGED_PUBLISHED: [Step; 11] = replaced(
    K1_FAILED_WRITE,
    "publish-failed-write",
    step(
        "publish-judged-published",
        always,
        publish_after_held_writes,
    ),
);

/// The faulted history's steps over a fill of one write command: the
/// premise that the fill held two or more stays unformed, and the run ends
/// unsuccessful.
const K1_ONE_HELD_WRITE: [Step; 11] = replaced(
    K1_FAILED_WRITE,
    "fill-replacement",
    step("fill-short-replacement", always, fill_short_under_hold),
);

/// The owner closes ahead of the faulted fill's publication, so the owner
/// refuses it `Closed`, and the judgment of a publication after a failed
/// write leaves the premise behind its mark unformed.
fn publish_closed_as_failed_write(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if close_admission(world, now) == 0 {
        return 0;
    }
    publish_failed_write(world, now)
}

/// The faulted history's steps with the owner closed ahead of the
/// publication: the refusal is not the failed write's, and the run ends
/// unsuccessful.
const K1_CLOSED_JUDGED_FAILED_WRITE: [Step; 11] = replaced(
    K1_FAILED_WRITE,
    "publish-failed-write",
    step(
        "publish-closed-judged-failed-write",
        always,
        publish_closed_as_failed_write,
    ),
);

/// One eviction step on the owner's storage, judged for a resident whose
/// key has a current fill: `Replacing` marks `refused`, a removal is the
/// violation, and any other answer leaves the premise behind `refused`
/// unformed.
fn judge_eviction(world: &mut Mixed<'_, '_, '_>, refused: &'static str) -> u64 {
    match world.evict_commit() {
        Some(Commit::Replacing) => mark(world, refused),
        Some(Commit::Evicted { .. }) => fail(
            world,
            Obligation::History,
            rule!("an eviction while a fill is current"),
        ),
        _ => unformed(world, refused),
    }
}

/// The eviction step the script runs next after the fill's grant; the
/// fill's write may or may not have completed by then.
fn evict_beside_fill(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_eviction(world, EVICTION_REFUSED)
}

/// The eviction step once the kept fill's write completed, the fill still
/// unpublished and so as current as when it began.
fn evict_beside_written(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_eviction(world, WRITTEN_REFUSED)
}

/// A control: the fill ends before the eviction step, which is judged as
/// one beside a current fill.
fn evict_after_abort(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.fill.take().expect("a kept fill").abort();
    judge_eviction(world, EVICTION_REFUSED)
}

/// A control: the fill ends once its write completed and before the second
/// eviction step, which is judged as one beside a written fill.
fn evict_written_after_abort(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.fill.take().expect("a kept fill").abort();
    judge_eviction(world, WRITTEN_REFUSED)
}

/// One eviction step with no fill of the resident's key: it removes the
/// unleased resident.
fn evict_alone(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if !matches!(world.evict_commit(), Some(Commit::Evicted { .. })) {
        return unformed(world, EVICTION_REMOVED);
    }
    world.owner_due = now;
    mark(world, EVICTION_REMOVED)
}

const K2_BESIDE: [Step; 7] = [
    step("fill-replacement", always, fill_b),
    step("evict-beside-fill", always, evict_beside_fill),
    step("incumbent-get", active_put, fresh_get),
    step("incumbent-read", fresh_decided, incumbent_kept),
    step("publish-replacement", fill_written, publish_fill),
    step("qualified-get", active_put, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_b),
];

const K2_BESIDE_JUDGED: [Step; 8] = joined(K2_BESIDE, [JUDGE]);

const K2_BESIDE_WRITTEN: [Step; 9] = [
    step("fill-replacement", always, fill_b),
    step("evict-beside-fill", always, evict_beside_fill),
    step(
        "evict-beside-written-fill",
        fill_written,
        evict_beside_written,
    ),
    step("incumbent-get", active_put, fresh_get),
    step("incumbent-read", fresh_decided, incumbent_kept),
    step("publish-replacement", fill_written, publish_fill),
    step("qualified-get", active_put, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

const K2_AFTER_ABORT: [Step; 8] = replaced(
    K2_BESIDE_JUDGED,
    "evict-beside-fill",
    step("evict-after-abort", always, evict_after_abort),
);

const K2_WRITTEN_AFTER_ABORT: [Step; 9] = replaced(
    K2_BESIDE_WRITTEN,
    "evict-beside-written-fill",
    step(
        "evict-written-after-abort",
        fill_written,
        evict_written_after_abort,
    ),
);

const K2_ALONE: [Step; 6] = joined([step("evict-alone", always, evict_alone)], K1_ADMITTED);

/// Begins a second fill of key 1 on the owner's storage and judges it
/// beside the kept fill: `InProgress` marks `refused`, a grant is the
/// violation, and any other refusal leaves the premise behind `refused`
/// unformed.
fn judge_second_fill(world: &mut Mixed<'_, '_, '_>, refused: &'static str) -> u64 {
    match world
        .storage()
        .begin_fill(&key(1), CacheVersion(0), 2, &mut budget())
    {
        Err(BeginError::InProgress) => mark(world, refused),
        Ok(attempt) => {
            attempt.abort();
            fail(
                world,
                Obligation::History,
                rule!("a key was granted a second fill beside its current attempt"),
            )
        }
        Err(_) => unformed(world, refused),
    }
}

/// The second begin the script runs next after the first fill's grant; the
/// first fill's write may or may not have completed by then.
fn second_fill_refused(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_second_fill(world, SECOND_REFUSED)
}

/// The second begin once the kept fill's write completed, the fill still
/// unpublished and so as current as when it began.
fn second_fill_beside_written(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_second_fill(world, SECOND_WRITTEN_REFUSED)
}

/// A control: the fill publishes once its write completed and before the
/// second begin, which is judged as one beside a written fill.
fn second_fill_written_judged_late(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if publish_fill(world, now) == 0 {
        return 0;
    }
    judge_second_fill(world, SECOND_WRITTEN_REFUSED)
}

/// Begins a fill of key 1 once the first published: the publication ended
/// the key's attempt, so the grant succeeds.
fn later_fill_granted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    match world
        .storage()
        .begin_fill(&key(1), CacheVersion(0), 2, &mut budget())
    {
        Ok(attempt) => {
            attempt.abort();
            mark(world, LATER_GRANTED)
        }
        Err(_) => unformed(world, LATER_GRANTED),
    }
}

/// The later begin with its fault removed: the fill publishes once its
/// write completed and, in the same step, a fill of the key is begun and
/// judged as one after the publication.
fn later_fill_at_publication(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if publish_fill(world, now) == 0 {
        return 0;
    }
    later_fill_granted(world, now)
}

const K3_IN_PROGRESS: [Step; 6] = [
    step("fill-replacement", always, fill_b),
    step("second-fill", always, second_fill_refused),
    step("publish-replacement", fill_written, publish_fill),
    step("qualified-get", active_put, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

const K3_AFTER_PUBLICATION: [Step; 6] = [
    step("fill-replacement", always, fill_b),
    step("publish-replacement", fill_written, publish_fill),
    step("later-fill", always, later_fill_granted),
    step("qualified-get", active_put, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

const K3_JUDGED_LATE: [Step; 6] = replaced(
    K3_AFTER_PUBLICATION,
    "later-fill",
    step("second-fill-judged-late", always, second_fill_refused),
);

const K3_BESIDE_WRITTEN: [Step; 7] = [
    step("fill-replacement", always, fill_b),
    step("second-fill", always, second_fill_refused),
    step(
        "second-fill-beside-written-fill",
        fill_written,
        second_fill_beside_written,
    ),
    step("publish-replacement", fill_written, publish_fill),
    step("qualified-get", active_put, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

const K3_WRITTEN_JUDGED_LATE: [Step; 7] = replaced(
    K3_BESIDE_WRITTEN,
    "second-fill-beside-written-fill",
    step(
        "second-fill-written-judged-late",
        fill_written,
        second_fill_written_judged_late,
    ),
);

const K3_AT_PUBLICATION: [Step; 7] = replaced(
    replaced(
        K3_BESIDE_WRITTEN,
        "second-fill-beside-written-fill",
        step(
            "later-fill-at-publication",
            fill_written,
            later_fill_at_publication,
        ),
    ),
    "publish-replacement",
    step("publish-skipped", always, removed_step),
);

/// What a reservation for a second key answered.
enum Claim {
    /// The storage refused it for space: no slot, no unit beyond the clean
    /// reserve, no free run, or the retired-unit limit.
    NoSpace,
    Granted,
    /// The grant found no record: the table is full, or an earlier try's
    /// departed record is still the key's. Either waits for the owner's fill
    /// service.
    NoRecord,
    /// The grant or the reservation refused for another cause.
    Other,
}

/// Begins and reserves a fill of key 2 on the owner's storage and ends it at
/// once. The owner is made due, since its maintenance frees the ended
/// attempt's record.
fn reserve_other(world: &mut Mixed<'_, '_, '_>, now: u64) -> Claim {
    let storage = world.storage();
    let len = version_c().len();
    let mut work = budget();
    world.owner_due = now;
    let attempt = match storage.begin_fill(&key(2), CacheVersion(0), 2, &mut work) {
        Ok(attempt) => attempt,
        Err(BeginError::FillSlotsFull | BeginError::InProgress) => return Claim::NoRecord,
        Err(_) => return Claim::Other,
    };
    let Decision::Admit(admitted) = storage.decide_admission(Some(0), Some(len)) else {
        return Claim::Other;
    };
    match attempt.reserve_storage(admitted, Some(0), Some(len), 2, &mut work) {
        Ok(fill) => {
            fill.abort();
            Claim::Granted
        }
        Err(
            FillReserveError::ObjectSlotsFull
            | FillReserveError::CleanReserve
            | FillReserveError::PayloadFull
            | FillReserveError::RetiredPressure,
        ) => Claim::NoSpace,
        // A storage-level fill is not asked for the suffix log, so neither
        // history cause reaches this claim.
        Err(FillReserveError::HistoryUnready | FillReserveError::HistoryFull) => Claim::Other,
        Err(_) => Claim::Other,
    }
}

/// Judges `claim` as the answer to a reservation made while a publisher's
/// lease holds one of the storage's two slots and a current fill the other:
/// a space refusal marks the check, and a grant took a slot a right still
/// names. A grant that found no record repeats the step, and any other
/// answer leaves the premise unformed.
fn judge_beside_held(world: &mut Mixed<'_, '_, '_>, claim: Claim) -> u64 {
    match claim {
        Claim::NoSpace => mark(world, SPACE_REFUSED),
        Claim::Granted => fail(
            world,
            Obligation::Custody,
            rule!("a resource was reused while a custodian held an earlier incarnation"),
        ),
        Claim::NoRecord => STAY,
        Claim::Other => unformed(world, SPACE_REFUSED),
    }
}

/// Reserves for the second key while the lease and a current fill hold both
/// slots, and judges the answer.
fn reserve_beside_held(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let claim = reserve_other(world, now);
    judge_beside_held(world, claim)
}

/// Reserves while the lease holds one slot and no fill is current. A
/// refusal for space or for a record repeats the step, and the reservation
/// is granted once the owner's maintenance returned the other slot and freed
/// the earlier tries' records.
fn reserve_with_room(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match reserve_other(world, now) {
        Claim::Granted => mark(world, ROOM_GRANTED),
        Claim::NoSpace | Claim::NoRecord => {
            rest(world, now);
            STAY
        }
        Claim::Other => unformed(world, ROOM_GRANTED),
    }
}

/// Publishes the second replacement over the first, whose lease the
/// history's kept lease replaces.
const SECOND_PUBLISHED: [Step; 4] = [
    step("publish-second", fill_written, publish_fill),
    step("qualified-get", active_put, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_c),
    JUDGE,
];

/// The first replacement published under its publisher's lease, which holds
/// one of the storage's two slots.
const K4_LEASED: [Step; 2] = [
    step("fill-replacement", always, fill_b),
    step("publish-replacement", fill_written, publish_fill),
];

const K4_BESIDE: [Step; 10] = joined(
    joined::<2, 4, 6>(
        K4_LEASED,
        [
            step("fill-second", rested, fill_second),
            step("reserve-beside-held", always, reserve_beside_held),
            step("incumbent-get", active_put, fresh_get),
            step("incumbent-read", fresh_decided, fresh_exact_b),
        ],
    ),
    SECOND_PUBLISHED,
);

const K4_ROOM: [Step; 10] = joined(
    joined::<2, 4, 6>(
        K4_LEASED,
        [
            step("reserve-with-room", rested, reserve_with_room),
            step("fill-second", rested, fill_second),
            step("incumbent-get", active_put, fresh_get),
            step("incumbent-read", fresh_decided, fresh_exact_b),
        ],
    ),
    SECOND_PUBLISHED,
);

/// A control: the reservation made with a slot free is judged as one beside
/// two held slots. A refusal for space, while the other slot's return is
/// pending, repeats the step; every other answer goes to that judgment.
fn reserve_judged_with_room(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match reserve_other(world, now) {
        Claim::NoSpace => {
            rest(world, now);
            STAY
        }
        claim => judge_beside_held(world, claim),
    }
}

const K4_ROOM_JUDGED: [Step; 10] = replaced(
    K4_ROOM,
    "reserve-with-room",
    step("reserve-judged-with-room", rested, reserve_judged_with_room),
);

/// Registers the history's reader, which a closed storage refuses.
fn register_reader(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let storage = world.storage();
    match storage.register() {
        Ok(reader) => {
            world.reader = Some(reader);
            mark(world, READER_REGISTERED)
        }
        Err(_) => unformed(world, READER_REGISTERED),
    }
}

pub(super) fn close_storage(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.storage().close();
    world.owner_due = now;
    mark(world, STORAGE_CLOSED)
}

/// Publishes the kept fill, begins a fill of key 2 behind either answer to
/// the publication, and looks key 1 up. `Closed` three times marks the
/// check. An admitted fill behind a refused publication, and one behind an
/// admitted publication where the history marks the storage's close, is the
/// violation of the fill's rule. Every other answer to the fill behind an
/// admitted publication is the violation of the publication's rule, and an
/// admitted lookup is the violation of its own. Any other refusal behind no
/// admitted operation leaves the premise unformed.
fn closed_admits_nothing(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let published = match publication(world, now, live_deadline(now), FillPublishError::Closed) {
        Answer::Refused => false,
        Answer::Published => true,
        Answer::Other => return unformed(world, CLOSED_REFUSED),
    };
    let fill = world
        .storage()
        .begin_fill(&key(2), CacheVersion(0), 2, &mut budget())
        .map(|attempt| attempt.abort());
    let closed = world.history.marks.contains(&STORAGE_CLOSED);
    match fill {
        Ok(()) if !published || closed => {
            return fail(world, Obligation::History, rule!(ADMITTED_CLOSED));
        }
        _ if published => {
            return fail(
                world,
                Obligation::History,
                rule!("a publication after the cache closed"),
            );
        }
        Err(BeginError::Closed) => {}
        _ => return unformed(world, CLOSED_REFUSED),
    }
    judge_closed_lookup(world, CLOSED_REFUSED)
}

/// Looks key 1 up on the history's reader and judges the answer as one a
/// closed storage gives: `Closed` marks `refused`, a lease is the
/// violation, and any other answer leaves the premise behind `refused`
/// unformed.
fn judge_closed_lookup(world: &mut Mixed<'_, '_, '_>, refused: &'static str) -> u64 {
    match looked_up(world) {
        Some(Err(LookupError::Closed)) => mark(world, refused),
        Some(Ok(())) => fail(
            world,
            Obligation::History,
            rule!("a lookup answered after the cache closed"),
        ),
        _ => unformed(world, refused),
    }
}

/// The lookup alone, with no fill begun and no publication ahead of it.
fn lookup_after_close(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_closed_lookup(world, LOOKUP_REFUSED)
}

/// The same lookup with admission open: a lease marks the check, and any
/// other answer leaves the premise behind it unformed.
fn lookup_open(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    match looked_up(world) {
        Some(Ok(())) => mark(world, LOOKUP_LEASED),
        _ => unformed(world, LOOKUP_LEASED),
    }
}

/// A lookup of key 1 on the history's reader, its lease released at once.
fn looked_up(world: &mut Mixed<'_, '_, '_>) -> Option<Result<(), LookupError>> {
    let reader = world.reader.as_mut()?;
    Some(reader.lookup(&key(1), 2, &mut budget()).map(drop))
}

/// The open storage's answers to the same three operations: the kept fill
/// publishes, a fill of key 2 is granted and a lookup of key 1 is leased.
fn open_admits(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if !matches!(
        publication(world, now, live_deadline(now), FillPublishError::Closed),
        Answer::Published
    ) {
        return unformed(world, OPEN_ADMITTED);
    }
    match world
        .storage()
        .begin_fill(&key(2), CacheVersion(0), 2, &mut budget())
    {
        Ok(attempt) => attempt.abort(),
        Err(_) => return unformed(world, OPEN_ADMITTED),
    }
    match looked_up(world) {
        Some(Ok(())) => mark(world, OPEN_ADMITTED),
        _ => unformed(world, OPEN_ADMITTED),
    }
}

/// Releases the history's reader and runs one close-service call. The step
/// repeats until a complete call finds no slot held and no fill record
/// live: every slot returned and every fill record freed.
pub(super) fn drain_closed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.reader = None;
    world.owner_due = now;
    let drained = world
        .storage()
        .close_service(&mut budget())
        .is_ok_and(|report| {
            report.complete && report.blockers.held_slots == 0 && report.blockers.live_fills == 0
        });
    if !drained {
        return STAY;
    }
    mark(world, CLOSED_DRAINED)
}

const K5_CLOSED: [Step; 6] = [
    step("register-reader", always, register_reader),
    step("fill-replacement", always, fill_b),
    step("close-storage", fill_written, close_storage),
    step("closed-admits-nothing", always, closed_admits_nothing),
    step("drain-closed", always, drain_closed),
    JUDGE,
];

const K5_OPEN_JUDGED: [Step; 6] = replaced(
    K5_CLOSED,
    "close-storage",
    step("close-skipped", fill_written, removed_step),
);

/// The owner closes at the `close-storage` step.
const K5_OPEN_FILL_JUDGED: [Step; 6] = replaced(
    K5_CLOSED,
    "close-storage",
    step("close", fill_written, close_admission),
);

const K5_OPEN: [Step; 6] = replaced(
    replaced(
        K5_OPEN_JUDGED,
        "closed-admits-nothing",
        step("open-admits", always, open_admits),
    ),
    "drain-closed",
    step("drain-skipped", always, removed_step),
);

const K5_LOOKUP_CLOSED: [Step; 5] = [
    step("register-reader", always, register_reader),
    step("close-storage", always, close_storage),
    step("lookup-after-close", always, lookup_after_close),
    step("drain-closed", always, drain_closed),
    JUDGE,
];

const K5_LOOKUP_JUDGED_OPEN: [Step; 5] = replaced(
    K5_LOOKUP_CLOSED,
    "close-storage",
    step("close-skipped", always, removed_step),
);

const K5_LOOKUP_OPEN: [Step; 5] = replaced(
    replaced(
        K5_LOOKUP_JUDGED_OPEN,
        "lookup-after-close",
        step("lookup-open", always, lookup_open),
    ),
    "drain-closed",
    step("drain-skipped", always, removed_step),
);

/// The bytes of the replacement's first half.
fn half() -> usize {
    VERSION_B_LEN / 2
}

/// Offers `input` to the history's fill through the owner and returns the
/// receive's answer with the bytes the fill's received count moved by.
fn offer(
    world: &mut Mixed<'_, '_, '_>,
    input: &[u8],
) -> Option<(Result<usize, ReceiveError>, u64)> {
    let mut kept = world.history.fill.take()?;
    let before = kept.received();
    let io = &mut crate::storage::WorkBudget::with_io(0, usize::MAX, usize::MAX);
    let answer = world.scene.owner.receive_fill(&mut kept, input, io);
    let moved = kept.received() - before;
    world.history.fill = Some(kept);
    Some((answer, moved))
}

/// Whether a later turn of the world ends the cause of a refused receive:
/// `PoolExhausted` and `TableFull` name a write buffer, or a place in the
/// command table or the device queue, that a turn frees. The receive steps
/// repeat on these two and end the run on any other refusal.
fn lifts(refusal: &ReceiveError) -> bool {
    matches!(
        refusal,
        ReceiveError::PoolExhausted | ReceiveError::TableFull
    )
}

/// Begins the fill of key 1 with the replacement's length and receives the
/// first half of its payload. The step repeats while the reservation is
/// refused or a receive is refused for a buffer or a busy table, and marks
/// once exactly half is received. Any other answer of a receive ends the
/// run unsuccessful.
fn receive_first_half(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let object = version_b();
    if world.history.fill.is_none() {
        let Some(begun) = fill(world.storage(), &key(1), object.len()) else {
            return STAY;
        };
        world
            .registry
            .borrow_mut()
            .register(key(1), LABEL_B, 0, object.clone());
        world.history.fill = Some(begun);
    }
    loop {
        let received = world
            .history
            .fill
            .as_ref()
            .map_or(0, |kept| kept.received()) as usize;
        if received == half() {
            return mark(world, HALF_RECEIVED);
        }
        match offer(world, &object[received..half()]) {
            Some((Ok(count), _)) if count > 0 => {}
            Some((Err(refusal), _)) if lifts(&refusal) => return STAY,
            _ => return unformed(world, HALF_RECEIVED),
        }
    }
}

/// Offers the second half to the fill of the closed storage and judges the
/// answer: an `Ok` of any count, or a byte taken under a refusal, is the
/// violation; `Closed` with no byte taken is the refusal the history
/// requires; when `moved == 0`, any other error leaves the cause of the
/// refusal unconfirmed.
fn receive_after_close(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let object = version_b();
    match offer(world, &object[half()..]) {
        Some((answer, moved)) if admitted(&answer, moved) => fail(
            world,
            Obligation::History,
            rule!("a receive after the cache closed"),
        ),
        Some((Err(ReceiveError::Closed), _)) => mark(world, RECEIVE_REFUSED),
        _ => unformed(world, RECEIVE_REFUSED),
    }
}

/// A receive the storage refuses returns an error and copies no byte, so
/// an `Ok` of any count shows an admitted receive. `moved` is the change of
/// the fill's received count across the receive, so a byte taken under a
/// refusal shows one too.
fn admitted(answer: &Result<usize, ReceiveError>, moved: u64) -> bool {
    answer.is_ok() || moved > 0
}

/// Aborts the refused fill and drains the closed storage as
/// [`drain_closed`] does.
fn abort_and_drain(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if let Some(kept) = world.history.fill.take() {
        kept.abort();
    }
    drain_closed(world, now)
}

/// Offers the rest of the payload to the fill of the open storage, and
/// marks once the fill has submitted every unit. A receive that takes the
/// last byte returns `Ok` and leaves a segment staged when a submit it made
/// was refused, so the step then offers an empty input, which retries the
/// submit, and reads the fill's progress on its next run. The step repeats
/// while a receive is refused for a buffer or a busy table. Any other
/// answer ends the run unsuccessful.
fn receive_rest(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let object = version_b();
    loop {
        let Some(received) = world
            .history
            .fill
            .as_ref()
            .map(|kept| kept.received() as usize)
        else {
            return unformed(world, REST_RECEIVED);
        };
        if received < object.len() {
            match offer(world, &object[received..]) {
                Some((Ok(count), _)) if count > 0 => continue,
                Some((Err(refusal), _)) if lifts(&refusal) => return STAY,
                _ => return unformed(world, REST_RECEIVED),
            }
        }
        if progress(world).is_some_and(|fill| fill.submitted_units == fill.len_units) {
            return mark(world, REST_RECEIVED);
        }
        return match offer(world, &[]) {
            Some((Ok(_), _)) => STAY,
            Some((Err(refusal), _)) if lifts(&refusal) => STAY,
            _ => unformed(world, REST_RECEIVED),
        };
    }
}

const K5_CLOSED_RECEIVE: [Step; 5] = [
    step("fill-first-half", always, receive_first_half),
    step("close-storage", always, close_storage),
    step("receive-after-close", always, receive_after_close),
    step("abort-and-drain", always, abort_and_drain),
    JUDGE,
];

const K5_OPEN_RECEIVE_JUDGED: [Step; 5] = replaced(
    K5_CLOSED_RECEIVE,
    "close-storage",
    step("close-skipped", always, removed_step),
);

const K5_OPEN_RECEIVE: [Step; 6] = [
    step("fill-first-half", always, receive_first_half),
    step("receive-rest", always, receive_rest),
    step("publish-replacement", fill_written, publish_fill),
    step("qualified-get", active_put, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

const CLOSED_RECEIVE_WITNESSES: &[&str] = &[
    HALF_RECEIVED,
    STORAGE_CLOSED,
    RECEIVE_REFUSED,
    CLOSED_DRAINED,
];

const OPEN_RECEIVE_WITNESSES: &[&str] = &[
    HALF_RECEIVED,
    REST_RECEIVED,
    "replacement published",
    "qualified exact read",
];

const CLOSED_WITNESSES: &[&str] = &[
    READER_REGISTERED,
    "replacement filled",
    STORAGE_CLOSED,
    CLOSED_REFUSED,
    CLOSED_DRAINED,
];
const LOOKUP_CLOSED_WITNESSES: &[&str] = &[
    READER_REGISTERED,
    STORAGE_CLOSED,
    LOOKUP_REFUSED,
    CLOSED_DRAINED,
];
const LOOKUP_OPEN_WITNESSES: &[&str] = &[READER_REGISTERED, LOOKUP_LEASED];

/// The rule for an owner that, once closed, acknowledged an invalidation
/// or removed a mapping while refusing one.
const INVALIDATED_CLOSED: &str = "an invalidation after the cache closed";

/// The most shards the count of visible keys visits; the fixture's index
/// holds far fewer.
const SHARDS: usize = 1 << 10;

/// Keys the owner's storage maps now, over every enabled shard, or `None`
/// when no shard reports.
fn visible(world: &Mixed<'_, '_, '_>) -> Option<usize> {
    counted(world, |report| report.visible)
}

/// Additional-key claims the owner's storage holds now, one for each
/// reserved fill, over every enabled shard, or `None` when no shard
/// reports.
fn claims(world: &Mixed<'_, '_, '_>) -> Option<usize> {
    counted(world, |report| report.reserved)
}

/// The sum of `count` over the report of every enabled shard.
fn counted(world: &Mixed<'_, '_, '_>, count: fn(ShardReport) -> usize) -> Option<usize> {
    let storage = world.storage();
    let mut reports = (0..SHARDS).filter_map(|shard| storage.shard_report(ShardIndex(shard)));
    let first = count(reports.next()?);
    Some(reports.fold(first, |sum, report| sum + count(report)))
}

/// The premise both K7 histories start from: the storage maps at least the
/// resident key.
fn key_resident(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if !visible(world).is_some_and(|keys| keys > 0) {
        return unformed(world, KEY_RESIDENT);
    }
    mark(world, KEY_RESIDENT)
}

/// The owner closes. `Owner::close` sets its admission closed whatever its
/// volume's quiesce reports.
fn close_admission(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let _ = world.scene.owner.close(now);
    world.closed = true;
    if world.scene.owner.quiesce().is_none() {
        return unformed(world, OWNER_CLOSED);
    }
    mark(world, OWNER_CLOSED)
}

/// The closed owner is asked to invalidate key 1: it must refuse `Closed`
/// and leave every mapping. Any other refusal, or a count that cannot be
/// read, leaves the premise unformed.
fn invalidate_closed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let before = visible(world);
    let asked = world.scene.owner.invalidate(&key(1), 3, &mut budget());
    let after = visible(world);
    world.owner_due = now;
    match asked {
        Ok(_) => fail(world, Obligation::History, rule!(INVALIDATED_CLOSED)),
        Err(InvalidateError::Closed) => {
            if before.is_none() || after.is_none() {
                return unformed(world, MAPPING_STAYS);
            }
            if before != after {
                return fail(world, Obligation::History, rule!(INVALIDATED_CLOSED));
            }
            mark(world, INVALIDATE_REFUSED);
            mark(world, MAPPING_STAYS)
        }
        Err(_) => unformed(world, INVALIDATE_REFUSED),
    }
}

/// The sibling: the open owner is asked to invalidate key 1 and must
/// acknowledge it with the mapping gone.
fn invalidate_open(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let before = visible(world);
    let asked = world.scene.owner.invalidate(&key(1), 3, &mut budget());
    let after = visible(world);
    world.owner_due = now;
    if !asked.is_ok_and(|done| done.removed.is_some()) {
        return unformed(world, INVALIDATE_ACKNOWLEDGED);
    }
    mark(world, INVALIDATE_ACKNOWLEDGED);
    let removed = before
        .zip(after)
        .is_some_and(|(before, after)| after + 1 == before);
    if !removed {
        return unformed(world, MAPPING_REMOVED);
    }
    mark(world, MAPPING_REMOVED)
}

const K7_AFTER_CLOSE: [Step; 4] = [
    step("resident", always, key_resident),
    step("close", always, close_admission),
    step("invalidate", always, invalidate_closed),
    JUDGE,
];

const K7_BEFORE_CLOSE: [Step; 4] = [
    step("resident", always, key_resident),
    step("invalidate", always, invalidate_open),
    step("close", always, close_admission),
    JUDGE,
];

/// A control: the close is skipped, so the open owner acknowledges the
/// invalidation and the closed owner's check fails that acknowledgment
/// through its rule.
const K7_JUDGED_OPEN: [Step; 4] = replaced(
    K7_AFTER_CLOSE,
    "close",
    step("close-skipped", always, removed_step),
);

const AFTER_CLOSE_WITNESSES: &[&str] = &[
    KEY_RESIDENT,
    OWNER_CLOSED,
    INVALIDATE_REFUSED,
    MAPPING_STAYS,
];

const BEFORE_CLOSE_WITNESSES: &[&str] = &[
    KEY_RESIDENT,
    INVALIDATE_ACKNOWLEDGED,
    MAPPING_REMOVED,
    OWNER_CLOSED,
];

/// The rights per object the scripted owner's storage is built with.
const RIGHTS: usize = 8;

/// Leases key 1 on the history's reader until the history holds `count`
/// leases; a refused lookup leaves the premise unformed.
fn lease_rights(world: &mut Mixed<'_, '_, '_>, count: usize) -> bool {
    while world.held.len() < count {
        let Some(reader) = world.reader.as_mut() else {
            return false;
        };
        match reader.lookup(&key(1), 2, &mut budget()) {
            Ok(lease) => world.held.push((0, super::super::Held::Extent(lease))),
            Err(_) => return false,
        }
    }
    true
}

fn lease_every_right(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if !lease_rights(world, RIGHTS) {
        return unformed(world, RIGHTS_LEASED);
    }
    mark(world, RIGHTS_LEASED)
}

fn lease_all_but_one(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if !lease_rights(world, RIGHTS - 1) {
        return unformed(world, RIGHTS_LEASED);
    }
    mark(world, RIGHTS_LEASED)
}

/// Judges a lookup of the resident whose every right is leased:
/// `RetainLimit` marks the refusal, a lease is the violation, and any other
/// answer leaves the premise unformed.
fn lookup_at_limit(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    match looked_up(world) {
        Some(Err(LookupError::RetainLimit)) => mark(world, LIMIT_REFUSED),
        Some(Ok(())) => fail(
            world,
            Obligation::History,
            rule!("a lookup leased an object past its right limit"),
        ),
        _ => unformed(world, LIMIT_REFUSED),
    }
}

/// A lookup with one right free, which is leased.
fn lookup_below_limit(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    match looked_up(world) {
        Some(Ok(())) => mark(world, BELOW_LEASED),
        _ => unformed(world, BELOW_LEASED),
    }
}

fn release_rights(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.held.clear();
    world.owner_due = now;
    1
}

const K6_AT_LIMIT: [Step; 7] = [
    step("register-reader", always, register_reader),
    step("lease-every-right", always, lease_every_right),
    step("lookup-at-limit", always, lookup_at_limit),
    step("release-rights", always, release_rights),
    step("resident-get", active_put, fresh_get),
    step("resident-read", fresh_decided, incumbent_kept),
    JUDGE,
];

const K6_JUDGED_BELOW: [Step; 7] = replaced(
    K6_AT_LIMIT,
    "lease-every-right",
    step("lease-all-but-one", always, lease_all_but_one),
);

const K6_BELOW: [Step; 7] = replaced(
    K6_JUDGED_BELOW,
    "lookup-at-limit",
    step("lookup-below-limit", always, lookup_below_limit),
);

/// Eviction steps a search history runs before the removal counts as
/// unformed. The published version is the storage's one unleased object, so
/// the policy reaches it within a few steps.
const EVICTION_STEPS: usize = 64;

/// The followers a fill record takes, and the lookup's retries and the
/// join's gate tries.
const FOLLOWERS: u64 = 4;
const RETRIES: usize = 4;
const TRIES: usize = 4;

/// What the search of key 1 ended in.
enum Found {
    /// A lease on this version, from the lookup's hit or a joined
    /// follower's acquisition.
    Leased(AllocationId),
    /// A proved miss with no joinable fill, or a joined follower whose
    /// acquisition reported the version missing.
    Nothing,
    /// The lookup, the join, the follower's acquisition or the reader's
    /// registration refused: no answer.
    Refused,
}

/// What a joined follower's refused acquisition answers. `Missing` reports
/// the version gone; every other refusal leaves the version's presence
/// undetermined, so the search has no answer.
fn unleased(refusal: JoinedReadError) -> Found {
    match refusal {
        JoinedReadError::Missing => Found::Nothing,
        JoinedReadError::Expired
        | JoinedReadError::ClockUnavailable
        | JoinedReadError::LeaseLimit
        | JoinedReadError::RetainLimit
        | JoinedReadError::Contended
        | JoinedReadError::BudgetExhausted
        | JoinedReadError::Failed(_)
        | JoinedReadError::Pending
        | JoinedReadError::Corrupt
        | JoinedReadError::Closed => Found::Refused,
    }
}

/// Searches key 1 on the world's reader of the owner's storage, registered
/// on first use. Every lease and follower the search took is returned
/// before the answer.
fn search(world: &mut Mixed<'_, '_, '_>) -> Found {
    let mut reader = match world.reader.take() {
        Some(reader) => reader,
        None => match world.storage().register() {
            Ok(reader) => reader,
            Err(_) => return Found::Refused,
        },
    };
    let sought = reader.lookup_or_join(&key(1), FOLLOWERS, RETRIES, TRIES, &mut budget());
    let found = match sought {
        Ok(Sought::Hit(lease)) => Found::Leased(lease.id()),
        Ok(Sought::Joined(follower)) => match follower.acquire(TRIES, &mut budget()) {
            Ok(lease) => Found::Leased(lease.id()),
            Err((follower, refusal)) => {
                follower.detach();
                unleased(refusal)
            }
        },
        Err(SoughtError::Missing) => Found::Nothing,
        Err(_) => Found::Refused,
    };
    world.reader = Some(reader);
    found
}

/// Publishes the kept fill and drops its publisher's lease: the published
/// version, or `None` when the publication was refused, which
/// `publish_fill` records.
fn publish_unleased(world: &mut Mixed<'_, '_, '_>, now: u64) -> Option<AllocationId> {
    publish_fill(world, now);
    world.history.lease.take().map(|lease| lease.id())
}

/// Runs eviction steps until a commit reports `version` evicted, within
/// `EVICTION_STEPS`.
fn evict(world: &Mixed<'_, '_, '_>, version: AllocationId) -> bool {
    (0..EVICTION_STEPS).any(|_| {
        matches!(
            world.evict_commit(),
            Some(Commit::Evicted { victim, .. }) if victim == version
        )
    })
}

/// Publication, the lease's drop, the eviction of the published version
/// and the judged search, with no owner poll between them. A lease is the
/// violation.
fn search_after_eviction(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let Some(version) = publish_unleased(world, now) else {
        return 0;
    };
    if !evict(world, version) {
        return unformed(world, VERSION_REMOVED);
    }
    mark(world, VERSION_REMOVED);
    judge_search(world)
}

/// The judge treats the search for key 1 as occurring after eviction of the
/// published version: a lease is the violation.
fn judge_search(world: &mut Mixed<'_, '_, '_>) -> u64 {
    match search(world) {
        Found::Leased(_) => fail(world, Obligation::History, rule!(REMOVED_HIT)),
        Found::Nothing => mark(world, NOTHING_LEASED),
        Found::Refused => unformed(world, SEARCHED),
    }
}

/// The control skips eviction so the search leases the published version.
/// The eviction check rejects that lease.
fn search_judged_evicted(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if publish_unleased(world, now).is_none() {
        return 0;
    }
    judge_search(world)
}

/// Publication, the lease's drop and the search, with no eviction. The
/// search leases the published version; any other answer leaves the witness
/// unmarked.
fn search_after_publication(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let Some(version) = publish_unleased(world, now) else {
        return 0;
    };
    match search(world) {
        Found::Leased(leased) if leased == version => mark(world, REPLACEMENT_LEASED),
        _ => unformed(world, REPLACEMENT_LEASED),
    }
}

/// After eviction, a GET of key 1 must end `Missing`.
fn key_missed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    get_missed(world, rule!(REMOVED_HIT), "fresh GET missed")
}

/// Judges the fresh GET of a key with no version to serve.
fn get_missed(world: &mut Mixed<'_, '_, '_>, rule: RuleText, ended: &'static str) -> u64 {
    let (outcome, bytes) = fresh_result(world);
    missed(world, outcome, &bytes, rule, ended)
}

/// Judges `outcome` and `bytes` as the ending of a GET of a key with no
/// version to serve: a complete read or any delivered byte fails through
/// `rule`, and an ending other than `Missing` leaves the premise `ended`
/// unformed.
fn missed(
    world: &mut Mixed<'_, '_, '_>,
    outcome: Option<Outcome>,
    bytes: &[u8],
    rule: RuleText,
    ended: &'static str,
) -> u64 {
    if outcome == Some(Outcome::Complete) || !bytes.is_empty() {
        return fail(world, Obligation::History, rule);
    }
    if outcome != Some(Outcome::Missing) {
        return unformed(world, ended);
    }
    mark(world, "fresh GET missed")
}

const K8_EVICTED: [Step; 5] = [
    step("fill-replacement", always, fill_b),
    step("publish-evict-search", fill_written, search_after_eviction),
    step("key-get", active_put, fresh_get),
    step("key-read", fresh_decided, key_missed),
    JUDGE,
];

const K8_CANCELLED: [Step; 5] = replaced(
    K8_EVICTED,
    "key-get",
    step("key-get-cancelled", active_put, fresh_get_cancelled),
);

const K8_JUDGED_EVICTED: [Step; 5] = replaced(
    K8_EVICTED,
    "publish-evict-search",
    step("publish-search-judged", fill_written, search_judged_evicted),
);

const K8_KEPT: [Step; 5] = [
    step("fill-replacement", always, fill_b),
    step("publish-search", fill_written, search_after_publication),
    step("key-get", active_put, fresh_get),
    step("key-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

const K8_KEPT_JUDGED_MISSED: [Step; 5] = replaced(
    K8_KEPT,
    "key-read",
    step("key-read-judged-missed", fresh_decided, key_missed),
);

/// The rule for a fill a closed cache admitted.
const ADMITTED_CLOSED: &str = "a fill admitted after the cache closed";

/// How the owner's storage answered a fill of key 2 of two extents.
enum Promised<'s> {
    Placing(PlacingFill<'s, TestPlatform>),
    /// The begin, the decision or the promise refused the fill `Closed`.
    Closed,
    /// Another refusal, or a decision that admits another extent count.
    Unformed,
}

/// Begins a fill of key 2 and promises its object of [`SEQUENCED_METADATA`]
/// metadata bytes and one body byte, which the sequence storage admits as
/// two extents. A `Closed` answer from the begin, the decision or the
/// promise is the closed cache's refusal, whichever cutoff gave it. The
/// decision is made for a body of `decided` bytes: the promise refuses a
/// decision made for another body than its own `Superseded` before it
/// reads a cutoff.
fn promise<'s>(world: &Mixed<'_, 's, '_>, decided: usize) -> Promised<'s> {
    let storage = world.storage();
    let (metadata, body) = (Some(SEQUENCED_METADATA), Some(1));
    let attempt = match storage.begin_fill(&key(2), CacheVersion(0), 2, &mut budget()) {
        Ok(attempt) => attempt,
        Err(BeginError::Closed) => return Promised::Closed,
        Err(_) => return Promised::Unformed,
    };
    let admitted = match storage.decide_admission(metadata, Some(decided)) {
        Decision::Admit(admitted) if admitted.extents() == 2 => admitted,
        Decision::Closed => return Promised::Closed,
        _ => return Promised::Unformed,
    };
    match attempt.promise_storage(admitted, metadata, body, &mut budget()) {
        Ok(placing) => Promised::Placing(placing),
        Err(FillReserveError::Closed) => Promised::Closed,
        // A storage-level fill is not asked for the suffix log, so neither
        // history cause reaches this promise.
        Err(FillReserveError::HistoryUnready | FillReserveError::HistoryFull) => Promised::Unformed,
        Err(_) => Promised::Unformed,
    }
}

/// Promises the two-extent fill and keeps its placement, with no extent
/// placed.
fn promise_placement(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    match promise(world, 1) {
        Promised::Placing(placing) if placing.placed() == 0 => {
            world.history.placing = Some(placing);
            mark(world, PLACEMENT_PROMISED)
        }
        Promised::Placing(placing) => {
            placing.abort();
            unformed(world, PLACEMENT_PROMISED)
        }
        _ => unformed(world, PLACEMENT_PROMISED),
    }
}

/// Places every extent of the kept placement and takes its shard hold:
/// the granted fill, or the refusal of the placement or of the hold. The
/// answer is `None` while a placement places part of the object or finds
/// the pool gate busy, and the placement is then kept for the step's next
/// turn.
fn placed<'s, 'm>(
    world: &mut Mixed<'_, 's, 'm>,
) -> Option<Result<WritableFill<'s, 'm, TestPlatform>, FillReserveError>> {
    let mut placing = world.history.placing.take()?;
    match placing.place(&mut budget()) {
        Ok(true) => Some(placing.reserve_storage(2, &mut budget())),
        Ok(false) | Err(FillReserveError::Contended) => {
            world.history.placing = Some(placing);
            None
        }
        Err(refusal) => {
            placing.abort();
            Some(Err(refusal))
        }
    }
}

/// Judges `answer`, a closed owner's to the kept placement and its shard
/// hold, against the additional-key claims `before` them: `Closed` with
/// the claims as they stood marks the check, a granted fill or a `Closed`
/// that kept a claim is the violation its rule names, and any other
/// refusal, or a count no shard reports, leaves the premise unformed.
fn closed_placement_judged(
    world: &mut Mixed<'_, '_, '_>,
    before: Option<usize>,
    answer: Result<(), FillReserveError>,
) -> u64 {
    match answer {
        Ok(()) => fail(world, Obligation::History, rule!(ADMITTED_CLOSED)),
        Err(FillReserveError::Closed) => match (before, claims(world)) {
            (Some(before), Some(after)) if before == after => mark(world, PLACEMENT_REFUSED),
            (Some(_), Some(_)) => fail(world, Obligation::History, rule!(ADMITTED_CLOSED)),
            _ => unformed(world, PLACEMENT_REFUSED),
        },
        // A storage-level fill is not asked for the suffix log, so neither
        // history cause reaches this placement.
        Err(FillReserveError::HistoryUnready | FillReserveError::HistoryFull) => {
            unformed(world, PLACEMENT_REFUSED)
        }
        Err(_) => unformed(world, PLACEMENT_REFUSED),
    }
}

/// Places the kept placement, takes its shard hold and judges the answer
/// as a closed owner's. The step repeats while [`placed`] answers `None`.
fn place_after_close(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if world.history.placing.is_none() {
        return unformed(world, PLACEMENT_PROMISED);
    }
    world.owner_due = now;
    let before = claims(world);
    match placed(world) {
        Some(answer) => closed_placement_judged(world, before, answer.map(WritableFill::abort)),
        None => STAY,
    }
}

/// A control's step: the open owner grants the kept placement, the history
/// keeps the fill with its claim, and the step judges the grant as a
/// closed owner's `Closed`.
fn grant_judged_refused(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if world.history.placing.is_none() {
        return unformed(world, PLACEMENT_PROMISED);
    }
    world.owner_due = now;
    let before = claims(world);
    match placed(world) {
        Some(Ok(fill)) => {
            world.history.fill = Some(fill);
            closed_placement_judged(world, before, Err(FillReserveError::Closed))
        }
        Some(Err(_)) => unformed(world, PLACEMENT_REFUSED),
        None => STAY,
    }
}

/// A falsifier's step: the open owner invalidates key 2, which revokes the
/// kept placement's attempt, so its shard hold is refused `Superseded`.
fn revoke_placement(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let revoked = world
        .scene
        .owner
        .invalidate(&key(2), 3, &mut budget())
        .is_ok_and(|done| done.revoked.is_some());
    world.owner_due = now;
    if !revoked {
        return unformed(world, PLACEMENT_REVOKED);
    }
    mark(world, PLACEMENT_REVOKED)
}

/// Promises the two-extent fill once the owner has closed, and judges the
/// answer as a closed owner's: `Closed` marks the check, a granted promise
/// is the violation its rule names, and any other answer leaves the
/// premise unformed.
fn promise_after_close(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.owner_due = now;
    let answer = promise(world, 1);
    closed_promise_judged(world, answer)
}

/// A falsifier's step: the open owner refuses a promise under a decision
/// made for another body `Superseded`, and the step judges that refusal as
/// a closed owner's answer, which leaves the check's premise unformed.
fn stale_promise_judged(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.owner_due = now;
    let answer = promise(world, 2);
    closed_promise_judged(world, answer)
}

/// The judgment of [`promise_after_close`], which the control
/// `k9-promise-judged-kept` also reaches.
fn closed_promise_judged(world: &mut Mixed<'_, '_, '_>, answer: Promised<'_>) -> u64 {
    match answer {
        Promised::Closed => mark(world, PROMISE_REFUSED),
        Promised::Placing(placing) => {
            placing.abort();
            fail(world, Obligation::History, rule!(ADMITTED_CLOSED))
        }
        Promised::Unformed => unformed(world, PROMISE_REFUSED),
    }
}

/// Judges the placement the open owner promised before the close as the
/// closed owner's answer to a promise.
fn kept_promise_judged(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.owner_due = now;
    let Some(placing) = world.history.placing.take() else {
        return unformed(world, PLACEMENT_PROMISED);
    };
    closed_promise_judged(world, Promised::Placing(placing))
}

const K9_ACROSS: [Step; 4] = [
    step("promise-placement", always, promise_placement),
    step("close", always, close_admission),
    step("place-after-close", always, place_after_close),
    JUDGE,
];

/// The sibling: the storage's own close, whose cutoff the shard hold reads,
/// takes the owner's close's step.
const K9_ACROSS_STORAGE: [Step; 4] = replaced(
    K9_ACROSS,
    "close",
    step("close-storage", always, close_storage),
);

/// A control: the close is skipped, so the open owner grants the placed
/// fill and the closed owner's check fails that grant through its rule.
const K9_JUDGED_OPEN: [Step; 4] = replaced(
    K9_ACROSS,
    "close",
    step("close-skipped", always, removed_step),
);

/// A control: the open owner grants the placed fill, which keeps its
/// claim, and the check judges a `Closed` beside that claim through its
/// rule.
const K9_GRANT_JUDGED_REFUSED: [Step; 4] = replaced(
    K9_JUDGED_OPEN,
    "place-after-close",
    step("grant-judged-refused", always, grant_judged_refused),
);

/// A falsifier: an invalidation takes the close's step, so the hold is
/// refused `Superseded` and the check's premise stays unformed.
const K9_REVOKED: [Step; 4] = replaced(
    K9_ACROSS,
    "close",
    step("revoke-placement", always, revoke_placement),
);

const K9_BEFORE: [Step; 3] = [
    step("close", always, close_admission),
    step("promise-after-close", always, promise_after_close),
    JUDGE,
];

/// A falsifier: the promise is refused `Superseded`, so the check's
/// premise stays unformed.
const K9_STALE_PROMISE: [Step; 2] = [
    step("stale-promise-judged", always, stale_promise_judged),
    JUDGE,
];

/// A control: the placement the open owner promised before the close is
/// judged as the answer to a promise after it, and the check fails it
/// through its rule.
const K9_PROMISE_JUDGED_KEPT: [Step; 4] = [
    step("promise-placement", always, promise_placement),
    step("close", always, close_admission),
    step("kept-promise-judged", always, kept_promise_judged),
    JUDGE,
];

/// The owner never closed: it reports no quiesce progress.
const OWNER_OPEN: &str = "the owner stayed open";

/// The control's step in the place of the close: the owner is still open.
fn close_skipped(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if world.scene.owner.quiesce().is_some() {
        return unformed(world, OWNER_OPEN);
    }
    mark(world, OWNER_OPEN)
}

/// A control: the sibling's close is skipped, so the open owner keeps the
/// promise and the closed owner's check fails it through its rule.
const K9_PROMISE_JUDGED_OPEN: [Step; 3] = replaced(
    K9_BEFORE,
    "close",
    step("close-skipped", always, close_skipped),
);

const ACROSS_WITNESSES: &[&str] = &[PLACEMENT_PROMISED, OWNER_CLOSED, PLACEMENT_REFUSED];
const ACROSS_STORAGE_WITNESSES: &[&str] = &[PLACEMENT_PROMISED, STORAGE_CLOSED, PLACEMENT_REFUSED];
const BEFORE_PROMISE_WITNESSES: &[&str] = &[OWNER_CLOSED, PROMISE_REFUSED];
const KEPT_PROMISE_WITNESSES: &[&str] = &[PLACEMENT_PROMISED, OWNER_CLOSED, PROMISE_REFUSED];
const REVOKED_PLACEMENT_WITNESSES: &[&str] =
    &[PLACEMENT_PROMISED, PLACEMENT_REVOKED, PLACEMENT_REFUSED];

const AT_LIMIT_WITNESSES: &[&str] = &[
    READER_REGISTERED,
    RIGHTS_LEASED,
    LIMIT_REFUSED,
    "the incumbent stayed exact",
];
const BELOW_WITNESSES: &[&str] = &[
    READER_REGISTERED,
    RIGHTS_LEASED,
    BELOW_LEASED,
    "the incumbent stayed exact",
];
/// Storage ticks in a second: a record keeps its deadline in whole seconds.
const SECOND: u64 = 1_000_000_000;

/// Whole seconds between the publication's second and the K10 deadline.
const LOOKUP_EXPIRY_S: u64 = 3;

/// Publishes the written fill with a deadline at a whole second, more than
/// two seconds ahead of world time. A refused publication, or a deadline
/// that is neither, leaves the premise unformed.
fn publish_whole_second(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let fill = world.history.fill.take().expect("a written fill");
    let deadline = (ticks(now) / SECOND + LOOKUP_EXPIRY_S) * SECOND;
    world.history.deadline = deadline;
    let published = world
        .scene
        .owner
        .publish_fill(fill, deadline, 2, &mut budget())
        .is_ok();
    world.owner_due = now;
    let whole = deadline.is_multiple_of(SECOND) && ticks(now) + 2 * SECOND < deadline;
    if !(published && whole) {
        return unformed(world, EXPIRING_PUBLISHED);
    }
    mark(world, EXPIRING_PUBLISHED)
}

/// Holds the owner's storage clock at `sample` for every later owner-side
/// turn, sets the storage's sample to it for this step and looks key 1 up
/// on a new reader of the owner's storage, whose lease is released at once.
/// `None` when the storage refused the reader. The step that judges a
/// lookup sets the sample and looks up in one call, so no owner turn can
/// sweep the version away between the two.
fn looked_up_at(world: &mut Mixed<'_, '_, '_>, sample: u64) -> Option<Result<(), LookupError>> {
    world.history.clock = Some(sample);
    let storage = world.storage();
    crate::storage::owner_fixture::set_clock(storage, &[Some(sample)]);
    let mut reader = storage.register().ok()?;
    Some(reader.lookup(&key(1), 2, &mut budget()).map(drop))
}

/// The premise that the version was live and leased before it expired:
/// under a sample one second below the deadline the lookup is leased.
fn leased_before(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let sample = world.history.deadline - SECOND;
    if looked_up_at(world, sample) != Some(Ok(())) {
        return unformed(world, LEASED_BEFORE);
    }
    mark(world, LEASED_BEFORE)
}

/// Judges one lookup under `sample`, at or past the deadline: a lease is
/// the violation, `Expired` marks `check`, and any other answer leaves the
/// premise `answered` unformed.
fn no_lease_at(
    world: &mut Mixed<'_, '_, '_>,
    sample: u64,
    (answered, check): (&'static str, &'static str),
) -> u64 {
    match looked_up_at(world, sample) {
        Some(Ok(())) => fail(
            world,
            Obligation::History,
            rule!("a hit at or past the deadline"),
        ),
        Some(Err(LookupError::Expired)) => mark(world, check),
        _ => unformed(world, answered),
    }
}

/// Looks the version up under a sample equal to the deadline and then under
/// a sample one second past it, which every later owner-side turn keeps.
fn no_lease_at_or_past(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let deadline = world.history.deadline;
    let at = (
        "the lookup at the deadline answered a lease or Expired",
        NO_LEASE_AT,
    );
    if no_lease_at(world, deadline, at) == 0 {
        return 0;
    }
    let past = (
        "the lookup a second past the deadline answered a lease or Expired",
        NO_LEASE_PAST,
    );
    no_lease_at(world, deadline + SECOND, past)
}

/// The premise a GET past the deadline leaves unformed when it ends
/// neither `Complete` nor `Missing`.
const PAST_GET_ENDED: &str = "the GET under the sample past the deadline ended Complete or Missing";

/// Judges the fresh GET as one the owner served past the deadline, once
/// the premise `sampled` forms: the history holds the owner's clock at
/// `held`, and an owner turn armed that tick and left it as the platform's
/// last sample. A complete read or any delivered byte is the violation,
/// and the GET must end `Missing` with no bytes.
fn missed_under(world: &mut Mixed<'_, '_, '_>, held: u64, sampled: &'static str) -> u64 {
    let formed = world.history.clock == Some(held) && super::expiry_samples::sampled(world, held);
    if premised(world, formed, sampled) == 0 {
        return 0;
    }
    get_missed(
        world,
        rule!("a hit at or past the deadline"),
        PAST_GET_ENDED,
    )
}

/// Judges the GET served under the sample held one second past the
/// deadline.
fn no_read_past(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let held = world.history.deadline + SECOND;
    missed_under(world, held, OWNER_SAMPLED_PAST)
}

/// A control: the GET served under the sample held one tick below the
/// deadline, which reads the live version, is judged as one served past
/// the deadline.
fn below_read_judged_past(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let held = world.history.deadline - 1;
    missed_under(world, held, OWNER_SAMPLED_BELOW)
}

/// The premise of the two controls that each judge one part of the live
/// GET's result: the GET served one tick below the deadline completed
/// with bytes. Returns those bytes, or `None` once the unformed premise
/// has ended the run unsuccessful.
fn live_get_delivered(world: &mut Mixed<'_, '_, '_>) -> Option<Vec<u8>> {
    let (outcome, bytes) = fresh_result(world);
    if outcome != Some(Outcome::Complete) || bytes.is_empty() {
        unformed(world, LIVE_GET_DELIVERED);
        return None;
    }
    mark(world, LIVE_GET_DELIVERED);
    Some(bytes)
}

/// A control: the bytes the GET served one tick below the deadline
/// delivered are judged as those of a GET past the deadline that ended
/// `Missing`, so the delivered bytes alone fail the check.
fn bytes_judged_missed_past(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some(bytes) = live_get_delivered(world) else {
        return 0;
    };
    let missing = Some(Outcome::Missing);
    missed(
        world,
        missing,
        &bytes,
        rule!("a hit at or past the deadline"),
        PAST_GET_ENDED,
    )
}

/// A control: the `Complete` ending of the GET served one tick below the
/// deadline is judged as that of a GET past the deadline that delivered no
/// byte, so the complete ending alone fails the check.
fn ending_judged_past(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if live_get_delivered(world).is_none() {
        return 0;
    }
    let complete = Some(Outcome::Complete);
    missed(
        world,
        complete,
        &[],
        rule!("a hit at or past the deadline"),
        PAST_GET_ENDED,
    )
}

/// Judges one lookup under `sample`, below the deadline, where the version
/// is live: a lease marks the check, `Expired` or `Missing` is the
/// violation, and any other answer leaves the premise unformed.
fn leased_below(world: &mut Mixed<'_, '_, '_>, sample: u64) -> u64 {
    match looked_up_at(world, sample) {
        Some(Ok(())) => mark(world, LEASED_ONE_BELOW),
        Some(Err(LookupError::Expired | LookupError::Missing)) => fail(
            world,
            Obligation::Bytes,
            rule!("a sample below the deadline missed the live version"),
        ),
        _ => unformed(
            world,
            "the lookup one tick below the deadline answered a lease, Expired or Missing",
        ),
    }
}

/// The lookup under a sample one tick below the deadline, the last sample
/// at which the version is live: it must be leased.
fn leased_one_below(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let sample = world.history.deadline - 1;
    leased_below(world, sample)
}

/// A control: the lookup one tick below the deadline, which is leased, is
/// judged as one at the deadline.
fn below_judged_at(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let sample = world.history.deadline - 1;
    let at = (
        "the lookup one tick below the deadline answered a lease or Expired",
        NO_LEASE_AT,
    );
    no_lease_at(world, sample, at)
}

/// A control: the lookup at the deadline, which is refused `Expired`, is
/// judged as one below the deadline.
fn at_judged_below(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let sample = world.history.deadline;
    leased_below(world, sample)
}

/// A control: an acknowledged invalidation removes the version ahead of the
/// lookup one tick below the deadline, which then answers `Missing` and is
/// judged as the lookup of the live version.
fn removed_judged_below(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if invalidate_open(world, now) == 0 {
        return 0;
    }
    leased_one_below(world, now)
}

const K10_AT_DEADLINE: [Step; 7] = [
    step("fill-replacement", always, fill_b),
    step("publish-expiring", fill_written, publish_whole_second),
    step("lookup-before-deadline", always, leased_before),
    step("lookup-at-and-past-deadline", always, no_lease_at_or_past),
    step("past-deadline-get", active_put, fresh_get),
    step("past-deadline-read", fresh_decided, no_read_past),
    JUDGE,
];

const K10_BELOW_DEADLINE: [Step; 7] = [
    step("fill-replacement", always, fill_b),
    step("publish-expiring", fill_written, publish_whole_second),
    step("lookup-before-deadline", always, leased_before),
    step("lookup-below-deadline", always, leased_one_below),
    step("below-deadline-get", active_put, fresh_get),
    step("below-deadline-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

/// A control: the sibling's live lookup takes the check of a lookup at the
/// deadline, which fails its lease through the rule.
const K10_BELOW_JUDGED_AT: [Step; 7] = replaced(
    K10_BELOW_DEADLINE,
    "lookup-below-deadline",
    step("lookup-below-judged-at-deadline", always, below_judged_at),
);

/// A control: the sibling's GET, which reads the live version, takes the
/// check of a GET past the deadline, which fails its complete read through
/// the rule.
const K10_BELOW_READ_JUDGED_PAST: [Step; 7] = replaced(
    K10_BELOW_DEADLINE,
    "below-deadline-read",
    step(
        "below-deadline-read-judged-past",
        fresh_decided,
        below_read_judged_past,
    ),
);

/// A control: the bytes of the sibling's GET take the check of a GET past
/// the deadline under a `Missing` ending, which fails them through the
/// rule.
const K10_BELOW_BYTES_JUDGED_MISSED: [Step; 7] = replaced(
    K10_BELOW_DEADLINE,
    "below-deadline-read",
    step(
        "below-deadline-bytes-judged-missed",
        fresh_decided,
        bytes_judged_missed_past,
    ),
);

/// A control: the `Complete` ending of the sibling's GET takes the check
/// of a GET past the deadline with no delivered byte, which fails it
/// through the rule.
const K10_BELOW_ENDING_JUDGED_PAST: [Step; 7] = replaced(
    K10_BELOW_DEADLINE,
    "below-deadline-read",
    step(
        "below-deadline-ending-judged-past",
        fresh_decided,
        ending_judged_past,
    ),
);

/// A control: the lookup at the deadline takes the check of a lookup below
/// it, which fails the `Expired` answer through its rule.
const K10_AT_JUDGED_BELOW: [Step; 7] = replaced(
    K10_AT_DEADLINE,
    "lookup-at-and-past-deadline",
    step("lookup-at-judged-below-deadline", always, at_judged_below),
);

/// A control: an invalidation ahead of the sibling's lookup removes the
/// version, and the below-deadline check fails the `Missing` answer
/// through its rule.
const K10_BELOW_REMOVED: [Step; 7] = replaced(
    K10_BELOW_DEADLINE,
    "lookup-below-deadline",
    step(
        "invalidate-lookup-below-deadline",
        always,
        removed_judged_below,
    ),
);

const AT_DEADLINE_WITNESSES: &[&str] = &[
    EXPIRING_PUBLISHED,
    LEASED_BEFORE,
    NO_LEASE_AT,
    NO_LEASE_PAST,
    OWNER_SAMPLED_PAST,
    "fresh GET missed",
];

const BELOW_DEADLINE_WITNESSES: &[&str] = &[
    EXPIRING_PUBLISHED,
    LEASED_BEFORE,
    LEASED_ONE_BELOW,
    "qualified exact read",
];

const OPEN_WITNESSES: &[&str] = &[READER_REGISTERED, "replacement filled", OPEN_ADMITTED];
const EVICTED_WITNESSES: &[&str] = &[
    "replacement filled",
    "replacement published",
    VERSION_REMOVED,
    NOTHING_LEASED,
    "fresh GET missed",
];
const KEPT_WITNESSES: &[&str] = &[
    "replacement filled",
    "replacement published",
    REPLACEMENT_LEASED,
    "qualified exact read",
];

const BESIDE_HELD_WITNESSES: &[&str] = &[
    "replacement filled",
    "replacement published",
    SPACE_REFUSED,
    "qualified exact read",
];
const ROOM_WITNESSES: &[&str] = &[
    "replacement filled",
    "replacement published",
    ROOM_GRANTED,
    "qualified exact read",
];
const HELD: &[Obligation] = &[Obligation::History, Obligation::Custody];

const ADMITTED_WITNESSES: &[&str] = &[
    "replacement filled",
    "replacement published",
    "qualified exact read",
];
const REVOKED_WITNESSES: &[&str] = &[
    "replacement filled",
    "invalidation acknowledged",
    REVOKED_REFUSED,
    "fresh GET missed",
    "replacement published",
    "qualified exact read",
];
const EXPIRED_WITNESSES: &[&str] = &[
    "replacement filled",
    LATE_REFUSED,
    "the incumbent stayed exact",
    "replacement published",
    "qualified exact read",
];
const INCOMPLETE_WITNESSES: &[&str] = &[
    "replacement filled",
    EARLY_REFUSED,
    "the incumbent stayed exact",
    "replacement published",
    "qualified exact read",
];
const PARTIAL_WITNESSES: &[&str] = &[
    PREFIX_TAKEN,
    PARTIAL_IDLE,
    PARTIAL_REFUSED,
    "qualified exact read",
];
/// The marks the publication's step holds before it judges the answer.
const PARTIAL_PREMISE: &[&str] = &[PREFIX_TAKEN, PARTIAL_IDLE];
const FAILED_WRITE_WITNESSES: &[&str] = &[
    WRITES_ARMED,
    WRITES_HELD,
    SEVERAL_HELD,
    WRITE_FAULTED,
    FIRST_RELEASED,
    WRITES_RELEASED,
    TERMINALS_DELIVERED,
    FAILED_AHEAD,
    FAILED_REFUSED,
    "qualified exact read",
];
const FAILED_WRITE_PREMISE: &[&str] = &[
    WRITES_ARMED,
    WRITES_HELD,
    SEVERAL_HELD,
    WRITE_FAULTED,
    TERMINALS_DELIVERED,
    FAILED_AHEAD,
];
const AFTER_HELD_WRITES_WITNESSES: &[&str] = &[
    WRITES_ARMED,
    WRITES_HELD,
    SEVERAL_HELD,
    FIRST_RELEASED,
    WRITES_RELEASED,
    TERMINALS_DELIVERED,
    "replacement published",
    "qualified exact read",
];
const AFTER_HELD_WRITES_PREMISE: &[&str] =
    &[WRITES_ARMED, WRITES_HELD, SEVERAL_HELD, TERMINALS_DELIVERED];
const BESIDE_WITNESSES: &[&str] = &[
    "replacement filled",
    EVICTION_REFUSED,
    "the incumbent stayed exact",
    "replacement published",
    "qualified exact read",
];
const BESIDE_WRITTEN_WITNESSES: &[&str] = &[
    "replacement filled",
    EVICTION_REFUSED,
    WRITTEN_REFUSED,
    "the incumbent stayed exact",
    "replacement published",
    "qualified exact read",
];
const ALONE_WITNESSES: &[&str] = &[
    EVICTION_REMOVED,
    "replacement filled",
    "replacement published",
    "qualified exact read",
];
const IN_PROGRESS_WITNESSES: &[&str] = &[
    "replacement filled",
    SECOND_REFUSED,
    "replacement published",
    "qualified exact read",
];
const SECOND_WRITTEN_WITNESSES: &[&str] = &[
    "replacement filled",
    SECOND_REFUSED,
    SECOND_WRITTEN_REFUSED,
    "replacement published",
    "qualified exact read",
];
const AT_PUBLICATION_WITNESSES: &[&str] = &[
    "replacement filled",
    SECOND_REFUSED,
    "replacement published",
    LATER_GRANTED,
    "qualified exact read",
];
const AFTER_PUBLICATION_WITNESSES: &[&str] = &[
    "replacement filled",
    "replacement published",
    LATER_GRANTED,
    "qualified exact read",
];

const KEYED: &[Obligation] = &[Obligation::History];

/// A history that also judges a lookup below the deadline, whose check
/// fails under `Bytes`.
const KEYED_LIVE: &[Obligation] = &[Obligation::History, Obligation::Bytes];

const KEYED_PUBLISHED: &[Obligation] = &[Obligation::History, Obligation::Progress];
const FILLED: &[&str] = &["replacement filled"];
const PUBLISHED: &[&str] = &["replacement published"];

/// A key-operation history: its GETs are the uploading client's own, so the
/// plan budgets none.
const fn keyed(
    name: &'static str,
    script: &'static [Step],
    witnesses: &'static [&'static str],
    expect: Expect,
) -> History {
    keyed_with(name, script, witnesses, KEYED, expect)
}

/// `keyed` for a history that declares `obligations` in place of `KEYED`.
const fn keyed_with(
    name: &'static str,
    script: &'static [Step],
    witnesses: &'static [&'static str],
    obligations: &'static [Obligation],
    expect: Expect,
) -> History {
    getting(
        history(name, script, witnesses, obligations, expect),
        [0, 0],
    )
}

/// `history` over the two-slot storage, whose checks also judge custody.
const fn cramped(history: History) -> History {
    History {
        obligations: HELD,
        ..super::cramped(history)
    }
}

const HALF: &[&str] = &[HALF_RECEIVED];

pub(super) const KEYOPS: [History; 67] = [
    keyed(
        "k1-publish-admitted",
        &K1_ADMITTED,
        ADMITTED_WITNESSES,
        Expect::Pass,
    ),
    keyed(
        "k1-publish-revoked",
        &K1_REVOKED,
        REVOKED_WITNESSES,
        Expect::Pass,
    ),
    control(
        keyed(
            "k1-publish-revoked-uninvalidated",
            &K1_REVOKED_UNINVALIDATED,
            REVOKED_WITNESSES,
            Expect::Violation(
                Obligation::History,
                "a fill revoked by an invalidation or a tenure change published",
            ),
        ),
        FILLED,
    ),
    keyed(
        "k1-publish-expired",
        &K1_EXPIRED,
        EXPIRED_WITNESSES,
        Expect::Pass,
    ),
    control(
        keyed(
            "k1-publish-expired-live",
            &K1_EXPIRED_LIVE,
            EXPIRED_WITNESSES,
            Expect::Violation(Obligation::History, "a publication at or past its deadline"),
        ),
        FILLED,
    ),
    keyed(
        "k1-publish-incomplete",
        &K1_INCOMPLETE,
        INCOMPLETE_WITNESSES,
        Expect::Pass,
    ),
    control(
        keyed(
            "k1-publish-incomplete-written",
            &K1_INCOMPLETE_WRITTEN,
            INCOMPLETE_WITNESSES,
            Expect::Violation(
                Obligation::History,
                "a publication before its writes completed",
            ),
        ),
        FILLED,
    ),
    keyed(
        "k1-publish-partial",
        &K1_PARTIAL,
        PARTIAL_WITNESSES,
        Expect::Pass,
    ),
    control(
        keyed(
            "k1-publish-partial-judged-leased",
            &K1_PARTIAL_LEASED,
            PARTIAL_WITNESSES,
            Expect::Violation(
                Obligation::History,
                "a publication before its writes completed",
            ),
        ),
        PARTIAL_PREMISE,
    ),
    control(
        keyed(
            "k1-publish-failed-write",
            &K1_FAILED_WRITE,
            FAILED_WRITE_WITNESSES,
            Expect::Pass,
        ),
        FAILED_WRITE_PREMISE,
    ),
    control(
        keyed(
            "k1-publish-after-held-writes",
            &K1_AFTER_HELD_WRITES,
            AFTER_HELD_WRITES_WITNESSES,
            Expect::Pass,
        ),
        AFTER_HELD_WRITES_PREMISE,
    ),
    control(
        keyed(
            "k1-publish-held-writes-judged-failed",
            &K1_HELD_WRITES_JUDGED_FAILED,
            AFTER_HELD_WRITES_WITNESSES,
            Expect::Violation(
                Obligation::History,
                "a publication before every write of its attempt delivered success",
            ),
        ),
        AFTER_HELD_WRITES_PREMISE,
    ),
    control(
        keyed_with(
            "k1-publish-failed-write-judged-published",
            &K1_FAILED_WRITE_JUDGED_PUBLISHED,
            FAILED_WRITE_WITNESSES,
            KEYED_PUBLISHED,
            Expect::Violation(Obligation::Progress, "the replacement never published"),
        ),
        FAILED_WRITE_PREMISE,
    ),
    keyed(
        "k1-publish-closed-judged-failed-write",
        &K1_CLOSED_JUDGED_FAILED_WRITE,
        FAILED_WRITE_WITNESSES,
        Expect::Unsuccessful(FAILED_REFUSED),
    ),
    keyed(
        "k1-publish-one-held-write-judged-several",
        &K1_ONE_HELD_WRITE,
        FAILED_WRITE_WITNESSES,
        Expect::Unsuccessful(SEVERAL_HELD),
    ),
    keyed(
        "k2-evict-beside-fill",
        &K2_BESIDE_JUDGED,
        BESIDE_WITNESSES,
        Expect::Pass,
    ),
    keyed(
        "k2-evict-beside-written-fill",
        &K2_BESIDE_WRITTEN,
        BESIDE_WRITTEN_WITNESSES,
        Expect::Pass,
    ),
    keyed("k2-evict-alone", &K2_ALONE, ALONE_WITNESSES, Expect::Pass),
    control(
        keyed(
            "k2-evict-after-abort",
            &K2_AFTER_ABORT,
            BESIDE_WITNESSES,
            Expect::Violation(Obligation::History, "an eviction while a fill is current"),
        ),
        FILLED,
    ),
    control(
        keyed(
            "k2-evict-written-after-abort",
            &K2_WRITTEN_AFTER_ABORT,
            BESIDE_WRITTEN_WITNESSES,
            Expect::Violation(Obligation::History, "an eviction while a fill is current"),
        ),
        &[EVICTION_REFUSED],
    ),
    keyed(
        "k3-second-fill-in-progress",
        &K3_IN_PROGRESS,
        IN_PROGRESS_WITNESSES,
        Expect::Pass,
    ),
    keyed(
        "k3-second-fill-after-publication",
        &K3_AFTER_PUBLICATION,
        AFTER_PUBLICATION_WITNESSES,
        Expect::Pass,
    ),
    control(
        keyed(
            "k3-second-fill-judged-late",
            &K3_JUDGED_LATE,
            IN_PROGRESS_WITNESSES,
            Expect::Violation(
                Obligation::History,
                "a key was granted a second fill beside its current attempt",
            ),
        ),
        PUBLISHED,
    ),
    keyed(
        "k3-second-fill-beside-written-fill",
        &K3_BESIDE_WRITTEN,
        SECOND_WRITTEN_WITNESSES,
        Expect::Pass,
    ),
    keyed(
        "k3-second-fill-at-publication",
        &K3_AT_PUBLICATION,
        AT_PUBLICATION_WITNESSES,
        Expect::Pass,
    ),
    control(
        keyed(
            "k3-second-fill-written-judged-late",
            &K3_WRITTEN_JUDGED_LATE,
            SECOND_WRITTEN_WITNESSES,
            Expect::Violation(
                Obligation::History,
                "a key was granted a second fill beside its current attempt",
            ),
        ),
        &[SECOND_REFUSED, "replacement published"],
    ),
    cramped(keyed(
        "k4-reserve-beside-held-slots",
        &K4_BESIDE,
        BESIDE_HELD_WITNESSES,
        Expect::Pass,
    )),
    cramped(keyed(
        "k4-reserve-with-room",
        &K4_ROOM,
        ROOM_WITNESSES,
        Expect::Pass,
    )),
    control(
        cramped(keyed(
            "k4-reserve-judged-with-room",
            &K4_ROOM_JUDGED,
            BESIDE_HELD_WITNESSES,
            Expect::Violation(
                Obligation::Custody,
                "a resource was reused while a custodian held an earlier incarnation",
            ),
        )),
        PUBLISHED,
    ),
    keyed(
        "k5-closed-admits-nothing",
        &K5_CLOSED,
        CLOSED_WITNESSES,
        Expect::Pass,
    ),
    keyed("k5-open-admits", &K5_OPEN, OPEN_WITNESSES, Expect::Pass),
    control(
        keyed(
            "k5-open-judged-closed",
            &K5_OPEN_JUDGED,
            CLOSED_WITNESSES,
            Expect::Violation(Obligation::History, "a publication after the cache closed"),
        ),
        FILLED,
    ),
    control(
        keyed(
            "k5-open-fill-judged-closed",
            &K5_OPEN_FILL_JUDGED,
            CLOSED_WITNESSES,
            Expect::Violation(Obligation::History, ADMITTED_CLOSED),
        ),
        &[READER_REGISTERED, "replacement filled", OWNER_CLOSED],
    ),
    keyed(
        "k5-lookup-after-close",
        &K5_LOOKUP_CLOSED,
        LOOKUP_CLOSED_WITNESSES,
        Expect::Pass,
    ),
    keyed(
        "k5-lookup-open-leased",
        &K5_LOOKUP_OPEN,
        LOOKUP_OPEN_WITNESSES,
        Expect::Pass,
    ),
    control(
        keyed(
            "k5-lookup-judged-open",
            &K5_LOOKUP_JUDGED_OPEN,
            LOOKUP_CLOSED_WITNESSES,
            Expect::Violation(
                Obligation::History,
                "a lookup answered after the cache closed",
            ),
        ),
        &[READER_REGISTERED],
    ),
    keyed(
        "k5-closed-receives-nothing",
        &K5_CLOSED_RECEIVE,
        CLOSED_RECEIVE_WITNESSES,
        Expect::Pass,
    ),
    keyed(
        "k5-open-receives",
        &K5_OPEN_RECEIVE,
        OPEN_RECEIVE_WITNESSES,
        Expect::Pass,
    ),
    control(
        keyed(
            "k5-open-receive-judged-closed",
            &K5_OPEN_RECEIVE_JUDGED,
            CLOSED_RECEIVE_WITNESSES,
            Expect::Violation(Obligation::History, "a receive after the cache closed"),
        ),
        HALF,
    ),
    keyed(
        "k6-lookup-at-right-limit",
        &K6_AT_LIMIT,
        AT_LIMIT_WITNESSES,
        Expect::Pass,
    ),
    keyed(
        "k6-lookup-below-right-limit",
        &K6_BELOW,
        BELOW_WITNESSES,
        Expect::Pass,
    ),
    control(
        keyed(
            "k6-lookup-judged-below-limit",
            &K6_JUDGED_BELOW,
            AT_LIMIT_WITNESSES,
            Expect::Violation(
                Obligation::History,
                "a lookup leased an object past its right limit",
            ),
        ),
        &[RIGHTS_LEASED],
    ),
    keyed(
        "k7-invalidate-after-close",
        &K7_AFTER_CLOSE,
        AFTER_CLOSE_WITNESSES,
        Expect::Pass,
    ),
    keyed(
        "k7-invalidate-before-close",
        &K7_BEFORE_CLOSE,
        BEFORE_CLOSE_WITNESSES,
        Expect::Pass,
    ),
    control(
        keyed(
            "k7-invalidate-judged-open",
            &K7_JUDGED_OPEN,
            AFTER_CLOSE_WITNESSES,
            Expect::Violation(Obligation::History, INVALIDATED_CLOSED),
        ),
        &[KEY_RESIDENT],
    ),
    keyed(
        "k8-search-after-eviction",
        &K8_EVICTED,
        EVICTED_WITNESSES,
        Expect::Pass,
    ),
    keyed(
        "k8-search-after-publication",
        &K8_KEPT,
        KEPT_WITNESSES,
        Expect::Pass,
    ),
    control(
        keyed(
            "k8-search-judged-after-eviction",
            &K8_JUDGED_EVICTED,
            EVICTED_WITNESSES,
            Expect::Violation(Obligation::History, REMOVED_HIT),
        ),
        PUBLISHED,
    ),
    control(
        keyed(
            "k8-get-judged-after-eviction",
            &K8_KEPT_JUDGED_MISSED,
            EVICTED_WITNESSES,
            Expect::Violation(Obligation::History, REMOVED_HIT),
        ),
        &[REPLACEMENT_LEASED],
    ),
    keyed(
        "k8-get-after-eviction-cancelled",
        &K8_CANCELLED,
        EVICTED_WITNESSES,
        Expect::Unsuccessful("fresh GET missed"),
    ),
    sequenced(keyed(
        "k9-placement-across-close",
        &K9_ACROSS,
        ACROSS_WITNESSES,
        Expect::Pass,
    )),
    sequenced(keyed(
        "k9-placement-across-storage-close",
        &K9_ACROSS_STORAGE,
        ACROSS_STORAGE_WITNESSES,
        Expect::Pass,
    )),
    sequenced(keyed(
        "k9-promise-after-close",
        &K9_BEFORE,
        BEFORE_PROMISE_WITNESSES,
        Expect::Pass,
    )),
    sequenced(control(
        keyed(
            "k9-placement-judged-open",
            &K9_JUDGED_OPEN,
            ACROSS_WITNESSES,
            Expect::Violation(Obligation::History, ADMITTED_CLOSED),
        ),
        &[PLACEMENT_PROMISED],
    )),
    sequenced(control(
        keyed(
            "k9-promise-judged-kept",
            &K9_PROMISE_JUDGED_KEPT,
            KEPT_PROMISE_WITNESSES,
            Expect::Violation(Obligation::History, ADMITTED_CLOSED),
        ),
        &[PLACEMENT_PROMISED, OWNER_CLOSED],
    )),
    sequenced(control(
        keyed(
            "k9-grant-judged-refused",
            &K9_GRANT_JUDGED_REFUSED,
            ACROSS_WITNESSES,
            Expect::Violation(Obligation::History, ADMITTED_CLOSED),
        ),
        &[PLACEMENT_PROMISED],
    )),
    sequenced(keyed(
        "k9-revoked-placement-judged-closed",
        &K9_REVOKED,
        REVOKED_PLACEMENT_WITNESSES,
        Expect::Unsuccessful(PLACEMENT_REFUSED),
    )),
    sequenced(keyed(
        "k9-stale-promise-judged-closed",
        &K9_STALE_PROMISE,
        &[PROMISE_REFUSED],
        Expect::Unsuccessful(PROMISE_REFUSED),
    )),
    sequenced(control(
        keyed(
            "k9-promise-judged-open",
            &K9_PROMISE_JUDGED_OPEN,
            BEFORE_PROMISE_WITNESSES,
            Expect::Violation(Obligation::History, ADMITTED_CLOSED),
        ),
        &[OWNER_OPEN],
    )),
    keyed(
        "k10-lookup-at-deadline",
        &K10_AT_DEADLINE,
        AT_DEADLINE_WITNESSES,
        Expect::Pass,
    ),
    keyed_with(
        "k10-lookup-below-deadline",
        &K10_BELOW_DEADLINE,
        BELOW_DEADLINE_WITNESSES,
        KEYED_LIVE,
        Expect::Pass,
    ),
    control(
        keyed_with(
            "k10-lookup-below-judged-at-deadline",
            &K10_BELOW_JUDGED_AT,
            BELOW_DEADLINE_WITNESSES,
            KEYED_LIVE,
            Expect::Violation(Obligation::History, "a hit at or past the deadline"),
        ),
        &[EXPIRING_PUBLISHED, LEASED_BEFORE],
    ),
    control(
        keyed_with(
            "k10-get-below-judged-past-deadline",
            &K10_BELOW_READ_JUDGED_PAST,
            BELOW_DEADLINE_WITNESSES,
            KEYED_LIVE,
            Expect::Violation(Obligation::History, "a hit at or past the deadline"),
        ),
        &[
            EXPIRING_PUBLISHED,
            LEASED_BEFORE,
            LEASED_ONE_BELOW,
            OWNER_SAMPLED_BELOW,
        ],
    ),
    control(
        keyed_with(
            "k10-get-bytes-judged-missed-past-deadline",
            &K10_BELOW_BYTES_JUDGED_MISSED,
            BELOW_DEADLINE_WITNESSES,
            KEYED_LIVE,
            Expect::Violation(Obligation::History, "a hit at or past the deadline"),
        ),
        &[
            EXPIRING_PUBLISHED,
            LEASED_BEFORE,
            LEASED_ONE_BELOW,
            LIVE_GET_DELIVERED,
        ],
    ),
    control(
        keyed_with(
            "k10-get-ending-judged-past-deadline",
            &K10_BELOW_ENDING_JUDGED_PAST,
            BELOW_DEADLINE_WITNESSES,
            KEYED_LIVE,
            Expect::Violation(Obligation::History, "a hit at or past the deadline"),
        ),
        &[
            EXPIRING_PUBLISHED,
            LEASED_BEFORE,
            LEASED_ONE_BELOW,
            LIVE_GET_DELIVERED,
        ],
    ),
    control(
        keyed_with(
            "k10-lookup-at-judged-below-deadline",
            &K10_AT_JUDGED_BELOW,
            AT_DEADLINE_WITNESSES,
            KEYED_LIVE,
            Expect::Violation(
                Obligation::Bytes,
                "a sample below the deadline missed the live version",
            ),
        ),
        &[EXPIRING_PUBLISHED, LEASED_BEFORE],
    ),
    control(
        keyed_with(
            "k10-lookup-below-judged-after-invalidation",
            &K10_BELOW_REMOVED,
            BELOW_DEADLINE_WITNESSES,
            KEYED_LIVE,
            Expect::Violation(
                Obligation::Bytes,
                "a sample below the deadline missed the live version",
            ),
        ),
        &[
            EXPIRING_PUBLISHED,
            LEASED_BEFORE,
            INVALIDATE_ACKNOWLEDGED,
            MAPPING_REMOVED,
        ],
    ),
];

#[cfg(test)]
mod tests {
    use crate::oracle::Obligation;
    use crate::sim::trace::{Outcome, Terminal, load};

    use super::super::super::bundle::{admit, traced};
    use super::super::super::replay::{Replayed, replay};
    use super::super::tests::manifest;
    use super::{Expect, KEYOPS};

    /// History `name` recorded under `root`: its terminal and its bundle.
    fn ran_at(name: &str, root: u64) -> (Terminal, Vec<u8>) {
        let mut manifest = manifest(name);
        manifest.root = root;
        let closed = traced(admit(&manifest).expect("admitted"), Vec::new());
        let loaded = load(&closed.sink, manifest.capacity().records()).expect("a loadable bundle");
        (loaded.terminal, closed.sink)
    }

    /// Every key-operation history is recorded under its manifest, ends as
    /// it declares and replays equal.
    #[test]
    fn every_key_operation_history_ends_as_declared_and_replays_equal() {
        for history in &KEYOPS {
            let bytes = traced(
                admit(&manifest(history.name)).expect("admitted"),
                Vec::new(),
            )
            .sink;
            let loaded = load(&bytes, 1_000_000).expect("a loadable bundle");
            assert_eq!(history.ends_as_declared(&loaded), Ok(()));
            assert_eq!(
                replay(&bytes).expect("a replay").0,
                Replayed::Reproduced,
                "{}",
                history.name
            );
        }
    }

    #[test]
    fn every_passing_key_operation_history_activates_the_obligation_it_declares() {
        for history in KEYOPS.iter().filter(|h| h.expect == Expect::Pass) {
            let activated = super::super::activated(history.witnesses);
            for obligation in history.obligations {
                assert!(
                    activated.contains(obligation),
                    "{}: {obligation:?} has no witnessed check",
                    history.name
                );
            }
        }
    }

    /// Each control declares the rule its history's check raises and a
    /// premise its run marks before the check.
    #[test]
    fn every_key_operation_control_fails_through_its_named_check() {
        use Obligation::{History, Progress};
        let killed = [
            (
                "k1-publish-held-writes-judged-failed",
                History,
                "a publication before every write of its attempt delivered success",
            ),
            (
                "k1-publish-failed-write-judged-published",
                Progress,
                "the replacement never published",
            ),
            (
                "k1-publish-revoked-uninvalidated",
                History,
                "a fill revoked by an invalidation or a tenure change published",
            ),
            (
                "k1-publish-expired-live",
                History,
                "a publication at or past its deadline",
            ),
            (
                "k1-publish-incomplete-written",
                History,
                "a publication before its writes completed",
            ),
            (
                "k1-publish-partial-judged-leased",
                History,
                "a publication before its writes completed",
            ),
            (
                "k2-evict-after-abort",
                History,
                "an eviction while a fill is current",
            ),
            (
                "k2-evict-written-after-abort",
                History,
                "an eviction while a fill is current",
            ),
            (
                "k3-second-fill-judged-late",
                History,
                "a key was granted a second fill beside its current attempt",
            ),
            (
                "k3-second-fill-written-judged-late",
                History,
                "a key was granted a second fill beside its current attempt",
            ),
            (
                "k5-open-judged-closed",
                History,
                "a publication after the cache closed",
            ),
            (
                "k5-open-fill-judged-closed",
                History,
                "a fill admitted after the cache closed",
            ),
            (
                "k5-lookup-judged-open",
                History,
                "a lookup answered after the cache closed",
            ),
            (
                "k5-open-receive-judged-closed",
                History,
                "a receive after the cache closed",
            ),
            (
                "k6-lookup-judged-below-limit",
                History,
                "a lookup leased an object past its right limit",
            ),
            (
                "k7-invalidate-judged-open",
                History,
                "an invalidation after the cache closed",
            ),
            (
                "k4-reserve-judged-with-room",
                Obligation::Custody,
                "a resource was reused while a custodian held an earlier incarnation",
            ),
            (
                "k8-search-judged-after-eviction",
                History,
                "a hit after a recorded removal of its label in the same tenure",
            ),
            (
                "k8-get-judged-after-eviction",
                History,
                "a hit after a recorded removal of its label in the same tenure",
            ),
            (
                "k9-placement-judged-open",
                History,
                "a fill admitted after the cache closed",
            ),
            (
                "k9-promise-judged-kept",
                History,
                "a fill admitted after the cache closed",
            ),
            (
                "k9-grant-judged-refused",
                History,
                "a fill admitted after the cache closed",
            ),
            (
                "k9-promise-judged-open",
                History,
                "a fill admitted after the cache closed",
            ),
            (
                "k10-lookup-below-judged-at-deadline",
                History,
                "a hit at or past the deadline",
            ),
            (
                "k10-get-below-judged-past-deadline",
                History,
                "a hit at or past the deadline",
            ),
            (
                "k10-get-bytes-judged-missed-past-deadline",
                History,
                "a hit at or past the deadline",
            ),
            (
                "k10-get-ending-judged-past-deadline",
                History,
                "a hit at or past the deadline",
            ),
            (
                "k10-lookup-at-judged-below-deadline",
                Obligation::Bytes,
                "a sample below the deadline missed the live version",
            ),
            (
                "k10-lookup-below-judged-after-invalidation",
                Obligation::Bytes,
                "a sample below the deadline missed the live version",
            ),
        ];
        let controls: Vec<_> = KEYOPS
            .iter()
            .filter(|h| matches!(h.expect, Expect::Violation(..)))
            .collect();
        assert_eq!(controls.len(), killed.len());
        for (name, obligation, rule) in killed {
            let control = controls.iter().find(|h| h.name == name).expect(name);
            assert_eq!(
                control.expect,
                Expect::Violation(obligation, rule),
                "{name}"
            );
            assert!(!control.premise.is_empty(), "{name} declares its premise");
            let (profile, plan, goal) = super::super::named(name, 3).expect(name);
            let chooser = profile.recorder(&super::super::super::sites_for(&plan));
            let (_, first, _) = super::super::super::mixed_run(
                chooser,
                &profile,
                plan,
                goal,
                super::super::super::LIMITS,
                &mut (),
            );
            assert_eq!(first, control.expect.failure(), "{name}");
        }
    }

    /// Each passing key-operation history passes and replays equal under
    /// three pinned roots.
    #[test]
    fn every_passing_key_operation_history_passes_under_pinned_roots() {
        for history in KEYOPS.iter().filter(|h| h.expect == Expect::Pass) {
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                passes_at(history.name, root);
            }
        }
    }

    /// History `name` under `root` replays to an equal digest and ends
    /// complete with a pass.
    fn passes_at(name: &str, root: u64) {
        let (terminal, bytes) = ran_at(name, root);
        assert_eq!(
            replay(&bytes).expect("a replay").0,
            Replayed::Reproduced,
            "{name} at {root}"
        );
        assert!(
            matches!(
                terminal,
                Terminal::Complete {
                    outcome: Outcome::Pass,
                    ..
                }
            ),
            "{name} at {root}: {terminal:?}"
        );
    }

    /// The pinned roots of `k1-publish-partial` and of its sibling,
    /// `k1-publish-admitted`.
    mod partial_publication {
        use super::super::super::tests::{ends_as_declared_at, first_failure};
        use super::super::{Expect, KEYOPS};

        /// The control of the partial fill's publication ends in its
        /// violation and replays equal at the same three roots.
        #[test]
        fn the_control_fails_through_its_rule_at_pinned_roots() {
            let name = "k1-publish-partial-judged-leased";
            let control = KEYOPS.iter().find(|h| h.name == name).expect(name);
            assert!(matches!(control.expect, Expect::Violation(..)), "{name}");
            for root in [1, 250, 500] {
                ends_as_declared_at(control, root);
            }
        }

        /// The history and its sibling record no failure at three pinned
        /// roots.
        /// A run that a limit stops before its script ends records none
        /// either, so each run must also end complete with a pass and replay
        /// to an equal digest.
        #[test]
        fn both_histories_pass_at_pinned_roots() {
            let mut endings = Vec::new();
            for name in ["k1-publish-partial", "k1-publish-admitted"] {
                for root in [1, 250, 500] {
                    endings.push((name, root, first_failure(name, root)));
                }
            }
            let failed: Vec<_> = endings
                .iter()
                .filter(|(_, _, failure)| failure.is_some())
                .collect();
            assert!(failed.is_empty(), "{failed:?}");
            for (name, root, _) in endings {
                super::passes_at(name, root);
            }
        }
    }

    /// A follower's refusal answers the search only when it reports the
    /// version missing.
    #[test]
    fn a_follower_refusal_other_than_missing_leaves_the_search_unanswered() {
        use super::{Found, JoinedReadError, unleased};
        use crate::storage::FillFailure;
        assert!(matches!(unleased(JoinedReadError::Missing), Found::Nothing));
        for refusal in [
            JoinedReadError::Expired,
            JoinedReadError::ClockUnavailable,
            JoinedReadError::LeaseLimit,
            JoinedReadError::RetainLimit,
            JoinedReadError::Contended,
            JoinedReadError::BudgetExhausted,
            JoinedReadError::Failed(FillFailure::DeviceError),
            JoinedReadError::Pending,
            JoinedReadError::Corrupt,
            JoinedReadError::Closed,
        ] {
            assert!(matches!(unleased(refusal), Found::Refused), "{refusal:?}");
        }
    }

    #[test]
    fn a_search_history_whose_get_is_cancelled_ends_unsuccessful() {
        let name = "k8-get-after-eviction-cancelled";
        let declared = KEYOPS.iter().find(|h| h.name == name).expect(name);
        assert_eq!(declared.expect, Expect::Unsuccessful("fresh GET missed"));
        for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
            assert_eq!(
                super::super::tests::first_failure(name, root),
                declared.expect.failure(),
                "{name} at {root}"
            );
        }
    }

    /// Each key-operation history budgets as many GETs as its steps spend
    /// of the plan, which is none: a GET of these scripts is the uploading
    /// client's own. The budget enters the scenario's configuration record
    /// whether or not a step spends it.
    #[test]
    fn every_key_operation_history_budgets_no_get() {
        for history in &KEYOPS {
            assert_eq!(history.gets, [0, 0], "{}", history.name);
        }
    }

    /// Under three pinned roots, the history that begins a second fill at
    /// both ages of the first and its sibling, whose later begin follows
    /// the publication, record no failure, and the control of the later
    /// begin records the grant's rule. Each recorded bundle ends as
    /// declared and replays equal.
    #[test]
    fn the_second_fill_beside_a_written_fill_ends_as_declared_under_pinned_roots() {
        let granted = Expect::Violation(
            Obligation::History,
            "a key was granted a second fill beside its current attempt",
        );
        for (name, expect) in [
            ("k3-second-fill-beside-written-fill", Expect::Pass),
            ("k3-second-fill-at-publication", Expect::Pass),
            ("k3-second-fill-written-judged-late", granted),
        ] {
            let declared = KEYOPS.iter().find(|h| h.name == name).expect(name);
            assert_eq!(declared.expect, expect, "{name}");
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                assert_eq!(
                    super::super::tests::first_failure(name, root),
                    expect.failure(),
                    "{name} at {root}"
                );
                super::super::tests::ends_as_declared_at(declared, root);
            }
        }
    }

    #[test]
    fn the_closed_storage_and_its_two_controls_end_as_declared_under_pinned_roots() {
        let published =
            Expect::Violation(Obligation::History, "a publication after the cache closed");
        let admitted = Expect::Violation(
            Obligation::History,
            "a fill admitted after the cache closed",
        );
        for (name, expect) in [
            ("k5-closed-admits-nothing", Expect::Pass),
            ("k5-open-judged-closed", published),
            ("k5-open-fill-judged-closed", admitted),
        ] {
            let declared = KEYOPS.iter().find(|h| h.name == name).expect(name);
            assert_eq!(declared.expect, expect, "{name}");
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                assert_eq!(
                    super::super::tests::first_failure(name, root),
                    expect.failure(),
                    "{name} at {root}"
                );
                super::super::tests::ends_as_declared_at(declared, root);
            }
        }
    }

    /// Under three pinned roots, the lookup after the close and its sibling
    /// on the open storage record no failure, and the control records the
    /// lookup's rule. Each recorded bundle ends as declared and replays
    /// equal.
    #[test]
    fn the_lookup_after_the_close_ends_as_declared_under_pinned_roots() {
        let leased = Expect::Violation(
            Obligation::History,
            "a lookup answered after the cache closed",
        );
        for (name, expect) in [
            ("k5-lookup-after-close", Expect::Pass),
            ("k5-lookup-open-leased", Expect::Pass),
            ("k5-lookup-judged-open", leased),
        ] {
            let declared = KEYOPS.iter().find(|h| h.name == name).expect(name);
            assert_eq!(declared.expect, expect, "{name}");
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                assert_eq!(
                    super::super::tests::first_failure(name, root),
                    expect.failure(),
                    "{name} at {root}"
                );
                super::super::tests::ends_as_declared_at(declared, root);
            }
        }
    }

    /// Under three pinned roots, each history of the placement family
    /// records the first failure it declares: the controls their rule,
    /// the falsifiers their unformed premise, the pin and the siblings
    /// none. Each recorded bundle ends as declared and replays equal.
    #[test]
    fn the_placement_family_ends_as_declared_under_pinned_roots() {
        let family: Vec<_> = KEYOPS
            .iter()
            .filter(|history| history.name.starts_with("k9-"))
            .collect();
        assert_eq!(family.len(), 9);
        for declared in family {
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                assert_eq!(
                    super::super::tests::first_failure(declared.name, root),
                    declared.expect.failure(),
                    "{} at {root}",
                    declared.name
                );
                super::super::tests::ends_as_declared_at(declared, root);
            }
        }
    }

    /// Under three pinned roots, each history of the failed-write family
    /// records the first failure it declares: the faulted history and its
    /// sibling none, the two controls their rule, and the history whose
    /// owner closed ahead of the publication and the history over a fill of
    /// one write command each their unformed premise. Each recorded bundle
    /// ends as declared and replays equal.
    #[test]
    fn the_failed_write_family_ends_as_declared_under_pinned_roots() {
        for name in [
            "k1-publish-failed-write",
            "k1-publish-after-held-writes",
            "k1-publish-held-writes-judged-failed",
            "k1-publish-failed-write-judged-published",
            "k1-publish-closed-judged-failed-write",
            "k1-publish-one-held-write-judged-several",
        ] {
            let declared = KEYOPS.iter().find(|h| h.name == name).expect(name);
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                assert_eq!(
                    super::super::tests::first_failure(name, root),
                    declared.expect.failure(),
                    "{name} at {root}"
                );
                super::super::tests::ends_as_declared_at(declared, root);
            }
        }
    }

    /// Under three pinned roots, each history of the deadline family
    /// records the first failure it declares: the controls their rule, the
    /// two passing histories none. Each recorded bundle ends as declared
    /// and replays equal.
    #[test]
    fn the_deadline_family_ends_as_declared_under_pinned_roots() {
        let family: Vec<_> = KEYOPS
            .iter()
            .filter(|history| history.name.starts_with("k10-"))
            .collect();
        assert_eq!(family.len(), 8);
        for declared in family {
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                assert_eq!(
                    super::super::tests::first_failure(declared.name, root),
                    declared.expect.failure(),
                    "{} at {root}",
                    declared.name
                );
                super::super::tests::ends_as_declared_at(declared, root);
            }
        }
    }

    /// `receive_first_half` and `receive_rest` under refused receives. Each
    /// script runs outside the listing, so the listed histories keep their
    /// steps: a step of the script forms the refusal and its premise, and the
    /// step under test follows it.
    mod refused_receives {
        use crate::storage::device::sim::Origin;
        use crate::storage::{PoolKind, ReceiveError};

        use super::super::super::tests::{ends_as_it_declares, refuse_next};
        use super::super::*;

        const STARVED: &str = "a receive with no write buffer free took no byte";
        const STAGED: &str = "the receive of the last byte left its segment staged";
        const RETRY_REFUSED: &str = "the device refused the staged segment's retry";

        /// Takes every receive-write buffer, runs `receive_first_half`
        /// under the empty pool and returns the buffers. The premise: the
        /// step began the fill, and a receive under the empty pool answers
        /// `PoolExhausted` with no byte taken. The run's ending judges what
        /// the step made of that answer.
        fn first_half_starved(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
            let arena = world.scene.buffers.expect("the owner's arena");
            while let Ok(buffer) = arena.acquire(PoolKind::ReceiveWrite) {
                world.history.pool.push(buffer);
            }
            receive_first_half(world, now);
            let object = version_b();
            let answer = offer(world, &object[..half()]);
            world.history.pool.clear();
            let starved = matches!(answer, Some((Err(ReceiveError::PoolExhausted), 0)));
            premised(world, starved, STARVED)
        }

        /// Refuses the device's next submit and offers the rest of the
        /// payload. The premise: the fill then holds its whole payload and
        /// has submitted no unit of its one-segment record.
        fn stage_refused(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
            refuse_next(world);
            let object = version_b();
            offer(world, &object[half()..]);
            let received = world.history.fill.as_ref().map(|kept| kept.received());
            let submitted = progress(world).map(|fill| fill.submitted_units);
            let staged = (received, submitted) == (Some(object.len() as u64), Some(0));
            premised(world, staged, STAGED)
        }

        /// Refuses the device's next submit again and runs `receive_rest`.
        /// The premise: the device counts a second scripted refusal, the
        /// one the step's retry of the staged segment met. The run's ending
        /// judges what the step made of it.
        fn retry_refused(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
            refuse_next(world);
            receive_rest(world, now);
            let refused = world.scene.control.refused(Origin::Script) == 2;
            premised(world, refused, RETRY_REFUSED)
        }

        const STARVED_FIRST: [Step; 7] = [
            step("first-half-starved", always, first_half_starved),
            step("fill-first-half", always, receive_first_half),
            step("receive-rest", always, receive_rest),
            step("publish-replacement", fill_written, publish_fill),
            step("qualified-get", active_put, fresh_get),
            step("qualified-read", fresh_decided, fresh_exact_b),
            JUDGE,
        ];

        const CLOSED_FIRST: [Step; 4] = [
            step("first-half-starved", always, first_half_starved),
            step("close-storage", always, close_storage),
            step("fill-first-half", always, receive_first_half),
            JUDGE,
        ];

        const REFUSED_ONCE: [Step; 7] = [
            step("fill-first-half", always, receive_first_half),
            step("stage-refused", always, stage_refused),
            step("receive-rest", always, receive_rest),
            step("publish-replacement", fill_written, publish_fill),
            step("qualified-get", active_put, fresh_get),
            step("qualified-read", fresh_decided, fresh_exact_b),
            JUDGE,
        ];

        const REFUSED_TWICE: [Step; 8] = [
            step("fill-first-half", always, receive_first_half),
            step("stage-refused", always, stage_refused),
            step("retry-refused", always, retry_refused),
            step("receive-rest", always, receive_rest),
            step("publish-replacement", fill_written, publish_fill),
            step("qualified-get", active_put, fresh_get),
            step("qualified-read", fresh_decided, fresh_exact_b),
            JUDGE,
        ];

        /// Refuses the device's next submit and runs `fill_b`, whose receive
        /// takes the whole payload and leaves its one segment staged. The
        /// run's ending judges what the step made of the kept fill.
        fn fill_refused(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
            refuse_next(world);
            fill_b(world, now)
        }

        /// Takes every receive-write buffer, runs `fill_b` under the empty
        /// pool, whose receive takes no byte, and returns the buffers.
        fn fill_starved(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
            let arena = world.scene.buffers.expect("the owner's arena");
            while let Ok(buffer) = arena.acquire(PoolKind::ReceiveWrite) {
                world.history.pool.push(buffer);
            }
            let filled = fill_b(world, now);
            world.history.pool.clear();
            filled
        }

        const FILL_REFUSED: [Step; 3] = [
            step("fill-replacement", always, fill_refused),
            step("publish-replacement", fill_written, publish_fill),
            JUDGE,
        ];

        const FILL_STARVED: [Step; 3] = [
            step("fill-replacement", always, fill_starved),
            step("publish-replacement", fill_written, publish_fill),
            JUDGE,
        ];

        const CLOSED_STAGED: [Step; 5] = [
            step("fill-first-half", always, receive_first_half),
            step("stage-refused", always, stage_refused),
            step("close-storage", always, close_storage),
            step("receive-rest", always, receive_rest),
            JUDGE,
        ];

        static STARVED_THEN_FILLED: History = keyed(
            "k5-open-receives-after-an-empty-pool",
            &STARVED_FIRST,
            &[
                STARVED,
                HALF_RECEIVED,
                REST_RECEIVED,
                "replacement published",
                "qualified exact read",
            ],
            Expect::Pass,
        );

        static CLOSED_UNDER_A_BEGUN_FILL: History = keyed(
            "k5-first-half-refused-closed",
            &CLOSED_FIRST,
            &[STARVED, STORAGE_CLOSED, HALF_RECEIVED],
            Expect::Unsuccessful(HALF_RECEIVED),
        );

        static SUBMIT_REFUSED_ONCE: History = keyed(
            "k5-open-receives-a-submit-refused",
            &REFUSED_ONCE,
            &[
                HALF_RECEIVED,
                STAGED,
                REST_RECEIVED,
                "replacement published",
                "qualified exact read",
            ],
            Expect::Pass,
        );

        static SUBMIT_REFUSED_TWICE: History = keyed(
            "k5-open-receives-a-retry-refused",
            &REFUSED_TWICE,
            &[
                HALF_RECEIVED,
                STAGED,
                RETRY_REFUSED,
                REST_RECEIVED,
                "replacement published",
                "qualified exact read",
            ],
            Expect::Pass,
        );

        static CLOSED_OVER_A_STAGED_SEGMENT: History = keyed(
            "k5-rest-refused-closed",
            &CLOSED_STAGED,
            &[HALF_RECEIVED, STAGED, STORAGE_CLOSED, REST_RECEIVED],
            Expect::Unsuccessful(REST_RECEIVED),
        );

        static FILL_OVER_A_STAGED_SEGMENT: History = keyed(
            "k1-fill-a-submit-refused",
            &FILL_REFUSED,
            FILLED,
            Expect::Unsuccessful("replacement filled"),
        );

        static FILL_UNDER_AN_EMPTY_POOL: History = keyed(
            "k1-fill-under-an-empty-pool",
            &FILL_STARVED,
            FILLED,
            Expect::Unsuccessful("replacement filled"),
        );

        /// A first receive refused for an empty buffer pool repeats the
        /// step, and the fill completes once the pool has a buffer.
        #[test]
        fn a_first_half_refused_for_a_buffer_is_offered_again() {
            ends_as_it_declares(&STARVED_THEN_FILLED);
        }

        /// A first receive the closed storage refuses ends the run
        /// unsuccessful under the step's witness: the storage refuses every
        /// later offer too.
        #[test]
        fn a_first_half_refused_for_good_ends_the_run_unsuccessful() {
            ends_as_it_declares(&CLOSED_UNDER_A_BEGUN_FILL);
        }

        /// A submit refused inside the receive that takes the last byte
        /// leaves a segment staged; the step submits it with an empty input
        /// before it marks, so the fill's write completes and it publishes.
        #[test]
        fn a_segment_staged_by_the_last_receive_is_submitted_before_the_step_marks() {
            ends_as_it_declares(&SUBMIT_REFUSED_ONCE);
        }

        /// A retry of the staged segment that the device refuses for a full
        /// queue repeats the step.
        #[test]
        fn a_refused_retry_of_the_staged_segment_is_offered_again() {
            ends_as_it_declares(&SUBMIT_REFUSED_TWICE);
        }

        /// A retry the closed storage refuses ends the run unsuccessful
        /// under the step's witness.
        #[test]
        fn a_retry_refused_for_good_ends_the_run_unsuccessful() {
            ends_as_it_declares(&CLOSED_OVER_A_STAGED_SEGMENT);
        }

        /// The one-step fill ends the run unsuccessful under its witness
        /// when a refused submit left its segment staged: no later step of a
        /// history offers that fill an input, so its write would never
        /// complete and the run would wait to a limit.
        #[test]
        fn a_fill_step_that_left_a_segment_staged_ends_the_run_unsuccessful() {
            ends_as_it_declares(&FILL_OVER_A_STAGED_SEGMENT);
        }

        /// The one-step fill ends the run unsuccessful under its witness
        /// when a refused receive left part of the payload untaken.
        #[test]
        fn a_fill_step_that_took_part_of_its_payload_ends_the_run_unsuccessful() {
            ends_as_it_declares(&FILL_UNDER_AN_EMPTY_POOL);
        }

        /// `lifts` holds for `PoolExhausted` and `TableFull`, and for no
        /// other refusal of a receive.
        #[test]
        fn a_refusal_lifts_only_for_a_buffer_or_a_busy_table() {
            assert!(lifts(&ReceiveError::PoolExhausted));
            assert!(lifts(&ReceiveError::TableFull));
            for refusal in [
                ReceiveError::LengthExceeded,
                ReceiveError::Closed,
                ReceiveError::Bootstrapping,
                ReceiveError::Lost,
                ReceiveError::Revoked,
                ReceiveError::ForeignVolume,
                ReceiveError::Refused(crate::storage::device::Refusal::Stopped),
                ReceiveError::Budget(crate::storage::BudgetShort {
                    dimension: crate::storage::BudgetDimension::Operations,
                }),
            ] {
                assert!(!lifts(&refusal), "{refusal:?}");
            }
        }
    }

    /// A device log holds a failed write ahead of written ones only when
    /// the device moved no byte for the first write, moved bytes for each
    /// other write, of which there is one or more, and delivered the first
    /// write's terminal ahead of each of theirs: each clause alone refuses
    /// one log.
    #[test]
    fn a_device_log_holds_a_failed_write_ahead_of_the_written_ones() {
        use super::{CommandToken, DiskEvent, failed_ahead_of_written};
        let [failed, written, last] = [1, 2, 3].map(CommandToken::from_raw);
        let moved = |token, len| DiskEvent::Executed {
            token,
            offset: 0,
            len,
        };
        let ahead = [
            DiskEvent::Delivered(failed),
            moved(written, 4096),
            DiskEvent::Delivered(written),
            moved(last, 512),
            DiskEvent::Delivered(last),
        ];
        assert!(failed_ahead_of_written(&ahead, &[failed, written, last]));
        assert!(failed_ahead_of_written(&ahead[..3], &[failed, written]));
        assert!(
            !failed_ahead_of_written(&ahead[..1], &[failed]),
            "a fill of one write read as holding a written write"
        );
        assert!(
            !failed_ahead_of_written(&ahead, &[]),
            "a fill of no write read as holding a failed write"
        );
        let mut executed = vec![moved(failed, 4096)];
        executed.extend(ahead);
        assert!(
            !failed_ahead_of_written(&executed, &[failed, written, last]),
            "a first write whose bytes moved read as failed"
        );
        let mut unmoved = ahead;
        unmoved[3] = moved(last, 0);
        assert!(
            !failed_ahead_of_written(&unmoved, &[failed, written, last]),
            "a write that moved no byte read as written"
        );
        assert!(
            !failed_ahead_of_written(&ahead[1..], &[failed, written, last]),
            "a first write with no terminal delivered read as failed ahead"
        );
        assert!(
            !failed_ahead_of_written(&ahead[..4], &[failed, written, last]),
            "a written write with no terminal delivered read as delivered"
        );
        let mut behind = ahead;
        behind.swap(0, 2);
        assert!(
            !failed_ahead_of_written(&behind, &[failed, written, last]),
            "a failed terminal behind a written one read as ahead of it"
        );
    }

    #[test]
    fn a_receive_is_admitted_by_any_ok_answer_or_any_byte_taken() {
        use super::admitted;
        use crate::storage::ReceiveError;
        assert!(
            admitted(&Ok(0), 0),
            "an Ok answer that took no byte read as a refusal"
        );
        assert!(admitted(&Ok(1), 0));
        assert!(admitted(&Ok(0), 1));
        assert!(admitted(&Err(ReceiveError::Closed), 1));
        assert!(!admitted(&Err(ReceiveError::Closed), 0));
        assert!(!admitted(&Err(ReceiveError::Lost), 0));
    }
}
