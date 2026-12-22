//! A retained PUT terminal lasts until the later of its upload's deadline and its end, plus
//! `serve.linger_us`. A frame of the upload that arrives inside that window draws the terminal again; the
//! same frame after the window draws one PUT ERROR `UnknownOutcome`, and the owner acquires nothing for it.
//!
//! The module documentation of `net::frame` states the window: the owner keeps a PUT's retained outcome for
//! its configured linger after the request's deadline or end. The documentation of `Status::UnknownOutcome`
//! states the answer after it: the owner holds no evidence of the outcome and starts no work.
//!
//! One upload over the PUT scene begins with a wait of `SHORT_MS`. In `episode` it reaches a terminal well
//! before that deadline: either its one fragment publishes and the owner sends the PUT RESULT, or a CANCEL
//! ends it with `Cancelled`. The client then resends one frame of the upload three times: the PREPARE of the
//! published upload, the CANCEL of the cancelled one. The first resend follows the terminal at once. The
//! second waits until the deadline has passed and half the linger with it, which is still inside the window.
//! The third waits until the window has passed. Each resend is a new frame under the session's next sequence
//! number with the same request, key, serial and lengths.
//!
//! The scene's clock is its turn count: the owner polls at `turn * TURN_US`. Each episode records the turn
//! before and after each step, so the window's bounds are computed from what the scene did: the window ends
//! no earlier than `SHORT_MS` plus the linger after the turn before the BEGIN, and no later than the linger
//! after the later of the terminal's turn and `SHORT_MS` after the BEGIN's answer.
//!
//! The controls run the same steps and the same waits over an upload whose wait is `LONG_MS`: the third
//! resend is then still inside the window, and it draws the terminal.
//!
//! The overdue episode covers the other bound of the window, the end. Its upload begins with a wait of
//! `SHORT_MS` and gets no further frame, and the owner is not polled again until the deadline and the linger
//! after the deadline have both passed. The owner's next poll ends the upload `TimedOut`, so the window lasts
//! the linger after that poll and not after the deadline. The PREPARE is then resent at once, at the last turn
//! of the linger after the end, and one turn later, when the linger has run out. The first two draw `TimedOut`
//! again; the third draws one `UnknownOutcome`. None of the three admits a request or submits a write.
//!
//! Each test computes what the owner did into a plain value inside `episode` or `overdue_episode`, which
//! drops the scene before it returns, and asserts last.

use super::frame::{Header, Kind, Status};
use super::geometry::FRAGMENT_LEN;
use super::owner_tests::{OWNER, PRINCIPALS, payload};
use super::put_tests::{Scene, cancel, error, prepare, request, scene, upload_at};

/// Microseconds of the owner's clock per turn of the scene.
const TURN_US: u64 = 100;
/// The short wait of an upload, in milliseconds: its deadline is this long after its BEGIN.
const SHORT_MS: u32 = 10;
/// The long wait of an upload, in milliseconds, below the owner's longest wait.
const LONG_MS: u32 = 1_000;
/// Turns one frame gets to reach the owner and its answer to come back.
const ANSWER_TURNS: u64 = 4;
/// Turns the fragment gets to be written and published and its RESULT to come back.
const PUBLISH_TURNS: u64 = 30;

/// How the upload reaches its terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Terminal {
    /// Its one fragment publishes; the terminal is the PUT RESULT and the resent frame is the PREPARE.
    Published,
    /// A CANCEL ends it; the terminal is the PUT ERROR `Cancelled` and the resent frame is the CANCEL.
    Cancelled,
}

/// The kind and, for a PUT ERROR, the status of one PUT frame the owner sent to the client.
type Reply = (Kind, Option<Status>);

/// What one resend drew, and the scene's state around it.
#[derive(Debug)]
struct Resend {
    /// The scene's turn when the frame was sent.
    sent_turn: u64,
    /// The scene's turn when its answers had been read.
    read_turn: u64,
    /// The PUT frames the owner sent to the client.
    replies: Vec<Reply>,
    /// Whether every PUT RESULT among them names the upload's serial.
    names_upload: bool,
    /// Live requests after the answers.
    live: u32,
    /// Device writes submitted so far, after the answers.
    writes: u64,
}

/// What one episode did.
#[derive(Debug)]
struct Seen {
    /// The scene's turn before the BEGIN was sent.
    begin_turn: u64,
    /// The scene's turn once the BEGIN's answer, and for a published upload the PREPARE's, had been read.
    begun_turn: u64,
    /// The PUT frames the owner sent to the step that ended the upload: the fragment or the CANCEL.
    terminal: Vec<Reply>,
    /// The scene's turn once those frames had been read.
    ended_turn: u64,
    /// Live requests after the terminal.
    live: u32,
    /// Device writes submitted so far, after the terminal.
    writes: u64,
    /// The resend that follows the terminal at once.
    prompt: Resend,
    /// The resend after the deadline of a `SHORT_MS` wait, inside the window of such a wait.
    lingering: Resend,
    /// The resend after the window of a `SHORT_MS` wait.
    late: Resend,
}

#[unit_fixture]
/// The PUT frames the owner sent to peer 1, read off the link.
fn replies(scene: &mut Scene<'_, '_>) -> (Vec<Reply>, Vec<u64>) {
    let frames = scene.replies(1);
    let results = frames
        .iter()
        .filter(|frame| frame.kind == Kind::PutResult)
        .map(|frame| frame.allocation)
        .collect();
    let replies = frames
        .iter()
        .map(|frame| (frame.kind, error(frame)))
        .collect();
    (replies, results)
}

#[unit_fixture]
/// Sends `header` from peer 1, gives the owner `ANSWER_TURNS` turns, and reads what it answered.
fn resend(scene: &mut Scene<'_, '_>, header: &Header, serial: u64) -> Resend {
    resend_within(scene, header, serial, ANSWER_TURNS)
}

#[unit_fixture]
/// Sends `header` from peer 1, gives the owner `turns` turns, and reads what it answered. The owner's poll of
/// the turn the frame is sent in takes the frame, so with one turn the owner looks the request up at
/// `sent_turn` and at no later turn.
fn resend_within(scene: &mut Scene<'_, '_>, header: &Header, serial: u64, turns: u64) -> Resend {
    let sent_turn = scene.turn;
    scene.inject(1, header);
    scene.turns(turns);
    let (replies, results) = replies(scene);
    Resend {
        sent_turn,
        read_turn: scene.turn,
        replies,
        names_upload: results.iter().all(|&named| named == serial),
        live: scene.live(),
        writes: scene.owner.volume_report().writes_submitted,
    }
}

#[unit_fixture]
/// Runs one upload whose BEGIN waits `wait_ms` to the terminal `terminal` names, then resends its frame at
/// once, after the deadline of a `SHORT_MS` wait, and after the window of a `SHORT_MS` wait.
fn episode(terminal: Terminal, wait_ms: u32) -> Seen {
    let linger_turns = OWNER.serve.linger_us / TURN_US;
    let short_turns = u64::from(SHORT_MS) * 1_000 / TURN_US;
    let mut seen = None;
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let object = payload(FRAGMENT_LEN as usize, 23);
        let begin_turn = scene.turn;
        let (serial, ended) = match terminal {
            Terminal::Published => {
                let (_, serial) = upload_at(&mut scene, at, &object, wait_ms);
                let begun_turn = scene.turn;
                let (header, body) = scene.fragment(at, serial, &object, 0);
                scene.inject_edited(1, &header, &body, |_| {});
                scene.turns(PUBLISH_TURNS);
                (serial, (begun_turn, replies(&mut scene).0))
            }
            Terminal::Cancelled => {
                let begin = scene.frame(1, Kind::PutBegin, at, 5, |header| {
                    header.remaining_ms = wait_ms
                });
                let serial = scene.one(1, &begin).allocation;
                let begun_turn = scene.turn;
                let stop = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
                scene.inject(1, &stop);
                scene.turns(ANSWER_TURNS);
                (serial, (begun_turn, replies(&mut scene).0))
            }
        };
        let (begun_turn, terminal_replies) = ended;
        let ended_turn = scene.turn;
        let live = scene.live();
        let writes = scene.owner.volume_report().writes_submitted;
        // The frame the client resends: the same request, key, serial and lengths each time.
        let again = |scene: &mut Scene<'_, '_>| match terminal {
            Terminal::Published => scene.frame(
                1,
                Kind::PutPrepare,
                at,
                5,
                prepare(serial, object.len() as u32, 60_000),
            ),
            Terminal::Cancelled => scene.frame(1, Kind::PutCancel, at, 5, cancel(serial)),
        };
        let header = again(&mut scene);
        let prompt = resend(&mut scene, &header, serial);
        // Past the deadline of a `SHORT_MS` wait by half the linger.
        let lingering_turn = begun_turn + short_turns + linger_turns / 2;
        scene.turns(lingering_turn.saturating_sub(scene.turn));
        let header = again(&mut scene);
        let lingering = resend(&mut scene, &header, serial);
        // Past the window of a `SHORT_MS` wait: the linger after the later of the terminal and the deadline.
        let late_turn = ended_turn.max(begun_turn + short_turns) + linger_turns + 1;
        scene.turns(late_turn.saturating_sub(scene.turn));
        let header = again(&mut scene);
        let late = resend(&mut scene, &header, serial);
        seen = Some(Seen {
            begin_turn,
            begun_turn,
            terminal: terminal_replies,
            ended_turn,
            live,
            writes,
            prompt,
            lingering,
            late,
        });
    });
    seen.expect("the scene ran the episode")
}

#[unit_fixture]
/// The premises of an episode whose upload waits `wait_ms`: the upload ended with `terminal` before its
/// deadline, and the first two resends were answered inside the window.
fn premises(seen: &Seen, terminal: Reply, wait_ms: u32) {
    let linger_turns = OWNER.serve.linger_us / TURN_US;
    let short_turns = u64::from(SHORT_MS) * 1_000 / TURN_US;
    let wait_turns = u64::from(wait_ms) * 1_000 / TURN_US;
    let terminals: Vec<_> = seen
        .terminal
        .iter()
        .filter(|reply| matches!(reply.0, Kind::PutResult | Kind::PutError))
        .collect();
    assert_eq!(
        terminals,
        [&terminal],
        "premise: the upload ended with its one terminal: {seen:?}"
    );
    assert_eq!(
        seen.live, 0,
        "premise: the ended upload is not live: {seen:?}"
    );
    assert!(
        seen.ended_turn < seen.begin_turn + wait_turns,
        "premise: the upload ended before its deadline: {seen:?}"
    );
    // The window lasts at least until the wait plus the linger after the turn before the BEGIN.
    let window_from = seen.begin_turn + wait_turns + linger_turns;
    assert!(
        seen.prompt.read_turn < window_from && seen.lingering.read_turn < window_from,
        "premise: the first two resends were answered inside the window: {seen:?}"
    );
    assert!(
        seen.lingering.sent_turn >= seen.begun_turn + short_turns,
        "premise: the second resend left after the deadline of a {SHORT_MS} ms wait: {seen:?}"
    );
    // The window of a `SHORT_MS` wait ends at the latest the linger after the later of the terminal's turn
    // and the deadline counted from the BEGIN's answer.
    assert!(
        seen.late.sent_turn > seen.ended_turn.max(seen.begun_turn + short_turns) + linger_turns,
        "premise: the third resend left after the window of a {SHORT_MS} ms wait: {seen:?}"
    );
}

#[unit_fixture]
/// What both resends inside the window show: each draws the terminal again and nothing else, with no live
/// request and no further write.
fn inside_the_window_the_terminal_replays(seen: &Seen, terminal: Reply) {
    for (resend, when) in [
        (&seen.prompt, "at once"),
        (&seen.lingering, "after the deadline"),
    ] {
        assert_eq!(
            (resend.replies.as_slice(), resend.names_upload),
            ([terminal].as_slice(), true),
            "the frame resent {when}, inside the window, draws the terminal again: {seen:?}"
        );
        assert_eq!(
            (resend.live, resend.writes),
            (0, seen.writes),
            "the replay {when} admits no request and writes nothing: {seen:?}"
        );
    }
}

#[unit_fixture]
/// What an upload of a `SHORT_MS` wait that ended with `terminal` shows: inside the window the terminal
/// replays; after it the same frame draws one `UnknownOutcome`, no terminal, no live request
/// and no further write.
fn the_terminal_replays_only_inside_its_window(seen: &Seen, terminal: Reply) {
    premises(seen, terminal, SHORT_MS);
    inside_the_window_the_terminal_replays(seen, terminal);
    assert_eq!(
        seen.late.replies,
        [(Kind::PutError, Some(Status::UnknownOutcome))],
        "the frame resent after the window draws one PUT ERROR UnknownOutcome and not the terminal: {seen:?}"
    );
    assert_eq!(
        (seen.late.live, seen.late.writes),
        (0, seen.writes),
        "the frame after the window admits no request and writes nothing: {seen:?}"
    );
}

/// A published upload's PREPARE draws the PUT RESULT again inside the window and `UnknownOutcome` after it.
#[test]
fn a_prepare_resent_after_the_window_of_a_published_upload_draws_unknown_outcome_not_the_result() {
    let seen = episode(Terminal::Published, SHORT_MS);
    the_terminal_replays_only_inside_its_window(&seen, (Kind::PutResult, None));
}

/// A cancelled upload's CANCEL draws `Cancelled` again inside the window and `UnknownOutcome` after it.
#[test]
fn a_cancel_resent_after_the_window_of_a_cancelled_upload_draws_unknown_outcome_not_cancelled() {
    let seen = episode(Terminal::Cancelled, SHORT_MS);
    the_terminal_replays_only_inside_its_window(&seen, (Kind::PutError, Some(Status::Cancelled)));
}

#[unit_fixture]
/// What an upload of a `LONG_MS` wait that ended with `terminal` shows: all three resends, sent at the same
/// turns as those of a `SHORT_MS` wait, are inside the window and draw the terminal again.
fn every_resend_inside_the_window_replays(seen: &Seen, terminal: Reply) {
    premises(seen, terminal, LONG_MS);
    let window_from =
        seen.begin_turn + (u64::from(LONG_MS) * 1_000 + OWNER.serve.linger_us) / TURN_US;
    assert!(
        seen.late.read_turn < window_from,
        "premise: the third resend was answered inside the window of a {LONG_MS} ms wait: {seen:?}"
    );
    inside_the_window_the_terminal_replays(seen, terminal);
    assert_eq!(
        (seen.late.replies.as_slice(), seen.late.names_upload),
        ([terminal].as_slice(), true),
        "the third resend, still inside the window, draws the terminal again: {seen:?}"
    );
    assert_eq!(
        (seen.late.live, seen.late.writes),
        (0, seen.writes),
        "the replay admits no request and writes nothing: {seen:?}"
    );
}

/// The control for the published upload: under a wait that keeps the window open, the PREPARE resent at the
/// third resend's turn draws the PUT RESULT.
#[test]
fn a_prepare_resent_at_the_same_turns_inside_a_longer_window_draws_the_result_each_time() {
    let seen = episode(Terminal::Published, LONG_MS);
    every_resend_inside_the_window_replays(&seen, (Kind::PutResult, None));
}

/// The control for the cancelled upload: under a wait that keeps the window open, the CANCEL resent at the
/// third resend's turn draws `Cancelled`.
#[test]
fn a_cancel_resent_at_the_same_turns_inside_a_longer_window_draws_cancelled_each_time() {
    let seen = episode(Terminal::Cancelled, LONG_MS);
    every_resend_inside_the_window_replays(&seen, (Kind::PutError, Some(Status::Cancelled)));
}

/// What an upload showed whose deadline ended it at a poll that came after the deadline and the linger after it.
#[derive(Debug)]
struct Overdue {
    /// The scene's turn once the BEGIN's answer had been read; the deadline is at most `SHORT_MS` after it.
    begun_turn: u64,
    /// The turn of the owner's first poll after the wait, which ended the upload.
    ended_turn: u64,
    /// The PUT frames the owner sent to end the upload.
    terminal: Vec<Reply>,
    /// Live requests after the terminal.
    live: u32,
    /// Device writes submitted so far, after the terminal.
    writes: u64,
    /// The resend that follows the terminal at once.
    prompt: Resend,
    /// The resend sent and answered at the last turn of the linger after the end.
    lingering: Resend,
    /// The resend sent at the first turn after the linger after the end.
    late: Resend,
}

#[unit_fixture]
/// Begins an upload that waits `SHORT_MS` and sends it nothing more. The owner is not polled again until the
/// deadline and the linger after the deadline have both passed, and its next poll ends the upload `TimedOut`.
/// The PREPARE of the upload is then resent three times: at once, at the last turn before the linger after
/// that poll runs out, and at the turn it runs out. The second resend gets one turn, so the owner looks it up
/// at that last turn alone.
fn overdue_episode() -> Overdue {
    let linger_turns = OWNER.serve.linger_us / TURN_US;
    let short_turns = u64::from(SHORT_MS) * 1_000 / TURN_US;
    let mut seen = None;
    scene(&PRINCIPALS, |mut scene| {
        let at = request(1, 1);
        let begin = scene.frame(1, Kind::PutBegin, at, 5, |header| {
            header.remaining_ms = SHORT_MS
        });
        let serial = scene.one(1, &begin).allocation;
        let begun_turn = scene.turn;
        // The owner's clock is the scene's turn, so the turns added here pass with no poll.
        scene.turn += short_turns + linger_turns + 100;
        let ended_turn = scene.turn;
        scene.turns(ANSWER_TURNS);
        let terminal = replies(&mut scene).0;
        let live = scene.live();
        let writes = scene.owner.volume_report().writes_submitted;
        let again = |scene: &mut Scene<'_, '_>| {
            scene.frame(
                1,
                Kind::PutPrepare,
                at,
                5,
                prepare(serial, FRAGMENT_LEN, 60_000),
            )
        };
        let header = again(&mut scene);
        let prompt = resend(&mut scene, &header, serial);
        // The retained terminal expires the linger after the poll that ended the upload: the poll one turn
        // before that is the last that still holds it.
        let expiry_turn = ended_turn + linger_turns;
        scene.turns((expiry_turn - 1).saturating_sub(scene.turn));
        let header = again(&mut scene);
        let lingering = resend_within(&mut scene, &header, serial, 1);
        let header = again(&mut scene);
        let late = resend(&mut scene, &header, serial);
        seen = Some(Overdue {
            begun_turn,
            ended_turn,
            terminal,
            live,
            writes,
            prompt,
            lingering,
            late,
        });
    });
    seen.expect("the scene ran the episode")
}

/// An upload that ends after its deadline keeps its terminal for the linger after its end, not after its
/// deadline. The upload times out at a poll that comes after the deadline and the linger after the deadline,
/// so a window counted from the deadline is over before the terminal exists. The PREPARE resent at once and at
/// the last turn of the linger after the end draws `TimedOut` again; resent one turn later, when that linger
/// has passed, it draws one `UnknownOutcome`. No resend admits a request or submits a device write.
#[test]
fn an_upload_timed_out_after_its_deadline_replays_its_terminal_for_the_linger_after_its_end() {
    let seen = overdue_episode();
    let linger_turns = OWNER.serve.linger_us / TURN_US;
    let short_turns = u64::from(SHORT_MS) * 1_000 / TURN_US;
    let timed_out = (Kind::PutError, Some(Status::TimedOut));
    assert_eq!(
        (seen.terminal.as_slice(), seen.live),
        ([timed_out].as_slice(), 0),
        "premise: the deadline ended the upload with one PUT ERROR TimedOut: {seen:?}"
    );
    assert!(
        seen.ended_turn > seen.begun_turn + short_turns + linger_turns,
        "premise: the upload ended after its deadline and the linger after the deadline: {seen:?}"
    );
    let expiry_turn = seen.ended_turn + linger_turns;
    assert_eq!(
        (
            seen.lingering.sent_turn,
            seen.lingering.read_turn,
            seen.late.sent_turn
        ),
        (expiry_turn - 1, expiry_turn, expiry_turn),
        "premise: the second resend left at the last turn of the linger after the end and had that one turn, and the third left at the turn the linger ran out: {seen:?}"
    );
    for (resend, when) in [
        (&seen.prompt, "at once"),
        (
            &seen.lingering,
            "at the last turn of the linger after the end",
        ),
    ] {
        assert_eq!(
            resend.replies,
            [timed_out],
            "the PREPARE resent {when} draws the terminal again: {seen:?}"
        );
    }
    assert_eq!(
        seen.late.replies,
        [(Kind::PutError, Some(Status::UnknownOutcome))],
        "the PREPARE resent after the linger after the end draws one PUT ERROR UnknownOutcome: {seen:?}"
    );
    for (resend, when) in [
        (&seen.prompt, "at once"),
        (
            &seen.lingering,
            "at the last turn of the linger after the end",
        ),
        (&seen.late, "after the linger after the end"),
    ] {
        assert_eq!(
            (resend.live, resend.writes),
            (0, seen.writes),
            "the PREPARE resent {when} admits no request and writes nothing: {seen:?}"
        );
    }
}
