//! Holds the volume geometry and payload distribution fixed across the four comparisons.

use kestrike::failover::records::{Layout, MAX_ROOT_UNIT, MIN_SLOTS, prefix_floor, slot_units};
use kestrike::index::{IndexConfig, Ratio, ShardLimits};
use kestrike::storage::*;

pub(crate) const KEYS: usize = 256;
pub(crate) const WARM: u64 = 50;
pub(crate) const BUFFER: u32 = 16_384;
pub(crate) const TABLE_DEPTH: u16 = 8;
pub(crate) const QUEUE_DEPTH: u32 = 10;
pub(crate) const CONCURRENCY: usize = 2;
pub(crate) const CLASSES: [(usize, usize); 2] = [(64, 4096), (256, 200_000)];
pub(crate) const TICK: TickConfig = TickConfig {
    submit_burst: 8,
    terminal_burst: 8,
    validate_bytes: 1 << 20,
};
pub(crate) const CLOCK: ClockContract = ClockContract {
    scale: ClockScale::UtcSmeared,
    max_uncertainty_ns: 10_000_000,
    rate_error_ppb: 200_000,
    provenance: 1,
};
const FEED: FeedContract = FeedContract {
    authority: *b"direct1763-v0001",
    contract: 1,
};
const SLOTS: usize = 512;
const ENTRIES: u64 = SLOTS as u64 * 2;
const RAW_BYTES: usize = 4 << 30;
const DELTA_UNITS: u64 = 786_432;

pub(crate) fn layout() -> Layout {
    let floor = prefix_floor(MIN_SLOTS, ENTRIES).unwrap();
    Layout {
        units: (floor + DELTA_UNITS).next_multiple_of(MAX_ROOT_UNIT / IO_UNIT as u64),
        slots: MIN_SLOTS as u32,
        slot_units: slot_units(ENTRIES) as u32,
        entries: ENTRIES as u32,
    }
}

pub(crate) fn arena(limits: ReservationLimits) -> Result<BufferArena<LinuxPlatform>, String> {
    let pool = |kind, count, buffer_len| PoolSpec {
        kind,
        count,
        buffer_len,
    };
    let pools = [
        pool(PoolKind::ReadResponse, 8, BUFFER),
        pool(PoolKind::ReceiveWrite, 16, BUFFER),
        pool(PoolKind::Maintenance, 1, BUFFER),
        pool(
            PoolKind::Reservation,
            limits.commands(),
            limits.report_bytes().max(4096).next_power_of_two(),
        ),
    ];
    let config = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &pools,
    }
    .validate()
    .map_err(super::debug)?;
    BufferArena::initialize(&config, LinuxPlatform, &mut EngineBudget::new(usize::MAX))
        .map_err(|failure| format!("arena: {:?}", failure.error))
}

pub(crate) fn storage(layout: Layout) -> Result<Storage<LinuxPlatform>, String> {
    let volume = VolumeConfig {
        raw_bytes: RAW_BYTES,
        metadata_units: layout.units,
        slot_count: SLOTS,
        alloc_search_words: 16_384,
        read_ops: CONCURRENCY as u32,
        read_commands: 4,
        read_ahead: 0,
        metadata_commands: 1,
        metadata_retries: 2,
        clock: CLOCK,
        feed: FEED,
        block_roots: 0,
        reserve_units: 1,
        record: RecordConfig { chunk_len: 8192 },
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        maintenance: None,
        recovery: RecoveryLimits {
            cpus: CpuSet::current().map_err(super::debug)?,
            helpers: 2,
            jobs: 8,
            input_bytes: 8 * 4096,
            output_bytes: 8 * 4096 * 24,
            adopt: 8,
            io: HostShare {
                bytes: 1 << 40,
                interval: 1,
                owners: 1,
            },
        },
    };
    let validated = StorageConfig {
        page_size: 4096,
        engine_budget: 1 << 28,
        body_cap: CLASSES[1].1,
        metadata_cap: Some(CLASSES[1].0),
        lease_limit: 2 * CONCURRENCY + 16,
        object_rights: 8,
        reader_limit: 2,
        volume,
    }
    .validate()
    .map_err(super::debug)?;
    let index = IndexConfig {
        shards: ShardLimits::Explicit(&[SLOTS]),
        load: Ratio {
            numerator: 1,
            denominator: 2,
        },
        overflow: Ratio {
            numerator: 1,
            denominator: 1,
        },
        depth: 1,
        batch_max: 4,
        fills: &[CONCURRENCY],
    }
    .validate(&validated)
    .map_err(super::debug)?;
    Storage::initialize_indexed(
        &validated,
        index,
        &PlacementConfig { control_home: 0 },
        LinuxPlatform,
    )
    .map_err(|failure| format!("storage: {:?}", failure.error))
}

struct SplitMix64(u64);
impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

pub(crate) fn key(key: usize) -> [u8; 32] {
    let mut bytes = [0; 32];
    bytes[..8].copy_from_slice(b"cell-key");
    bytes[24..].copy_from_slice(&(key as u64).to_be_bytes());
    bytes
}

pub(crate) fn payload(seed: u64, key: usize) -> (usize, Vec<u8>) {
    let key = key as u64;
    let draw = SplitMix64(seed ^ key.wrapping_mul(0xA24B_AED4_963E_E407)).next();
    let class = usize::from(!draw.is_multiple_of(4));
    let (metadata, body) = CLASSES[class];
    let mut stream = SplitMix64(seed ^ key.rotate_left(17) ^ 0x5EED);
    let mut bytes: Vec<_> = (0..(metadata + body).div_ceil(8))
        .flat_map(|_| stream.next().to_le_bytes())
        .collect();
    bytes.truncate(metadata + body);
    (metadata, bytes)
}
