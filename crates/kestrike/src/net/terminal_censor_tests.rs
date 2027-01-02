//! Which of a GET's terminals are censored: a completion by the owner's last fragment and the owner's ERROR for a missing key are not.
//!
//! Only the client's own ends are censored. A GET's `Terminal` is censored exactly when the
//! client itself ended the request (`Decider::Wait`, `Decider::Cancel`, `Decider::Session`); a terminal the
//! owner decided is the owner's own terminal observation and is not censored.
//!
//! The test runs a client against a started owner over the simulated storage stack and link, ends two GETs
//! and reads each `Terminal` through `Client::terminal`. The owner decides both ends: a completion by its last fragment, and an ERROR
//! for a key it does not hold. `owner_tests` asserts the same of the owner's ERROR `TimedOut` and
//! `RequestPressure` and the censored end by a replaced session, each on its own history; `client_tests`
//! asserts the censored ends by a cancel and by the client's wait.
//!
//! For each terminal the premise is the way the request ended, its outcome and its decider, and the
//! judgment is `censored()`: false for each of the owner's ends.

use super::client::Client;
use super::fetch::{Decider, Outcome, Releases, Terminal};
use super::link::{Faults, LinkEnd, network};
use super::owner_tests::{client, collect, drive, key, open, payload, pool, start};
use super::requests::RequestId;
use crate::storage::EngineBudget;
use crate::storage::owner_fixture::{arena, storage};

/// The wait a GET asks for when the scenario does not want the client's wait to end it.
const LONG_WAIT_US: u64 = 30_000_000;

/// GET `id`'s terminal observation, which a decided GET has.
fn terminal_of<'m>(client: &Client<'m, LinkEnd<'m>>, id: RequestId, name: &str) -> Terminal {
    let terminal = client
        .terminal(id)
        .unwrap_or_else(|| panic!("premise: {name} is decided"));
    assert_eq!(terminal.attempt, id, "{name} keeps its attempt");
    terminal
}

/// Requires that the owner ended `terminal` as `outcome`, the premise, and that it is not censored, the
/// judgment.
fn check_terminal(name: &str, terminal: Terminal, outcome: Outcome) {
    assert_eq!(
        (terminal.outcome, terminal.decided_by),
        (outcome, Decider::Owner),
        "premise: {name} ended this way"
    );
    assert!(
        !terminal.censored(),
        "the owner's own end is not censored: {name} ended {outcome:?}"
    );
}

/// A completion by the owner's last fragment and the owner's ERROR for a key it does not hold are the owner's ends: neither is censored.
#[test]
fn the_owner_s_complete_and_its_miss_are_not_censored() {
    let object = payload(12_000, 5);
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8400, 5, [Faults::default(); 2]);
    let (mut owner, control) = start(
        &storage,
        &buffers,
        &receive,
        &[(key(1), 10, &object)],
        vec![owner_end],
    );
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let turn = open(&mut client, &mut owner, &control, &nets, 0);

    let served = client
        .get(key(1), 64, 1 << 20, turn * 100, LONG_WAIT_US)
        .unwrap();
    let mut bytes = Vec::new();
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        50_000,
        |clients| {
            collect(clients[0], served, &mut bytes);
            clients[0].outcome(served).is_some()
        },
    );
    collect(&mut client, served, &mut bytes);
    let complete = terminal_of(&client, served, "the served GET");

    let absent = client
        .get(key(9), 0, 1 << 20, turn * 100, LONG_WAIT_US)
        .unwrap();
    drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        5_000,
        |clients| clients[0].outcome(absent).is_some(),
    );
    let missing = terminal_of(&client, absent, "the GET of an absent key");

    assert_eq!(
        bytes, object,
        "premise: the served GET delivered the object"
    );
    check_terminal("the served GET", complete, Outcome::Complete);
    check_terminal("the GET of an absent key", missing, Outcome::Missing);
}
