//! The refusal a new fill or builder takes, in every readiness state under every authority. It is judged from
//! one load of the readiness word, and the first matching rule of six decides: 1. `None` at `Live` under
//! `SERVING`. 2. `Closed` while readiness reads `Withheld` or `Closed`, under any authority. 3. `Withdrawn`
//! under `WITHDRAWN`. 4. `Bootstrapping` under `RECOVERING`, or while an attached volume's gate runs. 5. Under
//! `INACTIVE` (`PreBoundary` and `Closed` authority): `Bootstrapping` while the load or replay is unfinished,
//! else `Closed`. 6. Under `UNPUBLISHED` or `SERVING`: `Bootstrapping` while the load or replay is unfinished,
//! else `None`.
//!
//! The tests take a fresh storage for every pair of a readiness state and an authority, move the storage's own
//! word to the state with `Word::apply` along the machine's table and publish the authority with
//! `Word::set_authority`, once before the events and once after them, and check two things in each cell against
//! a table written here from the six rules: `Word::fill_refusal`, and a fill reservation, `Storage::reserve`,
//! whose admission stays open so that any refusal is the word's. `Loaded` under no published authority and under
//! `Serving` must refuse `Bootstrapping`: the load finished and replay has not reached `Live`.
//!
//! Each cell turns what it saw into plain values and lets its storage go before a test asserts.

use super::budget::WorkBudget;
use super::owner_fixture::storage;
use super::readiness::{Event, State};
use super::reserve::ReserveError;
use crate::failover::serving::State as Serving;

/// What a new fill takes in one cell of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fill {
    Admitted,
    Bootstrapping,
    Closed,
    Withdrawn,
}
use Fill::{Admitted as A, Bootstrapping as B, Closed as C, Withdrawn as W};

/// The authorities of the table's columns, in order: none published, the two `set_authority` writes as
/// `INACTIVE`, then `WITHDRAWN`, `SERVING` and `RECOVERING`.
const AUTHORITIES: [Option<Serving>; 6] = [
    None,
    Some(Serving::PreBoundary),
    Some(Serving::Closed),
    Some(Serving::Withdrawn),
    Some(Serving::Serving),
    Some(Serving::Recovering),
];

/// A matching replay that admits no binding takes `Loaded` to `Live`; one that admits three takes it to `Replaying`.
const TO_LIVE: Event = Event::BeginReplay {
    matches: true,
    rows: 0,
};
const TO_REPLAYING: Event = Event::BeginReplay {
    matches: true,
    rows: 3,
};

/// Every readiness state with the events that reach it from a fresh word, and what a new fill takes under each
/// authority of `AUTHORITIES`, written from the six rules and not read from the word.
const TABLE: [(State, &[Event], [Fill; 6]); 7] = [
    // Rule 6 admits before any attach; once an attach set the authority field its gate runs (rule 4), and
    // `WITHDRAWN` decides first (rule 3).
    (State::Detached, &[], [A, B, B, W, B, B]),
    // Load or replay unfinished: rule 3 under `WITHDRAWN`, else `Bootstrapping` by rule 4, 5 or 6.
    (State::Loading, &[Event::Attach], [B, B, B, W, B, B]),
    (
        State::Loaded,
        &[Event::Attach, Event::LoadComplete],
        [B, B, B, W, B, B],
    ),
    (
        State::Replaying,
        &[Event::Attach, Event::LoadComplete, TO_REPLAYING],
        [B, B, B, W, B, B],
    ),
    // Rule 6 with no authority, rule 5 under `INACTIVE`, rule 3, rule 1, rule 4.
    (
        State::Live,
        &[Event::Attach, Event::LoadComplete, TO_LIVE],
        [A, C, C, W, A, B],
    ),
    // Rule 2 under any authority.
    (
        State::Withheld,
        &[Event::Attach, Event::Withhold],
        [C, C, C, C, C, C],
    ),
    (
        State::Closed,
        &[Event::Attach, Event::Close],
        [C, C, C, C, C, C],
    ),
];

/// What one cell showed, in plain values.
#[derive(Debug)]
struct Cell {
    /// The cell: the state aimed at, the authority published, and whether it was published after the events.
    state: State,
    authority: Option<Serving>,
    authority_last: bool,
    /// What the table says a new fill takes here.
    expected: Fill,
    /// An event the word refused, if any, and the state the word read after the events.
    refused_event: Option<String>,
    reached: State,
    /// What `Word::fill_refusal` and `Storage::reserve` answered, and whether the storage's own admission closed.
    word: Option<ReserveError>,
    reservation: Option<ReserveError>,
    admission_closed: bool,
}

#[unit_fixture]
/// Runs one cell on a fresh storage.
fn cell(
    state: State,
    events: &[Event],
    authority: Option<Serving>,
    authority_last: bool,
    expected: Fill,
) -> Cell {
    let storage = storage(8);
    if let Some(authority) = authority
        && !authority_last
    {
        storage.readiness.set_authority(authority, 1);
    }
    let mut refused_event = None;
    for event in events {
        if let Err(error) = storage.readiness.apply(*event) {
            refused_event = Some(format!("{event:?}: {error:?}"));
            break;
        }
    }
    if let Some(authority) = authority
        && authority_last
    {
        storage.readiness.set_authority(authority, 1);
    }
    let reached = storage.readiness.state();
    let word = storage.readiness.fill_refusal();
    let mut budget = WorkBudget::new(1 << 20);
    let reservation = storage.reserve(Some(0), Some(100), &mut budget).err();
    let admission_closed = storage.is_closed();
    drop(storage);
    Cell {
        state,
        authority,
        authority_last,
        expected,
        refused_event,
        reached,
        word,
        reservation,
        admission_closed,
    }
}

#[unit_fixture]
/// Every cell of the table, with the authority published before the events and after them.
fn cells() -> Vec<Cell> {
    let mut cells = Vec::new();
    for (state, events, row) in TABLE {
        for (authority, expected) in AUTHORITIES.into_iter().zip(row) {
            for authority_last in [false, true] {
                cells.push(cell(state, events, authority, authority_last, expected));
            }
        }
    }
    cells
}

#[unit_fixture]
/// The refusal the table's entry names.
fn refusal(fill: Fill) -> Option<ReserveError> {
    match fill {
        Fill::Admitted => None,
        Fill::Bootstrapping => Some(ReserveError::Bootstrapping),
        Fill::Closed => Some(ReserveError::Closed),
        Fill::Withdrawn => Some(ReserveError::Withdrawn),
    }
}

#[unit_fixture]
/// Fails under the premise's name unless every cell reached its state with the storage's own admission open.
fn premises(cells: &[Cell]) {
    assert_eq!(cells.len(), 7 * 6 * 2, "premise: every cell ran");
    for cell in cells {
        assert_eq!(
            cell.refused_event, None,
            "premise: the word refused an event on the way to {:?} under {:?}",
            cell.state, cell.authority
        );
        assert_eq!(
            cell.reached, cell.state,
            "premise: the word did not reach {:?} under {:?}",
            cell.state, cell.authority
        );
        assert!(
            !cell.admission_closed,
            "premise: the storage's own admission closed at {:?} under {:?}, so a refusal is not the word's alone",
            cell.state, cell.authority
        );
    }
}

/// `Word::fill_refusal` answers every state under every authority as the first matching rule of the six says.
#[test]
fn the_word_s_fill_refusal_follows_the_first_matching_rule_in_every_state() {
    let cells = cells();
    premises(&cells);
    for cell in &cells {
        assert_eq!(
            cell.word,
            refusal(cell.expected),
            "Word::fill_refusal at {:?} under authority {:?} (published {} the events)",
            cell.state,
            cell.authority,
            if cell.authority_last {
                "after"
            } else {
                "before"
            }
        );
    }
}

/// A fill reservation takes, in every state under every authority, the refusal the first matching rule names,
/// and is admitted exactly where the rules admit it.
#[test]
fn a_fill_reservation_takes_the_word_s_refusal_in_every_state() {
    let cells = cells();
    premises(&cells);
    for cell in &cells {
        assert_eq!(
            cell.reservation,
            refusal(cell.expected),
            "Storage::reserve at {:?} under authority {:?} (published {} the events)",
            cell.state,
            cell.authority,
            if cell.authority_last {
                "after"
            } else {
                "before"
            }
        );
    }
}

/// Control: where the load and replay are finished and nothing ended the attempt, the same reservation is
/// admitted: before any attach, at `Live` with no authority published, and at `Live` under `Serving`; and the
/// word reaches `Live` from `Loaded` both directly and through `Replaying`.
#[test]
fn a_fill_is_admitted_before_any_attach_and_at_live() {
    let through_replay: &[Event] = &[
        Event::Attach,
        Event::LoadComplete,
        TO_REPLAYING,
        Event::CompleteReplay,
    ];
    let direct: &[Event] = &[Event::Attach, Event::LoadComplete, TO_LIVE];
    let runs = [
        cell(State::Detached, &[], None, false, A),
        cell(State::Live, direct, None, false, A),
        cell(State::Live, direct, Some(Serving::Serving), false, A),
        cell(State::Live, direct, Some(Serving::Serving), true, A),
        cell(State::Live, through_replay, None, false, A),
        cell(State::Live, through_replay, Some(Serving::Serving), true, A),
    ];
    for run in &runs {
        assert_eq!(
            (run.refused_event.as_deref(), run.reached),
            (None, run.state),
            "premise: the word reached {:?} under {:?}",
            run.state,
            run.authority
        );
        assert_eq!(
            (&run.word, &run.reservation),
            (&None, &None),
            "a fill at {:?} under {:?} is admitted",
            run.state,
            run.authority
        );
    }
}
