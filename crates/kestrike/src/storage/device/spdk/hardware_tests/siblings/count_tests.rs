//! The fixtures distinguish owner selection by marginal gain from the `Bound::RateOfRaw` check. A regression
//! in `fills-p99-half` makes `count` return `Count::Fails` for the selected owner count.

use super::count::{Count, MOST, Places, ROWS, Table, count, places};
use super::pairs::{Bound, Share};

fn share(mean: f64, lower: f64, upper: f64) -> Option<Share> {
    Some(Share {
        pairs: 20,
        mean,
        lower,
        upper,
    })
}

fn both(mean: f64, lower: f64, upper: f64) -> [Option<Share>; 2] {
    [share(mean, lower, upper); 2]
}

fn table(more: [f64; 3], rows_at: usize) -> Table {
    let more = more.map(|mean| both(mean, mean - 0.01, mean + 0.01));
    let mut rows = [[None; ROWS.len()]; MOST - 1];
    if let Some(at) = rows_at.checked_sub(2) {
        rows[at] = [share(1.0, 0.995, 1.005); ROWS.len()];
    }
    Table {
        more,
        over_one: [both(1.70, 1.66, 1.74); 3],
        rows,
    }
}

const OF_RAW: [(f64, f64, f64); MOST] = [
    (0.51, 0.50, 0.52),
    (0.97, 0.96, 0.98),
    (1.01, 1.00, 1.02),
    (1.02, 1.01, 1.03),
];

fn landed(by_bar: bool) -> Option<usize> {
    if by_bar {
        let meets = |&(mean, lower, upper): &(f64, f64, f64)| {
            share(mean, lower, upper).is_some_and(|share| Bound::RateOfRaw.holds(share))
        };
        return OF_RAW.iter().position(meets).map(|at| at + 1);
    }
    match count(2, &table([1.90, 1.04, 1.01], 3)) {
        Count::Lands { owners, .. } => Some(owners),
        _ => None,
    }
}

fn lands(owners: usize) -> Count {
    Count::Lands {
        owners,
        ceiling: owners == MOST,
    }
}

#[test]
fn the_count_is_where_one_owner_more_adds_under_three_percent() {
    assert_eq!(
        landed(false),
        Some(3),
        "the count is the least that meets the bar"
    );
    assert_eq!(count(1, &table([1.02, 1.90, 1.90], 1)), lands(1));
    assert_eq!(count(2, &table([1.90, 1.029, 1.90], 2)), lands(2));
    assert_eq!(count(2, &table([1.90, 1.03, 1.03], 4)), lands(4));
    assert_eq!(count(4, &table([1.90, 1.90, 1.03], 4)), lands(4));
    assert_eq!(count(3, &table([1.90, 1.02, 1.01], 2)), lands(2));
    let mut one_size = table([1.90, 1.00, 1.00], 3);
    one_size.more[1][1] = share(1.05, 1.04, 1.06);
    assert_eq!(count(2, &one_size), lands(3));
}

#[test]
#[should_panic(expected = "the count is the least that meets the bar")]
fn negative_control_a_count_taken_because_it_meets_the_bar() {
    assert_eq!(
        landed(true),
        Some(3),
        "the count is the least that meets the bar"
    );
}

#[test]
fn a_miss_of_the_bar_stays_a_miss_beside_the_count() {
    assert_eq!(count(2, &table([1.70, 1.01, 1.01], 2)), lands(2));
    let two = share(0.87, 0.86, 0.88).unwrap();
    assert!(!Bound::RateOfRaw.holds(two));
    assert!(Bound::RateOfRaw.holds(Share { lower: 0.95, ..two }));
    let under = Share {
        lower: 0.9499,
        ..two
    };
    assert!(!Bound::RateOfRaw.holds(under));
    assert!(Bound::TailOfRaw.holds(Share { upper: 1.10, ..two }));
    assert!(!Bound::TailOfRaw.holds(Share { upper: 1.57, ..two }));
}

const WORSE: &str = "the count lands with a row worse than one owner's";

fn worse(row_read: bool) -> Count {
    let mut table = table([1.70, 1.01, 1.01], 2);
    let fills = ROWS.iter().position(|(name, _)| *name == "fills-p99-half");
    if row_read {
        table.rows[0][fills.unwrap()] = share(1.20, 1.05, 1.57);
    }
    count(2, &table)
}

fn fails(row: &str) -> Count {
    Count::Fails {
        owners: 2,
        row: row.to_owned(),
    }
}

#[test]
fn a_count_with_a_row_worse_than_one_owner_s_does_not_land() {
    let fills = fails("fills-p99-half of 2 owners beside one");
    assert_eq!(worse(true), fills, "{WORSE}");
    let mut level = table([1.70, 1.01, 1.01], 2);
    level.over_one[0][1] = share(1.01, 0.99, 1.03);
    let over = fails("hits-4096-rate of 2 owners over one");
    assert_eq!(count(2, &level), over);
    for (at, (name, bound)) in ROWS.iter().enumerate() {
        let mut table = table([1.70, 1.01, 1.01], 2);
        table.rows[0][at] = match bound {
            Bound::RateOfOne => share(0.99, 0.9899, 1.0),
            _ => share(1.02, 1.0, 1.0301),
        };
        let row = format!("{name} of 2 owners beside one");
        assert_eq!(count(2, &table), fails(&row));
        table.rows[0][at] = match bound {
            Bound::RateOfOne => share(0.995, 0.99, 1.0),
            _ => share(1.02, 1.0, 1.03),
        };
        assert_eq!(count(2, &table), lands(2), "{name}");
    }
}

#[test]
#[should_panic(expected = "the count lands with a row worse than one owner's")]
fn negative_control_a_count_that_lands_with_its_worse_row_unread() {
    let fills = fails("fills-p99-half of 2 owners beside one");
    assert_eq!(worse(false), fills, "{WORSE}");
}

const PASSED: &str = "a void arm read as a pass";

fn unread(what: &str) -> Count {
    Count::Unread {
        what: what.to_owned(),
    }
}

fn voided(void: bool) -> Vec<(Count, Count)> {
    let whole = || table([1.70, 1.01, 1.01], 2);
    let gone = |share: &mut Option<Share>| {
        if void {
            *share = None;
        }
    };
    let mut read = Vec::new();
    let mut next = whole();
    gone(&mut next.more[1][0]);
    read.push((count(2, &next), unread("3 owners beside 2")));
    let mut over = whole();
    gone(&mut over.over_one[0][1]);
    let what = "hits-4096-rate of 2 owners over one";
    read.push((count(2, &over), unread(what)));
    for (at, (name, _)) in ROWS.iter().enumerate() {
        let mut row = whole();
        gone(&mut row.rows[0][at]);
        let what = format!("{name} of 2 owners beside one");
        read.push((count(2, &row), unread(&what)));
    }
    read
}

#[test]
fn a_missing_arm_and_a_void_one_give_no_verdict() {
    for (read, expected) in voided(true) {
        assert_eq!(read, expected, "{PASSED}");
    }
    let mut elsewhere = table([1.70, 1.01, 1.01], 3);
    let what = format!("{} of 2 owners beside one", ROWS[0].0);
    assert_eq!(count(2, &elsewhere), unread(&what));
    elsewhere.more[0] = [None; 2];
    assert_eq!(count(2, &elsewhere), unread(&what));
    assert_eq!(count(1, &elsewhere), unread("2 owners beside 1"));
    for first in [0, 5] {
        let what = format!("the first count {first} is outside 1 to 4");
        assert_eq!(count(first, &elsewhere), unread(&what));
    }
}

#[test]
#[should_panic(expected = "a void arm read as a pass")]
fn negative_control_a_void_arm_read_as_a_pass() {
    for (read, expected) in voided(false) {
        assert_eq!(read, expected, "{PASSED}");
    }
}

#[test]
fn the_owners_places_are_held_to_the_drive_s_reads_in_flight() {
    let read = |all, reaches, an_owner_needs| {
        Some(Places {
            all,
            reaches,
            an_owner_needs,
        })
    };
    assert_eq!(places(4, 72), read(288, true, 72));
    assert_eq!(places(3, 72), read(216, false, 96));
    assert_eq!(places(2, 96), read(192, false, 144));
    assert_eq!(places(1, 96), read(96, false, 288));
    assert_eq!(places(3, 100), read(300, true, 96));
    assert_eq!(places(0, 72), None);
    assert_eq!(places(5, 72), None);
}
