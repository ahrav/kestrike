//! The configuration's checks: a value the scripted stages start from passes them, each bound is refused by its field's name ahead of any other step, a refused row that is let through reaches the engine's own refusal, and the closed set's one key function places a key by its number modulo the slot count.

use std::ffi::OsString;
use std::fs::File;
use std::io::{Read as _, Write as _};
use std::net::Ipv4Addr;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::super::bringup_tests;
use super::super::burst::Burst;
use super::super::containment::{EndpointError, FRAME};
use super::super::dataplane::SOURCE_PORTS;
use super::super::ena::EnaPort;
use super::super::env::EnvError;
use super::super::env::init_tests::{POOL, scripted};
use super::super::mempool::PacketMempool;
use super::super::watchdog::Supervisor as _;
use super::super::wire::{Station, Wire, WireError};
use super::config::{
    Charged, Config, ConfigError, Controller, Dataplane, KeyFunction, PrincipalKey,
    RESERVE_UNJUDGED, Slot, Supervision, Valid,
};
use super::lock::{Monotonic, Shared, WAITER_BYTES};
use super::runtime::{Polling, driver_charge};
use crate::net::driver::INVALIDATED_INBOX;
use crate::net::driver::table::RECORD_BYTES;
use crate::net::{
    CONFIRM_REPEATS, Caps, ClientConfig, EndpointConfigError, FRAGMENT_LEN, FetchBoxesError,
    FetchConfig, FetchLadderError, MAX_SLOT_CAP, MAX_WINDOW, PacketPool, PacketPoolError,
    SourceSlot, UploadConfig,
};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{
    BufferArena, BufferConfigError, EngineBudget, EngineBudgetExceeded, NodeMask, PoolKind,
    PoolSpec,
};

mod slot_of_two;

/// The runtime's principal in every case.
pub(super) const PRINCIPAL: u32 = 0x0C11;

/// One client for the one peer: two request slots, a batch of two, and retry times no case's turns reach.
pub(super) fn client() -> ClientConfig {
    ClientConfig {
        endpoint: 1,
        principal: PRINCIPAL,
        caps: Caps {
            slots: 2,
            window: 4,
        },
        fetch: FetchConfig {
            retry_us: 2_000_000,
            attempts: 8,
            window: 4,
            boxes: 4,
        },
        upload: UploadConfig {
            retry_us: 2_000_000,
            attempts: 8,
        },
        bootstrap_retry_us: 2_000_000,
        bootstrap_attempts: CONFIRM_REPEATS + 2,
        batch: 2,
    }
}

/// A valid configuration over the dataplane value the bring-up's scripted stages start from. It holds the configuration's view alone and is no example a writing service can copy: the client's own check of the reserve against the transport's receive ring is not run here, and a reserve equal to the client's batch, as this value has it, builds a client only on a transport whose receive ring reads zero.
pub(super) fn config() -> Config {
    let dataplane = bringup_tests::config();
    Config {
        dataplane: Dataplane {
            pools: dataplane.arena.pools.to_vec(),
            page: dataplane.arena.hugepage,
            nodes: dataplane.arena.nodes,
            reserve: dataplane.reserve,
            descriptors: dataplane.descriptors,
            batch: dataplane.batch,
            port: dataplane.port,
            hugepage_dir: dataplane.hugepage_dir.to_owned(),
            dma: dataplane.dma,
            recovery: dataplane.recovery,
            teardown: dataplane.teardown,
            peers: dataplane.peers.to_vec(),
            engine_bytes: 1 << 24,
        },
        mappings: PathBuf::from("/var/lib/kestrike/bind/mappings"),
        principal: PRINCIPAL,
        key: PrincipalKey::from_bytes([0x5A; 32]),
        key_epoch: 1,
        clients: vec![client()],
        // The one slot of the one endpoint, declared under the shard every owner of the fixtures announces.
        slots: vec![Slot {
            shard: crate::storage::store_tests::shard().get(),
            endpoints: vec![0],
        }],
        key_function: KeyFunction::KeyNumber,
        entries: 4,
        metadata_cap: 64,
        body_cap: 16_384,
        idle_sleep_us: 5_000,
        // The session policy the driver's build admits for [`client`]: four opening times, and the larger retry interval of its fetch and its upload.
        backoff_ceiling_us: 4 * open_us(&client()),
        silence_floor_us: retry_us(&client()),
        supervisor: Supervision::Parking,
    }
}

/// The opening time of `client`, in microseconds: its bootstrap resends and one more, each one retry time apart. The cases' own count of the time a fixture's backoff ceiling stands at or below; the configuration's checks ask the session policy's bound and form no such product.
pub(super) fn open_us(client: &ClientConfig) -> u64 {
    (u64::from(client.bootstrap_attempts) + 1) * client.bootstrap_retry_us
}

/// The larger retry interval of `client`'s fetch and upload, in microseconds: the cases' own read of the value a fixture's silence floor stands at or below.
pub(super) fn retry_us(client: &ClientConfig) -> u64 {
    client.fetch.retry_us.max(client.upload.retry_us)
}

/// Makes `config`'s one slot a slot of an owner and its standby: a second client, as the first, a second peer at the next address under the first's base port, both endpoints in the slot, the owner first, and receive buffers for the standby's fetch boxes beside the owner's, so that the request driver's build takes the two clients' boxes together.
pub(super) fn paired(config: &mut Config) {
    config.clients.push(config.clients[0]);
    let (address, port) = config.dataplane.peers[0];
    let standby = Ipv4Addr::from(u32::from(address) + 1);
    config.dataplane.peers.push((standby, port));
    config.slots[0].endpoints = vec![0, 1];
    let receive = |pool: &&mut PoolSpec| pool.kind == PoolKind::PacketReceive;
    let pool = config.dataplane.pools.iter_mut().find(receive);
    pool.expect("a receive pool").count += config.clients[1].fetch.boxes;
}

/// [`paired`] for a start over the bring-up's scripted stages, whose inventory records a next hop for the owner's address alone: the standby stands at the owner's address on the 8 source ports behind the owner's.
pub(super) fn paired_at_one_address(config: &mut Config) {
    paired(config);
    let (address, port) = config.dataplane.peers[0];
    config.dataplane.peers[1] = (address, port + SOURCE_PORTS);
}

/// Gives each of `config`'s two endpoints a slot of its own, the second under the next shard number: a slot list the request driver's own rule takes over two clients, which the case holds as its premise.
fn two_slots(config: &mut Config) {
    let shard = config.slots[0].shard;
    config.slots = [(shard, 0), (shard + 1, 1)]
        .map(|(shard, endpoint)| Slot {
            shard,
            endpoints: vec![endpoint],
        })
        .into();
    let slots = config.slots().expect("premise: two shard numbers");
    let taken = crate::net::driver::slots_stand(&slots, config.clients.len());
    assert!(taken, "premise: the request driver's rule takes the list");
}

/// One bound of the configuration: a change that breaks it, and the field its refusal names.
pub(super) struct Row {
    pub(super) bound: &'static str,
    pub(super) field: &'static str,
    pub(super) change: fn(&mut Config),
}

pub(super) const ROWS: &[Row] = &[
    Row {
        bound: "a node mask of no node",
        field: "dataplane.nodes",
        change: |config| config.dataplane.nodes = NodeMask::default(),
    },
    Row {
        bound: "a recovery deadline of no time",
        field: "dataplane.recovery",
        change: |config| config.dataplane.recovery = std::time::Duration::ZERO,
    },
    Row {
        bound: "a teardown deadline of no time",
        field: "dataplane.teardown",
        change: |config| config.dataplane.teardown = std::time::Duration::ZERO,
    },
    Row {
        bound: "a base port whose last source port is past the port numbers",
        field: "dataplane.port",
        change: |config| config.dataplane.port = PAST_LAST_PORT,
    },
    Row {
        bound: "a peer's base port whose last source port is past the port numbers",
        field: "dataplane.peers",
        change: |config| config.dataplane.peers[0].1 = PAST_LAST_PORT,
    },
    Row {
        bound: "a hugepage directory that is not UTF-8",
        field: "dataplane.hugepage_dir",
        change: |config| config.dataplane.hugepage_dir = not_utf8(),
    },
    Row {
        bound: "a hugepage directory with a NUL byte inside",
        field: "dataplane.hugepage_dir",
        change: |config| config.dataplane.hugepage_dir = PathBuf::from(NUL_INSIDE),
    },
    Row {
        bound: "a relative hugepage directory",
        field: "dataplane.hugepage_dir",
        change: |config| config.dataplane.hugepage_dir = PathBuf::from(RELATIVE),
    },
    Row {
        bound: "a batch whose retained state the burst cannot size",
        field: "dataplane.batch",
        change: |config| config.dataplane.batch = usize::MAX,
    },
    Row {
        bound: "no pool",
        field: "dataplane.pools",
        change: |config| config.dataplane.pools.clear(),
    },
    Row {
        bound: "no packet receive pool",
        field: "dataplane.pools",
        change: |config| {
            (config.dataplane.pools).retain(|pool| pool.kind != PoolKind::PacketReceive);
        },
    },
    Row {
        bound: "no read-response buffer for a put's sources",
        field: "dataplane.pools",
        change: |config| {
            (config.dataplane.pools).retain(|pool| pool.kind != PoolKind::ReadResponse);
        },
    },
    Row {
        bound: "read-response buffers shorter than one fragment",
        field: "dataplane.pools",
        change: |config| resize(config, PoolKind::ReadResponse, FRAGMENT_LEN / 2),
    },
    Row {
        bound: "receive buffers whose room passes an mbuf's",
        field: "dataplane.pools",
        change: |config| resize(config, PoolKind::PacketReceive, 128 << 10),
    },
    Row {
        bound: "header buffers whose room passes an mbuf's",
        field: "dataplane.pools",
        change: |config| resize(config, PoolKind::PacketHeader, 128 << 10),
    },
    Row {
        bound: "a relative mappings path",
        field: "mappings",
        change: |config| config.mappings = PathBuf::from("bind/mappings"),
    },
    Row {
        bound: "a relative mappings path that holds a line feed",
        field: "mappings",
        change: |config| config.mappings = PathBuf::from("bind\n/mappings"),
    },
    Row {
        bound: "a path that names no mappings file",
        field: "mappings",
        change: |config| config.mappings = PathBuf::from("/var/lib/kestrike/bind/"),
    },
    Row {
        bound: "a controller's endpoint of no byte",
        field: "supervisor",
        change: |config| config.supervisor = controlled(""),
    },
    Row {
        bound: "a controller's endpoint of two lines",
        field: "supervisor",
        change: |config| config.supervisor = controlled("a\ncontain b"),
    },
    Row {
        bound: "a controller's endpoint one byte past the longest its acknowledgement frames",
        field: "supervisor",
        change: |config| config.supervisor = controlled(&"x".repeat(LONGEST_ENDPOINT + 1)),
    },
    Row {
        bound: "no client",
        field: "clients",
        change: |config| config.clients.clear(),
    },
    Row {
        bound: "two clients for one peer",
        field: "clients",
        change: |config| config.clients.push(client()),
    },
    Row {
        bound: "no peer",
        field: "dataplane.peers",
        change: |config| config.dataplane.peers.clear(),
    },
    Row {
        bound: "two peers for one client",
        field: "dataplane.peers",
        change: |config| config.dataplane.peers.extend_from_within(..),
    },
    Row {
        bound: "a slot list of no slot, which declares no shard",
        field: "slots",
        change: |config| config.slots.clear(),
    },
    Row {
        bound: "a declared shard number of zero",
        field: "slots",
        change: |config| config.slots[0].shard = 0,
    },
    Row {
        bound: "two slots, the second of endpoint 0 again under a higher number",
        field: "slots",
        change: |config| {
            let shard = config.slots[0].shard + 1;
            let endpoints = vec![0];
            config.slots.push(Slot { shard, endpoints });
        },
    },
    Row {
        bound: "one client and no peer under two slots, a slot list that stands over neither list",
        field: "slots",
        change: |config| {
            config.dataplane.peers.clear();
            let shard = config.slots[0].shard + 1;
            let endpoints = vec![0];
            config.slots.push(Slot { shard, endpoints });
        },
    },
    Row {
        bound: "a slot of no endpoint",
        field: "slots",
        change: |config| config.slots[0].endpoints.clear(),
    },
    Row {
        bound: "a slot whose endpoint is no client's",
        field: "slots",
        change: |config| config.slots[0].endpoints = vec![1],
    },
    Row {
        bound: "a slot that names endpoint 0 twice",
        field: "slots",
        change: |config| config.slots[0].endpoints = vec![0, 0],
    },
    Row {
        bound: "a slot of two endpoints",
        field: "slots",
        change: |config| config.slots[0].endpoints = vec![0, 1],
    },
    Row {
        bound: "a slot of an owner and its standby with no peer for the standby",
        field: "dataplane.peers",
        change: |config| {
            paired(config);
            config.dataplane.peers.pop();
        },
    },
    Row {
        bound: "a slot of an owner and its standby with no client for the standby",
        field: "clients",
        change: |config| {
            paired(config);
            config.clients.pop();
        },
    },
    Row {
        bound: "a third client, which the slot of two does not list",
        field: "clients",
        change: |config| {
            paired(config);
            config.clients.push(client());
        },
    },
    Row {
        bound: "a third peer, which no client of the slot of two serves",
        field: "dataplane.peers",
        change: |config| {
            paired(config);
            (config.dataplane.peers).push((Ipv4Addr::new(10, 0, 2, 9), 9000));
        },
    },
    Row {
        bound: "a second slot for the standby, a list the request driver's own rule takes",
        field: "slots",
        change: |config| {
            paired(config);
            two_slots(config);
        },
    },
    Row {
        bound: "a slot of two that lists the owner twice",
        field: "slots",
        change: |config| {
            paired(config);
            config.slots[0].endpoints = vec![0, 0];
        },
    },
    Row {
        bound: "a slot of two that lists an endpoint that is not configured",
        field: "slots",
        change: |config| {
            paired(config);
            config.slots[0].endpoints = vec![0, 2];
        },
    },
    Row {
        bound: "an empty slot beside two clients and two peers",
        field: "slots",
        change: |config| {
            paired(config);
            config.slots[0].endpoints.clear();
        },
    },
    Row {
        bound: "a slot that leaves the standby out beside two clients and two peers",
        field: "slots",
        change: |config| {
            paired(config);
            config.slots[0].endpoints = vec![0];
        },
    },
    Row {
        bound: "a client under another principal",
        field: "principal",
        change: |config| config.principal += 1,
    },
    Row {
        bound: "no request slot",
        field: "clients.caps",
        change: |config| config.clients[0].caps.slots = 0,
    },
    Row {
        bound: "a batch of no datagram",
        field: "clients.batch",
        change: |config| config.clients[0].batch = 0,
    },
    Row {
        bound: "a batch above the reserve",
        field: "clients.batch",
        change: |config| config.clients[0].batch = config.dataplane.reserve + 1,
    },
    Row {
        bound: "a batch above the request driver's bound, inside a reserve that holds it",
        field: "clients.batch",
        change: |config| roomy(config, INVALIDATED_INBOX + 1),
    },
    RESERVE,
    Row {
        bound: "a session window of no fragment",
        field: "clients.caps",
        change: |config| config.clients[0].caps.window = 0,
    },
    Row {
        bound: "a session window one above the engine's largest",
        field: "clients.caps",
        change: |config| config.clients[0].caps.window = MAX_WINDOW + 1,
    },
    Row {
        bound: "a fetch retry time under the engine's low end",
        field: "clients.fetch.retry_us",
        change: |config| config.clients[0].fetch.retry_us = FetchConfig::MIN_RETRY_US - 1,
    },
    Row {
        bound: "fetch resends under the engine's low end",
        field: "clients.fetch.attempts",
        change: |config| config.clients[0].fetch.attempts = FetchConfig::MIN_ATTEMPTS - 1,
    },
    Row {
        bound: "fetch boxes one below the fetch window",
        field: "clients.fetch.boxes",
        change: |config| config.clients[0].fetch.boxes = config.clients[0].fetch.window - 1,
    },
    Row {
        bound: "fetch boxes one above the receive pool's count less the reserve",
        field: "clients.fetch.boxes",
        change: |config| config.clients[0].fetch.boxes = 33,
    },
    Row {
        bound: "bootstrap resends at the engine's CONFIRM repeats",
        field: "clients.bootstrap_attempts",
        change: |config| config.clients[0].bootstrap_attempts = CONFIRM_REPEATS,
    },
    Row {
        bound: "a bootstrap retry of no time, so an opening of no length",
        field: "clients.bootstrap_retry_us",
        change: |config| config.clients[0].bootstrap_retry_us = 0,
    },
    Row {
        bound: "an opening time past u64",
        field: "clients.bootstrap_retry_us",
        change: |config| {
            config.clients[0].bootstrap_attempts = u32::MAX;
            config.clients[0].bootstrap_retry_us = u64::MAX;
        },
    },
    Row {
        bound: "a backoff ceiling one microsecond below the opening time",
        field: "backoff_ceiling_us",
        change: |config| config.backoff_ceiling_us = open_us(&config.clients[0]) - 1,
    },
    Row {
        bound: "a silence floor one microsecond below the larger retry interval",
        field: "silence_floor_us",
        change: |config| config.silence_floor_us = retry_us(&config.clients[0]) - 1,
    },
    Row {
        bound: "both byte limits at zero, so entries whose buffers hold no byte",
        field: "body_cap",
        change: |config| (config.metadata_cap, config.body_cap) = (0, 0),
    },
    Row {
        bound: "fewer entries than request slots",
        field: "entries",
        change: |config| config.entries = config.clients[0].caps.slots - 1,
    },
    Row {
        bound: "entry buffers whose bytes overflow",
        field: "entries",
        change: |config| {
            config.dataplane.engine_bytes = usize::MAX;
            (config.entries, config.body_cap) = (u32::MAX, u32::MAX);
            config.metadata_cap = u32::MAX;
        },
    },
    Row {
        bound: "entries whose bytes are one byte past the budget",
        field: "dataplane.engine_bytes",
        change: |config| {
            config.dataplane.engine_bytes = entry_bytes(config) + fixed_bytes(config) - 1;
        },
    },
    Row {
        bound: "a budget one byte short of the whole of what the start charges",
        field: "dataplane.engine_bytes",
        change: |config| config.dataplane.engine_bytes = whole(config) - 1,
    },
    Row {
        bound: "parts whose sum passes the largest count",
        field: "dataplane.engine_bytes",
        change: largest_entries,
    },
];

/// Gives `config` entries whose bytes are the largest count exactly, under the largest limit: 2^32 - 1 entries of 2^32 + 1 bytes each, a record, a waiter and the rest in the metadata limit, which multiply to 2^64 - 1. The entries' bytes can be formed, and the next part's addition passes the count.
fn largest_entries(config: &mut Config) {
    let room = (1_u64 << 32) + 1 - (RECORD_BYTES + WAITER_BYTES) as u64;
    let room = u32::try_from(room).expect("a record and a waiter hold two bytes or more");
    (config.entries, config.metadata_cap, config.body_cap) = (u32::MAX, room, 0);
    config.dataplane.engine_bytes = usize::MAX;
}

/// The bytes a start from `config` charges its one budget, from the table's entries to the driver's last charge: the public sum, [`Config::engine_bytes_needed`].
pub(super) fn whole(config: &Config) -> usize {
    let sum = config.engine_bytes_needed();
    sum.expect("the parts of a valid configuration sum")
}

/// The bytes of the completion table's buffers under `config`, by the case's own arithmetic.
pub(super) fn entry_bytes(config: &Config) -> usize {
    config.entries as usize * (config.metadata_cap as usize + config.body_cap as usize)
}

/// Gives every buffer of `config`'s pool of `kind` `buffer_len` bytes.
pub(super) fn resize(config: &mut Config, kind: PoolKind, buffer_len: u32) {
    let pool = config
        .dataplane
        .pools
        .iter_mut()
        .find(|pool| pool.kind == kind);
    pool.expect("a pool of the kind").buffer_len = buffer_len;
}

/// The first base port whose last source port is no port number: one above the last base port that holds every source port.
const PAST_LAST_PORT: u16 = u16::MAX - (SOURCE_PORTS - 1) + 1;

/// An absolute hugepage directory with a NUL byte inside, which no C string holds.
const NUL_INSIDE: &str = "/dev/huge\0pages";
/// A hugepage directory that names no root.
const RELATIVE: &str = "dev/hugepages";

/// The longest endpoint id of the containment channel: its acknowledgement, `contained <id>` with one line feed, fills a frame.
const LONGEST_ENDPOINT: usize = FRAME - "contained ".len() - 1;

fn controlled(endpoint: &str) -> Supervision {
    let end = || {
        let null = File::options().read(true).write(true).open("/dev/null");
        Arc::new(null.expect("the null device opens"))
    };
    Supervision::Controller(Controller {
        endpoint: endpoint.to_owned(),
        requests: end(),
        acknowledgements: end(),
    })
}

/// An absolute hugepage directory whose bytes are no UTF-8.
fn not_utf8() -> PathBuf {
    PathBuf::from(OsString::from_vec(b"/dev/huge\xffpages".to_vec()))
}

/// A station of the wire at `ip` whose source ports start at `port`, as many as the dataplane sends from.
fn station(ip: [u8; 4], port: u16) -> Station {
    Station {
        mac: [2, 0, 0, 0, 0, ip[3]],
        ip,
        port,
        ports: SOURCE_PORTS,
    }
}

/// Gives `config`'s client a batch of `batch` datagrams inside a reserve that holds it and a receive pool that holds the reserve.
fn roomy(config: &mut Config, batch: u32) {
    let receive = |pool: &&mut PoolSpec| pool.kind == PoolKind::PacketReceive;
    let pool = config.dataplane.pools.iter_mut().find(receive);
    pool.expect("a receive pool").count = batch + 31;
    (config.dataplane.reserve, config.clients[0].batch) = (batch, batch);
}

/// The fixed bytes of the completion table's entries under `config`, a record in the table and a waiter in its lock for each, from the sizes the two modules state.
pub(super) fn fixed_bytes(config: &Config) -> usize {
    config.entries as usize * (RECORD_BYTES + WAITER_BYTES)
}

/// The bytes `valid`'s table and the lock over it ask the allocator for on this thread, built as a start builds the two, with what the build of the table hands the start.
fn built_bytes(valid: Valid) -> (usize, Charged) {
    let before = crate::instrument::allocated_bytes();
    let (table, charged) = valid.table();
    let shared = Shared::new(table, Monotonic::start());
    let requested = crate::instrument::allocated_bytes() - before;
    drop(shared);
    (requested, charged)
}

/// The refusal of `config` with the bytes the refused call asked the allocator for on this thread.
fn refusal_and_its_heap(config: Config) -> (ConfigError, usize) {
    let before = crate::instrument::allocated_bytes();
    let refused = config.validate();
    let heap = crate::instrument::allocated_bytes() - before;
    (refused.expect_err("the configuration is refused"), heap)
}

/// The row a negative control lets through: a reserve the receive pool's count does not exceed.
const RESERVE: Row = Row {
    bound: "a reserve at the receive pool's count",
    field: "dataplane.reserve",
    change: |config| {
        let receive = |pool: &&crate::storage::PoolSpec| pool.kind == PoolKind::PacketReceive;
        let pool = config.dataplane.pools.iter().find(receive);
        config.dataplane.reserve = pool.expect("a receive pool").count;
        // The batch stays within the reserve, so the reserve's own bound is the first that fails.
    },
};

/// What the engine itself answers a configuration that passed: the refusal of its receive view over a heap arena of the configuration's pools, built with the configuration's reserve as the bring-up's view stage builds it.
fn engine_s_refusal(valid: &Valid) -> Option<PacketPoolError> {
    let dataplane = valid.config().dataplane.config();
    let pools = dataplane.arena.validate().expect("a valid arena");
    let mut budget = EngineBudget::new(usize::MAX);
    let arena = BufferArena::initialize(&pools, TestPlatform::heap(4096), &mut budget)
        .unwrap_or_else(|failure| panic!("the heap arena maps: {:?}", failure.error));
    PacketPool::new(&arena, PoolKind::PacketReceive, dataplane.reserve).err()
}

/// Asserts that `line`, a printed line of `row`'s refusal, opens with the row's field and a colon, so the field stands in a log that holds the line alone, and that it holds no carriage return and no line feed, so it is one line of that log.
fn opens_with_its_field(row: &Row, line: &str) {
    let opening = format!("{}: ", row.field);
    assert!(
        line.starts_with(&opening),
        "{}: the line opens with `{opening}`: {line}",
        row.bound
    );
    assert!(
        !line.contains(['\r', '\n']),
        "{}: the line is one line: {line:?}",
        row.bound
    );
}

/// `row`'s change to a valid configuration is refused with the row's field, and the text `printed` gives for the refusal opens with that field. A row that passes is followed to the engine, whose own refusal of it is the failure's text. The table's case and the control of its lines run this one check and differ in `printed` alone.
fn refused_as(row: &Row, printed: impl Fn(&ConfigError) -> String) {
    let mut config = config();
    (row.change)(&mut config);
    match config.validate() {
        Err(error) => {
            assert_eq!(error.field(), row.field, "{}: {error:?}", row.bound);
            opens_with_its_field(row, &printed(&error));
        }
        Ok(valid) => panic!(
            "{}: a refused row reached the engine's own refusal: {:?}",
            row.bound,
            engine_s_refusal(&valid)
        ),
    }
}

/// `row`'s change to a valid configuration is refused with the row's field, and the refusal's printed line opens with that field.
fn refused(row: &Row) {
    refused_as(row, ConfigError::to_string);
}

/// The scripted stages' configuration passes the checks and lends the bring-up its own form. The case holds the configuration's view alone: it builds no client and no driver, so the client's own check of the transport's receive ring is not run here, and the value is no example a writing service can copy.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_scripted_stages_configuration_passes_and_lends_the_bring_up_its_own_form() {
    let valid = config().validate().expect("the configuration is valid");
    assert_eq!(valid.config().dataplane.config(), bringup_tests::config());
    assert_eq!(engine_s_refusal(&valid), None);
    let (_, charged) = valid.table();
    assert!(
        charged.endpoint.charge() > 0,
        "the validated shape prices its request table"
    );
    let limits = charged.config.limits();
    assert_eq!((limits.metadata_cap, limits.body_cap), (64, 16_384));
}

/// ONE DEBIT, ONE TABLE, held at build time: if [`Valid`] implements `Clone`, two `AmbiguousIfClone` implementations apply and the lookup becomes ambiguous, so a validated value cannot be copied to stand behind a second table. That its fields are its module's alone and that its one way to a table consumes it are held by the module's privacy and by the signature of [`Valid::table`].
const _: () = {
    trait AmbiguousIfClone<A> {
        fn item() {}
    }
    impl<T: ?Sized> AmbiguousIfClone<()> for T {}
    impl<T: Clone> AmbiguousIfClone<u8> for T {}
    let _ = <Valid as AmbiguousIfClone<_>>::item;
};

/// THE CREDENTIAL IS NO OBJECT KEY, held at build time: if [`PrincipalKey`] implements `PartialEq` or `Hash`, or converts from or into the array of its bytes, or if [`Config`] implements `PartialEq` or `Hash`, two `AmbiguousIfOpen` implementations apply and the lookup becomes ambiguous. `Eq`, `PartialOrd` and `Ord` each need `PartialEq`, so none of them is implemented either. That an object key's place takes no credential is held by the type's own `compile_fail` blocks.
const _: () = {
    trait AmbiguousIfOpen<A> {
        fn item() {}
    }
    impl<T: ?Sized> AmbiguousIfOpen<()> for T {}
    impl<T: ?Sized + PartialEq> AmbiguousIfOpen<u8> for T {}
    impl<T: ?Sized + std::hash::Hash> AmbiguousIfOpen<u16> for T {}
    impl<T: From<[u8; 32]>> AmbiguousIfOpen<u32> for T {}
    impl<T: Into<[u8; 32]>> AmbiguousIfOpen<u64> for T {}
    let _ = <PrincipalKey as AmbiguousIfOpen<_>>::item;
    let _ = <Config as AmbiguousIfOpen<_>>::item;
};

/// The start's first charge holds the bytes of the buffers the table allocates from the same values: with every entry lent, the lent buffers' lengths sum to the buffers' product, and the budget's use is that sum and the entries' fixed bytes.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_bytes_charged_are_the_bytes_of_the_buffers_the_table_allocates() {
    let valid = config().validate().expect("the configuration is valid");
    let (mut table, charged) = valid.table();
    assert_eq!(table.entries(), charged.config.entries);
    let mut loans = Vec::new();
    for _ in 0..charged.config.entries {
        loans.push(table.lend(0).expect("every entry is free"));
    }
    assert!(table.lend(0).is_err(), "every entry's buffer is out");
    let allocated: usize = loans.iter_mut().map(|lent| lent.buffer().len()).sum();
    assert_eq!(
        charged.budget.used(),
        allocated + fixed_bytes(&charged.config)
    );
    assert_eq!(allocated, entry_bytes(&charged.config));
    assert_eq!(
        charged.budget.limit(),
        charged.config.dataplane.engine_bytes
    );
}

/// At the bound: a debit equal to what the budget has left passes with the budget's use at its limit, and the configuration's checks, which hold the whole of the start's charges at load, refuse a budget of the entries' debit alone for the part behind the entries, the arena's backing, with the entries' bytes as the bytes the limit holds. A budget one byte short of the debit refuses the configuration by `dataplane.engine_bytes`, with the bytes needed, the limit and `entries` as the part past it, its use unchanged and no buffer allocated.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_entries_buffers_pass_at_the_budget_and_are_refused_one_byte_short_with_nothing_changed() {
    let buffers = entry_bytes(&config());
    let bytes = buffers + fixed_bytes(&config());
    let whole = whole(&config());
    let mut exact = config();
    exact.dataplane.engine_bytes = bytes;
    let mut budget = EngineBudget::new(bytes);
    assert_eq!(exact.charge_entries(&mut budget), Ok(()));
    assert_eq!((budget.used(), budget.limit()), (bytes, bytes));
    let refused = exact.validate();
    let refused = refused.expect_err("the limit holds no part behind the entries");
    let behind = EngineBudgetExceeded {
        limit: bytes,
        used: bytes,
        requested: whole - bytes,
    };
    let backing = ConfigError::EngineBytes {
        exceeded: behind,
        part: "arena backing",
    };
    assert_eq!(
        refused, backing,
        "the entries fit, and the backing does not"
    );
    let mut short = config();
    short.dataplane.engine_bytes = bytes - 1;
    let before = crate::instrument::allocated_bytes();
    let refused = short.clone().validate();
    let heap = crate::instrument::allocated_bytes() - before;
    let refused = refused.expect_err("one byte short is refused");
    assert!(
        heap < buffers,
        "the refused configuration allocated {heap} bytes, less than the buffers' {buffers}"
    );
    let exceeded = EngineBudgetExceeded {
        limit: bytes - 1,
        used: 0,
        requested: whole,
    };
    let short_of = |exceeded| ConfigError::EngineBytes {
        exceeded,
        part: "entries",
    };
    assert_eq!(refused, short_of(exceeded));
    assert_eq!(refused.field(), "dataplane.engine_bytes");
    // Behind an earlier charge the bound is what the budget has left, and a refusal leaves its use as it was.
    let prior = 4_096;
    let mut budget = EngineBudget::new(prior + bytes);
    budget.charge(prior).expect("the earlier charge fits");
    assert_eq!(short.charge_entries(&mut budget), Ok(()));
    assert_eq!(budget.used(), prior + bytes);
    let mut budget = EngineBudget::new(prior + bytes - 1);
    budget.charge(prior).expect("the earlier charge fits");
    let refused = short.charge_entries(&mut budget);
    let refused = refused.expect_err("one byte short");
    let exceeded = EngineBudgetExceeded {
        limit: prior + bytes - 1,
        used: prior,
        requested: bytes,
    };
    assert_eq!(
        refused,
        short_of(exceeded),
        "the bytes needed, the limit and the part past it"
    );
    assert_eq!(refused.field(), "dataplane.engine_bytes");
    assert_eq!(
        budget.used(),
        prior,
        "a refused charge leaves the use unchanged"
    );
}

/// Record `b-configuration-refuses-invalid-sizes`: each bound this unit's checks hold is refused by its field's name.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn every_bound_of_the_configuration_is_refused_by_its_field_s_name() {
    for row in ROWS {
        refused(row);
    }
}

/// The control of `b-configuration-refuses-invalid-sizes`: with the reserve let through unjudged, the same check reaches the receive view's own refusal of it.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "a refused row reached the engine's own refusal: Some(Reserve)")]
fn negative_control_a_reserve_let_through_reaches_the_receive_view_s_own_refusal() {
    /// Takes the plant out again when the case ends, by its panic too.
    struct Planted;
    impl Drop for Planted {
        fn drop(&mut self) {
            RESERVE_UNJUDGED.set(false);
        }
    }
    RESERVE_UNJUDGED.set(true);
    let _planted = Planted;
    refused(&RESERVE);
}

/// The control of `b-refusal-line-names-its-field-or-file`: the refusal's `Debug` form, which prints the kind alone and is the one printed form a refusal has where the configuration's error has no text of its own, is handed to the table's check in the line's place, and the check fails at the table's first row. The control runs the check the table's case runs, [`refused_as`], so it fails only while that check holds the printed text to its opening.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(
    expected = "a node mask of no node: the line opens with `dataplane.nodes: `: Arena(EmptyNodeMask)"
)]
fn negative_control_a_text_that_prints_the_kind_alone_fails_the_check_of_the_line_s_opening() {
    refused_as(&ROWS[0], |error| format!("{error:?}"));
}

/// The printed line of the refusal of the row of [`ROWS`] whose bound reads `bound`.
fn line_of(bound: &str) -> String {
    let row = ROWS.iter().find(|row| row.bound == bound);
    let mut config = config();
    (row.expect("a row of the table").change)(&mut config);
    let refused = config.validate().expect_err("the row is refused");
    refused.to_string()
}

/// A refusal's line states its bound behind its field: a bound between two fields names the other field by its path, a bound a constant states holds that constant's number, and a kind that carries the value its check read prints it. The rows are the standing table's, read by their bound, and the budget's refusal is formed here with a use above zero, so the bytes needed, 60 charged and 50 more, differ from the last charge. A refusal of a client behind the first is formed here too, a standby whose batch passes the request driver's bound: its line opens with the field of the refusal it holds, names the client by its index, and then reads as the owner's same refusal reads. So is a refusal of the fetch resends at a retry time whose low end is not the engine's constant.
///
/// The case rejects a line that prints the kind's name behind the field, one that reads a bound's number from another constant, as the slot cap's for the window's, one that prints the budget's last charge where the bytes needed stand, one that prints a later client's refusal with no index, one that prints the constant of the fetch resends where the low end of the ladder's own retry time stands, and a line of the slots that names no cause of a slot that leaves an endpoint out.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refusal_s_line_states_its_bound_with_its_constant_s_number_and_names_both_fields() {
    let (retry, attempts) = (FetchConfig::MIN_RETRY_US, FetchConfig::MIN_ATTEMPTS);
    // The engine's own function gives the low end of the resends for the fixture's retry time.
    let retry_us = client().fetch.retry_us;
    let least = FetchConfig::least_attempts(retry_us);
    let lines = [
        (
            "a session window one above the engine's largest",
            format!(
                "clients.caps: a session cap lies outside the engine's range: `slots` in 1 through {MAX_SLOT_CAP}, `window` in 1 through {MAX_WINDOW}"
            ),
        ),
        (
            "a fetch retry time under the engine's low end",
            format!(
                "clients.fetch.retry_us: a retry time of {} microseconds is below the engine's low end, {retry}",
                retry - 1
            ),
        ),
        (
            "fetch resends under the engine's low end",
            format!(
                "clients.fetch.attempts: {} resends are below {least}, the engine's low end for a retry time, `clients.fetch.retry_us`, of {retry_us} microseconds",
                attempts - 1
            ),
        ),
        (
            "fetch boxes one below the fetch window",
            "clients.fetch.boxes: 3 boxes are below the client's fetch window as the fetch core clamps it, 4 fragments, so a get granted its full window could never start"
                .to_owned(),
        ),
        (
            "a controller's endpoint of no byte",
            "supervisor: the controller's endpoint id is empty, so a request of the containment channel would name nothing"
                .to_owned(),
        ),
        (
            "a controller's endpoint of two lines",
            "supervisor: the controller's endpoint id holds a line break, so a request of the containment channel would span frames"
                .to_owned(),
        ),
        (
            "a controller's endpoint one byte past the longest its acknowledgement frames",
            "supervisor: the controller's endpoint id is too long for the containment channel's frames"
                .to_owned(),
        ),
        (
            "a slot of an owner and its standby with no client for the standby",
            "clients: the list is not the one the runtime's one slot names: the slot of `slots` lists an owner and its standbys, with one client for each, and it stands over the peers of `dataplane.peers` and not over this list, so an endpoint the slot lists has no client or a client stands that the slot does not list"
                .to_owned(),
        ),
        (
            "a slot of an owner and its standby with no peer for the standby",
            "dataplane.peers: the list is not one the clients and the wire take: it holds another count of peers than `clients` holds clients, where client `i` serves peer `i`, more peers than a peer index names, or two peers at one address whose source ports overlap"
                .to_owned(),
        ),
        (
            "a slot that leaves the standby out beside two clients and two peers",
            "slots: the list is not one slot, under a shard number from 1, that lists each endpoint that may serve its shard once, the owner and its standbys: it holds no slot or a second one, the slot declares shard zero, or the slot lists no endpoint, an endpoint twice, or an endpoint that neither a client of `clients` nor a peer of `dataplane.peers` stands for, or leaves out an endpoint that a client and a peer stand for"
                .to_owned(),
        ),
        (
            "a batch above the request driver's bound, inside a reserve that holds it",
            format!(
                "clients.batch: the batch lies outside 1 through {INVALIDATED_INBOX}, the INVALIDATED frames the engine keeps between two turns"
            ),
        ),
        (
            "a batch above the reserve",
            "clients.batch: the batch is zero or above the receive reserve, `dataplane.reserve`"
                .to_owned(),
        ),
        (
            "a reserve at the receive pool's count",
            "dataplane.reserve: the reserve is not below the count of the `PacketReceive` pool of `dataplane.pools`"
                .to_owned(),
        ),
        (
            "bootstrap resends at the engine's CONFIRM repeats",
            format!(
                "clients.bootstrap_attempts: the bootstrap resends do not exceed the engine's CONFIRM repeats, {CONFIRM_REPEATS}"
            ),
        ),
        (
            "a backoff ceiling one microsecond below the opening time",
            "backoff_ceiling_us: the ceiling lies below the client's opening time: `clients.bootstrap_attempts` resends and one more, each `clients.bootstrap_retry_us` microseconds apart"
                .to_owned(),
        ),
        (
            "a silence floor one microsecond below the larger retry interval",
            "silence_floor_us: the floor lies below the larger of the client's two retry intervals, `clients.fetch.retry_us` and `clients.upload.retry_us`"
                .to_owned(),
        ),
        (
            "a base port whose last source port is past the port numbers",
            format!(
                "dataplane.port: the last of the {SOURCE_PORTS} consecutive source ports that start at this host's base port lies above the last port number, 65535"
            ),
        ),
        (
            "a peer's base port whose last source port is past the port numbers",
            format!(
                "dataplane.peers: the last of the {SOURCE_PORTS} consecutive source ports that start at a peer's base port lies above the last port number, 65535"
            ),
        ),
        (
            "read-response buffers shorter than one fragment",
            format!(
                "dataplane.pools: the list holds no `ReadResponse` buffer of at least one fragment, {FRAGMENT_LEN} bytes, for a put of each client of `clients` to send from: no buffer of that kind, fewer buffers than clients, or buffers shorter than one fragment"
            ),
        ),
        (
            "fewer entries than request slots",
            "entries: fewer entries than a client's request slots, `clients.caps.slots`"
                .to_owned(),
        ),
        (
            "no pool",
            "dataplane.pools: the list holds no pool".to_owned(),
        ),
    ];
    let short = ConfigError::EngineBytes {
        exceeded: EngineBudgetExceeded {
            limit: 100,
            used: 60,
            requested: 50,
        },
        part: "entries",
    };
    let (mut read, mut held): (Vec<_>, Vec<_>) = lines
        .into_iter()
        .map(|(bound, line)| (line_of(bound), line))
        .unzip();
    // A standby's refusal, under its index: the owner's batch stands at the request driver's bound and the standby's passes it, inside a reserve that holds both.
    let mut standby = config();
    roomy(&mut standby, INVALIDATED_INBOX + 1);
    standby.clients[0].batch = INVALIDATED_INBOX;
    paired(&mut standby);
    standby.clients[1].batch = INVALIDATED_INBOX + 1;
    let later = standby
        .validate()
        .expect_err("the standby's batch is refused");
    read.push(later.to_string());
    held.push(format!(
        "clients.batch: the client at index 1 of `clients`: the batch lies outside 1 through {INVALIDATED_INBOX}, the INVALIDATED frames the engine keeps between two turns"
    ));
    // A retry time whose low end of resends lies above the constant: at 3,000 microseconds a waiting read's answer comes behind 35 waits, of which the first three resends cover 7 and each resend behind them 8, so the low end is 3 and 4 more, 7, worked by hand. One resend fewer is refused.
    let mut quick = config();
    quick.clients[0].fetch.retry_us = 3_000;
    quick.clients[0].fetch.attempts = 6;
    let few = quick.validate().expect_err("six resends are refused");
    read.push(few.to_string());
    held.push("clients.fetch.attempts: 6 resends are below 7, the engine's low end for a retry time, `clients.fetch.retry_us`, of 3000 microseconds".to_owned());
    read.push(short.to_string());
    held.push("dataplane.engine_bytes: the limit does not hold the whole of what the start charges, and `entries` is the first part past it: 110 bytes are needed, 60 charged and 50 more, and the limit is 100".to_owned());
    assert_eq!(read, held);
    let handed: Box<dyn std::error::Error> = Box::new(short);
    assert_eq!(
        handed.to_string(),
        read[read.len() - 1],
        "the refusal is an error"
    );
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_refusal_carries_the_validator_s_own_error() {
    let refusal = |change: fn(&mut Config)| {
        let mut config = config();
        change(&mut config);
        config.validate().expect_err("the change is refused")
    };
    assert_eq!(
        refusal(|config| config.dataplane.pools.clear()),
        ConfigError::Arena(BufferConfigError::NoPools)
    );
    assert_eq!(
        refusal(|config| config.clients[0].batch = 0),
        ConfigError::Batch,
        "the hosted row on a client's batch stands ahead of the endpoint's validator"
    );
    assert_eq!(
        refusal(|config| config.clients[0].batch = config.dataplane.reserve + 1),
        ConfigError::Endpoint(EndpointConfigError::Batch)
    );
    assert_eq!(
        refusal(|config| roomy(config, INVALIDATED_INBOX + 1)),
        ConfigError::Batch,
        "a batch above the request driver's bound, inside a reserve that holds it"
    );
    let mut bound = config();
    roomy(&mut bound, INVALIDATED_INBOX);
    let refused = bound.validate().err();
    assert_eq!(
        refused, None,
        "a batch at the request driver's bound passes"
    );
    assert_eq!(
        refusal(RESERVE.change),
        ConfigError::Endpoint(EndpointConfigError::Receive(PacketPoolError::Reserve))
    );
    let ring = EndpointConfigError::Ring {
        reserve: 23,
        ring: 16,
        batch: 8,
    };
    assert_eq!(ConfigError::Endpoint(ring).field(), "dataplane.reserve");
    // Three values that differ, so a line that exchanges two of them reads another sentence.
    assert_eq!(
        ConfigError::Endpoint(ring).to_string(),
        "dataplane.reserve: the reserve of 23 buffers is below the stated receive ring of 16 plus one batch, `clients.batch`, of 8"
    );
    assert_eq!(refusal(|config| config.entries = 1), ConfigError::Entries);
    assert_eq!(
        refusal(|config| {
            (config.dataplane.pools).retain(|pool| pool.kind != PoolKind::ReadResponse);
        }),
        ConfigError::Sources
    );
    assert_eq!(
        refusal(|config| resize(config, PoolKind::ReadResponse, FRAGMENT_LEN / 2)),
        ConfigError::Sources,
        "a put sends from no buffer shorter than one fragment"
    );
    let mut least = config();
    resize(&mut least, PoolKind::ReadResponse, FRAGMENT_LEN);
    let refused = least.validate().err();
    assert_eq!(refused, None, "buffers of one fragment pass");
    // The passing side of the unit's two own bounds that compare with a count: the least value each admits.
    assert_eq!(
        refusal(|config| config.clients[0].bootstrap_attempts = CONFIRM_REPEATS),
        ConfigError::BootstrapAttempts
    );
    let mut least = config();
    least.clients[0].bootstrap_attempts = CONFIRM_REPEATS + 1;
    let refused = least.validate().err();
    assert_eq!(
        refused, None,
        "one bootstrap resend above the engine's CONFIRM repeats passes"
    );
    let mut least = config();
    least.entries = least.clients[0].caps.slots;
    let refused = least.validate().err();
    assert_eq!(refused, None, "entries equal to the request slots pass");
    assert_eq!(
        refusal(|config| config.supervisor = controlled("")),
        ConfigError::Supervisor(EndpointError::Empty)
    );
    assert_eq!(
        refusal(|config| config.supervisor = controlled("a\rcontain b")),
        ConfigError::Supervisor(EndpointError::LineBreak)
    );
    assert_eq!(
        refusal(|config| config.supervisor = controlled(&"x".repeat(LONGEST_ENDPOINT + 1))),
        ConfigError::Supervisor(EndpointError::Long)
    );
    let mut longest = config();
    longest.supervisor = controlled(&"x".repeat(LONGEST_ENDPOINT));
    let refused = longest.validate().err();
    assert_eq!(refused, None, "the longest endpoint id passes");
    assert_eq!(
        refusal(|config| {
            config.supervisor = controlled("");
            config.clients.clear();
        }),
        ConfigError::Supervisor(EndpointError::Empty),
        "the endpoint is refused ahead of the client count"
    );
    let behind = refusal(|config| {
        config.supervisor = controlled("");
        config.mappings = PathBuf::from("bind/mappings");
    });
    assert!(
        matches!(behind, ConfigError::Mappings(_)),
        "the mappings path's form is refused ahead of the endpoint: {behind:?}"
    );
}

/// `contain` writes `contain <endpoint>` to `requests` and waits for `contained <endpoint>` on `acknowledgements`, skipping frames for other endpoints.
#[test]
fn a_controller_s_channel_builds_the_supervisor_that_asks_over_its_two_files() {
    let parking = matches!(Supervision::default(), Supervision::Parking);
    assert!(
        parking,
        "a service that names no controller gets the parking one"
    );
    let (mut asked, requests) = std::io::pipe().expect("a pipe");
    let (acknowledgements, mut controller) = std::io::pipe().expect("a pipe");
    let supervision = Supervision::Controller(Controller {
        endpoint: "endpoint-7".to_owned(),
        requests: Arc::new(File::from(OwnedFd::from(requests))),
        acknowledgements: Arc::new(File::from(OwnedFd::from(acknowledgements))),
    });
    let supervisor = supervision.supervisor().expect("the endpoint's id frames");
    assert!(!supervisor.verified(), "no acknowledgement was read");
    let frames = b"contained endpoint-70\ncontained endpoint-7\n";
    controller
        .write_all(frames)
        .expect("the pipe takes two frames");
    let caller = {
        let supervisor = Arc::clone(&supervisor);
        thread::spawn(move || supervisor.contain())
    };
    let began = Instant::now();
    while !caller.is_finished() {
        let prompt = began.elapsed() < Duration::from_secs(30);
        assert!(prompt, "the acknowledgement releases the caller");
        thread::yield_now();
    }
    caller.join().expect("the released caller returned");
    assert!(supervisor.verified(), "the acknowledgement was read");
    // Dropping both holders closes the write end of the requests' pipe, so `read_to_string` returns at the supervisor's last byte.
    drop((supervisor, supervision));
    let mut written = String::new();
    (asked.read_to_string(&mut written)).expect("the requests are read");
    assert_eq!(written, "contain endpoint-7\n");
}

/// A session window outside the range the engine negotiates is refused as the caps' own kind, which names the client's caps, with every other bound met, and both ends of the range pass. The ends are the engine's constants, 1 and `MAX_WINDOW`, and the refusal is the engine's own range check, called behind the endpoint's validator: a slot cap that validator refuses keeps the validator's error, whatever the window.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_session_window_outside_the_engine_s_range_is_refused_as_the_caps_and_both_ends_pass() {
    let windowed = |window: u32| {
        let mut config = config();
        config.clients[0].caps.window = window;
        config.validate().map(drop)
    };
    for window in [1, MAX_WINDOW] {
        assert_eq!(windowed(window), Ok(()), "a window of {window} passes");
    }
    for window in [0, MAX_WINDOW + 1] {
        let refused = windowed(window).expect_err("a window outside the range is refused");
        assert_eq!(refused, ConfigError::Caps, "a window of {window}");
        assert_eq!(refused.field(), "clients.caps");
    }
    let mut slotless = config();
    slotless.clients[0].caps = Caps {
        slots: 0,
        window: 0,
    };
    assert_eq!(
        slotless.validate().err(),
        Some(ConfigError::Endpoint(EndpointConfigError::RequestSlots)),
        "the endpoint's validator decides ahead of the range check"
    );
}

/// No printed form holds a byte of the key. The credential prints as its type's name alone, in the plain and the alternate form, whatever its bytes, and a configuration prints the same text for two credentials that differ in every byte, with no `key` field. The constructor changes no byte and refuses no value, the least and the largest among them, and the type is the array's size and alignment.
#[test]
fn the_credential_s_and_a_configuration_s_printed_forms_hold_no_byte_of_the_key() {
    let keys = [
        [0x00; 32],
        [0x5A; 32],
        [0xFF; 32],
        std::array::from_fn(|at| at as u8),
    ];
    for bytes in keys {
        let key = PrincipalKey::from_bytes(bytes);
        assert_eq!(key.bytes(), &bytes, "the constructor changes no byte");
        assert_eq!(format!("{key:?}"), "PrincipalKey { .. }");
        assert_eq!(format!("{key:#?}"), "PrincipalKey { .. }");
    }
    assert_eq!(
        (size_of::<PrincipalKey>(), align_of::<PrincipalKey>()),
        (size_of::<[u8; 32]>(), align_of::<[u8; 32]>())
    );
    let printed = |bytes: [u8; 32]| {
        let mut config = config();
        config.key = PrincipalKey::from_bytes(bytes);
        (format!("{config:?}"), format!("{config:#?}"))
    };
    let [first, second] = [[0x5A; 32], [0xA5; 32]].map(printed);
    assert_eq!(
        first, second,
        "a configuration prints the same text whatever its key"
    );
    let (plain, _) = first;
    assert!(
        plain.contains("principal") && !plain.contains("key:"),
        "{plain}"
    );
}

/// A watched deadline of zero is refused by its own error, the recovery's ahead of the teardown's as the error's variants stand, and the least positive deadlines pass: the bring-up's watchdogs read a zero deadline as one already passed, and the check holds the zero value alone. The polling thread's idle period stays free to be zero.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_watched_deadline_of_zero_is_refused_by_its_own_error_and_the_least_positive_one_passes() {
    let (zero, least) = (
        std::time::Duration::ZERO,
        std::time::Duration::from_nanos(1),
    );
    let refusal = |recovery, teardown| {
        let mut config = config();
        (config.dataplane.recovery, config.dataplane.teardown) = (recovery, teardown);
        config.idle_sleep_us = 0;
        config.validate().map(|_| ())
    };
    assert_eq!(refusal(zero, least), Err(ConfigError::Recovery));
    assert_eq!(refusal(least, zero), Err(ConfigError::Teardown));
    assert_eq!(
        refusal(zero, zero),
        Err(ConfigError::Recovery),
        "the first failing check decides"
    );
    assert_eq!(
        refusal(least, least),
        Ok(()),
        "a positive deadline passes, with an idle period of zero"
    );
}

/// The client list's refusals name `clients` and the peer list's name `dataplane.peers`: with one correct client, a missing or a second peer names the list whose edit cures it. The unchanged value, one client for one peer, is the control.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_peer_list_error_names_the_peer_list_and_a_client_list_error_the_clients() {
    let checked = |change: fn(&mut Config)| {
        let mut config = config();
        change(&mut config);
        config.validate().map(|_| ())
    };
    assert_eq!(checked(|_| {}), Ok(()), "one client for one peer passes");
    let clients: [fn(&mut Config); 2] = [
        |config| config.clients.clear(),
        |config| config.clients.push(client()),
    ];
    for change in clients {
        let refused = checked(change).expect_err("a client list of another count than one");
        assert_eq!(refused, ConfigError::Clients);
        assert_eq!(refused.field(), "clients");
    }
    let peers: [fn(&mut Config); 2] = [
        |config| config.dataplane.peers.clear(),
        |config| config.dataplane.peers.extend_from_within(..),
    ];
    for change in peers {
        let refused = checked(change).expect_err("a peer list of another count than one");
        assert_eq!(refused, ConfigError::Peers);
        assert_eq!(refused.field(), "dataplane.peers");
    }
}

/// The declared shard is a number from 1: one slot of endpoint 0 passes under 1 and under the largest number, whatever shard that is, and zero, which is no shard number, is refused as the slots'. The list's other refusals stand in the table of the bounds; a load that holds the number to one value, or that takes zero, fails here.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_slot_s_shard_number_passes_from_one_through_the_largest_and_zero_is_refused_as_the_slots() {
    let declared = |shard: u32| {
        let mut config = config();
        config.slots[0].shard = shard;
        config.validate().map(|valid| valid.config().slots.clone())
    };
    for shard in [1, u32::MAX] {
        let endpoints = vec![0];
        assert_eq!(declared(shard), Ok(vec![Slot { shard, endpoints }]));
    }
    assert_eq!(declared(0), Err(ConfigError::Slots));
    assert_eq!(ConfigError::Slots.field(), "slots");
}

/// `Config::validate` preserves the engine's fetch-ladder error and identifies the failing field. If both fields fail, `clients.fetch.retry_us` takes precedence over `clients.fetch.attempts`. At 1,000 µs, the minimum is 15 resends.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_fetch_ladder_under_a_low_end_is_refused_by_its_field_and_the_least_ladder_passes() {
    let checked = |retry_us: u64, attempts: u32| {
        let mut config = config();
        let fetch = &mut config.clients[0].fetch;
        (fetch.retry_us, fetch.attempts) = (retry_us, attempts);
        config.validate().map(|_| ())
    };
    assert_eq!(FetchConfig::MIN_RETRY_US, 1_000);
    let (retry_us, attempts) = (1_000, 15);
    assert_eq!(checked(retry_us, attempts), Ok(()));
    let short = FetchLadderError::RetryUs {
        found: retry_us - 1,
    };
    let refused = checked(retry_us - 1, attempts).expect_err("a retry time under its low end");
    assert_eq!(refused, ConfigError::FetchLadder(short));
    assert_eq!(refused.field(), "clients.fetch.retry_us");
    for found in [attempts - 1, FetchConfig::MIN_ATTEMPTS] {
        let few = FetchLadderError::Attempts {
            found,
            retry_us,
            least: attempts,
        };
        let refused = checked(retry_us, found).expect_err("a resend count under its least");
        assert_eq!(refused, ConfigError::FetchLadder(few));
        assert_eq!(refused.field(), "clients.fetch.attempts");
    }
    assert_eq!(
        checked(retry_us - 1, attempts - 1),
        Err(ConfigError::FetchLadder(short)),
        "the retry time is judged first"
    );
}

/// A product that overflows still names `entries`, under the largest limit a budget can state: no limit holds a count of bytes that cannot be formed, so the refusal is the product's and not the budget's. Under a stated limit of one byte the checks' refusal carries that limit and the sizing call's carries the largest count, since the call reads no limit of the value.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_product_that_overflows_names_entries_under_the_largest_limit() {
    let mut config = config();
    config.dataplane.engine_bytes = usize::MAX;
    (config.entries, config.metadata_cap, config.body_cap) = (u32::MAX, u32::MAX, u32::MAX);
    let refused = config.validate().expect_err("the product overflows");
    let uncounted = EngineBudgetExceeded {
        limit: usize::MAX,
        used: 0,
        requested: usize::MAX,
    };
    assert_eq!(refused, ConfigError::EntryBytes(uncounted));
    assert_eq!(refused.field(), "entries");

    // THE SIZING CALL READS NO LIMIT OF THE VALUE: under a stated limit of one byte the checks carry that limit in the product's refusal, and the sizing call carries the largest count. A sizing call that handed the value's own limit on would read one byte in both.
    let mut stated = self::config();
    stated.dataplane.engine_bytes = 1;
    (stated.entries, stated.metadata_cap, stated.body_cap) = (u32::MAX, u32::MAX, u32::MAX);
    let sized = stated.engine_bytes_needed();
    assert_eq!(sized, Err(ConfigError::EntryBytes(uncounted)));
    let refused = stated.validate().expect_err("the product overflows");
    let under_one = EngineBudgetExceeded {
        limit: 1,
        ..uncounted
    };
    assert_eq!(refused, ConfigError::EntryBytes(under_one));

    // A product past the largest count whose remainder a budget could hold: the refusal is the product's own check and no later step's. With the first values the sum of a wrapped product and the fixed bytes overflows too, so a product that wraps is refused there by that sum; with these it is not.
    let mut config = self::config();
    config.dataplane.engine_bytes = usize::MAX;
    (config.entries, config.metadata_cap, config.body_cap) = (3 << 30, u32::MAX, u32::MAX);
    let (entries, room) = (u64::from(config.entries), 2 * u64::from(u32::MAX));
    assert_eq!(
        room.checked_mul(entries),
        None,
        "the buffers' product cannot be formed"
    );
    let fixed = entries * u64::try_from(RECORD_BYTES + WAITER_BYTES).expect("a size is a u64");
    let remainder = room.wrapping_mul(entries).checked_add(fixed);
    assert!(
        remainder.is_some_and(|bytes| usize::try_from(bytes).is_ok()),
        "its remainder with the fixed bytes is a count a budget can hold"
    );
    let refused = config.validate().expect_err("the product overflows");
    assert_eq!(refused, ConfigError::EntryBytes(uncounted));
    assert_eq!(refused.field(), "entries");
}

/// A debit whose buffers' product can be formed and whose sum with the entries' fixed bytes cannot still names `entries`, and leaves the budget's use unchanged: an overflow at any step of forming the debit is the configuration's.
#[test]
fn a_debit_whose_sum_overflows_names_entries_though_its_product_can_be_formed() {
    let mut config = config();
    (config.entries, config.metadata_cap, config.body_cap) = (1 << 31, u32::MAX, u32::MAX);
    let entries = u64::from(config.entries);
    let buffers = entries.checked_mul(2 * u64::from(u32::MAX));
    let buffers = buffers.expect("the buffers' product can be formed");
    let each = u64::try_from(RECORD_BYTES + WAITER_BYTES).expect("a size is a u64");
    let fixed = entries.checked_mul(each);
    let fixed = fixed.expect("the fixed bytes can be formed");
    assert_eq!(buffers.checked_add(fixed), None, "their sum cannot");
    let mut budget = EngineBudget::new(usize::MAX);
    let refused = config.charge_entries(&mut budget);
    let refused = refused.expect_err("the sum overflows");
    let uncounted = EngineBudgetExceeded {
        limit: usize::MAX,
        used: 0,
        requested: usize::MAX,
    };
    assert_eq!(refused, ConfigError::EntryBytes(uncounted));
    assert_eq!(refused.field(), "entries");
    assert_eq!(budget.used(), 0, "a refused debit leaves the use unchanged");
}

/// A PART WITH NO SIZE IS THE BRING-UP'S TO REFUSE: a payload pool of no descriptor has no size by the pool's own function, and the sum counts it at no byte. The value passes the checks under the fixture's limit, so its refusal stays the bring-up's, by its own check of its values, and the public sum of that value is the fixture's less the fixture's payload pool, by the pool's own function at the fixture's descriptors. A sum that refused such a part at load, or one that took the missing size for the largest count, would refuse the value by `dataplane.engine_bytes`.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_payload_pool_of_no_descriptor_is_counted_at_no_byte_and_passes_the_checks() {
    let fixture = config();
    let payload = PacketMempool::payload_charge(fixture.dataplane.descriptors);
    let payload = payload.expect("the fixture's payload pool has a size");
    assert_eq!(PacketMempool::payload_charge(0), None);
    let mut config = config();
    config.dataplane.descriptors = 0;
    assert_eq!(whole(&config), whole(&fixture) - payload);
    assert!(
        config.validate().is_ok(),
        "the bring-up refuses, not the checks"
    );
}

/// THE SOURCE SLOTS STOP AT 65,536: the sum counts one source slot for each `ReadResponse` buffer up to the 65,536 a frame's slot index names and none past it, while the arena and the burst keep growing with the pool. The case sizes values alone, at the fixture's count and at 65,535, 65,536 and 65,537 buffers: it takes the arena's own charge and the burst's own charge at the pool's count off each public sum, and holds what is left to the fixture's by the case's own count of slots times one slot's size. A sum that sized the slots by the pool's raw count grows by a slot at 65,537, and a sum with another cap, or none, misses a figure. No arena is built and nothing is started.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_sum_counts_a_source_slot_for_each_read_response_buffer_up_to_65536_and_none_past_it() {
    let slot = size_of::<SourceSlot<'_>>();
    let sources = |pool: &&mut PoolSpec| pool.kind == PoolKind::ReadResponse;
    // The sum of a value of `count` read-response buffers, less the two parts that grow with the pool's raw count.
    let rest = |count: u32| {
        let mut config = config();
        let pool = config.dataplane.pools.iter_mut().find(sources);
        pool.expect("a read-response pool").count = count;
        let arena = config.dataplane.config().arena.validate();
        let arena = arena.expect("a valid arena").charge();
        let (peers, batch) = (config.dataplane.peers.len(), config.dataplane.batch);
        let burst = Burst::<EnaPort<'_>>::charge(count as usize, peers, batch);
        whole(&config) - arena - burst.expect("a burst the checks size")
    };
    let mut fixture = config();
    let fixture = fixture.dataplane.pools.iter_mut().find(sources);
    let fixture = fixture.expect("a read-response pool").count;
    let base = rest(fixture);
    let more = |count: usize| base + (count - fixture as usize) * slot;
    assert_eq!(rest(65_535), more(65_535));
    assert_eq!(rest(65_536), more(65_536));
    assert_eq!(rest(65_537), more(65_536), "no slot past 65,536");
}

/// THE TWO OVERFLOWS, the second: entries whose bytes can be formed and are the largest count exactly leave no room for the next part, so the sum of the start's parts passes `usize` at the arena's backing. Under the largest limit the refusal names `dataplane.engine_bytes` and that part, with the entries' bytes as the bytes ahead of it and a request that cannot be counted, through the checks and through the public sum alike. Under a stated limit the entries already pass, the checks name the entries, the first part past the limit, with no byte ahead of them, and the public sum still names the arena's backing. The entries' own overflow, of their product or of their sum with the fixed bytes, names `entries`, as `a_product_that_overflows_names_entries_under_the_largest_limit` and `a_debit_whose_sum_overflows_names_entries_though_its_product_can_be_formed` hold.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_sum_of_the_parts_that_overflows_names_engine_bytes_and_the_overflowing_part() {
    let mut config = config();
    largest_entries(&mut config);
    let entries = entry_bytes(&config).checked_add(fixed_bytes(&config));
    assert_eq!(
        entries,
        Some(usize::MAX),
        "the entries' bytes can be formed"
    );
    let exceeded = EngineBudgetExceeded {
        limit: usize::MAX,
        used: usize::MAX,
        requested: usize::MAX,
    };
    let overflow = ConfigError::EngineBytes {
        exceeded,
        part: "arena backing",
    };
    assert_eq!(config.engine_bytes_needed(), Err(overflow.clone()));
    let refused = config.validate().expect_err("the sum cannot be counted");
    assert_eq!(refused, overflow);
    assert_eq!(refused.field(), "dataplane.engine_bytes");

    // AN EARLIER SHORTAGE KEEPS ITS NAME: under a stated limit that the entries already pass, the checks name the entries, the first part past the limit, with no byte held and a count of the bytes needed that cannot be formed. The sizing call reads no limit of the value, so no part is short ahead of the addition that passes the count, and it still names the arena's backing. A sum that let the later overflow take the shortage's place would name the arena's backing under the stated limit, with more bytes held than the limit.
    for limit in [0, 1] {
        let mut short = self::config();
        largest_entries(&mut short);
        short.dataplane.engine_bytes = limit;
        assert_eq!(short.engine_bytes_needed(), Err(overflow.clone()));
        let refused = short.validate().expect_err("the entries pass the limit");
        let exceeded = EngineBudgetExceeded {
            limit,
            used: 0,
            requested: usize::MAX,
        };
        let first = ConfigError::EngineBytes {
            exceeded,
            part: "entries",
        };
        assert_eq!(refused, first, "a stated limit of {limit}");
    }
}

/// The two byte limits are refused at zero together and at no other value: both at zero are refused as the entries' room, naming `body_cap`, and one byte in the body's limit alone or in the metadata's alone passes. The refusal stands in its place among the checks: both limits zero with fewer entries than request slots read the room's refusal, which comes first, and both zero with a packet buffer whose room the native code refuses read that buffer's refusal, which comes ahead of the room's.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn both_byte_limits_at_zero_are_refused_together_and_one_byte_in_either_passes() {
    let limited = |caps: (u32, u32)| {
        let mut config = config();
        (config.metadata_cap, config.body_cap) = caps;
        config
    };
    let refused = limited((0, 0)).validate().err();
    assert_eq!(refused, Some(ConfigError::EntryRoom));
    assert_eq!(ConfigError::EntryRoom.field(), "body_cap");
    for caps in [(0, 1), (1, 0)] {
        let taken = limited(caps).validate();
        assert!(taken.is_ok(), "limits of {caps:?}: {:?}", taken.err());
    }
    let mut few = limited((0, 0));
    few.entries = few.clients[0].caps.slots - 1;
    assert_eq!(few.validate().err(), Some(ConfigError::EntryRoom));
    let mut wide = limited((0, 0));
    resize(&mut wide, PoolKind::PacketHeader, 128 << 10);
    let header = ConfigError::PacketRoom(PoolKind::PacketHeader);
    assert_eq!(wide.validate().err(), Some(header));
}

/// The debit is what the allocator is asked: at the fixture's count, with one byte of room in the body's limit alone and with the fixture's caps, the bytes the table's build and its lock's request on this thread equal the budget's use behind the checks. Between two counts of entries at one byte of room the two builds' requests differ by what the entries between them take: a record, a waiter and a buffer of that room for each. The one block a runtime and its handles share for each start is no entry's and is not built here.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_debit_is_the_bytes_the_table_s_build_and_its_lock_s_ask_the_allocator_for() {
    let fixture = config();
    for caps in [(0, 1), (fixture.metadata_cap, fixture.body_cap)] {
        let mut config = config();
        (config.metadata_cap, config.body_cap) = caps;
        let valid = config.validate().expect("the configuration is valid");
        let (requested, charged) = built_bytes(valid);
        assert_eq!(requested, charged.budget.used(), "caps {caps:?}");
    }
    let sized = |entries: u32| {
        let mut config = config();
        (config.entries, config.metadata_cap, config.body_cap) = (entries, 0, 1);
        config
    };
    let requested = |entries: u32| {
        built_bytes(
            sized(entries)
                .validate()
                .expect("the configuration is valid"),
        )
        .0
    };
    let (few, many) = (fixture.entries, 2 * fixture.entries + 1);
    let grown = (many - few) as usize * (RECORD_BYTES + WAITER_BYTES)
        + (entry_bytes(&sized(many)) - entry_bytes(&sized(few)));
    assert_eq!(
        requested(many) - requested(few),
        grown,
        "the builds' requests grow by one record, one waiter and one buffer an entry"
    );
}

/// The largest count of entries at both limits zero is refused for its room, ahead of the debit: the refusal names `body_cap`, and the refused call asks the allocator for the bytes the fixture's own count asks when it is refused. With one byte of room in the body's limit the largest count is refused as the budget's shortage, through the checks at the fixture's stated budget: the entries' bytes can be formed, by the case's own checked arithmetic, so the refusal is no overflow and names `dataplane.engine_bytes` with the limit, `entries` as the first part past it and, as the bytes needed, the whole of what that count's start charges, which the case forms from the public sum at the fixture's count and the growth of the three parts a count of entries sizes, and which the public sum at the largest count equals; the entries' bytes alone already pass the limit. The budget's use reads zero in the refusal, no table is built, and the refused call asks the allocator for a figure that no count of entries scales.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_largest_count_of_entries_is_refused_for_its_room_at_no_byte_and_as_the_budget_s_shortage_at_one()
 {
    let mut roomless = config();
    (roomless.entries, roomless.metadata_cap, roomless.body_cap) = (u32::MAX, 0, 0);
    let (refused, heap_of_no_room) = refusal_and_its_heap(roomless);
    assert_eq!(refused, ConfigError::EntryRoom);
    assert_eq!(refused.field(), "body_cap");
    let mut largest = config();
    (largest.entries, largest.metadata_cap, largest.body_cap) = (u32::MAX, 0, 1);
    let limit = largest.dataplane.engine_bytes;
    let fixed = (largest.entries as usize).checked_mul(RECORD_BYTES + WAITER_BYTES);
    let needed = fixed.and_then(|fixed| fixed.checked_add(entry_bytes(&largest)));
    let needed = needed.expect("the bytes of the largest count can be formed");
    assert!(needed > limit, "and they pass the fixture's budget");
    // THE WHOLE OF THE LARGEST COUNT, formed apart from its own sum: the public sum of the fixture's count at the same limits, with the three parts a count of entries sizes taken off at that count and put on at the largest: the entries, by the case's own arithmetic, and the polling side's storage and the request driver's records, each by its own size function at the full-width count. A sum that lost a part at the largest count, or handed one a narrowed count, misses the figure; that the two size functions are right at that count is theirs to show.
    let by_count = |config: &Config, entries: usize| {
        let polling = Polling::bytes(config.entries).expect("the polling side's bytes");
        entries + polling + driver_charge(config)
    };
    let mut small = largest.clone();
    small.entries = config().entries;
    let entries_of_small = fixed_bytes(&small) + entry_bytes(&small);
    let whole_of_largest =
        whole(&small) - by_count(&small, entries_of_small) + by_count(&largest, needed);
    assert_eq!(whole(&largest), whole_of_largest);
    let (refused, heap) = refusal_and_its_heap(largest.clone());
    let exceeded = EngineBudgetExceeded {
        limit,
        used: 0,
        requested: whole_of_largest,
    };
    let short_of = |exceeded| ConfigError::EngineBytes {
        exceeded,
        part: "entries",
    };
    assert_eq!(refused, short_of(exceeded));
    assert_eq!(refused.field(), "dataplane.engine_bytes");
    let mut few = config();
    (few.metadata_cap, few.body_cap) = (0, 1);
    few.dataplane.engine_bytes = fixed_bytes(&few) + entry_bytes(&few) - 1;
    let (_, heap_of_few) = refusal_and_its_heap(few);
    assert_eq!(
        heap, heap_of_few,
        "a refused call asks the allocator for the same bytes at every count of entries"
    );
    assert_eq!(
        heap_of_no_room, heap_of_few,
        "and the refusal of no room asks for no byte more, ahead of the debit"
    );
}

/// The entries' bytes at the bound, with one byte of room in the body's limit alone. Under a limit that holds every part of the start, the checks pass with the budget's use at exactly a record, a waiter and that buffer for each of the fixture's entries, the bytes the table and its lock then ask the allocator for; the debit called on a budget of exactly those bytes passes with its use at its limit; and a limit one byte less than the debit is refused by `dataplane.engine_bytes` with the use unchanged. The refused call asks the allocator for no more than the passing one, whose checks build neither the table nor its lock. The fixed term alone, at a room of zero, is held on the debit called directly, which judges no room: behind an earlier charge the bound is what the budget has left.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_entries_fixed_bytes_pass_at_the_budget_and_are_refused_one_byte_short_with_nothing_built() {
    let mut config = config();
    (config.metadata_cap, config.body_cap) = (0, 1);
    let debit = fixed_bytes(&config) + entry_bytes(&config);
    let whole = whole(&config);
    let mut exact = config.clone();
    exact.dataplane.engine_bytes = whole;
    let before = crate::instrument::allocated_bytes();
    let valid = exact.validate();
    let heap_of_a_pass = crate::instrument::allocated_bytes() - before;
    let valid = valid.expect("a limit that holds every part passes");
    let (requested, charged) = built_bytes(valid);
    assert_eq!(
        (charged.budget.used(), charged.budget.limit()),
        (debit, whole)
    );
    assert_eq!(requested, debit, "the table and its lock");
    let mut budget = EngineBudget::new(debit);
    assert_eq!(config.charge_entries(&mut budget), Ok(()));
    assert_eq!((budget.used(), budget.limit()), (debit, debit));
    let mut short = config.clone();
    short.dataplane.engine_bytes = debit - 1;
    let (refused, heap) = refusal_and_its_heap(short);
    let short_of = |exceeded| ConfigError::EngineBytes {
        exceeded,
        part: "entries",
    };
    let exceeded = EngineBudgetExceeded {
        limit: debit - 1,
        used: 0,
        requested: whole,
    };
    assert_eq!(refused, short_of(exceeded));
    assert_eq!(refused.field(), "dataplane.engine_bytes");
    assert_eq!(
        heap, heap_of_a_pass,
        "a refused call allocates what the checks of a passing one do, and nothing of the table or its lock"
    );
    // The fixed term alone: the debit, called directly, charges a room of zero a record and a waiter an entry.
    (config.metadata_cap, config.body_cap) = (0, 0);
    let fixed = fixed_bytes(&config);
    let prior = 4_096;
    let mut budget = EngineBudget::new(prior + fixed);
    budget.charge(prior).expect("the earlier charge fits");
    assert_eq!(config.charge_entries(&mut budget), Ok(()));
    assert_eq!(
        (budget.used(), budget.limit()),
        (prior + fixed, prior + fixed)
    );
    let mut budget = EngineBudget::new(prior + fixed - 1);
    budget.charge(prior).expect("the earlier charge fits");
    let refused = config.charge_entries(&mut budget);
    let refused = refused.expect_err("one byte short");
    let exceeded = EngineBudgetExceeded {
        limit: prior + fixed - 1,
        used: prior,
        requested: fixed,
    };
    assert_eq!(refused, short_of(exceeded));
    assert_eq!(
        budget.used(),
        prior,
        "a refused debit leaves the use unchanged"
    );
}

/// What the wire's own construction says of `config`'s base ports: the stage's refusal, asked directly, over stations at the configuration's local port and at each peer's.
fn wired(config: &Config) -> Result<(), WireError> {
    let dataplane = &config.dataplane;
    let peers: Vec<Station> = (dataplane.peers.iter())
        .map(|&(ip, port)| station(ip.octets(), port))
        .collect();
    let local = station([10, 0, 2, 1], dataplane.port);
    Wire::new(local, &peers, &mut EngineBudget::unlimited()).map(drop)
}

/// A base port is judged at load as the wire judges it, by the wire's own predicate: the last base port that holds every source port passes the checks and the wire's construction, for this host, for a peer and for both, and one above it is refused by both, at load by the field of the port that is past the range, the local one first.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_base_port_is_refused_one_above_the_last_with_every_source_port_at_load_and_by_the_wire() {
    let last = u16::MAX - (SOURCE_PORTS - 1);
    assert_eq!(last, 65_528, "the last base port with every source port");
    assert_eq!(PAST_LAST_PORT, last + 1);
    let fixture = config().dataplane;
    let (local, peer) = (fixture.port, fixture.peers[0].1);
    let ported = |local: u16, peer: u16| {
        let mut config = config();
        (config.dataplane.port, config.dataplane.peers[0].1) = (local, peer);
        let wire = wired(&config);
        (config.validate().map(drop), wire)
    };
    for admitted in [(last, peer), (local, last), (last, last)] {
        let (local, peer) = admitted;
        assert_eq!(ported(local, peer), (Ok(()), Ok(())), "{admitted:?}");
    }
    assert_eq!(
        ported(last + 1, peer),
        (Err(ConfigError::Port), Err(WireError::Ports))
    );
    assert_eq!(
        ported(local, last + 1),
        (Err(ConfigError::PeerPort), Err(WireError::Ports))
    );
    assert_eq!(
        ported(last + 1, last + 1),
        (Err(ConfigError::Port), Err(WireError::Ports)),
        "the first failing check decides"
    );
    assert_eq!(ConfigError::Port.field(), "dataplane.port");
    assert_eq!(ConfigError::PeerPort.field(), "dataplane.peers");
}

/// A hugepage directory is judged at load by its form alone. The fixture's absolute UTF-8 directory passes the checks and the environment's initialization over its scripted steps. A directory whose bytes are no UTF-8, or that holds a NUL byte, is refused by the initialization ahead of its first step and at load by its field, through the one function both call. A relative directory is refused at load, and the same directory named from the root passes. Whether a directory exists and is a hugepage mount is the initialization's to find and no part of this case.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_hugepage_directory_s_form_is_refused_at_load_and_its_encoding_by_the_initialization_too() {
    let loaded = |dir: &Path| {
        let mut config = config();
        config.dataplane.hugepage_dir = dir.to_owned();
        config.validate().map(drop)
    };
    let fixture = config().dataplane.hugepage_dir;
    assert!(fixture.is_absolute() && fixture.to_str().is_some());
    assert_eq!(loaded(&fixture), Ok(()));
    let (started, steps) = scripted(Path::new(POOL));
    assert_eq!(started, Ok(()));
    assert!(steps > 0, "the initialization ran its steps");
    for dir in [not_utf8(), PathBuf::from(NUL_INSIDE)] {
        assert!(dir.is_absolute(), "the encoding alone is refused: {dir:?}");
        assert_eq!(scripted(&dir), (Err(EnvError::Config), 0), "{dir:?}");
        let refused = loaded(&dir).expect_err("the encoding is refused at load");
        assert_eq!(refused, ConfigError::HugepageDir, "{dir:?}");
        assert_eq!(refused.field(), "dataplane.hugepage_dir");
    }
    let relative = Path::new(RELATIVE);
    assert_eq!(loaded(relative), Err(ConfigError::HugepageDir));
    assert_eq!(
        loaded(&Path::new("/").join(relative)),
        Ok(()),
        "the same directory from the root passes"
    );
}

/// The dataplane's batch is refused at load only where the burst cannot form its retained state, by the burst's own charge over the count of read-response buffers its payload descriptors reference, the peers and the batch. The largest batch that charge sizes passes the batch's own check and the next is refused naming `dataplane.batch`. That largest batch is refused behind it for the budget alone: its retained state takes the sum of the start's parts past the largest count, so the refusal names `dataplane.engine_bytes` and the burst, and never the batch. No width is judged: a batch of zero and batches at and above the port's call width pass the load, and stay the burst's and the native validator's to refuse.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_batch_is_refused_at_load_only_where_the_burst_cannot_size_its_retained_state() {
    let fixture = config().dataplane;
    let sources = |pool: &&PoolSpec| pool.kind == PoolKind::ReadResponse;
    let pool = fixture.pools.iter().find(sources);
    let translations = pool.expect("a read-response pool").count as usize;
    assert_ne!(
        translations, fixture.descriptors as usize,
        "premise: the limit tells the pool's count from the descriptors'"
    );
    let peers = fixture.peers.len();
    let sized = |batch| Burst::<EnaPort<'_>>::charge(translations, peers, batch).is_some();
    // The state grows with the batch, so a bisection finds the largest batch the burst sizes.
    let (mut largest, mut past) = (0, usize::MAX);
    assert!(sized(largest) && !sized(past));
    while past - largest > 1 {
        let middle = largest + (past - largest) / 2;
        if sized(middle) {
            largest = middle;
        } else {
            past = middle;
        }
    }
    let loaded = |batch: usize| {
        let mut config = config();
        config.dataplane.batch = batch;
        config.validate().map(drop)
    };
    let budget_s = loaded(largest).expect_err("the burst's bytes pass every budget");
    let named = matches!(budget_s, ConfigError::EngineBytes { part: "burst", .. });
    assert!(named, "the batch's own check passes: {budget_s:?}");
    assert_eq!(budget_s.field(), "dataplane.engine_bytes");
    let refused = loaded(past).expect_err("the first batch the burst cannot size");
    assert_eq!(refused, ConfigError::DataplaneBatch);
    assert_eq!(refused.field(), "dataplane.batch");
    for batch in [0, 65_535, 65_536] {
        assert_eq!(loaded(batch), Ok(()), "a batch of {batch}");
    }
}

/// The client's fetch boxes are refused at load below its fetch window as the fetch core clamps that window, naming `clients.fetch.boxes`. Each row is a fetch window, a count of boxes and the refusal the load gives them, or none, written here: a window of four passes with four boxes and is refused with three; a window of zero, which the core holds as one, is refused with no box and passes with one; a window one above the largest, which the core holds as the largest, passes with the largest count of boxes and is refused with one less. Each row's receive pool holds the row's boxes above the reserve, under a budget that holds its backing, so the boxes' other bound at load, the pool's count less the reserve, refuses none of them and the low end alone decides. Each refusal is held whole, with the boxes found and the window as clamped. The first failing check decides: resends under the ladder's low end beside too few boxes name the resends, and too few boxes beside too few bootstrap resends name the boxes.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn fetch_boxes_are_refused_at_load_below_the_clamped_fetch_window() {
    let loaded = |window: u32, boxes: u32| {
        let mut config = config();
        let fetch = &mut config.clients[0].fetch;
        (fetch.window, fetch.boxes) = (window, boxes);
        let held = boxes + config.dataplane.reserve;
        let receive = |pool: &&mut PoolSpec| pool.kind == PoolKind::PacketReceive;
        let pool = config.dataplane.pools.iter_mut().find(receive);
        let pool = pool.expect("a receive pool");
        pool.count = pool.count.max(held);
        // The largest such pool is 4,098 buffers, whose backing the fixture's budget does not hold.
        config.dataplane.engine_bytes = 1 << 30;
        config.validate().map(drop)
    };
    let short = |found: u32, window: u32| Some(FetchBoxesError { found, window });
    let rows: [(u32, u32, Option<FetchBoxesError>); 6] = [
        (4, 4, None),
        (4, 3, short(3, 4)),
        (0, 0, short(0, 1)),
        (0, 1, None),
        (4_097, 4_096, None),
        (4_097, 4_095, short(4_095, 4_096)),
    ];
    for (window, boxes, short) in rows {
        match loaded(window, boxes) {
            Ok(()) => assert!(
                short.is_none(),
                "a fetch window of {window} with {boxes} boxes passed the load"
            ),
            Err(refused) => {
                let Some(short) = short else {
                    panic!(
                        "a fetch window of {window} with {boxes} boxes was refused: {refused:?}"
                    );
                };
                assert_eq!(refused.field(), "clients.fetch.boxes", "{refused:?}");
                assert_eq!(
                    refused,
                    ConfigError::FetchBoxes(short),
                    "a fetch window of {window} with {boxes} boxes"
                );
            }
        }
    }
    // The first failing check decides: the ladder's check stands ahead of the boxes', and the boxes' ahead of the bootstrap resends'.
    let beside = |change: fn(&mut Config)| {
        let mut config = config();
        let fetch = &mut config.clients[0].fetch;
        fetch.boxes = fetch.window - 1;
        change(&mut config);
        let refused = config.validate().map(drop);
        refused.expect_err("two values short are refused at load")
    };
    let resends = beside(|config| config.clients[0].fetch.attempts = FetchConfig::MIN_ATTEMPTS - 1);
    assert_eq!(
        resends.field(),
        "clients.fetch.attempts",
        "resends and boxes both short: {resends:?}"
    );
    let boxes = beside(|config| config.clients[0].bootstrap_attempts = CONFIRM_REPEATS);
    assert_eq!(
        boxes.field(),
        "clients.fetch.boxes",
        "boxes and bootstrap resends both short: {boxes:?}"
    );
}

/// The clients' fetch boxes together are refused at load above the receive pool's count less the reserve, naming `clients.fetch.boxes`, by the request driver's own predicate asked with that difference. The fixture's receive pool holds 34 buffers of which the reserve keeps 2, so 32 serve data: 32 boxes pass the load, and 33 and 34 are refused, by a line that names the pool and the reserve. The refusal is no client's own, so it stands under no client's index: over the 38 buffers of a slot of two, 36 for data, the owner's 4 boxes beside a standby's 32 pass and beside a standby's 33 are refused, each client's boxes within the 36. The first failing check decides: a client's own check stands ahead of the boxes together, so the standby's too few bootstrap resends name those resends under its index, where the two clients' boxes together pass the 36 data buffers and where the owner's 37 boxes alone pass them, and a silence floor under the retry interval names the floor; the boxes together stand ahead of the `ReadResponse` pool, so too many boxes beside no buffer a put can send from name the boxes. The case rejects a load that holds the boxes to the pool's count with no reserve taken off, which passes 33 boxes over 34 buffers; a load that holds each client's boxes alone, which passes 4 and 33 over 36; a load that sums the boxes client by client inside its clients' checks and returns at the first sum above the bound, which refuses the owner's 37 boxes as `Boxes` ahead of the standby's own refusal; and a load that reads no boxes against the pool, which leaves both to the start's driver stage. The public sizing call, `Config::engine_bytes_needed`, runs the same checks: it answers a sum for 32 boxes and `Boxes` for 33, and the case rejects a sizing call that skips the bound and answers a size for a value no start takes.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_clients_fetch_boxes_together_are_refused_at_load_above_the_receive_pool_s_count_less_the_reserve()
 {
    let received = |config: &Config| {
        let receive = |pool: &&PoolSpec| pool.kind == PoolKind::PacketReceive;
        let pool = config.dataplane.pools.iter().find(receive);
        (
            pool.expect("a receive pool").count,
            config.dataplane.reserve,
        )
    };
    assert_eq!(received(&config()), (34, 2), "premise: the fixture");
    let loaded = |boxes: u32, change: fn(&mut Config)| {
        let mut config = config();
        config.clients[0].fetch.boxes = boxes;
        change(&mut config);
        config.validate().map(drop)
    };
    let line = "clients.fetch.boxes: the clients' fetch boxes together pass the data capacity of the receive pool, the count of the `PacketReceive` pool of `dataplane.pools` less `dataplane.reserve`";
    assert_eq!(loaded(32, |_| {}), Ok(()), "32 boxes over 32 data buffers");
    for boxes in [33, 34] {
        let refused = loaded(boxes, |_| {}).expect_err("boxes above the 32 data buffers");
        assert_eq!(refused, ConfigError::Boxes, "{boxes} boxes");
        assert_eq!(refused.field(), "clients.fetch.boxes", "{boxes} boxes");
        assert_eq!(refused.to_string(), line, "{boxes} boxes");
    }
    // The public sizing call runs the load's checks: it answers a sum at the edge and the boxes' refusal one above it.
    let sized = |boxes: u32| {
        let mut config = config();
        config.clients[0].fetch.boxes = boxes;
        config.engine_bytes_needed()
    };
    assert_eq!(sized(32).err(), None, "32 boxes are sized");
    assert_eq!(sized(33), Err(ConfigError::Boxes), "33 boxes are sized");
    let pair = |standby: u32, change: fn(&mut Config)| {
        let mut config = config();
        paired(&mut config);
        assert_eq!(received(&config), (38, 2), "premise: the slot of two");
        config.clients[1].fetch.boxes = standby;
        change(&mut config);
        config.validate().map(drop)
    };
    assert_eq!(pair(32, |_| {}), Ok(()), "36 boxes over 36 data buffers");
    let together = pair(33, |_| {});
    assert_eq!(together, Err(ConfigError::Boxes), "no client's index");
    // The first failing check decides: each client's checks from its principal through the session policy's two values stand ahead of the boxes together, and the boxes ahead of the entries against each client's request slots and of the `ReadResponse` pool.
    let resends = pair(33, |config| {
        config.clients[1].bootstrap_attempts = CONFIRM_REPEATS;
    });
    let standby = ConfigError::Client {
        index: 1,
        refusal: Box::new(ConfigError::BootstrapAttempts),
    };
    assert_eq!(
        resends,
        Err(standby),
        "the standby's own check stands ahead"
    );
    // Each client's checks from its principal through the session policy's two values stand ahead of the sum, also where an earlier client's boxes alone pass the bound: the owner's 37 boxes are above the pair's 36 data buffers, and the standby's too few bootstrap resends are the refusal all the same. The entries against each client's request slots stand behind the sum.
    let alone = pair(4, |config| {
        config.clients[0].fetch.boxes = 37;
        config.clients[1].bootstrap_attempts = CONFIRM_REPEATS;
    });
    let standby = ConfigError::Client {
        index: 1,
        refusal: Box::new(ConfigError::BootstrapAttempts),
    };
    assert_eq!(
        alone,
        Err(standby),
        "the standby's own check stands ahead of the owner's boxes"
    );
    let floor = loaded(33, |config| config.silence_floor_us -= 1);
    assert_eq!(floor, Err(ConfigError::SilenceFloor));
    let sources = loaded(33, |config| {
        (config.dataplane.pools).retain(|pool| pool.kind != PoolKind::ReadResponse);
    });
    assert_eq!(sources, Err(ConfigError::Boxes), "ahead of the sources");
}

/// The clients' fetch boxes together are refused at load ahead of the entries against each client's request slots, in one configuration that holds both faults. Over the 38 receive buffers of a slot of two, of which the reserve keeps 2 and 36 serve data, the standby takes three request slots over two entries, one short of them, beside the owner's two: under the pair's 36 boxes that is the standby's refusal for the entries, under its index, and under its 37 boxes the refusal is the boxes', under no client's index. The same with one entry under the owner's two request slots: under 36 boxes the entries' refusal stands under no index, and under 37 the refusal is the boxes', so the two answers are told apart by their kind.
///
/// The check of the entries against a client's request slots is a client's own, so these rows show the load's order where it differs from the clause of the obligation record `b-configuration-refuses-invalid-sizes` that puts the boxes together behind each client's own checks. That is why no record's `tests` list this case: the intake row `escape-the-fetch-boxes-together-are-judged-ahead-of-the-entries-against-a-client-s-request-slots` names it.
///
/// The case rejects a load that judges the entries against a client's request slots ahead of the boxes together, which answers `Entries` for both pairs of 37 boxes.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_clients_fetch_boxes_together_are_refused_ahead_of_the_entries_against_a_client_s_request_slots()
 {
    let received = |config: &Config| {
        let receive = |pool: &&PoolSpec| pool.kind == PoolKind::PacketReceive;
        let pool = config.dataplane.pools.iter().find(receive);
        (
            pool.expect("a receive pool").count,
            config.dataplane.reserve,
        )
    };
    let pair = |standby: u32, change: fn(&mut Config)| {
        let mut config = config();
        paired(&mut config);
        assert_eq!(received(&config), (38, 2), "premise: the slot of two");
        config.clients[1].fetch.boxes = standby;
        change(&mut config);
        config.validate().map(drop)
    };
    assert_eq!(pair(32, |_| {}), Ok(()), "36 boxes over 36 data buffers");
    let short_of_the_standby = |config: &mut Config| {
        (config.clients[1].caps.slots, config.entries) = (3, 2);
    };
    let entries = ConfigError::Client {
        index: 1,
        refusal: Box::new(ConfigError::Entries),
    };
    assert_eq!(
        pair(32, short_of_the_standby),
        Err(entries),
        "premise: the entries are one short of the standby's request slots"
    );
    assert_eq!(
        pair(33, short_of_the_standby),
        Err(ConfigError::Boxes),
        "the boxes together stand ahead of the entries against the standby's slots"
    );
    let short_of_the_owner = |config: &mut Config| config.entries = 1;
    assert_eq!(
        pair(32, short_of_the_owner),
        Err(ConfigError::Entries),
        "premise: the entries are one short of the owner's request slots"
    );
    assert_eq!(
        pair(33, short_of_the_owner),
        Err(ConfigError::Boxes),
        "the boxes together stand ahead of the entries against the owner's slots"
    );
}

/// The closed set's one member names the request driver's key number. Under a count of one slot every first byte goes to slot 0, where this runtime's one slot stands, so the member places each key where a runtime of one slot places it. Under a count of three the first bytes 99, 100 and 104 go to slots 0, 0 and 1: their key numbers, the byte less 100 wrapping within a byte, are 255, 0 and 4, and the slots are those numbers modulo three, worked by hand.
///
/// The case rejects a member mapped to a function that reads no key, which gives slot 0 for the first byte 104; to the first byte with no base, which gives slot 1 for 100; and to the key's last byte, which holds the first byte and one more and gives slot 1 for 100.
#[test]
fn the_closed_set_s_one_member_places_a_key_by_its_number_modulo_the_slot_count() {
    let place = KeyFunction::KeyNumber.function();
    let key = |first: u8| {
        let mut key = [0x55; 32];
        (key[0], key[31]) = (first, first.wrapping_add(1));
        key
    };
    for first in 0..=u8::MAX {
        assert_eq!(place(&key(first), 1), 0, "a first byte of {first}");
    }
    let slots = [99, 100, 104].map(|first| place(&key(first), 3));
    assert_eq!(slots, [0, 0, 1]);
}
