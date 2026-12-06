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

fn ready(scene: &mut Scene<'_, '_>, second: Kind, latch: Latch) -> Result<Outcome, String> {
    let kinds = [Kind::Ready, second];
    for (peer, kind) in [PeerId(0), PeerId(1)].into_iter().zip(kinds) {
        let reply = Bootstrap {
            kind,
            tenure: (kind == Kind::Ready).then(|| tenure_of(token(scene))),
            ..ready_of(scene, peer)?
        };
        if !scene.owner.reply(reply) {
            return Err(format!(
                "premise: the owner queues the {kind:?} of {peer:?}"
            ));
        }
    }
    let _ = (kinds_toward(scene, 0), kinds_toward(scene, 1));
    let readings = latched(scene, latch);
    let left = scene.owner.send_replies(0);
    let sent = [kinds_toward(scene, 0), kinds_toward(scene, 1)];
    let each =
        (sent.iter().zip(kinds)).all(|(toward, kind)| toward.is_empty() || *toward == [kind]);
    if !each || left.is_none() || scene.owner.waiting_replies() != 0 {
        return Err(format!(
            "each reply reaches its own peer alone or is dropped, its slot released, and the batch goes on: \
             sent {sent:?} toward peers 0 and 1, returned {left:?}"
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
            Site::Ready => ready(&mut scene, Kind::Ready, latch),
            Site::Challenge => ready(&mut scene, Kind::Challenge, latch),
            Site::Holder => ownership(&mut scene, Kind::WhoHolds, latch),
            Site::Bound => ownership(&mut scene, Kind::Probe, latch),
            Site::Round => round(&mut scene, latch),
        };
    });
    ran
}

fn judge_witness(site: Site, latch: Latch, granted: usize, departures: &mut Vec<String>) {
    let lost = site != Site::Round;
    match run(site, latch) {
        Ok(found) if (found.granted, found.admission_lost) == (granted, lost) => {}
        found => departures.push(format!(
            "witness {site:?} under {latch:?}: {granted} granted and admission lost {lost}: {found:?}"
        )),
    }
}

#[test]
fn a_reply_site_withholds_its_reply_behind_a_latched_device_loss_and_grants_it_with_none() {
    let mut departures = Vec::new();
    for site in SITES {
        let full = if matches!(site, Site::Ready | Site::Challenge) {
            2
        } else {
            1
        };
        let readings = match run(site, Latch::Unlatched) {
            Ok(control) if control.granted == full && !control.admission_lost => control.readings,
            found => {
                departures.push(format!(
                    "control {site:?}: with no loss latched the site grants its reply: {found:?}"
                ));
                continue;
            }
        };
        judge_witness(site, Latch::BeforeTheCall, 0, &mut departures);
        judge_witness(site, Latch::AtReading(readings), full - 1, &mut departures);
    }
    assert!(departures.is_empty(), "{departures:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Fail,
    Take(usize),
}

#[derive(Default)]
struct Scripted {
    script: std::collections::VecDeque<Step>,
    offered: Vec<Vec<(Kind, u64)>>,
    taken: Vec<(Kind, u64)>,
}

fn identity(datagram: &crate::net::datagram::Outgoing<'_, '_>) -> (Kind, u64) {
    let kind = Kind::from_wire(datagram.header[super::super::frame::KIND_AT])
        .expect("a staged frame carries a known kind");
    let request = super::super::frame::be64(datagram.header, super::super::frame::REQUEST_AT);
    (kind, request)
}

impl<'a> crate::net::datagram::Datagrams<'a> for Scripted {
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

    fn reclaim(&mut self) {}

    fn send(
        &mut self,
        batch: &[crate::net::datagram::Outgoing<'_, 'a>],
    ) -> Result<usize, crate::net::datagram::DatagramError> {
        self.offered.push(batch.iter().map(identity).collect());
        let taken = match self.script.pop_front() {
            Some(Step::Fail) => {
                return Err(crate::net::datagram::DatagramError::Failed {
                    code: Some(libc::ENOBUFS),
                });
            }
            Some(Step::Take(taken)) => taken.min(batch.len()),
            None => batch.len(),
        };
        self.taken.extend(batch[..taken].iter().map(identity));
        Ok(taken)
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Sent {
    consumed: usize,
    offered: Vec<Vec<(Kind, u64)>>,
    taken: Vec<(Kind, u64)>,
    failed: u64,
    readings: usize,
}

fn scripted(
    scene: &mut Scene<'_, '_>,
    kinds: &[Kind],
    script: &[Step],
    latch: Latch,
) -> Result<Sent, String> {
    let token = token(scene);
    let epoch = (scene.owner.sessions.active(PeerId(0)))
        .ok_or("premise: client 0 holds an active session")?
        .epoch;
    let body = [7u8; 100];
    let fragments = FragmentGeometry::fragments(100) as u32;
    let frame = |(at, kind): (usize, &Kind)| {
        let request = at as u64 + 1;
        let base = super::super::serve::header(*kind, request, [0; 32]);
        let (header, payload) = match kind {
            Kind::Data => (
                Header {
                    body_len: 100,
                    total: 100,
                    count: fragments,
                    datagram_len: 100,
                    ..base
                },
                [Payload::Inline(&body[..]), Payload::EMPTY],
            ),
            Kind::Complete => (
                Header {
                    body_len: 100,
                    total: 100,
                    count: fragments,
                    index: fragments,
                    ..base
                },
                [Payload::EMPTY, Payload::EMPTY],
            ),
            _ => (
                Header {
                    status: Status::OwnerUnavailable as u16,
                    ..base
                },
                [Payload::EMPTY, Payload::EMPTY],
            ),
        };
        Out {
            peer: PeerId(0),
            epoch,
            header,
            payload,
            body_crc: 0,
            digest: None,
        }
    };
    let frames: Vec<_> = kinds.iter().enumerate().map(frame).collect();
    let readings = latched(scene, latch);
    let failed = scene.owner.report.failed;
    let mut transport = Scripted {
        script: script.iter().copied().collect(),
        ..Scripted::default()
    };
    let owner = &mut scene.owner;
    let mut sender = Sender {
        volume: &owner.volume,
        token: Some(token),
        crc: owner.crc,
        ring: &owner.ring,
        sessions: &mut owner.sessions,
        endpoint: owner.config.endpoint,
        transport: &mut transport,
        headers: &mut owner.headers,
        exhausted: &mut owner.exhausted,
        report: &mut owner.report,
    };
    let consumed = sender.send(&mut frames.into_iter());
    Ok(Sent {
        consumed,
        offered: transport.offered,
        taken: transport.taken,
        failed: scene.owner.report.failed - failed,
        readings: readings.get(),
    })
}

fn run_scripted(kinds: &[Kind], script: &[Step], latch: Latch) -> Result<Sent, String> {
    let mut ran = Err("premise: the scene ran".to_owned());
    scene(&PRINCIPALS, |mut scene| {
        ran = scripted(&mut scene, kinds, script, latch);
    });
    ran
}

fn numbered(kinds: &[Kind], keep: impl Fn(Kind) -> bool) -> Vec<(Kind, u64)> {
    (kinds.iter().zip(1..))
        .map(|(kind, request)| (*kind, request))
        .filter(|(kind, _)| keep(*kind))
        .collect()
}

#[test]
fn a_send_round_reads_the_loss_at_each_transport_attempt_and_sends_only_its_refusals_behind_it() {
    use Kind::{Complete, Data, Error, PutError};
    let refusal = |kind: Kind| matches!(kind, Error | PutError);
    let departures = std::cell::RefCell::new(Vec::new());
    let judge =
        |row: &str, found: Result<Sent, String>, expected: (usize, Vec<Vec<(Kind, u64)>>, u64)| {
            match found {
                Ok(sent)
                    if (sent.consumed, sent.offered.clone(), sent.failed) == expected
                        && sent.taken
                            == sent.offered.last().cloned().unwrap_or_default()
                                [..sent.taken.len()] => {}
                found => departures.borrow_mut().push(format!(
                    "{row}: (consumed, offered, failed) = {expected:?}: {found:?}"
                )),
            }
        };
    let retried = [PutError, Complete, Error, Data, PutError];
    let all = numbered(&retried, |_| true);
    match run_scripted(&retried, &[Step::Fail], Latch::Unlatched) {
        Ok(control) if control.offered == [all.clone(), all[1..].to_vec()] && control.failed == 1 => {
            let readings = control.readings;
            judge("control retry", Ok(control), (5, vec![all.clone(), all[1..].to_vec()], 1));
            judge(
                "witness retry latched at the retry's own reading",
                run_scripted(&retried, &[Step::Fail], Latch::AtReading(readings)),
                (5, vec![all.clone(), vec![(Error, 3), (PutError, 5)]], 1),
            );
        }
        found => departures.borrow_mut().push(format!(
            "control retry: with no loss the retry offers every frame behind the failed one: {found:?}"
        )),
    }
    let failed = [Error, Complete, Error, PutError];
    judge(
        "witness failed first datagram behind a latched loss",
        run_scripted(&failed, &[Step::Fail], Latch::BeforeTheCall),
        (
            4,
            vec![numbered(&failed, refusal), vec![(Error, 3), (PutError, 4)]],
            1,
        ),
    );
    let short = [PutError, Complete, Error];
    judge(
        "control short take",
        run_scripted(&short, &[Step::Take(1)], Latch::Unlatched),
        (1, vec![numbered(&short, |_| true)], 0),
    );
    judge(
        "witness short take behind a latched loss",
        run_scripted(&short, &[Step::Take(1)], Latch::BeforeTheCall),
        (2, vec![numbered(&short, refusal)], 0),
    );
    let mut later = [Complete; SEND_ROUND + 1];
    for at in (0..SEND_ROUND).step_by(2) {
        later[at] = Data;
    }
    later[SEND_ROUND] = Error;
    match run_scripted(&later, &[], Latch::Unlatched) {
        Ok(control)
            if control.consumed == later.len() && control.taken == numbered(&later, |_| true) => {}
        found => departures.borrow_mut().push(format!(
            "control later round: every frame leaves: {found:?}"
        )),
    }
    judge(
        "witness a round of non-refusals before a later refusal",
        run_scripted(&later, &[], Latch::BeforeTheCall),
        (later.len(), vec![vec![(Error, later.len() as u64)]], 0),
    );
    let departures = departures.into_inner();
    assert!(departures.is_empty(), "{departures:#?}");
}

type Replied = (Option<(usize, usize)>, u32, usize);

fn replies_under_batch_two(latch: Latch) -> Result<Replied, String> {
    let mut ran = Err("premise: the scene ran".to_owned());
    let config = OwnerConfig {
        batch: 2,
        ..crate::net::owner_tests::OWNER
    };
    crate::net::put_tests::scene_with(config, &[], |mut scene| {
        ran = (|| {
            for peer in [PeerId(0), PeerId(1)] {
                let ready = ready_of(&scene, peer)?;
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
        Ok((Some((1, 0)), 1, 1)),
        "control: a batch of two sends one control reply and leaves the other queued"
    );
    assert_eq!(
        replies_under_batch_two(Latch::BeforeTheCall),
        Ok((Some((2, 0)), 1, 0)),
        "witness: a batch of two visits one reply behind the loss, drops it unsent, leaves the other queued and \
         returns its whole send budget to the transfer core"
    );
}
