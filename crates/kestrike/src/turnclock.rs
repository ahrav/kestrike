//! Scratch instrumentation of the turn-length bet: per-thread stage clocks read from the counter register.
use std::cell::Cell;

pub(crate) const STAGES: usize = 40;

thread_local! {
    static LAST: Cell<u64> = const { Cell::new(0) };
    static CUR: Cell<usize> = const { Cell::new(STAGES - 1) };
    static ACC: [Cell<u64>; STAGES] = const { [const { Cell::new(0) }; STAGES] };
}

/// The virtual counter, in ticks of `frequency()` a second.
#[inline(always)]
pub(crate) fn ticks() -> u64 {
    let t: u64;
    unsafe {
        core::arch::asm!("mrs {t}, cntvct_el0", t = out(reg) t, options(nomem, nostack, preserves_flags))
    };
    t
}

pub(crate) fn frequency() -> u64 {
    let f: u64;
    unsafe {
        core::arch::asm!("mrs {f}, cntfrq_el0", f = out(reg) f, options(nomem, nostack, preserves_flags))
    };
    f
}

#[inline(always)]
fn charge(stage: usize) {
    let now = ticks();
    let last = LAST.with(|last| last.replace(now));
    ACC.with(|acc| acc[stage].set(acc[stage].get() + now.wrapping_sub(last)));
    charge_heap(stage);
    charge_faults(stage);
}

/// Ends the stage under way and starts `stage`.
#[inline(always)]
pub(crate) fn enter(stage: usize) {
    let current = CUR.with(|cur| cur.replace(stage));
    charge(current);
}

/// Ends the part of the stage under way that ran ahead of a transport call.
#[inline(always)]
pub(crate) fn link_in() {
    charge(CUR.with(Cell::get));
    set_stand_in(true);
}

/// Charges a transport call to the link stand-in.
#[inline(always)]
pub(crate) fn link_out() {
    set_stand_in(false);
    charge(LINK);
}

/// Takes and clears every stage's ticks. The caller enters `OUTSIDE` first.
pub(crate) fn take() -> [u64; STAGES] {
    ACC.with(|acc| std::array::from_fn(|i| acc[i].replace(0)))
}

// Stages of `Owner::poll`.
pub(crate) const BEGIN: usize = 0;
pub(crate) const LINK: usize = 1;
pub(crate) const TERMINALS: usize = 2;
pub(crate) const RECEIVE: usize = 3;
pub(crate) const DEADLINES: usize = 4;
pub(crate) const PASSES: usize = 5;
pub(crate) const TICK: usize = 6;
pub(crate) const DELIVER: usize = 7;
pub(crate) const PUT_PROGRESS: usize = 8;
pub(crate) const FLUSH: usize = 9;
pub(crate) const SEND: usize = 10;
pub(crate) const RELEASE: usize = 11;
pub(crate) const MAINTAIN: usize = 12;
pub(crate) const END: usize = 13;
pub(crate) const LOCAL: usize = 14;
// The simulated device's own time inside a turn: its submit, pick and loss calls.
pub(crate) const DEVICE: usize = 15;
// Stages of `Duties::turn`.
pub(crate) const D_INBOX: usize = 16;
pub(crate) const D_ADOPT: usize = 17;
pub(crate) const D_VIEW: usize = 18;
pub(crate) const D_WRITE: usize = 19;
pub(crate) const D_LIST: usize = 20;
pub(crate) const D_DROP: usize = 21;
pub(crate) const D_COVER: usize = 22;
pub(crate) const D_CAPTURE: usize = 23;
pub(crate) const D_STEP: usize = 24;
pub(crate) const D_ROLL: usize = 25;
pub(crate) const D_PUBLISH: usize = 26;
// The rest of a turn (record line, exit reading).
pub(crate) const REST: usize = 30;
pub(crate) const T_APPLY: usize = 31;
pub(crate) const T_META: usize = 32;
pub(crate) const T_SERVE: usize = 33;
pub(crate) const M_FILLS: usize = 34;
pub(crate) const M_CERTIFY: usize = 35;
pub(crate) const M_RECLAIM: usize = 36;
pub(crate) const M_EXPIRY: usize = 37;
pub(crate) const M_HEADROOM: usize = 38;
// Everything outside a turn: the harness, the clients, the link's clock and the device.
pub(crate) const OUTSIDE: usize = STAGES - 1;

pub(crate) const NAMES: [&str; STAGES] = [
    "begin",
    "link",
    "terminals",
    "receive",
    "deadlines",
    "passes",
    "tick",
    "deliver",
    "put_progress",
    "flush",
    "send",
    "release",
    "maintain",
    "end",
    "local",
    "device",
    "r_inv",
    "d_adopt",
    "n_inv",
    "n_held",
    "d_list",
    "d_drop",
    "d_cover",
    "d_capture",
    "d_step",
    "d_roll",
    "d_publish",
    "n_swept",
    "n_terminals",
    "n_events",
    "rest",
    "t_apply",
    "t_meta",
    "t_serve",
    "m_fills",
    "m_certify",
    "m_reclaim",
    "m_expiry",
    "m_headroom",
    "outside",
];

/// The stage under way.
#[inline(always)]
pub(crate) fn current() -> usize {
    CUR.with(Cell::get)
}

thread_local! {
    static HEAP_AT: Cell<(usize, usize, usize)> = const { Cell::new((0, 0, 0)) };
    static HEAP_IN_POLL: Cell<(usize, usize, usize)> = const { Cell::new((0, 0, 0)) };
}

fn heap() -> (usize, usize, usize) {
    (
        crate::instrument::allocations(),
        crate::instrument::reallocations(),
        crate::instrument::allocated_bytes(),
    )
}

/// Samples the thread's heap counters where a poll starts.
#[inline(always)]
pub(crate) fn poll_begin() {
    HEAP_AT.with(|at| at.set(heap()));
}

/// Keeps the heap calls the poll made: allocations, reallocations and requested bytes.
#[inline(always)]
pub(crate) fn poll_end() {
    let (now, at) = (heap(), HEAP_AT.with(Cell::get));
    HEAP_IN_POLL.with(|kept| kept.set((now.0 - at.0, now.1 - at.1, now.2.wrapping_sub(at.2))));
}

/// The heap calls of the thread's last poll.
pub(crate) fn poll_heap() -> (usize, usize, usize) {
    HEAP_IN_POLL.with(Cell::get)
}

/// Ends the part of the stage under way that ran ahead of a device call.
#[inline(always)]
pub(crate) fn dev_in() {
    charge(CUR.with(Cell::get));
    set_stand_in(true);
}

/// Charges a device call to the device stand-in.
#[inline(always)]
pub(crate) fn dev_out() {
    set_stand_in(false);
    charge(DEVICE);
}

thread_local! {
    static SKIP_WALKS: Cell<bool> = const { Cell::new(false) };
    static WALK_COUNTS: [Cell<u64>; 10] = const { [const { Cell::new(0) }; 10] };
}

/// Sets whether the owner's cancel and grant passes return ahead of their scans of the bound reads.
pub(crate) fn set_skip_walks(skip: bool) {
    SKIP_WALKS.with(|cell| cell.set(skip));
}

#[inline(always)]
pub(crate) fn skip_walks() -> bool {
    SKIP_WALKS.with(Cell::get)
}

/// Counts one event of a pass: 0 a cancel pass that scanned, 1 a read it cancelled, 2 a grant pass that scanned, 3 a grant it added.
#[inline(always)]
pub(crate) fn walk_count(at: usize) {
    WALK_COUNTS.with(|counts| counts[at].set(counts[at].get() + 1));
}

pub(crate) fn walk_counts() -> [u64; 10] {
    WALK_COUNTS.with(|counts| std::array::from_fn(|at| counts[at].get()))
}

thread_local! {
    static PROTO: Cell<u8> = const { Cell::new(0) };
}

/// Whether the cancel and grant passes walk their slot sets in place of every bound read; the thread reads `TURNLAB_PROTO` once.
#[inline(always)]
pub(crate) fn proto() -> bool {
    match PROTO.with(Cell::get) {
        0 => {
            let on = std::env::var("TURNLAB_PROTO").is_ok_and(|text| text.trim() == "1");
            PROTO.with(|cell| cell.set(1 + u8::from(on)));
            on
        }
        state => state == 2,
    }
}

// Bet 4: the age of a read at the points of its way through the owner, and counts of what a turn took.
pub(crate) const AGE_POINTS: usize = 6;
pub(crate) const AGE_BUCKETS: usize = 130;
pub(crate) const FLOWS: usize = 24;
/// Flow slots: 0 to 4 a request that timed out with (0) no manifest bound, (1) its START still due, (2) START sent
/// and no DATA sent, (3) DATA sent and its receipt incomplete, (4) its receipt complete; 5 a request the owner's
/// own attempts ended; 6 expire passes; 7 requests an expire pass visited; 8 datagrams received; 9 frames the
/// serve core's poll had sent; 10 the budget of those polls; 11 polls whose budget was spent; 12 receive calls
/// that returned a full batch.
pub(crate) const F_RX: usize = 8;
pub(crate) const F_TX: usize = 9;
pub(crate) const F_TX_BUDGET: usize = 10;
pub(crate) const F_TX_FULL: usize = 11;
pub(crate) const F_RX_FULL: usize = 12;

thread_local! {
    static AGE_CFG: Cell<(u64, u64)> = const { Cell::new((0, 1)) };
    static AGES: [Cell<u32>; AGE_POINTS * AGE_BUCKETS] = const { [const { Cell::new(0) }; AGE_POINTS * AGE_BUCKETS] };
    static FLOW: [Cell<u64>; FLOWS] = const { [const { Cell::new(0) }; FLOWS] };
}

/// Sets the budget every GET of the run carries and the width of an age bucket, both in microseconds.
pub(crate) fn set_age(budget_us: u64, unit_us: u64) {
    AGE_CFG.with(|cfg| cfg.set((budget_us, unit_us.max(1))));
}

/// Counts a read at `point` whose deadline lies `remaining_us` ahead: its age is the budget less that.
#[inline(always)]
pub(crate) fn age(point: usize, remaining_us: u64) {
    let (budget, unit) = AGE_CFG.with(Cell::get);
    if budget == 0 {
        return;
    }
    let bucket = (budget.saturating_sub(remaining_us) / unit).min(AGE_BUCKETS as u64 - 1) as usize;
    AGES.with(|ages| {
        let cell = &ages[point * AGE_BUCKETS + bucket];
        cell.set(cell.get() + 1);
    });
}

/// Takes and clears the age counts, `AGE_BUCKETS` for each point.
pub(crate) fn take_ages() -> Vec<u32> {
    AGES.with(|ages| ages.iter().map(|cell| cell.replace(0)).collect())
}

#[inline(always)]
pub(crate) fn flow_add(at: usize, count: u64) {
    FLOW.with(|flow| flow[at].set(flow[at].get() + count));
}

pub(crate) fn flows() -> [u64; FLOWS] {
    FLOW.with(|flow| std::array::from_fn(|at| flow[at].get()))
}

// More flow slots: 13 a START the send took, 14 a DATA fragment's first send, 15 a DATA fragment sent again, 16 a
// reply from a peer's ring, 17 an ACK taken, 18 a CANCEL taken, 19 ended requests a drain release visited, 20 the
// requests it released.
thread_local! {
    static KNOBS: Cell<u32> = const { Cell::new(u32::MAX) };
}

/// Sets the stand-in switches of a run: bit 0 ends a request whose deadline passed with no ERROR frame.
pub(crate) fn set_knobs(knobs: u32) {
    KNOBS.with(|cell| cell.set(knobs));
}

#[inline(always)]
pub(crate) fn knob(bit: u32) -> bool {
    let mut knobs = KNOBS.with(Cell::get);
    if knobs == u32::MAX {
        // A thread that no harness set reads the switches once from the environment.
        knobs = env_knobs();
        KNOBS.with(|cell| cell.set(knobs));
    }
    knobs & (1 << bit) != 0
}

/// `TURNLAB_KNOBS` read with no heap call, since some cases of the crate count a thread's allocations.
fn env_knobs() -> u32 {
    unsafe extern "C" {
        fn getenv(name: *const core::ffi::c_char) -> *const core::ffi::c_char;
    }
    let mut at = unsafe { getenv(c"TURNLAB_KNOBS".as_ptr()) };
    if at.is_null() {
        return 0;
    }
    let mut knobs = 0u32;
    loop {
        let byte = unsafe { *at };
        if !byte.is_ascii_digit() {
            return knobs;
        }
        knobs = knobs.wrapping_mul(10).wrapping_add(u32::from(byte - b'0'));
        at = unsafe { at.add(1) };
    }
}
thread_local! {
    static SHORT_LAST: Cell<bool> = const { Cell::new(false) };
}

/// Whether the last data round's short-first pass staged a frame; reading it clears it.
#[inline(always)]
pub(crate) fn short_last_take() -> bool {
    SHORT_LAST.with(|cell| cell.replace(false))
}

#[inline(always)]
pub(crate) fn short_last_set(staged: bool) {
    SHORT_LAST.with(|cell| cell.set(staged));
}
thread_local! {
    static SHORT_RUN: Cell<u32> = const { Cell::new(0) };
}

/// Frames the short-first pass staged since the ordinary round last staged a frame of a longer read.
#[inline(always)]
pub(crate) fn short_run() -> u32 {
    SHORT_RUN.with(Cell::get)
}

#[inline(always)]
pub(crate) fn short_run_add() {
    SHORT_RUN.with(|cell| cell.set(cell.get().saturating_add(1)));
}

#[inline(always)]
pub(crate) fn short_run_clear() {
    SHORT_RUN.with(|cell| cell.set(0));
}
thread_local! {
    static SHORT_BOUND: Cell<u32> = const { Cell::new(8) };
}

/// Frames the bounded short-first pass may stage between two frames of a longer read.
#[inline(always)]
pub(crate) fn short_bound() -> u32 {
    SHORT_BOUND.with(Cell::get)
}

pub(crate) fn set_short_bound(frames: u32) {
    SHORT_BOUND.with(|cell| cell.set(frames.max(1)));
}
// Bet 24: the thread's minor faults, laid to the stage that took them.
thread_local! {
    static FAULTS_ON: Cell<bool> = const { Cell::new(false) };
    static FLT_LAST: Cell<u64> = const { Cell::new(0) };
    static FLT: [Cell<u64>; STAGES] = const { [const { Cell::new(0) }; STAGES] };
}

/// The calling thread's minor faults since it started.
pub(crate) fn minor_faults() -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: `getrusage` writes one `rusage` through a pointer to storage of that type.
    unsafe {
        libc::getrusage(libc::RUSAGE_THREAD, usage.as_mut_ptr());
        usage.assume_init().ru_minflt as u64
    }
}

/// Sets whether each stage's end reads the thread's fault count.
pub(crate) fn set_faults(on: bool) {
    FLT_LAST.with(|last| last.set(minor_faults()));
    MAJ_LAST.with(|last| last.set(major_faults()));
    FAULTS_ON.with(|cell| cell.set(on));
}

#[inline(always)]
fn charge_faults(stage: usize) {
    if FAULTS_ON.with(Cell::get) {
        let now = minor_faults();
        let last = FLT_LAST.with(|last| last.replace(now));
        FLT.with(|flt| flt[stage].set(flt[stage].get() + now.wrapping_sub(last)));
        charge_major(stage);
        // Stage timing resumes after the fault-counter read.
        LAST.with(|last| last.set(ticks()));
    }
}

/// Takes and clears every stage's faults.
pub(crate) fn take_faults() -> [u64; STAGES] {
    FLT.with(|flt| std::array::from_fn(|i| flt[i].replace(0)))
}

thread_local! {
    static PROBE: [Cell<u64>; 4] = const { [const { Cell::new(0) }; 4] };
}

/// Lays the thread's faults since the last read to probe `at`, apart from the stage under way.
#[inline(always)]
pub(crate) fn probe(at: usize) {
    if FAULTS_ON.with(Cell::get) {
        let now = minor_faults();
        let last = FLT_LAST.with(|last| last.replace(now));
        PROBE.with(|probe| probe[at].set(probe[at].get() + now.wrapping_sub(last)));
    }
}

/// The faults each probe holds.
pub(crate) fn probes() -> [u64; 4] {
    PROBE.with(|probe| std::array::from_fn(|at| probe[at].get()))
}

thread_local! {
    static MAJ_LAST: Cell<u64> = const { Cell::new(0) };
    static MAJ: [Cell<u64>; STAGES] = const { [const { Cell::new(0) }; STAGES] };
}

/// The calling thread's major faults since it started: the faults that waited for a read of a file.
pub(crate) fn major_faults() -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: `getrusage` writes one `rusage` through a pointer to storage of that type.
    unsafe {
        libc::getrusage(libc::RUSAGE_THREAD, usage.as_mut_ptr());
        usage.assume_init().ru_majflt as u64
    }
}

#[inline(always)]
fn charge_major(stage: usize) {
    let now = major_faults();
    let last = MAJ_LAST.with(|last| last.replace(now));
    MAJ.with(|maj| maj[stage].set(maj[stage].get() + now.wrapping_sub(last)));
}

/// Takes and clears every stage's major faults.
pub(crate) fn take_major() -> [u64; STAGES] {
    MAJ.with(|maj| std::array::from_fn(|i| maj[i].replace(0)))
}

// Bet 25: the allocator's calls laid to the stage that made them, and whether the thread stands in a stand-in's call.
thread_local! {
    static HEAP_ON: Cell<bool> = const { Cell::new(false) };
    static HEAP_LAST: Cell<[usize; 4]> = const { Cell::new([0; 4]) };
    static HEAP_BY: [Cell<[u64; 4]>; STAGES] = const { [const { Cell::new([0; 4]) }; STAGES] };
    static STAND_IN: Cell<bool> = const { Cell::new(false) };
}

fn heap4() -> [usize; 4] {
    [
        crate::instrument::allocations(),
        crate::instrument::reallocations(),
        crate::instrument::deallocations(),
        crate::instrument::allocated_bytes(),
    ]
}

/// Sets whether each stage's end reads the thread's allocator counters.
pub(crate) fn set_heap(on: bool) {
    HEAP_LAST.with(|last| last.set(heap4()));
    HEAP_ON.with(|cell| cell.set(on));
}

pub(crate) fn heap_on() -> bool {
    HEAP_ON.with(Cell::get)
}

#[inline(always)]
fn charge_heap(stage: usize) {
    if HEAP_ON.with(Cell::get) {
        let now = heap4();
        let last = HEAP_LAST.with(|last| last.replace(now));
        HEAP_BY.with(|by| {
            let mut sum = by[stage].get();
            for at in 0..4 {
                sum[at] += now[at].wrapping_sub(last[at]) as u64;
            }
            by[stage].set(sum);
        });
    }
}

/// Takes and clears every stage's allocator calls: allocations (reallocations among them), reallocations, frees and requested bytes.
pub(crate) fn take_heap() -> [[u64; 4]; STAGES] {
    HEAP_BY.with(|by| std::array::from_fn(|i| by[i].replace([0; 4])))
}

/// Whether the thread stands inside a call of the link's or the device's stand-in.
#[inline(always)]
pub(crate) fn stand_in() -> bool {
    STAND_IN.with(Cell::get)
}

#[inline(always)]
fn set_stand_in(inside: bool) {
    STAND_IN.with(|cell| cell.set(inside));
}
// Bet 26: a wire INVALIDATE's way through `Owner::hold_invalidation`. The stage slot of the duties' inbox carries its time, and two slots beside it carry counts of a turn.
pub(crate) const R_INV: usize = 16;
pub(crate) const N_INV: usize = 18;
pub(crate) const N_HELD: usize = 19;
pub(crate) const INV_SLOTS: usize = 24;

thread_local! {
    static INV: [Cell<u64>; INV_SLOTS] = const { [const { Cell::new(0) }; INV_SLOTS] };
    static INV_MARK: Cell<u64> = const { Cell::new(0) };
    static INV_MODE: Cell<u8> = const { Cell::new(u8::MAX) };
}

/// Slots: 0 calls, 1 calls that returned no error, 2 ticks in all, 3 the longest call's ticks, 4 held rows at entry summed, 5 ticks of the scans of the held list, 6 ticks of the repeat check, 7 ticks of the removal, 8 ticks of the coverage hold and the push, 9 calls that joined a held row, 10 calls refused, 11 held rows at the longest call, 12 calls that pushed a row, 13 calls answered as a repeat.
#[inline(always)]
pub(crate) fn inv_add(at: usize, count: u64) {
    INV.with(|inv| inv[at].set(inv[at].get() + count));
}

#[inline(always)]
pub(crate) fn inv_mark() {
    INV_MARK.with(|mark| mark.set(ticks()));
}

#[inline(always)]
pub(crate) fn inv_lap(at: usize) {
    let now = ticks();
    let last = INV_MARK.with(|mark| mark.replace(now));
    inv_add(at, now.wrapping_sub(last));
}

/// Counts one call that took `ticks` with `rows` held at its entry.
#[inline(always)]
pub(crate) fn inv_call(ticks: u64, rows: u64, taken: bool) {
    inv_add(0, 1);
    inv_add(1, u64::from(taken));
    inv_add(10, u64::from(!taken));
    inv_add(2, ticks);
    inv_add(4, rows);
    INV.with(|inv| {
        if ticks > inv[3].get() {
            inv[3].set(ticks);
            inv[11].set(rows);
        }
    });
}

pub(crate) fn inv_counts() -> [u64; INV_SLOTS] {
    INV.with(|inv| std::array::from_fn(|at| inv[at].get()))
}

/// Sets the lab prototype of `Owner::hold_invalidation`: 0 the landed scans, 1 the coverage lookup ahead of them.
pub(crate) fn set_inv_mode(mode: u8) {
    INV_MODE.with(|cell| cell.set(mode));
}

#[inline(always)]
pub(crate) fn inv_mode() -> u8 {
    let mode = INV_MODE.with(Cell::get);
    if mode != u8::MAX {
        return mode;
    }
    unsafe extern "C" {
        fn getenv(name: *const core::ffi::c_char) -> *const core::ffi::c_char;
    }
    let at = unsafe { getenv(c"TURNLAB_INV_MODE".as_ptr()) };
    let read = if at.is_null() {
        0
    } else {
        (unsafe { *at }).wrapping_sub(b'0').min(9)
    };
    INV_MODE.with(|cell| cell.set(read));
    read
}
