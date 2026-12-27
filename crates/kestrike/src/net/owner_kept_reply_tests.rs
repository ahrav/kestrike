//! The reply to a HELLO an owner took while its authority recovered, across the owner's observations of that authority.
//!
//! An owner takes an authenticated HELLO in every authority state and sends a bootstrap reply only while it serves, so the CHALLENGE to a HELLO it took while recovering waits in the peer's reply slot. The cases turn one owner and one client over one link, or two clients over two, on turn times each case passes in, and read the slot, the waiting count and the link at the owner's observation of each change of its authority:
//!
//! - The kept edge: the last observed pair is `Recovering` with a token and the new pair is `Serving` with that token equal in every field. A slot that holds the CHALLENGE of its peer's pending handshake stays, each peer's slot judged against that peer's handshake. On a link that takes every frame, under an open window and with a control credit free, it leaves at the first serving poll. The reply round visits a waiting reply only while a control credit is left, of which a turn has half the owner's batch less its ownership replies, so a spent control budget leaves it in its slot for a later poll. Under a closed window, or behind a send of which the link takes no frame, it waits in its slot; a send that the link ends with an error frees the slot unsent. A slot whose handshake ended or names other values, and a READY in a slot, are retired there with nothing sent.
//! - Every other change retires the slot and lowers the count: another token at the step to serving, a token that differs only in a field the tenure's projection drops, no token ahead of the fencing boundary, the step into `Recovering` under the token a machine held ahead of the boundary, `Serving` observed straight behind `PreBoundary` under that one token, and a step to `Closed` or `Withdrawn` under the unchanged token.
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
    client_config, collect, configured_client, key, payload, pool, sourced_client, start_on,
};
use crate::net::owner_view::tenure_of;
use crate::net::put_tests::{Controls, Scoped, dropped_unrun};
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};
use crate::storage::owner_fixture::{SimControl, SimDisk, TestPlatform, arena, reserve, storage};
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
    /// The next turn's number; the turn runs at `turn * TURN_US`.
    turn: u64,
}

/// An owner started under `config` over a volume attached under `authority` through the scoped arena `buffers`, which registers the device's control with its builder's [`Controls`], serving one peer through each link end of `ends`, and its device's control. With `loaded` the volume is formatted and loaded ahead of the owner's start and is not live, so the authority has crossed the fencing boundary and stands `Recovering` until the volume goes live; without it the owner starts ahead of the boundary and its own polls run the attach gate.
fn started<'s, 'm>(
    config: OwnerConfig,
    storage: &'s Storage<TestPlatform>,
    buffers: Scoped<'m>,
    receive: &'m PacketPool<'m>,
    (authority, loaded): (ServingAuthority, bool),
    ends: Vec<LinkEnd<'m>>,
) -> (TestOwner<'s, 'm, 'm>, SimControl) {
    let mut device = buffers.device_unformatted_under(storage, authority);
    if loaded {
        load(&mut device.volume, &device.control);
    }
    start_on(config, storage, device, receive, Mux::new(ends))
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

/// A scene whose owner is [`started`] under `authority` and `loaded`, and what `body` made of it. The builder holds the scene's [`Controls`] in its own frame, behind the buffer arena and outside `body`: as the builder ends, on return and on unwind, they drop the device's pending commands, running none, ahead of the arena's unmapping, so a control that `body` keeps past the builder has no command to run.
fn scene<R>(authority: ServingAuthority, loaded: bool, body: impl FnOnce(Scene<'_, '_>) -> R) -> R {
    let storage = storage(8);
    let buffers = arena(8);
    let controls = Controls::default();
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 61, [Faults::default(); 2]);
    let stand = (authority, loaded);
    let scoped = controls.scope(&buffers);
    let (owner, control) = started(OWNER, &storage, scoped, &receive, stand, vec![owner_end]);
    let client = client(0, &client_pool, &releases, client_end);
    body(Scene {
        owner,
        control,
        client,
        net,
        turn: 0,
    })
}

/// A scene whose owner recovers under the fixture's token, which its machine held ahead of the fencing boundary.
fn recovering(body: impl FnOnce(Scene<'_, '_>)) {
    scene(ServingAuthority::fixture(), true, body);
}

/// One turn of `owner` alone at turn `turn`: the advance of each of its links to the turn, the device's tick and the owner's poll.
fn owner_turn_on(
    nets: &[&RefCell<Net<'_>>],
    control: &SimControl,
    owner: &mut TestOwner<'_, '_, '_>,
    turn: u64,
) {
    for net in nets {
        net.borrow_mut().advance(turn);
    }
    control.tick(64);
    owner.poll(turn * TURN_US);
}

/// What `read` makes of each datagram that stands on `net` toward the client, the oldest first; each is a frame of the owner whose checksum is `crc`'s.
fn read_toward_client<R>(
    net: &RefCell<Net<'_>>,
    crc: crate::storage::Crc32c,
    read: impl Fn(&crate::net::frame::Frame<'_>) -> R,
) -> Vec<R> {
    let mut frames = Vec::new();
    net.borrow_mut().retain(TOWARD_CLIENT, |bytes| {
        let frame = parse(crc, bytes, false).expect("a frame of the owner");
        frames.push(read(&frame));
        true
    });
    frames
}

/// The kind of each datagram that stands on `net` toward the client, the oldest first.
fn toward_client_on(net: &RefCell<Net<'_>>, crc: crate::storage::Crc32c) -> Vec<Kind> {
    read_toward_client(net, crc, |frame| frame.header().kind)
}

impl Scene<'_, '_> {
    /// The time of the next turn.
    fn now(&self) -> u64 {
        self.turn * TURN_US
    }

    /// One turn of the owner alone: the link's advance, the device's tick and the owner's poll. The client takes no poll, so the link carries nothing new toward the owner.
    fn owner_turn(&mut self) {
        owner_turn_on(&[&*self.net], &self.control, &mut self.owner, self.turn);
        self.turn += 1;
    }

    /// One turn of both ends: the link's advance to the turn, the client's poll, then the owner's turn. A frame the link does not delay reaches the owner in the turn that sent it, a frame it delays by one turn reaches it in the next, and the owner's answer reaches the client's next poll.
    fn turn(&mut self) {
        self.net.borrow_mut().advance(self.turn);
        let _ = self.client.poll(self.now());
        self.owner_turn();
    }

    /// The owner's observation of its authority with no poll around it: a serving owner's poll sends a kept reply behind its observation and leaves the slot as a retirement does.
    fn observe(&mut self) {
        let now = self.now();
        self.owner.observe_authority(now);
    }

    /// The pair the owner last observed of its authority.
    fn seen(&self) -> (State, Option<Token>) {
        self.owner.authority_seen
    }

    /// The kind of each datagram that stands on the link toward the client, the oldest first.
    fn toward_client(&self) -> Vec<Kind> {
        toward_client_on(&self.net, self.owner.crc)
    }

    /// Brings the owner's volume live, which steps its authority to `Serving` under the token it holds. The owner observes the step at its next poll.
    fn serve(&mut self) {
        let feed = self.owner.storage().feed_contract();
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
                "turn {}: a recovering owner sends no bootstrap reply, and the client asked nothing else",
                self.turn
            );
            assert!(self.turn < 1_000, "the opening ends");
        }
        assert_eq!(self.client.state(), SessionState::Failed);
    }

    /// Publishes an object through the owner's local fill and requires the client's GET of it to end `Complete` with the object's bytes, which a client gets only under an active session the owner serves.
    fn serves(&mut self) {
        let object = payload(20_000, 61);
        let mut fill = reserve(self.owner.storage(), &key(1), 0, object.len()).expect("a fill");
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

    /// Requires that the link lost no datagram, took every frame of each send, ended no send with an error and damaged no datagram in either direction, by its counts and by its list of damaged copies, and that the owner dropped none it received.
    fn lost_nothing(&self) {
        assert!(
            self.net.borrow().damaged().is_empty(),
            "the link damaged a copy it delivered"
        );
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

/// A HOLDER the owner can encode and send to the peer of `reply`, whose nonces, epoch and sequence it carries. A header of zero nonces fails the frame encoder, and a reply the owner left queued would then count as a failed send and put no frame on the link.
fn holder_beside(reply: &Bootstrap) -> Header {
    Header {
        principal: PRINCIPALS[usize::from(reply.peer.0)],
        owner_nonce: reply.owner_nonce,
        client_nonce: reply.client_nonce,
        epoch: reply.epoch,
        sequence: reply.sequence,
        ..header(Kind::Holder, 0, [0; 32])
    }
}

/// A client opens toward a recovering owner, which takes the opening's HELLO and each resend of it and sends nothing, so the resends are spent and the opening fails while one CHALLENGE, the answer to the last HELLO, waits at the owner. The owner's first serving poll under the token it recovered under sends that CHALLENGE and no other frame, a HOLDER queued for the peer among those it retires, and the client is active behind its CONFIRM and the owner's READY under that handshake's epoch, with no further HELLO and no datagram lost, and is served under the session.
#[test]
fn the_reply_to_a_hello_taken_while_recovering_leaves_at_the_first_serving_poll() {
    recovering(|mut scene| {
        // The first opening is replaced unsent, so each bootstrap sequence of the opening under test runs one ahead of the epoch the owner issues for it, and the echo is told from the epoch.
        scene.client.session(0);
        scene.client.session(0);
        scene.recover_until_the_opening_fails();
        let last = hellos();
        let waiting = scene.owner.replies[0].expect("a reply waits");
        assert_eq!(scene.owner.waiting, 1, "one slot waits");
        assert_eq!(
            (waiting.kind, waiting.epoch, waiting.sequence),
            (Kind::Challenge, last, last + 1),
            "the slot holds the CHALLENGE to the opening's last HELLO, whose sequence it echoes"
        );
        // A HOLDER the owner can send stands queued for the peer at the step, which retires the peer's other work beside the kept CHALLENGE.
        scene
            .owner
            .queue_ownership(0, (holder_beside(&waiting), None));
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
        // As in the first arm, the opening under test replaces one that was never sent, so the echo runs one ahead of the epoch.
        scene.client.session(0);
        scene.client.session(0);
        scene.recover_until_the_opening_fails();
        let waiting = scene.owner.replies[0].expect("a reply waits");
        assert_eq!(scene.owner.waiting, 1, "one slot waits");
        assert_eq!(
            (waiting.kind, waiting.epoch, waiting.sequence),
            (Kind::Challenge, taken, taken + 1),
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
    /// The CHALLENGE as it waited ahead of the step.
    waited: Bootstrap,
    /// The peer's reply slot and the count of waiting replies behind that observation, ahead of any send.
    slot: (Option<Bootstrap>, u32),
    /// Behind that observation, ahead of any send: whether an ownership reply stands queued for the peer, the first word of the queue's bits and the queue's count.
    ownership: (bool, u64, u32),
    /// The frames the owner sent from the step on through eight further turns, the datagrams on the link toward the client, and the activations of the owner's session table, which no CONFIRM can raise since the client takes no poll behind its HELLO.
    sent: (u64, Vec<Kind>, u64),
    /// Whether the peer's handshake still stands pending at the owner.
    pending: bool,
}

/// Opens the client's session toward the owner of a [`scene`] of `authority` and `loaded`, has the owner take the HELLO and requires its CHALLENGE to wait unsent, then runs `step`, reads the observed pair, the slot and the counts as the step left them, runs eight turns of the owner alone, and returns what they left.
/// A step through the owner's own calls, a poll or an authority event, is observed by the owner; a step that changes the volume beneath the owner ends in [`Scene::observe`]. The helper observes nothing by itself, so a step whose owner call made no observation reads the pair and the slot unchanged.
/// A step that leaves the client unpolled, so the owner receives nothing new: a frame toward the client behind the step answers the handshake of that HELLO, and no CONFIRM reaches the owner.
fn behind_a_waiting_challenge(
    authority: ServingAuthority,
    loaded: bool,
    step: impl FnOnce(&mut Scene<'_, '_>),
) -> Left {
    scene(authority, loaded, |mut scene| {
        // The opening replaces one that was never sent, so the CHALLENGE's echo runs one ahead of its epoch.
        scene.client.session(0);
        scene.client.session(0);
        let _ = scene.client.poll(0);
        // The owner's receive step alone takes the HELLO, so no storage tick stands between the HELLO and the reading of the slot, where a poll ahead of the fencing boundary could cross it.
        scene.owner.receive_batch(0);
        let waited = scene.owner.replies[0].expect("premise: a reply waits");
        assert_eq!(
            (waited.kind, scene.owner.waiting, scene.toward_client()),
            (Kind::Challenge, 1, Vec::new()),
            "premise: the CHALLENGE waits and the link carries nothing toward the client"
        );
        let (before, sent) = (scene.seen(), scene.owner.report.sent);
        step(&mut scene);
        let after = scene.seen();
        let slot = (scene.owner.replies[0], scene.owner.waiting);
        let ownership = (
            scene.owner.ownership[0].is_some(),
            scene.owner.ownership_queued[0],
            scene.owner.ownership_waiting,
        );
        for _ in 0..8 {
            scene.owner_turn();
        }
        Left {
            seen: [before, after],
            waited,
            slot,
            ownership,
            sent: (
                scene.owner.report.sent - sent,
                scene.toward_client(),
                scene.owner.session_report().activations,
            ),
            pending: scene.owner.sessions.view(PEER).pending.is_some(),
        }
    })
}

/// The slot and the count of an owner that retired its waiting reply.
const RETIRED: (Option<Bootstrap>, u32) = (None, 0);

/// What an owner that retired its waiting reply sent behind the step: no frame and no datagram toward the client, and no activation, which the fixture could not raise.
fn nothing() -> (u64, Vec<Kind>, u64) {
    (0, Vec::new(), 0)
}

/// Whether `left` crossed the kept edge: `Recovering` to `Serving` under one token, equal in every field.
fn kept_edge(left: &Left) -> bool {
    let [(before, held), (after, holds)] = left.seen;
    (before, after) == (State::Recovering, State::Serving) && held.is_some() && held == holds
}

/// At the kept edge the CHALLENGE of its peer's pending handshake stays in its slot as it waited, with the sequence it echoes, and the waiting count stays at one, read behind the observation alone and ahead of any send. A HOLDER queued for the peer is retired there, and the eight turns behind the step send that CHALLENGE and nothing else. This is the row of the cases below with nothing planted in the slot.
#[test]
fn the_challenge_of_the_pending_handshake_stays_in_its_slot_at_the_kept_edge() {
    let left = behind_a_waiting_challenge(ServingAuthority::fixture(), true, |scene| {
        let waiting = scene.owner.replies[0].expect("a reply waits");
        scene
            .owner
            .queue_ownership(0, (holder_beside(&waiting), None));
        scene.serve();
        scene.observe();
    });
    assert!(kept_edge(&left), "premise: {left:?}");
    assert_ne!(
        left.waited.epoch, left.waited.sequence,
        "premise: the echo is told from the epoch"
    );
    assert_eq!(
        left.slot,
        (Some(left.waited), 1),
        "the kept edge: the slot and the count"
    );
    assert_eq!(
        left.ownership,
        (false, 0, 0),
        "the kept edge: the peer's HOLDER is retired"
    );
    assert_eq!(
        left.sent,
        (1, vec![Kind::Challenge], 0),
        "the kept CHALLENGE leaves alone"
    );
    assert!(left.pending, "the handshake stands for its CONFIRM");
}

/// At the kept edge a slot stays only while it holds the CHALLENGE of its peer's pending handshake. A CHALLENGE whose handshake ended, or whose epoch, owner nonce, client nonce or caps are not the pending handshake's, is retired with nothing sent: a later epoch than the pending one, the earlier epoch of a CHALLENGE whose handshake a later HELLO replaced, and a difference in either cap alone, below the pending handshake's cap or above it.
#[test]
fn a_challenge_whose_handshake_ended_or_was_replaced_is_retired_at_the_kept_edge() {
    type Plant = fn(&mut Scene<'_, '_>);
    fn slot<'o>(scene: &'o mut Scene<'_, '_>) -> &'o mut Bootstrap {
        scene.owner.replies[0].as_mut().expect("a reply waits")
    }
    let plants: [(&str, Plant); 9] = [
        ("the handshake ended", |scene| scene.owner.end_sessions()),
        ("another epoch", |scene| slot(scene).epoch += 1),
        ("an earlier handshake's epoch", |scene| {
            let first = *slot(scene);
            // The client's next opening replaces the pending handshake at the owner, whose receive step takes its HELLO; the CHALLENGE of the replaced handshake then stands in the slot again.
            scene.client.session(0);
            let _ = scene.client.poll(0);
            scene.owner.receive_batch(0);
            let pending = scene.owner.sessions.view(PEER).pending;
            assert_eq!(
                (slot(scene).epoch, pending.map(|(epoch, _)| epoch)),
                (first.epoch + 1, Some(first.epoch + 1)),
                "premise: the owner issued a later epoch for the pending handshake"
            );
            *slot(scene) = first;
        }),
        ("another owner nonce", |scene| {
            slot(scene).owner_nonce[0] ^= 1
        }),
        ("another client nonce", |scene| {
            slot(scene).client_nonce[0] ^= 1
        }),
        ("other caps", |scene| slot(scene).caps.window -= 1),
        ("another slot cap", |scene| slot(scene).caps.slots -= 1),
        ("a larger window cap", |scene| slot(scene).caps.window += 1),
        ("a larger slot cap", |scene| slot(scene).caps.slots += 1),
    ];
    for (case, plant) in plants {
        let left = behind_a_waiting_challenge(ServingAuthority::fixture(), true, |scene| {
            plant(scene);
            scene.serve();
            scene.observe();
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
        scene.observe();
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
        scene.observe();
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
        scene.observe();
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
        scene.observe();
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

/// A withdrawal under the unchanged token retires a serving owner's waiting reply. The owner's standing case holds the CHALLENGE behind a blocked link and reads the waiting count and the link once more behind one further poll. A withdrawn or closed authority admits no reply, so that poll would send no kept reply either: the slot and the count read at the observation are what show the retirement.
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
        Driver, DriverConfig, DriverMemory, Limits, PeerMemory, PeerRoom, Slot, Standing,
        TableMemory,
    };
    let storage = storage(8);
    let buffers = arena(8);
    let controls = Controls::default();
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
    let scoped = controls.scope(&buffers);
    let (mut owner, control) = started(OWNER, &storage, scoped, &receive, stand, vec![owner_end]);
    let open_us = hellos() * client_config(0).bootstrap_retry_us;
    let ceiling_us = 4 * open_us;
    let endpoint = shape.validate(packets.config()).unwrap();
    let held = crate::net::FetchCore::holders(&client_config(0).fetch, shape.request_slots);
    let memory = DriverMemory {
        receive: &view,
        peers: vec![PeerMemory {
            releases: &releases,
            sources: Box::default(),
            room: PeerRoom::reserve(&endpoint).expect("the allocator gives the client its room"),
            held: held.expect("the allocator gives the holders their room"),
        }],
        endpoint,
        routes: crate::net::client_tests::routes(),
        table: TableMemory::reserve(1).expect("the allocator gives the table its room"),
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
    let mut turn = 0;
    let turn_owner = |owner: &mut TestOwner<'_, '_, '_>, turn: &mut u64| {
        owner_turn_on(&[&*net], &control, owner, *turn);
        *turn += 1;
    };
    // The opening fails once the owner took each of its HELLOs and answered none. The link advances to the turn ahead of the driver's turn, as in a scene's turn of both ends.
    while driver.record().failed == 0 {
        net.borrow_mut().advance(turn);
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
        (
            toward_client_on(&net, owner.crc),
            turn * TURN_US < next_open_us
        ),
        (vec![Kind::Challenge], true),
        "the first serving poll sends the kept CHALLENGE inside the client's backoff"
    );
    // The driver's next turn takes the kept CHALLENGE. Ahead of the owner's answer to its CONFIRM, and ahead of the record's next-open time, the policy holds the resumed handshake as its opening in flight.
    let resumed_us = turn * TURN_US;
    net.borrow_mut().advance(turn);
    let _ = driver.turn(resumed_us);
    assert_eq!(
        (driver.record().standing, resumed_us < next_open_us),
        (
            Standing::Opening {
                began_us: resumed_us
            },
            true
        ),
        "the resumed handshake is the policy's opening in flight"
    );
    turn_owner(&mut owner, &mut turn);
    while turn * TURN_US < next_open_us + ceiling_us {
        net.borrow_mut().advance(turn);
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

/// A frame the link delays by one turn reaches the owner in the turn behind the one that sent it. A turn of both ends advances the link to the turn ahead of the client's poll, so the frame bears the turn that sent it; a poll ahead of the advance would send it at the turn before and the owner would take it in the sending turn.
#[test]
fn a_turn_of_both_ends_sends_the_client_s_frame_at_its_own_turn() {
    /// The link end of the owner.
    const TOWARD_OWNER: usize = 1;
    recovering(|mut scene| {
        let delayed = Rule::new(Selector::Kind(Kind::Hello), Effect::Delay(1));
        let chain = Chain::new(vec![delayed.window(0, 1)], &[], &MANIFEST)
            .expect("a chain within the manifest");
        scene.net.borrow_mut().set_rules(chain);
        // Two turns ahead of the opening move the link's clock past zero.
        scene.turn();
        scene.turn();
        scene.client.session(scene.now());
        scene.turn();
        assert_eq!(
            (
                scene.owner.waiting,
                scene.net.borrow().pending(TOWARD_OWNER)
            ),
            (0, 1),
            "the sending turn: the HELLO stands on the link"
        );
        scene.owner_turn();
        assert_eq!(
            (
                scene.owner.waiting,
                scene.net.borrow().pending(TOWARD_OWNER)
            ),
            (1, 0),
            "the turn behind it: the owner took the HELLO"
        );
    });
}

/// What a row of the case of two peers plants in one peer's reply slot ahead of the step.
#[derive(Debug, Clone, Copy)]
enum Planted {
    /// Nothing: each slot holds the CHALLENGE of its own peer's pending handshake.
    Nothing,
    /// In this peer's slot, an epoch that is pending at neither peer.
    Epoch(usize),
    /// In this peer's slot, whose destination stays, the epoch, nonces and caps of the other peer's pending handshake.
    Other(usize),
}

/// Two peers of one recovering owner, each with a CHALLENGE waiting for its own pending handshake: the kept edge judges each peer's slot against that peer's handshake. The two handshakes share the owner's nonce and nothing else: the clients' boot nonces differ, the second negotiates caps below the owner's whose two values differ, the owner took an earlier HELLO of the second, and each client replaced an opening it never sent, so the pending epochs are 1 and 2 and the echoes 2 and 3. With both slots as they waited, both stay with a count of two. A slot that names an epoch pending at neither peer, or the other peer's pending epoch, nonces and caps, is retired alone. Each kept CHALLENGE then stands alone on its own peer's link, with that peer's principal, client nonce, negotiated caps, epoch and echo. Under a batch of two a turn has one control credit, so the first serving poll sends one kept CHALLENGE and the next sends the other.
#[test]
fn each_peer_s_slot_is_judged_against_its_own_pending_handshake() {
    use Planted::{Epoch, Nothing, Other};
    // A row: what it plants, the owner's batch, and the frames that stand on both links behind the first serving poll.
    let rows = [
        (Nothing, 8, 2),
        (Epoch(0), 8, 1),
        (Epoch(1), 8, 1),
        (Other(0), 8, 1),
        (Other(1), 8, 1),
        (Nothing, 2, 1),
    ];
    for (planted, batch, first_poll) in rows {
        let storage = storage(8);
        let buffers = arena(8);
        let controls = Controls::default();
        let receive = pool();
        let pools = [pool(), pool()];
        let releases = [(); 2].map(|()| Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap());
        let (first_end, first_owner_end, first_net) = network(64, 8384, 63, [Faults::default(); 2]);
        let (second_end, second_owner_end, second_net) =
            network(64, 8384, 64, [Faults::default(); 2]);
        let stand = (ServingAuthority::fixture(), true);
        let ends = vec![first_owner_end, second_owner_end];
        let scoped = controls.scope(&buffers);
        let config = OwnerConfig { batch, ..OWNER };
        let (mut owner, control) = started(config, &storage, scoped, &receive, stand, ends);
        let nonces = [[0xC0; 16], [0xC1; 16]];
        let boot = |boot: [u8; 16]| {
            move |nonce: &mut [u8; 16]| {
                *nonce = boot;
                Ok(())
            }
        };
        let mut first = sourced_client(
            0,
            &pools[0],
            &releases[0],
            first_end,
            Box::default(),
            boot(nonces[0]),
        );
        let narrow = Caps {
            slots: 2,
            window: 3,
        };
        let mut second = configured_client(
            1,
            crate::net::client::ClientConfig {
                caps: narrow,
                ..client_config(1)
            },
            &pools[1],
            &releases[1],
            second_end,
            Box::default(),
            boot(nonces[1]),
            crate::net::client_tests::routes(),
        );
        // The owner's receive step takes an earlier HELLO of the second peer. Each client then replaces an opening it never sent, and the receive step takes the HELLO of the one it sends. Neither client polls again, so no later HELLO replaces a waiting reply.
        second.session(0);
        let _ = second.poll(0);
        owner.receive_batch(0);
        for client in [&mut first, &mut second] {
            client.session(0);
            client.session(0);
            let _ = client.poll(0);
        }
        owner.receive_batch(0);
        // From the inputs: the HELLOs the owner took of each peer, which number the pending epoch; the openings each client drew, which number its last HELLO's sequence; and each client's caps met with the owner's.
        let (epochs, echoes) = ([1, 2], [2, 3]);
        let caps = [client_config(0).caps, narrow].map(|caps| OWNER.caps.meet(caps));
        let waited = [0, 1].map(|peer: usize| owner.replies[peer].expect("a reply waits"));
        for (peer, reply) in waited.iter().enumerate() {
            let named = (
                reply.epoch,
                reply.owner_nonce,
                reply.client_nonce,
                reply.caps,
            );
            assert_eq!(
                (reply.kind, named.0, reply.sequence, named.2, named.3),
                (
                    Kind::Challenge,
                    epochs[peer],
                    echoes[peer],
                    nonces[peer],
                    caps[peer]
                ),
                "premise, peer {peer}: the CHALLENGE of the handshake the case arranged waits"
            );
            assert_eq!(
                (owner.sessions.pending(PeerId(peer as u16)), owner.waiting),
                (Some(named), 2),
                "premise, peer {peer}: it names that peer's pending handshake"
            );
        }
        match planted {
            Nothing => {}
            Epoch(peer) => owner.replies[peer].as_mut().expect("a reply waits").epoch += 2,
            Other(peer) => {
                let other = waited[1 - peer];
                let slot = owner.replies[peer].as_mut().expect("a reply waits");
                (slot.epoch, slot.owner_nonce) = (other.epoch, other.owner_nonce);
                (slot.client_nonce, slot.caps) = (other.client_nonce, other.caps);
            }
        }
        let held = owner.authority_seen;
        let feed = storage.feed_contract();
        assert_eq!(owner.begin_replay(feed, 0), Ok(Readiness::Live));
        owner.observe_authority(0);
        assert_eq!(
            (held.0, owner.authority_seen),
            (State::Recovering, (State::Serving, held.1)),
            "premise, {planted:?}: the kept edge"
        );
        let kept = [0, 1].map(|peer| match planted {
            Epoch(retired) | Other(retired) if retired == peer => None,
            _ => Some(waited[peer]),
        });
        let count = kept.iter().flatten().count();
        assert_eq!(
            (owner.replies[0], owner.replies[1], owner.waiting),
            (kept[0], kept[1], count as u32),
            "{planted:?}, batch {batch}: each peer's slot and the count, behind the observation alone"
        );
        // What stands on each link: of each frame its kind, principal, client nonce, the caps its body names, its epoch and the sequence it echoes.
        let nets = [&*first_net, &*second_net];
        let on_links = |owner: &TestOwner<'_, '_, '_>| {
            nets.map(|net| {
                read_toward_client(net, owner.crc, |frame| {
                    let header = frame.header();
                    let named = Caps::from_body(frame.bootstrap_body());
                    let nonce = header.client_nonce;
                    let numbers = (header.epoch, header.sequence);
                    (header.kind, header.principal, nonce, named, numbers)
                })
            })
        };
        // The frame each kept peer's link must hold, from the inputs alone: that link's client and the opening the case arranged.
        let sent = [0, 1].map(|peer| {
            let numbers = (epochs[peer], echoes[peer]);
            let challenge = (
                Kind::Challenge,
                PRINCIPALS[peer],
                nonces[peer],
                caps[peer],
                numbers,
            );
            kept[peer].map_or(Vec::new(), |_| vec![challenge])
        });
        owner_turn_on(&nets, &control, &mut owner, 0);
        let frames: usize = on_links(&owner).iter().map(Vec::len).sum();
        assert_eq!(
            (frames, owner.waiting as usize),
            (first_poll, count - first_poll),
            "{planted:?}, batch {batch}: the first serving poll sends as many kept CHALLENGEs as it has control credits"
        );
        owner_turn_on(&nets, &control, &mut owner, 1);
        assert_eq!(
            (on_links(&owner), owner.waiting),
            (sent.clone(), 0),
            "{planted:?}, batch {batch}: behind the second serving poll each kept CHALLENGE stands on its own peer's link"
        );
        for turn in 2..8 {
            owner_turn_on(&nets, &control, &mut owner, turn);
        }
        assert_eq!(
            on_links(&owner),
            sent,
            "{planted:?}, batch {batch}: and no other frame through eight polls"
        );
    }
}

/// A serving poll whose reply round the closed window denies leaves the kept CHALLENGE in its slot. The window closes ahead of the owner's first observation of `Serving`, so the step keeps the reply while its send is denied: the slot holds the reply as it waited and the count stays at one behind the observation and behind each of eight serving polls, which send nothing. No case opens the window again: the scene's device judges no reservation, so no Report renews it.
#[test]
fn a_closed_window_leaves_the_kept_challenge_waiting_in_its_slot() {
    use crate::failover::serving::{Denial, Operation};
    recovering(|mut scene| {
        scene.client.session(0);
        scene.client.session(0);
        scene.recover_until_the_opening_fails();
        let waiting = scene.owner.replies[0].expect("a reply waits");
        let held = scene.seen();
        scene.serve();
        let _ = scene.owner.volume.authority_event(Event::Expire { now: 0 });
        scene.observe();
        assert_eq!(
            (held.0, scene.seen()),
            (State::Recovering, (State::Serving, held.1)),
            "premise: the kept edge"
        );
        let token = scene.seen().1.expect("a token");
        let reply = Operation::Reply {
            lineage: token.lineage,
        };
        assert_eq!(
            scene.owner.volume.admit_authority(reply, Some(token)),
            Err(Denial::WindowExpired),
            "premise: the window is closed at the step"
        );
        assert_eq!(
            (scene.owner.replies[0], scene.owner.waiting),
            (Some(waiting), 1),
            "the observation under a closed window: the slot and the count"
        );
        for _ in 0..8 {
            scene.owner_turn();
            assert_eq!(
                (
                    scene.seen().0,
                    scene.owner.replies[0],
                    scene.owner.waiting,
                    scene.owner.report.sent,
                    scene.toward_client()
                ),
                (State::Serving, Some(waiting), 1, 0, Vec::new()),
                "a denied serving poll: the reply waits and nothing is sent"
            );
        }
    });
}

/// Behind a link that takes no frame of a send the kept CHALLENGE waits in its slot through each serving poll, and it leaves at the first poll whose send the link takes. Each of the eight polls offers the frame once: the link's count of sends of which it took no frame rises by one at each, where the slot and the empty link alone would pass an owner that left a poll out. The link's fault is the one that takes no frame; a send the link ends with an error is a failed send, which frees the slot of any waiting reply unsent, and the case below runs it. The client, whose opening failed while the owner recovered, is then active under that handshake with no further HELLO.
#[test]
fn a_link_that_takes_no_frame_leaves_the_kept_challenge_waiting_until_it_takes_one() {
    recovering(|mut scene| {
        scene.client.session(0);
        scene.client.session(0);
        scene.recover_until_the_opening_fails();
        let last = hellos();
        let waiting = scene.owner.replies[0].expect("a reply waits");
        let takes_none = Faults {
            would_block: 100,
            ..Faults::default()
        };
        scene.net.borrow_mut().set_faults(TOWARD_CLIENT, takes_none);
        scene.serve();
        for _ in 0..8 {
            let offered = scene.net.borrow().report(TOWARD_CLIENT).blocked;
            scene.owner_turn();
            assert_eq!(
                (
                    scene.seen().0,
                    scene.owner.replies[0],
                    scene.owner.waiting,
                    scene.toward_client(),
                    scene.net.borrow().report(TOWARD_CLIENT).blocked - offered
                ),
                (State::Serving, Some(waiting), 1, Vec::new(), 1),
                "a send of which the link takes no frame: the reply waits in its slot"
            );
        }
        scene
            .net
            .borrow_mut()
            .set_faults(TOWARD_CLIENT, Faults::default());
        scene.owner_turn();
        assert_eq!(
            (scene.toward_client(), scene.owner.waiting),
            (vec![Kind::Challenge], 0),
            "the reply leaves at the first poll whose send the link takes"
        );
        for _ in 0..64 {
            scene.turn();
        }
        assert_eq!(scene.client.state(), SessionState::Active);
        scene.one_session_of(last);
    });
}

/// A send that the link ends with an error is a failed send, which frees the kept CHALLENGE's slot unsent, as for any waiting reply. The step keeps the reply; the first serving poll offers it, the link ends that send with an error, and the owner counts one failed send and none sent, with the slot free and the waiting count lowered by one. The next poll, on a link that takes every frame again, sends nothing for the peer.
#[test]
fn a_send_the_link_ends_with_an_error_frees_the_kept_challenge_s_slot_unsent() {
    recovering(|mut scene| {
        scene.client.session(0);
        scene.client.session(0);
        scene.recover_until_the_opening_fails();
        let waiting = scene.owner.replies[0].expect("a reply waits");
        // The slot, the waiting count, the owner's sent and failed sends, and the link toward the client.
        let read = |scene: &Scene<'_, '_>| {
            let sends = (scene.owner.report.sent, scene.owner.report.failed);
            let slot = (scene.owner.replies[0], scene.owner.waiting);
            (slot, sends, scene.toward_client())
        };
        let (errs, takes) = (
            Faults {
                error: 100,
                ..Faults::default()
            },
            Faults::default(),
        );
        scene.net.borrow_mut().set_faults(TOWARD_CLIENT, errs);
        scene.serve();
        scene.observe();
        let kept = ((Some(waiting), 1), (0, 0), Vec::new());
        assert_eq!(read(&scene), kept, "premise: the step keeps the reply");
        scene.owner_turn();
        let freed = ((None, 0), (0, 1), Vec::new());
        assert_eq!(read(&scene), freed, "a failed send: the slot and the count");
        scene.net.borrow_mut().set_faults(TOWARD_CLIENT, takes);
        scene.owner_turn();
        assert_eq!(read(&scene), freed, "the next poll sends nothing");
    });
}

/// Leaves the scene's device with a command accepted, unexecuted and free to run, and returns the device's control with the count of events the device has logged by then.
fn pending_at_the_scenes_end(scene: &mut Scene<'_, '_>) -> (SimControl, u64) {
    // An owner ahead of the fencing boundary submits its volume's first commands at its first poll, and no tick follows.
    scene.owner.poll(0);
    let ready = scene
        .control
        .ready(crate::storage::device::sim::Stage::Execute);
    assert!(
        !ready.is_empty() && scene.control.pending() > 0,
        "premise: the scene ends with a command pending at its device and free to run"
    );
    (scene.control.clone(), scene.control.logged())
}

/// A device control kept past its scene's builder holds no pending command, on the builder's return and on its unwind. A pending command names memory of the scene's buffer arena, which the builder unmaps as it ends, so the builder's controls drop the device's pending commands first, running none: the kept control reads no pending and no outstanding command, a device that is gone, and no event logged since the body kept it.
#[test]
fn a_control_kept_past_its_scene_holds_no_pending_command() {
    let authority = ServingAuthority::fixture;
    let kept = scene(authority(), false, |mut scene| {
        pending_at_the_scenes_end(&mut scene)
    });
    dropped_unrun(&kept);
    let mut kept = None;
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scene(authority(), false, |mut scene| {
            kept = Some(pending_at_the_scenes_end(&mut scene));
            panic!("a body that unwinds with a command pending at its device");
        })
    }));
    assert!(unwound.is_err(), "the body unwound through its builder");
    dropped_unrun(&kept.expect("the body kept its control"));
}
