//! An expiry inside the maintenance stage's rest.
//!
//! The maintenance stage rests `MAINTAIN_REST_US` microseconds of turn time after the storage
//! reported no more work. A successful owner-forwarded invalidation clears the rest deadline, which
//! `owner_tests::the_turn_runs_funded_maintenance_and_rests_when_the_storage_is_done` checks. Changes the owner
//! does not forward, an expiry among them, wait out the rest; lookups refuse an object from its deadline on.
//!
//! The test starts an owner whose `maintain_work` is the storage's `maintain_minimum()` over a storage with one
//! published object, lets the object expire inside a rest and reads it with a GET: the GET is refused, the turns
//! that serve it make no maintenance call, and a lookup after them still answers `Expired`.

use super::fetch::{Outcome, Releases};
use super::frame::Status;
use super::link::{Faults, LinkEnd, network};
use super::owner::{Bundle, Keys, Owner, OwnerConfig};
use super::owner_tests::{
    Mux, OWNER, PRINCIPALS, TestOwner, client, drive, entries, key, open, payload, pool,
};
use super::packet::PacketPool;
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
