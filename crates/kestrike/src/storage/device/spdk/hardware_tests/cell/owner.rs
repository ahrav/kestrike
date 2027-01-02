//! The owner's open, clean stop and zeroing as functions over a rig, with the open record and the owner file.

use std::cell::OnceCell;
use std::collections::VecDeque;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::binding::{DeviceDir, Journal};
use super::journal::Stored;
use super::ops::{Class, SHARDS};
use super::shape::{Dry, Planner, Record, Values, planned};
use super::state;
use super::tools::sha256_of;
use crate::failover::records::{
    Ancestry, Layout, MAX_ROOT_UNIT, MIN_SLOTS, ShardRecord, prefix_floor, slot_units,
};
use crate::index::{IndexConfig, Ratio, ShardLimits, ValidatedIndex};
use crate::storage::block_order::{ROOT_BYTES, block_bytes, block_order};
use crate::storage::checkpoint::{
    Cut as CutCopy, PossiblyNamed, StageRefusal, StagedCheckpoint, Units,
};
use crate::storage::recovery::Session;
use crate::storage::recovery::checkpoint::Checkpoint;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::fenced;
use crate::storage::warm_cycle::{Captured, Rig, RigVolume, warmed};
use crate::storage::{
    BufferArena, CpuSet, EXTENT_PAYLOAD, EngineBudget, IO_UNIT, MetadataOutcome, PlacementConfig,
    QuiesceProgress, ReadEvent, Readiness, ServingAuthority, Storage, StorageConfig,
    ValidatedBufferConfig, WarmSource,
};

pub(crate) const FORM: u64 = 1;
pub(crate) const SCOPE_FORM: u64 = 1;
pub(crate) const AUTHORIZATION_FORM: u64 = 1;
const DELTA_UNITS: u64 = 32;
/// A cold open reads the delta region twice, one command at a time, ahead of its RESET. An `st1` volume answers those reads at 21 MB/s, so 65,539 blocks take 26 s.
const SURVEY_WAIT: Duration = Duration::from_secs(60);
pub(crate) const EVENTS: usize = 16;
const GUARD_LIMIT: usize = 1 << 26;
pub(crate) const ENGINE_BUDGET: usize = 1 << 28;

pub(crate) fn lease_limit(held: usize) -> usize {
    2 * held + 16
}
pub(crate) const BUFFER_BYTES: u32 = 16_384;
/// The record chunk length of the rig's volume. The attach admits a shape whose buffer length is a multiple of it.
pub(crate) const CHUNK_LEN: u32 = 8192;

/// `code` identifies the open or attach refusal; `stop` names the teardown step that failed while handling it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refused {
    pub(crate) code: String,
    pub(crate) reason: Option<String>,
    pub(crate) stop: Option<String>,
    pub(crate) unproven: bool,
}

impl Refused {
    pub(crate) fn new(code: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            reason: None,
            stop: None,
            unproven: false,
        }
    }

    /// `reason` holds the text of the cause behind `code`.
    pub(crate) fn because(code: &str, reason: impl Into<String>) -> Self {
        Self {
            reason: Some(reason.into()),
            ..Self::new(code)
        }
    }

    fn shape(reason: impl Into<String>) -> Self {
        Self::because("shape", reason)
    }

    pub(crate) fn store(reason: &str) -> Self {
        Self::because("store", reason)
    }

    pub(crate) fn behind(self, stop: Result<(), Cut>) -> Self {
        match stop {
            Ok(()) => self,
            Err(cut) => Self {
                stop: Some(cut.what),
                unproven: self.unproven || cut.unproven,
                ..self
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cut {
    pub(crate) what: String,
    pub(crate) unproven: bool,
}

impl From<Refused> for Cut {
    fn from(refused: Refused) -> Self {
        let cut = Self {
            what: match refused.reason {
                Some(reason) => format!("{} {reason}", refused.code),
                None => refused.code,
            },
            unproven: refused.unproven,
        };
        cut.behind(refused.stop.map_or(Ok(()), |stop| Err(Self::new(stop))))
    }
}

impl Cut {
    pub(crate) fn new(what: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            unproven: false,
        }
    }

    pub(crate) fn unproven(what: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            unproven: true,
        }
    }

    pub(crate) fn behind(self, stop: Result<(), Cut>) -> Self {
        match stop {
            Ok(()) => self,
            Err(stop) => Self {
                what: format!("{}; stop {}", self.what, stop.what),
                unproven: self.unproven || stop.unproven,
            },
        }
    }
}

/// The owner's byte and key limits, the size classes and the operations in flight size the tenure's storage and arena. The CPU pair places the environment's start on its owner CPU and the recovery on its recovery set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shape {
    pub(crate) bytes: u64,
    pub(crate) keys: u64,
    pub(crate) classes: Vec<Class>,
    pub(crate) concurrency: u32,
    pub(crate) record: Option<Record>,
    /// `Some(pair)` sets every plan's recovery CPUs to `pair.recovery()`; `None` keeps the fixture's set. The closure that `started` returns initializes the environment on `pair.owner()` for `Some(pair)` and returns `recovery-cpus` for `None`.
    pub(crate) cpus: Option<Cpus>,
}

/// `cpus_of` builds the pair: `owner` is the reading thread's CPU, and `recovery` holds its other permitted CPUs, at least one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cpus {
    owner: u32,
    recovery: CpuSet,
    /// The memory node the host states for `owner`; `None` where it states none.
    node: Option<u32>,
}

impl Cpus {
    pub(crate) fn owner(&self) -> u32 {
        self.owner
    }

    pub(crate) fn recovery(&self) -> CpuSet {
        self.recovery
    }

    pub(crate) fn node(&self) -> Option<u32> {
        self.node
    }

    /// The node of the arena and of the storage: `owner`'s, and 0 where the host states none.
    pub(crate) fn memory_node(&self) -> u32 {
        self.node.unwrap_or(0)
    }

    pub(crate) fn on(self, node: Option<u32>) -> Self {
        Self { node, ..self }
    }
}

/// The thread that runs the owner's loop calls `cpus` before the environment's start pins it to `owner`. `cpus` samples the thread's permitted set and then its current CPU, once each. An affinity change between the two samples can place the CPU outside the set.
pub(crate) fn cpus() -> Result<Cpus, String> {
    let set = CpuSet::current();
    let policy = set.as_ref().map(CpuSet::seat_current);
    if let Ok(Err(error)) = policy {
        let kind = error.kind();
        return Err(format!("recovery-cpus: the thread's seat: {kind:?}"));
    }
    // SAFETY: Any thread may call `sched_getcpu` to query its current CPU.
    let cpu = unsafe { libc::sched_getcpu() };
    let cpu = u32::try_from(cpu).map_err(|_| std::io::Error::last_os_error());
    let pair = cpus_of(set, cpu)?;
    Ok(pair.on(super::binding::node_of(pair.owner)))
}

/// When `cpu` falls outside a nonempty `set`, the recovery uses the entire set. Errors start with `recovery-cpus:` and identify the failed read or, when the recovery set is empty, the owner's CPU.
pub(crate) fn cpus_of(
    set: std::io::Result<CpuSet>,
    cpu: std::io::Result<u32>,
) -> Result<Cpus, String> {
    let read = |what: &str, error: std::io::Error| {
        format!(
            "recovery-cpus: the read of the thread's {what}: {:?}",
            error.kind()
        )
    };
    let mut recovery = set.map_err(|error| read("permitted CPUs", error))?;
    let owner = cpu.map_err(|error| read("CPU", error))?;
    recovery.remove(usize::try_from(owner).unwrap_or(usize::MAX));
    if recovery.is_empty() {
        return Err(format!(
            "recovery-cpus: the thread may use the owner's CPU {owner} alone"
        ));
    }
    let node = None;
    Ok(Cpus {
        owner,
        recovery,
        node,
    })
}

/// Driver environment startup requires `cpus.owner` to be below `spdk_sys::RTE_MAX_LCORE`.
pub(crate) fn startable(cpus: &Cpus) -> Result<(), String> {
    let (owner, bound) = (cpus.owner, spdk_sys::RTE_MAX_LCORE);
    if owner >= bound {
        return Err(format!(
            "recovery-cpus: the thread runs on CPU {owner}, at or past the driver's lcore bound {bound}"
        ));
    }
    Ok(())
}

impl Shape {
    pub(crate) fn values(&self) -> Values {
        (self.record.as_ref()).map_or_else(|| Values::absent(self.concurrency), Record::values)
    }

    pub(crate) fn node(&self) -> u32 {
        self.cpus.map_or(0, |cpus| cpus.memory_node())
    }

    pub(crate) fn placement(&self) -> PlacementConfig {
        let control_home = self.node() as usize;
        PlacementConfig { control_home }
    }

    /// The platform of the storage: where the host states the node of the owner's processor, the storage lies on it.
    pub(crate) fn platform(&self) -> TestPlatform {
        super::binding::platform_on(self.cpus.and_then(|cpus| cpus.node()))
    }

    pub(crate) fn largest(&self) -> Result<usize, String> {
        let sizes = (self.classes.iter()).map(|class| class.metadata.checked_add(class.body));
        let largest = sizes.collect::<Option<Vec<_>>>().ok_or("classes: a size")?;
        Ok(largest.into_iter().max().ok_or("classes: none")?)
    }

    fn paced(&self) -> Option<u64> {
        self.record.as_ref().and_then(Record::journal)
    }

    pub(crate) fn journaled(&self) -> bool {
        self.paced().is_some()
    }

    pub(crate) fn layout(&self) -> Result<Layout, String> {
        let extents = (self.largest()? as u64).div_ceil(EXTENT_PAYLOAD) + 1;
        let cap = (self.keys.checked_mul(extents)).ok_or("keys: the entry cap")?;
        let entries = u32::try_from(cap).map_err(|_| "keys: the entry cap")?;
        let most = self.record.as_ref().and_then(Record::region);
        let planned = most.and_then(|most| Journal::laid(self.keys, most));
        let (slots, delta) = planned.unwrap_or((MIN_SLOTS, DELTA_UNITS));
        let floor = prefix_floor(slots, cap).ok_or("keys: the prefix floor")?;
        let slot = u32::try_from(slot_units(cap)).map_err(|_| "keys: slot units")?;
        let units = (floor.checked_add(delta))
            .and_then(|units| units.checked_next_multiple_of(MAX_ROOT_UNIT / IO_UNIT as u64));
        Ok(Layout {
            units: units.ok_or("keys: the prefix")?,
            slots: slots as u32,
            slot_units: slot,
            entries,
        })
    }

    pub(crate) fn filling(&self) -> u32 {
        self.values().fills.unwrap_or(self.concurrency)
    }

    /// `admitted` returns the cold plan's layout. A shape with a warm guard must also pass the warm plan's checks.
    pub(crate) fn admitted(&self) -> Result<Layout, String> {
        let (layout, ..) = self.plan(false)?;
        if self.guard()?.is_some() {
            self.plan(true)?;
        }
        Ok(layout)
    }

    /// `prefix` returns the metadata prefix length in bytes. It propagates errors from `admitted` and returns `"bytes: the metadata prefix"` if the byte length exceeds `u64::MAX`.
    pub(crate) fn prefix(&self) -> Result<u64, String> {
        let prefix = self.admitted()?.units.checked_mul(IO_UNIT as u64);
        prefix.ok_or_else(|| "bytes: the metadata prefix".to_owned())
    }

    pub(crate) fn payload(&self, layout: &Layout) -> Result<usize, String> {
        if !self.bytes.is_multiple_of(IO_UNIT as u64) {
            return Err("bytes: off the unit".to_owned());
        }
        let bytes = usize::try_from(self.bytes).map_err(|_| "bytes: past usize")?;
        let prefix = usize::try_from(layout.units)
            .ok()
            .and_then(|units| units.checked_mul(IO_UNIT));
        let payload = prefix
            .and_then(|prefix| bytes.checked_sub(prefix))
            .filter(|&payload| payload > 0)
            .ok_or("bytes: the metadata prefix fills the volume")?;
        Ok(payload)
    }

    /// Each multi-extent object uses one slot and more than `EXTENT_PAYLOAD` bytes, so both the slot count and `payload / EXTENT_PAYLOAD` bound how many a tenure can hold at once.
    pub(crate) fn large_objects(&self) -> Result<u64, String> {
        if self.largest()? as u64 <= EXTENT_PAYLOAD {
            return Ok(0);
        }
        let payload = self.payload(&self.layout()?)? as u64;
        let slots = self.keys.checked_add(1).ok_or("keys: past u64")?;
        Ok(slots.min(payload / EXTENT_PAYLOAD))
    }

    pub(crate) fn roots(&self) -> Result<usize, String> {
        let extents = (self.largest()? as u64).div_ceil(EXTENT_PAYLOAD).max(2);
        let block = block_bytes(block_order(extents));
        let roots = (self.large_objects()?.checked_mul(block))
            .map(|bytes| bytes.div_ceil(ROOT_BYTES))
            .and_then(|roots| usize::try_from(roots).ok())
            .filter(|&roots| roots <= crate::storage::blocks::ROOT_LIMIT);
        roots.ok_or_else(|| "classes: the sequence arena".to_owned())
    }

    #[cfg(test)]
    pub(crate) fn pools(&self) -> Result<ValidatedBufferConfig, String> {
        self.pooled(self.values().pools(self.node()))
    }

    pub(crate) fn cell_pools(&self) -> Result<ValidatedBufferConfig, String> {
        self.pooled(self.values().cell_pools(self.node()))
    }

    fn pooled(
        &self,
        pools: Option<Result<ValidatedBufferConfig, String>>,
    ) -> Result<ValidatedBufferConfig, String> {
        pools.unwrap_or_else(|| {
            let source = match self.record {
                Some(_) => "read_ops, read_ahead",
                None => "concurrency",
            };
            Err(format!("{source}: the buffer pools"))
        })
    }

    #[cfg(test)]
    pub(crate) fn try_arena(
        &self,
        platform: TestPlatform,
    ) -> Result<BufferArena<TestPlatform>, String> {
        super::shape::unbudgeted_arena(&self.pools()?, platform)
    }

    pub(crate) fn try_cell_arena(
        &self,
        platform: TestPlatform,
    ) -> Result<BufferArena<TestPlatform>, String> {
        super::shape::unbudgeted_arena(&self.cell_pools()?, platform)
    }

    #[cfg(test)]
    pub(crate) fn arena(&self, platform: TestPlatform) -> BufferArena<TestPlatform> {
        self.try_arena(platform)
            .unwrap_or_else(|error| panic!("{error}"))
    }

    #[cfg(test)]
    pub(crate) fn cell_arena(&self, platform: TestPlatform) -> BufferArena<TestPlatform> {
        self.try_cell_arena(platform)
            .unwrap_or_else(|error| panic!("{error}"))
    }

    pub(crate) fn guard(&self) -> Result<Option<usize>, String> {
        let payload = self.payload(&self.layout()?)?;
        let slots = self.keys.checked_add(1).ok_or("keys: past u64")?;
        let words = slots.div_ceil(64) + (payload / IO_UNIT).div_ceil(64) as u64;
        let guard = usize::try_from(words)
            .ok()
            .and_then(|words| words.checked_mul(8));
        Ok(guard.filter(|&guard| guard <= GUARD_LIMIT))
    }

    pub(crate) fn fixture(
        &self,
        payload: usize,
        units: u64,
        slots: usize,
    ) -> Result<crate::storage::VolumeConfig, String> {
        let mut volume = match self.cpus {
            Some(cpus) => super::binding::volume_on(cpus.recovery(), payload, units, slots),
            None => crate::storage::test_volume_with(payload, units, slots),
        };
        volume.nodes = super::shape::mask_of(self.node())?;
        if let Some(share) = self.record.as_ref().and_then(Record::share) {
            volume.recovery.io = share;
        }
        Ok(volume)
    }

    pub(crate) fn recovery_share(&self) -> Result<crate::storage::HostShare, String> {
        let (_, config, _) = self.plan(false)?;
        Ok(config.volume().recovery.io)
    }

    pub(super) fn plan(
        &self,
        warm: bool,
    ) -> Result<(Layout, crate::storage::ValidatedConfig, ValidatedIndex), String> {
        let bare = || self.plan_sharing(warm, false);
        match self.values().shared_tails {
            true => self.plan_sharing(warm, true).or_else(|_| bare()),
            false => bare(),
        }
    }

    fn plan_sharing(
        &self,
        warm: bool,
        shared_tails: bool,
    ) -> Result<(Layout, crate::storage::ValidatedConfig, ValidatedIndex), String> {
        let layout = self.layout()?;
        let payload = self.payload(&layout)?;
        let largest = self.largest()?;
        let slots = usize::try_from(self.keys).map_err(|_| "keys: past usize")? + 1;
        let mut volume = self.fixture(payload, layout.units, slots)?;
        volume.record.chunk_len = CHUNK_LEN;
        let record_units = (largest / IO_UNIT) as u64 + 2;
        volume.alloc_search_words =
            crate::storage::work_bound((payload / IO_UNIT) as u64, slots, record_units.min(64));
        let values = self.values();
        volume.read_ops = values.read_ops;
        volume.read_commands = values.read_commands;
        volume.read_ahead = values.read_ahead;
        volume.metadata_commands = values.metadata_commands;
        super::binding::joined(&mut volume, values.write_join)?;
        if let Some(parts) = self.record.as_ref().and_then(Record::parts) {
            super::binding::parted(&mut volume, parts);
        }
        super::binding::fitted(&mut volume, values.best_fit, values.hold_full);
        if values.kept_tails {
            volume.kept_bytes = values.kept_bytes;
        }
        volume.shared_tails = shared_tails;
        super::binding::head_form! {
            volume.short_removals = values.short_removals;
        }
        volume.block_roots = self.roots()?;
        const GUARDED: usize = 2;
        let jobs = (crate::storage::checkpoint::WINDOWS + GUARDED) as u32;
        (volume.recovery.jobs, volume.recovery.adopt) = (jobs, jobs);
        // A warm load reads windows bounded by both the maintenance buffer size and `checkpoint::READ_LEN`. Attach
        // requires the recovery limits to hold one window's input and output.
        let recovery = &mut volume.recovery;
        let window =
            (values.buffer_bytes as usize).min(crate::storage::checkpoint::READ_LEN as usize);
        let output = window.saturating_mul(recovery.output_bytes / recovery.input_bytes);
        recovery.input_bytes = recovery.input_bytes.max(window);
        recovery.output_bytes = recovery.output_bytes.max(output);
        if let Some(paced) = self.paced() {
            if largest as u64 > EXTENT_PAYLOAD {
                return Err(format!(
                    "classes: a record of {largest} bytes: under an open journal a record holds at most {EXTENT_PAYLOAD} bytes, one extent, since a warm load installs no object of more"
                ));
            }
            let sized = (slots, payload / IO_UNIT);
            let paced = (values.buffer_bytes, paced);
            if let Some(io) = Journal::share(recovery, sized, paced)? {
                recovery.io = io;
            }
        }
        if warm {
            // The plan budgets for `warm_reads` concurrent checkpoint windows and one guard per job above `WINDOWS`.
            let guard = self.guard()?.ok_or("bytes: the warm load's guard")?;
            let reads = values.warm_reads() as usize;
            let guards = GUARDED.saturating_mul(guard);
            let input = window.saturating_mul(reads).saturating_add(guards);
            recovery.input_bytes = recovery.input_bytes.max(input);
            recovery.output_bytes = recovery.output_bytes.max(output.saturating_mul(reads));
        }
        let filling = self.filling();
        let held = values.gets.unwrap_or(self.concurrency).max(filling) as usize;
        let config = StorageConfig {
            page_size: 4096,
            engine_budget: (self.record.as_ref())
                .and_then(Record::budget)
                .unwrap_or(ENGINE_BUDGET),
            body_cap: (self.classes.iter())
                .map(|class| class.body)
                .max()
                .unwrap_or(0),
            metadata_cap: Some(
                (self.classes.iter())
                    .map(|class| class.metadata)
                    .max()
                    .unwrap_or(0),
            ),
            lease_limit: lease_limit(held),
            object_rights: (held + 1 + usize::from(shared_tails)).max(8),
            reader_limit: 2,
            volume,
        };
        let validated = config
            .validate()
            .map_err(|error| format!("storage config: {error:?}"))?;
        let limits = [slots; SHARDS];
        let fills = [filling.max(1) as usize; SHARDS];
        let index = IndexConfig {
            shards: ShardLimits::Explicit(&limits),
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
            fills: &fills,
        }
        .validate(&validated)
        .map_err(|error| format!("index config: {error:?}"))?;
        let charges = crate::storage::StorageCharges::of(&validated, Some(&index))
            .map_err(|error| format!("storage: {error:?}"))?;
        let total = charges.total().ok_or("storage: the engine charge")?;
        (validated.engine_budget().charge(total)).map_err(|error| {
            format!("storage: {:?}", crate::storage::InitError::Envelope(error))
        })?;
        let validated = match values.kept_tails {
            true => super::binding::kept(config, validated, &index, total),
            false => validated,
        };
        Ok((layout, validated, index))
    }

    pub(crate) fn storage(&self, warm: bool) -> Result<Storage<TestPlatform>, String> {
        let (_, validated, index) = self.plan(warm)?;
        let placement = self.placement();
        let storage = Storage::initialize_indexed(&validated, index, &placement, self.platform())
            .map_err(|failure| format!("storage: {:?}", failure.error))?;
        storage.platform.ticks(&[Some(1)]);
        Ok(storage)
    }
}

/// `admit` can refuse an attach with a `Cut`. `observe` runs immediately before the driver's attach. A closure supplies only the `admit` hook.
pub(crate) trait Attach {
    fn admit(&mut self) -> Result<(), Cut>;

    fn observe(&mut self) {}

    /// A warm load's wait calls `turn` before each attempt. The default answer leaves the wait to the rig's patience.
    fn turn(&mut self) -> Turn {
        Turn::Patience
    }

    /// `open` asks `unstated` whether it may load an owner line that states no format ID. Under the default answer such a line opens cold as `Unauthorized`.
    fn unstated(&self) -> bool {
        false
    }
}

/// `Turn` determines whether a warm wait makes its next attempt. `Over` ends the wait as a spent patience does, and `Cut` ends it and refuses the open with the cut.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    /// `R::PATIENCE` bounds the wait.
    Patience,
    /// The caller that answers `Taken` bounds the wait.
    Taken,
    Over,
    Cut(Cut),
}

impl Turn {
    /// The wait polls only when the caller's clock reading at the start of the turn precedes the exclusive `until_us` deadline.
    pub(crate) fn within(reading: Option<u64>, until_us: u64) -> Self {
        match reading {
            None => Self::Cut(Cut::new("clock")),
            Some(at) if at < until_us => Self::Taken,
            Some(_) => Self::Over,
        }
    }
}

impl<F: FnMut() -> Result<(), Cut>> Attach for F {
    fn admit(&mut self) -> Result<(), Cut> {
        self()
    }
}

/// `cut` holds the cut that refused the open.
struct Hooks<'h> {
    attach: &'h mut dyn Attach,
    cut: Option<Cut>,
}

impl Hooks<'_> {
    fn admit(&mut self) -> Result<(), Refused> {
        let admitted = self.attach.admit();
        admitted.map_err(|cut| self.refused("attach", cut))
    }

    fn refused(&mut self, code: &str, cut: Cut) -> Refused {
        self.cut = Some(cut);
        Refused::new(code)
    }
}

/// A [`Rig`] whose attach and driver stop return their refusal as a value, with the device's serial and the session source. `authority` gives a fixture authority under the store's next session, or `Refused` with the code `store`.
pub(crate) trait CellRig<'a>: Rig<'a> {
    /// The rig's drivers draw their buffers from this arena.
    fn arena(&self) -> &'a BufferArena<TestPlatform>;

    fn serial(&self) -> &str;

    fn cap(&self) -> u64;

    /// `scope` returns the rig's `(run, cycle)` pair.
    fn scope(&self) -> (&str, u64);

    fn planner(&self) -> Planner;

    fn authority(&mut self) -> Result<ServingAuthority, Refused>;

    fn records(&mut self) -> Option<&mut super::binding::Records>;

    /// Attaches `storage`'s volume over a fresh driver under `authority`. A refused attach stops that driver before it returns.
    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused>;

    /// A fresh driver whose reported capacity is the byte count the owner may write.
    fn driver(&mut self) -> Result<Self::Disk, Refused>;

    /// `device_dir` returns the path of the device's private cell directory and a handle when the directory exists. The handle keeps access to the warm open's authorization at `entry(serial)` bound to the admitted directory even if the path later resolves elsewhere.
    fn device_dir(&self) -> Result<AdmittedDevice<'_>, Refused>;

    /// Advances the device of a driver that a command table holds.
    fn service(&mut self);

    /// If stopping `disk` fails, `Cut::what` identifies the failed step.
    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), Cut>;

    /// When shutdown is uncertain, `contain` retains `held` for the process lifetime.
    fn contain<T>(&mut self, held: T) {
        std::mem::forget(held);
    }

    fn contracted(&self, storage: Storage<TestPlatform>) -> Storage<TestPlatform> {
        storage
    }

    /// The default returns `Refused` with code `clock-provider` and reason [`NO_PROVIDER`].
    fn try_attach_under<'s>(
        &mut self,
        _storage: &'s Storage<TestPlatform>,
        _authority: ServingAuthority,
        _clock: Box<dyn crate::storage::PhysicalClock>,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        Err(Refused {
            reason: Some(NO_PROVIDER.to_owned()),
            ..Refused::new("clock-provider")
        })
    }

    fn refusing(&mut self, _volume: &RigVolume<'_, 'a, Self::Disk>) {}

    /// The default delegates to [`Rig::step`] for every `_now_us` value.
    fn step_at(
        &mut self,
        volume: &mut RigVolume<'_, 'a, Self::Disk>,
        out: &mut Vec<ReadEvent<'a>>,
        _now_us: u64,
    ) {
        self.step(volume, out);
    }
}

pub(crate) const NO_PROVIDER: &str = "this rig attaches its own clock and takes no provider";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Opened {
    Cold,
    Warm,
    Refused,
}

impl Opened {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Cold => "cold",
            Self::Warm => "warm",
            Self::Refused => "refused",
        }
    }
}

/// The open record: `open` is `cold`, `warm` or `refused`, and `reason_code` is the deciding outcome's label, the refusing error's variant name or a fixed word. `fallback` marks a cold open the harness made behind an owner file it did not load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenRecord {
    pub(crate) open: Opened,
    pub(crate) reason_code: String,
    pub(crate) reason: Option<String>,
    pub(crate) stop: Option<String>,
    pub(crate) generation: Option<u64>,
    pub(crate) session: Option<u64>,
    pub(crate) owner_file: bool,
    pub(crate) fallback: bool,
    pub(crate) unproven: bool,
    pub(crate) cut: Option<Cut>,
}

impl OpenRecord {
    pub(crate) fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "open": self.open.word(),
            "reason_code": self.reason_code,
            "format_version": crate::storage::recovery::BLOCK_VERSION,
            "generation": self.generation,
            "session": self.session,
            "owner_file": self.owner_file,
            "fallback": if self.fallback { Some("harness") } else { None },
            "authority": "fixture",
            "coverage": "harness",
        })
    }

    pub(crate) fn row(&self, peak: Option<u32>) -> serde_json::Value {
        let mut row = self.json();
        match (self.open, peak) {
            (Opened::Warm, None) => {}
            (Opened::Warm, Some(peak)) => row["warm_reads_peak"] = peak.into(),
            (Opened::Cold | Opened::Refused, _) => row["warm_reads_peak"] = serde_json::Value::Null,
        }
        row
    }
}

pub(crate) fn warm_reads_peak<D: crate::storage::Disk>(
    record: &OpenRecord,
    tenure: Option<&Tenure<'_, '_, D>>,
) -> Option<u32> {
    let warm = tenure.filter(|_| record.open == Opened::Warm)?;
    super::binding::warm_reads_peak(warm.volume())
}

/// `unstated` is the open record's member `format_id` for a warm open that took an owner line without an ID: `owner_line` holds `stated none`, and `volume` holds `read`, the ID in the volume's root blocks, in 32 lowercase hexadecimal digits.
pub(crate) fn unstated(read: u128) -> serde_json::Value {
    serde_json::json!({"owner_line": "stated none", "volume": format!("{read:032x}")})
}

/// `opened_row` is the row of `record` with the member [`unstated`] builds where `tenure` took an owner line without an ID.
pub(crate) fn opened_row<D: crate::storage::Disk>(
    record: &OpenRecord,
    tenure: Option<&Tenure<'_, '_, D>>,
) -> serde_json::Value {
    let mut row = record.row(warm_reads_peak(record, tenure));
    if let Some(read) = tenure.and_then(|tenure| tenure.unstated) {
        row["format_id"] = unstated(read);
    }
    row
}

/// Each `open` takes fresh `Storages` for its tenure to borrow. It uses `first` for the initial attach and `fallback` so a cold attach after a refused warm load starts with an empty index.
#[derive(Default)]
pub(crate) struct Storages {
    first: OnceCell<Storage<TestPlatform>>,
    fallback: OnceCell<Storage<TestPlatform>>,
    pub(crate) journal: Option<Stored>,
}

impl Storages {
    pub(crate) fn behind(stored: Option<Stored>) -> Self {
        Self {
            journal: stored,
            ..Self::default()
        }
    }

    fn slot<'s, 'a, R: CellRig<'a>>(
        &'s self,
        cell: &'s OnceCell<Storage<TestPlatform>>,
        (shape, warm): (&Shape, bool),
        rig: &R,
    ) -> Result<&'s Storage<TestPlatform>, Refused> {
        let storage = rig.contracted(shape.storage(warm).map_err(Refused::shape)?);
        let taken = || Refused::shape("storages: the cell holds a storage");
        cell.set(storage).map_err(|_| taken())?;
        cell.get().ok_or_else(taken)
    }
}

/// `Marks` carries the retirement status of the device's authorization and the owner file, plus the invalidation feed's position, across a tenure's `Local`s.
#[derive(Debug)]
pub(crate) struct Marks {
    dir: PathBuf,
    /// The device directory the tenure's open held. The retirement acts through it.
    device: Option<DeviceDir>,
    serial: String,
    retired: bool,
    foreign: bool,
    pub(crate) feed: u64,
}

impl Marks {
    pub(super) fn new(dir: &Path, (device, serial): (Option<DeviceDir>, &str)) -> Self {
        Self {
            dir: dir.to_owned(),
            device,
            serial: serial.to_owned(),
            retired: false,
            foreign: false,
            feed: 0,
        }
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    pub(crate) fn retired(&self) -> bool {
        self.retired
    }

    pub(super) fn retire(&mut self) -> Result<(), std::io::ErrorKind> {
        if !self.retired {
            if self.foreign && state::staged(&self.dir, state::OWNER) {
                return Err(std::io::ErrorKind::AlreadyExists);
            }
            let retired = retire_owner((self.device.as_ref(), &self.serial), &self.dir);
            self.foreign = retired.as_ref().is_err_and(state::foreign_staging);
            retired.map_err(|error| error.kind())?;
            self.retired = true;
        }
        Ok(())
    }
}

/// `entry` names `serial`'s authorization in a device directory by the hex SHA-256 of the serial.
pub(crate) fn entry(serial: &str) -> String {
    sha256_of(serial.as_bytes())
}

/// The device directory's path beside the directory held at that path, `None` while the path is absent.
pub(crate) type AdmittedDevice<'d> = (&'d Path, Option<DeviceDir>);

/// `held_device` opens the device directory at `dir` once and reads the opened directory's owner and mode through that descriptor. It returns `None` while `dir` is absent. An open or metadata error refuses with `device-directory` and `view <kind>`. A directory that the process's user does not own, or whose mode differs from 0700, refuses with `device-directory` and `owner <uid> mode <mode>`.
pub(crate) fn held_device(dir: &Path) -> Result<Option<DeviceDir>, Refused> {
    use std::os::unix::fs::MetadataExt;
    let refused = |reason: String| Refused {
        reason: Some(reason),
        ..Refused::new("device-directory")
    };
    let view = |error: std::io::Error| refused(format!("view {:?}", error.kind()));
    let Some(held) = DeviceDir::open(dir).map_err(view)? else {
        return Ok(None);
    };
    let meta = held.metadata().map_err(view)?;
    let user = std::fs::metadata("/proc/self").map_err(view)?.uid();
    if !state::private(&meta, user) {
        let mode = meta.mode() & 0o7777;
        return Err(refused(format!("owner {} mode {mode:o}", meta.uid())));
    }
    Ok(Some(held))
}

fn private_hold(device: &DeviceDir) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let user = std::fs::metadata("/proc/self")?.uid();
    match state::private(&device.metadata()?, user) {
        true => Ok(()),
        false => Err(std::io::ErrorKind::InvalidData.into()),
    }
}

/// `revoke` retires `serial`'s authorization at `entry(serial)` of the held device directory through [`state::retire`]. It treats `None` for `device` and `NotFound` from the entry's metadata lookup as successful revocation.
pub(crate) fn revoke(device: Option<&DeviceDir>, serial: &str) -> std::io::Result<()> {
    let Some(device) = device else {
        return Ok(());
    };
    private_hold(device)?;
    let device = device.path();
    let entry = entry(serial);
    match std::fs::symlink_metadata(device.join(&entry)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(_) => state::retire(&device, &entry),
    }
}

/// `retire_owner` revokes `serial`'s authorization in `device`, then retires the owner file of `dir`. A failed revocation returns its error with the owner file as it stood.
fn retire_owner((device, serial): (Option<&DeviceDir>, &str), dir: &Path) -> std::io::Result<()> {
    revoke(device, serial)?;
    state::retire(dir, state::OWNER)
}

/// A clean stop uses its own admitted directory. If the tenure's open held a directory, the stop requires a match by device and inode. A missing or different directory yields `device-directory moved`; an identity read error also cuts the stop.
fn unmoved(
    opened: Option<&DeviceDir>,
    admitted: Option<DeviceDir>,
) -> Result<Option<DeviceDir>, Cut> {
    use std::os::unix::fs::MetadataExt;
    let Some(opened) = opened else {
        return Ok(admitted);
    };
    let identity = |held: &DeviceDir| held.metadata().map(|meta| (meta.dev(), meta.ino()));
    let same = match &admitted {
        Some(admitted) => identity(opened).and_then(|open| Ok(open == identity(admitted)?)),
        None => Ok(false),
    };
    match same {
        Ok(true) => Ok(admitted),
        Ok(false) => Err(Cut::new("device-directory moved")),
        Err(error) => Err(Cut::new(format!(
            "device-directory view {:?}",
            error.kind()
        ))),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Overlap {
    Apart,
    Overlapping,
    StateUnread(std::io::ErrorKind),
    DeviceUnread(std::io::ErrorKind),
}

pub(crate) fn overlap(dir: &Path, device: &Path) -> Overlap {
    overlap_by(dir, device, &dir_identity)
}

/// `Identity` reads the device number and the inode number of the entry a path names.
pub(crate) type Identity<'i> = &'i dyn Fn(&Path) -> std::io::Result<(u64, u64)>;

pub(super) fn dir_identity(path: &Path) -> std::io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).map(|meta| (meta.dev(), meta.ino()))
}

/// `overlap_by` returns `Overlapping` for equal or nested spelled paths before validating `device`. Otherwise, a missing device parent or file name yields `DeviceUnread(InvalidInput)`. A `state::staging_prefix` error yields `DeviceUnread` with its error kind. A spelled `dir` at or below a staging-prefix sibling of `device` overlaps before resolution or identity lookup. The resolved checks apply the same nesting and staging rules to resolved `dir` and the resolved device parent joined to the original name. Identity checks on spelled and resolved paths detect aliases of either directory along the other's path. If a level of `dir` shares the identity of the device path's deepest standing ancestor, `dir` overlaps when its remaining components start with the device suffix below that ancestor, either exactly or with a staging-prefix entry replacing the device name. `NotFound` leaves an identity unknown. For any other identity error at the spelled or resolved device leaf, `overlap_by` treats the leaf identity as unknown and saves the first such error kind. A subsequent read error on a state level or device ancestor takes precedence, as does an overlap. Otherwise, the saved kind yields `DeviceUnread`. Path-resolution and non-deferred read errors retain their kind in the corresponding unread variant.
pub(crate) fn overlap_by(dir: &Path, device: &Path, identity: Identity<'_>) -> Overlap {
    use std::io::ErrorKind;
    let nested = |dir: &Path, device: &Path| dir.starts_with(device) || device.starts_with(dir);
    if nested(dir, device) {
        return Overlap::Overlapping;
    }
    let Some((parent, name)) = device.parent().zip(device.file_name()) else {
        return Overlap::DeviceUnread(ErrorKind::InvalidInput);
    };
    let prefix = match state::staging_prefix(device) {
        Ok(prefix) => prefix,
        Err(error) => return Overlap::DeviceUnread(error.kind()),
    };
    let staged = |next: &std::ffi::OsStr| next.as_bytes().starts_with(prefix.as_bytes());
    let staging = |level: &Path, beside: Option<&Path>| {
        level.parent() == beside && level.file_name().is_some_and(staged)
    };
    if dir.ancestors().any(|level| staging(level, Some(parent))) {
        return Overlap::Overlapping;
    }
    let device_resolved = match resolved(parent) {
        Ok(parent) => parent.join(name),
        Err(error) => return Overlap::DeviceUnread(error.kind()),
    };
    let dir_resolved = match resolved(dir) {
        Ok(dir) => dir,
        Err(error) => return Overlap::StateUnread(error.kind()),
    };
    if nested(&dir_resolved, &device_resolved) {
        return Overlap::Overlapping;
    }
    let beside = device_resolved.parent();
    if dir_resolved.ancestors().any(|level| staging(level, beside)) {
        return Overlap::Overlapping;
    }
    type Read = Option<(u64, u64)>;
    struct Walks {
        spelled: Vec<Read>,
        resolved: Vec<Read>,
    }
    let read = |level: &Path| match identity(level) {
        Ok(read) => Ok(Some(read)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.kind()),
    };
    let walked =
        |path: &Path| -> Result<Vec<Read>, ErrorKind> { path.ancestors().map(read).collect() };
    let unread = std::cell::Cell::new(None);
    let leafless = |path: &Path| -> Result<Vec<Read>, ErrorKind> {
        let own = read(path).unwrap_or_else(|kind| {
            unread.set(unread.get().or(Some(kind)));
            None
        });
        let above = path.ancestors().skip(1).map(read);
        std::iter::once(Ok(own)).chain(above).collect()
    };
    let walks = |spelled: Result<Vec<Read>, ErrorKind>, resolved: &dyn Fn() -> _| {
        Ok::<_, ErrorKind>(Walks {
            spelled: spelled?,
            resolved: resolved()?,
        })
    };
    let devices = match walks(leafless(device), &|| leafless(&device_resolved)) {
        Ok(devices) => devices,
        Err(kind) => return Overlap::DeviceUnread(kind),
    };
    let dirs = match walks(walked(dir), &|| walked(&dir_resolved)) {
        Ok(dirs) => dirs,
        Err(kind) => return Overlap::StateUnread(kind),
    };
    fn hung<'p>(path: &'p Path, levels: &[Read]) -> Option<(Read, Vec<&'p std::ffi::OsStr>)> {
        let depth = 1 + levels[1..].iter().position(Option::is_some)?;
        let below = path.ancestors().take(depth).map(Path::file_name);
        let mut missing = below.collect::<Option<Vec<_>>>()?;
        missing.reverse();
        Some((levels[depth], missing))
    }
    let anchors = [
        hung(device, &devices.spelled),
        hung(&device_resolved, &devices.resolved),
    ];
    let aliased = |path: &Path, levels: &[Read]| {
        let under = |depth: usize, at: usize| {
            let level = path.ancestors().nth(depth - 1 - at);
            level.and_then(Path::file_name)
        };
        anchors.iter().flatten().any(|(held, missing)| {
            (1..levels.len()).any(|depth| {
                let along =
                    |count: usize| (0..count).all(|at| under(depth, at) == Some(missing[at]));
                let last = missing.len() - 1;
                levels[depth] == *held
                    && (along(depth.min(missing.len()))
                        || (depth > last && along(last) && under(depth, last).is_some_and(staged)))
            })
        })
    };
    if aliased(dir, &dirs.spelled) || aliased(&dir_resolved, &dirs.resolved) {
        return Overlap::Overlapping;
    }
    let own = |walks: &Walks| walks.spelled[0].or(walks.resolved[0]);
    let above = |walks: &Walks| -> Vec<(u64, u64)> {
        let levels = walks.spelled[1..].iter().chain(&walks.resolved[1..]);
        levels.flatten().copied().collect()
    };
    let within = |own: Read, other: Read, above: &[(u64, u64)]| {
        own.is_some_and(|own| other == Some(own) || above.contains(&own))
    };
    let (dir_own, device_own) = (own(&dirs), own(&devices));
    let overlapping =
        within(device_own, dir_own, &above(&dirs)) || within(dir_own, device_own, &above(&devices));
    match (overlapping, unread.get()) {
        (true, _) => Overlap::Overlapping,
        (false, Some(kind)) => Overlap::DeviceUnread(kind),
        (false, None) => Overlap::Apart,
    }
}

/// `resolved` canonicalizes the longest existing prefix of `path` and appends the missing suffix. Each suffix component must be `Component::Normal`; `resolved` returns `InvalidInput` on violation. Only `NotFound` triggers a parent lookup; `resolved` propagates other lookup errors.
fn resolved(path: &Path) -> std::io::Result<PathBuf> {
    let mut standing = path;
    loop {
        match std::fs::symlink_metadata(standing) {
            Ok(_) => break,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                standing = standing.parent().ok_or(error)?;
            }
            Err(error) => return Err(error),
        }
    }
    let below = path.strip_prefix(standing).unwrap_or(path);
    let plain = |part| matches!(part, std::path::Component::Normal(_));
    if !below.components().all(plain) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    Ok(std::fs::canonicalize(standing)?.join(below))
}

pub(crate) struct Tenure<'s, 'a, D: crate::storage::Disk> {
    volume: RigVolume<'s, 'a, D>,
    marks: Marks,
    layout: Layout,
    shape: Shape,
    /// The format ID that the volume read, where the open took an owner line that states none.
    unstated: Option<u128>,
}

/// The owner file a clean stop writes behind its checkpoint units: the device's serial, the tenure's session and the checkpoint, in one line that parses only if writing it again gives the same bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnerFile {
    pub(crate) serial: String,
    pub(crate) session: u64,
    pub(crate) captured: Captured,
    /// `checkpoint` draws a nonce for each clean stop. When serial, session and checkpoint counters match, distinct nonces bind each line's authorization to its stop's owner file.
    pub(crate) nonce: u128,
    /// The owner-file line records the volume's format ID at the clean stop when `format_id` is present.
    pub(crate) format: Option<u128>,
}

/// `OwnerScope::parse` accepts a scope line only when `OwnerScope::line` reproduces its bytes exactly, including the trailing newline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnerScope {
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) bytes: u64,
    pub(crate) owner_sha256: String,
}

impl OwnerScope {
    pub(crate) fn line(&self) -> String {
        let value = serde_json::json!({
            "form": SCOPE_FORM,
            "run": self.run,
            "cycle": self.cycle,
            "bytes": self.bytes,
            "owner_sha256": self.owner_sha256,
        });
        format!("{value}\n")
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(text.strip_suffix('\n')?).ok()?;
        let object = value.as_object()?;
        let scope = Self {
            run: object.get("run")?.as_str()?.to_owned(),
            cycle: object.get("cycle")?.as_u64()?,
            bytes: object.get("bytes")?.as_u64()?,
            owner_sha256: object.get("owner_sha256")?.as_str()?.to_owned(),
        };
        (scope.line() == text).then_some(scope)
    }
}

/// `Authorization` binds the device serial to the SHA-256 digest of the owner line a clean stop published.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Authorization {
    pub(crate) serial: String,
    pub(crate) owner_sha256: String,
}

impl Authorization {
    pub(crate) fn line(&self) -> String {
        let value = serde_json::json!({
            "form": AUTHORIZATION_FORM,
            "serial": self.serial,
            "owner_sha256": self.owner_sha256,
        });
        format!("{value}\n")
    }
}

impl<'s, 'a, D: crate::storage::Disk> Tenure<'s, 'a, D> {
    pub(crate) fn volume(&self) -> &RigVolume<'s, 'a, D> {
        &self.volume
    }

    pub(crate) fn marks(&self) -> &Marks {
        &self.marks
    }

    pub(super) fn parts(&mut self) -> (&mut RigVolume<'s, 'a, D>, &mut Marks) {
        (&mut self.volume, &mut self.marks)
    }
}

impl OwnerFile {
    pub(crate) fn line(&self) -> String {
        let mut value = serde_json::json!({
            "form": FORM,
            "serial": self.serial,
            "session": self.session,
            "checkpoint": self.captured.line(),
            "nonce": format!("{:032x}", self.nonce),
        });
        if let Some(format) = self.format {
            value["format_id"] = format!("{format:032x}").into();
        }
        format!("{value}\n")
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(text.strip_suffix('\n')?).ok()?;
        let object = value.as_object()?;
        let file = Self {
            serial: object.get("serial")?.as_str()?.to_owned(),
            session: object.get("session")?.as_u64()?,
            captured: Captured::parse(object.get("checkpoint")?.as_str()?)?,
            nonce: u128::from_str_radix(object.get("nonce")?.as_str()?, 16).ok()?,
            format: match object.get("format_id") {
                Some(format) => Some(u128::from_str_radix(format.as_str()?, 16).ok()?),
                None => None,
            },
        };
        let activated = crate::storage::recovery::Session::is_activated(file.session);
        let agreed = file.session == file.captured.named.session;
        let drawn = file.nonce != 0 && file.format != Some(0);
        (activated && agreed && drawn && file.line() == text).then_some(file)
    }
}

fn waited<'a, R: Rig<'a>, T>(attempt: impl FnMut() -> Option<T>) -> Option<T> {
    waited_behind::<R, T>(Duration::ZERO, attempt)
}

fn waited_behind<'a, R: Rig<'a>, T>(
    wait: Duration,
    attempt: impl FnMut() -> Option<T>,
) -> Option<T> {
    turned_behind::<R, T>(wait, || Turn::Patience, attempt).unwrap_or(None)
}

/// `turned` calls `turn` before every attempt, including the first. `Turn::Patience` checks `R::PATIENCE` against elapsed time since entry and all prior attempts, including those authorized by `Turn::Taken`.
fn turned<'a, R: Rig<'a>, T>(
    turn: impl FnMut() -> Turn,
    attempt: impl FnMut() -> Option<T>,
) -> Result<Option<T>, Cut> {
    turned_behind::<R, T>(Duration::ZERO, turn, attempt)
}

fn turned_behind<'a, R: Rig<'a>, T>(
    wait: Duration,
    mut turn: impl FnMut() -> Turn,
    mut attempt: impl FnMut() -> Option<T>,
) -> Result<Option<T>, Cut> {
    let (started, mut polls) = (Instant::now(), 0);
    loop {
        match turn() {
            Turn::Taken => {}
            Turn::Patience if R::PATIENCE.allows(polls, started.elapsed().saturating_sub(wait)) => {
            }
            Turn::Patience | Turn::Over => return Ok(None),
            Turn::Cut(cut) => return Err(cut),
        }
        if let Some(done) = attempt() {
            return Ok(Some(done));
        }
        polls += 1;
    }
}

pub(crate) fn label(outcome: &MetadataOutcome) -> String {
    format!("{:?}", crate::failover::report::Metadata::from(outcome))
}

pub(crate) fn variant(error: &impl std::fmt::Debug) -> String {
    let text = format!("{error:?}");
    let end = text
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(text.len());
    text[..end].to_owned()
}

pub(crate) fn idle<'a, R: CellRig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'_, 'a, R::Disk>,
    out: &mut Vec<ReadEvent<'a>>,
) {
    rig.step(volume, out);
    out.clear();
}

pub(super) fn shut<'a, R: CellRig<'a>>(
    rig: &mut R,
    mut volume: RigVolume<'_, 'a, R::Disk>,
) -> Result<(), Cut> {
    let mut out = Vec::with_capacity(EVENTS);
    let quiesced = waited::<R, _>(|| match volume.close() {
        QuiesceProgress::Quiesced(_) => Some(()),
        _ => {
            idle(rig, &mut volume, &mut out);
            None
        }
    });
    if quiesced.is_none() {
        let progress = volume.close();
        if !matches!(progress, QuiesceProgress::Quiesced(_)) {
            rig.contain(volume);
            return Err(Cut::unproven(format!("close {progress:?}")));
        }
    }
    match volume.release_driver() {
        Ok((_, disk)) => rig.stop_driver(disk),
        Err(held) => {
            let what = format!("release-driver {:?}", held.1);
            rig.contain(held);
            Err(Cut::unproven(what))
        }
    }
}

enum Replayed {
    Live,
    Refused(String),
    Terminal(String),
}

/// `stepped` advances replay within the current sample. `None` tells the caller that replay needs another sample.
fn stepped<'a, R: CellRig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'_, 'a, R::Disk>,
) -> Option<Replayed> {
    if let Some(failure) = rig.read_failure() {
        return Some(Replayed::Terminal(failure));
    }
    let refused = || Some(Replayed::Refused("Replay".to_owned()));
    match volume.readiness() {
        Readiness::Live => Some(Replayed::Live),
        Readiness::Loaded => match super::binding::begin_replay(volume, rig.records()) {
            Err(failure) => Some(Replayed::Terminal(format!("{failure:?}"))),
            Ok(Some(true)) => stepped(rig, volume),
            Ok(Some(false)) => refused(),
            Ok(None) => None,
        },
        Readiness::Replaying if super::binding::window_open(volume) => {
            match volume.complete_replay() {
                Ok(Readiness::Live) => Some(Replayed::Live),
                _ => refused(),
            }
        }
        Readiness::Replaying => None,
        _ => refused(),
    }
}

/// Each turn of an open's wait allows at most one poll, including a caller's poll indicated by `polled`. `replayed` checks the replay after the poll so the final allowed poll can decide the open.
fn replayed<'a, R: CellRig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'_, 'a, R::Disk>,
    out: &mut Vec<ReadEvent<'a>>,
    polled: bool,
) -> Option<Replayed> {
    let ahead = stepped(rig, volume);
    if ahead.is_some() || polled {
        return ahead;
    }
    idle(rig, volume, out);
    stepped(rig, volume)
}

/// On a bootstrap refusal, `code` identifies the refusal. If `shut` returns `Err(cut)`, `stop` names the failed teardown step and `unproven` equals `cut.unproven`.
fn cold<'s, 'a, R: CellRig<'a>>(
    rig: &mut R,
    storage: &'s Storage<TestPlatform>,
    authority: ServingAuthority,
) -> Result<RigVolume<'s, 'a, R::Disk>, Refused> {
    let wait = super::binding::generation_wait(&authority);
    let mut volume = rig.try_attach(storage, authority)?;
    let mut out = Vec::with_capacity(super::binding::events(&volume));
    let opened = waited_behind::<R, _>(wait + SURVEY_WAIT, || {
        if let Some(failure) = rig.read_failure() {
            return Some(Err(failure));
        }
        let unformatted = volume.metadata_outcome() == MetadataOutcome::Unformatted;
        if unformatted && !super::holds::formats() {
            return Some(Err(label(&MetadataOutcome::Unformatted)));
        }
        if unformatted && let Err(failure) = super::binding::format(&mut volume, rig.records()) {
            return Some(Err(match failure {
                crate::soak::SoakFailure::Metadata { outcome } => label(&outcome),
                failure => format!("{failure:?}"),
            }));
        }
        let polled = matches!(
            volume.metadata_outcome(),
            MetadataOutcome::Bootstrapping | MetadataOutcome::Unformatted
        );
        if polled {
            idle(rig, &mut volume, &mut out);
        }
        match volume.metadata_outcome() {
            MetadataOutcome::Open => {
                replayed(rig, &mut volume, &mut out, polled).map(|replayed| match replayed {
                    Replayed::Live => Ok(()),
                    Replayed::Refused(code) | Replayed::Terminal(code) => Err(code),
                })
            }
            MetadataOutcome::Bootstrapping | MetadataOutcome::Unformatted => None,
            outcome => Some(Err(label(&outcome))),
        }
    });
    if let Some(failure) = rig.read_failure() {
        return Err(Refused::new(failure).behind(shut(rig, volume)));
    }
    let refusal = match opened {
        Some(Ok(())) => return Ok(volume),
        Some(Err(code)) => code,
        None if volume.metadata_outcome() == MetadataOutcome::Open => "Replay".to_owned(),
        None => "Bootstrapping".to_owned(),
    };
    Err(Refused::new(refusal).behind(shut(rig, volume)))
}

/// On a refused load, `warm` returns the load's label in the inner `Err` once `shut` succeeds; a failed `shut` is the outer `Refused`.
/// The wait asks `hooks.attach.turn()` before each attempt. On `Turn::Cut`, `warm` records the cut in `hooks.cut`, calls `shut`, and returns the `warm-wait` refusal in the outer `Err`.
/// `entries` is the owner file's count of members at the stop. The load leaves out the entries that the coverage pages exclude, at most `excluded`; a member filled behind its removal is counted and left out, and an entry removed since the last pass is left out alone.
fn warm<'s, 'a, R: CellRig<'a>>(
    rig: &mut R,
    storage: &'s Storage<TestPlatform>,
    authority: ServingAuthority,
    (file, excluded): (&OwnerFile, u64),
    hooks: &mut Hooks<'_>,
) -> Result<Result<RigVolume<'s, 'a, R::Disk>, String>, Refused> {
    let mut volume = rig.try_attach(storage, authority)?;
    let mut out = Vec::with_capacity(super::binding::events(&volume));
    // A volume that read no ID is refused under every line, one without an ID included.
    let differs =
        |read: Option<u128>| read.is_none() || file.format.is_some_and(|id| read != Some(id));
    let refused = |volume: &RigVolume<'s, 'a, R::Disk>| {
        let outcome = volume.metadata_outcome();
        let warm = volume.recovery_report().warm;
        if outcome != MetadataOutcome::Open {
            Some(label(&outcome))
        } else if super::binding::FORMAT_IDS && differs(super::binding::format_id(volume)) {
            Some("OtherDevice".to_owned())
        } else if warm.first_damage.is_some() {
            Some("Damage".to_owned())
        } else if !(warm.installed..=warm.installed + warm.omitted.min(excluded))
            .contains(&(file.captured.entries as u64))
        {
            Some("Installed".to_owned())
        } else {
            None
        }
    };
    let turn = || hooks.attach.turn();
    let waited = turned::<R, _>(turn, || {
        if let Some(failure) = rig.read_failure() {
            return Some(Replayed::Terminal(failure));
        }
        let polled = volume.readiness().initializing();
        if polled {
            idle(rig, &mut volume, &mut out);
            if volume.readiness().initializing() {
                return None;
            }
        }
        match refused(&volume) {
            Some(code) => Some(Replayed::Refused(code)),
            None => replayed(rig, &mut volume, &mut out, polled),
        }
    });
    let opened = match waited {
        Ok(opened) => opened,
        Err(cut) => return Err(hooks.refused("warm-wait", cut).behind(shut(rig, volume))),
    };
    if let Some(failure) = rig.read_failure() {
        return Err(Refused::new(failure).behind(shut(rig, volume)));
    }
    let refusal = match opened {
        Some(Replayed::Live) => return Ok(Ok(volume)),
        Some(Replayed::Terminal(code)) => {
            return Err(Refused::new(code).behind(shut(rig, volume)));
        }
        Some(Replayed::Refused(code)) => code,
        None if volume.readiness().initializing() => "Bootstrapping".to_owned(),
        None => match refused(&volume) {
            Some(code) => code,
            None => return Err(Refused::new("Replay").behind(shut(rig, volume))),
        },
    };
    rig.refusing(&volume);
    match shut(rig, volume) {
        Ok(()) => Ok(Err(refusal)),
        stop => Err(Refused::new(refusal).behind(stop)),
    }
}

pub(super) fn placed(shape: &Shape, layout: Layout, file: &OwnerFile) -> Result<(), &'static str> {
    let named = file.captured.named;
    if shape.guard().ok().flatten().is_none() {
        return Err("Guard");
    }
    if layout.prefix_unit(named.slot, 0).is_none()
        || !(1..=layout.slot_units).contains(&named.units)
        || file.captured.entries > layout.entries as usize
    {
        return Err("OwnerFile");
    }
    if !shape.journaled() && u64::from(named.capture) != layout.units {
        return Err("Layout");
    }
    Ok(())
}

pub(super) fn sourced(
    layout: Layout,
    file: &OwnerFile,
    authority: &ServingAuthority,
) -> Result<WarmSource, &'static str> {
    sourced_from(layout, file, authority, None)
}

fn sourced_from(
    layout: Layout,
    file: &OwnerFile,
    authority: &ServingAuthority,
    stored: Option<&Stored>,
) -> Result<WarmSource, &'static str> {
    if file.session >= authority.session().get() {
        return Err("Session");
    }
    let named = Some(file.captured.named);
    let (cut, ancestry) = match stored.map(|stored| &stored.record) {
        Some(stored) if stored.checkpoint == named => (stored.cut, stored.ancestry),
        Some(_) => return Err("Journal"),
        None => (0, Ancestry::default()),
    };
    let record = ShardRecord {
        shard: authority.session().shard(),
        generation: authority.session().generation(),
        checkpoint: named,
        cut,
        ancestry,
        ..super::binding::planned_record()
    };
    let session = authority.session();
    let source = match stored.map(Stored::coverage) {
        Some(covered) => WarmSource::new(&record, layout, session, &covered.into()),
        None => WarmSource::new(&record, layout, session, &fenced(&[])),
    };
    source.ok_or("Unnamed")
}

fn standing<'a, R: CellRig<'a>>(
    rig: &R,
    dir: &Path,
) -> Result<Option<Result<OwnerFile, &'static str>>, Refused> {
    let bytes = state::read_bounded(dir, state::OWNER, state::OWNER_LIMIT)
        .map_err(|error| Refused::because("owner-file", format!("{error:?}")))?;
    // `open` treats a zero-byte owner file as absent and selects a cold open.
    Ok(bytes.filter(|bytes| !bytes.is_empty()).map(|bytes| {
        let text = (bytes.len() <= state::OWNER_LIMIT)
            .then(|| std::str::from_utf8(&bytes).ok())
            .flatten();
        match text.and_then(OwnerFile::parse) {
            Some(file) if file.serial == rig.serial() => Ok(file),
            Some(_) => Err("Serial"),
            None => Err("OwnerFile"),
        }
    }))
}

/// `scoped` distinguishes read errors (`owner-file`) from missing or malformed scope data (`owner-unbound`). For a parsed scope, `owner-scope` identifies the first mismatch in priority order: `owner_sha256`, `run`, `cycle`, `bytes` against `cap`.
fn scoped<'a, R: CellRig<'a>>(
    rig: &R,
    dir: &Path,
    (file, cap): (&OwnerFile, u64),
) -> Result<(), Refused> {
    let bytes =
        state::read_bounded(dir, state::SCOPE, state::SCOPE_LIMIT).map_err(|error| Refused {
            reason: Some(format!("scope {:?}", error.kind())),
            ..Refused::new("owner-file")
        })?;
    let text = bytes.filter(|bytes| bytes.len() <= state::SCOPE_LIMIT);
    let scope = (text.and_then(|bytes| String::from_utf8(bytes).ok()))
        .and_then(|text| OwnerScope::parse(&text))
        .ok_or_else(|| Refused::new("owner-unbound"))?;
    let (run, cycle) = rig.scope();
    let differs = [
        (
            "owner_sha256",
            scope.owner_sha256 != sha256_of(file.line().as_bytes()),
        ),
        ("run", scope.run != run),
        ("cycle", scope.cycle != cycle),
        ("bytes", scope.bytes != cap),
    ];
    match differs.into_iter().find(|&(_, differs)| differs) {
        Some((member, _)) => Err(Refused {
            reason: Some(member.to_owned()),
            ..Refused::new("owner-scope")
        }),
        None => Ok(()),
    }
}

/// `authorized` returns `Ok(true)` when the record at `entry(serial)` of the held device directory, read within `state::AUTHORIZATION_LIMIT` bytes, equals byte for byte the [`Authorization`] line of `serial` and the SHA-256 of `file.line()`. An entry-read error produces an `owner-file` refusal. All other outcomes yield `Ok(false)`.
pub(super) fn authorized(
    device: Option<&DeviceDir>,
    serial: &str,
    file: &OwnerFile,
) -> Result<bool, Refused> {
    let failed = |error: std::io::Error| Refused {
        reason: Some(format!("authorization {:?}", error.kind())),
        ..Refused::new("owner-file")
    };
    let Some(device) = device else {
        return Ok(false);
    };
    private_hold(device).map_err(failed)?;
    let device = device.path();
    let limit = state::AUTHORIZATION_LIMIT;
    let bytes = state::read_bounded(&device, &entry(serial), limit).map_err(failed)?;
    let expected = Authorization {
        serial: serial.to_owned(),
        owner_sha256: sha256_of(file.line().as_bytes()),
    };
    Ok(bytes.is_some_and(|bytes| bytes.len() <= limit && bytes == expected.line().as_bytes()))
}

/// `authorize` publishes an [`Authorization`] at `entry(serial)` of `device`, binding the rig's serial to the SHA-256 of `line`. Given `None`, it first creates the device directory at `path` with `state::made_private` and holds it through `rig.device_dir()`. If the serialized record exceeds `state::AUTHORIZATION_LIMIT` bytes, `authorize` returns a `Cut` before creating or changing the directory.
pub(super) fn authorize<'a, R: CellRig<'a>>(
    rig: &R,
    (path, device): AdmittedDevice<'_>,
    line: &[u8],
) -> Result<(), Cut> {
    let serial = rig.serial();
    let record = Authorization {
        serial: serial.to_owned(),
        owner_sha256: sha256_of(line),
    }
    .line();
    if record.len() > state::AUTHORIZATION_LIMIT {
        return Err(Cut::new(format!(
            "owner-authorization {} bytes",
            record.len()
        )));
    }
    let failed = |error: std::io::Error| custody_cut("owner-authorization", &error);
    let device = match device {
        Some(device) => {
            state::sync_parent(path).map_err(failed)?;
            device
        }
        None => {
            state::made_private(path).map_err(failed)?;
            let (_, made) = rig.device_dir().map_err(Cut::from)?;
            made.ok_or_else(|| failed(std::io::ErrorKind::NotFound.into()))?
        }
    };
    private_hold(&device).map_err(failed)?;
    let published = state::publish(&device.path(), &entry(serial), record.as_bytes());
    published.map_err(|error| spelled(failed(error), Some(&device), path))
}

/// `spelled` names the device directory by `path` wherever the cut's text names it by the held descriptor's path.
fn spelled(cut: Cut, device: Option<&DeviceDir>, path: &Path) -> Cut {
    let Some(held) = device.map(DeviceDir::path) else {
        return cut;
    };
    let (held, path) = (
        format!(" in {} ", held.display()),
        format!(" in {} ", path.display()),
    );
    Cut {
        what: cut.what.replace(&held, &path),
        ..cut
    }
}

fn custody_cut(code: &str, error: &std::io::Error) -> Cut {
    let kind = error.kind();
    match state::foreign_staging(error) {
        true => Cut::new(format!("{code} {kind:?}: {error}")),
        false => Cut::new(format!("{code} {kind:?}")),
    }
}

/// `open` selects a cold open when the owner file is absent, empty, noncanonical, or names another serial. For a canonical file matching the device serial, a [`scoped`] refusal ends `open` before session selection and preserves the owner file and any scope line. A `placed` or `sourced` refusal selects a cold open. So does a file that states no format ID, or whose line [`authorized`] does not hold, both with the code `Unauthorized`; where `attach` answers [`Attach::unstated`], a file without an ID needs the authorization alone, and the tenure keeps the ID that the volume read for [`opened_row`]. After a warm load yields a refusal code, `open` attempts a cold open under the next session if the warm volume shuts down. In the warm attempt, a refused attach, terminal replay, replay wait ending without a refusal code, or failed volume shutdown preserves the owner file and scope line. Before a cold attach, `open` removes the owner file if present and syncs the directory regardless of file presence.
pub(crate) fn open<'s, 'a, R: CellRig<'a>>(
    rig: &mut R,
    dir: &Path,
    shape: &Shape,
    storages: &'s Storages,
    attach: &mut dyn Attach,
) -> (OpenRecord, Option<Tenure<'s, 'a, R::Disk>>) {
    let mut hooks = Hooks { attach, cut: None };
    let mut record = OpenRecord {
        open: Opened::Refused,
        reason_code: String::new(),
        reason: None,
        stop: None,
        generation: None,
        session: None,
        owner_file: false,
        fallback: false,
        unproven: false,
        cut: None,
    };
    let attempt = (|| -> Result<Tenure<'s, 'a, R::Disk>, Refused> {
        if !dir.is_absolute() {
            return Err(Refused::new("state-directory"));
        }
        let (device, held) = rig.device_dir()?;
        if overlap(dir, device) != Overlap::Apart {
            return Err(Refused::new("state-directory"));
        }
        let standing = standing(rig, dir).inspect_err(|_| record.owner_file = true)?;
        record.owner_file = standing.is_some();
        let layout = shape.admitted().map_err(Refused::shape)?;
        let cap = rig.cap();
        if cap != shape.bytes {
            return Err(Refused::shape(format!("capacity {cap}")));
        }
        if let Some(Ok(file)) = &standing {
            scoped(rig, dir, (file, cap))?;
        }
        let carried = shape.clone();
        let note = |record: &mut OpenRecord, authority: &ServingAuthority| {
            record.session = Some(authority.session().get());
            record.generation = Some(authority.session().generation().get());
        };
        let mut placing = None;
        if let Some(found) = &standing {
            let fits = (found.as_ref().map_err(|code| *code))
                .and_then(|file| placed(shape, layout, file).map(|()| file));
            match fits {
                Ok(file) => placing = Some(file),
                Err(code) => {
                    record.fallback = true;
                    record.reason_code = code.to_owned();
                }
            }
        }
        let unstated = hooks.attach.unstated() || !super::binding::FORMAT_IDS;
        let stated = |file: &OwnerFile| file.format.is_some() || unstated;
        if let Some(file) = placing
            && !(stated(file) && authorized(held.as_ref(), rig.serial(), file)?)
        {
            placing = None;
            record.fallback = true;
            record.reason_code = "Unauthorized".to_owned();
        }
        let mut drawn = None;
        if let Some(file) = placing {
            let storage = storages.slot(&storages.first, (shape, true), &*rig)?;
            hooks.admit()?;
            let authority = rig.authority()?;
            note(&mut record, &authority);
            match sourced_from(layout, file, &authority, storages.journal.as_ref()) {
                Ok(source) => {
                    let loading = warmed(authority, source);
                    hooks.attach.observe();
                    let excluded = storages.journal.as_ref().map_or(0, Stored::excluded);
                    match warm(rig, storage, loading, (file, excluded), &mut hooks)? {
                        Ok(volume) => {
                            record.open = Opened::Warm;
                            record.reason_code = label(&MetadataOutcome::Open);
                            let marks = Marks::new(dir, (held, rig.serial()));
                            let shape = carried;
                            let read = super::binding::format_id(&volume);
                            return Ok(Tenure {
                                volume,
                                marks,
                                layout,
                                shape,
                                unstated: read.filter(|_| file.format.is_none()),
                            });
                        }
                        Err(code) => record.reason_code = code,
                    }
                    (record.session, record.generation) = (None, None);
                }
                Err(code) => {
                    record.reason_code = code.to_owned();
                    drawn = Some(authority);
                }
            }
            record.fallback = true;
        }
        let cell = match placing {
            Some(_) => &storages.fallback,
            None => &storages.first,
        };
        let storage = storages.slot(cell, (shape, false), &*rig)?;
        let authority = match drawn {
            Some(authority) => authority,
            None => {
                hooks.admit()?;
                let authority = rig.authority()?;
                note(&mut record, &authority);
                authority
            }
        };
        let mut marks = Marks::new(dir, (held, rig.serial()));
        marks.retire().map_err(|kind| Refused {
            reason: Some(format!("{kind:?}")),
            ..Refused::new("owner-file")
        })?;
        hooks.attach.observe();
        // The cold tenure writes its checkpoint under the shape's layout, which its attach binds.
        let mut volume = cold(
            rig,
            storage,
            super::binding::cold_authority(authority, layout),
        )?;
        volume.lend_ahead(true);
        volume.certify_to(0);
        record.open = Opened::Cold;
        if !record.fallback {
            record.reason_code = label(&MetadataOutcome::Open);
        }
        let shape = carried;
        Ok(Tenure {
            volume,
            marks,
            layout,
            shape,
            unstated: None,
        })
    })();
    match attempt {
        Ok(tenure) => {
            super::binding::lock_program(rig.arena());
            (record, Some(tenure))
        }
        Err(refused) => {
            record.stop = refused.stop;
            record.fallback = false;
            record.reason_code = refused.code;
            record.reason = refused.reason;
            record.unproven =
                refused.unproven || hooks.cut.as_ref().is_some_and(|cut| cut.unproven);
            record.cut = hooks.cut;
            (record, None)
        }
    }
}

pub(crate) fn clean_stop<'a, R: CellRig<'a>>(
    rig: &mut R,
    tenure: Tenure<'_, 'a, R::Disk>,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
) -> Result<OwnerFile, Cut> {
    clean_stop_by(rig, tenure, admit, crate::entropy::os_entropy)
}

pub(super) fn clean_stop_by<'a, R: CellRig<'a>>(
    rig: &mut R,
    tenure: Tenure<'_, 'a, R::Disk>,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
    draw: impl FnOnce(&mut [u8; 16]) -> Result<(), crate::entropy::EntropyError>,
) -> Result<OwnerFile, Cut> {
    stopped(rig, tenure, None, admit, draw)
}

pub(crate) fn clean_stop_journaled<'a, R: CellRig<'a>>(
    rig: &mut R,
    tenure: Tenure<'_, 'a, R::Disk>,
    journal: &mut Journal,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
) -> Result<OwnerFile, Cut> {
    stopped(
        rig,
        tenure,
        Some(journal),
        admit,
        crate::entropy::os_entropy,
    )
}

fn stopped<'a, R: CellRig<'a>>(
    rig: &mut R,
    tenure: Tenure<'_, 'a, R::Disk>,
    journal: Option<&mut Journal>,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
    draw: impl FnOnce(&mut [u8; 16]) -> Result<(), crate::entropy::EntropyError>,
) -> Result<OwnerFile, Cut> {
    let Tenure {
        mut volume,
        marks,
        layout,
        shape,
        unstated: _,
    } = tenure;
    let placed = (&marks, layout, &shape);
    let written = checkpoint(rig, placed, &mut volume, journal, admit, draw);
    let shut = shut(rig, volume);
    match written {
        Ok(file) => shut.map(|()| file),
        Err(cut) => Err(cut.behind(shut)),
    }
}

fn later(session: u64) -> Option<Session> {
    let (generation, attempt) = (session >> 32, (session as u32) / 2);
    let last = u64::from(u32::MAX) - 1;
    if (1..=last).contains(&generation) && attempt < crate::failover::records::ATTEMPTS_MAX {
        return Some(super::binding::session_at(generation, attempt));
    }
    (1..last)
        .contains(&generation)
        .then(|| super::binding::session_at(generation + 1, 0))
}

pub(super) fn enveloped<'a, R: CellRig<'a>>(
    rig: &R,
    disk: &Dry,
    (shape, layout): (&Shape, Layout),
    file: &OwnerFile,
) -> Result<Option<usize>, Cut> {
    let refused = |why: String| Cut::new(format!("warm-envelope {why}"));
    if shape.guard().map_err(refused)?.is_none() {
        return Ok(None);
    }
    let session = later(file.session).ok_or_else(|| refused("Session".to_owned()))?;
    let rig = (rig.planner(), rig.arena().config());
    (planned(rig, disk, (shape, layout), file, session).map(Some)).map_err(refused)
}

fn bound<'a, R: CellRig<'a>>(rig: &R, (bytes, line): (u64, &str)) -> Result<String, Cut> {
    let (run, cycle) = rig.scope();
    let scope = OwnerScope {
        run: run.to_owned(),
        cycle,
        bytes,
        owner_sha256: sha256_of(line.as_bytes()),
    };
    let scope = scope.line();
    if scope.len() > state::SCOPE_LIMIT {
        return Err(Cut::new(format!("owner-scope {} bytes", scope.len())));
    }
    Ok(scope)
}

type Staged = (StagedCheckpoint, PossiblyNamed, u32);

fn staged<D: crate::storage::Disk>(
    volume: &RigVolume<'_, '_, D>,
    layout: Layout,
) -> Result<(Staged, usize), Cut> {
    let storage = volume.storage();
    let session = volume.session();
    let cap = layout.entries as usize;
    let capture = |error| Cut::new(format!("capture {error:?}"));
    let counter = storage.start_capture(cap, true, cap).map_err(capture)?;
    let budget = EngineBudget::new(usize::MAX);
    let staging = |refusal: StageRefusal| Cut::new(format!("checkpoint {refusal:?}"));
    let mut cut = CutCopy::new();
    for _ in 0..storage.pool().records().len() {
        let mut copied = Ok(());
        let walked = storage.capture_walk(counter, 1, |entry, captured| {
            copied = cut.push_captured(entry, captured, &budget);
        });
        walked.map_err(|unvisited| capture(unvisited.error))?;
        copied.map_err(|refusal| staging(StageRefusal::Encode(refusal)))?;
    }
    cut.save(storage.capture_saved(counter).map_err(capture)?);
    if let Some(pair) = storage.capture_key_pair() {
        cut.key(pair);
    }
    let shard = volume.tenure().shard();
    let mut possible = PossiblyNamed::new((shard, session), layout, None);
    let checkpoint = Checkpoint {
        shard,
        session,
        capture: u32::try_from(layout.units).map_err(|_| Cut::new("checkpoint capture"))?,
    };
    let seal = super::binding::seal(storage).ok_or_else(|| Cut::new("checkpoint block-write"))?;
    let reservation = possible.reserve_stage(checkpoint, &cut);
    let reservation = reservation.map_err(|refusal| staging(StageRefusal::Reserve(refusal)))?;
    let stage = StagedCheckpoint::encode(seal, reservation, (&cut, &mut Units::default()), &budget)
        .map_err(|(refusal, _)| staging(refusal))?;
    Ok(((stage, possible, counter), cut.len()))
}

fn checkpoint<'a, R: CellRig<'a>>(
    rig: &mut R,
    (marks, layout, shape): (&Marks, Layout, &Shape),
    volume: &mut RigVolume<'_, 'a, R::Disk>,
    journal: Option<&mut Journal>,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
    draw: impl FnOnce(&mut [u8; 16]) -> Result<(), crate::entropy::EntropyError>,
) -> Result<OwnerFile, Cut> {
    let dir = marks.dir();
    let failed = |error: std::io::Error| custody_cut("owner-file", &error);
    // A refusal keeps the owner file.
    admit()?;
    let storage = volume.storage();
    let session = volume.session();
    let shard = volume.tenure().shard();
    let (staged, captured) = match journal {
        Some(journal) => (None, journal.last(rig, volume, admit)?),
        None => {
            let (staged, entries) = staged(volume, layout)?;
            let named = staged.0.named();
            (Some(staged), Captured { named, entries })
        }
    };
    let nonce = crate::entropy::nonce_from(draw)
        .map_err(|error| Cut::new(format!("owner-nonce {error:?}")))?;
    let file = OwnerFile {
        serial: rig.serial().to_owned(),
        session,
        captured,
        nonce: u128::from_be_bytes(nonce),
        format: super::binding::format_id(volume),
    };
    // A charge refusal returns before owner-file retirement and checkpoint-unit writes.
    enveloped(rig, &Dry::attached(volume), (shape, layout), &file)?;
    let (path, device) = rig.device_dir().map_err(Cut::from)?;
    let path = path.to_owned();
    let device = unmoved(marks.device.as_ref(), device)?;
    // If the owner line exceeds `state::OWNER_LIMIT` or the scope line exceeds `state::SCOPE_LIMIT`, the function returns a `Cut` before retiring the owner file or writing checkpoint units.
    let line = file.line();
    if line.len() > state::OWNER_LIMIT {
        return Err(Cut::new(format!("owner-file {} bytes", line.len())));
    }
    let scope = bound(rig, (shape.bytes, &line))?;
    let revoked = revoke(device.as_ref(), rig.serial());
    revoked.map_err(|error| spelled(failed(error), device.as_ref(), &path))?;
    state::retire(dir, state::OWNER).map_err(failed)?;
    if let Some((mut stage, possible, counter)) = staged {
        units(rig, volume, (&possible, &mut stage), admit)?;
        (storage.cut_intact((shard, session), counter))
            .map_err(|error| Cut::new(format!("capture {error:?}")))?;
    }
    authorize(&*rig, (&path, device), line.as_bytes())?;
    state::publish(dir, state::SCOPE, scope.as_bytes())
        .map_err(|error| custody_cut("owner-scope", &error))?;
    state::publish(dir, state::OWNER, line.as_bytes()).map_err(failed)?;
    Ok(file)
}

fn units<'a, R: CellRig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'_, 'a, R::Disk>,
    (possible, stage): (&PossiblyNamed, &mut StagedCheckpoint),
    admit: &mut dyn FnMut() -> Result<(), Cut>,
) -> Result<(), Cut> {
    let mut out = Vec::with_capacity(super::binding::events(volume));
    let units = stage.units().len() as u32;
    let mut unit = 0;
    while unit < units {
        // A refusal ends the unit writes.
        admit()?;
        let count = super::binding::checkpoint_run(volume).min(units - unit);
        super::binding::stage_run(volume, possible, stage, (unit, count))
            .map_err(|error| Cut::new(format!("checkpoint-unit {error:?}")))?;
        let done = waited::<R, _>(|| {
            if rig.read_failure().is_some() {
                return Some(Ok(None));
            }
            idle(rig, volume, &mut out);
            let staged = rig
                .arena()
                .report(crate::storage::PoolKind::Maintenance)
                .application
                > 0;
            match volume.take_unit() {
                Some(done) => Some(Ok(Some(done))),
                None if staged => admit().err().map(Err),
                None => None,
            }
        });
        if let Some(failure) = rig.read_failure() {
            return Err(Cut::new(format!("read-step {failure}")));
        }
        let done = done.transpose()?.flatten();
        let written = super::binding::run_written(stage.slot(), unit, count);
        if done != Some(written) {
            return Err(Cut::new(format!("checkpoint-unit {done:?}")));
        }
        unit += count;
    }
    Ok(())
}

/// `stop` ends the tenure by closing the volume and stopping the driver. It preserves the owner file.
pub(crate) fn stop<'a, R: CellRig<'a>>(
    rig: &mut R,
    tenure: Tenure<'_, 'a, R::Disk>,
) -> Result<(), Cut> {
    shut(rig, tenure.volume)
}

/// `zero` removes the owner file before it attaches the driver, so a zeroing that stops at any later step leaves a device whose next open is cold.
pub(crate) fn zero<'a, R: CellRig<'a>>(
    rig: &mut R,
    dir: &Path,
    shape: &Shape,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
) -> Result<(), Cut> {
    zero_by(rig, dir, shape, 0..0, state_owner, &mount_root, admit).map(drop)
}

/// `held` must point through a descriptor the caller keeps open on the state directory. [`state_private`] follows that link. Store admission, owner-file retirement, and store removal use the held directory even if its original path names another directory.
pub(crate) fn zero_held<'a, R: CellRig<'a>>(
    rig: &mut R,
    held: &Path,
    shape: &Shape,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
) -> Result<(), Cut> {
    zero_by(rig, held, shape, 0..0, state_private, &mount_root, admit).map(drop)
}

/// `zero_blanked` is [`zero_held`] of `dir` where `held` is set and else [`zero`]. Behind the metadata prefix and through the same driver it blanks the device bytes `blank`, by [`blanked`]; an empty range adds no command. It returns the most commands that the blanking has in flight at once: the fewer of the receive buffers that the arena has free and the commands that the driver grants, less those that its reservation limits keep.
pub(crate) fn zero_blanked<'a, R: CellRig<'a>>(
    rig: &mut R,
    (dir, held): (&Path, bool),
    shape: &Shape,
    blank: std::ops::Range<u64>,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
) -> Result<u16, Cut> {
    let owner = if held { state_private } else { state_owner };
    zero_by(rig, dir, shape, blank, owner, &mount_root, admit)
}

/// `zero_with` is [`zero`] under the mount reader `mounted`, which a case hands in the place of [`mount_root`].
#[cfg(test)]
pub(super) fn zero_with<'a, R: CellRig<'a>>(
    rig: &mut R,
    dir: &Path,
    shape: &Shape,
    mounted: Mounted<'_>,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
) -> Result<(), Cut> {
    zero_by(rig, dir, shape, 0..0, state_owner, mounted, admit).map(drop)
}

/// Writes zeroes over the device bytes `blank` and then reads them back, by [`carried`]. A byte that reads back other than zero is a cut. Ahead of its read a buffer holds no zero, so a read that moved no byte shows no blank.
fn blanked<'a, R: CellRig<'a>>(
    rig: &mut R,
    table: (&mut crate::storage::CommandTable<'a, R::Disk>, u16),
    span: u64,
    blank: std::ops::Range<u64>,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
) -> Result<(), Cut> {
    use crate::storage::Operation;
    let passes = [(Operation::Write, 0), (Operation::Read, 0xff)];
    let mut zero = |_, bytes: &[u8]| match bytes.iter().fold(0, |or, byte| or | byte) {
        0 => Ok(()),
        _ => Err("a byte is not zero".to_owned()),
    };
    carried(
        rig,
        table,
        span,
        blank,
        ("blank", &passes),
        &mut zero,
        admit,
    )
}

/// Reads the device bytes `places` through the command table of the tenure's own driver, by [`carried`], and hands each read to `seen`. The volume gets no turn while it reads: it polls the table in the volume's place, and a command that the table holds besides is a cut. The reads take the slots that the driver's reservation limits leave free and no more than the arena's free receive buffers. Ahead of its read a buffer holds zeroes, so a read that moved no byte shows no record.
pub(crate) fn read_places<'a, R: CellRig<'a>>(
    rig: &mut R,
    tenure: &mut Tenure<'_, 'a, R::Disk>,
    places: std::ops::Range<u64>,
    seen: Seen<'_>,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
) -> Result<(), Cut> {
    use crate::storage::{Operation, PoolKind};
    let pool = rig.arena().report(PoolKind::ReceiveWrite);
    let table = tenure.volume.table_mut();
    let reserve = (table.reservation_limits()).map_or(0, |limits| limits.commands());
    let flights = (table.report().free_slots.saturating_sub(reserve)).min(pool.free) as u16;
    let span = u64::from(table.geometry().max_transfer().min(pool.buffer_len));
    let word = ("places", &[(Operation::Read, 0)][..]);
    carried(rig, (table, flights), span, places, word, seen, admit)
}

/// What [`carried`] hands on of each read that ended: the device byte at which it starts, and its bytes. An error's words cut the passes.
pub(crate) type Seen<'s> = &'s mut dyn FnMut(u64, &[u8]) -> Result<(), String>;

/// Carries each of `passes` over the device bytes `bytes` through `table`, one behind the other, each in commands of at most `span` bytes, with `flights` commands in flight, which the table and the arena's receive buffers hold. A pass is its operation and the byte that fills a buffer ahead of its command, and each read is handed to `seen` as it ends. A command that does not end whole is a cut, in words behind `word`. It returns with no command in flight, but for a cut, which leaves those to the caller.
fn carried<'a, R: CellRig<'a>>(
    rig: &mut R,
    (table, flights): (&mut crate::storage::CommandTable<'a, R::Disk>, u16),
    span: u64,
    bytes: std::ops::Range<u64>,
    (word, passes): (&str, &[(crate::storage::Operation, u8)]),
    seen: Seen<'_>,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
) -> Result<(), Cut> {
    use crate::storage::{DeviceRange, Operation, PoolKind, Terminal};
    let failed = |cause: String| Cut::new(format!("{word}: {cause}"));
    let (arena, depth) = (rig.arena(), usize::from(flights));
    let buffers = (0..depth).map(|_| arena.acquire(PoolKind::ReceiveWrite));
    let buffers = buffers.collect::<Result<Vec<_>, _>>();
    let mut free = buffers.map_err(|error| failed(format!("buffer {error:?}")))?;
    let (mut out, mut flying) = (Vec::with_capacity(depth), Vec::with_capacity(depth));
    for &(operation, byte) in passes {
        let mut at = bytes.start;
        while at < bytes.end || free.len() < depth {
            while at < bytes.end
                && let Some(mut buffer) = free.pop()
            {
                let len = span.min(bytes.end - at);
                let range = DeviceRange::new(at, len as u32);
                let range = range.map_err(|error| failed(variant(&error)))?;
                buffer.bytes_mut()[..len as usize].fill(byte);
                let sent = match operation {
                    Operation::Write => table.submit_write(buffer, range),
                    Operation::Read => table.submit_read(buffer, range),
                };
                let sent = sent.map_err(|rejected| format!("refused {:?}", rejected.refusal));
                flying.push((sent.map_err(failed)?, at));
                at += len;
            }
            admit()?;
            let ended = waited::<R, _>(|| {
                rig.service();
                table.poll(&mut out);
                (!out.is_empty()).then_some(())
            });
            ended.ok_or_else(|| failed("unfinished".to_owned()))?;
            for done in out.drain(..) {
                let own = flying.iter().position(|(token, _)| *token == done.token());
                let own = own.ok_or_else(|| failed("a command of another's".to_owned()))?;
                let (_, start) = flying.swap_remove(own);
                free.push(match done {
                    Terminal::Written { buffer, .. } => buffer,
                    Terminal::Read { done, .. } => {
                        seen(start, done.bytes()).map_err(failed)?;
                        done.into_buffer()
                    }
                    other => return Err(failed(format!("{operation:?} {}", variant(&other)))),
                });
            }
        }
    }
    Ok(())
}

/// `zero_by` is the one helper of [`zero`], [`zero_held`], [`zero_with`] and [`zero_blanked`]. Ahead of its first gate reading, and so ahead of the owner file's retirement, the driver's start and the first write, it runs [`removal_admitted`] on the state directory as it stands, under the mount reader `mounted`. A refusal there is the one the cleanup behind the writes would return, in that cleanup's words, and it returns with no gate reading and no driver: the owner file, both stores' entries, the markers and the device's bytes stand unchanged. The cleanup behind the writes and the driver's stop, [`remove_store_owned`], runs the same admissions again under the same reader, since the directory can change meanwhile. It returns the most data commands that its table holds: the slots, less those that the driver's reservation limits keep.
fn zero_by<'a, R: CellRig<'a>>(
    rig: &mut R,
    dir: &Path,
    shape: &Shape,
    blank: std::ops::Range<u64>,
    owner: fn(&Path) -> Result<u32, Cut>,
    mounted: Mounted<'_>,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
) -> Result<u16, Cut> {
    use crate::storage::{CommandTable, DeviceRange, Disk, PersistenceProfile, PoolKind, Terminal};
    if !dir.is_absolute() {
        return Err(Cut::new("state-directory"));
    }
    let (device, held) = rig.device_dir().map_err(Cut::from)?;
    if overlap(dir, device) != Overlap::Apart {
        return Err(Cut::new("state-directory"));
    }
    let end = shape.prefix().map_err(Cut::new)?;
    let cap = rig.cap();
    if cap != shape.bytes {
        return Err(Cut::new(format!("capacity {cap}")));
    }
    removal_admitted(dir, mounted, owner(dir)?)?;
    // A refusal returns with the owner file, the soak store and the medium unchanged.
    admit()?;
    retire_owner((held.as_ref(), rig.serial()), dir)
        .map_err(|error| Cut::new(format!("owner-file {:?}", error.kind())))?;
    admit()?;
    let disk = rig.driver().map_err(Cut::from)?;
    let capacity = disk.geometry().capacity;
    if capacity != shape.bytes {
        return Err(Cut::new(format!("capacity {capacity}")).behind(rig.stop_driver(disk)));
    }
    if let Err(error) = CommandTable::check_driver(&disk, shape.values().table_depth) {
        return Err(Cut::new(format!("table {error:?}")).behind(rig.stop_driver(disk)));
    }
    let profile = match disk.attach_facts() {
        Some(facts) => PersistenceProfile::derive(facts)
            .map(|profile| (profile, facts))
            .map_err(|refusal| format!("profile {refusal:?}")),
        None => Err("profile NoAttachFacts".to_owned()),
    };
    let area = profile.and_then(|(profile, facts)| {
        let units = end / IO_UNIT as u64;
        let area = super::binding::area(profile, units, facts);
        area.map_err(|refusal| format!("area {refusal:?}"))
    });
    if let Err(refusal) = area {
        return Err(Cut::new(refusal).behind(rig.stop_driver(disk)));
    }
    let arena = rig.arena();
    let pool = arena.report(PoolKind::ReceiveWrite);
    let reserve = (disk.reservation_limits()).map_or(0, |limits| limits.commands());
    let queue = disk.geometry().queue_depth.min(pool.free + reserve) as u16;
    let depth = if blank.is_empty() { 4 } else { queue };
    let mut budget = EngineBudget::new(usize::MAX);
    let mut table = match CommandTable::new(disk, arena, depth, &mut budget) {
        Ok(table) => table,
        Err((error, disk)) => {
            return Err(Cut::new(format!("table {error:?}")).behind(rig.stop_driver(disk)));
        }
    };
    let span = u64::from(table.geometry().max_transfer().min(pool.buffer_len));
    debug_assert!(span.is_multiple_of(u64::from(table.geometry().block_size())));
    let (mut at, mut out) = (0, Vec::with_capacity(4));
    let mut fault = (span == 0).then(|| Cut::new("zero span"));
    while at < end && fault.is_none() {
        let len = span.min(end - at);
        let staged = (arena.acquire(PoolKind::ReceiveWrite))
            .map_err(|error| format!("buffer {error:?}"))
            .and_then(|mut buffer| {
                let range = DeviceRange::new(at, len as u32).map_err(|error| variant(&error))?;
                buffer.bytes_mut()[..len as usize].fill(0);
                Ok((buffer, range))
            });
        let (buffer, range) = match staged {
            Ok(staged) => staged,
            Err(cause) => {
                fault = Some(Cut::new(format!("zero {at} {cause}")));
                break;
            }
        };
        // A refusal ends the writes, stops the driver, and preserves the soak store.
        if let Err(cut) = admit() {
            fault = Some(cut);
            break;
        }
        let write = || -> Result<(), String> {
            (table.submit_write(buffer, range))
                .map_err(|rejected| format!("refused {:?}", rejected.refusal))?;
            let done = waited::<R, _>(|| {
                rig.service();
                table.poll(&mut out);
                out.pop()
            });
            match done {
                Some(Terminal::Written { .. }) => Ok(()),
                Some(Terminal::Failed {
                    failure, status, ..
                }) => Err(format!("failed {failure:?} {status:?}")),
                Some(other) => Err(variant(&other)),
                None => Err("unfinished".to_owned()),
            }
        };
        match write() {
            Ok(()) => at += len,
            Err(cause) => fault = Some(Cut::new(format!("zero {at} {cause}"))),
        }
    }
    let flights = u32::from(depth).saturating_sub(reserve) as u16;
    if fault.is_none() && !blank.is_empty() {
        fault = blanked(rig, (&mut table, flights), span, blank, admit).err();
    }
    let stopped = match table.release_idle() {
        Ok(disk) => rig.stop_driver(disk),
        Err(mut table) => {
            let mut progress = "idle".to_owned();
            let quiet = waited::<R, _>(|| {
                rig.service();
                out.clear();
                let read = table.quiesce(&mut out);
                progress = format!("{read:?}");
                matches!(read, QuiesceProgress::Quiesced(_)).then_some(())
            });
            out.clear();
            let released = match quiet {
                Some(()) => table.release_idle(),
                None => Err(table),
            };
            match released {
                Ok(disk) => rig.stop_driver(disk),
                Err(table) => {
                    rig.contain(table);
                    Err(Cut::unproven(format!("zero table {progress}")))
                }
            }
        }
    };
    match fault {
        Some(fault) => Err(fault.behind(stopped)),
        None => stopped
            .and_then(|()| remove_store_owned(dir, mounted, owner(dir)?))
            .map(|()| flights),
    }
}

pub(crate) fn mount_root(root: &File) -> std::io::Result<bool> {
    let mut found = std::mem::MaybeUninit::<libc::statx>::zeroed();
    let flags = libc::AT_EMPTY_PATH | libc::AT_NO_AUTOMOUNT;
    // SAFETY: the path is a NUL-terminated empty string and `found` is writable for one `statx` record.
    let result =
        unsafe { libc::statx(root.as_raw_fd(), c"".as_ptr(), flags, 0, found.as_mut_ptr()) };
    if result != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `found` started as zero bytes, which are a valid `statx` record, and the kernel wrote only fields of that record.
    let found = unsafe { found.assume_init() };
    let root = libc::STATX_ATTR_MOUNT_ROOT as u64;
    if found.stx_attributes_mask & root == 0 {
        return Err(std::io::ErrorKind::Unsupported.into());
    }
    Ok(found.stx_attributes & root != 0)
}

fn held(path: &Path, what: &str) -> Result<Option<File>, Cut> {
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path);
    match opened {
        Ok(root) => Ok(Some(root)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) if matches!(error.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP)) => {
            Err(Cut::new(format!("{what} is no directory")))
        }
        Err(error) => Err(Cut::new(format!("soak-store {:?}", error.kind()))),
    }
}

fn admitted(root: &File, what: &str, mounted: Mounted<'_>) -> Result<(), Cut> {
    match mounted(root) {
        Ok(false) => Ok(()),
        Ok(true) => Err(Cut::new(format!("{what} is a mount point"))),
        Err(error) => Err(Cut::new(format!("soak-store {:?}", error.kind()))),
    }
}

/// `entry_admitted` opens the entry at `name` of `dir` itself, with no link followed ([`state::unfollowed`]), and hands it to [`admitted`] as `what`. An absent name passes: no entry stands there for a mount to cover.
fn entry_admitted(dir: &Path, name: &str, what: &str, mounted: Mounted<'_>) -> Result<(), Cut> {
    let entry = state::unfollowed(dir, name);
    match entry.map_err(|error| Cut::new(format!("soak-store {:?}", error.kind())))? {
        Some(entry) => admitted(&entry, what, mounted),
        None => Ok(()),
    }
}

fn record(name: &str) -> bool {
    use crate::failover::records::VolumeId;
    use crate::net::ownership::Shard;
    fn number<T: std::str::FromStr + ToString>(text: &str) -> Option<T> {
        let value = text.parse::<T>().ok()?;
        (value.to_string() == text).then_some(value)
    }
    let name = name.strip_suffix(".tmp").unwrap_or(name);
    let shard = |text: &str| number::<u32>(text).and_then(Shard::new).is_some();
    let page = |rest: &str| {
        (rest.split_once('-')).is_some_and(|(of, page)| shard(of) && number::<u16>(page).is_some())
    };
    name == "watermark"
        || name == "label"
        || ["shard-", "replacement-"]
            .iter()
            .any(|kind| name.strip_prefix(kind).is_some_and(shard))
        || (name.strip_prefix("standbys-")).is_some_and(|zone| number::<u16>(zone).is_some())
        || name.strip_prefix("page-").is_some_and(page)
        || (name.strip_prefix("volume-")).is_some_and(|id| VolumeId::new(id).is_some())
}

/// `listed` requires each entry to have a valid record name and to be a regular file owned by `owner` with mode 0600. [`admitted`] rejects mount points because `clear` must unlink every returned name after marker publication and store rename. If [`state::unfollowed`] finds a listed name absent, `listed` returns `soak-store NotFound`.
fn listed(root: &File, owner: u32, mounted: Mounted<'_>) -> Result<Vec<std::ffi::CString>, Cut> {
    use std::os::unix::fs::MetadataExt;
    let failed = |error: std::io::Error| Cut::new(format!("soak-store {:?}", error.kind()));
    let listing = format!("/proc/thread-self/fd/{}", root.as_raw_fd());
    let mut names = Vec::new();
    for entry in std::fs::read_dir(&listing).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name();
        let meta = entry.metadata().map_err(failed)?;
        let private = meta.uid() == owner && meta.mode() & 0o7777 == 0o600;
        if !meta.is_file() || !private || !name.to_str().is_some_and(record) {
            return Err(Cut::new(format!(
                "soak-store holds {}, which is no record of the store",
                name.to_string_lossy()
            )));
        }
        // A record's name is UTF-8, so the lossy form is the name itself.
        let text = name.to_string_lossy();
        let what = format!("soak-store's record {text}");
        let entry = state::unfollowed(Path::new(&listing), &text).map_err(failed)?;
        let entry = entry.ok_or_else(|| failed(std::io::ErrorKind::NotFound.into()))?;
        admitted(&entry, &what, mounted)?;
        names.push(std::ffi::CString::new(name.as_bytes()).map_err(|_| Cut::new("soak-store"))?);
    }
    Ok(names)
}

fn clear(root: &File, names: &[std::ffi::CString]) -> Result<(), Cut> {
    for name in names {
        // SAFETY: `name.as_ptr()` must point to a live NUL-terminated string, and `root`'s directory descriptor must remain open until `unlinkat` returns.
        if unsafe { libc::unlinkat(root.as_raw_fd(), name.as_ptr(), 0) } != 0 {
            let error = std::io::Error::last_os_error();
            return Err(Cut::new(format!("soak-store {:?}", error.kind())));
        }
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// While `REPEATED` holds a line, [`identity`] returns it on this thread for every directory. [`Repeating`] alone sets it.
    static REPEATED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// While a `Repeating` lives, [`identity`] returns its line on the thread that made it for every directory. A case makes one of the identity of a removed directory, so the next directory made reads as one the filesystem gave that directory's inode number and birth time. Its drop, on return and on unwind, puts back the line that stood when it was made, so a guard made inside another's life ends with the outer line standing. A thread the guarded call spawns reads each directory's own identity.
#[cfg(test)]
pub(crate) struct Repeating(Option<String>);

#[cfg(test)]
impl Repeating {
    pub(crate) fn of(line: &str) -> Self {
        Self(REPEATED.replace(Some(line.to_owned())))
    }
}

#[cfg(test)]
impl Drop for Repeating {
    fn drop(&mut self) {
        REPEATED.set(self.0.take());
    }
}

/// `identity` returns the device of the directory `root` and its identity line: its inode number and its birth time in nanoseconds. Two directories that stand on one device at one time differ in the line. A directory made behind another's removal can repeat the line: a filesystem hands a freed inode number out again, and it stamps birth times from a clock that steps in whole ticks.
pub(super) fn identity(root: &File) -> std::io::Result<(u64, String)> {
    use std::os::unix::fs::MetadataExt;
    let meta = root.metadata()?;
    let born = meta.created()?.duration_since(std::time::UNIX_EPOCH);
    let born = born.map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidData))?;
    let line = format!("{} {}\n", meta.ino(), born.as_nanos());
    #[cfg(test)]
    let line = REPEATED.with(|repeated| repeated.borrow().clone().unwrap_or(line));
    Ok((meta.dev(), line))
}

type Mounted<'m> = &'m dyn Fn(&File) -> std::io::Result<bool>;

#[cfg(test)]
pub(crate) fn remove_store(dir: &Path) -> Result<(), Cut> {
    remove_store_with(dir, &mount_root)
}

/// `remove_kept_store` retires the store at the kept name that [`kept_admitted`] admits, then removes the keep marker.
#[cfg(test)]
pub(crate) fn remove_kept_store(dir: &Path) -> Result<(), Cut> {
    remove_kept_store_with(dir, &mount_root)
}

#[cfg(test)]
pub(super) fn remove_kept_store_with(dir: &Path, mounted: Mounted<'_>) -> Result<(), Cut> {
    let owner = state_owner(dir)?;
    let (_, live, _) = store_admitted(dir, crate::soak::STORE_DIR, mounted, owner)?;
    let (found, _) = kept_admitted(dir, mounted, owner)?;
    retired(dir, KEPT, found, live.as_ref(), mounted)?;
    unmarked(dir, KEEPING)
}

#[cfg(test)]
pub(crate) fn admit_store(dir: &Path) -> Result<(), Cut> {
    let owner = state_owner(dir)?;
    store_admitted(dir, crate::soak::STORE_DIR, &mount_root, owner).map(drop)
}

fn state_owner(dir: &Path) -> Result<u32, Cut> {
    use std::os::unix::fs::MetadataExt;
    let user = std::fs::metadata("/proc/self");
    let user = user.map_err(|error| Cut::new(format!("soak-store {:?}", error.kind())))?;
    state_owned(dir, user.uid()).map(|()| user.uid())
}

/// The caller supplies as `held` the directory it resolved `given` to. `state_admitted` checks the path form on `given`, an absolute path whose final component is the directory itself, and reads the owner and the mode of `held` through [`state_owner`].
pub(crate) fn state_admitted(given: &Path, held: &Path) -> Result<(), Cut> {
    if !given.is_absolute() {
        return Err(Cut::new("state-directory"));
    }
    let form = std::fs::symlink_metadata(given);
    let form = form.map_err(|error| Cut::new(format!("soak-store {:?}", error.kind())))?;
    if form.file_type().is_symlink() {
        return Err(Cut::new("the state directory is no private directory"));
    }
    state_owner(held).map(drop)
}

/// `state_owned` checks the final path component itself, so it rejects a symlink even when the target is a private directory.
pub(super) fn state_owned(dir: &Path, user: u32) -> Result<(), Cut> {
    let meta = std::fs::symlink_metadata(dir);
    private_to(
        &meta.map_err(|error| Cut::new(format!("soak-store {:?}", error.kind())))?,
        user,
    )
}

/// `state_private` checks the directory that `dir` resolves to, where [`state_owned`] checks the entry at `dir` itself, and returns this user's id. The path of a held directory's descriptor is a link, and the directory behind it is the one its caller acts in.
fn state_private(dir: &Path) -> Result<u32, Cut> {
    use std::os::unix::fs::MetadataExt;
    let failed = |error: std::io::Error| Cut::new(format!("soak-store {:?}", error.kind()));
    let user = std::fs::metadata("/proc/self").map_err(failed)?.uid();
    private_to(&std::fs::metadata(dir).map_err(failed)?, user).map(|()| user)
}

fn private_to(meta: &std::fs::Metadata, user: u32) -> Result<(), Cut> {
    use std::os::unix::fs::MetadataExt;
    // The two directory checks, this one and the store directory's in `store_admitted`, read the permission bits and no special bit, where a record's check in `listed` reads both: a directory made in a set-group-ID directory inherits that bit, whatever mode its creation names.
    if !meta.is_dir() || meta.uid() != user || meta.mode() & 0o777 != 0o700 {
        return Err(Cut::new("the state directory is no private directory"));
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn remove_store_with(dir: &Path, mounted: Mounted<'_>) -> Result<(), Cut> {
    remove_store_owned(dir, mounted, state_owner(dir)?)
}

struct Store {
    line: String,
    names: Vec<std::ffi::CString>,
    root: File,
}

type Admitted = (Option<Store>, Option<Store>, bool);

fn store_admitted(
    dir: &Path,
    name: &str,
    mounted: Mounted<'_>,
    owner: u32,
) -> Result<Admitted, Cut> {
    use std::os::unix::fs::MetadataExt;
    let failed = |error: std::io::Error| Cut::new(format!("soak-store {:?}", error.kind()));
    let store = dir.join(name);
    let removed = dir.join(format!("{}.removed", crate::soak::STORE_DIR));
    let device = std::fs::metadata(dir).map_err(failed)?.dev();
    let admit = |root: File| -> Result<Store, Cut> {
        let (on, line) = identity(&root).map_err(failed)?;
        if on != device {
            return Err(Cut::new("soak-store is on another device"));
        }
        let meta = root.metadata().map_err(failed)?;
        if meta.uid() != owner || meta.mode() & 0o777 != 0o700 {
            return Err(Cut::new("soak-store is no private directory of its owner"));
        }
        admitted(&root, "soak-store", mounted)?;
        let names = listed(&root, owner, mounted)?;
        Ok(Store { line, names, root })
    };
    let staged = held(&removed, "the removed soak-store")?;
    let staged = staged.map(admit).transpose()?;
    let live = held(&store, "soak-store")?.map(admit).transpose()?;
    // A file bound over the marker covers the line that a removal published, and a publish over it or an unlink of it fails.
    entry_admitted(dir, RETIRING, "the retirement marker", mounted)?;
    let marker = retirement(dir)?;
    if let Some(staged) = &staged
        && marker.as_ref() != Some(&staged.line)
    {
        return Err(Cut::new(
            "the removed soak-store is no retirement of this owner",
        ));
    }
    staging_admitted(dir, RETIRING, "retirement")?;
    Ok((staged, live, marker.is_some()))
}

/// `staging_admitted` refuses every entry at the staging name of the marker `name`, a regular file among them, also an empty one. The record writer refuses a publish of that marker over an entry there, or removes the entry where it judges it the empty stage of a cut publish. This admission holds no copy of that judgment, so no entry that it passes stops a removal at its marker's publish. A marker's writer that is killed between its link and its rename leaves the marker's whole file at this name. Every later command that runs this admission for the marker refuses that file. The hand that runs the cell's commands removes it once no command of the cell holds the owner lock. The refusal opens with the staging name, so it names the file to remove.
fn staging_admitted(dir: &Path, name: &str, what: &str) -> Result<(), Cut> {
    let staging = format!("{name}.tmp");
    match std::fs::symlink_metadata(dir.join(&staging)) {
        Ok(_) => Err(Cut::new(format!(
            "{staging}, the {what} marker's staging name, holds an entry"
        ))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(Cut::new(format!("soak-store {:?}", error.kind()))),
    }
}

/// `removal_admitted` runs the admissions of the live store's removal on the state directory as it stands and changes no entry: [`store_admitted`] at the kept name, then at the live name, and [`other_unmarked`] over the two. It returns the live name's admission and the kept store. [`remove_store_owned`] runs it ahead of its first change, and [`zero_by`] ahead of its first gate reading, so a zeroing refuses, with the owner file, both stores, the markers and the device unchanged, what these admissions of the cleanup behind its writes would refuse. A kept store that no keep marker names passes, as it passes that cleanup. These admissions refuse a record of a store that is a mount point as the opened entry shows it, the retirement marker where it is one, and every entry at that marker's staging name, a regular file among them, also an empty one. Behind them the cleanup can still fail at a step of its own, where an entry changes behind its admission or the file system fails a step; in a zeroing that failure comes behind the owner file's retirement and the device's writes, which it does not undo.
fn removal_admitted(
    dir: &Path,
    mounted: Mounted<'_>,
    owner: u32,
) -> Result<(Admitted, Option<Store>), Cut> {
    let (_, kept, _) = store_admitted(dir, KEPT, mounted, owner)?;
    let found = store_admitted(dir, crate::soak::STORE_DIR, mounted, owner)?;
    other_unmarked(dir, crate::soak::STORE_DIR, &found, kept.as_ref())?;
    Ok((found, kept))
}

/// `remove_store_owned` retires the live store behind [`removal_admitted`]. [`retired`] holds the marker's check for its callers that retire the kept store, so a removal that reaches [`retired`] runs [`other_unmarked`] twice.
pub(super) fn remove_store_owned(dir: &Path, mounted: Mounted<'_>, owner: u32) -> Result<(), Cut> {
    let (found, kept) = removal_admitted(dir, mounted, owner)?;
    retired(dir, crate::soak::STORE_DIR, found, kept.as_ref(), mounted)
}

/// The live and kept stores share one retirement marker. Where the admission `found` of the store at `name` holds no staged store and a live one, and the marker matches the `line` of `other`, the store the caller admitted at the other name, `other_unmarked` returns `Err(Cut)` and changes no entry. Publishing the marker for `name` would overwrite the other store's retirement record.
///
/// # Errors
///
/// That refusal, and the error of [`retirement`] for a marker that does not read.
fn other_unmarked(
    dir: &Path,
    name: &str,
    (staged, live, _): &Admitted,
    other: Option<&Store>,
) -> Result<(), Cut> {
    let refused = match name == crate::soak::STORE_DIR {
        true => {
            "the retirement marker names the kept soak-store, and the soak-store stands until that removal ends"
        }
        false => {
            "the retirement marker names the soak-store, and the kept soak-store stands until that removal ends"
        }
    };
    if let (None, Some(_), Some(other)) = (staged, live, other)
        && retirement(dir)?.as_deref() == Some(other.line.as_str())
    {
        return Err(Cut::new(refused));
    }
    Ok(())
}

/// `retired` ends the staged retirement of the admission it is handed and retires the live store of that admission at `name`. The live and the kept store share the staging name and the marker, so the staged retirement it ends can be one that a removal at the other name began. It returns the refusal of [`other_unmarked`] before changing any entry.
fn retired(
    dir: &Path,
    name: &str,
    found: Admitted,
    other: Option<&Store>,
    mounted: Mounted<'_>,
) -> Result<(), Cut> {
    other_unmarked(dir, name, &found, other)?;
    let (staged, live, marker) = found;
    resumed(dir, staged, marker, mounted)?;
    match live {
        Some(live) => {
            set_aside(dir, name, &live, mounted)?;
            emptied(dir, &live, mounted)
        }
        None => Ok(()),
    }
}

/// `resumed` finishes a retirement staged by an earlier call by unlinking the staged store's records. A marker with no staged store behind it is a leftover unless it names the store at the live name or the store at the kept name: removing the first would end the store's [`condemned`] state while the store still stands there, and removing the second would drop the record of a kept store's retirement that ended ahead of its rename, which a recovery then finishes. `resumed` reads both names through [`names`] and removes a leftover through [`unmarked`].
fn resumed(
    dir: &Path,
    staged: Option<Store>,
    marker: bool,
    mounted: Mounted<'_>,
) -> Result<(), Cut> {
    let failed = |error: std::io::Error| Cut::new(format!("soak-store {:?}", error.kind()));
    match staged {
        Some(staged) => {
            state::sync_directory(dir).map_err(failed)?;
            emptied(dir, &staged, mounted)
        }
        None if marker
            && !retirement_names(dir, crate::soak::STORE_DIR, mounted)?
            && !retirement_names(dir, KEPT, mounted)? =>
        {
            unmarked(dir, RETIRING)
        }
        None => Ok(()),
    }
}

#[cfg(test)]
thread_local! {
    /// `STAGED` runs once between [`set_aside`]'s rename of the store to the staging name and its check of the entry there.
    pub(crate) static STAGED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    /// `CLEARED` runs once between [`emptied`]'s unlink of the store's records and its check of the staging name ahead of the directory's removal.
    pub(crate) static CLEARED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

fn set_aside(dir: &Path, name: &str, store: &Store, mounted: Mounted<'_>) -> Result<(), Cut> {
    let failed = |error: std::io::Error| Cut::new(format!("soak-store {:?}", error.kind()));
    let removed = format!("{}.removed", crate::soak::STORE_DIR);
    state::publish(dir, RETIRING, store.line.as_bytes()).map_err(failed)?;
    identified(dir, name, store, mounted)?;
    state::aside(&dir.join(name), &dir.join(&removed)).map_err(failed)?;
    #[cfg(test)]
    if let Some(between) = STAGED.take() {
        between();
    }
    // `identified` rechecks `removed` because `name` can refer to a different directory between the first check and the rename. On mismatch, `set_aside` still attempts the directory sync and leaves `RETIRING` published and the rename in effect.
    let staged = identified(dir, &removed, store, mounted);
    let synced = state::sync_directory(dir).map_err(failed);
    match (staged, synced) {
        (Err(cut), Err(unsynced)) => Err(Cut::new(format!("{}; {}", cut.what, unsynced.what))),
        (staged, synced) => staged.and(synced),
    }
}

/// `identified` compares the device and inode of the entry at `name` in `dir` with those of `store`. An absent entry and a mismatch each return a `Cut`; a match passes the open entry to [`admitted`] for the mount check.
fn identified(dir: &Path, name: &str, store: &Store, mounted: Mounted<'_>) -> Result<(), Cut> {
    use std::os::unix::fs::MetadataExt;
    let failed = |error: std::io::Error| Cut::new(format!("soak-store {:?}", error.kind()));
    let Some(entry) = held(&dir.join(name), name)? else {
        return Err(Cut::new(format!("{name} NotFound")));
    };
    let found = entry.metadata().map_err(failed)?;
    let admitted_as = store.root.metadata().map_err(failed)?;
    if (found.dev(), found.ino()) != (admitted_as.dev(), admitted_as.ino()) {
        return Err(Cut::new(format!(
            "{name} is another directory than the admitted store"
        )));
    }
    admitted(&entry, name, mounted)
}

/// `clear` unlinks through the descriptor of `store`. Directory removal uses the staging name, so `emptied` rechecks that name against `store` before removal: the entry can change after the pre-`clear` check. `remove_dir` removes an empty directory that takes the staging name after that recheck, and the marker's removal follows; a directory that holds an entry stays there under the marker, and `emptied` returns `soak-store DirectoryNotEmpty`.
fn emptied(dir: &Path, store: &Store, mounted: Mounted<'_>) -> Result<(), Cut> {
    let failed = |error: std::io::Error| Cut::new(format!("soak-store {:?}", error.kind()));
    let removed = format!("{}.removed", crate::soak::STORE_DIR);
    identified(dir, &removed, store, mounted)?;
    clear(&store.root, &store.names)?;
    #[cfg(test)]
    if let Some(between) = CLEARED.take() {
        between();
    }
    identified(dir, &removed, store, mounted)?;
    std::fs::remove_dir(dir.join(&removed)).map_err(failed)?;
    unmarked(dir, RETIRING)
}

/// `kept_admitted` applies [`store_admitted`] at `KEPT`. It refuses a keep marker that is a mount point ([`entry_admitted`]) ahead of reading the marker's lines. A kept store's identity must match a line of the keep marker. The returned flag is `false` for a first-line match (the store a keep moved aside) and for an absent kept store, and `true` for a second-line match (the earlier kept store, which that keep retires). A refusal names the kept store and the unchanged state.
fn kept_admitted(dir: &Path, mounted: Mounted<'_>, owner: u32) -> Result<(Admitted, bool), Cut> {
    let refused = "the kept soak-store is refused, and it and the soak-store stand as they were";
    let cut = |what: &str| Cut::new(format!("{refused}: {what}"));
    let found = store_admitted(dir, KEPT, mounted, owner).map_err(|shape| cut(&shape.what))?;
    // A recovery unlinks the keep marker behind its install's rename, and an unlink of a mount point fails.
    entry_admitted(dir, KEEPING, "the keep marker", mounted).map_err(|bound| cut(&bound.what))?;
    let marker = keeping(dir).map_err(|unread| cut(&unread.what))?;
    let kept = found.1.as_ref().map(|kept| kept.line.as_str());
    let lines = marker.as_deref().map(keep_lines);
    let superseded = match (kept, lines) {
        (Some(_), None) => return Err(cut("no keep marker stands, so no keep moved it aside")),
        (Some(line), Some((moved, _))) if moved == line => false,
        (Some(line), Some((_, earlier))) if earlier == line => true,
        (Some(_), Some(_)) => return Err(cut("the keep marker names another directory")),
        (None, _) => false,
    };
    Ok((found, superseded))
}

/// The first slice identifies the store a keep moved aside and includes its terminating newline, if present. The second identifies the earlier kept store and is empty for a one-line marker.
fn keep_lines(marker: &str) -> (&str, &str) {
    let moved = marker.find('\n').map_or(marker.len(), |end| end + 1);
    marker.split_at(moved)
}

/// `keeping` reads the keep marker's text, or `None` where no marker stands. The text holds one line, or two, that [`identity_line`] accepts.
///
/// # Errors
///
/// `keeping` returns `Cut` on a read error, on a staging name that [`staging_admitted`] refuses, and on any other text.
fn keeping(dir: &Path) -> Result<Option<String>, Cut> {
    let line = state::read(dir, KEEPING);
    let line = line.map_err(|error| Cut::new(format!("soak-store {:?}", error.kind())))?;
    staging_admitted(dir, KEEPING, "keep")?;
    let lines = |marker: &str| {
        let (moved, earlier) = keep_lines(marker);
        identity_line(moved) && (earlier.is_empty() || identity_line(earlier))
    };
    match line {
        Some(marker) if !lines(&marker) => Err(Cut::new(KEEPING_REFUSED)),
        line => Ok(line),
    }
}

pub(super) const KEEPING_REFUSED: &str = "the keep marker is not one identity line or two";

/// `unmarked` syncs the state directory, then removes the marker `name`. Its callers reach it with the directory the marker recorded standing at none of the store's names, so the sync makes the rename or the removal that took that directory from its name durable ahead of the marker's removal, and a crash between the two leaves no store without its marker. A failed sync leaves the marker in place. The order covers a crash alone: behind a directory sync that an earlier call reported as failed, a later sync that passes leaves that removal's durability unproven.
fn unmarked(dir: &Path, name: &str) -> Result<(), Cut> {
    state::sync_directory(dir)
        .and_then(|()| state::remove(dir, name))
        .map_err(|error| Cut::new(format!("soak-store {:?}", error.kind())))
}

pub(super) const RETIRING: &str = "soak-store.retiring";
pub(crate) const KEPT: &str = "soak-store.kept";
/// The keep marker's first line identifies the store being moved to `KEPT`. Its optional second line identifies the previous store at `KEPT`. [`keep_store_with`] publishes the marker before changing either store. The marker persists until recovery installs the first-line store at the live name or retirement removes it.
pub(super) const KEEPING: &str = "soak-store.keeping";
/// Recovery returns `UNINSTALLED` when the kept name is vacant, the staged identity differs from both marker lines, and the live name is vacant or its identity differs from the first line.
pub(super) const UNINSTALLED: &str = "the store the keep marker names stands at neither the kept nor the live name, and the removed soak-store keeps its records";

fn present(path: &Path) -> Result<bool, Cut> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(Cut::new(format!("soak-store {:?}", error.kind()))),
    }
}

#[cfg(test)]
pub(crate) fn keep_store(dir: &Path) -> Result<(), Cut> {
    keep_store_with(dir, &mount_root)
}

#[cfg(test)]
pub(super) fn keep_store_with(dir: &Path, mounted: Mounted<'_>) -> Result<(), Cut> {
    let failed = |error: std::io::Error| Cut::new(format!("soak-store {:?}", error.kind()));
    let (store, kept) = (dir.join(crate::soak::STORE_DIR), dir.join(KEPT));
    if !present(&store)? {
        return Ok(());
    }
    let owner = state_owner(dir)?;
    let (_, live, _) = store_admitted(dir, crate::soak::STORE_DIR, mounted, owner)?;
    let Some(live) = live else {
        return Ok(());
    };
    let ((staged, earlier, marker), _) = kept_admitted(dir, mounted, owner)?;
    if retirement(dir)?.as_deref() == Some(live.line.as_str()) {
        return Err(Cut::new(
            "the retirement marker names the soak-store, which stays at its name until that removal ends",
        ));
    }
    let superseded = earlier.as_ref().map_or("", |earlier| earlier.line.as_str());
    let keeping = format!("{}{superseded}", live.line);
    state::publish(dir, KEEPING, keeping.as_bytes()).map_err(failed)?;
    retired(dir, KEPT, (staged, earlier, marker), Some(&live), mounted)?;
    identified(dir, crate::soak::STORE_DIR, &live, mounted)?;
    state::aside(&store, &kept).map_err(failed)?;
    identified(dir, KEPT, &live, mounted)?;
    state::sync_directory(dir).map_err(failed)?;
    identified(dir, KEPT, &live, mounted)
}

/// [`redrawn`] treats a first-draw refusal with reason [`STATE_REFUSED`] as a terminal error.
pub(crate) const STATE_REFUSED: &str = "the store's opener refuses the state directory";

/// [`redrawn`] calls `reset` only where each first-draw refusal carries the reason [`MARKED`] or [`RECORDS_REFUSED`].
pub(crate) const MARKED: &str = "the retirement marker names the soak store";
pub(crate) const RECORDS_REFUSED: &str = "the store's records give no session";
pub(crate) const UNANSWERED: &str =
    "the draw failed with no refusal that the store's removal answers";

/// `redrawn` returns a successful first draw unchanged. On either draw, [`STATE_REFUSED`] takes precedence over every other refusal. On the first draw, the first refusal outside [`MARKED`] and [`RECORDS_REFUSED`] determines the error: `redrawn` returns its reason or [`UNANSWERED`] if the reason is missing. If the first draw contains refusals and all have reason [`MARKED`] or [`RECORDS_REFUSED`], `redrawn` calls `reset` once, propagates any reset error, and retries the draw once on reset success.
pub(crate) fn redrawn<T>(
    mut draw: impl FnMut() -> VecDeque<Result<T, Refused>>,
    reset: impl FnOnce() -> Result<(), String>,
) -> Result<VecDeque<Result<T, Refused>>, String> {
    fn reasons<T>(drawn: &VecDeque<Result<T, Refused>>) -> impl Iterator<Item = Option<&str>> {
        let refusals = drawn.iter().filter_map(|drawn| drawn.as_ref().err());
        refusals.map(|refused| refused.reason.as_deref())
    }
    let first = draw();
    if first.iter().all(Result::is_ok) {
        return Ok(first);
    }
    if reasons(&first).any(|reason| reason == Some(STATE_REFUSED)) {
        return Err(STATE_REFUSED.to_owned());
    }
    let answered = |reason: &Option<&str>| matches!(reason, Some(MARKED | RECORDS_REFUSED));
    if let Some(other) = reasons(&first).find(|reason| !answered(reason)) {
        return Err(other.unwrap_or(UNANSWERED).to_owned());
    }
    reset()?;
    let second = draw();
    if reasons(&second).any(|reason| reason == Some(STATE_REFUSED)) {
        return Err(STATE_REFUSED.to_owned());
    }
    match second.iter().all(Result::is_ok) {
        true => Ok(second),
        false => Err("the soak store refuses a session".to_owned()),
    }
}

/// `condemned` is a read-only check. It returns `Ok(true)` when the retirement marker in `dir` holds the identity of the directory at the live store's name: a removal that published its marker and ended ahead of the store's rename leaves that state. Before creating a store, admission calls [`condemned_at_draw`], which also removes a marker that names no directory.
#[cfg(test)]
pub(super) fn condemned(dir: &Path) -> Result<bool, Cut> {
    retirement_names(dir, crate::soak::STORE_DIR, &mount_root)
}

/// `condemned_at_draw` is [`condemned`] as a draw reads it. With no retirement marker it returns `Ok(false)` and reads no other entry. It refuses a marker that is a mount point ([`entry_admitted`]) ahead of the marker's line: a file bound over the marker covers the line that a removal published, and the draw acts on the line it reads. With a marker and an entry at the live name, it returns whether the marker names that directory, read through [`names`], and reads neither side name. With a marker and no entry at the live name, the draw makes the store there, and `condemned_at_draw` first reads the entries at the kept and the staging name, both of them whichever the marker names, and removes a retirement marker that names neither directory, through [`unmarked`]: the sync runs ahead of the unlink, so a crash between the two leaves no staging directory without its marker. It removes the marker from a private directory of this user alone ([`state_private`]), as every removal, keep and recovery of the store holds the state directory to that rule ahead of its first change. A removal that ended between the staging directory's removal and the marker's unlink leaves such a marker, and the store the draw makes can repeat the removed store's [`identity`]; with the marker standing, it would name that store and every later draw would be refused. A marker that names a standing directory stays: [`names`] holds that directory to the state directory's device and refuses a mount point, and the new store stands beside it on that device, so the two differ in their inode numbers.
///
/// The caller holds the owner lock of the state directory from this call's read of the marker through the store's making. `dir` is the path of the lock's descriptor of that directory: each step resolves `dir` again, and [`state_private`] reads the directory behind a link at its last component. For the directory's own path the caller uses [`condemned_at_named_draw`].
///
/// # Errors
///
/// A marker that is a mount point or whose mount state does not read, a marker that does not read, the refusal of [`names`] for the entry at the live name or, with no entry there, for the entry at the kept or the staging name, a state directory that is no private directory of this user where the marker is to be removed, and a failed sync or unlink of the marker's removal, where a sync that fails ahead of the unlink leaves the marker in place. The caller refuses the draw, so no store is made beside a marker whose reading is unknown.
pub(crate) fn condemned_at_draw(dir: &Path) -> Result<bool, Cut> {
    condemned_at_draw_with(dir, &mount_root)
}

/// `condemned_at_named_draw` is [`condemned_at_draw`] for the state directory's own path. It removes a marker behind [`state_owner`], which refuses a link at the last component of `dir`, where `condemned_at_draw` reads the directory behind the path of a held descriptor.
pub(crate) fn condemned_at_named_draw(dir: &Path) -> Result<bool, Cut> {
    condemned_at_draw_by(dir, &mount_root, state_owner)
}

pub(super) fn condemned_at_draw_with(dir: &Path, mounted: Mounted<'_>) -> Result<bool, Cut> {
    condemned_at_draw_by(dir, mounted, state_private)
}

fn condemned_at_draw_by(
    dir: &Path,
    mounted: Mounted<'_>,
    owner: fn(&Path) -> Result<u32, Cut>,
) -> Result<bool, Cut> {
    entry_admitted(dir, RETIRING, "the retirement marker", mounted)?;
    let Some(marker) = retirement(dir)? else {
        return Ok(false);
    };
    let live = (crate::soak::STORE_DIR, "soak-store");
    if let Some(named) = names(dir, live, &marker, mounted)? {
        return Ok(named);
    }
    let staged = format!("{}.removed", crate::soak::STORE_DIR);
    let kept = names(dir, (KEPT, "the kept soak-store"), &marker, mounted)?;
    let staged = names(dir, (&staged, "the removed soak-store"), &marker, mounted)?;
    if kept != Some(true) && staged != Some(true) {
        owner(dir)?;
        unmarked(dir, RETIRING)?;
    }
    Ok(false)
}

/// `retirement_names` returns true when the retirement marker in `dir` holds the identity of the directory at `name`, read as [`names`] reads it.
fn retirement_names(dir: &Path, name: &str, mounted: Mounted<'_>) -> Result<bool, Cut> {
    match retirement(dir)? {
        Some(marker) => {
            let named = names(dir, (name, "soak-store"), &marker, mounted)?;
            Ok(named == Some(true))
        }
        None => Ok(false),
    }
}

/// A `RETIRING` line contains the inode (`u64`), one space, the birth time (`u128`), and a newline. Both numbers use canonical unsigned decimal notation.
///
/// # Errors
///
/// `retirement` returns `Cut` on a read error or a record that [`identity_line`] refuses. Such a record leaves the store identity unresolved.
fn retirement(dir: &Path) -> Result<Option<String>, Cut> {
    let failed = |error: std::io::Error| Cut::new(format!("soak-store {:?}", error.kind()));
    match state::read(dir, RETIRING).map_err(failed)? {
        Some(marker) if !identity_line(&marker) => {
            Err(Cut::new("the retirement marker is not one identity line"))
        }
        marker => Ok(marker),
    }
}

fn identity_line(marker: &str) -> bool {
    let decimal = |field: &str| {
        let digits = !field.is_empty() && field.bytes().all(|byte| byte.is_ascii_digit());
        digits && (field == "0" || !field.starts_with('0'))
    };
    let fields = marker
        .strip_suffix('\n')
        .and_then(|line| line.split_once(' '));
    fields.is_some_and(|(inode, born)| {
        decimal(inode)
            && decimal(born)
            && inode.parse::<u64>().is_ok()
            && born.parse::<u128>().is_ok()
    })
}

/// `names` returns `Some(true)` when `marker` is the identity of the directory at `name` in `dir`, `Some(false)` for a directory of another identity there, and `None` where no entry stands there. The directory must stand on the device of `dir` and be no mount point: an [`identity`] line tells two directories apart on one device alone, and a mount at `name` covers the entry that the marker may name. A refusal of an entry that is no directory, that stands on another device or is a mount point names the entry as `what`; a read that fails reports `soak-store` with the error's kind.
///
/// # Errors
///
/// An entry at `name` that is no directory, that stands on another device or is a mount point, or whose device or mount state does not read. The caller then knows neither that the marker names the entry nor that it names no entry there.
fn names(
    dir: &Path,
    (name, what): (&str, &str),
    marker: &str,
    mounted: Mounted<'_>,
) -> Result<Option<bool>, Cut> {
    use std::os::unix::fs::MetadataExt;
    let failed = |error: std::io::Error| Cut::new(format!("soak-store {:?}", error.kind()));
    let Some(root) = held(&dir.join(name), what)? else {
        return Ok(None);
    };
    let (on, line) = identity(&root).map_err(failed)?;
    if on != std::fs::metadata(dir).map_err(failed)?.dev() {
        return Err(Cut::new(format!("{what} is on another device")));
    }
    admitted(&root, what, mounted)?;
    Ok(Some(line == marker))
}

/// `retire_marked` retires the admitted live store only when `RETIRING` holds its identity line. [`set_aside`] republishes the marker before moving the store to the staging name. If publication fails, the store retains its live name. After the rename, [`set_aside`] attempts to sync `dir` even if the staged entry fails its identity check. On mismatch, `RETIRING` stays published.
fn retire_marked(dir: &Path, mounted: Mounted<'_>, owner: u32) -> Result<(), Cut> {
    let Some(marker) = retirement(dir)? else {
        return Ok(());
    };
    let (_, live, _) = store_admitted(dir, crate::soak::STORE_DIR, mounted, owner)?;
    let Some(live) = live else {
        return Ok(());
    };
    if live.line != marker {
        return Ok(());
    }
    set_aside(dir, crate::soak::STORE_DIR, &live, mounted)?;
    emptied(dir, &live, mounted)
}

/// After zeroing, `drawn_behind_zero` returns the first draw if every session succeeds. `dir` is the state directory whose store supplies the sessions of `draw`. If the first draw contains refusals and all have reason [`MARKED`] or [`RECORDS_REFUSED`], `drawn_behind_zero` runs [`retire_marked`] followed by [`remove_store_owned`] on `dir`, behind [`state_owner`], which refuses a link at the last component of `dir`. If all succeed, `drawn_behind_zero` retries `draw` once. Any other first-draw refusal, a cleanup failure or a second refusal yields `Err(Cut)`.
pub(crate) fn drawn_behind_zero<T>(
    dir: &Path,
    draw: impl FnMut() -> VecDeque<Result<T, Refused>>,
) -> Result<VecDeque<Result<T, Refused>>, Cut> {
    redrawn_behind_removal(dir, state_owner, draw)
}

/// `drawn_behind_held_zero` is [`drawn_behind_zero`] for `held`, the path of a descriptor its caller holds on the state directory. That path is a link to the directory, so the removal reads the directory behind it through [`state_private`], and every name of the removal resolves in the held directory, whatever the directory's own name holds by then.
pub(crate) fn drawn_behind_held_zero<T>(
    held: &Path,
    draw: impl FnMut() -> VecDeque<Result<T, Refused>>,
) -> Result<VecDeque<Result<T, Refused>>, Cut> {
    redrawn_behind_removal(held, state_private, draw)
}

fn redrawn_behind_removal<T>(
    dir: &Path,
    owner: fn(&Path) -> Result<u32, Cut>,
    draw: impl FnMut() -> VecDeque<Result<T, Refused>>,
) -> Result<VecDeque<Result<T, Refused>>, Cut> {
    let retire = || {
        let retired = owner(dir).and_then(|owner| {
            retire_marked(dir, &mount_root, owner)?;
            remove_store_owned(dir, &mount_root, owner)
        });
        retired.map_err(|cut| cut.what)
    };
    redrawn(draw, retire).map_err(Cut::new)
}

pub(crate) fn store_absent(dir: &Path) -> Result<bool, Cut> {
    present(&dir.join(crate::soak::STORE_DIR)).map(|standing| !standing)
}

#[cfg(test)]
pub(crate) fn settle_store(dir: &Path, aside_now: bool) -> Result<(), Cut> {
    match aside_now && present(&dir.join(KEPT))? {
        true => remove_kept_store(dir),
        false => Ok(()),
    }
}

pub(crate) fn recover_store(dir: &Path) -> Result<(), Cut> {
    recover_store_with(dir, &mount_root)
}

/// The caller supplies `held` as the path to an open descriptor for the state directory.
pub(crate) fn recover_held_store(held: &Path) -> Result<(), Cut> {
    recover_store_by(held, &mount_root, state_private)
}

/// `recover_store_with` puts the store at the kept name back at the live name and removes the keep marker. The live entry passes [`store_admitted`] and the kept entry [`kept_admitted`] before either changes, so a refusal of the admission leaves every entry as it stood. The install calls [`identified`] on the kept name before its rename, and on the live name after the rename and again after the directory sync behind the rename, each against the kept store the admission opened. A refusal of the first check returns its `Cut` ahead of the rename. On a refusal of either check at the live name, the install renames the entry at the live name back to the kept name through [`state::aside`], syncs the state directory and returns that `Cut`; a failure of the rename back or of the sync adds its error to the `Cut`, and a failed rename back leaves the refused entry at the live name. Each refusal leaves the keep marker and the replaced store's records in place. Where the `Cut` is the mismatch of [`identified`] alone, the kept name holds another writer's entry and the kept store stands where that writer moved it; [`kept_admitted`] refuses that entry while its identity differs from both lines of the keep marker. Where the `Cut` is another refusal of [`identified`] alone, the rename back returned what stood at the live name: an entry that is no directory, which [`kept_admitted`] refuses, or the kept store itself where it read as a mount point or its mount state did not read. An absent entry at the live name fails the rename back with `NotFound`. The records of the store it replaces, the live store or with none standing a staged store whose identity differs from both lines of the keep marker, stand until the kept store stands at the live name and the state directory is synced. An I/O failure behind the admission and up to the install's directory sync leaves the kept store at the kept or the live name and the replaced store at the live or the staging name, where it holds every record under the keep marker. Behind that sync [`emptied`] unlinks the replaced store's records, and a failure there returns with the keep marker in place. A call that finds the keep marker with no entry at the kept name removes the marker, behind a sync of the state directory and the end of a staged retirement, in three states: no store is staged, a line of the keep marker names the staged store, or the marker's first line names the entry at the live name. In every other state it returns [`UNINSTALLED`] with every entry as it stood. When [`kept_admitted`] sets `superseded` to `true`, the call retires the entry at `KEPT` and then removes the keep marker. A kept store that the keep marker's second line or the retirement marker names is retired in place of the install, with the live entry unchanged; where the retirement marker names the live store beside such a kept store, `recover_store_with` returns `Ok` with every entry as it stood.
///
/// When the keep marker's first line names the live store and neither line names the staged store, recovery calls [`identified`] on the live name before and after the directory sync for the install rename. If either check fails, recovery renames the entry at the live name to the kept name and preserves the staged store's records and both markers.
pub(super) fn recover_store_with(dir: &Path, mounted: Mounted<'_>) -> Result<(), Cut> {
    recover_store_by(dir, mounted, state_owner)
}

fn recover_store_by(
    dir: &Path,
    mounted: Mounted<'_>,
    owner: fn(&Path) -> Result<u32, Cut>,
) -> Result<(), Cut> {
    let failed = |error: std::io::Error| Cut::new(format!("soak-store {:?}", error.kind()));
    let (store, kept) = (dir.join(crate::soak::STORE_DIR), dir.join(KEPT));
    if !present(&kept)? && !present(&dir.join(KEEPING))? {
        return Ok(());
    }
    let owner = owner(dir)?;
    let (staged, live, marker) = store_admitted(dir, crate::soak::STORE_DIR, mounted, owner)?;
    let (found, superseded) = kept_admitted(dir, mounted, owner)?;
    // The kept and live identity checks share one retirement marker value read after both admissions.
    let retiring = retirement(dir)?;
    let named = |store: &Option<Store>| {
        let line = store.as_ref().map(|store| store.line.as_str());
        line.is_some() && line == retiring.as_deref()
    };
    // The entry at `KEPT` is retired and never installed in two states: the keep marker's second line identifies it as the previous kept store, which the cut keep was retiring, or the retirement marker names it, which a retirement of the kept store published ahead of the rename it did not reach.
    if superseded || named(&found.1) {
        if named(&live) {
            // The one retirement marker names the live store, whose removal the tenure's zeroing ends; the previous kept store and the keep marker stand until the recovery behind that removal.
            return Ok(());
        }
        retired(dir, KEPT, found, live.as_ref(), mounted)?;
        return unmarked(dir, KEEPING);
    }
    let (_, replacement, _) = found;
    let settled = |replacement: &Store| {
        let installed = || identified(dir, crate::soak::STORE_DIR, replacement, mounted);
        let cut = match installed() {
            Ok(()) => {
                state::sync_directory(dir).map_err(failed)?;
                match installed() {
                    Ok(()) => return Ok(()),
                    Err(cut) => cut,
                }
            }
            Err(cut) => cut,
        };
        // If rollback or directory sync fails, the `Cut` reports both the identification error and the recovery error.
        let back = state::aside(&store, &kept).and_then(|()| state::sync_directory(dir));
        Err(match back {
            Ok(()) => cut,
            Err(error) => Cut::new(format!("{}; {}", cut.what, failed(error).what)),
        })
    };
    let install = |replacement: &Store| {
        identified(dir, KEPT, replacement, mounted)?;
        state::aside(&kept, &store).map_err(failed)?;
        settled(replacement)
    };
    match (replacement, live) {
        (None, live) => {
            // A staged identity that differs from both marker lines identifies the displaced live store. Recovery preserves its records until the live identity matches the marker's first line.
            let keep = keeping(dir)?.unwrap_or_default();
            let (moved, earlier) = keep_lines(&keep);
            // Recovery preserves a retirement marker that holds the admitted live store's identity line.
            let leftover = marker && !named(&live);
            let installed = live.as_ref().filter(|live| live.line == moved);
            let replaced = |staged: &Store| staged.line != moved && staged.line != earlier;
            match (staged, installed) {
                (Some(staged), None) if replaced(&staged) => return Err(Cut::new(UNINSTALLED)),
                (Some(staged), Some(installed)) if replaced(&staged) => {
                    settled(installed)?;
                    emptied(dir, &staged, mounted)?
                }
                (staged, _) => resumed(dir, staged, leftover, mounted)?,
            }
        }
        (Some(replacement), Some(live)) => {
            resumed(dir, staged, marker, mounted)?;
            set_aside(dir, crate::soak::STORE_DIR, &live, mounted)?;
            install(&replacement)?;
            emptied(dir, &live, mounted)?;
        }
        (Some(replacement), None) => {
            install(&replacement)?;
            resumed(dir, staged, marker, mounted)?;
        }
    }
    unmarked(dir, KEEPING)
}
