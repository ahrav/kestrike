//! A GET past a peer's full request share at the owner.
//!
//! A peer fills its request queue to
//! `peer_requests`, and the owner answers `RequestPressure` while the session stays active.
//!
//! The scenario runs one client and one owner over a clean simulated link and a simulated disk, built
//! from the fixtures of `net::owner_tests`. The client opens a session and starts `held` GETs of one
//! published object; the device holds the read of each, so each stays live at the owner. The client then
//! starts one more GET, the probe, and both ends turn for at most `ANSWER_TURNS` turns or until the probe
//! has an outcome. The run reads the probe's outcome, the owner's censuses and its serve report at that
//! point, then lets the device return the held reads, waits for every held GET, and fetches a new GET
//! under the same session.
//!
//! A draining record forms before the held GETs start. The link withholds the DATA
//! references of one GET of the published object. The client takes that GET's bytes and retires it.
//! The draining record counts as one request against the peer's share even after its wire slot becomes free.
//! The link returns the references when the device returns the held reads.
//!
//! - `a_get_past_the_peers_full_share_is_answered_request_pressure`: one record drains and `held` is
//!   `OWNER.peer_requests - 1`, so the peer's share is full. The probe ends
//!   `Outcome::Pressure(Status::RequestPressure)` while the owner's census still shows `peer_requests` live
//!   requests, one of them draining, the serve report counts one refusal for
//!   request pressure and one for the peer's share, and the session is active: the held GETs complete
//!   with the object's bytes and the new GET is served.
//! - `a_get_below_the_peers_share_is_served`: only the held GETs occupy the peer's share, leaving room for
//!   the probe. The
//!   same probe is admitted and completes with the object's bytes inside the answer turns, while the held
//!   read is still held, and the serve report counts no refusal.
//!
//! Premises, which fail a test under the word "premise": the client admitted every GET in its own table
//! (it retires the draining GET before it starts the next GET, so a refusal of the probe is the owner's), the
//! draining GET completed with the object's bytes, each
//! held GET was live at the owner with its read held when the probe started, and the owner drained and
//! shut down. Each run decides its observations into values, shuts the owner down and lets every fixture
//! go before a test asserts.

use std::cell::RefCell;
use std::rc::Rc;

use crate::sim::round::{Act, Actor, round};
use crate::storage::EngineBudget;
use crate::storage::owner_fixture::{SimControl, arena, storage};

use super::client::{Client, SessionState};
use super::datagram::PeerId;
use super::fetch::{Outcome, Releases};
use super::frame::Status;
use super::link::{Faults, LinkEnd, Net, TxRelease, network};
use super::owner_tests::{
    OWNER, TestOwner, client, drive, hold_next_read, key, open, payload, pool, start,
};
use super::requests::RequestId;

/// Turns both ends run after the probe starts before its outcome is read. The client retransmits an
/// unanswered GET every 30 turns (`retry_us` 3,000 at 100 us a turn), so the owner sees the probe several
/// times within the bound.
const ANSWER_TURNS: u64 = 500;

/// Turns both ends run for the held GETs, and for the new GET, to end once the device returns the reads.
const FETCH_TURNS: u64 = 20_000;

/// Both ends run for `SETTLE_TURNS` after the client retires a GET whose DATA references the link withholds.
const SETTLE_TURNS: u64 = 20;

/// What one run showed.
#[derive(Debug)]
struct Run {
    /// The setup premises that did not form.
    unformed: Vec<&'static str>,
    /// The owner's live requests, and the peer's active and draining records, when the probe started.
    live_before: (u32, u32, u32),
    /// The probe's outcome after at most `ANSWER_TURNS` turns, the held reads still held.
    probe: Option<Outcome>,
    /// The same three counts when the probe's outcome was read.
    live_at_answer: (u32, u32, u32),
    /// The rise of the serve report's `RequestPressure` refusals and of its peer-share refusals between
    /// the probe's start and the reading of its outcome.
    refused: (u64, u64),
    /// The session's state when the probe's outcome was read.
    state_at_answer: SessionState,
    /// The probe's slot retired after its outcome.
    retired: bool,
    /// Each held GET's outcome and whether its bytes are the object's, after the reads returned.
    held: Vec<(Option<Outcome>, bool)>,
    /// Whether the bytes the client took for the probe inside the answer turns are the object's.
    probe_exact: bool,
    /// The new GET's outcome and whether its bytes are the object's.
    new: (Option<Outcome>, bool),
    /// The session's state at the end.
    state_at_end: SessionState,
}

/// Turns both ends until request `id` has an outcome or `FETCH_TURNS` pass, taking its fragments, and returns
/// the outcome and whether the bytes taken are `object`.
fn fetch<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    owner: &mut TestOwner<'_, '_, '_>,
    control: &SimControl,
    nets: &[Rc<RefCell<Net<'_>>>],
    turn: &mut u64,
    id: RequestId,
    object: &[u8],
) -> (Option<Outcome>, bool) {
    let mut bytes = Vec::new();
    *turn = drive(
        &mut [&mut *client],
        owner,
        control,
        nets,
        *turn,
        FETCH_TURNS,
        |clients| {
            while let Some(fragment) = clients[0].take(id) {
                bytes.extend_from_slice(fragment.bytes());
            }
            clients[0].outcome(id).is_some()
        },
    );
    (client.outcome(id), bytes == object)
}

/// `run` returns after the owner shuts down and every fixture ends. `draining` counts completed GETs whose
/// DATA references the link retains; `held` counts GETs that remain active during the probe because their
/// reads are held.
fn run(draining: usize, held: usize) -> Run {
    let mut unformed = Vec::new();
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let object = payload(20_000, 1);
    let published = [(key(1), 0, object.as_slice())];
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 1381, [Faults::default(); 2]);
    let (mut owner, control) = start(&storage, &buffers, &receive, &published, vec![owner_end]);
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let mut turn = open(&mut client, &mut owner, &control, &nets, 0);

    // Each owner record remains draining after client retirement because the link retains the GET's DATA
    // references.
    nets[0].borrow_mut().set_tx_release(TxRelease::Withheld);
    for _ in 0..draining {
        let Ok(id) = client.get(key(1), 0, 1 << 20, turn * 100, 30_000_000) else {
            unformed.push("the client admitted a draining GET");
            continue;
        };
        let seen = fetch(
            &mut client,
            &mut owner,
            &control,
            &nets,
            &mut turn,
            id,
            &object,
        );
        if seen != (Some(Outcome::Complete), true) || !client.retire(id) {
            unformed.push("a draining GET completed with the object's bytes and retired");
        }
        turn = drive(
            &mut [&mut client],
            &mut owner,
            &control,
            &nets,
            turn,
            SETTLE_TURNS,
            |_| false,
        );
    }
    nets[0].borrow_mut().set_tx_release(TxRelease::AtDelivery);

    // The held GETs: the device holds the read of each, so each stays live at the owner.
    let mut pending = Vec::new();
    for _ in 0..held {
        match client.get(key(1), 0, 1 << 20, turn * 100, 30_000_000) {
            Ok(id) => {
                let (token, at) = hold_next_read(&mut client, &mut owner, &control, &nets[0], turn);
                turn = at;
                pending.push((id, token));
            }
            Err(_) => unformed.push("the client admitted a held GET"),
        }
    }
    let live = |owner: &TestOwner<'_, '_, '_>| {
        let peer = owner.peer_census(PeerId(0));
        (owner.census().live(), peer.active, peer.draining)
    };
    let live_before = live(&owner);
    let formed = ((draining + held) as u32, held as u32, draining as u32);
    if live_before != formed || pending.len() != held {
        unformed
            .push("each record of the peer stands at the owner, draining or with its read held");
    }

    // The probe.
    let report = owner.serve_report();
    let probe = client.get(key(1), 0, 1 << 20, turn * 100, 30_000_000).ok();
    if probe.is_none() {
        unformed.push("the client admitted the probe in its own table");
    }
    let mut probe_bytes = Vec::new();
    turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        ANSWER_TURNS,
        |clients| {
            probe.is_some_and(|id| {
                while let Some(fragment) = clients[0].take(id) {
                    probe_bytes.extend_from_slice(fragment.bytes());
                }
                clients[0].outcome(id).is_some()
            })
        },
    );
    let answered = probe.and_then(|id| client.outcome(id));
    let live_at_answer = live(&owner);
    let ended = owner.serve_report();
    let refused = (
        ended.refused_of(Status::RequestPressure) - report.refused_of(Status::RequestPressure),
        ended.refused_pressure.peer - report.refused_pressure.peer,
    );
    let state_at_answer = client.state();
    let retired = answered.is_some() && probe.is_some_and(|id| client.retire(id));

    // Returning DATA references lets the owner reclaim draining records; returning held reads lets active
    // GETs resume.
    let withheld = nets[0].borrow().withheld();
    for _ in 0..withheld {
        nets[0].borrow_mut().return_tx(0);
    }
    for &(_, token) in &pending {
        control.release(token);
    }
    let mut fetched = Vec::new();
    for &(id, _) in &pending {
        let seen = fetch(
            &mut client,
            &mut owner,
            &control,
            &nets,
            &mut turn,
            id,
            &object,
        );
        if !client.retire(id) {
            unformed.push("a held GET retired after its outcome");
        }
        fetched.push(seen);
    }
    let probe_exact = probe_bytes == object;

    // A new GET under the same session.
    let new = match client.get(key(1), 0, 1 << 20, turn * 100, 30_000_000) {
        Ok(id) => {
            let seen = fetch(
                &mut client,
                &mut owner,
                &control,
                &nets,
                &mut turn,
                id,
                &object,
            );
            let _ = client.retire(id);
            seen
        }
        Err(_) => (None, false),
    };
    let state_at_end = client.state();

    let _ = owner.close(turn * 100);
    for at in turn..turn + 2_000 {
        if owner.blockers().is_none() {
            break;
        }
        round(&mut [
            Act::new(Actor::Disk(0), &mut || control.tick(64)),
            Act::new(Actor::Owner(0), &mut || owner.poll(at * 100)),
        ]);
    }
    if owner.shutdown().is_err() {
        unformed.push("the owner drained and shut down");
    }
    drop(client);
    Run {
        unformed,
        live_before,
        probe: answered,
        live_at_answer,
        refused,
        state_at_answer,
        retired,
        held: fetched,
        probe_exact,
        new,
        state_at_end,
    }
}

/// A peer that holds its whole request share at the owner has its next GET answered
/// `RequestPressure` while the share is still full, and its session stays active.
#[test]
fn a_get_past_the_peers_full_share_is_answered_request_pressure() {
    let share = OWNER.peer_requests as usize;
    let run = run(1, share - 1);
    assert!(run.unformed.is_empty(), "premise: {:?}", run.unformed);
    assert_eq!(
        run.live_before,
        (share as u32, share as u32 - 1, 1),
        "premise: the peer's share of {share} is full when the probe starts, one record of it draining: {run:?}"
    );

    assert_eq!(
        run.probe,
        Some(Outcome::Pressure(Status::RequestPressure)),
        "answer: the GET past the full share of {share} was not answered RequestPressure within \
         {ANSWER_TURNS} turns: {run:?}"
    );
    assert_eq!(
        run.live_at_answer,
        (share as u32, share as u32 - 1, 1),
        "answer: the share was not still full when the answer was read: {run:?}"
    );
    assert_eq!(
        run.refused,
        (1, 1),
        "answer: the owner did not count one RequestPressure refusal for the peer's share: {run:?}"
    );
    assert!(
        run.retired,
        "answer: the refused GET did not retire: {run:?}"
    );

    assert_eq!(
        run.state_at_answer,
        SessionState::Active,
        "session: the session is not active under the pressure: {run:?}"
    );
    assert!(
        run.held.len() == share - 1
            && run
                .held
                .iter()
                .all(|seen| *seen == (Some(Outcome::Complete), true)),
        "session: a held GET did not complete with the object's bytes: {run:?}"
    );
    assert_eq!(
        (run.new, run.state_at_end),
        ((Some(Outcome::Complete), true), SessionState::Active),
        "session: a new GET under the same session was not served: {run:?}"
    );
}

/// Only the held GETs count against the peer's share, leaving room for the probe.
/// The device still holds the held GET's read when the probe completes, so the probe met an occupied share.
#[test]
fn a_get_below_the_peers_share_is_served() {
    let share = OWNER.peer_requests as usize;
    let run = run(0, share - 1);
    assert!(run.unformed.is_empty(), "premise: {:?}", run.unformed);
    assert_eq!(
        run.live_before,
        (share as u32 - 1, share as u32 - 1, 0),
        "premise: the peer's share of {share} has room for one request when the probe starts: {run:?}"
    );

    assert_eq!(
        run.refused,
        (0, 0),
        "answer: the owner counted a refusal for a share with room: {run:?}"
    );
    assert_ne!(
        run.probe,
        Some(Outcome::Pressure(Status::RequestPressure)),
        "answer: a GET within the share was answered RequestPressure: {run:?}"
    );
    // The probe's own read is not held, so the probe ends before the held read returns.
    assert_eq!(
        (run.probe, run.retired),
        (Some(Outcome::Complete), true),
        "answer: the GET within the share was not served while the held read was still held: {run:?}"
    );
    assert!(
        run.probe_exact,
        "answer: the GET within the share was not served the object's bytes: {run:?}"
    );
    assert!(
        run.held.len() == share - 1
            && run
                .held
                .iter()
                .all(|seen| *seen == (Some(Outcome::Complete), true)),
        "session: a held GET did not complete with the object's bytes: {run:?}"
    );
    assert_eq!(
        (run.new, run.state_at_end),
        ((Some(Outcome::Complete), true), SessionState::Active),
        "session: a new GET under the same session was not served: {run:?}"
    );
}
