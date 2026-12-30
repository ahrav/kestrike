//! A GET parked behind a fill of its key waits for the fill while its owner
//! answers, end to end: one owner and its two clients over the scene's
//! simulated link and scripted clock, client 0 uploading the object and
//! client 1 reading it.
//!
//! Three cases, each with a planted break that fails it: a slow fill, which
//! the reader waits out; a prompt fill, the control, in which the owner
//! answers no GET frame of a request it does not hold parked; and an owner
//! that stops answering one GET, which then ends by its reader's own wait
//! `attempts` resends and one wait behind its last answer. Further cases
//! hold the owner's rule for its answers; the one queued answer a request
//! holds under a ring that drains slower than a resend round, and under a
//! pacer of one token; the frames a parked GET costs each end, read from
//! both ends' counters; an answer the link carries twice; the owner's
//! allocations while it answers; a reader that takes no PARKED frame; an
//! owner that drains under a follower; a reader whose parked GETs fill
//! two places of the peer's share of four requests while two draining
//! records hold the other two; a peer's miss and hit beside its parked GETs
//! under a pacer that frees no more tokens than their answers take; a
//! wake whose acquisition unwinds; and an unwind outside an acquisition.

use crate::net::adapters::{FRAGMENT, upload};
use crate::net::datagram::PeerId;
use crate::net::fetch::{Decider, FetchConfig, Outcome};
use crate::net::frame::{Header, Kind, Status, parse};
use crate::net::owner::{DrainStage, OwnerConfig, OwnerReport};
use crate::net::owner_tenure_tests::token;
use crate::net::owner_tests::{FOUR_SLOTS, OWNER, PRINCIPALS, client_config, key, payload};
use crate::net::owner_view::tenure_of;
use crate::net::ownership::{ActivatedEpoch, Tenure};
use crate::net::parked::{PLANT, Plant};
use crate::net::put_tests::{Scene, request, scene_built};
use crate::net::serve::ServeConfig;
use crate::net::upload::UploadOutcome;
use crate::sim::round::Actor;
use crate::storage::owner_fixture::{INTERPOSE_BEFORE_RETAIN, last_read};
use crate::storage::{Crc32c, RefusalReason, SubmitRefusal};

use super::reads::pending_reads;
use super::{NAME, finish_upload, get, open_upload, parked, scene, scene_with, uploaded};

/// Microseconds of the scene's clock one turn takes.
const TURN_US: u64 = 100;

/// The wait each reading GET names, far behind every ladder the cases run.
const WAIT_US: u64 = 30_000_000;

/// The length of a fetch ladder under `fetch`, in microseconds: the waits
/// ahead of each of its `attempts` resends and the wait behind the last,
/// `retry_us × Σ(i = 0..attempts) 2^min(i, 3)`.
fn ladder_us(fetch: &FetchConfig) -> u64 {
    (0..=fetch.attempts)
        .map(|resend| fetch.retry_us << resend.min(3))
        .sum()
}

/// The capped retry wait of a fetch ladder under `fetch`, in microseconds:
/// the wait from its fourth resend on, `retry_us × 2^3`.
fn capped_us(fetch: &FetchConfig) -> u64 {
    fetch.retry_us << 3
}

/// A healthy owner whose fill publishes behind the end of the reader's
/// ladder and ahead of its deadline: the GET parks, the fill stays open for
/// a ladder and a tenth of one from the GET's admission, and the GET then
/// ends `Complete` with the published bytes, its reader having sent no
/// CANCEL and the fill's end having woken the one follower.
fn a_slow_fill() {
    scene(&PRINCIPALS, |mut scene| {
        let (put, object) = open_upload(&mut scene);
        let id = get(&mut scene, 1, WAIT_US);
        let ladder = ladder_us(&client_config(1).fetch);
        let mut wire = Wire::default();
        for turn in 0..(ladder + ladder / 10) / TURN_US {
            turn_watched(&mut scene, &mut wire, |_| false);
            if turn == 10 {
                assert_eq!(parked(&scene), 1, "premise: the GET parked");
            }
        }
        finish_upload(&mut scene, put, &object);
        let bytes = read_out(&mut scene, &mut wire, id);
        assert_eq!(
            uploaded(&mut scene, put),
            Some(UploadOutcome::Published),
            "premise: the owner is healthy and its fill publishes"
        );
        let outcome = scene.clients[1].outcome(id);
        let cancels = wire.cancels.len();
        assert!(
            outcome == Some(Outcome::Complete) && bytes == object && cancels == 0,
            "a get parked behind a slow fill waits for it: {outcome:?} with {} of {} bytes, and {cancels} CANCEL sent",
            bytes.len(),
            object.len()
        );
        assert_eq!(
            scene.owner.report().parked.woke,
            1,
            "the fill's end woke the one follower"
        );
    });
}

#[test]
fn a_get_parked_behind_a_slow_fill_completes_with_its_bytes_and_sends_no_cancel() {
    a_slow_fill();
}

/// The planted owner queues no answer, so the reader's ladder runs out on a
/// healthy owner and the slow fill's case fails.
#[test]
#[should_panic(expected = "waits for it: Some(Failed(OwnerUnavailable)) with 0 of 16384 bytes")]
fn negative_control_an_owner_that_queues_no_answer_fails_the_slow_fill() {
    PLANT.with(|plant| plant.set(Plant::NoAnswer));
    a_slow_fill();
}

/// What a case reads off client 1's link, with the helper's cursor over
/// the owner's sequences (`seen`) and one fault a case may set (`twice`).
#[derive(Default)]
struct Wire {
    /// The CANCEL frames client 1 sent: the request and the status of each.
    cancels: Vec<(u64, u16)>,
    /// The PARKED frames the owner sent toward client 1 that the link kept,
    /// in send order: the turn's time and the request each names.
    answers: Vec<(u64, u64)>,
    /// PARKED frames the link lost.
    lost: u32,
    /// The highest session sequence among the PARKED frames counted.
    seen: u64,
    /// Whether the link carries each PARKED frame it keeps a second time.
    twice: bool,
}

/// One turn that polls both clients before the owner. It adds to `wire` the
/// CANCEL frames client 1 sent in the turn, the datagrams its poll queued
/// toward the owner behind those already in flight, and the PARKED frames
/// the owner sent toward client 1, and takes off the link each frame toward
/// client 1 that `lose` names.
fn turn_watched(scene: &mut Scene<'_, '_>, wire: &mut Wire, lose: impl Fn(&Header) -> bool) {
    let crc = Crc32c::detect();
    let now = scene.turn * TURN_US;
    let Wire {
        cancels,
        answers,
        lost,
        seen,
        twice,
    } = wire;
    scene.turn_then(
        &mut [
            (Actor::Client(0), &mut |clients, _, now| {
                let _ = clients[0].poll(now);
            }),
            (Actor::Client(1), &mut |clients, nets, now| {
                let in_flight = nets[1].borrow().pending(1);
                let _ = clients[1].poll(now);
                let mut at = 0;
                nets[1].borrow_mut().retain(1, |bytes| {
                    if let Ok(frame) = parse(crc, bytes, false)
                        && frame.header().kind == Kind::Cancel
                        && at >= in_flight
                    {
                        cancels.push((frame.header().request, frame.header().status));
                    }
                    at += 1;
                    true
                });
            }),
        ],
        &mut |_, nets| {
            let mut copies = Vec::new();
            nets[1].borrow_mut().retain(0, |bytes| {
                let Ok(frame) = parse(crc, bytes, false) else {
                    return true;
                };
                let header = frame.header();
                let keep = !lose(&header);
                // A frame the reader has yet to take stays on the link over a turn, so each counts once, by its sequence.
                if header.kind == Kind::Parked && header.sequence > *seen {
                    *seen = header.sequence;
                    if keep {
                        answers.push((now, header.request));
                        if *twice {
                            copies.push(bytes.to_vec());
                        }
                    } else {
                        *lost += 1;
                    }
                }
                keep
            });
            for copy in copies {
                nets[1].borrow_mut().inject(0, &copy);
            }
        },
    );
}

/// The scene's assembly leaves each client a GET of an absent key that the
/// owner never took. Forty turns let each resend it once and end `Missing`,
/// so a case that counts GET frames counts its own alone.
fn settle(scene: &mut Scene<'_, '_>) {
    super::drive(scene, 40);
}

/// Turns until client 1's GET `id` decides, 2,000 at most, and returns the
/// bytes it handed out.
fn read_out(
    scene: &mut Scene<'_, '_>,
    wire: &mut Wire,
    id: crate::net::requests::RequestId,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    for _ in 0..2_000 {
        if scene.clients[1].outcome(id).is_some() {
            break;
        }
        turn_watched(scene, wire, |_| false);
        while let Some(fragment) = scene.clients[1].take(id) {
            bytes.extend_from_slice(fragment.bytes());
        }
    }
    bytes
}

/// The control, a prompt fill: the fill publishes about a millisecond
/// behind the GET's admission, ahead of the reader's first resend. The link
/// then loses the transfer's START and DATA toward the reader until the
/// owner took two duplicates of the GET, a request it holds bound to a read
/// and no longer parked. The GET ends `Complete` with the published bytes,
/// and the owner's answers stand at the one it sent for the GET's first
/// frame, while it held the request parked.
fn a_prompt_fill() {
    scene(&PRINCIPALS, |mut scene| {
        let (put, object) = open_upload(&mut scene);
        settle(&mut scene);
        let resends = scene.clients[1].fetch_report().get_retries;
        let id = get(&mut scene, 1, WAIT_US);
        let request = scene.clients[1].get_wire(id).expect("a live request");
        let mut wire = Wire::default();
        for _ in 0..10 {
            turn_watched(&mut scene, &mut wire, |_| false);
        }
        assert_eq!(parked(&scene), 1, "premise: the GET parked");
        finish_upload(&mut scene, put, &object);
        let transfer = |header: &Header| header.request == request && header.kind == Kind::Data;
        for _ in 0..200 {
            if parked(&scene) == 0 {
                break;
            }
            turn_watched(&mut scene, &mut wire, transfer);
        }
        let woke = scene.owner.report().parked;
        let duplicates = scene.owner.serve_report().duplicates;
        assert_eq!(
            (
                woke.woke,
                scene.clients[1].fetch_report().get_retries - resends
            ),
            (1, 0),
            "premise: the fill published and woke the GET ahead of its first resend"
        );
        for _ in 0..400 {
            if scene.owner.serve_report().duplicates >= duplicates + 2 {
                break;
            }
            turn_watched(&mut scene, &mut wire, transfer);
        }
        assert_eq!(
            scene.owner.serve_report().duplicates,
            duplicates + 2,
            "premise: the owner took two duplicates of the GET behind its wake"
        );
        let bytes = read_out(&mut scene, &mut wire, id);
        assert_eq!(
            (scene.clients[1].outcome(id), bytes == object),
            (Some(Outcome::Complete), true),
            "the prompt fill's GET completes with the published bytes"
        );
        let answers = scene.owner.report().parked;
        assert!(
            (answers.answers, answers.answers_dropped) == (woke.answers, 0)
                && wire.answers.len() == 1
                && wire.answers[0].1 == request,
            "the owner answered no GET frame of a request it did not hold parked: {} answers at the wake and {} at the end, on the wire {:?}",
            woke.answers,
            answers.answers,
            wire.answers
        );
    });
}

#[test]
fn a_get_behind_a_prompt_fill_completes_and_draws_no_answer_once_it_reads() {
    a_prompt_fill();
}

/// The planted owner answers every duplicate GET of a live request, so the
/// two duplicates behind the wake draw PARKED frames and the control fails.
#[test]
#[should_panic(expected = "did not hold parked: 1 answers at the wake and 3 at the end")]
fn negative_control_an_owner_that_answers_every_duplicate_fails_the_prompt_fill() {
    PLANT.with(|plant| plant.set(Plant::AnswerEvery));
    a_prompt_fill();
}

/// An owner that stops answering one of two GETs parked side by side: both
/// resend past their fourth resend with every frame answered, and from the
/// cut on the link loses each PARKED frame that names the first GET, while
/// the second goes on drawing its answers. The first GET ends
/// `OwnerUnavailable` by its reader's own wait, `attempts` resends and the
/// wait behind the last of them behind its last answer, each of the
/// capped length its wait had reached. The second GET waits on, and ends
/// only when the owner loses its volume and says so: an answering owner's
/// own `OwnerUnavailable`, which the reader records as the owner's. The
/// request driver gives a terminal an endpoint exactly where the decider is
/// the owner, so the first ending carries none and the second carries one.
fn a_silent_owner() {
    scene(&PRINCIPALS, |mut scene| {
        let (put, object) = open_upload(&mut scene);
        let silent = get(&mut scene, 1, WAIT_US);
        let answered = get(&mut scene, 1, WAIT_US);
        let silent_wire = scene.clients[1].get_wire(silent).expect("a live request");
        let fetch = client_config(1).fetch;
        let capped = fetch.retry_us << 3;
        let mut wire = Wire::default();
        for _ in 0..5 * capped / TURN_US {
            turn_watched(&mut scene, &mut wire, |_| false);
        }
        assert_eq!(parked(&scene), 2, "premise: both GETs parked");
        let of_silent: Vec<u64> = (wire.answers.iter())
            .filter(|(_, request)| *request == silent_wire)
            .map(|(at, _)| *at)
            .collect();
        assert!(
            of_silent.len() > 4,
            "premise: the first GET's last answer came behind its fourth resend, at the capped wait: {of_silent:?}"
        );
        let last = of_silent[of_silent.len() - 1];
        let ladder = capped * (u64::from(fetch.attempts) + 1);
        let cut = wire.answers.len();
        let lose = |header: &Header| header.kind == Kind::Parked && header.request == silent_wire;
        while scene.turn * TURN_US <= last + ladder && scene.clients[1].outcome(silent).is_none() {
            turn_watched(&mut scene, &mut wire, lose);
        }
        let kept = &wire.answers[cut..];
        assert!(
            wire.lost > 0
                && !kept.is_empty()
                && kept.iter().all(|(_, request)| *request != silent_wire),
            "premise: from the cut on the link lost the first GET's answers and kept the second's alone: {} lost, kept {kept:?}",
            wire.lost
        );
        let ended = (scene.clients[1].terminal(silent))
            .map(|ended| (ended.outcome, ended.decided_by, ended.decided_us - last));
        assert!(
            matches!(
                ended,
                Some((Outcome::Failed(Status::OwnerUnavailable), Decider::Wait, behind))
                    if behind > ladder - capped && behind <= ladder
            ),
            "a get whose owner stops answering ends by its reader's own wait one ladder behind its last answer: {ended:?} against a ladder of {ladder}"
        );
        assert_eq!(
            wire.lost, fetch.attempts,
            "premise: the link lost the answer to each resend of the first GET's last ladder"
        );
        assert_eq!(
            scene.clients[1].outcome(answered),
            None,
            "the answered GET waits on"
        );
        scene.control.refuse_next(SubmitRefusal {
            reason: RefusalReason::DeviceGone,
            code: None,
        });
        finish_upload(&mut scene, put, &object);
        let _ = read_out(&mut scene, &mut wire, answered);
        let own =
            (scene.clients[1].terminal(answered)).map(|ended| (ended.outcome, ended.decided_by));
        assert_eq!(
            own,
            Some((Outcome::Failed(Status::OwnerUnavailable), Decider::Owner)),
            "an answering owner's own status names the owner as its decider"
        );
        assert_eq!(
            wire.cancels,
            [(silent_wire, Status::TimedOut as u16)],
            "the reader cancelled the first GET alone, as timed out"
        );
    });
}

#[test]
fn a_get_whose_owner_stops_answering_ends_owner_unavailable_by_its_own_wait() {
    a_silent_owner();
}

/// The planted reader restarts the first GET's count on the PARKED frames
/// that name the second, so the first GET outlasts its ladder and the case
/// fails.
#[test]
#[should_panic(expected = "one ladder behind its last answer: None against a ladder of 744000")]
fn negative_control_a_reader_that_restarts_on_another_requests_frame_fails_the_silent_owner() {
    PLANT.with(|plant| plant.set(Plant::AnswerRestartsAll));
    a_silent_owner();
}

/// Whether `header` is the PARKED frame that names `request` for key
/// [`NAME`]. The scene parsed the frame, which holds every other field of a
/// PARKED frame to zero.
fn answers(header: &Header, request: u64) -> bool {
    header.kind == Kind::Parked && header.request == request && header.key == key(NAME)
}

/// `turns` turns, with every frame the owner sent toward client 1 in them
/// taken off the link after each.
fn sent_in(scene: &mut Scene<'_, '_>, turns: u64) -> Vec<Header> {
    let mut sent = Vec::new();
    for _ in 0..turns {
        super::drive(scene, 1);
        sent.extend(scene.sent(1));
    }
    sent
}

/// The GET frames here are the test's own, injected on client 1's link
/// under its session, so each frame the owner takes is counted, under a
/// reply ring of two entries.
///
/// The owner answers each GET frame it takes for a request it holds parked,
/// the first and every duplicate, with one PARKED frame at most. Four
/// duplicates in one receive step share one queued answer: the first
/// queues it and the other three find it queued. A GET frame of the parked
/// request under another fingerprint is refused `ConflictingRequest` and
/// draws no answer; two of them fill the ring, which then drops the answer
/// of the duplicate behind them with the count and ends nothing. A GET
/// frame of a request bound to a read draws its transfer and no answer. In
/// one receive step that brings a GET frame, the request's CANCEL and a
/// further GET frame, the first draws an answer that the CANCEL clears off
/// the ring, and the last, of a request that ended while its follower still
/// stands in the parked table, draws none. Every GET frame of the parked
/// request counts once, as a queued, a shared or a dropped answer.
fn the_owners_rule() {
    let config = OwnerConfig {
        serve: ServeConfig {
            replies: 2,
            ..OWNER.serve
        },
        ..OWNER
    };
    crate::net::put_tests::scene_with(config, &PRINCIPALS, |mut scene| {
        let _open = open_upload(&mut scene);
        let at = own_request(&mut scene);
        for frame in 0..4 {
            let get = scene.get(1, at, NAME);
            scene.inject(1, &get);
            let sent = sent_in(&mut scene, 2);
            assert!(
                sent.len() == 1 && answers(&sent[0], at),
                "GET frame {frame} of the parked request draws one PARKED frame and nothing else: {sent:?}"
            );
        }
        assert_eq!(parked(&scene), 1, "the request stays parked");
        let before = scene.owner.report();
        for _ in 0..4 {
            let get = scene.get(1, at, NAME);
            scene.inject(1, &get);
        }
        let sent = sent_in(&mut scene, 1);
        assert_eq!(
            counts(&scene, &before),
            (1, 3, 0, 4),
            "four duplicates in one receive step: one queues the answer and three find it queued"
        );
        let sent = [sent, sent_in(&mut scene, 2)].concat();
        assert!(
            sent.len() == 1 && answers(&sent[0], at),
            "the four duplicates draw one PARKED frame: {sent:?}"
        );
        let (before, dropped) = (
            scene.owner.report(),
            scene.owner.serve_report().dropped_replies,
        );
        for other in [1, 2, 0] {
            let get = scene.get(1, at, NAME);
            let body_len = get.body_len - other;
            scene.inject(1, &Header { body_len, ..get });
        }
        let sent = [sent_in(&mut scene, 1), sent_in(&mut scene, 2)].concat();
        assert!(
            counts(&scene, &before) == (0, 0, 1, 3)
                && scene.owner.serve_report().dropped_replies == dropped + 1
                && sent.len() == 2
                && (sent.iter()).all(|sent| {
                    sent.kind == Kind::Error
                        && sent.request == at
                        && sent.status == Status::ConflictingRequest as u16
                }),
            "two GET frames under another fingerprint draw their refusals and no answer, and the full ring drops the answer of the duplicate behind them: {sent:?}, {:?}",
            counts(&scene, &before)
        );
        assert_eq!(
            parked(&scene),
            1,
            "a refusal and a dropped answer end nothing"
        );
        let get = scene.get(1, at, NAME);
        scene.inject(1, &get);
        let sent = sent_in(&mut scene, 2);
        assert!(
            sent.len() == 1 && answers(&sent[0], at),
            "a GET frame behind the drop draws its answer: {sent:?}"
        );
        let hit = request(0, 1);
        for frame in 0..2 {
            let get = scene.get(1, hit, 1);
            scene.inject(1, &get);
            let sent = sent_in(&mut scene, 2);
            assert!(
                (sent.iter()).any(|sent| sent.kind == Kind::Data)
                    && (sent.iter()).all(|sent| {
                        sent.request == hit && !matches!(sent.kind, Kind::Parked | Kind::Error)
                    }),
                "GET frame {frame} of a request bound to a read draws its transfer, no PARKED frame and no ERROR: {sent:?}"
            );
        }
        let before = scene.owner.report();
        let first = scene.get(1, at, NAME);
        let cancel = Header {
            kind: Kind::Cancel,
            status: Status::Cancelled as u16,
            metadata_len: 0,
            body_len: 0,
            grant: 0,
            remaining_ms: 0,
            ..scene.get(1, at, NAME)
        };
        let last = scene.get(1, at, NAME);
        for frame in [&first, &cancel, &last] {
            scene.inject(1, frame);
        }
        let sent = sent_in(&mut scene, 3);
        let detached = scene.owner.report().parked.detached - before.parked.detached;
        assert!(
            sent.iter().all(|sent| sent.kind != Kind::Parked)
                && counts(&scene, &before) == (1, 0, 0, 2)
                && detached == 1,
            "a CANCEL clears its request's queued answer, and a GET frame behind the CANCEL draws none: {sent:?}, {:?}, {detached} detached",
            counts(&scene, &before)
        );
        assert_eq!(
            parked(&scene),
            0,
            "the cancelled request's follower detached"
        );
    });
}

#[test]
fn the_owner_answers_each_get_frame_of_a_parked_request_once_and_no_other() {
    the_owners_rule();
}

/// The planted owner leaves a GET frame that found its request's answer
/// queued out of its counts, so the three counts no longer sum to the GET
/// frames it took for the parked request.
#[test]
#[should_panic(expected = "three find it queued")]
fn negative_control_an_owner_that_counts_no_shared_answer_fails_the_owners_rule() {
    PLANT.with(|plant| plant.set(Plant::SharedUncounted));
    the_owners_rule();
}

/// A GET parked for 40 capped waits behind its third resend, past its
/// ladder, with every frame answered: the reader sent its first frame,
/// three resends 1, 2 and 4 retry times apart and one resend in each
/// capped wait; the owner took each of those frames and sent one PARKED
/// frame for each, dropping none; and the reader counted each answer. From
/// the third resend on the reader's retry falls due once in each capped
/// wait, and the clean link carries consecutive answers one capped wait
/// apart. The GET is undecided behind them and then reads the published
/// bytes.
#[test]
fn a_parked_get_costs_each_end_one_frame_in_each_capped_wait() {
    scene(&PRINCIPALS, |mut scene| {
        let (put, object) = open_upload(&mut scene);
        settle(&mut scene);
        let before = (scene.owner.report(), scene.clients[1].fetch_report());
        let id = get(&mut scene, 1, WAIT_US);
        let fetch = client_config(1).fetch;
        let capped = fetch.retry_us << 3;
        let waits = 40;
        let span = 7 * fetch.retry_us + waits * capped + capped / 2;
        assert!(
            span > ladder_us(&fetch),
            "premise: the GET stays parked past its ladder"
        );
        let mut wire = Wire::default();
        for _ in 0..span / TURN_US {
            turn_watched(&mut scene, &mut wire, |_| false);
        }
        assert_eq!(
            scene.clients[1].outcome(id),
            None,
            "the answered GET waits on"
        );
        let (owner, reader) = (scene.owner.report(), scene.clients[1].fetch_report());
        let frames = 4 + waits;
        assert_eq!(
            (
                reader.get_retries - before.1.get_retries,
                owner.get_frames - before.0.get_frames,
                owner.parked.answers,
                owner.parked.answers_dropped,
                reader.parked_answers,
            ),
            (frames - 1, frames, frames, 0, frames),
            "the reader's resends, the GET frames the owner took, its answers, its dropped answers and the answers the reader counted"
        );
        let sent: Vec<u64> = wire.answers.iter().map(|(at, _)| *at).collect();
        assert!(
            sent.len() as u64 == frames
                && sent[3..].windows(2).all(|pair| pair[1] - pair[0] == capped),
            "from the third resend on, the answers leave one capped wait apart: {sent:?}"
        );
        finish_upload(&mut scene, put, &object);
        let bytes = read_out(&mut scene, &mut wire, id);
        assert_eq!(
            (
                scene.clients[1].outcome(id),
                bytes == object,
                wire.cancels.len()
            ),
            (Some(Outcome::Complete), true, 0),
            "the GET reads the published bytes and its reader sent no CANCEL"
        );
    });
}

/// The reader admits a PARKED frame under its session ahead of the fetch
/// core: the link carries each of a parked GET's four answers twice, the
/// first frame's and those of its resends 1, 2 and 4 retry times apart, and
/// the reader counts each once while its session refuses each copy as a
/// duplicate.
#[test]
fn a_parked_frame_the_link_carries_twice_counts_once() {
    scene(&PRINCIPALS, |mut scene| {
        let _open = open_upload(&mut scene);
        settle(&mut scene);
        let before = (
            scene.clients[1].fetch_report().parked_answers,
            scene.clients[1].session_report().duplicate,
        );
        let id = get(&mut scene, 1, WAIT_US);
        let mut wire = Wire {
            twice: true,
            ..Wire::default()
        };
        for _ in 0..8 * client_config(1).fetch.retry_us / TURN_US {
            turn_watched(&mut scene, &mut wire, |_| false);
        }
        assert_eq!(
            (
                wire.answers.len(),
                scene.clients[1].fetch_report().parked_answers - before.0,
                scene.clients[1].session_report().duplicate - before.1,
            ),
            (4, 4, 4),
            "the answers the owner sent, those the reader counted, and the copies its session refused"
        );
        assert_eq!(scene.clients[1].outcome(id), None, "the GET waits on");
    });
}

/// What the poll that receives a parked GET's first answer shows: the
/// frames the shard's route refused in it, the answers the reader counted
/// and the GET's outcome behind it. The reader sends the GET's first frame
/// and is not polled again until the owner's one answer waits at its end of
/// the link. With `raise`, another session's admission then binds the
/// shard's route two activated epochs above the tenure of the reader's
/// session, ahead of that poll.
fn an_answer_received_under_the_route(raise: bool) -> (u32, u64, Option<Outcome>) {
    let mut shown = None;
    scene(&PRINCIPALS, |mut scene| {
        let _open = open_upload(&mut scene);
        settle(&mut scene);
        let before = (
            scene.owner.report().parked.answers,
            scene.clients[1].fetch_report().parked_answers,
        );
        let id = get(&mut scene, 1, WAIT_US);
        let _ = scene.clients[1].poll(scene.turn * TURN_US);
        scene.turns(20);
        assert_eq!(
            (
                parked(&scene),
                scene.owner.report().parked.answers - before.0,
                scene.clients[1].outcome(id),
            ),
            (1, 1, None),
            "premise: the GET parked, the owner answered its one frame, and the reader has yet to take the answer"
        );
        if raise {
            let held = tenure_of(token(&scene));
            let above = Tenure {
                epoch: ActivatedEpoch::new(held.epoch.get() + 2).expect("a nonzero epoch"),
                ..held
            };
            assert!(
                (scene.clients[1].routes()).admit(token(&scene).shard, above, || None),
                "premise: the route binds the higher tenure"
            );
        }
        let report = scene.clients[1].poll(scene.turn * TURN_US);
        assert_eq!(
            report.received, 1,
            "premise: the poll receives the answer alone: {report:?}"
        );
        shown = Some((
            report.unrouted,
            scene.clients[1].fetch_report().parked_answers - before.1,
            scene.clients[1].outcome(id),
        ));
    });
    shown.expect("the scene ran its body")
}

/// The reader admits a PARKED frame under its shard's route, as it admits a
/// START, DATA, COMPLETE or ERROR frame. Under the route its session
/// bound, the poll that receives a parked GET's answer counts the answer
/// and the GET waits on. Once the route stands above the session's tenure,
/// the same poll counts the frame as refused by the route and as no
/// answer, and ends the session's GET as it ends every GET of a session
/// the route withholds.
#[test]
fn a_parked_frame_the_shard_route_refuses_counts_as_no_answer() {
    assert_eq!(
        [false, true].map(an_answer_received_under_the_route),
        [
            (0, 1, None),
            (1, 0, Some(Outcome::Failed(Status::SessionMismatch)))
        ],
        "the frames the route refused, the answers the reader counted and the GET's outcome, under the session's route and under a raised one"
    );
}

/// The owner's turns allocate nothing while it answers: two GETs of one
/// peer park, and over their first frames and three rounds of resends the
/// owner takes eight GET frames with the parked table occupied, finds each
/// frame's request there and queues and sends its answer, which the reader
/// counts. The bracket around the owner's poll is the parked history's.
#[test]
fn the_owners_turns_allocate_nothing_while_it_answers_parked_gets() {
    scene(&PRINCIPALS, |mut scene| {
        let _open = open_upload(&mut scene);
        settle(&mut scene);
        let before = scene.clients[1].fetch_report().parked_answers;
        let _gets = [get(&mut scene, 1, WAIT_US), get(&mut scene, 1, WAIT_US)];
        let turns = 8 * client_config(1).fetch.retry_us / TURN_US;
        let allocations = super::counted_turns(&mut scene, turns, false, false);
        let report = scene.owner.report().parked;
        assert_eq!(parked(&scene), 2, "premise: both GETs stay parked");
        assert_eq!(
            (
                allocations,
                report.answers,
                report.answers_dropped,
                scene.clients[1].fetch_report().parked_answers - before,
            ),
            (0, 8, 0, 8),
            "the allocations of the owner's turns, the answers it queued and dropped in them, and those the reader counted"
        );
    });
}

/// The answers queued, shared and dropped and the GET frames the owner took
/// since `before`.
fn counts(scene: &Scene<'_, '_>, before: &OwnerReport) -> (u64, u64, u64, u64) {
    let now = scene.owner.report();
    (
        now.parked.answers - before.parked.answers,
        now.parked.answers_shared - before.parked.answers_shared,
        now.parked.answers_dropped - before.parked.answers_dropped,
        now.get_frames - before.get_frames,
    )
}

/// A reply ring that drains slower than a resend round, as wide as the two
/// GETs one peer may park: the peer's pacer frees one reply in each 25 ms
/// once its burst is spent, against a capped wait of 24 ms in which both
/// GETs resend. Each request holds one queued answer at most, so the ring
/// serves both in turn: no answer drops, each GET draws an answer within
/// four capped waits of its last, the three rounds its queued answer may
/// wait and the round to its next frame, and both wait on past two
/// ladders. Each GET frame the owner took counts once.
fn a_slow_ring() {
    let config = OwnerConfig {
        serve: ServeConfig {
            replies: 2,
            rate_per_sec: 40,
            burst: 8,
            ..OWNER.serve
        },
        ..OWNER
    };
    crate::net::put_tests::scene_with(config, &PRINCIPALS, |mut scene| {
        let _open = open_upload(&mut scene);
        settle(&mut scene);
        let before = scene.owner.report();
        let first = get(&mut scene, 1, WAIT_US);
        let template = scene.template_id(1);
        assert!(
            scene.clients[1].retire(template),
            "premise: the scene's own GET ended"
        );
        let gets = [first, get(&mut scene, 1, WAIT_US)];
        let slots = gets.map(|id| {
            let wire = scene.clients[1].get_wire(id).expect("a live request");
            crate::net::requests::RequestId::from_wire(wire).slot()
        });
        assert_eq!(
            slots,
            [1, 0],
            "premise: the first GET took wire slot 1 beside the scene's own GET, and the second the slot that GET left"
        );
        let fetch = client_config(1).fetch;
        let capped = fetch.retry_us << 3;
        let mut wire = Wire::default();
        for _ in 0..2 * ladder_us(&fetch) / TURN_US {
            turn_watched(&mut scene, &mut wire, |_| false);
        }
        let (queued, shared, dropped, frames) = counts(&scene, &before);
        let outcomes = gets.map(|id| scene.clients[1].outcome(id));
        assert!(
            outcomes == [None, None] && dropped == 0 && shared > 0,
            "under a ring that drains slower than a resend round both GETs wait on: {outcomes:?}, with {queued} answers queued, {shared} shared and {dropped} dropped"
        );
        assert_eq!(
            queued + shared + dropped,
            frames,
            "each GET frame the owner took counts once"
        );
        for id in gets {
            let request = scene.clients[1].get_wire(id).expect("a live request");
            let at: Vec<u64> = (wire.answers.iter())
                .filter(|(_, named)| *named == request)
                .map(|(at, _)| *at)
                .collect();
            assert!(
                at.len() > 4 && at.windows(2).all(|pair| pair[1] - pair[0] <= 4 * capped),
                "each GET draws an answer within four capped waits of its last: {at:?}"
            );
        }
    });
}

#[test]
fn a_ring_that_drains_slower_than_a_resend_round_answers_each_parked_get_in_turn() {
    a_slow_ring();
}

/// The planted owner queues an answer for each GET frame, so the GET that
/// resends first takes every entry the slow ring frees, and the other ends
/// by its reader's wait on a healthy owner.
#[test]
#[should_panic(expected = "both GETs wait on: [None, Some(Failed(OwnerUnavailable))]")]
fn negative_control_an_owner_that_queues_an_answer_for_each_frame_fails_the_slow_ring() {
    PLANT.with(|plant| plant.set(Plant::AnswerEach));
    a_slow_ring();
}

/// The ladder under the loss of every answer: the link loses each PARKED
/// frame from the GET's admission on, so the reader counts none, as a
/// reader that lists no kind 29 counts none. The case runs no such
/// reader's intake: a PARKED frame it drops at its kind check still takes
/// a place of its receive batch, which a lost frame does not, and for that
/// reason the order of rollout is required, readers first. The GET ends
/// `OwnerUnavailable` by its reader's own wait at its ladder's end, where
/// it ended before the owner answered, while the owner answered each of
/// its frames.
#[test]
fn a_reader_that_takes_no_parked_frame_ends_at_its_ladders_end() {
    scene(&PRINCIPALS, |mut scene| {
        let _open = open_upload(&mut scene);
        settle(&mut scene);
        let before = scene.owner.report();
        let admitted = scene.turn * TURN_US;
        let id = get(&mut scene, 1, WAIT_US);
        let fetch = client_config(1).fetch;
        let ladder = ladder_us(&fetch);
        let mut wire = Wire::default();
        for _ in 0..(ladder + ladder / 10) / TURN_US {
            turn_watched(&mut scene, &mut wire, |header| header.kind == Kind::Parked);
        }
        let ended = (scene.clients[1].terminal(id))
            .map(|ended| (ended.outcome, ended.decided_by, ended.decided_us - admitted));
        assert_eq!(
            ended,
            Some((
                Outcome::Failed(Status::OwnerUnavailable),
                Decider::Wait,
                ladder
            )),
            "a GET whose reader takes no answer ends by its own wait at its ladder's end"
        );
        let frames = u64::from(fetch.attempts) + 1;
        assert_eq!(
            (counts(&scene, &before), wire.lost, wire.answers.len()),
            ((frames, 0, 0, frames), fetch.attempts + 1, 0),
            "the owner answered each of the GET's frames, and the link lost each answer"
        );
    });
}

/// An owner that drains while a follower is parked behind an open upload:
/// the drain stops the upload ahead of its publication. The producer and
/// the parked follower each end `Failed` with the owner's own
/// `OwnerUnavailable`, which the follower's reader records as the owner's.
/// A GET of another key still reads its object while the owner drains, and
/// a new GET of the upload's key then reads `Missing`.
#[test]
fn a_drain_ends_an_open_upload_and_its_parked_follower_with_the_owners_status() {
    scene(&PRINCIPALS, |mut scene| {
        let (put, _) = open_upload(&mut scene);
        let id = get(&mut scene, 1, WAIT_US);
        super::drive(&mut scene, 10);
        assert_eq!(parked(&scene), 1, "premise: the GET parked");
        scene.owner.drain(DrainStage::Fills, scene.turn * TURN_US);
        let _ = super::collect(&mut scene, 1, id);
        let follower =
            (scene.clients[1].terminal(id)).map(|ended| (ended.outcome, ended.decided_by));
        assert_eq!(
            (follower, uploaded(&mut scene, put), parked(&scene)),
            (
                Some((Outcome::Failed(Status::OwnerUnavailable), Decider::Owner)),
                Some(UploadOutcome::Failed(Status::OwnerUnavailable)),
                0
            ),
            "the parked follower's ending, by the owner, the producer's, and the GETs left parked"
        );
        assert_eq!(
            scene.owner.draining(),
            Some(DrainStage::Fills),
            "premise: the owner drains"
        );
        let (hit, bytes) = scene.read(1, 1, 0);
        assert!(
            hit == Some(Outcome::Complete) && !bytes.is_empty(),
            "a GET of another key reads its object while the owner drains: {hit:?}"
        );
        let again = get(&mut scene, 1, WAIT_US);
        let (outcome, _) = super::collect(&mut scene, 1, again);
        assert_eq!(
            outcome,
            Some(Outcome::Missing),
            "a new GET of the stopped upload's key"
        );
    });
}

/// The owner under a pacer of one token a peer, refilled once in 25 turns.
const PACED: OwnerConfig = OwnerConfig {
    serve: ServeConfig {
        rate_per_sec: 400,
        burst: 1,
        ..OWNER.serve
    },
    ..FOUR_SLOTS
};

/// Settles the scene and returns the wire ID under which a case injects
/// GET frames of its own on client 1's link, so each frame the owner takes
/// is counted: client 1's own GET ended behind one resend, the last frame
/// it sends, and the injected frames take the session's sequences behind
/// that resend's.
fn own_request(scene: &mut Scene<'_, '_>) -> u64 {
    settle(scene);
    assert_eq!(
        (
            scene.clients[1].outcome(scene.template_id(1)),
            scene.clients[1].fetch_report().get_retries
        ),
        (Some(Outcome::Missing), 1),
        "premise: client 1's own GET ended behind one resend, the last frame it sends"
    );
    let at = request(1, 1);
    let _ = scene.get(1, at, NAME);
    let _ = scene.sent(1);
    at
}

/// A parked request's deadline under the one-token pacer. The GET names a
/// wait of 30 ms and is admitted in the turn that brings it. Ten
/// duplicates, one a turn up to its deadline, leave one answer queued
/// behind the pacer. The duplicate taken in the deadline's turn draws no
/// answer: the owner counts it as neither queued, shared nor dropped. The
/// request's end empties the queued answer, so the pacer's next token
/// carries the `TimedOut` ERROR and no PARKED frame leaves behind the end.
#[test]
fn a_get_frame_at_the_deadline_draws_no_answer_and_the_end_empties_the_queued_one() {
    scene_with(PACED, &PRINCIPALS, |mut scene| {
        let _open = open_upload(&mut scene);
        let at = own_request(&mut scene);
        let wait_ms = 30;
        let frame = |scene: &mut Scene<'_, '_>| Header {
            remaining_ms: wait_ms,
            ..scene.get(1, at, NAME)
        };
        let before = scene.owner.report();
        let deadline = scene.turn + u64::from(wait_ms) * 1_000 / TURN_US;
        let first = frame(&mut scene);
        scene.inject(1, &first);
        let mut sent = sent_in(&mut scene, 1);
        assert_eq!(parked(&scene), 1, "premise: the GET parked in this turn");
        let ahead = deadline - 10 - scene.turn;
        sent.extend(sent_in(&mut scene, ahead));
        for _ in 0..10 {
            let duplicate = frame(&mut scene);
            scene.inject(1, &duplicate);
            sent.extend(sent_in(&mut scene, 1));
        }
        let (queued, shared, dropped, _) = counts(&scene, &before);
        assert!(
            (queued, shared, dropped) == (3, 8, 0)
                && sent.len() == 2
                && sent.iter().all(|sent| answers(sent, at)),
            "premise: the third answer stands queued behind the pacer at the deadline: {queued} queued, {shared} shared, sent {sent:?}"
        );
        let before = scene.owner.report();
        let duplicate = frame(&mut scene);
        scene.inject(1, &duplicate);
        let ended = sent_in(&mut scene, 60);
        assert_eq!(
            counts(&scene, &before),
            (0, 0, 0, 1),
            "a GET frame taken at the deadline draws no answer"
        );
        assert!(
            ended.len() == 1
                && ended[0].kind == Kind::Error
                && ended[0].request == at
                && ended[0].status == Status::TimedOut as u16,
            "the pacer's next token carries the request's ERROR, and its queued answer leaves with no later token of the window: {ended:?}"
        );
    });
}

/// A request's end empties its own queued answer and leaves another
/// request's. Two requests of one peer park behind the open upload under
/// the one-token pacer, the first with a wait of 30 ms and the second with
/// the scene's long wait. Duplicates in the ten turns up to the first's
/// deadline leave an answer of each queued behind the pacer, the first's
/// ahead of the second's. The first request's end empties its own answer
/// alone: the pacer's next two tokens carry the second request's answer
/// and the first's `TimedOut` ERROR, no PARKED frame names the first, and
/// the second request stays parked. It is the second that stays: a further
/// frame of it behind that window queues a new answer, which names it.
#[test]
fn a_requests_end_leaves_the_queued_answer_of_its_peers_other_parked_request() {
    scene_with(PACED, &PRINCIPALS, |mut scene| {
        let _open = open_upload(&mut scene);
        let at = own_request(&mut scene);
        let other = request(3, 1);
        let wait_ms = 30;
        let frame = |scene: &mut Scene<'_, '_>| Header {
            remaining_ms: wait_ms,
            ..scene.get(1, at, NAME)
        };
        let before = scene.owner.report();
        let deadline = scene.turn + u64::from(wait_ms) * 1_000 / TURN_US;
        let first = frame(&mut scene);
        scene.inject(1, &first);
        let mut sent = sent_in(&mut scene, 1);
        let second = scene.get(1, other, NAME);
        scene.inject(1, &second);
        sent.extend(sent_in(&mut scene, 1));
        assert_eq!(parked(&scene), 2, "premise: both GETs parked");
        let ahead = deadline - 10 - scene.turn;
        sent.extend(sent_in(&mut scene, ahead));
        for turn in 0..10 {
            let duplicate = if turn == 5 {
                scene.get(1, other, NAME)
            } else {
                frame(&mut scene)
            };
            scene.inject(1, &duplicate);
            sent.extend(sent_in(&mut scene, 1));
        }
        let named: Vec<u64> = sent.iter().map(|sent| sent.request).collect();
        assert!(
            counts(&scene, &before) == (5, 7, 0, 12)
                && named == [at, other, at]
                && sent.iter().all(|sent| sent.kind == Kind::Parked),
            "premise: at the first request's deadline its third answer and the second request's second stand queued behind the pacer: {:?}, sent {sent:?}",
            counts(&scene, &before)
        );
        let ended = sent_in(&mut scene, 60);
        let errors = (ended.iter())
            .filter(|sent| {
                sent.kind == Kind::Error
                    && sent.request == at
                    && sent.status == Status::TimedOut as u16
            })
            .count();
        let answered = ended.iter().filter(|sent| answers(sent, other)).count();
        assert!(
            ended.len() == 2 && errors == 1 && answered == 1,
            "the first request's end leaves the second request's queued answer, which leaves beside the first's ERROR, and no PARKED frame names the first: {ended:?}"
        );
        assert_eq!(parked(&scene), 1, "the second request stays parked");
        let before = scene.owner.report();
        let duplicate = scene.get(1, other, NAME);
        scene.inject(1, &duplicate);
        let after = sent_in(&mut scene, 60);
        assert!(
            counts(&scene, &before) == (1, 0, 0, 1)
                && after.len() == 1
                && answers(&after[0], other),
            "the request that stays parked is the second: its next frame queues a new answer, which names it: {:?}, sent {after:?}",
            counts(&scene, &before)
        );
    });
}

/// A parked GET's answers and its wake under the one-token pacer. Three
/// duplicates and a GET of another key arrive in one receive step: the
/// duplicates share one answer, which takes the pacer's token. The other
/// GET's DATA takes the next pacing token, 25 turns after the PARKED answer
/// takes its token. No further answer leaves in the window's tokens behind
/// those: they carry the other GET's frames alone. Then the fill
/// publishes while a duplicate arrives in every turn, so an answer stands
/// queued in the turn of the wake. The wake drains the queued PARKED answer,
/// and DATA leaves for the reader next.
fn a_paced_wake() {
    scene_with(PACED, &PRINCIPALS, |mut scene| {
        let (put, object) = open_upload(&mut scene);
        let at = own_request(&mut scene);
        let first = scene.get(1, at, NAME);
        scene.inject(1, &first);
        let sent = sent_in(&mut scene, 30);
        assert!(
            sent.len() == 1 && answers(&sent[0], at) && parked(&scene) == 1,
            "premise: the GET parked and drew its answer: {sent:?}"
        );
        let before = scene.owner.report();
        let hit = request(3, 1);
        for _ in 0..3 {
            let duplicate = scene.get(1, at, NAME);
            scene.inject(1, &duplicate);
        }
        let other = scene.get(1, hit, 1);
        scene.inject(1, &other);
        let sent = sent_in(&mut scene, 80);
        assert!(
            sent.len() >= 2
                && answers(&sent[0], at)
                && (sent[1].kind, sent[1].request) == (Kind::Data, hit),
            "a round's duplicates of a parked GET take one pacing token, and the DATA of the peer's other GET the next: {sent:?}"
        );
        assert!(
            sent.len() >= 3,
            "premise: the window spends a pacing token behind the other GET's first DATA: {sent:?}"
        );
        assert!(
            (sent[2..].iter()).all(|sent| sent.request == hit && sent.kind != Kind::Parked),
            "the tokens behind the first DATA carry the other GET's frames and no further answer: {sent:?}"
        );
        assert_eq!(
            counts(&scene, &before),
            (1, 2, 0, 4),
            "the three duplicates queue one answer and share it twice"
        );
        let cancel = Header {
            kind: Kind::Cancel,
            status: Status::Cancelled as u16,
            metadata_len: 0,
            body_len: 0,
            grant: 0,
            remaining_ms: 0,
            ..scene.get(1, hit, 1)
        };
        scene.inject(1, &cancel);
        let _ = sent_in(&mut scene, 30);
        finish_upload(&mut scene, put, &object);
        let mut woke = None;
        for _ in 0..400 {
            let before = scene.owner.report();
            let duplicate = scene.get(1, at, NAME);
            scene.inject(1, &duplicate);
            let sent = sent_in(&mut scene, 1);
            if parked(&scene) == 0 {
                let (queued, shared, ..) = counts(&scene, &before);
                woke = Some((queued + shared, sent));
                break;
            }
        }
        let (held, mut sent) = woke.expect("premise: the fill published and woke the GET");
        sent.extend(sent_in(&mut scene, 60));
        assert!(
            held == 1
                && (sent.first()).is_some_and(|sent| (sent.kind, sent.request) == (Kind::Data, at))
                && sent.iter().all(|sent| sent.kind != Kind::Parked),
            "the wake empties the answer queued in its turn ({held}), and the read's DATA leaves next: {sent:?}"
        );
    });
}

/// A wake that finds no room for its record's bytes empties the request's
/// queued answer as a wake into a read does. An older object is published
/// and the owner counts its GETs by bytes, 30,000 at once. A request of
/// client 1 parks behind the open upload under the one-token pacer. A read
/// of the older object, 25,088 bytes, stands at the device, so the record
/// the upload publishes, 16,384 bytes of body, passes the limit beside it.
/// A frame of the parked request arrives in every turn, so an answer stands
/// queued behind the pacer in the turn that publishes the fill. That turn's
/// wake takes the request out of the park and into the list of the GETs
/// that wait for bytes, and no PARKED frame leaves for it in the 60 turns
/// behind the wake, in which no frame of it arrives. The standing read then
/// ends, and the request reads the published record.
#[test]
fn a_wake_that_waits_for_its_bytes_empties_the_answer_queued_in_its_turn() {
    scene_with(PACED, &PRINCIPALS, |mut scene| {
        let older = payload(3 * FRAGMENT - 100, 17);
        let first = upload(&mut scene, 7, &older, 30_000_000);
        let mut next = 0;
        for _ in 0..4_000 {
            if scene.clients[0].put_outcome(first).is_some() {
                break;
            }
            let start = next as usize * FRAGMENT;
            let piece = &older[start.min(older.len())..older.len().min(start + FRAGMENT)];
            if !piece.is_empty() && scene.clients[0].supply(first, next, piece).is_ok() {
                next += 1;
            } else {
                super::drive(&mut scene, 1);
            }
        }
        assert_eq!(
            scene.clients[0].put_outcome(first),
            Some(UploadOutcome::Published),
            "premise: the older object publishes"
        );
        assert!(
            scene.clients[0].retire(first),
            "premise: its upload retires"
        );
        for _ in 0..4_000 {
            let census = scene.owner.census();
            if census.active + census.draining == 0 {
                break;
            }
            super::drive(&mut scene, 1);
        }
        scene.owner.bound_gets(Some(30_000));
        let (put, object) = open_upload(&mut scene);
        let at = own_request(&mut scene);
        let parking = scene.get(1, at, NAME);
        scene.inject(1, &parking);
        let sent = sent_in(&mut scene, 30);
        assert!(
            sent.len() == 1 && answers(&sent[0], at) && parked(&scene) == 1,
            "premise: the GET parked and drew its answer: {sent:?}"
        );
        scene.refresh(0);
        let standing = scene.get(0, request(3, 64), 7);
        scene.inject(0, &standing);
        scene.polls(2);
        let token =
            last_read(&scene.control).expect("premise: the older object's GET starts its read");
        scene.control.hold(token);
        assert_eq!(
            scene.owner.gets_out(),
            (1, 25_088, 2),
            "premise: one read stands at the device with its record's bytes"
        );
        finish_upload(&mut scene, put, &object);
        let mut woke = None;
        for _ in 0..400 {
            let before = scene.owner.report();
            let duplicate = scene.get(1, at, NAME);
            scene.inject(1, &duplicate);
            let sent = sent_in(&mut scene, 1);
            if parked(&scene) == 0 {
                let (queued, shared, ..) = counts(&scene, &before);
                woke = Some((queued + shared, sent));
                break;
            }
        }
        let (held, mut sent) = woke.expect("premise: the fill published and woke the GET");
        assert_eq!(
            (held, scene.owner.get_waits()),
            (1, [1, 0]),
            "premise: an answer stood queued in the wake's turn, and the woken GET waits for its bytes"
        );
        sent.extend(sent_in(&mut scene, 60));
        assert!(
            sent.iter().all(|sent| sent.kind != Kind::Parked),
            "the wake empties the answer queued in its turn: {sent:?}"
        );
        scene.control.release(token);
        let sent = sent_in(&mut scene, 400);
        assert!(
            scene.owner.get_waits() == [0, 0]
                && (sent.iter()).any(|sent| (sent.kind, sent.request) == (Kind::Data, at))
                && sent.iter().all(|sent| sent.kind != Kind::Error),
            "the request leaves the list behind the standing read's bytes and reads its record: {sent:?}"
        );
    });
}

#[test]
fn a_parked_gets_answers_take_one_pacing_token_a_round_and_none_behind_its_wake() {
    a_paced_wake();
}

/// A request of client 1 parked behind the open upload under the one-token
/// pacer, with its answer drawn and the upload's last fragment supplied.
/// Within the next turns the fill ends, and the owner's turn that publishes
/// it wakes the request: a turn publishes an ended fill ahead of its wake
/// pass. Returns the request's wire ID and the count of fills published
/// ahead of that turn.
fn finished_behind_a_parked_request(scene: &mut Scene<'_, '_>) -> (u64, u64) {
    let (put, object) = open_upload(scene);
    let at = own_request(scene);
    let first = Header {
        remaining_ms: 100,
        ..scene.get(1, at, NAME)
    };
    scene.inject(1, &first);
    let sent = sent_in(scene, 30);
    assert!(
        sent.len() == 1 && answers(&sent[0], at) && parked(scene) == 1,
        "premise: the GET parked and drew its answer: {sent:?}"
    );
    let published = scene.owner.put_report().published;
    finish_upload(scene, put, &object);
    (at, published)
}

/// One turn in which the next retain of a storage right unwinds, through
/// the storage's hook on a retain's compare-exchange. Returns whether the
/// turn unwound and whether the hook ran.
fn turn_unwinding_at_a_retain(scene: &mut Scene<'_, '_>) -> (bool, bool) {
    INTERPOSE_BEFORE_RETAIN.with(|hook| {
        hook.set(Some(|_| {
            std::panic::resume_unwind(Box::new("the retain unwound"))
        }));
    });
    let turn = std::panic::AssertUnwindSafe(|| sent_in(scene, 1));
    let unwound = std::panic::catch_unwind(turn).is_err();
    let fired = INTERPOSE_BEFORE_RETAIN.with(|hook| hook.take().is_none());
    (unwound, fired)
}

/// A wake's acquisition that unwinds leaves no answer of its request
/// behind. A request of client 1 parks behind the open upload under the
/// one-token pacer, and a frame of it arrives in every turn, so an answer
/// stands queued behind the pacer in the turn that publishes the fill. That
/// turn publishes the ended fill ahead of its wake pass, and in it the
/// retain of the wake's acquisition unwinds: the wake had taken
/// the request's follower out of the parked table, and the follower drops
/// with the unwind, so the owner holds the request parked no longer and no
/// read is bound to it. The owner's next turn ends the request with the
/// status of its read admission behind an unwound turn, `OwnerUnavailable`,
/// which no deadline gives, and the end empties the queued answer: a
/// frame of the request that arrives in that turn draws no answer, and the
/// one frame the owner sends for the request is that ERROR. The wake
/// counts the request once among those it ended, in the first turn behind
/// the unwind and in no later one. Three rows give that turn its input: a
/// frame of the request; nothing of the request, so that the wake alone
/// can have ended it; and the request's CANCEL, which ends it with no
/// frame, where the wake still counts it once and sends nothing for it.
#[test]
fn an_acquisition_that_unwinds_leaves_no_answer_of_its_request_queued() {
    for row in [Behind::Duplicate, Behind::Nothing, Behind::Cancel] {
        scene_with(PACED, &PRINCIPALS, |mut scene| {
            let (at, published) = finished_behind_a_parked_request(&mut scene);
            // The first retain of a storage right behind the upload's last fragment is the wake's acquisition's, in the turn that publishes the fill.
            let mut turn = None;
            for _ in 0..400 {
                let before = scene.owner.report();
                let duplicate = Header {
                    remaining_ms: 100,
                    ..scene.get(1, at, NAME)
                };
                scene.inject(1, &duplicate);
                let (unwound, fired) = turn_unwinding_at_a_retain(&mut scene);
                if fired {
                    turn = Some((unwound, before));
                    break;
                }
            }
            let (unwound, before) = turn.expect("premise: a turn reached a retain");
            let (queued, shared, ..) = counts(&scene, &before);
            let table = scene.owner.parked_view();
            assert!(
                unwound
                    && scene.owner.poisoned()
                    && scene.owner.put_report().published == published + 1
                    && (table.count, scene.owner.report().parked.woke) == (0, 0)
                    && queued + shared == 1,
                "premise: the turn that published the fill unwound inside the wake's acquisition, behind the take of the request's follower and ahead of its read, with the request's answer queued: unwound {unwound}, {} parked, {queued} queued and {shared} shared in the turn",
                table.count
            );
            let before = scene.owner.report();
            let frame = scene.get(1, at, NAME);
            match row {
                Behind::Duplicate => scene.inject(1, &frame),
                Behind::Nothing => {}
                Behind::Cancel => {
                    let cancel = Header {
                        kind: Kind::Cancel,
                        status: Status::Cancelled as u16,
                        metadata_len: 0,
                        body_len: 0,
                        grant: 0,
                        remaining_ms: 0,
                        ..frame
                    };
                    scene.inject(1, &cancel);
                }
            }
            let mut behind = sent_in(&mut scene, 1);
            let first = scene.owner.report().parked.ended - before.parked.ended;
            behind.extend(sent_in(&mut scene, 59));
            let ended = scene.owner.report().parked.ended - before.parked.ended;
            assert_eq!(
                (first, ended),
                (1, 1),
                "the owner's first wake behind the unwind counts the request once among those a wake ended, and no later wake counts it again: {row:?}"
            );
            assert_eq!(
                counts(&scene, &before),
                (0, 0, 0, u64::from(row == Behind::Duplicate)),
                "a frame of the request behind the unwind draws no answer: {row:?}"
            );
            let named: Vec<_> = (behind.iter())
                .map(|sent| (sent.kind, sent.request, sent.status))
                .collect();
            let expected = match row {
                Behind::Cancel => vec![],
                _ => vec![(Kind::Error, at, Status::OwnerUnavailable as u16)],
            };
            assert_eq!(
                named, expected,
                "behind the unwind the owner sends the request's ERROR and no PARKED frame, and behind the request's CANCEL no frame of it: {row:?}"
            );
        });
    }
}

/// What reaches the owner of the request in the turn behind the unwind of
/// its acquisition.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Behind {
    /// A GET frame of the request.
    Duplicate,
    /// No frame of the request.
    Nothing,
    /// The request's CANCEL.
    Cancel,
}

/// An unwind outside an acquisition leaves a woken request reading. The
/// request's wake acquires the published version and starts its read.
/// While its transfer leaves under the one-token pacer, a GET of another
/// key arrives and the retain of its lookup unwinds the owner's turn. The
/// woken request keeps its read: behind the unwind the owner goes on
/// sending its fragments and no ERROR. An owner that kept its
/// note of a woken request behind the acquisition's return would end that
/// request at the unwind, as one whose acquisition unwound. The other
/// GET's frame arrives in the turn behind the wake's, where the retain of
/// its lookup runs ahead of that turn's wake: a wake under an open
/// admission takes the note whether or not the acquisition reset it.
#[test]
fn an_unwind_outside_an_acquisition_leaves_a_woken_request_reading() {
    scene_with(PACED, &PRINCIPALS, |mut scene| {
        let (at, _) = finished_behind_a_parked_request(&mut scene);
        let mut sent = Vec::new();
        for _ in 0..400 {
            if scene.owner.report().parked.woke == 1 {
                break;
            }
            sent.extend(sent_in(&mut scene, 1));
        }
        let other = scene.get(1, request(3, 1), 1);
        scene.inject(1, &other);
        let (unwound, fired) = turn_unwinding_at_a_retain(&mut scene);
        assert!(
            unwound
                && fired
                && scene.owner.poisoned()
                && (parked(&scene), scene.owner.report().parked.woke) == (0, 1)
                && sent.iter().all(|sent| sent.kind != Kind::Error),
            "premise: the request woke and reads, and a later turn unwound in the lookup of another GET: unwound {unwound}, hook fired {fired}, sent {sent:?}"
        );
        let behind = sent_in(&mut scene, 100);
        let of_request: Vec<_> = (behind.iter())
            .filter(|sent| sent.request == at)
            .map(|sent| sent.kind)
            .collect();
        assert!(
            !of_request.is_empty() && (of_request.iter()).all(|kind| matches!(kind, Kind::Data)),
            "behind the unwind the woken request's transfer goes on, with no ERROR: {of_request:?} of {behind:?}"
        );
    });
}

/// The planted owner queues an answer for each of the three duplicates.
/// The DATA of the peer's other GET still takes the token behind the
/// first answer, the turn it is owed, and a further answer then takes
/// the token behind it.
#[test]
#[should_panic(expected = "carry the other GET's frames and no further answer")]
fn negative_control_an_owner_that_queues_an_answer_for_each_frame_fails_the_paced_wake() {
    PLANT.with(|plant| plant.set(Plant::AnswerEach));
    a_paced_wake();
}

/// The owner of the share's case: a table of eight request slots, four of
/// them a peer's, over the committed follower caps, under a pacer at the
/// limit of a peer's parked GETs. Its bucket holds one token, and its rate
/// frees a peer no more tokens in one capped retry wait than the GETs the
/// peer may hold parked draw answers there, one each.
fn limit_owner() -> OwnerConfig {
    let capped = capped_us(&client_config(1).fetch);
    OwnerConfig {
        serve: ServeConfig {
            rate_per_sec: u64::from(OWNER.follow.peer_followers) * 1_000_000 / capped,
            burst: 1,
            ..OWNER.serve
        },
        ..FOUR_SLOTS
    }
}

/// A peer's request frames keep a share of its pacer's tokens beside the
/// answers of its parked GETs. Client 1 holds parked GETs at its follower
/// cap behind the open upload, under [`limit_owner`]'s pacer. Each of them
/// resends once in a capped wait and each resend draws an answer, so while
/// the pacer frees no more than two tokens in that wait an answer stands
/// queued whenever a token falls due. A miss and a hit of the same peer
/// are then admitted. Each is answered inside its own ladder: the miss
/// ends `Missing` and the hit `Complete` with its object's bytes, both by
/// the owner, while the parked GETs wait on and go on drawing answers. The
/// link loses no frame toward the reader, and the reader's reply ring,
/// which queues its answers alone, drops none. The uploader's own PUT
/// replies leave under the uploader's pacer and are no part of the case.
fn a_share_at_the_limit() {
    let storage = crate::storage::owner_fixture::storage_windowed(4, 8);
    let owner = (limit_owner(), true);
    let sources = 4;
    scene_built(
        storage,
        owner,
        client_config(0),
        sources,
        &PRINCIPALS,
        None,
        |mut scene| {
            let _open = open_upload(&mut scene);
            let template = scene.template_id(1);
            let mut wire = Wire::default();
            for _ in 0..2_000 {
                if scene.clients[1].outcome(template).is_some() {
                    break;
                }
                turn_watched(&mut scene, &mut wire, |_| false);
            }
            assert!(
                scene.clients[1].retire(template),
                "premise: the scene's own GET ended"
            );
            let parked_gets = [get(&mut scene, 1, WAIT_US), get(&mut scene, 1, WAIT_US)];
            let fetch = client_config(1).fetch;
            let (ladder, capped) = (ladder_us(&fetch), capped_us(&fetch));
            // Four capped waits take both GETs past the doubling rungs of their ladder, where each resends once in a capped wait.
            for _ in 0..4 * capped / TURN_US {
                turn_watched(&mut scene, &mut wire, |_| false);
            }
            assert_eq!(
                parked(&scene),
                OWNER.follow.peer_followers,
                "premise: the peer holds parked GETs at its follower cap"
            );
            // What each direction of the reader's link has dropped, by the link's own counts.
            let link = |scene: &Scene<'_, '_>| {
                [0, 1].map(|side| {
                    let at = scene.nets[1].borrow().report(side);
                    at.lost + at.full + at.missed + at.truncated + at.blocked + at.errors
                })
            };
            let carried = link(&scene);
            let before = scene.owner.report();
            let serve = scene.owner.serve_report();
            let answered = wire.answers.len();
            let asked = scene.turn * TURN_US;
            let miss = super::get_of(&mut scene, 1, 9, WAIT_US);
            let hit = super::get_of(&mut scene, 1, 1, WAIT_US);
            let mut bytes = Vec::new();
            for _ in 0..(ladder + ladder / 10) / TURN_US {
                turn_watched(&mut scene, &mut wire, |_| false);
                while let Some(fragment) = scene.clients[1].take(hit) {
                    bytes.extend_from_slice(fragment.bytes());
                }
            }
            let ended = |id| {
                (scene.clients[1].terminal(id)).map(|ended| {
                    let inside = ended.decided_us - asked < ladder;
                    (ended.outcome, ended.decided_by, inside)
                })
            };
            assert_eq!(
                (ended(miss), ended(hit), bytes.len()),
                (
                    Some((Outcome::Missing, Decider::Owner, true)),
                    Some((Outcome::Complete, Decider::Owner, true)),
                    1000
                ),
                "a peer's miss and its hit are answered inside their ladders beside its parked GETs' answers, and the hit hands out its object"
            );
            assert!(
                bytes == payload(1000, 1),
                "the hit hands out the bytes of the object published under its key, in order"
            );
            let waiting = parked_gets.map(|id| scene.clients[1].outcome(id));
            let (_, _, dropped, _) = counts(&scene, &before);
            let now = scene.owner.serve_report();
            // The reader's ring queues an answer, a refusal or a replay; the window drew no refusal and no replay.
            let others = (
                now.refused_by_status != serve.refused_by_status,
                now.replays - serve.replays,
            );
            let lost = [0, 1].map(|side| link(&scene)[side] - carried[side]);
            assert!(
                waiting == [None, None]
                    && parked(&scene) == 2
                    && wire.answers.len() > answered
                    && (dropped, others, lost) == (0, (false, 0), [0, 0]),
                "the parked GETs wait on and draw answers beside them, on a link that lost no frame of the reader's and a ring that queued its answers alone and dropped none: {waiting:?}, {} answers, {dropped} dropped, other replies {others:?}, {lost:?} lost",
                wire.answers.len() - answered
            );
        },
    );
}

#[test]
fn a_peers_miss_and_hit_are_answered_inside_their_ladders_beside_its_parked_gets_answers() {
    a_share_at_the_limit();
}

/// The planted owner gives a parked request's answer no part in its peer's
/// pacing turn, so the answers take every token the pacer frees, and the
/// miss and the hit each end by their reader's own wait on a healthy owner.
#[test]
#[should_panic(
    expected = "left: (Some((Failed(OwnerUnavailable), Wait, false)), Some((Failed(OwnerUnavailable), Wait, false)), 0)"
)]
fn negative_control_answers_that_yield_no_pacing_token_fail_the_miss_and_the_hit() {
    PLANT.with(|plant| plant.set(Plant::AnswerUnturned));
    a_share_at_the_limit();
}

/// A parked GET keeps its place in its peer's request share until it has
/// ended and drained. Client 1's two GETs park behind the open upload.
/// The owner counts both parked GETs against the peer's four-request
/// share even after their ladder ends. The peer cancels two more GETs
/// while the device holds both reads, so the two draining records fill
/// the remaining two places of the share.
/// The peer's next GET, of a key whose object the owner holds, waits behind
/// a draining record. The owner refuses the first retry with `RequestPressure` before the GET's deadline and no later than `retry_us + 10 * TURN_US` after the initial GET.
/// The refusal counts at the peer's share, while the parked
/// GETs wait on. Forty turns behind the end of one of them by its caller's
/// cancel, the peer's next GET of that key is admitted and reads its
/// object. The GET that stays parked is the one its caller did not cancel:
/// once the upload publishes, it reads the published object.
fn a_full_share() {
    scene(&PRINCIPALS, |mut scene| {
        let (put, object) = open_upload(&mut scene);
        let gets = [get(&mut scene, 1, WAIT_US), get(&mut scene, 1, WAIT_US)];
        super::drive(&mut scene, 10);
        assert_eq!(parked(&scene), 2, "premise: client 1's two GETs parked");
        let ladder = ladder_us(&client_config(1).fetch);
        super::drive(&mut scene, (ladder + ladder / 10) / TURN_US);
        for _ in 0..2 {
            a_read_left_draining(&mut scene);
        }
        assert_eq!(
            (
                scene.owner.peer_census(PeerId(1)).draining,
                FOUR_SLOTS.peer_requests
            ),
            (2, 4),
            "premise: two draining records stand beside client 1's GETs in its share of four requests"
        );
        let refusals = scene.owner.serve_report().refused_pressure.peer;
        let waits = scene.owner.serve_report().waited;
        let asked = scene.turn * TURN_US;
        let next = super::get_of(&mut scene, 1, 1, WAIT_US);
        let _ = super::collect(&mut scene, 1, next);
        let repeat_us = client_config(1).fetch.retry_us;
        let refused = (scene.clients[1].terminal(next)).map(|ended| {
            let prompt = ended.decided_us - asked <= repeat_us + 10 * TURN_US;
            (ended.outcome, ended.decided_by, prompt)
        });
        let counted = scene.owner.serve_report().refused_pressure.peer - refusals;
        let waited = scene.owner.serve_report().waited - waits;
        let waiting = gets.map(|id| {
            (scene.clients[1].terminal(id)).map(|ended| (ended.outcome, ended.decided_by))
        });
        if crate::net::parked::planted(Plant::NoAnswer) {
            // The control's run, each premise under words of its own, so that the assertion it is expected to fail fails on the next GET's refusal alone.
            assert_eq!(
                waiting,
                [Some((Outcome::Failed(Status::OwnerUnavailable), Decider::Wait)); 2],
                "premise of the control: both parked GETs ended as silent, decided by their reader's wait"
            );
            assert_eq!(
                parked(&scene),
                0,
                "premise of the control: no GET is parked"
            );
            assert_eq!(
                counted, 0,
                "premise of the control: the owner counted no refusal at the peer's share"
            );
            assert_eq!(
                refused.map(|(outcome, ..)| outcome),
                Some(Outcome::Complete),
                "premise of the control: the next GET is admitted and completes"
            );
        }
        assert_eq!(
            refused,
            Some((
                Outcome::Pressure(Status::RequestPressure),
                Decider::Owner,
                true
            )),
            "the next GET's refusal by the owner at its first repeat"
        );
        assert_eq!(
            (counted, waited, waiting, parked(&scene)),
            (1, 1, [None, None], 2),
            "the refusal's count at the peer's share behind one wait, and the two parked GETs, which wait on"
        );
        scene.clients[1].cancel(gets[0]);
        super::drive(&mut scene, 40);
        // Retiring the two decided GETs returns their receive boxes to the reader.
        for decided in [next, gets[0]] {
            assert!(scene.clients[1].retire(decided), "a decided GET retires");
        }
        let (hit, bytes) = scene.read(1, 1, 0);
        assert!(
            hit == Some(Outcome::Complete) && !bytes.is_empty() && parked(&scene) == 1,
            "behind the end and the drain of a parked GET, the peer's next GET is admitted and reads its object: {hit:?}"
        );
        super::finish_upload(&mut scene, put, &object);
        let (woken, read) = super::collect(&mut scene, 1, gets[1]);
        assert!(
            woken == Some(Outcome::Complete) && read == object && parked(&scene) == 0,
            "the GET that stayed parked is the one its caller did not cancel, and it reads the published object: {woken:?} with {} of {} bytes",
            read.len(),
            object.len()
        );
    });
}

/// The device holds the read through cancellation and retirement, so the
/// ended request's record drains in the peer's share until the read returns.
fn a_read_left_draining(scene: &mut Scene<'_, '_>) {
    let before = pending_reads(&scene.control).len();
    let id = super::get_of(scene, 1, 1, WAIT_US);
    let mut held = false;
    for _ in 0..40 {
        scene.turn_then(
            &mut [
                (Actor::Client(0), &mut |clients, _, now| {
                    let _ = clients[0].poll(now);
                }),
                (Actor::Client(1), &mut |clients, _, now| {
                    let _ = clients[1].poll(now);
                }),
            ],
            &mut |control, _| {
                let reads = pending_reads(control);
                for token in &reads {
                    let _ = control.try_hold(*token);
                }
                held = reads.len() > before;
            },
        );
        if held {
            break;
        }
    }
    assert!(held, "premise: the device holds the GET's read");
    scene.clients[1].cancel(id);
    super::drive(scene, 8);
    assert!(
        scene.clients[1].retire(id),
        "premise: the cancelled GET retires"
    );
}

#[test]
fn a_reader_whose_parked_and_draining_gets_fill_its_share_has_its_next_get_refused_inside_its_deadline()
 {
    a_full_share();
}

/// The planted owner queues no answer, so both parked GETs end as silent
/// at their ladder's end and give up their places, as they did before the
/// owner answered, and the reader's next GET is admitted. The run asserts
/// each of those apart, under words of its own, ahead of the one assertion
/// it is expected to fail: the next GET's refusal.
#[test]
#[should_panic(expected = "the next GET's refusal by the owner at its first repeat")]
fn negative_control_parked_gets_that_end_as_silent_give_up_their_places() {
    PLANT.with(|plant| plant.set(Plant::NoAnswer));
    a_full_share();
}
