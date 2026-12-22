use std::cell::Cell;
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Draw {
    Fixture,
    One,
    All,
    Hot(u64),
    Twice,
    Seq,
}

#[derive(Debug)]
pub(crate) struct Conf {
    pub(crate) keys: u64,
    pub(crate) draw: Draw,
    pub(crate) units: u64,
    pub(crate) room: u64,
    pub(crate) metadata: u64,
    pub(crate) ahead: u64,
}

fn number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

pub(crate) fn conf() -> &'static Conf {
    static CONF: OnceLock<Conf> = OnceLock::new();
    CONF.get_or_init(|| {
        let keys = number("KEYS70", 0);
        let text = std::env::var("DRAW70").unwrap_or_else(|_| "fixture".to_owned());
        let draw = match text.split_once(':') {
            Some(("hot", count)) => Draw::Hot(count.parse().expect("a hot key count")),
            _ => match text.as_str() {
                "fixture" => Draw::Fixture,
                "one" => Draw::One,
                "all" => Draw::All,
                "twice" => Draw::Twice,
                "seq" => Draw::Seq,
                other => panic!("a draw of kind {other}"),
            },
        };
        assert!(keys > 0 || draw == Draw::Fixture, "a draw over the added keys needs KEYS70");
        Conf {
            keys,
            draw,
            units: number("UNITS70", 3),
            room: number("ROOM70", 2),
            metadata: number("META70", 0),
            ahead: number("AHEAD70", 0),
        }
    })
}

pub(crate) fn keys() -> u64 {
    conf().keys
}

pub(crate) fn slots(fixture: usize) -> usize {
    fixture + conf().keys as usize
}

pub(crate) fn metadata_units(fixture: u64) -> u64 {
    match conf().metadata {
        0 => fixture,
        units => units,
    }
}

pub(crate) fn payload_bytes(fixture: usize) -> usize {
    let conf = conf();
    fixture + (conf.keys * conf.units * conf.room) as usize * crate::storage::IO_UNIT
}

pub(crate) fn media_bytes(fixture: u64) -> u64 {
    let conf = conf();
    if conf.keys == 0 {
        return fixture;
    }
    let prefix = 16u64;
    let payload = fixture - prefix * crate::storage::IO_UNIT as u64;
    payload_bytes(payload as usize) as u64 + metadata_units(prefix) * crate::storage::IO_UNIT as u64
}

pub(crate) fn key(index: u64) -> [u8; 32] {
    let mut key = [0u8; 32];
    key[..8].copy_from_slice(&(index + 1).to_le_bytes());
    key[8] = 0x70;
    key[24..].copy_from_slice(&mix(index).to_le_bytes());
    key
}
fn mix(value: u64) -> u64 {
    let mut z = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

thread_local! {
    static PHASE: Cell<usize> = const { Cell::new(0) };
    static GETS: [Cell<u64>; 2] = const { [const { Cell::new(0) }; 2] };
    static TICKS: [Cell<u64>; 4] = const { [const { Cell::new(0) }; 4] };
    static POLLS: [Cell<u64>; 4] = const { [const { Cell::new(0) }; 4] };
    static LAST: Cell<u64> = const { Cell::new(u64::MAX) };
}

pub(crate) fn index(seed: u64, next: u64) -> Option<u64> {
    let conf = conf();
    let drawn = |n: u64| mix(seed << 40 ^ n);
    Some(match conf.draw {
        Draw::Fixture => return None,
        Draw::One => conf.keys / 2,
        Draw::All => drawn(next) % conf.keys,
        Draw::Hot(count) => (drawn(next) % count) * (conf.keys / count),
        Draw::Twice => drawn(next / 2) % conf.keys,
        Draw::Seq => next % conf.keys,
    })
}

pub(crate) fn pick(record: usize, seed: u64, next: u64, fixture: [u8; 32]) -> [u8; 32] {
    if record != 0 {
        return fixture;
    }
    match index(seed, crate::net::arm71::effective(next)) {
        Some(index) => {
            let index = crate::net::arm71::placed(index);
            LAST.set(index);
            let key = key(index);
            run_ahead(&key);
            key
        }
        None => fixture,
    }
}

pub(crate) fn admitted(next: u64) {
    let phase = if conf().draw == Draw::Twice { (crate::net::arm71::effective(next) & 1) as usize } else { 0 };
    PHASE.set(phase);
    GETS.with(|gets| gets[phase].set(gets[phase].get() + 1));
}

#[inline]
pub(crate) fn polled(side: usize, ticks: u64) {
    crate::net::arm71::poll_at(side, PHASE.get(), ticks);
    let at = 2 * PHASE.get() + side;
    TICKS.with(|sums| sums[at].set(sums[at].get() + ticks));
    POLLS.with(|sums| sums[at].set(sums[at].get() + 1));
}

pub(crate) fn report(arm: &str, pass: u64) {
    let conf = conf();
    let gets: [u64; 2] = GETS.with(|gets| [gets[0].get(), gets[1].get()]);
    let per = |at: usize| {
        let sum = TICKS.with(|sums| sums[at].get());
        sum as f64 / gets[at / 2].max(1) as f64
    };
    let polls = |at: usize| {
        let sum = POLLS.with(|sums| sums[at].get());
        sum as f64 / gets[at / 2].max(1) as f64
    };
    println!(
        "PAIRPROF70 arm={arm} pass={pass} keys={} draw={:?} ahead={} media={:?} gets0={} gets1={} owner0_ns_per_get={:.1} client0_ns_per_get={:.1} owner1_ns_per_get={:.1} client1_ns_per_get={:.1} owner0_polls={:.3} client0_polls={:.3} owner1_polls={:.3} client1_polls={:.3}",
        conf.keys,
        conf.draw,
        conf.ahead,
        media_counts(),
        gets[0],
        gets[1],
        per(0),
        per(1),
        per(2),
        per(3),
        polls(0),
        polls(1),
        polls(2),
        polls(3),
    );
    reset();
}

pub(crate) fn reset() {
    arm_media();
    GETS.with(|gets| gets.iter().for_each(|cell| cell.set(0)));
    TICKS.with(|sums| sums.iter().for_each(|cell| cell.set(0)));
    POLLS.with(|sums| sums.iter().for_each(|cell| cell.set(0)));
}

pub(crate) fn engine_budget(fixture: usize) -> usize {
    fixture + conf().keys as usize * number("ENGINE70", 4096) as usize
}

const HEAD: usize = 256;

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static HOME: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
    static WRITTEN: Cell<usize> = const { Cell::new(0) };
    static SWEPT: Cell<u64> = const { Cell::new(0) };
    static MEDIA: [Cell<u64>; 3] = const { [const { Cell::new(0) }; 3] };
}

pub(crate) fn wrote(end: usize) {
    WRITTEN.set(WRITTEN.get().max(end));
}

pub(crate) fn arm_media() {
    ARMED.set(true);
}

fn counted(at: usize) {
    MEDIA.with(|counts| counts[at].set(counts[at].get() + 1));
}

pub(crate) fn media_counts() -> [u64; 3] {
    MEDIA.with(|counts| [counts[0].get(), counts[1].get(), counts[2].get()])
}

#[inline(never)]
fn sweep(bytes: &[u8]) -> u64 {
    let mut sum = 0u64;
    for word in bytes.as_chunks::<8>().0 {
        sum ^= u64::from_le_bytes(*word);
    }
    std::hint::black_box(sum)
}

pub(crate) fn read(host: &mut [u8], media: &[u8], start: usize) -> bool {
    let mode = number_once();
    let len = host.len();
    if mode == 0 || !ARMED.get() || len < 8192 {
        counted(0);
        return false;
    }
    let home = HOME.get().unwrap_or((start, len));
    HOME.set(Some(home));
    if home.1 != len {
        counted(0);
        return false;
    }
    if mode == 1 {
        host[..HEAD].copy_from_slice(&media[start..start + HEAD]);
        host[HEAD..].copy_from_slice(&media[home.0 + HEAD..home.0 + len]);
        counted(1);
        return true;
    }
    let first = 16 * crate::storage::IO_UNIT;
    let span = WRITTEN.get().saturating_sub(first + len);
    if span > 0 {
        let n = SWEPT.get();
        SWEPT.set(n + 1);
        let at = first + ((mix(n ^ 0x70) % span as u64) as usize & !(crate::storage::IO_UNIT - 1));
        sweep(&media[at..at + len]);
        counted(2);
    }
    false
}

fn number_once() -> u64 {
    static MODE: OnceLock<u64> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("MEDIA70").as_deref() {
        Ok("hot") => 1,
        Ok("sweep") => 2,
        Ok("fresh") | Err(_) => 0,
        Ok(other) => panic!("a media mode {other}"),
    })
}

pub(crate) fn route() -> bool {
    static ROUTE: OnceLock<bool> = OnceLock::new();
    *ROUTE.get_or_init(|| number("ROUTE70", 0) & 1 != 0)
}

pub(crate) fn route_bits() -> u64 {
    static BITS: OnceLock<u64> = OnceLock::new();
    *BITS.get_or_init(|| number("ROUTE70", 0))
}

type Ahead = Box<dyn FnMut(&[u8; 32])>;

thread_local! {
    static AHEAD: std::cell::RefCell<Option<Ahead>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn set_ahead(ahead: Ahead) {
    AHEAD.with(|slot| *slot.borrow_mut() = Some(ahead));
}

pub(crate) fn clear_ahead() {
    AHEAD.with(|slot| *slot.borrow_mut() = None);
}

fn run_ahead(key: &[u8; 32]) {
    if conf().ahead != 0 {
        AHEAD.with(|slot| {
            if let Some(ahead) = slot.borrow_mut().as_mut() {
                ahead(key);
            }
        });
    }
}
