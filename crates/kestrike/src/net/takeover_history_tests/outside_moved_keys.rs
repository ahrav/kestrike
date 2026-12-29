//! A key's object stands at one shard while the service places the key at another, which acknowledges the purge of
//! the object's version. The first shard's host is lost or its owner restarts, and the service places the key there
//! again.

use super::super::hold_order::acknowledge;
use super::super::readmitted::restart_of;
use super::super::*;
use crate::storage::page_coverage::Interval;
use crate::storage::{CacheVersion, WorkBudget};

const MEMBER: u8 = 9;
const PUBLISHED: CacheVersion = CacheVersion(1);

/// The tenure of host C over `world`: with `fill` it publishes the member at version 1, and with `purge` it
/// acknowledges the purge of versions 1 through 1. Its checkpoint pass ends ahead of its loss.
fn tenure_of_c(world: &mut World, fill: bool, purge: bool) {
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    serve(world, taken, Source::Named, |world, serving, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        assert!(
            serving.open_suffix(&world.records),
            "premise: C's suffix opens"
        );
        if fill {
            assert!(
                serving.fill_at(world, MEMBER, PUBLISHED),
                "premise: the fill"
            );
        }
        if purge {
            let named = Interval::new(PUBLISHED, PUBLISHED).unwrap();
            let mut budget = WorkBudget::new(1 << 20);
            (serving.owner)
                .invalidate_interval(&object_key(MEMBER), named, 4, &mut budget)
                .expect("premise: the owner takes the INVALIDATE");
            assert_eq!(acknowledge(world, serving), 1, "the purge is acknowledged");
        }
        serving.capture_pass();
        serving.run_until_quiet();
        if fill {
            world.join_fill(serving, MEMBER);
        }
    });
}

/// Whether the first shard answers the member's version 1 behind its restart or its takeover, where the purge of
/// that version was acknowledged at the second shard and, with `both`, at the first.
fn answered(restart: bool, both: bool) -> bool {
    let (mut before, mut after) = (World::new(4, false), World::new(4, false));
    tenure_of_c(&mut before, true, both);
    tenure_of_c(&mut after, false, true);
    let taken = if restart {
        restart_of(&before, c_host())
            .0
            .expect("premise: C's restart")
    } else {
        before.designate_fresh();
        before.takeover(d_host()).0.expect("premise: D's takeover")
    };
    serve(
        &mut before,
        taken,
        Source::Named,
        |world, serving, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open, "premise: the load is warm");
            serving.read_all(world).contains(&MEMBER)
        },
    )
}

#[test]
fn outside_rows_of_a_purge_at_the_next_shard_and_a_warm_return() {
    for restart in [true, false] {
        for both in [false, true] {
            let answered = answered(restart, both);
            println!("RETURN restart={restart} purged_at_both={both} answered={answered}");
        }
    }
}

#[test]
fn outside_a_takeover_of_the_shard_before_answers_no_version_purged_at_the_shard_behind() {
    assert!(
        !answered(false, false),
        "the successor answered a version whose purge was acknowledged"
    );
}
