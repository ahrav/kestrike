//! The owner's answer to a GET of a held key while its serving window is closed.

use std::cell::Cell;
use std::rc::Rc;

use crate::failover::serving::{Denial, Event, State};
use crate::storage::owner_fixture::{arena, storage};
use crate::storage::{AuthorityRefusal, EngineBudget};

use super::fetch::{Outcome, Releases};
use super::frame::Status;
use super::link::{Faults, network};
use super::owner_tests::{client, collect, drive, key, open, payload, pool, start};

struct Clock(Rc<Cell<u64>>);

impl crate::storage::ServingClock for Clock {
    fn now_us(&self) -> Option<u64> {
        Some(self.0.get())
    }
}

#[test]
fn outside_probe_a_closed_window_fails_a_get_of_a_held_key_as_owner_unavailable() {
    let object = payload(40_000, 61);
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 61, [Faults::default(); 2]);
    let (mut owner, control) = start(
        &storage,
        &buffers,
        &receive,
        &[(key(1), 0, &object)],
        vec![owner_end],
    );
    let time = Rc::new(Cell::new(0));
    owner.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let mut turn = open(&mut client, &mut owner, &control, &nets, 0);

    let hit = client
        .get(key(1), 0, 1 << 20, turn * 100, 30_000_000)
        .unwrap();
    let mut bytes = Vec::new();
    turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        50_000,
        |clients| {
            collect(clients[0], hit, &mut bytes);
            clients[0].outcome(hit).is_some()
        },
    );
    collect(&mut client, hit, &mut bytes);
    assert_eq!(client.outcome(hit), Some(Outcome::Complete));
    assert_eq!(bytes, object, "premise: the owner holds the key");

    time.set(1_000);
    owner.authority_event(Event::Expire { now: 1_000 }, turn * 100);
    let report = owner.authority_report();
    assert_eq!(
        (report.state, report.withdrawal, report.withheld),
        (State::Serving, None, false)
    );
    assert_eq!(
        report.refusal,
        Some(AuthorityRefusal::Admission(Denial::WindowExpired))
    );
    let sent = control.capture().accepted;
    let refused = client
        .get(key(1), 0, 1 << 20, turn * 100, 30_000_000)
        .unwrap();
    drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        50_000,
        |clients| clients[0].outcome(refused).is_some(),
    );
    println!(
        "ROW closed-window outcome={:?} device_commands={}",
        client.outcome(refused),
        control.capture().accepted - sent
    );
    assert_eq!(
        client.outcome(refused),
        Some(Outcome::Failed(Status::OwnerUnavailable)),
        "a closed window answers a refusal where the withhold answers a miss"
    );
    assert_eq!(
        control.capture().accepted,
        sent,
        "the refused GET reads nothing from the device"
    );
    assert_eq!(owner.authority_report().state, State::Serving);
}
