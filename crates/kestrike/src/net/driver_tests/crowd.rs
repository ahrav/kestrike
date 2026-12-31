//! Each driver uses a distinct principal. After a power cut, the successor serves the drivers at the same owner address.

use std::cell::RefCell;
use std::rc::Rc;

use crate::net::auth::KeyEntry;
use crate::net::client::ClientConfig;
use crate::net::driver::{
    Driver, DriverConfig, DriverMemory, OperationId, Outcome, PeerMemory, Request, SessionPolicy,
    Submit, Taken,
};
use crate::net::fetch::Releases;
use crate::net::link::{Faults, LinkEnd, Net, network};
use crate::net::memory::{EndpointConfig, sources};
use crate::net::owner::{Keys, OwnerConfig};
use crate::net::owner_tenure_tests::install_view_of;
use crate::net::owner_tests::{OWNER, TestOwner, client_config, key};
use crate::net::packet::{PacketPool, test_arena};
use crate::net::put::PutConfig;
use crate::net::put_tests::{Controls, start_keyed};
use crate::net::serve::ServeConfig;
use crate::sim::round::afresh;
use crate::storage::owner_fixture::{Shape, SimControl, arena, sequence_storage_retiring};
use crate::storage::{EngineBudget, PoolKind};

use super::{
    ENTRIES, LIMITS, ONE_SLOT, POLICY, Plant, ROUND_US, SHAPE, fixed, plant, slot_zero,
    table_memory,
};

const SEED: u64 = 0x0C40;

const HOSTED: SessionPolicy = SessionPolicy {
    silence_floor_us: crate::native::hosted::SILENCE_FLOOR_US,
    ..POLICY
};

const BRING_UP: u64 = 166;
const VIEW: u64 = 10;

struct Crowd<'s, 'm> {
    drivers: Vec<Driver<'m, LinkEnd<'m>>>,
    nets: Vec<Rc<RefCell<Net<'m>>>>,
    owner: Option<(TestOwner<'s, 'm, 'm>, SimControl)>,
    turn: u64,
}

impl Crowd<'_, '_> {
    fn now(&self) -> u64 {
        self.turn * ROUND_US
    }

    fn round(&mut self) {
        let (turn, now) = (self.turn, self.now());
        let dark = self.owner.is_none();
        for (driver, net) in self.drivers.iter_mut().zip(&self.nets) {
            net.borrow_mut().advance(turn);
            driver.turn(now);
            if dark {
                net.borrow_mut().clear(1);
            }
        }
        if let Some((owner, control)) = self.owner.as_mut() {
            control.tick(64);
            owner.poll(now);
        }
        self.turn += 1;
    }

    fn get(&mut self, at: usize) -> OperationId {
        let now = self.now();
        let submit = Submit {
            key: key(9),
            request: Request::Get,
            intended_us: now,
            attempted_us: now,
            deadline_us: now + 2_000_000,
            buffer: vec![0; (LIMITS.metadata_cap + LIMITS.body_cap) as usize].into(),
        };
        (self.drivers[at].submit(submit, now)).expect("the table takes the submit")
    }

    fn all_read(&mut self, rounds: u64, mut each_round: impl FnMut(&mut Self)) -> Vec<u64> {
        let clients = self.drivers.len();
        let mut out: Vec<_> = (0..clients).map(|at| Some(self.get(at))).collect();
        let mut answered = vec![None; clients];
        for _ in 0..rounds {
            if answered.iter().all(Option::is_some) {
                break;
            }
            each_round(self);
            self.round();
            for at in 0..clients {
                let Some(id) = out[at] else { continue };
                let Taken::Done(terminal) = self.drivers[at].take(id) else {
                    continue;
                };
                let decided = (terminal.outcome, terminal.endpoint) == (Outcome::Missing, Some(0));
                out[at] = match decided {
                    true => None,
                    false => Some(self.get(at)),
                };
                if decided {
                    answered[at] = Some(self.turn - 1);
                }
            }
        }
        let answered: Option<Vec<u64>> = answered.into_iter().collect();
        answered.expect("the owner answers a get of every client")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Crowded {
    first_answer: u64,
    last_answer: u64,
    least_questions: u64,
    most_questions: u64,
}

fn a_crowd_behind_one_power_cut(clients: usize, asks: bool) -> Crowded {
    let _planted = (!asks).then(|| plant(Plant::NoQuestion));
    let _sessions = crate::storage::restart_sessions();
    let peers = clients as u32;
    let principals: Vec<u32> = (0..peers).map(|at| 0x0D00 + at).collect();
    let secrets: Vec<[u8; 32]> = (0..clients).map(|at| [0x40 + at as u8; 32]).collect();
    let entries: Vec<KeyEntry<'_>> = (principals.iter().zip(&secrets))
        .map(|(principal, key)| KeyEntry {
            principal: *principal,
            key,
        })
        .collect();
    let keys = Keys {
        principals: &principals,
        entries: &entries,
        epoch: 1,
        put: &[],
    };
    let slots = OWNER.peer_requests * peers;
    let asked = OwnerConfig {
        request_slots: slots,
        serve: ServeConfig {
            slots: slots.max(OWNER.serve.slots),
            ..OWNER.serve
        },
        put: PutConfig {
            puts: 0,
            peer_puts: 0,
            ..OWNER.put
        },
        ..OWNER
    };
    let build = || {
        let shape = Shape {
            units: 512,
            slots: 8,
        };
        let limits = (slots, 0, 0);
        let mut storage =
            sequence_storage_retiring(LIMITS.body_cap as usize, shape, limits, (2, 1));
        storage.install_hasher(crate::index::KeyHasher::with_key_pair(
            SEED,
            SEED.rotate_left(32),
        ));
        let buffers = crate::storage::volume_fixture::arena_with(
            (crate::net::BUFFERS_PER_READ * slots).max(16),
            (2 * storage.fill_capacity() as u32).max(4),
        );
        (storage, buffers)
    };
    let homes = [build(), build()];
    let owner_packets = test_arena(8 + 24, 16_384);
    let controls = Controls::default();
    let owner_receive = PacketPool::new(&owner_packets, PoolKind::PacketReceive, 8).unwrap();
    let shape = EndpointConfig {
        request_slots: asked.caps.slots,
        peer_requests: asked.caps.slots,
        receive_reserve: SHAPE.batch,
        batch: SHAPE.batch,
        ..SHAPE
    };
    let packets: Vec<_> = (0..clients)
        .map(|_| test_arena(SHAPE.batch + 24, 16384))
        .collect();
    let sourcing: Vec<_> = (0..clients).map(|_| arena(4)).collect();
    let mut budget = EngineBudget::new(1 << 28);
    let kind = PoolKind::PacketReceive;
    let receives: Vec<_> = (packets.iter())
        .map(|packets| PacketPool::new(packets, kind, shape.receive_reserve).unwrap())
        .collect();
    let boards: Vec<_> = (0..clients)
        .map(|_| Releases::new(shape.request_slots, &mut budget).unwrap())
        .collect();
    let configs: Vec<[ClientConfig; 1]> = (principals.iter())
        .map(|principal| {
            [ClientConfig {
                principal: *principal,
                ..client_config(0)
            }]
        })
        .collect();
    let (mut drivers, mut nets) = (Vec::new(), Vec::new());
    let (mut owner_ends, mut addresses) = (Vec::new(), Vec::new());
    for at in 0..clients {
        let (end, owner_end, net) = network(64, 8400, SEED + at as u64, [Faults::default(); 2]);
        addresses.push(owner_end.rejoin());
        owner_ends.push(owner_end);
        nets.push(net);
        let memory = DriverMemory {
            receive: &receives[at],
            endpoint: shape.validate(packets[at].config(), 0).unwrap(),
            peers: vec![PeerMemory {
                releases: &boards[at],
                sources: sources(&sourcing[at], 4, &mut budget).unwrap(),
            }],
            routes: crate::net::client_tests::routes(),
            table: table_memory(ENTRIES),
        };
        let config = DriverConfig {
            clients: &configs[at],
            entries: ENTRIES,
            limits: LIMITS,
            slots: &ONE_SLOT[..],
            key_function: slot_zero,
            policy: HOSTED,
        };
        let nonce = fixed(0xC0 + at as u8);
        let driver = Driver::new(
            config,
            memory,
            end,
            &entries[at..=at],
            1,
            &mut budget,
            nonce,
        );
        drivers.push(driver.expect("the driver builds"));
    }
    let mut devices: Vec<_> = (homes.iter())
        .map(|(storage, buffers)| (storage, controls.scope(buffers).device(storage)))
        .collect();
    let (later, spare) = devices.pop().expect("the successor's home");
    let (storage, device) = devices.pop().expect("the first owner's home");
    let nonce = crate::entropy::fixed_draws([0xA0; 16]);
    let started = start_keyed(
        device,
        storage,
        &owner_receive,
        owner_ends,
        (asked, keys),
        nonce,
    );
    let started = started.map_err(|(refused, _)| refused);
    let mut crowd = Crowd {
        drivers,
        nets,
        owner: Some(started.expect("the owner starts")),
        turn: 0,
    };
    let mut crowded = None;
    afresh(|| {
        crowd.all_read(5_000, |_| ());
        drop(crowd.owner.take());
        let cut = crowd.turn;
        let ahead: Vec<u64> = crowd.drivers.iter().map(Driver::questions).collect();
        let mut spare = Some(spare);
        let answered = crowd.all_read(20_000, |crowd| {
            let behind = crowd.turn - cut;
            if behind == BRING_UP {
                let ends = addresses.iter().map(LinkEnd::rejoin).collect();
                let nonce = crate::entropy::fixed_draws([0xA1; 16]);
                let device = spare.take().expect("one successor");
                let started =
                    start_keyed(device, later, &owner_receive, ends, (asked, keys), nonce);
                let started = started.map_err(|(refused, _)| refused);
                crowd.owner = Some(started.expect("the successor starts"));
            }
            if behind == BRING_UP + VIEW {
                let now = crowd.now();
                let (owner, _) = crowd.owner.as_mut().expect("the successor");
                install_view_of(owner, now);
            }
        });
        let asked: Vec<u64> = (crowd.drivers.iter().zip(&ahead))
            .map(|(driver, ahead)| driver.questions() - ahead)
            .collect();
        let generations = crowd
            .drivers
            .iter()
            .map(|driver| driver.session_generation(0));
        assert!(generations.eq(std::iter::repeat_n(2, clients)));
        crowded = Some(Crowded {
            first_answer: answered.iter().min().expect("a client") - cut,
            last_answer: answered.iter().max().expect("a client") - cut,
            least_questions: *asked.iter().min().expect("a client"),
            most_questions: *asked.iter().max().expect("a client"),
        });
    });
    crowded.expect("the scene ran")
}

#[test]
fn thirty_two_clients_behind_one_power_cut_ask_twice_each_and_the_last_is_answered_31_rounds_behind_the_first()
 {
    let answered = |first_answer, last_answer, questions| Crowded {
        first_answer,
        last_answer,
        least_questions: questions,
        most_questions: questions,
    };
    let measured = [1, 8, 32]
        .map(|clients| [true, false].map(|asks| a_crowd_behind_one_power_cut(clients, asks)));
    assert_eq!(
        measured,
        [
            [answered(336, 336, 2), answered(6937, 6937, 0)],
            [answered(336, 343, 2), answered(6937, 6939, 0)],
            [answered(336, 367, 2), answered(6937, 6954, 0)],
        ],
        "rounds from the power cut to the first and to the last client's first answer by the successor, and each client's questions, for 1, 8 and 32 clients with the question and with it off"
    );
}
