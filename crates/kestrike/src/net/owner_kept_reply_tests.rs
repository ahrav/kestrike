//! The reply to a HELLO an owner took while its authority recovered, across the owner's observations of that authority.
//!
//! An owner takes an authenticated HELLO in every authority state and sends a bootstrap reply only while it serves, so the CHALLENGE to a HELLO it took while recovering waits in the peer's reply slot. The cases turn one owner and one client over one link, on turn times each case passes in, and read the slot, the waiting count and the link at the owner's observation of each change of its authority:
//!
//! - The kept edge: the last observed pair is `Recovering` with a token and the new pair is `Serving` with that token equal in every field. A slot that holds the CHALLENGE of its peer's pending handshake stays and leaves at the first serving poll; a slot whose handshake ended or names other values, and a READY in a slot, are retired there with nothing sent.
//! - Every other change retires the slot and lowers the count: another token at the step to serving, a token that differs only in a field the tenure's projection drops, no token ahead of the fencing boundary, the step into `Recovering` under the token a machine held ahead of the boundary, and a step to `Closed` or `Withdrawn` under the unchanged token.
//! - Under the request driver's session policy the kept CHALLENGE reaches a client whose record reads down behind its failed opening, and the handshake it resumes is the one activation of both ends.

use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use crate::failover::serving::{Cause, Event, State, Token};
use crate::net::client::{Client, SessionState};
use crate::net::fetch::{Outcome, Releases};
use crate::net::link::{Faults, LinkEnd, Net, NetReport, network};
use crate::net::owner_tests::{
    Mux, OWNER, PRINCIPALS, TestOwner, a_retirement_discards_the_waiting_reply, client,
    client_config, collect, key, payload, pool, start_on,
};
use crate::net::owner_view::tenure_of;
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};
use crate::storage::owner_fixture::{
    BUFFER, DEPTH, Device, SimControl, SimDisk, TICK, TestPlatform, arena, device_with, reserve,
    storage,
};
use crate::storage::{MetadataOutcome, Readiness, ServingAuthority, Storage};

/// The link end of the client: the direction that carries what the owner sent.
const TOWARD_CLIENT: usize = 0;

/// Microseconds of the cases' time one turn takes.
const TURN_US: u64 = 100;

/// The one peer of the scene's owner.
const PEER: PeerId = PeerId(0);

/// One owner and one client over one link, turned by the case.
struct Scene<'s, 'm> {
    owner: TestOwner<'s, 'm, 'm>,
    control: SimControl,
    client: Client<'m, LinkEnd<'m>>,
    net: Rc<RefCell<Net<'m>>>,
    storage: &'s Storage<TestPlatform>,
    /// The next turn's number; the turn runs at `turn * TURN_US`.
    turn: u64,
}

/// An owner started over a volume attached under `authority`, serving the link end `end`, and its device's control. With `loaded` the volume is formatted and loaded ahead of the owner's start and is not live, so the authority has crossed the fencing boundary and stands `Recovering` until the volume goes live; without it the owner starts ahead of the boundary and its own polls run the attach gate.
fn started<'s, 'm>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'m crate::storage::BufferArena<TestPlatform>,
    receive: &'m PacketPool<'m>,
    (authority, loaded): (ServingAuthority, bool),
    end: LinkEnd<'m>,
) -> (TestOwner<'s, 'm, 'm>, SimControl) {
    let (disk, control) = device_with(7, BUFFER);
    let mut volume = Volume::attach(
        storage,
        buffers,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        authority,
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 25),
    )
    .map_err(|(error, _)| error)
    .expect("the volume attaches");
    if loaded {
        load(&mut volume, &control);
    }
    let device = Device { volume, control };
    start_on(OWNER, storage, device, receive, Mux::new(vec![end]))
}

/// Formats `volume`'s fresh media and ticks its device and its storage until it is loaded, with no poll of an owner: its authority crosses the fencing boundary and stands `Recovering`, short of live.
fn load(volume: &mut Volume<'_, '_, TestPlatform, SimDisk>, control: &SimControl) {
    let mut out = Vec::with_capacity(16);
    for _ in 0..64 {
        if volume.metadata_outcome() == MetadataOutcome::Unformatted {
            volume.format().expect("fresh media formats");
        }
        control.tick(64);
        let _ = volume.poll_storage(0, &mut out);
    }
    assert_eq!(volume.readiness(), Readiness::Loaded, "premise");
}

/// A scene whose owner is [`started`] under `authority` and `loaded`.
fn scene(authority: ServingAuthority, loaded: bool, body: impl FnOnce(Scene<'_, '_>)) {
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 61, [Faults::default(); 2]);
    let stand = (authority, loaded);
    let (owner, control) = started(&storage, &buffers, &receive, stand, owner_end);
    let client = client(0, &client_pool, &releases, client_end);
    body(Scene {
        owner,
        control,
        client,
        net,
        storage: &storage,
        turn: 0,
    });
}

/// A scene whose owner recovers under the fixture's token, which its machine held ahead of the fencing boundary.
fn recovering(body: impl FnOnce(Scene<'_, '_>)) {
    scene(ServingAuthority::fixture(), true, body);
}

impl Scene<'_, '_> {
    /// The time of the next turn.
    fn now(&self) -> u64 {
        self.turn * TURN_US
    }

    /// One turn of the owner alone: the link's advance, the device's tick and the owner's poll. The client takes no poll, so the link carries nothing new toward the owner.
    fn owner_turn(&mut self) {
        let now = self.now();
        self.net.borrow_mut().advance(self.turn);
        self.control.tick(64);
        self.owner.poll(now);
        self.turn += 1;
    }

    /// One turn of both ends: the client's poll, then the owner's turn, so a frame the link does not delay reaches the owner in the turn that sent it and the owner's answer reaches the client's next poll.
    fn turn(&mut self) {
        let _ = self.client.poll(self.now());
        self.owner_turn();
    }

    /// The pair the owner last observed of its authority.
    fn seen(&self) -> (State, Option<Token>) {
        self.owner.authority_seen
    }

    /// The kind of each datagram that stands on the link toward the client, the oldest first.
    fn toward_client(&self) -> Vec<Kind> {
        let crc = self.owner.crc;
        let mut kinds = Vec::new();
        self.net.borrow_mut().retain(TOWARD_CLIENT, |bytes| {
            let frame = parse(crc, bytes, false).expect("a frame of the owner");
            kinds.push(frame.header().kind);
            true
        });
        kinds
    }

    /// Brings the owner's volume live, which steps its authority to `Serving` under the token it holds. The owner observes the step at its next poll.
    fn serve(&mut self) {
        let feed = self.storage.feed_contract();
        assert_eq!(self.owner.begin_replay(feed, 0), Ok(Readiness::Live));
        assert_eq!(self.owner.volume.authority_state(), State::Serving);
    }

    /// Turns both ends while the owner recovers and the client's opening stands, and requires of each turn that the owner observes `Recovering`, has sent nothing and left nothing on the link toward the client. Returns once the client's resends are spent and its opening has failed.
    fn recover_until_the_opening_fails(&mut self) {
        while self.client.state() == SessionState::Opening {
            self.turn();
            assert_eq!(self.seen().0, State::Recovering, "turn {}", self.turn);
            assert_eq!(
                (self.owner.report.sent, self.toward_client()),
                (0, Vec::new()),
                "turn {}: a recovering owner sends no reply",
                self.turn
            );
            assert!(self.turn < 1_000, "the opening ends");
        }
        assert_eq!(self.client.state(), SessionState::Failed);
    }

    /// Publishes an object through the owner's local fill and requires the client's GET of it to end `Complete` with the object's bytes, which a client gets only under an active session the owner serves.
    fn serves(&mut self) {
        let object = payload(20_000, 61);
        let mut fill = reserve(self.storage, &key(1), 0, object.len()).expect("a fill");
        let mut taken = 0;
        while !self.owner.fill_progress(&fill).is_ready() {
            let end = (taken + 4096).min(object.len());
            let mut budget = crate::storage::WorkBudget::with_io(0, usize::MAX, usize::MAX);
            if let Ok(n) = self
                .owner
                .receive_fill(&mut fill, &object[taken..end], &mut budget)
            {
                taken += n;
            }
            self.turn();
            assert!(self.turn < 20_000, "the fill finishes its writes");
        }
        let mut budget = crate::storage::WorkBudget::new(1024);
        drop(
            self.owner
                .publish_fill(fill, u64::MAX, 2, &mut budget)
                .expect("the fill publishes"),
        );
        let id = (self.client)
            .get(key(1), 0, 1 << 20, self.now(), 30_000_000)
            .expect("the active session admits a GET");
        let mut bytes = Vec::new();
        while self.client.outcome(id).is_none() {
            self.turn();
            collect(&mut self.client, id, &mut bytes);
            assert!(self.turn < 20_000, "the GET ends");
        }
        assert_eq!(self.client.outcome(id), Some(Outcome::Complete));
        assert_eq!(bytes, object, "the session serves the object's bytes");
    }

    /// Requires that the link lost, refused and damaged no datagram in either direction, and that the owner dropped none it received.
    fn lost_nothing(&self) {
        for side in 0..2 {
            let report = self.net.borrow().report(side);
            let whole = NetReport {
                delayed: report.delayed,
                delivered: report.delivered,
                ..NetReport::default()
            };
            assert_eq!(report, whole, "toward end {side}");
        }
        assert_eq!(self.owner.report.dropped, 0, "the owner dropped a datagram");
    }

    /// Requires the session of both ends to be the one handshake of epoch `epoch`: the owner issued no later epoch, so it took no HELLO behind that handshake's, and each end activated once.
    fn one_session_of(&self, epoch: u64) {
        assert_eq!(
            (self.owner.session_epoch(PEER), self.client.session_epoch()),
            (Some(epoch), Some(epoch)),
            "both ends hold the session of the handshake's epoch"
        );
        assert_eq!(
            (
                self.owner.sessions.view(PEER).issued,
                self.owner.session_report().activations,
                self.client.session_report().activations,
            ),
            (epoch, 1, 1),
            "no HELLO behind the handshake's, and one activation at each end"
        );
    }
}

/// The HELLO frames one opening of the scene's client sends before it fails: the first and each resend.
fn hellos() -> u64 {
    1 + u64::from(client_config(0).bootstrap_attempts)
}

/// A client opens toward a recovering owner, which takes the opening's HELLO and each resend of it and sends nothing, so the resends are spent and the opening fails while one CHALLENGE, the answer to the last HELLO, waits at the owner. The owner's first serving poll under the token it recovered under sends that CHALLENGE and no other frame, a HOLDER queued for the peer among those it retires, and the client is active behind its CONFIRM and the owner's READY under that handshake's epoch, with no further HELLO and no datagram lost, and is served under the session.
#[test]
fn the_reply_to_a_hello_taken_while_recovering_leaves_at_the_first_serving_poll() {
    recovering(|mut scene| {
        scene.client.session(0);
        scene.recover_until_the_opening_fails();
        let last = hellos();
        let waiting = scene.owner.replies[0].expect("a reply waits");
        assert_eq!(scene.owner.waiting, 1, "one slot waits");
        assert_eq!(
            (waiting.kind, waiting.epoch, waiting.sequence),
            (Kind::Challenge, last, last),
            "the slot holds the CHALLENGE to the opening's last HELLO"
        );
        // A HOLDER stands queued for the peer at the step, which retires the peer's other work beside the kept CHALLENGE.
        let holder = Header {
            principal: PRINCIPALS[0],
            ..header(Kind::Holder, 0, [0; 32])
        };
        scene.owner.queue_ownership(0, (holder, None));
        scene.serve();
        scene.owner_turn();
        let first_serving_poll = scene.toward_client();
        let staged = (scene.owner.report.sent, scene.owner.report.failed);
        for _ in 0..64 {
            scene.turn();
        }
        assert_eq!(
            (first_serving_poll, scene.client.state()),
            (vec![Kind::Challenge], SessionState::Active),
            "the first serving poll sends the kept CHALLENGE, and the opening it answers completes"
        );
        assert_eq!(
            staged,
            (1, 0),
            "the step retired the peer's HOLDER: the first serving poll staged the CHALLENGE alone"
        );
        assert_eq!((scene.seen().0, scene.owner.waiting), (State::Serving, 0));
        scene.one_session_of(last);
        scene.lost_nothing();
        scene.serves();
    });
}

/// The second arm: the scripted link holds the opening's last HELLO in transport through the recovery. The owner takes the HELLOs ahead of it while recovering, so one CHALLENGE waits and none is sent, and the opening fails. The held HELLO arrives behind the owner's first serving poll; the serving owner answers it, and the client is active under that last handshake's epoch with no further HELLO and no datagram lost, and is served under the session. The CHALLENGE to the earlier HELLO opens nothing, kept or retired: a client takes only the CHALLENGE that echoes its last bootstrap frame.
#[test]
fn a_hello_left_in_transport_through_the_recovery_is_answered_by_the_serving_owner() {
    /// The link end of the owner.
    const TOWARD_OWNER: usize = 1;
    recovering(|mut scene| {
        let taken = hellos() - 1;
        let held = Rule::new(Selector::Kind(Kind::Hello), Effect::Delay(100));
        let rules = vec![held.window(taken as u32, 1)];
        let chain = Chain::new(rules, &[], &MANIFEST).expect("a chain within the manifest");
        scene.net.borrow_mut().set_rules(chain);
        scene.client.session(0);
        scene.recover_until_the_opening_fails();
        let waiting = scene.owner.replies[0].expect("a reply waits");
        assert_eq!(scene.owner.waiting, 1, "one slot waits");
        assert_eq!(
            (waiting.kind, waiting.epoch, waiting.sequence),
            (Kind::Challenge, taken, taken),
            "the slot holds the CHALLENGE to the last HELLO the owner took"
        );
        scene.serve();
        scene.owner_turn();
        assert_eq!(
            (scene.seen().0, scene.net.borrow().pending(TOWARD_OWNER)),
            (State::Serving, 1),
            "the opening's last HELLO stands on the link behind the first serving poll"
        );
        for _ in 0..200 {
            scene.turn();
        }
        assert_eq!(scene.client.state(), SessionState::Active);
        scene.one_session_of(hellos());
        scene.lost_nothing();
        scene.serves();
    });
}

/// What the owner holds and has sent behind a step that follows a waiting CHALLENGE.
#[derive(Debug)]
struct Left {
    /// The pair the owner had observed of its authority while the CHALLENGE waited, and the pair it observed behind the step.
    seen: [(State, Option<Token>); 2],
    /// The peer's reply slot and the count of waiting replies behind that observation, ahead of any send.
    slot: (Option<Bootstrap>, u32),
    /// The frames the owner sent from the step on through eight further turns, the datagrams on the link toward the client, and the activations of the owner's session table.
    sent: (u64, Vec<Kind>, u64),
    /// Whether the peer's handshake still stands pending at the owner.
    pending: bool,
}

/// Opens the client's session toward the owner of a [`scene`] of `authority` and `loaded`, has the owner take the HELLO and requires its CHALLENGE to wait unsent, then runs `step` and eight turns of the owner alone, and returns what they left.
/// The client takes no poll behind its HELLO, so the owner receives nothing new: a frame toward the client behind the step answers the handshake of that HELLO, and an activation is that handshake's.
fn behind_a_waiting_challenge(
    authority: ServingAuthority,
    loaded: bool,
    step: impl FnOnce(&mut Scene<'_, '_>),
) -> Left {
    let mut left = None;
    scene(authority, loaded, |mut scene| {
        scene.client.session(0);
        let _ = scene.client.poll(0);
        // The owner's receive step alone takes the HELLO, so no storage tick stands between the HELLO and the reading of the slot, where a poll ahead of the fencing boundary could cross it.
        scene.owner.receive_batch(0);
        let slot = scene.owner.replies[0].map(|reply| reply.kind);
        assert_eq!(
            (slot, scene.owner.waiting, scene.toward_client()),
            (Some(Kind::Challenge), 1, Vec::new()),
            "premise: the CHALLENGE waits and the link carries nothing toward the client"
        );
        let (before, sent) = (scene.seen(), scene.owner.report.sent);
        step(&mut scene);
        // Where the step left the observation to the owner, the owner observes with no poll around it: a serving owner's poll sends a kept reply behind its observation and leaves the slot as a retirement does.
        if scene.seen() == before {
            let now = scene.now();
            scene.owner.observe_authority(now);
        }
        let after = scene.seen();
        let slot = (scene.owner.replies[0], scene.owner.waiting);
        for _ in 0..8 {
            scene.owner_turn();
        }
        left = Some(Left {
            seen: [before, after],
            slot,
            sent: (
                scene.owner.report.sent - sent,
                scene.toward_client(),
                scene.owner.session_report().activations,
            ),
            pending: scene.owner.sessions.view(PEER).pending.is_some(),
        });
    });
    left.expect("the scene ran")
}

/// The slot and the count of an owner that retired its waiting reply.
const RETIRED: (Option<Bootstrap>, u32) = (None, 0);

/// What an owner that retired its waiting reply sent behind the step: no frame, no datagram toward the client and no activation.
fn nothing() -> (u64, Vec<Kind>, u64) {
    (0, Vec::new(), 0)
}

/// Whether `left` crossed the kept edge: `Recovering` to `Serving` under one token, equal in every field.
fn kept_edge(left: &Left) -> bool {
    let [(before, held), (after, holds)] = left.seen;
    (before, after) == (State::Recovering, State::Serving) && held.is_some() && held == holds
}

/// At the kept edge a slot stays only while it holds the CHALLENGE of its peer's pending handshake. A CHALLENGE whose handshake ended, or whose epoch, owner nonce, client nonce or caps are not the pending handshake's, as behind a handshake that replaced the one it answered, is retired with nothing sent.
#[test]
fn a_challenge_whose_handshake_ended_or_was_replaced_is_retired_at_the_kept_edge() {
    type Plant = fn(&mut Scene<'_, '_>);
    fn slot<'o>(scene: &'o mut Scene<'_, '_>) -> &'o mut Bootstrap {
        scene.owner.replies[0].as_mut().expect("a reply waits")
    }
    let plants: [(&str, Plant); 5] = [
        ("the handshake ended", |scene| scene.owner.end_sessions()),
        ("another epoch", |scene| slot(scene).epoch += 1),
        ("another owner nonce", |scene| {
            slot(scene).owner_nonce[0] ^= 1
        }),
        ("another client nonce", |scene| {
            slot(scene).client_nonce[0] ^= 1
        }),
        ("other caps", |scene| slot(scene).caps.window -= 1),
    ];
    for (case, plant) in plants {
        let left = behind_a_waiting_challenge(ServingAuthority::fixture(), true, |scene| {
            plant(scene);
            scene.serve();
        });
        assert!(kept_edge(&left), "premise, {case}: {left:?}");
        assert_eq!(left.slot, RETIRED, "{case}: the slot and the count");
        assert_eq!(left.sent, nothing(), "{case}");
        assert_eq!(left.pending, case != "the handshake ended", "{case}");
    }
}

/// At the kept edge a READY in a slot is retired with nothing sent, also one that names the pending handshake's epoch, nonces and caps under the serving tenure, which a send would encode.
#[test]
fn a_ready_in_a_slot_is_retired_at_the_kept_edge() {
    let left = behind_a_waiting_challenge(ServingAuthority::fixture(), true, |scene| {
        let tenure = scene.seen().1.map(tenure_of);
        let slot = scene.owner.replies[0].as_mut().expect("a reply waits");
        (slot.kind, slot.tenure) = (Kind::Ready, tenure);
        scene.serve();
    });
    assert!(kept_edge(&left), "premise: {left:?}");
    assert_eq!(left.slot, RETIRED, "a READY: the slot and the count");
    assert_eq!(left.sent, nothing());
}

/// A step to `Serving` under a later tenure's token retires the reply to the HELLO the owner took while recovering: the tokens share their lineage and differ, so the step is not the kept edge, and no CHALLENGE, READY or activation of the earlier handshake appears under the new token.
#[test]
fn a_later_tenure_at_the_step_to_serving_retires_the_waiting_reply() {
    let left = behind_a_waiting_challenge(ServingAuthority::fixture(), true, |scene| {
        scene.owner.volume.serve_later_tenure();
    });
    let [(before, held), (after, holds)] = left.seen;
    assert_eq!((before, after), (State::Recovering, State::Serving));
    let (held, holds) = (held.expect("a token"), holds.expect("a token"));
    assert!(held != holds && held.lineage == holds.lineage, "premise");
    assert_eq!(left.slot, RETIRED, "a later tenure: the slot and the count");
    assert_eq!(left.sent, nothing());
    assert!(!left.pending, "the tenure's change ends the handshake");
}

/// A step to `Serving` under a token that differs from the recovering one in its shard alone retires the waiting reply. The two tokens project to one tenure, so the sessions stand and the handshake stays pending: equal tenures are not the equal token of the kept edge.
#[test]
fn a_token_that_differs_outside_the_tenure_retires_the_waiting_reply() {
    let left = behind_a_waiting_challenge(ServingAuthority::fixture(), true, |scene| {
        let held = scene.seen().1.expect("a token");
        let shard = crate::net::ownership::Shard::new(held.shard.get() + 1).expect("a shard");
        // An activated epoch is `2E + 2` for the attempt count `E` its session was bumped from.
        let attempts = held.epoch.get() / 2 - 1;
        let session = crate::storage::session_on(shard, held.generation.get(), attempts);
        scene.owner.volume.serve_tenure(session);
    });
    let [(before, held), (after, holds)] = left.seen;
    assert_eq!((before, after), (State::Recovering, State::Serving));
    let (held, holds) = (held.expect("a token"), holds.expect("a token"));
    assert!(
        held != holds && tenure_of(held) == tenure_of(holds),
        "premise: {held:?} {holds:?}"
    );
    assert_eq!(left.slot, RETIRED, "one tenure: the slot and the count");
    assert_eq!(left.sent, nothing());
    assert!(left.pending, "an equal tenure keeps the handshake");
}

/// Turns the owner alone until its authority has crossed the fencing boundary.
fn cross_the_boundary(scene: &mut Scene<'_, '_>) {
    while scene.owner.volume.authority_state() == State::PreBoundary {
        scene.owner_turn();
        assert!(scene.turn < 1_000, "the attach gate ends");
    }
}

/// An owner that holds no token ahead of the fencing boundary retires the reply to a HELLO it took there, at the crossing that issues its token and at a close ahead of the crossing: no token is no equal token, also where neither observed pair holds one.
#[test]
fn an_owner_with_no_token_ahead_of_the_fencing_boundary_retires_the_reply_taken_there() {
    let authority = ServingAuthority::fixture_pre_boundary;
    let left = behind_a_waiting_challenge(authority(), false, cross_the_boundary);
    let [before, (after, holds)] = left.seen;
    assert_eq!(
        (before, after),
        ((State::PreBoundary, None), State::Recovering)
    );
    assert!(holds.is_some(), "premise: the crossing issues the token");
    assert_eq!(left.slot, RETIRED, "the crossing: the slot and the count");
    assert_eq!(left.sent, nothing(), "the crossing");
    let left = behind_a_waiting_challenge(authority(), false, |scene| {
        let now = scene.now();
        scene.owner.authority_event(Event::Close, now);
    });
    let closed = [(State::PreBoundary, None), (State::Closed, None)];
    assert_eq!(left.seen, closed, "premise: neither pair holds a token");
    assert_eq!(left.slot, RETIRED, "the close: the slot and the count");
    assert_eq!(left.sent, nothing(), "the close");
}

/// An owner whose machine holds its token ahead of the fencing boundary retires the reply to a HELLO it took there at the step into `Recovering`, under that same token: an equal token keeps a reply only at the step from `Recovering` to `Serving`.
#[test]
fn the_step_into_recovering_under_the_held_token_retires_the_reply_taken_ahead_of_it() {
    let left = behind_a_waiting_challenge(ServingAuthority::fixture(), false, cross_the_boundary);
    let [(before, held), (after, holds)] = left.seen;
    assert_eq!((before, after), (State::PreBoundary, State::Recovering));
    assert!(held.is_some() && held == holds, "premise: one token");
    assert_eq!(
        left.slot, RETIRED,
        "into Recovering: the slot and the count"
    );
    assert_eq!(left.sent, nothing());
}

/// An owner that observes `Serving` straight behind `PreBoundary` under one token retires the reply to a HELLO it took ahead of the boundary: its volume crossed, loaded and went live between two observations, and the kept edge starts at an observed `Recovering`.
#[test]
fn a_step_from_ahead_of_the_boundary_straight_to_serving_retires_the_reply_taken_there() {
    let left = behind_a_waiting_challenge(ServingAuthority::fixture(), false, |scene| {
        load(&mut scene.owner.volume, &scene.control);
        scene.serve();
    });
    let [(before, held), (after, holds)] = left.seen;
    assert_eq!((before, after), (State::PreBoundary, State::Serving));
    assert!(held.is_some() && held == holds, "premise: one token");
    assert_eq!(
        left.slot, RETIRED,
        "past Recovering: the slot and the count"
    );
    assert_eq!(left.sent, nothing());
    assert!(left.pending, "an equal tenure keeps the handshake");
}

/// A recovering authority that closes or withdraws under its token retires the waiting reply: the kept edge ends in `Serving`.
#[test]
fn a_recovering_authority_that_closes_or_withdraws_retires_the_waiting_reply() {
    for (event, to) in [
        (Event::Close, State::Closed),
        (Event::Withdraw(Cause::Planned), State::Withdrawn),
    ] {
        let left = behind_a_waiting_challenge(ServingAuthority::fixture(), true, |scene| {
            let now = scene.now();
            scene.owner.authority_event(event, now);
        });
        let [(before, held), (after, holds)] = left.seen;
        assert_eq!((before, after), (State::Recovering, to));
        assert!(
            held.is_some() && held == holds,
            "premise, {to:?}: one token"
        );
        assert_eq!(
            left.slot, RETIRED,
            "{to:?} from Recovering: the slot and the count"
        );
        assert_eq!(left.sent, nothing(), "{to:?}");
    }
}

/// Steps the serving authority of `owner`, whose one reply waits, with `event`, and returns the state the owner observed behind the step with whether it holds the token it served under, and the peer's slot with the waiting count.
fn step_from_serving(
    owner: &mut TestOwner<'_, '_, '_>,
    event: Event,
) -> ((State, bool), (Option<Bootstrap>, u32)) {
    let (before, token) = owner.authority_seen;
    assert_eq!((before, owner.waiting), (State::Serving, 1), "premise");
    assert!(token.is_some(), "premise: a serving token");
    owner.authority_event(event, 100);
    let (after, holds) = owner.authority_seen;
    ((after, holds == token), (owner.replies[0], owner.waiting))
}

/// A withdrawal under the unchanged token retires a serving owner's waiting reply. The owner's standing case holds the CHALLENGE behind a link that blocks and takes frames again before the next poll, where a reply the step kept would leave.
#[test]
fn a_withdrawal_under_the_unchanged_token_retires_the_waiting_reply() {
    a_retirement_discards_the_waiting_reply(
        |owner| {
            let (seen, slot) = step_from_serving(owner, Event::Withdraw(Cause::Planned));
            assert_eq!(seen, (State::Withdrawn, true), "premise: one token");
            assert_eq!(
                slot, RETIRED,
                "Withdrawn from Serving: the slot and the count"
            );
        },
        true,
    );
}

/// A close of the authority under the unchanged token retires a serving owner's waiting reply, over the same standing case.
#[test]
fn a_closed_authority_under_the_unchanged_token_retires_the_waiting_reply() {
    a_retirement_discards_the_waiting_reply(
        |owner| {
            let (seen, slot) = step_from_serving(owner, Event::Close);
            assert_eq!(seen, (State::Closed, true), "premise: one token");
            assert_eq!(slot, RETIRED, "Closed from Serving: the slot and the count");
        },
        true,
    );
}

/// The kept reply under the request driver's session policy. The driver's opening toward a recovering owner spends its HELLOs and fails, so the policy's record reads down until its next-open time, the backoff behind one failed opening. The owner's first serving poll falls inside that backoff and sends the CHALLENGE to the opening's last HELLO; the engine resumes that handshake, which the policy takes as its opening in flight, and the READY to its CONFIRM activates the session. Through the backoff's ceiling behind the next-open time both ends count that one activation and the owner takes no HELLO of a further opening.
#[test]
fn a_kept_challenge_that_reaches_a_client_in_its_backoff_yields_one_activation() {
    use crate::net::driver::{
        Driver, DriverConfig, DriverMemory, Limits, PeerMemory, Slot, Standing,
    };
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let shape = crate::net::memory::EndpointConfig {
        peers: 1,
        request_slots: 4,
        peer_requests: 4,
        receive_reserve: 8,
        batch: 8,
    };
    let packets = crate::net::packet::test_arena(8 + 24, 16_384);
    let mut budget = EngineBudget::new(1 << 24);
    let view = PacketPool::new(&packets, crate::storage::PoolKind::PacketReceive, 8).unwrap();
    let releases = Releases::new(shape.request_slots, &mut budget).unwrap();
    let (end, owner_end, net) = network(64, 8384, 62, [Faults::default(); 2]);
    let stand = (ServingAuthority::fixture(), true);
    let (mut owner, control) = started(&storage, &buffers, &receive, stand, owner_end);
    let open_us = hellos() * client_config(0).bootstrap_retry_us;
    let ceiling_us = 4 * open_us;
    let memory = DriverMemory {
        receive: &view,
        endpoint: shape.validate(packets.config()).unwrap(),
        peers: vec![PeerMemory {
            releases: &releases,
            sources: Box::default(),
        }],
        routes: crate::net::client_tests::routes(),
    };
    let config = DriverConfig {
        clients: &[client_config(0)],
        entries: 1,
        limits: Limits {
            metadata_cap: 64,
            body_cap: crate::net::geometry::FRAGMENT_LEN,
        },
        slots: &[Slot {
            shard: crate::storage::store_tests::shard(),
            endpoints: &[0],
        }],
        key_function: |_, _| 0,
        policy: crate::net::driver::SessionPolicy {
            backoff_ceiling_us: ceiling_us,
            silence_floor_us: 3_000,
        },
    };
    let nonce = |nonce: &mut [u8; 16]| {
        *nonce = [0xC0; 16];
        Ok(())
    };
    let keys = &crate::net::owner_tests::entries()[..1];
    let mut driver = Driver::new(config, memory, end, keys, 1, &mut budget, nonce).unwrap();
    let kinds = |owner: &TestOwner<'_, '_, '_>| {
        let (crc, mut kinds) = (owner.crc, Vec::new());
        net.borrow_mut().retain(TOWARD_CLIENT, |bytes| {
            kinds.push(parse(crc, bytes, false).map(|frame| frame.header().kind));
            true
        });
        kinds
    };
    let mut turn = 0;
    let turn_owner = |owner: &mut TestOwner<'_, '_, '_>, turn: &mut u64| {
        net.borrow_mut().advance(*turn);
        control.tick(64);
        owner.poll(*turn * TURN_US);
        *turn += 1;
    };
    // The opening fails once the owner took each of its HELLOs and answered none.
    while driver.record().failed == 0 {
        let _ = driver.turn(turn * TURN_US);
        turn_owner(&mut owner, &mut turn);
        assert_eq!(
            (owner.authority_seen.0, owner.report.sent),
            (State::Recovering, 0)
        );
        assert!(turn < 1_000, "the opening ends");
    }
    let Standing::Down { next_open_us } = driver.record().standing else {
        panic!(
            "a failed opening leaves the record down: {:?}",
            driver.record()
        );
    };
    assert_eq!(owner.sessions.view(PEER).issued, hellos(), "premise");
    let feed = storage.feed_contract();
    assert_eq!(owner.begin_replay(feed, 0), Ok(Readiness::Live));
    turn_owner(&mut owner, &mut turn);
    assert_eq!(
        (kinds(&owner), turn * TURN_US < next_open_us),
        (vec![Ok(Kind::Challenge)], true),
        "the first serving poll sends the kept CHALLENGE inside the client's backoff"
    );
    while turn * TURN_US < next_open_us + ceiling_us {
        let _ = driver.turn(turn * TURN_US);
        turn_owner(&mut owner, &mut turn);
    }
    let record = driver.record();
    assert_eq!(
        (record.generation, record.failed, record.up()),
        (1, 0, true)
    );
    assert_eq!(
        (
            owner.session_report().activations,
            driver.client().session_report().activations,
            owner.sessions.view(PEER).issued,
        ),
        (1, 1, hellos()),
        "one activation at each end and no HELLO of a further opening"
    );
}
