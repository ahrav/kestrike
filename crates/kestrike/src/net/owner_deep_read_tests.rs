//! One GET of a ten-extent object from an owner whose volume reads [`MAX_READ_AHEAD`] commands ahead.
//!
//! Each command covers one extent, so read-ahead crosses extent boundaries and the GET requires ten commands.
//! The owner serves one client over a simulated link and device. The tests count the read commands the volume
//! accepted for the GET (`Owner::volume_report().reads_submitted`).

use std::cell::RefCell;
use std::rc::Rc;

use crate::sim::round::{Act, Actor, round};
use crate::storage::owner_fixture::{
    SimControl, TestPlatform, arena_sized, device_shaped, publish_sequence,
    sequence_storage_reading,
};
use crate::storage::{BufferArena, EngineBudget, MAX_READ_AHEAD, Storage};

use super::client::Client;
use super::fetch::{Outcome, Releases};
use super::geometry::BUFFERS_PER_READ;
use super::link::{Faults, LinkEnd, Net, network};
use super::owner::{Bundle, Keys, Owner, OwnerError};
use super::owner_tests::{
    Mux, OWNER, PRINCIPALS, TestOwner, client, collect, drive, entries, key, open, pool, start_on,
};
use super::packet::PacketPool;

/// Extents of the object: two more than the commands a read holds at once.
const EXTENTS: u32 = MAX_READ_AHEAD as u32 + 3;
const SPAN: u32 = 256 * 1024;
const DEPTH: u16 = 2 * (MAX_READ_AHEAD as u16 + 1);
const BUFFERS: u32 = OWNER.request_slots * (BUFFERS_PER_READ + MAX_READ_AHEAD as u32);
const WATCHED_TURNS: u64 = 400;
/// Bytes of the simulated device, which holds the object and the storage's maintenance floor.
const MEDIA: u64 = 1 << 24;

fn deep_storage() -> (Storage<TestPlatform>, BufferArena<TestPlatform>) {
    (
        sequence_storage_reading(EXTENTS as usize, MAX_READ_AHEAD),
        arena_sized(BUFFERS, SPAN),
    )
}

fn deep_owner<'s, 'a, 'm>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
    receive: &'m PacketPool<'a>,
    end: LinkEnd<'a>,
) -> (TestOwner<'s, 'a, 'm>, SimControl, Vec<u8>) {
    let mut device = device_shaped(storage, buffers, DEPTH, SPAN, MEDIA);
    let object = publish_sequence(storage, &mut device, &key(1), EXTENTS, 0, None);
    let (owner, control) = start_on(OWNER, storage, device, receive, Mux::new(vec![end]));
    (owner, control, object)
}

fn commands_for_a_silent_client(answering: bool) -> Vec<u64> {
    let (storage, buffers) = deep_storage();
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8400, 31, [Faults::default(); 2]);
    let (mut owner, control, _object) = deep_owner(&storage, &buffers, &receive, owner_end);
    let mut client = client(0, &client_pool, &releases, client_end);
    let turn = open(
        &mut client,
        &mut owner,
        &control,
        std::slice::from_ref(&net),
        0,
    );
    let before = owner.volume_report().reads_submitted;
    client
        .get(key(1), 0, 1 << 22, turn * 100, 30_000_000)
        .unwrap();
    let _ = client.poll(turn * 100);
    let mut counts = Vec::new();
    for turn in turn..turn + WATCHED_TURNS {
        silent_turn(&mut owner, &control, &net, turn, answering);
        counts.push(owner.volume_report().reads_submitted - before);
    }
    counts
}

fn silent_turn(
    owner: &mut TestOwner<'_, '_, '_>,
    control: &SimControl,
    net: &Rc<RefCell<Net<'_>>>,
    turn: u64,
    answering: bool,
) {
    round(&mut [
        Act::new(Actor::Link(0), &mut || net.borrow_mut().advance(turn)),
        Act::new(Actor::Disk(0), &mut || {
            if answering {
                control.tick(64);
            }
        }),
        Act::new(Actor::Owner(0), &mut || owner.poll(turn * 100)),
    ]);
}

fn reaches_and_holds(counts: &[u64], bound: u64, what: &str) {
    assert!(
        bound < u64::from(EXTENTS),
        "premise: the object needs more commands than {what} allows"
    );
    let over = counts.iter().position(|count| *count > bound);
    assert_eq!(
        over,
        None,
        "{what} allows {bound} commands, and the volume took {:?} by that owner turn",
        over.map(|turn| counts[turn])
    );
    assert_eq!(
        counts.last(),
        Some(&bound),
        "{what} reaches {bound} commands"
    );
}

/// With every command held at the device, the read has its current command and seven commands ahead
/// outstanding, one in each of the object's first eight extents.
#[test]
fn a_read_seven_ahead_holds_a_command_in_each_of_eight_extents() {
    reaches_and_holds(
        &commands_for_a_silent_client(false),
        1 + u64::from(MAX_READ_AHEAD),
        "the read's current command and its commands ahead",
    );
}

/// With the device answering and the client silent, the request's nine buffers each hold one extent and the
/// read stops at nine commands.
#[test]
fn a_silent_client_is_read_nine_extents_on_a_volume_that_reads_seven_ahead() {
    reaches_and_holds(
        &commands_for_a_silent_client(true),
        u64::from(BUFFERS_PER_READ) + u64::from(MAX_READ_AHEAD),
        "the request's buffers",
    );
}

fn acknowledged_get(faults: Faults, seed: u64) -> (Vec<u8>, Option<Outcome>, u64, Vec<u8>) {
    let (storage, buffers) = deep_storage();
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8400, seed, [faults; 2]);
    let (mut owner, control, object) = deep_owner(&storage, &buffers, &receive, owner_end);
    let mut client: Client<'_, LinkEnd<'_>> = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let turn = open(&mut client, &mut owner, &control, &nets, 0);
    let before = owner.volume_report().reads_submitted;
    let id = client
        .get(key(1), 0, 1 << 22, turn * 100, 30_000_000)
        .unwrap();
    let mut bytes = Vec::new();
    drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        400_000,
        |clients| {
            collect(clients[0], id, &mut bytes);
            clients[0].outcome(id).is_some()
        },
    );
    collect(&mut client, id, &mut bytes);
    let commands = owner.volume_report().reads_submitted - before;
    (bytes, client.outcome(id), commands, object)
}

fn delivers_the_exact_object(faults: Faults, seed: u64) {
    let (bytes, outcome, commands, object) = acknowledged_get(faults, seed);
    assert_eq!(outcome, Some(Outcome::Complete), "seed {seed}");
    assert_eq!(bytes.len(), object.len(), "seed {seed}");
    assert!(bytes == object, "the object's exact bytes, seed {seed}");
    assert_eq!(
        commands,
        u64::from(EXTENTS),
        "one read command for each extent, seed {seed}"
    );
}

#[test]
fn a_get_seven_ahead_delivers_ten_extents_exactly() {
    delivers_the_exact_object(Faults::default(), 41);
}

#[test]
fn a_get_seven_ahead_delivers_ten_extents_exactly_over_a_lossy_reordering_link() {
    let faults = Faults {
        loss: 10,
        reorder: 20,
        ..Faults::default()
    };
    delivers_the_exact_object(faults, 42);
}

/// An owner of objects of several extents counts nine buffers a GET, two and one for each of the seven commands ahead,
/// also over buffers a quarter as long as a command of the device: its two GETs start over 18 and are refused over 17.
/// A rule that took one extent's eight commands of half a buffer for the whole object starts over 16.
#[test]
fn an_owner_of_ten_extent_objects_counts_nine_response_buffers_for_each_of_its_gets() {
    let refused = |count: u32| {
        let storage = sequence_storage_reading(EXTENTS as usize, MAX_READ_AHEAD);
        let buffers = arena_sized(count, SPAN / 4);
        let receive = pool();
        let device = device_shaped(&storage, &buffers, DEPTH, SPAN, MEDIA);
        let cache = storage.issue_cache().unwrap();
        let registration = cache.register().unwrap();
        let (_, end, _) = network(4, 8400, 1, [Faults::default(); 2]);
        let keys = Keys {
            principals: &PRINCIPALS[..1],
            entries: &entries()[..1],
            epoch: 1,
            put: &PRINCIPALS[..1],
        };
        let bundle = Bundle {
            cache,
            registration,
            volume: device.volume,
        };
        let mut budget = EngineBudget::new(1 << 26);
        let started = Owner::start(
            OWNER,
            bundle,
            keys,
            Mux::new(vec![end]),
            &receive,
            &mut budget,
        );
        started.err().map(|refused| refused.error)
    };
    let gets = OWNER.request_slots - OWNER.put.puts;
    assert_eq!(gets, 2, "premise");
    assert_eq!(refused(18), None);
    assert!(matches!(
        refused(17),
        Some(OwnerError::Capacity { buffers: 17, .. })
    ));
}
