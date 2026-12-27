//! The reader's rule for a PARKED frame, on the fetch core alone: a frame
//! that names an undecided GET with no manifest bound, by its session, wire
//! ID and key, restarts that GET's count of retries without an answer and
//! changes nothing else, and the ladder's two values have low ends that one
//! check holds.
//!
//! Each run fetches under a retry time `R` of 1,000 microseconds and three
//! resends, the low ends, so the ladder is the waits 1,000, 2,000, 4,000 and
//! 8,000: the GET is resent at 1,000, 3,000 and 7,000 and, unanswered, ends
//! at 15,000. The clock moves in steps of 250 microseconds. At every step
//! the run calls `expire`, hands the core the frames of that time, then
//! calls `tick` and `poll`, as the client's turn expires before it receives
//! and receives before it ticks. A run reads the
//! times at which the core sent the watched GET's frame again, the time and
//! the terminal of its end, which it reads again at every later step, and
//! the answers the core counted. Every
//! expected time is stated from those four waits.

use crate::net::fetch::{Decider, FetchConfig, FetchLadderError, GAP_WAIT_US, Outcome, Releases};
use crate::net::fetch_tests::{SESSION, limited};
use crate::net::frame::{Header, Kind, Status};
use crate::net::serve::{Manifest, READ_ANSWER_US, header, manifest_header};
use crate::net::session::Admitted;
use crate::storage::EngineBudget;

/// The retry time of every run, in microseconds.
const R: u64 = 1_000;

/// The resends of every run.
const ATTEMPTS: u32 = 3;

/// The clock step of every run, which divides `R` and every event time.
const STEP: u64 = 250;

/// The wait a GET names where its run ends on the ladder, far behind it.
const WAIT_US: u64 = 1_000_000;

/// The key of the GET the runs watch, and the key of the second GET.
const KEY: [u8; 32] = [7; 32];
const OTHER_KEY: [u8; 32] = [8; 32];

/// What a run showed of the watched GET.
#[derive(Debug, PartialEq, Eq)]
struct Run {
    /// The times behind its first frame at which the core sent the GET's
    /// frame again: a GET before START, an ACK from START on.
    sent: Vec<u64>,
    /// When the GET ended, with its outcome and its decider.
    ended: Option<(u64, Outcome, Decider)>,
    /// PARKED frames the core counted as restarting a count.
    parked_answers: u64,
}

/// The frames the owner sends in a run, each with its time and the session
/// it is admitted under, given the wire IDs of the watched GET and of the
/// second GET.
type Frames = fn(u64, u64) -> Vec<(u64, Admitted, Header)>;

/// The PARKED frame that names the request of wire ID `wire` for `key`.
fn parked(wire: u64, key: [u8; 32]) -> Header {
    header(Kind::Parked, wire, key)
}

/// The START of a four-fragment object for the request of wire ID `wire`.
fn start(wire: u64, key: [u8; 32]) -> Header {
    let manifest = Manifest {
        allocation: 9,
        metadata_len: 0,
        body_len: 4 * 8192,
    };
    manifest_header(Kind::Start, wire, key, &manifest)
}

/// Fetches the watched GET, which names a wait of `wait_us`, and a second
/// GET of another key at 0, hands the core `frames` at their times, and
/// steps the clock to `until_us`. With `watch_second` the run reads the
/// second GET's frames and end.
fn run(wait_us: u64, until_us: u64, frames: Frames, watch_second: bool) -> Run {
    let releases =
        Releases::new(4, &mut EngineBudget::new(1 << 20)).expect("the releases fit their budget");
    let mut client = limited(&releases, R, ATTEMPTS);
    let id = client
        .fetch(SESSION, KEY, 0, 1 << 20, 0, wait_us)
        .expect("premise: an idle client admits the fetch");
    let second = client
        .fetch(SESSION, OTHER_KEY, 0, 1 << 20, 0, WAIT_US)
        .expect("premise: the client admits a second fetch");
    let wires = [id, second].map(|id| client.wire(id).expect("a live request"));
    let (watched, wire, key) = if watch_second {
        (second, wires[1], OTHER_KEY)
    } else {
        (id, wires[0], KEY)
    };
    let frames = frames(wires[0], wires[1]);
    let mut sent = Vec::new();
    let mut ended = None;
    let mut resent = Kind::Get;
    let mut now = 0;
    while now <= until_us {
        client.core.expire(&mut client.requests, now);
        for (_, session, header) in frames.iter().filter(|(at, _, _)| *at == now) {
            match header.kind {
                Kind::Start => {
                    let named = (session.peer, session.epoch, header.request, header.key);
                    if named == (SESSION.peer, SESSION.epoch, wire, key) {
                        resent = Kind::Ack;
                    }
                    client.start(*session, header, now);
                }
                Kind::Parked => client.parked(*session, header),
                kind => panic!("a run hands START and PARKED frames alone: {kind:?}"),
            }
        }
        client.tick(now);
        client.check_timers();
        client.poll(now, 8, |ask| {
            // The watched GET's first frame leaves at 0, so each later GET or ACK is sent again.
            let again = matches!(ask.header.kind, Kind::Get | Kind::Ack) && now > 0;
            if again && ask.header.request == wire {
                assert_eq!(ask.header.kind, resent, "the frame sent again at {now}");
                sent.push(now);
            }
            true
        });
        if let Some(terminal) = client.core.terminal(&client.requests, watched) {
            let seen = (terminal.decided_us, terminal.outcome, terminal.decided_by);
            let first = *ended.get_or_insert((now, seen.1, seen.2));
            assert_eq!(
                seen, first,
                "at {now} the GET's terminal stands as the step of its end read it"
            );
        }
        now += STEP;
    }
    Run {
        sent,
        ended,
        parked_answers: client.report().parked_answers,
    }
}

/// The reader's own ending on a spent ladder at `at`.
fn spent(at: u64) -> Option<(u64, Outcome, Decider)> {
    Some((at, Outcome::Failed(Status::OwnerUnavailable), Decider::Wait))
}

/// The control without a frame: the GET is resent after waits of 1,000,
/// 2,000 and 4,000 and ends 8,000 behind its last resend, by the reader's
/// own wait.
#[test]
fn an_unanswered_get_ends_at_its_ladders_end() {
    let unanswered = run(WAIT_US, 40_000, |_, _| Vec::new(), false);
    assert_eq!(
        unanswered,
        Run {
            sent: vec![1_000, 3_000, 7_000],
            ended: spent(15_000),
            parked_answers: 0,
        }
    );
}

/// A PARKED frame names the GET behind its third resend, the last its
/// ladder holds: at 7,500, and in a second run at 15,000, the step at which
/// the unanswered GET ended, where the core takes the frame ahead of its
/// timers. Either way the GET resends three more times, each 8,000 after
/// the one before, since the wait keeps its doubled length, and ends 8,000
/// behind the last: 32,000 behind the answered resend, three resends and
/// the wait behind them. The frame makes no frame due and moves no timer.
#[test]
fn a_parked_frame_restarts_the_count_and_keeps_the_doubled_wait() {
    let frames: [Frames; 2] = [
        |wire, _| vec![(7_500, SESSION, parked(wire, KEY))],
        |wire, _| vec![(15_000, SESSION, parked(wire, KEY))],
    ];
    for frames in frames {
        let answered = run(WAIT_US, 50_000, frames, false);
        assert_eq!(
            answered,
            Run {
                sent: vec![1_000, 3_000, 7_000, 15_000, 23_000, 31_000],
                ended: spent(39_000),
                parked_answers: 1,
            }
        );
    }
}

/// A PARKED frame at 1,500 names the GET behind its first resend, below the
/// capped wait. It restarts the count and leaves the waits doubling as they
/// were: the GET resends at 3,000, 7,000 and 15,000, waits of 2,000, 4,000
/// and 8,000, and ends 8,000 behind the last, 22,000 behind the answered
/// resend. Three resends and the wait behind them are four capped waits at
/// most, 32,000, which bounds the ladder behind an answer on any rung.
#[test]
fn a_parked_frame_below_the_capped_wait_leaves_the_waits_doubling() {
    let answered = run(
        WAIT_US,
        50_000,
        |wire, _| vec![(1_500, SESSION, parked(wire, KEY))],
        false,
    );
    assert_eq!(
        answered,
        Run {
            sent: vec![1_000, 3_000, 7_000, 15_000],
            ended: spent(23_000),
            parked_answers: 1,
        }
    );
}

/// A GET whose every resend from the third on is answered stays undecided
/// for three ladders, resending once in each 8,000.
#[test]
fn an_answered_get_outlasts_its_ladder_at_one_resend_a_wait() {
    let answered = run(
        WAIT_US,
        46_000,
        |wire, _| {
            (0..5)
                .map(|resend| (7_500 + 8_000 * resend, SESSION, parked(wire, KEY)))
                .collect()
        },
        false,
    );
    assert_eq!(
        answered,
        Run {
            sent: vec![1_000, 3_000, 7_000, 15_000, 23_000, 31_000, 39_000],
            ended: None,
            parked_answers: 5,
        }
    );
}

/// The reader's deadline stands under answers: a GET that names a wait of
/// 20,000 and draws an answer behind each of its resends ends `TimedOut` by
/// its own wait at 20,000, its last resend at 15,000. Under a wait of
/// 23,000 the deadline falls in the step its next resend is due: the core
/// tests the deadline first, so the GET ends there with no further resend.
/// A PARKED frame in the step of the deadline counts as no answer, since
/// the turn expires the GET ahead of its frames: the frame at 20,000
/// answers the GET that waits to 23,000 alone, and the one at 23,000 none.
#[test]
fn an_answered_get_ends_at_its_deadline() {
    for wait_us in [20_000, 23_000] {
        let answered = run(
            wait_us,
            30_000,
            |wire, _| {
                [1_500, 3_500, 7_500, 15_500, 20_000, 23_000]
                    .map(|at| (at, SESSION, parked(wire, KEY)))
                    .to_vec()
            },
            false,
        );
        assert_eq!(
            answered,
            Run {
                sent: vec![1_000, 3_000, 7_000, 15_000],
                ended: Some((wait_us, Outcome::Failed(Status::TimedOut), Decider::Wait)),
                parked_answers: 4 + u64::from(wait_us > 20_000),
            }
        );
    }
}

/// The count of retries without an answer reaches its limit at any lifetime
/// count of retries: a GET whose retries since its last progress stand at
/// the field's end, `u32::MAX`, draws one answer and then resends three
/// times with none, and the retry behind the third ends it by its own wait.
#[test]
fn a_get_at_the_retry_counts_end_ends_three_resends_behind_its_last_answer() {
    let releases =
        Releases::new(4, &mut EngineBudget::new(1 << 20)).expect("the releases fit their budget");
    let mut client = limited(&releases, R, ATTEMPTS);
    let id = client
        .fetch(SESSION, KEY, 0, 1 << 20, 0, u64::MAX)
        .expect("premise: an idle client admits the fetch");
    let wire = client.wire(id).expect("a live request");
    client.poll(0, 8, |_| true);
    client
        .core
        .seed_attempts(&mut client.requests, id, u32::MAX);
    client.parked(SESSION, &parked(wire, KEY));
    let mut sent = Vec::new();
    // Three resends and the turn that ends the GET, with one turn to spare.
    for _ in 0..=ATTEMPTS + 1 {
        if client.outcome(id).is_some() {
            break;
        }
        assert!(
            sent.len() <= ATTEMPTS as usize,
            "a GET at the retry count's end resends {} times behind its last answer and waits on",
            sent.len()
        );
        let due = client.deadline().expect("an undecided GET has a timer");
        client.tick(due);
        client.check_timers();
        client.poll(due, 8, |ask| {
            sent.push(ask.header.kind);
            true
        });
    }
    let ended =
        (client.core.terminal(&client.requests, id)).map(|ended| (ended.outcome, ended.decided_by));
    assert_eq!(
        (ended, sent, client.report().parked_answers),
        (
            Some((Outcome::Failed(Status::OwnerUnavailable), Decider::Wait)),
            vec![Kind::Get, Kind::Get, Kind::Get, Kind::Cancel],
            1
        ),
        "the GET's end by its reader's wait, its frames behind the answer and the answers counted"
    );
    assert!(
        client.close(id),
        "the ended GET retires behind its CANCEL, which frees its wire slot"
    );
}

/// PARKED frames at 7,500 that name another request, the watched request
/// under another key, and the watched request under another session leave
/// the watched GET on its ladder: it ends at 15,000. The frame that names
/// the second GET restarts that GET's count alone, and the other two
/// restart none.
#[test]
fn a_parked_frame_of_another_request_key_or_session_changes_nothing() {
    let frames: Frames = |wire, other| {
        let later = Admitted {
            epoch: SESSION.epoch + 1,
            ..SESSION
        };
        vec![
            (7_500, SESSION, parked(other, OTHER_KEY)),
            (7_500, SESSION, parked(wire, OTHER_KEY)),
            (7_500, later, parked(wire, KEY)),
        ]
    };
    let watched = run(WAIT_US, 50_000, frames, false);
    assert_eq!(
        watched,
        Run {
            sent: vec![1_000, 3_000, 7_000],
            ended: spent(15_000),
            parked_answers: 1,
        },
        "the watched GET keeps its ladder"
    );
    let named = run(WAIT_US, 50_000, frames, true);
    assert_eq!(
        named,
        Run {
            sent: vec![1_000, 3_000, 7_000, 15_000, 23_000, 31_000],
            ended: spent(39_000),
            parked_answers: 1,
        },
        "the GET the first frame names is answered"
    );
}

/// A PARKED frame that names a decided GET changes nothing: the GET that
/// ended at 15,000 keeps its terminal, and the frame at 20,000 counts as no
/// answer.
#[test]
fn a_parked_frame_of_a_decided_get_changes_nothing() {
    let late = run(
        WAIT_US,
        30_000,
        |wire, _| vec![(20_000, SESSION, parked(wire, KEY))],
        false,
    );
    assert_eq!(
        late,
        Run {
            sent: vec![1_000, 3_000, 7_000],
            ended: spent(15_000),
            parked_answers: 0,
        }
    );
}

#[test]
fn a_parked_frame_of_a_started_get_restarts_its_count_alone() {
    let started: Frames = |wire, _| vec![(1_500, SESSION, start(wire, KEY))];
    let answered: Frames = |wire, _| {
        vec![
            (1_500, SESSION, start(wire, KEY)),
            (3_500, SESSION, parked(wire, KEY)),
        ]
    };
    assert_eq!(
        run(WAIT_US, 30_000, started, false),
        Run {
            sent: vec![1_000, 1_500, 2_500, 4_500, 8_500],
            ended: spent(16_500),
            parked_answers: 0,
        }
    );
    assert_eq!(
        run(WAIT_US, 30_000, answered, false),
        Run {
            sent: vec![1_000, 1_500, 2_500, 4_500, 8_500, 16_500],
            ended: spent(24_500),
            parked_answers: 1,
        }
    );
    let mismatched: Frames = |wire, other| {
        let later = Admitted {
            epoch: SESSION.epoch + 1,
            ..SESSION
        };
        vec![
            (500, SESSION, start(wire, OTHER_KEY)),
            (1_500, SESSION, start(wire, KEY)),
            (3_500, SESSION, parked(wire, OTHER_KEY)),
            (3_500, later, parked(wire, KEY)),
            (3_500, SESSION, parked(other, OTHER_KEY)),
        ]
    };
    assert_eq!(
        run(WAIT_US, 30_000, mismatched, false),
        Run {
            sent: vec![1_000, 1_500, 2_500, 4_500, 8_500],
            ended: spent(16_500),
            parked_answers: 1,
        },
        "frames that name the started GET under another key or session, or another request, leave its ladder, and the one that names the second GET counts"
    );
}

/// START restarts the count with the retries: a GET answered at 7,500,
/// behind its third resend, and started at 8,000 sends its ACK at once and,
/// with no DATA behind it, resends it after waits of 1,000, 2,000 and
/// 4,000, and ends 8,000 behind the last, as a GET with no answer behind it
/// does.
#[test]
fn a_start_behind_a_parked_frame_restarts_the_count() {
    let answered = run(
        WAIT_US,
        40_000,
        |wire, _| {
            vec![
                (7_500, SESSION, parked(wire, KEY)),
                (8_000, SESSION, start(wire, KEY)),
            ]
        },
        false,
    );
    assert_eq!(
        answered,
        Run {
            sent: vec![1_000, 3_000, 7_000, 8_000, 9_000, 11_000, 15_000],
            ended: spent(23_000),
            parked_answers: 1,
        }
    );
}

/// The check holds each of the ladder's two values to its low end, names
/// the retry time first, and sets no upper end; the defaults pass it. The
/// low ends are twice the gap wait and the count that caps the doubling.
#[test]
fn the_ladder_check_names_the_value_under_its_low_end_and_the_defaults_pass() {
    let ladder = |retry_us, attempts| {
        FetchConfig {
            retry_us,
            attempts,
            window: 8,
            boxes: 64,
        }
        .check_ladder()
    };
    let few = |found, retry_us, least| {
        Err(FetchLadderError::Attempts {
            found,
            retry_us,
            least,
        })
    };
    assert_eq!(
        (FetchConfig::DEFAULT_RETRY_US, FetchConfig::DEFAULT_ATTEMPTS),
        (3_000, 30)
    );
    assert_eq!(
        (FetchConfig::MIN_RETRY_US, FetchConfig::MIN_ATTEMPTS),
        (2 * GAP_WAIT_US, crate::net::RETRY_DOUBLINGS)
    );
    assert_eq!(
        (FetchConfig::MIN_RETRY_US, FetchConfig::MIN_ATTEMPTS),
        (1_000, 3)
    );
    assert_eq!(
        ladder(FetchConfig::DEFAULT_RETRY_US, FetchConfig::DEFAULT_ATTEMPTS),
        Ok(())
    );
    // At 1,000 us, the last of 14 resends falls due at 95 ms and the last of 15 at 103 ms; the floor is 101 ms.
    assert_eq!(ladder(1_000, 3), few(3, 1_000, 15));
    assert_eq!(ladder(1_000, 14), few(14, 1_000, 15));
    assert_eq!(ladder(1_000, 15), Ok(()));
    // At 3,000 us, the last of 6 resends falls due at 93 ms and the last of 7 at 117 ms; the floor is 103 ms.
    assert_eq!(ladder(3_000, 0), few(0, 3_000, 7));
    assert_eq!(ladder(3_000, 6), few(6, 3_000, 7));
    assert_eq!(ladder(3_000, 7), Ok(()));
    // The last of three resends falls due at `7 * retry_us`: 4 us below the floor at 16,666 us and 2 us above it at 16,667 us.
    assert_eq!(ladder(16_666, 3), few(3, 16_666, 4));
    assert_eq!(ladder(16_667, 3), Ok(()));
    // At 50,000 us, the last of 2 resends falls due at the 150 ms floor; `MIN_ATTEMPTS` requires 3.
    assert_eq!(ladder(50_000, 2), few(2, 50_000, 3));
    assert_eq!(ladder(u64::MAX, 2), few(2, u64::MAX, 3));
    assert_eq!(ladder(u64::MAX, 3), Ok(()));
    assert_eq!(ladder(u64::MAX, u32::MAX), Ok(()));
    assert_eq!(
        ladder(999, 3),
        Err(FetchLadderError::RetryUs { found: 999 })
    );
    assert_eq!(ladder(0, 30), Err(FetchLadderError::RetryUs { found: 0 }));
    assert_eq!(
        ladder(999, 2),
        Err(FetchLadderError::RetryUs { found: 999 }),
        "the retry time is named first"
    );
}

#[test]
fn the_least_resends_of_a_retry_time_are_the_fewest_whose_last_resend_meets_the_owners_answer() {
    let last = |retry_us: u64, attempts: u32| -> u64 {
        (0..attempts).map(|resend| retry_us << resend.min(3)).sum()
    };
    for retry_us in 1..=60_000 {
        let least = FetchConfig::least_attempts(retry_us);
        let floor = READ_ANSWER_US + retry_us;
        assert!(
            last(retry_us, least) >= floor
                && (least == 3 || last(retry_us, least - 1) < floor)
                && least >= 3,
            "{least} resends at {retry_us} us"
        );
    }
    assert_eq!(READ_ANSWER_US, 100_000);
    assert_eq!(FetchConfig::least_attempts(0), u32::MAX);
}
