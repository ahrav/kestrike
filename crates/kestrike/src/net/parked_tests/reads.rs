//! A GET waits while its device read is stalled and the owner sends PARKED replies.

use crate::net::adapters::{FRAGMENT, upload};
use crate::net::client::ClientConfig;
use crate::net::fetch::{Decider, Outcome};
use crate::net::frame::Status;
use crate::net::owner::{OwnerConfig, OwnerError};
use crate::net::owner_tests::{OWNER, PRINCIPALS, client_config, key, payload};
use crate::net::parked::{PLANT, Plant};
use crate::net::put_tests::{Scene, scene, scene_built};
use crate::net::requests::RequestId;
use crate::net::serve::ServeConfig;
use crate::net::session::Caps;
use crate::net::upload::UploadOutcome;
use crate::sim::round::Actor;
use crate::storage::owner_fixture::Fault;
use crate::storage::{DeviceStatus, Operation};

use super::{NAME, drive, fragment};

const TURN_US: u64 = 100;
const WAIT_US: u64 = 30_000_000;
const SPAN_US: u64 = 100_000;
const CAPPED_US: u64 = 24_000;
const LADDER_US: u64 = 693_000;
const LIMIT: u64 = 400_000;

struct Disk {
    before: usize,
    after: usize,
    stopped_us: Option<u64>,
    resumed: bool,
    period: u64,
}

impl Disk {
    fn stopping(scene: &Scene<'_, '_>, after: usize) -> Self {
        Self {
            before: scene.control.delivered(Operation::Read),
            after,
            stopped_us: None,
            resumed: false,
            period: 1,
        }
    }

    fn slow(scene: &Scene<'_, '_>, period: u64) -> Self {
        Self {
            resumed: true,
            period,
            ..Self::stopping(scene, 0)
        }
    }

    fn resume(&mut self, scene: &Scene<'_, '_>) {
        self.resumed = true;
        for command in scene.control.held() {
            scene.control.release(command.token);
        }
    }
}

fn turn(scene: &mut Scene<'_, '_>, disk: &mut Disk) {
    let now = scene.turn * TURN_US;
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
            let pending = || {
                (control.held().into_iter())
                    .filter(|command| command.operation == Operation::Read && !command.posted)
            };
            if disk.period > 1 {
                let ticks = (now / TURN_US + 1).is_multiple_of(disk.period);
                for command in pending() {
                    if ticks {
                        control.release(command.token);
                    } else {
                        let _ = control.try_hold(command.token);
                    }
                }
                return;
            }
            let delivered = control.delivered(Operation::Read) - disk.before;
            if disk.resumed || delivered < disk.after {
                return;
            }
            disk.stopped_us.get_or_insert(now);
            for command in pending() {
                let _ = control.try_hold(command.token);
            }
        },
    );
}

fn turn_without_owner(scene: &mut Scene<'_, '_>) {
    let (turn, now) = (scene.turn, scene.turn * TURN_US);
    for net in &scene.nets {
        net.borrow_mut().advance(turn);
    }
    for client in &mut scene.clients {
        let _ = client.poll(now);
    }
    scene.turn += 1;
}

#[derive(Clone, Copy)]
enum Then {
    Resumes(u64),
    OwnerStops(u64),
    OwnerCloses(u64),
    ReadFails(u64),
}

#[derive(Debug)]
struct Read {
    outcomes: Vec<Option<Outcome>>,
    deciders: Vec<Option<Decider>>,
    bytes: Vec<Vec<u8>>,
    admitted_us: u64,
    stopped_us: Option<u64>,
    ended_us: u64,
    answers: u64,
    dropped: u64,
    counted: u64,
}

impl Read {
    fn one(&self) -> (Option<Outcome>, Option<Decider>) {
        (self.outcomes[0], self.deciders[0])
    }

    fn after_stall_us(&self) -> u64 {
        self.ended_us - self.stopped_us.expect("the disk stalled")
    }
}

fn pending_reads(scene: &Scene<'_, '_>) -> Vec<crate::storage::CommandToken> {
    (scene.control.held().into_iter())
        .filter(|command| command.operation == Operation::Read && !command.posted)
        .map(|command| command.token)
        .collect()
}

fn reads(
    scene: &mut Scene<'_, '_>,
    (reader, name, count): (usize, u8, usize),
    mut disk: Disk,
    then: Then,
    wait_us: u64,
) -> Read {
    let admitted_us = scene.turn * TURN_US;
    let parked = scene.owner.report().parked;
    let counted = scene.clients[reader].fetch_report().parked_answers;
    let ids: Vec<RequestId> = (0..count)
        .map(|_| {
            scene.clients[reader]
                .get(key(name), 0, 1 << 20, admitted_us, wait_us)
                .expect("the reader admits the GET")
        })
        .collect();
    let mut bytes = vec![Vec::new(); count];
    let (mut owner_runs, mut acted) = (true, false);
    for _ in 0..LIMIT {
        if owner_runs {
            turn(scene, &mut disk);
        } else {
            turn_without_owner(scene);
        }
        for (id, bytes) in ids.iter().zip(&mut bytes) {
            while let Some(fragment) = scene.clients[reader].take(*id) {
                bytes.extend_from_slice(fragment.bytes());
            }
        }
        if (ids.iter()).all(|id| scene.clients[reader].outcome(*id).is_some()) {
            break;
        }
        let now = scene.turn * TURN_US;
        let due = |at: u64| disk.stopped_us.is_some_and(|stopped| now - stopped >= at);
        match then {
            Then::Resumes(at) if due(at) && !disk.resumed => disk.resume(scene),
            Then::OwnerStops(at) if due(at) => owner_runs = false,
            Then::OwnerCloses(at) if due(at) && !acted => {
                acted = true;
                let _ = scene.owner.close(now);
            }
            Then::ReadFails(at) if due(at) && !acted => {
                acted = true;
                for token in pending_reads(scene) {
                    let status = DeviceStatus::Kernel(-libc::EIO);
                    scene.control.fault(token, Fault::Status(status));
                }
                disk.resume(scene);
            }
            _ => {}
        }
    }
    let ends: Vec<_> = (ids.iter())
        .map(|id| scene.clients[reader].terminal(*id))
        .collect();
    let report = scene.owner.report().parked;
    let read = Read {
        outcomes: ends.iter().map(|end| end.map(|end| end.outcome)).collect(),
        deciders: (ends.iter())
            .map(|end| end.map(|end| end.decided_by))
            .collect(),
        bytes,
        admitted_us,
        stopped_us: disk.stopped_us,
        ended_us: (ends.iter().flatten())
            .map(|end| end.decided_us)
            .max()
            .unwrap_or(0),
        answers: report.answers - parked.answers,
        dropped: report.answers_dropped - parked.answers_dropped,
        counted: scene.clients[reader].fetch_report().parked_answers - counted,
    };
    if !disk.resumed {
        disk.resume(scene);
    }
    for id in ids {
        if scene.clients[reader].outcome(id).is_some() {
            let _ = scene.clients[reader].retire(id);
        }
    }
    read
}

const LEN: usize = 5 * FRAGMENT - 100;

fn publish(scene: &mut Scene<'_, '_>) -> Vec<u8> {
    let object = payload(LEN, 61);
    let id = upload(scene, NAME, &object, WAIT_US);
    let mut next = 0;
    for _ in 0..4_000 {
        if scene.clients[0].put_outcome(id).is_some() {
            break;
        }
        let supplied = (next as usize) * FRAGMENT < LEN
            && (scene.clients[0].supply(id, next, fragment(&object, next))).is_ok();
        if supplied {
            next += 1;
        } else {
            drive(scene, 1);
        }
    }
    assert_eq!(
        scene.clients[0].put_outcome(id),
        Some(UploadOutcome::Published),
        "premise: the object publishes"
    );
    object
}

fn drained(scene: &mut Scene<'_, '_>) {
    for _ in 0..4_000 {
        let census = scene.owner.census();
        if census.active + census.draining == 0 {
            return;
        }
        drive(scene, 1);
    }
    panic!("the owner's requests drained");
}

fn answers_fit(read: &Read, stall_us: u64) -> bool {
    let fits =
        |count: u64| count <= stall_us / SPAN_US && count + 1 >= stall_us / (SPAN_US + CAPPED_US);
    fits(read.answers) && fits(read.counted) && read.counted <= read.answers && read.dropped == 0
}

const ROWS: [(&str, u8, usize, u64); 3] = [
    ("before START for 750 ms", 1, 0, 750_000),
    ("before START for 5 s", 1, 0, 5_000_000),
    ("after its first fragment for 750 ms", NAME, 1, 750_000),
];

fn the_stalled_reads(rows: &[(&str, u8, usize, u64)]) {
    scene(&PRINCIPALS, |mut scene| {
        let objects = [payload(1000, 1), publish(&mut scene)];
        drive(&mut scene, 40);
        for &(row, name, after, stall_us) in rows {
            drained(&mut scene);
            let disk = Disk::stopping(&scene, after);
            let then = Then::Resumes(stall_us);
            let read = reads(&mut scene, (1, name, 1), disk, then, WAIT_US);
            let object = &objects[usize::from(name != 1)];
            assert!(
                read.outcomes[0] == Some(Outcome::Complete) && read.bytes[0] == *object,
                "a read stalled {row} completes: {:?} with {} of {} bytes",
                read.outcomes[0],
                read.bytes[0].len(),
                object.len()
            );
            assert!(
                read.after_stall_us() >= stall_us && answers_fit(&read, stall_us),
                "a read stalled {row} draws one answer in each 100 to 124 ms: ended {} us after the stall with {} answers queued, {} dropped and {} counted",
                read.after_stall_us(),
                read.answers,
                read.dropped,
                read.counted
            );
        }
    });
}

#[test]
fn a_get_completes_after_a_read_stalled_past_its_ladder() {
    the_stalled_reads(&ROWS);
}

#[test]
#[should_panic(
    expected = "a read stalled before START for 750 ms completes: Some(Failed(OwnerUnavailable)) with 0 of 1000 bytes"
)]
fn negative_control_an_owner_that_queues_no_answer_fails_the_stalled_reads() {
    PLANT.with(|plant| plant.set(Plant::NoAnswer));
    the_stalled_reads(&ROWS);
}

#[test]
#[should_panic(
    expected = "a read stalled after its first fragment for 750 ms completes: Some(Incomplete(OwnerUnavailable))"
)]
fn negative_control_a_reader_that_keeps_a_started_requests_count_fails_the_stalled_reads() {
    PLANT.with(|plant| plant.set(Plant::StartedUncounted));
    the_stalled_reads(&ROWS);
}

#[test]
fn a_reader_that_keeps_a_started_requests_count_still_waits_before_start() {
    PLANT.with(|plant| plant.set(Plant::StartedUncounted));
    the_stalled_reads(&ROWS[..2]);
}

fn one_read(after: usize, then: Then, wait_us: u64) -> Read {
    let mut read = None;
    scene(&PRINCIPALS, |mut scene| {
        publish(&mut scene);
        drive(&mut scene, 40);
        drained(&mut scene);
        let name = if after == 0 { 1 } else { NAME };
        let disk = Disk::stopping(&scene, after);
        read = Some(reads(&mut scene, (1, name, 1), disk, then, wait_us));
    });
    read.expect("the scene ran")
}

#[test]
fn a_read_stalled_past_the_deadline_ends_the_get_timed_out_at_the_deadline() {
    const DEADLINE_US: u64 = 2_000_000;
    let ends = [0, 1].map(|after| {
        let read = one_read(after, Then::Resumes(3_000_000), DEADLINE_US);
        (
            read.outcomes[0],
            read.ended_us - read.admitted_us,
            read.counted > 0,
        )
    });
    let timed_out = Status::TimedOut;
    assert!(
        matches!(
            ends,
            [
                (Some(Outcome::Failed(first)), _, true),
                (Some(Outcome::Incomplete(second)), _, true)
            ] if first == timed_out && second == timed_out
        ) && ends
            .iter()
            .all(|end| (DEADLINE_US - 1_000..=DEADLINE_US).contains(&end.1)),
        "a read stalled for 3 s under a wait of 2 s ends TimedOut within the deadline's millisecond, before START and after it, with answers counted: {ends:?}"
    );
}

#[test]
fn an_owner_that_takes_no_turn_ends_the_get_at_its_ladder() {
    const STOPS_US: u64 = 300_000;
    let unavailable = Status::OwnerUnavailable;
    let ends = [0, 1].map(|after| {
        let read = one_read(after, Then::OwnerStops(STOPS_US), WAIT_US);
        (read.one(), read.after_stall_us() - STOPS_US, read.counted)
    });
    let late = 31 * CAPPED_US + TURN_US;
    assert!(
        ends[0].0 == (Some(Outcome::Failed(unavailable)), Some(Decider::Wait))
            && ends[1].0 == (Some(Outcome::Incomplete(unavailable)), Some(Decider::Wait))
            && ends.iter().all(|end| end.1 <= late && end.2 >= 1),
        "a GET whose owner answers for 300 ms and then takes no turn ends by its own wait within 31 capped waits of the owner's last turn: {ends:?}"
    );
}

#[test]
fn an_owner_that_closed_ends_the_get_at_its_ladder() {
    const CLOSES_US: u64 = 300_000;
    let read = one_read(0, Then::OwnerCloses(CLOSES_US), WAIT_US);
    let after_close = read.after_stall_us() - CLOSES_US;
    assert!(
        read.one()
            == (
                Some(Outcome::Failed(Status::OwnerUnavailable)),
                Some(Decider::Wait)
            )
            && after_close <= 31 * CAPPED_US + TURN_US
            && (1..=3).contains(&read.counted),
        "a GET whose owner answers for 300 ms and then closes ends by its own wait within 31 capped waits of the close, with no answer behind it: {:?} {after_close} us after the close with {} answers counted",
        read.one(),
        read.counted
    );
}

#[test]
fn a_read_that_fails_after_the_ladders_end_ends_the_get_with_the_owners_status() {
    const FAILS_US: u64 = 1_000_000;
    let read = one_read(0, Then::ReadFails(FAILS_US), WAIT_US);
    assert!(
        read.one()
            == (
                Some(Outcome::Failed(Status::DeviceError)),
                Some(Decider::Owner)
            )
            && read.after_stall_us() >= FAILS_US
            && read.after_stall_us() > LADDER_US,
        "a GET whose stalled read fails after 1 s ends with the owner's status, past its ladder's end: {:?} {} us after the stall",
        read.one(),
        read.after_stall_us()
    );
}

const GETS: u32 = 8;

fn ring_owner(replies: u32) -> OwnerConfig {
    OwnerConfig {
        caps: Caps {
            slots: GETS,
            ..OWNER.caps
        },
        serve: ServeConfig {
            slots: GETS,
            replies,
            ..OWNER.serve
        },
        request_slots: 2 * GETS,
        peer_requests: GETS,
        ..OWNER
    }
}

fn ring_reader() -> ClientConfig {
    let base = client_config(0);
    ClientConfig {
        caps: Caps {
            slots: GETS,
            window: 2,
        },
        fetch: crate::net::fetch::FetchConfig {
            window: 2,
            boxes: 2 * GETS,
            ..base.fetch
        },
        ..base
    }
}

fn eight_gets(replies: u32) -> (usize, Read) {
    let storage = crate::storage::owner_fixture::storage_windowed(4, 2 * GETS);
    let owner = (ring_owner(replies), true);
    let mut ran = None;
    scene_built(
        storage,
        owner,
        ring_reader(),
        4,
        &PRINCIPALS,
        None,
        |mut scene| {
            drive(&mut scene, 40);
            let template = scene.template_id(0);
            assert!(
                scene.clients[0].retire(template),
                "premise: the scene's own GET ended"
            );
            drained(&mut scene);
            let disk = Disk::stopping(&scene, 0);
            let gets = (0, 1, GETS as usize);
            let read = reads(&mut scene, gets, disk, Then::Resumes(5_000_000), WAIT_US);
            let object = payload(1000, 1);
            let complete = (read.outcomes.iter().zip(&read.bytes))
                .filter(|(outcome, bytes)| {
                    **outcome == Some(Outcome::Complete) && **bytes == object
                })
                .count();
            ran = Some((complete, read));
        },
    );
    ran.expect("the scene ran")
}

fn eight_gets_over_the_narrowest_ring() {
    let (complete, read) = eight_gets(2);
    assert!(
        complete == GETS as usize && read.after_stall_us() >= 5_000_000,
        "eight GETs of one peer behind a disk stalled for 5 s complete over a reply ring of two: {complete} of 8, with {} answers queued and {} dropped: {:?}",
        read.answers,
        read.dropped,
        read.outcomes
    );
}

#[test]
fn eight_gets_behind_one_stalled_disk_complete_over_the_narrowest_ring_start_admits() {
    eight_gets_over_the_narrowest_ring();
}

#[test]
#[should_panic(expected = "complete over a reply ring of two: 2 of 8")]
fn negative_control_an_owner_that_answers_every_frame_of_a_waiting_read_fails_the_narrowest_ring() {
    PLANT.with(|plant| plant.set(Plant::AnswerUnspaced));
    eight_gets_over_the_narrowest_ring();
}

#[test]
fn a_ring_of_one_that_start_refuses_starves_three_of_eight_gets() {
    PLANT.with(|plant| plant.set(Plant::RingUnchecked));
    let (complete, read) = eight_gets(1);
    let starved = Some(Outcome::Failed(Status::OwnerUnavailable));
    let by_wait = (read.outcomes.iter().zip(&read.deciders))
        .filter(|(outcome, decider)| **outcome == starved && **decider == Some(Decider::Wait))
        .count();
    assert_eq!(
        (complete, by_wait),
        (5, 3),
        "a ring of one carries five resend rounds of answers in each 100 ms, so five of eight GETs complete and three end by their own wait: {:?} with {} answers queued and {} dropped",
        read.outcomes,
        read.answers,
        read.dropped
    );
}

#[test]
fn start_refuses_a_ring_narrower_than_one_peers_waiting_reads_need() {
    let storage = crate::storage::owner_fixture::storage_windowed(4, 2 * GETS);
    let buffers = crate::storage::owner_fixture::arena(4 * GETS);
    let receive = crate::net::owner_tests::pool();
    let ends = || {
        let net = |seed| crate::net::link::network(4, 8384, seed, Default::default()).1;
        vec![net(1), net(2)]
    };
    let refused = crate::net::put_tests::start_owner(
        &storage,
        &buffers,
        &receive,
        ends(),
        ring_owner(1),
        &PRINCIPALS,
        crate::net::auth::os_entropy,
    )
    .map(|_| ())
    .map_err(|(error, _)| error);
    assert_eq!(
        refused,
        Err(OwnerError::ReplyRing {
            replies: 1,
            floor: 2
        }),
        "eight waiting reads of one peer over five resend rounds a spacing need a ring of two"
    );
    assert_eq!(
        refused.unwrap_err().to_string(),
        "serve.replies is 1, below 2: a peer's reply ring holds one PARKED answer for each 5 GETs the peer can have waiting on reads at once, the least of peer_requests, caps.slots and the read-backed count",
        "the refusal's message names both counts and the rule"
    );
}

#[test]
fn a_slow_healthy_disk_draws_no_answer() {
    let counts = [10, 40, 400].map(|period| {
        let mut read = None;
        scene(&PRINCIPALS, |mut scene| {
            let object = publish(&mut scene);
            drive(&mut scene, 40);
            drained(&mut scene);
            let disk = Disk::slow(&scene, period);
            let ran = reads(&mut scene, (1, NAME, 1), disk, Then::Resumes(0), WAIT_US);
            let exact = ran.outcomes[0] == Some(Outcome::Complete) && ran.bytes[0] == object;
            read = Some((exact, ran.answers, ran.dropped, ran.counted));
        });
        read.expect("the scene ran")
    });
    assert_eq!(
        counts,
        [(true, 0, 0, 0); 3],
        "a read whose commands take 1, 4 and 40 ms each completes with no answer queued, dropped or counted"
    );
}
