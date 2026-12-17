//! The listed-loss rows of the parent module on a thread that arms FLIP-FENCE: the standby of the listed volume
//! takes one more view period behind the flip, and its production wait runs the sequence at that period's role read.

use super::*;
use crate::failover::flip_fence::{ARMED, OUTCOMES};

/// [`row`] on an armed thread, with the result of each sequence the waits ran.
fn armed(case: Case) -> (Row, Vec<String>) {
    ARMED.set(true);
    let row = row(case);
    ARMED.set(false);
    let outcomes = OUTCOMES.with_borrow(|outcomes| {
        let texts = outcomes.iter().map(|outcome| format!("{outcome:?}"));
        texts.collect()
    });
    (row, outcomes)
}

const HELD: &str = "Some(RecordedHolder)";

#[test]
fn an_armed_standby_ends_the_tenure_that_serves_the_retired_volume() {
    let long = Case {
        rounds: 56_000,
        ..OUT
    };
    let cases = [
        Case {
            store: Store::OutAtListing,
            ..BASE
        },
        OUT,
        Case { idle: 40, ..OUT },
        Case { plane: true, ..OUT },
        Case {
            reported: false,
            ..OUT
        },
        long,
    ];
    for case in cases {
        let (row, outcomes) = armed(case);
        println!("ROW armed {case:?} {row:?} {outcomes:?}");
        assert!(matches!(outcomes.as_slice(), [one] if one.starts_with("Ok(")));
        assert_eq!((row.hits, row.misses, row.serving_at_end), (0, 0, false));
        let fenced = row.fenced.expect("the wait ran the sequence");
        assert!((0..=3).contains(&fenced), "{fenced}: one view period");
        assert_eq!(row.unserving, Some((fenced, HELD.to_owned())));
        assert_eq!(
            row.unlisted, None,
            "the listing keeps the standby's attachment"
        );
        assert!(!row.fired.contains_key("stale-serving/page"));
        let paged = row.fired.contains_key("registrant-foreign/page");
        assert_eq!(paged, case.reported);
        if case != long {
            let present = super::row(case);
            assert!(present.hits >= 140 && present.serving_at_end, "{case:?}");
            assert_eq!((&row.steps, &row.failed), (&present.steps, &present.failed));
            assert_eq!(row.displaced, present.displaced);
        }
    }
}

#[test]
fn an_armed_thread_leaves_a_flip_beside_an_answered_store_and_a_listing_that_recovers() {
    for case in [BASE, Case { idle: 40, ..BASE }] {
        let present = super::row(case);
        let (row, outcomes) = armed(case);
        println!("ROW armed {case:?} {row:?} {outcomes:?}");
        assert!(matches!(outcomes.as_slice(), [one] if one.starts_with("Ok(")));
        assert_eq!((row.hits, present.hits), (0, 0));
        let ended = |row: &Row| row.ended.clone().map(|(round, exit, _)| (round, exit));
        assert_eq!(ended(&row), ended(&present));
        assert_eq!((&row.steps, &row.failed), (&present.steps, &present.failed));
        // The sequence lands ahead of the tenure's next view in one row and behind it in the other.
        let held = row
            .unserving
            .as_ref()
            .is_some_and(|(_, cause)| cause == HELD);
        assert_eq!(row.fired.contains_key("registrant-foreign/page"), held);
        assert!(!present.fired.contains_key("registrant-foreign/page"));
    }
    let flap = Case {
        flap: Some(8),
        ..BASE
    };
    let (row, outcomes) = armed(flap);
    println!("ROW armed {flap:?} {row:?} {outcomes:?}");
    assert!(outcomes.is_empty());
    assert_eq!(row, super::row(flap));
}

#[test]
fn a_standby_host_lost_at_the_listing_leaves_the_armed_rows_as_the_present_ones() {
    for idle in [0, 40] {
        let case = Case {
            lone: true,
            idle,
            ..OUT
        };
        let present = super::row(case);
        let (row, outcomes) = armed(case);
        println!("ROW armed {case:?} {row:?} {outcomes:?}");
        // The record names the crashed host standby from the listing to the flip, which clears the name.
        assert!(matches!(
            present.standbys.as_slice(),
            [(_, Some(_)), (0, None)]
        ));
        assert!(outcomes.is_empty(), "{outcomes:?}");
        assert!(present.hits >= 140 && present.serving_at_end, "{case:?}");
        assert_eq!(row, present);
    }
}
