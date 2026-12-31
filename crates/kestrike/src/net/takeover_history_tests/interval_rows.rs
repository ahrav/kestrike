//! The rows of an INVALIDATE by interval ([`Event::InvalidateInterval`]), judged by the history oracle over scripted
//! histories that run no cache code.
//!
//! The history. C activates tenure A's cut and publishes object 9, whose capture joins that cut. C acknowledges one
//! INVALIDATE of the object by interval and is lost. D activates the cut and either restores the object and serves it,
//! or misses it. The version the object is published at, the interval, the durability of the removal's record and the
//! restore are the case's own.
//!
//! What the rows must tell apart, by the entry's version. An entry at version 0 is judged by its key, so any interval
//! covers it. At another version an interval covers the entry only where it names that version. An INVALIDATE whose
//! interval lies above the version still removes the entry, so the next tenure owes it only while the removal's record
//! has not reached the media. One whose interval lies below the version leaves the entry in place.

use super::*;

/// The object C publishes: no object of tenure A's checkpoint.
const MEMBER: u8 = 9;
/// The row and payload unit of its capture, which no fault of these histories touches.
const UNIT: u32 = 900;
const C: Tenure = Tenure { g: 3, a: 10 };
const D: Tenure = Tenure { g: 3, a: 12 };

/// C's acknowledged INVALIDATE of the object over the versions `low` to `high`, with the object at `version`.
fn invalidated(version: u64, (low, high): (u64, u64), durable: bool) -> Event {
    Event::InvalidateInterval {
        n: MEMBER,
        label: first(MEMBER),
        tenure: Some(C),
        interval: Interval::new(CacheVersion(low), CacheVersion(high)).expect("ordered"),
        version,
        durable,
    }
}

/// The world of the module's history with `row` as C's INVALIDATE, in which D restores and serves the object where
/// `restored` holds and misses it otherwise.
fn recovered(row: Event, restored: bool) -> World {
    let label = first(MEMBER);
    let activated = |tenure| Event::Activate {
        tenure,
        cut: Some(CUT),
    };
    let mut world = World::new(4, false);
    world.objects.push(Object {
        n: MEMBER,
        units: None,
        later: None,
    });
    world.events.push(activated(C));
    world.events.push(Event::Publish {
        n: MEMBER,
        label,
        tenure: Some(C),
    });
    world.join_unit(MEMBER, UNIT, CUT);
    world.events.extend([row, activated(D)]);
    if !restored {
        world.events.push(missed(MEMBER, D));
        return world;
    }
    world.events.push(Event::Restore {
        n: MEMBER,
        label,
        tenure: D,
        cut: CUT,
    });
    world.events.push(Event::Read {
        n: MEMBER,
        tenure: D,
        high_water: Some(D),
        answer: Answer::Hit(label, content(MEMBER, label)),
    });
    world
}

/// The members and the served members of D's account where the history of the object passes, and the violated rule
/// where it fails.
fn judged(row: Event, restored: bool) -> Result<(u32, u32), (Obligation, &'static str)> {
    let judged = recovered(row, restored).judged_group(&[MEMBER]);
    let Ok(accounts) = &judged else {
        return Err(violated(judged));
    };
    let [_, successor] = accounts.as_slice() else {
        panic!("one account for C and one for D: {accounts:?}");
    };
    assert_eq!(successor.tenure, D);
    Ok((successor.members, successor.served))
}

/// At version 0 the event writes the rows of the INVALIDATE by key, whatever its interval and whatever the case
/// states of the removal's record: the object is no member of D's set.
#[test]
fn an_invalidate_by_interval_of_an_entry_at_version_0_gives_the_rows_of_one_by_key() {
    let by_key = Event::Invalidate {
        n: MEMBER,
        tenure: Some(C),
    };
    let expected = recovered(by_key, false).history(None);
    for interval in [(0, 0), (5, 5), (0, 9)] {
        for durable in [false, true] {
            let row = || invalidated(0, interval, durable);
            let history = recovered(row(), false).history(None);
            assert_eq!(history.rows(), expected.rows(), "{interval:?}, {durable}");
            assert_eq!(judged(row(), false), Ok((0, 0)), "{interval:?}, {durable}");
        }
    }
}

/// Control: a restore of a version other than 0 that the interval names fails, at each end of the interval as inside
/// it.
#[test]
fn control_a_restore_of_a_version_that_an_interval_names_fails_as_a_covered_one() {
    let covered = "a recorded restore of a covered version";
    for interval in [(20, 20), (20, 22), (18, 20), (19, 21)] {
        let judged = judged(invalidated(20, interval, false), true);
        assert_eq!(judged, Err((Obligation::History, covered)), "{interval:?}");
    }
}

/// An interval that leaves the version out covers nothing of the entry. Above the version the removal's record
/// decides: durable, the object is no member and D's miss passes; not durable, D owes the object, and serves it and
/// passes or misses it and fails as a loss. Below the version nothing was removed, so D owes the object whatever the
/// case states of a removal's record.
#[test]
fn an_interval_that_leaves_the_version_out_leaves_the_entry_to_its_removal() {
    let rule = "a retained entry outside every damage set was lost on host loss";
    let lost = Err((Obligation::Restart, rule));
    let rows = [
        ((21, 21), true, false, Ok((0, 0))),
        ((21, 21), false, true, Ok((1, 1))),
        ((21, 21), false, false, lost),
        ((3, 19), true, true, Ok((1, 1))),
        ((3, 19), true, false, lost),
    ];
    for (interval, durable, restored, expected) in rows {
        assert_eq!(
            judged(invalidated(20, interval, durable), restored),
            expected,
            "{interval:?}, durable {durable}, restored {restored}"
        );
    }
}
