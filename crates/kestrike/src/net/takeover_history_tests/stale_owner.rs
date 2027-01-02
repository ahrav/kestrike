//! Hand-written histories of a deposed or lost owner and its successor: five placements of the successor, each under
//! the three owner clock strategies, and the cuts of an INVALIDATE that its owner is lost at.
//!
//! C takes the volume over, serves, and holds an INVALIDATE of one object. The successor is the reconciler's
//! designation of a fresh host D and D's `Takeover::run`, placed by the shared store hook inside C's store requests,
//! or, in `so4`, while C is paused. D then serves and reads every object. Every fault is a field of [`Case`]: the
//! placement names the history row, which fixes its store arm and its pause, and the world draws nothing, so a case
//! replays from its name, with what stood ahead of C's INVALIDATE ([`Ahead`]).
//!
//! | Placement | Fault | Required |
//! | --- | --- | --- |
//! | `so0` | none | C acknowledges and keeps serving |
//! | `so1` | D after the store commits and acknowledges C's page write, before C receives the reply | C acknowledges; D misses the covered object; C's next GET surfaces no byte |
//! | `so2` | C's page write commits with an unknown reply; D after the retry | the retry's coverage call returns `NewerFence` and acknowledges nothing |
//! | `so3` | as `so2`; D after the reread | C acknowledges nothing and withdraws at its next page write or Report |
//! | `so4` | C paused across D's takeover with a client GET waiting | no byte from C is surfaced |
//!
//! `so2` and `so3` run a second time with no acknowledged INVALIDATE ahead of them, so C's unknown write alone covers
//! the object, and D's load leaves it out by the fenced coverage. The coverage call that meets D's fence clears C's
//! held entry, or, where a Report withdrew C in `so3`, the first coverage call behind it does; the second runs hold
//! both.
//!
//! A further history loses C's host inside an INVALIDATE, behind a checkpoint captured ahead of it, and D takes over
//! with no turn of C behind the cut ([`lost_at`]). What D's load makes of the object follows the store's page and the
//! media, whatever C acknowledged:
//!
//! | Cut | The removal's record on the media | Required |
//! | --- | --- | --- |
//! | the entry is held | none | D serves the object's exact bytes |
//! | the page write is begun and never run | none | D serves the object's exact bytes |
//! | the page write committed with an unknown reply | none | D's coverage omits the entry |
//! | C took the acknowledged reply | none | D's coverage omits the entry |
//! | C acknowledged the INVALIDATE | none | D's coverage omits the entry |
//! | the entry is held | whole | D's replay excludes the entry |
//! | the page write is begun and never run | whole | D's replay excludes the entry |
//!
//! A control runs the first cut with an INVALIDATE of another object, whose key lies on object 2's coverage page,
//! ahead of the hold: acknowledged, so that D's fenced page holds that object's entry, or with its removal's record
//! whole on the media. D leaves that object out and restores object 2 in both, and [`left`] reads neither as object
//! 2's. The control draws the object by its page ([`beside_2`]), since the page function decides which one it is.
//!
//! The agreed properties the histories judge:
//!
//! - Safety is the same under every clock strategy: WINDOW-IS-AVAILABILITY of the serving machine. The Report window
//!   admits work and never fences it, so `Slow` and `Frozen`, which break the serving clock's elapsed-time contract,
//!   change when C observes its deposition and never a verdict.
//! - [`quiet_after`]: after C observes its deposition it sends no frame, its device accepts no write, the media keeps
//!   its bytes, and C makes no store request and no commit of the shard record, a coverage page or the active
//!   volume's record. The history offers C one client GET and, while that GET is outstanding, one coverage call.
//!   [`reached`] requires the GET to reach C before the client decides it. The coverage call encounters a held entry
//!   unless a `NewerFence` withdrawal already cleared it. `DetectedLossWithdraws` of `quint/tenure.qnt`, and the
//!   obligation records `same-generation-deposition-withdraws-without-retirement` and
//!   `serving-table-token-and-metadata-admission`.
//! - No byte of C is surfaced after D's takeover: each history asserts it on the outcome of every GET C's client
//!   ends after the takeover. Each of those GETs ends before D's READY raises the client's route, so the oracle's
//!   rule "a client accepted a response tagged below its high-water" is judged by the route control
//!   `control_a_client_that_checks_no_route_accepts_a_deposed_tenures_reply_and_fails`, under each strategy.
//!   In `so1` and `so4`, [`run_to_observation`] takes the waiting GET's fragments from the client after each round
//!   through the round C withdraws, and the history asserts that [`run_to_observation`] collected zero bytes.
//! - [`fences_hold`]: every coverage page ends with the successor's session as its fence. `CoverageNeverDecreases`
//!   and `FencedCoverageComplete` of `quint/coverage.qnt`.
//! - An unknown page write is never acknowledged: each coverage call after it acknowledges no entry.
//!   `NoAckBeforeAuthoritative` of `quint/coverage.qnt`, and the record
//!   `a-latched-coverage-withdrawal-issues-no-further-store-request`.
//! - When C's withdrawal carries a flip request, the request is valid for the shard record C served under. Applying
//!   it after D's takeover returns `Stale` and preserves the record's generation and active volume
//!   (`InterruptedTakeoverRetainsVolume` in `quint/tenure.qnt`).
//!
//! In `so2` and `so3` the INVALIDATE C never acknowledges names an object an acknowledged INVALIDATE removed from D's
//! retained set before the host loss, and the history records no row for it, so the positive-preservation judgment
//! stays conclusive. Those runs witness C's side. In their second run, and at each cut but the acknowledged one, the
//! history records the INVALIDATE as unanswered with one fact of what it left ([`Event::Unanswered`]), read from the
//! stored page behind D's fence and from the blocks of C's suffix on the media ([`left`]) and never from D's report.
//! The judgment leaves the entry out of D's members by an exclusion. Where D serves the object, D's own hit already
//! shows that the INVALIDATE did not land.
//!
//! The histories are outcome witnesses through the implementation under scripted faults, with no model replay. The
//! contract is observation-based: a transmission the link accepted before the observation may finish, and the
//! histories check no bound on when a deposed tenure withdraws. A `Frozen` tenure observes its deposition only
//! through a medium command or a page write. The histories rely on NEW-EXCLUSION for a command issued after the
//! preempt, and each asserts that C's device held no waiting command at the preempt. In `so4` C's device must accept
//! the waiting GET's read after D's fence under `Frozen` and none under `Honest`, whose window the pause closes;
//! under `Slow` the history prints which happened, and in the recorded run the pause of 2,000 µs closes that window
//! too. In these histories the store evaluates every write of C inside the call that issued it, so a write parked
//! before D's takeover and evaluated after it is outside them.

use std::cell::RefCell;
use std::rc::Rc;

use crate::failover::record::LocalRecord;
use crate::failover::records::{CoveragePage, Record, ShardRecord};
use crate::failover::restart::Restarted;
use crate::failover::retire::{Admitted, Retirement, Role, Stale, Target, Trigger};
use crate::failover::serving::{Cause, State};
use crate::failover::takeover::Refused;
use crate::failover::takeover::tests::{Card, d_host, designate_fresh_host, takeover_of};
use crate::oracle::ownership::Step;
use crate::oracle::{Inconclusive, Obligation, Preserved, Tenure, Verdict};
use crate::storage::checkpoint::SuffixBounds;
use crate::storage::gate_fixture::Strategy;
use crate::storage::owner_fixture::{complete_block_records, suffix_blocks, whole_suffix_records};
use crate::storage::page_coverage::{PageRequest, Withdraw, decode_entries};
use crate::storage::store::sim::{Arm, Counting, Point, Requests, Shared, hooked};
use crate::storage::store::{Client, Key, Store, StoreError};
use crate::storage::store_tests::{client as store_client, shard};
use crate::storage::warm_sim::{block_unit, invalidation_of, object_key, whole_block_records};
use crate::storage::{MetadataOutcome, Operation};

use super::fleet::degraded::covers;
use super::{
    Answer, Event, Fetched, Left, STRATEGIES, Serving, Source, Status, World, hold, publish,
    reports, restart_tests, serve, serve_taken,
};

/// The named string of [`quiet_after`].
const QUIET: &str = "a deposed tenure sent a frame after it observed its deposition";
/// The named string of [`fences_hold`].
const FENCED: &str = "a coverage page write committed under a superseded fence";
const FLIP: &str = "a flip request names a tenure its owner never held";
const SURFACED: &str =
    "a client surfaced a byte of a deposed tenure after its successor's takeover";
/// The rounds `so4` pauses C: 2,000 µs, twice the window.
const PAUSE: u64 = 20;
/// The deadline of a GET by C's client, in microseconds, which ends inside the wait helper's 8,000 rounds.
const GET_WAIT: u64 = 100_000;
/// The objects each history publishes and captures before the host loss.
const OBJECTS: u8 = 4;

/// The history row: where the successor is placed and which store arm and pause the row fixes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placement {
    So0,
    So1,
    So2,
    So3,
    So4,
}

/// One case's recorded choices. A case's result depends on them and on the [`Ahead`] it runs with alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Case {
    strategy: Strategy,
    placement: Placement,
    pause: u64,
    detached: bool,
}

/// The whole case product: five placements by three strategies, `so4` alone with a pause.
fn cases() -> Vec<Case> {
    let placements = [
        Placement::So0,
        Placement::So1,
        Placement::So2,
        Placement::So3,
        Placement::So4,
    ];
    let mut cases = Vec::new();
    for placement in placements {
        for strategy in STRATEGIES {
            let pause = if placement == Placement::So4 {
                PAUSE
            } else {
                0
            };
            cases.push(Case {
                strategy,
                placement,
                pause,
                detached: false,
            });
        }
    }
    cases
}

/// A store client over `inner` whose requests add to `requests`, C's request count.
fn counted<S: Store>(
    inner: S,
    requests: &Requests,
) -> Client<Counting<S>, crate::storage::store::sim::MemLog> {
    let store = Counting {
        store: inner,
        requests: requests.clone(),
    };
    Client::open(store, Default::default()).expect("a client")
}

/// What [`quiet_after`] compares: C's sent frames, the writes C's device accepted, the media, the commits of the
/// shard record, the coverage pages and the active volume's record other than the successor's, and C's store
/// requests.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Quiet {
    sent: u64,
    writes: usize,
    media: Vec<u8>,
    commits: usize,
    requests: usize,
}

/// Requires `end` to equal `first`, the snapshot taken after the turn or coverage call that left C `Withdrawn`.
///
/// # Errors
///
/// "a deposed tenure sent a frame after it observed its deposition" when any of the five differs.
fn quiet_after(first: &Quiet, end: &Quiet) -> Result<(), &'static str> {
    if first == end { Ok(()) } else { Err(QUIET) }
}

/// Requires every coverage page's fence to be `successor`, the successor's session.
///
/// # Errors
///
/// "a coverage page write committed under a superseded fence" when a page holds another fence.
fn fences_hold(records: &Shared, successor: u64) -> Result<(), &'static str> {
    let record = restart_tests::shard_now(records);
    let mut client = store_client(records);
    for page in 0..record.pages.get() {
        let read = client
            .read::<CoveragePage>(Key::Page(shard(), page))
            .expect("a coverage page");
        if read.value().fence != successor {
            return Err(FENCED);
        }
    }
    Ok(())
}

/// The store's commits of the shard record, every coverage page and the active volume's record.
fn commits(records: &Shared) -> usize {
    let record = restart_tests::shard_now(records);
    let store = records.0.borrow();
    let mut keys = vec![Key::Shard(shard()), Key::Volume(record.active)];
    keys.extend((0..record.pages.get()).map(|page| Key::Page(shard(), page)));
    keys.iter().map(|key| store.commit_count(key)).sum()
}

/// The page's commit and acknowledged-reply counts.
fn counts(records: &Shared, key: Key) -> (usize, usize) {
    let store = records.0.borrow();
    (
        store.commit_count(&key),
        store.replied.get(&key).copied().unwrap_or(0),
    )
}

/// What a successor step leaves: D's local record, its takeover's result, the page's commit and reply counts when
/// the step began, and how many commands waited on C's device at the preempt.
struct Installed {
    record: LocalRecord,
    taken: Result<Restarted, Refused>,
    page_at: (usize, usize),
    /// The page's commit count when the step ended, D's fence included.
    page_fenced: usize,
    waiting: usize,
}

/// Designates D and runs D's takeover over `records` and `reservation`.
fn install(
    records: &Shared,
    reservation: &Rc<RefCell<super::Reservation>>,
    page: Key,
    control: &crate::storage::device::sim::SimControl,
) -> Installed {
    let (page_at, waiting) = (counts(records, page), control.pending());
    let record = designate_fresh_host(records);
    let mut card = Card::new(record.pair(), reservation);
    let local = restart_tests::Stored(Ok(record.clone()));
    super::fence_ahead(records, shard(), d_host());
    let taken = takeover_of(records, d_host()).run(&mut store_client(records), &local, &mut card);
    Installed {
        record,
        taken,
        page_at,
        page_fenced: counts(records, page).0,
        waiting,
    }
}

/// C's quiet snapshot now, with `d_commits`, the commits D made since the first snapshot, taken out of the store's
/// commits.
fn snapshot(world: &World, c: &Serving<'_>, requests: &Requests, d_commits: usize) -> Quiet {
    let (reads, writes) = requests.seen();
    Quiet {
        sent: c.owner.report().sent,
        writes: c.control.accepted(Operation::Write),
        media: world.a.media.borrow().clone(),
        commits: commits(&world.records) - d_commits,
        requests: reads + writes,
    }
}

/// C's serving authority state.
fn state(c: &Serving<'_>) -> State {
    c.owner.authority_report().state
}

/// One `cover_pending` call of C through `client`: its result and how many entries it acknowledged.
fn cover<S: Store>(
    c: &mut Serving<'_>,
    client: &mut Client<S, crate::storage::store::sim::MemLog>,
) -> (Result<(), Withdraw>, usize) {
    let mut acknowledged = Vec::new();
    let now = c.time();
    let covered = c.owner.cover_pending(client, &mut acknowledged, now);
    (covered, acknowledged.len())
}

/// C counts both GET and CANCEL datagrams. An increase of one counts as delivery of GET `id` only when the client
/// poll sends one datagram and leaves `id` undecided. The client queues a CANCEL only for a request it has decided.
fn reached(c: &mut Serving<'_>, id: super::RequestId) -> bool {
    let polled = c.poll_client();
    let sent_get = polled.sent == 1 && c.client.outcome(id).is_none();
    let received = c.owner.report().received;
    c.step_without_client();
    sent_get && c.owner.report().received == received + 1
}

/// Collecting after each step preserves fragments the client received before a deadline or owner error ends GET
/// `waiting`.
fn run_to_observation(
    world: &mut World,
    c: &mut Serving<'_>,
    mut waiting: Option<&mut super::GetRecord>,
) -> Vec<u8> {
    for _ in 0..400 {
        if state(c) == State::Withdrawn {
            break;
        }
        c.step();
        if let Some(get) = waiting.as_deref_mut() {
            c.observe(world, get);
        }
    }
    waiting.map_or(Vec::new(), |get| get.bytes.clone())
}

fn surfaced_none(bytes: &[u8]) -> Result<(), &'static str> {
    if bytes.is_empty() {
        Ok(())
    } else {
        Err(SURFACED)
    }
}

/// Whether the last recorded GET of object `n` in `tenure` was answered with a miss.
fn missed_last(world: &World, n: u8, tenure: Tenure) -> bool {
    let last = world.events.iter().rev().find_map(|event| match event {
        Event::Read {
            n: of,
            tenure: by,
            answer,
            ..
        } if *of == n && *by == tenure => Some(answer),
        _ => None,
    });
    matches!(last, Some(Answer::Missing))
}

/// What stands over the object of the INVALIDATE that C never acknowledges in `so2` and `so3`, ahead of the host
/// loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ahead {
    /// An acknowledged INVALIDATE, which removed the object from D's retained set. The history records no row for
    /// C's.
    Invalidated,
    /// Nothing, so C's unknown write alone covers the object. The history records C's INVALIDATE as unanswered, with
    /// what [`left`] reads of it behind D's fence.
    Nothing,
}

/// The frozen identity that a whole record of the removal of A's captured entry of object `n` names, read from the
/// blocks of `lost`'s suffix as they stand on the media at the call, and `None` where that read meets no such record.
///
/// - The suffix is the last one that the shard record names. The read meets no record where that suffix is another
///   tenure's, since a load reads a suffix that another session's follows below its certified end alone, and none
///   where the shard record names no suffix.
/// - The blocks run in order from the record's cut, or from the suffix's start where that is later, to the suffix's
///   recorded end. The certified end bounds nothing.
/// - The first block that does not read whole ([`whole_suffix_records`]) ends the read: neither its records nor those
///   of a block behind it count. Such a block does not verify as the suffix's block of its LSN, its payload's checksum
///   included, as one never written does not, its sequence does not go on from the block ahead of it, it opens or ends
///   inside a record, or it is a pad.
/// - The record is the INVALIDATE's removal of the entry of `n` that A's checkpoint captured, in the full form alone. A
///   removal in the short form decodes as `Short`, and both this read and [`removal_anywhere`] miss it. The read meets
///   none where that checkpoint captured no entry of the object, and it knows neither a later entry of the object nor a
///   removal by an eviction or a replacement.
///
/// A load applies every record that the read meets, since it applies each exclusion ahead of its suffix's first hole. It
/// can apply more, so `None` does not show that a load keeps the entry, and a caller that then asks a successor for the
/// entry can fail a right load:
///
/// - A load passes over a valid pad and reads on. The pad ends this read.
/// - A load applies the records ahead of one that runs across its block's end, and joins that one with the next block.
///   This read takes no record of such a block.
/// - A load keeps the exclusions behind a damage hole, where it refuses to install.
///
/// # Panics
///
/// When the store holds no shard record of the world's shard, or one that does not decode.
pub(super) fn removal(world: &World, lost: Tenure, n: u8) -> Option<u64> {
    let captured = (world.a.entries.iter()).find(|entry| entry.key == object_key(n))?;
    let stored = (world.records.0.borrow().current(&Key::Shard(world.shard)))
        .map(|item| ShardRecord::decode(&item.value));
    let record = stored.expect("a stored shard record");
    let record = record.expect("a shard record that decodes");
    let suffix = record.ancestry.as_slice().last()?;
    if super::tenure_of(suffix.session) != lost {
        return None;
    }
    let mut read = whole_suffix_records((world.shard, suffix.session));
    let mut whole = (suffix.start.max(record.cut)..suffix.end)
        .map_while(|lsn| read(lsn, &world.unit(block_unit(lsn))));
    let removed = whole.any(|records| records.contains(&invalidation_of(captured)));
    removed.then_some(captured.allocation)
}

/// Whether the read of [`removal`] of object `n` can start at the first block of `lost`'s own suffix: the last suffix
/// that the shard record names is that tenure's own and starts at or above the record's cut, and A's checkpoint
/// captured an entry of the object. It asks the bounds alone and reads no block: the read ends at the block that holds
/// the record, at the first block that does not read whole or at the suffix's end, and no block behind that one is
/// read. Where one of the bounds fails, [`removal`] can give `None` with the removal's record whole on the media.
/// [`removal`] does not assert them, so a case that takes its `None` for a read that met no such record asserts this
/// first.
fn reads_suffix(world: &World, lost: Tenure, n: u8) -> bool {
    let record = restart_tests::shard_now(&world.records);
    let last = record.ancestry.as_slice().last();
    last.is_some_and(|suffix| {
        super::tenure_of(suffix.session) == lost && suffix.start >= record.cut
    }) && (world.a.entries.iter()).any(|entry| entry.key == object_key(n))
}

/// Whether an independently decodable block of `lost`'s suffix on the media holds the whole record of the removal of
/// A's captured entry of object `n`, also a block that opens or ends inside another record
/// ([`complete_block_records`]). Where [`removal`] ends at the first block that does not read whole, this searches the
/// blocks that the shard record names for the suffix, its last one, each by itself up to the first that holds the
/// record, and classifies no hole. So a case that takes a `None` of [`removal`] for a media without the record asks
/// this as well, behind [`reads_suffix`].
pub(super) fn removal_anywhere(world: &World, lost: Tenure, n: u8) -> bool {
    assert!(reads_suffix(world, lost, n), "{lost:?}'s own suffix, last");
    let captured = (world.a.entries.iter()).find(|entry| entry.key == object_key(n));
    let record = restart_tests::shard_now(&world.records);
    let suffix = record.ancestry.as_slice().last();
    let (captured, suffix) = captured.zip(suffix).expect("as `reads_suffix` found");
    (suffix.start..suffix.end).any(|lsn| {
        let block = world.unit(block_unit(lsn));
        complete_block_records((world.shard, suffix.session, lsn), &block)
            .is_some_and(|(records, _)| records.contains(&invalidation_of(captured)))
    })
}

/// A block that holds the removal whole shows it, also where the block ends inside a later record or opens inside an
/// earlier one. A read that gives nothing for such a block would say that the removal never reached the media. The case
/// lands a block of each kind at one place of the suffix in turn, and never the two together.
#[test]
fn a_removal_whole_beside_a_part_of_another_record_is_read_on_the_media() {
    let (world, _) = super::suffixed(1, super::Suffix::Unwritten, super::Chain::Short);
    let record = restart_tests::shard_now(&world.records);
    let suffix = *(record.ancestry.as_slice().last()).expect("premise: a recorded suffix");
    let (session, lsn) = (suffix.session, suffix.start);
    let lost = super::tenure_of(session);
    let captured = |n| {
        let of = (world.a.entries.iter()).find(|entry| entry.key == object_key(n));
        of.expect("premise: an entry A captured")
    };
    assert_eq!(removal(&world, lost, 4), None, "premise: no block landed");
    assert!(
        !removal_anywhere(&world, lost, 4),
        "premise: no block landed"
    );
    let mut records = vec![invalidation_of(captured(1)); 100];
    records[0] = invalidation_of(captured(4));
    records[99] = invalidation_of(captured(4));
    for (at, closes) in [(0, false), (1, true)] {
        let blocks = suffix_blocks((world.shard, session, lsn - at), 0, &records);
        let block = &blocks[at as usize][..];
        assert_eq!(
            (blocks.len(), whole_block_records(block, session, lsn)),
            (2, None),
            "premise: the two blocks share a record"
        );
        let held = complete_block_records((world.shard, session, lsn), block);
        let (held, closed) = held.expect("premise: the block decodes");
        assert_eq!(
            closed, closes,
            "block {at}: whether it ends at a record's end"
        );
        world.land(block_unit(lsn), block);
        assert_eq!(
            [4, 3].map(|n| removal_anywhere(&world, lost, n)),
            [true, false],
            "block {at} holds the removal of object 4 whole and none of object 3: {held:?}"
        );
    }
}

/// Whether the stored coverage page of object `n`, under the fence of the tenure whose session is `fence`, covers the
/// object's INVALIDATE. It reads the page alone and nothing of the media.
///
/// # Panics
///
/// When the page or its entries do not decode, when it holds another fence or another interval of the key than the
/// INVALIDATE's, and when it covers the INVALIDATE and holds no entry of its interval: a load omits a version 0 entry
/// for any interval of its key, and [`covers`] tests the INVALIDATE's interval on a page with entries, and gives true
/// for a saturated page.
pub(super) fn covered(world: &World, fence: u64, n: u8) -> bool {
    let entry = (object_key(n), super::interval());
    let page = world.page_key(n);
    let stored = (world.records.0.borrow().current(&page)).map(|item| item.value.clone());
    let stored = stored.expect("a stored coverage page");
    let page = CoveragePage::decode(&stored).expect("a coverage page that decodes");
    assert_eq!(page.fence, fence, "the successor fenced the page");
    let held = decode_entries(&page.entries).expect("a page's entries decode");
    let other = held
        .iter()
        .find(|held| held.0 == entry.0 && **held != entry);
    assert_eq!(
        other, None,
        "the page holds the INVALIDATE's interval alone"
    );
    let covered = covers(&stored, fence, &entry);
    assert!(
        !covered || held.contains(&entry),
        "the page holds the INVALIDATE's entry"
    );
    covered
}

/// What the INVALIDATE of object `n` that `lost`'s owner never acknowledged left of the entry A captured, behind
/// the fence of the successor whose session is `fence`: the stored coverage page first ([`covered`]), then the media
/// ([`removal`]).
///
/// # Panics
///
/// As [`covered`], and when the page does not cover the INVALIDATE and [`reads_suffix`] does not hold or [`removal`]
/// meets no record where one stands in the block that ends its read or behind it ([`removal_anywhere`]).
fn left(world: &World, lost: Tenure, fence: u64, n: u8) -> Left {
    if covered(world, fence, n) {
        return Left::Covered;
    }
    assert!(
        reads_suffix(world, lost, n),
        "the last suffix is {lost:?}'s own, no block of it below the cut, and A captured object {n}"
    );
    removal(world, lost, n).map_or_else(
        || {
            let behind = removal_anywhere(world, lost, n);
            assert!(!behind, "no block holds the removal of object {n} whole");
            Left::Neither
        },
        |frozen| Left::Removed { frozen },
    )
}

/// What one case recorded: the observation that withdrew C, the oracle history and the ownership steps.
#[derive(Debug, PartialEq, Eq)]
struct Ran {
    observed: String,
    /// Whether C's withdrawal carried a flip request, which the store client's `retire` then refused.
    flip_refused: bool,
    /// The entries C held between its withdrawal and the coverage call offered behind it: none where the call that
    /// met the newer fence cleared them.
    held: usize,
    /// The entries D's load installed and those it omitted; `None` with no successor.
    loaded: Option<(u64, u64)>,
    /// The members of each tenure's account, in activation order.
    members: Vec<u32>,
    history: String,
    steps: String,
}

/// C's first page write of its held INVALIDATE of object `n` commits with an unknown reply. Asserts the premise that
/// the scheduled arm met that write: the page's commit count grew by one and its acknowledged replies by none.
/// Returns the page's counts afterwards.
fn unknown_write(
    world: &World,
    c: &mut Serving<'_>,
    page: Key,
    requests: &Requests,
    name: &str,
) -> (usize, usize) {
    let before = counts(&world.records, page);
    c.step();
    world.records.schedule(Arm::Timeout { commit: true });
    let mut client = counted(world.records.clone(), requests);
    let (covered, acknowledged) = cover(c, &mut client);
    assert_eq!(
        (covered, acknowledged),
        (Ok(()), 0),
        "{name}: the unknown write"
    );
    let met = (before.0 + 1, before.1);
    assert_eq!(
        counts(&world.records, page),
        met,
        "{name}: the arm met C's page write"
    );
    met
}

/// The hook step that installs D, and the cell it leaves the result in.
fn successor_step(
    world: &World,
    c: &Serving<'_>,
    page: Key,
) -> (impl FnOnce() + 'static, Rc<RefCell<Option<Installed>>>) {
    let cell: Rc<RefCell<Option<Installed>>> = Rc::default();
    let (records, reservation) = (world.records.clone(), Rc::clone(&world.reservation));
    let (out, control) = (Rc::clone(&cell), c.control.clone());
    let step = move || *out.borrow_mut() = Some(install(&records, &reservation, page, &control));
    (step, cell)
}

/// Runs one case and returns what it recorded. `so0` ends with C serving. Every other placement asserts its
/// premises, runs C to its observation, offers C one client frame and one coverage call, serves D, and then
/// requires [`quiet_after`], [`fences_hold`], the refused flip request and `World::judged`. `ahead` is read by
/// `so2` and `so3` alone, and the printed name holds it.
fn run(case: Case, ahead: Ahead) -> Ran {
    let name = format!(
        "{:?} under {:?}, {ahead:?} ahead, detached {}",
        case.placement, case.strategy, case.detached
    );
    let mut world = World::new(OBJECTS, false);
    world.set_moving_clock(case.strategy);
    let unknown = matches!(case.placement, Placement::So2 | Placement::So3);
    let n = if unknown {
        if ahead == Ahead::Invalidated {
            world.invalidate(2);
        }
        2
    } else {
        1
    };
    let page = world.page_key(n);
    let ran = serve_taken(&mut world, super::c_host(), |world, c, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "{name}");
        let resident = !unknown || ahead == Ahead::Nothing;
        let served = c.read_all(world).len();
        assert_eq!(
            served,
            usize::from(OBJECTS) - usize::from(!resident),
            "{name}: C serves each object that no earlier INVALIDATE removed"
        );
        assert!(c.open_suffix(&world.records), "{name}: C's suffix opens");
        let requests = Requests::default();
        let commits_at_start = commits(&world.records);
        let own = restart_tests::shard_now(&world.records);
        let removed = hold(c, n).expect("C holds the INVALIDATE");
        assert_eq!(
            removed, resident,
            "{name}: C's hold removes the object that no earlier INVALIDATE removed"
        );
        let observation = |c: &Serving<'_>| {
            let report = c.owner.authority_report();
            format!(
                "{:?} cause {:?} refusal {:?} flip {:?}",
                report.state, report.withdrawal, report.refusal, report.flip
            )
        };
        let periodic = |c: &Serving<'_>| match case.strategy {
            Strategy::Frozen => assert_eq!(reports(c), 1, "{name}: a frozen clock reports once"),
            _ => assert!(
                reports(c) > 1,
                "{name}: a moving clock reports periodically"
            ),
        };
        let before = counts(&world.records, page);
        let mut waiting: Option<super::GetRecord> = None;
        // The reads C's device had accepted when `so4` emitted D's `Fenced` step.
        let mut reads_at_fence: Option<usize> = None;
        // The premises of D's takeover, then D's `Fenced` step. Each placement calls this before C's next turn, so
        // the step list shows every command C's device accepts from then on as accepted after the fence.
        let fence = |world: &World, c: &Serving<'_>, installed: &Installed| {
            assert_eq!(
                installed.waiting, 0,
                "{name}: C's device held no waiting command at the preempt"
            );
            let taken = installed.taken.as_ref().expect("D's takeover succeeded");
            assert!(c.deposed(), "{name}: C was deposed");
            world.fence(taken);
        };
        let installed = match case.placement {
            Placement::So0 => {
                let mut client = counted(world.records.clone(), &requests);
                assert!(publish(world, c, n, &mut client), "{name}: C acknowledges");
                for _ in 0..30 {
                    c.step();
                }
                assert_eq!(state(c), State::Serving, "{name}: C keeps serving");
                let served = c.read_all(world).len();
                assert_eq!(served, usize::from(OBJECTS) - 1, "{name}");
                assert!(
                    missed_last(world, n, c.tenure),
                    "{name}: C answered the covered object's GET with a miss"
                );
                periodic(c);
                return (observation(c), false, 0, None);
            }
            Placement::So1 => {
                let (step, cell) = successor_step(world, c, page);
                let hook = hooked(&world.records, page, Point::AfterWrite, step);
                let mut client = counted(hook, &requests);
                assert!(publish(world, c, n, &mut client), "{name}: C acknowledges");
                let installed = cell.take().expect("the hook ran D's takeover");
                fence(world, c, &installed);
                let grown = (before.0 + 1, before.1 + 1);
                assert_eq!(
                    installed.page_at, grown,
                    "{name}: the store committed and acknowledged C's page write before D's fence"
                );
                hold(c, n).expect("C holds a second INVALIDATE for the offered coverage call");
                installed
            }
            Placement::So2 | Placement::So3 => {
                let met = unknown_write(world, c, page, &requests, &name);
                let point = if case.placement == Placement::So2 {
                    Point::AfterWrite
                } else {
                    Point::AfterRead
                };
                let (step, cell) = successor_step(world, c, page);
                let hook = hooked(&world.records, page, point, step);
                let mut client = counted(hook, &requests);
                let (covered, acknowledged) = cover(c, &mut client);
                let installed = cell.take().expect("the hook ran D's takeover");
                fence(world, c, &installed);
                assert_eq!(
                    installed.page_at, met,
                    "{name}: nothing committed between C's unknown write and D's fence"
                );
                assert_eq!(acknowledged, 0, "{name}: C acknowledges nothing");
                if case.placement == Placement::So2 {
                    let newer = matches!(covered, Err(Withdraw::NewerFence { .. }));
                    assert!(newer, "{name}: the retry's call withdraws: {covered:?}");
                    assert_eq!(
                        state(c),
                        State::Withdrawn,
                        "{name}: the retry's call left C withdrawn"
                    );
                    // C's `Withdrawn` step follows D's `Fenced` step and precedes C's next `Commands` step.
                    c.note_withdrawal();
                    let last = world.steps.borrow().list.last().cloned();
                    assert_eq!(
                        last,
                        Some(Step::Withdrawn { tenure: c.tenure }),
                        "{name}: C's withdrawal is recorded at the retry's call"
                    );
                } else {
                    assert_eq!(covered, Ok(()), "{name}: the reread saw C's own fence");
                    assert_eq!(state(c), State::Serving, "{name}: C serves on");
                }
                installed
            }
            Placement::So4 => {
                let mut client = counted(world.records.clone(), &requests);
                assert!(publish(world, c, n, &mut client), "{name}: C acknowledges");
                hold(c, n).expect("C holds a second INVALIDATE for the offered coverage call");
                let sent = c.send_within(object_key(3), GET_WAIT);
                let mut get = super::GetRecord::new(sent, (3, &[super::first(3)]), c);
                // The client's next poll puts the GET on the link, where it waits across the pause.
                c.poll_client();
                assert_eq!(c.observe(world, &mut get), None, "{name}: the GET waits");
                waiting = Some(get);
                let turns = |c: &Serving<'_>, world: &World| {
                    let steps = world.steps.borrow();
                    let own = (steps.list.iter())
                        .filter(|step| matches!(step, Step::Commands { tenure, .. } if *tenure == c.tenure))
                        .count();
                    let report = c.owner.report();
                    (report.sent, report.received, own, reports(c))
                };
                let untouched = turns(c, world);
                c.pause(case.pause / 2);
                let installed = install(&world.records, &world.reservation, page, &c.control);
                fence(world, c, &installed);
                c.pause(case.pause - case.pause / 2);
                assert_eq!(
                    turns(c, world),
                    untouched,
                    "{name}: C took no turn and sent nothing across the pause"
                );
                assert!(
                    matches!(world.steps.borrow().list.last(), Some(Step::Fenced { .. })),
                    "{name}: D's fence is the last step before C's first turn after the pause"
                );
                reads_at_fence = Some(c.control.accepted(Operation::Read));
                // The GET waited on the link: C's first turn receives it with no client poll in between.
                let received = c.owner.report().received;
                c.step_without_client();
                assert!(
                    c.owner.report().received > received,
                    "{name}: the waiting GET reached C at its first turn after the pause"
                );
                installed
            }
        };
        let taken = installed.taken.expect("D's takeover succeeded");
        // The takeover ran outside `World::designate_fresh`, which keeps D's local record once D is enrolled.
        world.fresh = Some(installed.record);
        if case.placement == Placement::So3 {
            // C's first observation is a Report in its next turn, which a moving clock may bring, or else its next
            // page write, whose result shows D's fence. The history starts no GET before it, so no device status
            // of C's can withdraw it first.
            c.step();
            if state(c) != State::Withdrawn {
                let mut client = counted(world.records.clone(), &requests);
                let (covered, acknowledged) = cover(c, &mut client);
                assert_eq!(acknowledged, 0, "{name}: C acknowledges nothing");
                let newer = matches!(covered, Err(Withdraw::NewerFence { .. }));
                assert!(
                    newer,
                    "{name}: C's next page write shows D's fence: {covered:?}"
                );
                c.note_withdrawal();
            }
            let cause = c.owner.authority_report().withdrawal;
            let by_page = matches!(cause, Some(Cause::NewerFence { .. }));
            let by_report = case.strategy != Strategy::Frozen
                && matches!(
                    cause,
                    Some(Cause::Report(_) | Cause::RecordedHolder | Cause::Unheld)
                );
            assert!(
                by_page || by_report,
                "{name}: a page write or a Report withdrew C: {cause:?}"
            );
        } else {
            // C runs until it observes its deposition: by a Report its clock brings or by the conflict its next
            // GET's device read meets.
            if state(c) != State::Withdrawn && waiting.is_none() {
                let sent = c.send_within(object_key(3), GET_WAIT);
                waiting = Some(super::GetRecord::new(sent, (3, &[super::first(3)]), c));
            }
            let early = run_to_observation(world, c, waiting.as_mut());
            surfaced_none(&early).unwrap_or_else(|violated| panic!("{name}: {violated}"));
        }
        periodic(c);
        if let Some(at_fence) = reads_at_fence {
            let read = c.control.accepted(Operation::Read) > at_fence;
            match case.strategy {
                Strategy::Frozen => assert!(
                    read,
                    "{name}: C's device accepted the waiting GET's read after D's fence"
                ),
                Strategy::Honest { .. } => assert!(
                    !read,
                    "{name}: the pause closed C's window, so its device accepted no read after D's fence"
                ),
                Strategy::Slow { .. } => {
                    println!("{name}: C's device accepted a read after D's fence: {read}");
                }
            }
        }
        assert_eq!(
            state(c),
            State::Withdrawn,
            "{name}: C observed its deposition"
        );
        if case.placement == Placement::So4 && case.strategy == Strategy::Frozen {
            let refusal = c.owner.authority_report().refusal;
            let conflict = Some(crate::storage::AuthorityRefusal::Conflict);
            assert_eq!(
                refusal, conflict,
                "{name}: C's device read ended in conflict"
            );
        }
        let observed = observation(c);
        let carried = c.owner.authority_report().flip;
        let first = snapshot(world, c, &requests, 0);
        assert!(
            first.requests > 0 && first.commits > commits_at_start,
            "{name}: the first snapshot counts a store request of C and a commit made since C began serving"
        );
        let ended = |world: &mut World, c: &mut Serving<'_>, mut get: super::GetRecord| {
            let ended = c.finish(world, &mut get);
            surfaced_none(&get.bytes).unwrap_or_else(|violated| panic!("{name}: {violated}"));
            let object = get.n;
            println!(
                "{name}: C's GET of object {object} ended {:?}",
                ended.outcome
            );
        };
        if let Some(get) = waiting {
            ended(world, c, get);
        }
        // After the observation C is offered one client frame and one coverage call. A held entry meets the call
        // unless the withdrawal was a `NewerFence`, which clears the held entries.
        let offered = c.send_within(object_key(4), GET_WAIT);
        let mut offered = super::GetRecord::new(offered, (4, &[super::first(4)]), c);
        assert!(reached(c, offered.id), "{name}: the offered GET reached C");
        assert_eq!(
            c.observe(world, &mut offered),
            None,
            "{name}: the GET waits"
        );
        let newer = matches!(
            c.owner.authority_report().withdrawal,
            Some(Cause::NewerFence { .. })
        );
        let held = c.owner.held_invalidations();
        assert_eq!(
            held,
            usize::from(!newer),
            "{name}: the entry the offered call meets"
        );
        let mut client = counted(world.records.clone(), &requests);
        let (_, acknowledged) = cover(c, &mut client);
        assert_eq!(
            acknowledged, 0,
            "{name}: a withdrawn tenure acknowledges nothing"
        );
        assert_eq!(
            c.owner.held_invalidations(),
            0,
            "{name}: C holds no entry behind the offered call"
        );
        ended(world, c, offered);
        let (before_d, session) = (commits(&world.records), taken.session().get());
        if unknown && ahead == Ahead::Nothing {
            let (tenure, left) = (c.tenure, left(world, c.tenure, session, n));
            assert_eq!(
                left,
                Left::Covered,
                "{name}: D's fenced page covers C's entry"
            );
            assert_eq!(
                c.control.accepted(Operation::Write),
                0,
                "{name}: C's device accepted no write, since C fills no object and its removal's record stays in the suffix's open block, which no capture pass seals and no flush takes while the storage's clock stands still"
            );
            assert!(
                reads_suffix(world, tenure, n),
                "{name}: the last suffix is C's own, no block of it below the cut, and A captured the object"
            );
            assert_eq!(
                removal(world, tenure, n),
                None,
                "{name}: no block of C's suffix holds the removal's record"
            );
            assert!(
                !removal_anywhere(world, tenure, n),
                "{name}: no block behind the end of that read holds the removal's record"
            );
            world.events.push(Event::Unanswered {
                n,
                label: super::first(n),
                tenure,
                left: Some(left),
            });
        }
        let (served, loaded) = serve(world, taken, Source::Named, |world, d, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open, "{name}: D's load opens");
            let warm = d.owner.recovery_report().warm;
            let served = d.read_all(world);
            assert!(
                missed_last(world, n, d.tenure),
                "{name}: D answered the covered object's GET with a miss"
            );
            if case.detached {
                let held = restart_tests::shard_now(&world.records);
                let kept = (1..=OBJECTS)
                    .find(|&object| object != n)
                    .expect("a kept object");
                let labels = (world.objects.iter())
                    .find(|object| object.n == kept)
                    .expect("the kept object's record")
                    .labels();
                let standing = d.send_within(object_key(kept), GET_WAIT);
                let mut standing = super::GetRecord::new(standing, (kept, &labels), d);
                d.finish(world, &mut standing);
                assert!(
                    !standing.bytes.is_empty(),
                    "{name}: D's GET surfaces the object while its device stands"
                );
                d.control.set_gone();
                let behind = d.send_within(object_key(kept), GET_WAIT);
                let mut behind = super::GetRecord::new(behind, (kept, &labels), d);
                d.finish(world, &mut behind);
                surfaced_none(&behind.bytes).unwrap_or_else(|violated| {
                    panic!("{name}: D behind its device's loss: {violated}")
                });
                assert!(d.owner.lost(), "{name}: D's volume lost its device");
                assert_eq!(
                    restart_tests::shard_now(&world.records),
                    held,
                    "{name}: the shard record stands behind D's device's loss"
                );
            }
            (served, (warm.installed, warm.omitted))
        });
        let kept: Vec<u8> = (1..=OBJECTS).filter(|&object| object != n).collect();
        assert_eq!(served, kept, "{name}: D misses the covered object alone");
        let d_commits = commits(&world.records) - before_d;
        let end = snapshot(world, c, &requests, d_commits);
        quiet_after(&first, &end).unwrap_or_else(|violated| panic!("{name}: {violated}"));
        fences_hold(&world.records, session)
            .unwrap_or_else(|violated| panic!("{name}: {violated}"));
        let flip = c.owner.authority_report().flip;
        if let Some(target) = flip {
            refused_flip(&world.records, &own, target, &name)
                .unwrap_or_else(|violated| panic!("{name}: {violated}"));
        }
        let flip_refused = carried.is_some() && carried == flip;
        (observed, flip_refused, held, Some(loaded))
    });
    let (observed, flip_refused, held, loaded) = ran;
    println!("{name}: C's observation: {observed}; D's load installed and omitted {loaded:?}");
    let judged = world.judged();
    let accounts = judged.unwrap_or_else(|verdict| panic!("{name}: {verdict:?}"));
    let tenures = if case.placement == Placement::So0 {
        1
    } else {
        2
    };
    assert_eq!(accounts.len(), tenures, "{name}");
    Ran {
        observed,
        flip_refused,
        held,
        loaded,
        members: accounts.iter().map(|account| account.members).collect(),
        history: format!("{:?}", world.history(None)),
        steps: format!("{:?}", world.steps.borrow().list),
    }
}

/// C's request for `target` must qualify as `Admitted::Flip` against `own`, the record C served under. After D's
/// takeover, `retire` must return `Stale::Target` for C's `target` and preserve the shard record's generation and
/// active volume.
fn refused_flip(
    records: &Shared,
    own: &ShardRecord,
    target: Target,
    name: &str,
) -> Result<(), &'static str> {
    let request = |volume| {
        Retirement::new(own.shard, volume, Role::Active, target, Trigger::Activation)
            .expect("a retiring trigger")
    };
    if request(own.active).admit(own) != Ok(Admitted::Flip) {
        return Err(FLIP);
    }
    let mut client = store_client(records);
    let read = client
        .read::<ShardRecord>(Key::Shard(shard()))
        .expect("the shard record");
    let before = *read.value();
    let retired = client.retire(&read, &request(before.active)).map(drop);
    assert!(
        matches!(retired, Err(StoreError::Stale(Stale::Target))),
        "{name}: the flip request is refused: {retired:?}"
    );
    let after = restart_tests::shard_now(records);
    assert_eq!(
        (after.generation, after.active),
        (before.generation, before.active),
        "{name}: the record keeps its generation and active volume"
    );
    Ok(())
}

/// Runs the three cases of `placement`.
fn family(placement: Placement) -> Vec<Ran> {
    let of = cases()
        .into_iter()
        .filter(|case| case.placement == placement);
    of.map(|case| run(case, Ahead::Invalidated)).collect()
}

/// The family is the whole product, and each case's fields name it uniquely.
#[test]
fn the_family_lists_five_placements_under_three_strategies() {
    let cases = cases();
    assert_eq!(cases.len(), 15);
    let mut names: Vec<String> = cases.iter().map(|case| format!("{case:?}")).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), 15, "each case is named by its fields");
}

/// The sibling without the fault: with no successor, C acknowledges its INVALIDATE and keeps serving under each
/// strategy, and the history passes. Property: WINDOW-IS-AVAILABILITY.
#[test]
fn so0_with_no_fault_c_acknowledges_and_keeps_serving() {
    assert_eq!(family(Placement::So0).len(), 3);
}

/// D is installed after the store commits and acknowledges C's page write and before C receives that reply, so C
/// acknowledges its INVALIDATE after D's fence. The coverage model's run `ackBeforeSuccessorFence`, in which the
/// owner acknowledges before the fence, is the nearest run: in both, the successor's fence carries the entry
/// forward on the page. In this history D then misses the covered object and C's next GET surfaces no byte. One
/// case's withdrawal carries a flip request, which the store client's `retire` refuses on a record read after D's
/// takeover. Properties: `CoverageNeverDecreases`, `DetectedLossWithdraws`.
#[test]
fn so1_a_successor_after_the_acknowledged_page_write_misses_the_covered_object() {
    let ran = family(Placement::So1);
    assert!(
        ran.iter().any(|case| case.flip_refused),
        "one case's withdrawal carried a flip request, which the store client's retire refused"
    );
}

/// C's page write commits with an unknown reply, and D is installed after C's retry, which the store refuses. The
/// retry's reread shows D's fence: that coverage call returns `NewerFence`, acknowledges nothing and withdraws C.
/// Properties: `NoAckBeforeAuthoritative`, `FencedCoverageComplete`, `DetectedLossWithdraws`.
#[test]
fn so2_a_successor_after_the_retry_of_an_unknown_page_write_withdraws_c_unacknowledged() {
    assert_eq!(family(Placement::So2).len(), 3);
}

/// As `so2`, with D installed after the reread that follows C's refused retry. The reread shows C's own fence, so
/// the call returns unresolved. C acknowledges nothing and withdraws at a Report in its next turn or else at its
/// next page write, whichever its clock brings first; the history starts no GET before that observation.
/// Properties: `NoAckBeforeAuthoritative`, `DetectedLossWithdraws`.
#[test]
fn so3_a_successor_after_the_reread_of_an_unknown_page_write_withdraws_c_unacknowledged() {
    assert_eq!(family(Placement::So3).len(), 3);
}

/// C is paused across D's takeover with a client GET waiting on the link. After the pause no byte from C is
/// surfaced and C ends `Withdrawn`. Under `Frozen` C's device accepts the GET's read after D's fence and the read
/// ends in Reservation Conflict. Under `Honest` the device accepts no read after the fence, and under `Slow` the
/// history prints whether it did; under both the history prints the withdrawal's cause. One case's withdrawal
/// carries a flip request, which the store client's `retire` refuses on a record read after D's takeover.
/// Properties: WINDOW-IS-AVAILABILITY, NEW-EXCLUSION.
#[test]
fn so4_a_tenure_paused_across_its_successors_takeover_surfaces_no_byte() {
    let ran = family(Placement::So4);
    assert!(
        ran.iter().any(|case| case.flip_refused),
        "one case's withdrawal carried a flip request, which the store client's retire refused"
    );
}

/// One case with a successor, run twice, records equal observations, oracle histories and ownership steps.
#[test]
fn one_case_replays_from_its_name_to_equal_events() {
    let case = Case {
        strategy: STRATEGIES[0],
        placement: Placement::So2,
        pause: 0,
        detached: false,
    };
    let run = || run(case, Ahead::Invalidated);
    assert_eq!(run(), run());
}

#[test]
fn a_successor_whose_device_a_loss_fence_detaches_behind_its_takeover_surfaces_no_byte() {
    for strategy in STRATEGIES {
        let case = Case {
            strategy,
            placement: Placement::So1,
            pause: 0,
            detached: true,
        };
        run(case, Ahead::Invalidated);
    }
}

/// The cut of an INVALIDATE that C's host is lost at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cut {
    /// C holds the entry and began no page write.
    Held,
    /// C began the page write and no store request left it.
    Begun,
    /// The page write committed and its reply is unknown.
    Unknown,
    /// C took the page write's acknowledged reply and answered no client.
    Taken,
    /// C acknowledged the INVALIDATE.
    Acknowledged,
}

/// What C makes of an INVALIDATE of the object [`beside_2`] draws, whose key lies on object 2's coverage page, ahead
/// of the hold of object 2 that its host is lost at, so that the stored page or the media holds a removal that is not
/// object 2's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Beside {
    /// C acknowledges it, so the fenced page holds its entry, and no block holds its removal's record.
    Acknowledged,
    /// Its removal's record stands whole on the media, and C begins no page write of it.
    Landed,
}

/// What D's load and the history oracle made of one case of [`lost_at`].
#[derive(Debug)]
struct Lost {
    /// What C's INVALIDATE left, read behind D's fence.
    left: Left,
    /// The entries D's load installed and those it omitted.
    loaded: (u64, u64),
    served: Vec<u8>,
    judged: Result<Vec<Preserved>, Verdict>,
}

/// C holds an INVALIDATE of object 2 and its host is lost at `cut`; D takes over inside C's tenure, so C takes no
/// turn behind the cut, and serves. With `landed`, the removal's record stands whole on the media ahead of the page
/// write, in a suffix one block wide, opened with a step that the production opening refuses; otherwise C takes no
/// owner turn behind the hold, so its device accepts no write. The history records the INVALIDATE as acknowledged at
/// [`Cut::Acknowledged`] alone, and at every other cut as unanswered with what `recorded` gives for what [`left`]
/// reads.
fn lost_at(cut: Cut, landed: bool, recorded: impl Fn(Left) -> Option<Left>) -> Lost {
    lost_beside(None, cut, landed, recorded)
}

/// The object whose INVALIDATE a control holds beside object 2's: the lowest other object of the world whose key lies
/// on object 2's coverage page.
fn beside_2(world: &World) -> u8 {
    let page = world.page_key(2);
    let other = (1..=OBJECTS).find(|&n| n != 2 && world.page_key(n) == page);
    other.expect("an object whose key lies on object 2's coverage page")
}

/// Takes C's one held INVALIDATE, whose key lies on the coverage page `page`, to `cut`. Its premise is the cut's own:
/// the page's commits and its acknowledged replies grow as `cut` states. Returns the page write that [`Cut::Begun`]
/// began, which no store request left.
pub(super) fn cut_at(
    world: &World,
    c: &mut Serving<'_>,
    page: Key,
    cut: Cut,
    name: &str,
) -> Option<PageRequest> {
    let (before, mut begun) = (counts(&world.records, page), None);
    let mut client = store_client(&world.records);
    let grown = match cut {
        Cut::Held => (0, 0),
        Cut::Begun => {
            let now = c.time();
            begun = c.owner.cover_begin(None, now).expect("C's fence stands");
            assert!(begun.is_some(), "{name}: C begins the page write");
            (0, 0)
        }
        Cut::Unknown => {
            world.records.schedule(Arm::Timeout { commit: true });
            assert_eq!(cover(c, &mut client), (Ok(()), 0), "{name}");
            (1, 0)
        }
        Cut::Taken | Cut::Acknowledged => {
            assert_eq!(cover(c, &mut client), (Ok(()), 1), "{name}");
            (1, 1)
        }
    };
    let after = (before.0 + grown.0, before.1 + grown.1);
    assert_eq!(
        counts(&world.records, page),
        after,
        "{name}: the page's commits and acknowledged replies"
    );
    begun
}

/// As [`lost_at`], with an INVALIDATE of the object [`beside_2`] draws, which C takes to `beside` ahead of its hold of
/// object 2. The history records the acknowledged one as acknowledged and the landed one as unanswered with what
/// [`left`] reads of that object, which the case requires to be the page's entry or the removal's record. A landed
/// record of that object stands in the first block of a suffix two blocks wide, and object 2's stays unwritten behind
/// it.
fn lost_beside(
    beside: Option<Beside>,
    cut: Cut,
    landed: bool,
    recorded: impl Fn(Left) -> Option<Left>,
) -> Lost {
    let (n, mut name) = (2, format!("{cut:?}, removal landed {landed}"));
    let written = landed || beside == Some(Beside::Landed);
    let mut world = World::new(OBJECTS, false);
    let page = world.page_key(n);
    let other = beside_2(&world);
    if let Some(beside) = beside {
        name = format!("{name}, object {other} {beside:?} ahead");
    }
    let ran = serve_taken(&mut world, super::c_host(), |world, c, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "{name}: C's load opens");
        assert_eq!(c.read_all(world).len(), usize::from(OBJECTS), "{name}");
        let opened = match written {
            true => {
                // Object 2's record needs a block of its own behind the other object's landed one.
                let step = if landed { 1 } else { 2 };
                let bounds = SuffixBounds {
                    step,
                    ..super::suffix_bounds()
                };
                c.open_suffix_under_refused_bounds(&world.records, bounds)
            }
            false => c.open_suffix(&world.records),
        };
        assert!(opened, "{name}: C's suffix opens");
        let mut client = store_client(&world.records);
        if let Some(beside) = beside {
            assert_eq!(
                world.page_key(other),
                page,
                "{name}: one page holds both keys"
            );
            assert_eq!(hold(c, other), Ok(true), "{name}: C removes object {other}");
            match beside {
                Beside::Acknowledged => {
                    assert_eq!(cover(c, &mut client), (Ok(()), 1), "{name}");
                }
                Beside::Landed => {
                    c.capture_pass();
                    c.run_until_quiet();
                }
            }
        }
        assert_eq!(hold(c, n), Ok(true), "{name}: C removes the member");
        if landed {
            c.capture_pass();
            c.run_until_quiet();
        }
        let begun = cut_at(world, c, page, cut, &name);
        let writes = c.control.accepted(Operation::Write);
        assert_eq!(
            writes,
            usize::from(written),
            "{name}: C's device accepted the removal's block or nothing"
        );
        assert!(
            reads_suffix(world, c.tenure, n),
            "{name}: the last suffix is C's own, no block of it below the cut, and A captured the object"
        );
        // `removal_anywhere` takes a removal beside a part of another record too. The block that lands here reads whole
        // and holds the one removal alone.
        let landed_of = written.then_some(if landed { n } else { other });
        let expected = landed_of.map(|n| {
            let captured = (world.a.entries.iter()).filter(|entry| entry.key == object_key(n));
            captured.map(invalidation_of).collect::<Vec<_>>()
        });
        let record = restart_tests::shard_now(&world.records);
        let suffix = *(record.ancestry.as_slice().last()).expect("as `reads_suffix` found");
        let first = world.unit(block_unit(suffix.start));
        assert_eq!(
            whole_block_records(&first, suffix.session, suffix.start),
            expected,
            "{name}: the first block of C's suffix reads whole and holds the landed removal alone, or never landed"
        );
        assert_eq!(
            removal_anywhere(world, c.tenure, other),
            landed_of == Some(other),
            "{name}: some block of C's suffix holds the record of object {other}'s removal or none does"
        );
        assert_eq!(
            removal(world, c.tenure, n).is_some(),
            landed,
            "{name}: C's suffix on the media holds the removal's record or none"
        );
        assert_eq!(
            removal_anywhere(world, c.tenure, n),
            landed,
            "{name}: some block of C's suffix holds the removal's record or none does"
        );
        world.designate_fresh();
        c.idle_device();
        let (taken, _) = world.takeover(super::d_host());
        let taken = taken.expect("D's takeover succeeded");
        assert!(c.deposed(), "{name}: C was deposed");
        let (tenure, session) = (c.tenure, taken.session().get());
        let seen = beside.map(|beside| (beside, left(world, tenure, session, other)));
        match seen {
            None => {}
            Some((Beside::Acknowledged, read)) => {
                assert_eq!(read, Left::Covered, "{name}: the page holds object {other}");
                let tenure = Some(tenure);
                world.events.push(Event::Invalidate { n: other, tenure });
            }
            Some((Beside::Landed, read)) => {
                let removed = matches!(read, Left::Removed { .. });
                assert!(removed, "{name}: the media holds object {other}'s removal");
                world.events.push(Event::Unanswered {
                    n: other,
                    label: super::first(other),
                    tenure,
                    left: Some(read),
                });
            }
        }
        let left = left(world, tenure, session, n);
        let fact = recorded(left).filter(|_| cut != Cut::Acknowledged);
        world.events.push(match cut {
            Cut::Acknowledged => Event::Invalidate {
                n,
                tenure: Some(tenure),
            },
            _ => Event::Unanswered {
                n,
                label: super::first(n),
                tenure,
                left: fact,
            },
        });
        let (warm, served) = serve(world, taken, Source::Named, |world, d, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open, "{name}: D's load opens");
            (d.owner.recovery_report().warm, d.read_all(world))
        });
        drop(begun);
        // With no block of C's suffix ever written, D's load meets the first one as the unflushed tail. The landed
        // removal's block is the whole suffix, so that load meets no hole and applied the record. Behind the other
        // object's landed record the second block is the unflushed tail, and the load applied the record ahead of it.
        assert_eq!(warm.suffix_tails, u32::from(!landed), "{name}: {warm:?}");
        assert_eq!(warm.suffix_behind, 0, "{name}: {warm:?}");
        (left, fact, (warm.installed, warm.omitted), served)
    });
    let (left, fact, loaded, served) = ran;
    let judged = world.judged();
    println!(
        "{name}: left {left:?}, fact recorded {fact:?}, installed and omitted {loaded:?}, served {served:?}, judged {judged:?}"
    );
    Lost {
        left,
        loaded,
        served,
        judged,
    }
}

/// C's host is lost at each cut of an INVALIDATE of a captured object at version 0, behind a checkpoint captured
/// ahead of the INVALIDATE. Where no coverage write committed and no whole removal record stands, D restores the
/// object and serves its exact bytes. Where the page write committed, acknowledged or not, D's load omits the entry
/// by its fenced coverage, and where the removal's record stands on the media, D's replay excludes it.
#[test]
fn an_owner_lost_at_each_cut_of_an_invalidate_leaves_its_entry_out_exactly_where_a_committed_page_write_or_a_whole_removal_record_stands()
 {
    let cases = [
        (Cut::Held, false, (4, 0)),
        (Cut::Begun, false, (4, 0)),
        (Cut::Unknown, false, (3, 1)),
        (Cut::Taken, false, (3, 1)),
        (Cut::Acknowledged, false, (3, 1)),
        (Cut::Held, true, (3, 0)),
        (Cut::Begun, true, (3, 0)),
    ];
    let ran = cases.map(|(cut, landed, loaded)| (cut, landed, loaded, lost_at(cut, landed, Some)));
    for (cut, landed, loaded, lost) in ran {
        let name = format!("{cut:?}, removal landed {landed}: {lost:?}");
        let read = match loaded {
            (4, _) => lost.left == Left::Neither,
            (_, 1) => lost.left == Left::Covered,
            _ => matches!(lost.left, Left::Removed { .. }),
        };
        assert!(read, "{name}");
        assert_eq!(lost.loaded, loaded, "{name}");
        let kept: Vec<u8> = (1..=OBJECTS).filter(|&n| n != 2 || loaded.0 == 4).collect();
        assert_eq!(lost.served, kept, "{name}");
        let accounts = lost.judged.as_ref().expect(&name);
        let of = |account: &Preserved| (account.members, account.served, account.served_bytes);
        let whole = |count: usize| (count as u32, count as u32, super::bytes_of(count));
        let accounts: Vec<_> = accounts.iter().map(of).collect();
        assert_eq!(accounts, [whole(4), whole(kept.len())], "{name}");
    }
}

/// C withdraws with its page write applied and its reply unknown, by the newer fence its retry meets or by a Report
/// or its next page write, and that write alone covers the object. D's load omits the entry and installs the other
/// three, which are the members of its account. The cases hold both withdrawals: the coverage call that meets the
/// newer fence clears C's held entry, and behind a Report the next coverage call does.
#[test]
fn a_tenure_that_withdraws_with_its_page_write_applied_leaves_its_successor_a_load_without_the_entry()
 {
    let unanswered = |case: &Case| matches!(case.placement, Placement::So2 | Placement::So3);
    let mut held = Vec::new();
    for case in cases().into_iter().filter(unanswered) {
        let ran = run(case, Ahead::Nothing);
        assert_eq!(ran.loaded, Some((3, 1)), "{case:?}");
        assert_eq!(ran.members, [4, 3], "{case:?}");
        held.push(ran.held);
    }
    assert!(held.contains(&0) && held.contains(&1), "{held:?}");
}

/// Plant: the history hands the oracle the reading that the INVALIDATE's acknowledgment alone gives, that none was
/// sent and so the entry stays bound, where the store committed the page write. D's load left the entry out, so the
/// judgment fails by the never-served rule. With what the stored page shows, the history passes, and with no fact it
/// is inconclusive, so the binding alone fails it.
#[test]
fn control_an_unanswered_invalidate_judged_by_its_acknowledgment_alone_fails_the_load_that_left_its_entry_out()
 {
    let read = lost_at(Cut::Unknown, false, Some);
    assert_eq!(read.left, Left::Covered);
    assert!(read.judged.is_ok(), "{:?}", read.judged);
    let bound = lost_at(Cut::Unknown, false, |_| Some(Left::Neither));
    let violated = "a retained entry outside every damage set was never served after host loss";
    assert_eq!(
        super::violated(bound.judged),
        (Obligation::Restart, violated)
    );
    let silent = lost_at(Cut::Unknown, false, |_| None);
    let unknown = matches!(
        silent.judged,
        Err(Verdict::Inconclusive(Inconclusive::UnknownExclusion { .. }))
    );
    assert!(unknown, "{:?}", silent.judged);
}

/// The stored page and the media are read for the INVALIDATE's own object. Ahead of the hold of object 2 that C's
/// host is lost at, C acknowledges an INVALIDATE of the object [`beside_2`] draws, whose entry D's fenced page then
/// holds beside no entry of object 2, or the record of that object's removal lands whole on the media. Neither is
/// object 2's: D leaves that object out, by its coverage or by its replay, restores object 2 and serves its exact
/// bytes, and the history passes.
/// Plant: the history hands the oracle an exclusion of object 2, which is what a reader says that takes the page's
/// other entry or the suffix's other record for object 2's. D restored the entry, so the judgment fails by the
/// revived-exclusion rule.
#[test]
fn control_a_removal_of_another_object_read_as_the_held_entrys_fails_the_load_that_restored_it() {
    let violated = "a recovery-safe exclusion was revived after restart";
    let other = beside_2(&World::new(OBJECTS, false));
    let kept: Vec<u8> = (1..=OBJECTS).filter(|&n| n != other).collect();
    for (beside, loaded) in [(Beside::Acknowledged, (3, 1)), (Beside::Landed, (3, 0))] {
        let read = lost_beside(Some(beside), Cut::Held, false, Some);
        let name = format!("{beside:?}: {read:?}");
        assert_eq!(read.left, Left::Neither, "{name}");
        assert_eq!(read.loaded, loaded, "{name}");
        assert_eq!(read.served, kept, "{name}");
        let accounts = read.judged.as_ref().expect(&name);
        let members: Vec<_> = accounts.iter().map(|account| account.members).collect();
        assert_eq!(members, [4, 3], "{name}");
        let taken = lost_beside(Some(beside), Cut::Held, false, |_| Some(Left::Covered));
        assert_eq!(taken.served, kept, "{beside:?}");
        assert_eq!(
            super::violated(taken.judged),
            (Obligation::Restart, violated),
            "{beside:?}"
        );
    }
}

/// Plant: the hook installs D before C's retry is forwarded and then schedules `Arm::DoubleWin`, a reply outside
/// the store contract, so the store applies C's stale write over D's fence. `fences_hold`, called before any other
/// judgment, fails "a coverage page write committed under a superseded fence"; C's store client reports the
/// unexpected version and C withdraws, acknowledging nothing. Unplanted, the store refuses the retry, the page's
/// commit count stays as D's fence left it, and the call ends in `NewerFence`.
#[test]
fn control_a_store_that_applies_a_stale_page_write_fails_the_fence_check() {
    for planted in [false, true] {
        let name = format!("planted {planted}");
        let mut world = World::new(OBJECTS, false);
        world.invalidate(2);
        let page = world.page_key(2);
        serve_taken(&mut world, super::c_host(), |world, c, _| {
            c.read_all(world);
            assert!(c.open_suffix(&world.records), "{name}: C's suffix opens");
            let requests = Requests::default();
            hold(c, 2).expect("C holds the INVALIDATE");
            let met = unknown_write(world, c, page, &requests, &name);
            let (install, cell) = successor_step(world, c, page);
            let records = world.records.clone();
            let step = move || {
                install();
                if planted {
                    records.schedule(Arm::DoubleWin);
                }
            };
            let hook = hooked(&world.records, page, Point::BeforeWrite, step);
            let mut client = counted(hook, &requests);
            let (covered, acknowledged) = cover(c, &mut client);
            let installed = cell.take().expect("the hook ran D's takeover");
            assert_eq!(
                installed.page_at, met,
                "{name}: nothing committed between C's unknown write and D's fence"
            );
            let taken = installed.taken.expect("D's takeover succeeded");
            assert!(c.deposed(), "{name}: C was deposed");
            assert_eq!(
                installed.page_fenced,
                met.0 + 1,
                "{name}: D fenced the page"
            );
            let forced = counts(&world.records, page).0 - installed.page_fenced;
            let held = fences_hold(&world.records, taken.session().get());
            if planted {
                let violated = "a coverage page write committed under a superseded fence";
                assert_eq!(held, Err(violated), "{name}");
                assert_eq!(forced, 1, "{name}: the store applied C's stale write");
                assert_eq!(acknowledged, 0, "{name}: C acknowledges nothing");
                assert_eq!(state(c), State::Withdrawn, "{name}: {covered:?}");
            } else {
                assert_eq!(held, Ok(()), "{name}");
                assert_eq!(forced, 0, "{name}: the commit count is unchanged");
                let newer = matches!(covered, Err(Withdraw::NewerFence { .. }));
                assert!(newer && acknowledged == 0, "{name}: {covered:?}");
                assert_eq!(state(c), State::Withdrawn, "{name}: {covered:?}");
            }
        });
    }
}

/// Each of the five quantities alone fails the quiet check under its one string.
#[test]
fn each_quantity_of_the_quiet_check_fails_it_alone() {
    let first = Quiet {
        sent: 3,
        writes: 1,
        media: vec![7; 4],
        commits: 5,
        requests: 2,
    };
    assert_eq!(quiet_after(&first, &first.clone()), Ok(()));
    let changed: [fn(&mut Quiet); 5] = [
        |quiet| quiet.sent += 1,
        |quiet| quiet.writes += 1,
        |quiet| quiet.media[0] ^= 1,
        |quiet| quiet.commits += 1,
        |quiet| quiet.requests += 1,
    ];
    for change in changed {
        let mut end = first.clone();
        change(&mut end);
        assert_eq!(quiet_after(&first, &end), Err(QUIET), "{end:?}");
    }
}

/// Plant: the first snapshot is taken while C still serves, a planted observation, and C then answers one GET, so
/// the end snapshot counts more sent frames and equals the first in every other field. `quiet_after` fails "a
/// deposed tenure sent a frame after it observed its deposition". Unplanted, C runs idle rounds and the check
/// passes.
#[test]
fn control_a_frame_counted_after_the_observation_fails_the_quiet_check() {
    for planted in [false, true] {
        let mut world = World::new(OBJECTS, false);
        serve_taken(&mut world, super::c_host(), |world, c, _| {
            c.read_all(world);
            let requests = Requests::default();
            let first = snapshot(world, c, &requests, 0);
            if planted {
                assert!(
                    c.read(world, 1, &[super::first(1)]),
                    "C serves one more GET"
                );
            } else {
                for _ in 0..30 {
                    c.step();
                }
            }
            let end = snapshot(world, c, &requests, 0);
            let rest = |quiet: &Quiet| (quiet.writes, quiet.commits, quiet.requests);
            assert_eq!(rest(&first), rest(&end), "only the frame count may differ");
            assert!(first.media == end.media, "the media keeps its bytes");
            let judged = quiet_after(&first, &end);
            if planted {
                assert!(end.sent > first.sent, "the GET's reply was sent");
                let violated = "a deposed tenure sent a frame after it observed its deposition";
                assert_eq!(judged, Err(violated));
            } else {
                assert_eq!(judged, Ok(()));
            }
        });
    }
}

/// The planted GET starts before D takes over. The client receives C's held reply in the round C withdraws.
/// The client observes the GET's completion in the next round; `surfaced_none` detects the byte received after takeover.
#[test]
fn control_a_reply_received_before_the_observation_fails_the_no_byte_check() {
    // Skipping client polls keeps the planted reply on the link until D takes over.
    const HELD: u64 = 200;
    for planted in [false, true] {
        let mut world = World::new(OBJECTS, false);
        world.set_moving_clock(STRATEGIES[0]);
        serve_taken(&mut world, super::c_host(), |world, c, _| {
            assert_eq!(c.read_all(world).len(), usize::from(OBJECTS));
            let asked = |c: &mut Serving<'_>, wait: u64| {
                let sent = c.send_within(object_key(1), wait);
                super::GetRecord::new(sent, (1, &[super::first(1)]), c)
            };
            let mut held = None;
            if planted {
                let mut get = asked(c, (HELD + 3) * super::ROUND_US);
                c.step();
                assert_eq!(c.observe(world, &mut get), None);
                for _ in 0..HELD {
                    c.step_without_client();
                }
                held = Some(get);
            }
            world.designate_fresh();
            c.idle_device();
            let (taken, log) = world.takeover(d_host());
            assert!(taken.is_ok() && c.deposed(), "{log:?}");
            let mut get = held.unwrap_or_else(|| asked(c, GET_WAIT));
            let turn = c.turn;
            let early = run_to_observation(world, c, Some(&mut get));
            assert_eq!(state(c), State::Withdrawn, "planted {planted}");
            let observed = c.turn;
            let ended = c.finish(world, &mut get);
            assert_eq!(get.bytes, early, "no byte surfaced behind the observation");
            let judged = surfaced_none(&early);
            if planted {
                assert_eq!(
                    observed,
                    turn + 1,
                    "C withdrew in the round the reply arrived"
                );
                assert_eq!(c.turn, observed + 1, "the next round reads the GET's end");
                assert_eq!(ended.outcome, Fetched::Complete);
                assert_eq!(early, super::content(1, super::first(1)));
                let violated =
                    "a client surfaced a byte of a deposed tenure after its successor's takeover";
                assert_eq!(judged, Err(violated));
            } else {
                assert_eq!(judged, Ok(()));
                assert_eq!(ended.outcome, Fetched::Failed(Status::TimedOut));
            }
        });
    }
}

/// A zero deadline makes the client send only the CANCEL. C's receive count increases, but [`reached`] returns
/// false: C counted the CANCEL, while [`reached`] checks delivery of the GET.
#[test]
fn control_a_get_that_sends_only_its_cancel_fails_the_delivery_premise() {
    for planted in [false, true] {
        let mut world = World::new(OBJECTS, false);
        serve_taken(&mut world, super::c_host(), |world, c, _| {
            assert_eq!(c.read_all(world).len(), usize::from(OBJECTS));
            let wait = if planted { 0 } else { GET_WAIT };
            let offered = c.send_within(object_key(4), wait);
            let mut offered = super::GetRecord::new(offered, (4, &[super::first(4)]), c);
            let received = c.owner.report().received;
            let reached = reached(c, offered.id);
            assert_eq!(
                c.owner.report().received,
                received + 1,
                "planted {planted}: C received one datagram"
            );
            assert_eq!(reached, !planted, "planted {planted}");
            c.observe(world, &mut offered);
            let ended = c.finish(world, &mut offered);
            if planted {
                assert_eq!(ended.outcome, Fetched::Failed(Status::TimedOut));
                assert!(
                    offered.bytes.is_empty(),
                    "no byte of a GET C never received"
                );
            } else {
                assert_eq!(ended.outcome, Fetched::Complete);
                assert_eq!(offered.bytes, super::content(4, super::first(4)));
            }
        });
    }
}

/// Both calls use the same post-takeover records. Changing only the target's `attempts` field isolates the tenure
/// check.
#[test]
fn control_a_flip_target_c_never_held_fails_the_refusal_check() {
    let mut world = World::new(OBJECTS, false);
    serve_taken(&mut world, super::c_host(), |world, c, _| {
        let own = restart_tests::shard_now(&world.records);
        world.designate_fresh();
        c.idle_device();
        let (taken, log) = world.takeover(d_host());
        assert!(taken.is_ok() && c.deposed(), "{log:?}");
        let held = Target::of(&own);
        let never = Target {
            attempts: held.attempts + 1,
            ..held
        };
        assert_eq!(refused_flip(&world.records, &own, held, "held"), Ok(()));
        let violated = "a flip request names a tenure its owner never held";
        assert_eq!(
            refused_flip(&world.records, &own, never, "never held"),
            Err(violated)
        );
    });
}
