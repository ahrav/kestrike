use super::*;
use crate::net::owner_tests::PRINCIPALS;
use crate::net::put_tests::scene;
use crate::net::requests::RequestTable;
use crate::net::serve::{GetOutcome, Manifest};
use crate::net::serve_tests::{CONFIG, Core, get, payload};
use crate::net::session::Caps;

#[derive(Default)]
struct Kept(Vec<(PeerId, Vec<u8>)>);

impl<'a> Datagrams<'a> for Kept {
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
        for datagram in batch {
            let [first, second] = datagram.payload.each_ref().map(|part| part.bytes());
            let bytes = [datagram.header, first, second].concat();
            self.0.push((datagram.peer, bytes));
        }
        Ok(batch.len())
    }
}

#[test]
fn every_datagram_of_a_round_carries_the_tag_its_own_peer_checks() {
    for answers in 1..=13_u16 {
        scene(&PRINCIPALS, |mut scene| {
            let table = RequestTable::new(16, 2, 16);
            let mut budget = EngineBudget::new(1 << 20);
            let mut core: Core<Box<[u8]>> =
                Core::new(CONFIG, table, 2, 64, 0, 4, &mut budget).unwrap();
            for answer in 0..answers {
                let (peer, slot) = (PeerId(answer % 2), answer / 2);
                let active = scene.owner.sessions.active(peer);
                let session = Admitted {
                    caps: Caps {
                        slots: 8,
                        window: 64,
                    },
                    ..active.expect("premise: each peer holds a session")
                };
                let asked = core.get(session, &get(slot, 1, 64), 0);
                let GetOutcome::Read { id, .. } = asked else {
                    panic!("premise: a new request reads: {asked:?}");
                };
                core.read_started(id);
                let body = 900 + u32::from(answer);
                let manifest = Manifest {
                    allocation: 7,
                    metadata_len: 0,
                    body_len: body,
                };
                let bytes = payload(body as usize).into();
                core.chunk(id, manifest, 0..u64::from(body), bytes, &[], 0);
                core.read_done(id, ReadEnd::Complete(manifest), 0);
            }
            let mut transport = Kept::default();
            let mut headers = [[0u8; HEADER_LEN]; SEND_ROUND];
            let owner = &mut scene.owner;
            let endpoint = owner.config.endpoint;
            let mut sender = Sender {
                volume: &owner.volume,
                token: owner.volume.serving_token(),
                crc: owner.crc,
                ring: &owner.ring,
                sessions: &mut owner.sessions,
                endpoint,
                transport: &mut transport,
                headers: &mut headers,
                exhausted: &mut owner.exhausted,
                report: &mut owner.report,
                denied: None,
            };
            let settled = core.poll(0, 64, |frames| sender.send(frames));
            assert_eq!(settled, usize::from(answers));
            let mut lengths = Vec::new();
            for (peer, bytes) in &transport.0 {
                let frame = parse(owner.crc, bytes, false).expect("a frame of the owner");
                let ring = &scene.rings[usize::from(peer.0)];
                let checked =
                    ring.authenticate(&frame, PeerId(0), endpoint, Direction::OwnerToClient);
                assert!(checked.is_ok(), "{answers} answers, {peer:?}: {checked:?}");
                lengths.push(frame.raw_body().len());
            }
            lengths.sort_unstable();
            let asked: Vec<usize> = (0..usize::from(answers))
                .map(|answer| 900 + answer)
                .collect();
            assert_eq!(lengths, asked, "each answer leaves once");
        });
    }
}
