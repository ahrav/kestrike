//! Each case holds one simulated disk read for the first GET and varies when the client issues a second GET on
//! the same session.

use std::rc::Rc;

use crate::storage::EngineBudget;
use crate::storage::owner_fixture::{arena, storage};

use super::fetch::{Outcome, Releases};
use super::frame::Status;
use super::link::{Faults, network};
use super::owner_tests::{client, collect, drive, hold_next_read, key, open, payload, pool, start};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Second {
    Beside,
    Behind,
    Late,
}

#[derive(Debug)]
struct Seen {
    first: Option<Outcome>,
    second: Option<Outcome>,
    whole: bool,
    slots: (Option<u64>, Option<u64>),
    draining: u32,
    busy: u64,
}

fn second_get(when: Second) -> Seen {
    let (large, small) = (payload(40_000, 71), payload(9_000, 72));
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 71, [Faults::default(); 2]);
    let objects = [(key(1), 0, &large[..]), (key(2), 0, &small[..])];
    let (mut owner, control) = start(&storage, &buffers, &receive, &objects, vec![owner_end]);
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [Rc::clone(&net)];
    let turn = open(&mut client, &mut owner, &control, &nets, 0);
    let first = client.get(key(1), 0, 1 << 20, turn * 100, 30_000_000);
    let first = first.unwrap();
    let first_slot = client.get_wire(first).map(|wire| wire >> 48);
    let (held, mut turn) = hold_next_read(&mut client, &mut owner, &control, &net, turn);
    let mut ended = None;
    if when != Second::Beside {
        turn = drive(
            &mut [&mut client],
            &mut owner,
            &control,
            &nets,
            turn,
            8_000,
            |clients| clients[0].outcome(first).is_some(),
        );
        ended = client.outcome(first);
        assert!(client.retire(first), "{ended:?}");
        turn = drive(
            &mut [&mut client],
            &mut owner,
            &control,
            &nets,
            turn,
            8,
            |_| false,
        );
    }
    if when == Second::Late {
        control.release(held);
        turn = drive(
            &mut [&mut client],
            &mut owner,
            &control,
            &nets,
            turn,
            8,
            |_| false,
        );
    }
    let draining = owner.census().draining;
    let busy = owner.serve_report().refused_pressure.busy;
    let second = client.get(key(2), 0, 1 << 20, turn * 100, 30_000_000);
    let second = second.unwrap();
    let second_slot = client.get_wire(second).map(|wire| wire >> 48);
    let mut bytes = Vec::new();
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        400,
        |clients| {
            collect(clients[0], second, &mut bytes);
            clients[0].outcome(second).is_some()
        },
    );
    let seen = Seen {
        first: ended,
        second: client.outcome(second),
        whole: bytes == small,
        slots: (first_slot, second_slot),
        draining,
        busy: owner.serve_report().refused_pressure.busy - busy,
    };
    control.release(held);
    drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        64,
        |_| false,
    );
    assert_eq!(
        owner.census().draining,
        0,
        "the released command drains the read"
    );
    seen
}

const UNAVAILABLE: Outcome = Outcome::Failed(Status::OwnerUnavailable);

/// The device holds the first read command of a GET of key 1. While that GET is live at the client, a GET of
/// key 2 takes another wire slot and completes with its whole object, and the owner refuses no GET as busy.
#[test]
fn a_second_get_completes_beside_a_live_get_whose_read_command_is_held() {
    let seen = second_get(Second::Beside);
    assert_eq!(
        (seen.second, seen.whole),
        (Some(Outcome::Complete), true),
        "{seen:?}"
    );
    assert_ne!(seen.slots.0, seen.slots.1, "{seen:?}");
    assert_eq!((seen.draining, seen.busy), (0, 0), "{seen:?}");
}

/// The client's ladder ends the GET of key 1 `Failed(OwnerUnavailable)` while the device holds its read command.
/// Once the device returns that command and the read drains, a GET of key 2 takes the ended GET's wire slot and
/// completes with its whole object.
#[test]
fn a_get_completes_on_an_ended_get_s_wire_slot_behind_the_held_command_s_return() {
    let seen = second_get(Second::Late);
    assert_eq!(seen.first, Some(UNAVAILABLE), "{seen:?}");
    assert_eq!(
        (seen.second, seen.whole),
        (Some(Outcome::Complete), true),
        "{seen:?}"
    );
    assert_eq!(seen.slots.0, seen.slots.1, "{seen:?}");
    assert_eq!((seen.draining, seen.busy), (0, 0), "{seen:?}");
}

/// The client's ladder ends the GET of key 1 `Failed(OwnerUnavailable)` while the device holds its read command,
/// and the owner keeps that request draining. The client gives the ended GET's wire slot to a GET of key 2, and
/// the case prints that GET's outcome. With `KESTRIKE_OUTSIDE_BOUND_SLOT` set, the case requires that GET to
/// complete with its whole object and the owner to refuse no GET as busy.
#[test]
fn a_get_on_an_ended_get_s_wire_slot_runs_while_the_held_command_is_out() {
    let seen = second_get(Second::Behind);
    assert_eq!(seen.first, Some(UNAVAILABLE), "{seen:?}");
    assert_eq!(seen.slots.0, seen.slots.1, "{seen:?}");
    assert_eq!(seen.draining, 1, "{seen:?}");
    println!("bound-slot {seen:?}");
    if std::env::var_os("KESTRIKE_OUTSIDE_BOUND_SLOT").is_some() {
        assert_eq!(
            (seen.second, seen.whole, seen.busy),
            (Some(Outcome::Complete), true, 0),
            "a GET of another key is served while the owner has free request slots and read commands: {seen:?}"
        );
    }
}
