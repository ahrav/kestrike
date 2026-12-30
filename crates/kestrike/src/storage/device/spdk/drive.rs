//! One thread holds an NVMe controller as a [`Drive`] and lends each range of the drive to one owner
//! thread as a [`Seat`], which that thread turns into a driver ([`SpdkDisk::lent`]).
//!
//! - LEND-QUIET: while a range reads [`SeatPhase::Lent`], [`SeatPhase::Stopping`] or [`SeatPhase::Overdue`], the holder
//!   calls the native layer only to poll the queue pairs of a range that reads [`SeatPhase::Ended`] and to read
//!   the controller's failure flag after that poll.
//! - DRAINED: the holder lends a range again only after a drain. The range's driver, or the holder for an
//!   ended range, observed every accepted record staged and certified by a healthy poll with `failed_write`
//!   clear.
//! - DISABLE-LAST: the holder starts the controller's disable only while every range reads [`SeatPhase::Free`],
//!   [`SeatPhase::Quiet`], [`SeatPhase::Drained`] or [`SeatPhase::Ended`].
//! - ONE-TENURE: each lend numbers its tenure in the range's phase word. A driver changes the phase only while
//!   the phase word holds the driver's tenure. After storing [`SeatPhase::Quiet`] or [`SeatPhase::Drained`],
//!   the driver uses its own cell.
//! - ONE-REGISTRANT: a controller holds one registration, under one key. The holder registers, acquires and
//!   preempts before the split, and each seat carries the holder's pair and reservation limits. A lent driver
//!   submits Reports on its own queue pairs and refuses every other reservation command
//!   [`RefusalReason::HolderOnly`](super::super::super::disk::RefusalReason::HolderOnly). A Report is evidence
//!   for the owner that sent it alone.
//! - HEAD-ONCE: [`Drive::over`] reads the drive's first two root slots through the holder's driver while no
//!   range is lent, and the holder keeps that reading. The kept reading changes only when the first range's
//!   driver reports the format of the roots it wrote or loaded there ([`SpdkDisk::head_formatted`]).

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use spdk_sys as sys;

use super::super::super::disk::{CommandToken, CompletionSink, Disk, LossWord, QuiesceStatus};
use super::super::super::geometry::DeviceRange;
use super::super::super::identify::AttachFacts;
use super::super::super::pool::Buffer;
use super::super::super::reservation::ReservationLimits;
use super::super::super::shape::AttachShape;
use super::super::super::status::{Classification, ControllerEvent};
use super::super::certify;
use super::super::holder::{Holder, SeatPhase};
use super::super::limits::{Limits, LimitsError, Slice};
use super::super::native::{Native, Spdk};
use super::super::staging::{self, Slots};
use super::{Data, SpdkAttachError, SpdkConfig, SpdkDisk, State, off_grain, share_fits, within};
use crate::bind::{BootMark, DeviceLock, Host, NvmeBinding, OwnerLock};
use crate::failover::admission::AdmissionError;
use crate::failover::evidence::Pair;
use crate::failover::identity::Split;
use crate::failover::record::LocalRecord;
use crate::native::{ArenaRegistration, DeviceLease, DeviceStopped, RangeTenure};
use crate::storage::device::DeviceAcceptance;
use crate::storage::{FormatId, HeadSlots};

/// The bound of a range's stop, in microseconds of the clock that [`Drive::turn`] receives.
pub const DRAIN_BOUND_US: u64 = 30_000_000;

pub const PROOF_BOUND_US: u64 = 4 * DRAIN_BOUND_US;

/// The token of the holder's reads of the drive's first two root slots.
const HEAD: CommandToken = CommandToken::from_raw(u64::MAX);

type Kept = Mutex<Vec<(u64, DeviceLease)>>;

#[derive(Debug)]
pub struct Shared {
    lost: Arc<AtomicBool>,
    disabled: AtomicBool,
    /// One word a range: its [`SeatPhase`] in the low three bits and the count of its lends above them.
    phases: Box<[AtomicU64]>,
    leases: Box<[Kept]>,
    /// The format that the first range's driver last reported for the roots in the drive's first two slots.
    formatted: Mutex<Option<FormatId>>,
}

impl Shared {
    fn phase(&self, range: usize) -> SeatPhase {
        const PHASES: [SeatPhase; 8] = [
            SeatPhase::Free,
            SeatPhase::Lent,
            SeatPhase::Stopping,
            SeatPhase::Quiet,
            SeatPhase::Drained,
            SeatPhase::Ended,
            SeatPhase::Overdue,
            SeatPhase::Free,
        ];
        PHASES[(self.phases[range].load(Ordering::Acquire) & 7) as usize]
    }

    /// Moves `range` from a phase of `from` to `to`. A driver passes its tenure, and the move then holds
    /// only while the range is still in that tenure, so a driver that outlives its tenure moves nothing.
    fn turn(&self, range: usize, tenure: Option<u64>, from: &[SeatPhase], to: SeatPhase) -> bool {
        let moved = |word: u64| {
            let held = tenure.is_none_or(|tenure| word >> 3 == tenure);
            let listed = from.iter().any(|from| *from as u64 == word & 7);
            (held && listed).then_some((word & !7) | to as u64)
        };
        (self.phases[range])
            .try_update(Ordering::AcqRel, Ordering::Acquire, moved)
            .is_ok()
    }

    /// Starts the next tenure of a free `range` and returns its number.
    fn lend(&self, range: usize) -> Option<u64> {
        let lent = |word: u64| {
            let tenure = (word >> 3) + 1;
            let free = word & 7 == SeatPhase::Free as u64 && tenure < 1 << 61;
            free.then_some((tenure << 3) | SeatPhase::Lent as u64)
        };
        let before = self.phases[range].try_update(Ordering::AcqRel, Ordering::Acquire, lent);
        before.ok().map(|word| (word >> 3) + 1)
    }

    fn reported(&self, (range, tenure): (usize, u64), format: FormatId) -> bool {
        let word = self.phases[range].load(Ordering::Acquire);
        let calling = CALLING.iter().any(|phase| *phase as u64 == word & 7);
        let first = range == 0 && word >> 3 == tenure && calling;
        if first {
            let formatted = &self.formatted;
            *formatted.lock().unwrap_or_else(PoisonError::into_inner) = Some(format);
        }
        first
    }
}

#[derive(Debug)]
pub struct HeadWord {
    shared: Arc<Shared>,
    at: (usize, u64),
}

impl HeadWord {
    pub fn formatted(&self, format: FormatId) -> bool {
        self.shared.reported(self.at, format)
    }
}

/// A [`ControllerEvent::Reset`] with `Some(code)` where `code != libc::ENXIO` ends only the calling range.
fn shared_cause(event: ControllerEvent, code: Option<i32>) -> bool {
    event != ControllerEvent::Reset || code.is_none_or(|code| code == libc::ENXIO)
}

/// [`Holder`] of a driver that serves one range of a [`Drive`] for the tenure `tenure`.
#[derive(Debug)]
pub struct Lent {
    shared: Arc<Shared>,
    range: usize,
    tenure: u64,
}

/// A range's driver may call the native layer in these phases.
const CALLING: [SeatPhase; 3] = [SeatPhase::Lent, SeatPhase::Stopping, SeatPhase::Overdue];

impl Holder for Lent {
    const DRIVER: bool = false;

    fn loss_seen(&self) -> Option<ControllerEvent> {
        (self.shared.lost.load(Ordering::Acquire)).then_some(ControllerEvent::Reset)
    }

    fn lost(&self, event: ControllerEvent, code: Option<i32>) {
        if shared_cause(event, code) {
            self.shared.lost.store(true, Ordering::Release);
        }
    }

    fn turned(&self, phase: SeatPhase) -> bool {
        let from: &[SeatPhase] = match phase {
            SeatPhase::Stopping => &[SeatPhase::Lent],
            _ => &CALLING,
        };
        (self.shared).turn(self.range, Some(self.tenure), from, phase)
    }

    fn disabled(&self) -> bool {
        self.shared.disabled.load(Ordering::Acquire)
    }

    fn quiet(&self) -> bool {
        let word = self.shared.phases[self.range].load(Ordering::Acquire);
        let quiet = [SeatPhase::Overdue as u64, SeatPhase::Quiet as u64].contains(&(word & 7));
        word >> 3 == self.tenure && quiet
    }

    fn word(&self, own: LossWord) -> LossWord {
        own.beside(Arc::clone(&self.shared.lost))
    }

    fn proof(&self, lease: DeviceLease) -> DeviceStopped {
        lease.drained(self.tenure())
    }

    fn left(&self, lease: DeviceLease) {
        let kept = &self.shared.leases[self.range];
        let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.push((self.tenure, lease));
    }
}

impl Lent {
    fn tenure(&self) -> RangeTenure {
        RangeTenure {
            range: self.range,
            tenure: self.tenure,
        }
    }

    /// Stores `format` as the first range's report while this tenure of the first range may call the native
    /// layer. The method returns `true` exactly when it stores `format`.
    fn formatted(&self, format: FormatId) -> bool {
        self.shared.reported((self.range, self.tenure), format)
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        let tenure = Some(self.tenure);
        (self.shared).turn(self.range, tenure, &CALLING, SeatPhase::Ended);
    }
}

/// Polls once each of `pairs` that has a command out and certifies the terminals of each healthy poll.
/// A terminal that was staged before the call and is still uncertified sets the cell's `failed_write`.
///
/// # Safety
///
/// `ctrlr` is attached. The calling thread alone uses `pairs` and the cell of `slots`, whose records are
/// the commands of `pairs`.
pub(super) unsafe fn poll_out<N: Native>(
    ctrlr: NonNull<sys::spdk_nvme_ctrlr>,
    pairs: &[NonNull<sys::spdk_nvme_qpair>],
    slots: &mut Slots,
    depth: u32,
) -> Result<(), Option<i32>> {
    // SAFETY: no native call is in progress, and the caller alone uses the cell.
    let staging = unsafe { slots.staging() };
    staging.failed_write |= staging.staged() > staging.certified();
    for (pair, handle) in pairs.iter().enumerate() {
        // SAFETY: no native call is in progress, and the caller alone uses the cell.
        if unsafe { slots.staging() }.out(pair) == 0 {
            continue;
        }
        // SAFETY: no native call is in progress, and the caller alone uses the cell.
        unsafe { slots.staging() }.poll(Some(pair as u32));
        // SAFETY: the caller alone polls the pair, and its callbacks reach the cell alone.
        let rc = unsafe { N::process_completions(handle.as_ptr(), depth) };
        // SAFETY: `ctrlr` remains attached during the flag read.
        let failed = rc >= 0 && unsafe { N::is_failed(ctrlr.as_ptr()) };
        // SAFETY: the poll returned, so no callback runs.
        let staging = unsafe { slots.staging() };
        staging.poll(None);
        staging.took(pair, rc);
        if !certify::certifies(rc, failed) || staging.crossed != 0 {
            return Err((rc < 0).then_some(-rc));
        }
        staging.certify();
    }
    Ok(())
}

struct Timeouts {
    cells: Box<[(usize, *mut c_void)]>,
    holder: *mut c_void,
}

/// The controller's timeout callback: reports to the cell of the range that owns `qpair`, and to the
/// holder's cell for every other queue.
///
/// # Safety
///
/// `arg` is the [`Timeouts`] a [`Drive`] registered, whose cells are alive, and the calling thread is the
/// one that polls `qpair`, inside that poll.
unsafe extern "C" fn timed_out(
    arg: *mut c_void,
    ctrlr: *mut sys::spdk_nvme_ctrlr,
    qpair: *mut sys::spdk_nvme_qpair,
    cid: u16,
) {
    // SAFETY: the caller's contract; the table is read-only once registered.
    unsafe {
        let Some(table) = arg.cast::<Timeouts>().cast_const().as_ref() else {
            return;
        };
        let owns = |&&(pair, _): &&(usize, *mut c_void)| pair == qpair.addr();
        let cell = (table.cells.iter().find(owns)).map_or(table.holder, |&(_, cell)| cell);
        staging::timed_out(cell, ctrlr, qpair, cid);
    }
}

/// Why a [`Drive`] lends nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LendRefusal {
    /// The holder's driver is not running, holds a command or serves a part of the drive, holds a pair or
    /// reservation limits without the other, holds a pair with its medium gate closed, or holds an authority on a
    /// device with no reservations.
    Driver,
    /// The mapped entry names another device than the one the holder's driver attached.
    Entry,
    /// The controller granted fewer queue pairs than one for each range.
    Pairs {
        granted: u32,
        ranges: u32,
    },
    Slice(LimitsError),
    /// The configuration is invalid, or a range's table has no room beside the reservation commands.
    Config,
    Split,
    /// The range is lent, or the drive has no range of that index.
    Taken,
    /// The drive closes: a range did not drain, or the controller is lost.
    Closed,
    /// The device lock gave no share.
    Lock(std::io::ErrorKind),
    /// [`Drive::over`] could not read the drive's first two root slots, or [`Drive::waits`] holds the range back.
    Head,
    /// `First` withholds ranges above the first if the first range's tenure ends without a root-format report.
    First,
}

/// Inputs for [`Drive::over`]'s read of the first two root slots.
pub struct HeadRead<'r, 'a, 'b> {
    /// The registration that leased the holder's driver, with every page verified.
    pub registration: &'r ArenaRegistration<'a>,
    /// A buffer of that registration's arena, of one 4 KiB unit or more.
    pub buffer: Buffer<'b>,
    /// The metadata prefix of the drive's first range, in units.
    pub units: u64,
    /// The bound of one unit's read.
    pub bound: Duration,
}

fn read_head<N: Native>(
    disk: &mut SpdkDisk<'_, N>,
    head: HeadRead<'_, '_, '_>,
    ranges: &[(String, Slice)],
) -> Option<(HeadSlots, Vec<bool>)> {
    const UNIT: u32 = 4096;
    let HeadRead {
        registration,
        buffer,
        units,
        bound,
    } = head;
    let admitted = registration.id() == disk.registration && registration.is_ready();
    let memory = buffer.range(UNIT).ok();
    let memory = memory.filter(|memory| admitted && within(registration.range(), *memory))?;
    let buffer = ManuallyDrop::new(buffer);
    let facts = disk.facts.clone();
    let mut late = false;
    let mut slots = |base: u64| {
        HeadSlots::read(&facts, units, |unit| {
            let start = unit.checked_mul(u64::from(UNIT)).filter(|_| !late);
            let start = start.and_then(|start| start.checked_add(base));
            let device = start.and_then(|start| DeviceRange::new(start, UNIT).ok());
            let device = device.ok_or(())?;
            // SAFETY: the buffer is exclusive to this read from the submit to its terminal. The loop below picks
            // that terminal before the bytes are read, and a late read keeps the buffer out of its pool.
            unsafe { disk.submit(Data::Read, HEAD, device, memory, true) }.map_err(drop)?;
            let (began, mut out) = (Instant::now(), Vec::with_capacity(1));
            while out.is_empty() {
                if disk.state != State::Running || began.elapsed() > bound {
                    late = true;
                    return Err(());
                }
                disk.pick_completions(&mut CompletionSink::new(&mut out, 1));
            }
            let read = out[0].status.classify(UNIT) == Classification::Success;
            read.then(|| buffer.bytes()[..UNIT as usize].to_vec())
                .ok_or(())
        })
    };
    let first = slots(0);
    let rooted = |slots| matches!(slots, HeadSlots::Roots(..));
    let own = |(_, slice): &(String, Slice)| {
        slice.base > 0 && !rooted(first) && rooted(slots(slice.base))
    };
    let own = ranges.iter().map(own).collect();
    if late {
        disk.state = State::Gone(None);
        disk.loss.latch();
        return None;
    }
    drop(ManuallyDrop::into_inner(buffer));
    Some((first, own))
}

/// What [`Drive::turn`] left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    /// Every range is free, serves, or drains within its bound.
    Lending,
    /// The drive closes. The caller stops each owner that still serves, as at a planned end.
    Closing,
    /// The controller's disable is proven and its queue pairs are freed. The caller takes the stop proofs,
    /// undoes the arenas, detaches the drive and ends the process.
    Stopped,
    /// A driver can still call the native layer two bounds after the holder first saw its stop, or no
    /// register read proved the disable within one bound. The caller keeps the process, its memory, its
    /// lock and the boot's mark.
    Kept,
}

struct Range {
    name: String,
    slice: Slice,
    own: bool,
    slots: Slots,
    since: Option<u64>,
}

/// One range of a [`Drive`] for one tenure of its owner: the range's queue pairs and staging cell, a share
/// of the device lock, the mapped entry under the range's name, and copies of the attach's facts.
pub struct Seat<N: Native = Spdk> {
    holder: Lent,
    ctrlr: NonNull<sys::spdk_nvme_ctrlr>,
    ns: NonNull<sys::spdk_nvme_ns>,
    pci: NonNull<sys::spdk_pci_device>,
    pairs: Box<[NonNull<sys::spdk_nvme_qpair>]>,
    slots: Slots,
    limits: Limits,
    slice: Slice,
    facts: AttachFacts,
    acceptance: DeviceAcceptance,
    device: DeviceLock,
    entry: NvmeBinding,
    /// The holder's registered pair and the limits its attach checked (ONE-REGISTRANT).
    reservation: Option<(Pair, ReservationLimits)>,
    /// `head` holds the holder's reading of the drive's first two root slots.
    head: HeadSlots,
    _native: std::marker::PhantomData<N>,
}

// SAFETY: one thread uses a range's queue pairs and staging cell in each phase of the range's word. The
// thread that gives them up stores the next phase after its last use of them, and the thread that takes
// them reads that phase before its first use.
//
// | Phase word                    | Exclusive user of the range's queue pairs and staging cell          |
// |-------------------------------|---------------------------------------------------------------------|
// | `Free`                        | the holder, which lends them                                        |
// | `Lent`, `Stopping`, `Overdue` | the tenure's thread: the seat, and the driver made of it            |
// | `Quiet`                       | the holder, whose disable completes the open commands into the cell |
// | `Drained`                     | the holder, which frees the range                                   |
// | `Ended`                       | the holder, which polls the pairs and reads the cell                |
//
// The tenure's driver stores `Quiet` and `Drained`, and after either store it uses an empty cell of its own
// (`SpdkDisk::leave`). The driver's drop stores `Ended`. The controller, namespace and PCI handles stay
// allocated until the holder detaches, which DISABLE-LAST places after every driver's last native call.
unsafe impl<N: Native> Send for Seat<N> {}

impl<N: Native> Seat<N> {
    pub fn entry(&self) -> &NvmeBinding {
        &self.entry
    }

    pub fn slice(&self) -> Slice {
        self.slice
    }

    pub fn head(&self) -> HeadSlots {
        self.head
    }

    pub fn head_word(&self) -> HeadWord {
        HeadWord {
            shared: Arc::clone(&self.holder.shared),
            at: (self.holder.range, self.holder.tenure),
        }
    }
}

pub struct Drive<'l, N: Native = Spdk> {
    /// The holder's own driver, which attached the controller and stops and detaches it.
    disk: SpdkDisk<'l, N>,
    shared: Arc<Shared>,
    ranges: Box<[Range]>,
    /// Queue pairs of one range.
    per: usize,
    limits: Limits,
    entry: NvmeBinding,
    /// The reading of the drive's first two root slots that [`Drive::over`] took.
    head: HeadSlots,
    closing: Option<u64>,
    disabling: Option<u64>,
    mark: Option<BootMark>,
    _end: LossAtDrop,
}

struct LossAtDrop(Arc<Shared>);

impl Drop for LossAtDrop {
    fn drop(&mut self) {
        if !self.0.disabled.load(Ordering::Acquire) {
            self.0.lost.store(true, Ordering::Release);
        }
    }
}

impl<'l, N: Native> Drive<'l, N> {
    /// Splits the namespace of `disk` into `count` ranges, each named and placed by [`Split`] from
    /// `entry.volume` and `entry.capacity`, splits the queue pairs evenly over them, gives each range a
    /// staging cell for `config.queue_depth` commands, and, where `config.timeout_io_us` is `Some`, registers
    /// the controller's timeout callback over the table from queue pair to cell. `disk` attached the whole
    /// namespace of `entry` and holds no command.
    ///
    /// On a device with reservations `disk` holds its registered pair and passed its gate, so the holder's own
    /// reservation sequence ended, and each range keeps the name `entry.volume`. On every other device `disk`
    /// holds no pair and no authority.
    ///
    /// Each Report of a lent driver takes SPDK's bounce buffer from the DPDK heap on the owner's thread.
    /// [`ArenaRegistration::register_in`] requires that other threads keep the heap's size fixed, and `over`
    /// leaves that condition open for Reports.
    ///
    /// # Errors
    ///
    /// The refusal and `disk`, which the caller stops and detaches.
    pub fn over(
        mut disk: SpdkDisk<'l, N>,
        config: SpdkConfig,
        entry: &NvmeBinding,
        count: u8,
        head: HeadRead<'_, '_, '_>,
    ) -> Result<Self, (LendRefusal, Box<SpdkDisk<'l, N>>)> {
        let split = |disk: &mut SpdkDisk<'l, N>| {
            let idle = disk.state == State::Running && disk.staging().accepted() == 0;
            let whole = disk.slice == Slice::whole(disk.limits.capacity);
            let reserved = match (disk.own, disk.reservation_limits) {
                (Some(_), Some(_)) => !disk.medium_withheld,
                (None, None) => disk.authority.is_none(),
                _ => false,
            };
            if !idle || !whole || !reserved {
                return Err(LendRefusal::Driver);
            }
            if !config.is_valid() {
                return Err(LendRefusal::Config);
            }
            let held = &disk.facts.identity;
            let named = (entry.bdf.as_str(), entry.nsid, entry.serial.as_str());
            if named != (disk.address.as_str(), held.nsid, held.serial.as_str())
                || (entry.sector_size, entry.capacity) != (held.sector_size, held.capacity)
            {
                return Err(LendRefusal::Entry);
            }
            let range = |index| {
                let split = Split::new(count, index)?;
                let (base, length) = split.span(entry.capacity)?;
                let name = match disk.own {
                    Some(_) => entry.volume.clone(),
                    None => split.name(&entry.volume)?,
                };
                Some((name, Slice { base, length }))
            };
            let ranges: Option<Vec<(String, Slice)>> = (0..count.max(1)).map(range).collect();
            let ranges = ranges.ok_or(LendRefusal::Split)?;
            let granted = disk.pairs.len();
            let per = granted / ranges.len();
            if per == 0 {
                let (granted, ranges) = (granted as u32, ranges.len() as u32);
                return Err(LendRefusal::Pairs { granted, ranges });
            }
            for (_, slice) in &ranges {
                let placed = slice.on(disk.limits.capacity, |base| off_grain(&disk.facts, base));
                placed.map_err(LendRefusal::Slice)?;
            }
            let limits = disk.limits.over(config.queue_depth, per as u32);
            if (disk.reservation_limits).is_some_and(|share| !share_fits(share, &limits)) {
                return Err(LendRefusal::Config);
            }
            Ok((per, ranges))
        };
        let (per, ranges) = match split(&mut disk) {
            Ok(split) => split,
            Err(refusal) => return Err((refusal, Box::new(disk))),
        };
        let Some((head, own)) = read_head(&mut disk, head, &ranges) else {
            return Err((LendRefusal::Head, Box::new(disk)));
        };
        let limits = disk.limits.over(config.queue_depth, per as u32);
        let rings = disk.staging().rings();
        let parts = rings.chunks_exact(per).zip(own);
        let ranges: Box<[Range]> = (ranges.into_iter().zip(parts).enumerate())
            .map(|(index, ((name, slice), (rings, own)))| {
                let first = index * (per + 1) % 2;
                let turn = (first, AttachShape::second_pair_at(entry.kind));
                Range {
                    name,
                    slice,
                    own,
                    slots: Slots::preferring(limits.depth, rings, limits.commands, turn),
                    since: None,
                }
            })
            .collect();
        if let Some(io_us) = config.timeout_io_us {
            let cell = |(index, pair): (usize, &NonNull<sys::spdk_nvme_qpair>)| {
                (
                    pair.as_ptr().addr(),
                    ranges[index / per].slots.timeout_arg(),
                )
            };
            let cells = (disk.pairs.iter().take(per * ranges.len()).enumerate()).map(cell);
            let holder = disk.slots.as_ref().map(Slots::timeout_arg);
            let table = Box::leak(Box::new(Timeouts {
                cells: cells.collect(),
                holder: holder.unwrap_or(std::ptr::null_mut()),
            }));
            // SAFETY: the controller is attached and polled on this thread alone, since nothing is lent yet. The
            // table and the cells it names stay allocated for the life of the process.
            unsafe {
                N::register_timeout(
                    disk.ctrlr.as_ptr(),
                    io_us,
                    config.timeout_admin_us,
                    Some(timed_out),
                    std::ptr::from_mut(table).cast(),
                );
            }
        }
        let phases = ranges
            .iter()
            .map(|_| AtomicU64::new(SeatPhase::Free as u64));
        let shared = Arc::new(Shared {
            lost: Arc::default(),
            disabled: AtomicBool::new(false),
            phases: phases.collect(),
            leases: ranges.iter().map(|_| Mutex::default()).collect(),
            formatted: Mutex::default(),
        });
        Ok(Self {
            disk,
            _end: LossAtDrop(Arc::clone(&shared)),
            shared,
            ranges,
            per,
            limits,
            entry: entry.clone(),
            head,
            closing: None,
            disabling: None,
            mark: None,
        })
    }

    /// Keeps `laid`, the boot's mark of the drive's state directory, until [`detach`](Self::detach) hands
    /// it back behind the proven stop.
    #[must_use]
    pub fn marked(mut self, laid: BootMark) -> Self {
        self.mark = Some(laid);
        self
    }

    /// Lends range `range` for one tenure.
    ///
    /// # Errors
    ///
    /// `Closed` for a drive that closes, `Lock` where the device lock gives no share, and `Taken` for a
    /// range that is not [`SeatPhase::Free`].
    pub fn lend(&mut self, range: usize) -> Result<Seat<N>, LendRefusal> {
        if self.closing.is_some() || self.shared.lost.load(Ordering::Acquire) {
            return Err(LendRefusal::Closed);
        }
        let (Some(held), Some(device)) = (self.ranges.get(range), &self.disk.device) else {
            return Err(LendRefusal::Taken);
        };
        let head = match self.head() {
            head @ HeadSlots::Roots(..) => head,
            _ if held.own => HeadSlots::Own,
            head => head,
        };
        if self.waits(range) {
            let first = self.shared.phases[0].load(Ordering::Acquire);
            let over = first >> 3 > 0 && first & 7 == SeatPhase::Free as u64;
            return Err(match over {
                true => LendRefusal::First,
                false => LendRefusal::Head,
            });
        }
        let device = (device.share()).map_err(|error| LendRefusal::Lock(error.kind()))?;
        let Some(tenure) = self.shared.lend(range) else {
            return Err(LendRefusal::Taken);
        };
        let mut facts = self.disk.facts.clone();
        facts.identify.grant(super::QueueGrant {
            entries: self.limits.io_queue_size,
            commands: self.limits.commands,
            pairs: self.per as u32,
            part: self.limits.transfer,
        });
        Ok(Seat {
            holder: Lent {
                shared: Arc::clone(&self.shared),
                range,
                tenure,
            },
            ctrlr: self.disk.ctrlr,
            ns: self.disk.ns,
            pci: self.disk.pci,
            pairs: self.disk.pairs[range * self.per..][..self.per].into(),
            slots: held.slots.share(),
            limits: self.limits,
            slice: held.slice,
            facts,
            acceptance: self.disk.acceptance.clone(),
            device,
            entry: NvmeBinding {
                volume: held.name.clone(),
                ..self.entry.clone()
            },
            reservation: self.disk.own.zip(self.disk.reservation_limits),
            head,
            _native: std::marker::PhantomData,
        })
    }

    pub fn close(&mut self, now: u64) {
        self.closing.get_or_insert(now);
    }

    /// Whether the holder registered a pair, so range 0's owner serves under the holder's tenure and the owner of each
    /// other range follows it.
    pub fn leads(&self) -> bool {
        self.disk.own.is_some()
    }

    pub fn waits(&self, range: usize) -> bool {
        let own = self.ranges.get(range).is_some_and(|held| held.own);
        range > 0 && !own && !matches!(self.head(), HeadSlots::Roots(..))
    }

    pub fn head(&self) -> HeadSlots {
        let formatted = &self.shared.formatted;
        let formatted = *formatted.lock().unwrap_or_else(PoisonError::into_inner);
        formatted.map_or(self.head, |format| HeadSlots::Roots(format, None))
    }

    pub fn ended_proof(&mut self, range: usize) -> Option<DeviceStopped> {
        let kept = self.shared.leases.get(range)?;
        let word = self.shared.phases[range].load(Ordering::Acquire);
        let ended = self.disk.state == State::Stopped || word & 7 == SeatPhase::Free as u64;
        let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
        let proven = |(tenure, _): &(u64, DeviceLease)| ended || *tenure < word >> 3;
        let at = kept.iter().position(proven)?;
        let (tenure, lease) = kept.swap_remove(at);
        Some(lease.drained(RangeTenure { range, tenure }))
    }
}

impl<'l, N: Native> Drive<'l, N> {
    /// One turn of the holder at `now`, microseconds of a clock that counts suspended time and never steps
    /// back. It frees each drained range, polls the queue pairs of each ended one, starts a range's bound at
    /// its first sight of the range's stop, end or the controller's loss, and closes the drive where a range
    /// passes [`DRAIN_BOUND_US`] undrained, gave up undrained, or the controller is lost. A closing drive
    /// starts the controller's disable once no range's driver can call the native layer (DISABLE-LAST).
    pub fn turn(&mut self, now: u64) -> Turn {
        if self.disk.state == State::Stopped {
            return Turn::Stopped;
        }
        if self.shared.lost.load(Ordering::Acquire) {
            self.closing.get_or_insert(now);
        }
        for range in 0..self.ranges.len() {
            match self.shared.phase(range) {
                SeatPhase::Drained => {
                    self.ranges[range].since = None;
                    self.shared
                        .turn(range, None, &[SeatPhase::Drained], SeatPhase::Free);
                }
                SeatPhase::Quiet => _ = self.closing.get_or_insert(now),
                SeatPhase::Ended => self.reap(range, now),
                SeatPhase::Free | SeatPhase::Lent | SeatPhase::Stopping | SeatPhase::Overdue => {}
            }
        }
        let (mut calling, mut stuck) = (false, false);
        for range in 0..self.ranges.len() {
            let phase = self.shared.phase(range);
            if !CALLING.contains(&phase) {
                continue;
            }
            calling = true;
            if phase == SeatPhase::Lent && self.closing.is_none() {
                continue;
            }
            let waited = now.saturating_sub(*self.ranges[range].since.get_or_insert(now));
            if waited >= DRAIN_BOUND_US {
                self.closing.get_or_insert(now);
                (self.shared).turn(
                    range,
                    None,
                    &[SeatPhase::Lent, SeatPhase::Stopping],
                    SeatPhase::Overdue,
                );
            }
            stuck |= waited >= 2 * DRAIN_BOUND_US;
        }
        if self.closing.is_none() {
            return Turn::Lending;
        }
        if calling {
            return if stuck { Turn::Kept } else { Turn::Closing };
        }
        let began = *self.disabling.get_or_insert(now);
        match self.disk.quiesce() {
            QuiesceStatus::Stopped => {
                self.shared.disabled.store(true, Ordering::Release);
                Turn::Stopped
            }
            _ if now.saturating_sub(began) >= DRAIN_BOUND_US => Turn::Kept,
            _ => Turn::Closing,
        }
    }

    /// Drains range `range`, whose driver was dropped with the range still lent: drops its held reads, polls
    /// its queue pairs once and frees the range where every record ended in a healthy poll with no failed
    /// write. A closing drive polls nothing: the disable ends the range's commands.
    fn reap(&mut self, range: usize, now: u64) {
        let late =
            now.saturating_sub(*self.ranges[range].since.get_or_insert(now)) >= DRAIN_BOUND_US;
        if self.closing.is_some() {
            return;
        }
        let pairs = &self.disk.pairs[range * self.per..][..self.per];
        let (ctrlr, slots) = (self.disk.ctrlr, &mut self.ranges[range].slots);
        // SAFETY: the range reads `SeatPhase::Ended`, which the drop of its driver stored, so this thread alone
        // uses its queue pairs and its cell, and the controller is attached.
        let (polled, staging) = unsafe {
            slots.staging().drop_held();
            (
                poll_out::<N>(ctrlr, pairs, slots, self.limits.depth),
                slots.staging(),
            )
        };
        let lost = staging.event.is_some()
            || matches!(polled, Err(code) if shared_cause(ControllerEvent::Reset, code));
        let open = polled.is_err() || staging.accepted() != staging.certified();
        if lost {
            self.shared.lost.store(true, Ordering::Release);
        }
        if lost || (open && late) || (!open && staging.failed_write) {
            self.shared
                .turn(range, None, &[SeatPhase::Ended], SeatPhase::Quiet);
            self.closing.get_or_insert(now);
        } else if !open {
            staging.discard();
            self.ranges[range].since = None;
            self.shared
                .turn(range, None, &[SeatPhase::Ended], SeatPhase::Free);
        }
    }

    /// The stop proof for the registration that leased the holder's driver, once a turn returned
    /// [`Turn::Stopped`].
    pub fn stop_proof(&mut self) -> Option<DeviceStopped> {
        self.disk.stop_proof()
    }

    /// Detaches the stopped controller and hands back the boot's mark, which its caller lifts.
    ///
    /// # Errors
    ///
    /// The drive, as [`SpdkDisk::detach`] refuses its driver.
    pub fn detach(
        self,
        undone: &crate::native::Unregistered,
    ) -> Result<Option<BootMark>, Box<Self>> {
        match self.disk.detach(undone) {
            Ok(()) => Ok(self.mark),
            Err(disk) => Err(Box::new(Self { disk, ..self })),
        }
    }
}

impl<'l, N: Native> SpdkDisk<'l, N, Lent> {
    pub fn head_formatted(&self, format: FormatId) -> bool {
        self.holder.formatted(format)
    }

    /// The driver of `seat`'s range for one tenure, on the calling thread, with a lease from `registration`
    /// and `record` installed as its authority, which closes the medium gate until a gate pass for its pair.
    ///
    /// # Errors
    ///
    /// `Authority(AdmissionError::Instance)` for a host whose instance is unreadable, and
    /// `Authority(AdmissionError::Binding)` for a record of another instance or of another volume than the
    /// seat's entry names, which is the drive's mapped entry under the range's name.
    /// `Authority(AdmissionError::Key)` for a record of another pair than the seat's (ONE-REGISTRANT). The seat
    /// is dropped, and the holder's next turn frees its range.
    pub fn lent(
        seat: Seat<N>,
        (host, _lock): (&Host, &'l OwnerLock),
        registration: &mut ArenaRegistration<'_>,
        record: LocalRecord,
    ) -> Result<Self, SpdkAttachError> {
        let Some((instance, _)) = host.shown_instance_and_boot() else {
            return Err(SpdkAttachError::Authority(AdmissionError::Instance));
        };
        let binding = record.binding();
        if binding.instance != instance || binding.volume != seat.entry.volume {
            return Err(SpdkAttachError::Authority(AdmissionError::Binding));
        }
        if (seat.reservation).is_some_and(|(own, _)| own != record.pair()) {
            return Err(SpdkAttachError::Authority(AdmissionError::Key));
        }
        Ok(Self::seated(seat, registration, record))
    }

    fn seated(
        seat: Seat<N>,
        registration: &mut ArenaRegistration<'_>,
        record: LocalRecord,
    ) -> Self {
        let mut disk = Self::leased(seat, registration);
        disk.install_authority(record);
        disk
    }

    fn leased(seat: Seat<N>, registration: &mut ArenaRegistration<'_>) -> Self {
        let lease = registration.range_attached(seat.holder.tenure());
        // SAFETY: the seat's controller stays valid while the seat's holder keeps it attached.
        let segments = unsafe { N::pointers(seat.ctrlr.as_ptr()) }.segments();
        Self {
            authority: None,
            ctrlr: seat.ctrlr,
            ns: seat.ns,
            segments,
            reaps: super::completion_cap(seat.limits.io_queue_size),
            pairs: seat.pairs,
            ring_memory: Vec::new(),
            turn: 0,
            lane: None,
            pci: seat.pci,
            picks_to_removal_read: super::PICKS_BEFORE_REMOVAL_READ,
            slots: Some(seat.slots),
            limits: seat.limits,
            part: seat.limits.transfer,
            pace: super::super::super::parts::Pace::at(None),
            attached: Instant::now(),
            slice: seat.slice,
            reservation_limits: seat.reservation.map(|(_, limits)| limits),
            own: None,
            state: State::Running,
            loss: super::LossLatch::default(),
            drained: false,
            registered: None,
            medium_withheld: false,
            reservation_registered: None,
            registration: lease.registration(),
            ready: registration.readiness(),
            lease: Some(lease),
            address: seat.entry.bdf.clone(),
            nsid: seat.entry.nsid,
            statistics: Arc::default(),
            log_page: super::LogPage::None,
            notes: super::DeviceNotes::default(),
            host_id: None,
            stop: None,
            event: None,
            device: Some(seat.device),
            facts: seat.facts,
            acceptance: seat.acceptance,
            #[cfg(test)]
            stall: None,
            holder: seat.holder,
            _lock: std::marker::PhantomData,
            _owner_thread: std::marker::PhantomData,
            _native: std::marker::PhantomData,
        }
    }
}

/// The lent-range driver holds its device lease before authority installation.
pub struct Leased<'l, N: Native = Spdk> {
    disk: SpdkDisk<'l, N, Lent>,
    entry: NvmeBinding,
    /// The seat's pair (ONE-REGISTRANT).
    own: Option<Pair>,
}

impl<'l, N: Native> Leased<'l, N> {
    pub fn new(
        seat: Seat<N>,
        _lock: &'l OwnerLock,
        registration: &mut ArenaRegistration<'_>,
    ) -> Self {
        let entry = seat.entry.clone();
        let own = seat.reservation.map(|(own, _)| own);
        Self {
            disk: SpdkDisk::leased(seat, registration),
            entry,
            own,
        }
    }

    pub fn entry(&self) -> &NvmeBinding {
        &self.entry
    }

    pub fn into_disk(self) -> SpdkDisk<'l, N, Lent> {
        self.disk
    }

    pub(in crate::storage::device::spdk) fn installed(
        self,
        authority: crate::bind::AttachAuthority,
    ) -> Result<SpdkDisk<'l, N, Lent>, Box<SpdkDisk<'l, N, Lent>>> {
        let Self {
            mut disk,
            entry,
            own,
        } = self;
        if authority.mapped() != &entry || own.is_some_and(|own| own != authority.pair()) {
            return Err(Box::new(disk));
        }
        disk.install_authority(authority.into_record());
        Ok(disk)
    }
}

#[cfg(test)]
#[path = "drive_tests.rs"]
mod tests;
