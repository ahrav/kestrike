//! A GET waits while its device read is stalled and the owner sends PARKED replies.

use crate::net::adapters::{FRAGMENT, upload};
use crate::net::client::ClientConfig;
use crate::net::datagram::PeerId;
use crate::net::fetch::{Decider, FetchConfig, FetchLadderError, Outcome};
use crate::net::frame::Status;
use crate::net::link::Faults;
use crate::net::owner::{OwnerConfig, OwnerError};
use crate::net::owner_tests::{FOUR_SLOTS, OWNER, PRINCIPALS, client_config, key, payload};
use crate::net::parked::{PLANT, Plant};
use crate::net::put_tests::{SOURCES, Scene, scene_built, scene_with_client};
use crate::net::requests::RequestId;
use crate::net::serve::ServeConfig;
use crate::net::session::Caps;
use crate::net::upload::UploadOutcome;
use crate::sim::round::Actor;
use crate::storage::owner_fixture::{Fault, SimControl};
use crate::storage::{CacheVersion, DeviceStatus, Operation};

use super::{NAME, capped_us, drive, fragment, ladder_us, scene, scene_with};

const TURN_US: u64 = 100;
const WAIT_US: u64 = 30_000_000;
const SPAN_US: u64 = 100_000;
const LIMIT: u64 = 400_000;

struct Disk {
    before: usize,
    after: usize,
    stopped_us: Option<u64>,
    resumed: bool,
    period: u64,
    poll_every: u64,
    once: bool,
}

impl Disk {
    fn stopping(scene: &Scene<'_, '_>, after: usize) -> Self {
        Self {
            before: scene.control.delivered(Operation::Read),
            after,
            stopped_us: None,
            resumed: false,
            period: 1,
            poll_every: 1,
            once: false,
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

pub(super) fn pending_reads(control: &SimControl) -> Vec<crate::storage::CommandToken> {
    (control.held().into_iter())
        .filter(|command| command.operation == Operation::Read && !command.posted)
        .map(|command| command.token)
        .collect()
}

fn turn(scene: &mut Scene<'_, '_>, disk: &mut Disk) {
    let now = scene.turn * TURN_US;
    let polls = scene.turn.is_multiple_of(disk.poll_every);
    scene.turn_then(
        &mut [
            (Actor::Client(0), &mut |clients, _, now| {
                if polls {
                    let _ = clients[0].poll(now);
                }
            }),
            (Actor::Client(1), &mut |clients, _, now| {
                if polls {
                    let _ = clients[1].poll(now);
                }
            }),
        ],
        &mut |control, _| {
            if disk.period > 1 {
                let ticks = (now / TURN_US + 1).is_multiple_of(disk.period);
                for token in pending_reads(control) {
                    if ticks {
                        control.release(token);
                    } else {
                        let _ = control.try_hold(token);
                    }
                }
                return;
            }
            let delivered = control.delivered(Operation::Read) - disk.before;
            if disk.resumed || delivered < disk.after {
                return;
            }
            disk.stopped_us.get_or_insert(now);
            let pending = pending_reads(control);
            for token in &pending {
                let _ = control.try_hold(*token);
            }
            if disk.once && !pending.is_empty() {
                disk.resumed = true;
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
                for token in pending_reads(&scene.control) {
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

/// Whether the answers a stalled read drew fit the rule of a waiting read over a stall of `stall_us`: of the answers the owner queued, those the reader counted and those the ring dropped, the owner queued one at most for each 100 ms of the stall and at least one for each 100 ms and one capped wait, less one, the reader counted as many within the same bounds and none that was not queued, and the ring dropped none.
fn answers_fit((answers, counted, dropped): (u64, u64, u64), stall_us: u64) -> bool {
    let capped = capped_us(&client_config(1).fetch);
    let fits =
        |count: u64| count <= stall_us / SPAN_US && count + 1 >= stall_us / (SPAN_US + capped);
    fits(answers) && fits(counted) && counted <= answers && dropped == 0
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
            let drawn = (read.answers, read.counted, read.dropped);
            assert!(
                read.after_stall_us() >= stall_us && answers_fit(drawn, stall_us),
                "a read stalled {row} draws at most one answer for each 100 ms of its stall and at least one for each 124 ms less one, with none dropped and none counted that was not queued: ended {} us after the stall with {} answers queued, {} dropped and {} counted",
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

/// A GET that parked and woke waits on the read its wake bound. The GET parks behind an open upload; the upload publishes, the wake binds the GET to a read of the published version, and the device then holds a command of that read for a ladder and a tenth of one, far short of the GET's deadline: in one row the read's first command, ahead of any chunk, and in the other the command behind its first chunk, with a strict prefix of the object handed out. Through the stall the GET stands undecided and draws answers by the rule of a waiting read, one at most for each 100 ms of the stall, which its reader counts; when the device returns the read the GET completes with the published bytes. The standing rows of a stalled read hold the same for a GET that found its object at its lookup.
#[test]
fn a_woken_get_completes_after_its_bound_read_stalled_past_a_ladder() {
    let ladder = ladder_us(&client_config(1).fetch);
    let stall_us = ladder + ladder / 10;
    for (row, after) in [
        ("ahead of its first chunk", 0),
        ("behind its first chunk", 1),
    ] {
        scene(&PRINCIPALS, |mut scene| {
            let (put, object) = super::open_upload(&mut scene);
            drive(&mut scene, 40);
            let id = super::get(&mut scene, 1, WAIT_US);
            drive(&mut scene, 10);
            assert_eq!(
                super::parked(&scene),
                1,
                "premise: the GET parked behind the open upload"
            );
            let mut disk = Disk::stopping(&scene, after);
            super::finish_upload(&mut scene, put, &object);
            let mut bytes = Vec::new();
            let turn_taking = |scene: &mut Scene<'_, '_>, disk: &mut Disk, bytes: &mut Vec<u8>| {
                turn(scene, disk);
                while let Some(fragment) = scene.clients[1].take(id) {
                    bytes.extend_from_slice(fragment.bytes());
                }
            };
            let mut held = None;
            for _ in 0..400 {
                turn_taking(&mut scene, &mut disk, &mut bytes);
                let woke = scene.owner.report().parked.woke;
                // The script stops the device once the row's count of read commands was delivered, and in that step holds each read that is pending; behind the first chunk the reader has also handed out a byte of it.
                let stopped = disk.stopped_us.is_some() && (after == 0 || !bytes.is_empty());
                if woke == 1 && stopped && !pending_reads(&scene.control).is_empty() {
                    held = Some(scene.turn * TURN_US);
                    break;
                }
            }
            let held = held.expect(
                "premise: the fill published, the wake bound the GET to a read, and the device holds a command of that read, behind the row's count of delivered commands",
            );
            let before = (
                scene.owner.report().parked,
                scene.clients[1].fetch_report().parked_answers,
            );
            while scene.turn * TURN_US < held + stall_us {
                turn_taking(&mut scene, &mut disk, &mut bytes);
            }
            let report = scene.owner.report().parked;
            let drawn = (
                report.answers - before.0.answers,
                scene.clients[1].fetch_report().parked_answers - before.1,
                report.answers_dropped - before.0.answers_dropped,
            );
            let waiting = (scene.clients[1].outcome(id), bytes.len());
            let handed = match after {
                0 => waiting.1 == 0,
                _ => waiting.1 > 0 && waiting.1 < object.len() && object.starts_with(&bytes),
            };
            disk.resume(&scene);
            for _ in 0..2_000 {
                if scene.clients[1].outcome(id).is_some() {
                    break;
                }
                turn_taking(&mut scene, &mut disk, &mut bytes);
            }
            assert!(
                waiting.0.is_none() && handed && answers_fit(drawn, stall_us),
                "a woken GET whose read the device holds {row} for a ladder and a tenth of one waits on, with no byte handed out ahead of the first chunk and a strict prefix behind it, and draws at most one answer for each 100 ms of the stall and at least one for each 124 ms less one, with none dropped and none counted that was not queued: {waiting:?} with {} answers queued, {} counted and {} dropped",
                drawn.0,
                drawn.1,
                drawn.2
            );
            assert!(
                scene.clients[1].outcome(id) == Some(Outcome::Complete) && bytes == object,
                "a woken GET whose read stalled {row} completes with the published bytes once the device returns the read: {:?} with {} of {} bytes",
                scene.clients[1].outcome(id),
                bytes.len(),
                object.len()
            );
        });
    }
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
        "a read stalled for 3 s under a wait of 2 s ends TimedOut within the deadline's millisecond, before its first fragment and after it, with answers counted: {ends:?}"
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
    let late = 31 * capped_us(&client_config(1).fetch) + TURN_US;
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
            && after_close <= 31 * capped_us(&client_config(1).fetch) + TURN_US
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
            && read.after_stall_us() >= FAILS_US,
        "a GET whose stalled read fails after 1 s, past its ladder of 693 ms, ends with the owner's status: {:?} {} us after the stall",
        read.one(),
        read.after_stall_us()
    );
}

fn ring_owner(gets: u32, replies: u32) -> OwnerConfig {
    OwnerConfig {
        caps: Caps {
            slots: gets,
            ..OWNER.caps
        },
        serve: ServeConfig {
            slots: gets,
            replies,
            ..OWNER.serve
        },
        request_slots: 2 * gets,
        peer_requests: gets,
        put: crate::net::put::PutConfig {
            peer_puts: 0,
            ..OWNER.put
        },
        follow: crate::net::parked::FollowConfig::OFF,
        ..OWNER
    }
}

fn ring_reader(gets: u32) -> ClientConfig {
    let base = client_config(0);
    ClientConfig {
        caps: Caps {
            slots: gets,
            window: 2,
        },
        fetch: crate::net::fetch::FetchConfig {
            window: 2,
            boxes: 2 * gets,
            ..base.fetch
        },
        ..base
    }
}

fn ring_gets(gets: u32, replies: u32, poll_every: u64) -> (usize, Read) {
    let storage = crate::storage::owner_fixture::storage_windowed(4, 2 * gets);
    let owner = (ring_owner(gets, replies), true);
    let mut ran = None;
    scene_built(
        storage,
        owner,
        ring_reader(gets),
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
            let disk = Disk {
                poll_every,
                ..Disk::stopping(&scene, 0)
            };
            let cohort = (0, 1, gets as usize);
            let read = reads(&mut scene, cohort, disk, Then::Resumes(5_000_000), WAIT_US);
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

fn starved(read: &Read) -> usize {
    let unanswered = Some(Outcome::Failed(Status::OwnerUnavailable));
    (read.outcomes.iter().zip(&read.deciders))
        .filter(|(outcome, decider)| **outcome == unanswered && **decider == Some(Decider::Wait))
        .count()
}

fn refused(gets: u32, replies: u32, max_wait_us: u64) -> Result<(), OwnerError> {
    let mut config = ring_owner(gets, replies);
    config.serve.max_wait_us = max_wait_us;
    started(config)
}

fn started(config: OwnerConfig) -> Result<(), OwnerError> {
    let reads = config.request_slots;
    let storage = crate::storage::owner_fixture::storage_windowed(4, reads);
    started_over(config, &storage, (reads, 4))
}

fn started_over(
    config: OwnerConfig,
    storage: &crate::storage::Storage<crate::storage::test_platform::TestPlatform>,
    (reads, receive): (u32, u32),
) -> Result<(), OwnerError> {
    let buffers = crate::storage::volume_fixture::arena_with(2 * reads, receive);
    let receive = crate::net::owner_tests::pool();
    let net = |seed| crate::net::link::network(4, 8400, seed, Default::default()).1;
    crate::net::put_tests::start_owner(
        storage,
        &buffers,
        &receive,
        vec![net(1), net(2)],
        config,
        &PRINCIPALS,
        crate::net::auth::os_entropy,
    )
    .map(|_| ())
    .map_err(|(error, _)| error)
}

#[test]
fn eight_gets_behind_one_stalled_disk_complete_over_the_narrowest_ring_start_admits() {
    let (complete, read) = ring_gets(8, 2, 1);
    assert!(
        complete == 8 && read.after_stall_us() >= 5_000_000 && read.dropped > 0,
        "eight GETs of one peer behind a disk stalled for 5 s complete over a reply ring of two: {complete} of 8, with {} answers queued and {} dropped: {:?}",
        read.answers,
        read.dropped,
        read.outcomes
    );
}

#[test]
#[should_panic(expected = "complete over a reply ring of two: 2 of 8")]
fn negative_control_an_owner_that_answers_every_frame_of_a_waiting_read_fails_the_narrowest_ring() {
    PLANT.with(|plant| plant.set(Plant::AnswerUnspaced));
    eight_gets_behind_one_stalled_disk_complete_over_the_narrowest_ring_start_admits();
}

#[test]
fn a_ring_of_one_that_start_refuses_starves_three_of_eight_gets() {
    PLANT.with(|plant| plant.set(Plant::RingUnchecked));
    let (complete, read) = ring_gets(8, 1, 1);
    assert_eq!(
        (complete, starved(&read), read.dropped > 0),
        (5, 3, true),
        "a ring of one carries five resend rounds of 24 ms in each 100 ms, so five of eight GETs complete and three end by their own wait: {:?} with {} answers queued and {} dropped",
        read.outcomes,
        read.answers,
        read.dropped
    );
}

#[test]
fn five_gets_of_a_reader_polled_every_5_ms_complete_over_the_narrowest_ring_start_admits() {
    assert_eq!(
        (refused(5, 1, WAIT_US), refused(5, 2, WAIT_US)),
        (
            Err(OwnerError::ReplyRing {
                replies: 1,
                floor: 2
            }),
            Ok(())
        ),
        "five waiting reads of one peer need a ring of two: a reader polled every 5 ms resends 25 ms apart, four rounds in each 100 ms"
    );
    let (complete, read) = ring_gets(5, 2, 50);
    assert!(
        complete == 5 && read.after_stall_us() >= 5_000_000,
        "five GETs of a reader polled every 5 ms complete over a reply ring of two: {complete} of 5, with {} answers queued and {} dropped: {:?}",
        read.answers,
        read.dropped,
        read.outcomes
    );
}

#[test]
fn a_ring_of_one_starves_the_fifth_get_of_a_reader_polled_every_5_ms() {
    PLANT.with(|plant| plant.set(Plant::RingUnchecked));
    let (complete, read) = ring_gets(5, 1, 50);
    assert_eq!(
        (complete, starved(&read)),
        (4, 1),
        "a ring of one carries four resend rounds of 25 ms in each 100 ms, so four of five GETs complete and one ends by its own wait: {:?} with {} answers queued and {} dropped",
        read.outcomes,
        read.answers,
        read.dropped
    );
}

#[test]
fn start_refuses_a_ring_narrower_than_one_peers_waiting_reads_need() {
    let narrow = refused(8, 1, WAIT_US);
    assert_eq!(
        (narrow, refused(8, 2, WAIT_US)),
        (
            Err(OwnerError::ReplyRing {
                replies: 1,
                floor: 2
            }),
            Ok(())
        ),
        "eight waiting reads of one peer over four resend rounds a spacing need a ring of two"
    );
    assert_eq!(
        narrow.unwrap_err().to_string(),
        "serve.replies is 1, below 2: a peer's reply ring holds one reply for each PUT the peer can hold (put.peer_puts), one PARKED answer for each GET the peer can hold parked behind fills and one for each 4 further GETs it can have waiting on reads at once, the GETs counted over the least of the read-backed count and of peer_requests with common_gets and caps.slots less those PUTs",
        "the refusal's message names both counts and the rule"
    );
    assert_eq!(
        (refused(8, 1, SPAN_US), refused(8, 1, SPAN_US + 1)),
        (
            Ok(()),
            Err(OwnerError::ReplyRing {
                replies: 1,
                floor: 2
            })
        ),
        "an owner whose longest wait is one spacing queues no read answer and starts over a ring of one"
    );
}

#[test]
fn start_counts_a_peers_reads_as_the_least_of_its_share_the_slot_cap_and_the_read_backed_count() {
    let owner = |share: u32, slots: u32, puts: u32, replies: u32| OwnerConfig {
        caps: Caps {
            slots,
            ..OWNER.caps
        },
        serve: ServeConfig {
            slots,
            replies,
            ..OWNER.serve
        },
        request_slots: 10,
        peer_requests: share,
        put: crate::net::put::PutConfig {
            puts,
            peer_puts: 0,
            window: 1,
            ..OWNER.put
        },
        follow: crate::net::parked::FollowConfig::OFF,
        ..OWNER
    };
    let wide = || crate::storage::owner_fixture::storage_windowed(4, 10);
    let rows = [
        ("its request share", owner(4, 5, 2, 1), wide(), (10, 4)),
        ("the slot cap", owner(5, 4, 2, 1), wide(), (10, 4)),
        (
            "the read-backed count",
            owner(5, 5, 6, 1),
            crate::storage::owner_fixture::storage_for_puts(4, 6),
            (4, 8),
        ),
    ];
    for (least, config, storage, buffers) in rows {
        assert_eq!(
            started_over(config, &storage, buffers),
            Ok(()),
            "four GETs of one peer, by {least} alone, wait on reads at once and start over a ring of one entry"
        );
    }
    assert_eq!(
        (
            started_over(owner(5, 5, 2, 1), &wide(), (10, 4)),
            started_over(owner(5, 5, 2, 2), &wide(), (10, 4))
        ),
        (
            Err(OwnerError::ReplyRing {
                replies: 1,
                floor: 2
            }),
            Ok(())
        ),
        "five GETs of one peer by each count need a ring of two entries"
    );
}

#[test]
fn start_counts_a_peers_puts_into_the_ring_beside_the_reads_they_leave() {
    let owner = |peer_puts: u32, replies: u32| OwnerConfig {
        caps: Caps {
            slots: 5,
            ..OWNER.caps
        },
        serve: ServeConfig {
            slots: 5,
            replies,
            ..OWNER.serve
        },
        request_slots: 10,
        peer_requests: 5,
        put: crate::net::put::PutConfig {
            puts: 6,
            peer_puts,
            window: 1,
            ..OWNER.put
        },
        follow: crate::net::parked::FollowConfig::OFF,
        ..OWNER
    };
    let started = |peer_puts, replies| {
        let storage = crate::storage::owner_fixture::storage_for_puts(4, 6);
        started_over(owner(peer_puts, replies), &storage, (4, 8))
    };
    assert_eq!(
        (started(2, 2), started(2, 3)),
        (
            Err(OwnerError::ReplyRing {
                replies: 2,
                floor: 3
            }),
            Ok(())
        ),
        "two PUTs of one peer and the three GETs its five places leave, which wait on reads at once, need a \
         ring of three entries: one for each PUT and one for the reads"
    );
    assert_eq!(
        (started(3, 3), started(3, 4)),
        (
            Err(OwnerError::ReplyRing {
                replies: 3,
                floor: 4
            }),
            Ok(())
        ),
        "three PUTs of one peer and the two GETs beside them need a ring of four entries"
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
            let slow = ran.ended_us - ran.admitted_us >= 2 * period * TURN_US;
            read = Some((exact, slow, ran.answers, ran.dropped, ran.counted));
        });
        read.expect("the scene ran")
    });
    assert_eq!(
        counts,
        [(true, true, 0, 0, 0); 3],
        "a read whose commands take up to 1, 4 and 40 ms each completes exact, takes two command times or more, and has no answer queued, dropped or counted"
    );
}

fn mixed_owner(replies: u32) -> OwnerConfig {
    OwnerConfig {
        serve: ServeConfig {
            replies,
            ..OWNER.serve
        },
        ..FOUR_SLOTS
    }
}

fn mixed_cohort(replies: u32, parked_first: bool) -> (usize, Vec<Option<Outcome>>) {
    let storage = crate::storage::owner_fixture::storage_windowed(4, 8);
    let owner = (mixed_owner(replies), true);
    let mut ran = None;
    scene_built(
        storage,
        owner,
        client_config(0),
        4,
        &PRINCIPALS,
        None,
        |mut scene| {
            let (put, object) = super::open_upload(&mut scene);
            drive(&mut scene, 40);
            let template = scene.template_id(1);
            assert!(
                scene.clients[1].retire(template),
                "premise: the scene's own GET ended"
            );
            let mut disk = Disk::stopping(&scene, 0);
            let now = scene.turn * TURN_US;
            let names = if parked_first {
                [NAME, NAME, 1, 1]
            } else {
                [1, 1, NAME, NAME]
            };
            let ids = names.map(|name| {
                scene.clients[1]
                    .get(key(name), 0, 1 << 20, now, WAIT_US)
                    .expect("the reader admits the GET")
            });
            for _ in 0..3 * ladder_us(&client_config(1).fetch) / 2 / TURN_US {
                turn(&mut scene, &mut disk);
            }
            assert_eq!(
                super::parked(&scene),
                2,
                "premise: two GETs of the peer are parked behind the open fill"
            );
            let alive = (ids.iter())
                .filter(|id| scene.clients[1].outcome(**id).is_none())
                .count();
            super::finish_upload(&mut scene, put, &object);
            disk.resume(&scene);
            let mut bytes = [0; 4];
            for _ in 0..20_000 {
                turn(&mut scene, &mut disk);
                for (id, bytes) in ids.iter().zip(&mut bytes) {
                    while let Some(fragment) = scene.clients[1].take(*id) {
                        *bytes += fragment.bytes().len();
                    }
                }
                if (ids.iter()).all(|id| scene.clients[1].outcome(*id).is_some()) {
                    break;
                }
            }
            let outcomes = (ids.iter().zip(names).zip(bytes))
                .map(|((id, name), bytes)| {
                    let whole = if name == NAME { object.len() } else { 1000 };
                    (scene.clients[1].outcome(*id)).filter(|_| bytes == whole)
                })
                .collect();
            ran = Some((alive, outcomes));
        },
    );
    ran.expect("the scene ran")
}

#[test]
fn parked_and_reading_gets_of_one_peer_outlive_their_ladders_over_the_narrowest_ring_start_admits()
{
    let narrowest = (1..=8).find(|&replies| started(mixed_owner(replies)).is_ok());
    let ring = narrowest.expect("start admits a ring of eight");
    let runs = [true, false].map(|parked_first| mixed_cohort(ring, parked_first));
    let complete = vec![Some(Outcome::Complete); 4];
    assert_eq!(
        (ring, runs),
        (4, [(4, complete.clone()), (4, complete)]),
        "a peer that can hold one PUT, park two GETs beside it and hold one more on a read needs a ring of four; over it two parked and two reading GETs admitted in one turn all stand undecided one and a half ladders in, in either slot order, and complete once the fill publishes and the disk resumes"
    );
}

#[test]
fn a_ready_get_and_a_stalled_reads_answers_take_a_peers_pacing_tokens_in_turn() {
    let config = OwnerConfig {
        serve: ServeConfig {
            rate_per_sec: 5,
            burst: 1,
            ..OWNER.serve
        },
        ..FOUR_SLOTS
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        drive(&mut scene, 6_000);
        let mut disk = Disk {
            once: true,
            ..Disk::stopping(&scene, 0)
        };
        let get = |scene: &mut Scene<'_, '_>| {
            let now = scene.turn * TURN_US;
            (scene.clients[1].get(key(1), 0, 1 << 20, now, WAIT_US)).expect("the reader admits")
        };
        let stalled = get(&mut scene);
        for _ in 0..4_000 {
            turn(&mut scene, &mut disk);
        }
        let before = scene.clients[1].fetch_report().parked_answers;
        assert!(
            disk.resumed && before >= 1 && scene.clients[1].outcome(stalled).is_none(),
            "premise: the first GET's read is held and it drew an answer: {before} counted"
        );
        let ready = get(&mut scene);
        let mut bytes = 0;
        for _ in 0..30_000 {
            turn(&mut scene, &mut disk);
            while let Some(fragment) = scene.clients[1].take(ready) {
                bytes += fragment.bytes().len();
            }
            if scene.clients[1].outcome(ready).is_some() {
                break;
            }
        }
        let beside = scene.clients[1].fetch_report().parked_answers - before;
        for _ in 0..8_000 {
            turn(&mut scene, &mut disk);
        }
        let behind = scene.clients[1].fetch_report().parked_answers - before - beside;
        assert_eq!(
            (
                scene.clients[1].outcome(ready),
                bytes,
                scene.clients[1].outcome(stalled),
                beside <= 1,
                behind >= 2
            ),
            (Some(Outcome::Complete), 1000, None, true, true),
            "under one pacing token in 200 ms the peer's ready GET completes with at most one answer of its stalled GET ahead of its DATA, and the stalled GET goes on drawing answers: {beside} counted beside the transfer and {behind} in the four token times behind it"
        );
    });
}

fn serving(scene: &Scene<'_, '_>, peer: usize) -> (u32, u32) {
    let census = scene.owner.peer_census(PeerId(peer as u16));
    (census.active, census.draining)
}

/// Client `reader` takes a fragment of a GET of [`NAME`] whose next read `disk` holds, then cancels the GET over a link that loses the CANCEL. Returns the wire slot the owner keeps bound to that GET.
fn lost_cancel(scene: &mut Scene<'_, '_>, disk: &mut Disk, reader: usize) -> u16 {
    let now = scene.turn * TURN_US;
    let given_up = (scene.clients[reader].get(key(NAME), 0, 1 << 20, now, WAIT_US))
        .expect("the reader admits");
    let wire = scene.clients[reader]
        .get_wire(given_up)
        .expect("a live GET");
    let mut taken = false;
    for _ in 0..4_000 {
        turn(scene, disk);
        taken |= scene.clients[reader].take(given_up).is_some();
        if taken && disk.resumed {
            break;
        }
    }
    assert!(
        taken && !scene.control.held().is_empty(),
        "premise: the reader took a fragment and the device holds the GET's next read"
    );
    let lost = Faults {
        loss: 100,
        ..Faults::default()
    };
    scene.nets[reader].borrow_mut().set_faults(1, lost);
    scene.clients[reader].cancel(given_up);
    for _ in 0..8 {
        turn(scene, disk);
    }
    assert!(scene.clients[reader].retire(given_up));
    scene.nets[reader]
        .borrow_mut()
        .set_faults(1, Faults::default());
    assert_eq!(
        serving(scene, reader),
        (1, 0),
        "premise: the CANCEL was lost, so the owner still serves the GET"
    );
    RequestId::from_wire(wire).slot()
}

/// `asked` drives client 1's GET of key 1 for at most 4,000 turns. It stops early when the GET has an outcome and the owner's `(active, draining)` counts for client 1 equal `settled`. It returns the wire slot, the observed outcome, and whether the collected bytes match `payload(1000, 1)`.
fn asked(
    scene: &mut Scene<'_, '_>,
    disk: &mut Disk,
    settled: (u32, u32),
) -> (u16, Option<Outcome>, bool) {
    let now = scene.turn * TURN_US;
    let id = (scene.clients[1].get(key(1), 0, 1 << 20, now, WAIT_US)).expect("the reader admits");
    let wire = scene.clients[1].get_wire(id).expect("a live GET");
    let mut bytes = Vec::new();
    for _ in 0..4_000 {
        turn(scene, disk);
        while let Some(fragment) = scene.clients[1].take(id) {
            bytes.extend_from_slice(fragment.bytes());
        }
        if scene.clients[1].outcome(id).is_some() && serving(scene, 1) == settled {
            break;
        }
    }
    let end = scene.clients[1].outcome(id);
    assert!(scene.clients[1].retire(id));
    (
        RequestId::from_wire(wire).slot(),
        end,
        bytes == payload(1000, 1),
    )
}

/// A lost CANCEL leaves the owner serving a wire slot the reader has released. The reader's next GET supersedes the given-up GET, and all eight GETs complete on that slot while the device holds the original read.
#[test]
fn a_get_on_the_slot_of_a_lost_cancel_supersedes_the_given_up_get_and_completes() {
    scene(&PRINCIPALS, |mut scene| {
        publish(&mut scene);
        drive(&mut scene, 40);
        drained(&mut scene);
        let mut disk = Disk {
            once: true,
            ..Disk::stopping(&scene, 1)
        };
        let before = scene.owner.serve_report();
        let bound = lost_cancel(&mut scene, &mut disk, 1);
        let ends: Vec<_> = (0..8)
            .map(|_| asked(&mut scene, &mut disk, (0, 1)))
            .map(|(slot, end, exact)| (slot == bound, end, exact))
            .collect();
        assert_eq!(
            serving(&scene, 1),
            (0, 1),
            "premise: the device held the given-up GET's read through every later GET"
        );
        let after = scene.owner.serve_report();
        assert_eq!(
            (
                after.superseded - before.superseded,
                after.refused_of(Status::RequestPressure)
                    - before.refused_of(Status::RequestPressure)
            ),
            (1, 0),
            "the first GET on the bound slot ends the given-up GET, and the owner refuses none"
        );
        assert_eq!(
            ends,
            [(true, Some(Outcome::Complete), true); 8],
            "every GET completes on the slot the lost CANCEL left bound"
        );
    });
}

#[test]
fn refusal_marks_on_every_wire_slot_clear_at_the_next_get_which_completes() {
    let two = OwnerConfig {
        caps: Caps {
            slots: 2,
            ..OWNER.caps
        },
        ..OWNER
    };
    crate::net::put_tests::scene_with(two, &PRINCIPALS, |mut scene| {
        publish(&mut scene);
        drive(&mut scene, 40);
        let template = scene.template_id(1);
        assert!(
            scene.clients[1].retire(template),
            "premise: the scene's own GET ended"
        );
        drained(&mut scene);
        let mut disk = Disk {
            once: true,
            ..Disk::stopping(&scene, 1)
        };
        let before = scene.owner.serve_report();
        let bound = lost_cancel(&mut scene, &mut disk, 1);
        let on_bound = asked(&mut scene, &mut disk, (0, 1));
        let first = pending_reads(&scene.control);
        disk = Disk::stopping(&scene, 0);
        let now = scene.turn * TURN_US;
        let cancelled =
            (scene.clients[1].get(key(1), 0, 1 << 20, now, WAIT_US)).expect("the reader admits");
        let mut share = Vec::new();
        for _ in 0..4_000 {
            turn(&mut scene, &mut disk);
            share = pending_reads(&scene.control);
            share.retain(|token| !first.contains(token));
            if !share.is_empty() {
                break;
            }
        }
        disk.resumed = true;
        scene.clients[1].cancel(cancelled);
        for _ in 0..8 {
            turn(&mut scene, &mut disk);
        }
        assert!(scene.clients[1].retire(cancelled));
        assert_eq!(
            serving(&scene, 1),
            (0, 2),
            "premise: the superseded GET and the cancelled GET drain in the peer's share behind their held reads"
        );
        let on_share = [(); 2].map(|()| asked(&mut scene, &mut disk, (0, 2)));
        let after = scene.owner.serve_report();
        let refused = Some(Outcome::Pressure(Status::RequestPressure));
        assert_eq!(
            (
                bound,
                on_bound,
                on_share,
                after.superseded - before.superseded,
                after.refused_pressure.busy - before.refused_pressure.busy,
                after.refused_pressure.peer - before.refused_pressure.peer
            ),
            (
                0,
                (0, Some(Outcome::Complete), true),
                [(0, refused, false), (1, refused, false)],
                1,
                0,
                2
            ),
            "premise: the GET on the bound slot 0 supersedes and completes, and the owner refuses one GET on each slot for the peer's share"
        );
        for token in share {
            scene.control.release(token);
        }
        for _ in 0..4_000 {
            if serving(&scene, 1) == (0, 1) {
                break;
            }
            turn(&mut scene, &mut disk);
        }
        assert_eq!(
            serving(&scene, 1),
            (0, 1),
            "premise: the cancelled GET's read returned and its record left the peer's share"
        );
        let ends: Vec<_> = (0..6)
            .map(|_| asked(&mut scene, &mut disk, (0, 1)))
            .collect();
        assert_eq!(
            ends,
            [(0, Some(Outcome::Complete), true); 6],
            "behind the share's release each GET completes on slot 0"
        );
    });
}

#[test]
fn a_put_on_the_slot_of_a_lost_get_cancel_supersedes_the_given_up_get_and_publishes() {
    scene(&PRINCIPALS, |mut scene| {
        publish(&mut scene);
        drive(&mut scene, 40);
        drained(&mut scene);
        let mut disk = Disk {
            once: true,
            ..Disk::stopping(&scene, 1)
        };
        let before = scene.owner.serve_report().superseded;
        let bound = lost_cancel(&mut scene, &mut disk, 0);
        let mut ends = Vec::new();
        for name in 20..23u8 {
            let (object, now) = (payload(100, u64::from(name)), scene.turn * TURN_US);
            let id = (scene.clients[0].put(key(name), CacheVersion(0), now, WAIT_US))
                .expect("the writer admits");
            let wire = scene.clients[0].put_wire(id).expect("a live PUT");
            let (mut prepared, mut end) = (false, None);
            for _ in 0..4_000 {
                turn(&mut scene, &mut disk);
                prepared = prepared || scene.clients[0].prepare(id, 0, 100, 60_000).is_ok();
                if prepared {
                    let _ = scene.clients[0].supply(id, 0, &object);
                }
                end = end.or(scene.clients[0].put_outcome(id));
                if end.is_some() && serving(&scene, 0) == (0, 1) && scene.clients[0].retire(id) {
                    break;
                }
            }
            ends.push((RequestId::from_wire(wire).slot() == bound, end));
        }
        assert_eq!(
            serving(&scene, 0),
            (0, 1),
            "premise: the device held the given-up GET's read through every PUT"
        );
        assert_eq!(
            scene.owner.serve_report().superseded - before,
            1,
            "the first PUT BEGIN on the bound slot ends the given-up GET"
        );
        assert_eq!(
            ends,
            [(true, Some(UploadOutcome::Published)); 3],
            "every PUT publishes on the slot the lost CANCEL left bound"
        );
    });
}

/// `READ_TURNS` gives the interval between device read completions in turns.
const READ_TURNS: [u64; 5] = [5, 200, 800, 1_500, 4_000];

/// `(retry_us, attempts, least, completes)`: `least` gives the minimum attempt count `check_ladder` should report on refusal. `completes[i]` gives the expected result for each of four GETs at `READ_TURNS[i]`: `true` means the GET completes with the published bytes.
const LADDERS: [(u64, u32, Option<u32>, [bool; 5]); 6] = [
    (1_000, 3, Some(15), [true, false, false, false, false]),
    (3_000, 3, Some(7), [true, true, false, false, false]),
    (3_000, 5, Some(7), [true, true, true, false, false]),
    (3_000, 6, Some(7), [true, true, true, false, false]),
    (3_000, 7, None, [true; 5]),
    (3_000, 30, None, [true; 5]),
];

/// For rows in `LADDERS`, `check_ladder` admits exactly those whose four GETs return the published bytes at every `READ_TURNS` interval. At a `false` interval each GET ends `Failed(OwnerUnavailable)` or `Incomplete(OwnerUnavailable)`.
#[test]
fn a_refused_ladder_ends_on_a_healthy_owner_and_an_admitted_one_outlasts_each_read() {
    let base = client_config(0);
    for (retry_us, attempts, least, completes) in LADDERS {
        let fetch = FetchConfig {
            retry_us,
            attempts,
            ..base.fetch
        };
        let verdict = least.map_or(Ok(()), |least| {
            Err(FetchLadderError::Attempts {
                found: attempts,
                retry_us,
                least,
            })
        });
        assert_eq!(fetch.check_ladder(), verdict);
        assert_eq!(least.is_none(), completes == [true; 5]);
        let client = ClientConfig { fetch, ..base };
        for (period, complete) in READ_TURNS.into_iter().zip(completes) {
            scene_with_client(OWNER, client, SOURCES, &PRINCIPALS, |mut scene| {
                let object = publish(&mut scene);
                drive(&mut scene, 40);
                // The scene's own GET leaves the reader's table, whose two wire slots it shared with the upload.
                let template = scene.template_id(0);
                assert!(
                    scene.clients[0].retire(template),
                    "premise: the scene's own GET ended"
                );
                drained(&mut scene);
                for get in 0..4 {
                    let disk = Disk::slow(&scene, period);
                    let ran = reads(&mut scene, (0, NAME, 1), disk, Then::Resumes(0), WAIT_US);
                    let unavailable = Status::OwnerUnavailable;
                    let completed = match ran.outcomes[0] {
                        Some(Outcome::Complete) => {
                            assert!(ran.bytes[0] == object, "GET {get} read other bytes");
                            true
                        }
                        Some(Outcome::Failed(status) | Outcome::Incomplete(status)) => {
                            assert_eq!(status, unavailable);
                            false
                        }
                        end => panic!("GET {get} ended {end:?}"),
                    };
                    assert_eq!(
                        completed, complete,
                        "GET {get} of {attempts} resends at {retry_us} us, read every {period} turns: {:?}",
                        ran.outcomes[0]
                    );
                    for command in scene.control.held() {
                        scene.control.release(command.token);
                    }
                    drained(&mut scene);
                }
            });
        }
    }
}
