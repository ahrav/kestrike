//! A steady GET stream over a volume whose read operations outnumber its read commands: each key's GET completes, with
//! its object's exact bytes, within the turn bound [`stream`] derives.
//!
//! One client keeps one GET live for each of `keys` objects and issues a key's next GET once the last one ends. The
//! device ticks every `step` owner turns, so a read can hold its command across owner turns. A volume that gives a
//! freed command to the read the owner admitted in the same turn fails the bound: the other keys' reads keep waiting
//! for a command.

use std::cell::RefCell;
use std::rc::Rc;

use crate::index::ShardIndex;
use crate::storage::device::identify_fixture::StatedHdd;
use crate::storage::owner_fixture::{
    Device, Shape, SimControl, TestPlatform, arena, publish, storage_sharing_reads,
};
use crate::storage::{BufferArena, EngineBudget, Storage, WorkBudget};

use super::client::ClientConfig;
use super::client::{Client, SessionState};
use super::fetch::{FetchConfig, Outcome, Releases};
use super::link::{Faults, LinkEnd, Net, network};
use super::owner::{Bundle, Keys, Owner, OwnerConfig};
use super::owner_tests::{
    CAPS, Mux, OWNER, PRINCIPALS, TestOwner, client_config, collect, configured_client, entries,
    key, open, payload, pool,
};
use super::packet::PacketPool;
use super::requests::RequestId;
use super::serve::ServeConfig;
use super::session::Caps;

/// Each object's bytes, read by one command.
const LEN: usize = 900;
/// Turns the stream runs after the session opens.
const TURNS: u64 = 1_500;
/// The GETs' one deadline, past the stream's end.
const WAIT_US: u64 = 30_000_000;

fn start<'s, 'a, 'm>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
    receive: &'m PacketPool<'a>,
    objects: &[Vec<u8>],
    end: LinkEnd<'a>,
    config: OwnerConfig,
) -> (TestOwner<'s, 'a, 'm>, SimControl) {
    let mut device = Device::new(storage, buffers);
    for (n, payload) in objects.iter().enumerate() {
        publish(storage, &mut device, &key(n as u8 + 1), 0, payload);
        storage
            .service_fills(ShardIndex(0), 2, &mut WorkBudget::new(1 << 12))
            .unwrap();
    }
    let Device { volume, control } = device;
    let cache = storage.issue_cache().unwrap();
    let registration = cache.register().unwrap();
    let keys = Keys {
        principals: &PRINCIPALS[..1],
        entries: &entries()[..1],
        epoch: 1,
        put: &[],
    };
    let owner = Owner::start(
        config,
        Bundle {
            cache,
            registration,
            volume,
        },
        keys,
        Mux::new(vec![end]),
        receive,
        &mut EngineBudget::new(1 << 26),
    )
    .map_err(|refused| refused.error)
    .unwrap();
    (owner, control)
}

fn turn<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    owner: &mut TestOwner<'_, '_, '_>,
    control: &SimControl,
    net: &Rc<RefCell<Net<'_>>>,
    turn: u64,
    step: u64,
) {
    let now = turn * 100;
    net.borrow_mut().advance(turn);
    let _ = client.poll(now);
    if turn.is_multiple_of(step) {
        control.tick(64);
    }
    owner.poll(now);
}

/// `stream` returns per-key GET completion counts with `keys` read operations, `read_commands` shared commands, and
/// `step` turns between device ticks.
///
/// # Panics
///
/// When a GET ends other than `Complete` with its object's exact bytes, or a key's GET stays live for the bound's turns.
fn stream(keys: u8, read_commands: u32, step: u64) -> Vec<u32> {
    stream_visited(keys, read_commands, step, 0, LEN).0
}

fn stream_visited(
    keys: u8,
    read_commands: u32,
    step: u64,
    read_ahead: u8,
    len: usize,
) -> (Vec<u32>, u64, u64) {
    let storage = storage_sharing_reads(
        Shape {
            units: 256,
            slots: 32,
        },
        8192,
        (u32::from(keys), read_commands),
        read_ahead,
    );
    let buffers = arena((2 + u32::from(read_ahead)) * u32::from(keys) + 4);
    let receive = pool();
    let client_pool = super::packet::test_pool(8 * u32::from(keys) + 32, 8).unwrap();
    let releases = Releases::new(u32::from(keys), &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8400, 1, [Faults::default(); 2]);
    let objects: Vec<Vec<u8>> = (0..keys).map(|n| payload(len, 40 + u64::from(n))).collect();
    let slots = u32::from(keys);
    let caps = Caps { slots, ..CAPS };
    let config = OwnerConfig {
        caps,
        request_slots: slots,
        peer_requests: slots,
        serve: ServeConfig {
            slots,
            ..OWNER.serve
        },
        ..OWNER
    };
    let (mut owner, control) = start(&storage, &buffers, &receive, &objects, owner_end, config);
    let base = client_config(0);
    let mut client = configured_client(
        0,
        ClientConfig {
            caps,
            fetch: FetchConfig {
                boxes: base.fetch.window * slots,
                ..base.fetch
            },
            ..base
        },
        &client_pool,
        &releases,
        client_end,
        Box::default(),
        super::auth::os_entropy,
        super::client_tests::routes(),
    );
    let nets = [net];
    let opened = open(&mut client, &mut owner, &control, &nets, 0);
    assert_eq!(client.state(), SessionState::Active);
    // Each of the at most `keys - 1` reads ahead holds a command for at most `step` turns; the 40 turns cover the GET's
    // way to the owner and its frames' way back.
    let bound = (u64::from(keys) + 1) * step + 40;
    let mut completed = vec![0; usize::from(keys)];
    let mut live: Vec<Option<(RequestId, u64, Vec<u8>)>> = vec![None; usize::from(keys)];
    for at in opened..opened + TURNS {
        for (n, get) in live.iter_mut().enumerate() {
            if get.is_none() {
                let id = client
                    .get(key(n as u8 + 1), 0, 1 << 20, at * 100, WAIT_US)
                    .unwrap();
                *get = Some((id, at, Vec::with_capacity(len)));
            }
        }
        turn(&mut client, &mut owner, &control, &nets[0], at, step);
        for (n, get) in live.iter_mut().enumerate() {
            let Some((id, issued, bytes)) = get else {
                unreachable!("every key holds a GET");
            };
            collect(&mut client, *id, bytes);
            match client.outcome(*id) {
                Some(outcome) => {
                    assert_eq!(
                        outcome,
                        Outcome::Complete,
                        "key {n}'s GET issued at turn {issued}"
                    );
                    assert!(
                        *bytes == objects[n],
                        "key {n}'s GET issued at turn {issued} is exact"
                    );
                    assert!(client.retire(*id));
                    completed[n] += 1;
                    *get = None;
                }
                None => assert!(
                    at - *issued < bound,
                    "key {n}'s GET issued at turn {issued} is live after {bound} turns; completed per key \
                     {completed:?}; volume {:?}",
                    owner.volume_report(),
                ),
            }
        }
    }
    (
        completed,
        owner.pass_visits().1,
        owner.volume_report().reads_submitted,
    )
}

#[test]
fn a_waiting_read_takes_the_one_command_before_a_read_admitted_later() {
    let completed = stream(4, 1, 3);
    assert!(
        completed.iter().all(|&n| n >= 10),
        "completed per key {completed:?}"
    );
}

#[test]
fn a_device_run_every_turn_or_a_share_of_three_serves_every_key() {
    for (read_commands, step) in [(1, 1), (3, 3)] {
        let completed = stream(4, read_commands, step);
        assert!(
            completed.iter().all(|&n| n >= 10),
            "share {read_commands}, step {step}: completed per key {completed:?}"
        );
    }
}

#[test]
fn shares_above_one_under_eight_read_operations_serve_every_key() {
    for read_commands in [2, 3] {
        let completed = stream(8, read_commands, 3);
        assert!(
            completed.iter().all(|&n| n >= 10),
            "share {read_commands}: completed per key {completed:?}"
        );
    }
}

#[test]
fn a_read_that_waits_for_a_command_is_visited_for_its_own_events() {
    let (keys, step) = (8, 8);
    let (completed, visits, _) = stream_visited(keys, 1, step, 1, LEN);
    let gets: u64 = completed.iter().map(|&n| u64::from(n)).sum();
    assert!(
        gets >= 100,
        "premise: eight keys over one read command, with a device tick each eighth turn, complete 100 GETs or \
         more in {TURNS} turns, each behind seven waiting reads: {gets}"
    );
    // Seven events name the read of a one-chunk GET: the read's start, its command's submit behind a wait, the
    // chunk's delivery, the manifest ACK, the final ACK, that ACK's one repeat and the reap of the chunk.
    let bound = 7 * (gets + u64::from(keys));
    assert!(
        visits <= bound,
        "the grant pass visited reads {visits} times for {gets} GETs, above seven visits a GET ({bound}): a read \
         that waits for the one command is visited in turns that bring it no event"
    );
}

#[test]
fn a_read_past_its_wait_on_a_disk_takes_the_free_command_beside_it_in_the_same_turn() {
    let _stated = StatedHdd::hold();
    let (keys, share, step) = (3, 2, 2);
    let (completed, _, submitted) = stream_visited(keys, share, step, 1, 20_000);
    let full = TURNS / step * u64::from(share);
    assert!(
        submitted >= full,
        "three live GETs of two commands each leave work for both commands of the share at each of the {} device \
         ticks, {full} commands in all: {submitted} left, GETs completed per key {completed:?}",
        TURNS / step
    );
}
