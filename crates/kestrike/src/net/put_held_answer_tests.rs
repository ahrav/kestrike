//! The owner answers repeated PREPAREs while its PUT awaits READY, so a client's resend count measures the
//! owner's silence.
//!
//! Client 0 uploads through its own state machine under the upload values of [`client_config`]. Each run
//! records the first outcome the client reads and the time elapsed since the PREPARE's first send.

use crate::sim::round::Actor;
use crate::storage::owner_fixture::{SimControl, write_tokens};
use crate::storage::{CacheVersion, Crc32c, IO_UNIT};

use super::adapters::FRAGMENT;
use super::frame::{Kind, Status, parse};
use super::geometry::FragmentGeometry;
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, PRINCIPALS, client_config, key, payload};
use super::put::PutConfig;
use super::put_tests::{
    Scene, error, fragmentable_storage, pin_holes, prepare, ready_upload, request, run_wait_scene,
    scene,
};
use super::put_waiter_bound_tests::settle;
use super::requests::RequestId;
use super::upload::UploadOutcome;

/// The deadline of client 0's upload, past every run's last turn.
const WAIT_US: u64 = 2_000_000;
const TTL_MS: u32 = 60_000;
/// Fragments of peer 1's upload: four segment writes, every write command the standard volume admits.
const LOAD_FRAGMENTS: usize = 6;
/// Units of the run waiter's one extent, above the fragmented volume's longest free run of 41.
const UNITS: u32 = 50;
/// PREPAREs of the run waiter's client that the wire loses before one reaches the owner.
const LOST: u32 = 3;

/// What one run saw of client 0's upload.
#[derive(Debug)]
struct Seen {
    /// Whether the owner held the upload's PUT live and short of its READY through the run's wait.
    held: bool,
    /// The first outcome the client read, and the microseconds since the PREPARE's first send.
    first: Option<(u64, UploadOutcome)>,
    /// The outcome at the run's end.
    last: Option<UploadOutcome>,
    /// The owner's publications at the run's end.
    published: u64,
}

/// The time of client 0's PREPARE and the first outcome the client read.
#[derive(Default)]
struct Watch {
    prepared_us: Option<u64>,
    first: Option<(u64, UploadOutcome)>,
}

impl Watch {
    /// Prepares upload `id` once its authority arrived, and records the time.
    fn prepare(&mut self, scene: &mut Scene<'_, '_>, id: RequestId, lengths: (u32, u32)) {
        if self.prepared_us.is_none()
            && scene.clients[0]
                .prepare(id, lengths.0, lengths.1, TTL_MS)
                .is_ok()
        {
            self.prepared_us = Some(scene.turn * 100);
        }
    }

    fn read(&mut self, scene: &Scene<'_, '_>, id: RequestId) {
        if let (None, Some(prepared_us), Some(outcome)) = (
            self.first,
            self.prepared_us,
            scene.clients[0].put_outcome(id),
        ) {
            self.first = Some((scene.turn * 100 - prepared_us, outcome));
        }
    }

    /// Microseconds since the PREPARE's first send; zero ahead of it.
    fn since(&self, scene: &Scene<'_, '_>) -> u64 {
        self.prepared_us.map_or(0, |at| scene.turn * 100 - at)
    }
}

fn kind_of(bytes: &[u8]) -> Option<Kind> {
    parse(Crc32c::detect(), bytes, false)
        .ok()
        .map(|frame| frame.header().kind)
}

/// What a turn does beside client 0's poll, the links, the device's tick and the owner's poll.
#[derive(Clone, Copy, Default)]
struct Turn {
    /// The owner's action holds every write the device has pending after its poll, so the device keeps each
    /// write open until [`resume`].
    stopped: bool,
    /// The owner's action takes every frame toward client 0 off the wire after its poll.
    dead: bool,
    /// Client 0's action takes its PREPAREs off the wire after its poll.
    lossy: bool,
}
impl Turn {
    const STOPPED: Self = Self {
        stopped: true,
        dead: false,
        lossy: false,
    };
}

/// One turn of the scene with client 0's poll, as `shape` gives it; returns the PREPAREs the wire lost.
fn turn(scene: &mut Scene<'_, '_>, shape: Turn) -> u32 {
    let mut lost = 0;
    scene.turn_then(
        &mut [(Actor::Client(0), &mut |clients, nets, now| {
            let _ = clients[0].poll(now);
            if shape.lossy {
                nets[0].borrow_mut().retain(1, |bytes| {
                    let prepare = kind_of(bytes) == Some(Kind::PutPrepare);
                    lost += u32::from(prepare);
                    !prepare
                });
            }
        })],
        &mut |control, nets| {
            if shape.stopped {
                hold(control);
            }
            if shape.dead {
                nets[0].borrow_mut().retain(0, |_| false);
            }
        },
    );
    lost
}

fn hold(control: &SimControl) {
    for token in write_tokens(control) {
        let _ = control.try_hold(token);
    }
}

fn resume(scene: &Scene<'_, '_>) {
    for token in write_tokens(&scene.control) {
        scene.control.release(token);
    }
}

/// Supplies `object`'s fragments from `*next` on, in order, while the upload takes them.
fn supply(scene: &mut Scene<'_, '_>, id: RequestId, object: &[u8], next: &mut u32) {
    let Some(first) = scene.clients[0].put_first(id) else {
        return;
    };
    let total = object.len() as u64;
    while u64::from(*next) < FragmentGeometry::cut_fragments(first, total) {
        let range = FragmentGeometry::cut_fragment(first, *next, total);
        let piece = &object[range.start as usize..range.end as usize];
        if scene.clients[0].supply(id, *next, piece).is_err() {
            return;
        }
        *next += 1;
    }
}

fn take_every_command(scene: &mut Scene<'_, '_>) -> (u64, usize) {
    let load = payload(LOAD_FRAGMENTS * FRAGMENT, 16);
    let (at, serial) = ready_upload(scene, &load);
    for batch in [0..2, 2..LOAD_FRAGMENTS as u32] {
        for index in batch {
            let (header, body) = scene.fragment(at, serial, &load, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(3);
    }
    hold(&scene.control);
    let report = scene.owner.volume_report();
    let open = report.writes_submitted - report.writes_done;
    scene.owner.bound_open_writes(open as u32);
    (open, scene.owner.volume_write_room())
}

/// Client 0's upload of one fragment, whose PREPARE arrives while peer 1's upload holds every write command
/// and the device holds each write open. The stop lasts `stop_us` from the PREPARE's first send. With
/// `dead_from_us`, the wire drops every frame toward client 0 from that time since the PREPARE on.
fn behind_a_stop(stop_us: u64, dead_from_us: Option<u64>) -> Seen {
    let mut seen = None;
    scene(&PRINCIPALS, |mut scene| {
        let (open, room) = take_every_command(&mut scene);
        let object = payload(FRAGMENT, 17);
        let id = scene.clients[0]
            .put(key(6), CacheVersion(0), scene.turn * 100, WAIT_US)
            .expect("the client admits its PUT");
        let (mut watch, mut held) = (Watch::default(), None);
        for _ in 0..stop_us / 100 + 400 {
            if watch.since(&scene) >= stop_us {
                break;
            }
            watch.prepare(&mut scene, id, (0, object.len() as u32));
            let dead = watch.prepared_us.is_some()
                && dead_from_us.is_some_and(|from| watch.since(&scene) >= from);
            turn(
                &mut scene,
                Turn {
                    dead,
                    ..Turn::STOPPED
                },
            );
            watch.read(&scene, id);
            if held.is_none() && watch.since(&scene) >= 30_000 {
                held = Some(
                    (open, room) == (4, 0)
                        && scene.live() == 2
                        && scene.owner.put_report().published == 0
                        && scene.clients[0].put_first(id).is_none(),
                );
            }
        }
        if dead_from_us.is_none() {
            resume(&scene);
        }
        let mut next = 0;
        for _ in 0..400 {
            supply(&mut scene, id, &object, &mut next);
            turn(
                &mut scene,
                Turn {
                    dead: dead_from_us.is_some(),
                    ..Turn::default()
                },
            );
            watch.read(&scene, id);
        }
        seen = Some(Seen {
            held: held == Some(true),
            first: watch.first,
            last: scene.clients[0].put_outcome(id),
            published: scene.owner.put_report().published,
        });
    });
    seen.expect("the scene ran its body")
}

/// Client 0's upload of one extent of [`UNITS`] units on the fragmented volume, under a run-wait span of the
/// client's resends times its retry time. The wire loses the client's first [`LOST`] PREPAREs. With `run_us`,
/// a run forms that long after the owner's wait began.
fn behind_a_run_wait(run_us: Option<u64>) -> Seen {
    let upload = client_config(0).upload;
    let config = OwnerConfig {
        put: PutConfig {
            run_wait_us: u64::from(upload.attempts) * upload.retry_us,
            ..OWNER.put
        },
        ..OWNER
    };
    let mut seen = None;
    run_wait_scene(fragmentable_storage(), config, |mut scene| {
        let mut pins = pin_holes(scene.storage, 8);
        settle(&mut scene);
        let metadata_len = UNITS * IO_UNIT as u32 - 2048;
        let object = payload(metadata_len as usize + 1, 19);
        let id = scene.clients[0]
            .put(key(10), CacheVersion(0), scene.turn * 100, WAIT_US)
            .expect("the client admits its PUT");
        let mut watch = Watch::default();
        let (mut lost, mut waited_us, mut held, mut formed, mut next) = (0, None, None, false, 0);
        for _ in 0..3_000 {
            watch.prepare(&mut scene, id, (metadata_len, 1));
            let shape = Turn {
                lossy: lost < LOST,
                ..Turn::default()
            };
            lost += turn(&mut scene, shape);
            watch.read(&scene, id);
            let waiting = scene.owner.put_report().run_waiters == 1 && scene.live() == 1;
            if waited_us.is_none() && waiting {
                waited_us = Some(scene.turn * 100);
            }
            let waited = waited_us.map_or(0, |at| scene.turn * 100 - at);
            if held.is_none() && waited >= 30_000 {
                held = Some(waiting && lost == LOST);
            }
            if !formed && run_us.is_some_and(|run_us| waited >= run_us) {
                pins.remove(0).cancel().unwrap();
                formed = true;
            }
            supply(&mut scene, id, &object, &mut next);
            if matches!(
                scene.clients[0].put_outcome(id),
                Some(UploadOutcome::Published | UploadOutcome::Failed(_))
            ) {
                break;
            }
        }
        seen = Some(Seen {
            held: held == Some(true),
            first: watch.first,
            last: scene.clients[0].put_outcome(id),
            published: scene.owner.put_report().published,
        });
        drop(pins);
    });
    seen.expect("the scene ran its body")
}
fn a_stop_ends_no_upload_unknown(stop_us: u64) {
    let seen = behind_a_stop(stop_us, None);
    assert!(
        seen.held,
        "premise: 30 ms into the stop peer 1's upload holds the volume's four write commands, and the owner \
         holds client 0's PUT live with no READY sent: {seen:?}"
    );
    assert!(
        matches!(seen.first, Some((at, UploadOutcome::Published)) if at > stop_us),
        "the owner answers each PREPARE that comes again through a stop of {stop_us} microseconds, so the \
         first outcome the client reads is Published, after the stop; the wrong form leaves the resends \
         unanswered and the client ends the upload Unknown 63 ms after its PREPARE: {seen:?}"
    );
    assert_eq!(
        (seen.last, seen.published),
        (Some(UploadOutcome::Published), 2),
        "both uploads publish once the device ends its writes: {seen:?}"
    );
}

#[test]
fn a_put_that_waits_out_a_device_stop_of_100_ms_for_a_write_command_publishes() {
    a_stop_ends_no_upload_unknown(100_000);
}

#[test]
fn a_put_that_waits_out_a_device_stop_of_300_ms_for_a_write_command_publishes() {
    a_stop_ends_no_upload_unknown(300_000);
}

/// The count begins again at each answer, so the upload ends `Unknown` one budget after the last answer the
/// client took: the owner sent that answer at most one retry time before the wire went dead.
#[test]
fn an_upload_ends_unknown_one_resend_budget_after_the_owner_s_last_answer() {
    let upload = client_config(0).upload;
    let budget_us = u64::from(upload.attempts) * upload.retry_us;
    for answered_us in [0, 30_000] {
        let seen = behind_a_stop(answered_us + 2 * budget_us, Some(answered_us));
        assert!(
            seen.held,
            "premise: the owner holds client 0's PUT with no READY sent: {seen:?}"
        );
        let earliest = answered_us.saturating_sub(upload.retry_us) + budget_us;
        let latest = answered_us + budget_us + 2 * upload.retry_us;
        assert!(
            matches!(
                seen.first,
                Some((at, UploadOutcome::Unknown)) if (earliest..=latest).contains(&at)
            ),
            "an owner that answers for {answered_us} microseconds and then sends nothing ends the upload \
             Unknown between {earliest} and {latest} microseconds after its PREPARE; the wrong forms end it \
             while the owner still answers, or keep it past the budget of a silent owner: {seen:?}"
        );
        assert_eq!(seen.last, Some(UploadOutcome::Unknown), "{seen:?}");
    }
}

#[test]
fn a_run_waiter_whose_run_forms_55_ms_into_its_span_publishes() {
    let seen = behind_a_run_wait(Some(55_000));
    assert!(
        seen.held,
        "premise: the wire lost three PREPAREs, and 30 ms into its span the PUT is the one run waiter: {seen:?}"
    );
    assert!(
        matches!(seen.first, Some((at, UploadOutcome::Published)) if at >= 64_000),
        "the run forms 64 ms after the client's first PREPARE, inside the owner's span of 60 ms that began \
         9 ms later, and the upload publishes; the wrong form leaves the waiter's PREPAREs unanswered and \
         the client ends the upload Unknown at 63 ms, one millisecond ahead of the run: {seen:?}"
    );
    assert_eq!(seen.published, 1, "{seen:?}");
}

#[test]
fn a_run_waiter_whose_span_ends_reads_the_owner_s_refusal() {
    let seen = behind_a_run_wait(None);
    assert!(
        seen.held,
        "premise: the wire lost three PREPAREs, and 30 ms into its span the PUT is the one run waiter: {seen:?}"
    );
    assert!(
        matches!(
            seen.first,
            Some((at, UploadOutcome::Failed(Status::StoragePressure))) if at >= 69_000
        ),
        "the span ends 69 ms after the client's first PREPARE and the client reads the owner's refusal; the \
         wrong form ends the upload Unknown at 63 ms, ahead of the refusal: {seen:?}"
    );
    assert_eq!(seen.published, 0, "{seen:?}");
}

fn answers(scene: &mut Scene<'_, '_>) -> Vec<(Kind, u64, Option<Status>)> {
    let replies = scene.replies(0);
    replies
        .iter()
        .map(|reply| (reply.kind, reply.allocation, error(reply)))
        .collect()
}

/// Peer 0's frames are scripted. Its PUT waits to prime while peer 1's upload holds every write command.
#[test]
fn a_prepare_that_comes_again_for_a_put_that_waits_to_prime_draws_the_put_s_authority() {
    scene(&PRINCIPALS, |mut scene| {
        assert_eq!(
            take_every_command(&mut scene),
            (4, 0),
            "premise: peer 1's upload holds the volume's four write commands"
        );
        let at = request(1, 1);
        let serial = scene.begin(0, at, 6);
        let first = scene.frame(0, Kind::PutPrepare, at, 6, prepare(serial, 100, 60_000));
        scene.inject(0, &first);
        scene.turns(24);
        assert_eq!(
            (answers(&mut scene), scene.live()),
            (vec![], 2),
            "the PREPARE reserves the PUT, which waits for a write command, and 24 turns with no frame of its \
             client draw no frame of the owner; the wrong form sends an answer that no PREPARE asked for"
        );
        let again = scene.frame(0, Kind::PutPrepare, at, 6, prepare(serial, 100, 60_000));
        scene.inject(0, &again);
        scene.turns(4);
        let replies = scene.replies(0);
        let drawn: Vec<_> = replies
            .iter()
            .map(|reply| {
                (
                    reply.kind,
                    reply.allocation,
                    (reply.total, reply.count, reply.grant, reply.status),
                )
            })
            .collect();
        assert_eq!(
            drawn,
            [(Kind::PutAuthority, serial, (0, 0, 0, 0))],
            "the PREPARE that comes again draws one PUT AUTHORITY of the PUT's serial; the wrong form sends \
             nothing, and a client counts that PREPARE as unanswered"
        );
        assert_eq!(scene.live(), 2, "the answer leaves the PUT as it stood");
        let other = scene.frame(0, Kind::PutPrepare, at, 6, prepare(serial, 101, 60_000));
        assert_eq!(
            (error(&scene.one(0, &other)), scene.live()),
            (Some(Status::ConflictingRequest), 2),
            "a PREPARE of another shape is refused as in every stage, and the PUT stands"
        );
        resume(&scene);
        scene.turns(24);
        let kinds: Vec<_> = answers(&mut scene).iter().map(|answer| answer.0).collect();
        assert_eq!(
            kinds,
            [Kind::PutReady],
            "once the device ends its writes the PUT primes: one READY, with no frame of its client"
        );
    });
}
