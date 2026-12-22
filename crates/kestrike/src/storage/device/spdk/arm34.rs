//! Times the storage driver seam: the tree's driver over a native that does no work, the same driver over
//! SPDK on a controller hooked into the process, and the simulated disk, under one loop.

use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::ptr::NonNull;

use spdk_sys as sys;

use super::super::disk::{CommandToken, Completion, CompletionSink, Disk, DmaRange};
use super::super::geometry::DeviceRange;
use super::disk::SpdkDisk;
use super::limits::{Limits, NamespaceFacts};
use super::native::{Native, Spdk};

unsafe extern "C" {
    fn fake34_up(
        cpu: i64,
        bus: i64,
        timeout: i64,
        delay: i64,
        thread_cpu: i64,
        ctrlr: *mut *mut c_void,
        ns: *mut *mut c_void,
        qpair: *mut *mut c_void,
    ) -> i32;
    fn fake34_step();
    fn fake34_seen() -> u64;
    fn fake34_alloc(bytes: usize) -> *mut c_void;
    fn fake34_perf_open() -> i32;
    fn fake34_perf_on();
    fn fake34_perf_off();
    fn fake34_perf_read(instructions: *mut u64, cycles: *mut u64) -> i32;
}

struct Bench {
    held: usize,
    ready: usize,
    pending: [(sys::spdk_nvme_cmd_cb, *mut c_void); 16],
}

struct Shared(UnsafeCell<Bench>);

// SAFETY: one thread runs the arm.
unsafe impl Sync for Shared {}

static QUIET: Shared = Shared(UnsafeCell::new(Bench {
    held: 0,
    ready: 0,
    pending: [(None, std::ptr::null_mut()); 16],
}));

/// A native whose read keeps the callback and whose poll runs the callbacks the arm released.
pub(crate) struct Quiet;

fn quiet_release() {
    // SAFETY: one thread runs the arm, and no native call is in progress.
    let bench = unsafe { &mut *QUIET.0.get() };
    bench.ready = bench.held;
}

// SAFETY: a read is accepted with one later callback from `process_completions` on the calling thread.
unsafe impl Native for Quiet {
    unsafe fn connect_options(_: &mut sys::spdk_nvme_ctrlr_opts, _: Option<[u8; 16]>) {
        unreachable!()
    }

    unsafe fn connect(
        _: &sys::spdk_nvme_transport_id,
        _: &sys::spdk_nvme_ctrlr_opts,
    ) -> *mut sys::spdk_nvme_ctrlr {
        unreachable!()
    }

    unsafe fn reservation_register(
        _: *mut sys::spdk_nvme_ns,
        _: *mut sys::spdk_nvme_qpair,
        _: *mut sys::spdk_nvme_reservation_register_data,
        _: u32,
        _: u32,
        _: sys::spdk_nvme_cmd_cb,
        _: *mut c_void,
    ) -> i32 {
        unreachable!()
    }

    unsafe fn reservation_report(
        _: *mut sys::spdk_nvme_ns,
        _: *mut sys::spdk_nvme_qpair,
        _: *mut c_void,
        _: u32,
        _: sys::spdk_nvme_cmd_cb,
        _: *mut c_void,
    ) -> i32 {
        unreachable!()
    }

    unsafe fn reservation_acquire(
        _: *mut sys::spdk_nvme_ns,
        _: *mut sys::spdk_nvme_qpair,
        _: *mut sys::spdk_nvme_reservation_acquire_data,
        _: u32,
        _: u32,
        _: sys::spdk_nvme_cmd_cb,
        _: *mut c_void,
    ) -> i32 {
        unreachable!()
    }

    unsafe fn set_feature(
        _: *mut sys::spdk_nvme_ctrlr,
        _: u8,
        _: u32,
        _: *mut c_void,
        _: u32,
        _: sys::spdk_nvme_cmd_cb,
        _: *mut c_void,
    ) -> i32 {
        unreachable!()
    }

    unsafe fn controller_data(_: *mut sys::spdk_nvme_ctrlr) -> *const sys::spdk_nvme_ctrlr_data {
        unreachable!()
    }

    unsafe fn pci_ids(_: *mut sys::spdk_nvme_ctrlr) -> Option<(u16, u16)> {
        unreachable!()
    }

    unsafe fn first_active_namespace(_: *mut sys::spdk_nvme_ctrlr) -> u32 {
        unreachable!()
    }

    unsafe fn next_active_namespace(_: *mut sys::spdk_nvme_ctrlr, _: u32) -> u32 {
        unreachable!()
    }

    unsafe fn namespace(_: *mut sys::spdk_nvme_ctrlr, _: u32) -> *mut sys::spdk_nvme_ns {
        unreachable!()
    }

    unsafe fn namespace_data(_: *mut sys::spdk_nvme_ns) -> *const sys::spdk_nvme_ns_data {
        unreachable!()
    }

    unsafe fn namespace_facts(
        _: *mut sys::spdk_nvme_ctrlr,
        _: *mut sys::spdk_nvme_ns,
        _: &mut sys::spdk_nvme_io_qpair_opts,
    ) -> NamespaceFacts {
        unreachable!()
    }

    unsafe fn alloc_io_qpair(
        _: *mut sys::spdk_nvme_ctrlr,
        _: &sys::spdk_nvme_io_qpair_opts,
    ) -> *mut sys::spdk_nvme_qpair {
        unreachable!()
    }

    unsafe fn register_timeout(
        _: *mut sys::spdk_nvme_ctrlr,
        _: u64,
        _: u64,
        _: sys::spdk_nvme_timeout_cb,
        _: *mut c_void,
    ) {
        unreachable!()
    }

    #[inline(never)]
    unsafe fn read(
        _: *mut sys::spdk_nvme_ns,
        _: *mut sys::spdk_nvme_qpair,
        _: *mut c_void,
        _: u64,
        _: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        // SAFETY: one thread runs the arm, and the driver holds no reference into the bench.
        let bench = unsafe { &mut *QUIET.0.get() };
        bench.pending[bench.held] = (callback, arg);
        bench.held += 1;
        0
    }

    unsafe fn write(
        _: *mut sys::spdk_nvme_ns,
        _: *mut sys::spdk_nvme_qpair,
        _: *mut c_void,
        _: u64,
        _: u32,
        _: sys::spdk_nvme_cmd_cb,
        _: *mut c_void,
    ) -> i32 {
        unreachable!()
    }

    #[inline(never)]
    unsafe fn process_completions(_: *mut sys::spdk_nvme_qpair, limit: u32) -> i32 {
        // SAFETY: one thread runs the arm, and a callback reaches the driver's staging alone.
        let bench = unsafe { &mut *QUIET.0.get() };
        let count = bench.ready.min(limit as usize);
        // SAFETY: a completion entry is plain data, and zeroes read as success.
        let entry: sys::spdk_nvme_cpl = unsafe { std::mem::zeroed() };
        for at in 0..count {
            let (callback, arg) = bench.pending[at];
            if let Some(callback) = callback {
                // SAFETY: the driver passed this callback and its argument for one call.
                unsafe { callback(arg, &entry) };
            }
        }
        bench.pending.copy_within(count..bench.held, 0);
        bench.held -= count;
        bench.ready -= count;
        count as i32
    }

    #[inline(never)]
    unsafe fn is_failed(_: *mut sys::spdk_nvme_ctrlr) -> bool {
        false
    }

    unsafe fn disconnect(_: *mut sys::spdk_nvme_ctrlr) -> i32 {
        unreachable!()
    }

    unsafe fn process_admin_completions(_: *mut sys::spdk_nvme_ctrlr) -> i32 {
        unreachable!()
    }

    unsafe fn registers(_: *mut sys::spdk_nvme_ctrlr) -> (u32, u32) {
        unreachable!()
    }

    unsafe fn free_io_qpair(_: *mut sys::spdk_nvme_qpair) -> i32 {
        unreachable!()
    }

    unsafe fn detach(_: *mut sys::spdk_nvme_ctrlr) -> i32 {
        unreachable!()
    }

    unsafe fn get_feature(
        _: *mut sys::spdk_nvme_ctrlr,
        _: u8,
        _: u32,
        _: *mut c_void,
        _: u32,
        _: sys::spdk_nvme_cmd_cb,
        _: *mut c_void,
    ) -> i32 {
        unreachable!()
    }

    unsafe fn get_log_page(
        _: *mut sys::spdk_nvme_ctrlr,
        _: u8,
        _: u32,
        _: *mut c_void,
        _: u32,
        _: sys::spdk_nvme_cmd_cb,
        _: *mut c_void,
    ) -> i32 {
        unreachable!()
    }
}

/// The processor's counter behind a barrier.
#[inline(always)]
fn ticks() -> u64 {
    let value: u64;
    // SAFETY: the counter read and the barrier touch no memory.
    unsafe {
        core::arch::asm!("isb", "mrs {0}, cntvct_el0", out(reg) value, options(nostack, nomem, preserves_flags))
    };
    value
}

fn frequency() -> u64 {
    let value: u64;
    // SAFETY: the register read touches no memory.
    unsafe {
        core::arch::asm!("mrs {0}, cntfrq_el0", out(reg) value, options(nostack, nomem, preserves_flags))
    };
    value
}

const NAMES: [&str; 5] = ["empty", "submit", "pick_ring", "pick_idle", "pick_reap"];

struct Plan {
    depth: usize,
    idle: usize,
    bytes: u32,
    limit: usize,
    iters: u64,
    passes: u64,
    select: Option<usize>,
}

#[inline(always)]
fn begin(plan: &Plan, region: usize) -> u64 {
    match plan.select {
        None => ticks(),
        Some(selected) => {
            if selected == region {
                // SAFETY: the counters are open.
                unsafe { fake34_perf_on() };
            }
            0
        }
    }
}

#[inline(always)]
fn end(plan: &Plan, region: usize, from: u64, acc: &mut [u64; 5]) {
    match plan.select {
        None => acc[region] += ticks() - from,
        Some(selected) => {
            if selected == region {
                // SAFETY: the counters are open.
                unsafe { fake34_perf_off() };
            }
        }
    }
}

#[inline(always)]
fn pick<D: Disk>(disk: &mut D, out: &mut Vec<Completion>, limit: usize) {
    let mut sink = CompletionSink::new(out, limit);
    disk.pick_completions(&mut sink);
}

fn drive<D: Disk>(disk: &mut D, base: NonNull<u8>, plan: &Plan, mut step: impl FnMut()) {
    let mut out: Vec<Completion> = Vec::with_capacity(plan.limit);
    let ns_tick = 1e9 / frequency() as f64;
    let (mut token, mut done, mut early, mut refused) = (0u64, 0u64, 0u64, 0u64);
    for pass in 0..plan.passes {
        let mut acc = [0u64; 5];
        for turn in 0..plan.iters {
            let from = begin(plan, 0);
            end(plan, 0, from, &mut acc);
            let from = begin(plan, 1);
            for at in 0..plan.depth {
                let unit = (turn as usize * plan.depth + at) & 63;
                let device = DeviceRange::new(unit as u64 * u64::from(plan.bytes), plan.bytes).unwrap();
                let offset = at * plan.bytes as usize;
                // SAFETY: the offset lies inside the arm's buffer.
                let memory = DmaRange::new(unsafe { base.add(offset) }, offset, plan.bytes);
                token += 1;
                // SAFETY: the arm forms no reference to the buffer while a command holds it.
                let accepted = unsafe { disk.submit_read(CommandToken::from_raw(token), device, memory) };
                refused += u64::from(accepted.is_err());
            }
            end(plan, 1, from, &mut acc);
            let from = begin(plan, 2);
            pick(disk, &mut out, plan.limit);
            end(plan, 2, from, &mut acc);
            early += out.len() as u64;
            done += out.len() as u64;
            out.clear();
            let from = begin(plan, 3);
            for _ in 0..plan.idle {
                pick(disk, &mut out, plan.limit);
            }
            end(plan, 3, from, &mut acc);
            early += out.len() as u64;
            done += out.len() as u64;
            out.clear();
            step();
            let from = begin(plan, 4);
            pick(disk, &mut out, plan.limit);
            end(plan, 4, from, &mut acc);
            done += out.len() as u64;
            out.clear();
        }
        if plan.select.is_none() {
            for (name, ticks) in NAMES.iter().zip(acc) {
                println!("T {pass} {name} {:.2}", ticks as f64 * ns_tick / plan.iters as f64);
            }
        }
    }
    if let Some(selected) = plan.select {
        let (mut instructions, mut cycles) = (0u64, 0u64);
        // SAFETY: both pointers name live words.
        let read = unsafe { fake34_perf_read(&mut instructions, &mut cycles) };
        let per = (plan.passes * plan.iters) as f64;
        println!(
            "N {} instructions {:.2} cycles {:.2} read {read}",
            NAMES[selected],
            instructions as f64 / per,
            cycles as f64 / per
        );
    }
    println!("E done {done} of {token} early {early} refused {refused}");
}

fn number(name: &str, fallback: i64) -> i64 {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(fallback)
}

fn heap(bytes: usize) -> NonNull<u8> {
    let layout = std::alloc::Layout::from_size_align(bytes.max(1 << 21), 1 << 21).unwrap();
    // SAFETY: the layout has a positive size.
    NonNull::new(unsafe { std::alloc::alloc_zeroed(layout) }).unwrap()
}

pub(crate) fn run() {
    let kind = std::env::var("ARM34_KIND").unwrap_or_else(|_| "quiet".to_owned());
    let select = std::env::var("ARM34_COUNT")
        .ok()
        .and_then(|name| NAMES.iter().position(|known| *known == name));
    let plan = Plan {
        depth: number("ARM34_DEPTH", 1) as usize,
        idle: if number("ARM34_THREAD", -1) < 0 { number("ARM34_IDLE", 1) as usize } else { 0 },
        bytes: number("ARM34_BYTES", 16384) as u32,
        limit: number("ARM34_LIMIT", 8) as usize,
        iters: number("ARM34_ITERS", 200_000) as u64,
        passes: number("ARM34_PASSES", 5) as u64,
        select,
    };
    let limits = Limits {
        sector_size: 512,
        sector_shift: 9,
        capacity: 64 << 30,
        transfer: 262_144,
        depth: 8,
        io_queue_size: 256,
        io_queue_requests: 512,
    };
    let total = plan.depth * plan.bytes as usize;
    println!(
        "C kind {kind} bytes {} depth {} idle {} limit {} iters {} timeout {}",
        plan.bytes,
        plan.depth,
        plan.idle,
        plan.limit,
        plan.iters,
        number("ARM34_TIMEOUT", 1)
    );
    match kind.as_str() {
        "spdk" => {
            let thread = number("ARM34_THREAD", -1);
            let (mut ctrlr, mut ns, mut qpair) = (
                std::ptr::null_mut::<c_void>(),
                std::ptr::null_mut::<c_void>(),
                std::ptr::null_mut::<c_void>(),
            );
            // SAFETY: the three pointers name live words, and the bring-up runs once.
            let up = unsafe {
                fake34_up(
                    number("ARM34_CPU", 8),
                    number("ARM34_BUS", 0x48),
                    number("ARM34_TIMEOUT", 1),
                    1,
                    thread,
                    &mut ctrlr,
                    &mut ns,
                    &mut qpair,
                )
            };
            assert_eq!(up, 0, "the hooked controller comes up");
            if select.is_some() {
                // SAFETY: opens two counters on the calling thread.
                assert_eq!(unsafe { fake34_perf_open() }, 0);
            }
            // SAFETY: the environment is up.
            let base = NonNull::new(unsafe { fake34_alloc(total) }.cast::<u8>()).unwrap();
            let mut disk = SpdkDisk::<Spdk>::scripted("0000:48:00.0", limits).arm34_over(
                ctrlr.cast(),
                ns.cast(),
                qpair.cast(),
            );
            disk.mark_verified(DmaRange::new(base, 0, plan.bytes));
            if thread < 0 {
                // SAFETY: the controller's loop runs on this thread alone.
                drive(&mut disk, base, &plan, || unsafe { fake34_step() });
            } else {
                let mut owed = 0u64;
                let depth = plan.depth as u64;
                drive(&mut disk, base, &plan, || {
                    owed += depth;
                    // SAFETY: reads the controller thread's count of completed commands.
                    while unsafe { fake34_seen() } < owed {
                        std::hint::spin_loop();
                    }
                });
            }
            if number("ARM34_QUIESCE", 0) != 0 {
                let mut calls = 0u64;
                let status = loop {
                    calls += 1;
                    match disk.quiesce() {
                        super::super::disk::QuiesceStatus::Pending if calls < 50_000_000 => {}
                        other => break other,
                    }
                };
                println!("Q quiesce {status:?} after {calls} calls");
            }
        }
        "sim" => {
            if select.is_some() {
                // SAFETY: opens two counters on the calling thread.
                assert_eq!(unsafe { fake34_perf_open() }, 0);
            }
            let (mut disk, control) =
                super::super::sim::sim(crate::storage::volume_fixture::config_for(7));
            let base = heap(total);
            drive(&mut disk, base, &plan, || control.tick(64));
            drop(control);
        }
        _ => {
            if select.is_some() {
                // SAFETY: opens two counters on the calling thread.
                assert_eq!(unsafe { fake34_perf_open() }, 0);
            }
            let base = heap(total);
            let mut disk = SpdkDisk::<Quiet>::scripted("0000:49:00.0", limits);
            disk.mark_verified(DmaRange::new(base, 0, plan.bytes));
            drive(&mut disk, base, &plan, quiet_release);
        }
    }
    std::process::exit(0);
}

struct Shadow {
    disk: Option<SpdkDisk<'static, Spdk>>,
    quiet: Option<SpdkDisk<'static, Quiet>>,
    base: NonNull<u8>,
    out: Vec<Completion>,
    token: u64,
    submitted: u64,
    refused: u64,
    done: u64,
    picks: u64,
    steps: u64,
}

struct ShadowCell(UnsafeCell<Option<Shadow>>);

// SAFETY: one thread runs the pair's loop.
unsafe impl Sync for ShadowCell {}

static SHADOW: ShadowCell = ShadowCell(UnsafeCell::new(None));
static SHADOW_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

const SHADOW_SLOTS: usize = 16;
const SHADOW_SLOT_BYTES: usize = 262_144;

/// Brings the hooked controller up under a second driver where `SHADOW34` is 1 (the timeout callback registered)
/// or 2 (not registered). The simulated disk then hands each accepted read and each pick to that driver as well.
pub(crate) fn shadow_init() {
    let mode = number("SHADOW34", 0);
    if mode == 0 {
        return;
    }
    if mode == 3 {
        let base = heap(SHADOW_SLOTS * SHADOW_SLOT_BYTES);
        let limits = Limits {
            sector_size: 512,
            sector_shift: 9,
            capacity: 64 << 30,
            transfer: 262_144,
            depth: 8,
            io_queue_size: 256,
            io_queue_requests: 512,
        };
        let mut quiet = SpdkDisk::<Quiet>::scripted("0000:49:00.0", limits);
        quiet.mark_verified(DmaRange::new(base, 0, 16384));
        // SAFETY: one thread runs the pair's loop, and nothing holds the cell yet.
        unsafe {
            *SHADOW.0.get() = Some(Shadow {
                disk: None,
                quiet: Some(quiet),
                base,
                out: Vec::with_capacity(8),
                token: 0,
                submitted: 0,
                refused: 0,
                done: 0,
                picks: 0,
                steps: 0,
            });
        }
        SHADOW_ON.store(true, std::sync::atomic::Ordering::Relaxed);
        return;
    }
    let (mut ctrlr, mut ns, mut qpair) = (
        std::ptr::null_mut::<c_void>(),
        std::ptr::null_mut::<c_void>(),
        std::ptr::null_mut::<c_void>(),
    );
    // SAFETY: the three pointers name live words, and the bring-up runs once.
    let up = unsafe {
        fake34_up(
            number("SHADOW34_CPU", 8),
            number("SHADOW34_BUS", 0x48),
            i64::from(mode == 1 || mode == 4),
            1,
            -1,
            &mut ctrlr,
            &mut ns,
            &mut qpair,
        )
    };
    assert_eq!(up, 0, "the hooked controller comes up");
    // SAFETY: the environment is up.
    let base = NonNull::new(unsafe { fake34_alloc(SHADOW_SLOTS * SHADOW_SLOT_BYTES) }.cast::<u8>()).unwrap();
    let limits = Limits {
        sector_size: 512,
        sector_shift: 9,
        capacity: 64 << 30,
        transfer: 262_144,
        depth: 8,
        io_queue_size: 256,
        io_queue_requests: 512,
    };
    let mut disk = SpdkDisk::<Spdk>::scripted("0000:48:00.0", limits).arm34_over(
        ctrlr.cast(),
        ns.cast(),
        qpair.cast(),
    );
    disk.mark_verified(DmaRange::new(base, 0, 16384));
    // SAFETY: one thread runs the pair's loop, and nothing holds the cell yet.
    unsafe {
        *SHADOW.0.get() = Some(Shadow {
            disk: Some(disk),
            quiet: None,
            base,
            out: Vec::with_capacity(8),
            token: 0,
            submitted: 0,
            refused: 0,
            done: 0,
            picks: 0,
            steps: 0,
        });
    }
    if mode != 4 {
        SHADOW_ON.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[inline(always)]
pub(crate) fn shadow_on() -> bool {
    SHADOW_ON.load(std::sync::atomic::Ordering::Relaxed)
}

#[inline(never)]
pub(crate) fn shadow_submit(device: DeviceRange) {
    // SAFETY: one thread runs the pair's loop.
    let Some(shadow) = (unsafe { &mut *SHADOW.0.get() }) else {
        return;
    };
    let offset = (shadow.token as usize % SHADOW_SLOTS) * SHADOW_SLOT_BYTES;
    // SAFETY: the offset lies inside the shadow's buffer.
    let memory = DmaRange::new(unsafe { shadow.base.add(offset) }, offset, device.byte_len());
    shadow.token += 1;
    // SAFETY: nothing forms a reference to the shadow's buffer.
    let token = CommandToken::from_raw(shadow.token);
    // SAFETY: nothing forms a reference to the shadow's buffer.
    let accepted = unsafe {
        match (&mut shadow.disk, &mut shadow.quiet) {
            (Some(disk), _) => disk.submit_read(token, device, memory),
            (_, Some(quiet)) => quiet.submit_read(token, device, memory),
            _ => unreachable!(),
        }
    };
    match accepted {
        Ok(()) => shadow.submitted += 1,
        Err(_) => shadow.refused += 1,
    }
}

#[inline(never)]
pub(crate) fn shadow_pick() {
    // SAFETY: one thread runs the pair's loop.
    let Some(shadow) = (unsafe { &mut *SHADOW.0.get() }) else {
        return;
    };
    shadow.picks += 1;
    match (&mut shadow.disk, &mut shadow.quiet) {
        (Some(disk), _) => pick(disk, &mut shadow.out, 8),
        (_, Some(quiet)) => pick(quiet, &mut shadow.out, 8),
        _ => unreachable!(),
    }
    shadow.done += shadow.out.len() as u64;
    shadow.out.clear();
}

pub(crate) fn shadow_step() {
    // SAFETY: one thread runs the pair's loop.
    if let Some(shadow) = unsafe { &mut *SHADOW.0.get() } {
        shadow.steps += 1;
        if shadow.disk.is_some() {
            // SAFETY: the controller's loop runs on this thread alone.
            unsafe { fake34_step() };
        } else {
            quiet_release();
        }
    }
}

pub(crate) fn shadow_report() {
    // SAFETY: one thread runs the pair's loop.
    if let Some(shadow) = unsafe { &*SHADOW.0.get() } {
        println!(
            "SHADOW34 submitted {} refused {} done {} picks {} steps {}",
            shadow.submitted, shadow.refused, shadow.done, shadow.picks, shadow.steps
        );
    }
}
