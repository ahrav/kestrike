//! Through a session replacement, a GET of the replaced
//! session ends `SessionMismatch` at once, `Incomplete` when the application holds one of its fragments and
//! `Failed` when it handed out nothing; the client decides both (`Decider::Session`) and queues no CANCEL
//! for either; a successor on the same key is admitted and served to exact bytes; the held fragment keeps
//! its bytes.
//!
//! Both tests run `observe` through `Client` and an owner over the simulated link, with the fixtures of
//! `net::owner_tests` as `net::replacement_tests` uses them. A session is opened. A first GET is driven
//! until the application holds its first fragment while the device holds its next read; a second GET, on
//! another key, is driven until the device holds its first read, so it hands out nothing. Both are
//! undecided at the owner and at the client.
//!
//! - `a_replacement_ends_both_undecided_gets_session_mismatch_at_the_activation`: `Client::session` opens
//!   a second session and the rounds run until the READY activates it. Both GETs read undecided right
//!   after `Client::session` and after each turn of the handshake, while the first session still serves
//!   them. The outcomes are read in the READY's turn, long before either GET's 30-second wait, and each
//!   carries that poll's time as the time it was decided. The owner then counts both requests draining. The
//!   second GET's read returns and the client retires that GET, which frees a wire slot of the new session,
//!   and the successor runs beside the first GET's draining custody: the owner
//!   refuses a successor issued beside both draining requests with `Pressure(RequestPressure)`, since each
//!   draining request keeps its share of the peer's cap.
//! - `without_a_replacement_both_gets_stay_undecided_and_complete_once_their_reads_return`: the control.
//!   The same steps with no second session: after as many rounds neither GET is decided, and once the
//!   device returns the held reads both complete with exact bytes.
//!
//! `observe` reads every value before the fixtures drop and asserts nothing about the property, so a
//! failed expectation ends the test with a result line. Its own `expect`s cover only the steps before the
//! replacement.

use crate::sim::round::{Act, Actor, round};
use crate::storage::owner_fixture::{arena, storage};
use crate::storage::{Crc32c, EngineBudget};

use super::client::SessionState;
use super::fetch::{Decider, Outcome, Releases};
use super::frame::{Kind, Status, parse};
use super::link::{Faults, network};
use super::owner_tests::{client, collect, drive, hold_next_read, key, open, payload, pool, start};

/// What one run of the scenario read, each value before the fixtures dropped.
#[derive(Debug, PartialEq)]
struct Observed {
    /// The first GET's fragment the application holds is the object's first bytes.
    fragment_is_a_prefix: bool,
    /// The second GET handed out nothing before the last step.
    second_handed_out: bool,
    /// The outcomes of the first and the second GET before the last step.
    before: [Option<Outcome>; 2],
    /// Requests the owner counted active before the last step.
    owner_active_before: u32,
    /// The session state right after `Client::session`, when the run replaces.
    opening: Option<SessionState>,
    /// The outcomes of the first and the second GET right after `Client::session` and at the end of each
    /// turn that left the second session `Opening`: the turns that carry its HELLO, CHALLENGE and CONFIRM.
    /// Empty in the control.
    while_opening: Vec<[Option<Outcome>; 2]>,
    /// The time of the poll that took the READY and left the second session `Active`.
    activated_us: Option<u64>,
    /// The outcome of the first and the second GET, who decided it and the time it was decided at, read
    /// in the turn the READY activated the second session, or after the control's rounds.
    after: [Option<(Outcome, Decider, u64)>; 2],
    /// CANCEL frames seen leaving the client during the last step's rounds.
    cancels: usize,
    /// Datagrams and frames the client's polls counted as dropped during the last step's rounds: a
    /// datagram it refused, or a frame it left unsent because the frame's session had ended.
    dropped: u32,
    /// The held fragment still reads the bytes it had, read after the last round of the run, just before
    /// the fragment drops.
    fragment_kept_its_bytes: bool,
    /// Requests the owner counted active and draining after the last step.
    owner_after: (u32, u32),
    /// The same counts when the successor is admitted, once the second GET's read returned.
    owner_beside: Option<(u32, u32)>,
    /// Whether the client retired the replaced second GET ahead of the successor; `None` in the control.
    second_retired: Option<bool>,
    /// The outcome of the GET that follows, and whether the bytes it returned are the object's: the
    /// successor on the first GET's key after a replacement, the two GETs themselves in the control.
    served: Vec<(Option<Outcome>, bool)>,
}

/// Rounds the control runs in place of the handshake, more than the handshake takes.
const CONTROL_ROUNDS: u64 = 200;

fn observe(replace: bool) -> Observed {
    let objects = [payload(30_000, 41), payload(30_000, 43)];
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 41, [Faults::default(); 2]);
    let (mut owner, control) = start(
        &storage,
        &buffers,
        &receive,
        &[(key(1), 0, &objects[0]), (key(2), 0, &objects[1])],
        vec![owner_end],
    );
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let turn = open(&mut client, &mut owner, &control, &nets, 0);

    // The first GET: its first read returns, its next read is held, and the application takes one fragment.
    let first = client
        .get(key(1), 0, 1 << 20, turn * 100, 30_000_000)
        .expect("the first GET is admitted");
    let (read, turn) = hold_next_read(&mut client, &mut owner, &control, &nets[0], turn);
    control.release(read);
    let (first_read, turn) = hold_next_read(&mut client, &mut owner, &control, &nets[0], turn);
    let mut held = None;
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        200,
        |clients| {
            held = held.take().or_else(|| clients[0].take(first));
            held.is_some()
        },
    );
    let fragment = held.expect("the first GET hands out its first fragment");
    let fragment_bytes = fragment.bytes().to_vec();
    let fragment_is_a_prefix = fragment.offset() == 0 && objects[0].starts_with(&fragment_bytes);

    // The second GET: the device holds its first read, so no fragment of it exists.
    let second = client
        .get(key(2), 0, 1 << 20, turn * 100, 30_000_000)
        .expect("the second GET is admitted");
    let (second_read, turn) = hold_next_read(&mut client, &mut owner, &control, &nets[0], turn);
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        20,
        |_| false,
    );
    let second_fragment = client.take(second);
    let second_handed_out = second_fragment.is_some();
    let before = [client.outcome(first), client.outcome(second)];
    let owner_active_before = owner.census().active;

    // The last step: the replacement, or the control's rounds without one.
    let opening = replace.then(|| {
        client.session(turn * 100);
        client.state()
    });
    let mut while_opening = Vec::new();
    if replace {
        while_opening.push([client.outcome(first), client.outcome(second)]);
    }
    let mut activated_us = None;
    let (mut cancels, mut dropped) = (0, 0);
    let mut turn = turn;
    for _ in 0..if replace { 5_000 } else { CONTROL_ROUNDS } {
        let (now, net) = (turn * 100, &nets[0]);
        round(&mut [
            Act::new(Actor::Link(0), &mut || net.borrow_mut().advance(turn)),
            // Each CANCEL is counted in flight right after the client's poll sends it, before the owner can take it.
            Act::new(Actor::Client(0), &mut || {
                dropped += client.poll(now).dropped;
                net.borrow_mut().retain(1, |datagram| {
                    let cancel = parse(Crc32c::detect(), datagram, false)
                        .is_ok_and(|frame| frame.header().kind == Kind::Cancel);
                    cancels += usize::from(cancel);
                    true
                });
            }),
            Act::new(Actor::Disk(0), &mut || control.tick(64)),
            Act::new(Actor::Owner(0), &mut || owner.poll(now)),
        ]);
        turn += 1;
        if replace && client.state() == SessionState::Active {
            activated_us = Some(now);
            break;
        }
        if replace {
            while_opening.push([client.outcome(first), client.outcome(second)]);
        }
    }
    let after = [first, second].map(|id| {
        client
            .terminal(id)
            .map(|terminal| (terminal.outcome, terminal.decided_by, terminal.decided_us))
            .filter(|(outcome, _, _)| client.outcome(id) == Some(*outcome))
    });
    let owner_after = (owner.census().active, owner.census().draining);
    let mut owner_beside = None;
    let mut second_retired = None;

    // What follows: a successor of the new session on the first GET's key, or the two GETs themselves once
    // their reads return.
    let mut served = Vec::new();
    if replace {
        // The second GET's read returns and its custody drains, so the successor runs beside the first GET's
        // draining custody alone, inside the peer's share of requests.
        control.release(second_read);
        turn = drive(
            &mut [&mut client],
            &mut owner,
            &control,
            &nets,
            turn,
            50,
            |_| false,
        );
        owner_beside = Some((owner.census().active, owner.census().draining));
        second_retired = Some(client.retire(second));
        let successor = client.get(key(1), 0, 1 << 20, turn * 100, 30_000_000);
        let mut bytes = Vec::new();
        if let Ok(successor) = successor {
            turn = drive(
                &mut [&mut client],
                &mut owner,
                &control,
                &nets,
                turn,
                5_000,
                |clients| {
                    collect(clients[0], successor, &mut bytes);
                    clients[0].outcome(successor).is_some()
                },
            );
            collect(&mut client, successor, &mut bytes);
            served.push((client.outcome(successor), bytes == objects[0]));
        }
        control.release(first_read);
    } else {
        control.release(first_read);
        control.release(second_read);
        let mut bytes = [fragment_bytes.clone(), Vec::new()];
        turn = drive(
            &mut [&mut client],
            &mut owner,
            &control,
            &nets,
            turn,
            5_000,
            |clients| {
                collect(clients[0], first, &mut bytes[0]);
                collect(clients[0], second, &mut bytes[1]);
                clients[0].outcome(first).is_some() && clients[0].outcome(second).is_some()
            },
        );
        collect(&mut client, first, &mut bytes[0]);
        collect(&mut client, second, &mut bytes[1]);
        served.push((client.outcome(first), bytes[0] == objects[0]));
        served.push((client.outcome(second), bytes[1] == objects[1]));
    }
    // The old custody drains before the fixtures drop.
    drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        50,
        |_| false,
    );
    // Read once every transfer of the run is over: the replacement and the successor's transfer, or in the
    // control both GETs' completions.
    let fragment_kept_its_bytes = fragment.bytes() == &fragment_bytes[..];
    drop(second_fragment);
    drop(fragment);
    Observed {
        fragment_is_a_prefix,
        second_handed_out,
        before,
        owner_active_before,
        opening,
        while_opening,
        activated_us,
        after,
        cancels,
        dropped,
        fragment_kept_its_bytes,
        owner_after,
        owner_beside,
        second_retired,
        served,
    }
}

#[test]
fn a_replacement_ends_both_undecided_gets_session_mismatch_at_the_activation() {
    let seen = observe(true);
    // Premises: the scenario reached the replacement with one fragment out, nothing of the second GET
    // out, both GETs undecided and active at the owner, and the handshake under way.
    assert!(
        seen.fragment_is_a_prefix,
        "premise: the application holds the first GET's first fragment: {seen:?}"
    );
    assert!(
        !seen.second_handed_out,
        "premise: the second GET handed out nothing: {seen:?}"
    );
    assert_eq!(
        seen.before,
        [None, None],
        "premise: both GETs are undecided before the replacement"
    );
    assert_eq!(
        seen.owner_active_before, 2,
        "premise: the owner serves both GETs"
    );
    assert_eq!(
        seen.opening,
        Some(SessionState::Opening),
        "premise: the second session's handshake began"
    );
    let Some(activated_us) = seen.activated_us else {
        panic!("premise: the READY activated the second session: {seen:?}");
    };
    assert!(
        seen.while_opening.len() >= 3,
        "premise: the handshake took turns between Client::session and the READY: {seen:?}"
    );
    // Judgment.
    assert_eq!(
        seen.while_opening,
        vec![[None, None]; seen.while_opening.len()],
        "both GETs stay undecided after Client::session and through every turn of the handshake before the READY"
    );
    assert_eq!(
        seen.after,
        [
            Some((
                Outcome::Incomplete(Status::SessionMismatch),
                Decider::Session,
                activated_us
            )),
            Some((
                Outcome::Failed(Status::SessionMismatch),
                Decider::Session,
                activated_us
            )),
        ],
        "the replaced GETs end SessionMismatch in the turn the READY activates the new session, decided at that poll's time: Incomplete after a fragment, Failed after none"
    );
    assert_eq!(
        (seen.cancels, seen.dropped),
        (0, 0),
        "the client sends no CANCEL for a GET its session's end decided, and queues none: a queued one would count as dropped, unsent under the ended session"
    );
    assert!(
        seen.fragment_kept_its_bytes,
        "the held fragment keeps its bytes through the replacement and the successor's transfer"
    );
    assert_eq!(
        seen.owner_after,
        (0, 2),
        "the owner half: both replaced requests ended and drain while the device holds their reads"
    );
    assert_eq!(
        seen.owner_beside,
        Some((0, 1)),
        "premise: the successor starts beside the first GET's draining custody"
    );
    assert_eq!(
        seen.second_retired,
        Some(true),
        "premise: the client retires the replaced second GET, whose wire slot the successor takes"
    );
    assert_eq!(
        seen.served,
        [(Some(Outcome::Complete), true)],
        "a successor on the same key is admitted and served to exact bytes"
    );
}

#[test]
fn without_a_replacement_both_gets_stay_undecided_and_complete_once_their_reads_return() {
    let seen = observe(false);
    assert!(
        seen.fragment_is_a_prefix,
        "premise: the application holds the first GET's first fragment: {seen:?}"
    );
    assert!(
        !seen.second_handed_out,
        "premise: the second GET handed out nothing: {seen:?}"
    );
    assert_eq!(
        seen.before,
        [None, None],
        "premise: both GETs are undecided before the rounds"
    );
    assert_eq!(
        seen.owner_active_before, 2,
        "premise: the owner serves both GETs"
    );
    assert_eq!(
        (seen.opening, &seen.while_opening, seen.activated_us),
        (None, &Vec::new(), None),
        "premise: the control opens no second session"
    );
    assert_eq!(
        seen.after,
        [None, None],
        "with no replacement neither GET is decided while its read is held"
    );
    assert_eq!(
        (seen.cancels, seen.dropped),
        (0, 0),
        "the control's rounds send no CANCEL and drop nothing"
    );
    assert!(
        seen.fragment_kept_its_bytes,
        "the held fragment keeps its bytes while both GETs complete"
    );
    assert_eq!(
        (seen.owner_after, seen.owner_beside, seen.second_retired),
        ((2, 0), None, None),
        "both requests stay active at the owner"
    );
    assert_eq!(
        seen.served,
        [
            (Some(Outcome::Complete), true),
            (Some(Outcome::Complete), true)
        ],
        "both GETs complete with exact bytes once the device returns their reads"
    );
}
