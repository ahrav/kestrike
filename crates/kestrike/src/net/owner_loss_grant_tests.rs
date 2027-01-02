//! The tests compare owner replies with the device available and with device loss latched.
//!
//! The cases at the end of the file turn the composed endpoint of `net::composed_tests`, an owner that transmits through the burst logic on a mock port, and hold the one exception to the rule that a frame the transport was offered keeps its send sequence: an offer the transport refused as recovery due, which it did not post. The last case holds, over the scene of the PUT cases, what that exception's give-back leaves open: the returned sequence goes to the session's next frame, which need not be the refused frame's retry.

use std::cell::Cell;
use std::rc::Rc;

use super::reply_round_tests::calls_of_a_batch;
use super::tests::{install_view, query_body, session_header, token};
use super::*;
use crate::native::Link;
use crate::net::composed_tests::{Composed, PAIR, PEER, SECOND, composed_among};
use crate::net::composed_uncertain_reply_tests::{
    Offers, arm, open, recovered, second_hello, sent_to, set_aside, watch_offers,
};
use crate::net::owner_tests::{Answered, Call, PRINCIPALS, Whole, entries, key};
use crate::net::owner_view::tenure_of;
use crate::net::put_tests::{Scene, request, scene};
use crate::storage::gate_fixture::Latching;
use crate::storage::owner_fixture::storage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Site {
    Confirm,
    Ready,
    Challenge,
    Holder,
    Bound,
    Round,
}

const SITES: [Site; 6] = [
    Site::Confirm,
    Site::Ready,
    Site::Challenge,
    Site::Holder,
    Site::Bound,
    Site::Round,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Latch {
    Unlatched,
    BeforeTheCall,
    AtReading(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Outcome {
    granted: usize,
    readings: usize,
    admission_lost: bool,
}

struct Twenty;

impl crate::storage::ServingClock for Twenty {
    fn now_us(&self) -> Option<u64> {
        Some(20)
    }
}

fn latched(scene: &mut Scene<'_, '_>, latch: Latch) -> Rc<Cell<usize>> {
    let readings = Rc::new(Cell::new(0));
    let at = match latch {
        Latch::AtReading(at) => at,
        Latch::Unlatched | Latch::BeforeTheCall => usize::MAX,
    };
    scene.owner.set_serving_clock(Box::new(Latching {
        inner: Box::new(Twenty),
        control: scene.control.clone(),
        armed: Rc::new(Cell::new(Some((0, at)))),
        readings: Rc::clone(&readings),
    }));
    if latch == Latch::BeforeTheCall {
        scene.control.set_gone();
    }
    readings
}

fn outcome(scene: &Scene<'_, '_>, granted: usize, readings: &Rc<Cell<usize>>) -> Outcome {
    Outcome {
        granted,
        readings: readings.get(),
        admission_lost: scene.owner.admission == Admission::Lost,
    }
}

fn kinds_toward(scene: &mut Scene<'_, '_>, peer: usize) -> Vec<Kind> {
    scene.sent(peer).iter().map(|header| header.kind).collect()
}

fn confirm_waits_toward_owner(scene: &Scene<'_, '_>) -> bool {
    let crc = scene.owner.crc;
    let mut found = false;
    scene.nets[0].borrow_mut().retain(1, |bytes| {
        found |= parse(crc, bytes, false).is_ok_and(|frame| frame.header().kind == Kind::Confirm);
        true
    });
    found
}

fn confirm(scene: &mut Scene<'_, '_>, latch: Latch) -> Result<Outcome, String> {
    let peer = PeerId(0);
    let before = scene.owner.sessions.active(peer).map(|active| active.epoch);
    let start = scene.turn;
    (scene.spare.as_mut())
        .ok_or("premise: the scene holds a replacement client")?
        .session(start * 100);
    for turn in start..start + 64 {
        let now = turn * 100;
        scene.nets[0].borrow_mut().advance(turn);
        let _ = (scene.spare.as_mut()).map(|spare| spare.poll(now));
        if confirm_waits_toward_owner(scene) {
            let readings = latched(scene, latch);
            let declined = |scene: &Scene<'_, '_>| {
                scene.owner.report.dropped_by[DropReason::Declined as usize]
            };
            let (dropped, refused) = (scene.owner.report.dropped, declined(scene));
            scene.owner.receive_batch(now);
            let after = scene.owner.sessions.active(peer).map(|active| active.epoch);
            let ready = scene.owner.replies[0].is_some_and(|reply| reply.kind == Kind::Ready);
            let drops = (
                scene.owner.report.dropped - dropped,
                declined(scene) - refused,
            );
            return match (after != before, ready, drops) {
                (true, true, (0, 0)) => Ok(outcome(scene, 1, &readings)),
                (false, false, (1, 1)) => Ok(outcome(scene, 0, &readings)),
                found => Err(format!(
                    "a CONFIRM activates its session and queues its READY together with no drop, or does \
                     neither and counts one drop, as declined: (activated, queued, (dropped, declined)) = \
                     {found:?}"
                )),
            };
        }
        scene.owner.receive_batch(now);
        let _ = scene.owner.send_replies(0);
    }
    Err("premise: the replacement sends a CONFIRM within 64 turns".into())
}

fn bootstrap_of(scene: &Scene<'_, '_>, peer: PeerId, kind: Kind) -> Result<Bootstrap, String> {
    let active =
        (scene.owner.sessions.active(peer)).ok_or("premise: the peer's session is active")?;
    let (owner_nonce, client_nonce) = (scene.owner.sessions.nonces(peer))
        .ok_or("premise: the peer's session holds its nonces")?;
    Ok(Bootstrap {
        tenure: (kind == Kind::Ready).then(|| tenure_of(token(scene))),
        peer,
        kind,
        owner_nonce,
        client_nonce,
        epoch: active.epoch,
        caps: active.caps,
        sequence: 1,
    })
}

fn ready(scene: &mut Scene<'_, '_>, second: Kind, latch: Latch) -> Result<Outcome, String> {
    let kinds = [Kind::Ready, second];
    for (peer, kind) in [PeerId(0), PeerId(1)].into_iter().zip(kinds) {
        let reply = bootstrap_of(scene, peer, kind)?;
        if !scene.owner.reply(reply) {
            return Err(format!(
                "premise: the owner queues the {kind:?} of {peer:?}"
            ));
        }
    }
    let _ = (kinds_toward(scene, 0), kinds_toward(scene, 1));
    scene.owner.reply_cursor = 0;
    let readings = latched(scene, latch);
    let left = scene.owner.send_replies(0);
    let sent = [kinds_toward(scene, 0), kinds_toward(scene, 1)];
    let expected = match latch {
        Latch::Unlatched => [vec![kinds[0]], vec![kinds[1]]],
        Latch::BeforeTheCall => [Vec::new(), Vec::new()],
        // The admission of each visited reply takes one serving-clock reading, so the reply of visit `v` is sent when `v + 1 < at`.
        Latch::AtReading(at) => {
            [0, 1].map(|visit| Vec::from_iter((visit + 1 < at).then_some(kinds[visit])))
        }
    };
    if sent != expected
        || !matches!(left, ReplyRound::Left(..))
        || scene.owner.waiting_replies() != 0
    {
        return Err(format!(
            "peer 0's reply is visited first and peer 1's second; each is sent to its own peer or dropped, its \
             slot released, and the batch goes on: sent {sent:?} toward peers 0 and 1, expected {expected:?}, \
             returned {left:?}"
        ));
    }
    let granted = sent.iter().filter(|toward| !toward.is_empty()).count();
    Ok(outcome(scene, granted, &readings))
}

fn ownership(scene: &mut Scene<'_, '_>, kind: Kind, latch: Latch) -> Result<Outcome, String> {
    install_view(scene);
    let body = query_body(kind, token(scene).shard, None);
    let header = session_header(scene, 0, kind, body.len());
    scene.inject_edited(0, &header, &body, |_| {});
    scene.nets[0].borrow_mut().advance(scene.turn);
    scene.owner.receive_batch(scene.turn * 100);
    let bound = match scene.owner.ownership[0] {
        Some((_, binding)) => binding.is_some(),
        None => return Err(format!("premise: a {kind:?} queues an ownership reply")),
    };
    if bound != (kind == Kind::Probe) {
        return Err(format!(
            "premise: the reply to a {kind:?} is bound to its session tenure exactly for a PROBE: {bound}"
        ));
    }
    let _ = kinds_toward(scene, 0);
    let readings = latched(scene, latch);
    let sent = scene.owner.report.sent;
    let spent = scene.owner.send_ownership(scene.turn * 100);
    let kinds = kinds_toward(scene, 0);
    let taken = scene.owner.ownership[0].is_none();
    match (spent, kinds.len(), scene.owner.report.sent - sent, taken) {
        (OwnershipSend::Spent(1), 1, 1, true) => Ok(outcome(scene, 1, &readings)),
        (OwnershipSend::Spent(0), 0, 0, true) => Ok(outcome(scene, 0, &readings)),
        found => Err(format!(
            "the claim reply is sent or dropped: (spent, frames, counted, taken) = {found:?}, kinds {kinds:?}"
        )),
    }
}

fn round(scene: &mut Scene<'_, '_>, latch: Latch) -> Result<Outcome, String> {
    let token = token(scene);
    let frames = frames_of(scene, &[Kind::PutError, Kind::Parked, Kind::Error].map(on))?;
    let _ = kinds_toward(scene, 0);
    let readings = latched(scene, latch);
    let owner = &mut scene.owner;
    let mut sender = Sender {
        volume: &owner.volume,
        token: Some(token),
        crc: owner.crc,
        ring: &owner.ring,
        sessions: &mut owner.sessions,
        endpoint: owner.config.endpoint,
        transport: &mut owner.transport,
        headers: &mut owner.headers,
        exhausted: &mut owner.exhausted,
        report: &mut owner.report,
        denied: None,
    };
    let consumed = sender.send(&mut Whole(frames.into_iter()));
    let kinds = kinds_toward(scene, 0);
    let refusals: Vec<_> = (kinds.iter().copied())
        .filter(|kind| *kind != Kind::Parked)
        .collect();
    if consumed != 3 || refusals != [Kind::PutError, Kind::Error] {
        return Err(format!(
            "the round counts all three frames and sends both refusals in order: counted {consumed}, kinds \
             {kinds:?}"
        ));
    }
    let completes = kinds.len() - refusals.len();
    Ok(outcome(scene, completes, &readings))
}

fn run(site: Site, drain: Option<DrainStage>, latch: Latch) -> Result<Outcome, String> {
    let mut ran = Err("premise: the scene ran".to_owned());
    scene(&PRINCIPALS, |mut scene| {
        if let Some(stage) = drain {
            scene.owner.drain(stage, scene.turn * 100);
            if scene.owner.admission != Admission::Draining(stage) {
                ran = Err(format!(
                    "premise: the drain leaves the owner draining at {stage:?}: {:?}",
                    scene.owner.admission
                ));
                return;
            }
        }
        ran = match site {
            Site::Confirm => confirm(&mut scene, latch),
            Site::Ready => ready(&mut scene, Kind::Ready, latch),
            Site::Challenge => ready(&mut scene, Kind::Challenge, latch),
            Site::Holder => ownership(&mut scene, Kind::WhoHolds, latch),
            Site::Bound => ownership(&mut scene, Kind::Probe, latch),
            Site::Round => round(&mut scene, latch),
        };
    });
    ran
}

fn judge_witness(
    (site, drain): (Site, Option<DrainStage>),
    latch: Latch,
    granted: usize,
    departures: &mut Vec<String>,
) {
    let lost = site != Site::Round;
    match run(site, drain, latch) {
        Ok(found) if (found.granted, found.admission_lost) == (granted, lost) => {}
        found => departures.push(format!(
            "witness {site:?} draining {drain:?} under {latch:?}: {granted} granted and admission lost {lost}: \
             {found:?}"
        )),
    }
}

#[test]
fn a_reply_site_withholds_its_reply_behind_a_latched_device_loss_and_grants_it_with_none() {
    let mut departures = Vec::new();
    let drains = [None, Some(DrainStage::Fills), Some(DrainStage::Mutations)];
    for (site, drain) in SITES
        .into_iter()
        .flat_map(|site| drains.map(|drain| (site, drain)))
    {
        let full = if matches!(site, Site::Ready | Site::Challenge) {
            2
        } else {
            1
        };
        let readings = match run(site, drain, Latch::Unlatched) {
            Ok(control) if control.granted == full && !control.admission_lost => control.readings,
            found => {
                departures.push(format!(
                    "control {site:?} draining {drain:?}: with no loss latched the site grants its reply: \
                     {found:?}"
                ));
                continue;
            }
        };
        judge_witness((site, drain), Latch::BeforeTheCall, 0, &mut departures);
        judge_witness(
            (site, drain),
            Latch::AtReading(readings),
            full - 1,
            &mut departures,
        );
        if full == 2 {
            if readings != full {
                departures.push(format!(
                    "control {site:?} draining {drain:?}: each visited reply's admission takes one serving-clock \
                     reading: {readings}"
                ));
                continue;
            }
            judge_witness((site, drain), Latch::AtReading(1), 0, &mut departures);
        }
    }
    assert!(departures.is_empty(), "{departures:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Fail,
    Close,
    /// The transport refuses the call as recovery due.
    Due,
    Take(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Spec {
    kind: Kind,
    peer: u16,
    stale: bool,
    status: Option<Status>,
}

fn on(kind: Kind) -> Spec {
    Spec {
        kind,
        peer: 0,
        stale: false,
        status: None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    peer: u16,
    kind: Kind,
    request: u64,
    status: u16,
    payload: usize,
}

const BODY: [u8; 100] = [7; 100];

fn status_of(spec: Spec, request: u64) -> u16 {
    match (spec.status, spec.kind, request % 2) {
        (Some(status), _, _) => status as u16,
        (None, Kind::Error | Kind::PutError, 1) => Status::OwnerUnavailable as u16,
        (None, Kind::Error, _) => Status::Missing as u16,
        (None, Kind::PutError, _) => Status::InvalidRequest as u16,
        _ => 0,
    }
}

fn seen_of(spec: Spec, request: u64) -> Seen {
    Seen {
        peer: spec.peer,
        kind: spec.kind,
        request,
        status: status_of(spec, request),
        payload: if spec.kind == Kind::Data {
            BODY.len()
        } else {
            0
        },
    }
}

fn frames_of<'b, 'a>(scene: &Scene<'_, '_>, specs: &[Spec]) -> Result<Vec<Out<'b, 'a>>, String> {
    let fragments = FragmentGeometry::fragments(100) as u32;
    let crc = scene.owner.crc;
    let mut frames = Vec::with_capacity(specs.len());
    for (spec, request) in specs.iter().zip(1..) {
        let epoch = (scene.owner.sessions.active(PeerId(spec.peer)))
            .ok_or("premise: the frame's peer holds an active session")?
            .epoch;
        let base = Header {
            status: status_of(*spec, request),
            ..super::super::serve::header(spec.kind, request, [0; 32])
        };
        // PUT AUTHORITY, READY, ACK and RESULT identify the fill attempt with a nonzero serial in `allocation`. READY, ACK and RESULT also carry the manifest.
        let put = Header {
            allocation: 1,
            ..base
        };
        let manifest = Header {
            body_len: 100,
            total: 100,
            count: fragments,
            ..put
        };
        let (header, payload, body_crc) = match spec.kind {
            Kind::PutAuthority => (put, [Payload::EMPTY, Payload::EMPTY], 0),
            Kind::PutResult => (manifest, [Payload::EMPTY, Payload::EMPTY], 0),
            Kind::PutReady | Kind::PutAck => (
                Header {
                    grant: fragments,
                    ..manifest
                },
                [Payload::EMPTY, Payload::EMPTY],
                0,
            ),
            Kind::Data => (
                Header {
                    body_len: 100,
                    total: 100,
                    count: fragments,
                    datagram_len: 100,
                    ..base
                },
                [Payload::Inline(&BODY[..]), Payload::EMPTY],
                crc.checksum(&BODY),
            ),
            _ => (base, [Payload::EMPTY, Payload::EMPTY], 0),
        };
        frames.push(Out {
            peer: PeerId(spec.peer),
            epoch: if spec.stale {
                epoch.wrapping_add(1)
            } else {
                epoch
            },
            header,
            payload,
            body_crc,
            digest: None,
            resend: 0,
        });
    }
    Ok(frames)
}

struct Scripted<'r> {
    crc: crate::storage::Crc32c,
    rings: &'r [KeyRing; 2],
    endpoint: u32,
    script: std::collections::VecDeque<Step>,
    offered: Vec<Vec<Seen>>,
    sequences: Vec<Vec<u64>>,
    taken: Vec<Seen>,
}

impl Scripted<'_> {
    fn seen(&self, datagram: &crate::net::datagram::Outgoing<'_, '_>) -> (Seen, u64) {
        let mut bytes = datagram.header.to_vec();
        for piece in &datagram.payload {
            bytes.extend_from_slice(piece.bytes());
        }
        let frame =
            parse(self.crc, &bytes, false).expect("the transport is offered a well-formed frame");
        let header = frame.header();
        self.rings[usize::from(datagram.peer.0)]
            .authenticate(&frame, PeerId(0), self.endpoint, Direction::OwnerToClient)
            .expect(
                "the frame's peer authenticates the tag of every frame the transport is offered",
            );
        let seen = Seen {
            peer: datagram.peer.0,
            kind: header.kind,
            request: header.request,
            status: header.status,
            payload: bytes.len() - crate::net::datagram::HEADER_LEN,
        };
        (seen, header.sequence)
    }
}

impl<'a> crate::net::datagram::Datagrams<'a> for Scripted<'_> {
    fn receive<'p>(
        &mut self,
        _: &'p crate::net::packet::PacketPool<'a>,
        _: &mut [Option<crate::net::packet::PacketLease<'p>>],
        _: &mut [crate::net::datagram::Received],
    ) -> Result<usize, crate::net::datagram::DatagramError> {
        Ok(0)
    }

    fn rx_ring(&self) -> u32 {
        0
    }

    fn rx_drawn(&self) -> u64 {
        0
    }

    fn reclaim(&mut self) {}

    fn send(
        &mut self,
        batch: &[crate::net::datagram::Outgoing<'_, 'a>],
    ) -> Result<usize, crate::net::datagram::DatagramError> {
        let (offered, sequences): (Vec<_>, Vec<_>) =
            batch.iter().map(|datagram| self.seen(datagram)).unzip();
        self.offered.push(offered.clone());
        self.sequences.push(sequences);
        let taken = match self.script.pop_front() {
            Some(Step::Fail) => {
                return Err(crate::net::datagram::DatagramError::Failed {
                    code: Some(libc::ENOBUFS),
                });
            }
            Some(Step::Close) => return Err(crate::net::datagram::DatagramError::Closed),
            Some(Step::Due) => return Err(crate::net::datagram::DatagramError::RecoveryDue),
            Some(Step::Take(taken)) => taken.min(batch.len()),
            None => batch.len(),
        };
        self.taken.extend_from_slice(&offered[..taken]);
        Ok(taken)
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Sent {
    consumed: usize,
    offered: Vec<Vec<Seen>>,
    sequences: Vec<Vec<u64>>,
    taken: Vec<Seen>,
    failed: u64,
    readings: usize,
    active: bool,
    exhausted: Vec<PeerId>,
}

fn scripted(
    scene: &mut Scene<'_, '_>,
    specs: &[Spec],
    script: &[Step],
    latch: Latch,
    send: Option<u64>,
) -> Result<Sent, String> {
    let token = token(scene);
    let frames = frames_of(scene, specs)?;
    if let Some(send) = send {
        scene.owner.sessions.set_send(PeerId(0), send);
    }
    let readings = latched(scene, latch);
    let failed = scene.owner.report.failed;
    let mut transport = Scripted {
        crc: scene.owner.crc,
        rings: &scene.rings,
        endpoint: scene.owner.config.endpoint,
        script: script.iter().copied().collect(),
        offered: Vec::new(),
        sequences: Vec::new(),
        taken: Vec::new(),
    };
    let mut headers = [[0u8; crate::net::datagram::HEADER_LEN]; SEND_ROUND];
    let owner = &mut scene.owner;
    let mut sender = Sender {
        volume: &owner.volume,
        token: Some(token),
        crc: owner.crc,
        ring: &owner.ring,
        sessions: &mut owner.sessions,
        endpoint: owner.config.endpoint,
        transport: &mut transport,
        headers: &mut headers,
        exhausted: &mut owner.exhausted,
        report: &mut owner.report,
        denied: None,
    };
    let consumed = sender.send(&mut Whole(frames.into_iter()));
    Ok(Sent {
        consumed,
        offered: transport.offered,
        sequences: transport.sequences,
        taken: transport.taken,
        failed: scene.owner.report.failed - failed,
        readings: readings.get(),
        active: scene.owner.sessions.active(PeerId(0)).is_some(),
        exhausted: scene.owner.exhausted.clone(),
    })
}

fn run_scripted(specs: &[Spec], script: &[Step], latch: Latch) -> Result<Sent, String> {
    run_from(specs, script, latch, None)
}

fn run_from(
    specs: &[Spec],
    script: &[Step],
    latch: Latch,
    send: Option<u64>,
) -> Result<Sent, String> {
    let mut ran = Err("premise: the scene ran".to_owned());
    scene(&PRINCIPALS, |mut scene| {
        ran = scripted(&mut scene, specs, script, latch, send);
    });
    ran
}

fn numbered(specs: &[Spec], requests: &[u64]) -> Vec<Seen> {
    (requests.iter())
        .map(|&request| seen_of(specs[request as usize - 1], request))
        .collect()
}

fn every(specs: &[Spec]) -> Vec<u64> {
    (1..=specs.len() as u64).collect()
}

fn refusals(specs: &[Spec]) -> Vec<u64> {
    (specs.iter().zip(1..))
        .filter(|(spec, _)| matches!(spec.kind, Kind::Error | Kind::PutError) && !spec.stale)
        .map(|(_, request)| request)
        .collect()
}

fn resent_as_offered(sent: &Sent) -> bool {
    let mut sequences = std::collections::HashMap::new();
    (sent.offered.iter().zip(&sent.sequences))
        .flat_map(|(call, sequences)| call.iter().zip(sequences))
        .all(|(seen, sequence)| {
            *sequences
                .entry((seen.peer, seen.request))
                .or_insert(*sequence)
                == *sequence
        })
}

struct Expected<'r> {
    consumed: usize,
    offered: &'r [&'r [u64]],
    taken: &'r [u64],
    failed: u64,
}

#[test]
fn a_send_round_reads_the_loss_at_each_transport_attempt_and_sends_only_its_refusals_behind_it() {
    use Kind::{
        Data, Error, Invalidated, Parked, PutAck, PutAuthority, PutError, PutReady, PutResult,
    };
    let mut departures = Vec::new();
    let mut judge = |row: &str,
                     specs: &[Spec],
                     found: Result<Sent, String>,
                     expected: Expected<'_>| {
        let offered: Vec<_> = (expected.offered.iter())
            .map(|call| numbered(specs, call))
            .collect();
        let taken = numbered(specs, expected.taken);
        match found {
                Ok(sent)
                    if sent.consumed == expected.consumed
                        && sent.offered == offered
                        && sent.taken == taken
                        && sent.failed == expected.failed
                        && resent_as_offered(&sent) => {}
                found => departures.push(format!(
                    "{row}: consumed {}, offered {:?}, taken {:?}, failed {}, each frame under one sequence in \
                     every call that offers it: {found:?}",
                    expected.consumed, expected.offered, expected.taken, expected.failed
                )),
            }
    };
    let retried = [PutError, Parked, Error, Data, PutError].map(on);
    let all = every(&retried);
    let control = run_scripted(&retried, &[Step::Fail], Latch::Unlatched);
    let readings = control.as_ref().map_or(0, |control| control.readings);
    judge(
        "control a failed first datagram and its retry",
        &retried,
        control,
        Expected {
            consumed: 5,
            offered: &[&all, &all[1..]],
            taken: &all[1..],
            failed: 1,
        },
    );
    judge(
        "witness retry latched at the retry's own reading",
        &retried,
        run_scripted(&retried, &[Step::Fail], Latch::AtReading(readings)),
        Expected {
            consumed: 5,
            offered: &[&all, &[3, 5]],
            taken: &[3, 5],
            failed: 1,
        },
    );
    judge(
        "control retry taking one",
        &retried,
        run_scripted(&retried, &[Step::Fail, Step::Take(1)], Latch::Unlatched),
        Expected {
            consumed: 2,
            offered: &[&all, &all[1..]],
            taken: &[2],
            failed: 1,
        },
    );
    judge(
        "witness retry latched at its own reading and taking one",
        &retried,
        run_scripted(
            &retried,
            &[Step::Fail, Step::Take(1)],
            Latch::AtReading(readings),
        ),
        Expected {
            consumed: 4,
            offered: &[&all, &[3, 5]],
            taken: &[3],
            failed: 1,
        },
    );
    let unknown = Spec {
        status: Some(Status::UnknownOutcome),
        ..on(PutError)
    };
    let put_retried = [on(Parked), on(PutAck), unknown, on(Data), on(PutError)];
    let put_control = run_scripted(&put_retried, &[Step::Fail], Latch::Unlatched);
    let put_readings = put_control.as_ref().map_or(0, |control| control.readings);
    judge(
        "control a retry of PUT kinds",
        &put_retried,
        put_control,
        Expected {
            consumed: 5,
            offered: &[&all, &all[1..]],
            taken: &all[1..],
            failed: 1,
        },
    );
    judge(
        "witness a retry latched at its own reading withholds a PUT ACK and keeps a PUT ERROR of a PUT-only status",
        &put_retried,
        run_scripted(&put_retried, &[Step::Fail], Latch::AtReading(put_readings)),
        Expected {
            consumed: 5,
            offered: &[&all, &[3, 5]],
            taken: &[3, 5],
            failed: 1,
        },
    );
    let failed = [Error, Parked, Error, PutError].map(on);
    judge(
        "witness failed first datagram behind a latched loss",
        &failed,
        run_scripted(&failed, &[Step::Fail], Latch::BeforeTheCall),
        Expected {
            consumed: 4,
            offered: &[&refusals(&failed), &[3, 4]],
            taken: &[3, 4],
            failed: 1,
        },
    );
    let short = [PutError, Parked, Error].map(on);
    judge(
        "control short take",
        &short,
        run_scripted(&short, &[Step::Take(1)], Latch::Unlatched),
        Expected {
            consumed: 1,
            offered: &[&every(&short)],
            taken: &[1],
            failed: 0,
        },
    );
    judge(
        "witness short take behind a latched loss",
        &short,
        run_scripted(&short, &[Step::Take(1)], Latch::BeforeTheCall),
        Expected {
            consumed: 2,
            offered: &[&[1, 3]],
            taken: &[1],
            failed: 0,
        },
    );
    let behind = [PutError, Parked, Error, Parked, Data].map(on);
    judge(
        "witness short take with withheld frames behind the untaken refusal",
        &behind,
        run_scripted(&behind, &[Step::Take(1)], Latch::BeforeTheCall),
        Expected {
            consumed: 2,
            offered: &[&[1, 3]],
            taken: &[1],
            failed: 0,
        },
    );
    let none = [Parked, PutError, Parked, Error].map(on);
    judge(
        "control a take of none",
        &none,
        run_scripted(&none, &[Step::Take(0)], Latch::Unlatched),
        Expected {
            consumed: 0,
            offered: &[&every(&none)],
            taken: &[],
            failed: 0,
        },
    );
    judge(
        "witness a take of none at the first refusal behind a latched loss",
        &none,
        run_scripted(&none, &[Step::Take(0)], Latch::BeforeTheCall),
        Expected {
            consumed: 1,
            offered: &[&[2, 4]],
            taken: &[],
            failed: 0,
        },
    );
    let stale = Spec {
        stale: true,
        ..on(Parked)
    };
    let sparse = [stale, stale, on(PutError), on(Parked), on(Error)];
    judge(
        "control short take behind two skipped frames",
        &sparse,
        run_scripted(&sparse, &[Step::Take(1)], Latch::Unlatched),
        Expected {
            consumed: 3,
            offered: &[&[3, 4, 5]],
            taken: &[3],
            failed: 0,
        },
    );
    judge(
        "witness short take behind two skipped frames and a latched loss",
        &sparse,
        run_scripted(&sparse, &[Step::Take(1)], Latch::BeforeTheCall),
        Expected {
            consumed: 4,
            offered: &[&[3, 5]],
            taken: &[3],
            failed: 0,
        },
    );
    let mut later = [on(Parked); SEND_ROUND + 1];
    for at in (0..SEND_ROUND).step_by(2) {
        later[at] = on(Data);
    }
    later[SEND_ROUND] = on(Error);
    let rounds = every(&later);
    judge(
        "control a full round and a later one",
        &later,
        run_scripted(&later, &[], Latch::Unlatched),
        Expected {
            consumed: later.len(),
            offered: &[&rounds[..SEND_ROUND], &rounds[SEND_ROUND..]],
            taken: &rounds,
            failed: 0,
        },
    );
    judge(
        "witness a full round of non-refusals before a later refusal",
        &later,
        run_scripted(&later, &[], Latch::BeforeTheCall),
        Expected {
            consumed: later.len(),
            offered: &[&[SEND_ROUND as u64 + 1]],
            taken: &[SEND_ROUND as u64 + 1],
            failed: 0,
        },
    );
    let mut second = [on(Data); SEND_ROUND + 3];
    second[SEND_ROUND + 1] = on(Error);
    second[SEND_ROUND + 2] = on(PutError);
    let both_rounds = every(&second);
    let second_control = run_scripted(&second, &[], Latch::Unlatched);
    let second_readings = second_control
        .as_ref()
        .map_or(0, |control| control.readings);
    judge(
        "control two rounds of a batch",
        &second,
        second_control,
        Expected {
            consumed: second.len(),
            offered: &[&both_rounds[..SEND_ROUND], &both_rounds[SEND_ROUND..]],
            taken: &both_rounds,
            failed: 0,
        },
    );
    let mut kept = both_rounds[..SEND_ROUND].to_vec();
    kept.extend(&both_rounds[SEND_ROUND + 1..]);
    judge(
        "witness a loss latched at the first reading of a batch's second round",
        &second,
        run_scripted(&second, &[], Latch::AtReading(second_readings / 2 + 1)),
        Expected {
            consumed: second.len(),
            offered: &[&both_rounds[..SEND_ROUND], &both_rounds[SEND_ROUND + 1..]],
            taken: &kept,
            failed: 0,
        },
    );
    let mut deep = [on(Data); SEND_ROUND + 6];
    deep[10] = on(Error);
    deep[SEND_ROUND + 5] = on(PutError);
    judge(
        "witness refusals past the eighth slot of a full round",
        &deep,
        run_scripted(&deep, &[], Latch::BeforeTheCall),
        Expected {
            consumed: deep.len(),
            offered: &[&[11], &[SEND_ROUND as u64 + 6]],
            taken: &[11, SEND_ROUND as u64 + 6],
            failed: 0,
        },
    );
    let mut far = [on(Data); 20];
    far[10] = on(Error);
    far[17] = on(PutError);
    let twenty = every(&far);
    judge(
        "control a short take past the eighth slot of a full round",
        &far,
        run_scripted(&far, &[Step::Take(11)], Latch::Unlatched),
        Expected {
            consumed: 11,
            offered: &[&twenty],
            taken: &twenty[..11],
            failed: 0,
        },
    );
    judge(
        "witness a short take between two refusals past the eighth slot of a full round",
        &far,
        run_scripted(&far, &[Step::Take(1)], Latch::BeforeTheCall),
        Expected {
            consumed: 17,
            offered: &[&[11, 18]],
            taken: &[11],
            failed: 0,
        },
    );
    let mut mid = [on(Data); 12];
    mid[9] = on(Error);
    mid[11] = on(PutError);
    let twelve = every(&mid);
    judge(
        "control a batch of twelve frames leaves in one call",
        &mid,
        run_scripted(&mid, &[], Latch::Unlatched),
        Expected {
            consumed: 12,
            offered: &[&twelve],
            taken: &twelve,
            failed: 0,
        },
    );
    judge(
        "control a short take past the eighth slot of a batch of twelve",
        &mid,
        run_scripted(&mid, &[Step::Take(10)], Latch::Unlatched),
        Expected {
            consumed: 10,
            offered: &[&twelve],
            taken: &twelve[..10],
            failed: 0,
        },
    );
    judge(
        "witness a short take between two refusals past the eighth slot of a batch of twelve",
        &mid,
        run_scripted(&mid, &[Step::Take(1)], Latch::BeforeTheCall),
        Expected {
            consumed: 11,
            offered: &[&[10, 12]],
            taken: &[10],
            failed: 0,
        },
    );
    for frames in [9, 16, 17] {
        let batch = vec![on(Data); frames];
        judge(
            &format!("control a batch of {frames} frames leaves in one call"),
            &batch,
            run_scripted(&batch, &[], Latch::Unlatched),
            Expected {
                consumed: frames,
                offered: &[&every(&batch)],
                taken: &every(&batch),
                failed: 0,
            },
        );
    }
    let routed = [
        on(Data),
        Spec {
            peer: 1,
            ..on(Error)
        },
    ];
    judge(
        "control a DATA frame ahead of another peer's refusal",
        &routed,
        run_scripted(&routed, &[], Latch::Unlatched),
        Expected {
            consumed: 2,
            offered: &[&[1, 2]],
            taken: &[1, 2],
            failed: 0,
        },
    );
    judge(
        "witness another peer's refusal staged alone behind a withheld DATA frame",
        &routed,
        run_scripted(&routed, &[], Latch::BeforeTheCall),
        Expected {
            consumed: 2,
            offered: &[&[2]],
            taken: &[2],
            failed: 0,
        },
    );
    let routed_retry = [
        on(Parked),
        on(Data),
        Spec {
            peer: 1,
            ..on(Error)
        },
    ];
    let routed_control = run_scripted(&routed_retry, &[Step::Fail], Latch::Unlatched);
    let routed_readings = routed_control
        .as_ref()
        .map_or(0, |control| control.readings);
    judge(
        "control a retry ahead of another peer's refusal",
        &routed_retry,
        routed_control,
        Expected {
            consumed: 3,
            offered: &[&[1, 2, 3], &[2, 3]],
            taken: &[2, 3],
            failed: 1,
        },
    );
    judge(
        "witness a retry latched at its own reading compacts another peer's refusal over a DATA frame",
        &routed_retry,
        run_scripted(
            &routed_retry,
            &[Step::Fail],
            Latch::AtReading(routed_readings),
        ),
        Expected {
            consumed: 3,
            offered: &[&[1, 2, 3], &[3]],
            taken: &[3],
            failed: 1,
        },
    );
    let mixed = [
        PutError,
        Parked,
        Error,
        Invalidated,
        Parked,
        Data,
        PutError,
        Error,
    ]
    .map(on);
    judge(
        "control every kind a round carries",
        &mixed,
        run_scripted(&mixed, &[], Latch::Unlatched),
        Expected {
            consumed: mixed.len(),
            offered: &[&every(&mixed)],
            taken: &every(&mixed),
            failed: 0,
        },
    );
    judge(
        "witness refusals of each status behind a latched loss",
        &mixed,
        run_scripted(&mixed, &[], Latch::BeforeTheCall),
        Expected {
            consumed: mixed.len(),
            offered: &[&refusals(&mixed)],
            taken: &refusals(&mixed),
            failed: 0,
        },
    );
    let replies = [
        on(PutAuthority),
        unknown,
        on(PutReady),
        on(PutAck),
        on(PutError),
        on(PutResult),
        on(Error),
    ];
    judge(
        "control every PUT reply kind a round carries",
        &replies,
        run_scripted(&replies, &[], Latch::Unlatched),
        Expected {
            consumed: replies.len(),
            offered: &[&every(&replies)],
            taken: &every(&replies),
            failed: 0,
        },
    );
    judge(
        "witness PUT replies withheld and a PUT ERROR of a PUT-only status kept behind a latched loss",
        &replies,
        run_scripted(&replies, &[], Latch::BeforeTheCall),
        Expected {
            consumed: replies.len(),
            offered: &[&[2, 5, 7]],
            taken: &[2, 5, 7],
            failed: 0,
        },
    );
    let mut paired = vec![on(Parked)];
    for status in (1u16..).map_while(Status::from_wire) {
        if status.is_get() {
            paired.push(Spec {
                status: Some(status),
                ..on(Error)
            });
        }
        paired.push(Spec {
            status: Some(status),
            ..on(PutError)
        });
    }
    paired.push(on(Data));
    let paired_control = run_scripted(&paired, &[], Latch::Unlatched);
    let paired_readings = paired_control
        .as_ref()
        .map_or(0, |control| control.readings);
    judge(
        "control every legal pair of refusal kind and status",
        &paired,
        paired_control,
        Expected {
            consumed: paired.len(),
            offered: &[&every(&paired)],
            taken: &every(&paired),
            failed: 0,
        },
    );
    for (row, latch) in [
        (
            "witness every legal pair of refusal kind and status staged behind a latched loss",
            Latch::BeforeTheCall,
        ),
        (
            "witness every legal pair of refusal kind and status kept by a call that reads the loss at its own reading",
            Latch::AtReading(paired_readings),
        ),
    ] {
        judge(
            row,
            &paired,
            run_scripted(&paired, &[], latch),
            Expected {
                consumed: paired.len(),
                offered: &[&refusals(&paired)],
                taken: &refusals(&paired),
                failed: 0,
            },
        );
    }
    assert!(departures.is_empty(), "{departures:#?}");
}

type Replied = (ReplyRound, u32, usize);

fn replies_under_batch_two(latch: Latch) -> Result<Replied, String> {
    let mut ran = Err("premise: the scene ran".to_owned());
    let config = OwnerConfig {
        batch: 2,
        ..crate::net::owner_tests::OWNER
    };
    crate::net::put_tests::scene_with(config, &[], |mut scene| {
        ran = (|| {
            for peer in [PeerId(0), PeerId(1)] {
                let ready = bootstrap_of(&scene, peer, Kind::Ready)?;
                if !scene.owner.reply(ready) {
                    return Err(format!("premise: the owner queues the READY of {peer:?}"));
                }
            }
            let _ = (kinds_toward(&mut scene, 0), kinds_toward(&mut scene, 1));
            let _ = latched(&mut scene, latch);
            let left = scene.owner.send_replies(0);
            let sent = kinds_toward(&mut scene, 0).len() + kinds_toward(&mut scene, 1).len();
            Ok((left, scene.owner.waiting_replies(), sent))
        })();
    });
    ran
}

#[test]
fn a_reply_dropped_behind_a_loss_spends_the_control_half_and_leaves_the_send_budget() {
    assert_eq!(
        replies_under_batch_two(Latch::Unlatched),
        Ok((ReplyRound::Left(1, 0), 1, 1)),
        "control: a batch of two sends one control reply and leaves the other queued"
    );
    assert_eq!(
        replies_under_batch_two(Latch::BeforeTheCall),
        Ok((ReplyRound::Left(2, 0), 1, 0)),
        "witness: a batch of two visits one reply behind the loss, drops it unsent, leaves the other queued and \
         returns its whole send budget to the transfer core"
    );
}

type Batched = (Vec<Kind>, Vec<(Kind, u64, u16)>, u32);

fn batch_with_a_refusal(batch: u32, latch: Latch) -> Result<Batched, String> {
    let mut ran = Err("premise: the scene ran".to_owned());
    let config = OwnerConfig {
        batch,
        ..crate::net::owner_tests::OWNER
    };
    crate::net::put_tests::scene_with(config, &[], |mut scene| {
        ran = (|| {
            let get = scene.get(1, 7, 99);
            scene.inject(1, &get);
            scene.nets[1].borrow_mut().advance(scene.turn);
            scene.owner.receive_batch(scene.turn * 100);
            let challenge = bootstrap_of(&scene, PeerId(0), Kind::Challenge)?;
            if !scene.owner.reply(challenge) {
                return Err("premise: the owner queues the CHALLENGE".into());
            }
            let _ = (scene.sent(0), scene.sent(1));
            let _ = latched(&mut scene, latch);
            scene.owner.send_batch(scene.turn * 100);
            let toward_challenge = scene.sent(0).iter().map(|header| header.kind).collect();
            let mut datagrams = Vec::new();
            scene.nets[1].borrow_mut().retain(0, |bytes| {
                datagrams.push(bytes.to_vec());
                false
            });
            let mut toward_refusal = Vec::new();
            for bytes in &datagrams {
                let frame = parse(scene.owner.crc, bytes, false)
                    .map_err(|refused| format!("the owner's datagram parses: {refused:?}"))?;
                let header = frame.header();
                scene.rings[1]
                    .authenticate(
                        &frame,
                        PeerId(0),
                        scene.owner.config.endpoint,
                        Direction::OwnerToClient,
                    )
                    .map_err(|refused| {
                        format!(
                            "the GET's peer authenticates the tag of the owner's {:?}: {refused:?}",
                            header.kind
                        )
                    })?;
                toward_refusal.push((header.kind, header.request, header.status));
            }
            Ok((
                toward_challenge,
                toward_refusal,
                scene.owner.waiting_replies(),
            ))
        })();
    });
    ran
}

#[test]
fn a_batch_drops_its_bootstrap_reply_behind_a_loss_and_still_sends_the_transfer_cores_refusal() {
    let refusal = vec![(Kind::Error, 7, Status::Missing as u16)];
    for batch in [8, 2] {
        assert_eq!(
            batch_with_a_refusal(batch, Latch::Unlatched),
            Ok((vec![Kind::Challenge], refusal.clone(), 0)),
            "control, batch {batch}: the CHALLENGE and the GET's ERROR both leave"
        );
        assert_eq!(
            batch_with_a_refusal(batch, Latch::BeforeTheCall),
            Ok((Vec::new(), refusal.clone(), 0)),
            "witness, batch {batch}: the CHALLENGE is dropped, its slot released, and the ERROR leaves in the \
             same batch"
        );
    }
}

const LAST: u64 = u64::MAX - 1;

const FIRST: u64 = 1_000;

type Claimed = (Vec<u64>, bool, Result<u64, SessionReject>, usize);

fn bound_claim_at_the_last_sequence(latch: Latch) -> Result<Claimed, String> {
    let mut ran = Err("premise: the scene ran".to_owned());
    scene(&PRINCIPALS, |mut scene| {
        ran = (|| {
            install_view(&mut scene);
            let body = query_body(Kind::Probe, token(&scene).shard, None);
            let header = session_header(&mut scene, 0, Kind::Probe, body.len());
            scene.inject_edited(0, &header, &body, |_| {});
            scene.nets[0].borrow_mut().advance(scene.turn);
            scene.owner.receive_batch(scene.turn * 100);
            if !matches!(scene.owner.ownership[0], Some((_, Some(_)))) {
                return Err("premise: a PROBE queues a bound ownership reply".into());
            }
            let _ = scene.sent(0);
            scene.owner.sessions.set_send(PeerId(0), LAST);
            let readings = latched(&mut scene, latch);
            let _ = scene.owner.send_ownership(scene.turn * 100);
            let sent = (scene.sent(0).iter())
                .map(|header| header.sequence)
                .collect();
            let active = scene.owner.sessions.active(PeerId(0)).is_some();
            let next = scene.owner.sessions.next_sequence(PeerId(0));
            Ok((sent, active, next, readings.get()))
        })();
    });
    ran
}

fn pair_of(withheld: Kind) -> [Spec; 2] {
    [withheld, Kind::Error].map(on)
}

fn run_two_polls(
    specs: &[Spec],
    script: &[Step],
    latch: Latch,
    send: u64,
) -> Result<(Sent, Sent), String> {
    let mut ran = Err("premise: the scene ran".to_owned());
    scene(&PRINCIPALS, |mut scene| {
        ran = (|| {
            let first = scripted(&mut scene, specs, script, latch, Some(send))?;
            let left = specs.get(first.consumed..).unwrap_or(&[]);
            let second = scripted(&mut scene, left, &[], latch, None)?;
            Ok((first, second))
        })();
    });
    ran
}

struct Spent<'r> {
    consumed: usize,
    offered: &'r [&'r [(u64, u64)]],
    taken: &'r [u64],
    active: bool,
}

#[test]
fn a_frame_withheld_behind_a_loss_takes_no_send_sequence() {
    use Kind::{Data, Error, Parked};
    let mut departures = Vec::new();
    let judge = |departures: &mut Vec<String>,
                 row: &str,
                 found: Result<Sent, String>,
                 expected: Spent<'_>| {
        let offers = |sent: &Sent| -> Vec<Vec<(u64, u64)>> {
            (sent.offered.iter().zip(&sent.sequences))
                .map(|(call, sequences)| {
                    (call.iter().zip(sequences))
                        .map(|(seen, sequence)| (seen.request, *sequence))
                        .collect()
                })
                .collect()
        };
        let offered: Vec<Vec<(u64, u64)>> = (expected.offered.iter())
            .map(|call| call.to_vec())
            .collect();
        match found {
            Ok(sent)
                if sent.consumed == expected.consumed
                    && offers(&sent) == offered
                    && (sent.taken.iter().map(|seen| seen.request)).eq(expected.taken.iter().copied())
                    && sent.active == expected.active
                    && sent.exhausted.is_empty() == expected.active => {}
            found => departures.push(format!(
                "{row}: consumed {}, offered as (request, sequence) {:?}, taken {:?}, the session active and no \
                 peer recorded exhausted {}: {found:?}",
                expected.consumed, expected.offered, expected.taken, expected.active
            )),
        }
    };
    for (withheld, control_row) in [
        (
            Parked,
            "control the last sequence with no loss goes to the PARKED, and the ERROR behind it retires the session",
        ),
        (
            Data,
            "control the last sequence with no loss goes to the DATA frame, and the ERROR behind it retires the session",
        ),
    ] {
        let pair = pair_of(withheld);
        let control = run_from(&pair, &[], Latch::Unlatched, Some(LAST));
        let readings = control.as_ref().map_or(0, |control| control.readings);
        judge(
            &mut departures,
            control_row,
            control,
            Spent {
                consumed: 2,
                offered: &[&[(1, LAST)]],
                taken: &[1],
                active: false,
            },
        );
        if readings != 1 {
            departures.push(format!(
                "control {withheld:?}: the round takes one serving-clock reading, ahead \
                 of its transport call: {readings}"
            ));
        }
        let behind = run_from(&pair, &[], Latch::AtReading(1), Some(LAST));
        let again = behind.as_ref().map_or(0, |behind| behind.readings);
        if again != 2 {
            departures.push(format!(
                "witness {withheld:?}: a call that reads the loss behind a staging that read none repeats with a \
                 second serving-clock reading: {again}"
            ));
        }
        judge(
            &mut departures,
            &format!(
                "witness a loss latched at the transport call's own reading, behind the staging: the {withheld:?} \
                 gives the last sequence back and the ERROR takes it"
            ),
            behind,
            Spent {
                consumed: 2,
                offered: &[&[(2, LAST)]],
                taken: &[2],
                active: true,
            },
        );
        {
            let latch = Latch::BeforeTheCall;
            judge(
                &mut departures,
                &format!(
                    "witness {latch:?}: the withheld {withheld:?} takes no sequence and the ERROR takes the last"
                ),
                run_from(&pair, &[], latch, Some(LAST)),
                Spent {
                    consumed: 2,
                    offered: &[&[(2, LAST)]],
                    taken: &[2],
                    active: true,
                },
            );
        }
    }
    let refused_twice = [Parked, Error, Error].map(on);
    judge(
        &mut departures,
        "witness two ERRORs behind a PARKED at the last sequence, the loss latched at the call's own reading: \
         the first ERROR takes the sequence and the second ends the session",
        run_from(&refused_twice, &[], Latch::AtReading(1), Some(LAST)),
        Spent {
            consumed: 3,
            offered: &[&[(2, LAST)]],
            taken: &[2],
            active: false,
        },
    );
    match run_two_polls(&pair_of(Parked), &[Step::Take(0)], Latch::BeforeTheCall, LAST) {
        Ok((first, second))
            if (first.consumed, first.sequences.as_slice(), first.taken.len(), first.active)
                == (1, [vec![LAST]].as_slice(), 0, true)
                && (second.consumed, second.offered.len(), second.active)
                    == (1, 0, false)
                && second.exhausted == [PeerId(0)] => {}
        found => departures.push(format!(
            "limit: an ERROR that the transport is offered under the last sequence and does not take keeps that \
             sequence; the next poll stages it again, finds none and ends the session: (first poll, second \
             poll) = {found:?}"
        )),
    }
    let mut full = [on(Parked); SEND_ROUND + 1];
    for at in (0..SEND_ROUND).step_by(2) {
        full[at] = on(Data);
    }
    full[SEND_ROUND] = on(Error);
    let last = SEND_ROUND as u64 + 1;
    judge(
        &mut departures,
        "control a full round at the last sequence with no loss gives it to the first frame",
        run_from(&full, &[], Latch::Unlatched, Some(LAST)),
        Spent {
            consumed: full.len(),
            offered: &[&[(1, LAST)]],
            taken: &[1],
            active: false,
        },
    );
    judge(
        &mut departures,
        "witness a full withheld round takes no sequence and the ERROR of the next round takes the last",
        run_from(&full, &[], Latch::BeforeTheCall, Some(LAST)),
        Spent {
            consumed: full.len(),
            offered: &[&[(last, LAST)]],
            taken: &[last],
            active: true,
        },
    );
    let trio = [Error, Parked, Error].map(on);
    judge(
        &mut departures,
        "control two sequences with no loss go to the first ERROR and the PARKED",
        run_from(&trio, &[], Latch::Unlatched, Some(LAST - 1)),
        Spent {
            consumed: 3,
            offered: &[&[(1, LAST - 1), (2, LAST)]],
            taken: &[1, 2],
            active: false,
        },
    );
    let both: &[(u64, u64)] = &[(1, LAST - 1), (3, LAST)];
    judge(
        &mut departures,
        "witness a retry behind a failed call offers the second ERROR under the last sequence",
        run_from(&trio, &[Step::Fail], Latch::BeforeTheCall, Some(LAST - 1)),
        Spent {
            consumed: 3,
            offered: &[both, &both[1..]],
            taken: &[3],
            active: true,
        },
    );
    judge(
        &mut departures,
        "witness a short take offers both ERRORs under the last two sequences",
        run_from(
            &trio,
            &[Step::Take(1)],
            Latch::BeforeTheCall,
            Some(LAST - 1),
        ),
        Spent {
            consumed: 2,
            offered: &[both],
            taken: &[1],
            active: true,
        },
    );
    judge(
        &mut departures,
        "witness a take of none offers both ERRORs under the last two sequences",
        run_from(
            &trio,
            &[Step::Take(0)],
            Latch::BeforeTheCall,
            Some(LAST - 1),
        ),
        Spent {
            consumed: 0,
            offered: &[both],
            taken: &[],
            active: true,
        },
    );
    match bound_claim_at_the_last_sequence(Latch::Unlatched) {
        Ok((sent, true, Err(SessionReject::Exhausted), readings)) if sent == [LAST] => {
            for latch in [Latch::BeforeTheCall, Latch::AtReading(readings)] {
                match bound_claim_at_the_last_sequence(latch) {
                    Ok((sent, true, Ok(LAST), _)) if sent.is_empty() => {}
                    found => departures.push(format!(
                        "witness {latch:?}: a bound claim reply dropped behind the loss leaves the session active \
                         with the last sequence: (sequences sent, active, next sequence, readings) = {found:?}"
                    )),
                }
            }
        }
        found => departures.push(format!(
            "control: with no loss the bound claim reply leaves under the last sequence, the session stays \
             active behind it and its next sequence is exhausted: (sequences sent, active, next sequence, \
             readings) = {found:?}"
        )),
    }
    assert!(departures.is_empty(), "{departures:#?}");
}

/// A serving clock inside its window for its first `within` readings and past every window from the next reading on.
pub(super) struct Expiring {
    pub(super) readings: Rc<Cell<usize>>,
    pub(super) within: usize,
}

impl crate::storage::ServingClock for Expiring {
    fn now_us(&self) -> Option<u64> {
        let reading = self.readings.get() + 1;
        self.readings.set(reading);
        Some(if reading <= self.within { 20 } else { u64::MAX })
    }
}

type Windowed = (
    usize,
    Vec<usize>,
    usize,
    u64,
    usize,
    Result<u64, SessionReject>,
);

fn sent_within(within: usize, script: &[Step]) -> Result<Windowed, String> {
    let mut ran = Err("premise: the scene ran".to_owned());
    scene(&PRINCIPALS, |mut scene| {
        ran = (|| {
            let token = token(&scene);
            let frames = frames_of(&scene, &[Kind::Data, Kind::Parked].map(on))?;
            scene.owner.sessions.set_send(PeerId(0), FIRST);
            let readings = Rc::new(Cell::new(0));
            scene.owner.set_serving_clock(Box::new(Expiring {
                readings: Rc::clone(&readings),
                within,
            }));
            let failed = scene.owner.report.failed;
            let mut transport = Scripted {
                crc: scene.owner.crc,
                rings: &scene.rings,
                endpoint: scene.owner.config.endpoint,
                script: script.iter().copied().collect(),
                offered: Vec::new(),
                sequences: Vec::new(),
                taken: Vec::new(),
            };
            let mut headers = [[0u8; crate::net::datagram::HEADER_LEN]; SEND_ROUND];
            let owner = &mut scene.owner;
            let mut sender = Sender {
                volume: &owner.volume,
                token: Some(token),
                crc: owner.crc,
                ring: &owner.ring,
                sessions: &mut owner.sessions,
                endpoint: owner.config.endpoint,
                transport: &mut transport,
                headers: &mut headers,
                exhausted: &mut owner.exhausted,
                report: &mut owner.report,
                denied: None,
            };
            let consumed = sender.send(&mut Whole(frames.into_iter()));
            let offered = transport.offered.iter().map(Vec::len).collect();
            let taken = transport.taken.len();
            Ok((
                consumed,
                offered,
                taken,
                scene.owner.report.failed - failed,
                readings.get(),
                scene.owner.sessions.next_sequence(PeerId(0)),
            ))
        })();
    });
    ran
}

#[test]
fn a_send_round_reads_the_serving_window_immediately_ahead_of_each_transport_call() {
    let control =
        sent_within(usize::MAX, &[]).map(|(consumed, offered, taken, failed, _, next)| {
            (consumed, offered, taken, failed, next)
        });
    let mut departures: Vec<String> = Vec::new();
    if control != Ok((2, vec![2], 2, 0, Ok(FIRST + 2))) {
        departures.push(format!(
            "control: inside the window the transport is offered both frames and takes them: (consumed, offered a call, taken, failed, the session's next sequence) = {control:?}"
        ));
    }
    let rows: [(usize, &[Step], Windowed, &str); 3] = [
        (
            usize::MAX,
            &[],
            (2, vec![2], 2, 0, 1, Ok(FIRST + 2)),
            "inside the window the round takes one serving-clock reading, ahead of its transport call",
        ),
        (
            0,
            &[],
            (0, Vec::new(), 0, 0, 1, Ok(FIRST)),
            "witness: a window that ends behind the latest deadline sample, which grants the round its staging, is \
             read ahead of the transport call: the transport is offered nothing, the transfer core is credited \
             no frame and their sequences go back to the session",
        ),
        (
            1,
            &[Step::Fail],
            (1, vec![2], 0, 1, 2, Ok(FIRST + 2)),
            "witness: a window that ends behind a failed datagram denies the retry: the first batch alone was \
             offered, the transport took nothing, one failure is charged, the transfer core is credited the \
             failed datagram alone, and the frame behind it keeps the sequence its offer took",
        ),
    ];
    departures.extend(rows.into_iter().filter_map(
        |(within, script, expected, row)| {
            let found = sent_within(within, script);
            (found.as_ref() != Ok(&expected)).then(|| {
                format!(
                    "{row}: (consumed, offered a call, taken, failed, readings, the session's next sequence) = {expected:?}: {found:?}"
                )
            })
        },
    ));
    assert!(departures.is_empty(), "{departures:#?}");
}

struct ExpiringAt {
    readings: Rc<Cell<usize>>,
    within: usize,
    moved: Rc<Cell<bool>>,
}

impl crate::storage::ServingClock for ExpiringAt {
    fn now_us(&self) -> Option<u64> {
        let reading = self.readings.get() + 1;
        self.readings.set(reading);
        Some(if reading <= self.within && !self.moved.get() {
            20
        } else {
            u64::MAX
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Settled {
    consumed: usize,
    offered: Vec<Vec<(u64, u64)>>,
    taken: usize,
    failed: u64,
    readings: usize,
    active: bool,
    ended: u64,
    exhausted: Vec<PeerId>,
    next: Result<u64, SessionReject>,
    other: Result<u64, SessionReject>,
}

const OTHER: u64 = 5_000;

const UNTOUCHED: Settled = Settled {
    consumed: 0,
    offered: Vec::new(),
    taken: 0,
    failed: 0,
    readings: 0,
    active: true,
    ended: 0,
    exhausted: Vec::new(),
    next: Ok(FIRST),
    other: Ok(OTHER),
};

#[derive(Clone, Copy)]
struct Trial<'r> {
    specs: &'r [Spec],
    script: &'r [Step],
    send: u64,
    gone_at: usize,
    within: usize,
    moves_at_pull: bool,
}

const QUIET: Trial<'static> = Trial {
    specs: &[],
    script: &[],
    send: FIRST,
    gone_at: usize::MAX,
    within: usize::MAX,
    moves_at_pull: false,
};

fn settled(trial: Trial<'_>) -> Result<Settled, String> {
    let mut ran = Err("premise: the scene ran".to_owned());
    scene(&PRINCIPALS, |mut scene| {
        ran = (|| {
            let token = token(&scene);
            let frames = frames_of(&scene, trial.specs)?;
            scene.owner.sessions.set_send(PeerId(0), trial.send);
            scene.owner.sessions.set_send(PeerId(1), OTHER);
            let readings = Rc::new(Cell::new(0));
            let moved = Rc::new(Cell::new(false));
            scene.owner.set_serving_clock(Box::new(Latching {
                inner: Box::new(ExpiringAt {
                    readings: Rc::new(Cell::new(0)),
                    within: trial.within,
                    moved: Rc::clone(&moved),
                }),
                control: scene.control.clone(),
                armed: Rc::new(Cell::new(Some((0, trial.gone_at)))),
                readings: Rc::clone(&readings),
            }));
            let failed = scene.owner.report.failed;
            if trial.gone_at == 0 {
                scene.control.set_gone();
            }
            let ended = scene.owner.sessions.report().exhausted_sessions;
            let mut transport = Scripted {
                crc: scene.owner.crc,
                rings: &scene.rings,
                endpoint: scene.owner.config.endpoint,
                script: trial.script.iter().copied().collect(),
                offered: Vec::new(),
                sequences: Vec::new(),
                taken: Vec::new(),
            };
            let mut headers = [[0u8; crate::net::datagram::HEADER_LEN]; SEND_ROUND];
            let owner = &mut scene.owner;
            let mut sender = Sender {
                volume: &owner.volume,
                token: Some(token),
                crc: owner.crc,
                ring: &owner.ring,
                sessions: &mut owner.sessions,
                endpoint: owner.config.endpoint,
                transport: &mut transport,
                headers: &mut headers,
                exhausted: &mut owner.exhausted,
                report: &mut owner.report,
                denied: None,
            };
            let pull = trial.moves_at_pull;
            let consumed = sender.send(&mut Whole(frames.into_iter().inspect(|_| moved.set(pull))));
            let offered = (transport.offered.iter().zip(&transport.sequences))
                .map(|(call, sequences)| {
                    (call.iter().zip(sequences))
                        .map(|(seen, sequence)| (seen.request, *sequence))
                        .collect()
                })
                .collect();
            let taken = transport.taken.len();
            Ok(Settled {
                consumed,
                offered,
                taken,
                failed: scene.owner.report.failed - failed,
                readings: readings.get(),
                active: scene.owner.sessions.active(PeerId(0)).is_some(),
                ended: scene.owner.sessions.report().exhausted_sessions - ended,
                exhausted: scene.owner.exhausted.clone(),
                next: scene.owner.sessions.next_sequence(PeerId(0)),
                other: scene.owner.sessions.next_sequence(PeerId(1)),
            })
        })();
    });
    ran
}

#[test]
fn a_round_settles_a_spent_session_with_its_consumed_prefix() {
    use Kind::{Data, Error, Parked};
    let errors = [Error, Error].map(on);
    let other = Spec {
        peer: 1,
        ..on(Parked)
    };
    let three = [on(Parked), on(Parked), other];
    let unencodable = Spec {
        status: Some(Status::UnknownOutcome),
        ..on(Error)
    };
    let triple = [Error, Error, Error].map(on);
    let failing = [unencodable, on(Data)];
    let pair = [on(Data), on(Parked)];
    let behind = [other, on(Parked), on(Parked)];
    let inherited = [other, on(Error)];
    let refused = Spec {
        peer: 1,
        ..on(Error)
    };
    let unencoded = [refused, unencodable];
    let put_error = [on(Kind::PutError)];
    let regained = [unencodable, on(Parked), other];
    let withdrawn = [Data, Parked, Error].map(on);
    let holed = [on(Parked), on(Parked), other, other];
    let ahead = [Parked, Error, Error].map(on);
    let dense = [on(Error); SEND_ROUND + 1];
    let whole_round = (1..=SEND_ROUND as u64)
        .map(|request| (request, FIRST + request - 1))
        .collect();
    let late = Trial {
        specs: &errors,
        send: LAST,
        gone_at: 1,
        ..QUIET
    };
    let ended = || Settled {
        active: false,
        ended: 1,
        exhausted: vec![PeerId(0)],
        next: Err(SessionReject::Mismatch),
        ..UNTOUCHED
    };
    let rows: Vec<(&str, Trial<'_>, Settled)> = vec![
        (
            "two ERRORs at the last sequence, the loss latched at the call's own reading, and a transport that \
             takes what the repeated call offers: the first ERROR leaves under the last sequence and the session \
             ends once, behind that offer",
            late,
            Settled {
                consumed: 2,
                offered: vec![vec![(1, LAST)]],
                taken: 1,
                readings: 2,
                ..ended()
            },
        ),
        (
            "the same two ERRORs and a transport that takes none: the first ERROR was offered under the last \
             sequence, which shows the session's state at that offer, since the calls of the row above are the \
             same up to the transport's answer: the session is active, no peer is recorded exhausted, and both \
             frames stay with the caller",
            Trial {
                script: &[Step::Take(0)],
                ..late
            },
            Settled {
                offered: vec![vec![(1, LAST)]],
                readings: 2,
                next: Err(SessionReject::Exhausted),
                ..UNTOUCHED
            },
        ),
        (
            "the same two ERRORs and the repeated admission denied: nothing was offered, the session stands as \
             it stood ahead of the staging with the last sequence free and no peer recorded exhausted, and both \
             frames stay with the caller",
            Trial { within: 1, ..late },
            Settled {
                readings: 2,
                next: Ok(LAST),
                ..UNTOUCHED
            },
        ),
        (
            "a peer with two sequences left and three ERRORs, the first two offered, a failed datagram and the \
             retry's admission denied: the failed datagram alone is settled, the second keeps the sequence its \
             offer took, and the session stands until a round settles the frame that found no sequence",
            Trial {
                specs: &triple,
                script: &[Step::Fail],
                send: LAST - 1,
                within: 1,
                ..QUIET
            },
            Settled {
                consumed: 1,
                offered: vec![vec![(1, LAST - 1), (2, LAST)]],
                failed: 1,
                readings: 2,
                next: Err(SessionReject::Exhausted),
                ..UNTOUCHED
            },
        ),
        (
            "two ERRORs of a session whose cursor stands at its end: the session ends once and its peer is \
             recorded once",
            Trial {
                specs: &errors,
                send: u64::MAX,
                ..QUIET
            },
            Settled {
                consumed: 2,
                readings: 0,
                ..ended()
            },
        ),
        (
            "no loss: a frame whose encoding fails gives its sequence back, and the frame of its peer behind it leaves under that sequence",
            Trial {
                specs: &failing,
                ..QUIET
            },
            Settled {
                consumed: 2,
                offered: vec![vec![(2, FIRST)]],
                taken: 1,
                failed: 1,
                readings: 1,
                next: Ok(FIRST + 1),
                ..UNTOUCHED
            },
        ),
        (
            "a frame whose encoding fails, a frame of its peer behind it, then a denied first call: the \
             session's next sequence stands where it stood ahead of the staging, and both frames stay with \
             the caller",
            Trial {
                specs: &failing,
                within: 0,
                ..QUIET
            },
            Settled {
                failed: 1,
                readings: 1,
                ..UNTOUCHED
            },
        ),
        (
            "a window that ends as the frame iterator yields a frame: nothing is offered, the session's \
             next sequence stands where it stood, and both frames stay with the caller",
            Trial {
                specs: &pair,
                moves_at_pull: true,
                ..QUIET
            },
            Settled {
                readings: 1,
                ..UNTOUCHED
            },
        ),
        (
            "no loss: a frame at the last sequence, a second frame of its peer and another peer's frame, and a \
             take of one: the round offers the first and the third, returns the third's pull position, and ends \
             the first peer's session, whose frame without a sequence lies inside the consumed count",
            Trial {
                specs: &three,
                script: &[Step::Take(1)],
                send: LAST,
                ..QUIET
            },
            Settled {
                consumed: 2,
                offered: vec![vec![(1, LAST), (3, OTHER)]],
                taken: 1,
                readings: 1,
                other: Ok(OTHER + 1),
                ..ended()
            },
        ),
        (
            "no loss: the same three frames and a denied first call: the round settles none of the three and \
             the session stands as it stood",
            Trial {
                specs: &three,
                send: LAST,
                within: 0,
                ..QUIET
            },
            Settled {
                readings: 1,
                next: Ok(LAST),
                ..UNTOUCHED
            },
        ),
        (
            "no loss: the same three frames, a failed datagram and the retry's admission denied: the call \
             offered the first and the third and its failure is charged to the first, which alone is settled; \
             the second, which found no sequence and was never offered, stays with the caller behind it, so \
             its session stands at its spent cursor, and the third keeps the sequence its offer took",
            Trial {
                specs: &three,
                script: &[Step::Fail],
                send: LAST,
                within: 1,
                ..QUIET
            },
            Settled {
                consumed: 1,
                offered: vec![vec![(1, LAST), (3, OTHER)]],
                failed: 1,
                readings: 2,
                next: Err(SessionReject::Exhausted),
                other: Ok(OTHER + 1),
                ..UNTOUCHED
            },
        ),
        (
            "no loss: a frame at the last sequence, a second frame of its peer and two of another peer, two \
             failed datagrams and the third call's admission denied: the failures are charged to the first \
             frame and the third, and the frames through the third are settled; the second, which found no \
             sequence and was never offered, lies ahead of the last datagram charged and is settled with \
             them, so its session ends, and the fourth stays with the caller under the sequence its offers took",
            Trial {
                specs: &holed,
                script: &[Step::Fail, Step::Fail],
                send: LAST,
                within: 2,
                ..QUIET
            },
            Settled {
                consumed: 3,
                offered: vec![
                    vec![(1, LAST), (3, OTHER), (4, OTHER + 1)],
                    vec![(3, OTHER), (4, OTHER + 1)],
                ],
                failed: 2,
                readings: 3,
                other: Ok(OTHER + 2),
                ..ended()
            },
        ),
        (
            "a PARKED and two ERRORs of a peer with two sequences left, the loss latched ahead of the round, \
             a failed datagram and the retry's admission denied: the PARKED is withheld for the loss \
             and takes no sequence, the call offers the two ERRORs under the last two and its failure is \
             charged to the first of them, and the frames through that ERROR are settled, the PARKED ahead of \
             it among them; a frame withheld for the loss alone ends no session, so the session stands at its \
             spent cursor, and the second ERROR stays with the caller under the sequence its offer took",
            Trial {
                specs: &ahead,
                script: &[Step::Fail],
                send: LAST - 1,
                gone_at: 0,
                within: 1,
                ..QUIET
            },
            Settled {
                consumed: 2,
                offered: vec![vec![(2, LAST - 1), (3, LAST)]],
                failed: 1,
                readings: 2,
                next: Err(SessionReject::Exhausted),
                ..UNTOUCHED
            },
        ),
        (
            "no loss: one round's frames of one peer and one frame more, the first round taken whole and \
             the next round's first call denied: the frames of the round the transport took are \
             settled and the frame behind them stays with the caller",
            Trial {
                specs: &dense,
                within: 1,
                ..QUIET
            },
            Settled {
                consumed: SEND_ROUND,
                offered: vec![whole_round],
                taken: SEND_ROUND,
                readings: 2,
                next: Ok(FIRST + SEND_ROUND as u64),
                ..UNTOUCHED
            },
        ),
        (
            "no loss: another peer's frame, a frame at the last sequence and a second frame of its peer, and a \
             take of one: the frame that took the last sequence stays with the caller, so its session stays \
             active though a frame of its peer found no sequence",
            Trial {
                specs: &behind,
                script: &[Step::Take(1)],
                send: LAST,
                ..QUIET
            },
            Settled {
                consumed: 1,
                offered: vec![vec![(1, OTHER), (2, LAST)]],
                taken: 1,
                readings: 1,
                next: Err(SessionReject::Exhausted),
                other: Ok(OTHER + 1),
                ..UNTOUCHED
            },
        ),
        (
            "a closed transport: the round charges a failure to each frame it offered, counts them as sent, \
             and their session keeps the sequences they took",
            Trial {
                specs: &pair,
                script: &[Step::Close],
                ..QUIET
            },
            Settled {
                consumed: 2,
                offered: vec![vec![(1, FIRST), (2, FIRST + 1)]],
                failed: 2,
                readings: 1,
                next: Ok(FIRST + 2),
                ..UNTOUCHED
            },
        ),
        (
            "control: a session whose cursor stood at its end ahead of the round ends where a frame of its \
             peer finds no sequence, and the other peer's frame leaves",
            Trial {
                specs: &inherited,
                send: u64::MAX,
                ..QUIET
            },
            Settled {
                consumed: 2,
                offered: vec![vec![(1, OTHER)]],
                taken: 1,
                readings: 1,
                other: Ok(OTHER + 1),
                ..ended()
            },
        ),
        (
            "the same round and a denied first call: the other peer's sequence goes back, no frame is \
             settled, and the session whose cursor stood at its end ahead of the round stands until a round \
             settles its frame",
            Trial {
                specs: &inherited,
                send: u64::MAX,
                within: 0,
                ..QUIET
            },
            Settled {
                readings: 1,
                next: Err(SessionReject::Exhausted),
                ..UNTOUCHED
            },
        ),
        (
            "another peer's ERROR and an ERROR that cannot be encoded for a session whose cursor stood at \
             its end, the loss latched at the call's own reading: the other peer's ERROR leaves under the \
             sequence it gave back and took again, and the session at its end cursor ends",
            Trial {
                specs: &unencoded,
                send: u64::MAX,
                gone_at: 1,
                ..QUIET
            },
            Settled {
                consumed: 2,
                offered: vec![vec![(1, OTHER)]],
                taken: 1,
                readings: 2,
                other: Ok(OTHER + 1),
                ..ended()
            },
        ),
        (
            "a PUT ERROR alone, the loss latched at the call's own reading: it leaves under the sequence it \
             gave back and took again",
            Trial {
                specs: &put_error,
                gone_at: 1,
                ..QUIET
            },
            Settled {
                consumed: 1,
                offered: vec![vec![(1, FIRST)]],
                taken: 1,
                readings: 2,
                next: Ok(FIRST + 1),
                ..UNTOUCHED
            },
        ),
        (
            "a DATA frame, a PARKED and an ERROR of one peer, the loss latched at the call's own reading: all \
             three sequences go back, and the ERROR leaves under the first of them",
            Trial {
                specs: &withdrawn,
                gone_at: 1,
                ..QUIET
            },
            Settled {
                consumed: 3,
                offered: vec![vec![(3, FIRST)]],
                taken: 1,
                readings: 2,
                next: Ok(FIRST + 1),
                ..UNTOUCHED
            },
        ),
        (
            "a closed transport behind a peer's last two sequences and a third ERROR: both offered frames \
             are charged, all three count as sent, and the session ends once",
            Trial {
                specs: &triple,
                script: &[Step::Close],
                send: LAST - 1,
                ..QUIET
            },
            Settled {
                consumed: 3,
                offered: vec![vec![(1, LAST - 1), (2, LAST)]],
                failed: 2,
                readings: 1,
                ..ended()
            },
        ),
        (
            "an offer that the transport takes none of keeps both sequences: no later step of the round \
             lowers the cursor",
            Trial {
                specs: &pair,
                script: &[Step::Take(0)],
                ..QUIET
            },
            Settled {
                offered: vec![vec![(1, FIRST), (2, FIRST + 1)]],
                readings: 1,
                next: Ok(FIRST + 2),
                ..UNTOUCHED
            },
        ),
        (
            "an offer, a failed datagram and a loss latched at the retry's own reading: the retry offers \
             nothing and both sequences stay taken",
            Trial {
                specs: &pair,
                script: &[Step::Fail],
                gone_at: 2,
                ..QUIET
            },
            Settled {
                consumed: 2,
                offered: vec![vec![(1, FIRST), (2, FIRST + 1)]],
                failed: 1,
                readings: 2,
                next: Ok(FIRST + 2),
                ..UNTOUCHED
            },
        ),
        (
            "a frame that cannot be encoded at the last sequence, a second frame of its peer, another peer's \
             frame and a take of none: the second frame takes the sequence the first gave back, so the send \
             returns its position",
            Trial {
                specs: &regained,
                script: &[Step::Take(0)],
                send: LAST,
                ..QUIET
            },
            Settled {
                consumed: 1,
                offered: vec![vec![(2, LAST), (3, OTHER)]],
                failed: 1,
                readings: 1,
                next: Err(SessionReject::Exhausted),
                other: Ok(OTHER + 1),
                ..UNTOUCHED
            },
        ),
        (
            "a batch whose upper bound is zero: the send returns zero behind no serving-clock reading",
            QUIET,
            UNTOUCHED,
        ),
    ];
    let departures: Vec<String> = (rows.into_iter())
        .filter_map(|(row, trial, expected)| {
            let found = settled(trial);
            (found.as_ref() != Ok(&expected)).then(|| format!("{row}: {found:?}"))
        })
        .collect();
    assert!(departures.is_empty(), "{departures:#?}");
    let restaged = run_from(&put_error, &[], Latch::AtReading(1), Some(FIRST));
    assert_eq!(
        restaged.map(|sent| (
            sent.offered,
            sent.sequences,
            sent.taken.len(),
            sent.readings
        )),
        Ok((vec![numbered(&put_error, &[1])], vec![vec![FIRST]], 1, 2)),
        "a PUT ERROR restaged behind a late loss leaves as its peer's PUT ERROR with its request and status"
    );
}

#[test]
fn a_session_ends_only_at_a_spent_cursor_and_takes_back_only_its_newest_sequence() {
    scene(&PRINCIPALS, |mut scene| {
        let peer = PeerId(0);
        let sessions = &mut scene.owner.sessions;
        let ended = sessions.report().exhausted_sessions;
        sessions.set_send(peer, FIRST);
        assert!(
            !sessions.end_spent(peer) && sessions.active(peer).is_some(),
            "a session with a sequence left stays active"
        );
        assert_eq!(sessions.take_sequence(peer), Ok(FIRST));
        sessions.give_back(peer, FIRST + 5);
        assert_eq!(
            sessions.take_sequence(peer),
            Ok(FIRST + 1),
            "a sequence above the cursor leaves the cursor where it stands"
        );
        sessions.give_back(peer, FIRST + 1);
        sessions.give_back(peer, FIRST);
        assert_eq!(
            sessions.take_sequence(peer),
            Ok(FIRST),
            "the caller took two sequences, offered neither and gives them back newest first: the lower becomes the next one"
        );
        assert_eq!(sessions.take_sequence(peer), Ok(FIRST + 1));
        sessions.give_back(peer, FIRST);
        assert_eq!(
            [sessions.take_sequence(peer), sessions.take_sequence(peer)],
            [Ok(FIRST + 2), Ok(FIRST + 3)],
            "the caller took two sequences, offered the higher and gives back the lower: the cursor stays, so no later take hands out the offered sequence again"
        );
        sessions.set_send(peer, LAST);
        assert_eq!(sessions.take_sequence(peer), Ok(LAST));
        sessions.give_back(peer, LAST);
        assert_eq!(
            sessions.take_sequence(peer),
            Ok(LAST),
            "the last usable sequence, given back, is the next one"
        );
        assert_eq!(sessions.take_sequence(peer), Err(SessionReject::Exhausted));
        assert!(
            sessions.active(peer).is_some(),
            "a take that finds no sequence leaves the session active"
        );
        assert!(sessions.end_spent(peer) && sessions.active(peer).is_none());
        assert!(!sessions.end_spent(peer), "a session ends once");
        sessions.give_back(peer, FIRST);
        assert_eq!(
            (
                sessions.take_sequence(peer),
                sessions.report().exhausted_sessions - ended
            ),
            (Err(SessionReject::Mismatch), 1),
            "an ended session takes no sequence back and is counted once"
        );
    });
}

/// The next send sequence of `peer`'s session at the owner, read by a take that goes straight back.
fn next_send(c: &mut Composed<'_>, peer: PeerId) -> Result<u64, SessionReject> {
    let next = c.owner.sessions.take_sequence(peer);
    if let Ok(sequence) = next {
        c.owner.sessions.give_back(peer, sequence);
    }
    next
}

/// The send sequence of each frame of `kind` toward the client's station among `chains`, in their order.
fn sequences_toward_the_client(chains: &[Vec<u8>], kind: Kind) -> Vec<u64> {
    (chains.iter().map(|chain| sent_to(chain)))
        .filter(|(station, frame)| *station == PEER.ip && frame.kind == kind)
        .map(|(_, frame)| frame.sequence)
        .collect()
}

/// The one exception to the rule that a frame the transport was offered keeps its send sequence: an offer the
/// transport refused as recovery due, which it did not post. The owner transmits through the burst logic on a
/// mock port, as in `net::composed_uncertain_reply_tests`. The client's GET of a key the owner does not hold
/// leaves one ERROR staged while the port takes no chain, and the client's session is then set at its last send
/// sequence. A second peer's HELLO reaches the owner, and its CHALLENGE, which a turn sends ahead of its data
/// round, meets the uncertain post. The data round of that turn stages the ERROR under the last sequence, and the
/// transport refuses it as recovery due: the sequence goes back to the session and no send counts failed. Behind
/// the recovery the ERROR leaves once, under that last sequence, and the session is still active. The case reads
/// what left two polls behind the uncertain turn, so it holds whether the poll whose reclaim ran the recovery
/// sends or the one behind it does. It rejects a round that leaves the refused frame's sequence spent: the next
/// staging of the ERROR then finds none, the round counts the ERROR consumed unsent and the session ends.
#[test]
fn an_error_refused_as_recovery_due_at_the_last_send_sequence_leaves_under_it_behind_the_recovery()
{
    let storage = storage(8);
    let mut c = composed_among(&storage, &[], |_| {}, &PAIR);
    let peer = PeerId(0);
    c.port().accept = 0;
    let offers = watch_offers(&mut c);
    let asked = (c.client)
        .get(key(9), 0, 1 << 20, c.turn * 100, 30_000_000)
        .is_ok();
    let refusal = |offers: &Offers| {
        let offers = offers.borrow();
        let error = |last: &Vec<(Kind, u64, u32)>| last.iter().any(|frame| frame.0 == Kind::Error);
        offers.last().is_some_and(error)
    };
    let staged = asked && c.turns_until(40, |_| refusal(&offers));
    let second = second_hello();
    let before = (
        c.owner.report(),
        c.owner.sessions.report().exhausted_sessions,
    );
    c.owner.sessions.set_send(peer, LAST);
    c.arrive_from(&SECOND, &second);
    arm(&mut c);
    c.turn();
    let (station, kept) = set_aside(&mut c);
    let quarantined = c.owner.transport().report().quarantined;
    let refused = (
        next_send(&mut c, peer),
        c.owner.report().failed - before.0.failed,
    );
    open(&mut c);
    c.tap();
    c.turns(2);
    let left = sequences_toward_the_client(&c.tapped_chains(), Kind::Error);
    let after = (
        c.owner.sessions.active(peer).is_some(),
        c.owner.sessions.report().exhausted_sessions - before.1,
        c.owner.report().failed - before.0.failed,
        recovered(&c),
    );
    drop(c);
    drop(storage);

    assert!(
        staged,
        "premise: the owner offered the GET's ERROR while the port took no chain"
    );
    assert_eq!(
        (quarantined, station, kept.kind),
        (1, SECOND.ip, Kind::Challenge),
        "premise: the uncertain post set the second peer's CHALLENGE aside"
    );
    assert_eq!(
        refused,
        (Ok(LAST), 0),
        "behind the refusal the session's next send sequence is its last one again, and no send counts failed"
    );
    assert_eq!(
        left,
        [LAST],
        "behind the recovery the ERROR leaves once, under the last send sequence"
    );
    assert_eq!(
        after,
        (true, 0, 0, (1, 1, Link::Up)),
        "the session is active, none ended by exhaustion, no send failed and one recovery left the link up"
    );
}

/// What one poll of a round's frames over the scripted transport comes to: the count the send returns, each
/// call's offers as (request, sequence), the requests taken, the sends counted failed and whether the session is
/// active behind it.
type Polled = (usize, Vec<Vec<(u64, u64)>>, Vec<u64>, u64, bool);

fn polled(sent: &Sent) -> Polled {
    let call = |(call, sequences): (&Vec<Seen>, &Vec<u64>)| {
        let offers = call.iter().zip(sequences);
        offers
            .map(|(seen, sequence)| (seen.request, *sequence))
            .collect()
    };
    let offers = sent.offered.iter().zip(&sent.sequences).map(call);
    let taken = sent.taken.iter().map(|seen| seen.request).collect();
    (
        sent.consumed,
        offers.collect(),
        taken,
        sent.failed,
        sent.active,
    )
}

#[test]
fn a_first_call_refused_as_recovery_due_gives_its_sequences_back_and_a_retry_so_refused_gives_none()
{
    let trio = [Kind::Error, Kind::Parked, Kind::Error].map(on);
    let both = vec![(1, LAST - 1), (2, LAST)];
    let two_polls = |script: &[Step]| {
        run_two_polls(&trio, script, Latch::Unlatched, LAST - 1)
            .map(|(first, second)| (polled(&first), polled(&second)))
    };
    assert_eq!(
        two_polls(&[Step::Due]),
        Ok((
            (0, vec![both.clone()], vec![], 0, true),
            (3, vec![both.clone()], vec![1, 2], 0, false),
        )),
        "a first call refused as recovery due returns no frame as consumed and counts none failed, and the \
         next poll offers the two frames under the same sequences: (first poll, second poll)"
    );
    assert_eq!(
        two_polls(&[Step::Fail, Step::Due]),
        Ok((
            (1, vec![both.clone(), vec![(2, LAST)]], vec![], 1, true),
            (2, vec![], vec![], 0, false),
        )),
        "behind a failed call the PARKED keeps the sequence that call offered it under, so the next poll's \
         staging finds none and ends the session: (first poll, second poll)"
    );
}

/// A PROBE of the client's active session about the owner's shard, sealed under the client's key and numbered
/// by the client's own session, which names no tenure above the owner's: the question a bound WRONG OWNER
/// answers.
fn probe_of_the_client(c: &mut Composed<'_>) -> Vec<u8> {
    let peer = PeerId(0);
    let token = (c.owner.volume.serving_token()).expect("premise: the owner serves");
    let body = query_body(Kind::Probe, token.shard, None);
    let session = c
        .owner
        .sessions
        .active(peer)
        .zip(c.owner.sessions.nonces(peer));
    let (admitted, (owner_nonce, client_nonce)) =
        session.expect("premise: the client's session is active at the owner");
    let sequence = c.client.sessions_mut().next_sequence(peer);
    let question = Header {
        datagram_len: body.len() as u32,
        principal: PRINCIPALS[0],
        key_epoch: c.owner.ring.epoch(),
        owner_nonce,
        client_nonce,
        sequence: sequence.expect("premise: the client's session has a send sequence"),
        epoch: admitted.epoch,
        ..header(Kind::Probe, 0, [0; 32])
    };
    let mut encoded = [0; HEADER_LEN];
    encode(c.owner.crc, &question, [&body, &[]], &mut encoded).unwrap();
    let budget = &mut EngineBudget::new(1 << 20);
    let ring = KeyRing::load(&PRINCIPALS[..1], &entries()[..1], 1, budget).unwrap();
    let outbound = (c.owner.config.endpoint, Direction::ClientToOwner);
    let mut digest = [0; 16];
    let input = ring.mac_input(peer, &encoded, [&body, &[]], outbound, &mut digest);
    let tag = ring.tag(peer, &input.unwrap()).unwrap();
    seal(&mut encoded, tag);
    let mut datagram = encoded.to_vec();
    datagram.extend_from_slice(&body);
    datagram
}

/// How the transport leaves a bound claim reply with its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Untaken {
    /// The transport refuses the reply as recovery due, behind the uncertain post of a second peer's CHALLENGE.
    RecoveryDue,
    /// The port takes no chain, so the transport takes none of the send and reports no error.
    NoRoom,
}

/// What a bound claim reply at its session's last send sequence comes to.
#[derive(Debug, PartialEq, Eq)]
struct Reclaimed {
    /// Whether the turn of the untaken reply visited the bootstrap replies ahead of the ownership replies, the
    /// station and the kind of the chain the uncertain post set aside, and whether the bound WRONG OWNER stands
    /// queued again behind that turn.
    premises: (bool, Option<([u8; 4], Kind)>, bool),
    /// Behind that turn: the session's next send sequence, and the sends the owner counted failed and sent in it.
    untaken: (Result<u64, SessionReject>, u64, u64),
    /// The send sequence of each WRONG OWNER that left toward the client in the two polls behind that turn.
    left: Vec<u64>,
    /// Behind those polls: whether the session is active, the sessions ended by exhaustion, the sends counted
    /// failed and whether an ownership reply still waits.
    after: (bool, u64, u64, bool),
}

/// The client's PROBE reaches the owner in a turn that visits the bootstrap replies first, with the client's
/// session at its last send sequence, and the transport leaves the bound WRONG OWNER that answers it with the
/// owner as `untaken` says. Two further polls follow with the port open.
fn bound_reply_untaken_at_the_last_sequence(untaken: Untaken) -> Reclaimed {
    let storage = storage(8);
    let mut c = composed_among(&storage, &[], |_| {}, &PAIR);
    let peer = PeerId(0);
    // A batch gives the ownership replies the first visit every other turn.
    if !c.owner.ownership_leads {
        c.turn();
    }
    let probe = probe_of_the_client(&mut c);
    let second = second_hello();
    let before = (
        c.owner.report(),
        c.owner.sessions.report().exhausted_sessions,
    );
    c.owner.sessions.set_send(peer, LAST);
    c.arrive_from(&PEER, &probe);
    match untaken {
        Untaken::RecoveryDue => {
            c.arrive_from(&SECOND, &second);
            arm(&mut c);
        }
        Untaken::NoRoom => c.port().accept = 0,
    }
    c.turn();
    let aside = (untaken == Untaken::RecoveryDue).then(|| {
        let (station, kept) = set_aside(&mut c);
        (station, kept.kind)
    });
    let queued = matches!(
        c.owner.ownership[0],
        Some((reply, Some(_))) if reply.kind == Kind::WrongOwner
    );
    let premises = (!c.owner.ownership_leads, aside, queued);
    let report = c.owner.report();
    let untaken = (
        next_send(&mut c, peer),
        report.failed - before.0.failed,
        report.sent - before.0.sent,
    );
    open(&mut c);
    c.tap();
    c.turns(2);
    let left = sequences_toward_the_client(&c.tapped_chains(), Kind::WrongOwner);
    let after = (
        c.owner.sessions.active(peer).is_some(),
        c.owner.sessions.report().exhausted_sessions - before.1,
        c.owner.report().failed - before.0.failed,
        c.owner.ownership[0].is_some(),
    );
    drop(c);
    drop(storage);
    Reclaimed {
        premises,
        untaken,
        left,
        after,
    }
}

/// A bound claim reply takes its send sequence ahead of its send. Where the transport refuses that send as
/// recovery due, which it did not post, the reply returns to its queue and its sequence to its session: behind
/// the recovery the WRONG OWNER leaves once, under the session's last send sequence, and the session is still
/// active. The case reads what left two polls behind the refusal, so it holds whether the poll whose reclaim ran
/// the recovery sends or the one behind it does. It rejects an owner that queues the refused reply again with
/// its sequence spent: the retry then finds none and retires the peer with the reply unsent.
#[test]
fn a_bound_claim_reply_refused_as_recovery_due_at_the_last_send_sequence_leaves_under_it_behind_the_recovery()
 {
    assert_eq!(
        bound_reply_untaken_at_the_last_sequence(Untaken::RecoveryDue),
        Reclaimed {
            premises: (true, Some((SECOND.ip, Kind::Challenge)), true),
            untaken: (Ok(LAST), 0, 1),
            left: vec![LAST],
            after: (true, 0, 0, false),
        },
        "the CHALLENGE alone counts sent in the turn of the refusal, the reply's sequence is the session's next \
         one again, and behind the recovery the reply leaves once under it with the session active"
    );
}

/// The control of the case above, the standing rule: a bound claim reply of which the transport takes none and
/// reports no error returns to its queue with its send sequence spent, so at the session's last sequence the
/// retry finds none and retires the peer with the reply unsent. It rejects an owner that gives the sequence back
/// behind every send the transport did not take.
#[test]
fn a_bound_claim_reply_the_transport_takes_none_of_at_the_last_send_sequence_keeps_it_spent() {
    assert_eq!(
        bound_reply_untaken_at_the_last_sequence(Untaken::NoRoom),
        Reclaimed {
            premises: (true, None, true),
            untaken: (Err(SessionReject::Exhausted), 0, 0),
            left: Vec::new(),
            after: (false, 1, 0, false),
        },
        "the reply's sequence stays spent behind the send, and the retry ends the session by exhaustion with \
         no WRONG OWNER sent"
    );
}

/// The frame of peer 0 that the transport refuses as recovery due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    /// The bound WRONG OWNER that answers peer 0's PROBE, the first send of its batch.
    Reply,
    /// The ERROR of peer 0's GET of a key the owner does not hold, the one frame of its batch's data round.
    Data,
}

/// What three batches come to, the first of which offers a frame of peer 0 that the transport refuses as recovery
/// due. Each reading between two batches changes nothing: the send cursor is read by a copy, with no take.
#[derive(Debug, PartialEq, Eq)]
struct Competed {
    /// The batch of the refusal: its transport calls, and behind it peer 0's send cursor and the sends counted
    /// failed.
    refusal: (Vec<Call>, Option<u64>, u64),
    /// The batch behind the recovery: its transport calls, and behind it peer 0's send cursor, which stands at
    /// `u64::MAX` where the session has no sequence left.
    competing: (Vec<Call>, Option<u64>),
    /// Ahead of the third batch: whether peer 0's session is active, the sessions ended by exhaustion, and
    /// whether an ownership reply waits for peer 0.
    waiting: (bool, u64, bool),
    /// The transport calls of the third batch, in which the refused frame's retry reaches its sequence take.
    retry: Vec<Call>,
    /// Each frame that left toward peer 0 in the second and the third batch, as its kind, request and send
    /// sequence.
    left: Vec<(Kind, u64, u64)>,
    /// Behind the third batch, as ahead of it: whether peer 0's session is active, the sessions ended by
    /// exhaustion, and whether an ownership reply waits for peer 0.
    after: (bool, u64, bool),
}

/// Three batches of the scene's owner at a batch of two, with peer 0's session at its last send sequence. The
/// transport refuses the one call of the first batch, which offers `refused`, as recovery due. Ahead of the second
/// batch the recovery ran, a CHALLENGE waits for peer 1, and peer 0 sends a GET under the request `outside`, whose
/// slot lies outside its session's two, so the owner refuses it into peer 0's reply ring.
fn competed(refused: Refused, outside: u64) -> Result<Competed, String> {
    let mut ran = Err("premise: the scene ran".to_owned());
    let config = OwnerConfig {
        batch: 2,
        ..crate::net::owner_tests::OWNER
    };
    crate::net::put_tests::scene_with(config, &[], |mut scene| {
        ran = (|| {
            let (peer, now) = (PeerId(0), scene.turn * 100);
            match refused {
                Refused::Reply => {
                    install_view(&mut scene);
                    let body = query_body(Kind::Probe, token(&scene).shard, None);
                    let header = session_header(&mut scene, 0, Kind::Probe, body.len());
                    scene.inject_edited(0, &header, &body, |_| {});
                }
                Refused::Data => {
                    let get = scene.get(0, 7, 99);
                    scene.inject(0, &get);
                }
            }
            scene.nets[0].borrow_mut().advance(scene.turn);
            scene.owner.receive_batch(now);
            let bound = matches!(
                scene.owner.ownership[0],
                Some((reply, Some(_))) if reply.kind == Kind::WrongOwner
            );
            if bound != (refused == Refused::Reply) {
                return Err(format!(
                    "premise: a bound WRONG OWNER waits for peer 0 in the reply's row alone: {bound}"
                ));
            }
            let _ = scene.sent(0);
            let ended = scene.owner.sessions.report().exhausted_sessions;
            let failed = scene.owner.report.failed;
            scene.owner.sessions.set_send(peer, LAST);
            // The ownership reply leads the batch of the refusal, so the bootstrap replies lead the batch behind it.
            scene.owner.ownership_leads = false;
            scene.owner.transport.due_behind = Some(0);
            let standing = |scene: &mut Scene<'_, '_>| {
                (
                    scene.owner.sessions.active(peer).is_some(),
                    scene.owner.sessions.report().exhausted_sessions - ended,
                    scene.owner.ownership[0].is_some(),
                )
            };
            let refusal = (
                calls_of_a_batch(&mut scene),
                scene.owner.sessions.send_cursor(peer).copied(),
                scene.owner.report.failed - failed,
            );
            // The recovery, which a transport runs in the reclaim of its next turn.
            scene.owner.transport.due_behind = None;
            let challenge = bootstrap_of(&scene, PeerId(1), Kind::Challenge)?;
            if !scene.owner.reply(challenge) {
                return Err("premise: the owner queues the CHALLENGE of peer 1".into());
            }
            let get = scene.get(0, outside, 99);
            scene.inject(0, &get);
            scene.nets[0].borrow_mut().advance(scene.turn);
            scene.owner.receive_batch(now);
            let competing = (
                calls_of_a_batch(&mut scene),
                scene.owner.sessions.send_cursor(peer).copied(),
            );
            let waiting = standing(&mut scene);
            let retry = calls_of_a_batch(&mut scene);
            let left = (scene.sent(0).iter())
                .map(|header| (header.kind, header.request, header.sequence))
                .collect();
            let after = standing(&mut scene);
            Ok(Competed {
                refusal,
                competing,
                waiting,
                retry,
                left,
                after,
            })
        })();
    });
    ran
}

/// The give-back behind a refusal as recovery due reserves nothing: the returned sequence is the session's next
/// one again, for whichever frame of the session takes a sequence first. Where that frame is another than the
/// refused frame's retry, at the session's last sequence, the retry finds none and is retired unsent. The record
/// `owner-and-lane-grants-read-the-latched-device-loss` states the rule. A bound claim reply "that the transport
/// refuses as recovery due gives it back before the reply returns to its queue and reserves nothing for the
/// reply". The sequences of a data round's refused first call go back to their sessions, "so a later poll behind
/// the recovery that stages those frames again in their order, before any other take or give-back of a sequence
/// in their sessions, stages them under the same sequences". And "at the last sequence a retry that reaches its
/// sequence take in that session finds none and retires the peer", as "a session with no sequence left ends
/// once, where the round counts as consumed a frame of its peer that found none".
///
/// Each row runs three batches of an owner whose batch of two gives a turn one control credit, with peer 0's
/// session at its last send sequence, `LAST`. The sequence each frame takes follows from those sentences:
///
/// - First batch. The refused frame, the bound WRONG OWNER that answers peer 0's PROBE in one row and the ERROR of
///   its GET of a key the owner does not hold in the other, takes `LAST` ahead of its one transport call. The
///   transport refuses the call as recovery due, so `LAST` goes back: it is the session's next send sequence
///   again, and no send counts failed. The case reads the cursor behind the batch, at `LAST`, and the call's
///   peer, kind, length and answer. The transport's log holds no header, so the sequence that the refused
///   offer carried is not read: a frame that took no sequence, or another one, and gave back what it took
///   leaves the same cursor.
/// - Second batch, behind the recovery. The bootstrap replies lead it, and the CHALLENGE that waits for peer 1
///   spends the control credit: a CHALLENGE carries the sequence it echoes and takes none of a session, and the
///   WRONG OWNER's retry waits a turn for a credit. The data round has the batch's other send. It stages the reply
///   rings ahead of the requests, so the ERROR of peer 0's second GET, which the owner refused into the ring,
///   takes `LAST` and leaves under it. The session stays active with no sequence left: the case reads, ahead of
///   the third batch and by no take, the cursor at `u64::MAX`, the session active with none ended by
///   exhaustion, and, in the reply's row, the WRONG OWNER's retry waiting as peer 0's ownership reply. The
///   first GET's ERROR, which waits in the other row, is not read: the case has no count of a peer's waiting
///   request frames.
/// - Third batch. The retry reaches its sequence take, the WRONG OWNER in the ownership visit that leads this
///   batch and the first GET's ERROR in the data round, and finds none: the transport is offered nothing, the
///   session ends by exhaustion, once, and the peer is retired with the refused frame unsent.
///
/// The rows reject an owner that reserves the returned sequence for the refused frame's retry, under which the
/// retry leaves under `LAST` and the second GET's ERROR does not, and one that sends the retry of a session that
/// has no sequence left for it. The readings between the batches take no sequence, so a session that ends
/// ahead of the third batch is not the case's own doing, and the reading ahead of that batch refuses it.
#[test]
fn a_frame_refused_as_recovery_due_reserves_no_send_sequence_and_its_retry_behind_a_competing_frame_is_retired_unsent()
 {
    let outside = request(2, 1);
    let rows = [
        (Refused::Reply, Kind::WrongOwner, (true, 0, true)),
        (Refused::Data, Kind::Error, (true, 0, false)),
    ];
    let departures: Vec<String> = (rows.into_iter())
        .filter_map(|(refused, kind, waiting)| {
            let expected = Competed {
                refusal: (vec![(0, Some(kind), 1, Answered::Due)], Some(LAST), 0),
                competing: (
                    vec![
                        (1, Some(Kind::Challenge), 1, Answered::Took(1)),
                        (0, Some(Kind::Error), 1, Answered::Took(1)),
                    ],
                    Some(u64::MAX),
                ),
                waiting,
                retry: Vec::new(),
                left: vec![(Kind::Error, outside, LAST)],
                after: (false, 1, false),
            };
            let found = competed(refused, outside);
            (found.as_ref() != Ok(&expected)).then(|| {
                format!(
                    "{refused:?}: the refused frame gives the last sequence back, the second GET's ERROR leaves \
                     under it behind peer 1's CHALLENGE, and the retry finds none and is retired unsent with its \
                     session ended once: expected {expected:?}, found {found:?}"
                )
            })
        })
        .collect();
    assert!(departures.is_empty(), "{departures:#?}");
}
