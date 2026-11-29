//! The count of own records among the controller rows of a Report.
//!
//! "Counts the own record among a Report's header-less `entries`, a whole number of 64-byte
//! controller rows, by host ID and key. The controller ID carries no per-attachment identity, so the count
//! never reads it. `Ok` also covers a Report with no record carrying the own host ID, which is legal before
//! Register; presence and holdership are the caller's checks. [...] `Truncated` when `entries` ends in a
//! partial row, `DuplicateOwnHostId` when more than one row carries `own.exhid`, and `OwnHostIdKey` when the
//! one such row carries a key other than `own.key`."
//!
//! The scenario builds raw controller rows byte by byte and judges each Report through `check_own_record`.
//! Two or three rows that carry the own host ID must refuse `DuplicateOwnHostId` with their count, whether
//! their controller IDs are equal or different, whichever of them carries the own key, and wherever foreign
//! rows stand between them. One own row under another key must refuse `OwnHostIdKey`, and a trailing partial
//! row must refuse `Truncated`. The counterpart shows one own row under the own key passing at every controller
//! ID, and Reports with no own host ID passing.

use super::{ReportError, check_own_record};
use crate::failover::evidence::Pair;
use crate::failover::identity::{Exhid, Key};

/// The own host ID and a foreign one.
const OWN: [u8; 16] = [0xa1; 16];
const FOREIGN: [u8; 16] = [0xb2; 16];

/// The key of epoch 1 and `incarnation`, which is not zero.
fn key(incarnation: u32) -> Key {
    Key::decode((1 << 32) | u64::from(incarnation)).expect("premise: an epoch-1 key decodes")
}

/// The own pair: the own host ID under key 7.
fn own() -> Pair {
    Pair {
        exhid: Exhid::new(OWN).expect("premise: a host ID that is not zero"),
        key: key(7),
    }
}

/// One 64-byte controller row of an extended Report: the controller ID in bytes 0..2, the key in bytes
/// 8..16 and the host ID in bytes 16..32, the fields little-endian as the device writes them.
fn row(cntlid: u16, key: Key, exhid: [u8; 16]) -> [u8; 64] {
    let mut row = [0; 64];
    row[..2].copy_from_slice(&cntlid.to_le_bytes());
    row[8..16].copy_from_slice(&key.encode().to_le_bytes());
    row[16..32].copy_from_slice(&exhid);
    row
}

/// Controller IDs of two rows: equal, adjacent, and the field's two ends in both orders.
const CNTLIDS: [(u16, u16); 5] = [(1, 1), (1, 2), (2, 1), (0, u16::MAX), (u16::MAX, 0)];

/// `DuplicateOwnHostId` when more than one row carries `own.exhid`, counted by host ID, never by
/// controller ID.
#[test]
fn rows_that_share_the_own_host_id_refuse_as_duplicates_whatever_their_controller_ids() {
    let own = own();
    let other = key(9);
    let mut wrong = Vec::new();
    let mut judged = 0;
    // Which of the two own rows carries the own key: the first, the second, both, neither.
    for (first, second) in [
        (own.key, other),
        (other, own.key),
        (own.key, own.key),
        (other, key(11)),
    ] {
        for (a, b) in CNTLIDS {
            let pair = [row(a, first, OWN), row(b, second, OWN)];
            let apart = [
                row(3, key(5), FOREIGN),
                row(a, first, OWN),
                row(4, own.key, FOREIGN),
                row(b, second, OWN),
            ];
            let three = [row(a, first, OWN), row(b, second, OWN), row(a, second, OWN)];
            for (rows, records) in [(&pair[..], 2), (&apart[..], 2), (&three[..], 3)] {
                judged += 1;
                let found = check_own_record(rows.as_flattened(), own);
                if found != Err(ReportError::DuplicateOwnHostId { records }) {
                    wrong.push(format!(
                        "{} rows, {records} with the own host ID, controller IDs ({a}, {b}), keys ({first:?}, {second:?}): {found:?}",
                        rows.len()
                    ));
                }
            }
        }
    }
    assert_eq!(judged, 60, "premise: every arrangement was judged");
    assert!(
        wrong.is_empty(),
        "more than one row with the own host ID must refuse DuplicateOwnHostId: {wrong:#?}"
    );
}

/// `OwnHostIdKey` when the one row with the own host ID carries another key, and `Truncated` when
/// `entries` ends in a partial row.
#[test]
fn one_own_row_under_another_key_and_a_trailing_partial_row_refuse() {
    let own = own();
    let mut wrong = Vec::new();
    for cntlid in [0, 1, 2, u16::MAX] {
        for rows in [
            vec![row(cntlid, key(9), OWN)],
            vec![row(3, own.key, FOREIGN), row(cntlid, key(9), OWN)],
            vec![row(cntlid, key(9), OWN), row(cntlid, own.key, FOREIGN)],
        ] {
            let found = check_own_record(rows.as_flattened(), own);
            if found != Err(ReportError::OwnHostIdKey) {
                wrong.push(format!(
                    "{} rows, the own host ID under key 9 at controller {cntlid}: {found:?}",
                    rows.len()
                ));
            }
        }
    }
    // Whole rows that pass alone, then a partial row of each length at a field's edge.
    let whole = [row(1, own.key, OWN), row(2, key(5), FOREIGN)];
    for rows in 0..=2 {
        for partial in [1, 2, 8, 16, 32, 63] {
            let mut entries = whole[..rows].as_flattened().to_vec();
            entries.extend_from_slice(&row(4, key(6), FOREIGN)[..partial]);
            let found = check_own_record(&entries, own);
            if found != Err(ReportError::Truncated) {
                wrong.push(format!(
                    "{rows} whole rows and {partial} bytes of another: {found:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The counterpart: the same rows without the fault. One own row under the own key passes at every controller
/// ID, alone and among foreign rows, and a Report with no own host ID passes, a foreign row under the own
/// key included.
#[test]
fn one_own_row_under_the_own_key_passes_at_every_controller_id_and_no_own_row_passes() {
    let own = own();
    let mut wrong = Vec::new();
    for cntlid in 0..=u16::MAX {
        let alone = [row(cntlid, own.key, OWN)];
        let among = [
            row(cntlid, key(5), FOREIGN),
            row(cntlid, own.key, OWN),
            row(3, key(6), FOREIGN),
        ];
        for rows in [&alone[..], &among[..]] {
            let found = check_own_record(rows.as_flattened(), own);
            if found != Ok(()) && wrong.len() < 8 {
                wrong.push(format!(
                    "{} rows, the own row at controller {cntlid}: {found:?}",
                    rows.len()
                ));
            }
        }
    }
    for rows in [
        vec![],
        vec![row(1, key(5), FOREIGN)],
        vec![row(1, own.key, FOREIGN), row(1, own.key, FOREIGN)],
        vec![row(1, key(5), FOREIGN), row(2, key(6), [0xc3; 16])],
    ] {
        let found = check_own_record(rows.as_flattened(), own);
        if found != Ok(()) {
            wrong.push(format!(
                "{} rows, none with the own host ID: {found:?}",
                rows.len()
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
