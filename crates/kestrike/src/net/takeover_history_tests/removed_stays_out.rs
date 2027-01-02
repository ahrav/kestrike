//! Histories of an acknowledged INVALIDATE whose removal's record the power cut takes with the journal's tail.
//!
//! The rule, in the words of `docs/durability-guarantees.md`: after a crash that follows an acknowledged
//! invalidation, the object stays invalidated across restarts and transfers, and no acknowledged removal comes
//! back. The owner's removal for an INVALIDATE ends more than the versions the INVALIDATE names: a nonzero version
//! below the interval, a version above it that a full page no longer admits, and the object of another key whose
//! fingerprint in memory is equal. The fenced coverage of the next start excludes none of the three by the stored
//! key and version, so only the removal's record keeps them out, and the owner holds the INVALIDATED until the
//! block of that record is durable (REMOVED-STAYS-OUT in `net/owner.rs`).
//!
//! The history. Tenure A leaves objects 1 to 4 in its checkpoint and is lost. C takes the shard over, loads warm,
//! opens its suffix and brings the victim, object 2, to the state its history names ([`History`]), with every
//! record of that state durable and the journal idle. A client then sends the removing INVALIDATE. The cut is the
//! end of C's `serve` call, where the owner, its volume and its device end with no close and no quiesce: the power
//! is cut. C then starts again on the same host, or a fresh host D takes the shard over ([`Start`]), loads warm
//! and reads every object.
//!
//! The block. The removal's REMOVE is the one record the journal takes behind the idle state, in the block at the
//! durable end read ahead of the INVALIDATE. A history steps the owner until the write of that block waits on the
//! device and holds it there, then reads the held write's bytes as a recovery reads them: the block of C's
//! session at that LSN, holding one record, a removal by invalidation. It waits for that write and for no time.
//! The tenure's clock stands still, so a history whose owner does not send the block ahead seals it by a capture
//! pass's start. With the block [`Block::Held`] the hold stands at the cut and no byte of the block moves. With
//! [`Block::Written`] the hold is released, the device writes the block and the owner reads its completion ahead
//! of the cut.
//!
//! What the cases assert, written ahead of their first run:
//!
//! - Held: "the client held no INVALIDATED while the REMOVE's block stood off the medium", and behind the cut the
//!   start serves the victim again, which breaks no acknowledgement since none was given. At a tree whose owner
//!   answers on the page's commit alone the client holds the INVALIDATED, the start serves the victim, and the case
//!   fails on its first assertion: "an acknowledged INVALIDATE's removed object is served again behind the cut".
//! - Written: the client holds the INVALIDATED, and behind the cut the GET of the victim ends missing.
//! - The repeat: a second INVALIDATE of the entry, under a session the client opens behind the first, is answered
//!   with the entry and no sooner. The wrong form keeps the wait with the asker, and the repeat is answered from
//!   the page.
//! - The local call: `Owner::invalidate_interval` is acknowledged through `acknowledged` once the block is durable.
//! - The waiting removal: a warm tenure whose log has not opened removes nothing and answers nothing, and the
//!   removal that runs at the log's open waits for its own record.
//! - The closed journal: a journal that closes with the record in its open block leaves the INVALIDATE unanswered,
//!   and the same client's repeat as well, which finds nothing resident.
//! - The planned stop: the stop of mutations drops the waiting INVALIDATE unanswered, and the resumed tenure
//!   answers no repeat from the page.
//! - The common road: an INVALIDATE that ends a version inside its interval is answered with its record unwritten,
//!   in as many rounds as one that ends nothing.
//! - The repeat above its interval: a repeat of an acknowledged entry, answered in the call that takes its frame,
//!   leaves a version above its interval that the written page does not exclude, though the page in memory is
//!   full, so it has no removal there to lose; once the full page is written the repeat ends the version and the
//!   written page keeps it out; a first INVALIDATE on the page full in memory ends it as before and waits for its
//!   record.
//! - NOT KEPT, three states, each held by a case as it is. A version that an eviction ended ahead of the
//!   INVALIDATE, with the eviction's record unwritten, is served again behind the cut though the INVALIDATE was
//!   acknowledged: the removal is no part of the INVALIDATE's own, and no lookup by key over the removals under
//!   way stands yet. A repeat of an acknowledged entry is answered in its call, and its removal can end a nonzero
//!   version at or below its high end that was filled behind the first answer, and another key's object under
//!   the same fingerprint: each is served again behind a cut that takes the removal's record.
//!
//! The histories are written by hand, draw nothing and judge through no oracle: each reads the client's inbox and
//! the bytes the restart serves, which the world's content generator states with no part of the cache.

use super::held_write::{durable, journal_units};
use super::readmitted::{Sweep, fill_as, firsts, loaded, read_sweep, relabelled, restart_of};
use super::*;
use crate::failover::records::CoveragePage;
use crate::failover::report::Resume;
use crate::net::owner::DrainStage;
use crate::storage::page_coverage::{Entry, page_of};
use crate::storage::store::Key;
use crate::storage::store::sim::MemLog;
use crate::storage::warm_sim::{SuffixRecord, block_unit, suffix_idle, whole_block_records};

/// The object of A's checkpoint that the removing INVALIDATE ends.
const VICTIM: u8 = 2;
/// A key of no object, whose fingerprint in memory the twin history makes the victim's.
const STRANGER: u8 = 9;
/// The nonzero version the victim stands at in the histories that replace it.
const LATER: u64 = 3;
/// The rounds the owner serves behind the hold, or behind its release, ahead of the cut.
const ROUNDS: u64 = 16;
/// 19 bytes of a coverage page's fixed part and two entries of 48: the page cap of the history that fills a page.
const TWO_ENTRIES: u32 = 115;

/// Which object the removing INVALIDATE ends beside the versions it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum History {
    /// The victim stands at version 3 and the INVALIDATE names versions 5 to 9 of its key.
    Below,
    /// The committed page holds versions 0 to 1 of the victim's key and the victim stands at version 3. Two held
    /// INVALIDATEs of other keys fill the page in memory, unwritten. A repeat of the INVALIDATE of versions 0 to 1
    /// is answered from the earlier commit and leaves version 3, which the written page does not exclude.
    Above,
    /// [`History::Above`] with the full page written and acknowledged: the repeat ends version 3, which the
    /// written page excludes, and is answered from the earlier commit.
    AboveWritten,
    /// [`History::Above`] under a first INVALIDATE, of versions 0 to 2: it ends version 3, which the page in
    /// memory excludes, and waits for the record of that removal.
    AboveFirst,
    /// The victim stands at version 0 and the INVALIDATE names versions 0 to 9 of another key, whose fingerprint in
    /// memory is the victim's.
    Twin,
    /// The committed page holds versions 5 to 9 of the victim's key, acknowledged, and the victim is filled at version
    /// 3 behind that answer. A repeat of the INVALIDATE of versions 5 to 9 ends version 3, which lies below its high
    /// end, and is answered from the earlier commit.
    Refilled,
    /// The committed page holds versions 0 to 9 of another key, whose fingerprint in memory is the victim's,
    /// acknowledged, and the victim is filled at version 3 behind that answer, admitted under its own key. A repeat
    /// of the other key's INVALIDATE ends the victim and is answered from the earlier commit.
    TwinRefilled,
    /// The victim stands at version 3 and the INVALIDATE names versions 0 to 9 of its key: the common road.
    Inside,
}

/// How the block of the removal's record stands at the cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Block {
    /// The write waits held on the device: no byte of the block is on the medium.
    Held,
    /// The device wrote the block and the owner read its completion.
    Written,
}

/// The start behind the cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Start {
    /// C's restart on its own host.
    Restart,
    /// The takeover of a fresh host D.
    Takeover,
}

type Pages = StoreClient<Shared, MemLog>;

/// C's tenure with the victim in its history's state, every record of that state durable and the journal idle.
#[derive(Clone, Copy)]
struct Ready {
    /// The label the victim stands under.
    label: Label,
    /// The journal's durable end: the block the next record goes to.
    lsn: u64,
    /// The removing INVALIDATE.
    key: [u8; 32],
    interval: (u64, u64),
    /// Whether the history writes its held coverage pages while the removal's block is off the medium.
    writes: bool,
    session: u64,
}

/// What the start behind the cut showed.
#[derive(Debug)]
struct Behind {
    /// The label the victim stood under when it left C's memory.
    label: Label,
    outcome: MetadataOutcome,
    /// The start's one sweep of GETs over objects 1 to 4.
    sweep: Sweep,
}

impl Behind {
    /// Whether the start served the victim under the label it left C's memory with.
    fn served(&self) -> bool {
        self.sweep.hits.contains(&(VICTIM, self.label.0))
    }

    /// Whether the start answered the victim missing and served each other object its first publication.
    fn kept_out(&self) -> bool {
        let kept: Vec<u8> = (1..=4).filter(|n| *n != VICTIM).collect();
        (&self.sweep.hits, &self.sweep.missed) == (&firsts(&kept), &vec![VICTIM])
    }
}

/// The word of `name` under the twin history's hasher: the stranger key takes the victim's word.
fn twin_word(name: &[u8; 32]) -> u64 {
    crate::net::missing_collision_tests::shared_word(name, object_key(STRANGER), object_key(VICTIM))
}

/// One round of `serving` behind which the held coverage pages are written where `pages` is given. Returns the
/// request field of the INVALIDATED that the client's inbox then held, and the entries the page writes
/// acknowledged.
fn round(serving: &mut Serving<'_>, pages: Option<&mut Pages>) -> (Option<u64>, Vec<Entry>) {
    let now = serving.step();
    let mut acknowledged = Vec::new();
    if let Some(pages) = pages {
        let written = serving.owner.cover_pending(pages, &mut acknowledged, now);
        written.expect("premise: the tenure keeps its fencing");
    }
    let answer = serving.client.take_invalidated();
    (answer.map(|answer| answer.request), acknowledged)
}

/// Whether one of `rounds` rounds brought the INVALIDATED of `request`.
fn answered(
    serving: &mut Serving<'_>,
    mut pages: Option<&mut Pages>,
    request: u64,
    rounds: u64,
) -> bool {
    let mut seen = false;
    for _ in 0..rounds {
        seen |= round(serving, pages.as_deref_mut()).0 == Some(request);
    }
    seen
}

/// Sends INVALIDATE(`key`, `low..=high`) from the tenure's client and returns its request field.
fn invalidate(serving: &mut Serving<'_>, key: [u8; 32], (low, high): (u64, u64)) -> u64 {
    let sent = serving.client.invalidate(key, low, high);
    sent.expect("premise: the link takes the INVALIDATE")
}

fn interval_of((low, high): (u64, u64)) -> Interval {
    Interval::new(CacheVersion(low), CacheVersion(high)).expect("an ordered interval")
}

/// Holds INVALIDATE(`key`, `interval`) through the owner's local call.
fn hold_locally(serving: &mut Serving<'_>, key: &[u8; 32], interval: (u64, u64)) {
    let mut budget = WorkBudget::new(1 << 20);
    let held = (serving.owner).invalidate_interval(key, interval_of(interval), 4, &mut budget);
    assert!(
        held.is_ok(),
        "premise: the owner holds the local INVALIDATE: {held:?}"
    );
}

/// The count of the shard's coverage pages.
fn page_count(serving: &mut Serving<'_>) -> std::num::NonZeroU16 {
    let fencing = serving.owner.coverage_mut();
    fencing
        .expect("premise: the tenure holds its fencing")
        .pages()
}

/// Three keys of no object that lie on the coverage page of the victim's key.
fn neighbours(serving: &mut Serving<'_>) -> [[u8; 32]; 3] {
    let pages = page_count(serving);
    let page = page_of(&object_key(VICTIM), pages);
    let mut beside = (10..=80)
        .map(object_key)
        .filter(|key| page_of(key, pages) == page);
    let three = [beside.next(), beside.next(), beside.next()];
    three.map(|key| key.expect("premise: three keys of no object lie on the victim's page"))
}

/// The coverage page of the victim's key as the store holds it.
fn stored_page(world: &World, serving: &mut Serving<'_>) -> CoveragePage {
    let key = Key::Page(
        world.shard,
        page_of(&object_key(VICTIM), page_count(serving)),
    );
    let read = store_client(&world.records).read::<CoveragePage>(key);
    read.expect("premise: the coverage page reads").into_value()
}

/// Whether `records`, the records of one journal block, are removals of `cause` alone, one at the least, and of
/// exactly one where `one` says so.
fn removals(records: &[SuffixRecord], cause: &str, one: bool) -> bool {
    let by = |record: &SuffixRecord| match record {
        SuffixRecord::Remove { cause, .. }
        | SuffixRecord::Short {
            cause, new: None, ..
        } => Some(format!("{cause:?}")),
        _ => None,
    };
    let count_fits = if one {
        records.len() == 1
    } else {
        !records.is_empty()
    };
    count_fits
        && records
            .iter()
            .all(|record| by(record).as_deref() == Some(cause))
}

/// Publishes the victim at version 3 under its later label.
fn replace_the_victim(world: &mut World, c: &mut Serving<'_>) -> Label {
    let later = relabelled(VICTIM, LATER);
    let published = fill_as(world, c, VICTIM, LATER, later);
    assert!(published, "premise: C publishes the victim at version 3");
    later
}

/// Runs C until every record it wrote is durable and the journal is idle, and returns the durable end.
fn settle_the_journal(c: &mut Serving<'_>) -> u64 {
    c.capture_pass();
    c.run_until_quiet();
    assert!(
        suffix_idle(c.storage),
        "premise: every record of the victim's state is durable and the journal is idle"
    );
    durable(c)
}

/// Brings C's tenure, whose suffix is open, to `history`'s state.
fn ready(
    history: History,
    world: &mut World,
    c: &mut Serving<'_>,
    pages: &mut Pages,
    session: u64,
) -> Ready {
    let victim = object_key(VICTIM);
    let label = match history {
        History::Below | History::Inside => replace_the_victim(world, c),
        History::Above
        | History::AboveWritten
        | History::AboveFirst
        | History::Refilled
        | History::TwinRefilled => {
            let (named, acknowledged) = match history {
                History::Refilled => (victim, (5, 9)),
                History::TwinRefilled => (object_key(STRANGER), (0, 9)),
                _ => (victim, (0, 1)),
            };
            let request = invalidate(c, named, acknowledged);
            assert!(
                answered(c, Some(pages), request, 400),
                "premise: the first INVALIDATE of versions {acknowledged:?} is answered"
            );
            replace_the_victim(world, c)
        }
        History::Twin => first(VICTIM),
    };
    let lsn = settle_the_journal(c);
    let (key, interval) = match history {
        History::Below | History::Refilled => (victim, (5, 9)),
        History::Inside => (victim, (0, 9)),
        History::Above | History::AboveWritten | History::AboveFirst => {
            let [first, second, unnamed] = neighbours(c);
            for beside in [first, second] {
                hold_locally(c, &beside, (0, 1));
            }
            if history == History::AboveWritten {
                let mut written = Vec::new();
                for _ in 0..ROUNDS {
                    written.extend(round(c, Some(&mut *pages)).1);
                }
                let page = stored_page(world, c);
                assert!(
                    written.len() == 2 && page.saturated,
                    "premise: the write of the two held entries commits the page full: {page:?}"
                );
            }
            let fencing = c.owner.coverage_mut();
            let fencing = fencing.expect("premise: the tenure holds its fencing");
            assert!(
                fencing.excludes(&unnamed, CacheVersion(LATER)),
                "premise: the page is full in memory: it excludes a key that no INVALIDATE named"
            );
            match history {
                History::AboveFirst => (victim, (0, 2)),
                _ => (victim, (0, 1)),
            }
        }
        History::Twin | History::TwinRefilled => (object_key(STRANGER), (0, 9)),
    };
    Ready {
        label,
        lsn,
        key,
        interval,
        // The history that fills the page in memory writes no page behind the fill: its repeat is answered from
        // the earlier commit, and the full page never commits.
        writes: !matches!(history, History::Above | History::AboveFirst),
        session,
    }
}

/// Steps C until the write of block `ready.lsn` waits on the device, holds it, and reads it as removals of `cause`.
/// Returns the held command, whether a round on the way brought the INVALIDATED of `request`, and the entries that
/// the page writes on the way acknowledged.
fn hold_the_block(
    c: &mut Serving<'_>,
    pages: &mut Pages,
    ready: &Ready,
    (request, cause, one): (Option<u64>, &str, bool),
) -> (CommandToken, bool, Vec<Entry>) {
    let lsn = ready.lsn;
    let (mut seen, mut held, mut sealed, mut acknowledged) = (false, None, false, Vec::new());
    for _ in 0..64 {
        let (taken, entries) = round(c, ready.writes.then_some(&mut *pages));
        acknowledged.extend(entries);
        seen |= taken.is_some() && taken == request;
        held = c.hold_write(journal_units());
        if held.is_some() {
            break;
        }
        // The tenure's clock stands still, so no open block ages. Once the journal holds the removal's record, a
        // capture pass's start seals it into its block, as the block's age does under a moving clock.
        if !sealed && !suffix_idle(c.storage) {
            c.capture_pass();
            sealed = true;
        }
    }
    let (token, unit) =
        held.expect("premise: the write of the removal's block waits on C's device");
    assert_eq!(
        unit,
        block_unit(lsn),
        "premise: the held write is block {lsn}'s"
    );
    let bytes = c.control.submitted(token);
    let bytes = bytes.expect("premise: the held write carries its bytes");
    let records = whole_block_records(&bytes, ready.session, lsn);
    assert!(
        (records.as_deref()).is_some_and(|records| removals(records, cause, one)),
        "premise: block {lsn} holds removals by {cause} alone: {records:?}"
    );
    (token, seen, acknowledged)
}

/// The premise of a cut with the removal's block held: that write alone waits on the device, with no byte moved.
fn held_at_the_cut(c: &Serving<'_>, token: CommandToken, lsn: u64) {
    let commands = c.control.held();
    let at_the_cut = (commands.iter()).map(|command| (command.token, command.moved));
    assert!(
        at_the_cut.eq([(token, false)]) && durable(c) == lsn,
        "premise: the removal's block alone waits on the device at the cut, no byte of it moved: {commands:?}"
    );
}

/// Runs `history` over a fresh world: C's tenure to its ready state, then `body`, then the cut and `start`.
fn cut_behind<R>(
    history: History,
    start: Start,
    body: impl FnOnce(&mut World, &mut Serving<'_>, &mut Pages, &Ready) -> R,
) -> (R, Behind) {
    if matches!(
        history,
        History::Above | History::AboveWritten | History::AboveFirst
    ) {
        crate::storage::store_tests::PAGE_CAP.with(|cap| cap.set(TWO_ENTRIES));
    }
    let mut world = World::new(4, false);
    // An INVALIDATE is admitted from a principal that holds the owner's PUT grant.
    world.uploads = true;
    if matches!(history, History::Twin | History::TwinRefilled) {
        world.seam = Some(twin_word);
    }
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    let session = taken.session().get();
    let owner = |world: &mut World, c: &mut Serving<'_>, outcome: MetadataOutcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        assert!(c.open_suffix(&world.records), "premise: C's suffix opens");
        let mut pages = store_client(&world.records);
        let ready = ready(history, world, c, &mut pages, session);
        (body(world, c, &mut pages, &ready), ready.label)
    };
    let (shown, label) = serve(&mut world, taken, Source::Named, owner);
    (shown, started(&mut world, start, label))
}

/// The start behind the cut: its load and one sweep of GETs.
fn started(world: &mut World, start: Start, label: Label) -> Behind {
    let started = match start {
        Start::Restart => restart_of(world, c_host()).0.ok(),
        Start::Takeover => {
            world.designate_fresh();
            world.takeover(d_host()).0.ok()
        }
    };
    let started = started.expect("premise: the start behind the cut");
    let behind = |world: &mut World, serving: &mut Serving<'_>, outcome: MetadataOutcome| {
        let mut tenured = loaded(serving, outcome);
        if outcome == MetadataOutcome::Open {
            read_sweep(world, serving, &mut tenured);
        }
        tenured
    };
    let mut tenured = serve(world, started, Source::Named, behind);
    let behind = Behind {
        label,
        outcome: tenured.outcome,
        sweep: tenured.sweeps.pop().unwrap_or_default(),
    };
    assert_eq!(
        behind.outcome,
        MetadataOutcome::Open,
        "premise: the start loads warm: {behind:?}"
    );
    assert!(
        behind.sweep.inexact.is_empty(),
        "every hit returns its label's exact bytes: {behind:?}"
    );
    behind
}

/// Runs `history` with the removal's block as `block` states and the start `start` behind the cut. Returns
/// whether the client held the INVALIDATED of the removing INVALIDATE at the cut.
fn run(history: History, block: Block, start: Start) -> (bool, Behind) {
    cut_behind(history, start, |world, c, pages, ready| {
        let request = invalidate(c, ready.key, ready.interval);
        let (token, mut seen, _) =
            hold_the_block(c, pages, ready, (Some(request), "Invalidate", true));
        // Behind its record's durable block a row is writable, and its page write ends it: a history that withheld
        // its page writes lets them go behind the block's release.
        let writes = ready.writes || block == Block::Written;
        if block == Block::Written {
            c.control.release(token);
        }
        seen |= answered(c, writes.then_some(pages), request, ROUNDS);
        match block {
            Block::Held => held_at_the_cut(c, token, ready.lsn),
            Block::Written => assert_eq!(
                (durable(c), c.control.outstanding()),
                (ready.lsn + 1, 0),
                "premise: the removal's block is durable at the cut"
            ),
        }
        if (history, block) == (History::AboveFirst, Block::Held) {
            let page = stored_page(world, c);
            assert!(
                !page.saturated,
                "premise: the full page never commits: {page:?}"
            );
        }
        seen
    })
}

/// The history with the removal's block held off the medium at the cut.
fn the_removed_object_is_served_again_only_where_no_invalidated_was_given(
    history: History,
    start: Start,
) {
    let (answered, behind) = run(history, Block::Held, start);
    let name = format!("{history:?} behind a {start:?}: answered {answered}, {behind:?}");
    assert!(
        !(answered && behind.served()),
        "an acknowledged INVALIDATE's removed object is served again behind the cut: {name}"
    );
    assert!(
        !answered,
        "the client held no INVALIDATED while the REMOVE's block stood off the medium: {name}"
    );
    assert!(
        behind.served(),
        "the record of the removal is lost with the journal's tail, and the start serves the victim, whose \
         removal no INVALIDATED acknowledged: {name}"
    );
}

/// The history with the removal's block written ahead of the cut.
fn the_removed_object_stays_out_behind_an_invalidated(history: History, start: Start) {
    let (answered, behind) = run(history, Block::Written, start);
    let name = format!("{history:?} behind a {start:?}: answered {answered}, {behind:?}");
    assert!(
        answered,
        "the client holds the INVALIDATED once the REMOVE's block is durable: {name}"
    );
    assert!(
        behind.sweep.missed.contains(&VICTIM) && !behind.served(),
        "behind the cut the victim reads missing: {name}"
    );
    // The page that commits full excludes every key on it, so that history's start omits its neighbours as well.
    assert!(
        history == History::AboveFirst || behind.kept_out(),
        "behind the cut each other object reads its first publication: {name}"
    );
}

#[test]
fn a_nonzero_version_below_the_interval_stays_out_behind_a_cut_that_takes_its_removal_s_record() {
    the_removed_object_is_served_again_only_where_no_invalidated_was_given(
        History::Below,
        Start::Restart,
    );
}

#[test]
fn a_version_above_the_interval_that_a_full_page_ended_stays_out_behind_a_cut_that_takes_its_removal_s_record()
 {
    the_removed_object_is_served_again_only_where_no_invalidated_was_given(
        History::AboveFirst,
        Start::Restart,
    );
}

/// A repeat of an acknowledged entry asks the written page for a version above its interval. The page in memory is
/// full and unwritten, so the wrong form, which asks it, ends version 3 and answers in its call, and the cut takes
/// the removal's record.
#[test]
fn a_repeat_leaves_a_version_above_its_interval_that_the_written_page_does_not_exclude_and_the_start_serves_it()
 {
    let (shown, behind) = cut_behind(History::Above, Start::Restart, |world, c, _, ready| {
        let victim = (c.storage.fingerprint_of(&ready.key)).expect("premise: the key routes");
        let repeat = invalidate(c, ready.key, ready.interval);
        // These rounds write no page, so an INVALIDATED in them rests on the earlier commit alone.
        let answered = answered(c, None, repeat, ROUNDS);
        let resident = c.resident().iter().any(|(of, _)| *of == victim.2);
        let unrecorded = durable(c) == ready.lsn && suffix_idle(c.storage);
        let page = stored_page(world, c);
        assert!(
            !page.saturated,
            "premise: the full page never commits: {page:?}"
        );
        (answered, resident, unrecorded)
    });
    let (answered, resident, unrecorded) = shown;
    assert!(
        !(answered && !resident && behind.served()),
        "an acknowledged INVALIDATE's removed object is served again behind the cut: answered {answered}, \
         resident {resident}, {behind:?}"
    );
    assert!(
        answered,
        "the repeat is answered in the call that takes its frame, with no page written"
    );
    assert!(
        resident && unrecorded,
        "the repeat leaves version 3, which the written page does not exclude, and the journal takes no REMOVE: \
         resident {resident}, no record {unrecorded}"
    );
    assert!(
        behind.served(),
        "the start serves version 3, which no INVALIDATE ended: {behind:?}"
    );
}

#[test]
fn a_repeat_on_a_page_written_full_ends_a_version_above_its_interval_and_the_written_page_keeps_it_out()
 {
    let (shown, behind) = cut_behind(
        History::AboveWritten,
        Start::Restart,
        |_, c, pages, ready| {
            let victim = (c.storage.fingerprint_of(&ready.key)).expect("premise: the key routes");
            let repeat = invalidate(c, ready.key, ready.interval);
            let (token, early, _) =
                hold_the_block(c, pages, ready, (Some(repeat), "Invalidate", true));
            let answered = early || answered(c, None, repeat, ROUNDS);
            let resident = c.resident().iter().any(|(of, _)| *of == victim.2);
            held_at_the_cut(c, token, ready.lsn);
            (answered, resident)
        },
    );
    assert_eq!(
        shown,
        (true, false),
        "the repeat is answered in its call and ends version 3, which the written page excludes"
    );
    assert!(
        behind.sweep.missed.contains(&VICTIM) && !behind.served(),
        "the cut takes the removal's record, and the written page keeps the victim out of the start: {behind:?}"
    );
}

#[test]
fn another_key_s_object_under_an_equal_fingerprint_stays_out_behind_a_cut_that_takes_its_removal_s_record()
 {
    the_removed_object_is_served_again_only_where_no_invalidated_was_given(
        History::Twin,
        Start::Restart,
    );
}

/// A repeat of an acknowledged entry, answered in the call that takes its frame, whose removal ended the victim
/// with the record off the medium at the cut.
fn the_repeat_s_removed_object_is_served_again(history: History) {
    let (answered, behind) = run(history, Block::Held, Start::Restart);
    assert!(
        answered,
        "premise: the repeat is answered in the call that takes its frame, with its removal's record unwritten"
    );
    assert!(
        behind.served(),
        "NOT KEPT: the start serves the victim, which the acknowledged repeat ended: {history:?}, {behind:?}"
    );
}

/// NOT KEPT. The rule owes that the object stays invalidated behind the cut. This case holds one state in which it
/// does not: versions 5 to 9 are acknowledged, version 3 is filled behind that answer, and a repeat of versions 5
/// to 9 ends version 3, which lies at or below its high end, and is answered in its call (COMMITTED-REPEAT). The
/// cut takes the removal's record, and the start serves version 3. The change that closes this state turns the
/// case round in its last assertion alone, which then reads that the start does not serve the victim.
#[test]
fn not_kept_a_version_filled_behind_the_answer_and_ended_by_a_repeat_is_served_again_behind_the_cut()
 {
    the_repeat_s_removed_object_is_served_again(History::Refilled);
}

/// NOT KEPT, as the case above, for another key's object: versions 0 to 9 of a key with the victim's fingerprint
/// are acknowledged, the victim is filled at version 3 behind that answer under its own key, and the repeat of the
/// other key's INVALIDATE ends the victim.
#[test]
fn not_kept_another_key_s_object_filled_behind_the_answer_and_ended_by_a_repeat_is_served_again_behind_the_cut()
 {
    the_repeat_s_removed_object_is_served_again(History::TwinRefilled);
}

#[test]
fn a_version_below_the_interval_stays_out_behind_a_takeover_that_follows_the_cut() {
    the_removed_object_is_served_again_only_where_no_invalidated_was_given(
        History::Below,
        Start::Takeover,
    );
}

#[test]
fn each_removed_object_stays_out_behind_an_invalidated_whose_removal_s_block_the_device_wrote() {
    for history in [History::Below, History::AboveFirst, History::Twin] {
        for start in [Start::Restart, Start::Takeover] {
            the_removed_object_stays_out_behind_an_invalidated(history, start);
        }
    }
}

/// Opens a fresh session of the tenure's client beside its active one and steps until it is the active session.
fn open_a_new_session(c: &mut Serving<'_>) {
    let now = c.step();
    c.client.session(now);
    for _ in 0..2_000 {
        if c.client.state() == SessionState::Active {
            return;
        }
        c.step();
    }
    panic!("premise: the client's new session opens");
}

#[test]
fn a_repeat_under_a_new_session_is_answered_with_its_entry_once_the_removal_s_block_is_durable() {
    let (shown, behind) = cut_behind(History::Below, Start::Restart, |_, c, pages, ready| {
        let first = invalidate(c, ready.key, ready.interval);
        let (token, early, _) = hold_the_block(c, pages, ready, (Some(first), "Invalidate", true));
        open_a_new_session(c);
        let repeat = invalidate(c, ready.key, ready.interval);
        let mut held = Vec::new();
        for _ in 0..ROUNDS {
            held.extend(round(c, Some(pages)).0);
        }
        held_at_the_cut(c, token, ready.lsn);
        c.control.release(token);
        let mut written = Vec::new();
        for _ in 0..ROUNDS {
            written.extend(round(c, Some(pages)).0);
        }
        (early, held, written, repeat)
    });
    let (early, held, written, repeat) = shown;
    assert!(
        !early && held.is_empty(),
        "neither the INVALIDATE nor its repeat under the new session was answered while the REMOVE's block \
         stood off the medium; the wrong form keeps the wait with the asker and answers the repeat from the \
         page: {held:?}"
    );
    assert_eq!(
        written,
        [repeat],
        "once the block is durable the entry's one INVALIDATED goes to the repeat's session"
    );
    assert!(
        behind.kept_out(),
        "behind the cut the victim reads missing: {behind:?}"
    );
}

#[test]
fn a_local_invalidate_is_acknowledged_once_its_removal_s_block_is_durable() {
    let (shown, behind) = cut_behind(History::Below, Start::Restart, |_, c, pages, ready| {
        hold_locally(c, &ready.key, ready.interval);
        let (token, _, mut held) = hold_the_block(c, pages, ready, (None, "Invalidate", true));
        for _ in 0..ROUNDS {
            held.extend(round(c, Some(pages)).1);
        }
        held_at_the_cut(c, token, ready.lsn);
        c.control.release(token);
        let mut written = Vec::new();
        for _ in 0..ROUNDS {
            written.extend(round(c, Some(pages)).1);
        }
        (held, written, (ready.key, interval_of(ready.interval)))
    });
    let (held, written, entry) = shown;
    assert!(
        held.is_empty(),
        "the page writes acknowledged no entry while the REMOVE's block stood off the medium: {held:?}"
    );
    assert_eq!(
        written,
        [entry],
        "the entry is acknowledged once, behind the durable block"
    );
    assert!(
        behind.kept_out(),
        "behind the cut the victim reads missing: {behind:?}"
    );
}

#[test]
fn a_journal_that_closes_in_the_wait_leaves_the_invalidate_and_its_repeat_unanswered() {
    let (shown, behind) = cut_behind(History::Below, Start::Restart, |_, c, pages, ready| {
        let first = invalidate(c, ready.key, ready.interval);
        let mut early = false;
        for _ in 0..64 {
            early |= round(c, Some(pages)).0 == Some(first);
            if !suffix_idle(c.storage) {
                break;
            }
        }
        // The removal's record stands in the journal's open block, which the close drops.
        let dropped = c.storage.with_suffix(|log| {
            let open = log.keeps(ready.lsn) && log.head() == ready.lsn;
            log.close();
            open && !log.keeps(ready.lsn)
        });
        assert_eq!(
            dropped,
            Ok(true),
            "premise: the journal closed with the removal's record in its open block {}",
            ready.lsn
        );
        let waited = early || answered(c, Some(pages), first, ROUNDS);
        let repeat = invalidate(c, ready.key, ready.interval);
        let repeated = answered(c, Some(pages), repeat, ROUNDS);
        assert_eq!(
            (durable(c), c.control.outstanding()),
            (ready.lsn, 0),
            "premise: no block of the closed journal was written"
        );
        (waited, repeated)
    });
    assert_eq!(
        shown,
        (false, false),
        "neither the INVALIDATE whose record the closed journal dropped nor the same client's repeat, which \
         found nothing resident and a committed page, was answered"
    );
    assert!(
        behind.served(),
        "the start serves the victim, whose removal no INVALIDATED acknowledged: {behind:?}"
    );
}

#[test]
fn a_stop_of_mutations_drops_a_waiting_invalidate_unanswered_and_the_resumed_tenure_answers_no_repeat()
 {
    let (shown, behind) = cut_behind(History::Below, Start::Restart, |_, c, pages, ready| {
        let first = invalidate(c, ready.key, ready.interval);
        let (token, early, _) = hold_the_block(c, pages, ready, (Some(first), "Invalidate", true));
        let now = c.step();
        c.owner.drain(DrainStage::Mutations, now);
        let stopped = early || answered(c, Some(pages), first, ROUNDS);
        let resumed = c.owner.resume(Resume::Cut);
        let repeat = invalidate(c, ready.key, ready.interval);
        let repeated = answered(c, Some(pages), repeat, ROUNDS);
        held_at_the_cut(c, token, ready.lsn);
        (resumed, stopped, repeated)
    });
    assert_eq!(
        shown,
        (true, false, false),
        "premise: the tenure resumed. The stop of mutations dropped the waiting INVALIDATE unanswered, and the \
         repeat behind the resume, which found nothing resident, was not answered from the page"
    );
    assert!(
        behind.served(),
        "the start serves the victim, whose removal no INVALIDATED acknowledged: {behind:?}"
    );
}

/// The rounds from an INVALIDATE's send to the round that brought its INVALIDATED, and `None` where 64 rounds
/// brought none.
fn rounds_to_the_answer(c: &mut Serving<'_>, pages: &mut Pages, request: u64) -> Option<u64> {
    (1..=64).find(|_| round(c, Some(pages)).0 == Some(request))
}

#[test]
fn an_invalidate_that_ends_a_version_inside_its_interval_is_answered_with_its_record_unwritten() {
    let (shown, behind) = cut_behind(History::Inside, Start::Restart, |_, c, pages, ready| {
        let removing = invalidate(c, ready.key, ready.interval);
        let removed = rounds_to_the_answer(c, pages, removing);
        let unwritten = durable(c) == ready.lsn && !suffix_idle(c.storage);
        let nothing = invalidate(c, object_key(STRANGER), ready.interval);
        let absent = rounds_to_the_answer(c, pages, nothing);
        (removed, absent, unwritten)
    });
    let (removed, absent, unwritten) = shown;
    println!(
        "removed-stays-out: rounds to the INVALIDATED: {removed:?} with a removal inside the interval, {absent:?} with none"
    );
    assert!(
        unwritten,
        "premise: the removal's record stood unwritten in the journal when its INVALIDATED arrived"
    );
    assert!(
        removed.is_some() && removed == absent,
        "an INVALIDATE that ends a version inside its interval waits for no record: it is answered in as many \
         rounds as one that ends nothing: {removed:?} against {absent:?}"
    );
    assert!(
        behind.kept_out(),
        "the committed page excludes the victim's version, and the start answers it missing: {behind:?}"
    );
}

/// NOT KEPT. The rule owes that the object stays invalidated behind the cut. This case holds one state in which it
/// does not: an eviction ended version 3 ahead of the INVALIDATE of versions 5 to 9, the eviction's record stood
/// unwritten, and the INVALIDATE, which found nothing resident and so ran no removal of its own, was acknowledged
/// on its page. The cut takes the eviction's record, and the start serves version 3. The wait of this module
/// stands with the removals that an INVALIDATE runs itself; the change that closes this state turns the case round
/// in its last assertion alone, which then reads that the start does not serve the victim.
#[test]
fn not_kept_a_version_that_an_eviction_ended_ahead_of_an_acknowledged_invalidate_is_served_again_behind_the_cut()
 {
    let (answered, behind) = cut_behind(History::Below, Start::Restart, |_, c, pages, ready| {
        let victim = (c.storage.fingerprint_of(&ready.key)).expect("premise: the key routes");
        let resident = |c: &Serving<'_>| c.resident().iter().any(|(of, _)| *of == victim.2);
        // The eviction takes older members first, and the retired allowance holds a few of them. So each round
        // of evictions that leaves the victim is written and certified, which returns its units, and the round
        // that ends the victim stays in the journal's open block.
        let mut lsn = ready.lsn;
        for _ in 0..4 {
            for _ in 0..8 {
                let step = c
                    .storage
                    .evict_step(&mut WorkBudget::new(1 << 16), |_, _| true);
                let step = step.expect("premise: an eviction step runs");
                if !resident(c) || step.beyond_allowance {
                    break;
                }
            }
            if !resident(c) {
                break;
            }
            lsn = settle_the_journal(c);
            c.owner.certify_to(lsn);
            c.run_until_quiet();
        }
        let ready = Ready { lsn, ..*ready };
        assert!(
            !resident(c) && durable(c) == ready.lsn,
            "premise: an eviction ended the victim, and its record is unwritten"
        );
        let request = invalidate(c, ready.key, ready.interval);
        let (token, mut seen, _) =
            hold_the_block(c, pages, &ready, (Some(request), "Evict", false));
        seen |= answered(c, Some(pages), request, ROUNDS);
        held_at_the_cut(c, token, ready.lsn);
        seen
    });
    assert!(
        answered,
        "premise: the INVALIDATE of versions 5 to 9, which found nothing resident, was acknowledged with the \
         eviction's record of version 3 off the medium"
    );
    assert!(
        behind.served(),
        "NOT KEPT: the start behind the cut serves version 3, which the eviction ended ahead of the \
         acknowledged INVALIDATE: {behind:?}"
    );
}

/// A warm start requires its log from the install on (`storage/volume/warm.rs`, the load's commit), so a warm
/// tenure has no time in which a removal goes unrecorded: ahead of the log's open the INVALIDATE ends nothing and
/// is not answered, and the removal that runs at the open appends its record and waits for it as any other.
#[test]
fn a_warm_tenure_ends_nothing_for_an_invalidate_ahead_of_its_log_s_open_and_its_removal_at_the_open_waits_for_its_record()
 {
    let mut world = World::new(4, false);
    world.uploads = true;
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    let first = |world: &mut World, c: &mut Serving<'_>, outcome: MetadataOutcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        assert!(c.open_suffix(&world.records), "premise: C's suffix opens");
        let label = replace_the_victim(world, c);
        settle_the_journal(c);
        label
    };
    let label = serve(&mut world, taken, Source::Named, first);

    let (restarted, _) = restart_of(&world, c_host());
    let restarted = restarted.expect("premise: C's restart");
    let session = restarted.session().get();
    let second = |world: &mut World, c: &mut Serving<'_>, outcome: MetadataOutcome| {
        assert_eq!(
            outcome,
            MetadataOutcome::Open,
            "premise: C loads warm again"
        );
        assert!(
            c.storage.awaits_open(),
            "premise: the warm tenure requires its log, which has not opened"
        );
        let mut pages = store_client(&world.records);
        let (key, interval) = (object_key(VICTIM), (5, 9));
        let request = invalidate(c, key, interval);
        let unopened = answered(c, Some(&mut pages), request, ROUNDS);
        let victim = (c.storage.fingerprint_of(&key)).expect("premise: the key routes");
        let resident = c.resident().iter().any(|(of, _)| *of == victim.2);
        assert!(c.open_suffix(&world.records), "premise: C's suffix opens");
        let ready = Ready {
            label,
            lsn: durable(c),
            key,
            interval,
            writes: true,
            session,
        };
        let (token, early, _) =
            hold_the_block(c, &mut pages, &ready, (Some(request), "Invalidate", true));
        let held = early || answered(c, Some(&mut pages), request, ROUNDS);
        held_at_the_cut(c, token, ready.lsn);
        c.control.release(token);
        let written = answered(c, Some(&mut pages), request, ROUNDS);
        (unopened, resident, held, written)
    };
    let shown = serve(&mut world, restarted, Source::Named, second);
    assert_eq!(
        shown,
        (false, true, false, true),
        "ahead of the log's open the INVALIDATE was not answered and the victim stayed resident; the removal at \
         the open was not answered while its REMOVE's block stood off the medium, and was answered behind it"
    );
    let behind = started(&mut world, Start::Restart, label);
    assert!(
        behind.kept_out(),
        "behind the cut the victim reads missing: {behind:?}"
    );
}
