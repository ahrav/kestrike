//! The reader's rule for a PARKED frame, on the fetch core alone: a frame
//! that names an undecided GET with no manifest bound, by its session, wire
//! ID and key, restarts that GET's count of retries without an answer and
//! changes nothing else, and the ladder's two values have low ends that one
//! check holds.
//!
//! Each run fetches under a retry time `R` of 1,000 microseconds and three
//! resends, the low ends, so the ladder is the waits 1,000, 2,000, 4,000 and
//! 8,000: the GET is resent at 1,000, 3,000 and 7,000 and, unanswered, ends
//! at 15,000. The clock moves in steps of 250 microseconds, `tick` and
//! `poll` run at every step, and a run reads the times at which
//! `FetchReport::get_retries` rose and the time and the terminal of the
//! GET's end. Every expected time is stated from those four waits.

use crate::net::fetch::{Decider, FetchConfig, FetchLadderError, GAP_WAIT_US, Outcome, Releases};
use crate::net::fetch_tests::{Fetcher, SESSION};
use crate::net::frame::{Header, Kind, Status};
use crate::net::requests::{RequestId, RequestTable};
use crate::net::session::Admitted;
use crate::storage::EngineBudget;

/// The retry time of every run, in microseconds.
const R: u64 = 1_000;

/// The resends of every run.
const ATTEMPTS: u32 = 3;

/// The clock step of every run, which divides `R` and every event time.
const STEP: u64 = 250;

/// The wait every GET names, far behind every ladder here.
const WAIT_US: u64 = 1_000_000;

/// The key of the GET the runs watch.
const KEY: [u8; 32] = [7; 32];

/// What a run showed of the watched GET.
#[derive(Debug, PartialEq, Eq)]
struct Run {
    /// The times at which the core resent a GET.
    resends: Vec<u64>,
    /// When the GET ended, with its outcome and its decider.
    ended: Option<(u64, Outcome, Decider)>,
    /// PARKED frames the core counted as restarting a count.
    answered: u64,
}

/// A frame the owner sends at a time of a run, named for the watched GET
/// `id` and a second GET of another key.
type Frames = fn(&Fetcher<'_>, RequestId, RequestId) -> Vec<(u64, Admitted, Header)>;

/// The PARKED frame that names the request of wire ID `wire` for `key`.
fn parked(wire: u64, key: [u8; 32]) -> Header {
    crate::net::serve::header(Kind::Parked, wire, key)
}

/// Fetches the watched GET and a second GET of another key at 0, both
/// unanswered but for `frames`, and steps the clock to `until_us`. With
/// `watch_second` the run reads the second GET's resends and end.
fn run(until_us: u64, frames: Frames, watch_second: bool) -> Run {
    let releases =
        Releases::new(4, &mut EngineBudget::new(1 << 20)).expect("the releases fit their budget");
    let config = FetchConfig {
        retry_us: R,
        attempts: ATTEMPTS,
        window: 8,
        boxes: 64,
    };
    let mut client = Fetcher::new(
        config,
        RequestTable::new(4, 1, 4),
        &releases,
        &mut EngineBudget::new(1 << 24),
    )
    .expect("the client core fits its budget");
    let id = client
        .fetch(SESSION, KEY, 0, 1 << 20, 0, WAIT_US)
        .expect("premise: an idle client admits the fetch");
    let second = client
        .fetch(SESSION, [8; 32], 0, 1 << 20, 0, WAIT_US)
        .expect("premise: the client admits a second fetch");
    let watched = if watch_second { second } else { id };
    let wire = client.wire(watched).expect("a live request");
    let frames = frames(&client, id, second);
    let mut resends = Vec::new();
    let mut ended = None;
    let mut now = 0;
    while now <= until_us {
        for (_, session, header) in frames.iter().filter(|(at, _, _)| *at == now) {
            client.parked(*session, header);
        }
        client.tick(now);
        client.check_timers();
        client.poll(now, 8, |ask| {
            // The watched GET's first frame leaves at 0, so each later one is a resend.
            if ask.header.kind == Kind::Get && ask.header.request == wire && now > 0 {
                resends.push(now);
            }
            true
        });
        if ended.is_none()
            && let Some(terminal) = client.core.terminal(&client.requests, watched)
        {
            ended = Some((now, terminal.outcome, terminal.decided_by));
        }
        now += STEP;
    }
    Run {
        resends,
        ended,
        answered: client.report().answered,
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
    let unanswered = run(40_000, |_, _, _| Vec::new(), false);
    assert_eq!(
        unanswered,
        Run {
            resends: vec![1_000, 3_000, 7_000],
            ended: spent(15_000),
            answered: 0,
        }
    );
}

/// A PARKED frame at 7,500 names the GET behind its third resend, the last
/// its ladder holds. The GET then resends three more times, each 8,000
/// after the one before, since the wait keeps its doubled length, and ends
/// 8,000 behind the last: 32,000 behind the answered resend, three resends
/// and the wait behind them. The frame makes no frame due and moves no
/// timer: the next resend comes at 15,000, where the unanswered GET ended.
#[test]
fn a_parked_frame_restarts_the_count_and_keeps_the_doubled_wait() {
    let answered = run(
        50_000,
        |client, id, _| {
            let wire = client.wire(id).expect("a live request");
            vec![(7_500, SESSION, parked(wire, KEY))]
        },
        false,
    );
    assert_eq!(
        answered,
        Run {
            resends: vec![1_000, 3_000, 7_000, 15_000, 23_000, 31_000],
            ended: spent(39_000),
            answered: 1,
        }
    );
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
        50_000,
        |client, id, _| {
            let wire = client.wire(id).expect("a live request");
            vec![(1_500, SESSION, parked(wire, KEY))]
        },
        false,
    );
    assert_eq!(
        answered,
        Run {
            resends: vec![1_000, 3_000, 7_000, 15_000],
            ended: spent(23_000),
            answered: 1,
        }
    );
}

/// A GET whose every resend from the third on is answered stays undecided
/// for three ladders, resending once in each 8,000.
#[test]
fn an_answered_get_outlasts_its_ladder_at_one_resend_a_wait() {
    let answered = run(
        46_000,
        |client, id, _| {
            let wire = client.wire(id).expect("a live request");
            (0..5)
                .map(|resend| (7_500 + 8_000 * resend, SESSION, parked(wire, KEY)))
                .collect()
        },
        false,
    );
    assert_eq!(
        answered,
        Run {
            resends: vec![1_000, 3_000, 7_000, 15_000, 23_000, 31_000, 39_000],
            ended: None,
            answered: 5,
        }
    );
}

/// PARKED frames at 7,500 that name another request, the watched request
/// under another key, and the watched request under another session leave
/// the watched GET on its ladder: it ends at 15,000. The frame that names
/// the second GET restarts that GET's count alone, and the other two
/// restart none.
#[test]
fn a_parked_frame_of_another_request_key_or_session_changes_nothing() {
    let frames: Frames = |client, id, second| {
        let wire = client.wire(id).expect("a live request");
        let other = client.wire(second).expect("a live request");
        let later = Admitted {
            epoch: SESSION.epoch + 1,
            ..SESSION
        };
        vec![
            (7_500, SESSION, parked(other, [8; 32])),
            (7_500, SESSION, parked(wire, [8; 32])),
            (7_500, later, parked(wire, KEY)),
        ]
    };
    let watched = run(50_000, frames, false);
    assert_eq!(
        watched,
        Run {
            resends: vec![1_000, 3_000, 7_000],
            ended: spent(15_000),
            answered: 1,
        },
        "the watched GET keeps its ladder"
    );
    let named = run(50_000, frames, true);
    assert_eq!(
        named,
        Run {
            resends: vec![1_000, 3_000, 7_000, 15_000, 23_000, 31_000],
            ended: spent(39_000),
            answered: 1,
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
        30_000,
        |client, id, _| {
            let wire = client.wire(id).expect("a live request");
            vec![(20_000, SESSION, parked(wire, KEY))]
        },
        false,
    );
    assert_eq!(
        late,
        Run {
            resends: vec![1_000, 3_000, 7_000],
            ended: spent(15_000),
            answered: 0,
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
    assert_eq!(ladder(1_000, 3), Ok(()));
    assert_eq!(ladder(u64::MAX, u32::MAX), Ok(()));
    assert_eq!(
        ladder(999, 3),
        Err(FetchLadderError::RetryUs { found: 999 })
    );
    assert_eq!(ladder(0, 30), Err(FetchLadderError::RetryUs { found: 0 }));
    assert_eq!(
        ladder(1_000, 2),
        Err(FetchLadderError::Attempts { found: 2 })
    );
    assert_eq!(
        ladder(3_000, 0),
        Err(FetchLadderError::Attempts { found: 0 })
    );
    assert_eq!(
        ladder(999, 2),
        Err(FetchLadderError::RetryUs { found: 999 }),
        "the retry time is named first"
    );
}
