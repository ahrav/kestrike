//! The configuration's checks: a value the scripted stages start from passes them, each bound is refused by its field's name ahead of any other step, and a refused row that is let through reaches the engine's own refusal.

use std::path::PathBuf;

use super::super::bringup_tests;
use super::config::{Config, ConfigError, Dataplane, RESERVE_UNJUDGED, Valid};
use crate::net::driver::INVALIDATED_INBOX;
use crate::net::{
    CONFIRM_REPEATS, Caps, ClientConfig, EndpointConfigError, FRAGMENT_LEN, FetchConfig,
    PacketPool, PacketPoolError, UploadConfig,
};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{
    BufferArena, BufferConfigError, EngineBudget, EngineBudgetExceeded, NodeMask, PoolKind,
    PoolSpec,
};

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

/// A valid configuration over the dataplane value the bring-up's scripted stages start from.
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
        key: [0x5A; 32],
        key_epoch: 1,
        clients: vec![client()],
        entries: 4,
        metadata_cap: 64,
        body_cap: 16_384,
        idle_sleep_us: 5_000,
    }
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
        bound: "a path that names no mappings file",
        field: "mappings",
        change: |config| config.mappings = PathBuf::from("/var/lib/kestrike/bind/"),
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
        field: "clients",
        change: |config| config.dataplane.peers.clear(),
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
        change: |config| {
            let batch = INVALIDATED_INBOX + 1;
            let receive = |pool: &&mut PoolSpec| pool.kind == PoolKind::PacketReceive;
            let pool = config.dataplane.pools.iter_mut().find(receive);
            pool.expect("a receive pool").count = batch + 31;
            (config.dataplane.reserve, config.clients[0].batch) = (batch, batch);
        },
    },
    RESERVE,
    Row {
        bound: "bootstrap resends at the engine's CONFIRM repeats",
        field: "clients.bootstrap_attempts",
        change: |config| config.clients[0].bootstrap_attempts = CONFIRM_REPEATS,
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
        bound: "entry buffers one byte past the budget",
        field: "dataplane.engine_bytes",
        change: |config| config.dataplane.engine_bytes = entry_bytes(config) - 1,
    },
];

/// The bytes of the completion table's buffers under `config`, by the case's own arithmetic.
fn entry_bytes(config: &Config) -> usize {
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
    let dataplane = valid.config.dataplane.config();
    let pools = dataplane.arena.validate().expect("a valid arena");
    let mut budget = EngineBudget::new(usize::MAX);
    let arena = BufferArena::initialize(&pools, TestPlatform::heap(4096), &mut budget)
        .unwrap_or_else(|failure| panic!("the heap arena maps: {:?}", failure.error));
    PacketPool::new(&arena, PoolKind::PacketReceive, dataplane.reserve).err()
}

/// `row`'s change to a valid configuration is refused with the row's field. A row that passes is followed to the engine, whose own refusal of it is the failure's text.
fn refused(row: &Row) {
    let mut config = config();
    (row.change)(&mut config);
    match config.validate() {
        Err(error) => assert_eq!(error.field(), row.field, "{}: {error:?}", row.bound),
        Ok(valid) => panic!(
            "{}: a refused row reached the engine's own refusal: {:?}",
            row.bound,
            engine_s_refusal(&valid)
        ),
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_scripted_stages_configuration_passes_and_lends_the_bring_up_its_own_form() {
    let valid = config().validate().expect("the configuration is valid");
    assert_eq!(valid.config.dataplane.config(), bringup_tests::config());
    assert_eq!(engine_s_refusal(&valid), None);
    assert!(
        valid.endpoint.charge() > 0,
        "the validated shape prices its request table"
    );
    let limits = valid.limits();
    assert_eq!((limits.metadata_cap, limits.body_cap), (64, 16_384));
}

/// The start's first charge is the bytes of the buffers the table allocates from the same values: with every entry lent, the lent buffers' lengths sum to the budget's use.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_bytes_charged_are_the_bytes_of_the_buffers_the_table_allocates() {
    let valid = config().validate().expect("the configuration is valid");
    let mut table = valid.table();
    let mut loans = Vec::new();
    for _ in 0..valid.config.entries {
        loans.push(table.lend(0).expect("every entry is free"));
    }
    assert!(table.lend(0).is_err(), "every entry's buffer is out");
    let allocated: usize = loans.iter_mut().map(|lent| lent.buffer().len()).sum();
    assert_eq!(valid.budget.used(), allocated);
    assert_eq!(allocated, entry_bytes(&valid.config));
    assert_eq!(valid.budget.limit(), valid.config.dataplane.engine_bytes);
}

/// At the bound: a product equal to what the budget has left passes, and a budget one byte short refuses the configuration by `dataplane.engine_bytes`, with the bytes needed, the limit and `entries` as the part past it, its use unchanged and no buffer allocated.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_entries_buffers_pass_at_the_budget_and_are_refused_one_byte_short_with_nothing_changed() {
    let bytes = entry_bytes(&config());
    let mut exact = config();
    exact.dataplane.engine_bytes = bytes;
    let valid = exact
        .validate()
        .expect("a product equal to the budget passes");
    assert_eq!((valid.budget.used(), valid.budget.limit()), (bytes, bytes));
    let mut short = config();
    short.dataplane.engine_bytes = bytes - 1;
    let before = crate::instrument::allocated_bytes();
    let refused = short.clone().validate();
    let heap = crate::instrument::allocated_bytes() - before;
    let refused = refused.expect_err("one byte short is refused");
    assert!(
        heap < bytes,
        "the refused configuration allocated {heap} bytes, less than the buffers' {bytes}"
    );
    let exceeded = EngineBudgetExceeded {
        limit: bytes - 1,
        used: 0,
        requested: bytes,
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
        refusal(RESERVE.change),
        ConfigError::Endpoint(EndpointConfigError::Receive(PacketPoolError::Reserve))
    );
    assert_eq!(refusal(|config| config.entries = 1), ConfigError::Entries);
    assert_eq!(
        refusal(|config| {
            (config.dataplane.pools).retain(|pool| pool.kind != PoolKind::ReadResponse);
        }),
        ConfigError::Sources
    );
}

#[test]
fn a_configuration_s_printed_form_holds_no_key() {
    let printed = format!("{:?}", config());
    assert!(
        printed.contains("principal") && !printed.contains("key:"),
        "{printed}"
    );
    assert!(!printed.contains("90, 90"), "{printed}");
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

/// A product that overflows still names `entries`, under the largest limit a budget can state: no limit holds a count of bytes that cannot be formed, so the refusal is the product's and not the budget's.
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
}
