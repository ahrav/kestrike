//! For GET answers longer than eight fragments, the sender submits up to eight datagrams per transport call before generating tags for the next round.

use std::cell::Cell;

use super::*;
use crate::net::owner_tests::PRINCIPALS;
use crate::net::put_tests::{Scene, scene};
use crate::net::requests::RequestTable;
use crate::net::serve::{GetOutcome, Manifest};
use crate::net::serve_tests::{CONFIG, Core, get, payload};
use crate::net::session::Caps;

const LARGE: usize = 253_888;

#[derive(Debug, PartialEq, Eq)]
struct Call {
    datagrams: usize,
    tags_by_then: usize,
}

fn calls(of: &[(usize, usize)]) -> Vec<Call> {
    let call = |&(datagrams, tags_by_then)| Call {
        datagrams,
        tags_by_then,
    };
    of.iter().map(call).collect()
}

#[derive(Default)]
struct Doorbells(Vec<Call>);

impl<'a> Datagrams<'a> for Doorbells {
    fn receive<'p>(
        &mut self,
        _: &'p PacketPool<'a>,
        _: &mut [Option<PacketLease<'p>>],
        _: &mut [Received],
    ) -> Result<usize, DatagramError> {
        Ok(0)
    }

    fn rx_ring(&self) -> u32 {
        0
    }

    fn rx_drawn(&self) -> u64 {
        0
    }

    fn reclaim(&mut self) {}

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        self.0.push(Call {
            datagrams: batch.len(),
            tags_by_then: ROUND_TAGS.with(Cell::get),
        });
        Ok(batch.len())
    }
}

struct EndsAt {
    reading: usize,
    readings: Cell<usize>,
}

impl crate::storage::ServingClock for EndsAt {
    fn now_us(&self) -> Option<u64> {
        self.readings.set(self.readings.get() + 1);
        let ended = self.readings.get() >= self.reading;
        Some(if ended { u64::MAX } else { 20 })
    }
}

fn answers(scene: &Scene<'_, '_>, bodies: &[usize]) -> Core<Box<[u8]>> {
    let table = RequestTable::new(8, 2, 8);
    let mut budget = EngineBudget::new(1 << 20);
    let mut core = Core::new(CONFIG, table, 2, 64, 0, 4, &mut budget).unwrap();
    let active = scene.owner.sessions.active(PeerId(0));
    let session = Admitted {
        caps: Caps {
            slots: 8,
            window: 64,
        },
        ..active.expect("premise: the peer holds a session")
    };
    for (slot, &body) in bodies.iter().enumerate() {
        let asked = core.get(session, &get(slot as u16, 1, 64), 0);
        let GetOutcome::Read { id, .. } = asked else {
            panic!("premise: a new request reads: {asked:?}");
        };
        core.read_started(id);
        let manifest = Manifest {
            allocation: 7,
            metadata_len: 0,
            body_len: body as u32,
        };
        let bytes = payload(body).into();
        core.chunk(id, manifest, 0..body as u64, bytes, &[], 0);
        core.read_done(id, ReadEnd::Complete(manifest), 0);
    }
    core
}

fn send(scene: &mut Scene<'_, '_>, core: &mut Core<Box<[u8]>>) -> (usize, Vec<Call>) {
    let mut transport = Doorbells::default();
    let mut headers = [[0u8; HEADER_LEN]; SEND_ROUND];
    let owner = &mut scene.owner;
    let mut sender = Sender {
        volume: &owner.volume,
        token: owner.volume.serving_token(),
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
    ROUND_TAGS.set(0);
    let settled = core.poll(0, 64, |frames| sender.send(frames));
    (settled, transport.0)
}

#[test]
fn a_large_answer_rings_the_doorbell_behind_each_eight_of_its_tags() {
    scene(&PRINCIPALS, |mut scene| {
        let mut core = answers(&scene, &[LARGE]);
        let (settled, rung) = send(&mut scene, &mut core);
        assert_eq!(rung, calls(&[(8, 8), (8, 16), (8, 24), (7, 31)]));
        assert_eq!(settled, 31);
    });
}

#[test]
fn answers_of_at_most_eight_fragments_share_one_doorbell() {
    let whole = FRAGMENT_LEN as usize;
    let mixed = [8 * whole, 1_000, 8 * whole, 1, 1, 1, 1, 1];
    for (bodies, frames) in [([1_000; 8], 8), ([3 * whole; 8], 24), (mixed, 22)] {
        scene(&PRINCIPALS, |mut scene| {
            let mut core = answers(&scene, &bodies);
            let (settled, rung) = send(&mut scene, &mut core);
            assert_eq!(rung, calls(&[(frames, frames)]), "{bodies:?}");
            assert_eq!(settled, frames);
        });
    }
}

#[test]
fn a_lease_that_ends_between_two_rounds_leaves_every_later_datagram_unsent() {
    for (reading, rounds) in [(1, 0), (2, 1), (3, 2)] {
        scene(&PRINCIPALS, |mut scene| {
            let mut core = answers(&scene, &[LARGE]);
            let before = scene.owner.sessions.next_sequence(PeerId(0)).unwrap();
            scene.owner.set_serving_clock(Box::new(EndsAt {
                reading,
                readings: Cell::new(0),
            }));
            let (settled, rung) = send(&mut scene, &mut core);
            assert_eq!((settled, rung.len()), (8 * rounds, rounds));
            let again = send(&mut scene, &mut core);
            assert_eq!(again, (0, Vec::new()), "the lease has ended");
            assert_eq!(
                scene.owner.sessions.next_sequence(PeerId(0)),
                Ok(before + 1 + 8 * rounds as u64),
                "the unsent datagrams give their sequences back"
            );
        });
    }
}

#[test]
fn a_large_answer_in_rounds_spends_the_credit_of_one_send() {
    scene(&PRINCIPALS, |mut scene| {
        let [mut cut, mut whole] = [(); 2].map(|()| answers(&scene, &[LARGE]));
        let (settled, rung) = send(&mut scene, &mut cut);
        assert_eq!(rung.len(), 4, "premise: the answer left in four rounds");
        assert_eq!(whole.poll(0, 64, |frames| frames.count()), settled);
        assert_eq!(format!("{:?}", cut.serve), format!("{:?}", whole.serve));
        let left = CONFIG.burst as u32 - 31;
        assert!(cut.serve.paced(PeerId(0), 0, left));
        assert!(!cut.serve.paced(PeerId(0), 0, left + 1));
    });
}
