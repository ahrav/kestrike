//! An upload whose resends are spent asks its owner to settle it, or waits for the owner's result.
//!
//! When the resends of an upload's BEGIN or PREPARE are spent, the upload core's timer pass looks at what the
//! owner can do with what the client sent. The owner cannot publish an upload that has no prepared shape yet, or
//! one whose count of sent fragments is below its prepared fragment count: such an upload enters the cancel
//! state once and sends PUT CANCEL with status `TimedOut`, one first send and at most `attempts` resends, one
//! retry interval apart. The owner's PUT ERROR then decides it `Failed` with the owner's status, or `Unknown`
//! where the owner holds no evidence of the put; a PUT RESULT decides it `Published`; and with no reply it ends
//! `Unknown` at the earlier of the ladder's end and its deadline. The owner can publish an upload whose every
//! fragment counts as sent, and a prepared upload of no fragment: such an upload sends no CANCEL and no further
//! resend, keeps its source slots, and stays undecided until a late RESULT or ERROR settles it or its deadline
//! ends it `Unknown`.
//!
//! Every scene runs client 0 against the owner of the net tests' fixture, whose peer share is one put, with
//! the fixture's 20 resends at 3 ms: one ladder is `(20 + 1) * 3 ms = 63 ms`. A scene turns in steps of 100
//! microseconds on its scripted clock and polls both clients in every turn. An [`Episode`] is one upload of
//! client 0: it records the time, kind and status of each datagram of that upload the client's polls put on
//! the link, and the time of the first turn behind which the upload read decided, both counted from the `put`
//! call. Its link loses what the scene tells it to lose.
//!
//! Three scenes need an owner that received a fragment the client never counted as sent, which no send of a
//! client brings about: the count of sent fragments is never below the fragments a send call took. There the
//! caller supplies fragment 0 of two alone, and the scene hands the owner fragment 1 in a datagram it builds
//! in the client's session, by [`fragment_one`].
//!
//! Each test decides what it saw into plain values while its scene is alive and asserts behind the scene.

use std::cell::Cell;

use crate::sim::round::Actor;
use crate::storage::{CacheVersion, Crc32c};

use super::adapters::FRAGMENT;
use super::frame::{Header, Kind, Status, parse};
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, PRINCIPALS, client_config, key, payload};
use super::put_tests::{
    Scene, THREE_EXTENT_LENGTHS, fragmentable_storage, pin_holes, ready_upload_from, request,
    run_wait_scene, scene, scene_with,
};
use super::requests::RequestId;
use super::serve::ServeConfig;
use super::upload::{PrepareRefused, UploadOutcome};

const TTL_MS: u32 = 60_000;
/// The deadline of a scene's put: one second.
const SECOND_US: u64 = 1_000_000;
/// Turns a scene gives a step that the owner answers at once, such as an AUTHORITY or a READY.
const PROMPT_TURNS: u64 = 40;
/// Sequence numbers [`fragment_one`] stands ahead of the client's DATA frame: more than the client sends
/// behind that frame in any scene here, and inside the 128 entries of the owner's replay window.
const AHEAD: u64 = 100;

/// The fixture's retry interval, in microseconds.
fn fixture_retry_us() -> u64 {
    client_config(0).upload.retry_us
}

/// One ladder of the fixture, a first send and every resend, in microseconds.
fn fixture_ladder_us() -> u64 {
    let upload = client_config(0).upload;
    (u64::from(upload.attempts) + 1) * upload.retry_us
}

/// `count` sends of `kind` with `status`, one retry interval apart, the first at `from_us`.
fn ladder(kind: Kind, status: u16, from_us: u64, count: u64) -> Vec<(u64, Kind, u16)> {
    let retry_us = fixture_retry_us();
    (0..count)
        .map(|nth| (from_us + nth * retry_us, kind, status))
        .collect()
}

/// What the link loses of the owner's datagrams toward client 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Silence {
    /// Nothing.
    Off,
    /// Every datagram.
    On,
    /// Every datagram until the turn in which client 0 sends a PUT CANCEL of the episode's upload, and
    /// nothing from that turn's replies on.
    UntilCancel,
}

/// One upload of client 0, what the scene saw of it, and what its link loses.
struct Episode {
    id: RequestId,
    /// The scene's time at the `put` call; every time below counts from it.
    start_us: u64,
    /// Each datagram of the upload that client 0's polls put on the link: its time, kind and status.
    sent: Vec<(u64, Kind, u16)>,
    /// The time of the first turn behind which the upload read decided, and its outcome then.
    decided: Option<(u64, UploadOutcome)>,
    /// The kind of the upload's datagrams that the link loses toward the owner.
    lost: Option<Kind>,
    silence: Silence,
    /// Each PUT RESULT the link lost toward client 0, as the owner sent it.
    results: Vec<Vec<u8>>,
    /// The first DATA frame of the upload as client 0 sent it.
    sample: Option<Header>,
}

impl Episode {
    /// Starts a put of key `name` on client 0 that waits `wait_us`; its BEGIN leaves in the next turn, at the
    /// put's own time.
    fn begin(scene: &mut Scene<'_, '_>, name: u8, wait_us: u64) -> Self {
        let start_us = scene.turn * 100;
        let id = scene.clients[0]
            .put(key(name), CacheVersion(0), start_us, wait_us)
            .expect("premise: client 0 admits the put");
        Self {
            id,
            start_us,
            sent: Vec::new(),
            decided: None,
            lost: None,
            silence: Silence::Off,
            results: Vec::new(),
            sample: None,
        }
    }

    /// One turn of the scene in which both clients poll, client 0 first. `ahead` is queued toward the owner
    /// before client 0's poll, so the owner reads it ahead of what that poll sends.
    fn turn(&mut self, scene: &mut Scene<'_, '_>, ahead: Option<&[u8]>) {
        let crc = Crc32c::detect();
        let (start_us, wire) = (self.start_us, scene.clients[0].put_wire(self.id));
        let silence = Cell::new(self.silence);
        let Self {
            sent,
            lost,
            results,
            sample,
            ..
        } = self;
        scene.turn_then(
            &mut [
                (Actor::Client(0), &mut |clients, nets, now| {
                    if let Some(datagram) = ahead {
                        nets[0].borrow_mut().inject(1, datagram);
                    }
                    let before = nets[0].borrow().pending(1);
                    let _ = clients[0].poll(now);
                    let mut at = 0;
                    nets[0].borrow_mut().retain(1, |bytes| {
                        at += 1;
                        let Some(header) = (at > before)
                            .then(|| parse(crc, bytes, false).ok())
                            .flatten()
                            .map(|frame| frame.header())
                            .filter(|header| Some(header.request) == wire)
                        else {
                            return true;
                        };
                        sent.push((now - start_us, header.kind, header.status));
                        if header.kind == Kind::PutData {
                            sample.get_or_insert(header);
                        }
                        if header.kind == Kind::PutCancel && silence.get() == Silence::UntilCancel {
                            silence.set(Silence::Off);
                        }
                        Some(header.kind) != *lost
                    });
                }),
                (Actor::Client(1), &mut |clients, _, now| {
                    let _ = clients[1].poll(now);
                }),
            ],
            &mut |_, nets| {
                nets[0].borrow_mut().retain(0, |bytes| {
                    if silence.get() == Silence::Off {
                        return true;
                    }
                    let kind = parse(crc, bytes, false)
                        .ok()
                        .map(|frame| frame.header().kind);
                    if kind == Some(Kind::PutResult) {
                        results.push(bytes.to_vec());
                    }
                    false
                });
            },
        );
        self.silence = silence.get();
        if self.decided.is_none() {
            let turn_us = (scene.turn - 1) * 100 - self.start_us;
            self.decided = scene.clients[0]
                .put_outcome(self.id)
                .map(|outcome| (turn_us, outcome));
        }
    }

    /// Turns the scene until the upload reads decided, and at most for a second behind the `put` call.
    fn run(&mut self, scene: &mut Scene<'_, '_>) {
        while self.decided.is_none() && scene.turn * 100 <= self.start_us + SECOND_US {
            self.turn(scene, None);
        }
    }

    /// Turns the scene until the owner's AUTHORITY arrived and the client took the upload's lengths; the
    /// PREPARE leaves in the next turn.
    fn prepare(&mut self, scene: &mut Scene<'_, '_>, metadata_len: u32, body_len: u32) {
        for _ in 0..PROMPT_TURNS {
            self.turn(scene, None);
            match scene.clients[0].prepare(self.id, metadata_len, body_len, TTL_MS) {
                Err(PrepareRefused::Phase) => {}
                taken => return assert_eq!(taken, Ok(()), "premise: the client takes the lengths"),
            }
        }
        panic!("premise: the owner's AUTHORITY arrived");
    }

    /// Turns the scene until the owner's READY arrived and the client took fragment 0 of `object`; its DATA
    /// frame leaves in the next turn.
    fn supply_first(&mut self, scene: &mut Scene<'_, '_>, object: &[u8]) {
        let piece = &object[..FRAGMENT.min(object.len())];
        for _ in 0..PROMPT_TURNS {
            self.turn(scene, None);
            if scene.clients[0].supply(self.id, 0, piece).is_ok() {
                return;
            }
        }
        panic!("premise: the owner's READY arrived");
    }

    /// The PUT CANCEL frames the client sent for the upload: each one's time and status.
    fn cancels(&self) -> Vec<(u64, u16)> {
        self.sent
            .iter()
            .filter(|frame| frame.1 == Kind::PutCancel)
            .map(|frame| (frame.0, frame.2))
            .collect()
    }
}

/// The datagram of fragment 1 of the two-fragment `object` as client 0's session carries it: `sample`, the
/// DATA frame of fragment 0 the client sent, with fragment 1's place and bytes and a sequence number
/// [`AHEAD`] past it.
fn fragment_one(scene: &Scene<'_, '_>, sample: Header, object: &[u8]) -> Vec<u8> {
    let body = &object[FRAGMENT..];
    let header = Header {
        index: 1,
        offset: FRAGMENT as u64,
        datagram_len: body.len() as u32,
        sequence: sample.sequence + AHEAD,
        ..sample
    };
    scene.sealed(0, &header, body, |_| {})
}

/// A put the owner answers throughout publishes, and no PUT CANCEL leaves for it.
#[test]
fn a_put_the_owner_answers_publishes_and_sends_no_cancel() {
    let mut seen = None;
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(FRAGMENT, 71);
        let mut put = Episode::begin(&mut scene, 6, SECOND_US);
        put.prepare(&mut scene, 0, object.len() as u32);
        put.supply_first(&mut scene, &object);
        put.run(&mut scene);
        seen = Some((put.decided.map(|decided| decided.1), put.cancels()));
    });
    assert_eq!(seen, Some((Some(UploadOutcome::Published), vec![])));
}

/// With no reply at all, the BEGIN's resends are spent one ladder behind the put. The upload has no shape,
/// so it asks: PUT CANCEL with `TimedOut` leaves there and at each retry interval. With a deadline of one
/// second the CANCEL's own resends are spent first, a second ladder behind the first, and the upload ends
/// `Unknown` there behind 21 CANCEL frames; with a deadline of 100 ms the deadline ends it `Unknown` behind the
/// 13 CANCEL frames whose times lie ahead of it. Under the deadline of one second the caller cancels the put
/// a turn behind the CANCEL's first resend, inside its retry interval: the frames keep their times and
/// their status, and the upload its end.
#[test]
fn a_cancel_that_draws_no_reply_ends_unknown_at_the_earlier_of_its_ladder_s_end_and_the_deadline() {
    let ladder_us = fixture_ladder_us();
    for (wait_us, cancels, end_us) in [(SECOND_US, 21, 2 * ladder_us), (100_000, 13, 100_000)] {
        let mut seen = None;
        scene(&PRINCIPALS, |mut scene| {
            let mut put = Episode::begin(&mut scene, 6, wait_us);
            put.silence = Silence::On;
            if wait_us == SECOND_US {
                while put.decided.is_none()
                    && put.cancels().len() < 2
                    && scene.turn * 100 <= put.start_us + SECOND_US
                {
                    put.turn(&mut scene, None);
                }
                put.turn(&mut scene, None);
                scene.clients[0].cancel(put.id);
            }
            put.run(&mut scene);
            seen = Some((put.sent, put.decided));
        });
        let timed_out = Status::TimedOut as u16;
        let mut sent = ladder(Kind::PutBegin, 0, 0, 21);
        sent.extend(ladder(Kind::PutCancel, timed_out, ladder_us, cancels));
        assert_eq!(
            seen,
            Some((sent, Some((end_us, UploadOutcome::Unknown)))),
            "a deadline of {wait_us} microseconds"
        );
    }
}

/// A put whose every BEGIN the link loses has no shape when its resends are spent, so it asks. The owner,
/// which never saw the put, answers the one CANCEL that it cannot tell, and the upload ends `Unknown` in the
/// next turn.
#[test]
fn a_put_whose_begin_never_arrived_asks_and_ends_unknown_on_the_owner_s_answer() {
    let ladder_us = fixture_ladder_us();
    let mut seen = None;
    scene(&PRINCIPALS, |mut scene| {
        let mut put = Episode::begin(&mut scene, 6, SECOND_US);
        put.lost = Some(Kind::PutBegin);
        put.run(&mut scene);
        seen = Some((put.sent, put.decided));
    });
    let mut sent = ladder(Kind::PutBegin, 0, 0, 21);
    sent.push((ladder_us, Kind::PutCancel, Status::TimedOut as u16));
    assert_eq!(
        seen,
        Some((sent, Some((ladder_us + 100, UploadOutcome::Unknown))))
    );
}

/// What the scene of a PREPARE that the owner holds past the resends saw.
#[derive(Debug, PartialEq, Eq)]
struct Placement {
    /// Where the owner holds the first put while the client resends its PREPARE: the puts that wait for a
    /// free run, and whether the owner's count of receives the volume refused rose.
    held_in: (u32, bool),
    /// The first put's PREPARE frames, counted, and whether they left one retry interval apart.
    prepares: (usize, bool),
    /// The first put's PUT CANCEL frames: each one's time behind the first PREPARE, and its status.
    cancels: Vec<(u64, u16)>,
    /// The first put's outcome, and the time behind its first PREPARE at which it read decided.
    first: Option<(u64, UploadOutcome)>,
    /// The outcomes of peer A's next put, of another key, and of peer B's put of the first put's key.
    later: [Option<UploadOutcome>; 2],
    /// By how much the later puts raised the owner's counts of BEGINs it refused on the peer's share and on
    /// a fill in progress.
    refused: (u64, u64),
}

/// The first put's PREPARE names `lengths`, and the owner holds it unanswered while the client resends it. No
/// datagram is lost. Once the first put is decided, `release` runs, and then peer A puts another key and peer
/// B the first put's key, each an empty object.
fn held_prepare(
    mut scene: Scene<'_, '_>,
    lengths: (u32, u32),
    release: impl FnOnce(&mut Scene<'_, '_>, &mut Episode),
) -> Placement {
    let retry_us = fixture_retry_us();
    let receive_waits = scene.owner.put_report().receive_waits;
    let mut first = Episode::begin(&mut scene, 6, SECOND_US);
    first.prepare(&mut scene, lengths.0, lengths.1);
    for _ in 0..PROMPT_TURNS {
        first.turn(&mut scene, None);
    }
    let held = scene.owner.put_report();
    let held_in = (held.run_waiters, held.receive_waits > receive_waits);
    first.run(&mut scene);
    release(&mut scene, &mut first);
    let prepares: Vec<u64> = (first.sent.iter())
        .filter(|frame| frame.1 == Kind::PutPrepare)
        .map(|frame| frame.0)
        .collect();
    let behind = |time_us: u64| time_us - prepares[0];
    let before = scene.owner.put_report();
    let now_us = scene.turn * 100;
    let later = [(0, 7), (1, 6)].map(|(peer, name): (usize, u8)| {
        let put = scene.clients[peer].put(key(name), CacheVersion(0), now_us, SECOND_US);
        (peer, put.expect("premise: the client admits the put"))
    });
    for _ in 0..4 * PROMPT_TURNS {
        first.turn(&mut scene, None);
        for (peer, id) in later {
            let _ = scene.clients[peer].prepare(id, 0, 0, TTL_MS);
        }
    }
    let report = scene.owner.put_report();
    Placement {
        held_in,
        prepares: (
            prepares.len(),
            prepares
                .windows(2)
                .all(|pair| pair[1] - pair[0] == retry_us),
        ),
        cancels: (first.cancels().into_iter())
            .map(|(time_us, status)| (behind(time_us), status))
            .collect(),
        first: first
            .decided
            .map(|(time_us, outcome)| (behind(time_us), outcome)),
        later: later.map(|(peer, id)| scene.clients[peer].put_outcome(id)),
        refused: (
            report.refused_peer_share - before.refused_peer_share,
            report.refused_in_progress - before.refused_in_progress,
        ),
    }
}

/// The owner holds a PREPARE unanswered at two places. In its run wait: a three-extent object on a volume
/// whose free runs hold no extent, where the owner counts one put waiting for a run. In its priming phase: a
/// one-byte object, while the device is halted with
/// the four segment writes of peer B's six-fragment upload in flight, which hold every buffer a fill's first
/// receive needs, where the owner counts a receive the volume refused and no put waiting for a run; once
/// the first put is decided the device runs again and peer B's upload publishes. At
/// either place, one ladder behind the first PREPARE the resends are spent, the upload has sent none of its
/// fragments, and its one PUT CANCEL leaves. The owner ends the put with the CANCEL's own status, so the
/// upload ends `Failed(TimedOut)` in the next turn, and the owner then admits the peer's next put and
/// another peer's put of the key, each an empty object that publishes. An owner still holding the first put
/// refuses those two with `RequestPressure` and `InProgress`.
#[test]
fn a_put_whose_prepare_the_owner_holds_past_its_resends_is_cancelled_and_the_owner_admits_the_next_puts()
 {
    let ladder_us = fixture_ladder_us();
    let released = |held_in| {
        Some(Placement {
            held_in,
            prepares: (21, true),
            cancels: vec![(ladder_us, Status::TimedOut as u16)],
            first: Some((ladder_us + 100, UploadOutcome::Failed(Status::TimedOut))),
            later: [Some(UploadOutcome::Published); 2],
            refused: (0, 0),
        })
    };
    let mut seen = [None, None];
    run_wait_scene(fragmentable_storage(), OWNER, |scene| {
        let pins = pin_holes(scene.storage, 8);
        seen[0] = Some(held_prepare(scene, THREE_EXTENT_LENGTHS, |_, _| {}));
        drop(pins);
    });
    scene(&PRINCIPALS, |mut scene| {
        let other = payload(6 * FRAGMENT, 75);
        // Peer B's frames are the scene's own, under a request identity client 1 does not reach here.
        let at = request(3, 1);
        let serial = ready_upload_from(&mut scene, 1, at, 5, &other);
        scene.control.set_halted(true);
        for index in 0..6 {
            let (header, body) = scene.fragment(at, serial, &other, index);
            scene.inject_edited(1, &header, &body, |_| {});
            // The first two fragments fill a segment that stays staged; the other four arrive in one poll.
            scene.polls(u64::from(index == 1 || index == 5));
        }
        let writes = scene.owner.volume_report();
        assert_eq!(
            writes.writes_submitted - writes.writes_done,
            4,
            "premise: peer B's four segment writes are in flight"
        );
        seen[1] = Some(held_prepare(scene, (0, 1), |scene, first| {
            scene.control.set_halted(false);
            for _ in 0..PROMPT_TURNS {
                first.turn(scene, None);
            }
            assert_eq!(
                scene.owner.put_report().published,
                1,
                "premise: peer B's upload published once the device ran again"
            );
        }));
    });
    assert_eq!(
        seen,
        [released((1, false)), released((0, true))],
        "a PREPARE held in the run wait, and one held in the priming phase"
    );
}

/// What the owner's device does once the scene has handed the owner fragment 1, which the client never sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Device {
    /// It runs, so the owner publishes long before the resends are spent.
    Runs,
    /// It takes no step from the turn that hands the owner the fragment until the upload reads decided, so
    /// the write the owner submitted behind the fragment is in flight when the owner reads the PUT CANCEL.
    Halted,
}

/// What the scene of an upload whose owner holds a fragment the client never sent saw.
#[derive(Debug, PartialEq, Eq)]
struct Asked {
    /// The upload's PUT CANCEL frames: each one's time behind the turn that found the resends spent, and
    /// its status.
    cancels: Vec<(u64, u16)>,
    /// The upload's outcome, and the time behind that turn at which it read decided.
    decided: Option<(u64, UploadOutcome)>,
    /// Writes the owner's volume had submitted and not finished behind the turn in which the upload read
    /// decided.
    in_flight: u64,
    /// Whether a lookup finds the key once the owner's writes ended.
    visible: bool,
}

/// An upload of two fragments whose caller supplies fragment 0 alone. Behind the owner's receipt of it the
/// link loses every reply, and the scene hands the owner fragment 1 in the next turn, from which the device
/// does what `device` says. The receipt restarted the
/// count of sends, so the PREPARE leaves 21 times more, and the retry behind the last finds the resends
/// spent with one of two fragments counted as sent: the upload asks, and the link carries the owner's replies
/// again from that turn on. Once the upload is decided the device runs.
fn asked(config: OwnerConfig, device: Device) -> Asked {
    let ladder_us = fixture_ladder_us();
    let mut seen = None;
    scene_with(config, &PRINCIPALS, |mut scene| {
        let object = payload(FRAGMENT + 1, 72);
        let mut put = Episode::begin(&mut scene, 6, SECOND_US);
        put.prepare(&mut scene, 0, object.len() as u32);
        put.supply_first(&mut scene, &object);
        let id = put.id;
        let base = |scene: &Scene<'_, '_>| scene.clients[0].put_receipt(id).map(|at| at.1);
        for _ in 0..PROMPT_TURNS {
            if base(&scene) == Some(1) {
                break;
            }
            put.turn(&mut scene, None);
        }
        assert_eq!(
            base(&scene),
            Some(1),
            "premise: the owner receipted fragment 0"
        );
        put.silence = Silence::UntilCancel;
        let sample = put.sample.expect("premise: fragment 0 left");
        let fragment = fragment_one(&scene, sample, &object);
        let resends_from = put.sent.len();
        scene.control.set_halted(device == Device::Halted);
        put.turn(&mut scene, Some(&fragment));
        let mut spent_us = None;
        while put.decided.is_none() && scene.turn * 100 <= put.start_us + SECOND_US {
            spent_us = put.sent.get(resends_from).map(|first| first.0 + ladder_us);
            put.turn(&mut scene, None);
        }
        let writes = scene.owner.volume_report();
        let in_flight = writes.writes_submitted - writes.writes_done;
        scene.control.set_halted(false);
        for _ in 0..PROMPT_TURNS {
            put.turn(&mut scene, None);
        }
        let spent_us = spent_us.expect("premise: the PREPARE was resent");
        seen = Some(Asked {
            cancels: (put.cancels().into_iter())
                .map(|(time_us, status)| (time_us - spent_us, status))
                .collect(),
            decided: (put.decided).map(|(time_us, outcome)| (time_us - spent_us, outcome)),
            in_flight,
            visible: scene.visible(6),
        });
    });
    seen.expect("the scene ran")
}

/// An owner that published the put and retains its terminal answers the give-up's CANCEL with the PUT
/// RESULT, and the upload ends `Published`. An owner whose retained terminal expired, here one whose longest
/// wait and retention are 10 ms each, answers that it cannot tell, and the upload ends `Unknown`, which is
/// true of a put that was published: the CANCEL asked, and its own status decided nothing.
#[test]
fn a_cancel_draws_the_result_of_a_published_put_and_ends_unknown_once_the_owner_forgot_it() {
    let asks_once = vec![(0, Status::TimedOut as u16)];
    assert_eq!(
        asked(OWNER, Device::Runs),
        Asked {
            cancels: asks_once.clone(),
            decided: Some((100, UploadOutcome::Published)),
            in_flight: 0,
            visible: true,
        }
    );
    let forgetful = OwnerConfig {
        serve: ServeConfig {
            max_wait_us: 10_000,
            linger_us: 10_000,
            ..OWNER.serve
        },
        ..OWNER
    };
    assert_eq!(
        asked(forgetful, Device::Runs),
        Asked {
            cancels: asks_once,
            decided: Some((100, UploadOutcome::Unknown)),
            in_flight: 0,
            visible: true,
        }
    );
}

/// An owner that reads the give-up's CANCEL while the upload's last write is in flight ends the put with the
/// CANCEL's status and publishes nothing. The device is halted from the turn that hands the owner the
/// object's last fragment, so the write the owner submitted behind it is still in flight when the upload is
/// decided, and once the device runs again the key stays absent. The other order, a publication ahead of the
/// CANCEL, is the first scene of the test above.
#[test]
fn a_cancel_the_owner_reads_ahead_of_the_publication_fails_the_put_with_nothing_published() {
    assert_eq!(
        asked(OWNER, Device::Halted),
        Asked {
            cancels: vec![(0, Status::TimedOut as u16)],
            decided: Some((100, UploadOutcome::Failed(Status::TimedOut))),
            in_flight: 1,
            visible: false,
        }
    );
}

/// The deadline of an upload that waits, and the time midway through its wait at which a scene looks at it.
const WAIT_US: u64 = 300_000;
const MIDWAY_US: u64 = 200_000;

/// What the scene of an upload the owner can publish saw.
#[derive(Debug, PartialEq, Eq)]
struct Waited {
    /// The upload's PREPARE frames behind the last reply it took, counted, and whether its last datagram of
    /// any kind left in the turn of the last of them.
    prepares: (usize, bool),
    /// The upload's PUT CANCEL frames, counted.
    cancels: usize,
    /// Source slots of client 0 that hold a fragment: midway through the wait, and once the upload is decided.
    held: [usize; 2],
    decided: Option<(u64, UploadOutcome)>,
}

/// Source slots of client 0 that hold a fragment.
fn held(scene: &Scene<'_, '_>) -> usize {
    (scene.clients[0].sources().iter())
        .filter(|slot| slot.piece().is_some())
        .count()
}

/// An upload of `body_len` bytes, no fragment or one, that the owner can publish on what it was sent: the
/// caller supplies the one fragment, and from the turn that sends the last of the upload's lengths and
/// bytes the link loses every reply. The owner publishes; with `late_result` the scene delivers its PUT RESULT
/// midway through the wait.
fn waited(body_len: usize, late_result: bool) -> Waited {
    let mut seen = None;
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(body_len, 73);
        let mut put = Episode::begin(&mut scene, 6, WAIT_US);
        put.prepare(&mut scene, 0, body_len as u32);
        if !object.is_empty() {
            put.supply_first(&mut scene, &object);
        }
        put.silence = Silence::On;
        let resends_from = put.sent.len();
        while scene.turn * 100 < put.start_us + MIDWAY_US {
            put.turn(&mut scene, None);
        }
        let midway = held(&scene);
        if late_result {
            let result = put.results.first().expect("premise: the owner published");
            scene.nets[0].borrow_mut().inject(0, result);
        }
        put.run(&mut scene);
        let prepares: Vec<u64> = (put.sent[resends_from..].iter())
            .filter(|frame| frame.1 == Kind::PutPrepare)
            .map(|frame| frame.0)
            .collect();
        seen = Some(Waited {
            prepares: (
                prepares.len(),
                prepares.last() == put.sent.last().map(|frame| &frame.0),
            ),
            cancels: put.cancels().len(),
            held: [midway, held(&scene)],
            decided: put.decided,
        });
    });
    seen.expect("the scene ran")
}

/// An empty prepared upload whose PREPARE draws no reply, and an upload whose one fragment was sent and whose
/// READY was the owner's last reply: each resends its PREPARE for one ladder and then sends nothing more, no
/// PUT CANCEL among it, keeps the fragment it holds, and ends `Unknown` at its deadline. The owner's RESULT,
/// delivered midway through that wait, publishes it there.
#[test]
fn a_put_the_owner_can_publish_sends_nothing_behind_its_spent_resends_and_waits_for_the_result() {
    for body_len in [0, FRAGMENT / 2] {
        let fragments = usize::from(body_len > 0);
        let waiting = |decided| Waited {
            prepares: (21, true),
            cancels: 0,
            held: [fragments, 0],
            decided: Some(decided),
        };
        assert_eq!(
            waited(body_len, false),
            waiting((WAIT_US, UploadOutcome::Unknown)),
            "{body_len} bytes and no reply"
        );
        assert_eq!(
            waited(body_len, true),
            waiting((MIDWAY_US, UploadOutcome::Published)),
            "{body_len} bytes and a late RESULT"
        );
    }
}
