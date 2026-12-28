//! Exclusive time sums by category. Each thread accounts for its own ticks, and a nested scope's ticks leave its
//! parent's sum.

use core::cell::Cell;

pub const N: usize = 46;

pub const OUT: u8 = 0;
pub const TURN: u8 = 1;
pub const RECLAIM: u8 = 2;
pub const COMPLETE: u8 = 3;
pub const WIRE_RX: u8 = 4;
pub const LINK: u8 = 5;
pub const LOOKUP: u8 = 6;
pub const SUBMIT: u8 = 7;
pub const DEV: u8 = 8;
pub const TICK: u8 = 9;
pub const CHECK: u8 = 10;
pub const DELIVER: u8 = 11;
pub const SERVE_TICK: u8 = 12;
pub const SEND: u8 = 13;
pub const PUT: u8 = 14;
pub const MAINTAIN: u8 = 15;
pub const PUT_PROGRESS: u8 = 16;
pub const FLUSH: u8 = 17;
pub const PUT_RX: u8 = 18;
pub const DUTIES: u8 = 19;
pub const PASS_WALK: u8 = 20;
pub const PASS_UNIT: u8 = 21;
pub const PASS_REST: u8 = 22;
pub const HELPER: u8 = 23;
pub const LANE: u8 = 24;
pub const PUT_PARSE: u8 = 25;
pub const PUT_AUTH: u8 = 26;
pub const PUT_DIGEST: u8 = 27;
pub const CL_TURN: u8 = 28;
pub const CL_PARSE: u8 = 29;
pub const CL_AUTH: u8 = 30;
pub const CL_CRC: u8 = 31;
pub const CL_DATA: u8 = 32;
pub const CL_SEND: u8 = 33;
pub const CL_COPY: u8 = 34;
pub const DR_STEP: u8 = 35;
pub const DR_REST: u8 = 36;
pub const DR_HUB: u8 = 37;
pub const CL_LINK: u8 = 38;
pub const RX_PREP: u8 = 39;
pub const RX_STAGE: u8 = 40;
pub const RX_AUTH: u8 = 41;
pub const SEND_PULL: u8 = 42;
pub const SEND_ENCODE: u8 = 43;
pub const SEND_TAG: u8 = 44;
pub const DRV: u8 = 45;

pub const NAMES: [&str; N] = [
    "out",
    "turn_rest",
    "reclaim",
    "complete",
    "wire_rx",
    "link_double",
    "lookup",
    "submit",
    "device_double",
    "tick",
    "check",
    "deliver",
    "serve_tick",
    "send",
    "put_core",
    "maintain",
    "put_progress",
    "write_flush",
    "put_take",
    "duties",
    "pass_walk",
    "pass_unit",
    "pass_rest",
    "helper_job",
    "lane_job",
    "put_parse",
    "put_auth",
    "put_digest",
    "cl_turn",
    "cl_parse",
    "cl_auth",
    "cl_crc",
    "cl_data",
    "cl_send",
    "cl_copy",
    "dr_step",
    "dr_rest",
    "dr_hub",
    "cl_link",
    "rx_prep",
    "rx_stage",
    "rx_auth",
    "send_pull",
    "send_encode",
    "send_tag",
    "driver",
];

struct State {
    on: Cell<bool>,
    mask: Cell<u64>,
    cur: Cell<u8>,
    last: Cell<u64>,
    acc: [Cell<u64>; N],
    cnt: [Cell<u64>; N],
}

thread_local! {
    static STATE: State = const {
        State {
            on: Cell::new(false),
            mask: Cell::new(u64::MAX),
            cur: Cell::new(0),
            last: Cell::new(0),
            acc: [const { Cell::new(0) }; N],
            cnt: [const { Cell::new(0) }; N],
        }
    };
}

/// `INSN_FD` holds the descriptor for the opening thread's user-mode retired-instruction counter. At -1, `ticks()` uses its architecture-specific fallback.
#[cfg(all(test, target_os = "linux"))]
static INSN_FD: core::sync::atomic::AtomicI32 = core::sync::atomic::AtomicI32::new(-1);

/// `insn_open()` returns `true` when the kernel opens the calling thread's user-mode retired-instruction counter. On success, `ticks()` reads that counter through `INSN_FD`.
#[cfg(all(test, target_os = "linux"))]
pub fn insn_open() -> bool {
    let kind = std::fs::read_to_string("/sys/bus/event_source/devices/armv8_pmuv3_0/type")
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok());
    let Some(kind) = kind else {
        return false;
    };
    let mut attr = [0_u64; 16];
    attr[0] = u64::from(kind) | (128_u64 << 32);
    // The event INST_RETIRED. Flags: exclude_kernel and exclude_hv.
    attr[1] = 0x08;
    attr[5] = (1 << 5) | (1 << 6);
    // SAFETY: `attr` provides 128 initialized bytes, matches the encoded `perf_event_attr` size, and remains readable throughout the syscall.
    let fd = unsafe { libc::syscall(libc::SYS_perf_event_open, attr.as_ptr(), 0, -1, -1, 0) };
    if fd < 0 {
        return false;
    }
    INSN_FD.store(fd as i32, core::sync::atomic::Ordering::Relaxed);
    true
}

#[cfg(all(test, target_os = "linux"))]
#[inline(always)]
fn insn_now(fd: i32) -> u64 {
    let mut value = 0_u64;
    #[cfg(target_arch = "aarch64")]
    let read = {
        let read: i64;
        // SAFETY: The `read` system call writes at most 8 bytes to `value` and returns its result in `x0`; `fd` is the counter `insn_open` opened.
        unsafe {
            core::arch::asm!(
                "svc 0",
                in("x8") 63_u64,
                inlateout("x0") i64::from(fd) => read,
                in("x1") &raw mut value,
                in("x2") 8_u64,
                options(nostack),
            );
        }
        read
    };
    #[cfg(not(target_arch = "aarch64"))]
    // SAFETY: `value` is 8 writable bytes and `fd` is the counter `insn_open` opened.
    let read = unsafe { libc::read(fd, (&raw mut value).cast(), 8) } as i64;
    assert_eq!(read, 8, "the instruction counter's read");
    value
}

#[inline(always)]
pub fn ticks() -> u64 {
    #[cfg(all(test, target_os = "linux"))]
    {
        let fd = INSN_FD.load(core::sync::atomic::Ordering::Relaxed);
        if fd >= 0 {
            return insn_now(fd);
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        let t: u64;
        // SAFETY: The `mrs` instruction writes only its output register. Reading `CNTVCT_EL0` at EL0 requires
        // kernel permission.
        unsafe {
            core::arch::asm!("mrs {t}, cntvct_el0", t = out(reg) t, options(nomem, nostack, preserves_flags));
        }
        t
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        0
    }
}

pub fn set_on(on: bool) {
    STATE.with(|s| {
        s.on.set(on);
        s.last.set(ticks());
        s.cur.set(OUT);
    });
}

#[inline(always)]
pub fn switch(cat: u8) -> u8 {
    STATE.with(|s| {
        let prev = s.cur.get();
        if !s.on.get() {
            return prev;
        }
        let now = ticks();
        let at = prev as usize;
        s.acc[at].set(s.acc[at].get() + now.wrapping_sub(s.last.get()));
        s.cnt[at].set(s.cnt[at].get() + 1);
        s.last.set(now);
        s.cur.set(cat);
        prev
    })
}

pub struct Scope(u8);

const MASKED: u8 = u8::MAX;

pub fn set_mask(mask: u64) {
    STATE.with(|s| s.mask.set(mask));
}

#[inline(always)]
pub fn scope(cat: u8) -> Scope {
    let open = STATE.with(|s| s.on.get() && s.mask.get() & (1_u64 << cat) != 0);
    if open {
        Scope(switch(cat))
    } else {
        Scope(MASKED)
    }
}

impl Drop for Scope {
    #[inline(always)]
    fn drop(&mut self) {
        if self.0 != MASKED {
            switch(self.0);
        }
    }
}

pub fn snapshot() -> ([u64; N], [u64; N]) {
    STATE.with(|s| {
        let mut acc = [0; N];
        let mut cnt = [0; N];
        for at in 0..N {
            acc[at] = s.acc[at].get();
            cnt[at] = s.cnt[at].get();
        }
        (acc, cnt)
    })
}

static AHEAD: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn set_ahead(on: bool) {
    AHEAD.store(on, core::sync::atomic::Ordering::Relaxed);
}

static ENV_AHEAD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

#[inline(always)]
pub fn ahead() -> bool {
    AHEAD.load(core::sync::atomic::Ordering::Relaxed)
        || *ENV_AHEAD.get_or_init(|| std::env::var_os("HITDEPTH_AHEAD_ALL").is_some())
}

thread_local! {
    static OLD_SHAPE: Cell<bool> = const { Cell::new(false) };
    static LEFT: Cell<u64> = const { Cell::new(0) };
    static TURN_TICKS: Cell<u64> = const { Cell::new(0) };
    static TURNS: Cell<u64> = const { Cell::new(0) };
}

pub fn set_old_shape(on: bool) {
    OLD_SHAPE.with(|old| old.set(on));
}

pub fn old_shape() -> bool {
    OLD_SHAPE.with(Cell::get)
}

#[inline(always)]
pub fn turn_enter() {
    let entered = ticks();
    switch(OUT);
    let left = LEFT.with(Cell::get);
    if left != 0 {
        TURN_TICKS.with(|sum| sum.set(sum.get() + entered.wrapping_sub(left)));
        TURNS.with(|count| count.set(count.get() + 1));
    }
    model_enter(entered, left);
}

#[inline(always)]
pub fn turn_leave() {
    switch(TURN);
    model_leave();
    LEFT.with(|left| left.set(ticks()));
}

pub fn turns() -> (u64, u64) {
    (TURN_TICKS.with(Cell::get), TURNS.with(Cell::get))
}

// Counters: plain event counts, always on.
pub const C: usize = 64;
pub const C_SENT: usize = 0;
pub const C_RECV: usize = 1;
pub const C_BUSY_SHARE: usize = 2;
pub const C_BUSY_POOL: usize = 3;
pub const C_BUSY_BEHIND: usize = 4;
pub const C_BUSY_FULL: usize = 5;
pub const C_AHEAD_POOL: usize = 6;
pub const C_AHEAD_BEHIND: usize = 7;
pub const C_AHEAD_FULL: usize = 8;
pub const C_AHEAD_SUBMITTED: usize = 9;
pub const C_SERVE: usize = 10;
pub const C_BUDGET_SPENT: usize = 11;
pub const C_SUBMITTED: usize = 12;
pub const C_VALIDATED: usize = 13;
pub const C_SEND_CALLS: usize = 14;
pub const C_GRANT_WAIT: usize = 15;
pub const C_PUT_DATA: usize = 16;
pub const C_DROPPED_REPLIES: usize = 17;
pub const C_RETRIES: usize = 18;
pub const C_HOLE_RESENDS: usize = 19;
pub const C_DUPLICATES: usize = 20;
pub const C_REPLAYS: usize = 21;
pub const C_LEAN_ENDS: usize = 22;
pub const C_REFUSED_PRESSURE: usize = 23;
pub const C_RELEASE_AHEAD: usize = 24;
pub const C_REFUSED_READS: usize = 25;
pub const C_REFUSED_BUSY: usize = 26;
pub const C_REFUSED_PEER: usize = 27;
pub const C_REFUSED_TABLE: usize = 28;
pub const C_READ_AGAIN: usize = 29;
pub const C_QP_READS_0: usize = 30;
pub const C_QP_READS_1: usize = 31;
pub const C_QP_READS_2: usize = 32;
pub const C_QP_READS_3: usize = 33;
pub const C_QP_WRITES_0: usize = 34;
pub const C_QP_WRITES_1: usize = 35;
pub const C_QP_WRITES_2: usize = 36;
pub const C_QP_WRITES_3: usize = 37;
pub const C_QP_POLLS: usize = 38;
pub const C_QP_PICKS: usize = 39;
pub const C_QP_PICKS_POLLED_0: usize = 40;
pub const C_QP_PICKS_POLLED_1: usize = 41;
pub const C_QP_PICKS_POLLED_2: usize = 42;
pub const C_QP_PICKS_POLLED_MORE: usize = 43;
pub const C_QP_JOINED: usize = 44;
pub const C_QP_JOINED_FULLER: usize = 45;
pub const C_QP_PIECES_SAME: usize = 46;
pub const C_QP_PIECES_SPLIT: usize = 47;
pub const C_QP_HELD: usize = 48;
pub const C_QP_HELD_PICKS: usize = 49;
pub const C_QP_LATE: usize = 50;
pub const C_QP_LATE_NS: usize = 51;
pub const C_QP_LATE_10US: usize = 52;
pub const C_QP_INVERSIONS: usize = 53;
pub const C_QP_FULL: usize = 54;
pub const C_QP_READS_BESIDE_WRITES: usize = 55;
pub const C_QP_TOUCH_OUT: usize = 56;
pub const C_QP_TOUCH_SPLIT: usize = 57;
pub const C_QP_PIECES_FIRST_AHEAD: usize = 58;
pub const C_QP_PIECES_SECOND_AHEAD: usize = 59;
pub const C_QP_HOLD_NS: usize = 60;
pub const C_QP_HOLD_1US: usize = 61;
pub const C_QP_HOLD_10US: usize = 62;
pub const C_QP_TICK_NO_ROOM: usize = 63;

pub const COUNT_NAMES: [&str; C] = [
    "frames_sent",
    "datagrams_received",
    "busy_share",
    "busy_pool",
    "busy_behind",
    "busy_full",
    "ahead_pool",
    "ahead_behind",
    "ahead_full",
    "ahead_submitted",
    "serve_calls",
    "budget_spent",
    "submitted",
    "validated_bytes",
    "send_calls",
    "grant_wait",
    "put_data_frames",
    "dropped_replies",
    "serve_retries",
    "hole_resends",
    "serve_duplicates",
    "serve_replays",
    "lean_ends",
    "refused_pressure",
    "release_ahead",
    "refused_reads",
    "refused_busy",
    "refused_peer",
    "refused_table",
    "read_again",
    "qp_reads_0",
    "qp_reads_1",
    "qp_reads_2",
    "qp_reads_3",
    "qp_writes_0",
    "qp_writes_1",
    "qp_writes_2",
    "qp_writes_3",
    "qp_polls",
    "qp_picks",
    "qp_picks_polled_0",
    "qp_picks_polled_1",
    "qp_picks_polled_2",
    "qp_picks_polled_more",
    "qp_joined",
    "qp_joined_fuller",
    "qp_pieces_same",
    "qp_pieces_split",
    "qp_held",
    "qp_held_picks",
    "qp_late",
    "qp_late_ns",
    "qp_late_10us",
    "qp_inversions",
    "qp_full",
    "qp_reads_beside_writes",
    "qp_touch_out",
    "qp_touch_split",
    "qp_pieces_first_ahead",
    "qp_pieces_second_ahead",
    "qp_hold_ns",
    "qp_hold_1us",
    "qp_hold_10us",
    "qp_tick_no_room",
];

thread_local! {
    static COUNTS: [Cell<u64>; C] = const { [const { Cell::new(0) }; C] };
}

#[inline(always)]
pub fn count(which: usize, by: u64) {
    COUNTS.with(|counts| counts[which].set(counts[which].get() + by));
}

pub fn counts() -> [u64; C] {
    COUNTS.with(|counts| {
        let mut out = [0; C];
        for at in 0..C {
            out[at] = counts[at].get();
        }
        out
    })
}

static BURST: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static VALIDATE: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static BATCH: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Switches of the measured tree: zero keeps the shipped value.
pub fn set_switches(burst: u32, validate: usize, batch: u32) {
    BURST.store(burst, core::sync::atomic::Ordering::Relaxed);
    VALIDATE.store(validate, core::sync::atomic::Ordering::Relaxed);
    BATCH.store(batch, core::sync::atomic::Ordering::Relaxed);
}

pub fn burst_or(shipped: u32) -> u32 {
    match BURST.load(core::sync::atomic::Ordering::Relaxed) {
        0 => shipped,
        set => set,
    }
}

pub fn validate_or(shipped: usize) -> usize {
    match VALIDATE.load(core::sync::atomic::Ordering::Relaxed) {
        0 => shipped,
        set => set,
    }
}

pub fn batch_or(shipped: u32) -> u32 {
    match BATCH.load(core::sync::atomic::Ordering::Relaxed) {
        0 => shipped,
        set => set,
    }
}

static DEVICE_DELAY: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// The turns the measured tree's device double holds each command beyond its one turn; zero is the double as
/// the cases run it.
pub fn set_device_delay(turns: u64) {
    DEVICE_DELAY.store(turns, core::sync::atomic::Ordering::Relaxed);
}

pub fn device_delay() -> u64 {
    DEVICE_DELAY.load(core::sync::atomic::Ordering::Relaxed)
}

thread_local! {
    static PEAK_VALIDATED: Cell<u64> = const { Cell::new(0) };
}

/// Keeps the most bytes one storage poll validated since the last take.
#[inline(always)]
pub fn peak_validated(bytes: u64) {
    PEAK_VALIDATED.with(|peak| peak.set(peak.get().max(bytes)));
}

pub fn take_peak_validated() -> u64 {
    PEAK_VALIDATED.with(|peak| peak.replace(0))
}

thread_local! {
    static PASS: Cell<u8> = const { Cell::new(0) };
    static PASS_SEEN: Cell<u64> = const { Cell::new(0) };
}

/// The stage of the capture pass at the entry of the duties' last call of it; zero is an idle pass.
#[inline(always)]
pub fn set_pass(stage: u8) {
    PASS.with(|pass| pass.set(stage));
    if stage != 0 {
        PASS_SEEN.with(|seen| seen.set(seen.get() + 1));
    }
}

pub fn pass() -> u8 {
    PASS.with(Cell::get)
}

/// The turns whose capture call found a pass in flight.
pub fn pass_turns() -> u64 {
    PASS_SEEN.with(Cell::get)
}

thread_local! {
    static WITH_DUTIES: Cell<bool> = const { Cell::new(false) };
}

pub fn set_with_duties(on: bool) {
    WITH_DUTIES.with(|with| with.set(on));
}

pub fn with_duties() -> bool {
    WITH_DUTIES.with(Cell::get)
}

static PUT_WINDOW: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static PUT_COPY: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

pub fn set_put(window: u32, copy: usize) {
    PUT_WINDOW.store(window, core::sync::atomic::Ordering::Relaxed);
    PUT_COPY.store(copy, core::sync::atomic::Ordering::Relaxed);
}

pub fn put_window_or(shipped: u32) -> u32 {
    match PUT_WINDOW.load(core::sync::atomic::Ordering::Relaxed) {
        0 => shipped,
        set => set,
    }
}

pub fn put_copy_or(shipped: usize) -> usize {
    match PUT_COPY.load(core::sync::atomic::Ordering::Relaxed) {
        0 => shipped,
        set => set,
    }
}

static NO_RESEND_DIGEST: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

pub fn set_no_resend_digest(on: bool) {
    NO_RESEND_DIGEST.store(on, core::sync::atomic::Ordering::Relaxed);
}

#[inline(always)]
pub fn no_resend_digest() -> bool {
    NO_RESEND_DIGEST.load(core::sync::atomic::Ordering::Relaxed)
}

static SOURCES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static CLIENT_BATCH: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

pub fn set_client(sources: u32, batch: u32) {
    SOURCES.store(sources, core::sync::atomic::Ordering::Relaxed);
    CLIENT_BATCH.store(batch, core::sync::atomic::Ordering::Relaxed);
}

pub fn sources_or(shipped: u32) -> u32 {
    match SOURCES.load(core::sync::atomic::Ordering::Relaxed) {
        0 => shipped,
        set => set,
    }
}

pub fn client_batch_or(shipped: u32) -> u32 {
    match CLIENT_BATCH.load(core::sync::atomic::Ordering::Relaxed) {
        0 => shipped,
        set => set,
    }
}

static PUTS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static PEER_PUTS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static SESSION_WINDOW: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

pub fn set_put_caps(puts: u32, peer_puts: u32, session_window: u32) {
    PUTS.store(puts, core::sync::atomic::Ordering::Relaxed);
    PEER_PUTS.store(peer_puts, core::sync::atomic::Ordering::Relaxed);
    SESSION_WINDOW.store(session_window, core::sync::atomic::Ordering::Relaxed);
}

pub fn puts_or(shipped: u32) -> u32 {
    match PUTS.load(core::sync::atomic::Ordering::Relaxed) {
        0 => shipped,
        set => set,
    }
}

pub fn peer_puts_or(shipped: u32) -> u32 {
    match PEER_PUTS.load(core::sync::atomic::Ordering::Relaxed) {
        0 => shipped,
        set => set,
    }
}

pub fn session_window_or(shipped: u32) -> u32 {
    match SESSION_WINDOW.load(core::sync::atomic::Ordering::Relaxed) {
        0 => shipped,
        set => set,
    }
}

static MID_ROUND: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn set_mid_round(on: bool) {
    MID_ROUND.store(on, core::sync::atomic::Ordering::Relaxed);
}

#[inline(always)]
pub fn mid_round() -> bool {
    MID_ROUND.load(core::sync::atomic::Ordering::Relaxed)
}

// The time model: the clock is the owner thread's own time, summed over its turns.
thread_local! {
    static MODEL: Cell<bool> = const { Cell::new(false) };
    static VCLOCK: Cell<u64> = const { Cell::new(0) };
    static EXCL_SEEN: Cell<u64> = const { Cell::new(0) };
    static IN_TURN: Cell<bool> = const { Cell::new(false) };
    static LINK_LAG: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    static DEVICE_LAG: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    static RNG: Cell<u64> = const { Cell::new(0x9E37_79B9_7F4A_7C15) };
    static CLIENT_STAMP: [Cell<u64>; 2] = const { [const { Cell::new(0) }; 2] };
    static CLIENT_ECHO: [Cell<u64>; 2] = const { [const { Cell::new(0) }; 2] };
}

fn excluded(s: &State) -> u64 {
    s.acc[LINK as usize].get()
        + s.acc[DEV as usize].get()
        + s.acc[HELPER as usize].get()
        + s.acc[LANE as usize].get()
}

/// Switches the time model on with a link latency and a device latency, each a base and a drawn spread, in
/// nanoseconds of the owner thread's own time.
pub fn set_model(on: bool, link: (u64, u64), device: (u64, u64)) {
    MODEL.with(|model| model.set(on));
    LINK_LAG.with(|lag| lag.set(link));
    DEVICE_LAG.with(|lag| lag.set(device));
}

#[inline(always)]
pub fn model() -> bool {
    MODEL.with(Cell::get)
}

fn draw(spread: u64) -> u64 {
    if spread == 0 {
        return 0;
    }
    RNG.with(|rng| {
        let mut x = rng.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        rng.set(x);
        x % (spread + 1)
    })
}

pub fn link_lag() -> u64 {
    let (base, spread) = LINK_LAG.with(Cell::get);
    base + draw(spread)
}

pub fn device_lag() -> u64 {
    let (base, spread) = DEVICE_LAG.with(Cell::get);
    base + draw(spread)
}

/// The model's clock at the last turn boundary.
pub fn vclock() -> u64 {
    VCLOCK.with(Cell::get)
}

/// The model's clock now: inside an owner turn, the boundary's clock and the turn's own time so far.
pub fn vnow() -> u64 {
    let base = VCLOCK.with(Cell::get);
    if !IN_TURN.with(Cell::get) {
        return base;
    }
    let left = LEFT.with(Cell::get);
    STATE.with(|s| {
        let at = if matches!(s.cur.get(), LINK | DEV | HELPER | LANE) {
            s.last.get()
        } else {
            ticks()
        };
        let out = excluded(s) - EXCL_SEEN.with(Cell::get);
        base + at.wrapping_sub(left).saturating_sub(out)
    })
}

/// Called by `turn_enter` behind its switch: adds the ended turn's own time to the model's clock.
fn model_enter(entered: u64, left: u64) {
    IN_TURN.with(|flag| flag.set(false));
    let excl = STATE.with(excluded);
    let seen = EXCL_SEEN.with(|seen| seen.replace(excl));
    if left != 0 {
        let own = entered.wrapping_sub(left).saturating_sub(excl - seen);
        VCLOCK.with(|clock| clock.set(clock.get() + own));
    }
}

fn model_leave() {
    IN_TURN.with(|flag| flag.set(true));
}

pub fn set_client_stamp(peer: usize, stamp: u64) {
    CLIENT_STAMP.with(|stamps| stamps[peer.min(1)].set(stamp));
}

pub fn client_stamp(peer: usize) -> u64 {
    CLIENT_STAMP.with(|stamps| stamps[peer.min(1)].get())
}

pub fn note_client_echo(peer: usize, due: u64) {
    CLIENT_ECHO.with(|echoes| {
        let echo = &echoes[peer.min(1)];
        echo.set(echo.get().max(due));
    });
}

pub fn take_client_echo(peer: usize) -> u64 {
    CLIENT_ECHO.with(|echoes| echoes[peer.min(1)].replace(0))
}

static LINK_CAPACITY: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static REQUESTS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static SESSION_SLOTS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

pub fn set_wide(link_capacity: usize, requests: u32, session_slots: u32) {
    LINK_CAPACITY.store(link_capacity, core::sync::atomic::Ordering::Relaxed);
    REQUESTS.store(requests, core::sync::atomic::Ordering::Relaxed);
    SESSION_SLOTS.store(session_slots, core::sync::atomic::Ordering::Relaxed);
}

pub fn link_capacity_or(shipped: usize) -> usize {
    match LINK_CAPACITY.load(core::sync::atomic::Ordering::Relaxed) {
        0 => shipped,
        set => set,
    }
}

pub fn requests_or(shipped: u32) -> u32 {
    match REQUESTS.load(core::sync::atomic::Ordering::Relaxed) {
        0 => {
            static ALL: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
            match *ALL.get_or_init(|| {
                std::env::var("HB_REQUESTS_ALL")
                    .ok()
                    .and_then(|text| text.parse().ok())
                    .unwrap_or(0)
            }) {
                0 => shipped,
                all => all,
            }
        }
        set => set,
    }
}

pub fn session_slots_or(shipped: u32) -> u32 {
    match SESSION_SLOTS.load(core::sync::atomic::Ordering::Relaxed) {
        0 => {
            static ALL: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
            match *ALL.get_or_init(|| {
                std::env::var("HB_SESSION_SLOTS_ALL")
                    .ok()
                    .and_then(|text| text.parse().ok())
                    .unwrap_or(0)
            }) {
                0 => shipped,
                all => all,
            }
        }
        set => set,
    }
}

thread_local! {
    static SUBMITS: std::cell::RefCell<std::collections::VecDeque<u64>> =
        const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

#[inline(always)]
pub fn note_submit() {
    if model() {
        let at = vnow();
        SUBMITS.with(|submits| submits.borrow_mut().push_back(at));
    }
}

pub fn take_submit() -> Option<u64> {
    SUBMITS.with(|submits| submits.borrow_mut().pop_front())
}

pub fn clear_submits() {
    SUBMITS.with(|submits| submits.borrow_mut().clear());
}

static RX_BATCH: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

pub fn set_rx_batch(batch: usize) {
    RX_BATCH.store(batch, core::sync::atomic::Ordering::Relaxed);
}

#[inline(always)]
pub fn rx_batch_or(shipped: usize) -> usize {
    match RX_BATCH.load(core::sync::atomic::Ordering::Relaxed) {
        0 => shipped,
        set => set.min(shipped),
    }
}

static FETCH_WINDOW: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

pub fn set_fetch_window(window: u32) {
    FETCH_WINDOW.store(window, core::sync::atomic::Ordering::Relaxed);
}

pub fn fetch_window_or(shipped: u32) -> u32 {
    match FETCH_WINDOW.load(core::sync::atomic::Ordering::Relaxed) {
        0 => shipped,
        set => set,
    }
}

static TAIL_GRANT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn set_tail_grant(on: bool) {
    TAIL_GRANT.store(on, core::sync::atomic::Ordering::Relaxed);
}

static ENV_TAIL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

#[inline(always)]
pub fn tail_grant() -> bool {
    TAIL_GRANT.load(core::sync::atomic::Ordering::Relaxed)
        || *ENV_TAIL.get_or_init(|| std::env::var_os("HB_TAIL_GRANT_ALL").is_some())
}

thread_local! {
    static TAIL_ACKS: Cell<u64> = const { Cell::new(0) };
}

pub fn note_tail_ack() {
    TAIL_ACKS.with(|acks| acks.set(acks.get() + 1));
}

pub fn tail_acks() -> u64 {
    TAIL_ACKS.with(Cell::get)
}

thread_local! {
    static PROMPT_APP: Cell<bool> = const { Cell::new(false) };
}

pub fn set_prompt_app(on: bool) {
    PROMPT_APP.with(|prompt| prompt.set(on));
}

pub fn prompt_app() -> bool {
    PROMPT_APP.with(Cell::get)
}

pub fn peek_client_echo(peer: usize) -> u64 {
    CLIENT_ECHO.with(|echoes| echoes[peer.min(1)].get())
}

thread_local! {
    static FINE_CLIENT: Cell<bool> = const { Cell::new(false) };
}

pub fn set_fine_client(on: bool) {
    FINE_CLIENT.with(|fine| fine.set(on));
}

pub fn fine_client() -> bool {
    FINE_CLIENT.with(Cell::get)
}

thread_local! {
    static WIRE_PS: Cell<u64> = const { Cell::new(0) };
}

pub fn set_wire_ps(ps: u64) {
    WIRE_PS.with(|wire| wire.set(ps));
}

pub fn wire_ps() -> u64 {
    WIRE_PS.with(Cell::get)
}

// The client's clock: each client's own measured time, the link double taken out.
pub const RB: usize = 8;
pub const PIECES: usize = N - 28;
pub const RB_EDGES: [u32; RB] = [0, 1, 2, 4, 8, 16, 32, u32::MAX];

thread_local! {
    static CLIENT_TIMED: Cell<bool> = const { Cell::new(false) };
    static CL_ACTIVE: Cell<usize> = const { Cell::new(usize::MAX) };
    static CL_BASE: Cell<u64> = const { Cell::new(0) };
    static CL_TICK0: Cell<u64> = const { Cell::new(0) };
    static CL_LINK0: Cell<u64> = const { Cell::new(0) };
    static CL_BUSY: [Cell<u64>; 2] = const { [const { Cell::new(0) }; 2] };
    static CL_WINDOWS: [Cell<u64>; 2] = const { [const { Cell::new(0) }; 2] };
    static CL_NS: [Cell<u64>; 2] = const { [const { Cell::new(0) }; 2] };
    static CL_MAX: [Cell<u64>; 2] = const { [const { Cell::new(0) }; 2] };
    static CL_BY_N: [Cell<u64>; RB] = const { [const { Cell::new(0) }; RB] };
    static CL_BY_NS: [Cell<u64>; RB] = const { [const { Cell::new(0) }; RB] };
    static CL_PEAKS: [Cell<u64>; 6] = const { [const { Cell::new(0) }; 6] };
    static CL_WAIT_N: Cell<u64> = const { Cell::new(0) };
    static CL_WAIT_NS: Cell<u64> = const { Cell::new(0) };
    static CL_IDLE_N: Cell<u64> = const { Cell::new(0) };
    static CL_IDLE_NS: Cell<u64> = const { Cell::new(0) };
    static CL_PIECE0: [Cell<u64>; PIECES] = const { [const { Cell::new(0) }; PIECES] };
    static CL_PIECE0N: [Cell<u64>; PIECES] = const { [const { Cell::new(0) }; PIECES] };
    static CL_PIECE_NS: [Cell<u64>; PIECES] = const { [const { Cell::new(0) }; PIECES] };
    static CL_PIECE_N: [Cell<u64>; PIECES] = const { [const { Cell::new(0) }; PIECES] };
}

pub fn set_client_timed(on: bool) {
    CLIENT_TIMED.with(|timed| timed.set(on));
}

pub fn client_timed() -> bool {
    CLIENT_TIMED.with(Cell::get)
}

/// The link double's time so far, with the part of a link scope that is open now.
fn link_so_far() -> (u64, u64) {
    STATE.with(|s| {
        let at = if s.cur.get() == CL_LINK {
            s.last.get()
        } else {
            ticks()
        };
        (at, s.acc[CL_LINK as usize].get())
    })
}

/// A client's work begins at `start` of the model's clock.
pub fn client_begin(peer: usize, start: u64) {
    STATE.with(|s| {
        CL_PIECE0.with(|from| (0..PIECES).for_each(|at| from[at].set(s.acc[28 + at].get())));
        CL_PIECE0N.with(|from| (0..PIECES).for_each(|at| from[at].set(s.cnt[28 + at].get())));
    });
    let (at, link) = link_so_far();
    CL_ACTIVE.with(|active| active.set(peer));
    CL_BASE.with(|base| base.set(start));
    CL_TICK0.with(|tick| tick.set(at));
    CL_LINK0.with(|seen| seen.set(link));
}

pub fn client_active(peer: usize) -> bool {
    CL_ACTIVE.with(Cell::get) == peer
}

fn client_elapsed() -> u64 {
    let (at, link) = link_so_far();
    at.wrapping_sub(CL_TICK0.with(Cell::get))
        .saturating_sub(link - CL_LINK0.with(Cell::get))
}

/// The client's clock inside its work: its start and its own time so far.
pub fn client_now() -> u64 {
    CL_BASE.with(Cell::get) + client_elapsed()
}

/// Ends the client's work, which took `received` datagrams, and returns its end on the model's clock.
pub fn client_end(peer: usize, received: u32, sent: u32) -> u64 {
    let own = client_elapsed();
    let end = CL_BASE.with(Cell::get) + own;
    CL_ACTIVE.with(|active| active.set(usize::MAX));
    let peer = peer.min(1);
    CL_BUSY.with(|busy| busy[peer].set(end));
    if received == 0 && sent == 0 {
        CL_IDLE_N.with(|n| n.set(n.get() + 1));
        CL_IDLE_NS.with(|ns| ns.set(ns.get() + own));
        return end;
    }
    STATE.with(|s| {
        CL_PIECE0.with(|from| {
            CL_PIECE_NS.with(|sum| {
                (0..PIECES).for_each(|at| {
                    sum[at].set(sum[at].get() + s.acc[28 + at].get() - from[at].get())
                })
            })
        });
        CL_PIECE0N.with(|from| {
            CL_PIECE_N.with(|sum| {
                (0..PIECES).for_each(|at| {
                    sum[at].set(sum[at].get() + s.cnt[28 + at].get() - from[at].get())
                })
            })
        });
    });
    CL_WINDOWS.with(|windows| windows[peer].set(windows[peer].get() + 1));
    CL_NS.with(|ns| ns[peer].set(ns[peer].get() + own));
    CL_MAX.with(|max| max[peer].set(max[peer].get().max(own)));
    let bucket = RB_EDGES
        .iter()
        .position(|&edge| received <= edge)
        .unwrap_or(RB - 1);
    CL_BY_N.with(|by| by[bucket].set(by[bucket].get() + 1));
    CL_BY_NS.with(|by| by[bucket].set(by[bucket].get() + own));
    end
}

pub fn client_busy(peer: usize) -> u64 {
    CL_BUSY.with(|busy| busy[peer.min(1)].get())
}

/// A poll that started `late` nanoseconds behind the arrival it answers.
pub fn client_waited(late: u64) {
    if late > 0 {
        CL_WAIT_N.with(|n| n.set(n.get() + 1));
        CL_WAIT_NS.with(|ns| ns.set(ns.get() + late));
    }
}

pub fn client_peak(which: usize, value: u64) {
    CL_PEAKS.with(|peaks| peaks[which].set(peaks[which].get().max(value)));
}

pub struct ClientStats {
    pub windows: [u64; 2],
    pub ns: [u64; 2],
    pub max: [u64; 2],
    pub by_n: [u64; RB],
    pub by_ns: [u64; RB],
    pub peaks: [u64; 6],
    pub waits: (u64, u64),
    pub idle: (u64, u64),
    pub piece_ns: [u64; PIECES],
    pub piece_n: [u64; PIECES],
}

pub fn client_stats() -> ClientStats {
    let pair = |cells: &'static std::thread::LocalKey<[Cell<u64>; 2]>| {
        cells.with(|c| [c[0].get(), c[1].get()])
    };
    ClientStats {
        windows: pair(&CL_WINDOWS),
        ns: pair(&CL_NS),
        max: pair(&CL_MAX),
        by_n: CL_BY_N.with(|by| std::array::from_fn(|at| by[at].get())),
        by_ns: CL_BY_NS.with(|by| std::array::from_fn(|at| by[at].get())),
        peaks: CL_PEAKS.with(|peaks| std::array::from_fn(|at| peaks[at].get())),
        waits: (CL_WAIT_N.with(Cell::get), CL_WAIT_NS.with(Cell::get)),
        idle: (CL_IDLE_N.with(Cell::get), CL_IDLE_NS.with(Cell::get)),
        piece_ns: CL_PIECE_NS.with(|sum| std::array::from_fn(|at| sum[at].get())),
        piece_n: CL_PIECE_N.with(|sum| std::array::from_fn(|at| sum[at].get())),
    }
}

/// Clears the client's sums at the start of the measured span.
pub fn client_clear() {
    for cells in [&CL_WINDOWS, &CL_NS, &CL_MAX] {
        cells.with(|c| c.iter().for_each(|cell| cell.set(0)));
    }
    CL_BY_N.with(|by| by.iter().for_each(|cell| cell.set(0)));
    CL_BY_NS.with(|by| by.iter().for_each(|cell| cell.set(0)));
    CL_PEAKS.with(|peaks| peaks.iter().for_each(|cell| cell.set(0)));
    CL_WAIT_N.with(|n| n.set(0));
    CL_WAIT_NS.with(|ns| ns.set(0));
    CL_IDLE_N.with(|n| n.set(0));
    CL_IDLE_NS.with(|ns| ns.set(0));
    CL_PIECE_NS.with(|sum| sum.iter().for_each(|cell| cell.set(0)));
    CL_PIECE_N.with(|sum| sum.iter().for_each(|cell| cell.set(0)));
}

// The driver's turns: each turn's own time, the link double taken out, by phase and by the datagrams
// the hub's receive returned.
pub const PHASES: usize = 3;

thread_local! {
    static DR_PHASE: Cell<usize> = const { Cell::new(0) };
    static DR_N: [[Cell<u64>; RB]; PHASES] = const { [const { [const { Cell::new(0) }; RB] }; PHASES] };
    static DR_NS: [[Cell<u64>; RB]; PHASES] = const { [const { [const { Cell::new(0) }; RB] }; PHASES] };
    static DR_MAX: [Cell<u64>; PHASES] = const { [const { Cell::new(0) }; PHASES] };
    static DR_DATAGRAMS: [Cell<u64>; PHASES] = const { [const { Cell::new(0) }; PHASES] };
}

pub fn set_driver_phase(phase: usize) {
    DR_PHASE.with(|cell| cell.set(phase.min(PHASES - 1)));
}

#[inline(always)]
pub fn driver_begin() -> (u64, u64) {
    link_so_far()
}

#[inline(always)]
pub fn driver_end(from: (u64, u64), received: usize) {
    let (at, link) = link_so_far();
    let own = at.wrapping_sub(from.0).saturating_sub(link - from.1);
    let phase = DR_PHASE.with(Cell::get);
    let bucket = RB_EDGES
        .iter()
        .position(|&edge| received as u64 <= u64::from(edge))
        .unwrap_or(RB - 1);
    DR_N.with(|n| n[phase][bucket].set(n[phase][bucket].get() + 1));
    DR_NS.with(|ns| ns[phase][bucket].set(ns[phase][bucket].get() + own));
    DR_MAX.with(|max| max[phase].set(max[phase].get().max(own)));
    DR_DATAGRAMS.with(|sum| sum[phase].set(sum[phase].get() + received as u64));
}

pub fn driver_stats(phase: usize) -> ([u64; RB], [u64; RB], u64, u64) {
    (
        DR_N.with(|n| std::array::from_fn(|at| n[phase][at].get())),
        DR_NS.with(|ns| std::array::from_fn(|at| ns[phase][at].get())),
        DR_MAX.with(|max| max[phase].get()),
        DR_DATAGRAMS.with(|sum| sum[phase].get()),
    )
}

thread_local! {
    static DROPS: Cell<u64> = const { Cell::new(0) };
}

/// Counts a fragment the fetch core dropped; true for the first eight, which the caller prints.
pub fn count_drop() -> bool {
    DROPS.with(|drops| {
        drops.set(drops.get() + 1);
        drops.get() <= 8
    })
}

static BOXES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

pub fn set_boxes(boxes: u32) {
    BOXES.store(boxes, core::sync::atomic::Ordering::Relaxed);
}

pub fn boxes_or(shipped: u32) -> u32 {
    match BOXES.load(core::sync::atomic::Ordering::Relaxed) {
        0 => shipped,
        boxes => boxes,
    }
}

static CLIENT_RING: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// A receive ring of `ring` posted buffers at each client's end of the link, filled in posting order.
pub fn set_client_ring(ring: usize) {
    CLIENT_RING.store(ring, core::sync::atomic::Ordering::Relaxed);
}

pub fn client_ring() -> usize {
    CLIENT_RING.load(core::sync::atomic::Ordering::Relaxed)
}

static CLIENT_COLD: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// A datagram delivered to a client leaves the link double with its bytes in no cache, as a device's write leaves them.
pub fn set_client_cold(on: bool) {
    CLIENT_COLD.store(on, core::sync::atomic::Ordering::Relaxed);
}

pub fn client_cold() -> bool {
    CLIENT_COLD.load(core::sync::atomic::Ordering::Relaxed)
}

/// Writes back and invalidates the cache lines of `len` bytes at `start`.
///
/// # Safety
///
/// `start` points to `len` mapped bytes.
pub unsafe fn flush(start: *const u8, len: usize) {
    #[cfg(target_arch = "aarch64")]
    {
        let mut at = (start as usize) & !63;
        let end = start as usize + len;
        while at < end {
            // SAFETY: the caller maps the range; `dc civac` changes no memory contents.
            unsafe {
                core::arch::asm!("dc civac, {line}", line = in(reg) at, options(nostack, preserves_flags));
            }
            at += 64;
        }
        // SAFETY: a barrier changes no state the program reads.
        unsafe {
            core::arch::asm!("dsb ish", options(nostack, preserves_flags));
        }
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let _ = (start, len);
    }
}

static AHEAD_NEXT: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static AHEAD_PAIR: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// Read hints of the client's receive: `next` lines of each datagram of the pair behind the one in hand, and
/// `pair` lines of a pair's second body ahead of its first digest.
pub fn set_ahead_lines(next: usize, pair: usize) {
    AHEAD_NEXT.store(next, core::sync::atomic::Ordering::Relaxed);
    AHEAD_PAIR.store(pair, core::sync::atomic::Ordering::Relaxed);
}

#[inline(always)]
pub fn ahead_next() -> usize {
    AHEAD_NEXT.load(core::sync::atomic::Ordering::Relaxed)
}

#[inline(always)]
pub fn ahead_pair() -> usize {
    AHEAD_PAIR.load(core::sync::atomic::Ordering::Relaxed)
}

/// A read hint for the line at `address`, with no bookkeeping of the test build.
#[inline(always)]
pub fn hint_line(address: *const u8) {
    #[cfg(target_arch = "aarch64")]
    // SAFETY: `prfm` is a hint with no architectural memory effect and cannot fault.
    unsafe {
        core::arch::asm!("prfm pldl1keep, [{0}]", in(reg) address, options(nostack, preserves_flags, readonly));
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let _ = address;
    }
}

static DEVICE_COLD: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// A read the device double completes leaves its buffer in no cache, as a device's write leaves it.
pub fn set_device_cold(on: bool) {
    DEVICE_COLD.store(on, core::sync::atomic::Ordering::Relaxed);
}

pub fn device_cold() -> bool {
    DEVICE_COLD.load(core::sync::atomic::Ordering::Relaxed)
}

// A fixed rate for the serve core's egress shaper, and the bytes staged for other requests
// while a request was marked ready.
static ENV_SHAPE: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

/// The fixed shaped rate in bytes a second, or zero for the shipped shaper.
#[inline(always)]
pub fn shape_rate() -> u64 {
    *ENV_SHAPE.get_or_init(|| {
        std::env::var("HB_SHAPE")
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(0)
    })
}

static ENV_DATA_BURST: std::sync::OnceLock<usize> = std::sync::OnceLock::new();

/// The frames one visit of a held data round stages, or zero for the shipped `DATA_BURST`.
#[inline(always)]
pub fn held_burst() -> usize {
    *ENV_DATA_BURST.get_or_init(|| {
        std::env::var("HB_HELD_BURST")
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(0)
    })
}

static ENV_SHORT_MAX: std::sync::OnceLock<u32> = std::sync::OnceLock::new();

/// The most fragments of a request the short-request pass takes, or zero for the shipped one.
#[inline(always)]
pub fn short_max() -> u32 {
    *ENV_SHORT_MAX.get_or_init(|| {
        std::env::var("HB_SHORT_MAX")
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(0)
    })
}

pub const SH_SLOTS: usize = 64;

thread_local! {
    static SH_BYTES: Cell<u64> = const { Cell::new(0) };
    static SH_FRAMES: Cell<u64> = const { Cell::new(0) };
    static SH_MARKED: [Cell<bool>; SH_SLOTS] = const { [const { Cell::new(false) }; SH_SLOTS] };
    static SH_SNAP: [Cell<(u64, u64)>; SH_SLOTS] = const { [const { Cell::new((0, 0)) }; SH_SLOTS] };
    static SH_WAIT: [Cell<(u64, u64)>; SH_SLOTS] = const { [const { Cell::new((0, 0)) }; SH_SLOTS] };
    static SH_COUNT: [Cell<u32>; SH_SLOTS] = const { [const { Cell::new(0) }; SH_SLOTS] };
    static SH_OWN: [Cell<u64>; SH_SLOTS] = const { [const { Cell::new(0) }; SH_SLOTS] };
    static SH_LOG: std::cell::RefCell<Vec<(u32, u64, u64, u64)>> = const { std::cell::RefCell::new(Vec::new()) };
    static SH_HELD: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

/// The slot's ready bit went from clear to set.
#[inline]
pub fn sh_mark(slot: usize) {
    if slot < SH_SLOTS {
        SH_MARKED.with(|marked| marked[slot].set(true));
        let now = (SH_BYTES.with(Cell::get), SH_FRAMES.with(Cell::get));
        SH_SNAP.with(|snap| snap[slot].set(now));
    }
}

#[inline]
pub fn sh_unmark(slot: usize) {
    if slot < SH_SLOTS {
        SH_MARKED.with(|marked| marked[slot].set(false));
    }
}

/// A frame of `bytes` wire bytes staged for `slot`.
#[inline]
pub fn sh_staged(slot: usize, bytes: u64) {
    let (total, frames) = (SH_BYTES.with(Cell::get), SH_FRAMES.with(Cell::get));
    if slot < SH_SLOTS {
        if SH_MARKED.with(|marked| marked[slot].get()) {
            let (at_bytes, at_frames) = SH_SNAP.with(|snap| snap[slot].get());
            SH_WAIT.with(|wait| {
                let (bytes_waited, frames_waited) = wait[slot].get();
                wait[slot].set((
                    bytes_waited + (total - at_bytes),
                    frames_waited + (frames - at_frames),
                ));
            });
        }
        SH_SNAP.with(|snap| snap[slot].set((total + bytes, frames + 1)));
        SH_OWN.with(|own| own[slot].set(own[slot].get() + 1));
    }
    SH_BYTES.with(|all| all.set(total + bytes));
    SH_FRAMES.with(|all| all.set(frames + 1));
}

/// The slot's request bound a manifest of `count` fragments.
pub fn sh_bound(slot: usize, count: u32) {
    if slot < SH_SLOTS {
        SH_COUNT.with(|counts| counts[slot].set(count));
    }
}

/// The slot's request left the table.
pub fn sh_released(slot: usize) {
    if slot < SH_SLOTS {
        let count = SH_COUNT.with(|counts| counts[slot].replace(0));
        let (bytes, frames) = SH_WAIT.with(|wait| wait[slot].replace((0, 0)));
        let own = SH_OWN.with(|own| own[slot].replace(0));
        SH_LOG.with(|log| log.borrow_mut().push((count, bytes, frames, own)));
    }
}

/// A poll whose data round the shaper ended ahead of a frame.
#[inline]
pub fn sh_held_poll(staged: u64) {
    SH_HELD.with(|held| {
        let (polls, frames) = held.get();
        held.set((polls + 1, frames + staged));
    });
}

pub fn sh_clear() {
    SH_LOG.with(|log| log.borrow_mut().clear());
    SH_HELD.with(|held| held.set((0, 0)));
}

pub fn sh_log() -> Vec<(u32, u64, u64, u64)> {
    SH_LOG.with(|log| log.borrow().clone())
}

pub fn sh_held() -> (u64, u64) {
    SH_HELD.with(Cell::get)
}

pub fn sh_totals() -> (u64, u64) {
    (SH_BYTES.with(Cell::get), SH_FRAMES.with(Cell::get))
}

static ENV_REPLIES: std::sync::OnceLock<u32> = std::sync::OnceLock::new();

/// The width of a peer's reply ring, or the plan's own.
#[inline(always)]
pub fn replies_or(own: u32) -> u32 {
    let set = *ENV_REPLIES.get_or_init(|| {
        std::env::var("HB_REPLIES")
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(0)
    });
    if set > 0 { set } else { own }
}

// Switches on the lookahead's hints and on the platform the engine's tables are mapped by,
// and the processor's counters of the calling thread.

static HINTS_OFF: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static SLOT_HINTS_OFF: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static LINUX_PLATFORM: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static EXTRA_HINTS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

pub fn set_hints(off: bool, slot_off: bool, extra: u32) {
    HINTS_OFF.store(off, core::sync::atomic::Ordering::Relaxed);
    SLOT_HINTS_OFF.store(slot_off, core::sync::atomic::Ordering::Relaxed);
    EXTRA_HINTS.store(extra, core::sync::atomic::Ordering::Relaxed);
}

#[inline(always)]
pub fn hints_off() -> bool {
    HINTS_OFF.load(core::sync::atomic::Ordering::Relaxed)
}

#[inline(always)]
pub fn slot_hints_off() -> bool {
    SLOT_HINTS_OFF.load(core::sync::atomic::Ordering::Relaxed)
}

#[inline(always)]
pub fn extra_hints() -> u32 {
    EXTRA_HINTS.load(core::sync::atomic::Ordering::Relaxed)
}

pub fn set_linux_platform(on: bool) {
    LINUX_PLATFORM.store(on, core::sync::atomic::Ordering::Relaxed);
}

pub fn linux_platform() -> bool {
    LINUX_PLATFORM.load(core::sync::atomic::Ordering::Relaxed)
}

/// The processor counters, each a raw event of the processor's PMU counted for the calling thread in user mode.
pub const PMU: usize = 6;
pub const PMU_NAMES: [&str; PMU] = [
    "cycles",
    "instructions",
    "l1d_refill",
    "l2d_refill",
    "ll_miss_rd",
    "dtlb_walk",
];
#[cfg(all(test, target_os = "linux"))]
const PMU_EVENTS: [u64; PMU] = [0x11, 0x08, 0x03, 0x17, 0x37, 0x34];

thread_local! {
    static PMU_FDS: Cell<[i32; PMU]> = const { Cell::new([-1; PMU]) };
}

/// Opens the counters. A counter the kernel refuses stays closed and reads as zero.
#[cfg(all(test, target_os = "linux"))]
pub fn pmu_open(mask: u64) -> usize {
    let kind = std::fs::read_to_string("/sys/bus/event_source/devices/armv8_pmuv3_0/type")
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok());
    let Some(kind) = kind else {
        return 0;
    };
    let mut fds = [-1; PMU];
    let mut opened = 0;
    for (at, event) in PMU_EVENTS
        .iter()
        .enumerate()
        .filter(|(at, _)| mask & (1 << at) != 0)
    {
        let mut attr = [0_u64; 16];
        attr[0] = u64::from(kind) | (128_u64 << 32);
        attr[1] = *event;
        // read_format: the times enabled and running. Flags: exclude_kernel and exclude_hv.
        attr[4] = 3;
        attr[5] = (1 << 5) | (1 << 6);
        // SAFETY: `attr` is a zeroed `perf_event_attr` of the size its second word states, alive across the call.
        let fd = unsafe { libc::syscall(libc::SYS_perf_event_open, attr.as_ptr(), 0, -1, -1, 0) };
        if fd >= 0 {
            fds[at] = fd as i32;
            opened += 1;
        }
    }
    PMU_FDS.with(|cell| cell.set(fds));
    opened
}

#[cfg(all(test, target_os = "linux"))]
pub fn pmu_read() -> [u64; PMU] {
    let fds = PMU_FDS.with(Cell::get);
    let mut values = [0_u64; PMU];
    for (at, fd) in fds.iter().enumerate() {
        if *fd >= 0 {
            let mut value = [0_u64; 3];
            // SAFETY: `value` is 24 writable bytes and `fd` is a counter this thread opened.
            let read = unsafe { libc::read(*fd, value.as_mut_ptr().cast(), 24) };
            if read == 24 && value[2] > 0 {
                if value[2] < value[1] {
                    PMU_SCALED.with(|cell| cell.set(cell.get() + 1));
                }
                values[at] =
                    (u128::from(value[0]) * u128::from(value[1]) / u128::from(value[2])) as u64;
            }
        }
    }
    values
}

thread_local! {
    static PMU_SCALED: Cell<u64> = const { Cell::new(0) };
}

/// The reads so far that found a counter running for less than the time it was enabled.
pub fn pmu_scaled() -> u64 {
    PMU_SCALED.with(Cell::get)
}

static SLOW_CLOCK: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// With `rounds` above zero the case's clock gains one microsecond every `rounds` rounds, in place of a round's
/// step each round.
pub fn set_slow_clock(rounds: u64) {
    SLOW_CLOCK.store(rounds, core::sync::atomic::Ordering::Relaxed);
}

pub fn slow_clock() -> u64 {
    SLOW_CLOCK.load(core::sync::atomic::Ordering::Relaxed)
}

static RIG_IDLE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static RIG_SPIN: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// While set, a round of the cases' tenure runs its script alone: the link doubles, the clients and the device
/// double stand still.
pub fn set_rig_idle(on: bool) {
    RIG_IDLE.store(on, core::sync::atomic::Ordering::Relaxed);
}

pub fn rig_idle() -> bool {
    RIG_IDLE.load(core::sync::atomic::Ordering::Relaxed)
}

/// Asks the next round of the cases' tenure to spin for `ns` nanoseconds behind its script.
pub fn set_spin(ns: u64) {
    RIG_SPIN.store(ns, core::sync::atomic::Ordering::Relaxed);
}

pub fn take_spin() -> u64 {
    RIG_SPIN.swap(0, core::sync::atomic::Ordering::Relaxed)
}

static SPIN_BODY: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// With `wide` set, the spin a round is asked for runs 64 barriers for each branch of its loop, so the same
/// time holds about a sixtieth of the branches.
pub fn set_spin_wide(wide: bool) {
    SPIN_BODY.store(u64::from(wide), core::sync::atomic::Ordering::Relaxed);
}

/// Spins for `ns` nanoseconds of the counter and returns the loop's iterations.
pub fn spin(ns: u64) -> u64 {
    let until = ticks() + ns;
    let mut turns = 0_u64;
    if SPIN_BODY.load(core::sync::atomic::Ordering::Relaxed) == 0 {
        let mut last = ticks();
        let (mut stops, mut lost) = (0_u64, 0_u64);
        loop {
            let now = ticks();
            if now >= until {
                break;
            }
            if now - last > 1_000 {
                stops += 1;
                lost += now - last;
            }
            last = now;
            core::hint::spin_loop();
            turns += 1;
        }
        SPIN_STOPS.fetch_add(stops, core::sync::atomic::Ordering::Relaxed);
        SPIN_LOST.fetch_add(lost, core::sync::atomic::Ordering::Relaxed);
        SPIN_NS.fetch_add(ns, core::sync::atomic::Ordering::Relaxed);
    } else {
        while ticks() < until {
            barriers();
            turns += 1;
        }
    }
    SPIN_TURNS.fetch_add(turns, core::sync::atomic::Ordering::Relaxed);
    turns
}

static SPIN_TURNS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

pub fn spin_turns() -> u64 {
    SPIN_TURNS.load(core::sync::atomic::Ordering::Relaxed)
}

#[inline(never)]
fn barriers() {
    macro_rules! four {
        () => {
            core::hint::spin_loop();
            core::hint::spin_loop();
            core::hint::spin_loop();
            core::hint::spin_loop();
        };
    }
    macro_rules! sixteen {
        () => {
            four!();
            four!();
            four!();
            four!();
        };
    }
    sixteen!();
    sixteen!();
    sixteen!();
    sixteen!();
}

static SPIN_STOPS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static SPIN_LOST: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static SPIN_NS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// The narrow spin's stops so far: the times two readings of the counter in a row stood more than a microsecond
/// apart, the nanoseconds of those gaps, and the nanoseconds asked in all.
pub fn spin_stops() -> (u64, u64, u64) {
    (
        SPIN_STOPS.load(core::sync::atomic::Ordering::Relaxed),
        SPIN_LOST.load(core::sync::atomic::Ordering::Relaxed),
        SPIN_NS.load(core::sync::atomic::Ordering::Relaxed),
    )
}

static ENV_WIDE_READS: std::sync::OnceLock<(u32, u32)> = std::sync::OnceLock::new();

/// The read operations and the read commands of the attach shape, or zeros for the shipped ones.
pub fn wide_reads() -> (u32, u32) {
    *ENV_WIDE_READS.get_or_init(|| {
        let of = |name: &str| {
            std::env::var(name)
                .ok()
                .and_then(|text| text.parse().ok())
                .unwrap_or(0)
        };
        (of("HB_READ_OPS"), of("HB_READ_COMMANDS"))
    })
}

// The loss switches of the link double. One datagram chosen by kind, index and position for one hit in
// `every`, dropped once; and every datagram dropped with one probability, in parts of a million.
pub const L_KINDS: usize = 40;
const KIND_GET: u8 = 5;

thread_local! {
    static LOSS_ARMED: Cell<bool> = const { Cell::new(false) };
    static LOSS_PPM: Cell<u64> = const { Cell::new(0) };
    static LOSS_RNG: Cell<u64> = const { Cell::new(0x2545_F491_4F6C_DD1D) };
    static DROP_KIND: Cell<u8> = const { Cell::new(0) };
    static DROP_INDEX: Cell<u64> = const { Cell::new(u64::MAX) };
    static DROP_NTH: Cell<u64> = const { Cell::new(0) };
    static DROP_EVERY: Cell<u64> = const { Cell::new(10) };
    static DROP_GETS: Cell<u64> = const { Cell::new(0) };
    static DROP_VICTIM: Cell<Option<(usize, u64)>> = const { Cell::new(None) };
    static DROP_DONE: Cell<bool> = const { Cell::new(true) };
    static DROP_SEEN: Cell<u64> = const { Cell::new(0) };
    static LAST_GET: [Cell<u64>; 2] = const { [const { Cell::new(u64::MAX) }; 2] };
    static LOST: std::cell::RefCell<Vec<(usize, u64)>> = const { std::cell::RefCell::new(Vec::new()) };
    static LOST_BY_KIND: [Cell<u64>; L_KINDS] = const { [const { Cell::new(0) }; L_KINDS] };
    static CARRIED_BY_KIND: [Cell<u64>; L_KINDS] = const { [const { Cell::new(0) }; L_KINDS] };
}

/// Arms the loss switches: `ppm` for every datagram; `kind` (0 for none), `index` (`u64::MAX` for any) and `nth`
/// (the position among the request's frames of the kind, 0 for any) for one hit in `every`.
pub fn set_loss(ppm: u64, seed: u64, kind: u8, index: u64, nth: u64, every: u64) {
    LOSS_PPM.with(|cell| cell.set(ppm));
    LOSS_RNG.with(|cell| {
        cell.set(0x2545_F491_4F6C_DD1D ^ seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    });
    DROP_KIND.with(|cell| cell.set(kind));
    DROP_INDEX.with(|cell| cell.set(index));
    DROP_NTH.with(|cell| cell.set(nth));
    DROP_EVERY.with(|cell| cell.set(every.max(1)));
    LOSS_ARMED.with(|cell| cell.set(ppm > 0 || kind != 0));
}

pub fn loss_armed() -> bool {
    LOSS_ARMED.with(Cell::get)
}

/// Whether the link drops this datagram, decided once at its send. `toward` 1 is the owner.
pub fn link_drop(peer: usize, toward: usize, kind: u8, request: u64, index: u64) -> bool {
    if !LOSS_ARMED.with(Cell::get) {
        return false;
    }
    let peer = peer.min(1);
    let at = (kind as usize).min(L_KINDS - 1);
    CARRIED_BY_KIND.with(|cells| cells[at].set(cells[at].get() + 1));
    let mut drop = false;
    let ppm = LOSS_PPM.with(Cell::get);
    if ppm > 0 {
        let drawn = LOSS_RNG.with(|rng| {
            let mut x = rng.get();
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            rng.set(x);
            (x >> 11) % 1_000_000
        });
        drop = drawn < ppm;
    }
    let chosen = DROP_KIND.with(Cell::get);
    if chosen != 0 {
        if kind == KIND_GET
            && toward == 1
            && LAST_GET.with(|last| last[peer].replace(request)) != request
        {
            let gets = DROP_GETS.with(|cell| cell.replace(cell.get() + 1)) + 1;
            if gets.is_multiple_of(DROP_EVERY.with(Cell::get)) {
                DROP_VICTIM.with(|cell| cell.set(Some((peer, request))));
                DROP_DONE.with(|cell| cell.set(false));
                DROP_SEEN.with(|cell| cell.set(0));
            }
        }
        if kind == chosen
            && !DROP_DONE.with(Cell::get)
            && DROP_VICTIM.with(Cell::get) == Some((peer, request))
        {
            let seen = DROP_SEEN.with(|cell| cell.replace(cell.get() + 1)) + 1;
            let (want_index, want_nth) = (DROP_INDEX.with(Cell::get), DROP_NTH.with(Cell::get));
            if (want_index == u64::MAX || want_index == index)
                && (want_nth == 0 || want_nth == seen)
            {
                DROP_DONE.with(|cell| cell.set(true));
                drop = true;
            }
        }
    }
    if drop {
        LOST_BY_KIND.with(|cells| cells[at].set(cells[at].get() + 1));
        LOST.with(|lost| {
            let mut lost = lost.borrow_mut();
            if !lost.contains(&(peer, request)) {
                lost.push((peer, request));
            }
        });
    }
    drop
}

/// Whether request `request` of `peer` lost a datagram; the note is taken off the list.
pub fn take_lost(peer: usize, request: u64) -> bool {
    LOST.with(|lost| {
        let mut lost = lost.borrow_mut();
        match lost
            .iter()
            .position(|entry| *entry == (peer.min(1), request))
        {
            Some(found) => {
                lost.swap_remove(found);
                true
            }
            None => false,
        }
    })
}

/// Datagrams the armed link carried and dropped, by frame kind.
pub fn loss_counts() -> ([u64; L_KINDS], [u64; L_KINDS]) {
    let read = |cells: &[Cell<u64>; L_KINDS]| {
        let mut out = [0; L_KINDS];
        for at in 0..L_KINDS {
            out[at] = cells[at].get();
        }
        out
    };
    (CARRIED_BY_KIND.with(read), LOST_BY_KIND.with(read))
}

// The retry ladders by switch. Zero or no variable leaves the shipped value.
fn env_or(cell: &'static std::sync::OnceLock<u64>, name: &str, own: u64) -> u64 {
    match *cell.get_or_init(|| {
        std::env::var(name)
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(0)
    }) {
        0 => own,
        set => set,
    }
}

/// The owner's retry interval in microseconds, or the plan's own.
pub fn owner_retry_or(own: u64) -> u64 {
    static SET: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    env_or(&SET, "HB_OWNER_RETRY_US", own)
}

/// The client's fetch retry interval in microseconds, or the fixture's own.
pub fn client_retry_or(own: u64) -> u64 {
    static SET: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    env_or(&SET, "HB_CLIENT_RETRY_US", own)
}

/// The client's fetch attempts, or the fixture's own.
pub fn client_attempts_or(own: u32) -> u32 {
    static SET: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    env_or(&SET, "HB_CLIENT_ATTEMPTS", u64::from(own)) as u32
}

// Two rules of the client's fetch core by switch.
fn flag(cell: &'static std::sync::OnceLock<bool>, name: &str) -> bool {
    *cell.get_or_init(|| {
        std::env::var(name)
            .ok()
            .and_then(|text| text.parse::<u64>().ok())
            .unwrap_or(0)
            != 0
    })
}

/// A fragment that arrives ahead of START binds the manifest its header names.
#[inline(always)]
pub fn bind_at_data() -> bool {
    static SET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    flag(&SET, "HB_BIND_AT_DATA")
}

#[inline(always)]
pub fn link_five() -> bool {
    static SET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    flag(&SET, "HB_LINK_FIVE")
}

/// A request that holds every fragment and awaits its COMPLETE sends its ACK again on the gap's timers.
#[inline(always)]
pub fn terminal_ack() -> bool {
    static SET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    flag(&SET, "HB_TERMINAL_ACK")
}

/// The read-response buffers of the plan's arena, or the plan's own.
pub fn read_buffers_or(own: u32) -> u32 {
    static SET: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    env_or(&SET, "HB_READ_BUFFERS", u64::from(own)) as u32
}

#[inline(always)]
pub fn release_ahead() -> bool {
    static SET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    flag(&SET, "HB_RELEASE_AHEAD")
}

/// A GET hit of one fragment sends its DATA frame alone: the owner completes the request when the transport takes the frame, and the client binds the manifest from the DATA header, completes at the frame's arrival and sends its GET alone.
#[inline(always)]
pub fn one_frame() -> bool {
    static SET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    flag(&SET, "HB_ONE_FRAME")
}

static PAIRS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// The queue pairs of the driver that stands between the command table and the simulated device; zero for none.
pub fn set_pairs(pairs: u32) {
    PAIRS.store(pairs, core::sync::atomic::Ordering::Relaxed);
}

#[inline(always)]
pub fn pairs() -> u32 {
    PAIRS.load(core::sync::atomic::Ordering::Relaxed)
}

/// The command table opens its device scope where no driver stands in front; with one, the native layer opens it.
#[inline(always)]
pub fn table_scope() -> Option<Scope> {
    (pairs() == 0).then(|| scope(DEV))
}

thread_local! {
    static QP_PEAK: [Cell<u64>; 13] = const { [const { Cell::new(0) }; 13] };
}

/// Raises peak `at` to `value`: 0 to 3 the commands out on a pair, 4 to 7 its reads, 8 to 11 its writes, 12 the longest hold of a read in ns of the model clock.
#[inline(always)]
pub fn qp_peak(at: usize, value: u64) {
    QP_PEAK.with(|peaks| peaks[at].set(peaks[at].get().max(value)));
}

pub fn qp_peaks() -> [u64; 13] {
    QP_PEAK.with(|peaks| {
        let mut out = [0; 13];
        for at in 0..13 {
            out[at] = peaks[at].get();
        }
        out
    })
}

pub fn qp_peaks_reset() {
    QP_PEAK.with(|peaks| peaks.iter().for_each(|peak| peak.set(0)));
}

static HOLD_OFF: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// With `on`, the fronted driver states the kind `ebs`, so it sends each read at its submit.
pub fn set_hold_off(on: bool) {
    HOLD_OFF.store(on, core::sync::atomic::Ordering::Relaxed);
}

#[inline(always)]
pub fn hold_off() -> bool {
    HOLD_OFF.load(core::sync::atomic::Ordering::Relaxed)
}

static DEV_FROM_NATIVE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// With `on`, the model's device time of a command starts when the simulated device first holds it.
pub fn set_dev_from_native(on: bool) {
    DEV_FROM_NATIVE.store(on, core::sync::atomic::Ordering::Relaxed);
}

pub fn dev_from_native() -> bool {
    DEV_FROM_NATIVE.load(core::sync::atomic::Ordering::Relaxed)
}

thread_local! {
    static NATIVE_AT: core::cell::RefCell<Vec<(u64, u64)>> = const { core::cell::RefCell::new(Vec::new()) };
}

/// Notes the model's clock at which the native layer took the command `token`.
pub fn note_native(token: u64, at: u64) {
    NATIVE_AT.with(|noted| noted.borrow_mut().push((token, at)));
}

pub fn take_native(token: u64) -> Option<u64> {
    NATIVE_AT.with(|noted| {
        let mut noted = noted.borrow_mut();
        let at = noted.iter().position(|&(held, _)| held == token)?;
        Some(noted.swap_remove(at).1)
    })
}

static SEND_AT_TICK: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// With `on`, a storage tick that submitted a command sends the driver's held reads at its end.
pub fn set_send_at_tick(on: bool) {
    SEND_AT_TICK.store(on, core::sync::atomic::Ordering::Relaxed);
}

#[inline(always)]
pub fn send_at_tick() -> bool {
    SEND_AT_TICK.load(core::sync::atomic::Ordering::Relaxed)
}

/// `no_kick()` returns `true` when `HB_NO_KICK` is set; the command table then skips its call of `Disk::kick`.
#[inline(always)]
pub fn no_kick() -> bool {
    static SET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    flag(&SET, "HB_NO_KICK")
}

/// `doorbell()` returns `true` when `HB_DOORBELL` is set; the fronted native layer then notes a command's device start at its pair's next poll.
#[inline(always)]
pub fn doorbell() -> bool {
    static SET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    flag(&SET, "HB_DOORBELL")
}
