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
//! The wake test turns one scene of a wire PUT in two arms. A fill's departed record stays until a maintenance
//! call finds no follower observing it, and behind a fill that ended without publishing the call of the fill's
//! last turn finds a parked GET still observing. A wake pass in which a parked GET leaves its fill clears the rest
//! deadline, so the maintenance call of that pass's own turn frees the record. The scene ends its fill by the
//! uploader's CANCEL: a fill that publishes departs at the head of its last turn (`Owner::publish_ended`, ahead of
//! the wake pass), so its follower leaves in that turn, whose own maintenance call frees the record with no rest
//! between the two.

use std::cell::Cell;

use super::fetch::{Outcome, Releases};
use super::frame::{Kind, Status};
use super::link::{Faults, LinkEnd, network};
use super::owner::{Bundle, Keys, MAINTAIN_REST_US, Owner, OwnerConfig};
use super::owner_tests::{
    Mux, OWNER, PRINCIPALS, TestOwner, client, drive, entries, key, open, payload, pool,
};
use super::packet::PacketPool;
use super::parked::End;
use super::put_tests::{Scene, cancel, error, ready_upload, request, rested, scene};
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

/// What an arm of [`fill_ends`] reads behind its fill's last turn.
#[derive(Debug, PartialEq)]
struct Observed {
    /// Maintenance calls of the next turn, which wakes the follower where a GET is parked.
    calls: u64,
    /// How that turn's visit took the parked GET out of the table, where one was parked.
    left: Option<End>,
    /// Whether the fill's record reads free at that turn's end.
    freed: bool,
    /// The answer to a BEGIN of the key that the owner receives one turn later.
    begin: (Kind, Option<Status>),
}

/// One scene of a wire PUT whose fill ends while the maintenance stage rests. Peer 1's upload reaches READY, and
/// where `followed` one GET of its key from peer 0 parks behind it. The fill then ends by its uploader's CANCEL.
/// The fill's last turn releases the PUT, which ends the rest, and its maintenance call finds no more work and
/// rests again: that call frees an unfollowed fill's record and keeps a followed one, which the parked GET still
/// observes. The next turn takes the follower out, and a BEGIN of the key arrives one turn later at wire slot 0,
/// which peer 1's upload at slot 1 leaves free inside `OWNER`'s session cap of two slots, since the owner refuses
/// a slot at or above the cap `InvalidRequest` ahead of any read of the fill records. The scene's audit holds
/// every turn to one maintenance call at most.
fn fill_ends(followed: bool) -> Observed {
    let mut observed = None;
    scene(&PRINCIPALS, |mut scene| {
        let counted = Cell::new(scene.owner.report().maintained);
        scene.audit = Some(Box::new(move |owner| {
            let made = owner.report().maintained - counted.replace(owner.report().maintained);
            assert!(made <= 1, "a turn made {made} maintenance calls");
        }));
        // The upload's fill takes the first record of the storage's one fill table.
        let record = |scene: &Scene<'_, '_>| scene.storage.fill_row(ShardIndex(0), 0).record;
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
        // The upload's own answers leave the link ahead of the BEGIN's.
        scene.replies(1);
        let begin = scene.frame(1, Kind::PutBegin, request(0, 1), UPLOADED, |_| {});
        scene.inject(1, &begin);
        scene.turns(1);
        let answers = scene.replies(1);
        assert_eq!(answers.len(), 1, "{answers:?}");
        observed = Some(Observed {
            calls,
            left,
            freed,
            begin: (answers[0].kind, error(&answers[0])),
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
    let admitted = (Kind::PutAuthority, None);
    assert_eq!(
        [fill_ends(false), fill_ends(true)],
        [
            Observed {
                calls: 0,
                left: None,
                freed: true,
                begin: admitted
            },
            Observed {
                calls: 1,
                left: Some(End::Ended(Status::Missing)),
                freed: true,
                begin: admitted
            },
        ],
        "an unfollowed cancelled fill and a followed cancelled fill"
    );
}
