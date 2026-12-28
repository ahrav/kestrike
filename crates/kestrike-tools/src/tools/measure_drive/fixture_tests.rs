//! The fixtures of the driver's cases refuse what would let a case hang or pass for the wrong
//! reason. Each case here calls a fixture the way a driver or a case calls it.

use std::io::Write;

use super::support_tests::{CALLS, Call, Case, Change, File, Rig};
use super::{Admission, Bound, Client, Phase, TURN_US};

/// A driver that waits on the clock makes no offer and takes no turn. The rig's bound holds a
/// driver's reads of its clock as well, so the case of such a driver ends where its reads alone
/// pass the bound.
#[test]
#[should_panic(expected = "offers, turns and clock reads")]
fn control_a_clock_read_past_the_rig_s_bound_with_no_offer_and_no_turn_fails_the_case() {
    let rig = Rig::default();
    for _ in 0..=CALLS {
        rig.now_us();
    }
}

/// One turn of the rig, and the count of decisions it handed over.
fn turn(rig: &mut Rig) -> usize {
    let mut decided = Vec::new();
    rig.poll(&mut decided);
    decided.len()
}

/// A token names one request in flight, also while the rig holds that request's decision back:
/// the stand-in has decided the request, and the driver has not been handed the decision. A
/// driver that gives the token to a second call there is refused.
#[test]
#[should_panic(expected = "two requests in flight share token 0")]
fn control_a_token_whose_decision_the_rig_holds_back_is_refused_at_a_second_admission() {
    let mut rig = Rig::get(1, 0, Change::Hold(2));
    assert_eq!(Client::get(&mut rig, 0, 1), Admission::Admitted);
    assert_eq!(turn(&mut rig), 0, "the rig holds the decision back");
    let _ = Client::get(&mut rig, 0, 2);
}

/// A hold lasts its count of the rig's turns, whatever time a turn takes. The first turn decides
/// the GET, the second is long and takes the stand-in's clock nine turns on, and the third
/// hands the decision over: a hold kept as a reading of the clock would end inside the long turn.
#[test]
fn a_decision_the_rig_holds_back_is_handed_over_its_count_of_turns_later_though_a_turn_is_long() {
    let mut rig = Rig::get(1, 0, Change::Hold(2));
    rig.long_us = 2 * TURN_US..10 * TURN_US;
    assert_eq!(Client::get(&mut rig, 0, 1), Admission::Admitted);
    let handed = [(); 3].map(|()| turn(&mut rig));
    assert_eq!(handed, [0, 0, 1]);
}

/// The rig's records stand on the stand-in's clock. A writer that takes time moves the sample
/// clock past it, so the count of requests in flight in a span of the file's stamps is refused.
#[test]
#[should_panic(expected = "the rig's records stand on the stand-in's clock")]
fn control_the_rig_s_turns_are_not_read_in_a_span_of_a_file_whose_writer_moved_the_clock() {
    let rig = Rig::default();
    let mut slow = rig.slow_writer();
    slow.write_all(b"a line\n").expect("the writer takes it");
    rig.flying_in(&(0..TURN_US));
}

/// A read of the rig's counters that takes time moves the sample clock past the stand-in's as a
/// slow writer does, so the GETs admitted in a span of the file's stamps are refused.
#[test]
#[should_panic(expected = "the rig's records stand on the stand-in's clock")]
fn control_the_rig_s_gets_are_not_read_in_a_span_of_a_file_whose_bounds_moved_the_clock() {
    let mut rig = Rig::default();
    rig.bound_us = 7;
    rig.bound(Phase::Load, Bound::Begin);
    rig.gets_in(&(0..TURN_US));
}

/// An offer that takes time moves the sample clock past the stand-in's as well.
#[test]
#[should_panic(expected = "the rig's records stand on the stand-in's clock")]
fn control_the_rig_s_turns_are_not_read_in_a_span_of_a_file_whose_offers_moved_the_clock() {
    let mut rig = Rig::default();
    rig.offer_us = 1;
    assert_eq!(Client::get(&mut rig, 0, 1), Admission::Admitted);
    rig.flying_in(&(0..TURN_US));
}

/// A case reads the calls the rig answered `busy` through a helper that refuses a rig whose
/// clock moved, as the two spans above are refused: here behind a writer that took time.
#[test]
#[should_panic(expected = "the rig's records stand on the stand-in's clock")]
fn control_the_rig_s_busy_calls_are_not_read_where_a_writer_moved_the_clock() {
    let rig = Rig::default();
    let mut slow = rig.slow_writer();
    slow.write_all(b"a line\n").expect("the writer takes it");
    rig.busy();
}

/// The helper of the admitted GETs refuses a rig whose read of its counters took time.
#[test]
#[should_panic(expected = "the rig's records stand on the stand-in's clock")]
fn control_the_rig_s_gets_are_not_read_where_a_read_of_the_counters_moved_the_clock() {
    let mut rig = Rig::default();
    rig.bound_us = 7;
    rig.bound(Phase::Load, Bound::Begin);
    rig.gets();
}

/// The helper of the turns refuses a rig whose offer took time.
#[test]
#[should_panic(expected = "the rig's records stand on the stand-in's clock")]
fn control_the_rig_s_turns_are_not_read_where_an_offer_moved_the_clock() {
    let mut rig = Rig::default();
    rig.offer_us = 1;
    assert_eq!(Client::get(&mut rig, 0, 1), Admission::Admitted);
    rig.turns();
}

/// The ends of the rig's turns stand on the sample clock itself, so they are read on a rig
/// whose clock moved: behind a turn of an offer that took a microsecond the one end reads the
/// stand-in's turn and that microsecond.
#[test]
fn the_rig_s_turn_ends_are_read_on_the_sample_clock_where_an_offer_moved_the_clock() {
    let mut rig = Rig::default();
    rig.offer_us = 1;
    assert_eq!(Client::get(&mut rig, 0, 1), Admission::Admitted);
    assert_eq!(turn(&mut rig), 1, "the turn decides the GET");
    assert_eq!(rig.turn_ends(), [TURN_US + 1]);
}

/// A case that reads the stand-in's clock on purpose reads the three records by that clock's
/// name on a rig whose clock moved. Two offers of a microsecond each, the second answered
/// `busy` in the turn behind the first, leave the admitted GET at the stand-in's 0, the busy
/// call at its first turn's end and the two turns at 0 and at that end, with the offers'
/// microseconds in none of them.
#[test]
fn the_rig_s_records_are_read_on_the_stand_in_s_clock_by_name_where_offers_moved_the_clock() {
    let mut rig = Rig::default();
    rig.offer_us = 1;
    rig.busy_us = TURN_US..2 * TURN_US;
    assert_eq!(Client::get(&mut rig, 0, 1), Admission::Admitted);
    assert_eq!(turn(&mut rig), 1, "the turn decides the GET");
    assert_eq!(Client::get(&mut rig, 1, 2), Admission::Busy);
    assert_eq!(turn(&mut rig), 0, "no request is in flight");
    let records = rig.on_the_stand_in_clock();
    assert_eq!(records.gets, [(0, 1)]);
    assert_eq!(records.busy, [(TURN_US, Call::Get, 2)]);
    assert_eq!(records.turns, [(0, 1), (TURN_US, 0)]);
}

/// The file of a run that closed, less each line `dropped` takes.
fn without(dropped: impl Fn(&str) -> bool) -> String {
    let file = Case::new().closes(&mut Rig::default());
    let kept = file.lines.iter().filter(|line| !dropped(line));
    kept.map(|line| format!("{line}\n")).collect()
}

/// The reader of a samples file takes a `closed` line behind the three phases of rows alone,
/// each with its end: a file whose saturation holds no closing line is no file of a closed run.
#[test]
#[should_panic(expected = "the three phases a closed run ended")]
fn control_the_reader_refuses_a_closed_line_behind_a_phase_with_no_end_line() {
    let text = without(|line| line.starts_with("{\"phase\":\"saturation\",\"end_us\":"));
    File::read(&text);
}

/// And behind the read-back's two lines alone.
#[test]
#[should_panic(expected = "a closed run's read-back")]
fn control_the_reader_refuses_a_closed_line_with_no_read_back_ahead_of_it() {
    let text = without(|line| line.starts_with("{\"phase\":\"read_back\","));
    File::read(&text);
}

/// A phase opens only where none stands open: the steady phase does not open over a load with
/// no closing line.
#[test]
#[should_panic(expected = "a phase opens over an open one")]
fn control_the_reader_refuses_a_phase_that_opens_over_an_open_phase_of_rows() {
    let text = without(|line| line.starts_with("{\"phase\":\"load\",\"end_us\":"));
    File::read(&text);
}

/// Nor the saturation over a read-back with no closing line.
#[test]
#[should_panic(expected = "a phase opens over an open one")]
fn control_the_reader_refuses_a_phase_that_opens_over_an_open_read_back() {
    let text = without(|line| line.starts_with("{\"phase\":\"read_back\",\"end_us\":"));
    File::read(&text);
}

/// The read-back's closing line closes the read-back its opening line opened: with no opening
/// line ahead of it, it stands out of its place.
#[test]
#[should_panic(expected = "is out of its place")]
fn control_the_reader_refuses_a_read_back_s_closing_line_with_no_opening_line_ahead_of_it() {
    let text = without(|line| line.starts_with("{\"phase\":\"read_back\",\"begin_us\":"));
    File::read(&text);
}

/// And the read-back's two lines stand behind the steady phase: a file that holds them behind
/// the load's closing line holds them out of their place.
#[test]
#[should_panic(expected = "is out of its place")]
fn control_the_reader_refuses_a_read_back_s_two_lines_ahead_of_the_steady_phase() {
    let whole = without(|_| false);
    let read_back = |line: &str| line.starts_with("{\"phase\":\"read_back\",");
    let moved: Vec<&str> = whole.lines().filter(|line| read_back(line)).collect();
    assert_eq!(moved.len(), 2, "the read-back's two lines");
    let mut text = String::new();
    for line in whole.lines().filter(|line| !read_back(line)) {
        text.push_str(line);
        text.push('\n');
        if line.starts_with("{\"phase\":\"load\",\"end_us\":") {
            for line in &moved {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    File::read(&text);
}
