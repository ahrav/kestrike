//! A hosted runtime whose one slot lists an owner and its standby.
//!
//! The cases in simulation run the runtime's body on the case's own thread over one simulated link for each endpoint, beside the owners of [`linked_owners`], and script the runtime's timer through the lock's script of it, so the turn's time, the request driver's and each caller's instant are one simulated clock. A turn of the body is one round of 100 microseconds: behind it the case's step runs, the owners' side takes its turn, and the clock moves one round on. No thread and no clock of the host decide such a case, so its rounds are the same in every run. The case of the program's own start runs the body on a polling thread over the same links, under the host's clock, and asks its requests through the program's service, as a served start does. The other cases start the runtime over the bring-up's scripted stages, or call the body with a budget of their own.

use std::ffi::OsString;
use std::mem::size_of;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::super::super::bringup::{ReleaseReport, ReleaseStage};
use super::super::super::bringup_tests;
use super::super::config::{Config, ConfigError, PrincipalKey};
use super::super::handle::{Completion, Handle, PeerRow, Shell, Taken, Ticket};
use super::super::lock::SIMULATED_US;
use super::super::runtime::{
    Failure, OnLoan, Parts, Polling, Runtime, Stage, StartError, serve, spawn,
};
use super::super::words::{Answer, Ask, Service};
use super::super::{Credential, Kind, Step, parse};
use super::{FAR_US, KEY, PROMPT, RELEASE, SEED, Scripted, config_tests, done, get, link_config};
use crate::net::driver::{DriverError, Outcome};
use crate::net::driver_tests::{LinkedOwners, OwnersSide, linked_client, linked_owners};
use crate::net::{
    ClientConfigField, ClientError, SessionObserved, SessionState, SourceSlot, SourcesError,
};
use crate::storage::{EngineBudget, EngineBudgetExceeded, PoolKind, PoolSpec};

/// One round of simulated time, in microseconds: the request driver's own scenes turn in the same rounds.
const ROUND_US: u64 = 100;

/// The rounds a case ends within: two seconds of simulated time, twenty of the configuration's backoff ceilings.
const ROUNDS: u64 = 20_000;

/// The configuration of a runtime over two links: the link's configuration as a slot of an owner and its standby, by the configuration's own cases' [`paired`](config_tests::paired), under the product's idle sleep, at which a turn asks for no wait.
fn pair_config() -> Config {
    let mut config = link_config();
    config_tests::paired(&mut config);
    config.idle_sleep_us = 0;
    config
}

/// Runs the runtime's body on this thread over one simulated link for each client of `config`, in simulated time from zero, with no owner launched. `step` runs behind each turn with the owners' side, the handle and the count of the turns finished; behind it the owners' side takes its turn at the runtime's clock, which then moves one round on. The body ends behind the step that answers false. Returns the `ReadResponse` buffers that stood free in the arena's pool behind the first turn, with the driver built and every client's source slots taken.
fn over_links(
    config: Config,
    mut step: impl FnMut(&mut OwnersSide<'_>, &Handle, u64) -> bool,
) -> u32 {
    let valid = (config.validate())
        .expect("one slot that lists an owner and its standby, a client and a peer for each");
    SIMULATED_US.set(Some(0));
    let (table, charged) = valid.table();
    let endpoints = charged.config.clients.len();
    let shell = Shell::new(table, endpoints);
    let handle = shell.handle();
    let pools = charged.config.dataplane.pools.clone();
    let reserve = charged.config.dataplane.reserve;
    let mut free = None;
    linked_owners(SEED, &pools, reserve, endpoints, 0, |linked| {
        let LinkedOwners {
            mut end,
            arena,
            view,
            releases,
            mut owners,
        } = linked;
        // Each client's boot nonce is its own: the driver's build refuses a fill that hands two clients one.
        let mut drawn = 0;
        let nonce = |nonce: &mut [u8; 16]| {
            drawn += 1;
            *nonce = [0xC0 + drawn; 16];
            Ok(())
        };
        let parts = Parts {
            view,
            releases,
            arena,
        };
        let (mut budget, mut turns, mut closed) = (charged.budget, 0, false);
        let between = |_| {
            turns += 1;
            free.get_or_insert_with(|| arena.pools().pool(PoolKind::ReadResponse).free_count());
            let more = step(&mut owners, &handle, turns);
            owners.turn(handle.now_us());
            SIMULATED_US.set(Some(turns * ROUND_US));
            if !more {
                closed = true;
                shell.lock.close();
            }
        };
        let loan = OnLoan::new(&mut end);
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
    SIMULATED_US.set(None);
    free.expect("the body took a turn")
}

/// The count of rows the runtime holds, and what its read wrote into a slice of two: nothing until a turn has finished, and a place past the count stays as it stands here, under a slot no configuration lists and with no session.
fn rows(handle: &Handle) -> (usize, [PeerRow; 2]) {
    let stood = PeerRow {
        slot: u32::MAX,
        admitted: false,
        fault: None,
        other_version: None,
        session: SessionObserved {
            state: SessionState::Idle,
            activations: 0,
            active: None,
        },
    };
    let mut rows = [stood; 2];
    let count = handle.peers(&mut rows);
    (count, rows)
}

/// The shard generation of the session that `endpoint`'s last activating READY declared, where that READY named the slot's declared shard and the session is active.
fn serving(handle: &Handle, endpoint: usize) -> Option<u64> {
    let row = rows(handle).1[endpoint];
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
    /// The standby stands at endpoint 1 under the higher tenure: the case waits for the standby's session.
    StandbyOpens,
    StandbyPut(Ticket),
    StandbyGet(Ticket),
}

/// A hosted client follows a takeover with no restart. The runtime's one slot lists an owner, at endpoint 0, and its standby, at endpoint 1, where no host answers while the owner serves. The owner answers a put and a get of its bytes. Then the standby starts at endpoint 1 under the slot's shard at a higher tenure, the takeover, over a storage of its own. Behind the standby's READY the same runtime, never stopped and never started again, publishes a put and reads its bytes back, each answered by endpoint 1, an endpoint its slot lists. A configuration check that takes one endpoint alone refuses this configuration, and a start that hands its request driver one endpoint alone never opens a session with the standby, so the case's wait for the standby's session runs out.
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
            Takeover::OwnerOpens if turn == 1 => {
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

/// The rows of a slot of two read each endpoint's own session, and no datagram of a listed endpoint is a stranger's. Behind the first turn the read gives two rows, each under slot 0, with no admission and no session. An owner then stands at endpoint 0 under the slot's shard at generation 1 and a standby at endpoint 1 at generation 2, each from a boot nonce of its own. Behind both READYs each row reads admitted, under no fault, behind one activation, with its own endpoint's boot nonce, the declared shard and its own tenure, and the snapshot counts no stranger, since each datagram came from an endpoint the slot lists. A runtime that holds one row, that shows the first endpoint's session in both, or that files the standby's datagrams under no endpoint, fails here. The arena's pool of 9 `ReadResponse` buffers stands with one buffer free behind the first turn: each of the two clients took 4 of them as its source slots, where a start that gives the first client every buffer leaves none free.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_rows_of_a_slot_of_two_read_each_endpoint_s_session_and_count_no_stranger() {
    let mut config = pair_config();
    let sources = |pool: &&mut PoolSpec| pool.kind == PoolKind::ReadResponse;
    (config.dataplane.pools.iter_mut().find(sources))
        .expect("the link's configuration has a read-response pool")
        .count = 9;
    let shard = config.slots[0].shard;
    let free = over_links(config, |owners, handle, turn| {
        assert!(
            turn < ROUNDS,
            "both endpoints serve within the case's rounds"
        );
        let (count, read) = rows(handle);
        assert_eq!(count, 2, "one row for each endpoint the slot lists");
        if turn == 1 {
            for row in read {
                assert_eq!((row.slot, row.admitted, row.fault), (0, false, None));
                assert_eq!((row.session.activations, row.session.active), (0, None));
            }
            owners.launch(0, (shard, 1, 0));
            owners.launch(1, (shard, 2, 0));
            return true;
        }
        if serving(handle, 0).is_none() || serving(handle, 1).is_none() {
            return true;
        }
        for (row, (nonce, generation)) in read.iter().zip([(0xA0, 1), (0xA1, 2)]) {
            assert_eq!((row.slot, row.admitted, row.fault), (0, true, None));
            assert_eq!(row.session.activations, 1, "{row:?}");
            let active = row.session.active.expect("an active session");
            assert_eq!(active.owner_nonce, [nonce; 16], "{row:?}");
            assert_eq!(active.shard.get(), shard, "{row:?}");
            assert_eq!(active.tenure.generation.get(), generation, "{row:?}");
        }
        assert_eq!(handle.counters().strangers, 0);
        false
    });
    assert_eq!(free, 1, "each client took 4 of the pool's 9 buffers");
}

/// The seed and the cycle of the request words the program's service is asked, and the limit of each, far above a case's own run time.
const WORDS_SEED: u32 = 7;
const WORDS_CYCLE: u32 = 3;
const LIMIT: Duration = Duration::from_secs(30);

/// The configuration of the program's own start of two owners over the links: `Start::hosted` of words the program's reader parsed. The words give the link client's principal and, for each of the two peers, its endpoint identifier, the one every owner of the fixtures holds, the shard every owner of the fixtures announces and two request slots, and their pools hold two clients: sixteen source buffers, eight for each, and receive buffers for each client's 64 fetch boxes beside a reserve of one batch. The credential is the link client's key at its epoch.
fn served_pair() -> Config {
    let (client, key, epoch) = linked_client(8);
    let (identifier, principal) = (client.endpoint, client.principal);
    let shard = crate::storage::store_tests::shard().get();
    let line = format!(
        "serve --state /var/lib/kestrike/client/state \
         --mappings /var/lib/kestrike/client/mappings \
         --peer 10.0.2.7:9000 --endpoint {identifier} \
         --peer 10.0.2.8:9000 --endpoint {identifier} \
         --shard {shard} --principal {principal} \
         --key-file /var/lib/kestrike/client/principal.key --slots 2 --idle-sleep-us 1000 \
         --pool read-response:16x16384 --pool packet-receive:136x16384 \
         --pool packet-header:8x4096 --page 2M --node 0 --reserve 8 --descriptors 6 \
         --batch 8 --port 7000 --hugepage-dir /dev/hugepages --engine-bytes 67108864 \
         --recovery-ms 60000 --teardown-ms 45000 --no-iommu refused"
    );
    let Ok(Step::Start(Kind::Serve, start)) = parse(line.split(' ').map(OsString::from)) else {
        panic!("the words name a served start of two owners: {line}");
    };
    start.hosted(&Credential {
        key: PrincipalKey::from_bytes(key),
        epoch,
    })
}

/// What the case of the program's own start asks of the owners' side, which the polling thread carries out between two turns.
#[derive(Debug, Clone, Copy)]
enum Asked {
    /// An owner starts at the endpoint, under the slot's shard at the shard generation.
    Launch(usize, u64),
    /// The owner at the endpoint ends as a process that stops, and none starts in its place.
    End(usize),
}

/// A runtime from `config` over one simulated link for each of its clients, beside the owners of [`linked_owners`], whose stores hold the largest object the configuration's table holds, in the form [`link_start`](super::link_start) gives a runtime over one link: the polling thread builds the links and the driver's side and runs the runtime's body over the lent transport. Between two turns it carries out the order `asked` holds, where it holds one, and then turns the owners' side. The links have no stage to release, so the thread reports a release of the port's proven stop alone.
fn owners_start(config: Config, asked: &Arc<Mutex<Option<Asked>>>) -> Runtime {
    let valid = config.validate();
    let (table, charged) = valid.expect("the words give a configuration").table();
    let endpoints = charged.config.clients.len();
    let shell = Shell::new(table, endpoints);
    let asked = Arc::clone(asked);
    let started = spawn(shell, move |shell, tell| {
        let pools = charged.config.dataplane.pools.clone();
        let reserve = charged.config.dataplane.reserve;
        let (shard, store_body) = (charged.config.slots[0].shard, charged.config.body_cap);
        linked_owners(SEED, &pools, reserve, endpoints, store_body, |linked| {
            let LinkedOwners {
                mut end,
                arena,
                view,
                releases,
                mut owners,
            } = linked;
            // Each client's boot nonce is its own: the driver's build refuses a fill that hands two clients one.
            let mut drawn = 0;
            let nonce = |nonce: &mut [u8; 16]| {
                drawn += 1;
                *nonce = [0xC0 + drawn; 16];
                Ok(())
            };
            let parts = Parts {
                view,
                releases,
                arena,
            };
            let mut budget = charged.budget;
            let between = |_| {
                let now_us = shell.lock.now_us();
                // The order is taken and carried out under its lock, so the case that reads it gone reads it done.
                let mut order = asked.lock().unwrap_or_else(PoisonError::into_inner);
                match order.take() {
                    Some(Asked::Launch(endpoint, generation)) => {
                        owners.launch(endpoint, (shard, generation, 0));
                    }
                    Some(Asked::End(endpoint)) => owners.end(endpoint, now_us),
                    None => {}
                }
                drop(order);
                owners.turn(now_us);
            };
            let lent = || tell.send(Ok(Vec::new()));
            let loan = OnLoan::new(&mut end);
            let served = serve(
                &charged,
                shell,
                loan,
                parts,
                &mut budget,
                nonce,
                lent,
                between,
            );
            if let Err((stage, cause)) = served {
                let release = Ok(ReleaseReport::default());
                tell.send(Err(StartError::stage(stage, cause, release, Vec::new())));
            }
        });
        let stages = vec![ReleaseStage::PortStop];
        Ok(ReleaseReport { stages })
    });
    started.expect("the runtime starts over the links")
}

/// Hands the owners' side `order` and returns once the polling thread carried it out, between two of its turns.
fn ordered(asked: &Mutex<Option<Asked>>, order: Asked) {
    let held = || asked.lock().unwrap_or_else(PoisonError::into_inner);
    *held() = Some(order);
    let began = Instant::now();
    while held().is_some() {
        let prompt = began.elapsed() < PROMPT;
        assert!(prompt, "the polling thread carries out {order:?}");
        thread::sleep(Duration::from_micros(200));
    }
}

/// Returns once `endpoint`'s row, as a finished turn left it, reads an active session of the slot's declared shard at the shard generation `generation`.
fn serves_at(handle: &Handle, endpoint: usize, generation: u64) {
    let began = Instant::now();
    while serving(handle, endpoint) != Some(generation) {
        assert!(
            began.elapsed() < PROMPT,
            "endpoint {endpoint} serves at generation {generation}: {:?}",
            rows(handle)
        );
        thread::sleep(Duration::from_micros(200));
    }
}

/// The fact that a complete get of the exercise's object `number` of `generation`, with `body` bytes of body, leaves in a reply: the object's name, `Complete`, and the SHA-256 of its metadata's length and its bytes. The bytes are the content generator's behind the key's 32, 48 of metadata and then the body, so the fact is formed here from the generator and SHA-256 alone, and from no function of the words' module.
fn read_fact(number: u8, generation: u32, body: usize) -> String {
    let object = crate::soak::content(number, generation, 32 + 48 + body);
    let mut hash = Sha256::new();
    hash.update(48_u32.to_be_bytes());
    hash.update(&object[32..]);
    let digest = hash.finalize();
    let digits: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{number}.{generation}:Complete:{digits}")
}

/// The text of the pair `fact` in a reply's line, whose pairs stand a space apart behind its first word.
fn fact_of<'r>(reply: &'r str, fact: &str) -> &'r str {
    let mut pairs = reply
        .split(' ')
        .skip(1)
        .filter_map(|pair| pair.split_once('='));
    let found = pairs.find(|(name, _)| *name == fact);
    found.map_or_else(
        || panic!("the reply holds {fact}: {reply}"),
        |(_, text)| text,
    )
}

/// The program's own start of two owners follows a takeover through its service, with no restart. The configuration is the one the program builds from two `--peer` words and an `--endpoint` for each, and the requests are the program's request words, each answered by one [`Service`] through the runtime's handle, as a served start answers them. Each reply reads `ok` and is held to its fact, which this case forms by the content generator and SHA-256 alone. An owner stands at endpoint 0 at generation 1: `fill` publishes the fill set's four objects and `get` reads those four. That owner's process then stops, and an owner starts at endpoint 1 at generation 2 over a storage of its own, which holds no object. Once endpoint 1's row reads its session, with no request asked meanwhile, the same service answers `fill`, `put` and `get`: the second `fill` stands there since `get` walks the fill set, and the `get` behind the put reads five objects, the fill set's four and the put's, which the get at the owner could not read. A get of the put's key at the handle then completes with the object's bytes and names endpoint 1 as its decider. A start whose second client stood under another endpoint identifier than the words give for its peer opens no session with the standby, so the wait for endpoint 1's row runs out; one that listed the first client alone is no configuration of two peers.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_program_s_start_of_two_owners_answers_its_request_words_behind_a_takeover() {
    let asked = Arc::default();
    let runtime = owners_start(served_pair(), &asked);
    let (handle, mut service) = (runtime.handle(), Service::default());
    let mut step = |ask: Ask, fact: &str, place: &str| {
        let Answer::Reply(reply) = service.answer(ask, &handle) else {
            panic!("{ask:?} asks for no stop");
        };
        assert!(reply.starts_with("ok "), "{ask:?} {place}: {reply}");
        fact_of(&reply, fact).to_owned()
    };
    let (seed, limit) = (WORDS_SEED, LIMIT);
    let (fill, read) = (
        Ask::Fill { seed, limit },
        Ask::Get {
            seed,
            killed: false,
            limit,
        },
    );
    // The facts of the fill set, whose four objects are numbered from 1 at the seed's generation, with the body lengths the exercise states.
    let numbered = [8_192, 15_743, 200_000, 241_011].into_iter().zip(1_u8..);
    let (published, filled): (Vec<_>, Vec<_>) = numbered
        .map(|(body, number)| {
            let published = format!("{number}.{seed}:Published");
            (published, read_fact(number, seed, body))
        })
        .unzip();
    let (published, filled) = (published.join(","), filled.join(","));
    ordered(&asked, Asked::Launch(0, 1));
    serves_at(&handle, 0, 1);
    assert_eq!(step(fill, "fill", "at the owner"), published);
    assert_eq!(step(read, "get", "at the owner"), filled);
    // The takeover: the owner's process stops, and the standby serves the shard at the higher tenure.
    ordered(&asked, Asked::End(0));
    ordered(&asked, Asked::Launch(1, 2));
    serves_at(&handle, 1, 2);
    assert_eq!(step(fill, "fill", "behind the takeover"), published);
    let put = Ask::Put {
        seed,
        cycle: WORDS_CYCLE,
        place: 0,
        limit,
    };
    // The put's object: number 100, the first place of its cycle, at the generation of the seed and the cycle, with 30,000 bytes of body.
    let generation = WORDS_SEED + WORDS_CYCLE;
    let named = format!("100.{generation}:Published");
    assert_eq!(step(put, "put", "behind the takeover"), named);
    let behind = format!("{filled},{}", read_fact(100, generation, 30_000));
    assert_eq!(
        step(read, "get", "behind the takeover"),
        behind,
        "the get behind the put reads the fill set and the put's object"
    );
    // The put's object by the content generator alone: its first 32 bytes are the key and its next 48 and 30,000 are the metadata and the body.
    let object = crate::soak::content(100, generation, 32 + 48 + 30_000);
    let key = <[u8; 32]>::try_from(&object[..32]).expect("a key of 32 bytes");
    let ended = done(handle.wait(get(&handle, key)));
    assert_eq!(
        (ended.outcome(), ended.endpoint()),
        (Outcome::Complete, Some(1)),
        "the get of the put behind the takeover"
    );
    assert!(ended.bytes() == &object[32..], "the put's own bytes");
    drop(ended);
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// Puts `bytes`, 48 of metadata and then the body, under `key` at the cache version `version`, through `handle` and by no word, and holds that put to `Published`: the plant of an owner that answers a key with other bytes than a start put last.
fn planted(handle: &Handle, key: [u8; 32], version: u64, bytes: &[u8]) {
    let mut lent = handle.lend().expect("an entry is free");
    assert!(lent.write(bytes), "the object fits the caps");
    let deadline_us = handle.now_us() + FAR_US;
    let body = bytes.len() as u32 - 48;
    let submitted = lent.put(key, version, 48, body, 60_000, 0, deadline_us);
    let ticket = submitted.expect("the table takes the put").ticket;
    let ended = done(handle.wait(ticket));
    assert_eq!(ended.outcome(), Outcome::Published, "the plant");
}

/// The program's own start of two owners reads a replaced key behind a takeover by what the standby holds. An owner stands at endpoint 0; the service fills, puts two objects and replaces the first by `replace` and the second by `purge-replace`, and a `get` names both `later`. The owner's process stops, the standby serves at the higher tenure, and a third `put` meets the change at endpoint 1.
///
/// The standby holds nothing of the earlier tenure, so the `get` names both keys `missing`, counts two and passes. Then the standby answers the first key with its first bytes, which this case plants: the `get` reads `failed` with `check:earlier`, and told that the earlier owner was killed it reads `ok`, names the key `earlier` and counts it. The first bytes under the key that `purge-replace` put then fail the `get` with `check:purged` under that word as well. Each fact is formed here by the content generator and SHA-256 alone: a key's later bytes are the generator's behind its key's 32 and its first write's 30,048.
///
/// The case rejects a `get` that fails a replaced key's miss behind a takeover, one that passes its first bytes with no word, one that fails them under the word, and one that passes a purged version.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_program_s_start_of_two_owners_reads_a_replaced_key_behind_a_takeover_by_what_the_standby_holds()
 {
    let asked = Arc::default();
    let runtime = owners_start(served_pair(), &asked);
    let (handle, mut service) = (runtime.handle(), Service::default());
    let mut step = |ask: Ask| {
        let Answer::Reply(reply) = service.answer(ask, &handle) else {
            panic!("{ask:?} asks for no stop");
        };
        reply
    };
    let (seed, cycle, limit) = (WORDS_SEED, WORDS_CYCLE, LIMIT);
    let put = |place: u8| Ask::Put {
        seed,
        cycle,
        place,
        limit,
    };
    let replace = |place: u8, purge: bool| Ask::Replace {
        seed,
        cycle,
        place,
        purge,
        limit,
    };
    let get = |killed: bool| Ask::Get {
        seed,
        killed,
        limit,
    };
    let generation = WORDS_SEED + WORDS_CYCLE;
    // An object's two writes and its key, by the content generator alone.
    let written = |number: u8| {
        let bytes = crate::soak::content(number, generation, 32 + 2 * 30_048);
        let key = <[u8; 32]>::try_from(&bytes[..32]).expect("a key of 32 bytes");
        (
            key,
            bytes[32..32 + 30_048].to_vec(),
            bytes[32 + 30_048..].to_vec(),
        )
    };
    let named = |number: u8, what: &str| {
        let mut hash = Sha256::new();
        hash.update(48_u32.to_be_bytes());
        hash.update(written(number).2);
        let digits: String = (hash.finalize().iter())
            .map(|byte| format!("{byte:02x}"))
            .collect();
        match what {
            "later" => format!("{number}.{generation}:Complete:{digits}:later"),
            "earlier" => format!("{}:earlier", read_fact(number, generation, 30_000)),
            _ => format!("{number}.{generation}:Missing:-:missing"),
        }
    };
    let puts = |reply: &str| -> Vec<String> {
        let gets = fact_of(reply, "get").split(',').skip(4);
        gets.map(str::to_owned).collect()
    };
    ordered(&asked, Asked::Launch(0, 1));
    serves_at(&handle, 0, 1);
    let ahead = [
        Ask::Fill { seed, limit },
        put(0),
        put(1),
        replace(0, false),
        replace(1, true),
    ];
    for ask in ahead {
        let reply = step(ask);
        assert!(reply.starts_with("ok "), "{ask:?} at the owner: {reply}");
    }
    let got = step(get(false));
    assert!(got.starts_with("ok "), "{got}");
    assert_eq!(puts(&got), [named(100, "later"), named(101, "later")]);
    assert_eq!(fact_of(&got, "replaced"), "later:2,earlier:0,missing:0");
    // The takeover: the owner's process stops, and the standby serves the shard at the higher tenure.
    ordered(&asked, Asked::End(0));
    ordered(&asked, Asked::Launch(1, 2));
    serves_at(&handle, 1, 2);
    let met = step(put(2));
    assert!(met.starts_with("ok "), "the put behind the takeover: {met}");
    let third = read_fact(102, generation, 30_000);
    let got = step(get(false));
    assert!(got.starts_with("ok "), "{got}");
    let missed = [named(100, "missing"), named(101, "missing"), third.clone()];
    assert_eq!(puts(&got), missed);
    assert_eq!(fact_of(&got, "replaced"), "later:0,earlier:0,missing:2");
    // The standby answers the first key with its first bytes.
    let (key, first, _) = written(100);
    planted(&handle, key, 1, &first);
    let got = step(get(false));
    assert!(got.starts_with("failed code=check:earlier "), "{got}");
    let got = step(get(true));
    assert!(got.starts_with("ok "), "{got}");
    let earlier = [named(100, "earlier"), named(101, "missing"), third];
    assert_eq!(puts(&got), earlier);
    assert_eq!(fact_of(&got, "replaced"), "later:0,earlier:1,missing:1");
    // And the purged key with its first bytes, at a version its purge did not name.
    let (key, first, _) = written(101);
    planted(&handle, key, 3, &first);
    for killed in [false, true] {
        let got = step(get(killed));
        assert!(
            got.starts_with("failed code=check:purged "),
            "killed {killed}: {got}"
        );
        assert_eq!(fact_of(&got, "replaced"), "later:0,earlier:2,missing:0");
    }
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// The scripted stages' configuration as a slot of an owner and its standby whose standby's client holds `boxes` fetch boxes and `slots` request slots, beside the owner's 4 boxes and 2 request slots, over 36 data buffers of the receive pool.
fn scripted_pair(boxes: u32, slots: u32) -> Config {
    let mut config = config_tests::config();
    config_tests::paired_at_one_address(&mut config);
    (config.clients[1].fetch.boxes, config.clients[1].caps.slots) = (boxes, slots);
    config
}

/// The start itself, over the bring-up's scripted stages, builds a slot of an owner and its standby whose clients differ: the standby's request-slot cap, 3, is above the owner's 2, and its batch, 1, is below the owner's 2. The start returns behind the sixteen stages with no owner reachable, as a start of one endpoint does: the polling thread made a release board for each client, each of the three request slots every client's table has, and built the driver over both, each client from its own value. A get ends `OwnerUnavailable` with nothing sent, and the stop releases every stage in order behind the port's proven stop. The case fails against a start that makes one board, or boards of the first client's two request slots, which its driver's stage refuses, and against a load or a driver's build that holds a slot's clients to one batch, which refuses this slot.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_of_a_slot_of_an_owner_and_its_standby_stands_over_the_scripted_stages() {
    let scene = Scripted::new();
    let mut config = scripted_pair(4, 3);
    config.clients[1].batch = 1;
    let started = scene.start(config, None, None);
    let runtime = started.expect("the start returned with no owner reachable");
    let stages: Vec<_> = runtime.stages().iter().map(|(stage, _)| *stage).collect();
    assert_eq!(stages, bringup_tests::UP);
    let handle = runtime.handle();
    let completion = done(handle.wait(get(&handle, KEY)));
    assert_eq!(completion.outcome(), Outcome::OwnerUnavailable);
    assert_eq!((completion.status(), completion.endpoint()), (None, None));
    drop(completion);
    let report = runtime.stop();
    assert_eq!(report.outcome, Outcome::Stopped);
    let release = report.release.expect("the stop joined its polling thread");
    let release = release.expect("the release ran to its end");
    assert_eq!(release.stages, RELEASE);
}

/// The fetch boxes of a slot's clients are held together to the receive pool's data buffers, at load, and a standby's upload retry interval of zero is refused at the start's driver stage. The receive pool of the scripted pair holds 38 buffers of which the reserve keeps 2, so 36 serve data. With the owner's 4 boxes, a standby of 32 boxes starts; a standby of 33 is refused as the configuration's `Boxes`, though each client's boxes are within the 36, with the reserve not called and no stage reached, so a pool sized for one endpoint is refused for two and the corrected slot starts in the same process. The standby's upload interval of zero is turned away by no check of the configuration, whose one read of that interval holds the silence floor at or above it: the start reaches the driver's stage, behind the bring-up's stages, where the standby's engine client refuses it.
///
/// The case rejects a start that leaves the boxes together to the driver's stage, which stands behind the point where the process's one start is spent, and a driver's build that reads the owner's interval alone.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_fetch_boxes_of_both_clients_are_held_to_the_receive_pool_at_load_and_a_standby_s_upload_interval_at_the_driver_s_stage()
 {
    let fitting = Scripted::new().start(scripted_pair(32, 2), None, None);
    let runtime = fitting.expect("36 boxes over 36 data buffers start");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
    let scene = Scripted::new();
    let refused = scene.start(scripted_pair(33, 2), None, None).err();
    assert_eq!(refused, Some(StartError::Config(ConfigError::Boxes)));
    assert_eq!(scene.counts(), (0, 0), "no reservation and no stage");
    let corrected = scene.start(scripted_pair(32, 2), None, None);
    let runtime = corrected.expect("the corrected slot starts in the same process");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
    let scene = Scripted::new();
    let mut unheld = scripted_pair(4, 2);
    unheld.clients[1].upload.retry_us = 0;
    let refused = scene.start(unheld, None, None).err();
    let Some(StartError::Stage(refusal)) = refused else {
        panic!("a standby's upload interval of zero is refused at a stage: {refused:?}");
    };
    assert_eq!(refusal.stage, Stage::Driver);
    let interval = ClientError::Config(ClientConfigField::UploadRetryUs);
    assert_eq!(
        refusal.cause,
        Failure::Driver(DriverError::Client(interval))
    );
}

/// The scripted pair whose clients differ: the standby's request-slot cap, 3, is above the owner's 2, so the kept shape is the standby's, and its batch, 1, is below the owner's 2.
fn differing_pair() -> Config {
    let mut config = scripted_pair(4, 3);
    config.clients[1].batch = 1;
    config
}

/// EQUALITY, FOR A SLOT OF TWO: a start of an owner and its standby whose `dataplane.engine_bytes` equals the public sum comes up over the scripted stages, and its budget reads that sum as used where the start returns. The start builds a release board, source slots, a request table and the client's own tables for each of the two clients, and the budget's own count, which each of those constructors debits, is the reference. A sum that counted the first client's parts once, or sized a client's parts by the other's values, misses the count: the clients differ in their batch and their request slots.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_of_a_slot_of_two_at_its_public_sum_comes_up_with_its_budget_s_use_at_the_sum() {
    let pair = differing_pair();
    let one = config_tests::whole(&config_tests::config());
    assert!(config_tests::whole(&pair) > one, "a second client charges");
    super::started_at_its_sum(pair);
}

/// ONE BYTE SHORT, FOR A SLOT OF TWO: the same slot with one byte less than its public sum is refused at load as the configuration's, naming `dataplane.engine_bytes` with the bytes needed, the limit and the upload core, the last of the parts, and no polling thread reaches a stage. The same process then starts with the sum, and the start's budget reads the sum as used.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_slot_of_two_one_byte_short_of_its_whole_is_refused_at_load_and_the_whole_then_starts() {
    let whole = config_tests::whole(&differing_pair());
    let scene = Scripted::new();
    let mut short = differing_pair();
    short.dataplane.engine_bytes = whole - 1;
    let refused = scene.start(short, None, None).err();
    let Some(StartError::Config(ConfigError::EngineBytes { exceeded, part })) = refused else {
        panic!("one byte short of the whole is refused at load: {refused:?}");
    };
    assert_eq!(
        (exceeded.used + exceeded.requested, exceeded.limit),
        (whole, whole - 1),
        "the bytes needed and the limit"
    );
    assert_eq!(part, "upload core", "the first part past the limit");
    assert_eq!(scene.reached.load(Ordering::SeqCst), 0, "no stage ran");
    let mut exact = differing_pair();
    exact.dataplane.engine_bytes = whole;
    let runtime = scene.start(exact, None, None);
    let runtime = runtime.expect("the same process starts with the whole as its limit");
    assert_eq!(runtime.charged(), whole, "the budget's use at the start");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// The scripted pair whose clients differ in the two windows that size a client's own tables, under the owner's two request slots and its batch of two for both: the owner's session window is 4 fragments and its fetch window 2, the standby's session window is 65 fragments and its fetch window 4. The standby's values are the larger of each pair, so its sessions and its fetch core charge more than the owner's.
fn pair_of_other_windows() -> Config {
    let mut config = scripted_pair(4, 2);
    config.clients[0].fetch.window = 2;
    config.clients[1].caps.window = 65;
    config
}

/// EQUALITY, FOR A SLOT OF TWO WHOSE WINDOWS DIFFER: a start of an owner and its standby that differ in their session window and their fetch window comes up over the scripted stages with `dataplane.engine_bytes` at the public sum, and its budget reads that sum as used where the start returns. The budget's own count, which each client's sessions and fetch core debit by that client's values, is the reference. A sum that sized each client's sessions by the first client's session window, or each client's fetch core by the first client's fetch window, states less than this start charges, and the start at that sum is refused at the stage whose charge passes it; the pair that differs in its batch and its request slots passes such a sum, since its clients share both windows.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_of_a_slot_of_two_whose_windows_differ_comes_up_with_its_budget_s_use_at_the_sum() {
    let pair = pair_of_other_windows();
    let (owner, standby) = (pair.clients[0], pair.clients[1]);
    assert!(
        owner.caps.window < standby.caps.window && owner.fetch.window < standby.fetch.window,
        "premise: the standby's two windows are above the owner's"
    );
    assert_eq!(
        (owner.caps.slots, owner.batch),
        (standby.caps.slots, standby.batch),
        "premise: the clients share their request slots and their batch"
    );
    super::started_at_its_sum(pair);
}

/// Each client's source slots debit the start's one budget. Over two links, the body debits the polling side's storage and then, for each client in turn, the records of its 4 source slots. A budget one byte short of the second client's slots refuses the body at its memory stage with the budget's own refusal of that share, behind the first client's debit, and the first client's buffers go back to the pool. A budget of exactly both shares passes them, and the next charge, the shard routes', refuses. A start that charges the first client's slots alone, or that keeps a refused start's earlier shares out of the pool, fails here.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_client_s_source_slots_debit_the_start_s_one_budget() {
    let valid = pair_config().validate();
    let (table, charged) = valid.expect("the slot of two is a configuration").table();
    let shell = Shell::new(table, charged.config.clients.len());
    let pools = charged.config.dataplane.pools.clone();
    let reserve = charged.config.dataplane.reserve;
    let polling = Polling::bytes(charged.config.entries).expect("a count that forms");
    let share = 4 * size_of::<SourceSlot<'_>>();
    linked_owners(SEED, &pools, reserve, 2, 0, |linked| {
        let LinkedOwners {
            mut end,
            arena,
            view,
            releases,
            ..
        } = linked;
        let fixed = |nonce: &mut [u8; 16]| {
            *nonce = [0xC0; 16];
            Ok(())
        };
        let parts = || Parts {
            view,
            releases,
            arena,
        };
        let unlent = || panic!("a refused body lends nothing");
        let free = || arena.pools().pool(PoolKind::ReadResponse).free_count();
        let limit = polling + 2 * share - 1;
        let mut short = EngineBudget::new(limit);
        let loan = OnLoan::new(&mut end);
        let refused = serve(
            &charged,
            &shell,
            loan,
            parts(),
            &mut short,
            fixed,
            unlent,
            |_| {},
        );
        let exceeded = SourcesError::Budget(EngineBudgetExceeded {
            limit,
            used: polling + share,
            requested: share,
        });
        assert_eq!(refused, Err((Stage::Memory, Failure::Sources(exceeded))));
        assert_eq!(
            free(),
            8,
            "the first client's buffers went back to the pool"
        );
        let mut exact = EngineBudget::new(polling + 2 * share);
        let loan = OnLoan::new(&mut end);
        let refused = serve(
            &charged,
            &shell,
            loan,
            parts(),
            &mut exact,
            fixed,
            unlent,
            |_| {},
        );
        assert!(
            matches!(refused, Err((Stage::Memory, Failure::Budget(_)))),
            "the next charge refuses: {refused:?}"
        );
        assert_eq!(exact.used(), polling + 2 * share, "both shares are debited");
    });
}
