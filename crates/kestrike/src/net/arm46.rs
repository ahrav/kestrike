//! With `CLOCK46=1`, each poll advances its endpoint's clock by its measured duration in ns, minus the
//! time the link spends copying and flushing. A datagram arrives at the later of its sending poll's end
//! plus `DELAY46` ns and the arrival of the datagram ahead of it, plus its bytes and 66 bytes of wire
//! framing at `WIRE46` Mbit/s (0: zero serialization time). A receive takes the datagrams that have
//! arrived by the receiving end's clock at the call. One call of the pump's turn runs one poll of the end
//! whose next event is earlier. An end whose last poll moved a datagram or a disk command polls again at
//! once; a waiting end starts its next poll at its next arrival plus a draw below `IDLEC46` ns (client)
//! or `IDLEO46` ns (owner). `DISK46` ns is the disk's time a command. `SPIN46` spin iterations run ahead
//! of each poll of an end that waited. Switch 29 of `arm13` lets the client's receive run again, up to
//! `LOOKS46` times a poll, while the last receive took a datagram.

use std::cell::Cell;

const PENDING: u64 = u64::MAX;
const FRAMING: u64 = 66;

#[derive(Clone, Copy)]
struct Conf {
    on: bool,
    ps_byte: u64,
    delay: u64,
    idle: [u64; 2],
    disk: u64,
    spin: u64,
    looks: u32,
}

thread_local! {
    static CONF: Cell<Option<Conf>> = const { Cell::new(None) };
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static CLOCK: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static FOLLOW: [Cell<bool>; 2] = const { [Cell::new(false), Cell::new(false)] };
    static LAST: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static START: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static FROM: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static HARNESS: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static INPOLL: Cell<usize> = const { Cell::new(2) };
    static DISK_AT: Cell<u64> = const { Cell::new(0) };
    static RNG: Cell<u64> = const { Cell::new(0x9E37_79B9_7F4A_7C15) };
    static CLOCK0: Cell<u64> = const { Cell::new(0) };
    static BUSY: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static BUSY_NS: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static QUIET: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static QUIET_NS: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static WAITED: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static TOOK: [Cell<u64>; 6] = const { [Cell::new(0), Cell::new(0), Cell::new(0), Cell::new(0), Cell::new(0), Cell::new(0)] };
    static LOOKS: Cell<u64> = const { Cell::new(0) };
    static LOOK_TOOK: Cell<u64> = const { Cell::new(0) };
    static LOOK_HITS: Cell<u64> = const { Cell::new(0) };
    static APP: Cell<u64> = const { Cell::new(0) };
}

fn number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

fn conf() -> Conf {
    if let Some(conf) = CONF.get() {
        return conf;
    }
    let mbit = number("WIRE46", 0);
    let conf = Conf {
        on: number("CLOCK46", 0) == 1,
        ps_byte: if mbit == 0 { 0 } else { 8_000_000 / mbit },
        delay: number("DELAY46", 20_000),
        idle: [number("IDLEC46", 60).max(1), number("IDLEO46", 150).max(1)],
        disk: number("DISK46", 0),
        spin: number("SPIN46", 0),
        looks: number("LOOKS46", 4) as u32,
    };
    CONF.set(Some(conf));
    conf
}

/// Whether the endpoint clocks govern the pump's turns.
#[inline]
pub(crate) fn active() -> bool {
    ACTIVE.get()
}

/// Each pass starts with zero counts. The endpoint clocks govern pump turns when `CLOCK46=1`.
pub(crate) fn pass_start() {
    ACTIVE.set(conf().on);
    CLOCK0.set(CLOCK.with(|clock| clock[0].get()));
    for cells in [&BUSY, &BUSY_NS, &QUIET, &QUIET_NS, &WAITED] {
        cells.with(|cells| cells.iter().for_each(|cell| cell.set(0)));
    }
    TOOK.with(|took| took.iter().for_each(|cell| cell.set(0)));
    for cell in [&LOOKS, &LOOK_TOOK, &LOOK_HITS, &APP] {
        cell.set(0);
    }
}

/// Ticks of the link's copy and flush booked to end `side`.
fn harness(side: usize) -> u64 {
    super::arm8::NET_FLUSH_SIDE.with(|sides| sides[side].get() + sides[4 + side].get())
}

fn draw(below: u64) -> u64 {
    let mut x = RNG.get();
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    RNG.set(x);
    x % below
}

/// Returns the end that polls next, the clock value its poll starts at, and whether it waited.
pub(crate) fn choose(heads: [Option<u64>; 2], disk: bool) -> (usize, u64, bool) {
    let conf = conf();
    let next = |end: usize| -> u64 {
        let clock = CLOCK.with(|clock| clock[end].get());
        if FOLLOW.with(|follow| follow[end].get()) {
            return clock;
        }
        let mut event = heads[end].unwrap_or(u64::MAX);
        if end == 1 && disk {
            event = event.min(DISK_AT.get());
        }
        if event == u64::MAX {
            return u64::MAX;
        }
        clock.max(event + draw(conf.idle[end]))
    };
    let (client, owner) = (next(0), next(1));
    if client == u64::MAX && owner == u64::MAX {
        APP.set(APP.get() + 1);
        return (0, CLOCK.with(|clock| clock[0].get()), false);
    }
    let end = usize::from(owner < client);
    let start = client.min(owner);
    let waited = !FOLLOW.with(|follow| follow[end].get());
    (end, start, waited)
}

/// Whether the disk's commands have ended by `start`.
pub(crate) fn disk_due(start: u64) -> bool {
    DISK_AT.get() <= start
}

/// Counts a poll of `end` that waited and runs the configured spin.
pub(crate) fn wait(end: usize) {
    WAITED.with(|waited| waited[end].set(waited[end].get() + 1));
    let spin = conf().spin;
    if spin != 0 {
        super::arm26::spin(spin);
    }
}

/// Starts the poll of `end` at clock value `start`.
pub(crate) fn begin(end: usize, start: u64) {
    START.with(|cell| cell[end].set(start));
    HARNESS.with(|cell| cell[end].set(harness(end)));
    FLUSH.with(|cell| cell[end].set(flush(end)));
    FROM.with(|cell| cell[end].set(super::arm8::ticks()));
    INPOLL.set(end);
}

/// Records the counter value at the first instruction of the timed poll of `end`.
#[inline]
pub(crate) fn from(end: usize, ticks: u64) {
    if ACTIVE.get() {
        FROM.with(|cell| cell[end].set(ticks));
    }
}

/// The clock of `side`: inside its own poll, the poll's start plus its ticks so far minus the link's
/// copy and flush.
pub(crate) fn now(side: usize) -> u64 {
    if INPOLL.get() != side {
        return CLOCK.with(|clock| clock[side].get());
    }
    let spent = super::arm8::ticks() - FROM.with(|cell| cell[side].get());
    let link = harness(side) - HARNESS.with(|cell| cell[side].get());
    START.with(|cell| cell[side].get()) + spent.saturating_sub(link)
}

/// Ends the poll of `end` after `ticks` timed ticks and returns its clock.
pub(crate) fn ended(end: usize, ticks: u64) -> u64 {
    let link = harness(end) - HARNESS.with(|cell| cell[end].get());
    let at = START.with(|cell| cell[end].get()) + ticks.saturating_sub(link);
    CLOCK.with(|clock| clock[end].set(at));
    INPOLL.set(2);
    at
}

/// Books the poll of `end` that took `received` datagrams. A busy poll is followed at once.
pub(crate) fn finish(end: usize, busy: bool, received: u64, ticks: u64) {
    FOLLOW.with(|follow| follow[end].set(busy));
    let ticks = ticks.saturating_sub(flush(end) - FLUSH.with(|cell| cell[end].get()));
    if busy {
        let clocked = CLOCK.with(|clock| clock[end].get()) - START.with(|cell| cell[end].get());
        CLOCKED_NS.with(|cells| cells[end].set(cells[end].get() + clocked));
    }
    let (count, sum) = if busy { (&BUSY, &BUSY_NS) } else { (&QUIET, &QUIET_NS) };
    count.with(|cells| cells[end].set(cells[end].get() + 1));
    sum.with(|cells| cells[end].set(cells[end].get() + ticks));
    if end == 0 && busy {
        TOOK.with(|took| {
            let at = (received as usize).min(5);
            took[at].set(took[at].get() + 1);
        });
    }
}

/// Sets the end of the disk's outstanding commands to `ended` plus the disk's time.
pub(crate) fn disk_from(ended: u64) {
    DISK_AT.set(ended + conf().disk);
}

/// Returns the arrival toward `to` of a datagram of `len` bytes whose sending poll ended at `sent`.
pub(crate) fn arrival(to: usize, sent: u64, len: usize) -> u64 {
    let conf = conf();
    let wire = (len as u64 + FRAMING) * conf.ps_byte / 1000;
    let at = (sent + conf.delay).max(LAST.with(|last| last[to].get())) + wire;
    LAST.with(|last| last[to].set(at));
    at
}

/// The arrival a queued datagram carries until its sending poll ends.
#[inline]
pub(crate) fn pending() -> u64 {
    if ACTIVE.get() { PENDING } else { 0 }
}

#[inline]
pub(crate) fn is_pending(at: u64) -> bool {
    at == PENDING
}

/// Looks a client's poll may add behind its first receive.
#[inline]
pub(crate) fn looks() -> u32 {
    if super::arm13::on(29) || super::arm13::on(28) || super::arm13::on(27) || super::arm13::on(26) { conf().looks } else { 0 }
}

/// Books one added look that took `got` datagrams.
#[inline]
pub(crate) fn looked(got: u32) {
    LOOKS.set(LOOKS.get() + 1);
    LOOK_TOOK.set(LOOK_TOOK.get() + u64::from(got));
    LOOK_HITS.set(LOOK_HITS.get() + u64::from(got != 0));
}

/// Formats the pass's counts on one line, each mean taken over `gets`.
pub(crate) fn take(gets: f64) -> String {
    let conf = conf();
    let pair = |cells: &'static std::thread::LocalKey<[Cell<u64>; 2]>| cells.with(|cells| [cells[0].get(), cells[1].get()]);
    let (busy, busy_ns, quiet, quiet_ns, waited) = (pair(&BUSY), pair(&BUSY_NS), pair(&QUIET), pair(&QUIET_NS), pair(&WAITED));
    let took: Vec<String> = TOOK.with(|took| took.iter().map(|cell| format!("{:.4}", cell.get() as f64 / gets)).collect());
    format!(
        "on={} wire_ps_byte={} delay={} idle={}:{} disk={} spin={} clock_ns_per_get={:.1} client_busy_ns_per_get={:.1} client_busy_per_get={:.4} client_quiet_ns_per_get={:.1} client_quiet_per_get={:.4} owner_busy_ns_per_get={:.1} owner_busy_per_get={:.4} owner_quiet_ns_per_get={:.1} owner_quiet_per_get={:.4} client_waited_per_get={:.4} owner_waited_per_get={:.4} client_took={} looks_per_get={:.4} look_hits_per_get={:.4} look_took_per_get={:.4} app_per_get={:.4}",
        u8::from(ACTIVE.get()),
        conf.ps_byte,
        conf.delay,
        conf.idle[0],
        conf.idle[1],
        conf.disk,
        conf.spin,
        (CLOCK.with(|clock| clock[0].get()) - CLOCK0.get()) as f64 / gets,
        busy_ns[0] as f64 / gets,
        busy[0] as f64 / gets,
        quiet_ns[0] as f64 / gets,
        quiet[0] as f64 / gets,
        busy_ns[1] as f64 / gets,
        busy[1] as f64 / gets,
        quiet_ns[1] as f64 / gets,
        quiet[1] as f64 / gets,
        waited[0] as f64 / gets,
        waited[1] as f64 / gets,
        took.join(":"),
        LOOKS.get() as f64 / gets,
        LOOK_HITS.get() as f64 / gets,
        LOOK_TOOK.get() as f64 / gets,
        APP.get() as f64 / gets,
    )
}

thread_local! {
    static SHORT: Cell<bool> = const { Cell::new(false) };
}

/// Records whether the last DATA frame taken left its GET short of fragments.
#[inline]
pub(crate) fn short(short: bool) {
    SHORT.set(short);
}


thread_local! {
    static LIMIT: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static FLUSH: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static CLOCKED_NS: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
}

/// Reads the clock of `side` once for a receive call; the call takes the datagrams arrived by that value.
pub(crate) fn freeze(side: usize) {
    if ACTIVE.get() {
        LIMIT.with(|limit| limit[side].set(now(side)));
    }
}

/// The clock value the current receive call of `side` read at its start.
#[inline]
pub(crate) fn limit(side: usize) -> u64 {
    LIMIT.with(|limit| limit[side].get())
}

/// Ticks of the link's flush booked to end `side`.
fn flush(side: usize) -> u64 {
    super::arm8::NET_FLUSH_SIDE.with(|sides| sides[side].get())
}

/// Formats each end's busy time a GET on its clock, which excludes the link's copy and flush.
pub(crate) fn clocked(gets: f64) -> String {
    let sums = CLOCKED_NS.with(|cells| [cells[0].get(), cells[1].get()]);
    CLOCKED_NS.with(|cells| cells.iter().for_each(|cell| cell.set(0)));
    format!("client_clocked_ns_per_get={:.1} owner_clocked_ns_per_get={:.1}", sums[0] as f64 / gets, sums[1] as f64 / gets)
}

thread_local! {
    static FOLLOWER_LEN: Cell<u64> = const { Cell::new(0) };
    static LOOKED_FULL: Cell<bool> = const { Cell::new(false) };
    static FULL_HIT: Cell<bool> = const { Cell::new(true) };
    static FULL_SKIPS: Cell<u64> = const { Cell::new(0) };
}

/// Records, for a DATA frame taken, whether its GET lacks fragments above `seen_to` and the length of
/// fragment `seen_to` of a manifest of `count` fragments and `total` bytes.
#[inline]
pub(crate) fn follower(seen_to: u32, count: u32, total: u64) {
    let short = seen_to < count;
    SHORT.set(short);
    let len = if short {
        let range = super::geometry::FragmentGeometry::fragment(seen_to, total);
        range.end - range.start
    } else {
        0
    };
    FOLLOWER_LEN.set(len);
}

/// Whether the client's receive runs again behind a receive that took a datagram.
/// Switch 29: always. Switch 28: while the last DATA frame taken left its GET short of fragments.
/// Switch 27: while that GET's next fragment holds at most `TAIL46` bytes (default 1,024).
/// Switch 26: as switch 27, and for a longer next fragment while the last look for one took a datagram;
/// behind a look for one that took none, one such look in every `PROBE46` (default 64) runs.
#[inline]
pub(crate) fn again() -> bool {
    if super::arm13::on(29) {
        return true;
    }
    if !SHORT.get() {
        return false;
    }
    if super::arm13::on(28) {
        return true;
    }
    let tail = FOLLOWER_LEN.get() <= number_once(&TAIL, "TAIL46", 1024);
    LOOKED_FULL.set(!tail);
    if super::arm13::on(27) {
        return tail;
    }
    if super::arm13::on(26) {
        if tail || FULL_HIT.get() {
            return true;
        }
        let skips = FULL_SKIPS.get() + 1;
        if skips >= number_once(&PROBE, "PROBE46", 64) {
            FULL_SKIPS.set(0);
            return true;
        }
        FULL_SKIPS.set(skips);
    }
    false
}

thread_local! {
    static TAIL: Cell<u64> = const { Cell::new(u64::MAX) };
    static PROBE: Cell<u64> = const { Cell::new(u64::MAX) };
}

fn number_once(cell: &'static std::thread::LocalKey<Cell<u64>>, name: &str, default: u64) -> u64 {
    if cell.get() == u64::MAX {
        cell.set(number(name, default));
    }
    cell.get()
}

/// Books the outcome of a look for a fragment longer than the tail bound, which switch 26 reads.
#[inline]
pub(crate) fn learned(got: u32) {
    if LOOKED_FULL.get() {
        FULL_HIT.set(got != 0);
    }
}
