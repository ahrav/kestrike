//! A GET parked behind a fill of its key waits for the fill while its owner
//! answers, end to end: one owner and its two clients over the scene's
//! simulated link and scripted clock, client 0 uploading the object and
//! client 1 reading it.
//!
//! Three cases, each with a planted break that fails it: a slow fill, which
//! the reader waits out; a prompt fill, the control, in which the owner
//! answers no GET frame of a request it does not hold parked; and an owner
//! that stops answering one GET, which then ends by its reader's own wait
//! one ladder behind its last answer. Further cases hold the owner's rule
//! for its answers; the frames a parked GET costs each end, read from both
//! ends' counters; an answer the link carries twice; the owner's
//! allocations while it answers; and the reply ring's stated limit.

use crate::net::fetch::{Decider, FetchConfig, Outcome};
use crate::net::frame::{Header, Kind, Status, parse};
use crate::net::owner::OwnerConfig;
use crate::net::owner_tests::{OWNER, PRINCIPALS, client_config, key};
use crate::net::parked::{PLANT, Plant};
use crate::net::put_tests::{Scene, request, scene, scene_with};
use crate::net::serve::ServeConfig;
use crate::net::upload::UploadOutcome;
use crate::sim::round::Actor;
use crate::storage::{Crc32c, RefusalReason, SubmitRefusal};

use super::{NAME, finish_upload, get, open_upload, parked, uploaded};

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

/// One turn that polls both clients before the owner, adding to `cancels`
/// the CANCEL frames client 1 sent in it.
fn turn(scene: &mut Scene<'_, '_>, cancels: &mut u32) {
    let mut wire = Wire::default();
    turn_watched(scene, &mut wire, |_| false);
    *cancels += wire.cancels;
}

/// A healthy owner whose fill publishes behind the end of the reader's
/// ladder and ahead of its deadline: the fill stays open for a ladder and a
/// tenth of one from the GET's admission, and the GET then ends `Complete`
/// with the published bytes, its reader having sent no CANCEL.
fn a_slow_fill() {
    scene(&PRINCIPALS, |mut scene| {
        let (put, object) = open_upload(&mut scene);
        let id = get(&mut scene, 1, WAIT_US);
        let ladder = ladder_us(&client_config(1).fetch);
        let mut cancels = 0;
        for _ in 0..(ladder + ladder / 10) / TURN_US {
            turn(&mut scene, &mut cancels);
        }
        finish_upload(&mut scene, put, &object);
        let mut bytes = Vec::new();
        for _ in 0..2_000 {
            if scene.clients[1].outcome(id).is_some() {
                break;
            }
            turn(&mut scene, &mut cancels);
            while let Some(fragment) = scene.clients[1].take(id) {
                bytes.extend_from_slice(fragment.bytes());
            }
        }
        assert_eq!(
            uploaded(&mut scene, put),
            Some(UploadOutcome::Published),
            "premise: the owner is healthy and its fill publishes"
        );
        let outcome = scene.clients[1].outcome(id);
        assert!(
            outcome == Some(Outcome::Complete) && bytes == object && cancels == 0,
            "a get parked behind a slow fill waits for it: {outcome:?} with {} of {} bytes, and {cancels} CANCEL sent",
            bytes.len(),
            object.len()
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

/// What a case reads off client 1's link.
#[derive(Default)]
struct Wire {
    /// CANCEL frames client 1 sent.
    cancels: u32,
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
                    let cancel = parse(crc, bytes, false)
                        .is_ok_and(|frame| frame.header().kind == Kind::Cancel);
                    *cancels += u32::from(at >= in_flight && cancel);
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
        let transfer = |header: &Header| {
            header.request == request && matches!(header.kind, Kind::Start | Kind::Data)
        };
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
/// `OwnerUnavailable` by its reader's own wait, one ladder behind its last
/// answer: `attempts` resends and the wait behind the last, each of the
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
        let lose = |header: &Header| header.kind == Kind::Parked && header.request == silent_wire;
        while scene.turn * TURN_US <= last + ladder && scene.clients[1].outcome(silent).is_none() {
            turn_watched(&mut scene, &mut wire, lose);
        }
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
        assert_eq!(wire.cancels, 1, "the reader cancelled the first GET alone");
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
/// [`NAME`]: every other object, length, fragment, grant, status and
/// duration field is zero.
fn answers(header: &Header, request: u64) -> bool {
    let rest = [
        header.allocation,
        header.total,
        header.offset,
        u64::from(header.metadata_len),
        u64::from(header.body_len),
        u64::from(header.index),
        u64::from(header.count),
        u64::from(header.datagram_len),
        u64::from(header.grant),
        u64::from(header.status),
        u64::from(header.remaining_ms),
    ];
    header.kind == Kind::Parked
        && header.request == request
        && header.key == key(NAME)
        && rest == [0; 11]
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
/// under its session, so each frame the owner takes is counted. Under a
/// reply ring of two entries a turn that brings five duplicates overflows
/// the ring.
///
/// The owner answers each GET frame it takes for a request it holds parked,
/// the first and every duplicate, with one PARKED frame. A full ring drops
/// an answer with the count and ends nothing. A GET frame of a request
/// bound to a read draws none. In one receive step that brings a GET frame,
/// the request's CANCEL and a further GET frame, the first draws an answer
/// that the CANCEL clears off the ring, and the last, of a request that
/// ended while its follower still stands in the parked table, draws none.
#[test]
fn the_owner_answers_each_get_frame_of_a_parked_request_once_and_no_other() {
    let config = OwnerConfig {
        serve: ServeConfig {
            replies: 2,
            ..OWNER.serve
        },
        ..OWNER
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        let _open = open_upload(&mut scene);
        settle(&mut scene);
        let at = request(2, 1);
        assert_eq!(
            (
                scene.clients[1].outcome(scene.template_id(1)),
                scene.clients[1].fetch_report().get_retries
            ),
            (Some(Outcome::Missing), 1),
            "premise: client 1's own GET ended behind one resend, the last frame it sends"
        );
        // The injected frames take the session's sequences behind that resend's.
        let _ = scene.get(1, at, NAME);
        let _ = scene.sent(1);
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
        let (before, dropped) = (
            scene.owner.report().parked,
            scene.owner.serve_report().dropped_replies,
        );
        for _ in 0..5 {
            let get = scene.get(1, at, NAME);
            scene.inject(1, &get);
        }
        let sent = sent_in(&mut scene, 3);
        let report = scene.owner.report().parked;
        let (taken, lost) = (
            report.answers - before.answers,
            report.answers_dropped - before.answers_dropped,
        );
        assert!(
            taken + lost == 5
                && lost > 0
                && sent.len() as u64 == taken
                && sent.iter().all(|frame| answers(frame, at))
                && scene.owner.serve_report().dropped_replies == dropped + lost,
            "five duplicates in one turn each draw one answer, which the ring of two takes or drops with the count: {sent:?}, {report:?}"
        );
        assert_eq!(parked(&scene), 1, "a dropped answer ends nothing");
        let get = scene.get(1, at, NAME);
        scene.inject(1, &get);
        let sent = sent_in(&mut scene, 2);
        assert!(
            sent.len() == 1 && answers(&sent[0], at),
            "a GET frame behind the drops draws its answer: {sent:?}"
        );
        let hit = request(3, 1);
        for frame in 0..2 {
            let get = scene.get(1, hit, 1);
            scene.inject(1, &get);
            let sent = sent_in(&mut scene, 2);
            assert!(
                !sent.is_empty()
                    && (sent.iter()).all(|sent| sent.request == hit && sent.kind != Kind::Parked),
                "GET frame {frame} of a request bound to a read draws its transfer and no PARKED frame: {sent:?}"
            );
        }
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
        let report = scene.owner.report().parked;
        assert!(
            sent.iter().all(|sent| sent.kind != Kind::Parked)
                && report.answers == 4 + taken + 2
                && report.answers_dropped == lost
                && report.detached == 1,
            "a CANCEL clears its request's queued answer, and a GET frame behind the CANCEL draws none: {sent:?}, {report:?}"
        );
        assert_eq!(
            parked(&scene),
            0,
            "the cancelled request's follower detached"
        );
    });
}

/// A GET parked for 40 capped waits behind its third resend, past its
/// ladder, with every frame answered: the reader sent its first frame,
/// three resends 1, 2 and 4 retry times apart and one resend in each
/// capped wait; the owner took each of those frames and sent one PARKED
/// frame for each, dropping none; and the reader counted each answer. From
/// the third resend on, consecutive answers leave a capped wait apart, so
/// each end sends one frame at most in each. The GET is undecided behind
/// them and then reads the published bytes.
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
            (scene.clients[1].outcome(id), bytes == object, wire.cancels),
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

/// The owner's turns allocate nothing while it answers: two GETs of one
/// peer park, and over their first frames and three rounds of resends the
/// owner takes eight GET frames with the parked table occupied, finds each
/// frame's request there and queues and sends its answer.
#[test]
fn the_owners_turns_allocate_nothing_while_it_answers_parked_gets() {
    use crate::sim::round::{Act, round};
    scene(&PRINCIPALS, |mut scene| {
        let _open = open_upload(&mut scene);
        settle(&mut scene);
        let _gets = [get(&mut scene, 1, WAIT_US), get(&mut scene, 1, WAIT_US)];
        let mut allocations = 0;
        for _ in 0..8 * client_config(1).fetch.retry_us / TURN_US {
            let turn = scene.turn;
            let now = turn * TURN_US;
            {
                let Scene {
                    owner,
                    nets,
                    clients,
                    control,
                    ..
                } = &mut scene;
                let [first, second] = clients;
                let mut links: Vec<_> = nets
                    .iter()
                    .map(|net| move || net.borrow_mut().advance(turn))
                    .collect();
                let mut client0 = || {
                    let _ = first.poll(now);
                };
                let mut client1 = || {
                    let _ = second.poll(now);
                };
                let mut tick = || control.tick(64);
                let mut poll = || {
                    let before = crate::instrument::allocations();
                    owner.poll(now);
                    allocations += crate::instrument::allocations() - before;
                };
                let mut acts = Vec::new();
                for link in &mut links {
                    acts.push(Act::new(Actor::Link(0), link));
                }
                acts.push(Act::new(Actor::Client(0), &mut client0));
                acts.push(Act::new(Actor::Client(1), &mut client1));
                acts.push(Act::new(Actor::Disk(0), &mut tick));
                acts.push(Act::new(Actor::Owner(0), &mut poll));
                round(&mut acts);
            }
            scene.turn += 1;
        }
        let report = scene.owner.report().parked;
        assert_eq!(parked(&scene), 2, "premise: both GETs stay parked");
        assert_eq!(
            (allocations, report.answers, report.answers_dropped),
            (0, 8, 0),
            "the allocations of the owner's turns, and the answers it queued and dropped in them"
        );
    });
}

/// The reply ring's stated limit, under a ring of one entry and two GETs of
/// one peer parked in one turn. Both resend in one turn for as long as they
/// wait, the owner takes the two frames in one receive step, and the ring
/// takes the first GET's answer and drops the second's in every round. The
/// second GET draws no answer and ends `OwnerUnavailable` by its reader's
/// own wait at its ladder's end, on a healthy owner whose count of dropped
/// answers holds one for each of that GET's frames. The first waits on.
#[test]
fn a_ring_narrower_than_one_peers_parked_gets_drops_the_same_gets_answers_each_round() {
    let config = OwnerConfig {
        serve: ServeConfig {
            replies: 1,
            ..OWNER.serve
        },
        ..OWNER
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        let _open = open_upload(&mut scene);
        settle(&mut scene);
        let before = scene.owner.report().parked;
        let (first, second) = (get(&mut scene, 1, WAIT_US), get(&mut scene, 1, WAIT_US));
        let first_wire = scene.clients[1].get_wire(first).expect("a live request");
        let fetch = client_config(1).fetch;
        let ladder = ladder_us(&fetch);
        let mut wire = Wire::default();
        for _ in 0..(ladder + ladder / 10) / TURN_US {
            turn_watched(&mut scene, &mut wire, |_| false);
        }
        let ended =
            (scene.clients[1].terminal(second)).map(|ended| (ended.outcome, ended.decided_by));
        let report = scene.owner.report().parked;
        assert_eq!(
            (
                ended,
                report.answers_dropped - before.answers_dropped,
                wire.answers
                    .iter()
                    .all(|(_, request)| *request == first_wire),
            ),
            (
                Some((Outcome::Failed(Status::OwnerUnavailable), Decider::Wait)),
                u64::from(fetch.attempts) + 1,
                true,
            ),
            "the second GET's ending, the answers the ring dropped, one for each of its frames, and whether every answer sent names the first GET"
        );
        assert_eq!(
            (scene.clients[1].outcome(first), wire.lost),
            (None, 0),
            "the first GET, each of its frames answered, waits on"
        );
    });
}
