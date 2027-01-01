//! A fault-free history of two takeovers in which the first successor publishes an object between the held
//! INVALIDATEs of its key, judged by the history oracle and by what the second successor serves.
//!
//! The property is the retention the takeover histories judge by the oracle's rule "a retained entry outside every
//! damage set was lost on host loss": an object a tenure published and acknowledged before its boundary, whose
//! version no acknowledged INVALIDATE covers and whose units no fault touched, is served its exact bytes by the
//! next tenure.
//!
//! The history. Tenure A leaves objects 1 to 4 in its checkpoint and is lost. C takes the shard over, loads warm,
//! opens its suffix and serves. C's owner takes four INVALIDATEs of the key of object 9, of versions 1, 5, 9 and 13,
//! each acknowledged by its page write, so the key holds four intervals, the bound of this world's fencing. C's
//! owner then holds a burst: the key's versions 17 and 30 and a number of other keys that no object has, spread
//! over the two coverage pages. With all of them held the coverage admits the key at version 20, and C publishes
//! object 9 at version 20 through `Owner::publish_fill` and serves it. `Owner::cover_pending` writes the pages and
//! acknowledges the burst. C runs a capture pass, which seals its suffix records, serves object 9 once more, runs
//! until its device is quiet and is lost. The reconciler designates a fresh host D, which takes the shard over by
//! `Takeover::run`, loads warm and reads every object.
//!
//! No INVALIDATE names version 20 of the key, so D must serve object 9. A page write merges a page's entries in
//! the order it is given them, and the interval a fifth entry of one key joins depends on that order: held as
//! version 17 and then version 30, the key's intervals are [1, 17] and [30, 30]; merged as version 30 and then
//! version 17, they are the hull [1, 30], which covers version 20. D serves object 9 only when the page write
//! merges a page's entries in the order they were held, whatever the length of the burst.
//!
//! The INVALIDATEs of this history name versions other than the published one and keys of no object, and the
//! world's history event for an INVALIDATE means the world's own interval [0, 0], so the history handed to the
//! oracle holds none of them; each test also asserts directly that D serves object 9.
//!
//! The saturated page. A second history ([`saturating`]) puts INVALIDATEs of keys that no object has on the coverage
//! page of object 1. Past the page's cap the acknowledging write stores the page saturated, and the next warm load
//! omits every object of the page, though no INVALIDATE named one. The history hands the oracle the saturated page as
//! a cause of its own ([`World::note_saturated`]), and the oracle counts each of those objects as omitted. Where the
//! page is stored saturated below its cap, the history hands no cause and fails as a loss.

use super::*;
use crate::failover::records::{CoveragePage, PageFormat};
use crate::failover::takeover::tests::rewrite_volume;
use crate::oracle::{Inconclusive, Rule, without};
use crate::storage::page_coverage::{Interval, encode_entries, page_of};
use crate::storage::store::{Outcome as Wrote, Write};
use crate::storage::{CacheVersion, WorkBudget};

/// The object the first successor publishes: no object of tenure A's cut.
const MEMBER: u8 = 9;
/// The version it is published at: between the two INVALIDATEs of its key that the burst holds.
const PUBLISHED: CacheVersion = CacheVersion(20);

/// What one run of the history saw.
#[derive(Debug)]
struct Seen {
    /// The INVALIDATEs held when the burst's page writes ran.
    pending: usize,
    /// The objects the publishing tenure served in its last sweep, after every INVALIDATE was acknowledged.
    writer_served: Vec<u8>,
    /// Whether that tenure's coverage covered the published version after the page writes.
    covered: bool,
    /// The outcome of the next successor's warm load.
    outcome: MetadataOutcome,
    /// The objects the next successor served in its sweep.
    successor_served: Vec<u8>,
    /// The history oracle's verdict on the whole history when it is no pass.
    oracle: Option<String>,
}

fn one(version: u64) -> Interval {
    Interval::new(CacheVersion(version), CacheVersion(version)).expect("an ordered interval")
}

/// The `i`th other key: a key of page `page` that no object of the history has.
fn other_key(i: u64, pages: std::num::NonZeroU16, page: u16) -> [u8; 32] {
    let found = (0..1 << 16).find_map(|salt: u64| {
        let mut bytes = [0xEE; 32];
        bytes[..8].copy_from_slice(&((1 << 40) + (i << 16) + salt).to_le_bytes());
        let fresh = (1..=u8::MAX).all(|n| object_key(n) != bytes);
        (page_of(&bytes, pages) == page && fresh).then_some(bytes)
    });
    found.expect("premise: some key of the family lives on the page")
}

/// The owner takes INVALIDATE(`key`, `interval`) and holds it toward its page write.
pub(super) fn hold(serving: &mut Serving<'_>, key: &[u8; 32], interval: Interval) {
    let mut budget = WorkBudget::new(1 << 20);
    (serving.owner)
        .invalidate_interval(key, interval, 4, &mut budget)
        .expect("premise: the owner takes the INVALIDATE");
}

/// Whether the tenure's coverage covers `version` of `key`.
pub(super) fn covered(serving: &mut Serving<'_>, key: &[u8; 32], version: CacheVersion) -> bool {
    (serving.owner.coverage_mut())
        .expect("premise: the tenure's fencing is installed")
        .coverage()
        .expect("premise: every page is fenced")
        .covers(key, version)
}

/// Runs the held INVALIDATEs through their page writes; returns how many the owner acknowledged. The world counts each
/// acknowledged entry on its page.
pub(super) fn acknowledge(world: &mut World, serving: &mut Serving<'_>) -> usize {
    let mut acknowledged = Vec::new();
    for _ in 0..64 {
        let now = serving.step();
        let mut client = store_client(&world.records);
        (serving.owner)
            .cover_pending(&mut client, &mut acknowledged, now)
            .expect("premise: the tenure keeps its fencing");
        if serving.owner.held_invalidations() == 0 {
            break;
        }
    }
    world.note_acknowledged(serving.tenure, &acknowledged);
    acknowledged.len()
}

/// Runs the module's history. The burst holds the member's two INVALIDATEs and `others` INVALIDATEs of other keys,
/// whose pages `arrangement` chooses.
fn run(others: u64, arrangement: u8) -> Seen {
    let mut world = World::new(4, false);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    let (pending, writer_served, covered) = serve(
        &mut world,
        taken,
        Source::Named,
        |world, serving, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
            assert!(
                serving.open_suffix(&world.records),
                "premise: C's suffix opens"
            );
            let pages = restart_tests::shard_now(&world.records).pages;
            let member = object_key(MEMBER);
            let own = page_of(&member, pages);
            let other = (own + 1) % pages.get();

            // Four acknowledged INVALIDATEs of the member's key: its intervals reach the bound.
            for version in [1, 5, 9, 13] {
                hold(serving, &member, one(version));
                assert_eq!(
                    acknowledge(world, serving),
                    1,
                    "premise: the owner acknowledges the INVALIDATE of version {version}"
                );
            }
            assert!(
                !covered(serving, &member, CacheVersion(3)),
                "premise: four intervals of one key are kept apart"
            );

            // The burst, held and not yet written.
            hold(serving, &member, one(17));
            assert!(
                covered(serving, &member, CacheVersion(3)) && !covered(serving, &member, PUBLISHED),
                "premise: the fifth interval makes the hull [1, 17]"
            );
            hold(serving, &member, one(30));
            for i in 0..others {
                let page = match arrangement {
                    0 => [other, own][(i % 2) as usize],
                    1 => [own, other][(i % 2) as usize],
                    2 => [other, own, own][(i % 3) as usize],
                    _ => [own, other, other][(i % 3) as usize],
                };
                hold(serving, &other_key(i, pages, page), one(1));
            }
            let pending = serving.owner.held_invalidations();
            assert!(
                !covered(serving, &member, PUBLISHED),
                "premise: with every INVALIDATE held the coverage admits the member at version 20"
            );

            // The member is published at version 20 under the open suffix and served.
            assert!(
                serving.fill_at(world, MEMBER, PUBLISHED),
                "premise: the owner publishes the member at version 20"
            );
            assert!(
                serving.read_all(world).contains(&MEMBER),
                "premise: the owner serves the member"
            );

            // The page writes acknowledge the burst.
            assert_eq!(
                acknowledge(world, serving),
                pending,
                "premise: every held INVALIDATE is acknowledged"
            );
            // A capture pass over the tenure's membership seals the tenure's suffix records, and the tenure
            // runs on until its device is quiet, as a tenure of the cycle histories does before its cut.
            serving.capture_pass();
            serving.run_until_quiet();
            // The fill joins the retained set on its payload unit.
            let joined = world.join_fill(serving, MEMBER);
            assert!(
                joined,
                "premise: the member is resident at the tenure's end"
            );
            let served = serving.read_all(world);
            (pending, served, covered(serving, &member, PUBLISHED))
        },
    );

    // C's host is lost. The reconciler designates a fresh host, which takes the shard over and loads warm.
    world.designate_fresh();
    let (taken, _) = world.takeover(d_host());
    let taken = taken.expect("premise: D's takeover");
    let (outcome, successor_served) = serve(
        &mut world,
        taken,
        Source::Named,
        |world, serving, outcome| (outcome, serving.read_all(world)),
    );
    let oracle = match world.judged() {
        Ok(_) => None,
        Err(verdict) => Some(format!("{verdict:?}")),
    };
    Seen {
        pending,
        writer_served,
        covered,
        outcome,
        successor_served,
        oracle,
    }
}

/// Sibling: the same history with a burst of 20 held INVALIDATEs, in each arrangement of the two pages. The lost
/// tenure's coverage does not cover the member after the page writes, the successor serves the member, and the
/// oracle passes the history.
#[test]
fn a_takeover_after_a_burst_of_twenty_serves_the_member() {
    for arrangement in 0..4 {
        let seen = run(18, arrangement);
        assert_eq!(seen.pending, 20, "premise: {seen:?}");
        assert!(
            seen.writer_served.contains(&MEMBER) && !seen.covered,
            "arrangement {arrangement}: {seen:?}"
        );
        assert_eq!(
            seen.outcome,
            MetadataOutcome::Open,
            "arrangement {arrangement}: {seen:?}"
        );
        assert!(
            seen.successor_served.contains(&MEMBER) && seen.oracle.is_none(),
            "arrangement {arrangement}: {seen:?}"
        );
    }
}

/// A takeover serves the member after bursts of 21, 22, 24 and 32 held INVALIDATEs, none of which names version 20
/// of the member's key, in each arrangement of the two pages. The lost tenure published the member, served it to
/// its end and recorded it in its suffix, and no fault touched it, so it is a retained entry: the successor's warm
/// load opens, the successor serves the member, and the oracle passes the history.
#[test]
fn a_takeover_serves_a_member_published_after_the_last_invalidate_of_its_key() {
    for others in [19, 20, 22, 30] {
        for arrangement in 0..4 {
            let seen = run(others, arrangement);
            assert!(
                seen.writer_served.contains(&MEMBER),
                "premise: the lost tenure served the member to its end: {seen:?}"
            );
            assert_eq!(
                seen.outcome,
                MetadataOutcome::Open,
                "premise: the successor's warm load opens: {seen:?}"
            );
            assert!(
                seen.successor_served.contains(&MEMBER),
                "a fault-free takeover lost object {MEMBER}, which the lost tenure published at version 20 after \
                 its last INVALIDATE of the key, with all {} INVALIDATEs of the burst held, and served until \
                 its end; no INVALIDATE names version 20. The lost tenure's coverage covered it after the page \
                 writes: {}. Burst of {others} other keys, arrangement {arrangement}. {seen:?}",
                seen.pending,
                seen.covered
            );
            assert!(
                seen.oracle.is_none(),
                "the history oracle fails the history: {seen:?}"
            );
        }
    }
}

/// The INVALIDATEs held ahead of one run of the page writes, at most.
const BATCH: usize = 64;

/// How a history of [`saturating`] fills the coverage page of object 1.
#[derive(Debug, Clone, Copy)]
struct Fill {
    /// Whether the page is stored saturated, with no entry, behind C's load and ahead of C's last INVALIDATE.
    planted: bool,
    /// The keys of no object on the page whose INVALIDATEs C acknowledges.
    others: u64,
}

/// What a history of [`saturating`] shows.
#[derive(Debug)]
struct Filled {
    /// The objects on the page of object 1.
    on_page: Vec<u8>,
    /// Whether the page reads saturated at the end of C's tenure.
    saturated: bool,
    /// The entries that C's warm load omitted, and the objects that C served ahead of the INVALIDATEs.
    writer: (u64, Vec<u8>),
    /// The entries that D's warm load omitted, and the objects that D served.
    successor: (u64, Vec<u8>),
}

/// Objects 1 to 4 stand in tenure A's checkpoint, and A is lost. C takes the shard over, loads warm, serves every
/// object it holds, and acknowledges the INVALIDATEs of `fill` in batches of at most [`BATCH`], the last one alone. C
/// is lost, and D takes the shard over, loads warm and reads every object. Returns the world, whose history is not
/// judged yet.
fn saturating(fill: Fill) -> (World, Filled) {
    let mut world = World::new(4, false);
    let page = world.page_key(1);
    let on_page: Vec<u8> = (1..=4).filter(|&n| world.page_key(n) == page).collect();
    let omitted = |serving: &Serving<'_>| serving.owner.recovery_report().warm.omitted;
    let writer = serve_taken(&mut world, c_host(), |world, serving, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        let served = serving.read_all(world);
        let pages = world.stored_record().pages;
        let own = page_of(&object_key(1), pages);
        let others: Vec<u64> = (0..fill.others).collect();
        let (ahead, last) = others.split_at(others.len() - 1);
        assert_eq!(last.len(), 1, "premise: the last INVALIDATE stands alone");
        for batch in ahead.chunks(BATCH).chain([last]) {
            if fill.planted && batch == last {
                let mut client = store_client(&world.records);
                let read = client.read::<CoveragePage>(page).expect("a stored page");
                let stored = CoveragePage {
                    saturated: true,
                    entries: Vec::new(),
                    ..read.value().clone()
                };
                client.replace(&read, stored).expect("the page commits");
            }
            for &i in batch {
                hold(serving, &other_key(i, pages, own), interval());
            }
            assert_eq!(
                acknowledge(world, serving),
                batch.len(),
                "premise: the owner acknowledges every held INVALIDATE"
            );
        }
        let counted = world.page_entries[&own].len();
        assert_eq!(counted as u64, fill.others, "premise: each is an entry");
        (omitted(serving), served)
    });
    let saturated = {
        let mut client = store_client(&world.records);
        let read = client.read::<CoveragePage>(page).expect("a stored page");
        read.value().saturated
    };
    world.designate_fresh();
    let successor = serve_taken(&mut world, d_host(), |world, serving, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: D loads warm");
        (omitted(serving), serving.read_all(world))
    });
    let seen = Filled {
        on_page,
        saturated,
        writer,
        successor,
    };
    println!("{fill:?}: {seen:?}");
    (world, seen)
}

/// One INVALIDATE past the 84 that the page holds.
const PAST_THE_CAP: Fill = Fill {
    planted: false,
    others: 85,
};

/// INVALIDATEs of keys that no object has, one more than the page holds, store the page saturated. C served every
/// object ahead of them. D's load omits objects 1 and 2, which lie on the page, and D serves neither, and D serves the
/// objects off the page exact. The oracle passes the history: D's account holds all four objects as members and
/// counts the page's objects as omitted.
#[test]
fn a_page_that_other_keys_saturate_omits_its_objects_at_the_next_load_and_the_oracle_counts_them() {
    let (world, seen) = saturating(PAST_THE_CAP);
    assert!(seen.saturated, "{seen:?}");
    assert_eq!(seen.on_page, [1, 2], "{seen:?}");
    assert_eq!(seen.writer, (0, vec![1, 2, 3, 4]), "{seen:?}");
    assert_eq!(seen.successor, (2, vec![3, 4]), "{seen:?}");
    let accounts = world.judged();
    let accounts = accounts.unwrap_or_else(|verdict| panic!("{verdict:?}"));
    let [writer, successor] = accounts.as_slice() else {
        panic!("one account for C and one for D: {accounts:?}");
    };
    assert_eq!((writer.members, writer.served), (4, 4));
    assert_eq!((successor.members, successor.served), (4, 2));
    assert_eq!(successor.served_bytes, bytes_of(2));
    let on_page = [1, 2].map(|n| (KeyId(n), first(n)));
    assert_eq!(
        (&writer.omitted[..], &successor.omitted[..]),
        (&[][..], &on_page[..])
    );
    assert_eq!(
        (&writer.excused[..], &successor.excused[..]),
        (&[][..], &[][..])
    );
}

/// INVALIDATEs up to the 84 that the page holds leave it unsaturated: D's load omits nothing, D serves every object,
/// and no account counts an omitted one.
#[test]
fn a_page_that_other_keys_leave_below_its_cap_omits_no_object_at_the_next_load() {
    for others in [42, 84] {
        let (world, seen) = saturating(Fill {
            planted: false,
            others,
        });
        let every = (0, vec![1, 2, 3, 4]);
        assert!(!seen.saturated, "{seen:?}");
        assert_eq!((&seen.writer, &seen.successor), (&every, &every));
        let accounts = world.judged();
        let accounts = accounts.unwrap_or_else(|verdict| panic!("{verdict:?}"));
        let counts = (accounts.iter())
            .map(|account| (account.members, account.served, account.omitted.len()));
        assert_eq!(counts.collect::<Vec<_>>(), [(4, 4, 0); 2]);
    }
}

/// The control of the history's own count: the page is stored saturated behind C's load with no entry behind it, and
/// C acknowledges its first INVALIDATE on it, or its 84th, the last that fits. C served every object, and D's load
/// omits the page's objects as it does past the cap. The history hands no cause, so the oracle fails it as D's loss.
#[test]
fn control_a_page_stored_saturated_below_its_cap_fails_as_lost_on_host_loss() {
    let lost = "a retained entry outside every damage set was lost on host loss";
    for others in [1, 84] {
        let (world, seen) = saturating(Fill {
            planted: true,
            others,
        });
        assert!(seen.saturated, "{seen:?}");
        assert_eq!(seen.writer, (0, vec![1, 2, 3, 4]), "{seen:?}");
        assert_eq!(seen.successor, (2, vec![3, 4]), "{seen:?}");
        assert_eq!(handed(&world), []);
        assert_eq!(violated(world.judged()), (Obligation::Restart, lost));
    }
}

/// The control of the oracle's rule: the history past the cap fails as a loss with the rule taken out.
#[test]
fn control_a_saturated_page_with_its_rule_taken_out_fails_as_lost_on_host_loss() {
    let (world, seen) = saturating(PAST_THE_CAP);
    assert!(seen.saturated, "{seen:?}");
    let judged = without(Rule::SaturatedPage, || world.judged());
    let lost = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(violated(judged), (Obligation::Restart, lost));
}

/// The history of [`PAST_THE_CAP`] in which D's load lost object 3 beside objects 1 and 2, which it left out for their
/// page: object 3 has a page row laid by hand ahead of D's activation, D neither restored nor read it, and D's report
/// counts one installed entry fewer. The report's three counts are then three entries, against the four that the cut
/// captured.
pub(super) fn lost_beside_left_out() -> World {
    let (mut world, seen) = saturating(PAST_THE_CAP);
    assert_eq!(seen.successor, (2, vec![3, 4]), "{seen:?}");
    let activated = |event: &Event| matches!(event, Event::Activate { tenure: D, .. });
    let at = world.events.iter().position(activated);
    let row = Event::PageSaturated { n: 3, tenure: C };
    world.events.insert(at.expect("D's activation"), row);
    world.events.retain(|event| {
        !matches!(
            event,
            Event::Restore {
                n: 3,
                tenure: D,
                ..
            } | Event::Read {
                n: 3,
                tenure: D,
                ..
            }
        )
    });
    let load = world.loads.last_mut().expect("D's load");
    load.report.warm.installed -= 1;
    world
}

const LOST: (Obligation, &str) = (
    Obligation::Restart,
    "a retained entry outside every damage set was lost on host loss",
);

/// The indices of the rows of a load's commit in `world`'s events, in their order.
fn commits(world: &World) -> Vec<usize> {
    let ended = |at: &usize| matches!(world.events[*at], Event::Loaded { .. });
    (0..world.events.len()).filter(ended).collect()
}

/// A load's credit is decided once over the whole history. D's load lost object 3, so its report's three counts are
/// one short of the cut's four entries, D's commit row reaches no group's history, and the history fails as a loss,
/// where each group alone would hold no more members with a page row than the row's count of two. The second arm has
/// the report count object 3 as a tail member that found no place, which the row's count takes off: the three counts
/// are then the cut's four entries, and the three missing entries with a page row stand against a count of two.
#[test]
fn a_member_lost_beside_those_left_out_of_another_group_leaves_the_load_no_credit() {
    let mut world = lost_beside_left_out();
    let [writer, _] = commits(&world)[..] else {
        panic!("one commit row of C and one of D");
    };
    assert_eq!(world.credited(), BTreeSet::from([writer]), "short");
    assert_eq!(violated(world.judged()), LOST, "short");
    let load = world.loads.last_mut().expect("D's load");
    load.report.warm.omitted += 1;
    load.report.warm.omitted_places += 1;
    assert_eq!(world.credited(), BTreeSet::from([writer]), "no place");
    assert_eq!(violated(world.judged()), LOST, "no place");
}

/// A commit row that its load's note does not bear out gives the load no credit and fails the world's judgment by
/// name. No sound run writes one: a load's one activation writes its commit row and its note together, the row's
/// count from the note's report. The forms are a note that states another count, no note, a second note and a second
/// row. Past the cap the page's two objects need the credit and are lost, which the oracle reports first; below the
/// cap no entry needs it, and the leg of the commit names the row.
#[test]
fn a_row_of_a_commit_that_no_noted_report_bears_out_fails_by_name() {
    let differs = "a load's commit row differs from the report noted for the load";
    let below = Fill {
        planted: false,
        others: 42,
    };
    type Forged = fn(&mut World);
    let forms: [(&str, Forged); 4] = [
        ("another count", |world| {
            let load = world.loads.last_mut().expect("D's load");
            load.report.warm.omitted += 1;
        }),
        ("no note", |world| {
            world.loads.pop();
        }),
        ("a second note", |world| {
            let twin = world.loads.last().expect("D's load").clone();
            world.loads.push(twin);
        }),
        ("a second row", |world| {
            let at = *commits(world).last().expect("D's commit row");
            let Event::Loaded {
                tenure,
                cut,
                left_out,
            } = world.events[at]
            else {
                panic!("a commit row");
            };
            let twin = Event::Loaded {
                tenure,
                cut,
                left_out,
            };
            world.events.insert(at, twin);
        }),
    ];
    for (fill, expected) in [
        (PAST_THE_CAP, LOST),
        (below, (Obligation::Restart, differs)),
    ] {
        for (form, forged) in forms {
            let (mut world, _) = saturating(fill);
            assert!(world.judged().is_ok(), "premise: the history is sound");
            forged(&mut world);
            assert_eq!(violated(world.judged()), expected, "{form}");
        }
    }
}

/// No row behind a load's commit gives the load its credit back. A later load restores and serves the member that D's
/// load lost and has its own credit; D's report stays one entry short, and the history fails as D's loss.
#[test]
fn a_later_load_that_serves_a_lost_member_gives_the_earlier_load_no_credit() {
    let mut world = lost_beside_left_out();
    let (tenure, cut, left_out) = (Tenure { g: 3, a: 14 }, CUT, 2);
    let at = world.events.len();
    let named = Some(cut);
    world.events.push(Event::Activate { tenure, cut: named });
    world.events.push(Event::Loaded {
        tenure,
        cut,
        left_out,
    });
    for n in [3, 4] {
        let label = first(n);
        world.events.push(Event::Restore {
            n,
            label,
            tenure,
            cut,
        });
    }
    for n in [3, 4] {
        let answer = Answer::Hit(first(n), content(n, first(n)));
        let high_water = Some(tenure);
        world.events.push(Event::Read {
            n,
            tenure,
            high_water,
            answer,
        });
    }
    let mut load = report_match::note(tenure, at);
    (load.report.warm.installed, load.report.warm.omitted) = (2, left_out);
    world.loads.push(load);
    let [writer, _, later] = commits(&world)[..] else {
        panic!("one commit row of each of three tenures");
    };
    assert_eq!(world.credited(), BTreeSet::from([writer, later]));
    assert_eq!(violated(world.judged()), LOST);
}

/// The world's list holds a commit and a drop of one load, which no load makes. A miss of the tenure is a use of the
/// cut, which leaves the drop a row without information elsewhere; beside the commit it keeps its information, and
/// admission refuses the history at the drop's row. The commit row stands in the history though its load has no
/// credit, since no note bears it out.
#[test]
fn a_world_that_records_a_commit_beside_a_used_drop_is_refused() {
    let mut world = World::new(2, false);
    let (tenure, cut, left_out) = (C, CUT, 2);
    let page = |n| Event::PageSaturated {
        n,
        tenure: Tenure::INITIAL,
    };
    world.events.extend([1, 2].map(page));
    let named = Some(cut);
    world.events.push(Event::Activate { tenure, cut: named });
    world.events.push(Event::Loaded {
        tenure,
        cut,
        left_out,
    });
    let cause = LoadCause::Saved;
    world.events.push(Event::Dropped { tenure, cut, cause });
    world.events.push(missed(1, tenure));
    assert_eq!(world.credited(), BTreeSet::new());
    let [group] = &world.key_groups()[..] else {
        panic!("one group of two objects");
    };
    let history = world.history(Some(group));
    let dropped = |row: &&crate::oracle::Row| row.kind == crate::oracle::ActionKind::Dropped;
    let drop = history.rows().iter().find(dropped).expect("the drop's row");
    let judged = world.judged_history();
    let refused = matches!(
        judged,
        Err(Verdict::Inconclusive(Inconclusive::Malformed { op, .. })) if op == drop.op
    );
    assert!(
        refused && format!("{judged:?}").contains("field: Cut"),
        "{judged:?}"
    );
}

/// A load that refuses its cut for its entries ends ahead of the conversion, and the world has no row of such a
/// refusal: the history shows the activation and no restore, as one of a load that omitted every member does. Each
/// member's page was stored saturated ahead of the load, so only the missing row of the load's end tells the two
/// apart, and the oracle fails the history as a loss.
#[test]
fn a_load_refused_for_its_entries_hands_no_end_and_its_members_are_lost() {
    let mut world = World::new(50, false);
    let tenure = Tenure::INITIAL;
    (world.events).extend((1..=50).map(|n| Event::PageSaturated { n, tenure }));
    rewrite_volume(&world.records, |volume| volume.layout.entries = 49);
    let ended = serve_taken(&mut world, c_host(), |_, serving, outcome| {
        (outcome, serving.owner.recovery_report().warm.installed)
    });
    let refused = MetadataOutcome::Unloadable(LoadRefusal::Entries);
    assert_eq!(ended, (refused, 0), "premise: 50 entries pass a cap of 49");
    let told = |event: &Event| {
        matches!(
            event,
            Event::Restore { .. } | Event::LoadRefused { .. } | Event::Dropped { .. }
        )
    };
    assert!(
        !world.events.iter().any(told),
        "premise: no row tells of it"
    );
    let ended = |event: &Event| matches!(event, Event::Loaded { .. });
    assert!(!world.events.iter().any(ended), "the load never committed");
    let lost = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(
        violated(world.judged_history()),
        (Obligation::Restart, lost)
    );
}

/// A form of a stored version of object 1's page.
#[derive(Debug, Clone, Copy)]
enum Stored {
    Flag,
    NoFlag,
    /// The flag with an entry beside it.
    Beside,
    /// The flag under the earlier format, whose placement of the keys is another.
    Prefix,
    /// The flag in bytes of another length than the page declares, which decode as no page.
    Torn,
}

/// The world of A's four objects with `count` distinct entries counted on object 1's page, the first of them twice, and
/// then `versions` of that page stored, each under its tenure's fence. Returns the page as well. The store takes a
/// version that a coverage write would refuse, as one that lost its flag.
fn stored(count: u64, versions: &[(Tenure, Stored)]) -> (World, u16) {
    let mut world = World::new(4, false);
    let page = world.page_key(1);
    let pages = world.stored_record().pages;
    let own = page_of(&object_key(1), pages);
    for i in (0..count).chain([0]) {
        world.count_entry((other_key(i, pages, own), interval()));
    }
    for &(tenure, form) in versions {
        let entry = (other_key(0, pages, own), interval());
        let value = CoveragePage {
            fence: fleet::degraded::fence_of(tenure),
            saturated: !matches!(form, Stored::NoFlag),
            entries: match form {
                Stored::Beside => encode_entries(&[entry]),
                _ => Vec::new(),
            },
            format: match form {
                Stored::Prefix => PageFormat::Prefix,
                _ => PageFormat::Hashed,
            },
        };
        let mut value = value.encode();
        if matches!(form, Stored::Torn) {
            value.push(0);
        }
        let expect = {
            let store = world.records.0.borrow();
            store.current(&page).expect("a seeded page").version
        };
        let wrote = (world.records.clone()).write(&page, &Write::Exact { expect, value });
        assert!(matches!(wrote, Wrote::Committed(_)), "{form:?}: {wrote:?}");
    }
    (world, own)
}

/// The objects that `world`'s history names on a saturated page, each with the tenure that stored it.
fn handed(world: &World) -> Vec<(u8, Tenure)> {
    let rows = world.events.iter().filter_map(|event| match event {
        Event::PageSaturated { n, tenure } => Some((*n, *tenure)),
        _ => None,
    });
    rows.collect()
}

const C: Tenure = Tenure { g: 3, a: 10 };
const D: Tenure = Tenure { g: 3, a: 12 };

/// The world hands a page as the cause only where the last version under the tenure's own fence reads saturated in a
/// form that the next fence accepts, and only past the 84 distinct entries that the page holds. A later tenure's fence
/// hides no earlier version, and a version that decodes as no page hides each one ahead of it.
#[test]
fn a_page_is_handed_as_a_cause_by_its_fence_its_last_version_and_the_history_s_count() {
    use Stored::{Beside, Flag, NoFlag, Prefix, Torn};
    type Row = (
        &'static str,
        u64,
        &'static [(Tenure, Stored)],
        &'static [(u8, Tenure)],
    );
    const BOTH: &[(u8, Tenure)] = &[(1, C), (2, C)];
    let rows: [Row; 11] = [
        ("past the cap", 85, &[(C, Flag)], BOTH),
        ("at the cap", 84, &[(C, Flag)], &[]),
        ("the first entry", 1, &[(C, Flag)], &[]),
        ("no flag", 85, &[(C, NoFlag)], &[]),
        ("another fence", 85, &[(D, Flag)], &[]),
        ("entries beside the flag", 85, &[(C, Beside)], &[]),
        ("the earlier format", 85, &[(C, Prefix)], &[]),
        ("no flag behind it", 85, &[(C, Flag), (C, NoFlag)], &[]),
        ("no page behind it", 85, &[(C, Flag), (C, Torn)], &[]),
        ("a later fence", 85, &[(C, Flag), (D, Flag)], BOTH),
        (
            "a later fence, no flag",
            85,
            &[(C, Flag), (D, NoFlag)],
            BOTH,
        ),
    ];
    for (what, count, versions, expected) in rows {
        let (mut world, page) = stored(count, versions);
        world.note_saturated(C, page);
        assert_eq!(handed(&world), expected, "{what}");
    }
}

/// Each tenure that stores the page saturated gets rows of its own, which tell that it served, and one an object
/// however often the world looks.
#[test]
fn each_tenure_that_stores_a_page_saturated_is_named_once_an_object() {
    let (mut world, page) = stored(85, &[(C, Stored::Flag), (D, Stored::Flag)]);
    for tenure in [C, C, D, D] {
        world.note_saturated(tenure, page);
    }
    assert_eq!(handed(&world), [(1, C), (2, C), (1, D), (2, D)]);
}

/// The history of [`PAST_THE_CAP`] as it ran: D's load left objects 1 and 2 out for their page and lost nothing.
pub(super) fn left_out_for_their_page() -> World {
    let (world, seen) = saturating(PAST_THE_CAP);
    assert_eq!(seen.successor, (2, vec![3, 4]), "{seen:?}");
    world
}

/// A device unit that holds no row and no payload of a world by hand.
const OWN_UNIT: u32 = 30;

/// Tenure A's cut of `objects` objects, by hand, with a page row of each under the initial tenure.
fn on_saturated_pages(objects: u8) -> World {
    let mut world = World::new(objects, false);
    let page = |n| Event::PageSaturated {
        n,
        tenure: Tenure::INITIAL,
    };
    world.events.extend((1..=objects).map(page));
    world
}

/// C activates the cut of `world` and its load commits, by hand: a commit row that states `left_out`, no restore, and
/// a note whose report counts that many entries omitted and none installed.
fn commits_by_hand(world: &mut World, left_out: u64) {
    let (tenure, cut) = (C, CUT);
    let mut load = report_match::note(tenure, world.events.len());
    load.report.warm.omitted = left_out;
    world.loads.push(load);
    let named = Some(cut);
    world.events.push(Event::Activate { tenure, cut: named });
    world.events.push(Event::Loaded {
        tenure,
        cut,
        left_out,
    });
}

/// Moves the row of `object` to [`OWN_UNIT`] in each of its capture rows.
fn on_own_row_unit(world: &mut World, object: u8) {
    let units = |event: &Event| match event {
        Event::Captured { units, .. } => vec![units.0, units.1],
        _ => Vec::new(),
    };
    let used = world
        .events
        .iter()
        .flat_map(units)
        .any(|unit| unit == OWN_UNIT);
    assert!(!used, "premise: no capture names the unit");
    for event in &mut world.events {
        if let Event::Captured { n, units, .. } = event
            && *n == object
        {
            units.0 = OWN_UNIT;
        }
    }
}

/// Damage of a left-out member's row unit takes that member out of no count. Both objects stand on saturated pages,
/// the load left object 1 out and lost object 2, its row and its report state one, and the unit of object 1's row was
/// damaged ahead of the load and landed again, of which the rows hold the damage alone. The damage excuses object 1
/// and pays for nothing: the report's counts are one entry against the cut's two, so the load has no credit and
/// object 2 is lost. The same two objects under a count of two, with no damage, are both omitted.
#[test]
fn damage_of_a_left_out_members_row_unit_ahead_of_the_load_excuses_no_other_member() {
    let mut sound = on_saturated_pages(2);
    commits_by_hand(&mut sound, 2);
    assert_eq!(sound.credited().len(), 1, "premise");
    assert_eq!(account(sound.judged_history()).omitted.len(), 2, "premise");

    let mut world = on_saturated_pages(2);
    on_own_row_unit(&mut world, 1);
    world.events.push(Event::Damaged { unit: OWN_UNIT });
    commits_by_hand(&mut world, 1);
    assert_eq!(world.credited(), BTreeSet::new());
    assert_eq!(violated(world.judged_history()), LOST);
}

/// The same holds for damage of object 1's row unit that is recorded behind the load's commit and ahead of the
/// tenure's first lookup. No row behind a commit tells what the load saw, and the report's counts are one entry
/// short, so object 2 is lost.
#[test]
fn damage_of_a_left_out_members_row_unit_behind_the_commit_excuses_no_other_member() {
    let mut world = on_saturated_pages(2);
    on_own_row_unit(&mut world, 1);
    commits_by_hand(&mut world, 1);
    world.events.push(Event::Damaged { unit: OWN_UNIT });
    assert_eq!(world.credited(), BTreeSet::new());
    assert_eq!(violated(world.judged_history()), LOST);
}

/// An INVALIDATE behind a load's commit changes nothing of the load's credit. Both objects stand on saturated pages,
/// the load left object 1 out and lost object 2, its row and its report state one, and the tenure acknowledges an
/// INVALIDATE of object 1 behind the commit, which takes object 1 out of the members. The report's counts are one
/// entry short of the cut's two, so object 2 is lost, though it stands alone against the count of one.
#[test]
fn an_invalidate_of_a_left_out_member_behind_the_commit_excuses_no_other_member() {
    let mut world = on_saturated_pages(2);
    commits_by_hand(&mut world, 1);
    let tenure = Some(C);
    world.events.push(Event::Invalidate { n: 1, tenure });
    assert_eq!(world.credited(), BTreeSet::new());
    assert_eq!(violated(world.judged_history()), LOST);
}

/// The sum decides where the count of the entries with a page row holds. Object 1 stands on a saturated page and
/// object 2 on none, an INVALIDATE of object 2 is acknowledged ahead of the host loss, so the load leaves object 2
/// out for it, and the load loses object 1. Its row and its report state one, and object 1 alone has a page row and
/// no restore: one entry against a count of one. The report's counts are one entry against the cut's two, so the
/// load has no credit and object 1 is lost. Where the load left both out, each for its own cause, the report counts
/// two and object 1 is omitted.
#[test]
fn a_member_lost_beside_an_entry_left_out_for_an_invalidate_has_no_credit() {
    for (left_out, lost) in [(2, false), (1, true)] {
        let mut world = World::new(2, false);
        let tenure = Tenure::INITIAL;
        world.events.push(Event::PageSaturated { n: 1, tenure });
        world.events.push(Event::Invalidate { n: 2, tenure: None });
        commits_by_hand(&mut world, left_out);
        assert_eq!(world.credited().is_empty(), lost, "{left_out}");
        let judged = world.judged_history();
        if lost {
            assert_eq!(violated(judged), LOST);
            continue;
        }
        let account = account(judged);
        let omitted = vec![(KeyId(1), first(1))];
        assert_eq!((account.members, account.omitted), (1, omitted));
    }
}

/// A key group whose members damage excuses hides no member that the load lost in another group. Three objects
/// stand on saturated pages, two of them in one key group with damaged payloads. The load left one of that group
/// out and lost the other and the third object, which stands alone in its group; its row and its report state one.
/// The decision is taken over all three: the report's counts are one entry against the cut's three, so the load has
/// no credit, each group judges without the commit row, and the third object is lost, which alone in its group
/// would stand against the count of one.
#[test]
fn a_group_of_damaged_members_hides_no_member_lost_in_another_group() {
    let mut world = on_saturated_pages(3);
    let groups = world.key_groups();
    let [pair, single] = &groups[..] else {
        panic!("two key groups: {groups:?}");
    };
    assert_eq!((pair.len(), single.len()), (2, 1), "{groups:?}");
    for &n in pair {
        let (_, unit) = world.units(n);
        world.events.push(Event::Damaged { unit });
    }
    commits_by_hand(&mut world, 1);
    assert_eq!(world.credited(), BTreeSet::new());
    assert_eq!(violated(world.judged_history()), LOST);
}

/// Both judgments read one decision, so an entry that one of them holds as no member moves no count. D's load left
/// objects 1 and 2 out and lost object 3, and an INVALIDATE of object 1 that the initial tenure never acknowledged
/// stands ahead of D with the fact that the page covers the object, which makes object 1 no member for preservation
/// and leaves it one for retention. D's report is one entry short of the cut's four, so the load has no credit and
/// the history fails as a loss.
#[test]
fn an_unanswered_invalidate_of_a_left_out_member_hides_no_member_lost_beside_it() {
    let mut world = lost_beside_left_out();
    let activated = |event: &Event| matches!(event, Event::Activate { tenure: D, .. });
    let at = world.events.iter().position(activated).expect("D's row");
    let unanswered = Event::Unanswered {
        n: 1,
        label: first(1),
        tenure: Tenure::INITIAL,
        left: Some(Left::Covered),
    };
    world.events.insert(at, unanswered);
    let [writer, _] = commits(&world)[..] else {
        panic!("one commit row of C and one of D");
    };
    assert_eq!(world.credited(), BTreeSet::from([writer]));
    assert_eq!(violated(world.judged()), LOST);
}

/// One note bears a commit row out. D's load left objects 1 and 2 out and lost object 3, its commit row states
/// three, and a second note of D's load, which counts three entries omitted, stands beside the true note of two,
/// ahead of it or behind it. Two notes of one load bear no row out, so the load has no credit and the history fails
/// as a loss. The second arm is a load that lost nothing: its note twice leaves it no credit either, and the page's
/// two objects are lost.
#[test]
fn a_second_note_of_one_load_leaves_it_no_credit() {
    for first_note in [true, false] {
        let mut world = lost_beside_left_out();
        let [writer, successor] = commits(&world)[..] else {
            panic!("one commit row of C and one of D");
        };
        let Event::Loaded { left_out, .. } = &mut world.events[successor] else {
            panic!("D's commit row");
        };
        *left_out = 3;
        let mut twin = world.loads.last().expect("D's load").clone();
        twin.report.warm.omitted += 1;
        let at = world.loads.len() - usize::from(first_note);
        world.loads.insert(at, twin);
        assert_eq!(world.credited(), BTreeSet::from([writer]), "{first_note}");
        assert_eq!(violated(world.judged()), LOST, "{first_note}");
    }

    let mut world = left_out_for_their_page();
    assert_eq!(world.credited().len(), 2, "premise: both loads");
    let twin = world.loads.last().expect("D's load").clone();
    world.loads.push(twin);
    assert_eq!(world.credited().len(), 1, "a note twice");
    assert_eq!(violated(world.judged()), LOST, "a note twice");
}
