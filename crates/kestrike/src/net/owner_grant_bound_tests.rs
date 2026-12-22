//! The read commands the owner grants one bound read.
//!
//! The owner grants each bound read the commands its request asks for, and a request asks while it has a free
//! buffer of its `BUFFERS_PER_READ + read_ahead`.
//!
//! The scenario starts an owner over the simulated device and link of `net::owner_tests`, on a volume that
//! reads 0 commands ahead and on one that reads 1 ahead, publishes one object of four read commands, and opens
//! one client whose window is one fragment. The client sends its GET and then stops polling, so it acknowledges
//! nothing. The owner and the device then turn `SILENT_TURNS` times, the device answering every command, and
//! the test counts the read commands the volume accepted since the GET (`Owner::volume_report().reads_submitted`).
//! The count must reach `BUFFERS_PER_READ + read_ahead` and never pass it: each command's chunk stays in one of the
//! request's buffers, since the client acknowledges nothing, and a request whose buffers are full asks for no
//! command. The request must still be active after the last of those turns (`Owner::census().active`), so the
//! count stands at the bound for a live request and not for one that ended there. The counterpart test runs
//! the same steps with a client that keeps polling and releases what it receives: it takes all four commands
//! and delivers the exact bytes, so the bound the scenario reads is the owner's grant bound and not the size
//! of the object.

use std::cell::RefCell;
use std::rc::Rc;

use crate::sim::round::{Act, Actor, round};
use crate::storage::EngineBudget;
use crate::storage::owner_fixture::{arena, storage_reading_ahead_by};

use super::client::Client;
use super::fetch::{Outcome, Releases};
use super::geometry::BUFFERS_PER_READ;
use super::link::{Faults, LinkEnd, Net, network};
use super::owner_tests::{
    TestOwner, client_config, collect, configured_client, drive, key, open, payload, pool, start,
};

/// The volume's read buffer, which one read command fills: `storage::owner_fixture::BODY_CAP` is three of them.
const READ_BUFFER: usize = 16_384;
/// The object's payload: three read buffers (`BODY_CAP`), its first 10 bytes published as metadata. The
/// record's header carries it into a fourth read command.
const BODY: usize = 3 * READ_BUFFER;
/// Read commands the fixture takes for the whole object.
const OBJECT_COMMANDS: u64 = 4;
/// Owner turns the silent client is watched for, 100 us each: 40 ms. The owner's 2,000 us retry wait doubles
/// three times, so four retries fall inside them.
const SILENT_TURNS: u64 = 400;

#[unit_fixture]
/// A client of peer 0 whose window is one fragment, so its GET grants the first fragment alone.
fn one_fragment_client<'m>(
    pool: &'m super::packet::PacketPool<'m>,
    releases: &'m Releases,
    end: LinkEnd<'m>,
) -> Client<'m, LinkEnd<'m>> {
    let mut config = client_config(0);
    config.fetch.window = 1;
    configured_client(
        0,
        config,
        pool,
        releases,
        end,
        Box::default(),
        super::auth::os_entropy,
        super::client_tests::routes(),
    )
}

#[unit_fixture]
/// One turn of the link, the device and the owner at `turn`, the client taking no part in it.
fn turn_without_the_client(
    owner: &mut TestOwner<'_, '_, '_>,
    control: &crate::storage::owner_fixture::SimControl,
    net: &Rc<RefCell<Net<'_>>>,
    turn: u64,
) {
    round(&mut [
        Act::new(Actor::Link(0), &mut || net.borrow_mut().advance(turn)),
        Act::new(Actor::Disk(0), &mut || control.tick(64)),
        Act::new(Actor::Owner(0), &mut || owner.poll(turn * 100)),
    ]);
}

#[unit_fixture]
/// Read commands the volume accepted for the GET of a one-fragment client that acknowledges nothing, on a
/// volume reading `ahead` commands ahead: the count after each of `SILENT_TURNS` owner turns, and the owner's
/// active requests after the last of them.
fn commands_for_a_silent_client(ahead: u8) -> (Vec<u64>, u32) {
    let object = payload(BODY, 21);
    let storage = storage_reading_ahead_by(8, ahead);
    let buffers = arena(4 * (2 + u32::from(ahead)));
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 31, [Faults::default(); 2]);
    let (mut owner, control) = start(
        &storage,
        &buffers,
        &receive,
        &[(key(1), 10, &object)],
        vec![owner_end],
    );
    let mut client = one_fragment_client(&client_pool, &releases, client_end);
    let turn = open(
        &mut client,
        &mut owner,
        &control,
        std::slice::from_ref(&net),
        0,
    );
    let before = owner.volume_report().reads_submitted;
    client
        .get(key(1), 64, 1 << 20, turn * 100, 5_000_000)
        .unwrap();
    // The one poll that sends the GET. The client is never polled again, so it sends no ACK and no retry.
    let _ = client.poll(turn * 100);
    let mut counts = Vec::new();
    for turn in turn..turn + SILENT_TURNS {
        turn_without_the_client(&mut owner, &control, &net, turn);
        counts.push(owner.volume_report().reads_submitted - before);
    }
    (counts, owner.census().active)
}

#[unit_fixture]
fn the_silent_client_fills_its_buffers(ahead: u8) {
    let bound = u64::from(BUFFERS_PER_READ) + u64::from(ahead);
    assert!(
        bound < OBJECT_COMMANDS,
        "premise: the object needs more commands than the bound allows, {ahead} ahead"
    );
    let (counts, active) = commands_for_a_silent_client(ahead);
    let last = *counts.last().unwrap();
    assert!(
        last >= 1,
        "premise: the GET reached the owner and bound a read, {ahead} ahead"
    );
    for (turn, count) in counts.iter().enumerate() {
        assert!(
            *count <= bound,
            "a bound read is granted at most BUFFERS_PER_READ + read_ahead = {bound} commands, but the volume \
             took {count} for a client that acknowledged nothing, by owner turn {turn}, {ahead} ahead"
        );
    }
    assert_eq!(
        last, bound,
        "a bound read is granted the commands its request asks for, up to BUFFERS_PER_READ + read_ahead = \
         {bound}, {ahead} ahead"
    );
    assert_eq!(
        active, 1,
        "the request is still live after the silent turns, {ahead} ahead"
    );
}

/// On a volume that reads no command ahead: the GET of a silent one-fragment client takes exactly two
/// read commands, one for each of its buffers.
#[test]
fn a_silent_client_is_granted_two_commands_on_a_volume_that_reads_none_ahead() {
    the_silent_client_fills_its_buffers(0);
}

/// On a volume that reads one command ahead: the GET of a silent one-fragment client takes exactly three
/// read commands, one for each of its buffers.
#[test]
fn a_silent_client_is_granted_three_commands_on_a_volume_that_reads_one_ahead() {
    the_silent_client_fills_its_buffers(1);
}

/// The counterpart without the fault: the same owner, object and one-fragment window with a client that keeps
/// polling and releases each fragment. The read takes all four of the object's commands and the client
/// receives the exact bytes, so the scenario's bound comes from the missing acknowledgments.
#[test]
fn an_acknowledging_client_takes_every_command_and_receives_the_exact_bytes() {
    assert_eq!(BODY, crate::storage::owner_fixture::BODY_CAP as usize);
    for ahead in [0u8, 1] {
        let object = payload(BODY, 21);
        let storage = storage_reading_ahead_by(8, ahead);
        let buffers = arena(4 * (2 + u32::from(ahead)));
        let receive = pool();
        let client_pool = pool();
        let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
        let (client_end, owner_end, net) = network(64, 8384, 31, [Faults::default(); 2]);
        let (mut owner, control) = start(
            &storage,
            &buffers,
            &receive,
            &[(key(1), 10, &object)],
            vec![owner_end],
        );
        let mut client = one_fragment_client(&client_pool, &releases, client_end);
        let nets = [net];
        let turn = open(&mut client, &mut owner, &control, &nets, 0);
        let before = owner.volume_report().reads_submitted;
        let id = client
            .get(key(1), 64, 1 << 20, turn * 100, 5_000_000)
            .unwrap();
        let mut bytes = Vec::new();
        drive(
            &mut [&mut client],
            &mut owner,
            &control,
            &nets,
            turn,
            50_000,
            |clients| {
                collect(clients[0], id, &mut bytes);
                clients[0].outcome(id).is_some()
            },
        );
        collect(&mut client, id, &mut bytes);
        assert_eq!(client.outcome(id), Some(Outcome::Complete), "{ahead} ahead");
        assert_eq!(bytes, object, "{ahead} ahead");
        assert_eq!(
            owner.volume_report().reads_submitted - before,
            OBJECT_COMMANDS,
            "the object is four read commands, {ahead} ahead"
        );
    }
}
