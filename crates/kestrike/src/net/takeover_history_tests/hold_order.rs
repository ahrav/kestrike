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
//! No INVALIDATE of this history names version 20 or a key of an object at version 0, so the history handed to the
//! oracle holds none of them; each test also asserts directly that D serves object 9.
//!
//! The named versions. A second set of histories ([`named`]) hands the oracle one INVALIDATE by its interval
//! ([`Event::InvalidateInterval`]). C publishes object 9 at version 20, seals the fill's record with a capture pass and
//! acknowledges an INVALIDATE of [20, 20] or of [21, 21], or it acknowledges one of [5, 5] of object 1, which stands at
//! version 0. The arms differ in the interval and in what C does behind it, and each is judged by the oracle, by the
//! counts of D's load and by what D serves. Further arms hold the row to the interval that C's coverage holds where
//! that is wider than the wire's: a fifth interval of the key, which joins the others into their hull, and two
//! INVALIDATEs that one page write acknowledges. The row states the removal durable only where the history reads
//! the removal's record from the media ([`removal_on_media`]).
//!
//! A crash with an INVALIDATE held. One more history ([`crashed_behind_a_held_invalidate`]) ends C with an INVALIDATE
//! of its own fill held and unacknowledged, and runs the crash's join ([`World::join_durable`]) over C's journaled
//! fills: the journal still replays the fill unless the media hold its removal.
//!
//! The saturated page. A second history ([`saturating`]) puts INVALIDATEs of keys that no object has on the coverage
//! page of object 1. Past the page's cap the acknowledging write stores the page saturated, and the next warm load
//! omits every object of the page, though no INVALIDATE named one. The history hands the oracle the saturated page as
//! a cause of its own ([`World::note_saturated`]), and the oracle counts each of those objects as omitted. Where the
//! page is stored saturated below its cap, the history hands no cause and fails as a loss.
//!
//! A used cut. Two scripted histories ([`acknowledged_beside_a_drop`]) hold that an acknowledged INVALIDATE shows its
//! tenure's service whatever its key ([`World::note_acknowledged`]): the tenure's drop of its cut then releases it
//! from no entry of the cut.

use super::*;
use crate::failover::records::{CoveragePage, PageFormat};
use crate::oracle::{Rule, without};
use crate::storage::page_coverage::{Interval, SHRINKS, encode_entries, page_of};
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

/// A plant of a thread's cell, set for the guard's lifetime. Dropping the guard puts the earlier setting back, on an
/// unwind as on a return, so a history that panics under a plant leaves none set for the next history of its thread.
struct Planted<T: Copy + 'static> {
    cell: &'static std::thread::LocalKey<Cell<T>>,
    earlier: T,
}

impl<T: Copy + 'static> Planted<T> {
    fn set(cell: &'static std::thread::LocalKey<Cell<T>>, value: T) -> Self {
        let earlier = cell.with(|plant| plant.replace(value));
        Self { cell, earlier }
    }
}

impl<T: Copy + 'static> Drop for Planted<T> {
    fn drop(&mut self) {
        self.cell.with(|plant| plant.set(self.earlier));
    }
}

/// One INVALIDATE by interval of an object that C holds, and what C does behind it.
#[derive(Debug, Clone, Copy)]
struct Arm {
    /// [`MEMBER`], which C publishes at [`PUBLISHED`], or an object of tenure A's cut, which stands at version 0.
    n: u8,
    /// The versions the INVALIDATE names, from the first to the last.
    versions: (u64, u64),
    /// Whether a capture pass, which seals the removal's record, and C's rounds stand behind the INVALIDATE.
    sealed: bool,
    /// Whether C acknowledges one more INVALIDATE, of a key of no object on the object's page, whose write keeps the
    /// new entry alone (the plant `SHRINKS`).
    shrunk: bool,
    /// The versions of the object's key that C invalidates ahead of the object's publication, one INVALIDATE a
    /// version, each acknowledged.
    ahead: &'static [u64],
    /// One more INVALIDATE of the object, by its versions, that C holds behind the arm's own and ahead of the
    /// acknowledgment, so that one run of the page writes acknowledges both.
    second: Option<(u64, u64)>,
}

/// Whether the media hold, whole, the record by which `serving`'s suffix removed the entry of object `n`, among the
/// blocks below the durable prefix of the tenure's suffix log ([`World::removal_landed`]). The read is the history's
/// own, of the bytes of the simulated media, and asks the owner for the bounds of its suffix alone.
fn removal_on_media(world: &World, serving: &Serving<'_>, n: u8) -> bool {
    let read = (serving.storage).with_suffix(|log| (log.recorded(), log.durable()));
    let (suffix, durable) = read.expect("premise: the tenure's suffix log");
    world.removal_landed(suffix.session, suffix.start..durable, n)
}

/// States in the row of `tenure`'s INVALIDATE by interval of object `n` whether the media hold the removal's record.
fn state_removal(world: &mut World, tenure: Tenure, n: u8, landed: bool) {
    for event in &mut world.events {
        if let Event::InvalidateInterval {
            n: of,
            tenure: by,
            durable,
            ..
        } = event
            && (*of, *by) == (n, Some(tenure))
        {
            *durable = landed;
        }
    }
}

/// What a history of [`named`] shows.
#[derive(Debug, PartialEq, Eq)]
struct Named {
    /// The entries that D's warm load installed, and those that it omitted.
    load: (u64, u64),
    /// Whether C's coverage admits the object at its version behind the INVALIDATE, and whether D's does.
    admits: (bool, bool),
    /// Whether the media held the record of the object's removal whole at C's end ([`removal_on_media`]).
    removal: bool,
    /// The objects that C served behind the INVALIDATE, and those that D served.
    served: (Vec<u8>, Vec<u8>),
}

/// Runs the module's history of `arm`: C takes the shard over from A, loads warm, opens its suffix and serves every
/// object, object 9 at version 20 among them where the arm names it, whose record a capture pass then seals. C
/// acknowledges the arm's INVALIDATE, which removes the object, and is lost. D takes the shard over, loads warm and
/// reads every object. Returns the world, whose history is not judged yet.
fn named(arm: Arm) -> (World, Named) {
    let mut world = World::new(4, false);
    let version = match arm.n {
        MEMBER => PUBLISHED,
        _ => CacheVersion(0),
    };
    let admits = |serving: &mut Serving<'_>| {
        let fencing = serving.owner.coverage_mut();
        let fencing = fencing.expect("premise: the tenure's fencing is installed");
        fencing.admits(&object_key(arm.n), version)
    };
    let writer = serve_taken(&mut world, c_host(), |world, serving, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        assert!(
            serving.open_suffix(&world.records),
            "premise: C's suffix opens"
        );
        for &ahead in arm.ahead {
            hold(serving, &object_key(arm.n), one(ahead));
            assert_eq!(
                acknowledge(world, serving),
                1,
                "premise: the owner acknowledges the INVALIDATE of version {ahead}"
            );
        }
        if arm.n == MEMBER {
            assert!(
                serving.fill_at(world, MEMBER, version),
                "premise: the owner publishes the member at version 20"
            );
            serving.capture_pass();
            serving.run_until_quiet();
            assert!(
                world.join_fill(serving, MEMBER),
                "premise: the member is resident ahead of the INVALIDATE"
            );
        }
        assert!(
            admits(serving) && serving.read_all(world).contains(&arm.n),
            "premise: C serves the object ahead of the INVALIDATE"
        );
        let (low, high) = arm.versions;
        let interval = Interval::new(CacheVersion(low), CacheVersion(high)).expect("ordered");
        assert_eq!(
            hold_over(serving, arm.n, interval),
            Ok(true),
            "premise: the INVALIDATE removes the object"
        );
        if let Some((low, high)) = arm.second {
            let second = Interval::new(CacheVersion(low), CacheVersion(high)).expect("ordered");
            assert_eq!(
                hold_over(serving, arm.n, second),
                Ok(false),
                "premise: the second INVALIDATE finds the object removed"
            );
        }
        let row = Event::InvalidateInterval {
            n: arm.n,
            label: first(arm.n),
            tenure: Some(serving.tenure),
            interval,
            version: version.0,
            durable: false,
        };
        let mut client = store_client(&world.records);
        assert!(
            publish_as(world, serving, (arm.n, row), &mut client),
            "premise: the owner acknowledges the INVALIDATE"
        );
        if arm.shrunk {
            let pages = world.stored_record().pages;
            let page = page_of(&object_key(arm.n), pages);
            let acknowledged = {
                let _shrinks = Planted::set(&SHRINKS, true);
                hold(serving, &other_key(0, pages, page), one(1));
                acknowledge(world, serving)
            };
            assert_eq!(
                acknowledged, 1,
                "premise: the owner acknowledges the other key"
            );
        }
        if arm.sealed {
            serving.capture_pass();
            serving.run_until_quiet();
        }
        // The row states the removal durable only where its record is read from the media behind C's last round.
        let removal = removal_on_media(world, serving, arm.n);
        state_removal(world, serving.tenure, arm.n, removal);
        (admits(serving), serving.read_all(world), removal)
    });
    world.designate_fresh();
    let successor = serve_taken(&mut world, d_host(), |world, serving, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: D loads warm");
        let warm = serving.owner.recovery_report().warm;
        let load = (warm.installed, warm.omitted);
        (load, admits(serving), serving.read_all(world))
    });
    let (load, admitted, served) = successor;
    let seen = Named {
        load,
        admits: (writer.0, admitted),
        removal: writer.2,
        served: (writer.1, served),
    };
    println!("{arm:?}: {seen:?}");
    (world, seen)
}

/// Holds the history of `arm` to `expected` and to a pass of the oracle in which D's account holds the objects D
/// served as its members, each served whole and none counted as omitted or excused. Returns the world.
fn passes_as(arm: Arm, expected: Named) -> World {
    let (world, seen) = named(arm);
    assert_eq!(seen, expected, "{arm:?}");
    let accounts = world.judged();
    let accounts = accounts.unwrap_or_else(|verdict| panic!("{arm:?}: {verdict:?}"));
    let [_, successor] = accounts.as_slice() else {
        panic!("one account for C and one for D: {accounts:?}");
    };
    let members = seen.served.1.len();
    let counts = (successor.members as usize, successor.served as usize);
    assert_eq!(counts, (members, members), "{arm:?}");
    let apart = (successor.omitted.len(), successor.excused.len());
    assert_eq!(apart, (0, 0), "{arm:?}");
    world
}

/// The versions that each row of an INVALIDATE by interval in `world`'s history covers, in the rows' order.
fn rows_of(world: &World) -> Vec<(u64, u64)> {
    let row = |event: &Event| match event {
        Event::InvalidateInterval { interval, .. } => Some((interval.low().0, interval.high().0)),
        _ => None,
    };
    world.events.iter().filter_map(row).collect()
}

/// The INVALIDATE that names the member's version, with C lost ahead of any capture pass behind it.
const NAMES_THE_VERSION: Arm = Arm {
    n: MEMBER,
    versions: (20, 20),
    sealed: false,
    shrunk: false,
    ahead: &[],
    second: None,
};

/// An acknowledged INVALIDATE that names the member's version excludes it from the next tenure with no record of its
/// removal on the media: D's load omits the member, and D neither serves nor admits version 20.
#[test]
fn a_successor_neither_serves_nor_admits_the_version_that_an_acknowledged_invalidate_named() {
    let four = || vec![1, 2, 3, 4];
    let expected = Named {
        load: (4, 1),
        admits: (false, false),
        removal: false,
        served: (four(), four()),
    };
    passes_as(NAMES_THE_VERSION, expected);
}

/// An acknowledged INVALIDATE of version 21 names no version of the member at version 20. C removed the member, and
/// the removal's record never reached the media, so D's load restores the member and D serves it.
#[test]
fn a_successor_serves_the_version_that_an_invalidate_above_it_removed_with_no_record_on_the_media()
{
    let expected = Named {
        load: (5, 0),
        admits: (true, true),
        removal: false,
        served: (vec![1, 2, 3, 4], vec![1, 2, 3, 4, 9]),
    };
    let arm = Arm {
        versions: (21, 21),
        ..NAMES_THE_VERSION
    };
    passes_as(arm, expected);
}

/// The same INVALIDATE with a capture pass behind it, which seals the removal's record, and C's rounds, which bring
/// it to the media: D's load applies the removal and restores no entry of the member, though D's coverage admits
/// version 20. The history reads the record whole from the media behind C's rounds and states the removal durable
/// for that read alone; the two arms ahead of this one read none.
#[test]
fn a_removal_record_on_the_media_keeps_the_version_that_an_invalidate_above_it_removed_out() {
    let expected = Named {
        load: (4, 0),
        admits: (true, true),
        removal: true,
        served: (vec![1, 2, 3, 4], vec![1, 2, 3, 4]),
    };
    let arm = Arm {
        versions: (21, 21),
        sealed: true,
        ..NAMES_THE_VERSION
    };
    passes_as(arm, expected);
}

/// An object at version 0 is judged by its key: an acknowledged INVALIDATE of version 5 makes both tenures refuse
/// version 0 of object 1. D's load counts no entry as omitted, since the removal's record on the media took the entry
/// out ahead of the rule for version 0.
#[test]
fn an_invalidate_of_another_version_takes_an_object_at_version_0_out_of_both_tenures() {
    let expected = Named {
        load: (3, 0),
        admits: (false, false),
        removal: true,
        served: (vec![2, 3, 4], vec![2, 3, 4]),
    };
    let arm = Arm {
        n: 1,
        versions: (5, 5),
        sealed: true,
        ..NAMES_THE_VERSION
    };
    passes_as(arm, expected);
}

/// The control of the interval's row: a later page write that drops the member's interval lets D's load restore the
/// member and D serve version 20, which an acknowledged INVALIDATE named, and the oracle fails the restore. C's own
/// coverage keeps the interval that the stored page lost, so C still refuses the version.
#[test]
fn control_a_page_write_that_drops_the_named_version_fails_as_a_restore_of_a_covered_one() {
    let (world, seen) = named(Arm {
        shrunk: true,
        ..NAMES_THE_VERSION
    });
    assert_eq!(seen.load, (5, 0), "{seen:?}");
    assert_eq!(seen.admits, (false, true), "{seen:?}");
    assert_eq!(seen.served.1, [1, 2, 3, 4, 9], "{seen:?}");
    let covered = "a recorded restore of a covered version";
    assert_eq!(violated(world.judged()), (Obligation::History, covered));
}

/// The INVALIDATE of version 13 with four INVALIDATEs of the member's key acknowledged ahead of the publication, of
/// versions 1, 5, 9 and 30.
const JOINS_A_HULL: Arm = Arm {
    versions: (13, 13),
    ahead: &[1, 5, 9, 30],
    ..NAMES_THE_VERSION
};

/// An INVALIDATE below the member's version that is the fifth interval of its key. The owner keeps four intervals of
/// a key apart and joins a fifth with them into their hull, here [1, 30], which holds version 20, so C removes the
/// member and D's load omits it. The history records the hull, which is what the page stores, and D's omission
/// passes as one of a covered version. A recorder that writes the interval that the wire named, [13, 13], hands the
/// oracle an INVALIDATE below the version and no removal, and the oracle fails D's rightful omission as a loss.
#[test]
fn an_invalidate_that_joins_the_key_s_intervals_into_a_hull_is_recorded_and_judged_by_the_hull() {
    let four = || vec![1, 2, 3, 4];
    let expected = Named {
        load: (4, 1),
        admits: (false, false),
        removal: false,
        served: (four(), four()),
    };
    let world = passes_as(JOINS_A_HULL, expected);
    assert_eq!(rows_of(&world), [(1, 30)]);
}

/// The control of the hull's row: a later page write drops the hull, D's load restores the member and D serves
/// version 20, and the oracle fails the restore of a version that the recorded hull covers. Under the wire's
/// interval, [13, 13], the same restore and hit pass.
#[test]
fn control_a_page_write_that_drops_the_hull_fails_as_a_restore_of_a_covered_version() {
    let (world, seen) = named(Arm {
        shrunk: true,
        ..JOINS_A_HULL
    });
    assert_eq!(seen.load, (5, 0), "{seen:?}");
    assert_eq!(seen.served.1, [1, 2, 3, 4, 9], "{seen:?}");
    assert_eq!(rows_of(&world), [(1, 30)]);
    let covered = "a recorded restore of a covered version";
    assert_eq!(violated(world.judged()), (Obligation::History, covered));
}

/// Two INVALIDATEs of the member that one run of the page writes acknowledges: [21, 21], which removes the member and
/// is the row that the caller hands over, and [20, 20], which names its version. The owner holds the two as [20, 21],
/// and the history records that interval. A later page write drops it, D's load restores the member and D serves
/// version 20, which the oracle fails as a restore of a covered version. A recorder that pushes the caller's row for
/// the first acknowledged entry of the key hands the oracle [21, 21] alone, under which that restore and hit pass.
#[test]
fn control_two_invalidates_in_one_page_write_are_recorded_as_the_interval_the_owner_holds() {
    let (world, seen) = named(Arm {
        versions: (21, 21),
        second: Some((20, 20)),
        shrunk: true,
        ..NAMES_THE_VERSION
    });
    assert_eq!(seen.load, (5, 0), "{seen:?}");
    assert_eq!(seen.served.1, [1, 2, 3, 4, 9], "{seen:?}");
    assert_eq!(rows_of(&world), [(20, 21)]);
    let covered = "a recorded restore of a covered version";
    assert_eq!(violated(world.judged()), (Obligation::History, covered));
}

/// Two INVALIDATEs of the member that one run of the page writes acknowledges and that the owner keeps apart, [21, 21]
/// and [30, 30]: no one interval of the key holds both, so one row cannot state what the owner stored, and the
/// recorder refuses the history.
#[test]
#[should_panic(expected = "no one interval of")]
fn two_invalidates_of_one_key_that_stay_apart_in_one_acknowledgment_are_refused() {
    named(Arm {
        versions: (21, 21),
        second: Some((30, 30)),
        ..NAMES_THE_VERSION
    });
}

/// The history of a fill that C's crash finds out of C's index. C publishes the member through its journal, and a
/// capture pass and C's rounds bring the fill's record below the log's durable prefix. C holds an INVALIDATE of the
/// member, which takes the entry out of C's index, and is lost with the INVALIDATE unacknowledged: no page write
/// covers the member. Where `sealed`, a second capture pass and C's rounds bring the removal's record to the media
/// ahead of the loss. The crash's join ([`World::join_durable`]) then runs over C's journaled fills as the fleet's
/// crash runs it. D loads warm, under the replay's standing plant `DropInserts` where `dropped`, and reads every
/// object. Returns the world, the entries that D's load installed and omitted, and the objects that D served.
fn crashed_behind_a_held_invalidate(sealed: bool, dropped: bool) -> (World, (u64, u64), Vec<u8>) {
    use crate::storage::{DELTA_REPLAY_PLANT, DeltaReplayPlant};
    let mut world = World::new(4, false);
    serve_taken(&mut world, c_host(), |world, serving, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        assert!(
            serving.open_suffix(&world.records),
            "premise: C's suffix opens"
        );
        assert!(
            serving.fill(world, MEMBER),
            "premise: the owner publishes the member"
        );
        serving.capture_pass();
        serving.run_until_quiet();
        assert_eq!(
            super::hold(serving, MEMBER),
            Ok(true),
            "premise: the held INVALIDATE takes the member out of C's index"
        );
        if sealed {
            serving.capture_pass();
            serving.run_until_quiet();
        }
        assert_eq!(
            removal_on_media(world, serving, MEMBER),
            sealed,
            "premise: the removal's record is on the media only behind the second pass"
        );
        let durable = (serving.storage).with_suffix(|log| log.durable());
        let durable = durable.expect("premise: the tenure's suffix log");
        let fills = world.journaled_fills(serving);
        let below = |fill: &Journaled| fill.n == MEMBER && fill.lsn < durable && !fill.held;
        assert!(
            fills.iter().any(below),
            "premise: the fill's record lies below the durable prefix, and C no longer holds the fill"
        );
        world.join_durable(&fills, durable);
    });
    world.designate_fresh();
    let plant = dropped.then_some(DeltaReplayPlant::DropInserts);
    let _drops = Planted::set(&DELTA_REPLAY_PLANT, plant);
    let (load, served) = serve_taken(&mut world, d_host(), |world, serving, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: D loads warm");
        let warm = serving.owner.recovery_report().warm;
        ((warm.installed, warm.omitted), serving.read_all(world))
    });
    (world, load, served)
}

/// The members and the served members of D's account in `world`'s history, which passes.
fn successor_of(world: &World) -> (u32, u32) {
    let accounts = world.judged();
    let accounts = accounts.unwrap_or_else(|verdict| panic!("{verdict:?}"));
    let [_, successor] = accounts.as_slice() else {
        panic!("one account for C and one for D: {accounts:?}");
    };
    (successor.members, successor.served)
}

/// A crash joins a journaled fill that its tenure no longer holds resident. The journal holds the fill's insert and
/// no record of its removal, so D's replay installs the member, D serves it, and the history passes with the member
/// among D's five. A join that asks the crashed tenure's index for the fill leaves it out, and D's rightful restore
/// then fails as one of an entry that the cut never captured.
#[test]
fn a_crash_joins_a_journaled_fill_that_a_held_invalidate_took_out_of_the_index() {
    let (world, load, served) = crashed_behind_a_held_invalidate(false, false);
    assert_eq!((load, served), ((5, 0), vec![1, 2, 3, 4, MEMBER]));
    assert_eq!(successor_of(&world), (5, 5));
}

/// The control of that join: D's replay drops the fill's insert (the replay's standing plant `DropInserts`), so D
/// loads the four seeded entries and misses the member, and the history fails as the loss of a retained entry. Under
/// a join that leaves the fill out, no capture names the member and the same loss passes with four members.
#[test]
fn control_a_replay_that_drops_a_fill_that_the_crash_found_out_of_the_index_fails_as_a_loss() {
    let (world, load, served) = crashed_behind_a_held_invalidate(false, true);
    assert_eq!((load, served), ((4, 0), vec![1, 2, 3, 4]));
    let lost = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(violated(world.judged()), (Obligation::Restart, lost));
}

/// Where the media hold the record of the fill's removal, the crash leaves the fill out: D's load applies the
/// removal, D misses the member, and the history passes with the four seeded members.
#[test]
fn a_crash_leaves_out_a_journaled_fill_whose_removal_s_record_is_on_the_media() {
    let (world, load, served) = crashed_behind_a_held_invalidate(true, false);
    assert_eq!((load, served), ((4, 0), vec![1, 2, 3, 4]));
    assert_eq!(successor_of(&world), (4, 4));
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

/// The history in which C activates A's cut of `objects` objects, restores nothing from it and drops it, and
/// acknowledges an INVALIDATE of each of `entries` ahead of the drop or, where `behind`, behind it. With no entry C
/// acknowledges nothing. No owner runs C's steps: one that drops its cut never served. The world is the fixture's,
/// whose build runs the cache for tenure A ([`World::new`]).
fn dropped_beside(objects: u8, entries: &[CoverageEntry], behind: bool) -> World {
    let mut world = World::new(objects, false);
    let (tenure, cut) = (C, CUT);
    let dropped = || Event::Dropped {
        tenure,
        cut,
        cause: LoadCause::Saved,
    };
    let cut = Some(cut);
    world.events.push(Event::Activate { tenure, cut });
    if behind {
        world.events.push(dropped());
    }
    world.note_acknowledged(tenure, entries);
    if !behind {
        world.events.push(dropped());
    }
    world
}

/// Judges [`dropped_beside`] with `entries` acknowledged. The acknowledgment shows that C served, so the drop
/// releases C from no entry of the cut and the history fails as a loss. The same history of a C that acknowledged
/// nothing passes, with each entry of the cut counted as dropped.
fn acknowledged_beside_a_drop(objects: u8, entries: &[CoverageEntry], behind: bool) {
    let world = dropped_beside(objects, entries, behind);
    assert_eq!(handed(&world), [], "premise: no row names a page");
    let lost = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(
        violated(world.judged_history()),
        (Obligation::Restart, lost)
    );
    let unused = dropped_beside(objects, &[], behind);
    let released = account(unused.judged_history());
    assert_eq!(
        (released.members, released.dropped),
        (0, u32::from(objects))
    );
}

/// An acknowledged INVALIDATE of a key that no object has is a use of the cut, on a coverage page that lists no object
/// of the world: one entry, below what the page holds, and 85, past it.
#[test]
fn an_acknowledged_invalidate_of_a_key_with_no_object_keeps_the_cut_that_its_tenure_drops() {
    let pages = World::new(2, false).stored_record().pages;
    let page = page_of(&object_key(1), pages);
    let shared = page_of(&object_key(2), pages) == page;
    assert!(shared, "premise: the other page lists no object");
    let other = (page + 1) % pages.get();
    for count in [1, 85] {
        let entry = |i| (other_key(i, pages, other), interval());
        let entries: Vec<CoverageEntry> = (0..count).map(entry).collect();
        acknowledged_beside_a_drop(2, &entries, false);
    }
}

/// An acknowledged INVALIDATE of an object's own key at version 0, which the caller records no event for, is a use of
/// the cut that the tenure dropped ahead of it.
#[test]
fn an_acknowledged_invalidate_of_an_object_keeps_the_cut_that_its_tenure_dropped_ahead_of_it() {
    let entry = (object_key(1), interval());
    acknowledged_beside_a_drop(4, &[entry], true);
}

/// The rows of use are held to the tenures whose acknowledged entries the world counted, and a history in which the
/// two disagree is refused. C acknowledged an INVALIDATE behind its drop of the cut. With C's row of use taken out,
/// the events alone show no use, and the oracle passes the history with every entry of the cut dropped, though C
/// served. A second row of C, a row under no tenure, which charges the use to whichever tenure is active, and a row
/// of a tenure that acknowledged nothing are refused as well.
#[test]
fn a_history_whose_rows_of_use_contradict_the_acknowledgments_that_the_world_counted_is_refused() {
    let refusal = |turn: &dyn Fn(&mut World)| {
        let mut world = dropped_beside(4, &[(object_key(1), interval())], true);
        turn(&mut world);
        let judged = || world.judged_history().is_ok();
        let judged = std::panic::catch_unwind(std::panic::AssertUnwindSafe(judged));
        let payload = judged.expect_err("the history is refused");
        let text = payload.downcast_ref::<String>();
        text.cloned().expect("the refusal's sentence")
    };
    let row = |tenure| Event::Invalidate {
        n: NO_OBJECT,
        tenure,
    };
    let gone = refusal(&|world| {
        (world.events).retain(|event| event.object() != Some(NO_OBJECT));
    });
    assert!(gone.contains("holds 0 rows of its use"), "{gone}");
    let doubled = refusal(&|world| world.events.push(row(Some(C))));
    assert!(doubled.contains("holds 2 rows of its use"), "{doubled}");
    for tenure in [None, Some(D)] {
        let stray = refusal(&|world| world.events.push(row(tenure)));
        let uncounted = "whose acknowledgment the world did not count";
        assert!(stray.contains(uncounted), "{tenure:?}: {stray}");
    }
}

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
