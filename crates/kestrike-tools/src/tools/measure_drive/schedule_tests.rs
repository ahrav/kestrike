//! P1 OPEN-LOOP: steady request `i` is intended at the phase's begin plus
//! `floor(i * 1,000,000 / rate)`, a request admitted late keeps that time, and a late completion
//! delays no later send. Each of the two controls runs the driver compiled beside a planted steady
//! phase and shows the check of its property fire.

use super::support_tests::{Case, Change, File, RATE, Rig, content, drive};
use super::{TURN_US, planted_loop_tests};

/// The turns the stand-in holds the first steady request's decision back: longer than the time
/// from that request to the fifth request behind it.
const HELD_TURNS: u64 = 180;

/// Each steady request stands at its tape row: one GET row for each request in the tape's order,
/// intended at the phase's begin plus the offset of its row, and a fill holds the key and the
/// intended time of the GET it stands behind.
fn follows_the_tape(case: &Case, file: &File) {
    let (begin_us, gets) = (file.span("steady").begin_us, file.steady_gets());
    assert_eq!(
        gets.len(),
        case.steady.len(),
        "one GET row for each request"
    );
    for (at, row) in gets.iter().enumerate() {
        assert_eq!(row.key, case.steady[at].key, "{}", row.line);
        let due_us = begin_us + at as u64 * 1_000_000 / RATE;
        assert!(
            row.intended_us == due_us,
            "steady request {at} is not intended at begin_us plus its tape offset: {}",
            row.line
        );
    }
    for pair in file.span("steady").rows.windows(2) {
        if pair[1].op == "fill" {
            let (get, fill) = (&pair[0], &pair[1]);
            assert_eq!((fill.intended_us, fill.key), (get.intended_us, get.key));
        }
    }
}

/// A late completion delays no send: every request whose tape time comes while request `held` is
/// in flight starts ahead of that request's end.
fn sends_ahead_of_the_late_completion(file: &File, held: usize) {
    let (begin_us, gets) = (file.span("steady").begin_us, file.steady_gets());
    let late = gets[held];
    let due_us = |at: &usize| begin_us + *at as u64 * 1_000_000 / RATE;
    let during: Vec<usize> = (held + 1..gets.len())
        .filter(|at| due_us(at) < late.end_us)
        .collect();
    assert!(during.len() >= 2, "the held request spans later sends");
    for at in during {
        assert!(
            gets[at].start_us < late.end_us,
            "steady request {at} is sent behind the late completion it was intended ahead of: {}",
            gets[at].line
        );
    }
}

fn held_first_request(case: &Case) -> Rig {
    Rig::get(case.steady[0].key, 0, Change::Hold(HELD_TURNS))
}

/// The first turn at or behind `at_us`: the stand-in's clock moves by the turn from the phase's
/// begin, which stands on a turn.
fn first_turn_us(begin_us: u64, at_us: u64) -> u64 {
    assert_eq!(begin_us % TURN_US, 0);
    begin_us + (at_us - begin_us).next_multiple_of(TURN_US)
}

#[test]
fn a_request_offered_while_the_client_is_busy_keeps_its_intended_time_and_shows_its_wait() {
    let case = Case::new();
    let (clean, _) = case.run(&mut Rig::default(), drive);
    let begin_us = clean.span("steady").begin_us;
    // The client is busy from ahead of the fourth request's time until behind the seventh's.
    let busy_us = begin_us + 90_000..begin_us + 215_000;
    let mut rig = Rig::default();
    rig.busy_us = busy_us.clone();
    let (file, ended) = case.run(&mut rig, drive);
    assert!(ended.is_ok(), "{ended:?}");
    follows_the_tape(&case, &file);
    let mut held_back = Vec::new();
    for row in file.steady_gets() {
        // A request is first offered in the first turn at or behind its intended time, and one
        // offered in the busy span is admitted in the turn the span ends.
        let attempted_us = first_turn_us(begin_us, row.intended_us);
        let start_us = match busy_us.contains(&attempted_us) {
            true => busy_us.end,
            false => attempted_us,
        };
        held_back.extend((start_us > attempted_us).then_some(row.key));
        let stamps = (row.attempted_us, row.start_us);
        assert_eq!(stamps, (attempted_us, start_us), "{}", row.line);
    }
    // Four requests wait, more than the closed loops' slots, and the turn that ends the busy
    // span offers them in the tape's order.
    assert_eq!(held_back.len(), 4, "{held_back:?}");
    let admitted = rig.gets.iter().filter(|(at_us, _)| *at_us == busy_us.end);
    assert_eq!(
        admitted.map(|(_, key)| *key).collect::<Vec<u64>>(),
        held_back
    );
}

#[test]
fn a_fill_offered_while_the_client_is_busy_holds_its_first_offer_its_admission_and_its_bytes() {
    let case = Case::new();
    let (clean, _) = case.run(&mut Rig::default(), drive);
    let clean = &clean.span("steady").rows;
    let at = clean.iter().position(|row| row.outcome == "miss").unwrap();
    // No fill stands ahead of the first miss, so the row ahead of it is the request ahead of it.
    let (hit, miss) = (&clean[at - 1], &clean[at]);
    assert_eq!(hit.outcome, "hit");
    // The client is busy for three turns from the turn that decides the first miss, and hands the
    // hit ahead of the miss over one turn into that span, between two offers of the fill.
    let late = (miss.end_us + TURN_US - hit.end_us) / TURN_US;
    let place = case.steady_gets(hit.key, at - 1);
    let mut rig = Rig::get(hit.key, place, Change::Hold(late));
    rig.busy_us = miss.end_us..miss.end_us + 3 * TURN_US;
    let (file, ended) = case.run(&mut rig, drive);
    assert!(ended.is_ok(), "{ended:?}");
    let rows = &file.span("steady").rows;
    assert_eq!(
        rows[at - 1].end_us,
        miss.end_us + TURN_US,
        "{}",
        rows[at - 1].line
    );
    assert_eq!(rows[at].line, miss.line);
    let fill = &rows[at + 1];
    assert_eq!((fill.op.as_str(), fill.outcome.as_str()), ("fill", "acked"));
    let stamps = (fill.intended_us, fill.attempted_us, fill.start_us);
    let admitted_us = miss.end_us + 3 * TURN_US;
    assert_eq!(stamps, (miss.intended_us, miss.end_us, admitted_us));
    assert_eq!(fill.end_us, admitted_us + TURN_US);
    // The fill offered again behind the hit of another key still holds its own key's content.
    let of_miss = |put: &&(u64, Vec<u8>, Vec<u8>)| put.0 == miss.key;
    let (_, metadata, body) = rig.puts.iter().find(of_miss).expect("the fill is put");
    let put = [&metadata[..], &body[..]].concat();
    assert_eq!(put, content(miss.key, put.len()));
}

#[test]
fn the_steady_phase_closes_behind_a_request_that_waits_as_the_last_one_comes_due() {
    let case = Case::new();
    let (clean, _) = case.run(&mut Rig::default(), drive);
    let offered_us = clean.steady_gets().last().unwrap().attempted_us;
    // The client is busy for three turns from the last request's first offer, with no request in
    // flight.
    let mut rig = Rig::default();
    rig.busy_us = offered_us..offered_us + 3 * TURN_US;
    let (file, ended) = case.run(&mut rig, drive);
    assert!(ended.is_ok(), "{ended:?}");
    follows_the_tape(&case, &file);
    let last = *file.steady_gets().last().unwrap();
    let stamps = (last.attempted_us, last.start_us);
    assert_eq!(
        stamps,
        (offered_us, offered_us + 3 * TURN_US),
        "{}",
        last.line
    );
}

#[test]
fn a_request_held_for_many_turns_delays_no_later_send_and_moves_no_intended_time() {
    let case = Case::new();
    let (file, ended) = case.run(&mut held_first_request(&case), drive);
    assert!(ended.is_ok(), "{ended:?}");
    let late = file.steady_gets()[0];
    assert_eq!(late.end_us - late.start_us, (HELD_TURNS + 1) * TURN_US);
    follows_the_tape(&case, &file);
    sends_ahead_of_the_late_completion(&file, 0);
}

/// Plants the intended send set to the admitting turn's time: the closed loop in the steady
/// phase's place writes each request with its admission as its intended time.
#[test]
#[should_panic(expected = "is not intended at begin_us plus its tape offset")]
fn control_an_intended_send_set_to_the_admitting_turn_s_time_fails_the_tape_check() {
    let case = Case::new();
    let (planted, _) = case.run(&mut Rig::default(), planted_loop_tests::drive);
    follows_the_tape(&case, &planted);
}

/// Plants the send loop that waits for no request in flight: the closed loop with one slot in the
/// steady phase's place starts the second request when the held first one has ended.
#[test]
#[should_panic(expected = "is sent behind the late completion it was intended ahead of")]
fn control_a_send_loop_that_waits_for_no_request_in_flight_fails_the_send_check() {
    let case = Case::new();
    let (planted, _) = case.run(&mut held_first_request(&case), planted_loop_tests::drive);
    sends_ahead_of_the_late_completion(&planted, 0);
}
