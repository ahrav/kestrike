//! C acknowledges an INVALIDATE naming version 7 or 6 while its index holds version 8. Corruption of C's last log
//! block hides the replacement of version 7 from D.
//!
//! Under `docs/durability-guarantees.md`, versions named by an acknowledged INVALIDATE stay out across restart and
//! takeover.
//!
//! Tenure A leaves objects 1 to 4 in its checkpoint and is lost. C takes the shard over, loads warm and opens its
//! log. C publishes object 9 at version 7, and the log block with this publication lands. C publishes version 8 of
//! the key, replacing version 7, and serves it. C's owner takes an INVALIDATE of the key over the single version
//! `named`. C's index holds version 8, so the INVALIDATE leaves the index and the log unchanged. C acknowledges
//! the INVALIDATE with a coverage page write. C then writes its final log block containing the replacement and is
//! lost. The history flips every byte of that block on the media. A fresh host D takes the shard over, answers a
//! GET of the key, opens its own log, restarts on the same host and answers a GET of the key again.
//!
//! D replays the intact prefix of C's log, which restores version 7; the replacement's record lies in the flipped
//! block. An INVALIDATE of version 7 keeps that version out at both starts. An INVALIDATE of version 6 leaves
//! version 7 unnamed, and both starts serve it.
//!
//! The history oracle's INVALIDATE row covers every label of its object. Each INVALIDATE here names a single
//! version, so each case judges the bytes surfaced by the first GET of each start.

use super::held_write::durable;
use super::hold_order::{acknowledge, covered};
use super::readmitted::{fill_as, relabelled, restart_of};
use super::*;
use crate::storage::warm_sim::{block_unit, region};

/// C introduces `MEMBER` behind A's checkpoint and publishes it twice.
const MEMBER: u8 = 9;
/// C's first publication of the member; its log record lies below the flipped block.
const PUBLISHED: u64 = 7;
/// C's second publication of the member; its log record lies in the flipped block.
const REPLACEMENT: u64 = 8;
/// A's checkpoint contains object IDs `1..=CUT_OBJECTS`.
const CUT_OBJECTS: u8 = 4;

/// `Kind` classifies bootstrap outcomes after the block flip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The load restored the named checkpoint and the log behind it, then opened.
    Warm,
    /// The attach opened empty.
    Cold,
    Parked,
    Refused,
}

fn kind_of(serving: &Serving<'_>, outcome: MetadataOutcome) -> Kind {
    use crate::host::{Exit, serve::Rising};
    let warm = (serving.owner.certified()).is_some_and(|ends| ends.of_warm_load());
    match outcome {
        MetadataOutcome::Open if warm => Kind::Warm,
        MetadataOutcome::Open => Kind::Cold,
        _ if matches!(serving.risen, Some(Rising::Short(Exit::Held { .. }))) => Kind::Parked,
        _ => Kind::Refused,
    }
}

#[derive(Debug)]
struct Start {
    /// `covers.0` reports the start's fenced coverage of the named version, `covers.1` of version 7.
    covers: (bool, bool),
    /// Bytes surfaced by the start's first GET of the member.
    surfaced: Vec<u8>,
}

#[derive(Debug)]
struct Shown {
    /// Counts the entries C's coverage page writes acknowledged.
    acknowledged: usize,
    /// D's start, then D's restart.
    starts: Vec<Start>,
}

/// `get` includes member bytes the client received before a cut or failure.
fn get(world: &mut World, serving: &mut Serving<'_>) -> Vec<u8> {
    let known = world.objects.iter().find(|object| object.n == MEMBER);
    let labels = known.expect("premise: C published the member").labels();
    let from = world.events.len();
    let mut get = serving.ask(MEMBER, &labels);
    let ended = serving.finish(world, &mut get);
    assert!(
        ended.decided_by == Decider::Owner,
        "premise: the owner answers the GET of the member"
    );
    let bytes = world.events[from..].iter().find_map(|event| match event {
        Event::Read {
            n: MEMBER,
            answer: Answer::Hit(_, bytes) | Answer::Cut(_, bytes) | Answer::Failed(_, bytes),
            ..
        } if !bytes.is_empty() => Some(bytes.clone()),
        _ => None,
    });
    bytes.unwrap_or_default()
}

fn loaded_warm(serving: &Serving<'_>, outcome: MetadataOutcome) {
    let kind = kind_of(serving, outcome);
    assert_eq!(
        kind,
        Kind::Warm,
        "premise: a start behind the flipped block loads warm; its bootstrap ended {outcome:?}"
    );
    let warm = serving.owner.recovery_report().warm;
    assert_eq!(
        warm.installed + warm.omitted,
        u64::from(CUT_OBJECTS) + 1,
        "premise: the load applies A's cut and the publication of version 7: {warm:?}"
    );
}

fn first_answer(world: &mut World, serving: &mut Serving<'_>, named: u64) -> Start {
    let key = object_key(MEMBER);
    let covers = (
        covered(serving, &key, CacheVersion(named)),
        covered(serving, &key, CacheVersion(PUBLISHED)),
    );
    Start {
        covers,
        surfaced: get(world, serving),
    }
}

fn run(named: u64) -> Shown {
    let mut world = World::new(CUT_OBJECTS, false);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    let writer = |world: &mut World, c: &mut Serving<'_>, outcome: MetadataOutcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        assert!(c.open_suffix(&world.records), "premise: C's log opens");
        let published = c.fill_at(world, MEMBER, CacheVersion(PUBLISHED));
        assert!(published, "premise: C publishes the member at version 7");
        c.capture_pass();
        c.run_until_quiet();
        let first_bytes = content(MEMBER, first(MEMBER));
        assert_eq!(get(world, c), first_bytes, "premise: C serves version 7");
        let intact = durable(c);
        let label = relabelled(MEMBER, REPLACEMENT);
        let replaced = fill_as(world, c, MEMBER, REPLACEMENT, label);
        assert!(replaced, "premise: C publishes version 8 over version 7");
        let logged = |c: &Serving<'_>| {
            let log = c
                .storage
                .with_suffix(|log| (log.last_block(), log.next_seq()));
            log.expect("premise: the capture mutex is free")
        };
        let (replaced_in, records) = logged(c);
        let interval = Interval::new(CacheVersion(named), CacheVersion(named));
        let interval = interval.expect("an ordered interval");
        let mut budget = WorkBudget::new(1 << 20);
        let held = (c.owner).invalidate_interval(&object_key(MEMBER), interval, 4, &mut budget);
        let held = held.expect("premise: C's owner takes the INVALIDATE");
        assert!(
            held.is_some_and(|ended| ended.removed.is_none()),
            "premise: C's index holds version 8, and the INVALIDATE removes no entry"
        );
        let acknowledged = acknowledge(world, c);
        assert_eq!(
            c.owner.held_invalidations(),
            0,
            "premise: C's owner holds no INVALIDATE that awaits its acknowledgment"
        );
        assert_eq!(
            logged(c),
            (replaced_in, records),
            "premise: the INVALIDATE appends no record to C's log"
        );
        let second_bytes = content(MEMBER, label);
        assert_eq!(
            get(world, c),
            second_bytes,
            "premise: C serves version 8 behind the INVALIDATE"
        );
        c.capture_pass();
        c.run_until_quiet();
        (intact..durable(c), replaced_in, acknowledged)
    };
    let (flipped, replaced_in, acknowledged) = serve(&mut world, taken, Source::Named, writer);
    let published_in = (world.journaled.iter()).find(|(_, n, _)| *n == MEMBER);
    let published_in = published_in.map(|&(_, _, lsn)| lsn);
    assert!(
        published_in.is_some_and(|lsn| lsn < flipped.start),
        "premise: the publication of version 7 stands below the blocks {flipped:?}: {published_in:?}"
    );
    assert_eq!(
        flipped,
        replaced_in..replaced_in + 1,
        "premise: the replacement stands in one block, the last of C's log"
    );
    world.flip(block_unit(replaced_in));
    let behind = (flipped.end..region()).find(|&lsn| !world.as_written(block_unit(lsn).into()));
    assert_eq!(
        behind, None,
        "premise: the media hold no block of C's behind the flipped one"
    );

    world.designate_fresh();
    let (taken, _) = world.takeover(d_host());
    let taken = taken.expect("premise: D's takeover");
    let successor = |world: &mut World, d: &mut Serving<'_>, outcome: MetadataOutcome| {
        loaded_warm(d, outcome);
        let ends: Vec<u64> = d.raised().iter().map(|end| end.1).collect();
        assert_eq!(
            ends,
            [replaced_in],
            "premise: D's load reads C's log up to the block ahead of the flipped one"
        );
        let warm = d.owner.recovery_report().warm;
        assert_eq!(
            (warm.suffix_tails, warm.suffix_damage, warm.suffix_behind),
            (1, 0, 0),
            "premise: D's load takes the flipped block for the end of C's log, with no block behind it: {warm:?}"
        );
        let start = first_answer(world, d, named);
        assert!(d.open_suffix(&world.records), "premise: D's log opens");
        start
    };
    let mut starts = vec![serve(&mut world, taken, Source::Named, successor)];
    let (restarted, _) = restart_of(&world, d_host());
    let restarted = restarted.expect("premise: D's restart");
    let again = |world: &mut World, d: &mut Serving<'_>, outcome: MetadataOutcome| {
        loaded_warm(d, outcome);
        first_answer(world, d, named)
    };
    starts.push(serve(&mut world, restarted, Source::Named, again));
    Shown {
        acknowledged,
        starts,
    }
}

/// C acknowledges an INVALIDATE of version 7 while its index holds version 8, and D's load restores version 7 from
/// the intact prefix of C's log. On D's start and on its restart, the first GET of the key must surface nothing
/// or bytes that do not form a prefix of version 7's content.
///
/// C must record the INVALIDATE's interval in the coverage page before acknowledging it, even when its index holds
/// version 8. The recorded interval fences version 7 on both starts.
#[test]
fn no_start_behind_a_flipped_last_block_serves_a_replaced_version_that_an_acknowledged_invalidate_names()
 {
    let shown = run(PUBLISHED);
    let purged = content(MEMBER, first(MEMBER));
    for (at, start) in shown.starts.iter().enumerate() {
        let surfaced = &start.surfaced;
        assert!(
            surfaced.is_empty() || !purged.starts_with(surfaced),
            "start {at} behind the flipped block surfaced bytes of version 7, which C's acknowledged INVALIDATE \
             names (an owner that acknowledges with no coverage page write while its index holds version 8 \
             fails here): {shown:?}"
        );
    }
}

/// The INVALIDATE names version 6, one below the restored version, so version 7 lies above every acknowledged
/// interval and each start serves version 7's bytes.
#[test]
fn each_start_behind_a_flipped_last_block_serves_the_replaced_version_when_the_invalidate_names_the_version_below()
 {
    let shown = run(PUBLISHED - 1);
    assert_eq!(
        shown.acknowledged, 1,
        "premise: one coverage page write acknowledges the INVALIDATE of version 6: {shown:?}"
    );
    let published = content(MEMBER, first(MEMBER));
    for (at, start) in shown.starts.iter().enumerate() {
        assert_eq!(
            start.covers,
            (true, false),
            "premise: start {at}'s fenced coverage covers version 6 and admits version 7: {shown:?}"
        );
        assert_eq!(
            start.surfaced, published,
            "start {at} behind the flipped block serves the bytes of version 7, which no INVALIDATE names: \
             {shown:?}"
        );
    }
}
