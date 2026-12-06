//! The tests compare owner replies with the device available and with device loss latched.

use super::tests::{install_view, query_body, ready_for, session_header, token};
use super::*;
use crate::net::owner_tests::PRINCIPALS;
use crate::net::owner_view::tenure_of;
use crate::net::put_tests::{Scene, scene};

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

type Granted = Result<bool, String>;

fn sent_kinds(scene: &mut Scene<'_, '_>) -> Vec<Kind> {
    scene.sent(0).iter().map(|header| header.kind).collect()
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

fn confirm(scene: &mut Scene<'_, '_>, lost: bool) -> Granted {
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
            if lost {
                scene.control.set_gone();
            }
            scene.owner.receive_batch(now);
            let after = scene.owner.sessions.active(peer).map(|active| active.epoch);
            let ready = scene.owner.replies[0].is_some_and(|reply| reply.kind == Kind::Ready);
            return match (after != before, ready) {
                (true, true) => Ok(true),
                (false, false) => Ok(false),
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

fn ready(scene: &mut Scene<'_, '_>, lost: bool) -> Granted {
    let own = tenure_of(token(scene));
    let ready = ready_for(scene, own);
    if !scene.owner.reply(ready) {
        return Err("premise: the owner queues the READY".into());
    }
    let _ = sent_kinds(scene);
    if lost {
        scene.control.set_gone();
    }
    let sent = scene.owner.report.sent;
    let left = scene.owner.send_replies(0);
    let kinds = sent_kinds(scene);
    let granted = kinds == [Kind::Ready] && scene.owner.report.sent == sent + 1;
    let dropped = kinds.is_empty() && scene.owner.report.sent == sent;
    let released = scene.owner.replies[0].is_none() && scene.owner.waiting_replies() == 0;
    match (granted, dropped, released, left.is_some()) {
        (true, false, true, true) => Ok(true),
        (false, true, true, true) => Ok(false),
        found => Err(format!(
            "the READY is sent or dropped, its slot released and the batch goes on: (sent, dropped, released, \
             goes on) = {found:?}, kinds {kinds:?}"
        )),
    }
}

fn ownership(scene: &mut Scene<'_, '_>, kind: Kind, lost: bool) -> Granted {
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
    let _ = sent_kinds(scene);
    if lost {
        scene.control.set_gone();
    }
    let sent = scene.owner.report.sent;
    let spent = scene.owner.send_ownership(scene.turn * 100);
    let kinds = sent_kinds(scene);
    let taken = scene.owner.ownership[0].is_none();
    match (spent, kinds.len(), scene.owner.report.sent - sent, taken) {
        (Some(1), 1, 1, true) => Ok(true),
        (Some(0), 0, 0, true) => Ok(false),
        found => Err(format!(
            "the claim reply is sent or dropped: (spent, frames, counted, taken) = {found:?}, kinds {kinds:?}"
        )),
    }
}

fn round(scene: &mut Scene<'_, '_>, lost: bool) -> Granted {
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
    let frames = [frame(Kind::Complete, 1), frame(Kind::Error, 2)];
    let _ = sent_kinds(scene);
    if lost {
        scene.control.set_gone();
    }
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
    let kinds = sent_kinds(scene);
    match (consumed, kinds.as_slice()) {
        (2, [Kind::Complete, Kind::Error]) => Ok(true),
        (2, [Kind::Error]) => Ok(false),
        found => Err(format!(
            "the round sends both frames, or its ERROR frame alone, and counts both: (counted, kinds) = {found:?}"
        )),
    }
}

fn granted(site: Site, lost: bool) -> Granted {
    let mut granted = Err("premise: the scene ran".to_owned());
    scene(&PRINCIPALS, |mut scene| {
        granted = match site {
            Site::Confirm => confirm(&mut scene, lost),
            Site::Ready => ready(&mut scene, lost),
            Site::Holder => ownership(&mut scene, Kind::WhoHolds, lost),
            Site::Bound => ownership(&mut scene, Kind::Probe, lost),
            Site::Round => round(&mut scene, lost),
        };
    });
    granted
}

#[test]
fn a_reply_site_withholds_its_reply_behind_a_latched_device_loss_and_grants_it_with_none() {
    let mut departures = Vec::new();
    for site in SITES {
        match granted(site, true) {
            Ok(false) => {}
            found => departures.push(format!(
                "witness {site:?}: behind the latched loss the site withholds its reply: {found:?}"
            )),
        }
    }
    for site in SITES {
        match granted(site, false) {
            Ok(true) => {}
            found => departures.push(format!(
                "control {site:?}: with no loss latched the site grants its reply: {found:?}"
            )),
        }
    }
    assert!(departures.is_empty(), "{departures:#?}");
}
