//! An acknowledged INVALIDATE for versions 3 to 5 preserves the same key's version 7 object across a warm restart or
//! takeover.

use super::hold_order::{acknowledge, covered};
use super::readmitted::restart_of;
use super::*;
use crate::storage::page_coverage::Interval;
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

#[path = "outside_moved_keys.rs"]
mod outside_moved_keys;
