//! A simulated device and an attached volume for storage tests: a small buffer arena, a volume over a seeded simulated disk, and helpers that stream a record through `receive`, drive writes to their terminals, place a record on the device directly and read an object back through `Volume::read`.

#[cfg(test)]
use std::ops::Range;

#[cfg(test)]
use super::allocation::AllocationId;
#[cfg(test)]
use super::budget::WorkBudget;
#[cfg(test)]
use super::device::Operation;
use super::device::identify_fixture::{EBS, Fields, facts_sized};
#[cfg(test)]
use super::device::sim::{
    Media, Mode, SimConfig, SimControl, SimDisk, StatusForm, media, sim_attached,
};
use super::device::{AttachFacts, BlockWrite, TransferLimits};
#[cfg(test)]
use super::device::{BufferArena, BufferConfig, IO_UNIT, PoolKind, PoolSpec};
#[cfg(test)]
use super::extent::ExtentLocator;
#[cfg(test)]
use super::lease::ExtentLease;
#[cfg(test)]
use super::ledger::EngineBudget;
#[cfg(test)]
use super::os::HugepageSize;
#[cfg(test)]
use super::owner::Storage;
#[cfg(test)]
use super::placement::NodeMask;
#[cfg(test)]
use super::portable::PhysicalClock;
#[cfg(test)]
use super::portable::scripted::ScriptedClock;
#[cfg(test)]
use super::record::{Crc32c, ExtentPosition, RecordIdentity, encode_header};
#[cfg(test)]
use super::recovery::MetadataOutcome;
#[cfg(test)]
use super::test_platform::TestPlatform;
#[cfg(test)]
use super::volume::{ReadEvent, ReadOp};
#[cfg(test)]
use super::volume::{ReadStatus, TickConfig, VerifiedReadInfo, Volume};
#[cfg(test)]
use super::writable::WritableFill;
#[cfg(test)]
use crate::sim::round::{Act, Actor, round};

/// The session of the first fixture authority a thread draws after its sequence starts or restarts; each later
/// fixture authority on the thread holds a higher session, which a test reads from its volume's `session()`.
#[cfg(test)]
pub(crate) const SESSION: u64 = (1 << 32) | 2;

#[cfg(test)]
pub(crate) fn fixture_format(drawn: &mut [u8; 16]) -> Result<(), crate::entropy::EntropyError> {
    *drawn = [
        0, 0, 0, 0, 0, 0, 0, 0, 0xF1, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8,
    ];
    Ok(())
}

/// Receive-write and read-response buffer length.
#[cfg(test)]
pub(crate) const BUFFER: u32 = 16384;
/// Command table depth.
#[cfg(test)]
pub(crate) const DEPTH: u16 = 8;

#[cfg(test)]
pub(crate) const TICK: TickConfig = TickConfig {
    submit_burst: 8,
    terminal_burst: 8,
    validate_bytes: 1 << 20,
};

#[cfg(test)]
pub(crate) type TestVolume<'s, 'a> = Volume<'s, 'a, TestPlatform, SimDisk>;

/// The command allowance exceeds the budget required by each fixture write.
#[cfg(test)]
pub(crate) fn ample_io() -> WorkBudget {
    WorkBudget::with_io(0, usize::MAX, usize::MAX)
}

/// An arena of `read` read-response and `receive` receive-write buffers of [`BUFFER`] bytes.
#[cfg(test)]
pub(crate) fn arena_with(read: u32, receive: u32) -> BufferArena<TestPlatform> {
    arena_sized(read, BUFFER, receive)
}

/// An arena of `read` read-response buffers of `read_len` bytes, `receive` receive-write buffers of [`BUFFER`] bytes and one maintenance buffer of [`maintenance_len`] bytes.
#[cfg(test)]
pub(crate) fn arena_sized(read: u32, read_len: u32, receive: u32) -> BufferArena<TestPlatform> {
    arena_sized_on(TestPlatform::heap(4096), read, read_len, receive)
}

#[cfg(test)]
pub(crate) fn arena_classed(
    receive: (u32, u32),
    (count, buffer_len): (u32, u32),
) -> BufferArena<TestPlatform> {
    let mut pools = specs_with((8, BUFFER), receive, maintenance_len(), 0);
    pools.push(PoolSpec {
        kind: PoolKind::ReceiveSmall,
        count,
        buffer_len,
    });
    arena_of(TestPlatform::heap(4096), &pools)
}

/// [`arena_sized`] uses the test heap; this variant uses the supplied `platform`.
#[cfg(test)]
pub(crate) fn arena_sized_on<P: super::os::Platform>(
    platform: P,
    read: u32,
    read_len: u32,
    receive: u32,
) -> BufferArena<P> {
    pools_on(
        platform,
        (read, read_len),
        (receive, BUFFER),
        maintenance_len(),
    )
}

/// An arena of four read-response and four receive-write buffers of
/// `max(BUFFER, chunk_len)` bytes and one 4096-byte maintenance buffer. A
/// volume whose records chunk every `chunk_len` bytes passes attach's
/// buffer-divisibility check when `chunk_len` divides [`BUFFER`] or
/// exceeds it, so each receive-write buffer holds whole chunks.
#[cfg(test)]
pub(crate) fn arena_for_chunk(chunk_len: u32) -> BufferArena<TestPlatform> {
    let len = BUFFER.max(chunk_len);
    pools_on(TestPlatform::heap(4096), (4, len), (4, len), 4096)
}

#[cfg(test)]
pub(crate) fn pools_on<P: super::os::Platform>(
    platform: P,
    read: (u32, u32),
    receive: (u32, u32),
    maintenance_len: u32,
) -> BufferArena<P> {
    pools_with(platform, read, receive, maintenance_len, 0)
}

#[cfg(test)]
thread_local! {
    pub(crate) static MAINTENANCE_LEN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    pub(crate) static MAINTENANCE_COUNT: std::cell::Cell<u32> = const { std::cell::Cell::new(1) };
    /// A nonzero `LONG_WRITE` is the long-write limit in bytes of each device `attach_granted` builds.
    pub(crate) static LONG_WRITE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// A nonzero `LONG_READ` is the long-read limit in bytes of each device `attach_granted` builds.
    pub(crate) static LONG_READ: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    pub(crate) static TABLE: std::cell::Cell<Option<u16>> = const { std::cell::Cell::new(None) };
    pub(crate) static RECOVERY_ROOM: std::cell::Cell<usize> = const { std::cell::Cell::new(1) };
}

#[cfg(test)]
pub(crate) fn pools_with<P: super::os::Platform>(
    platform: P,
    read: (u32, u32),
    receive: (u32, u32),
    maintenance_len: u32,
    reservation: u32,
) -> BufferArena<P> {
    let pools = specs_with(read, receive, maintenance_len, reservation);
    arena_of(platform, &pools)
}

#[cfg(test)]
pub(crate) fn pools_maintained<P: super::os::Platform>(
    platform: P,
    read: (u32, u32),
    receive: (u32, u32),
    maintenance: (u32, u32),
    reservation: u32,
) -> BufferArena<P> {
    arena_of(
        platform,
        &pool_specs(read, receive, maintenance, reservation),
    )
}

#[cfg(test)]
pub(crate) fn arena_of<P: super::os::Platform>(platform: P, pools: &[PoolSpec]) -> BufferArena<P> {
    let validated = buffer_config(pools).validate().expect("valid");
    BufferArena::initialize(&validated, platform, &mut EngineBudget::new(usize::MAX))
        .expect("arena")
}

#[cfg(test)]
pub(crate) fn specs_with(
    read: (u32, u32),
    receive: (u32, u32),
    maintenance_len: u32,
    reservation: u32,
) -> Vec<PoolSpec> {
    let maintenance_len = maintenance_len.max(MAINTENANCE_LEN.with(std::cell::Cell::get));
    let maintenance = (MAINTENANCE_COUNT.get(), maintenance_len);
    pool_specs(read, receive, maintenance, reservation)
}

#[cfg(test)]
pub(crate) fn buffer_config(pools: &[PoolSpec]) -> BufferConfig<'_> {
    BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).expect("node 0"),
        pools,
    }
}

#[cfg(test)]
fn pool_specs(
    (read, read_len): (u32, u32),
    (receive, receive_len): (u32, u32),
    (maintenance, maintenance_len): (u32, u32),
    reservation: u32,
) -> Vec<PoolSpec> {
    let mut pools = vec![
        PoolSpec {
            kind: PoolKind::ReadResponse,
            count: read,
            buffer_len: read_len,
        },
        PoolSpec {
            kind: PoolKind::ReceiveWrite,
            count: receive,
            buffer_len: receive_len,
        },
        PoolSpec {
            kind: PoolKind::Maintenance,
            count: maintenance,
            buffer_len: maintenance_len,
        },
    ];
    if reservation > 0 {
        pools.push(PoolSpec {
            kind: PoolKind::Reservation,
            count: reservation,
            buffer_len: 4096,
        });
    }
    pools
}

#[cfg(test)]
pub(crate) fn arena() -> BufferArena<TestPlatform> {
    arena_with(4, 4)
}

/// A simulated disk of 4 MiB over fresh media whose maximum transfer is `max_transfer`, reporting [`facts`].
#[cfg(test)]
pub(crate) fn device_with(seed: u64, max_transfer: u32) -> (SimDisk, SimControl) {
    attached(config(seed, max_transfer))
}

/// A simulated disk built from `config` over fresh media, reporting the [`facts_for`] its capacity and largest transfer.
#[cfg(test)]
pub(crate) fn attached(config: SimConfig) -> (SimDisk, SimControl) {
    let facts = facts_for(config.capacity, config.max_transfer);
    sim_attached(config, media(config.capacity), facts)
}

/// [`facts_for`] a device of [`MEDIA`] bytes.
#[cfg(test)]
pub(crate) fn facts(max_transfer: u32) -> AttachFacts {
    facts_for(MEDIA, max_transfer)
}

/// The attach facts of a `capacity`-byte device with 512-byte sectors, a device-wide atomic unit of [`unit`] bytes and a `max_transfer`-byte command limit.
pub(crate) fn facts_for(capacity: u64, max_transfer: u32) -> AttachFacts {
    facts_modelled(EBS.model, capacity, max_transfer)
}

pub(crate) fn facts_modelled(model: &'static str, capacity: u64, max_transfer: u32) -> AttachFacts {
    let one_block = ONE_BLOCK.get();
    let awupf = match one_block {
        Some(_) => 0,
        None => u16::try_from(unit() / 512 - 1).expect("a unit of at most BUFFER bytes"),
    };
    let fields = Fields {
        model,
        awupf,
        nsfeat: 0,
        nawupf: 0,
        nabo: 0,
        nabspf: 0,
        vendor: (one_block.is_none() && !unit().is_power_of_two()).then_some((awupf, 2, 0)),
        limits: TransferLimits {
            namespace_max: max_transfer,
            boundary: 0,
            command: max_transfer,
        },
        ..EBS
    };
    let mut facts = AttachFacts {
        block_write: block_write(),
        ..facts_sized(fields, capacity / 512)
    };
    if let Some(kind) = KIND.get() {
        kind(&mut facts);
    }
    facts
}

thread_local! {
    static ONE_BLOCK: std::cell::Cell<Option<BlockWrite>> = const { std::cell::Cell::new(None) };
}

/// While the calling thread holds `OneBlock`, [`facts_for`] reports AWUPF 0 (one 512-byte block), with the held
/// verdict as the facts' `block_write`; dropping the guard, on return or unwind, returns the thread to its [`unit`]
/// and the `Atomic` verdict.
#[must_use = "the facts return to the thread's unit once the guard drops"]
#[cfg(test)]
pub(crate) struct OneBlock(std::marker::PhantomData<*const ()>);

#[cfg(test)]
impl OneBlock {
    pub(crate) fn hold(block_write: BlockWrite) -> Self {
        assert_eq!(ONE_BLOCK.get(), None, "the one-block facts are held once");
        ONE_BLOCK.set(Some(block_write));
        Self(std::marker::PhantomData)
    }
}

#[cfg(test)]
impl Drop for OneBlock {
    fn drop(&mut self) {
        ONE_BLOCK.set(None);
    }
}

/// Runs each named case of a module once more, in a module `sealed`, over a device whose atomic unit is one 512-byte
/// block, as a local NVMe drive reports it.
#[cfg(test)]
macro_rules! sealed_too {
    ($($case:ident),+ $(,)?) => {
        $(
            #[test]
            fn $case() {
                use crate::storage::{device::BlockWrite, volume_fixture::OneBlock};
                let _form = OneBlock::hold(BlockWrite::Sealed);
                super::$case();
            }
        )+
    };
}
#[cfg(test)]
pub(crate) use sealed_too;

/// The block form of the calling thread's device, which [`facts_for`] reports: the held [`OneBlock`]'s verdict, or
/// `Atomic` while the thread holds none.
pub(crate) fn block_write() -> BlockWrite {
    ONE_BLOCK.get().unwrap_or(BlockWrite::Atomic)
}

thread_local! {
    static KIND: std::cell::Cell<Option<fn(&mut AttachFacts)>> = const { std::cell::Cell::new(None) };
}

#[must_use = "the facts return to the kind `ebs` once the guard drops"]
#[cfg(test)]
pub(crate) struct OfKind(std::marker::PhantomData<*const ()>);

#[cfg(test)]
impl OfKind {
    pub(crate) fn hold(kind: fn(&mut AttachFacts)) -> Self {
        assert!(KIND.get().is_none(), "the facts' kind is held once");
        KIND.set(Some(kind));
        Self(std::marker::PhantomData)
    }
}

#[cfg(test)]
impl Drop for OfKind {
    fn drop(&mut self) {
        KIND.set(None);
    }
}

#[cfg(test)]
thread_local! {
    static LENGTH: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

#[must_use = "the rate follows the device's own length once the guard drops"]
#[cfg(test)]
pub(crate) struct RateOf(std::marker::PhantomData<*const ()>);

#[cfg(test)]
impl RateOf {
    pub(crate) fn hold(length: u64) -> Self {
        assert_eq!(LENGTH.get(), None, "the length is held once");
        LENGTH.set(Some(length));
        Self(std::marker::PhantomData)
    }

    pub(crate) fn length(device: u64) -> u64 {
        LENGTH.get().unwrap_or(device)
    }
}

#[cfg(test)]
impl Drop for RateOf {
    fn drop(&mut self) {
        LENGTH.set(None);
    }
}

thread_local! {
    /// The device unit a [`Unit`] guard holds on the calling thread, in bytes; `None` while no guard is held.
    static UNIT: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

/// A guard over the calling thread's device unit: [`Unit::hold`] sets the unit [`unit`] returns, and dropping the
/// guard, on return or unwind, returns the thread to the 4096-byte default.
#[must_use = "the unit returns to 4096 once the guard drops"]
#[cfg(test)]
pub(crate) struct Unit(std::marker::PhantomData<*const ()>);

#[cfg(test)]
impl Unit {
    /// Sets the calling thread's device unit to `bytes`, a multiple of 4096 from 4096 to [`BUFFER`]. When
    /// `ONE_BLOCK.get()` is `None` and `bytes` is not a power of two, [`facts_for`] sets `vendor` to
    /// `Some((awupf, 2, 0))`.
    ///
    /// # Panics
    ///
    /// When `bytes` is outside that range, or when the thread already holds a guard, whatever its unit.
    pub(crate) fn hold(bytes: u32) -> Self {
        assert!(bytes.is_multiple_of(4096) && (4096..=BUFFER).contains(&bytes));
        assert_eq!(UNIT.get(), None, "the device unit is held once");
        UNIT.set(Some(bytes));
        Self(std::marker::PhantomData)
    }
}

#[cfg(test)]
impl Drop for Unit {
    fn drop(&mut self) {
        UNIT.set(None);
    }
}

/// The calling thread's device unit in bytes, which [`facts_for`] reports as the atomic unit: the held [`Unit`]'s,
/// or 4096 while the thread holds none.
pub(crate) fn unit() -> u32 {
    UNIT.get().unwrap_or(4096)
}

/// Returns [`unit`] rounded up to a power of two, the length of the maintenance buffers the fixture arenas hold. A
/// buffer pool admits a power-of-two length, and a buffer of this length holds one block of the unit.
#[cfg(test)]
pub(crate) fn maintenance_len() -> u32 {
    unit().next_power_of_two()
}

/// Polls `volume`, over a driver whose commands progress on its own polls, until both RESET roots are persisted, formatting a volume whose root slots both decode invalid.
///
/// # Panics
///
/// When the bootstrap refuses or stays unfinished for `polls` polls.
#[cfg(test)]
pub(crate) fn open_polled<P: super::os::Platform, D: super::device::Disk>(
    volume: &mut Volume<'_, '_, P, D>,
    polls: usize,
) {
    let mut out = Vec::with_capacity(16);
    open_stepping(
        volume,
        |ticks| ticks < polls,
        |volume| {
            let _ = volume.poll_storage(0, &mut out);
            out.clear();
        },
    );
}

/// [`open_polled`] with the device advanced by `step` after each bootstrap tick, while `more`, given the ticks so
/// far, allows another tick.
///
/// # Panics
///
/// If the bootstrap refuses, or `more(ticks)` returns `false` before this function observes
/// `MetadataOutcome::Open`.
#[cfg(test)]
pub(crate) fn open_stepping<'s, 'a, P: super::os::Platform, D: super::device::Disk>(
    volume: &mut Volume<'s, 'a, P, D>,
    mut more: impl FnMut(usize) -> bool,
    mut step: impl FnMut(&mut Volume<'s, 'a, P, D>),
) {
    let mut ticks = 0;
    loop {
        match volume.metadata_outcome() {
            MetadataOutcome::Open => {
                let feed = volume.storage().feed;
                let begun = volume.begin_replay(feed, 0);
                assert_eq!(
                    volume.readiness(),
                    super::readiness::State::Live,
                    "{begun:?}"
                );
                return;
            }
            MetadataOutcome::Unformatted => volume.format().expect("a disposable volume formats"),
            MetadataOutcome::Bootstrapping => {}
            outcome => panic!("the bootstrap ended {outcome:?}"),
        }
        assert!(
            more(ticks),
            "the bootstrap stayed unfinished for {ticks} polls"
        );
        step(volume);
        ticks += 1;
    }
}

#[cfg(test)]
pub(crate) fn close_and_release<'s, 'a, P: super::os::Platform, D: super::device::Disk>(
    mut volume: Volume<'s, 'a, P, D>,
    mut more: impl FnMut(usize) -> bool,
    mut step: impl FnMut(&mut Volume<'s, 'a, P, D>),
) -> (super::Quiesced, D) {
    let mut ticks = 0;
    let quiesced = loop {
        if let super::QuiesceProgress::Quiesced(quiesced) = volume.close() {
            break quiesced;
        }
        assert!(
            more(ticks),
            "the volume stayed unquiesced for {ticks} polls"
        );
        step(&mut volume);
        ticks += 1;
    };
    let (_proof, disk) = volume
        .release_driver()
        .map_err(|_| "quiesced")
        .expect("released");
    (quiesced, disk)
}

/// Tests use [`JUMP`] to schedule a clock change between readings.
#[cfg(test)]
pub(crate) struct ServingTime(pub(crate) std::rc::Rc<std::cell::Cell<u64>>);

thread_local! {
    /// `Some((reads, to))` makes [`ServingTime`] set its clock to `to` on reading `reads + 1`.
    pub(crate) static JUMP: std::cell::Cell<Option<(u32, u64)>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
impl super::ServingClock for ServingTime {
    fn now_us(&self) -> Option<u64> {
        match JUMP.get() {
            Some((0, to)) => {
                JUMP.set(None);
                self.0.set(to);
            }
            Some((reads, to)) => JUMP.set(Some((reads - 1, to))),
            None => {}
        }
        Some(self.0.get())
    }
}

/// Ticks `volume`'s bootstrap until both RESET roots are persisted, formatting the media when both root slots decode invalid, then rebases `control` so its counts, log and capture start after the bootstrap.
///
/// # Panics
///
/// `bootstrap` checks the outcome once more after the final round. It panics if the bootstrap refuses or remains unfinished after 64 rounds plus two rounds per metadata unit in the prefix.
#[cfg(test)]
pub(crate) fn bootstrap(volume: &mut TestVolume<'_, '_>, control: &SimControl) {
    let mut out = Vec::with_capacity(16);
    let prefix = volume
        .storage()
        .pool()
        .descriptor()
        .geometry
        .metadata_units();
    let rounds = u64::from(ROUNDS) + 2 * prefix;
    for round in 0..=rounds {
        match volume.metadata_outcome() {
            MetadataOutcome::Open => {
                let feed = volume.storage().feed;
                let begun = volume.begin_replay(feed, 0);
                assert_eq!(
                    volume.readiness(),
                    super::readiness::State::Live,
                    "{begun:?}"
                );
                control.rebase();
                return;
            }
            MetadataOutcome::Unformatted => volume
                .format_from(fixture_format)
                .expect("fresh media formats"),
            MetadataOutcome::Bootstrapping => {}
            outcome => panic!("the bootstrap ended {outcome:?}\n{}", control.describe()),
        }
        if round == rounds {
            break;
        }
        // Outside the controller's rounds, so a test's generated schedule orders the same rounds with or without the bootstrap before them.
        control.tick(64);
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
    }
    panic!("the bootstrap never opened\n{}", control.describe());
}

/// The device rounds a bootstrap or a probe ticks before it reports an unfinished attach.
#[cfg(test)]
const ROUNDS: u32 = 64;

#[cfg(test)]
pub(crate) fn config_for(seed: u64) -> SimConfig {
    config(seed, BUFFER)
}

#[cfg(test)]
fn config(seed: u64, max_transfer: u32) -> SimConfig {
    SimConfig {
        seed,
        capacity: MEDIA,
        queue_depth: u32::from(DEPTH),
        max_transfer,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: crate::storage::device::sim::SCRIPT,
    }
}

/// Bytes of a fixture device's media.
#[cfg(test)]
pub(crate) const MEDIA: u64 = 1 << 22;

/// In the seeded warm fixture, both root slots begin with root magic, and every delta-region unit begins with record magic.
#[cfg(test)]
pub(crate) fn seeded_media(seed: u64) -> Media {
    use super::recovery::unwritten_tests::{led_root, led_unit, seed as fill};
    use super::warm_sim::{block_unit, prefix, region};
    let store = media(MEDIA);
    let mut words = super::seeded::SplitMix64::new(seed);
    let roots = super::recovery::Layout {
        unit: IO_UNIT as u32,
        metadata_units: prefix(),
    };
    let mut bytes = store.borrow_mut();
    fill(&mut words, &mut bytes[..]);
    for slot in 0..2 {
        bytes[slot * IO_UNIT..(slot + 1) * IO_UNIT].copy_from_slice(&led_root(&mut words, roots));
    }
    for lsn in 0..region() {
        let at = block_unit(lsn) as usize * IO_UNIT;
        bytes[at..at + IO_UNIT].copy_from_slice(&led_unit(&mut words)[..]);
    }
    drop(bytes);
    store
}

/// Attaches `storage`'s volume over a fresh simulated disk.
#[cfg(test)]
pub(crate) fn attach<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
) -> (TestVolume<'s, 'a>, SimControl) {
    attach_with(storage, arena, BUFFER)
}

#[cfg(test)]
pub(crate) fn attach_with<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    max_transfer: u32,
) -> (TestVolume<'s, 'a>, SimControl) {
    let (disk, control) = device_with(7, max_transfer);
    let clocked = (ScriptedClock::trusted(), record_backed(storage));
    let volume = attach_clocked(storage, arena, disk, &control, clocked, DEPTH);
    (volume, control)
}

/// Attaches `storage`'s volume over a fresh simulated disk of queue depth `depth` and largest transfer `max_transfer`, with a command table of the same depth and tick bursts of that depth, and bootstraps it, or returns attach's refusal.
#[cfg(test)]
pub(crate) fn attach_shaped<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    depth: u16,
    max_transfer: u32,
) -> Result<(TestVolume<'s, 'a>, SimControl), super::volume::AttachError> {
    attach_sized(storage, arena, depth, max_transfer, MEDIA)
}

/// [`attach_shaped`] over a simulated disk of `capacity` bytes.
#[cfg(test)]
pub(crate) fn attach_sized<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    depth: u16,
    max_transfer: u32,
    capacity: u64,
) -> Result<(TestVolume<'s, 'a>, SimControl), super::volume::AttachError> {
    let (disk, control) = sim_attached(
        SimConfig {
            queue_depth: u32::from(depth),
            capacity,
            ..config(7, max_transfer)
        },
        media(capacity),
        facts_for(capacity, max_transfer),
    );
    let tick = TickConfig {
        submit_burst: u32::from(depth),
        terminal_burst: u32::from(depth),
        ..TICK
    };
    let mut budget = EngineBudget::new(1 << 25);
    let mut volume = Volume::attach(
        storage,
        arena,
        disk,
        ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture(),
        depth,
        tick,
        &mut budget,
    )
    .map_err(|(error, _)| error)?;
    bootstrap(&mut volume, &control);
    Ok((volume, control))
}

/// Attaches `storage`'s volume over `store` on a simulated disk under [`record_backed`]'s authority, unbootstrapped, or
/// returns attach's refusal.
#[cfg(test)]
pub(crate) fn attach_over<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    store: &Media,
) -> Result<(TestVolume<'s, 'a>, SimControl), super::volume::AttachError> {
    attach_under(storage, arena, store, record_backed(storage))
}

/// Attaches `storage`'s volume over `store` on a simulated disk under `authority`, unbootstrapped, with a 32 MiB engine
/// budget, or returns attach's refusal.
#[cfg(test)]
pub(crate) fn attach_under<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    store: &Media,
    authority: crate::storage::ServingAuthority,
) -> Result<(TestVolume<'s, 'a>, SimControl), super::volume::AttachError> {
    attach_under_clock(storage, arena, store, authority, ScriptedClock::trusted())
}

/// [`attach_under`] whose volume reads `clock`.
#[cfg(test)]
pub(crate) fn attach_under_clock<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    store: &Media,
    authority: crate::storage::ServingAuthority,
    clock: Box<dyn PhysicalClock>,
) -> Result<(TestVolume<'s, 'a>, SimControl), super::volume::AttachError> {
    attach_granted(storage, arena, store, (authority, clock), BUFFER)
}

#[cfg(test)]
pub(crate) fn attach_granted<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    store: &Media,
    (authority, clock): (crate::storage::ServingAuthority, Box<dyn PhysicalClock>),
    granted: u32,
) -> Result<(TestVolume<'s, 'a>, SimControl), super::volume::AttachError> {
    let depth = TABLE.get().unwrap_or(DEPTH);
    let config = SimConfig {
        queue_depth: u32::from(depth),
        ..config(7, granted)
    };
    let (disk, control) = sim_attached(config, std::rc::Rc::clone(store), facts(granted));
    if LONG_WRITE.get() > 0 {
        control.set_long_write(LONG_WRITE.get());
    }
    if LONG_READ.get() > 0 {
        control.set_long_read(LONG_READ.get());
    }
    let volume = Volume::attach(
        storage,
        arena,
        disk,
        clock,
        authority,
        depth,
        TICK,
        &mut EngineBudget::new(1 << 25),
    )
    .map_err(|(error, _)| error)?;
    Ok((volume, control))
}

/// What a probe attach saw: its first outcome other than `Bootstrapping`, its last outcome, and one entry for each
/// write its own device executed over either root block, in execution order.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg(test)]
pub(crate) struct Probe {
    pub first: MetadataOutcome,
    pub last: MetadataOutcome,
    /// The generation a write of one whole root block at its slot's start decodes to; `None` for a root write that
    /// covers part of a block or does not decode.
    pub root_writes: Vec<Option<u64>>,
}

/// Attaches `storage`'s volume over `store` under the fixture authority of `session`, arms
/// [`Plant::GenerationReuse`](super::volume::Plant::GenerationReuse) for the probing loop when `reissue` holds, and
/// ticks the probe's own device for at most 64 rounds, reading the outcome before each round and once after the last.
/// When the first outcome other than `Bootstrapping` is `Unformatted`, the probe calls
/// `volume.format_from(fixture_format)` and ticks on, and a refused format returns its outcome as the last; a probe
/// that runs out of rounds returns `Bootstrapping` for the outcome it did not reach. The probe's device records every
/// write it executes from the attach on, and [`Probe::root_writes`] decodes those over the root blocks at the
/// thread's [`unit`]. The volume drops before the return.
///
/// # Errors
///
/// Attach's refusal.
///
/// # Panics
///
/// When `store` is shorter than [`MEDIA`] bytes, the capacity of the probe's simulated device.
#[cfg(test)]
pub(crate) fn attach_probing(
    storage: &Storage<TestPlatform>,
    arena: &BufferArena<TestPlatform>,
    store: &Media,
    session: super::recovery::Session,
    reissue: bool,
) -> Result<Probe, super::volume::AttachError> {
    probe_within(ROUNDS, storage, arena, store, (session, reissue))
}

/// [`attach_probing`] with a budget of `rounds` device rounds.
#[cfg(test)]
fn probe_within(
    rounds: u32,
    storage: &Storage<TestPlatform>,
    arena: &BufferArena<TestPlatform>,
    store: &Media,
    (session, reissue): (super::recovery::Session, bool),
) -> Result<Probe, super::volume::AttachError> {
    let authority = crate::storage::ServingAuthority::fixture_under(session);
    let (mut volume, control) = attach_under(storage, arena, store, authority)?;
    control.record_attempts();
    let _armed = reissue.then(|| Armed::arm(BootstrapPlant::GenerationReuse));
    let mut out = Vec::with_capacity(16);
    let mut first = MetadataOutcome::Bootstrapping;
    let mut last = MetadataOutcome::Bootstrapping;
    for round in 0..=rounds {
        let outcome = volume.metadata_outcome();
        match (first, outcome) {
            (_, MetadataOutcome::Bootstrapping) => {}
            (MetadataOutcome::Bootstrapping, MetadataOutcome::Unformatted) => {
                first = outcome;
                if let Err(refused) = volume.format_from(fixture_format) {
                    last = refused;
                    break;
                }
            }
            (MetadataOutcome::Bootstrapping, _) => {
                (first, last) = (outcome, outcome);
                break;
            }
            _ => {
                last = outcome;
                break;
            }
        }
        if round == rounds {
            break;
        }
        control.tick(64);
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
    }
    drop(volume);
    let root_writes = root_writes(&control.attempts(), unit());
    Ok(Probe {
        first,
        last,
        root_writes,
    })
}

/// The root-block layout at `unit`, over the [`PREFIX_UNITS`](super::owner_fixture::PREFIX_UNITS)-unit prefix of
/// [`storage_prefixed_as`](super::owner_fixture::storage_prefixed_as).
#[cfg(test)]
fn root_layout(unit: u32) -> super::recovery::Layout {
    super::recovery::Layout {
        unit,
        metadata_units: super::owner_fixture::PREFIX_UNITS,
    }
}

/// One entry for each of `attempts` that wrote a byte of either root block at `unit`: the generation it decodes to
/// when it wrote the whole block from the block's start, or `None`.
#[cfg(test)]
fn root_writes(attempts: &[super::device::sim::Attempt], unit: u32) -> Vec<Option<u64>> {
    use super::recovery::{Slot, decode};
    let len = u64::from(unit);
    let mut writes = Vec::new();
    for attempt in attempts {
        let end = attempt.start.saturating_add(attempt.bytes.len() as u64);
        for slot in [Slot::A, Slot::B] {
            let at = slot.block().saturating_mul(len);
            if attempt.start >= at.saturating_add(len) || end <= at {
                continue;
            }
            let whole = attempt.start == at && attempt.bytes.len() as u64 == len;
            let decoded = whole
                .then(|| decode(Crc32c::detect(), root_layout(unit), &attempt.bytes, slot).ok())
                .flatten();
            writes.push(decoded.map(|(_, root)| root.generation));
        }
    }
    writes
}

#[cfg(test)]
pub(crate) fn root_of_unit(
    unit: u32,
    format: super::recovery::FormatId,
    generation: u64,
    slot: super::recovery::Slot,
) -> Vec<u8> {
    let root = super::recovery::Root::reset(
        generation,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    root_block(unit, format, &root, slot)
}

#[cfg(test)]
pub(crate) fn root_block(
    unit: u32,
    format: super::recovery::FormatId,
    root: &super::recovery::Root,
    slot: super::recovery::Slot,
) -> Vec<u8> {
    let layout = super::recovery::Layout {
        unit,
        metadata_units: 96,
    };
    let mut block = vec![0; unit as usize];
    super::recovery::encode(Crc32c::detect(), layout, format, root, slot, &mut block);
    block
}

/// Each root slot of `store` decoded under `layout`, or `None` for a slot that does not decode, whose block the
/// store does not hold whole, or whose unit is below 4096 bytes or other than a power of two.
#[cfg(test)]
pub(crate) fn decoded_roots(
    store: &Media,
    layout: super::recovery::Layout,
) -> [Option<(super::recovery::FormatId, super::recovery::Root)>; 2] {
    use super::recovery::{Slot, decode_written as decode};
    let unit = layout.unit;
    let media = store.borrow();
    [Slot::A, Slot::B].map(|slot| {
        if !(unit.is_power_of_two() && unit >= 4096) {
            return None;
        }
        let at = usize::try_from(slot.block())
            .ok()?
            .checked_mul(unit as usize)?;
        let block = media.get(at..at.checked_add(unit as usize)?)?;
        decode(Crc32c::detect(), layout, block, slot).ok()
    })
}

/// Slots A and B then hold the same root in separate 4096-byte blocks, with complementary format IDs.
#[cfg(test)]
pub(crate) fn place_second_format(store: &Media) {
    use super::recovery::{FormatId, Layout, Slot, encode};
    let recorded = store.borrow()[IO_UNIT + 16..IO_UNIT + 24].try_into();
    let layout = Layout {
        unit: IO_UNIT as u32,
        metadata_units: u64::from_le_bytes(recorded.expect("eight bytes")),
    };
    let [_, Some((format, root))] = decoded_roots(store, layout) else {
        panic!("premise: slot B holds a root of a 4096-byte unit");
    };
    let other = FormatId(format.0.map(|byte| !byte));
    let mut block = vec![0; IO_UNIT];
    encode(Crc32c::detect(), layout, other, &root, Slot::A, &mut block);
    store.borrow_mut()[..IO_UNIT].copy_from_slice(&block);
}

/// Slot A declares an 8192-byte unit, but its crc32c covers only the first block.
#[cfg(test)]
pub(crate) fn record_longer_unit(store: &Media) {
    let mut bytes = store.borrow_mut();
    bytes[12..16].copy_from_slice(&8192u32.to_le_bytes());
    super::recovery::sealed_tests::reseal(&mut bytes[..IO_UNIT]);
}

/// The generation each root slot of `store` decodes to, for blocks of `unit` bytes over a
/// [`PREFIX_UNITS`](super::owner_fixture::PREFIX_UNITS)-unit prefix, or `None` as [`decoded_roots`] gives it.
#[cfg(test)]
pub(crate) fn root_generations(store: &Media, unit: u32) -> [Option<u64>; 2] {
    decoded_roots(store, root_layout(unit)).map(|root| root.map(|(_, root)| root.generation))
}

#[cfg(test)]
pub(crate) fn root_formats(store: &Media, unit: u32) -> [Option<super::recovery::FormatId>; 2] {
    (1..=1024)
        .map(|metadata_units| {
            decoded_roots(
                store,
                super::recovery::Layout {
                    unit,
                    metadata_units,
                },
            )
        })
        .find(|roots| roots.iter().any(Option::is_some))
        .unwrap_or([None, None])
        .map(|root| root.map(|(format, _)| format))
}

/// # Panics
///
/// Panics when either root of `store` does not decode or the two roots carry different format IDs.
#[cfg(test)]
pub(crate) fn committed_label(store: &Media) -> crate::failover::records::Label {
    let [Some(id), Some(other)] = root_formats(store, IO_UNIT as u32) else {
        panic!("the device holds two roots");
    };
    assert_eq!(id, other, "both roots carry one format ID");
    crate::failover::records::Label {
        state: crate::failover::records::LabelState::Committed,
        id,
    }
}

#[cfg(test)]
pub(crate) use super::recovery::Undecodable as RootRefusal;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(test)]
pub(crate) enum RootProbe {
    Root,
    Refused(RootRefusal),
    Unread,
}

#[cfg(test)]
impl RootProbe {
    fn of(probed: &super::recovery::Probed) -> Self {
        match probed {
            Some(Ok(_)) => Self::Root,
            Some(Err(refusal)) => Self::Refused(*refusal),
            None => Self::Unread,
        }
    }
}

/// The one verdict `volume`'s bootstrap took for root slot `slot` over its attach, as the bootstrap used it behind
/// any plant; an unread slot's one verdict is `Some(RootProbe::Unread)`. `None` where no verdict reached the
/// bootstrap for the slot, and where two or more did.
#[cfg(test)]
pub(crate) fn forwarded_root<P: super::os::Platform, D: super::device::Disk>(
    volume: &Volume<'_, '_, P, D>,
    slot: super::recovery::Slot,
) -> Option<RootProbe> {
    use super::volume::Forwarded;
    match volume.forwarded(slot) {
        Forwarded::Once(probed) => Some(RootProbe::of(probed)),
        Forwarded::Unprobed | Forwarded::Repeated => None,
    }
}

#[cfg(test)]
pub(crate) use super::volume::Plant as BootstrapPlant;

/// `Armed` holds a plant armed on the thread that made it, and its drop puts back the plant the thread held before.
#[cfg(test)]
struct Armed(Option<BootstrapPlant>);

#[cfg(test)]
impl Armed {
    fn arm(plant: BootstrapPlant) -> Self {
        Self(super::volume::PLANT.replace(Some(plant)))
    }
}

#[cfg(test)]
impl Drop for Armed {
    fn drop(&mut self) {
        super::volume::PLANT.set(self.0);
    }
}

/// Runs `body` with `plant` armed on the calling thread, and restores the thread's prior plant when `body` returns or
/// unwinds.
#[cfg(test)]
pub(crate) fn planted<R>(plant: BootstrapPlant, body: impl FnOnce() -> R) -> R {
    let _armed = Armed::arm(plant);
    body()
}

/// The fixture's own decode of root slot `slot`'s block on `store`, which reads no volume.
#[cfg(test)]
pub(crate) fn probed_root(store: &Media, slot: super::recovery::Slot) -> RootProbe {
    use super::recovery::{Area, Probe, probe};
    let facts = facts(BUFFER);
    let profile = super::device::PersistenceProfile::derive(&facts).ok();
    let units = super::owner_fixture::PREFIX_UNITS;
    let area = profile.and_then(|profile| Area::new(profile, units, facts.block_write).ok());
    let media = store.borrow();
    let block = area.as_ref().and_then(|area| {
        let unit = usize::try_from(area.layout().unit).ok()?;
        let at = usize::try_from(slot.block()).ok()?.checked_mul(unit)?;
        Some((area, media.get(at..at.checked_add(unit)?)?))
    });
    let Some((area, block)) = block else {
        return RootProbe::Unread;
    };
    match probe(Crc32c::detect(), area, block, slot, false) {
        Probe::Decoded(decoded) => RootProbe::of(&Some(decoded)),
        Probe::Read(_) => RootProbe::Unread,
    }
}

/// A tenure's fenced coverage holding version 0 of each key of `covered`.
pub(crate) fn fenced(covered: &[[u8; 32]]) -> std::sync::Arc<super::cache::coverage::Coverage> {
    fenced_over(covered, (0, 0))
}

/// A tenure's fenced coverage holding versions `low` through `high` of each key of `covered`.
pub(crate) fn fenced_over(
    covered: &[[u8; 32]],
    (low, high): (u64, u64),
) -> std::sync::Arc<super::cache::coverage::Coverage> {
    use super::cache::coverage::{Coverage, Interval, Limits, merged};
    let limits = Limits {
        intervals: 4,
        page_bytes: 1 << 16,
    };
    let interval = Interval::new(super::CacheVersion(low), super::CacheVersion(high)).unwrap();
    let page = (covered.iter()).fold(
        crate::failover::records::CoveragePage::default(),
        |page, key| merged(&page, (*key, interval), limits).unwrap(),
    );
    std::sync::Arc::new(Coverage::of_pages(std::num::NonZeroU16::MIN, &[page]))
}

/// A layout over `storage`'s metadata units: three slots of two units, each holding one data unit's entries, the
/// shape of the default test volume's prefix layout.
#[cfg(test)]
pub(crate) fn prefix_layout(storage: &Storage<TestPlatform>) -> crate::failover::records::Layout {
    crate::failover::records::Layout {
        units: storage.pool().descriptor().geometry.metadata_units(),
        slots: 3,
        slot_units: 2,
        entries: crate::failover::records::UNIT_ENTRIES as u32,
    }
}

/// The fixture authority carrying [`prefix_layout`], as a tenure's restart, takeover or fresh activation carries its
/// volume record's layout. The attach binds it, so the volume takes capture passes: a volume whose attach bound no
/// layout over its storage's metadata units starts none. A case that stages a checkpoint unit or opens a suffix
/// attaches under the layout of its own set ([`Device::laid_out`]).
#[cfg(test)]
fn record_backed(storage: &Storage<TestPlatform>) -> crate::storage::ServingAuthority {
    crate::storage::ServingAuthority::fixture().laid_out(prefix_layout(storage))
}

/// `storage`'s volume over `disk` under a command table of `depth` slots, reading `clock`, bootstrapped.
#[cfg(test)]
fn attach_clocked<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    disk: SimDisk,
    control: &SimControl,
    (clock, authority): (Box<dyn PhysicalClock>, crate::storage::ServingAuthority),
    depth: u16,
) -> TestVolume<'s, 'a> {
    let mut budget = EngineBudget::new(1 << 25);
    let mut volume = Volume::attach(
        storage,
        arena,
        disk,
        clock,
        authority,
        depth,
        TICK,
        &mut budget,
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    bootstrap(&mut volume, control);
    volume
}

/// One disk tick and one volume poll as one controller round, with room for
/// every event a tick pushes.
#[cfg(test)]
pub(crate) fn step<'a, D: super::device::Disk>(
    volume: &mut Volume<'_, 'a, TestPlatform, D>,
    control: &SimControl,
    out: &mut Vec<ReadEvent<'a>>,
) {
    let mut tick = || control.tick(64);
    let mut poll = || {
        let _ = volume.poll_storage(0, out);
    };
    round(&mut [
        Act::new(Actor::Disk(0), &mut tick),
        Act::new(Actor::Volume(0), &mut poll),
    ]);
    volume.assert_writes_counted();
}

/// Ticks until the device holds no command.
#[cfg(test)]
pub(crate) fn settle<D: super::device::Disk>(
    volume: &mut Volume<'_, '_, TestPlatform, D>,
    control: &SimControl,
) {
    let mut out = Vec::with_capacity(16);
    for _ in 0..64 {
        step(volume, control, &mut out);
        out.clear();
        if control.outstanding() == 0 {
            step(volume, control, &mut out);
            out.clear();
            if control.outstanding() == 0 {
                return;
            }
        }
    }
    panic!("the device kept a command\n{}", control.describe());
}

/// Ticks until every staged metadata command settled and the device holds no command.
#[cfg(test)]
pub(crate) fn persist_journal(volume: &mut TestVolume<'_, '_>, control: &SimControl) {
    if !tick_journal(volume, control, 64) {
        panic!("a metadata command stayed staged\n{}", control.describe());
    }
}

/// Ticks at most `rounds` times, stopping once every staged metadata command settled and the device holds no command; returns whether it stopped there.
#[cfg(test)]
pub(crate) fn tick_journal(
    volume: &mut TestVolume<'_, '_>,
    control: &SimControl,
    rounds: usize,
) -> bool {
    let mut out = Vec::with_capacity(16);
    for _ in 0..rounds {
        step(volume, control, &mut out);
        out.clear();
        if volume.journal_settled() && control.outstanding() == 0 {
            return true;
        }
    }
    false
}

/// Streams all of `payload` into `fill` in `piece`-byte calls, ticking whenever the volume refuses, then submits the rest.
#[cfg(test)]
pub(crate) fn receive_all<'s, 'a, D: super::device::Disk>(
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    volume: &mut Volume<'s, 'a, TestPlatform, D>,
    control: &SimControl,
    payload: &[u8],
    piece: usize,
) {
    let mut out = Vec::with_capacity(16);
    let mut taken = 0;
    let mut last = None;
    for _ in 0..(4096 + payload.len()) {
        let end = (taken + piece.max(1)).min(payload.len());
        match fill.receive(volume, &payload[taken..end], &mut ample_io()) {
            Ok(count) => taken += count,
            Err(error) => {
                last = Some(error);
                step(volume, control, &mut out);
                out.clear();
                continue;
            }
        }
        let progress = fill.progress(volume);
        if taken == payload.len() && progress.submitted_units == progress.len_units {
            return;
        }
        if taken == payload.len() {
            step(volume, control, &mut out);
            out.clear();
        }
    }
    panic!(
        "the fill never submitted its record: {taken} of {} bytes taken, last refusal {last:?}, {:?}\n{}",
        payload.len(),
        fill.progress(volume),
        control.describe()
    );
}

/// The record `layout` names for `key`, `id` and `session`: header, payload and zero tail.
#[cfg(test)]
pub(crate) fn record_bytes(
    storage: &Storage<TestPlatform>,
    key: [u8; 32],
    id: AllocationId,
    session: u64,
    metadata: &[u8],
    body: &[u8],
) -> Vec<u8> {
    let identity = RecordIdentity {
        key,
        allocation: id.record_tag(),
        session,
        version: 0,
    };
    identity_bytes(storage, &identity, metadata, body)
}

#[cfg(test)]
pub(crate) fn identity_bytes(
    storage: &Storage<TestPlatform>,
    identity: &RecordIdentity,
    metadata: &[u8],
    body: &[u8],
) -> Vec<u8> {
    let layout = storage
        .record
        .layout(metadata.len() as u32, body.len() as u32);
    let mut bytes = vec![0; layout.record_units() as usize * IO_UNIT];
    let header = layout.header_bytes();
    bytes[header..header + metadata.len()].copy_from_slice(metadata);
    bytes[header + metadata.len()..][..body.len()].copy_from_slice(body);
    encode_header(
        Crc32c::detect(),
        &layout,
        identity,
        ExtentPosition::FIRST,
        &mut bytes,
    )
    .expect("encodes");
    bytes
}

/// Writes `bytes` at `locator`'s first unit on the device.
#[cfg(test)]
pub(crate) fn place(
    storage: &Storage<TestPlatform>,
    control: &SimControl,
    locator: ExtentLocator,
    bytes: &[u8],
) {
    control.write_device(device_byte(storage, locator), bytes);
}

/// The bytes of `locator`'s extent on the device.
#[cfg(test)]
pub(crate) fn extent(
    storage: &Storage<TestPlatform>,
    control: &SimControl,
    locator: ExtentLocator,
) -> Vec<u8> {
    control.device(
        device_byte(storage, locator),
        locator.len_units() as usize * IO_UNIT,
    )
}

/// The device byte where `locator`'s first payload unit begins, past `storage`'s metadata prefix. Panics unless
/// `storage` is live.
#[cfg(test)]
pub(crate) fn device_byte(storage: &Storage<TestPlatform>, locator: ExtentLocator) -> usize {
    let pool = (storage.live_pool())
        .expect("a live storage whose control mapping holds the geometry of a device byte");
    let metadata = pool.descriptor().geometry.metadata_units();
    (metadata + locator.start_unit()) as usize * IO_UNIT
}

/// What a read delivered: the verified payload bytes in order, their ranges, and the outcome.
#[derive(Debug)]
#[cfg(test)]
pub(crate) struct Delivered {
    pub(crate) bytes: Vec<u8>,
    pub(crate) ranges: Vec<Range<u64>>,
    /// The verified header's information the read's events carried, `None` when its header never verified.
    pub(crate) info: Option<VerifiedReadInfo>,
    pub(crate) status: ReadStatus,
}

/// Ticks the read `op` to its `Done`, collecting its chunks and granting its next command after each one. The
/// `Done` must be the last event of its tick.
#[cfg(test)]
pub(crate) fn drive<D: super::device::Disk>(
    volume: &mut Volume<'_, '_, TestPlatform, D>,
    control: &SimControl,
    op: ReadOp,
) -> Delivered {
    drive_from(volume, control, op, 0)
}

/// [`drive`] for a read whose chunks before payload byte `start` were already taken.
#[cfg(test)]
pub(crate) fn drive_from<D: super::device::Disk>(
    volume: &mut Volume<'_, '_, TestPlatform, D>,
    control: &SimControl,
    op: ReadOp,
    start: u64,
) -> Delivered {
    let mut delivered = Delivered {
        bytes: Vec::new(),
        ranges: Vec::new(),
        info: None,
        status: ReadStatus::Quiesced,
    };
    let mut out = Vec::with_capacity(8);
    for _ in 0..64 {
        step(volume, control, &mut out);
        let mut events = out.drain(..);
        while let Some(event) = events.next() {
            match event {
                ReadEvent::Chunk {
                    op: of,
                    info,
                    range,
                    chunk,
                } => {
                    assert_eq!(of, op);
                    assert!(delivered.info.is_none_or(|seen| seen == info), "one header");
                    delivered.info = Some(info);
                    // Each later command needs its own grant.
                    let _ = volume.grant_read(op);
                    let next = start + delivered.bytes.len() as u64;
                    assert_eq!(range.start, next, "in order");
                    assert_eq!(chunk.bytes().len() as u64, range.end - range.start);
                    delivered.bytes.extend_from_slice(chunk.bytes());
                    delivered.ranges.push(range);
                }
                ReadEvent::Done {
                    op: of,
                    info,
                    status,
                } => {
                    assert_eq!(of, op);
                    assert!(
                        delivered.info.is_none() || info == delivered.info,
                        "Done carries the chunks' header"
                    );
                    delivered.info = info;
                    delivered.status = status;
                    assert_eq!(events.count(), 0, "an event after the Done in its tick");
                    return delivered;
                }
            }
        }
    }
    panic!("no Done\n{}", control.describe());
}

/// Four more rounds after a read's `Done`, which must bring no event: one `Done` ends a read.
#[cfg(test)]
pub(crate) fn nothing_follows<D: super::device::Disk>(
    volume: &mut Volume<'_, '_, TestPlatform, D>,
    control: &SimControl,
) {
    let mut out = Vec::with_capacity(8);
    for _ in 0..4 {
        step(volume, control, &mut out);
        assert!(out.is_empty(), "an event after the read's Done: {out:?}");
    }
}

/// Reads the object `lease` names through the volume to its `Done`.
#[cfg(test)]
pub(crate) fn read_back<'s, D: super::device::Disk>(
    volume: &mut Volume<'s, '_, TestPlatform, D>,
    control: &SimControl,
    lease: &ExtentLease<'s, TestPlatform>,
) -> Delivered {
    let op = volume.read(lease.duplicate(), u64::MAX).expect("admitted");
    drive(volume, control, op)
}

/// Write commands the device accepted.
#[cfg(test)]
pub(crate) fn writes(control: &SimControl) -> usize {
    control.accepted(Operation::Write)
}

/// The rounds a command of a [`Device`]'s volume may take.
#[cfg(test)]
const COMMAND_ROUNDS: usize = 256;

/// A storage's volume over a simulated disk and the disk's control handle.
#[cfg(test)]
pub(crate) struct Device<'s, 'a> {
    pub(crate) volume: TestVolume<'s, 'a>,
    pub(crate) control: SimControl,
}

#[cfg(test)]
impl<'s, 'a> Device<'s, 'a> {
    pub(crate) fn new(
        storage: &'s Storage<TestPlatform>,
        arena: &'a BufferArena<TestPlatform>,
    ) -> Self {
        let (volume, control) = attach(storage, arena);
        Self { volume, control }
    }

    /// [`new`](Self::new) under the fixture authority carrying `layout`, which the attach binds: the layout the
    /// case's set stages its checkpoint units under and its suffix log opens over.
    pub(crate) fn laid_out(
        storage: &'s Storage<TestPlatform>,
        arena: &'a BufferArena<TestPlatform>,
        layout: crate::failover::records::Layout,
    ) -> Self {
        let authority = crate::storage::ServingAuthority::fixture().laid_out(layout);
        Self::attached(storage, arena, media(MEDIA), authority)
    }

    /// `storage`'s volume, bootstrapped under `authority`, over a fresh simulated disk whose commands move bytes
    /// in `media`. A case that stages a checkpoint unit or opens a suffix passes an authority that carries its
    /// layout ([`ServingAuthority::laid_out`](crate::storage::ServingAuthority::laid_out)), which the attach
    /// binds.
    pub(crate) fn attached(
        storage: &'s Storage<TestPlatform>,
        arena: &'a BufferArena<TestPlatform>,
        media: Media,
        authority: crate::storage::ServingAuthority,
    ) -> Self {
        let (disk, control) = sim_attached(config(7, BUFFER), media, facts(BUFFER));
        let clock = ScriptedClock::trusted();
        let volume = attach_clocked(storage, arena, disk, &control, (clock, authority), DEPTH);
        Self { volume, control }
    }

    pub(crate) fn granting(
        storage: &'s Storage<TestPlatform>,
        arena: &'a BufferArena<TestPlatform>,
        (granted, depth): (u32, u32),
    ) -> Self {
        let config = SimConfig {
            queue_depth: depth,
            ..config(7, granted)
        };
        let (disk, control) = sim_attached(config, media(MEDIA), facts(granted));
        let (clock, authority) = (ScriptedClock::trusted(), record_backed(storage));
        let volume = attach_clocked(storage, arena, disk, &control, (clock, authority), DEPTH);
        Self { volume, control }
    }

    /// `storage`'s volume on `shape`, bootstrapped: over a fresh simulated disk whose queue holds the shape's table
    /// depth and whose largest transfer is the shape's buffer, under a command table of that depth. The shape's
    /// own admission of the storage, the arena, the disk and the depth, which a serving gate asks ahead of its
    /// attach, is asked ahead of this one and required.
    pub(crate) fn shaped(
        storage: &'s Storage<TestPlatform>,
        arena: &'a BufferArena<TestPlatform>,
        shape: super::AttachShape,
    ) -> Self {
        Self::shaped_under(storage, arena, shape, record_backed(storage))
    }

    /// [`shaped`](Self::shaped) under `authority`.
    fn shaped_under(
        storage: &'s Storage<TestPlatform>,
        arena: &'a BufferArena<TestPlatform>,
        shape: super::AttachShape,
        authority: crate::storage::ServingAuthority,
    ) -> Self {
        let config = SimConfig {
            queue_depth: u32::from(shape.table_depth),
            ..config(7, shape.buffer_bytes)
        };
        let (disk, control) = sim_attached(config, media(MEDIA), facts(shape.buffer_bytes));
        let admitted = super::AttachShape::admit_granted(storage, arena, &disk, shape.table_depth);
        assert_eq!(admitted, Ok(shape), "the shape admits the composition");
        let clocked = (ScriptedClock::trusted(), authority);
        let volume = attach_clocked(storage, arena, disk, &control, clocked, shape.table_depth);
        Self { volume, control }
    }

    /// `storage`'s volume, bootstrapped, whose tenure is the thread's next fixture session of `shard`, so an owner over it announces that shard: on `shape` as [`shaped`](Self::shaped) stands it, and under `None` as [`new`](Self::new) does.
    pub(crate) fn announcing(
        storage: &'s Storage<TestPlatform>,
        arena: &'a BufferArena<TestPlatform>,
        shape: Option<super::AttachShape>,
        shard: crate::net::ownership::Shard,
    ) -> Self {
        let session = super::recovery::next_session_on(shard);
        let authority = crate::storage::ServingAuthority::fixture_under(session)
            .laid_out(prefix_layout(storage));
        match shape {
            Some(shape) => Self::shaped_under(storage, arena, shape, authority),
            None => Self::attached(storage, arena, media(MEDIA), authority),
        }
    }

    pub(crate) fn pair(&self) -> (crate::net::ownership::Shard, u64) {
        let session = self.volume.tenure();
        (session.shard(), session.get())
    }

    /// `storage`'s volume, bootstrapped, over a fresh simulated disk whose
    /// commands move bytes in `media`, which other incarnations share: the
    /// first incarnation formats the media and each later one RESETs it
    /// under the thread's next, higher, fixture session.
    pub(crate) fn over(
        storage: &'s Storage<TestPlatform>,
        arena: &'a BufferArena<TestPlatform>,
        media: Media,
    ) -> Self {
        let authority = record_backed(storage);
        Self::attached(storage, arena, media, authority)
    }

    /// `storage`'s volume, bootstrapped, reading `clock`.
    pub(crate) fn clocked(
        storage: &'s Storage<TestPlatform>,
        arena: &'a BufferArena<TestPlatform>,
        clock: Box<dyn PhysicalClock>,
    ) -> Self {
        let (disk, control) = device_with(7, BUFFER);
        let authority = record_backed(storage);
        let volume = attach_clocked(storage, arena, disk, &control, (clock, authority), DEPTH);
        Self { volume, control }
    }

    /// Loses the volume through a storage poll whose driver call unwinds. The poll gets output room and the device is not advanced.
    pub(crate) fn lose(&mut self) {
        self.control
            .unwind_next(Some(super::device::sim::Unwind::Pick));
        let mut out = Vec::with_capacity(4);
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.volume.poll_storage(0, &mut out)
        }));
        assert!(unwound.is_err(), "the poll unwound");
        assert!(self.volume.is_lost(), "the unwound poll lost the volume");
    }

    /// Streams `payload` into `fill` and drives every write to its terminal.
    pub(crate) fn fill(&mut self, fill: &mut WritableFill<'s, 'a, TestPlatform>, payload: &[u8]) {
        receive_all(fill, &mut self.volume, &self.control, payload, 4096);
        settle(&mut self.volume, &self.control);
    }

    /// Ticks the volume until `done` answers, at most [`COMMAND_ROUNDS`] times.
    pub(crate) fn ticked<T>(&mut self, mut done: impl FnMut(&mut Self) -> Option<T>) -> Option<T> {
        let mut out = Vec::with_capacity(16);
        (0..COMMAND_ROUNDS).find_map(|_| {
            step(&mut self.volume, &self.control, &mut out);
            out.clear();
            done(self)
        })
    }

    /// Polls the volume until its device holds one write to execute, and moves that write's bytes. Its completion is
    /// never posted, so the tenure dies with the write outstanding. Which write it is shows in the bytes alone. A read
    /// that waits alone is refused and stays as it stands.
    pub(crate) fn land_waiting(&mut self) -> Result<(), String> {
        use super::device::sim::Stage;
        let (mut out, control) = (Vec::with_capacity(16), &self.control);
        let command = |token| control.held().into_iter().find(|held| held.token == token);
        for _ in 0..COMMAND_ROUNDS {
            let _ = self.volume.poll_storage(0, &mut out);
            match control.ready(Stage::Execute)[..] {
                [] => {}
                [write] => {
                    if command(write).is_none_or(|held| held.operation != Operation::Write) {
                        return Err("land: another command than a write waits".into());
                    }
                    control.hold(write);
                    control.execute(write);
                    let waits = command(write)
                        .is_some_and(|held| !held.posted)
                        .then_some(());
                    return waits.ok_or_else(|| "land: no write waits for its completion".into());
                }
                ref waiting => return Err(format!("land: {} commands wait", waiting.len())),
            }
        }
        Err("land: no write waits".into())
    }

    /// [`tick_journal`] over this device.
    pub(crate) fn tick_journal(&mut self, rounds: usize) -> bool {
        tick_journal(&mut self.volume, &self.control, rounds)
    }

    /// Ticks until every staged metadata command settled.
    pub(crate) fn persist_journal(&mut self) {
        persist_journal(&mut self.volume, &self.control);
    }

    /// The payload `lease`'s object reads back as, after its read completed.
    pub(crate) fn read(&mut self, lease: &ExtentLease<'s, TestPlatform>) -> Vec<u8> {
        let delivered = read_back(&mut self.volume, &self.control, lease);
        assert_eq!(delivered.status, ReadStatus::Complete);
        delivered.bytes
    }
}

#[cfg(test)]
pub(crate) fn matching(old: &[u8], at: usize) -> Vec<u8> {
    let crc = Crc32c::detect();
    let sum = |bytes: &[u8]| crc.checksum(bytes);
    let mut new = old.to_vec();
    new[at] ^= 0x5A;
    let mut basis = [(0u32, 0u32); 32];
    for bit in 0..32 {
        let mut flipped = old.to_vec();
        flipped[at + 1 + bit / 8] ^= 1 << (bit % 8);
        let (mut effect, mut mask) = (sum(&flipped) ^ sum(old), 1u32 << bit);
        for high in (0..32).rev() {
            if effect >> high & 1 == 0 {
                continue;
            }
            if basis[high].0 == 0 {
                basis[high] = (effect, mask);
                break;
            }
            effect ^= basis[high].0;
            mask ^= basis[high].1;
        }
    }
    let (mut owed, mut mask) = (sum(&new) ^ sum(old), 0u32);
    for high in (0..32).rev() {
        if owed >> high & 1 == 1 {
            owed ^= basis[high].0;
            mask ^= basis[high].1;
        }
    }
    for bit in (0..32).filter(|bit| mask >> bit & 1 == 1) {
        new[at + 1 + bit / 8] ^= 1 << (bit % 8);
    }
    assert!(
        owed == 0 && sum(&new) == sum(old) && new != old,
        "premise: other bytes with the old chunk's crc32c"
    );
    new
}

#[cfg(test)]
mod probe_tests {
    use std::cell::Cell;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::super::owner_fixture::{CHUNK_LEN, FIXTURE, arena, storage_prefixed_as};
    use super::super::recovery::{FormatId, Root, Slot, encode, session_at};
    use super::*;

    #[test]
    #[should_panic(expected = "the device unit is held once")]
    fn a_second_unit_guard_over_the_default_unit_panics() {
        let _held = Unit::hold(4096);
        let _second = Unit::hold(BUFFER);
    }

    #[test]
    fn a_refused_second_guard_keeps_the_first_and_a_later_guard_holds() {
        let held = Unit::hold(4096);
        assert!(catch_unwind(|| Unit::hold(BUFFER)).is_err());
        assert_eq!(unit(), 4096);
        drop(held);
        let _wide = Unit::hold(BUFFER);
        assert_eq!(unit(), BUFFER);
    }

    #[test]
    fn a_unit_guard_returns_the_thread_to_4096_bytes_on_unwind() {
        let seen = Cell::new(0);
        let unwound = catch_unwind(AssertUnwindSafe(|| {
            let _held = Unit::hold(BUFFER);
            seen.set(unit());
            panic!("unwinding through the guard");
        }));
        let payload = unwound.expect_err("the closure panics");
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&"unwinding through the guard")
        );
        assert_eq!(seen.get(), BUFFER);
        assert_eq!(unit(), 4096);
    }

    fn probed(rounds: u32) -> Probe {
        let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
        let arena = arena(16);
        probe_within(
            rounds,
            &storage,
            &arena,
            &media(MEDIA),
            (session_at(1, 0), false),
        )
        .expect("attached")
    }

    #[test]
    fn a_probe_reads_the_outcome_its_last_round_produced() {
        let rounds = {
            let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
            let arena = arena(16);
            let store = media(MEDIA);
            let authority = crate::storage::ServingAuthority::fixture_under(session_at(1, 0));
            let (mut volume, control) =
                attach_under(&storage, &arena, &store, authority).expect("attached");
            let mut out = Vec::with_capacity(16);
            let mut rounds = 0;
            while volume.metadata_outcome() == MetadataOutcome::Bootstrapping {
                assert!(
                    rounds < ROUNDS,
                    "the attach reads its roots within its rounds"
                );
                control.tick(64);
                let _ = volume.poll_storage(0, &mut out);
                out.clear();
                rounds += 1;
            }
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Unformatted);
            rounds
        };
        assert!(rounds >= 1);
        let at = probed(rounds);
        assert_eq!(
            (at.first, at.last),
            (MetadataOutcome::Unformatted, MetadataOutcome::Bootstrapping)
        );
        let short = probed(rounds - 1);
        assert_eq!(
            (short.first, short.last),
            (
                MetadataOutcome::Bootstrapping,
                MetadataOutcome::Bootstrapping
            )
        );
        let full = probed(ROUNDS);
        assert_eq!(
            (full.first, full.last),
            (MetadataOutcome::Unformatted, MetadataOutcome::Open)
        );
        assert!(
            full.root_writes.contains(&Some(session_at(1, 0).get())),
            "{full:?}"
        );
        assert!(full.root_writes.iter().all(Option::is_some), "{full:?}");
    }

    #[test]
    fn root_generations_reads_a_short_or_partial_store_as_undecoded() {
        let root = Root::reset(
            5,
            crate::storage::TEST_CLOCK.encode(),
            crate::storage::TEST_FEED.encode(),
        );
        let mut block = vec![0; BUFFER as usize];
        encode(
            Crc32c::detect(),
            root_layout(BUFFER),
            FormatId([0x42; 16]),
            &root,
            Slot::A,
            &mut block,
        );
        let at = |slot: Slot| slot.block() as usize * BUFFER as usize;
        for len in [
            at(Slot::B) + BUFFER as usize - 1,
            at(Slot::B),
            MEDIA as usize,
        ] {
            let store = media(len as u64);
            store.borrow_mut()[at(Slot::A)..at(Slot::A) + BUFFER as usize].copy_from_slice(&block);
            assert_eq!(
                root_generations(&store, BUFFER),
                [Some(root.generation), None],
                "{len}"
            );
            assert_eq!(root_generations(&store, 0), [None, None], "{len}");
        }
        assert_eq!(root_generations(&media(0), BUFFER), [None, None]);
    }
}
