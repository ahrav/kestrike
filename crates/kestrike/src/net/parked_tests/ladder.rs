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
//! time and the kind of each frame the core sent for the watched GET, its
//! first frame and its CANCEL among them, each of which it holds to the
//! GET's key, the time and the terminal of its end, which it reads again at
//! every later step, and
//! the answers the core counted. Every
//! expected time is stated from those four waits.

use crate::net::fetch::{
    Asked, Decider, FetchConfig, FetchLadderError, GAP_WAIT_US, Outcome, Releases,
};
use crate::net::fetch_tests::{SESSION, deliver_at, limited};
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
    /// The frames the core sent for the GET, each with its time and its
    /// kind: its first GET at 0, a GET again before the first fragment, an
    /// ACK from it on, and the CANCEL of an ending of the reader's own.
    sent: Vec<(u64, Kind)>,
    /// When the GET ended, with its outcome and its decider.
    ended: Option<(u64, Outcome, Decider)>,
    /// PARKED frames the core counted as restarting a count.
    parked_answers: u64,
}

/// A history of GET frames at `times`.
fn gets(times: &[u64]) -> Vec<(u64, Kind)> {
    times.iter().map(|at| (*at, Kind::Get)).collect()
}

/// A history of ACK frames at `times`.
fn acks(times: &[u64]) -> Vec<(u64, Kind)> {
    times.iter().map(|at| (*at, Kind::Ack)).collect()
}

/// A history of one CANCEL at `at`.
fn cancel(at: u64) -> Vec<(u64, Kind)> {
    vec![(at, Kind::Cancel)]
}

/// The frames the owner sends in a run, each with its time and the session
/// it is admitted under, given the wire IDs of the watched GET and of the
/// second GET. A run hands the core each PARKED frame [`under`] that
/// session, and each DATA frame through [`deliver_at`], which encodes it
/// under that session's epoch and hands the core the header of those bytes.
type Frames = fn(u64, u64) -> Vec<(u64, Admitted, Header)>;

/// The PARKED `frame` with the epoch of `session` in its header, the epoch a
/// frame carries that the session table admitted under that session, which
/// is never zero. The helper sets that one field. The nonces, the sequence
/// and the datagram's length stay as the builder leaves them, zero, since
/// the fetch core reads none of them: the header is one for the core alone,
/// and neither the codec nor the session table would take it.
fn under(session: Admitted, frame: &Header) -> Header {
    Header {
        epoch: session.epoch,
        ..*frame
    }
}

/// The PARKED frame that names the request of wire ID `wire` for `key`.
fn parked(wire: u64, key: [u8; 32]) -> Header {
    header(Kind::Parked, wire, key)
}

/// Fragment 0 of a four-fragment object for the request of wire ID `wire`.
fn fragment(wire: u64, key: [u8; 32]) -> Header {
    let manifest = Manifest {
        allocation: 9,
        metadata_len: 0,
        body_len: 4 * 8192,
    };
    manifest_header(Kind::Data, wire, key, &manifest)
}

/// Fetches the watched GET, which names a wait of `wait_us`, and a second
/// GET of another key at 0, hands the core `frames` at their times, and
/// steps the clock to `until_us`. With `watch_second` the run reads the
/// second GET's frames and end.
fn run(wait_us: u64, until_us: u64, frames: Frames, watch_second: bool) -> Run {
    run_refusing(wait_us, until_us, frames, watch_second, None).0
}

/// How a transport's refusal of a frame reaches the core in [`run_refusing`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refusal {
    /// The poll's `send` refuses the frame, and the frames behind it in that
    /// poll with it: the core stages none of them.
    Send,
    /// The poll's `send` takes each frame, and the run puts the refused one
    /// and each frame behind it back through `unsend`, as the client does
    /// with the frames of a send that its transport refused.
    PutBack,
}

/// [`run`] over a transport that, from the time `refused_from` names on,
/// takes no GET frame of the watched request and no frame behind it in its
/// poll; the [`Refusal`] beside that time says how the refusal reaches the
/// core. Returns with the run the times of the polls that offered a GET of
/// the watched request which the transport refused.
fn run_refusing(
    wait_us: u64,
    until_us: u64,
    frames: Frames,
    watch_second: bool,
    refused_from: Option<(u64, Refusal)>,
) -> (Run, Vec<u64>) {
    let crc = crate::storage::Crc32c::detect();
    let pool = crate::net::packet::test_pool(16, 2).expect("the pool fits its budget");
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
    let mut refused = Vec::new();
    let mut ended = None;
    let mut now = 0;
    while now <= until_us {
        client.core.expire(&mut client.requests, now);
        for (_, session, header) in frames.iter().filter(|(at, _, _)| *at == now) {
            match header.kind {
                Kind::Data => deliver_at(&mut client, &pool, crc, *session, header, 0, now),
                Kind::Parked => client.parked(*session, &under(*session, header)),
                kind => panic!("a run hands DATA and PARKED frames alone: {kind:?}"),
            }
        }
        client.tick(now);
        client.check_timers();
        let mut put_back = Vec::new();
        client.poll(now, 8, |ask| {
            let (named, kind) = (ask.header.request == wire, ask.header.kind);
            let refuses =
                named && kind == Kind::Get && refused_from.is_some_and(|(from, _)| now >= from);
            if named {
                assert_eq!(
                    ask.header.key, key,
                    "the key of the {kind:?} frame handed over at {now}"
                );
            }
            if refuses {
                refused.push(now);
                if refused_from.is_some_and(|(_, by)| by == Refusal::Send) {
                    return false;
                }
            }
            if refuses || !put_back.is_empty() {
                put_back.push(Asked::from(&ask));
            } else if named {
                sent.push((now, kind));
            }
            true
        });
        for frame in put_back {
            client.core.unsend(&mut client.requests, frame);
        }
        let seen = (client.core.terminal(&client.requests, watched))
            .map(|terminal| (terminal.decided_us, terminal.outcome, terminal.decided_by));
        if ended.is_none() {
            ended = seen.map(|(_, outcome, by)| (now, outcome, by));
        }
        assert_eq!(
            seen, ended,
            "at {now} the GET's terminal stands as the step of its end read it, and none stands ahead of that step"
        );
        now += STEP;
    }
    let run = Run {
        sent,
        ended,
        parked_answers: client.report().parked_answers,
    };
    (run, refused)
}

/// The reader's own ending on a spent ladder at `at`.
fn spent(at: u64) -> Option<(u64, Outcome, Decider)> {
    Some((at, Outcome::Failed(Status::OwnerUnavailable), Decider::Wait))
}

/// The control without a frame: the GET is resent after waits of 1,000,
/// 2,000 and 4,000 and ends 8,000 behind its last resend, by the reader's
/// own wait, with its CANCEL in the step of its end.
#[test]
fn an_unanswered_get_ends_at_its_ladders_end() {
    let unanswered = run(WAIT_US, 40_000, |_, _| Vec::new(), false);
    assert_eq!(
        unanswered,
        Run {
            sent: [gets(&[0, 1_000, 3_000, 7_000]), cancel(15_000)].concat(),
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
                sent: [
                    gets(&[0, 1_000, 3_000, 7_000, 15_000, 23_000, 31_000]),
                    cancel(39_000)
                ]
                .concat(),
                ended: spent(39_000),
                parked_answers: 1,
            }
        );
    }
}

/// A resend that the transport refuses spends the count behind an answer:
/// the count is of retries that fell due, whether or not the transport took
/// each one's frame. A PARKED frame names the GET at 7,500, behind its
/// third resend, and from 8,000 on the transport takes no GET frame of it.
/// Two rows, one for each way that refusal reaches the core: the core hands
/// the frame to a `send` that takes it and the run puts it back, as the
/// client does, and the poll's `send` refuses the frame itself. The three
/// retries behind the answer fall due at 15,000, 23,000 and 31,000. The
/// first of them offers its GET at 15,000, and a GET that was put back or
/// refused is due again at once, so each step from there to the end offers
/// it again and none of those frames leaves. The retry behind the third
/// ends the GET at 39,000, where the answered GET of the case above ends,
/// and its CANCEL leaves there. A core that counted a retry only where its
/// frame left, or whose put-back or refused send took the retry back from
/// the count, would keep the GET to its deadline.
#[test]
fn a_resend_the_transport_refuses_spends_the_count_behind_an_answer() {
    for by in [Refusal::PutBack, Refusal::Send] {
        let (refused, offers) = run_refusing(
            WAIT_US,
            50_000,
            |wire, _| vec![(7_500, SESSION, parked(wire, KEY))],
            false,
            Some((8_000, by)),
        );
        assert_eq!(
            refused,
            Run {
                sent: [gets(&[0, 1_000, 3_000, 7_000]), cancel(39_000)].concat(),
                ended: spent(39_000),
                parked_answers: 1,
            },
            "a refusal by {by:?}"
        );
        assert_eq!(
            offers,
            (15_000..39_000).step_by(STEP as usize).collect::<Vec<_>>(),
            "a refusal by {by:?}: the polls that offered a GET which the transport refused, each step from the first retry behind the answer to the step ahead of the end"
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
            sent: [gets(&[0, 1_000, 3_000, 7_000, 15_000]), cancel(23_000)].concat(),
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
            sent: gets(&[0, 1_000, 3_000, 7_000, 15_000, 23_000, 31_000, 39_000]),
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
                sent: [gets(&[0, 1_000, 3_000, 7_000, 15_000]), cancel(wait_us)].concat(),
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
/// At that count every wait has the capped length, 8,000. The case steps
/// its own clock by 250 microseconds, as a run does, and reads the three
/// resends at 8,000, 16,000 and 24,000 and the end, with its CANCEL, at
/// 32,000: a core that holds the GET due between those times sends a frame
/// in a step between them. Ahead of each step up to the last of the four
/// times it also holds the core's timer to the next of them, so a wait that
/// a saturated count shortened by a microsecond fails at the timer of its
/// step. Each of the four times is stated from the capped wait, and none is
/// read from the core's timer. The steps up to 40,000 send nothing more.
/// Each frame the core hands over, the GET's first frame at 0 among them, is
/// held to the GET's wire request and its key, as the runs of this file
/// hold theirs, and the poll at 0 hands over that one frame alone. The
/// board starts its wire generations at 5, so the GET's wire request, 5,
/// differs from its table slot and from a header's default, both zero: a
/// core that wrote either into its frames fails here.
#[test]
fn a_get_at_the_retry_counts_end_ends_three_resends_behind_its_last_answer() {
    let releases =
        Releases::new(4, &mut EngineBudget::new(1 << 20)).expect("the releases fit their budget");
    releases.start_wire_at(5);
    let mut client = limited(&releases, R, ATTEMPTS);
    let id = client
        .fetch(SESSION, KEY, 0, 1 << 20, 0, u64::MAX)
        .expect("premise: an idle client admits the fetch");
    let wire = client.wire(id).expect("a live request");
    assert_eq!(
        (wire, id.slot()),
        (5, 0),
        "premise: the GET's wire request is the board's first generation in wire slot 0, and its table slot is 0"
    );
    let mut first = Vec::new();
    client.poll(0, 8, |ask| {
        first.push((ask.header.kind, ask.header.request, ask.header.key));
        true
    });
    assert_eq!(
        first,
        [(Kind::Get, wire, KEY)],
        "the poll at 0 hands over one frame, the GET's first, under its wire request and its key"
    );
    client
        .core
        .seed_attempts(&mut client.requests, id, u32::MAX);
    client.parked(SESSION, &under(SESSION, &parked(wire, KEY)));
    let mut sent = Vec::new();
    let mut timers = Vec::new();
    let mut now = 0;
    while now < 40_000 {
        now += STEP;
        if now <= 32_000 {
            timers.push((now, client.deadline()));
        }
        client.tick(now);
        client.check_timers();
        client.poll(now, 8, |ask| {
            assert_eq!(
                (ask.header.request, ask.header.key),
                (wire, KEY),
                "the wire request and the key of the {:?} frame handed over at {now}",
                ask.header.kind
            );
            sent.push((now, ask.header.kind));
            true
        });
    }
    let stated: Vec<(u64, Option<u64>)> = (timers.iter())
        .map(|&(now, _)| (now, Some(now.div_ceil(8_000) * 8_000)))
        .collect();
    assert_eq!(
        timers, stated,
        "the core's timer ahead of each step up to 32,000: the next of the four times, which a step at one of them finds at its own time"
    );
    let ended = (client.core.terminal(&client.requests, id))
        .map(|ended| (ended.decided_us, ended.outcome, ended.decided_by));
    assert_eq!(
        (ended, sent, client.report().parked_answers),
        (
            spent(32_000),
            [gets(&[8_000, 16_000, 24_000]), cancel(32_000)].concat(),
            1
        ),
        "the GET's end by its reader's wait, its frames behind the answer with their times, and the answers counted"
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
            sent: [gets(&[0, 1_000, 3_000, 7_000]), cancel(15_000)].concat(),
            ended: spent(15_000),
            parked_answers: 1,
        },
        "the watched GET keeps its ladder"
    );
    let named = run(WAIT_US, 50_000, frames, true);
    assert_eq!(
        named,
        Run {
            sent: [
                gets(&[0, 1_000, 3_000, 7_000, 15_000, 23_000, 31_000]),
                cancel(39_000)
            ]
            .concat(),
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
            sent: [gets(&[0, 1_000, 3_000, 7_000]), cancel(15_000)].concat(),
            ended: spent(15_000),
            parked_answers: 0,
        }
    );
}

#[test]
fn a_parked_frame_of_a_started_get_restarts_its_count_alone() {
    let started: Frames = |wire, _| vec![(1_500, SESSION, fragment(wire, KEY))];
    let answered: Frames = |wire, _| {
        vec![
            (1_500, SESSION, fragment(wire, KEY)),
            (3_500, SESSION, parked(wire, KEY)),
        ]
    };
    let bound = [
        gets(&[0, 1_000]),
        acks(&[2_000, 2_500, 4_500, 8_500]),
        cancel(16_500),
    ]
    .concat();
    assert_eq!(
        run(WAIT_US, 30_000, started, false),
        Run {
            sent: bound.clone(),
            ended: spent(16_500),
            parked_answers: 0,
        }
    );
    assert_eq!(
        run(WAIT_US, 30_000, answered, false),
        Run {
            sent: [
                gets(&[0, 1_000]),
                acks(&[2_000, 2_500, 4_500, 8_500, 16_500]),
                cancel(24_500)
            ]
            .concat(),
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
            (500, SESSION, fragment(wire, OTHER_KEY)),
            (1_500, SESSION, fragment(wire, KEY)),
            (3_500, SESSION, parked(wire, OTHER_KEY)),
            (3_500, later, parked(wire, KEY)),
            (3_500, SESSION, parked(other, OTHER_KEY)),
        ]
    };
    assert_eq!(
        run(WAIT_US, 30_000, mismatched, false),
        Run {
            sent: bound,
            ended: spent(16_500),
            parked_answers: 1,
        },
        "frames that name the bound GET under another key or session, or another request, leave its ladder, and the one that names the second GET counts"
    );
}

#[test]
fn a_start_behind_a_parked_frame_restarts_the_count() {
    let answered = run(
        WAIT_US,
        40_000,
        |wire, _| {
            vec![
                (7_500, SESSION, parked(wire, KEY)),
                (8_000, SESSION, fragment(wire, KEY)),
            ]
        },
        false,
    );
    assert_eq!(
        answered,
        Run {
            sent: [
                gets(&[0, 1_000, 3_000, 7_000]),
                acks(&[8_500, 9_000, 11_000, 15_000]),
                cancel(23_000)
            ]
            .concat(),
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
