//! The rows of an INVALIDATE by interval ([`Event::InvalidateInterval`]), judged by the history oracle over histories
//! whose tenures C and D are scripted: no owner runs their steps. The world that each history starts from is the
//! fixture's, and building it does run the cache: it attaches tenure A's storage, publishes A's objects and writes
//! A's checkpoint ([`World::new`]).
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
/// `restored` holds and misses it otherwise. The object is published at the version that `row` states.
fn recovered(row: Event, restored: bool) -> World {
    let published = match &row {
        Event::InvalidateInterval { version, .. } => *version,
        _ => 0,
    };
    recovered_at(published, &[row], restored)
}

/// [`recovered`] with the object published at `published`, whatever the rows state, and with `rows` as C's
/// INVALIDATEs in their order.
fn recovered_at(published: u64, rows: &[Event], restored: bool) -> World {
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
    world.note_version(MEMBER, label, published);
    world.join_unit(MEMBER, UNIT, CUT);
    world.events.extend(rows.iter().map(copy_of));
    world.events.push(activated(D));
    if !restored {
        world.events.push(missed(MEMBER, D));
        return world;
    }
    world.events.extend(served(label, D));
    world
}

/// A copy of `row`, an INVALIDATE's event.
fn copy_of(row: &Event) -> Event {
    match *row {
        Event::Invalidate { n, tenure } => Event::Invalidate { n, tenure },
        Event::InvalidateInterval {
            n,
            label,
            tenure,
            interval,
            version,
            durable,
        } => Event::InvalidateInterval {
            n,
            label,
            tenure,
            interval,
            version,
            durable,
        },
        _ => panic!("premise: the row of an INVALIDATE"),
    }
}

/// `tenure`'s restore of the object under `label` from the cut, and its read of the label's whole bytes.
fn served(label: Label, tenure: Tenure) -> [Event; 2] {
    let restore = Event::Restore {
        n: MEMBER,
        label,
        tenure,
        cut: CUT,
    };
    [restore, hit(label, tenure)]
}

/// `tenure`'s read of the object that returned the whole bytes of `label`.
fn hit(label: Label, tenure: Tenure) -> Event {
    Event::Read {
        n: MEMBER,
        tenure,
        high_water: Some(tenure),
        answer: Answer::Hit(label, content(MEMBER, label)),
    }
}

/// The members and the served members of D's account where the history of the object passes, and the violated rule
/// where it fails.
fn judged(row: Event, restored: bool) -> Result<(u32, u32), (Obligation, &'static str)> {
    successor(&recovered(row, restored))
}

/// The members and the served members of D's account in `world`'s history of the object, or the violated rule.
fn successor(world: &World) -> Result<(u32, u32), (Obligation, &'static str)> {
    let judged = world.judged_group(&[MEMBER]);
    let Ok(accounts) = &judged else {
        return Err(violated(judged));
    };
    let [_, successor] = accounts.as_slice() else {
        panic!("one account for C and one for D: {accounts:?}");
    };
    assert_eq!(successor.tenure, D);
    Ok((successor.members, successor.served))
}

/// What the rows of the object's history state of C's INVALIDATE, read from the rows themselves: the cover of each
/// invalidation row as the oracle prints it, `None` where the row names the whole key, and for each eviction row
/// whether the row carries information, which a removal's row does only where its record is durable.
fn stated(world: &World) -> (Vec<String>, Vec<bool>) {
    use crate::oracle::{ActionKind, OpId};
    let history = world.history(Some(&[MEMBER]));
    let (mut covers, mut evictions) = (Vec::new(), Vec::new());
    let mut seen: Vec<OpId> = Vec::new();
    for row in history.rows() {
        if seen.contains(&row.op) {
            continue;
        }
        match row.kind {
            ActionKind::Invalidate => covers.push(format!("{:?}", row.covers)),
            ActionKind::Evict => evictions.push(row.records_event()),
            _ => continue,
        }
        seen.push(row.op);
    }
    (covers, evictions)
}

/// At version 0 the event writes the rows of the INVALIDATE by key, whatever its interval and whatever the case
/// states of the removal's record: the object is no member of D's set. The rows are held to the rows of the event by
/// key and, apart from that event's own writer, to what they must state: one invalidation of the whole key and no
/// eviction.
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
            let whole_key = (vec!["None".to_owned()], Vec::new());
            let written = stated(&recovered(row(), false));
            assert_eq!(written, whole_key, "{interval:?}, {durable}");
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
/// case states of a removal's record. Each row of the table also holds what the rows state: the interval as the
/// invalidation's cover, and one eviction row above the version, which carries information only where the removal's
/// record is durable, and none below it.
#[test]
fn an_interval_that_leaves_the_version_out_leaves_the_entry_to_its_removal() {
    let rule = "a retained entry outside every damage set was lost on host loss";
    let lost = Err((Obligation::Restart, rule));
    let (above, below) = (
        "Some(Range { lo: 21, hi: 21 })",
        "Some(Range { lo: 3, hi: 19 })",
    );
    let rows = [
        ((21, 21), true, false, Ok((0, 0)), (above, vec![true])),
        ((21, 21), false, true, Ok((1, 1)), (above, vec![false])),
        ((21, 21), false, false, lost, (above, vec![false])),
        ((3, 19), true, true, Ok((1, 1)), (below, vec![])),
        ((3, 19), true, false, lost, (below, vec![])),
        ((3, 19), false, true, Ok((1, 1)), (below, vec![])),
        ((3, 19), false, false, lost, (below, vec![])),
    ];
    for (interval, durable, restored, expected, (cover, evictions)) in rows {
        let name = format!("{interval:?}, durable {durable}, restored {restored}");
        let row = || invalidated(20, interval, durable);
        assert_eq!(judged(row(), restored), expected, "{name}");
        let written = stated(&recovered(row(), restored));
        assert_eq!(written, (vec![cover.to_owned()], evictions), "{name}");
    }
}

/// The index of D's activation among `world`'s events.
fn activation_of_d(world: &World) -> usize {
    let activates = |event: &Event| matches!(event, Event::Activate { tenure, .. } if *tenure == D);
    let at = world.events.iter().position(activates);
    at.expect("premise: D activates")
}

/// The version of a publication is the one that its fill wrote, whichever row names the label. The label stands at
/// version 20. C's first INVALIDATE, of [3, 3], states version 21 of it, and its second, of [20, 20], states 20 and
/// covers the label. A recorder that takes the publication's version from the first row that names the label writes
/// the publication at 21, and the oracle then passes D's restore of the covered label. The world refuses the history.
#[test]
#[should_panic(expected = "states a version of")]
fn a_row_that_states_another_version_than_the_labels_publication_recorded_is_refused() {
    let rows = [
        invalidated(21, (3, 3), false),
        invalidated(20, (20, 20), false),
    ];
    let _ = successor(&recovered_at(20, &rows, true));
}

/// A label that C publishes behind the INVALIDATE is judged by the version of its own fill. The object's first label
/// stands at 20, and [20, 20] covers it. C then publishes a later label at 22, which the interval leaves out, and the
/// cut captures it. D owes the later label alone: the history passes where D restores and serves it, and fails as a
/// loss where D misses the object. A recorder that gives a version only to the label that a row names hands the
/// oracle the later publication without one, and the oracle refuses the history as malformed.
#[test]
fn a_label_published_behind_the_interval_is_judged_by_the_version_of_its_own_fill() {
    let later = Label(109);
    let unit = UNIT + 1;
    let judged = |restored: bool| {
        let mut world = recovered_at(20, &[invalidated(20, (20, 20), false)], false);
        world.events.truncate(activation_of_d(&world));
        let member = world.objects.last_mut().expect("premise: the member");
        member.later = Some((later, unit));
        world.events.push(Event::Publish {
            n: MEMBER,
            label: later,
            tenure: Some(C),
        });
        world.note_version(MEMBER, later, 22);
        world.events.push(Event::Captured {
            n: MEMBER,
            label: later,
            units: (unit, unit),
            cut: CUT,
            version: 22,
        });
        world.events.push(Event::Activate {
            tenure: D,
            cut: Some(CUT),
        });
        match restored {
            true => world.events.extend(served(later, D)),
            false => world.events.push(missed(MEMBER, D)),
        }
        successor(&world)
    };
    assert_eq!(judged(true), Ok((1, 1)));
    let lost = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(judged(false), Err((Obligation::Restart, lost)));
}

/// A removal that a row states is held against the rows behind it. C's INVALIDATE of [21, 21] removed the entry at
/// version 20 from C's index, so a hit of the label in C with no publication between contradicts the row. The oracle
/// reads an eviction row without a durable record as no information and passes such a hit; the world refuses the
/// history.
#[test]
#[should_panic(expected = "served the label that its own INVALIDATE removed")]
fn a_hit_in_the_tenure_whose_invalidate_removed_the_label_is_refused() {
    let mut world = recovered_at(20, &[invalidated(20, (21, 21), false)], true);
    let at = activation_of_d(&world);
    world.events.insert(at, hit(first(MEMBER), C));
    let _ = successor(&world);
}

/// A removal whose record the row states on the media is applied by every later load, so a restore of the label
/// contradicts the row. The oracle takes the entry out of what D owes and passes D's restore and hit with no member;
/// the world refuses the history.
#[test]
#[should_panic(expected = "restored the label whose removal the history states on the media")]
fn a_restore_behind_a_removal_that_the_row_states_on_the_media_is_refused() {
    let _ = successor(&recovered_at(20, &[invalidated(20, (21, 21), true)], true));
}
