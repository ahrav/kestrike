//! The configuration of one slot that lists more than one endpoint.
//!
//! A slot of an owner and its standby passes the checks with a client and a peer for each. The table of the bounds holds each wrong shape of such a slot to the field of the list at fault. The cases here hold what a field's name does not show: each check of a client's own value refuses a later client's value under that client's index, the two refusals of the wire are made at load as the wire itself makes them, each client's share of the put's source slots is the pool's count divided among the clients, and every client's request table is built from the shape of the largest request-slot cap.

use std::net::Ipv4Addr;

use super::super::super::dataplane::SOURCE_PORTS;
use super::super::super::wire::WireError;
use super::super::config::{Config, ConfigError, Slot};
use super::super::runtime::source_slots;
use super::{config, open_us, paired, retry_us, wired};
use crate::net::{
    CONFIRM_REPEATS, EndpointConfigError, FetchConfig, FetchLadderError, MAX_PEERS, MAX_WINDOW,
};
use crate::storage::{BufferConfig, EngineBudget, PoolKind, PoolSpec};

/// A valid configuration whose one slot lists an owner and its standby.
fn pair() -> Config {
    let mut config = config();
    paired(&mut config);
    config
}

/// A configuration of `endpoints` endpoints in one slot, each client as the fixture's and each peer at an address of its own. Its pools are the fixture's, so it states the load's lists alone: the fixture's 32 data buffers hold the 4 fetch boxes of eight such clients together and of no more, which the load refuses behind its checks of the lists.
fn listing(endpoints: u32) -> Config {
    let mut config = config();
    let (address, port) = config.dataplane.peers[0];
    config.clients = vec![config.clients[0]; endpoints as usize];
    config.dataplane.peers = (0..endpoints)
        .map(|at| (Ipv4Addr::from(u32::from(address) + at), port))
        .collect();
    config.slots[0].endpoints = (0..endpoints).collect();
    config
}

/// A slot of an owner and its standby is a configuration: with a client and a peer for each endpoint the slot lists, the checks pass and the validated value holds the slot as written. The slot's order of its endpoints is the configuration's own, so the standby listed first passes too, and so do the lists of a slot of three endpoints, an owner and two standbys. A check that takes one endpoint alone refuses each of the three.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn one_slot_that_lists_an_owner_and_its_standbys_passes_with_a_client_and_a_peer_for_each() {
    let slots = |config: Config| config.validate().map(|valid| valid.config().slots.clone());
    let shard = config().slots[0].shard;
    let listed = |endpoints: &[u32]| {
        let endpoints = endpoints.to_vec();
        Ok(vec![Slot { shard, endpoints }])
    };
    assert_eq!(slots(pair()), listed(&[0, 1]));
    let mut standby_first = pair();
    standby_first.slots[0].endpoints = vec![1, 0];
    assert_eq!(slots(standby_first), listed(&[1, 0]));
    assert_eq!(slots(listing(3)), listed(&[0, 1, 2]));
}

/// One check of a client's own value: a change of the client at an index that breaks it, the field the refusal names, and whether a refusal is the check's kind.
type ClientRow = (
    &'static str,
    fn(&mut Config, usize),
    &'static str,
    fn(&ConfigError) -> bool,
);

/// Each check of a client's own value, by the field and the kind it refuses with.
const CLIENT_ROWS: [ClientRow; 13] = [
    (
        "another principal than the runtime's",
        |config, at| config.clients[at].principal += 1,
        "principal",
        |refusal| *refusal == ConfigError::Principal,
    ),
    (
        "a batch of no datagram",
        |config, at| config.clients[at].batch = 0,
        "clients.batch",
        |refusal| *refusal == ConfigError::Batch,
    ),
    (
        "a batch above the reserve",
        |config, at| config.clients[at].batch = config.dataplane.reserve + 1,
        "clients.batch",
        |refusal| *refusal == ConfigError::Endpoint(EndpointConfigError::Batch),
    ),
    (
        "no request slot",
        |config, at| config.clients[at].caps.slots = 0,
        "clients.caps",
        |refusal| *refusal == ConfigError::Endpoint(EndpointConfigError::RequestSlots),
    ),
    (
        "a session window one above the engine's largest",
        |config, at| config.clients[at].caps.window = MAX_WINDOW + 1,
        "clients.caps",
        |refusal| *refusal == ConfigError::Caps,
    ),
    (
        "a fetch retry time under the engine's low end",
        |config, at| config.clients[at].fetch.retry_us = FetchConfig::MIN_RETRY_US - 1,
        "clients.fetch.retry_us",
        |refusal| {
            matches!(
                refusal,
                ConfigError::FetchLadder(FetchLadderError::RetryUs { .. })
            )
        },
    ),
    (
        "fetch resends under the engine's low end",
        |config, at| config.clients[at].fetch.attempts = FetchConfig::MIN_ATTEMPTS - 1,
        "clients.fetch.attempts",
        |refusal| {
            matches!(
                refusal,
                ConfigError::FetchLadder(FetchLadderError::Attempts { .. })
            )
        },
    ),
    (
        "bootstrap resends at the engine's CONFIRM repeats",
        |config, at| config.clients[at].bootstrap_attempts = CONFIRM_REPEATS,
        "clients.bootstrap_attempts",
        |refusal| *refusal == ConfigError::BootstrapAttempts,
    ),
    (
        "a bootstrap retry of no time",
        |config, at| config.clients[at].bootstrap_retry_us = 0,
        "clients.bootstrap_retry_us",
        |refusal| *refusal == ConfigError::BootstrapRetry,
    ),
    (
        "an opening time one microsecond a resend above the backoff ceiling's",
        |config, at| {
            config.backoff_ceiling_us = open_us(&config.clients[at]);
            config.clients[at].bootstrap_retry_us += 1;
        },
        "backoff_ceiling_us",
        |refusal| *refusal == ConfigError::BackoffCeiling,
    ),
    (
        "a fetch retry interval one microsecond above the silence floor",
        |config, at| {
            config.silence_floor_us = retry_us(&config.clients[at]);
            config.clients[at].fetch.retry_us += 1;
        },
        "silence_floor_us",
        |refusal| *refusal == ConfigError::SilenceFloor,
    ),
    (
        "one request slot more than the entries",
        |config, at| config.clients[at].caps.slots = config.entries + 1,
        "entries",
        |refusal| *refusal == ConfigError::Entries,
    ),
    (
        "fetch boxes one below the fetch window",
        |config, at| config.clients[at].fetch.boxes = config.clients[at].fetch.window - 1,
        "clients.fetch.boxes",
        |refusal| matches!(refusal, ConfigError::FetchBoxes(_)),
    ),
];

/// Each check of a client's own value runs for each client, and a later client's refusal names its index. Each row's change, made to the standby's client alone, at index 1, is refused under [`ConfigError::Client`] with index 1 and the kind that the same change of the owner's client gives unwrapped, and both refusals name the row's field. A load that checks the first client alone passes each of the standby's rows. The second standby of a slot of three is refused under index 2, which a wrapper that names every later client 1 gets wrong. The slot of two with no change is the control.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_check_of_a_client_s_value_refuses_a_later_client_s_value_under_its_index() {
    assert_eq!(
        pair().validate().map(drop),
        Ok(()),
        "the slot of two passes"
    );
    for (bound, change, field, kind) in CLIENT_ROWS {
        for at in [0, 1] {
            let mut config = pair();
            change(&mut config, at);
            let refused = config.validate().expect_err(bound);
            let inner = match (at, &refused) {
                (1, ConfigError::Client { index: 1, refusal }) => &**refusal,
                (0, refusal) => refusal,
                _ => panic!("{bound}: client {at}'s refusal reads {refused:?}"),
            };
            assert!(
                kind(inner),
                "{bound}: client {at}'s refusal reads {refused:?}"
            );
            assert_eq!(refused.field(), field, "{bound}: client {at}");
        }
    }
    let mut three = listing(3);
    three.clients[2].principal += 1;
    let third = ConfigError::Client {
        index: 2,
        refusal: Box::new(ConfigError::Principal),
    };
    assert_eq!(three.validate().map(drop), Err(third));
}

/// The clients are judged in index order, a client's own checks together: where the owner's client fails a late check and the standby's an early one, the owner's refusal stands, unwrapped.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_owner_s_refusal_stands_ahead_of_the_standby_s() {
    let mut config = pair();
    config.clients[0].bootstrap_attempts = CONFIRM_REPEATS;
    config.clients[1].principal += 1;
    assert_eq!(
        config.validate().map(drop),
        Err(ConfigError::BootstrapAttempts)
    );
}

/// Two peers at one address are judged at load as the wire judges them, by the wire's own predicate. The dataplane sends from 8 consecutive ports, so a standby at the owner's address whose base port stands 8 above the owner's, or 8 below it, shares no port with it: the checks and the wire's own construction take the pair. One port nearer, the two share a port: both refuse the pair, the load by the peers' field ahead of any native step and the wire as an overlap, which a start without the load's check meets behind its reservation. In a slot of three the two peers at one address need not stand side by side in the list: with a peer at another address between them, both refuse the pair whose ports overlap and take the pair whose ports do not, so a check that compares the list's neighbours as written fails here.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn two_peers_at_one_address_are_refused_where_their_source_ports_overlap_at_load_and_by_the_wire() {
    assert_eq!(SOURCE_PORTS, 8, "the dataplane's count of source ports");
    let (address, port) = config().dataplane.peers[0];
    assert_eq!(port, 9000, "the fixture's base port");
    let stood = |config: Config| {
        let wire = wired(&config);
        (config.validate().map(drop), wire)
    };
    let refused = (Err(ConfigError::Peers), Err(WireError::Overlap));
    let pair_at = |standby: u16| {
        let mut config = pair();
        config.dataplane.peers[1] = (address, standby);
        config
    };
    for apart in [9008, 8992] {
        let taken = (Ok(()), Ok(()));
        assert_eq!(stood(pair_at(apart)), taken, "a standby at port {apart}");
    }
    for shared in [9007, 9000, 8993] {
        assert_eq!(
            stood(pair_at(shared)),
            refused,
            "a standby at port {shared}"
        );
    }
    let three_at = |third: u16| {
        let mut config = listing(3);
        config.dataplane.peers[2] = (address, third);
        config
    };
    assert_eq!(stood(three_at(9008)), (Ok(()), Ok(())));
    assert_eq!(stood(three_at(9004)), refused, "a peer between the two");
    assert_eq!(ConfigError::Peers.field(), "dataplane.peers");
}

/// More peers than a peer index names are refused at load, by the wire's own charge. A peer index is 16 bits whose last value names no peer, so 65,535 peers are the most the wire takes. A slot that lists 65,536 endpoints, with a client and a peer at an address of its own for each, stands by the request driver's rule, and the load refuses it by the peers' field, as the wire's construction refuses those peers. One endpoint fewer passes that check and the wire's construction, and is refused behind it and behind each client's checks from its principal through the session policy's two values for the fetch boxes: the 4 boxes of each of so many clients together pass the 32 data buffers of the receive pool.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn more_peers_than_a_peer_index_names_are_refused_at_load_and_by_the_wire() {
    assert_eq!(MAX_PEERS, 65_535, "the most peers a peer index names");
    let stood = |endpoints: u32| {
        let config = listing(endpoints);
        let wire = wired(&config);
        (config.validate().map(drop), wire)
    };
    assert_eq!(
        stood(65_536),
        (Err(ConfigError::Peers), Err(WireError::Peers))
    );
    assert_eq!(stood(65_535), (Err(ConfigError::Boxes), Ok(())));
}

/// The fixture's arena with `buffers` `ReadResponse` buffers of 4,096 bytes, validated.
fn sourced(buffers: u32) -> crate::storage::ValidatedBufferConfig {
    let mut pools = config().dataplane.pools;
    let sources = |pool: &&mut PoolSpec| pool.kind == PoolKind::ReadResponse;
    let pool = pools
        .iter_mut()
        .find(sources)
        .expect("a read-response pool");
    (pool.count, pool.buffer_len) = (buffers, 4_096);
    let config = config().dataplane;
    let arena = BufferConfig {
        hugepage: config.page,
        nodes: config.nodes,
        pools: &pools,
    };
    arena.validate().expect("the pools are an arena's")
}

/// Each client of a slot puts from an equal share of the pool's `ReadResponse` buffers. The one client of a slot of one endpoint holds every buffer. Of 8 buffers each client of a slot of two holds 4, half the pool, and each of three holds 2, with 2 buffers left in the pool; of 9 buffers each of two holds 4. A share is at most the 65,536 slots a frame's slot index names, also where the pool holds more for each client. A pool of fewer buffers than clients gives no share, and the load refuses it: one buffer serves the one client of a slot of one endpoint and is refused for a slot of two, which two buffers serve.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_client_of_a_slot_holds_an_equal_share_of_the_pool_s_source_slots() {
    let share = |buffers: u32, clients: usize| source_slots(&sourced(buffers), clients);
    assert_eq!(
        [share(8, 1), share(1, 1)],
        [8, 1],
        "one client holds every buffer"
    );
    assert_eq!([share(8, 2), share(8, 3), share(9, 2)], [4, 2, 4]);
    assert_eq!([share(8, 8), share(8, 9), share(8, 0)], [1, 0, 0]);
    let wide = [share(140_000, 1), share(140_000, 2), share(140_000, 3)];
    assert_eq!(wide, [65_536, 65_536, 46_666]);
    let loaded = |buffers: u32, pair: bool| {
        let mut config = config();
        if pair {
            paired(&mut config);
        }
        let sources = |pool: &&mut PoolSpec| pool.kind == PoolKind::ReadResponse;
        let pool = config.dataplane.pools.iter_mut().find(sources);
        pool.expect("a read-response pool").count = buffers;
        config.validate().map(drop)
    };
    assert_eq!(loaded(1, false), Ok(()));
    assert_eq!(loaded(1, true), Err(ConfigError::Sources));
    assert_eq!(loaded(2, true), Ok(()));
}

/// Every client's request table is built from one shape, the one of the largest request-slot cap among the clients, whichever client holds it: with caps of 2 and 3 request slots, in either order, the validated shape builds a table of 3 slots, so the client of the larger cap is not held to the smaller one's table. A load that keeps the first client's shape builds a table of 2 slots where the owner's cap is the smaller.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn every_client_s_request_table_has_the_slots_of_the_largest_request_slot_cap() {
    for caps in [[2, 3], [3, 2]] {
        let mut config = pair();
        for (client, slots) in config.clients.iter_mut().zip(caps) {
            client.caps.slots = slots;
        }
        assert_eq!(config.request_slots(), 3, "{caps:?}");
        let (_, charged) = config.validate().expect("the caps pass").table();
        let table = charged
            .endpoint
            .request_table(&mut EngineBudget::unlimited());
        assert_eq!(table.expect("a request table").slots(), 3, "{caps:?}");
    }
}
