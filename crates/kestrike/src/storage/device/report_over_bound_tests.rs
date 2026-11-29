//! An extended Report whose header counts more registrants than the bound.
//!
//! Own-record errors within the bounded row prefix take precedence over an excessive registrant count.
//!
//! The scenario calls the crate's own check, `check_report_identity`, on the raw bytes of an extended Report
//! whose header counts more registrants than `ReservationLimits::registrants()`. The visible rows are the
//! first `registrants()` rows. When they hold an alias of the own attachment (two records with the own host
//! ID, or the own host ID under another key), the refusal is the alias's own cause and not `Inconclusive`.
//! The sibling runs the same headers over rows with no alias: an over-bound header refuses
//! `Inconclusive { regctl }` and a header within the bound passes.
//!
//! Every expected refusal is computed from the rows the test wrote. The check is a pure function of the bytes,
//! the limits and the own pair, so no fixture outlives a failed assertion.

use super::{ReportError, ReservationLimits, check_report_identity};
use crate::failover::evidence::{NotSole, Pair};
use crate::failover::identity::{Exhid, Key};

/// The host ID of the own attachment, as every byte of a Report row's host field.
const OWN_HOST: u8 = 1;
/// The registrant bound of the scenario's limits: a Report shows this many rows at most.
const BOUND: usize = 3;

fn key(n: u64) -> Key {
    Key::decode((n << 32) | n).expect("a valid key")
}

/// The own attachment's pair: the own host ID under key 1.
fn own() -> Pair {
    Pair {
        exhid: Exhid::new([OWN_HOST; 16]).expect("a nonzero host ID"),
        key: key(1),
    }
}

/// `BOUND` registrants a Report, two reservation commands outstanding at most.
fn limits() -> ReservationLimits {
    let limits = ReservationLimits::new(BOUND as u32, 2, 10, 20).expect("valid limits");
    assert_eq!(
        limits.registrants() as usize,
        BOUND,
        "premise: the bound is BOUND"
    );
    limits
}

/// An extended Report's bytes under reservation type 2: a 64-byte header that counts `count` registrants,
/// then one 64-byte row for each `(host, key)`, each under its own controller ID. `count` is free of the
/// number of rows, as a device's header is.
fn report(count: u16, rows: &[(u8, Key)]) -> Vec<u8> {
    let mut bytes = vec![0; 64 + 64 * rows.len()];
    bytes[4] = 2;
    bytes[5..7].copy_from_slice(&count.to_le_bytes());
    for (n, &(host, key)) in rows.iter().enumerate() {
        let row = &mut bytes[64 + 64 * n..64 + 64 * (n + 1)];
        row[..2].copy_from_slice(&(n as u16 + 1).to_le_bytes());
        row[8..16].copy_from_slice(&key.encode().to_le_bytes());
        row[16..32].fill(host);
    }
    bytes
}

fn check(bytes: &[u8]) -> Result<(), ReportError> {
    check_report_identity(bytes, limits(), own())
}

/// The headers the scenario judges: one above the bound, the bound's two neighbors above it, and the widest
/// count the field holds.
const OVER_BOUND: [u16; 3] = [BOUND as u16 + 1, BOUND as u16 + 2, u16::MAX];

#[test]
fn two_visible_own_host_rows_refuse_duplicate_before_inconclusive() {
    // The alias takes each pair of places among the visible rows, under the own key or another key.
    let placements: [[(u8, Key); BOUND]; 4] = [
        [(OWN_HOST, key(1)), (OWN_HOST, key(1)), (5, key(5))],
        [(OWN_HOST, key(1)), (5, key(5)), (OWN_HOST, key(7))],
        [(5, key(5)), (OWN_HOST, key(7)), (OWN_HOST, key(1))],
        [(OWN_HOST, key(7)), (OWN_HOST, key(8)), (5, key(5))],
    ];
    for count in OVER_BOUND {
        for rows in placements {
            let refusal = check(&report(count, &rows));
            assert_eq!(
                refusal,
                Err(ReportError::DuplicateOwnHostId { records: 2 }),
                "a header of {count} registrants above the bound {BOUND} with two visible records of \
                 the own host ID refuses with the alias's cause, rows {rows:?}",
            );
            assert_eq!(
                refusal.map_err(ReportError::refusal),
                Err(NotSole::DuplicateOwnRecord),
                "the caller reads the alias as a duplicate own record, not an excess, rows {rows:?}",
            );
        }
    }
}

#[test]
fn every_visible_row_of_the_own_host_is_counted_before_inconclusive() {
    let rows = [(OWN_HOST, key(1)); BOUND];
    for count in OVER_BOUND {
        assert_eq!(
            check(&report(count, &rows)),
            Err(ReportError::DuplicateOwnHostId {
                records: BOUND as u32
            }),
            "a header of {count} registrants above the bound {BOUND} counts each visible record of \
             the own host ID",
        );
    }
}

#[test]
fn visible_own_host_under_another_key_refuses_own_host_id_key_before_inconclusive() {
    for count in OVER_BOUND {
        for place in 0..BOUND {
            let mut rows = [(5, key(5)), (6, key(6)), (7, key(7))];
            rows[place] = (OWN_HOST, key(9));
            let refusal = check(&report(count, &rows));
            assert_eq!(
                refusal,
                Err(ReportError::OwnHostIdKey),
                "a header of {count} registrants above the bound {BOUND} with the own host ID under \
                 another key in visible row {place} refuses with that cause",
            );
            assert_eq!(
                refusal.map_err(ReportError::refusal),
                Err(NotSole::DuplicateOwnRecord),
                "the caller reads the rekeyed own host ID as a duplicate own record, row {place}",
            );
        }
    }
}

#[test]
fn an_alias_in_visible_rows_refuses_the_same_with_the_hidden_rows_present() {
    // The bytes hold every row the header counts. The alias is in the visible rows, so the rows past the bound
    // change nothing.
    let rows = [
        (OWN_HOST, key(1)),
        (5, key(5)),
        (OWN_HOST, key(1)),
        (6, key(6)),
        (7, key(7)),
    ];
    assert_eq!(
        check(&report(rows.len() as u16, &rows)),
        Err(ReportError::DuplicateOwnHostId { records: 2 }),
        "an alias in the visible rows of an over-bound Report refuses with the alias's cause",
    );
}

/// The sibling: the same over-bound headers over visible rows with no alias refuse `Inconclusive` with the
/// header's count, and a header within the bound passes.
#[test]
fn sibling_no_visible_alias_refuses_inconclusive_and_a_bounded_header_passes() {
    let foreign = [(5, key(5)), (6, key(6)), (7, key(7))];
    let own_once = [(5, key(5)), (OWN_HOST, key(1)), (7, key(7))];
    for rows in [foreign, own_once] {
        for count in OVER_BOUND {
            let refusal = check(&report(count, &rows));
            assert_eq!(
                refusal,
                Err(ReportError::Inconclusive {
                    regctl: u32::from(count)
                }),
                "a header of {count} registrants above the bound {BOUND} with no visible alias is \
                 inconclusive, rows {rows:?}",
            );
            assert_eq!(
                refusal.map_err(ReportError::refusal),
                Err(NotSole::Excess),
                "the caller reads an over-bound header with no visible alias as an excess",
            );
        }
        for count in 0..=BOUND {
            assert_eq!(
                check(&report(count as u16, &rows[..count])),
                Ok(()),
                "a header of {count} registrants within the bound {BOUND} with no alias passes, \
                 rows {rows:?}",
            );
        }
    }
}

/// The sibling of the hidden rows: a record past the bound is not a visible row, so an alias that only the
/// hidden rows complete leaves the over-bound Report inconclusive.
#[test]
fn sibling_an_alias_completed_past_the_bound_is_inconclusive() {
    let rows = [
        (OWN_HOST, key(1)),
        (5, key(5)),
        (6, key(6)),
        (OWN_HOST, key(1)),
        (OWN_HOST, key(9)),
    ];
    assert_eq!(
        check(&report(rows.len() as u16, &rows)),
        Err(ReportError::Inconclusive {
            regctl: rows.len() as u32
        }),
        "only the first {BOUND} rows of an over-bound Report are counted for the own record",
    );
}

/// The sibling of the bounded header: within the bound the same aliases refuse with the same causes, so the
/// over-bound tests differ from these in the header's count alone.
#[test]
fn sibling_a_bounded_header_refuses_the_same_aliases() {
    let duplicate = [(OWN_HOST, key(1)), (OWN_HOST, key(1)), (5, key(5))];
    assert_eq!(
        check(&report(BOUND as u16, &duplicate)),
        Err(ReportError::DuplicateOwnHostId { records: 2 }),
        "two records of the own host ID within the bound refuse as a duplicate",
    );
    let rekeyed = [(5, key(5)), (OWN_HOST, key(9)), (7, key(7))];
    assert_eq!(
        check(&report(BOUND as u16, &rekeyed)),
        Err(ReportError::OwnHostIdKey),
        "the own host ID under another key within the bound refuses with that cause",
    );
}

/// The sibling of the missing rows: an over-bound header promises `BOUND` visible rows, and bytes that lack
/// one of them are truncated whatever the rows that are present hold.
#[test]
fn sibling_an_over_bound_header_short_of_its_visible_rows_is_truncated() {
    let rows = [(OWN_HOST, key(1)), (OWN_HOST, key(1))];
    for count in OVER_BOUND {
        assert_eq!(
            check(&report(count, &rows)),
            Err(ReportError::Truncated),
            "a header of {count} registrants over {} rows lacks a visible row",
            rows.len(),
        );
    }
}
