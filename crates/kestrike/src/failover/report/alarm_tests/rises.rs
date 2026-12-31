//! For both whole and partial counts, each `positive` row with `again` set to 0 fires again when a matching record's
//! count exceeds the run's previous reading.

use serde_json::{Value, json};

use super::{AGAIN, catalog, controls, firing_times, part, row, row_at, validate};
use crate::failover::loss::Health;
use crate::failover::report::status::{
    RECEIPTS, ReceiptCount, STANDBYS, Standby, ZonePart, health_at,
};
use crate::failover::zone_loop::status::Blocker;

type Set = fn(&mut ZonePart, u32);

/// Each setter writes the `ZonePart` count that its catalog row reads.
const RISING: [(&str, Set); 8] = [
    ("moved-unserved", |part, count| part.moved_unserved = count),
    ("no-standby-past-target", |part, count| {
        part.standby[controls::slot(STANDBYS, Standby::Past)] = count
    }),
    ("quorum-unreachable", |part, count| {
        part.blockers[Blocker::QuorumUnreachable.position()] = count
    }),
    ("replacement-exhausted", |part, count| {
        part.blockers[Blocker::ReplacementExhausted.position()] = count
    }),
    ("replacement-held", |part, count| {
        part.receipts[controls::slot(RECEIPTS, ReceiptCount::Held)] = count
    }),
    ("stale-serving", |part, count| {
        part.stale_serving = count;
        part.stale_oldest_us = (count > 0).then_some(1);
    }),
    ("standby-silent", |part, count| {
        part.blockers[Blocker::StandbySilent.position()] = count
    }),
    ("volume-lost", |part, count| {
        part.volumes[health_at(Some(Health::Lost))] = count
    }),
];

#[derive(Debug, Clone, Copy)]
enum Read {
    Whole(u32),
    Partial(u32),
}
use Read::{Partial, Whole};

fn fires(row: &Value, set: Set, reads: &[Read]) -> Vec<usize> {
    let status = |(at, &read): (usize, &Read)| {
        let (Whole(count) | Partial(count)) = read;
        let mut part = part(1, at as u64 + 1);
        (part.flags.reports, part.flags.instances) = (true, true);
        part.flags.store = matches!(read, Whole(_));
        set(&mut part, count);
        controls::Step::Status(vec![part])
    };
    let steps: Vec<controls::Step> = reads.iter().enumerate().map(status).collect();
    let (on, at) = firing_times(row, &steps);
    let position = |us: &u64| at.iter().position(|read| read == us).unwrap();
    on.iter().map(position).collect()
}

fn guards_the_store(row: &Value) -> bool {
    let guards = row["guard"].as_array().unwrap().iter();
    guards
        .map(|filter| &filter["field"])
        .any(|field| field == "zones.flags.store")
}

fn fires_at(
    judged: impl Fn(&Value) -> bool,
    histories: &[(&[Read], &[usize])],
) -> Vec<&'static str> {
    let catalog = catalog();
    let mut ids = Vec::new();
    for (id, set) in RISING {
        let row = row(&catalog, id);
        if !judged(&row) {
            continue;
        }
        for &(reads, expected) in histories {
            assert_eq!(fires(&row, set, reads), expected, "{id}: {reads:?}");
        }
        ids.push(id);
    }
    ids
}

pub(crate) fn rising<'c>(catalog: &'c Value, source: &str) -> Vec<&'c str> {
    let rows = catalog["rows"].as_array().unwrap();
    let rising =
        |row: &&Value| row["condition"]["op"] == "positive" && row[AGAIN] == json!({"reports": 0});
    let mut stated: Vec<&str> = (rows.iter().filter(|row| row["source"] == source))
        .filter(rising)
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    stated.sort_unstable();
    stated
}

#[test]
fn the_rows_that_hear_a_rise_of_a_standing_count_are_the_listed_ones() {
    assert_eq!(rising(&catalog(), "status"), RISING.map(|(id, _)| id));
    assert_eq!(rising(&catalog(), "report"), ["owner-unstarted"]);
}

#[test]
fn a_standing_count_fires_at_its_start_and_on_each_rise_above_the_last_one_read() {
    const FIRST: usize = 4;
    const SECOND: usize = 364;
    let counted = |at: usize| u32::from(at >= FIRST) + u32::from(at >= SECOND);
    let hour: Vec<Read> = (0..500).map(|at| Whole(counted(at))).collect();
    let fall: Vec<Read> = (0..500)
        .map(|at| Whole(2 - u32::from(at >= SECOND)))
        .collect();
    let whole: [(&[Read], &[usize]); 8] = [
        (&[Whole(1), Whole(1), Whole(1), Whole(1)], &[0]),
        (
            &[Whole(0), Whole(1), Whole(2), Whole(2), Whole(4)],
            &[1, 2, 4],
        ),
        (&[Whole(3), Whole(2), Whole(1)], &[0]),
        (&[Whole(2), Whole(1), Whole(2)], &[0, 2]),
        (&[Whole(2), Whole(0), Whole(1)], &[0, 2]),
        (&[Whole(2), Whole(2)], &[0]),
        (&hour, &[FIRST, SECOND]),
        (&fall, &[0]),
    ];
    assert_eq!(fires_at(|_| true, &whole), RISING.map(|(id, _)| id));
    let catalog = catalog();
    for (id, set) in RISING {
        let mut standing = row(&catalog, id);
        standing.as_object_mut().unwrap().remove(AGAIN);
        assert_eq!(fires(&standing, set, &hour), [FIRST], "{id}");
    }
}

#[test]
fn a_partial_record_leaves_the_last_count_unless_its_own_count_proves_a_rise() {
    let held = fires_at(
        guards_the_store,
        &[
            (&[Whole(1), Partial(0), Whole(1)], &[0]),
            (&[Whole(1), Partial(0), Whole(2)], &[0, 2]),
            (&[Whole(2), Partial(1), Whole(2)], &[0]),
            (&[Whole(1), Partial(2), Whole(2)], &[0, 1]),
            (&[Partial(1), Whole(1)], &[0]),
            (&[Partial(1), Whole(2)], &[0, 1]),
            (&[Whole(2), Whole(0), Partial(1)], &[0, 2]),
        ],
    );
    assert_eq!(
        held,
        [
            "no-standby-past-target",
            "quorum-unreachable",
            "replacement-exhausted",
            "replacement-held",
            "standby-silent"
        ]
    );
}

#[test]
fn a_row_whose_count_the_status_carries_reads_a_partial_record_as_a_whole_one() {
    let read = fires_at(
        |row| !guards_the_store(row),
        &[
            (&[Whole(1), Partial(0), Whole(1)], &[0, 2]),
            (&[Whole(1), Partial(0), Partial(1)], &[0, 2]),
            (&[Whole(1), Partial(0), Whole(2)], &[0, 2]),
            (&[Whole(2), Partial(1), Whole(2)], &[0, 2]),
            (&[Whole(1), Partial(2), Whole(2)], &[0, 1]),
            (&[Partial(1), Whole(1)], &[0]),
            (&[Partial(1), Whole(2)], &[0, 1]),
            (&[Whole(2), Whole(0), Partial(1)], &[0, 2]),
        ],
    );
    assert_eq!(read, ["moved-unserved", "stale-serving", "volume-lost"]);
}

#[test]
fn again_0_is_refused_on_a_window_of_two_reports_and_on_each_run_condition_but_positive() {
    let names = controls::names();
    let refusals = |id: &str, window: u64| {
        let mut planted = catalog();
        let at = row_at(&planted, id);
        let row = &mut planted["rows"][at];
        row[AGAIN] = json!({"reports": 0});
        row["window"]["reports"] = window.into();
        let op = row["condition"]["op"].as_str().unwrap().to_owned();
        let refused = validate(&planted, &names).into_iter();
        let reasons = refused.filter(|refused| refused.row == id);
        (
            op,
            reasons.map(|refused| refused.reason).collect::<Vec<_>>(),
        )
    };
    for (id, op) in [
        ("capture-side-list", "in"),
        ("suffix-backlog-full", "full"),
        ("host-silent", "ratio"),
        ("owner-stalled", "flat"),
    ] {
        let (read, reasons) = refusals(id, 1);
        assert_eq!(read, op, "{id}");
        assert!(reasons.contains(&"again".to_owned()), "{id}: {reasons:?}");
    }
    for (id, _) in RISING {
        assert_eq!(refusals(id, 1).1, [""; 0], "{id}");
        let rise = "again 0 reads the rise of one report".to_owned();
        let (_, reasons) = refusals(id, 2);
        assert!(reasons.contains(&rise), "{id}: {reasons:?}");
    }
}
