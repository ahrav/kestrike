//! Once storage is at rest after a PUT returns `Published`, the next GET for that key must return the published
//! bytes.
//!
//! The fixture's storage has eight slots and keeps one free: it holds seven objects at rest, and each PUT from
//! the eighth on makes its volume short of slots. A writer PUTs a new key each round. A reader GETs that key in
//! the turns after the PUT's outcome.

use std::cell::RefCell;
use std::rc::Rc;

use crate::storage::owner_fixture::{Device, SimControl, arena, storage_filling};
use crate::storage::volume_fixture::arena_with;
use crate::storage::{CacheVersion, EngineBudget};

use super::client::{Client, SessionState};
use super::fetch::{Outcome, Releases};
use super::geometry::FRAGMENT_LEN;
use super::link::{Faults, LinkEnd, Net, network};
use super::owner::OwnerConfig;
use super::owner_tests::{
    Mux, OWNER, TestOwner, client, collect, drive, key, payload, pool, sourced_client, start_on,
};
use super::upload::{PrepareRefused, UploadOutcome};

const LEN: usize = 40_000;
const ROUNDS: u8 = 24;
const READER: usize = 0;
const WRITER: usize = 1;

type Clients<'c, 'm> = [&'c mut Client<'m, LinkEnd<'m>>];

/// The work steps the owner spends in each maintenance call.
enum Work {
    /// The steps of the fixture's owner configuration.
    Fixture,
    /// The storage's minimum in every call.
    Least,
    /// Four times the storage's minimum under need and the minimum with room, as a host's plan gives its owner on
    /// a kind that goes by the marks.
    ByMarks,
}

/// Runs the writer's PUT of `object` under `key` to its outcome.
fn put<'m>(
    clients: &mut Clients<'_, 'm>,
    owner: &mut TestOwner<'_, '_, '_>,
    control: &SimControl,
    nets: &[Rc<RefCell<Net<'_>>>],
    turn: &mut u64,
    key: [u8; 32],
    object: &[u8],
) -> Option<UploadOutcome> {
    let id = clients[WRITER]
        .put(key, CacheVersion(10), *turn * 100, 5_000_000)
        .expect("a request slot");
    let fragment = FRAGMENT_LEN as usize;
    let count = object.len().div_ceil(fragment) as u32;
    let (mut prepared, mut next) = (Err(PrepareRefused::Phase), 0u32);
    *turn = drive(clients, owner, control, nets, *turn, 20_000, |clients| {
        let writer = &mut *clients[WRITER];
        if prepared == Err(PrepareRefused::Phase) {
            prepared = writer.prepare(id, 0, object.len() as u32, 60_000);
        }
        while prepared.is_ok() && next < count {
            let from = next as usize * fragment;
            let piece = &object[from..object.len().min(from + fragment)];
            if writer.supply(id, next, piece).is_err() {
                break;
            }
            next += 1;
        }
        writer.put_outcome(id).is_some()
    });
    let outcome = clients[WRITER].put_outcome(id);
    let _ = clients[WRITER].retire(id);
    outcome
}

/// Runs the reader's GET of `key` to its outcome and returns the outcome with the bytes the GET delivered.
fn get<'m>(
    clients: &mut Clients<'_, 'm>,
    owner: &mut TestOwner<'_, '_, '_>,
    control: &SimControl,
    nets: &[Rc<RefCell<Net<'_>>>],
    turn: &mut u64,
    key: [u8; 32],
) -> (Option<Outcome>, Vec<u8>) {
    let id = clients[READER]
        .get(key, 64, 1 << 20, *turn * 100, 5_000_000)
        .expect("a request slot");
    let mut bytes = Vec::new();
    *turn = drive(clients, owner, control, nets, *turn, 20_000, |clients| {
        collect(&mut *clients[READER], id, &mut bytes);
        clients[READER].outcome(id).is_some()
    });
    collect(&mut *clients[READER], id, &mut bytes);
    let outcome = clients[READER].outcome(id);
    let _ = clients[READER].retire(id);
    (outcome, bytes)
}

/// Returns each round whose PUT ended `Published` and whose following GET ended with another outcome than
/// `Complete`. With `read_again`, each round also GETs the key of every earlier round. The reader starts its GET
/// `rest` turns after the PUT's outcome. The owner spends `work` steps in each maintenance call. Beside the rounds
/// stands, for each round, the count of the owner's maintenance calls up to the round's end that it funded with
/// more than the storage's minimum.
fn rounds_lost(read_again: bool, rest: u64, work: Work) -> (Vec<u8>, Vec<u64>) {
    let storage = storage_filling(4, 6);
    let staged = u32::try_from(2 * storage.fill_capacity()).unwrap().max(7);
    let buffers = arena_with(16, staged);
    let receive = pool();
    let pools = [pool(), pool()];
    let releases =
        [4, 4].map(|slots| Releases::new(slots, &mut EngineBudget::new(1 << 20)).unwrap());
    let sourcing = arena(4);
    let faults = [Faults::default(); 2];
    let (reader_end, owner_reader, reader_net) = network(64, 8400, 7, faults);
    let (writer_end, owner_writer, writer_net) = network(64, 8400, 8, faults);
    let ends = vec![owner_reader, owner_writer];
    let config = OwnerConfig {
        maintain_by_marks: matches!(work, Work::ByMarks),
        maintain_work: match work {
            Work::Fixture => OWNER.maintain_work,
            Work::Least => storage.maintain_minimum(),
            Work::ByMarks => 4 * storage.maintain_minimum(),
        },
        ..OWNER
    };
    let device = Device::new(&storage, &buffers);
    let (mut owner, control) = start_on(config, &storage, device, &receive, Mux::new(ends));
    let sources = super::memory::sources(&sourcing, 4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut reader = client(READER, &pools[READER], &releases[READER], reader_end);
    let mut writer = sourced_client(
        WRITER,
        &pools[WRITER],
        &releases[WRITER],
        writer_end,
        sources,
        super::auth::os_entropy,
    );
    let nets = [reader_net, writer_net];
    reader.session(0);
    writer.session(0);
    let clients = &mut [&mut reader, &mut writer];
    let mut turn = drive(clients, &mut owner, &control, &nets, 0, 20_000, |clients| {
        (clients.iter()).all(|client| client.state() == SessionState::Active)
    });
    let (mut lost, mut over_least) = (Vec::new(), Vec::new());
    for round in 0..ROUNDS {
        let object = payload(LEN, 600 + u64::from(round));
        let name = key(40 + round);
        let published = put(
            clients, &mut owner, &control, &nets, &mut turn, name, &object,
        );
        assert_eq!(published, Some(UploadOutcome::Published), "round {round}");
        turn = drive(clients, &mut owner, &control, &nets, turn, rest, |_| false);
        let (outcome, bytes) = get(clients, &mut owner, &control, &nets, &mut turn, name);
        match outcome {
            Some(Outcome::Complete) => assert_eq!(bytes, object, "round {round}"),
            _ => lost.push(round),
        }
        for earlier in (0..round).filter(|_| read_again) {
            let name = key(40 + earlier);
            let _ = get(clients, &mut owner, &control, &nets, &mut turn, name);
        }
        over_least.push(owner.maintain_funded().1);
    }
    (lost, over_least)
}

/// Each round reads every earlier key again, so every member except the newest has its visited bit set when a
/// PUT publishes.
#[test]
fn a_put_at_a_storage_at_rest_whose_members_were_each_read_is_read_back() {
    assert_eq!(rounds_lost(true, 0, Work::Fixture).0, Vec::<u8>::new());
}

#[test]
fn a_put_at_a_storage_at_rest_with_no_member_read_again_is_read_back() {
    assert_eq!(rounds_lost(false, 0, Work::Fixture).0, Vec::<u8>::new());
}

/// The owner spends the storage's minimum of maintenance work in each call, and the reader starts its GET 200
/// turns after the PUT's outcome.
#[test]
fn a_put_under_the_least_maintenance_work_is_read_back_two_hundred_turns_later() {
    assert_eq!(rounds_lost(true, 200, Work::Least).0, Vec::<u8>::new());
}

/// The owner goes by the marks at four times the storage's minimum. Through the seven rounds that fill the
/// volume to its rest, each PUT finds a free slot beside its own and no PUT waits, so the one call funded over
/// the minimum is the first, which precedes any reading of the volume. Each round from the eighth takes the
/// volume's last free slot, under half of its mark of one, so calls funded over the minimum follow. The wrong
/// forms fund each call with `maintain_work` whatever the volume reads, or with the minimum whatever it reads.
#[test]
fn an_owner_that_goes_by_the_marks_funds_the_least_with_room_and_its_most_under_need() {
    let (lost, over_least) = rounds_lost(false, 0, Work::ByMarks);
    assert_eq!(lost, Vec::<u8>::new());
    assert_eq!(
        over_least[..7],
        [1; 7],
        "the calls funded over the storage's minimum up to each round's end, while the volume has room"
    );
    assert!(
        over_least[7..].windows(2).all(|pair| pair[0] < pair[1]) && over_least[7] > 1,
        "each round on the full volume has calls funded over the minimum: {over_least:?}"
    );
}
