//! `Fronted` puts [`SpdkDisk`] between a command table and the simulated device, for the `hit_beside` case.
//!
//! The driver admits reads and writes, assigns them to queue pairs, and stages them. The native layer [`Front`]
//! submits each to the simulated device under the table's token and holds its completion on its pair until the
//! driver polls that pair. Reservation commands go to the simulated device. With zero pairs, every call goes to
//! the simulated device.
//!
//! Time in the simulated device and in the layer's tables counts as `device_double`. The driver's code counts as
//! `driver` when that probe is open, and as the caller's piece when it is masked.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::ptr::NonNull;

use spdk_sys as sys;

use super::super::disk::{
    CommandToken, Completion, CompletionSink, Disk, DmaRange, LossWord, QuiesceStatus,
    RefusalReason, SubmitRefusal,
};
use super::super::geometry::{DeviceGeometry, DeviceRange};
use super::super::identify::AttachFacts;
use super::super::reservation::{ReportError, ReservationCommand, ReservationLimits};
use super::super::sim::SimDisk;
use super::super::status::Classification;
use super::disk::{SCRIPTED_QPAIR, SpdkDisk};
use super::limits::NamespaceFacts;
use super::native::Native;
use crate::native::Readiness;
use crate::probe;

const PAIRS: usize = 4;
const ENTRIES: u32 = 128;
const FAILED: u16 = 0x06 << 1;
const STASHED: usize = 256;

#[derive(Clone, Copy)]
struct Stashed {
    payload: usize,
    token: u64,
    device: DeviceRange,
    memory: DmaRange,
    at: u64,
}

struct Stash {
    slots: [Option<Stashed>; STASHED],
    next: usize,
}

impl Stash {
    fn put(&mut self, stashed: Stashed) {
        for _ in 0..STASHED {
            let at = self.next;
            self.next = if at + 1 == STASHED { 0 } else { at + 1 };
            if self.slots[at].is_none() {
                self.slots[at] = Some(stashed);
                return;
            }
        }
        panic!("more commands are out than the stash holds");
    }

    fn take(&mut self, payload: usize) -> Option<Stashed> {
        let held = |slot: &Option<Stashed>| slot.is_some_and(|stashed| stashed.payload == payload);
        let at = self.slots.iter().position(held)?;
        self.slots[at].take()
    }
}

type Callback = sys::spdk_nvme_cmd_cb;

struct Command {
    pair: usize,
    write: bool,
    len: u32,
    start: u64,
    end: u64,
    callback: Callback,
    arg: *mut c_void,
}

struct Parked {
    callback: Callback,
    arg: *mut c_void,
    status: u16,
    write: bool,
    seq: u64,
    pick: u64,
    at: u64,
}

#[derive(Default)]
struct Back {
    commands: HashMap<u64, Command>,
    parked: [VecDeque<Parked>; PAIRS],
    reserved: VecDeque<Completion>,
    scratch: Vec<Completion>,
    out_reads: [u64; PAIRS],
    out_writes: [u64; PAIRS],
    firsts: HashMap<u64, usize>,
    seconds: HashMap<u64, usize>,
    seq: u64,
    delivered: u64,
    pick: u64,
    polled: u32,
    transfer: u32,
}

#[derive(Default)]
struct Flags {
    sim: Cell<Option<NonNull<SimDisk>>>,
    pick: Cell<u64>,
    out: Cell<u32>,
    parked: Cell<u32>,
    reserved: Cell<u32>,
    sim_drained: Cell<bool>,
}

thread_local! {
    static BACK: RefCell<Back> = RefCell::default();
    static FLAGS: Flags = Flags::default();
    static BATCH: RefCell<Vec<(Callback, *mut c_void, u16)>> = const { RefCell::new(Vec::new()) };
    static STASH: RefCell<Stash> = const {
        RefCell::new(Stash {
            slots: [None; STASHED],
            next: 0,
        })
    };
    static UNRUNG: RefCell<Vec<(usize, u64, u64, bool)>> = const { RefCell::new(Vec::new()) };
}

/// A read's hold time runs from driver acceptance (`accepted`) to the modeled device start (`now`).
fn count_hold(accepted: u64, now: u64) {
    let waited = now.saturating_sub(accepted);
    probe::count(probe::C_QP_HOLD_NS, waited);
    probe::count(probe::C_QP_HOLD_1US, u64::from(waited >= 1_000));
    probe::count(probe::C_QP_HOLD_10US, u64::from(waited >= 10_000));
    probe::qp_peak(12, waited);
}

/// When `probe::model()` and `probe::doorbell()` are true, the next completion poll of `pair` supplies the modeled device start time for each pending native command on that pair.
fn ring(pair: usize) {
    if !probe::doorbell() || !probe::model() {
        return;
    }
    let now = probe::vnow();
    UNRUNG.with_borrow_mut(|unrung| {
        unrung.retain(|&(at, token, accepted, write)| {
            if at != pair {
                return true;
            }
            probe::note_native(token, now);
            if !write {
                count_hold(accepted, probe::vclock());
            }
            false
        });
    });
}

impl Back {
    fn enter(&mut self, pick: u64) {
        if self.pick == pick {
            return;
        }
        if self.pick != 0 {
            probe::count(probe::C_QP_PICKS, 1);
            let polled = (self.polled as usize).min(3);
            probe::count(probe::C_QP_PICKS_POLLED_0 + polled, 1);
            let held: usize = self.parked.iter().map(VecDeque::len).sum();
            if held > 0 {
                probe::count(probe::C_QP_HELD, held as u64);
                probe::count(probe::C_QP_HELD_PICKS, 1);
            }
        }
        self.pick = pick;
        self.polled = 0;
        self.pump();
    }

    fn pump(&mut self) {
        let Some(sim) = FLAGS.with(|flags| flags.sim.get()) else {
            return;
        };
        // SAFETY: `Fronted` stored the pointer to its boxed device at the start of the enclosing call and holds no reference to the device until that call returns.
        let sim = unsafe { &mut *sim.as_ptr() };
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.clear();
        let room = scratch.capacity();
        sim.pick_completions(&mut CompletionSink::new(&mut scratch, room));
        FLAGS.with(|flags| flags.sim_drained.set(sim.drained()));
        let at = if probe::model() { probe::vclock() } else { 0 };
        let (mut parked, mut reserved) = (0, 0);
        for completion in scratch.drain(..) {
            match self.commands.remove(&completion.token.raw()) {
                Some(command) => {
                    let ok = completion.status.classify(command.len) == Classification::Success;
                    self.seq += 1;
                    self.parked[command.pair].push_back(Parked {
                        callback: command.callback,
                        arg: command.arg,
                        status: if ok { 0 } else { FAILED },
                        write: command.write,
                        seq: self.seq,
                        pick: self.pick,
                        at,
                    });
                    parked += 1;
                }
                None => {
                    self.reserved.push_back(completion);
                    reserved += 1;
                }
            }
        }
        self.scratch = scratch;
        FLAGS.with(|flags| {
            flags.parked.set(flags.parked.get() + parked);
            flags.reserved.set(flags.reserved.get() + reserved);
        });
    }

    fn hand(&mut self, sink: &mut CompletionSink<'_>) {
        let mut handed = 0;
        while sink.remaining() > 0 {
            let Some(completion) = self.reserved.pop_front() else {
                break;
            };
            let pushed = sink.push(completion);
            debug_assert!(pushed.is_ok());
            handed += 1;
        }
        FLAGS.with(|flags| flags.reserved.set(flags.reserved.get() - handed));
    }

    fn reap(&mut self, pair: usize, limit: usize, batch: &mut Vec<(Callback, *mut c_void, u16)>) {
        self.enter(FLAGS.with(|flags| flags.pick.get()));
        probe::count(probe::C_QP_POLLS, 1);
        self.polled += 1;
        let now = if probe::model() { probe::vclock() } else { 0 };
        while batch.len() < limit {
            let Some(entry) = self.parked[pair].pop_front() else {
                break;
            };
            if entry.pick < self.pick {
                probe::count(probe::C_QP_LATE, 1);
                let waited = now.saturating_sub(entry.at);
                probe::count(probe::C_QP_LATE_NS, waited);
                probe::count(probe::C_QP_LATE_10US, u64::from(waited >= 10_000));
            }
            if entry.seq < self.delivered {
                probe::count(probe::C_QP_INVERSIONS, 1);
            } else {
                self.delivered = entry.seq;
            }
            let out = match entry.write {
                true => &mut self.out_writes[pair],
                false => &mut self.out_reads[pair],
            };
            *out -= 1;
            batch.push((entry.callback, entry.arg, entry.status));
        }
        let reaped = batch.len() as u32;
        FLAGS.with(|flags| {
            flags.out.set(flags.out.get() - reaped);
            flags.parked.set(flags.parked.get() - reaped);
        });
    }

    fn accept(&mut self, pair: usize, token: u64, device: DeviceRange, command: Command) {
        let write = command.write;
        if !write {
            let (start, end) = (device.start(), device.end());
            let touches =
                |other: &&Command| !other.write && (other.end == start || other.start == end);
            let (mut out, mut split) = (false, false);
            for other in self.commands.values().filter(touches) {
                out = true;
                split |= other.pair != pair;
            }
            probe::count(probe::C_QP_TOUCH_OUT, u64::from(out));
            probe::count(probe::C_QP_TOUCH_SPLIT, u64::from(split));
        }
        self.commands.insert(token, command);
        FLAGS.with(|flags| flags.out.set(flags.out.get() + 1));
        let at = pair.min(PAIRS - 1);
        if write {
            probe::count(probe::C_QP_WRITES_0 + at, 1);
            self.out_writes[at] += 1;
        } else {
            probe::count(probe::C_QP_READS_0 + at, 1);
            probe::count(
                probe::C_QP_READS_BESIDE_WRITES,
                u64::from(self.out_writes[at] > 0),
            );
            self.out_reads[at] += 1;
            let other = if device.byte_len() == self.transfer {
                let other = self.seconds.remove(&device.end());
                match other {
                    Some(_) => probe::count(probe::C_QP_PIECES_SECOND_AHEAD, 1),
                    None => _ = self.firsts.insert(device.end(), at),
                }
                other
            } else {
                let other = self.firsts.remove(&device.start());
                match other {
                    Some(_) => probe::count(probe::C_QP_PIECES_FIRST_AHEAD, 1),
                    None => _ = self.seconds.insert(device.start(), at),
                }
                other
            };
            match other {
                Some(other) if other == at => probe::count(probe::C_QP_PIECES_SAME, 1),
                Some(_) => probe::count(probe::C_QP_PIECES_SPLIT, 1),
                None => {}
            }
        }
        probe::qp_peak(at, self.out_reads[at] + self.out_writes[at]);
        probe::qp_peak(4 + at, self.out_reads[at]);
        probe::qp_peak(8 + at, self.out_writes[at]);
    }
}

fn submit(
    write: bool,
    qpair: *mut sys::spdk_nvme_qpair,
    payload: *mut c_void,
    callback: Callback,
    arg: *mut c_void,
) -> i32 {
    let pair = qpair.addr() - SCRIPTED_QPAIR;
    let _p = probe::scope(probe::DEV);
    let stashed = STASH.with_borrow_mut(|stash| stash.take(payload.addr()));
    let (Some(sim), Some(stashed)) = (FLAGS.with(|flags| flags.sim.get()), stashed) else {
        return -libc::EINVAL;
    };
    let (token, device, memory) = (stashed.token, stashed.device, stashed.memory);
    if probe::model() && probe::doorbell() {
        UNRUNG.with_borrow_mut(|unrung| unrung.push((pair, token, stashed.at, write)));
    } else if probe::model() {
        probe::note_native(token, probe::vnow());
        if !write {
            count_hold(stashed.at, probe::vclock());
        }
    }
    // SAFETY: as in `Back::pump`.
    let sim = unsafe { &mut *sim.as_ptr() };
    let token_of = CommandToken::from_raw(token);
    // SAFETY: the table's contract for this command passes through the driver unchanged.
    let submitted = unsafe {
        match write {
            true => sim.submit_write(token_of, device, memory),
            false => sim.submit_read(token_of, device, memory),
        }
    };
    match submitted {
        Ok(()) => {
            let command = Command {
                pair,
                write,
                len: device.byte_len(),
                start: device.start(),
                end: device.end(),
                callback,
                arg,
            };
            BACK.with_borrow_mut(|back| back.accept(pair, token, device, command));
            0
        }
        Err(refusal) => match refusal.reason {
            RefusalReason::QueueFull => -libc::ENOMEM,
            RefusalReason::DeviceGone => -libc::ENXIO,
            _ => -libc::EINVAL,
        },
    }
}

pub(crate) struct Front;

// SAFETY: the layer runs each accepted command's callback once, inside a completion poll, on the driver's thread.
unsafe impl Native for Front {
    unsafe fn read(
        _: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut c_void,
        _: u64,
        _: u32,
        callback: Callback,
        arg: *mut c_void,
    ) -> i32 {
        submit(false, qpair, payload, callback, arg)
    }

    unsafe fn write(
        _: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut c_void,
        _: u64,
        _: u32,
        callback: Callback,
        arg: *mut c_void,
    ) -> i32 {
        submit(true, qpair, payload, callback, arg)
    }

    unsafe fn process_completions(qpair: *mut sys::spdk_nvme_qpair, limit: u32) -> i32 {
        let pair = qpair.addr() - SCRIPTED_QPAIR;
        ring(pair);
        BATCH.with_borrow_mut(|batch| {
            {
                let _p = probe::scope(probe::DEV);
                BACK.with_borrow_mut(|back| back.reap(pair, limit as usize, batch));
            }
            let reaped = batch.len();
            for (callback, arg, status) in batch.drain(..) {
                let mut cpl = sys::spdk_nvme_cpl::default();
                cpl.__bindgen_anon_1.status_raw = status;
                if let Some(callback) = callback {
                    // SAFETY: `arg` is the driver's context for a command it submitted, and this is that command's one callback.
                    unsafe { callback(arg, &raw const cpl) };
                }
            }
            reaped as i32
        })
    }

    unsafe fn is_failed(_: *mut sys::spdk_nvme_ctrlr) -> bool {
        false
    }

    unsafe fn release_requested(_: *mut sys::spdk_pci_device) -> bool {
        false
    }

    unsafe fn connect_options(_: &mut sys::spdk_nvme_ctrlr_opts, _: Option<[u8; 16]>) {
        unreachable!("the fronted driver connects nothing")
    }

    unsafe fn connect(
        _: &sys::spdk_nvme_transport_id,
        _: &sys::spdk_nvme_ctrlr_opts,
    ) -> *mut sys::spdk_nvme_ctrlr {
        unreachable!("the fronted driver connects nothing")
    }

    fn kept_controllers() -> u64 {
        0
    }

    fn one_controller() -> bool {
        false
    }

    unsafe fn reservation_register(
        _: *mut sys::spdk_nvme_ns,
        _: *mut sys::spdk_nvme_qpair,
        _: *mut sys::spdk_nvme_reservation_register_data,
        _: u32,
        _: u32,
        _: Callback,
        _: *mut c_void,
    ) -> i32 {
        unreachable!("reservation commands go to the simulated device")
    }

    unsafe fn reservation_report(
        _: *mut sys::spdk_nvme_ns,
        _: *mut sys::spdk_nvme_qpair,
        _: *mut c_void,
        _: u32,
        _: Callback,
        _: *mut c_void,
    ) -> i32 {
        unreachable!("reservation commands go to the simulated device")
    }

    unsafe fn reservation_acquire(
        _: *mut sys::spdk_nvme_ns,
        _: *mut sys::spdk_nvme_qpair,
        _: *mut sys::spdk_nvme_reservation_acquire_data,
        _: u32,
        _: u32,
        _: Callback,
        _: *mut c_void,
    ) -> i32 {
        unreachable!("reservation commands go to the simulated device")
    }

    unsafe fn controller_data(_: *mut sys::spdk_nvme_ctrlr) -> *const sys::spdk_nvme_ctrlr_data {
        unreachable!("the fronted driver identifies nothing")
    }

    unsafe fn pci_device(
        _: *mut sys::spdk_nvme_ctrlr,
    ) -> Option<(NonNull<sys::spdk_pci_device>, (u16, u16))> {
        unreachable!("the fronted driver identifies nothing")
    }

    unsafe fn first_active_namespace(_: *mut sys::spdk_nvme_ctrlr) -> u32 {
        unreachable!("the fronted driver identifies nothing")
    }

    unsafe fn next_active_namespace(_: *mut sys::spdk_nvme_ctrlr, _: u32) -> u32 {
        unreachable!("the fronted driver identifies nothing")
    }

    unsafe fn namespace(_: *mut sys::spdk_nvme_ctrlr, _: u32) -> *mut sys::spdk_nvme_ns {
        unreachable!("the fronted driver identifies nothing")
    }

    unsafe fn namespace_data(_: *mut sys::spdk_nvme_ns) -> *const sys::spdk_nvme_ns_data {
        unreachable!("the fronted driver identifies nothing")
    }

    unsafe fn namespace_facts(
        _: *mut sys::spdk_nvme_ctrlr,
        _: *mut sys::spdk_nvme_ns,
        _: &mut sys::spdk_nvme_io_qpair_opts,
    ) -> NamespaceFacts {
        unreachable!("the fronted driver identifies nothing")
    }

    unsafe fn alloc_io_qpair(
        _: *mut sys::spdk_nvme_ctrlr,
        _: &sys::spdk_nvme_io_qpair_opts,
    ) -> *mut sys::spdk_nvme_qpair {
        unreachable!("the fronted driver allocates no pair")
    }

    unsafe fn register_timeout(
        _: *mut sys::spdk_nvme_ctrlr,
        _: u64,
        _: u64,
        _: sys::spdk_nvme_timeout_cb,
        _: *mut c_void,
    ) {
    }

    unsafe fn disconnect(_: *mut sys::spdk_nvme_ctrlr) -> i32 {
        unreachable!("the fronted driver is never stopped")
    }

    unsafe fn process_admin_completions(_: *mut sys::spdk_nvme_ctrlr) -> i32 {
        0
    }

    unsafe fn registers(_: *mut sys::spdk_nvme_ctrlr) -> (u32, u32) {
        unreachable!("the fronted driver is never stopped")
    }

    unsafe fn free_io_qpair(_: *mut sys::spdk_nvme_qpair) -> i32 {
        unreachable!("the fronted driver is never stopped")
    }

    unsafe fn detach(_: *mut sys::spdk_nvme_ctrlr) -> i32 {
        unreachable!("the fronted driver is never stopped")
    }

    unsafe fn get_feature(
        _: *mut sys::spdk_nvme_ctrlr,
        _: u8,
        _: u32,
        _: *mut c_void,
        _: u32,
        _: Callback,
        _: *mut c_void,
    ) -> i32 {
        unreachable!("the fronted driver sends no admin command")
    }

    unsafe fn set_feature(
        _: *mut sys::spdk_nvme_ctrlr,
        _: u8,
        _: u32,
        _: *mut c_void,
        _: u32,
        _: Callback,
        _: *mut c_void,
    ) -> i32 {
        unreachable!("the fronted driver sends no admin command")
    }

    unsafe fn get_log_page(
        _: *mut sys::spdk_nvme_ctrlr,
        _: u8,
        _: u32,
        _: *mut c_void,
        _: u32,
        _: Callback,
        _: *mut c_void,
    ) -> i32 {
        unreachable!("the fronted driver sends no admin command")
    }
}

pub(crate) struct Fronted {
    sim: Box<SimDisk>,
    spdk: Option<SpdkDisk<'static, Front>>,
    drained: bool,
}

impl Fronted {
    pub(crate) fn over(sim: SimDisk, pairs: u32) -> Self {
        let geometry = sim.geometry();
        let spdk = (pairs > 0).then(|| {
            let facts = NamespaceFacts {
                active: true,
                sector_size: geometry.block_size,
                sectors: geometry.capacity / u64::from(geometry.block_size),
                metadata_size: 0,
                protection_type: 0,
                max_transfer: geometry.max_transfer,
                boundary: 0,
                max_queue_size: ENTRIES,
            };
            let depth = geometry.queue_depth;
            let limits = (facts.limits(depth))
                .expect("the simulated device's geometry gives the driver its limits")
                .over(depth, pairs);
            BACK.with_borrow_mut(|back| {
                back.transfer = geometry.max_transfer;
                back.scratch = Vec::with_capacity(2 * depth as usize + 16);
            });
            let mut disk = SpdkDisk::<Front>::scripted_with(
                "fronted:hit-beside",
                (limits, pairs),
                None,
                Readiness::verified(),
            );
            if !probe::hold_off()
                && let Some(facts) = sim.attach_facts().cloned()
            {
                disk.set_facts_as(crate::bind::DeviceKind::Nvme, facts);
            }
            disk
        });
        Self {
            sim: Box::new(sim),
            spdk,
            drained: false,
        }
    }
}

impl Fronted {
    /// # Safety
    ///
    /// The contract of [`Disk::submit_read`] or [`Disk::submit_write`].
    unsafe fn submit(
        &mut self,
        write: bool,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        let Some(spdk) = &mut self.spdk else {
            // SAFETY: the caller's contract.
            return unsafe {
                match write {
                    true => self.sim.submit_write(token, device, memory),
                    false => self.sim.submit_read(token, device, memory),
                }
            };
        };
        spdk.mark_verified(memory);
        let sim = NonNull::from(&mut *self.sim);
        FLAGS.with(|flags| flags.sim.set(Some(sim)));
        let payload = memory.addr().as_ptr().addr();
        let at = if probe::model() { probe::vclock() } else { 0 };
        STASH.with_borrow_mut(|stash| {
            stash.put(Stashed {
                payload,
                token: token.raw(),
                device,
                memory,
                at,
            });
        });
        let _p = probe::scope(probe::DRV);
        // SAFETY: the caller's contract.
        let submitted = unsafe {
            match write {
                true => spdk.submit_write(token, device, memory),
                false => spdk.submit_read(token, device, memory),
            }
        };
        if let Err(refusal) = &submitted {
            STASH.with_borrow_mut(|stash| _ = stash.take(payload));
            if refusal.reason == RefusalReason::QueueFull {
                probe::count(probe::C_QP_FULL, 1);
            }
        }
        submitted
    }
}

// SAFETY: each command reaches the simulated device once and its completion reaches the caller once, through the driver's staging or direct.
unsafe impl Disk for Fronted {
    fn geometry(&self) -> DeviceGeometry {
        self.sim.geometry()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller's contract.
        unsafe { self.submit(false, token, device, memory) }
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller's contract.
        unsafe { self.submit(true, token, device, memory) }
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.sim.reservation_limits()
    }

    fn single_reach(&self) -> Option<super::super::reach::SingleReach<'_>> {
        self.sim.single_reach()
    }

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.sim.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        let _p = self.spdk.is_some().then(|| probe::scope(probe::DEV));
        // SAFETY: the caller's contract.
        unsafe { self.sim.submit_reservation(token, command, memory) }
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        let Some(spdk) = &mut self.spdk else {
            return self.sim.pick_completions(sink);
        };
        let sim = NonNull::from(&mut *self.sim);
        let (had, pick) = FLAGS.with(|flags| {
            flags.sim.set(Some(sim));
            flags.pick.set(flags.pick.get() + 1);
            (flags.out.get() > 0, flags.pick.get())
        });
        if !had {
            let _p = probe::scope(probe::DEV);
            BACK.with_borrow_mut(|back| {
                back.enter(pick);
                back.hand(sink);
            });
        }
        {
            let _p = probe::scope(probe::DRV);
            spdk.pick_completions(sink);
        }
        let (mut reserved, parked, sim_drained) = FLAGS.with(|flags| {
            (
                flags.reserved.get(),
                flags.parked.get(),
                flags.sim_drained.get(),
            )
        });
        if reserved > 0 {
            let _p = probe::scope(probe::DEV);
            BACK.with_borrow_mut(|back| back.hand(sink));
            reserved = FLAGS.with(|flags| flags.reserved.get());
        }
        self.drained = sim_drained && parked == 0 && reserved == 0 && (!had || spdk.drained());
    }

    fn drained(&self) -> bool {
        match self.spdk {
            Some(_) => self.drained,
            None => self.sim.drained(),
        }
    }

    fn admit_medium(&mut self, gate: &crate::storage::Fenced) {
        self.sim.admit_medium(gate);
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        self.sim.quiesce()
    }

    fn send_held(&mut self) {
        let Some(spdk) = &mut self.spdk else {
            return;
        };
        let sim = NonNull::from(&mut *self.sim);
        FLAGS.with(|flags| flags.sim.set(Some(sim)));
        let _p = probe::scope(probe::DRV);
        spdk.send_held();
    }

    fn kick(&mut self) {
        let Some(spdk) = &mut self.spdk else {
            return;
        };
        let sim = NonNull::from(&mut *self.sim);
        FLAGS.with(|flags| flags.sim.set(Some(sim)));
        let _p = probe::scope(probe::DRV);
        spdk.kick();
    }

    fn service(&mut self) {
        self.sim.service();
    }

    fn lost(&self) -> bool {
        self.sim.lost()
    }

    fn loss_word(&self) -> Option<LossWord> {
        self.sim.loss_word()
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.sim.attach_facts()
    }
}
