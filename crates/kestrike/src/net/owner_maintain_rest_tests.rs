//! The maintenance stage's rest: an expiry that waits it out, and the follower's wake that ends it.
//!
//! The maintenance stage rests `MAINTAIN_REST_US` microseconds of turn time after the storage
//! reported no more work. A successful owner-forwarded invalidation clears the rest deadline, which
//! `owner_tests::the_turn_runs_funded_maintenance_and_rests_when_the_storage_is_done` checks. Changes the owner
//! does not forward, an expiry among them, wait out the rest; lookups refuse an object from its deadline on.
//!
//! The expiry test starts an owner whose `maintain_work` is the storage's `maintain_minimum()` over a storage with one
//! published object, lets the object expire inside a rest and reads it with a GET: the GET is refused, the turns
//! that serve it make no maintenance call, and a lookup after them still answers `Expired`.
//!
//! The wake tests turn one scene of a wire PUT in four arms. A fill's departed record stays until a maintenance
//! call finds no follower observing it, and behind a fill that ended without publishing the call of the fill's
//! last turn finds a parked GET still observing. A wake pass in which a parked GET leaves its fill clears the rest
//! deadline, so the maintenance call of that pass's own turn frees the record. The scene ends its fill by the
//! uploader's CANCEL: a fill that publishes departs at the head of its last turn (`Owner::publish_ended`, ahead of
//! the wake pass), so its follower leaves in that turn, whose own maintenance call frees the record with no rest
//! between the two. Beside the arm with no GET parked, the arms take the GET out by the visit's observation of the
//! ended fill, by the GET's own CANCEL and by the owner's read admission.
//!
//! Four further tests hold the pass at its other visits. A visit that leaves its GET parked behind a fill in
//! progress leaves the rest as it stood. A GET whose deadline ends it behind a fill in progress ends the rest by
//! the visit that detaches it. Of two GETs behind a fill that publishes, under an owner whose pass makes one
//! visit, the second leaves a turn behind the publication: its visit starts its read or, under a byte limit that
//! a second read of the record passes, leaves it waiting for its bytes, and either visit ends the rest.
//!
//! One test holds the owner's answer under a storage's early window: the GET whose lookup the window draws ends
//! as a GET of an expired object does, and the object serves a later GET.

use std::cell::Cell;

use super::fetch::{Outcome, Releases};
use super::frame::{Header, Kind, Status};
use super::link::{Faults, LinkEnd, network};
use super::owner::{Bundle, Keys, MAINTAIN_REST_US, Owner, OwnerConfig};
use super::owner_tests::{
    Mux, OWNER, PRINCIPALS, TestOwner, client, drive, entries, key, open, payload, pool,
};
use super::packet::PacketPool;
use super::parked::{End, FollowConfig};
use super::put_tests::{Scene, cancel, error, ready_upload, request, rested, scene, scene_with};
use crate::index::ShardIndex;
use crate::storage::owner_fixture::{
    Device, SimControl, TestPlatform, arena, publish_until, set_clock, storage,
};
use crate::storage::{EngineBudget, LookupError, Storage, WorkBudget};

/// Microseconds of turn time between two turns.
const TURN_US: u64 = 100;
/// Storage clock ticks in a second: a record keeps its expiry in whole seconds.
const NANOS: u64 = 1_000_000_000;

/// An owner over `device`'s volume with maintenance funded at the storage's minimum, serving one peer's link.
fn started<'s, 'a, 'm>(
    storage: &'s Storage<TestPlatform>,
    receive: &'m PacketPool<'a>,
    device: Device<'s, 'a>,
    end: LinkEnd<'a>,
) -> (TestOwner<'s, 'a, 'm>, SimControl) {
    let Device { volume, control } = device;
    let cache = storage.issue_cache().expect("the storage's cache");
    let registration = cache.register().expect("a registration");
    let keys = Keys {
        principals: &PRINCIPALS[..1],
        entries: &entries()[..1],
        epoch: 1,
        put: &[],
    };
    let config = OwnerConfig {
        maintain_work: storage.maintain_minimum(),
        ..OWNER
    };
    let owner = Owner::start(
        config,
        Bundle {
            cache,
            registration,
            volume,
        },
        keys,
        Mux::new(vec![end]),
        receive,
        &mut EngineBudget::new(1 << 26),
    )
    .map_err(|refused| refused.error)
    .expect("a started owner");
    (owner, control)
}

/// An expiry is a change the owner does not forward: it waits out the rest. The object expires inside a rest
/// and a client reads it with a GET. The GET ends `Missing`, the client's rendering of the owner's `Expired`
/// refusal: the owner's serve report counts one ERROR of `Expired` and none of `Missing`. The turns that serve
/// it make no maintenance call and leave the rest deadline as it was, and a lookup after them answers
/// `Expired`: the object is refused from its deadline on while it still holds its units.
#[test]
fn a_get_of_an_object_that_expired_inside_the_rest_is_refused_without_a_maintenance_call() {
    let object = payload(900, 31);
    let deadline = 3 * NANOS;
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).expect("a release board");
    let (client_end, owner_end, net) = network(64, 8400, 30, [Faults::default(); 2]);
    set_clock(&storage, &[Some(NANOS)]);
    let mut device = Device::new(&storage, &buffers);
    publish_until(&storage, &mut device, &key(1), 0, &object, deadline);
    let (mut owner, control) = started(&storage, &receive, device, owner_end);
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let mut turn = open(&mut client, &mut owner, &control, &nets, 0);
    // Turn until a rest has at least eight turns left.
    let mut until = None;
    for _ in 0..200 {
        until = owner
            .maintain_rest_until_us()
            .filter(|until| *until >= turn * TURN_US + 8 * TURN_US);
        if until.is_some() {
            break;
        }
        turn = drive(
            &mut [&mut client],
            &mut owner,
            &control,
            &nets,
            turn,
            1,
            |_| false,
        );
    }
    let until = until.expect("a rest with eight turns left");
    let calls = owner.report().maintained;
    set_clock(&storage, &[Some(deadline)]);
    let get = client
        .get(key(1), 0, 1 << 20, turn * TURN_US, 30_000_000)
        .expect("the GET is admitted");
    let turns_left = (until - turn * TURN_US) / TURN_US;
    let end = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        turns_left,
        |clients| clients[0].outcome(get).is_some(),
    );
    let outcome = client.outcome(get);
    let calls_after = owner.report().maintained;
    let until_after = owner.maintain_rest_until_us();
    let serve = owner.serve_report();
    let looked_up = {
        let mut reader = storage.register().expect("a registration");
        reader
            .lookup(&key(1), 2, &mut WorkBudget::new(1024))
            .map(drop)
    };
    drop(client);
    drop(owner);
    assert!(
        end * TURN_US <= until,
        "the GET's turns lie inside the rest"
    );
    assert_eq!(
        outcome,
        Some(Outcome::Missing),
        "the GET of the expired object is refused inside the rest"
    );
    assert_eq!(
        (
            serve.errors_of(Status::Expired),
            serve.errors_of(Status::Missing)
        ),
        (1, 0),
        "the owner refuses the GET as Expired, from its lookup"
    );
    assert_eq!(
        calls_after, calls,
        "the turns that served the GET made no maintenance call"
    );
    assert_eq!(
        until_after,
        Some(until),
        "the GET leaves the rest deadline as it was"
    );
    assert_eq!(
        looked_up,
        Err(LookupError::Expired),
        "the object is still held and refused as Expired"
    );
}

/// A storage with an early window ends one lookup of an unexpired object `Expired` by its draw, and the owner
/// answers the GET behind such a lookup as it answers the GET of an expired object: the client reads
/// `Missing`, and the owner's serve report counts one ERROR of `Expired` and none of `Missing`. The object
/// stays: the GET at a later sample of the same window that the draw passes ends `Complete`. The storage's own
/// lookup tells which samples draw, and the clock keeps each sample for the GET behind it, which draws alike.
#[test]
fn a_get_that_the_early_window_draws_ends_missing_and_a_later_get_reads_the_object() {
    /// The storage's early window in ticks: a lookup in the millisecond ahead of the deadline draws one in two.
    const WINDOW: u64 = 1_000_000;
    let object = payload(900, 31);
    let deadline = 3 * NANOS;
    let mut storage = storage(8);
    storage.set_early_window(WINDOW);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).expect("a release board");
    let (client_end, owner_end, net) = network(64, 8400, 30, [Faults::default(); 2]);
    set_clock(&storage, &[Some(NANOS)]);
    let mut device = Device::new(&storage, &buffers);
    publish_until(&storage, &mut device, &key(1), 0, &object, deadline);
    let (mut owner, control) = started(&storage, &receive, device, owner_end);
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let mut turn = open(&mut client, &mut owner, &control, &nets, 0);
    let mut outcomes = Vec::new();
    for step in (1..=64u64).rev() {
        set_clock(&storage, &[Some(deadline - step * (WINDOW / 64))]);
        let drawn = {
            let mut reader = storage.register().expect("a registration");
            reader
                .lookup(&key(1), 2, &mut WorkBudget::new(1024))
                .map(drop)
        };
        // The first sample the window draws, and then the first behind it that the window passes.
        let wanted = match (outcomes.len(), drawn) {
            (0, Err(LookupError::Expired)) | (1, Ok(())) => true,
            (_, Ok(()) | Err(LookupError::Expired)) => false,
            (_, Err(other)) => panic!("a lookup ahead of the deadline ends {other:?}"),
        };
        if !wanted {
            continue;
        }
        let get = client
            .get(key(1), 0, 1 << 20, turn * TURN_US, 30_000_000)
            .expect("the GET is admitted");
        turn = drive(
            &mut [&mut client],
            &mut owner,
            &control,
            &nets,
            turn,
            200,
            |clients| clients[0].outcome(get).is_some(),
        );
        outcomes.push(client.outcome(get));
        if outcomes.len() == 2 {
            break;
        }
    }
    let serve = owner.serve_report();
    drop(client);
    drop(owner);
    assert_eq!(
        outcomes,
        [Some(Outcome::Missing), Some(Outcome::Complete)],
        "the GET the window draws is refused, and the GET behind it reads the object"
    );
    assert_eq!(
        (
            serve.errors_of(Status::Expired),
            serve.errors_of(Status::Missing)
        ),
        (1, 0),
        "the owner refuses the drawn GET as Expired, from its lookup"
    );
}

/// A rest that waits for a watermark reads the storage's watermarks once two microseconds of turn time have
/// passed since the last read, and in the fifth turn at the latest where the turn time stands. A started
/// owner's storage is due from its first turn, so the first read ends the rest and the stage calls: the calls
/// count the reads.
#[test]
fn a_rest_for_a_watermark_reads_the_watermarks_two_microseconds_behind_the_last_read_or_in_the_fifth_turn()
 {
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let (_client_end, owner_end, _net) = network(64, 8400, 30, [Faults::default(); 2]);
    set_clock(&storage, &[Some(NANOS)]);
    let device = Device::new(&storage, &buffers);
    let (mut owner, _control) = started(&storage, &receive, device, owner_end);
    assert_eq!(owner.report().maintained, 0, "premise: no turn ran");
    owner.rest_for_a_watermark(100);
    let mut calls = Vec::new();
    for now in [100, 101, 102] {
        owner.poll(now);
        calls.push(owner.report().maintained);
    }
    assert_eq!(
        calls,
        [0, 0, 1],
        "turns one microsecond apart: the turns at 0 and 1 microseconds behind the rest's start pass the \
         read, the turn at 2 reads, finds the storage due and calls; the wrong form reads in every turn \
         and calls in the first"
    );
    let before = owner.report().maintained;
    owner.rest_for_a_watermark(200);
    let mut calls = Vec::new();
    for _ in 0..5 {
        owner.poll(200);
        calls.push(owner.report().maintained - before);
    }
    assert_eq!(
        calls,
        [0, 0, 0, 0, 1],
        "turns at one standing time: four turns pass the read and the fifth reads and calls; the wrong \
         form waits for the time to move"
    );
}

/// The key [`ready_upload`] uploads.
const UPLOADED: u8 = 5;

// A BEGIN received two turns behind a fill's last turn lies inside the rest that turn's call set.
const _: () = assert!(2 * TURN_US < MAINTAIN_REST_US);

/// The BEGIN of the uploaded key that [`begin_answer`] sends is admitted.
const ADMITTED: (Kind, Option<Status>) = (Kind::PutAuthority, None);

/// The first record of the storage's one fill table, which the scene's upload takes.
fn record(scene: &Scene<'_, '_>) -> impl PartialEq + std::fmt::Debug + use<> {
    scene.storage.fill_row(ShardIndex(0), 0).record
}

/// Holds every later turn of `scene` to one maintenance call at most.
fn one_call_a_turn(scene: &mut Scene<'_, '_>) {
    let counted = Cell::new(scene.owner.report().maintained);
    scene.audit = Some(Box::new(move |owner| {
        let made = owner.report().maintained - counted.replace(owner.report().maintained);
        assert!(made <= 1, "a turn made {made} maintenance calls");
    }));
}

/// The answer to a BEGIN of the uploaded key that the owner receives in the scene's next turn. It arrives at wire
/// slot 0 of peer 1, which peer 1's upload at slot 1 leaves free inside `OWNER`'s session cap of two slots, since
/// the owner refuses a slot at or above the cap `InvalidRequest` ahead of any read of the fill records.
fn begin_answer(scene: &mut Scene<'_, '_>) -> (Kind, Option<Status>) {
    // The upload's own answers leave the link ahead of the BEGIN's.
    scene.replies(1);
    let begin = scene.frame(1, Kind::PutBegin, request(0, 1), UPLOADED, |_| {});
    scene.inject(1, &begin);
    scene.turns(1);
    let answers = scene.replies(1);
    assert_eq!(answers.len(), 1, "{answers:?}");
    (answers[0].kind, error(&answers[0]))
}

/// How an arm of [`fill_ends`] takes its parked GET out of the table.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Leave {
    /// No GET parks.
    Unfollowed,
    /// The visit observes the ended fill and ends the GET with its `Missing`.
    FillEnded,
    /// The GET's own CANCEL arrives in the visit's turn, so the visit detaches an ended request's follower.
    Cancelled,
    /// The device is gone ahead of the visit, which ends the GET by the owner's read admission and observes no
    /// fill.
    Refused,
}

/// What an arm of [`fill_ends`] reads behind its fill's last turn.
#[derive(Debug, PartialEq)]
struct Observed {
    /// Maintenance calls of the next turn, which takes the follower out where a GET is parked.
    calls: u64,
    /// How that turn's visit took the parked GET out of the table, where one was parked.
    left: Option<End>,
    /// Whether the fill's record reads free at that turn's end.
    freed: bool,
    /// The answer to a BEGIN of the key that the owner receives one turn later.
    begin: (Kind, Option<Status>),
}

/// One scene of a wire PUT whose fill ends while the maintenance stage rests. Peer 1's upload reaches READY, and
/// in every arm but `Unfollowed` one GET of its key from peer 0 parks behind it. The fill then ends by its
/// uploader's CANCEL. The fill's last turn releases the PUT, which ends the rest, and its maintenance call finds
/// no more work and rests again: that call frees an unfollowed fill's record and keeps a followed one, which the
/// parked GET still observes. The next turn takes the follower out as `leave` names, and a BEGIN of the key
/// arrives one turn later. The scene's audit holds every turn to one maintenance call at most.
fn fill_ends(leave: Leave) -> Observed {
    let followed = leave != Leave::Unfollowed;
    let mut observed = None;
    scene(&PRINCIPALS, |mut scene| {
        one_call_a_turn(&mut scene);
        let free = record(&scene);
        let object = payload(100, 73);
        let (at, serial) = ready_upload(&mut scene, &object);
        assert_ne!(record(&scene), free, "the upload's fill holds the record");
        if followed {
            let get = scene.get(0, request(1, 1), UPLOADED);
            scene.inject(0, &get);
            scene.turns(1);
            assert_eq!(scene.owner.parked_count(), 1, "the GET parked");
        }
        rested(&mut scene);
        let stop = scene.frame(1, Kind::PutCancel, at, UPLOADED, cancel(serial));
        scene.inject(1, &stop);
        // The fill's last turn is the CANCEL's own.
        scene.turns(1);
        assert_eq!(
            scene.owner.maintain_rest_until_us(),
            Some((scene.turn - 1) * TURN_US + MAINTAIN_REST_US),
            "the fill's last turn made its maintenance call, which found no more work"
        );
        assert_eq!(
            (record(&scene) == free, scene.owner.parked_count()),
            (!followed, u32::from(followed)),
            "that call frees an unfollowed fill's record and keeps the record a parked GET observes"
        );
        match leave {
            Leave::Unfollowed | Leave::FillEnded => {}
            Leave::Cancelled => {
                let stop = Header {
                    kind: Kind::Cancel,
                    status: Status::Cancelled as u16,
                    metadata_len: 0,
                    body_len: 0,
                    grant: 0,
                    remaining_ms: 0,
                    ..scene.get(0, request(1, 1), UPLOADED)
                };
                scene.inject(0, &stop);
            }
            Leave::Refused => scene.control.set_gone(),
        }
        let ended = scene.owner.report().maintained;
        scene.turns(1);
        assert_eq!(
            scene.owner.parked_count(),
            0,
            "the next turn takes the follower out"
        );
        let (calls, freed) = (
            scene.owner.report().maintained - ended,
            record(&scene) == free,
        );
        let left = scene.owner.parked_view().ends.last().map(|(_, end)| *end);
        observed = Some(Observed {
            calls,
            left,
            freed,
            begin: begin_answer(&mut scene),
        });
    });
    observed.expect("the scene ran")
}

/// A wake pass in which a parked GET leaves its fill clears the rest deadline, so that turn's own maintenance
/// call frees the fill's departed record. With no GET parked, the turn behind a cancelled fill makes no call, its
/// record already free, and a BEGIN of the key is admitted. With one GET parked behind a fill that ended by its
/// uploader's CANCEL, the turn of its wake, where the visit ends the GET with the fill's `Missing`, makes one call
/// and frees the record, and the BEGIN is admitted. A record left through the rest refuses that BEGIN
/// `InProgress`.
#[test]
fn the_wake_that_takes_an_ended_fills_last_follower_ends_the_maintenance_rest() {
    assert_eq!(
        [fill_ends(Leave::Unfollowed), fill_ends(Leave::FillEnded)],
        [
            Observed {
                calls: 0,
                left: None,
                freed: true,
                begin: ADMITTED
            },
            Observed {
                calls: 1,
                left: Some(End::Ended(Status::Missing)),
                freed: true,
                begin: ADMITTED
            },
        ],
        "an unfollowed cancelled fill and a followed cancelled fill"
    );
}

/// The visit that detaches an ended request's follower ends the rest. The GET's own CANCEL reaches the owner in
/// the turn behind its cancelled fill's last, ahead of that turn's wake pass, so the visit detaches the follower
/// and observes no fill: the turn makes its one maintenance call, which frees the record, and the BEGIN of the
/// next turn is admitted. The wrong form sets no flag at the detach: the turn makes no call, and the record waits
/// out the rest and refuses the BEGIN `InProgress`.
#[test]
fn the_wake_that_detaches_an_ended_fills_cancelled_follower_ends_the_maintenance_rest() {
    let observed = fill_ends(Leave::Cancelled);
    assert_eq!(
        observed.calls, 1,
        "the maintenance calls of the detach's turn"
    );
    assert_eq!(
        (observed.left, observed.freed, observed.begin),
        (Some(End::Detached), true, ADMITTED),
        "how the GET left, the record free behind that turn, and the BEGIN of the next turn"
    );
}

/// The visit that ends a GET by the owner's read admission ends the rest. The device is gone behind the cancelled
/// fill's last turn, so the next turn's visit refuses the GET `OwnerUnavailable` ahead of any observation of its
/// fill, and that turn frees the record. The BEGIN of the next turn meets the lost volume's closed admission and
/// is refused `OwnerUnavailable`. The wrong form ends the rest only behind a visit that observed its fill ended:
/// the record stays held through the rest.
#[test]
fn the_wake_that_ends_a_get_by_the_read_admission_ends_the_maintenance_rest() {
    let observed = fill_ends(Leave::Refused);
    assert_eq!(
        (observed.left, observed.freed, observed.begin),
        (
            Some(End::Ended(Status::OwnerUnavailable)),
            true,
            (Kind::PutError, Some(Status::OwnerUnavailable))
        ),
        "how the GET left, the record free behind that turn, and the BEGIN of the next turn"
    );
}

/// One GET of peer 0 that waits `wait_ms` parks behind peer 1's READY upload while the maintenance stage rests.
/// The pass of the GET's turn makes one visit, its join's own, which finds the fill pending and leaves the GET
/// parked. Returns the rest deadline and the count of maintenance calls as they stood ahead of that turn.
fn parks_inside_a_rest(scene: &mut Scene<'_, '_>, wait_ms: u32) -> (Option<u64>, u64) {
    one_call_a_turn(scene);
    ready_upload(scene, &payload(100, 73));
    rested(scene);
    let stood = (
        scene.owner.maintain_rest_until_us(),
        scene.owner.report().maintained,
    );
    let get = Header {
        remaining_ms: wait_ms,
        ..scene.get(0, request(1, 1), UPLOADED)
    };
    scene.inject(0, &get);
    scene.turns(1);
    assert_eq!(
        (scene.owner.parked_count(), scene.owner.wake_visits()),
        (1, 1),
        "the GET parked, and the pass of its turn visited it"
    );
    stood
}

/// A visit that leaves its GET parked ends no rest. The stage rests when a GET joins a fill in progress; the pass
/// of that turn visits the GET, finds its fill pending and leaves it parked. The rest deadline stands as it stood
/// and the turn makes no maintenance call. The wrong form ends the rest at every visit: the turn makes a call,
/// which rests again from that turn.
#[test]
fn a_visit_that_leaves_its_get_parked_leaves_the_maintenance_rest_standing() {
    scene(&PRINCIPALS, |mut scene| {
        let stood = parks_inside_a_rest(&mut scene, 30_000);
        assert_eq!(
            (
                scene.owner.maintain_rest_until_us(),
                scene.owner.report().maintained
            ),
            stood,
            "the rest deadline and the count of maintenance calls behind the visit"
        );
    });
}

/// Milliseconds the GET of the deadline test waits: its deadline falls 30 turns behind its admission.
const WAIT_MS: u32 = 3;

/// A parked GET's leave ends the rest whatever the state of its fill: this test holds it for a fill still in
/// progress. The GET's deadline falls while the stage rests and the upload it parked behind stands at READY: that
/// turn's deadline step ends the request `TimedOut`, its visit detaches the follower, and the rest ends in that
/// turn while the upload keeps its record. The wrong form tells the leaves apart and ends the rest only behind a
/// visit that observed its fill ended: the rest stands as it stood.
#[test]
fn a_parked_get_that_times_out_behind_a_fill_in_progress_ends_the_maintenance_rest() {
    scene(&PRINCIPALS, |mut scene| {
        let free = record(&scene);
        parks_inside_a_rest(&mut scene, WAIT_MS);
        // The GET's turn was the last, and the wire names its wait in milliseconds.
        let deadline = (scene.turn - 1) * TURN_US + u64::from(WAIT_MS) * 1_000;
        assert_eq!(
            scene.owner.parked_view().deadlines,
            [deadline],
            "the parked GET's deadline"
        );
        scene.turns(deadline / TURN_US - scene.turn);
        let stood = scene.owner.maintain_rest_until_us();
        assert!(
            stood.is_some_and(|until| until > deadline),
            "premise: the stage rests through the next turn, the one at the GET's deadline"
        );
        scene.turns(1);
        let left = scene.owner.parked_view().ends.last().map(|(_, end)| *end);
        assert_eq!(
            (
                left,
                scene.owner.serve_report().errors_of(Status::TimedOut),
                scene.owner.maintain_rest_until_us() == stood,
                record(&scene) == free
            ),
            (Some(End::Detached), 1, false, false),
            "how the GET left, the ERRORs of `TimedOut`, whether the rest stands as it stood and whether the \
             upload's record is free"
        );
    });
}

/// One scene of a wire PUT that publishes with two GETs of its key parked behind it, under an owner whose pass
/// makes one visit and, where `bounded`, whose reads a limit of the object's body bytes bounds. The publishing
/// turn's visit starts the first GET's read; that turn releases the PUT, which ends the rest, and its maintenance
/// call keeps the record the second GET observes and rests. The next turn's visit acquires for the second GET:
/// that turn makes its one maintenance call, which frees the record, and a BEGIN of the key that arrives one turn
/// later is admitted. A record holds its body and more, so under the limit the second read passes it beside the
/// first and the GET leaves the table to wait for its bytes, in the list of the small records.
fn second_get_leaves(bounded: bool) {
    let config = OwnerConfig {
        follow: FollowConfig {
            wake: 1,
            ..OWNER.follow
        },
        ..OWNER
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        one_call_a_turn(&mut scene);
        let free = record(&scene);
        let object = payload(100, 73);
        if bounded {
            scene.owner.bound_gets(Some(object.len() as u64));
        }
        let (at, serial) = ready_upload(&mut scene, &object);
        for slot in 0..2 {
            let get = scene.get(0, request(slot, 1), UPLOADED);
            scene.inject(0, &get);
        }
        scene.turns(1);
        assert_eq!(scene.owner.parked_count(), 2, "both GETs parked");
        rested(&mut scene);
        let (header, body) = scene.fragment_from(1, at, serial, UPLOADED, &object, 0);
        scene.inject_edited(1, &header, &body, |_| {});
        // The first turn takes the fragment and submits its write; the second, whose tick ends the write,
        // publishes at its head.
        scene.turns(2);
        assert_eq!(
            (
                scene.owner.parked_count(),
                scene.owner.get_waits(),
                scene.owner.maintain_rest_until_us(),
                record(&scene) == free
            ),
            (
                1,
                [0, 0],
                Some((scene.turn - 1) * TURN_US + MAINTAIN_REST_US),
                false
            ),
            "the publishing turn's one visit starts a read, and its maintenance call keeps the record and rests"
        );
        let published = scene.owner.report().maintained;
        scene.turns(1);
        assert_eq!(
            (
                scene.owner.report().maintained - published,
                scene.owner.get_waits()
            ),
            (1, [0, usize::from(bounded)]),
            "the maintenance calls of the second visit's turn, and the GETs that wait for their bytes, large \
             records then small"
        );
        let left = scene.owner.parked_view().ends.last().map(|(_, end)| *end);
        let freed = record(&scene) == free;
        assert_eq!(
            (
                scene.owner.parked_count(),
                left,
                freed,
                begin_answer(&mut scene)
            ),
            (0, Some(End::Woke), true, ADMITTED),
            "the GETs parked, how the second left, the record free behind that turn, and the BEGIN of the next turn"
        );
    });
}

/// The visit that starts a GET's read ends the rest. With no byte limit the second GET's visit, a turn behind the
/// publication, starts its read beside the first. The wrong form sets no flag at that visit: the turn makes no
/// call and the record stays held through the rest. A fill with one follower cannot tell the two forms apart,
/// since its PUT's release ends the rest in the turn of that follower's visit.
#[test]
fn the_wake_that_starts_a_second_gets_read_behind_the_publication_ends_the_maintenance_rest() {
    second_get_leaves(false);
}

/// The visit that takes a GET out to wait for its bytes ends the rest. Under the byte limit the second GET's
/// visit, a turn behind the publication, acquires and leaves the GET waiting for its bytes. The wrong form sets
/// no flag at that visit: the turn makes no call and the record stays held through the rest.
#[test]
fn the_wake_that_takes_a_get_out_to_wait_for_its_bytes_ends_the_maintenance_rest() {
    second_get_leaves(true);
}
