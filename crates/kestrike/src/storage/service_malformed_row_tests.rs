//! A service pass that meets a malformed row at the record it would free ends `Corrupt` with the record
//! occupied and the shard gate poisoned. The report is what the pass decided before reaching the row: those
//! releases stand, the malformed record counts as examined with every record loaded in its run, and the
//! cursor did not move.
//!
//! Each test grants and upload-grants a fill on a shard of four fill records and ends its owner with
//! a recorded failure, so the record is departed with no follower joined and its place is still claimed.
//! It then plants in the record's row a failure word whose cause no writer forms and runs
//! `Storage::service_fills`. Two passes are scripted:
//!
//! - a pass funded for every record over that one record: the pass loads the first run of four, so the
//!   report examines four and releases none;
//! - a pass one gate try and four steps deep over two departed records, the malformed one second: the
//!   first record's release stands, the pass stops at the malformed record, and the cursor stays at
//!   record 0.
//!
//! Each has a control that runs the same steps and leaves the terminal the fill's writer stored. The
//! funded control releases the record and leaves the gate open. The short control releases both records
//! and rests the cursor on record 2, which shows that the short pass moves the cursor when no row is
//! malformed.
//!
//! The second cause of the same refusal, a place the tables do not hold as pending for the row's
//! allocation, is not scripted here.
//!
//! Each test gathers what it saw into plain values, drops the storage and asserts last, so a failed
//! check ends in the test's own result line.

use std::sync::atomic::Ordering;

use super::attempt_tests::{departed, gate};
use super::budget::WorkBudget;
use super::fill::{self, Record};
use super::place_claim::Claimed;
use super::publication_tests::{ready_with, reserved};
use super::publish_tests::{TRIES, key};
use super::row;
use super::{FILL_SERVICE_PER_RECORD, FillFailure, FillServiceError, FillServiceReport};
use crate::index::ShardIndex;

const SHARD: ShardIndex = ShardIndex(0);
/// Fill records of the shard's table: one funded run.
const RECORDS: usize = 4;
/// An allowance that pays the gate try and every record's bundle.
const FUNDED: usize = 1024;
/// The gate try and four steps: fewer than every record's bundle, so the pass takes one record at a
/// time and its bound falls with each release.
const SHORT: usize = 1 + 2 * FILL_SERVICE_PER_RECORD;

/// What one scripted pass left behind, read after the pass and before the storage is dropped.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// What `service_fills` returned.
    served: Result<FillServiceReport, FillServiceError>,
    /// The error of a second `service_fills` call, made after every other field was read.
    next: Option<FillServiceError>,
    poisoned: bool,
    /// Each state word decoded against the table's next serial; `None` for a word that does not decode.
    records: Vec<Option<Record>>,
    /// Whether each record's place word still names a claim.
    claimed: Vec<bool>,
    /// Whether the pass left every place word of a record it did not release as it found it.
    places_kept: bool,
    cursor: usize,
}

#[unit_fixture]
/// A failure word whose cause byte no writer stores.
fn unformed() -> u64 {
    row::failed(FillFailure::Closed) & !(0xFF << 8) | 0xEE << 8
}

#[unit_fixture]
/// Departs one fill, after another departed fill when `prior`, plants `planted` as its row's terminal
/// when one is given, and runs one service pass under `allowance`.
fn pass_over(prior: bool, planted: Option<u64>, allowance: usize) -> Seen {
    let storage = ready_with(RECORDS, 16, 8);
    if prior {
        reserved(&storage, &key(9), &[9; 20])
            .unwrap()
            .fail(FillFailure::TimedOut);
    }
    let at = usize::from(prior);
    reserved(&storage, &key(1), &[1; 20])
        .unwrap()
        .fail(FillFailure::Closed);
    let table = storage.fill_table(SHARD).unwrap();
    // SAFETY: the storage is live and only atomics are read and written; no gate holder runs.
    let view = unsafe { storage.fill_view(table) };
    if let Some(word) = planted {
        view.rows[at].plant_terminal(word);
    }
    let places = || -> Vec<u64> {
        // SAFETY: the storage is live and this single-threaded test is the only path into the place
        // words while the borrow lasts.
        unsafe { storage.fill_hold(table) }.places.to_vec()
    };
    let before = places();
    let served = storage.service_fills(SHARD, TRIES, &mut WorkBudget::new(allowance));
    let after = places();
    let next_serial = view.control.next_serial.load();
    let records: Vec<Option<Record>> = view
        .states
        .iter()
        .map(|state| fill::decode(state.load(Ordering::Acquire), next_serial).ok())
        .collect();
    let places_kept = (0..RECORDS)
        .filter(|&record| records[record] != Some(Record::Free))
        .all(|record| after[record] == before[record]);
    let cursor = view.control.cursor.load(Ordering::Relaxed);
    let poisoned = gate(&storage).is_poisoned();
    let next = storage
        .service_fills(SHARD, TRIES, &mut WorkBudget::new(FUNDED))
        .err();
    Seen {
        served,
        next,
        poisoned,
        records,
        claimed: after
            .iter()
            .map(|&place| Claimed::of(place).is_some())
            .collect(),
        places_kept,
        cursor,
    }
}

fn report(examined: usize, released: usize, budget_exhausted: bool) -> FillServiceReport {
    FillServiceReport {
        first: 0,
        examined,
        released,
        retained: 0,
        budget_exhausted,
    }
}

const FREE: Option<Record> = Some(Record::Free);

#[test]
fn a_malformed_row_ends_the_pass_corrupt_with_the_record_occupied_and_the_gate_poisoned() {
    let seen = pass_over(false, Some(unformed()), FUNDED);
    assert_eq!(
        seen,
        Seen {
            // The funded pass loaded the whole first run before it met the row.
            served: Err(FillServiceError::Corrupt(report(RECORDS, 0, false))),
            next: Some(FillServiceError::Poisoned),
            poisoned: true,
            records: vec![Some(departed(1, false)), FREE, FREE, FREE],
            claimed: vec![true, false, false, false],
            places_kept: true,
            cursor: 0,
        }
    );
}

#[test]
fn the_same_departed_record_with_its_writers_terminal_is_released() {
    let seen = pass_over(false, None, FUNDED);
    assert_eq!(
        seen,
        Seen {
            served: Ok(report(RECORDS, 1, false)),
            next: None,
            poisoned: false,
            records: vec![FREE; RECORDS],
            claimed: vec![false; RECORDS],
            places_kept: true,
            cursor: 0,
        }
    );
}

#[test]
fn the_release_before_a_malformed_row_stands_and_the_cursor_does_not_move() {
    let seen = pass_over(true, Some(unformed()), SHORT);
    assert_eq!(
        seen,
        Seen {
            served: Err(FillServiceError::Corrupt(report(2, 1, false))),
            next: Some(FillServiceError::Poisoned),
            poisoned: true,
            records: vec![FREE, Some(departed(2, false)), FREE, FREE],
            claimed: vec![false, true, false, false],
            places_kept: true,
            cursor: 0,
        }
    );
}

#[test]
fn the_same_short_pass_over_well_formed_rows_releases_both_and_moves_the_cursor() {
    let seen = pass_over(true, None, SHORT);
    assert_eq!(
        seen,
        Seen {
            served: Ok(report(2, 2, true)),
            next: None,
            poisoned: false,
            records: vec![FREE; RECORDS],
            claimed: vec![false; RECORDS],
            places_kept: true,
            cursor: 2,
        }
    );
}
