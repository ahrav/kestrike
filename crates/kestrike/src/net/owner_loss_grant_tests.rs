//! The tests compare owner replies with the device available and with device loss latched.

use std::cell::Cell;
use std::rc::Rc;

use super::tests::{install_view, query_body, session_header, token};
use super::*;
use crate::net::owner_tests::PRINCIPALS;
use crate::net::owner_view::tenure_of;
use crate::net::put_tests::{Scene, scene};
use crate::storage::gate_fixture::Latching;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Site {
    Confirm,
    Ready,
    Holder,
    Bound,
    Round,
}

const SITES: [Site; 5] = [
    Site::Confirm,
    Site::Ready,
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

fn waits_toward_owner(scene: &Scene<'_, '_>, kind: Kind) -> bool {
    let crc = scene.owner.crc;
    let mut found = false;
    scene.nets[0].borrow_mut().retain(1, |bytes| {
        found |= parse(crc, bytes, false).is_ok_and(|frame| frame.header().kind == kind);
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
        if let Some(spare) = scene.spare.as_mut() {
            let _ = spare.poll(now);
        }
        if waits_toward_owner(scene, Kind::Confirm) {
            let readings = latched(scene, latch);
            scene.owner.receive_batch(now);
            let after = scene.owner.sessions.active(peer).map(|active| active.epoch);
            let ready = scene.owner.replies[0].is_some_and(|reply| reply.kind == Kind::Ready);
            return match (after != before, ready) {
                (true, true) => Ok(outcome(scene, 1, &readings)),
                (false, false) => Ok(outcome(scene, 0, &readings)),
                found => Err(format!(
                    "a CONFIRM activates its session and queues its READY together: (activated, queued) = \
                     {found:?}"
                )),
            };
        }
        scene.owner.receive_batch(now);
        let _ = scene.owner.send_replies(0);
    }
    Err("premise: the replacement sends a CONFIRM within 64 turns".into())
}

fn ready_of(scene: &Scene<'_, '_>, peer: PeerId) -> Result<Bootstrap, String> {
    let active =
        (scene.owner.sessions.active(peer)).ok_or("premise: the peer's session is active")?;
    let (owner_nonce, client_nonce) = (scene.owner.sessions.nonces(peer))
        .ok_or("premise: the peer's session holds its nonces")?;
    Ok(Bootstrap {
        tenure: Some(tenure_of(token(scene))),
        peer,
        kind: Kind::Ready,
        owner_nonce,
        client_nonce,
        epoch: active.epoch,
        caps: active.caps,
        sequence: 1,
    })
}

fn ready(scene: &mut Scene<'_, '_>, latch: Latch) -> Result<Outcome, String> {
    for peer in [PeerId(0), PeerId(1)] {
        let ready = ready_of(scene, peer)?;
        if !scene.owner.reply(ready) {
            return Err(format!("premise: the owner queues the READY of {peer:?}"));
        }
    }
    let _ = (kinds_toward(scene, 0), kinds_toward(scene, 1));
    let readings = latched(scene, latch);
    let left = scene.owner.send_replies(0);
    let sent = [kinds_toward(scene, 0), kinds_toward(scene, 1)].concat();
    let readies = sent.iter().filter(|kind| **kind == Kind::Ready).count();
    if readies != sent.len() || left.is_none() || scene.owner.waiting_replies() != 0 {
        return Err(format!(
            "each READY is sent or dropped, its slot released, and the batch goes on: sent {sent:?}, \
             returned {left:?}"
        ));
    }
    Ok(outcome(scene, readies, &readings))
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
        (Some(1), 1, 1, true) => Ok(outcome(scene, 1, &readings)),
        (Some(0), 0, 0, true) => Ok(outcome(scene, 0, &readings)),
        found => Err(format!(
            "the claim reply is sent or dropped: (spent, frames, counted, taken) = {found:?}, kinds {kinds:?}"
        )),
    }
}

fn round(scene: &mut Scene<'_, '_>, latch: Latch) -> Result<Outcome, String> {
    let token = token(scene);
    let epoch = (scene.owner.sessions.active(PeerId(0)))
        .ok_or("premise: client 0 holds an active session")?
        .epoch;
    let frame = |kind: Kind, request: u64| Out {
        peer: PeerId(0),
        epoch,
        header: match kind {
            Kind::Complete => Header {
                body_len: 100,
                total: 100,
                count: FragmentGeometry::fragments(100) as u32,
                index: FragmentGeometry::fragments(100) as u32,
                ..super::super::serve::header(kind, request, [0; 32])
            },
            _ => Header {
                status: Status::OwnerUnavailable as u16,
                ..super::super::serve::header(kind, request, [0; 32])
            },
        },
        payload: [Payload::EMPTY, Payload::EMPTY],
        body_crc: 0,
        digest: None,
    };
    let frames = [
        frame(Kind::PutError, 1),
        frame(Kind::Complete, 2),
        frame(Kind::Error, 3),
    ];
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
    };
    let consumed = sender.send(&mut frames.into_iter());
    let kinds = kinds_toward(scene, 0);
    let refusals: Vec<_> = (kinds.iter().copied())
        .filter(|kind| *kind != Kind::Complete)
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

fn run(site: Site, latch: Latch) -> Result<Outcome, String> {
    let mut ran = Err("premise: the scene ran".to_owned());
    scene(&PRINCIPALS, |mut scene| {
        ran = match site {
            Site::Confirm => confirm(&mut scene, latch),
            Site::Ready => ready(&mut scene, latch),
            Site::Holder => ownership(&mut scene, Kind::WhoHolds, latch),
            Site::Bound => ownership(&mut scene, Kind::Probe, latch),
            Site::Round => round(&mut scene, latch),
        };
    });
    ran
}

fn judged(site: Site, row: &str, latch: Latch, granted: usize, departures: &mut Vec<String>) {
    let lost = latch != Latch::Unlatched && site != Site::Round;
    match run(site, latch) {
        Ok(found) if (found.granted, found.admission_lost) == (granted, lost) => {}
        found => departures.push(format!(
            "{row} {site:?} under {latch:?}: {granted} granted and admission lost {lost}: {found:?}"
        )),
    }
}

#[test]
fn a_reply_site_withholds_its_reply_behind_a_latched_device_loss_and_grants_it_with_none() {
    let mut departures = Vec::new();
    for site in SITES {
        let full = if site == Site::Ready { 2 } else { 1 };
        let readings = match run(site, Latch::Unlatched) {
            Ok(control) if control.granted == full && !control.admission_lost => control.readings,
            found => {
                departures.push(format!(
                    "control {site:?}: with no loss latched the site grants its reply: {found:?}"
                ));
                continue;
            }
        };
        judged(site, "witness", Latch::BeforeTheCall, 0, &mut departures);
        judged(
            site,
            "witness",
            Latch::AtReading(readings),
            full - 1,
            &mut departures,
        );
    }
    assert!(departures.is_empty(), "{departures:#?}");
}
