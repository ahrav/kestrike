//! Steady request `i` is intended at the phase's begin plus
//! `floor(i * 1,000,000 / rate)`, a request admitted late keeps that time, and a late completion
//! delays no later send. Each of the two controls runs the driver compiled beside a planted steady
//! phase and shows the check of its property fire.

use std::ops::Range;

use super::support_tests::{
    CONCURRENCY, Call, Case, Change, File, POPULATION, Rig, at_rate, due_us,
};
use super::{TURN_US, planted_loop_tests};

/// The turns the client holds a steady request's decision back in the held case: longer than the
/// time from the first request to the fifth request behind it.
const HELD_TURNS: u64 = 180;

/// A hold of the first request that ends in the turn the sixth request's tape time falls in.
const HELD_TO_A_TAPE_TIME: u64 = 166;

/// The turns the client holds each of nine steady requests back: longer than the time from the
/// first request to the ninth request behind it, so the tenth comes due with nine in flight.
const NINE_HELD_TURNS: u64 = 320;

/// The turns the client holds each decision back from the planted loop: with the turn that
/// decides it, longer than the time between two steady requests.
const LATE_TURNS: u64 = 39;

/// The first turn at or behind `at_us`: the stand-in's clock moves by the turn from the phase's
/// begin, which stands on a turn.
fn first_turn_us(begin_us: u64, at_us: u64) -> u64 {
    assert_eq!(begin_us % TURN_US, 0);
    begin_us + (at_us - begin_us).next_multiple_of(TURN_US)
}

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
        assert!(
            row.intended_us == case.due_us(begin_us, at),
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

/// A late completion delays no send: every request whose first turn comes while request `held` is
/// in flight is admitted ahead of that request's end. Every request of the phase, the one whose
/// first turn is the turn of that end among them, is first offered and admitted in the first turn
/// at or behind its tape time, which the rate of `case`, the case of the run, gives, by the row's
/// stamps and by the rig's own record of its GET calls: the rig admitted the phase's GETs in the
/// tape's order, each at the clock of that turn, so a driver whose rows state a send that the
/// client saw later fails.
fn sends_ahead_of_the_late_completion(case: &Case, rig: &Rig, file: &File, held: usize) {
    let (steady, gets) = (file.span("steady"), file.steady_gets());
    let begin_us = steady.begin_us;
    let late = gets[held];
    let turn_us = |at: usize| first_turn_us(begin_us, case.due_us(begin_us, at));
    let during: Vec<usize> = (held + 1..gets.len())
        .filter(|at| turn_us(*at) < late.end_us)
        .collect();
    assert!(
        during.len() > CONCURRENCY,
        "the held request spans more later sends than a closed loop holds: {during:?}"
    );
    for at in during {
        assert!(
            gets[at].start_us < late.end_us,
            "steady request {at} is sent behind the late completion it was intended ahead of: {}",
            gets[at].line
        );
    }
    for (at, row) in gets.iter().enumerate() {
        let stamps = (row.attempted_us, row.start_us);
        assert_eq!(
            stamps,
            (turn_us(at), turn_us(at)),
            "steady request {at} is sent in the turn its tape time falls in: {}",
            row.line
        );
    }
    let phase_us = begin_us..steady.end_us.expect("the phase closed");
    let admitted = rig
        .gets()
        .iter()
        .filter(|(at_us, _)| phase_us.contains(at_us));
    let admitted: Vec<(u64, u64)> = admitted.copied().collect();
    let asked = case.steady.iter().enumerate();
    let asked: Vec<(u64, u64)> = asked.map(|(at, asked)| (turn_us(at), asked.key)).collect();
    assert_eq!(admitted, asked, "the client's record of the phase's GETs");
}

/// A rig that holds the decision of each of the steady requests `held` back for `turns` turns.
fn holds_requests(case: &Case, held: Range<usize>, turns: u64) -> Rig {
    held.fold(Rig::default(), |rig, at| {
        let (key, place) = (case.steady[at].key, case.steady_place(at));
        rig.and_get(key, place, Change::Hold(turns))
    })
}

#[test]
fn a_request_offered_while_the_client_is_busy_keeps_its_intended_time_and_shows_its_wait() {
    let case = Case::new();
    let begin_us = case.closes(&mut Rig::default()).span("steady").begin_us;
    // The client is busy from ahead of the fourth request's time until behind the seventh's.
    let busy_us = begin_us + 90_000..begin_us + 215_000;
    let mut rig = Rig::default();
    rig.busy_us = busy_us.clone();
    let file = case.closes(&mut rig);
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
        held_back.extend((start_us > attempted_us).then_some((attempted_us, row.key)));
        // The stand-in decides a GET in the turn behind its admission, however long it waited.
        let stamps = (row.attempted_us, row.start_us, row.end_us);
        let waited = (attempted_us, start_us, start_us + TURN_US);
        assert_eq!(stamps, waited, "{}", row.line);
    }
    // Four requests wait, more than the closed loops' slots. Each turn of the busy span offers
    // every request that waits, in the tape's order and also behind a call answered `busy`, and
    // the turn that ends the span admits them in that order.
    assert_eq!(held_back.len(), 4, "{held_back:?}");
    let mut offered = Vec::new();
    for turn_us in (busy_us.start..busy_us.end).step_by(TURN_US as usize) {
        let waits = held_back
            .iter()
            .filter(|(since_us, _)| *since_us <= turn_us);
        offered.extend(waits.map(|(_, key)| (turn_us, Call::Get, *key)));
    }
    assert_eq!(rig.busy(), offered);
    let admitted = rig.gets().iter().filter(|(at_us, _)| *at_us == busy_us.end);
    let admitted: Vec<u64> = admitted.map(|(_, key)| *key).collect();
    let waited: Vec<u64> = held_back.iter().map(|(_, key)| *key).collect();
    assert_eq!(admitted, waited);
}

#[test]
fn a_fill_offered_while_the_client_is_busy_holds_its_first_offer_its_admission_and_its_bytes() {
    let case = Case::new();
    let clean = case.closes(&mut Rig::default());
    let clean = &clean.span("steady").rows;
    let at = clean.iter().position(|row| row.outcome == "miss").unwrap();
    // No fill stands ahead of the first miss, so the row ahead of it is the request ahead of it.
    let (hit, miss) = (&clean[at - 1], &clean[at]);
    assert_eq!(hit.outcome, "hit");
    // The client is busy for three turns from the turn that decides the first miss, hands the hit
    // ahead of the miss over one turn into that span, between two offers of the fill, and holds
    // the fill's decision back for two turns.
    let late = (miss.end_us + TURN_US - hit.end_us) / TURN_US;
    let held_hit = Rig::get(hit.key, case.steady_place(at - 1), Change::Hold(late));
    let mut rig = held_hit.and_put(miss.key, 0, Change::Hold(2));
    rig.busy_us = miss.end_us..miss.end_us + 3 * TURN_US;
    let file = case.closes(&mut rig);
    assert_eq!(rig.changed, 2, "both held decisions reached the driver");
    let rows = &file.span("steady").rows;
    assert_eq!(
        rows[at - 1].end_us,
        miss.end_us + TURN_US,
        "{}",
        rows[at - 1].line
    );
    // The miss stands as in the clean run but for its count in flight, its row's twelfth member:
    // the hit held ahead of it is still in flight where the client admits it.
    let mut expected: Vec<&str> = miss.line.split(',').collect();
    assert_eq!(expected[11], "1", "{}", miss.line);
    expected[11] = "2";
    assert_eq!(rows[at].line, expected.join(","));
    let fill = &rows[at + 1];
    assert_eq!((fill.op.as_str(), fill.outcome.as_str()), ("fill", "acked"));
    let stamps = (fill.intended_us, fill.attempted_us, fill.start_us);
    let admitted_us = miss.end_us + 3 * TURN_US;
    assert_eq!(stamps, (miss.intended_us, miss.end_us, admitted_us));
    // The fill ends in the turn that hands its decision over, two turns behind the turn that
    // decides it.
    assert_eq!(fill.end_us, admitted_us + 3 * TURN_US, "{}", fill.line);
    // Each turn of the busy span offers the fill again.
    let offers = rig.busy().iter().filter(|(_, call, _)| *call == Call::Put);
    let offers: Vec<(u64, Call, u64)> = offers.copied().collect();
    let turns = (0..3).map(|turn| (miss.end_us + turn * TURN_US, Call::Put, miss.key));
    assert_eq!(offers, turns.collect::<Vec<_>>());
    // The fill offered again behind the hit of another key still holds its own key's content,
    // cut into the metadata and the body of its tape row's sizes.
    let asked = case.steady.iter().find(|asked| asked.key == miss.key);
    let asked = asked.expect("the tape reads the key");
    let of_miss = |put: &&(u64, Vec<u8>, Vec<u8>)| put.0 == miss.key;
    assert_eq!(rig.puts.iter().find(of_miss), Some(&asked.put()));
}

/// A fill in flight delays no GET. The client holds the decision of the first fill back for 50
/// turns, past the tape time of the request behind the fill's miss, and that request's GET is
/// first offered and admitted in the first turn at or behind its tape time, with the fill in
/// flight. A driver that admits no GET while a fill is in flight sends it where the fill ends.
#[test]
fn a_fill_held_past_the_next_request_s_tape_time_delays_no_get() {
    let case = Case::new();
    let begin_us = case.closes(&mut Rig::default()).span("steady").begin_us;
    let missed = case.steady.iter().position(|asked| asked.key >= POPULATION);
    let missed = missed.expect("a steady request misses");
    // The first PUT of a new key is its fill.
    let mut rig = Rig::put(case.steady[missed].key, 0, Change::Hold(50));
    let file = case.closes(&mut rig);
    assert_eq!(rig.changed, 1, "the hold reached the driver");
    follows_the_tape(&case, &file);
    let mut fills = file.span("steady").rows.iter();
    let fill = fills.find(|row| row.op == "fill");
    let fill = fill.expect("the steady phase holds a fill");
    // The next request comes due while the fill is in flight.
    let next = file.steady_gets()[missed + 1];
    let turn_us = first_turn_us(begin_us, due_us(begin_us, missed + 1));
    let flight_us = fill.start_us + 1..fill.end_us - TURN_US;
    assert!(flight_us.contains(&turn_us), "{}", next.line);
    let stamps = (next.attempted_us, next.start_us, next.end_us);
    assert_eq!(
        stamps,
        (turn_us, turn_us, turn_us + TURN_US),
        "{}",
        next.line
    );
}

#[test]
fn the_steady_phase_closes_behind_a_request_that_waits_as_the_last_one_comes_due() {
    let case = Case::new();
    let clean = case.closes(&mut Rig::default());
    let offered_us = clean.steady_gets().last().unwrap().attempted_us;
    // The client is busy for three turns from the last request's first offer, with no request in
    // flight.
    let mut rig = Rig::default();
    rig.busy_us = offered_us..offered_us + 3 * TURN_US;
    let file = case.closes(&mut rig);
    follows_the_tape(&case, &file);
    let last = *file.steady_gets().last().unwrap();
    let admitted_us = offered_us + 3 * TURN_US;
    let stamps = (last.attempted_us, last.start_us, last.end_us);
    let waited = (offered_us, admitted_us, admitted_us + TURN_US);
    assert_eq!(stamps, waited, "{}", last.line);
    // Each turn of the busy span offers the request again, and nothing beside it.
    let turns = (0..3).map(|turn| (offered_us + turn * TURN_US, Call::Get, last.key));
    assert_eq!(rig.busy(), turns.collect::<Vec<_>>());
}

#[test]
fn each_request_that_comes_due_in_one_long_turn_is_offered_at_its_end_and_each_miss_is_filled() {
    let case = Case::new();
    let begin_us = case.closes(&mut Rig::default()).span("steady").begin_us;
    // Two requests in a row miss, and a third stands behind them.
    let missed = case.steady.windows(2);
    let mut missed = missed.map(|pair| pair.iter().all(|asked| asked.key >= POPULATION));
    let first = missed.position(|both| both).expect("two misses in a row");
    let keys = case.steady[first..first + 3].iter().map(|asked| asked.key);
    // One client turn lasts from the first miss's tape time to the tape time of the third request,
    // so the three come due inside it.
    let ends_us = first_turn_us(begin_us, due_us(begin_us, first + 2));
    let long_us = due_us(begin_us, first)..ends_us;
    let mut rig = Rig::default();
    rig.long_us = long_us.clone();
    let file = case.closes(&mut rig);
    follows_the_tape(&case, &file);
    for row in file.steady_gets() {
        // The turn that ends the long one is the first that offers a request whose first turn
        // falls inside it.
        let turn_us = first_turn_us(begin_us, row.intended_us);
        let offered_us = match long_us.contains(&turn_us) {
            true => long_us.end,
            false => turn_us,
        };
        let stamps = (row.attempted_us, row.start_us);
        assert_eq!(stamps, (offered_us, offered_us), "{}", row.line);
    }
    // The long turn's end admits the three in the tape's order.
    let admitted = rig.gets().iter().filter(|(at_us, _)| *at_us == long_us.end);
    let admitted: Vec<u64> = admitted.map(|(_, key)| *key).collect();
    assert_eq!(admitted, keys.clone().collect::<Vec<u64>>());
    // The next turn decides both misses, and the pass behind it offers and admits both fills.
    let (rows, decided_us) = (&file.span("steady").rows, long_us.end + TURN_US);
    for key in keys.take(2) {
        let at = rows.iter().position(|row| row.key == key).unwrap();
        let (get, fill) = (&rows[at], &rows[at + 1]);
        let ended = (get.outcome.as_str(), get.end_us);
        assert_eq!(ended, ("miss", decided_us), "{}", get.line);
        let filled = (fill.op.as_str(), fill.outcome.as_str(), fill.key);
        assert_eq!(filled, ("fill", "acked", key), "{}", fill.line);
        let stamps = (fill.intended_us, fill.attempted_us, fill.start_us);
        let offered = (get.intended_us, decided_us, decided_us);
        assert_eq!(stamps, offered, "{}", fill.line);
    }
    // On a clock that each offer moves by a microsecond, each GET of that pass holds the clock
    // at its own offer. The rig admits every call of this run, so the sample clock ahead of the
    // call that a row's `order` counts is the stand-in's clock and a microsecond for each call
    // admitted ahead of it: the three stand a microsecond apart, and none holds the reading
    // the pass began with.
    let mut costly = Rig::default();
    (costly.long_us, costly.offer_us) = (long_us.clone(), 1);
    let file = case.closes(&mut costly);
    for row in &file.steady_gets()[first..first + 3] {
        let offered_us = long_us.end + row.order;
        let stamps = (row.attempted_us, row.start_us);
        assert_eq!(stamps, (offered_us, offered_us), "{}", row.line);
    }
}

#[test]
fn a_request_held_for_many_turns_delays_no_later_send_and_moves_no_intended_time() {
    let case = Case::new();
    // The client holds one request more than a closed loop's slots, each for the same turns,
    // and then nine requests: the request behind the held ones comes due and is admitted with
    // each of them in flight, by the rig's own count at that admission, so a steady loop that
    // stops offering at eight in flight sends the ninth behind the first one's late end.
    for (held, turns) in [
        (CONCURRENCY + 1, HELD_TURNS),
        (CONCURRENCY + 1, HELD_TO_A_TAPE_TIME),
        (9, NINE_HELD_TURNS),
    ] {
        let mut rig = holds_requests(&case, 0..held, turns);
        let file = case.closes(&mut rig);
        assert_eq!(rig.changed, held, "each hold reached the driver");
        let late = file.steady_gets()[0];
        assert_eq!(late.end_us - late.start_us, (turns + 1) * TURN_US);
        let next = file.steady_gets()[held];
        let admitted = rig.admissions[next.order as usize];
        assert_eq!(admitted, (Call::Get, next.key, held + 1), "{}", next.line);
        follows_the_tape(&case, &file);
        sends_ahead_of_the_late_completion(&case, &rig, &file, 0);
    }
}

/// The tape check and the check of a late completion read the rate of the case they run. A
/// run at 40 requests a second, where the cases' workload sends 30, is intended 25,000
/// microseconds apart: it passes the tape check, and the late completion of its first request
/// delays no later send. A check that read the fixture's 30 beside this case refuses the run
/// at its second request.
#[test]
fn a_case_of_another_rate_is_held_to_its_own_tape_times() {
    let case = Case::of(&at_rate(40));
    assert_eq!(case.due_us(7, 3), 75_007, "three requests of 25,000");
    let mut rig = holds_requests(&case, 0..CONCURRENCY + 1, HELD_TURNS);
    let file = case.closes(&mut rig);
    assert_eq!(rig.changed, CONCURRENCY + 1, "each hold reached the driver");
    follows_the_tape(&case, &file);
    sends_ahead_of_the_late_completion(&case, &rig, &file, 0);
}

/// Plants the intended send set to the admitting turn's time: the closed loop in the steady
/// phase's place writes each request with its admission as its intended time. The client holds
/// each decision back, so the loop admits every request behind the first later than its tape
/// time.
#[test]
#[should_panic(expected = "is not intended at begin_us plus its tape offset")]
fn control_an_intended_send_set_to_the_admitting_turn_s_time_fails_the_tape_check() {
    let case = Case::new();
    let mut rig = holds_requests(&case, 0..case.steady.len(), LATE_TURNS);
    let (planted, _) = case.run(&mut rig, planted_loop_tests::drive);
    assert_eq!(
        rig.changed,
        case.steady.len(),
        "each hold reached the driver"
    );
    let (begin_us, gets) = (planted.span("steady").begin_us, planted.steady_gets());
    for (at, row) in gets.iter().enumerate().skip(1) {
        let late = row.start_us > due_us(begin_us, at);
        assert!(late, "request {at} is admitted behind its tape time");
    }
    follows_the_tape(&case, &planted);
}

/// Plants the send loop that sends only while nothing is in flight: the closed loop with one slot
/// in the steady phase's place starts the second request when the held first one has ended.
#[test]
#[should_panic(expected = "is sent behind the late completion it was intended ahead of")]
fn control_a_send_loop_that_sends_only_while_nothing_is_in_flight_fails_the_send_check() {
    let case = Case::new();
    let mut rig = holds_requests(&case, 0..CONCURRENCY + 1, HELD_TURNS);
    let (planted, _) = case.run(&mut rig, planted_loop_tests::drive);
    assert_eq!(rig.changed, CONCURRENCY + 1, "each hold reached the driver");
    sends_ahead_of_the_late_completion(&case, &rig, &planted, 0);
}
