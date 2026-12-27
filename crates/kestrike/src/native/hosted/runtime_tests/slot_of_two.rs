//! A hosted runtime whose one slot lists an owner and its standby, in simulation.
//!
//! The cases run the runtime's body on the case's own thread over one simulated link for each endpoint, beside the owners of [`linked_owners`], and script the runtime's clock through the lock's script of it. A turn of the body is one round of 100 microseconds: behind it the case's step runs, the owners' side takes its turn, and the clock moves one round on. No thread and no clock of the host decide a case, so a case's rounds are the same in every run.

use std::net::Ipv4Addr;

use super::super::config::{Config, Slot};
use super::super::handle::{Completion, Handle, PeerRow, Shell, Taken, Ticket};
use super::super::lock::SCRIPTED_US;
use super::super::runtime::{OnLoan, Parts, serve};
use super::{FAR_US, SEED, link_config};
use crate::net::driver::Outcome;
use crate::net::driver_tests::{LinkedOwners, OwnersSide, linked_owners};
use crate::net::{SessionObserved, SessionState};
use crate::storage::{PoolKind, PoolSpec};

/// One round of simulated time, in microseconds: the request driver's own scenes turn in the same rounds.
const ROUND_US: u64 = 100;

/// The rounds a case ends within: two seconds of simulated time, twenty of the configuration's backoff ceilings.
const ROUNDS: u64 = 20_000;

/// The configuration of a runtime over two links: the link's configuration with a second client for a second peer at another address, the one slot listing both endpoints under the shard the link's configuration declares, receive buffers for the fetch boxes of both clients, and the product's idle sleep, under which a turn asks for no wait.
fn pair_config() -> Config {
    let mut config = link_config();
    let client = config.clients[0];
    config.clients.push(client);
    let (address, port) = config.dataplane.peers[0];
    let [a, b, c, d] = address.octets();
    (config.dataplane.peers).push((Ipv4Addr::new(a, b, c, d ^ 1), port));
    config.slots = vec![Slot {
        shard: config.slots[0].shard,
        endpoints: vec![0, 1],
    }];
    let receive = |pool: &&mut PoolSpec| pool.kind == PoolKind::PacketReceive;
    (config.dataplane.pools.iter_mut().find(receive))
        .expect("the link's configuration has a receive pool")
        .count += client.fetch.boxes;
    config.idle_sleep_us = 0;
    config
}

/// Runs the runtime's body on this thread over one simulated link for each client of `config`, with no owner launched. `step` runs once ahead of the first turn, with a count of zero, and then behind each turn with the owners' side, the handle and the count of the turns finished; behind it the owners' side takes its turn at the runtime's clock, which then moves one round on. The body ends behind the step that answers false.
fn over_links(config: Config, mut step: impl FnMut(&mut OwnersSide<'_>, &Handle, u64) -> bool) {
    let valid = (config.validate())
        .expect("one slot that lists an owner and its standby, a client and a peer for each");
    let (table, charged) = valid.table();
    let endpoints = charged.config.clients.len();
    let shell = Shell::new(table, endpoints);
    let handle = shell.handle();
    let pools = charged.config.dataplane.pools.clone();
    let reserve = charged.config.dataplane.reserve;
    SCRIPTED_US.set(Some(0));
    linked_owners(SEED, &pools, reserve, endpoints, |linked| {
        let LinkedOwners {
            mut end,
            arena,
            view,
            releases,
            mut owners,
        } = linked;
        assert!(step(&mut owners, &handle, 0), "the case takes a turn");
        // Each client's boot nonce is its own: the driver's build refuses a fill that hands two clients one.
        let mut drawn = 0;
        let nonce = |nonce: &mut [u8; 16]| {
            drawn += 1;
            *nonce = [0xC0 + drawn; 16];
            Ok(())
        };
        let parts = Parts {
            view,
            releases: &releases[0],
            arena,
        };
        let (mut budget, mut turns, mut closed) = (charged.budget, 0, false);
        let between = |_| {
            turns += 1;
            let more = step(&mut owners, &handle, turns);
            owners.turn(handle.now_us());
            SCRIPTED_US.set(Some(turns * ROUND_US));
            if !more {
                closed = true;
                shell.lock.close();
            }
        };
        let loan = OnLoan::plain(&mut end);
        let served = serve(
            &charged,
            &shell,
            loan,
            parts,
            &mut budget,
            nonce,
            || {},
            between,
        );
        assert_eq!(served, Ok(()), "the body ran to the close of admission");
        assert!(
            closed,
            "the body ended behind {turns} turns, ahead of the step that closes admission"
        );
    });
    SCRIPTED_US.set(None);
}

/// The rows of a runtime of two endpoints, or `None` until a turn has finished.
fn rows(handle: &Handle) -> Option<[PeerRow; 2]> {
    let stood = PeerRow {
        slot: u32::MAX,
        admitted: false,
        fault: None,
        session: SessionObserved {
            state: SessionState::Idle,
            activations: 0,
            active: None,
        },
    };
    let mut rows = [stood; 2];
    match handle.peers(&mut rows) {
        0 => None,
        count => {
            assert_eq!(count, 2, "one row for each endpoint the slot lists");
            Some(rows)
        }
    }
}

/// The shard generation of the session that `endpoint`'s last activating READY declared, where that READY named the slot's declared shard and the session is active.
fn serving(handle: &Handle, endpoint: usize) -> Option<u64> {
    let row = rows(handle)?[endpoint];
    let active = row.session.active.filter(|_| row.admitted)?;
    Some(active.tenure.generation.get())
}

/// Submits a put of `object`, with no metadata, under `key` at cache version 1, with a deadline no case reaches.
fn put(handle: &Handle, key: [u8; 32], object: &[u8]) -> Ticket {
    let mut lent = handle.lend().expect("an entry is free");
    assert!(lent.write(object), "the object fits the caps");
    let deadline_us = handle.now_us() + FAR_US;
    let length = object.len() as u32;
    let submitted = lent.put(key, 1, 0, length, 60_000, 0, deadline_us);
    submitted.expect("the table takes the put").ticket
}

/// Submits a get of `key` with a deadline no case reaches.
fn get(handle: &Handle, key: [u8; 32]) -> Ticket {
    let submitted = handle.get(key, 0, handle.now_us() + FAR_US);
    submitted.expect("the table takes the get").ticket
}

/// The completion of `ticket`'s request once a turn has published it.
fn ended(handle: &Handle, ticket: Ticket) -> Option<Completion> {
    match handle.take(ticket) {
        Taken::Pending => None,
        Taken::Done(completion) => Some(completion),
        Taken::Gone => panic!("the ticket's completion was taken once"),
    }
}

/// Where the takeover's case stands between two turns.
#[derive(Debug, Clone, Copy)]
enum Takeover {
    /// The owner stands at endpoint 0 and no host answers at endpoint 1: the case waits for the owner's session.
    OwnerOpens,
    OwnerPut(Ticket),
    OwnerGet(Ticket),
    /// The owner's host is dark and the standby stands at endpoint 1 under the higher tenure: the case waits for the standby's session.
    StandbyOpens,
    StandbyPut(Ticket),
    StandbyGet(Ticket),
}

/// A hosted client follows a takeover with no restart. The runtime's one slot lists an owner, at endpoint 0, and its standby, at endpoint 1, where no host answers while the owner serves. The owner answers a put and a get of its bytes. Then the owner's host goes dark and the standby starts at endpoint 1 under the slot's shard at a higher tenure, the takeover. Behind the standby's READY the same runtime, never stopped and never started again, publishes a put and reads its bytes back, each answered by endpoint 1, an endpoint its slot lists. A configuration check that takes one endpoint alone refuses this configuration, and a start that hands its request driver one endpoint alone never opens a session with the standby, so the case's wait for the standby's session runs out.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_slot_of_an_owner_and_its_standby_answers_a_put_and_a_get_behind_the_takeover_with_no_restart()
{
    const AT_THE_OWNER: ([u8; 32], &[u8]) = ([0xA1; 32], b"published at the owner");
    const BEHIND_THE_TAKEOVER: ([u8; 32], &[u8]) = ([0xB2; 32], b"published behind the takeover");
    let config = pair_config();
    let shard = config.slots[0].shard;
    let mut case = Takeover::OwnerOpens;
    over_links(config, |owners, handle, turn| {
        assert!(turn < ROUNDS, "the case stands at {case:?}");
        let answer = |ended: &Completion| (ended.outcome(), ended.endpoint());
        case = match case {
            Takeover::OwnerOpens if turn == 0 => {
                owners.launch(0, (shard, 1, 0));
                Takeover::OwnerOpens
            }
            Takeover::OwnerOpens if serving(handle, 0) == Some(1) => {
                let (key, object) = AT_THE_OWNER;
                Takeover::OwnerPut(put(handle, key, object))
            }
            Takeover::OwnerPut(ticket) => match ended(handle, ticket) {
                Some(ended) => {
                    assert_eq!(answer(&ended), (Outcome::Published, Some(0)));
                    Takeover::OwnerGet(get(handle, AT_THE_OWNER.0))
                }
                None => Takeover::OwnerPut(ticket),
            },
            Takeover::OwnerGet(ticket) => match ended(handle, ticket) {
                Some(ended) => {
                    assert_eq!(answer(&ended), (Outcome::Complete, Some(0)));
                    assert_eq!(ended.bytes(), AT_THE_OWNER.1);
                    owners.darken(0);
                    owners.launch(1, (shard, 2, 0));
                    Takeover::StandbyOpens
                }
                None => Takeover::OwnerGet(ticket),
            },
            Takeover::StandbyOpens if serving(handle, 1) == Some(2) => {
                let (key, object) = BEHIND_THE_TAKEOVER;
                Takeover::StandbyPut(put(handle, key, object))
            }
            Takeover::StandbyPut(ticket) => match ended(handle, ticket) {
                Some(ended) => {
                    assert_eq!(
                        answer(&ended),
                        (Outcome::Published, Some(1)),
                        "the put behind the takeover"
                    );
                    Takeover::StandbyGet(get(handle, BEHIND_THE_TAKEOVER.0))
                }
                None => Takeover::StandbyPut(ticket),
            },
            Takeover::StandbyGet(ticket) => match ended(handle, ticket) {
                Some(ended) => {
                    assert_eq!(
                        answer(&ended),
                        (Outcome::Complete, Some(1)),
                        "the get behind the takeover"
                    );
                    assert_eq!(ended.bytes(), BEHIND_THE_TAKEOVER.1);
                    return false;
                }
                None => Takeover::StandbyGet(ticket),
            },
            waiting @ (Takeover::OwnerOpens | Takeover::StandbyOpens) => waiting,
        };
        true
    });
}
