//! An INVALIDATE for versions 3 to 5 of one key, judged by what the next tenure serves of that key.
//!
//! An acknowledged one preserves the key's version 7 object across a warm restart or takeover. One whose coverage page
//! write committed and whose owner was lost with no answer given leaves versions 3, 4 and 5 out of the next tenure,
//! which serves version 6, the first above the range. Version 2, the last below it, is out as well: the range's entry
//! does not hold it, so the owner sends the record of its removal to the media ahead of the page write, and the next
//! tenure's load applies that record. Where that page write did not
//! commit, the next tenure serves versions 3, 4 and 5 too.

use super::hold_order::{acknowledge, covered};
use super::readmitted::restart_of;
use super::*;
use crate::failover::records::CoveragePage;
use crate::storage::page_coverage::{Interval, encode_entries};
use crate::storage::store::sim::Arm;
use crate::storage::{CacheVersion, WorkBudget};

const MEMBER: u8 = 9;
const PUBLISHED: CacheVersion = CacheVersion(7);
const NAMED: (u64, u64) = (3, 5);

#[derive(Debug)]
struct Seen {
    removed: bool,
    writer_served: Vec<u8>,
    outcome: MetadataOutcome,
    successor_served: Vec<u8>,
    named_covered: bool,
    published_covered: bool,
    oracle: Option<String>,
}

fn run(restart: bool) -> Seen {
    let mut world = World::new(4, false);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    let (removed, writer_served) = serve(
        &mut world,
        taken,
        Source::Named,
        |world, serving, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
            assert!(
                serving.open_suffix(&world.records),
                "premise: C's suffix opens"
            );
            assert!(
                serving.fill_at(world, MEMBER, PUBLISHED),
                "premise: the owner publishes the member at version 7"
            );
            let named = Interval::new(CacheVersion(NAMED.0), CacheVersion(NAMED.1));
            let mut budget = WorkBudget::new(1 << 20);
            let held = (serving.owner)
                .invalidate_interval(&object_key(MEMBER), named.unwrap(), 4, &mut budget)
                .expect("premise: the owner takes the INVALIDATE");
            assert_eq!(
                acknowledge(world, serving),
                1,
                "premise: the page write acknowledges the INVALIDATE"
            );
            serving.capture_pass();
            serving.run_until_quiet();
            let removed = held.is_some_and(|ended| ended.removed.is_some());
            let joined = world.join_fill(serving, MEMBER);
            assert!(
                removed || joined,
                "premise: the member is resident at the tenure's end"
            );
            (removed, serving.read_all(world))
        },
    );
    let taken = if restart {
        restart_of(&world, c_host())
            .0
            .expect("premise: C's restart")
    } else {
        world.designate_fresh();
        let (taken, _) = world.takeover(d_host());
        taken.expect("premise: D's takeover")
    };
    let (outcome, successor_served, named_covered, published_covered) = serve(
        &mut world,
        taken,
        Source::Named,
        |world, serving, outcome| {
            let served = serving.read_all(world);
            let member = object_key(MEMBER);
            let named =
                (NAMED.0..=NAMED.1).all(|version| covered(serving, &member, CacheVersion(version)));
            (outcome, served, named, covered(serving, &member, PUBLISHED))
        },
    );
    let oracle = match world.judged() {
        Ok(_) => None,
        Err(verdict) => Some(format!("{verdict:?}")),
    };
    Seen {
        removed,
        writer_served,
        outcome,
        successor_served,
        named_covered,
        published_covered,
        oracle,
    }
}

fn serves_the_member_and_covers_the_named_versions(restart: bool) {
    let seen = run(restart);
    assert!(
        !seen.removed && seen.writer_served.contains(&MEMBER),
        "the INVALIDATE of versions 3 to 5 leaves the member at version 7 and its tenure serves it: {seen:?}"
    );
    assert_eq!(
        seen.outcome,
        MetadataOutcome::Open,
        "premise: the successor's warm load opens: {seen:?}"
    );
    assert!(
        seen.successor_served.contains(&MEMBER),
        "the successor serves the member: {seen:?}"
    );
    assert!(
        seen.named_covered && !seen.published_covered,
        "the successor's coverage covers versions 3 to 5 of the key and admits version 7: {seen:?}"
    );
    assert!(
        seen.oracle.is_none(),
        "the history oracle passes the history: {seen:?}"
    );
}

#[test]
fn a_takeover_behind_an_acknowledged_invalidate_below_the_member_serves_the_member() {
    serves_the_member_and_covers_the_named_versions(false);
}

#[test]
fn a_restart_behind_an_acknowledged_invalidate_below_the_member_serves_the_member() {
    serves_the_member_and_covers_the_named_versions(true);
}

/// What D made of the member behind C's unanswered INVALIDATE.
#[derive(Debug)]
struct Behind {
    answer: (Fetched, Vec<u8>),
    /// The entries D's load installed and those it omitted.
    loaded: (u64, u64),
    judged: Result<Vec<Preserved>, Verdict>,
}

/// C publishes the member at `version` and makes its INSERT record durable. C's owner takes its client's INVALIDATE of
/// the versions [`NAMED`] and issues the page write, which the store applies exactly where `committed`. Its reply is
/// unknown either way, so the owner answers no client. C's host is lost there: D takes over inside C's tenure, so C
/// takes no turn behind the cut, and starts from A's checkpoint, C's suffix and the stored pages. The world draws
/// nothing, so a run replays from its row.
///
/// The history records the INVALIDATE where it names the member's version, as unanswered with what its page write left
/// of the member. It records none where the INVALIDATE names other versions, since the event stands for every label of
/// its object, save below the range: there it records the INVALIDATE as unanswered with the record of its removal,
/// which D's load applies.
fn lost_unanswered(row: &str, version: u64, committed: bool) -> Behind {
    let mut world = World::new(4, false);
    // The owner declines a wire INVALIDATE of a principal that may not upload.
    world.uploads = true;
    let page = world.page_key(MEMBER);
    let writes_of_page = |world: &World| {
        let store = world.records.0.borrow();
        let replied = store.replied.get(&page).copied().unwrap_or(0);
        (store.commit_count(&page), replied)
    };
    let (answer, loaded) = serve_taken(&mut world, c_host(), |world, c, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise, {row}: C loads");
        let opened = c.open_suffix(&world.records);
        assert!(opened, "premise, {row}: C's suffix opens");
        let published = c.fill_at(world, MEMBER, CacheVersion(version));
        assert!(published, "premise, {row}: C publishes the member");
        c.capture_pass();
        c.run_until_quiet();
        assert!(world.join_fill(c, MEMBER), "premise, {row}: it is resident");
        let sweep = c.read_all(world);
        assert_eq!(sweep, [1, 2, 3, 4, MEMBER], "premise, {row}: C serves it");

        let device_writes = c.control.accepted(Operation::Write);
        let lsn = super::held_write::durable(c);
        let sent = (c.client).invalidate(object_key(MEMBER), NAMED.0, NAMED.1);
        assert!(
            sent.is_ok(),
            "premise, {row}: the link takes the INVALIDATE"
        );
        for _ in 0..30 {
            c.step();
        }
        let held = c.owner.held_invalidations();
        assert_eq!(held, 1, "premise, {row}: C's owner holds the INVALIDATE");
        let before = writes_of_page(world);
        world.records.schedule(Arm::Timeout { commit: committed });
        let (mut client, mut acknowledged) = (store_client(&world.records), Vec::new());
        let now = c.time();
        let covered = (c.owner).cover_pending(&mut client, &mut acknowledged, now);
        assert_eq!(covered, Ok(()), "premise, {row}: C keeps its fencing");
        // An answer that the page write had queued would reach the client in these rounds.
        for _ in 0..30 {
            c.step();
        }
        assert_eq!(
            writes_of_page(world),
            (before.0 + usize::from(committed), before.1),
            "premise, {row}: the page write committed as the row says and its reply is unknown"
        );
        assert_eq!(
            (acknowledged.len(), c.client.take_invalidated()),
            (0, None),
            "premise, {row}: no answer reached the client"
        );
        // The removal of a nonzero version below the range ends an object that the range's entry does not keep out,
        // so the owner sends its record ahead of the page write (REMOVED-STAYS-OUT of `net/owner.rs`). Every other
        // row's removal, where one runs, stays in the journal's open block.
        let below = version != 0 && version < NAMED.0;
        assert_eq!(
            c.control.accepted(Operation::Write),
            device_writes + usize::from(below),
            "premise, {row}: a record of the removal is on the media exactly where the removal ended a version \
             below the range"
        );
        let frozen = below.then(|| {
            let session = crate::net::ownership::session_of(c.tenure.g as u32, c.tenure.a as u32);
            let media = c.control.shared_media();
            let written =
                crate::storage::warm_sim::range_records(&media.borrow(), session, lsn..lsn + 1);
            match written.as_slice() {
                [crate::storage::warm_sim::SuffixRecord::Remove { identity, .. }] => {
                    identity.allocation
                }
                other => {
                    panic!("premise, {row}: block {lsn} holds the member's REMOVE alone: {other:?}")
                }
            }
        });

        world.designate_fresh();
        c.idle_device();
        let (taken, _) = world.takeover(d_host());
        let taken = taken.expect("premise: D's takeover");
        assert!(c.deposed(), "premise, {row}: C was deposed");
        let stored = store_client(&world.records).read::<CoveragePage>(page);
        let stored = stored.expect("premise: the page reads").into_value();
        let named = Interval::new(CacheVersion(NAMED.0), CacheVersion(NAMED.1)).unwrap();
        let (entries, left) = match committed {
            true => (
                encode_entries(&[(object_key(MEMBER), named)]),
                Left::Covered,
            ),
            false => (Vec::new(), Left::Neither),
        };
        assert_eq!(
            (stored.fence, stored.saturated, stored.entries),
            (taken.session().get(), false, entries),
            "premise, {row}: the page that D fenced holds the INVALIDATE's entry alone where its write committed, and no entry otherwise"
        );
        if (NAMED.0..=NAMED.1).contains(&version) {
            world.events.push(Event::Unanswered {
                n: MEMBER,
                label: first(MEMBER),
                tenure: c.tenure,
                left: Some(left),
            });
        }
        if let Some(frozen) = frozen {
            world.events.push(Event::Unanswered {
                n: MEMBER,
                label: first(MEMBER),
                tenure: c.tenure,
                left: Some(Left::Removed { frozen }),
            });
        }
        let saved = Some(world.a.named);
        serve(world, taken, Source::Named, |world, d, outcome| {
            assert_eq!(
                (outcome, d.restores),
                (MetadataOutcome::Open, saved),
                "premise, {row}: D's start loads the checkpoint that A saved"
            );
            let warm = d.owner.recovery_report().warm;
            let mut get = d.ask(MEMBER, &[first(MEMBER)]);
            let outcome = d.finish(world, &mut get).outcome;
            d.read_all(world);
            ((outcome, get.bytes), (warm.installed, warm.omitted))
        })
    });
    Behind {
        answer,
        loaded,
        judged: world.judged(),
    }
}

/// A start leaves out each version that a committed coverage entry of its key contains, both ends included, whether or
/// not its owner answered, and no other nonzero version of the key. The property is RETAINED-OR-REFUSED of the warm load
/// over CARRY-FORWARD of the coverage, and the obligation record
/// `unanswered-invalidate-leaves-its-entry-out-exactly-where-the-store-or-the-media-hold-its-removal` states it for an
/// unanswered INVALIDATE. Each row publishes the member at one version of its key.
///
/// The load's count of omitted entries shows that no lost record kept a missed one out. No count names the cover: an
/// entry with an absent expiry pair counts as a covered one does. So each missed version has a second row, whose page
/// write did not commit. D restores and serves that version there, so the committed range alone keeps it out.
///
/// C's owner removes a member at or below the top of the range as it takes the INVALIDATE, so version 2 is gone for the
/// rest of C's tenure. No interval holds version 2, so only the record of its removal keeps it out of a later start,
/// and the owner sends that record to the media ahead of the page write: D's load applies it, installs the four
/// captured objects, omits none by the coverage and answers version 2 missing. An owner that answered from the page
/// alone left that record in its open block, and D restored version 2.
#[test]
fn a_takeover_behind_an_unanswered_invalidate_misses_each_version_of_its_range_and_serves_the_next_above()
 {
    let served = ((Fetched::Complete, content(MEMBER, first(MEMBER))), (5, 0));
    let covered = ((Fetched::Missing, Vec::new()), (4, 1));
    let removed = ((Fetched::Missing, Vec::new()), (4, 0));
    let rows = [
        ("the low end of the range", 3, true, &covered),
        ("inside the range", 4, true, &covered),
        ("the top of the range", 5, true, &covered),
        ("directly above the range", 6, true, &served),
        ("directly below the range", 2, true, &removed),
        ("the low end, no page write committed", 3, false, &served),
        ("inside, no page write committed", 4, false, &served),
        ("the top, no page write committed", 5, false, &served),
    ];
    for (row, version, committed, (answer, loaded)) in rows {
        let behind = lost_unanswered(row, version, committed);
        println!("{row}, version {version}: {behind:?}");
        assert_eq!(&behind.answer, answer, "{row}: D's answer to the GET");
        assert_eq!(&behind.loaded, loaded, "{row}: D's load, {behind:?}");
        assert!(behind.judged.is_ok(), "{row}: the oracle, {behind:?}");
    }
}
