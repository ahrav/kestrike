//! [`Load`] plans each phase's sends from the rows of the workload's tape. A [`Peer`] sends them and returns one [`Answer`] per send. [`Stated`] tallies and judges the answers of a phase, [`phased`] runs the phases of one owner's life, and [`record`] joins them with the owner's report. Each owner has its own [`Load`], peer and flags.
//!
//! A record's `exit` is 1 if the life has a cut or any phase fails, and 0 otherwise.

use std::collections::BTreeMap;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use serde_json::{Map, Value, json};

use super::inputs::Reader;
use super::ops::{BLOCK, Class, Compare, Op, Pool, VERSIONS, key_bytes};
use super::phases::{Step, released};
use super::timed::Row;
use crate::net::Status;

/// A paced phase fails when more than one in `LATE_IN` counted sends is late.
pub(super) const LATE_IN: u64 = 1_000;
/// A phase fails when more than one in `ASKED_AGAIN_IN` counted gets was refused under pressure and asked again. A phase of fewer gets than `ASKED_AGAIN_OF` shows no such share, since the gets that still drain at one instant can refuse several at once.
pub(super) const ASKED_AGAIN_IN: u64 = 1_000;
const ASKED_AGAIN_OF: u64 = 10_000;
/// Where the kind's bound lies below it, one send that begins later than this fails its phase: its sender stood still.
const STANDSTILL_NS: u64 = 1_000_000;
const MS: u64 = 1_000_000;
/// A flood passes when at least `FLOOD_IN_100` per 100 judged gets are late. Judged fills can independently satisfy the same threshold when they equal or outnumber judged gets.
pub(super) const FLOOD_IN_100: u64 = 99;
/// By its second sign a flood passes where `FLOOD_IN_100` in 100 judged sends of its carrying class are late and the
/// phase lasts at least this many hundredths of its tape.
const FLOOD_LASTS: u64 = 110;
const FLOOD_HEAD_NS: u64 = 8_000_000_000;
/// In a mix, send `i` fills a new key when `i % MIX == MIX - 1` and issues a get otherwise.
pub(super) const MIX: u64 = 20;
/// A lay or a refill offers a refused fill again in at most `LAY_ROUNDS` rounds.
pub(super) const LAY_ROUNDS: usize = 8;
/// The lay of a full volume sends `TOP_UP` new keys between two looks at the owner's evictions.
pub(super) const TOP_UP: u64 = 256;
/// One phase holds at most `SENDS_MOST` sends.
pub(super) const SENDS_MOST: u64 = 1 << 28;
const TENTH_NS: u128 = 10_000_000_000;

/// On a seated test thread, `clock` reads the [`turns`] scene clock in nanoseconds.
pub(super) fn clock() -> Option<u64> {
    #[cfg(test)]
    if let Some(now) = turns::read() {
        return Some(now);
    }
    crate::storage::os::clock_ticks(libc::CLOCK_MONOTONIC)
}

/// The clock that an owner of the cell keeps its requests' deadlines and waits and its volume's renewals by: the host's
/// boot clock. The owner of a seated test thread keeps the scene's clock instead, so a thread of the scene that gets no
/// processor holds the owner's waits as it holds the load's.
pub(super) fn boot_clock() -> Box<dyn crate::storage::ServingClock> {
    #[cfg(test)]
    if let Some(scene) = turns::boot() {
        return Box::new(scene);
    }
    Box::new(crate::storage::BootClock::default())
}

#[cfg(test)]
pub(super) mod turns {
    use std::cell::RefCell;
    use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
    use std::time::{Duration, Instant};

    const READS: u32 = 8;
    const LOOK: Duration = Duration::from_millis(1);
    const IDLE_NS: u64 = 500_000;
    const CLOSE_NS: u64 = 3_000;
    const FINE_NS: u64 = 200;
    /// The seat of the thread that began the scene, on which each of its owners runs.
    const OWNER: usize = 0;
    /// The most of one gap between two looks of the owner that counts as looked through.
    const GAP: Duration = Duration::from_millis(16);
    /// The host's time at which a planted stand is over with too few looks of the owner.
    const STANDS: Duration = Duration::from_secs(60);

    struct Clock {
        now: u64,
        step_ns: u64,
        idle_until: u64,
        reads: Vec<Option<u32>>,
        /// A planted stand, by the host's time that the owner has to look through while it lasts.
        stands: Option<Duration>,
        stood: Option<Stood>,
    }

    /// The stand of a peer's thread, which began at `begun`: the host's time that the owner looked at its clock through,
    /// and its last look while the stand lasts. `met` is none until the stand ends, and then whether the owner had looked
    /// through `stretch` ahead of [`STANDS`].
    struct Stood {
        stretch: Duration,
        begun: Instant,
        through: Duration,
        last: Option<Instant>,
        met: Option<bool>,
    }

    impl Stood {
        /// Ends the stand at the host's time `now` where the stretch is met or the time is over, the time first.
        fn judged(&mut self, now: Instant) {
            let (over, met) = (now - self.begun >= STANDS, self.through >= self.stretch);
            if over || met {
                self.met.get_or_insert(!over);
            }
        }
    }

    #[derive(Clone)]
    struct Turns(Arc<(Mutex<Clock>, Condvar)>);

    impl Turns {
        fn clock(&self) -> MutexGuard<'_, Clock> {
            self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
        }

        fn seat(&self) -> Seat {
            let mut clock = self.clock();
            clock.reads.push(Some(0));
            Seat {
                turns: self.clone(),
                at: clock.reads.len() - 1,
            }
        }
    }

    pub(in super::super) struct Seat {
        turns: Turns,
        at: usize,
    }

    thread_local! {
        static SEAT: RefCell<Option<Seat>> = const { RefCell::new(None) };
    }

    impl Seat {
        fn read(&self) -> u64 {
            let mut clock = self.turns.clock();
            let now = clock.now;
            if self.at == OWNER
                && let Some(stood) = clock.stood.as_mut().filter(|stood| stood.met.is_none())
            {
                let look = Instant::now();
                let gap = stood.last.replace(look).map(|last| look - last);
                stood.through += gap.unwrap_or_default().min(GAP);
                stood.judged(look);
            }
            if clock.reads[self.at] >= Some(READS) {
                let moved = &self.turns.0.1;
                let waited = moved.wait_timeout_while(clock, LOOK, |clock| clock.now == now);
                clock = waited.unwrap_or_else(PoisonError::into_inner).0;
            }
            clock.reads[self.at] = clock.reads[self.at].map(|reads| reads + 1);
            if clock.reads.iter().flatten().all(|reads| *reads > 0) {
                clock.now += match clock.idle_until.saturating_sub(clock.now) {
                    0 => clock.step_ns,
                    left @ 1..=CLOSE_NS => left.min(FINE_NS),
                    left => (left - CLOSE_NS).min(IDLE_NS),
                };
                clock
                    .reads
                    .iter_mut()
                    .flatten()
                    .for_each(|reads| *reads = 0);
                self.turns.0.1.notify_all();
            }
            clock.now
        }
    }

    impl Drop for Seat {
        fn drop(&mut self) {
            self.turns.clock().reads[self.at] = None;
        }
    }

    pub(in super::super) struct Begun;

    impl Drop for Begun {
        fn drop(&mut self) {
            hold(None);
        }
    }

    pub(in super::super) fn begin(step_ns: u64) -> Begun {
        let clock = Clock {
            now: 1_000_000_000,
            step_ns,
            idle_until: 0,
            reads: Vec::new(),
            stands: None,
            stood: None,
        };
        hold(Some(
            Turns(Arc::new((Mutex::new(clock), Condvar::new()))).seat(),
        ));
        Begun
    }

    pub(in super::super) fn another() -> Option<Seat> {
        SEAT.with_borrow(|seat| seat.as_ref().map(|seat| seat.turns.seat()))
    }

    pub(in super::super) fn hold(seat: Option<Seat>) {
        SEAT.set(seat);
    }

    /// Takes the calling thread's turn off it.
    pub(in super::super) fn leave() -> Option<Seat> {
        SEAT.take()
    }

    pub(in super::super) fn read() -> Option<u64> {
        SEAT.with_borrow(|seat| seat.as_ref().map(Seat::read))
    }

    /// Plants one stand for the scene of the calling thread. The next of its peers' threads that holds a get's whole
    /// answer, and has yet to send its receipt, stands still until the scene's owner has looked at its clock through
    /// `stretch` of the host's time.
    pub(in super::super) fn plant(stretch: Duration) {
        SEAT.with_borrow(|seat| {
            let seat = seat.as_ref().expect("a scene");
            seat.turns.clock().stands = Some(stretch);
        });
    }

    /// The host's time that the owner of the calling thread's scene looked at its clock through while the planted stand
    /// lasted, a gap between two looks counted up to [`GAP`], and whether that was the planted stretch ahead of
    /// [`STANDS`]. `None` where no peer's thread stood.
    pub(in super::super) fn stood() -> Option<(Duration, bool)> {
        SEAT.with_borrow(|seat| {
            let seat = seat.as_ref().expect("a scene");
            let clock = seat.turns.clock();
            (clock.stood.as_ref()).map(|stood| (stood.through, stood.met == Some(true)))
        })
    }

    /// Takes the planted stand of the calling thread's scene, if one is left, and ends it by what the owner did, or at
    /// [`STANDS`].
    pub(in super::super) fn stand() {
        let turns = SEAT.with_borrow(|seat| seat.as_ref().map(|seat| seat.turns.clone()));
        let Some(turns) = turns else {
            return;
        };
        let Some(stretch) = turns.clock().stands.take() else {
            return;
        };
        turns.clock().stood = Some(Stood {
            stretch,
            begun: Instant::now(),
            through: Duration::ZERO,
            last: None,
            met: None,
        });
        let lasts = || {
            let mut clock = turns.clock();
            let stood = clock.stood.as_mut().expect("the stand");
            stood.judged(Instant::now());
            stood.met.is_none()
        };
        while lasts() {
            std::thread::sleep(LOOK);
        }
    }

    pub(in super::super) fn seated() -> bool {
        SEAT.with_borrow(Option::is_some)
    }

    /// The scene's clock in microseconds, by readings that do not move it.
    pub(in super::super) struct Boot(Turns);

    impl crate::storage::ServingClock for Boot {
        fn now_us(&self) -> Option<u64> {
            Some(self.0.clock().now / 1_000)
        }
    }

    pub(in super::super) fn boot() -> Option<Boot> {
        SEAT.with_borrow(|seat| seat.as_ref().map(|seat| Boot(seat.turns.clone())))
    }

    pub(in super::super) fn now() -> Option<u64> {
        SEAT.with_borrow(|seat| seat.as_ref().map(|seat| seat.turns.clock().now))
    }

    pub(in super::super) fn idle_until(instant: u64) {
        SEAT.with_borrow(|seat| {
            if let Some(seat) = seat {
                seat.turns.clock().idle_until = instant;
            }
        });
    }
}

/// The load plans `Op::Get` and `Op::Fill` sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Planned {
    /// `at` is the planned instant in nanoseconds after the phase's begin. The peer begins the send at or after that instant.
    pub(super) at: u64,
    /// `class` indexes [`Load::classes`]; that class's metadata and body lengths split the send's bytes.
    pub(super) class: u8,
    pub(super) op: Op,
    pub(super) key: [u8; 32],
    /// `body` gives an offset into [`Load::bodies`] and a length. The peer sends those bytes for a fill and compares a get's reply against them.
    pub(super) body: (u64, u32),
    /// The peer uses [`alike`] to check a get's reply against the expected bytes according to `compare`.
    pub(super) compare: Compare,
    pub(super) behind: bool,
    pub(super) laid: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    Hit,
    Miss,
    Stored,
    /// `Refused` holds the wire value of the status the owner stated.
    Refused(u8),
    Unanswered,
    Unlike,
    Unsent,
}

impl End {
    pub(super) fn missed(self) -> bool {
        match self {
            Self::Miss => true,
            Self::Refused(code) => matches!(status(code), Some(Status::Missing | Status::Expired)),
            _ => false,
        }
    }
}

/// Each instant is a reading of [`clock`]. The value 0 means that the event did not occur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Answer {
    /// `sent` is the instant the peer handed over the send's first frame: the GET, or the fill's BEGIN.
    pub(super) sent: u64,
    /// Zero marks a missing `wrote` timestamp.
    pub(super) wrote: u64,
    /// `first_data` is the instant the peer handed over a fill's first DATA frame.
    pub(super) first_data: u64,
    /// `end` is the clock's reading once the peer has counted the send's last datagram in its ring. A get's compare follows it.
    pub(super) end: u64,
    pub(super) own: u64,
    pub(super) copied: bool,
    /// Whether the send's planned instant came while every place it could take in the owner was taken.
    pub(super) waited: bool,
    /// The frames of a get, or the DATA fragments of a fill, that the peer handed over once more.
    pub(super) again: u32,
    /// The requests by which the peer asked a get again that the owner had refused for want of a place, a buffer or a read's record. The get's other instants are those of its first request and of its last answer.
    pub(super) asked_again: u32,
    /// The frames of the send that the peer's end wrote into a posted buffer of the owner behind a clock reading ahead of the send's planned instant. A fill's body laid ahead is no frame.
    pub(super) written_ahead: u16,
    /// For each fill, the phase diagnostic reports `ahead` as counts of headers, count raises, and commands ahead of the fill's planned instant, in that order.
    pub(super) ahead: [u16; 3],
    pub(super) end_kind: End,
    /// The offset in the fill's body of the byte that the peer changed in its laid buffer.
    pub(super) changed: Option<u32>,
    /// Whether the fill's flagged PREPARE left with its BEGIN.
    pub(super) with_prepare: bool,
    pub(super) with_data: bool,
}

/// `Half` and `NineTenths` hold the stated rate in sends per second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pace {
    /// All sends are due at phase start. The peer begins each send when the owner's caps admit it, and the send's duration runs from that instant.
    Closed,
    Half(u64),
    NineTenths(u64),
    /// Each send carries its own planned instant.
    Given {
        flood: bool,
    },
}

impl Pace {
    fn even(self) -> Option<(u64, u64)> {
        match self {
            Self::Closed | Self::Given { .. } => None,
            Self::Half(rate) => Some((rate, 5)),
            Self::NineTenths(rate) => Some((rate, 9)),
        }
    }

    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::Half(_) => "half",
            Self::NineTenths(_) => "nine-tenths",
            Self::Given { flood: false } => "given",
            Self::Given { flood: true } => "flood",
        }
    }

    /// `due` returns the planned instant of send `index` in nanoseconds after the phase's begin. A closed phase yields 0. A paced phase yields `index * 10^10 / (rate * tenths)`, rounded down. A stated rate of 0 or an instant above `u64::MAX` yields `None`.
    pub(super) fn due(self, index: u64) -> Option<u64> {
        let Some((rate, tenths)) = self.even() else {
            return (self == Self::Closed).then_some(0);
        };
        let share = u128::from(rate) * u128::from(tenths);
        let due = (u128::from(index) * TENTH_NS).checked_div(share)?;
        u64::try_from(due).ok()
    }

    /// How far behind the first life `at` of `lives` begins a paced phase: 50 milliseconds a life, rounded up to whole
    /// gaps of the pace, and `at` of `lives` parts of one gap. Without the rounding the two can add up to whole gaps, and
    /// each send then meets one of another life. A closed phase begins in every life at once.
    fn behind(self, at: usize, lives: usize) -> u64 {
        const APART_NS: u64 = 50_000_000;
        let (at, lives) = (at as u128, lives as u128);
        let behind = match self.even() {
            Some((rate, tenths)) if rate > 0 => {
                let share = u128::from(rate) * u128::from(tenths);
                let gaps = (u128::from(APART_NS) * share).div_ceil(TENTH_NS);
                at * (gaps * lives + 1) * TENTH_NS / (share * lives)
            }
            _ => 0,
        };
        u64::try_from(behind).unwrap_or(u64::MAX)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rows<'r> {
    Laid,
    Open(&'r [Row]),
    Cycled(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Sealed<'r> {
    pub(super) name: &'static str,
    pub(super) rows: Rows<'r>,
    pub(super) most: u32,
    pub(super) span_ns: Option<u64>,
    pub(super) commanded: bool,
    pub(super) patience_ns: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Bound {
    pub(super) most: Option<u32>,
    pub(super) span_ns: Option<u64>,
    pub(super) from: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ask<'r> {
    /// For the initial lay and each refill, `Standing` fills each standing key once at the next version.
    Standing,
    Hits {
        pace: Pace,
        sends: u64,
    },
    Fills {
        pace: Pace,
        sends: u64,
        passes: u64,
    },
    Mix {
        pace: Pace,
        sends: u64,
        lead: u64,
    },
    /// Each row's `offset_us` is its planned instant in microseconds after the phase's begin.
    Given {
        name: &'static str,
        sends: &'r [Row],
        flood: bool,
    },
    /// `Held` asks once for each key that the load has filled, in the order of the fills, and keeps those that hit.
    Held,
    /// `Kept` asks once for each key that the last `Held` kept.
    Kept,
    Sealed(Sealed<'r>),
    /// One closed get of each standing key, in the order of the lay, whose every byte is compared.
    #[cfg(any(test, kestrike_lab))]
    Own,
    /// Closed fills of this many new keys. A refused one is offered again, as a lay's is.
    #[cfg(any(test, kestrike_lab))]
    New(u64),
    /// One closed get of each of these keys, which this load never filled.
    #[cfg(any(test, kestrike_lab))]
    Absent(&'r [u64]),
}

impl Ask<'_> {
    /// Whether a refused fill of the phase is offered again.
    fn again(&self) -> bool {
        match self {
            Self::Standing => true,
            #[cfg(any(test, kestrike_lab))]
            Self::New(_) => true,
            _ => false,
        }
    }

    fn gets(&self) -> bool {
        match self {
            Self::Standing | Self::Fills { .. } | Self::Held | Self::Kept => false,
            #[cfg(any(test, kestrike_lab))]
            Self::Absent(_) | Self::New(_) => false,
            Self::Hits { .. } | Self::Mix { .. } => true,
            #[cfg(any(test, kestrike_lab))]
            Self::Own => true,
            Self::Given { sends, .. } => sends.iter().any(|row| row.request.op == Op::Get),
            Self::Sealed(sealed) => sealed.rows != Rows::Laid,
        }
    }

    fn sealed(&self) -> Option<&Sealed<'_>> {
        match self {
            Self::Sealed(sealed) => Some(sealed),
            _ => None,
        }
    }
}

fn number(text: &str, least: u64) -> Option<u64> {
    let number = text.parse::<u64>().ok()?;
    let plain = text == number.to_string() && (least..=SENDS_MOST).contains(&number);
    plain.then_some(number)
}

impl Ask<'static> {
    pub(super) const VARIABLE: &'static str = "LOADS";
    pub(super) const RULE: &'static str = "phases apart by commas, each hits:<pace>:<sends>, fills:<pace>:<sends>:<passes> or mix:<pace>:<sends>:<lead>, with closed, half:<rate> or nine-tenths:<rate> as the pace, each rate and each count of sends from 1 and passes and lead from 0, to 268435456 in digits alone";

    pub(super) fn named(
        var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    ) -> Result<Vec<Self>, String> {
        let Some(text) = Reader(var).set(Self::VARIABLE)? else {
            return Ok(Vec::new());
        };
        let listed: Option<Vec<Self>> = text.split(',').map(Self::worded).collect();
        listed.ok_or_else(|| Reader::refused(Self::VARIABLE, &text, Self::RULE))
    }

    fn worded(word: &str) -> Option<Self> {
        let mut parts = word.split(':');
        let kind = parts.next()?;
        let pace = match parts.next()? {
            "closed" => Pace::Closed,
            "half" => Pace::Half(number(parts.next()?, 1)?),
            "nine-tenths" => Pace::NineTenths(number(parts.next()?, 1)?),
            _ => return None,
        };
        let sends = number(parts.next()?, 1)?;
        let mut last = || number(parts.next()?, 0);
        let ask = match kind {
            "hits" => Self::Hits { pace, sends },
            "fills" => Self::Fills {
                pace,
                sends,
                passes: last()?,
            },
            "mix" => Self::Mix {
                pace,
                sends,
                lead: last()?,
            },
            _ => return None,
        };
        parts.next().is_none().then_some(ask)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Phase {
    pub(super) name: &'static str,
    pub(super) pace: Pace,
    pub(super) sends: Vec<Planned>,
    pub(super) lead: usize,
}

#[derive(Debug, Clone, Copy)]
struct Keyed {
    key: u64,
    class: u8,
}

pub(super) struct Load {
    standing: Vec<Keyed>,
    asked: Vec<Keyed>,
    classes: Vec<Class>,
    pool: Pool,
    compare: Compare,
    starts: u64,
    stride: u64,
    version: u64,
    first: u64,
    fresh: u64,
    next_get: usize,
    planned: u64,
    evicting: bool,
    late_ns: u64,
    full: bool,
    opened: u64,
    held: Vec<Planned>,
    spared: u64,
    ahead: Option<Phase>,
}

fn coprime(mut left: u64, mut right: u64) -> bool {
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left == 1
}

fn keyed(rows: &[Row], op: Op, classes: usize) -> Result<Vec<Keyed>, String> {
    let mut read = Vec::new();
    let short = |_| "the load: no memory for the tape's rows".to_owned();
    read.try_reserve_exact(rows.len()).map_err(short)?;
    for row in rows {
        let request = row.request;
        let class = u8::try_from(request.class).ok();
        let class = class.filter(|&class| usize::from(class) < classes && request.op == op);
        let class = class.ok_or_else(|| {
            let (word, key) = (request.op.word(), request.key);
            format!("the load: a row of {word} {key} outside the {classes} classes or the section's word")
        })?;
        let key = request.key;
        read.push(Keyed { key, class });
    }
    Ok(read)
}

impl Load {
    pub(super) fn new(
        standing: &[Row],
        asked: &[Row],
        classes: Vec<Class>,
        pool: Pool,
        compare: Compare,
        late_ns: u64,
    ) -> Result<Self, String> {
        if classes.is_empty() || classes.len() > usize::from(u8::MAX) + 1 {
            return Err("the load: the classes count none or more than 256".to_owned());
        }
        let sized = |class: &Class| {
            let length = class.metadata.checked_add(class.body)?;
            u32::try_from(length).ok().filter(|&length| length > 0)?;
            pool.slice(0, 1, length).map(drop)
        };
        if !classes.iter().all(|class| sized(class).is_some()) {
            return Err(
                "the load: a class's lengths sum to 0, pass u32 or pass the pool's longest body"
                    .to_owned(),
            );
        }
        let standing = keyed(standing, Op::Fill, classes.len())?;
        let asked = keyed(asked, Op::Get, classes.len())?;
        if standing.is_empty() {
            return Err("the load: the tape lays no key".to_owned());
        }
        let last = standing.iter().chain(&asked).map(|row| row.key).max();
        let fresh = last.unwrap_or(0).checked_add(1);
        let fresh = fresh.ok_or("the load: the tape's keys leave no new key")?;
        let starts = pool.run_bytes() / BLOCK as u64;
        let stride = (starts / 2 + 1..=starts).find(|&stride| coprime(stride, starts));
        let stride = stride.ok_or("the load: the pool's run holds no stride")?;
        Ok(Self {
            standing,
            asked,
            classes,
            pool,
            compare,
            starts,
            stride,
            version: 0,
            first: fresh,
            fresh,
            next_get: 0,
            planned: 0,
            evicting: false,
            late_ns,
            full: false,
            opened: fresh,
            held: Vec::new(),
            spared: 0,
            ahead: None,
        })
    }

    pub(super) fn plan_ahead(&mut self, ask: Ask<'_>) -> Result<(), String> {
        let phase = self.phase(ask)?;
        self.ahead = Some(phase);
        Ok(())
    }

    /// `evicted` counts what the owner evicted from the begin of the phase `Held` to its stop: so many of the kept keys
    /// may be gone by its own hand.
    pub(super) fn stopped(&mut self, evicted: u64) {
        self.spared = evicted;
    }

    /// A load of a full volume. Each get plans a fill of its key behind it, and the lay goes on with new keys from
    /// `above` until the owner evicts.
    pub(super) fn filling(self, above: u64) -> Self {
        let fresh = self.fresh.max(above);
        Self {
            fresh,
            opened: fresh,
            full: true,
            ..self
        }
    }

    fn top_up(&mut self) -> Option<Vec<Planned>> {
        let sends = (0..TOP_UP).map(|_| self.new_key(0)).collect();
        self.evicting = false;
        sends
    }

    pub(super) fn youngest(mut self, keys: u64) -> Result<Self, String> {
        let from = usize::try_from(keys).ok().filter(|&keys| keys > 0);
        let from = from.and_then(|keys| self.standing.len().checked_sub(keys));
        let from = from.ok_or("the load: the youngest keys count none or more than are laid")?;
        let mut young: Vec<u64> = self.standing[from..].iter().map(|row| row.key).collect();
        young.sort_unstable();
        self.asked
            .retain(|row| young.binary_search(&row.key).is_ok());
        if self.asked.is_empty() {
            return Err("the load: no get asks one of the youngest keys".to_owned());
        }
        Ok(self)
    }

    pub(super) fn classes(&self) -> &[Class] {
        &self.classes
    }

    pub(super) fn bodies(&self) -> &[u8] {
        self.pool.run()
    }

    pub(super) fn evicting(&self) -> bool {
        self.evicting
    }

    #[cfg(any(test, kestrike_lab))]
    pub(super) fn fresh(&self) -> u64 {
        self.fresh
    }

    /// The next fills of new keys begin at `key`, or at the load's next new key where that one is higher.
    #[cfg(any(test, kestrike_lab))]
    pub(super) fn fresh_from(&mut self, key: u64) {
        self.fresh = self.fresh.max(key);
    }

    fn place(&self, key: u64, version: u64) -> u64 {
        let starts = u128::from(self.starts);
        let turned = u128::from(version % VERSIONS) * (starts / u128::from(VERSIONS));
        let along = u128::from(key % self.starts) * u128::from(self.stride) + turned;
        (along % starts) as u64 * BLOCK as u64
    }

    fn send(&mut self, at: u64, op: Op, row: Keyed, version: u64) -> Planned {
        let class = self.classes[usize::from(row.class)];
        let compare = match self.compare {
            Compare::Edges if !self.pool.whole(self.planned) => Compare::Edges,
            _ => Compare::Whole,
        };
        self.planned = self.planned.wrapping_add(1);
        Planned {
            at,
            class: row.class,
            op,
            key: key_bytes(row.key),
            body: (
                self.place(row.key, version),
                (class.metadata + class.body) as u32,
            ),
            compare,
            behind: false,
            laid: row.key < self.standing.len() as u64,
        }
    }

    fn get(&mut self, at: u64) -> Planned {
        let row = self.asked[self.next_get];
        self.next_get = (self.next_get + 1) % self.asked.len();
        self.send(at, Op::Get, row, self.version)
    }

    fn newly(&self, key: u64) -> Keyed {
        let laid = (key - self.first) % self.standing.len() as u64;
        let class = self.standing[laid as usize].class;
        Keyed { key, class }
    }

    fn new_key(&mut self, at: u64) -> Option<Planned> {
        let key = self.fresh;
        self.fresh = key.checked_add(1)?;
        self.evicting = true;
        let row = self.newly(key);
        Some(self.send(at, Op::Fill, row, 1))
    }

    #[cfg(any(test, kestrike_lab))]
    fn unlaid(&self, key: u64) -> Option<Keyed> {
        (key >= self.first).then(|| self.newly(key))
    }

    fn given(&mut self, at: u64, request: super::ops::Request) -> Option<Planned> {
        let class = u8::try_from(request.class).ok();
        let class = class.filter(|&class| usize::from(class) < self.classes.len())?;
        let (key, standing) = (request.key, request.key < self.first);
        match request.op {
            Op::Get if standing => Some(self.send(at, Op::Get, Keyed { key, class }, self.version)),
            Op::Get => Some(self.send(at, Op::Get, Keyed { key, class }, 1)),
            Op::Fill if !standing && request.version == 1 => {
                self.fresh = self.fresh.max(key.checked_add(1)?);
                Some(self.send(at, Op::Fill, Keyed { key, class }, 1))
            }
            Op::Fill | Op::Invalidate => None,
        }
    }

    pub(super) fn phase(&mut self, ask: Ask<'_>) -> Result<Phase, String> {
        if let Some(sealed) = ask.sealed() {
            let named = |phase: &mut Phase| phase.name == sealed.name;
            if let Some(phase) = self.ahead.take_if(named) {
                return Ok(phase);
            }
        }
        let laid = self.standing.len() as u64;
        let (name, pace, lead, counted) = match ask {
            Ask::Standing if self.version == 0 => ("lay", Pace::Closed, Some(0), laid),
            Ask::Standing => ("refill", Pace::Closed, Some(0), laid),
            Ask::Hits { pace, sends } => ("hits", pace, Some(0), sends),
            Ask::Fills {
                pace,
                sends,
                passes,
            } => ("fills", pace, passes.checked_mul(laid), sends),
            Ask::Mix { pace, sends, lead } => ("mix", pace, Some(lead), sends),
            Ask::Held => (
                "held",
                Pace::Closed,
                Some(0),
                laid + (self.fresh - self.opened),
            ),
            Ask::Kept => ("kept", Pace::Closed, Some(0), self.held.len() as u64),
            Ask::Given { name, sends, flood } => {
                let pace = Pace::Given { flood };
                (name, pace, Some(0), sends.len() as u64)
            }
            Ask::Sealed(Sealed { name, rows, .. }) => match rows {
                Rows::Laid => (name, Pace::Closed, Some(0), laid),
                Rows::Open(rows) => {
                    let pace = Pace::Given { flood: false };
                    (name, pace, Some(0), rows.len() as u64)
                }
                Rows::Cycled(gets) => (name, Pace::Closed, Some(0), gets),
            },
            #[cfg(any(test, kestrike_lab))]
            Ask::Own => ("own", Pace::Closed, Some(0), laid),
            #[cfg(any(test, kestrike_lab))]
            Ask::New(keys) => ("new", Pace::Closed, Some(0), keys),
            #[cfg(any(test, kestrike_lab))]
            Ask::Absent(keys) => ("absent", Pace::Closed, Some(0), keys.len() as u64),
        };
        let worded = |byte: u8| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-');
        if !(1..=32).contains(&name.len()) || !name.bytes().all(worded) {
            return Err(
                "the load: a phase's name holds 1 to 32 of a to z, 0 to 9 and -".to_owned(),
            );
        }
        let total = lead.and_then(|lead| lead.checked_add(counted));
        let asked = matches!(ask, Ask::Standing | Ask::Held | Ask::Kept | Ask::Sealed(_));
        let open = ask.sealed().map(|sealed| sealed.rows);
        let open = open.is_some_and(|rows| matches!(rows, Rows::Open(_)));
        let behind = u64::from(self.full && !asked || open) + 1;
        let total = total.filter(|&total| {
            counted > 0
                && total
                    .checked_mul(behind)
                    .is_some_and(|sends| sends <= SENDS_MOST)
        });
        let (Some(lead), Some(total)) = (lead, total) else {
            return Err(format!(
                "the load: a phase of {name} counts no send or holds more than {SENDS_MOST}"
            ));
        };
        let cycled = ask.sealed().map(|sealed| sealed.rows);
        let cycled = cycled.is_some_and(|rows| matches!(rows, Rows::Cycled(_)));
        let drawn = cycled || matches!(ask, Ask::Hits { .. } | Ask::Mix { .. });
        if (ask.gets() || ask == Ask::Held) && self.version == 0 || drawn && self.asked.is_empty() {
            return Err(format!(
                "the load: a phase of {name} ahead of the lay, or with no row to ask"
            ));
        }
        let mut sends: Vec<Planned> = Vec::new();
        let short = |_| format!("the load: no memory for the {total} sends of {name}");
        sends
            .try_reserve_exact((total * behind) as usize)
            .map_err(short)?;
        let lays = ask.sealed().is_some_and(|sealed| sealed.rows == Rows::Laid);
        if ask == Ask::Standing || lays {
            let next = self.version.checked_add(1);
            self.version = next.ok_or("the load: the standing keys' versions are spent")?;
            self.evicting = false;
        }
        for index in 0..total {
            let unpaced = || format!("the load: {name} states a rate of 0 or an instant past u64");
            let at = match ask {
                Ask::Given { sends: rows, .. }
                | Ask::Sealed(Sealed {
                    rows: Rows::Open(rows),
                    ..
                }) => {
                    let at = rows[index as usize].offset_us;
                    let at = at.and_then(|us| us.checked_mul(1_000));
                    at.filter(|&at| sends.last().is_none_or(|last| last.at <= at))
                }
                _ => pace.due(index),
            };
            let at = at.ok_or_else(unpaced)?;
            let send = match ask {
                Ask::Standing
                | Ask::Sealed(Sealed {
                    rows: Rows::Laid, ..
                }) => {
                    let row = self.standing[index as usize];
                    Some(self.send(at, Op::Fill, row, self.version))
                }
                Ask::Hits { .. }
                | Ask::Sealed(Sealed {
                    rows: Rows::Cycled(_),
                    ..
                }) => Some(self.get(at)),
                Ask::Fills { .. } => self.new_key(at),
                Ask::Mix { .. } if index % MIX == MIX - 1 => self.new_key(at),
                Ask::Mix { .. } => Some(self.get(at)),
                Ask::Given { sends: rows, .. }
                | Ask::Sealed(Sealed {
                    rows: Rows::Open(rows),
                    ..
                }) => self.given(at, rows[index as usize].request),
                Ask::Held => Some(match self.standing.get(index as usize) {
                    Some(&row) => self.send(at, Op::Get, row, self.version),
                    None => {
                        let row = self.newly(self.opened + (index - laid));
                        self.send(at, Op::Get, row, 1)
                    }
                }),
                Ask::Kept => self.held.get(index as usize).copied(),
                #[cfg(any(test, kestrike_lab))]
                Ask::Own => {
                    let row = self.standing[index as usize];
                    let send = self.send(at, Op::Get, row, self.version);
                    Some(Planned {
                        compare: Compare::Whole,
                        ..send
                    })
                }
                #[cfg(any(test, kestrike_lab))]
                Ask::New(_) => self.new_key(at),
                #[cfg(any(test, kestrike_lab))]
                Ask::Absent(keys) => {
                    (self.unlaid(keys[index as usize])).map(|row| self.send(at, Op::Get, row, 1))
                }
            };
            let unplanned = || {
                format!(
                    "the load: send {index} of {name} has no new key left, or is a given row outside the classes, an invalidation, or a fill of a standing key or of another version than 1"
                )
            };
            let mut send = send.ok_or_else(unplanned)?;
            let asked = |get: &Planned| get.op == Op::Get && (get.at, get.key) == (at, send.key);
            send.behind = send.op == Op::Fill && sends.last().is_some_and(asked);
            sends.push(send);
            let answered = match ask {
                Ask::Held | Ask::Kept => false,
                Ask::Sealed(Sealed {
                    rows: Rows::Open(_),
                    ..
                }) => true,
                Ask::Sealed(_) => false,
                _ => self.full,
            };
            if answered && send.op == Op::Get {
                sends.push(Planned {
                    op: Op::Fill,
                    behind: true,
                    ..send
                });
            }
        }
        Ok(Phase {
            name,
            pace,
            sends,
            lead: lead as usize,
        })
    }
}

fn status(code: u8) -> Option<Status> {
    Status::from_wire(u16::from(code))
}

fn fails(code: u8) -> bool {
    use Status::{
        ConflictingData, ConflictingRequest, CounterExhausted, DeviceError, IntegrityError,
        InvalidRequest, PermissionDenied, SessionMismatch, Short, TimedOut, TooLarge,
    };
    !status(code).is_some_and(|status| {
        !matches!(
            status,
            DeviceError
                | Short
                | IntegrityError
                | SessionMismatch
                | ConflictingRequest
                | CounterExhausted
                | InvalidRequest
                | PermissionDenied
                | ConflictingData
                | TimedOut
                | TooLarge
        )
    })
}

fn reason(code: u8) -> String {
    status(code).map_or_else(|| format!("status {code}"), |status| format!("{status:?}"))
}

pub(super) fn alike(compare: Compare, want: &[u8], at: usize, got: &[u8]) -> (bool, usize) {
    let Some(end) = (at.checked_add(got.len())).filter(|&end| end <= want.len()) else {
        return (false, 0);
    };
    if compare == Compare::Whole {
        return (got == &want[at..end], got.len());
    }
    let head = want.len().min(BLOCK);
    let tail = want.len().saturating_sub(BLOCK).max(head);
    let (mut equal, mut read) = (true, 0);
    if at < head {
        let first = (head - at).min(got.len());
        equal &= got[..first] == want[at..at + first];
        read += first;
    }
    if end > tail {
        let from = tail.max(at);
        equal &= got[from - at..] == want[from..end];
        read += end - from;
    }
    (equal, read)
}

#[derive(Debug, Clone, Default)]
pub(super) struct Times {
    ns: Vec<u64>,
    sorted: bool,
}

impl Times {
    pub(super) fn take(&mut self, ns: u64) -> bool {
        if self.ns.try_reserve(1).is_err() {
            return false;
        }
        self.ns.push(ns);
        self.sorted = false;
        true
    }

    pub(super) fn count(&self) -> usize {
        self.ns.len()
    }

    pub(super) fn quantile(&mut self, per_mille: u64) -> Option<u64> {
        if !self.sorted {
            self.ns.sort_unstable();
            self.sorted = true;
        }
        let count = self.ns.len() as u64;
        let rank = count.checked_mul(per_mille)?.div_ceil(1_000).max(1);
        self.ns.get(usize::try_from(rank - 1).ok()?).copied()
    }

    #[cfg(test)]
    pub(super) fn pooled(runs: &[&Self]) -> Option<Self> {
        let mut all = Self::default();
        for run in runs {
            all.ns.try_reserve(run.ns.len()).ok()?;
            all.ns.extend_from_slice(&run.ns);
        }
        Some(all)
    }
}

/// `bunched` returns the peak begin count in a phase-relative millisecond and the planned count in that same millisecond. Both counts use sends with `behind == false`; a nonzero `of(answer)` supplies the begin timestamp.
fn bunched(
    begin: u64,
    sends: &[Planned],
    answers: &[Answer],
    of: fn(&Answer) -> u64,
) -> Option<(u64, u64)> {
    let mut spans: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
    for (send, answer) in sends.iter().zip(answers).filter(|(send, _)| !send.behind) {
        spans.entry(send.at / MS).or_default().1 += 1;
        if of(answer) != 0 {
            let at = of(answer).saturating_sub(begin) / MS;
            spans.entry(at).or_default().0 += 1;
        }
    }
    spans.into_values().rev().max_by_key(|(begun, _)| *begun)
}

fn quantiles(times: &mut [Times]) -> Vec<Value> {
    let stated = |(class, times): (usize, &mut Times)| {
        (times.count() > 0).then(|| {
            json!({
                "class": class,
                "count": times.count(),
                "p50_ns": times.quantile(500),
                "p90_ns": times.quantile(900),
                "p99_ns": times.quantile(990),
                "p999_ns": times.quantile(999),
                "max_ns": times.quantile(1_000),
            })
        })
    };
    times.iter_mut().enumerate().filter_map(stated).collect()
}

#[derive(Debug, Clone)]
pub(super) struct Stated {
    pub(super) name: &'static str,
    pub(super) pace: Pace,
    pub(super) lead: u64,
    pub(super) offered: u64,
    pub(super) begun: u64,
    pub(super) ended: u64,
    pub(super) missed: u64,
    pub(super) standing_missed: u64,
    full: bool,
    pub(super) spared: u64,
    pub(super) turned_away: u64,
    pub(super) first_sent: Option<u64>,
    pub(super) topped: u64,
    held: Option<Vec<Planned>>,
    allowed: Option<u64>,
    youngest_missed: Option<[u8; 32]>,
    pub(super) refused: BTreeMap<u8, u64>,
    pub(super) late_ns: u64,
    /// Sends the peer began late though the owner had a place for them.
    pub(super) late: u64,
    /// Of the sends that waited for no place: those begun more than 1 us late, and the longest that one was late.
    over_1us: u64,
    longest_ns: u64,
    /// The most sends begun inside one millisecond, and those planned in it.
    bunch: Option<(u64, u64)>,
    /// Phase timing metrics based on [`Answer::wrote`].
    wrote: Wrote,
    /// Sends that began late behind a wait for a place in the owner. Their latency runs from the planned instant.
    pub(super) waited: u64,
    pub(super) flood: [(u64, u64); 2],
    /// Of a flood's judged sends of each class: those late, and all.
    flood_by: Vec<(u64, u64)>,
    /// The class that carries more than half of a flood's planned bytes, and the last planned instant.
    carries: Option<(usize, u64)>,
    pub(super) copied: u64,
    /// The frames of gets, then the fragments of fills, that the peer handed over once more.
    pub(super) again: [u64; 2],
    /// The gets that the owner refused for want of a place, a buffer or a read's record and the peer asked again, once or oftener.
    pub(super) gets_asked_again: u64,
    /// Fills whose whole body lay in the owner's posted buffers when the peer began them.
    pub(super) laid: u64,
    /// The sum of the sends' [`Answer::written_ahead`].
    pub(super) written_ahead: u64,
    /// Each entry sums the corresponding [`Answer::ahead`] entry across fills.
    pub(super) ahead: [u64; 3],
    /// The counted fills whose flagged PREPARE left with their BEGIN.
    pub(super) with_prepare: u64,
    pub(super) with_data: BTreeMap<u32, u64>,
    /// The fill whose laid body had one byte changed: its place among the phase's sends, the byte's offset in the body, how the fill ended and whether the peer copied the body again.
    pub(super) changed: Option<(usize, u32, End, bool)>,
    pub(super) unanswered: u64,
    pub(super) unlike: u64,
    pub(super) fills_offered: u64,
    pub(super) hits_asked: u64,
    pub(super) gets: Vec<Times>,
    pub(super) fills: Vec<Times>,
    pub(super) fills_from_data: Vec<Times>,
    pub(super) fills_own: Vec<Times>,
    pub(super) most: (u32, u32, u32),
    pub(super) failed: Option<String>,
    keeps: bool,
    cuts: Option<(Cuts, u64)>,
    pub(super) left: [u64; 2],
    rows: Vec<u8>,
    pub(super) begin: Option<u64>,
    pub(super) end: Option<u64>,
    pub(super) answers: Option<(String, u64)>,
}

pub(super) const ROW: usize = 56;

#[derive(Debug, Clone, Copy, Default)]
struct Wrote {
    /// `sends` counts nonzero [`Answer::wrote`] readings, including those with `answer.waited == true`.
    sends: u64,
    over_1us: u64,
    late: u64,
    longest_ns: u64,
    bunch: Option<(u64, u64)>,
}

/// The class that carries more than half of the bytes that `sends` plan, and the last planned instant.
fn carrying(classes: usize, sends: &[Planned]) -> Option<(usize, u64)> {
    let mut bytes = vec![0_u64; classes];
    for send in sends {
        *bytes.get_mut(usize::from(send.class))? += u64::from(send.body.1);
    }
    let all: u64 = bytes.iter().sum();
    let class = bytes.iter().position(|&sum| sum > all / 2)?;
    Some((class, sends.last()?.at))
}

fn flood_head(sends: &[Planned], answers: &[Answer]) -> u64 {
    let tenth = sends.last().map_or(0, |last| last.at / 10);
    let sent = |op: Op| {
        let ran =
            |(send, answer): &(&Planned, &Answer)| send.op == op && answer.end_kind != End::Unsent;
        sends.iter().zip(answers).filter(ran).count()
    };
    match sent(Op::Fill) >= sent(Op::Get) {
        true => tenth.max(FLOOD_HEAD_NS),
        false => tenth,
    }
}

fn low(key: &[u8; 32]) -> u64 {
    let key = key.last_chunk::<8>();
    key.map_or(0, |bytes| u64::from_be_bytes(*bytes))
}

fn row(begin: u64, send: &Planned, answer: &Answer) -> [u8; ROW] {
    let (kind, code) = match answer.end_kind {
        End::Hit => (0, 0),
        End::Miss => (1, 0),
        End::Stored => (2, 0),
        End::Refused(code) => (3, code),
        End::Unanswered => (4, 0),
        End::Unlike => (5, 0),
        End::Unsent => (6, 0),
    };
    let key = low(&send.key);
    let due = begin.saturating_add(send.at);
    let words = [due, answer.sent, answer.first_data, answer.end, key];
    let mut row = [0; ROW];
    for (at, word) in words.into_iter().enumerate() {
        row[at * 8..][..8].copy_from_slice(&word.to_le_bytes());
    }
    let own = u32::try_from(answer.own).unwrap_or(u32::MAX);
    row[40..44].copy_from_slice(&own.to_le_bytes());
    let fill = u8::from(send.op == Op::Fill);
    row[44..48].copy_from_slice(&[send.class, fill, kind, code]);
    row[48..].copy_from_slice(&answer.wrote.to_le_bytes());
    row
}

impl Stated {
    pub(super) fn new(name: &'static str, pace: Pace, classes: usize, late_ns: u64) -> Self {
        Self {
            name,
            pace,
            late_ns,
            lead: 0,
            offered: 0,
            begun: 0,
            ended: 0,
            missed: 0,
            standing_missed: 0,
            full: false,
            spared: 0,
            turned_away: 0,
            first_sent: None,
            topped: 0,
            held: None,
            allowed: None,
            youngest_missed: None,
            refused: BTreeMap::new(),
            late: 0,
            flood: [(0, 0); 2],
            flood_by: vec![(0, 0); classes],
            carries: None,
            waited: 0,
            over_1us: 0,
            longest_ns: 0,
            bunch: None,
            wrote: Wrote::default(),
            copied: 0,
            again: [0; 2],
            gets_asked_again: 0,
            laid: 0,
            written_ahead: 0,
            ahead: [0; 3],
            with_prepare: 0,
            with_data: BTreeMap::new(),
            unanswered: 0,
            changed: None,
            unlike: 0,
            fills_offered: 0,
            hits_asked: 0,
            gets: vec![Times::default(); classes],
            fills: vec![Times::default(); classes],
            fills_from_data: vec![Times::default(); classes],
            fills_own: vec![Times::default(); classes],
            most: (0, 0, 0),
            failed: None,
            keeps: false,
            cuts: None,
            left: [0; 2],
            rows: Vec::new(),
            begin: None,
            end: None,
            answers: None,
        }
    }

    pub(super) fn keeping(self) -> Self {
        Self {
            keeps: true,
            ..self
        }
    }

    fn of(self, load: &Load, ask: Ask<'_>) -> Self {
        Self {
            held: (ask == Ask::Held).then(Vec::new),
            allowed: (ask == Ask::Kept).then_some(load.spared),
            full: load.full,
            cuts: ask.sealed().and_then(|sealed| {
                let cuts = match sealed.rows {
                    Rows::Laid => Cuts::Lay,
                    Rows::Open(_) => Cuts::Replay,
                    Rows::Cycled(_) => Cuts::Cycle,
                };
                sealed.span_ns.map(|span| (cuts, span))
            }),
            ..self
        }
    }

    pub(super) fn publish(&mut self, dir: &std::path::Path, index: u32) -> Result<(), String> {
        let file = format!("cell-answers-{index}-{}", self.name);
        let rows = std::mem::take(&mut self.rows);
        let written = super::state::publish(dir, &file, &rows);
        written.map_err(|error| format!("{file}: {:?}", error.kind()))?;
        self.answers = Some((file, (rows.len() / ROW) as u64));
        Ok(())
    }

    fn fail(&mut self, why: impl FnOnce() -> String) {
        if self.failed.is_none() {
            self.failed = Some(why());
        }
    }

    pub(super) fn count(
        &mut self,
        sends: &[Planned],
        lead: usize,
        begin: u64,
        answers: &[Answer],
        again: bool,
    ) {
        if answers.len() != sends.len() {
            let (answered, sent) = (answers.len(), sends.len());
            self.fail(|| format!("the peer answered {answered} of {sent} sends"));
            return;
        }
        let paced = self.pace != Pace::Closed;
        let head = flood_head(sends, answers);
        self.lead = (self.lead).saturating_add(lead.min(sends.len()) as u64);
        self.begin.get_or_insert(begin);
        self.end = self.end.max(answers.iter().map(|answer| answer.end).max());
        if self.pace == (Pace::Given { flood: true }) && self.carries.is_none() {
            self.carries = carrying(self.flood_by.len(), sends);
        }
        if paced {
            let by_sent = || bunched(begin, sends, answers, |answer| answer.sent);
            self.bunch = self.bunch.or_else(by_sent);
            let by_wrote = || bunched(begin, sends, answers, |answer| answer.wrote);
            self.wrote.bunch = self.wrote.bunch.or_else(by_wrote);
        }
        if self.keeps {
            if self.rows.try_reserve(ROW * sends.len()).is_err() {
                self.fail(|| "no memory for the answers' rows".to_owned());
                return;
            }
            let sent = |(_, answer): &(_, &Answer)| answer.end_kind != End::Unsent;
            for (send, answer) in sends.iter().zip(answers).filter(sent) {
                self.rows.extend_from_slice(&row(begin, send, answer));
            }
        }
        for (index, (send, answer)) in sends.iter().zip(answers).enumerate() {
            let class = usize::from(send.class);
            let (fill, began) = (send.op == Op::Fill, answer.sent != 0);
            let due = begin.checked_add(send.at);
            let asked = (index.checked_sub(1)).filter(|_| send.behind);
            let asked = asked.map(|get| answers[get]);
            if fill && answer.ahead != [0; 3] {
                let [headers, counts, commands] = answer.ahead.map(u64::from);
                for (sum, more) in self.ahead.iter_mut().zip([headers, counts, commands]) {
                    *sum = sum.saturating_add(more);
                }
                self.fail(|| {
                    format!("send {index}, a fill, had ahead of its planned instant: headers {headers}, raises of a count {counts}, commands at most {commands}")
                });
            }
            if answer.written_ahead > 0 {
                let frames = u64::from(answer.written_ahead);
                self.written_ahead = self.written_ahead.saturating_add(frames);
                self.fail(|| {
                    format!("{frames} frames of send {index} were written into a posted buffer ahead of its planned instant")
                });
            }
            if answer.end_kind == End::Unsent {
                let missed = asked.is_some_and(|get| get.end_kind.missed());
                if let Some((cuts, span)) = self.cuts.filter(|_| !began) {
                    let slack = SLACK_NS.min(span / 10);
                    let due = cuts == Cuts::Replay && !send.behind;
                    let overdue = due && send.at.saturating_add(slack) <= span;
                    self.left[0] += u64::from(asked.is_none() || missed);
                    self.left[1] += u64::from(overdue);
                    continue;
                }
                if began || asked.is_none() || missed && !self.full {
                    self.fail(|| format!("the peer left send {index} out"));
                }
                self.spared += u64::from(missed);
                continue;
            }
            let release = match asked {
                Some(get) => get.end_kind.missed().then_some(get.end),
                None => due,
            };
            // A frame leaves between `wrote` and `sent`: a thread that stands still between the two marks `sent` behind an owner that has the frame already and asks for the body.
            let left = match answer.wrote {
                0 => answer.sent,
                wrote => wrote.min(answer.sent),
            };
            let said = match answer.end_kind {
                End::Unanswered | End::Refused(_) => true,
                End::Hit | End::Miss | End::Unlike => !fill,
                End::Stored => fill && (left..=answer.end).contains(&answer.first_data),
                End::Unsent => false,
            };
            let timely = answer.end_kind == End::Unanswered || began && answer.end >= answer.sent;
            let bound = paced || send.behind;
            let ahead = bound && began && release.is_none_or(|release| answer.sent < release);
            let known = class < self.gets.len() && send.op != Op::Invalidate;
            if !said || !timely || ahead || !known {
                self.fail(|| format!("the peer's answer to send {index} contradicts the send"));
                continue;
            }
            if let Some(byte) = answer.changed {
                self.changed = Some((index, byte, answer.end_kind, answer.copied));
                continue;
            }
            if answer.end_kind == End::Hit {
                self.hits_asked = (self.hits_asked).saturating_add(u64::from(send.body.1));
            }
            let failing = match answer.end_kind {
                End::Unanswered => Some("had no answer".to_owned()),
                End::Unlike => Some("came back with other bytes".to_owned()),
                End::Refused(code) if fails(code) => Some(format!("was refused {}", reason(code))),
                _ => None,
            };
            if let Some(how) = failing {
                self.fail(|| format!("send {index} {how}"));
            }
            self.turned_away += u64::from(match answer.end_kind {
                End::Refused(_) => true,
                ended => ended.missed(),
            });
            self.turned_away += u64::from(answer.asked_again);
            if began {
                let first = self.first_sent.get_or_insert(answer.sent);
                *first = answer.sent.min(*first);
            }
            if index < lead {
                continue;
            }
            let from = match due {
                Some(due) if paced => due,
                _ => answer.sent,
            };
            self.offered += 1;
            self.fills_offered += u64::from(fill);
            self.begun += u64::from(began);
            self.copied += u64::from(fill && answer.copied);
            self.with_prepare += u64::from(fill && answer.with_prepare);
            if fill {
                *self.with_data.entry(send.body.1).or_default() += u64::from(answer.with_data);
            }
            self.again[usize::from(fill)] += u64::from(answer.again);
            self.gets_asked_again += u64::from(answer.asked_again > 0);
            let ready = if paced { release.unwrap_or(from) } else { from };
            let behind_ns = match began {
                true => answer.sent.saturating_sub(ready),
                false => 0,
            };
            let late = behind_ns > self.late_ns;
            if !answer.waited {
                self.over_1us += u64::from(behind_ns > 1_000);
                self.longest_ns = self.longest_ns.max(behind_ns);
            }
            if answer.wrote != 0 {
                let behind_ns = answer.wrote.saturating_sub(ready);
                self.wrote.sends += 1;
                if !answer.waited {
                    self.wrote.over_1us += u64::from(behind_ns > 1_000);
                    self.wrote.late += u64::from(behind_ns > self.late_ns);
                    self.wrote.longest_ns = self.wrote.longest_ns.max(behind_ns);
                }
            }
            self.late += u64::from(late && !answer.waited);
            self.waited += u64::from(late && answer.waited);
            self.laid += u64::from(fill && answer.first_data != 0 && !answer.copied);
            if self.pace == (Pace::Given { flood: true }) && began && send.at > head {
                let begun_late = u64::from(answer.sent - ready >= self.late_ns);
                for (late, judged) in [
                    &mut self.flood[usize::from(fill)],
                    &mut self.flood_by[class],
                ] {
                    *late += begun_late;
                    *judged += 1;
                }
            }
            let sent_data = fill && answer.first_data != 0;
            let mut kept = !sent_data || self.fills_own[class].take(answer.own);
            match answer.end_kind {
                End::Hit => {
                    self.ended += 1;
                    if let Some(held) = &mut self.held {
                        kept &= held.try_reserve(1).is_ok();
                        held.push(Planned { at: 0, ..*send });
                    }
                    kept &= self.gets[class].take(answer.end - from);
                }
                End::Stored => {
                    self.ended += 1;
                    kept &= self.fills[class].take(answer.end - from);
                    kept &= self.fills_from_data[class].take(answer.end - answer.first_data);
                }
                ended if ended.missed() && !fill => {
                    self.missed += 1;
                    self.youngest_missed = Some(send.key);
                    self.standing_missed += u64::from(send.laid);
                }
                End::Miss => {}
                End::Refused(code) => {
                    *self.refused.entry(code).or_default() += 1;
                    if !again {
                        let word = send.op.word();
                        self.fail(|| {
                            format!(
                                "send {index}, a counted {word}, was refused {}",
                                reason(code)
                            )
                        });
                    }
                }
                End::Unanswered => self.unanswered += 1,
                End::Unlike => self.unlike += 1,
                End::Unsent => {}
            }
            if !kept {
                self.fail(|| "no memory for the phase's times".to_owned());
            }
        }
    }

    /// The keys that the owner ahead of the stop answered are here or were evicted, by that owner ahead of its stop or by
    /// this one, which had evicted `evicted` objects at the phase's end.
    fn lost(&mut self, evicted: u64) {
        let (Some(allowed), missed) = (self.allowed, self.missed) else {
            return;
        };
        let evicted = evicted.saturating_add(allowed);
        if missed > evicted {
            let (kept, key) = (self.offered, self.youngest_missed.map(|key| low(&key)));
            self.fail(|| {
                format!("{missed} of the {kept} keys that the owner answered ahead of its stop are gone, and {evicted} objects were evicted: the youngest of them is key {}", key.unwrap_or(0))
            });
        }
    }

    /// How long the phase lasted, from its begin to its last send's end.
    fn lasted(&self) -> u64 {
        (self.begin.zip(self.end)).map_or(0, |(begin, end)| end.saturating_sub(begin))
    }

    /// The sign by which a flood shows that the device was its limit. `all sends`: they waited, whatever their size.
    /// `one kind`: the gets of a mix waited, whose fills have places of their own, or fills as many as its gets did.
    /// `carrying class`: the sends of the class that carries more than half of the planned bytes waited, and the
    /// phase outlasted its tape by a tenth. The last serves an owner that keeps apart its places for large and for
    /// small uploads, where a flood makes the large ones wait alone.
    fn flood_sign(&self) -> Option<&'static str> {
        let bound = |(late, judged): (u64, u64)| {
            judged > 0 && late.saturating_mul(100) >= judged.saturating_mul(FLOOD_IN_100)
        };
        let [gets, fills] = self.flood;
        if bound((gets.0 + fills.0, gets.1 + fills.1)) {
            return Some("all sends");
        }
        if bound(gets) || fills.1 >= gets.1 && bound(fills) {
            return Some("one kind");
        }
        let (class, tape) = self.carries?;
        let outlasts = self.lasted().saturating_mul(100) >= tape.saturating_mul(FLOOD_LASTS);
        (outlasts && bound(self.flood_by[class])).then_some("carrying class")
    }

    fn spanned(&mut self) {
        let Some((cuts, span)) = self.cuts else {
            return;
        };
        let ([left, overdue], hits) = (self.left, self.ended);
        match cuts {
            Cuts::Lay if left > 0 => {
                self.fail(|| format!("{left} fills had not begun at the end of its {span} ns"));
            }
            Cuts::Replay if overdue > 0 => self.fail(|| {
                format!(
                    "{overdue} rows that were due well ahead of its end at {span} ns had not begun"
                )
            }),
            Cuts::Cycle if left == 0 => self.fail(|| {
                format!(
                    "its {hits} planned gets ended ahead of its {span} ns: state more gets a second"
                )
            }),
            _ => {}
        }
    }

    pub(super) fn judge(&mut self) {
        self.spanned();
        if let Some((send, byte, End::Stored, false)) = self.changed {
            self.fail(|| {
                format!("the owner stored send {send}, a fill, from a laid body whose byte {byte} was changed")
            });
        }
        let (again, gets) = (self.gets_asked_again, self.offered - self.fills_offered);
        if gets >= ASKED_AGAIN_OF && again.saturating_mul(ASKED_AGAIN_IN) > gets {
            self.fail(|| {
                format!("{again} of {gets} gets were refused under pressure and asked again, more than 1 in {ASKED_AGAIN_IN}")
            });
        }
        let (late, offered, late_ns) = (self.late, self.offered, self.late_ns);
        if self.pace == (Pace::Given { flood: true }) {
            if self.flood_sign().is_none() {
                let [gets, fills] = self.flood;
                let (large, tape) = self
                    .carries
                    .map_or(((0, 0), 0), |(class, tape)| (self.flood_by[class], tape));
                let lasted = self.lasted();
                self.fail(|| {
                    format!("{} of {} gets and {} of {} fills of a flood began late behind its head, fewer than {FLOOD_IN_100} in 100 of either; of the class that carries its bytes {} of {}, and it lasted {lasted} ns for a tape of {tape}", gets.0, gets.1, fills.0, fills.1, large.0, large.1)
                });
            }
        } else if late.saturating_mul(LATE_IN) > offered {
            self.fail(|| {
                format!("{late} of {offered} sends began more than {late_ns} ns behind their planned instants")
            });
        } else if late_ns < STANDSTILL_NS && self.longest_ns > STANDSTILL_NS {
            let longest = self.longest_ns;
            self.fail(|| {
                format!("a send began {longest} ns behind its planned instant: its sender stood still for more than {STANDSTILL_NS} ns")
            });
        }
    }

    pub(super) fn json(&mut self, told: Told) -> Value {
        let Told {
            owner_refused,
            hashed: (tag, crc),
            evicted,
            record_waits,
            command_waits,
            journal_least_room,
            dropped_by,
            work,
            turned_away,
            passes,
            drain,
            commands,
            stands,
            index,
        } = told;
        let asked = self.hits_asked;
        let refused: Map<String, Value> = (self.refused.iter())
            .map(|(&code, &count)| (reason(code), json!(count)))
            .collect();
        let mut stated = json!({
            "phase": self.name,
            "index": index,
            "pace": self.pace.word(),
            "lead": self.lead,
            "offered": self.offered,
            "begun": self.begun,
            "ended": self.ended,
            "missed": self.missed,
            "standing_missed": self.standing_missed,
            "evicted": evicted,
            "turned_away": {"client": self.turned_away, "owner": turned_away, "given_up": self.unanswered},
            "passes": passes,
            "drain": drain,
            "commands": commands,
            "set_read": stands,
            "refused": refused,
            "owner_refused": owner_refused,
            "hashed": {"owner": {"tag": tag, "crc": crc}, "asked": {"tag": asked, "crc": asked}},
            "end_at": "last datagram taken",
            "late_by_peer": self.late,
            "waited_for_a_place": self.waited,
            "late_ns": self.late_ns,
            "copied": self.copied,
            "laid_ahead": {
                "fills": self.laid,
                "headers": self.ahead[0],
                "counts": self.ahead[1],
                "commands": self.ahead[2],
                "commands_are": "at most: the fragments handed over ahead of the instant",
                "into": "posted buffers alone",
                "by": "off the thread and the processor of the owner",
            },
            "sent_again": {"gets": self.again[0], "puts": self.again[1]},
            "frames_written_ahead": self.written_ahead,
            "record_waits": {"fills": record_waits, "from": RECORD_WAITS},
            "journal_least_room": journal_least_room,
            "began_with_prepare": self.with_prepare,
            "began_with_data": self.with_data,
            "fills_offered": self.fills_offered,
            "unanswered": self.unanswered,
            "unlike": self.unlike,
            "gets": quantiles(&mut self.gets),
            "fills": quantiles(&mut self.fills),
            "fills_from_data": quantiles(&mut self.fills_from_data),
            "fills_own": quantiles(&mut self.fills_own),
            "in_flight_most": {"gets": self.most.0, "puts": self.most.1, "small_puts": self.most.2},
            "failed": self.failed,
        });
        if let Some((_, span)) = self.cuts {
            stated["span"] = json!({"ns": span, "left_out": self.left[0], "overdue": self.left[1]});
        }
        stated["command_waits"] = command_waits.into();
        stated["gets_asked_again"] = json!(self.gets_asked_again);
        stated["dropped_by"] = dropped_by.clone();
        if let Some(allowed) = self.allowed {
            stated["evicted_ahead_of_the_stop"] = json!(allowed);
        }
        if self.full {
            stated["fills_spared"] = json!(self.spared);
            stated["topped_up"] = json!(self.topped);
        }
        let ppm = |count: u64| count.saturating_mul(1_000_000).checked_div(self.offered);
        let thousandth = |thousandths: u64| thousandths as f64 / 1_000.0;
        let over_late = format!("over_{}us_ppm", self.late_ns / 1_000);
        let begins = |over_1us: u64, late: u64, longest_ns: u64, bunch: Option<(u64, u64)>| {
            let bunch = bunch.map(|(begun, planned)| begun * 1_000 / planned.max(1));
            let mut begins = Map::new();
            begins.insert("over_1us_ppm".to_owned(), json!(ppm(over_1us)));
            begins.insert(over_late.clone(), json!(ppm(late)));
            begins.insert(
                "longest_ms".to_owned(),
                json!(thousandth(longest_ns / 1_000)),
            );
            begins.insert("bunch".to_owned(), json!(bunch.map(thousandth)));
            begins
        };
        let by_sent = begins(self.over_1us, self.late, self.longest_ns, self.bunch);
        for (name, share) in &by_sent {
            stated[name.as_str()] = share.clone();
        }
        let Wrote {
            sends,
            over_1us,
            late,
            longest_ns,
            bunch,
        } = self.wrote;
        let mut by_wrote = begins(over_1us, late, longest_ns, bunch);
        by_wrote.insert("sends".to_owned(), json!(sends));
        stated["begins"] = json!({
            "judged_by": "sent",
            "sent_is": "the clock's reading behind the hand-over of the send's first frame",
            "wrote_is": "the reading ahead of the write of that frame into a posted buffer",
            "sent": by_sent,
            "wrote": by_wrote,
        });
        if let Some((send, byte, end, copied)) = self.changed {
            let ended = match end {
                End::Stored if copied => "stored from a second copy of the body".to_owned(),
                End::Stored => "stored from the changed body".to_owned(),
                End::Refused(code) => format!("refused {}", reason(code)),
                other => format!("{other:?}"),
            };
            stated["changed_byte"] =
                json!({"send": send, "byte": byte, "ended": ended, "owner_dropped": dropped_by});
        }
        if let Some((rate, _)) = self.pace.even() {
            stated["stated_rate"] = json!(rate);
        }
        stated["thread"] = work;
        if self.pace == (Pace::Given { flood: true }) {
            let [gets, fills] = self.flood.map(|(late, judged)| json!([late, judged]));
            stated["flood_late"] = json!({
                "gets": gets,
                "fills": fills,
                "by_class": self.flood_by,
                "carries": self.carries.map(|(class, _)| class),
                "tape_ns": self.carries.map(|(_, tape)| tape),
                "lasted_ns": self.lasted(),
                "sign": self.flood_sign(),
            });
        }
        if let Some((begin, end)) = self.begin.zip(self.end) {
            (stated["begin_ns"], stated["end_ns"]) = (json!(begin), json!(end));
        }
        if let Some((file, rows)) = &self.answers {
            stated["answers"] =
                json!({"file": file, "rows": rows, "row_bytes": ROW, "begin_ns": self.begin});
        }
        stated
    }
}

pub(super) const RECORD_WAITS: &str = "the owner's PutReport::record_waits";

pub(super) struct Told {
    pub(super) owner_refused: Value,
    pub(super) hashed: (u64, u64),
    pub(super) evicted: u64,
    /// The growth of the owner's `PutReport::record_waits` over the phase.
    pub(super) record_waits: u64,
    /// The growth of the owner's `PutReport::command_waits` over the phase.
    pub(super) command_waits: u64,
    /// The fewest free blocks of the owner's log in the phase, or null where its log was not open.
    pub(super) journal_least_room: Option<u64>,
    pub(super) work: Value,
    pub(super) turned_away: u64,
    pub(super) passes: Value,
    pub(super) drain: Value,
    pub(super) commands: Value,
    /// How the laid set stood at the phase's end: in the order of the lay until the owner evicts.
    pub(super) stands: &'static str,
    /// The datagrams the owner dropped in the phase, by the reason of each.
    pub(super) dropped_by: Value,
    pub(super) index: usize,
}

pub(super) const OWNER_CODE: &str = "of the product";
const OWNER_SAYS: [(&str, &str); 3] = [
    ("owner_code", OWNER_CODE),
    ("card", "left out"),
    ("network", "left out"),
];

/// The owner's counts of requests that it ended with an error's status, each in one count alone. A GET of a key that the
/// owner does not hold ends in `serve_errors`; a PUT refused behind its BEGIN ends in one of the last three.
/// `serve_refused_draining` is no part of the sum: it counts refusals of the first four again, those of a GET that came
/// while an ended one still drained.
pub(super) const TURNED_AWAY: [&str; 14] = [
    "serve_refused_busy",
    "serve_refused_peer",
    "serve_refused_table",
    "serve_refused_reads",
    "serve_refused_deadline",
    "serve_errors",
    "put_refused_live",
    "put_refused_namespace",
    "put_refused_fill_slots",
    "put_refused_in_progress",
    "put_refused_other",
    "put_failed_timed_out",
    "put_cancelled",
    "put_failed_other",
];

fn unread(value: &Value, path: &str, at_work: Option<&Value>) -> Option<String> {
    match value {
        Value::Null if at_work.is_some_and(|end| std::ptr::eq(end, value)) => None,
        Value::Null => Some(path.to_owned()),
        Value::Array(entries) => (entries.iter().enumerate())
            .find_map(|(at, entry)| unread(entry, &format!("{path}[{at}]"), at_work)),
        Value::Object(members) => (members.iter())
            .find_map(|(name, member)| unread(member, &format!("{path}.{name}"), at_work)),
        _ => None,
    }
}

/// When `at_the_end` is `a pass at work`, the final `each` pair's null end marks a pass still open at phase close. `unread` accepts only that null.
fn at_work(phase: &Value) -> Option<&Value> {
    let working = phase.get("at_the_end").and_then(Value::as_str) == Some("a pass at work");
    let last = phase.get("each")?.as_array()?.last()?;
    last.get(1).filter(|end| working && end.is_null())
}

pub(super) const CONDITIONED: &str = "once, at the begin of the boot";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Life {
    Asked,
    Fresh,
    Full,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Said {
    since_trim_bytes: u64,
    beside_release: Option<Value>,
    life: Life,
}

impl Said {
    pub(super) fn executable() -> &'static str {
        if cfg!(test) { "test" } else { "release" }
    }

    pub(super) fn checked(
        since_trim_bytes: u64,
        beside_release: Option<Value>,
    ) -> Result<Self, String> {
        let beside = beside_release
            .as_ref()
            .is_some_and(|beside| !beside.is_null());
        if Self::executable() == "test" && !beside {
            return Err("the load: a test executable states no beside_release".to_owned());
        }
        Ok(Self {
            since_trim_bytes,
            beside_release,
            life: Life::Asked,
        })
    }

    pub(super) fn of(self, life: Life) -> Self {
        Self { life, ..self }
    }
}

fn listed(seconds: &Value) -> bool {
    let read = |second: &Value| {
        let members = second.as_array().map(Vec::as_slice);
        let Some([least, at_drive, gaps, bytes, counts @ ..]) = members else {
            return false;
        };
        let stated = |value: &Value| value.is_null() || value.is_u64();
        let held = [least, at_drive, gaps].into_iter().all(stated) && bytes.is_u64();
        held && counts.len() == 5 && counts.iter().all(stated)
    };
    seconds
        .as_array()
        .is_some_and(|seconds| seconds.iter().all(read))
}

pub(super) fn record(
    base: Map<String, Value>,
    said: &Said,
    report: &Value,
    phases: &mut [Stated],
    cut: Option<&str>,
) -> Result<Value, String> {
    let stated = report
        .as_object()
        .ok_or("the owner's report is no object")?;
    for (name, word) in OWNER_SAYS {
        if stated.get(name).and_then(Value::as_str) != Some(word) {
            return Err(format!(
                "the owner's report does not state {name} as {word}"
            ));
        }
    }
    let counts = |name: &str| {
        let part = stated.get(name).and_then(Value::as_object);
        let part = part.filter(|part| !part.is_empty());
        part.ok_or_else(|| format!("the owner's report states no {name}"))
    };
    let (plan, ran) = (counts("plan")?, counts("ran")?);
    let phased = |name: &str| {
        let entries = stated.get(name).and_then(Value::as_array);
        let entries = entries.filter(|entries| entries.len() >= phases.len());
        entries.ok_or_else(|| format!("the owner's report states no {name} for each phase"))
    };
    let (seconds, refused) = (phased("drive_seconds")?, phased("owner_refused")?);
    let count = |entry: &Value, name: &str| entry.get(name).and_then(Value::as_u64);
    let hashed = phased("hits_hashed")?.iter();
    let hashed: Option<Vec<(u64, u64)>> = hashed
        .map(|entry| count(entry, "tag").zip(count(entry, "crc")))
        .collect();
    let hashed = hashed.ok_or("the owner's report states no tag and crc in hits_hashed")?;
    let work = phased("phase_work")?.iter();
    let evicted: Option<Vec<u64>> = phased("evicted")?.iter().map(Value::as_u64).collect();
    let evicted = evicted.ok_or("the owner's report states no count in evicted")?;
    let waits: Option<Vec<u64>> = phased("record_waits")?.iter().map(Value::as_u64).collect();
    let waits = waits.ok_or("the owner's report states no count in record_waits")?;
    let held: Option<Vec<u64>> = phased("command_waits")?.iter().map(Value::as_u64).collect();
    let held = held.ok_or("the owner's report states no count in command_waits")?;
    let rooms = phased("journal_least_room")?;
    if !rooms.iter().all(|room| room.is_u64() || room.is_null()) {
        return Err("the owner's report states no count in journal_least_room".to_owned());
    }
    let dropped = phased("dropped_by")?;
    if !dropped.iter().all(Value::is_object) {
        return Err("the owner's report states no object in dropped_by".to_owned());
    }
    let bounded = |entry: &&Value| {
        let left = entry
            .get("left_out")
            .and_then(|left| count(left, "over_shortest_ns"));
        [count(entry, "busy_ns"), count(entry, "own_ns"), left]
            .iter()
            .all(Option::is_some)
    };
    if !work.clone().all(|entry| bounded(&entry)) {
        return Err(
            "the owner's report states no busy_ns, own_ns and left_out in phase_work".to_owned(),
        );
    }
    if !seconds.iter().all(listed) || !stated.get("store_ms").is_some_and(Value::is_u64) {
        return Err(
            "the owner's report states no number at store_ms, or no list of seconds in drive_seconds".to_owned(),
        );
    }
    if !refused.iter().all(Value::is_object) {
        return Err("the owner's report states no object in owner_refused".to_owned());
    }
    let turned_away = |entry: &Value| -> Option<u64> {
        let counts = TURNED_AWAY.iter().map(|name| count(entry, name));
        counts.sum()
    };
    let turned_away: Option<Vec<u64>> = refused.iter().map(turned_away).collect();
    let turned_away =
        turned_away.ok_or("the owner's report states no count for each cause in owner_refused")?;
    let (passes, stood, commands) = (phased("passes")?, phased("stood")?, phased("commands")?);
    for name in ["plan", "ran", "owner_refused", "passes", "stood"] {
        let path = match name {
            "passes" => (passes.iter().enumerate())
                .find_map(|(at, phase)| unread(phase, &format!("passes[{at}]"), at_work(phase))),
            _ => unread(&stated[name], name, None),
        };
        if let Some(path) = path {
            return Err(format!("the owner's report could not read {path}"));
        }
    }
    if let Some(count) = plan.keys().find(|count| !ran.contains_key(*count)) {
        return Err(format!("the owner's report could not read ran.{count}"));
    }
    let selected = plan == ran;
    if stated
        .get("selected")
        .is_some_and(|said| *said != json!(selected))
    {
        return Err("the owner's report states a selected that its counts contradict".to_owned());
    }
    for (phase, &(tag, crc)) in phases.iter_mut().zip(&hashed) {
        let asked = phase.hits_asked;
        if tag < asked || crc < asked {
            phase.fail(|| {
                format!("the owner hashed {tag} bytes and summed {crc} of the {asked} that the phase's hits ask")
            });
        }
    }
    for (phase, &evicted) in phases.iter_mut().zip(&evicted) {
        let missed = phase.standing_missed;
        if said.life == Life::Fresh && (evicted, missed) != (0, 0) {
            phase.fail(|| {
                format!("a fresh life keeps each laid key: the owner evicted {evicted} objects and {missed} gets of laid keys missed")
            });
        }
    }
    if said.life == Life::Full {
        full(phases, &evicted);
    }
    let mut evicted_so_far = 0_u64;
    let warm = stated.get("start").and_then(Value::as_str) == Some("warm");
    let mut stands = Vec::new();
    for (phase, &evicted) in phases.iter_mut().zip(&evicted) {
        evicted_so_far = evicted_so_far.saturating_add(evicted);
        phase.lost(evicted_so_far);
        stands.push(match warm || evicted_so_far > 0 {
            true => "as the owner left it",
            false => "as laid",
        });
    }
    for (phase, &counted) in phases.iter_mut().zip(&turned_away) {
        let (client, given_up) = (phase.turned_away, phase.unanswered);
        if !(client..=client.saturating_add(given_up)).contains(&counted) {
            phase.fail(|| {
                format!("the client was turned away {client} times and the owner counts {counted}, with {given_up} requests that the client gave up")
            });
        }
    }
    let failed = phases.iter().any(|phase| phase.failed.is_some());
    let named = (phases.iter().zip(seconds).enumerate())
        .map(|(at, (phase, seconds))| (format!("{}-{}", at + 1, phase.name), seconds.clone()));
    let drive_seconds: Map<String, Value> = named.collect();
    let drains = phases.windows(2).zip(stood).map(|(pair, stood)| {
        let ns = pair[1].first_sent.zip(pair[0].end);
        let ns = ns.and_then(|(sent, end)| sent.checked_sub(end));
        json!({"ns": ns, "stood": stood})
    });
    let drains: Vec<Value> = std::iter::once(Value::Null).chain(drains).collect();
    let told = (refused
        .iter()
        .zip(hashed)
        .zip(work)
        .zip(evicted)
        .enumerate())
    .map(|(at, (((refused, hashed), work), evicted))| Told {
        dropped_by: dropped[at].clone(),
        owner_refused: refused.clone(),
        hashed,
        work: work.clone(),
        evicted,
        record_waits: waits[at],
        command_waits: held[at],
        journal_least_room: rooms[at].as_u64(),
        turned_away: turned_away[at],
        passes: passes[at].clone(),
        drain: drains.get(at).cloned().unwrap_or_default(),
        commands: commands[at].clone(),
        stands: stands[at],
        index: at + 1,
    });
    let mut held_back = stated.get("held_back").cloned().unwrap_or_default();
    let held = held_back.get_mut("seconds").and_then(Value::as_array_mut);
    for second in held.into_iter().flatten() {
        let index = count(second, "index").and_then(|index| usize::try_from(index).ok());
        let phase = index.and_then(|index| phases.get(index.checked_sub(1)?));
        second["phase"] = json!(phase.map(|phase| phase.name));
    }
    let phases: Vec<Value> = (phases.iter_mut().zip(told))
        .map(|(phase, told)| phase.json(told))
        .collect();
    let mut record = base;
    let beside = said.beside_release.clone();
    let own = [
        ("selected", json!(selected)),
        ("volume_full", json!(evicted_so_far > 0)),
        ("phases", json!(phases)),
        ("drive_seconds", json!(drive_seconds)),
        ("held_back", held_back),
        (
            "generator",
            json!({"share_ppm": 0, "threads": "the peer's"}),
        ),
        ("conditioned", json!(CONDITIONED)),
        ("since_trim_bytes", json!(said.since_trim_bytes)),
        ("executable", json!(Said::executable())),
        ("cut", json!(cut)),
        ("exit", json!(i32::from(cut.is_some() || failed))),
    ];
    let own = own
        .into_iter()
        .chain(beside.map(|beside| ("beside_release", beside)));
    let members = (stated.iter())
        .filter(|(name, _)| {
            !matches!(
                name.as_str(),
                "selected"
                    | "drive_seconds"
                    | "held_back"
                    | "owner_refused"
                    | "hits_hashed"
                    | "phase_work"
                    | "evicted"
                    | "passes"
                    | "stood"
                    | "commands"
                    | "record_waits"
                    | "command_waits"
                    | "journal_least_room"
                    | "dropped_by"
            )
        })
        .map(|(name, member)| (name.as_str(), member.clone()));
    for (name, member) in members.chain(own) {
        let twice = record.insert(name.to_owned(), member);
        if twice.is_some() {
            return Err(format!("the record holds {name} twice"));
        }
    }
    Ok(Value::Object(record))
}

/// A full volume's figure reads evictions: its phases together evict, and so does each phase of fills behind the lay.
fn full(phases: &mut [Stated], evicted: &[u64]) {
    let fills = |phase: &Stated| phase.offered > 0 && phase.offered == phase.fills_offered;
    for (phase, &evicted) in phases.iter_mut().zip(evicted).skip(1) {
        if fills(phase) && evicted == 0 {
            phase.fail(|| "a phase of fills on a full volume evicted nothing".to_owned());
        }
    }
    if evicted
        .iter()
        .take(phases.len())
        .all(|&evicted| evicted == 0)
        && let Some(last) = phases.last_mut()
    {
        last.fail(|| "the phases of a full volume evicted nothing together".to_owned());
    }
}

pub(super) trait Flags: Sync {
    fn live(&self) -> bool;
    fn phase(&self, index: u32);
    fn command(&self) -> Option<u64>;
    fn stop(&self);
    fn evicts(&self) -> bool;
}

/// Gives the begin of a phase from the earliest one that a peer can keep.
pub(super) type Begins<'b> = &'b (dyn Fn(u64) -> u64 + Sync);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cuts {
    Lay,
    Replay,
    Cycle,
}

const SLACK_NS: u64 = 1_000_000_000;

pub(super) trait Peer: Send {
    fn ready(&mut self) -> Result<bool, String>;
    fn bound(&mut self, bound: Bound);
    /// Takes the sends of a phase and gives its begin, which is `begins` of the earliest one that this peer can keep.
    fn offer_from(&mut self, sends: &[Planned], begins: Begins<'_>) -> Result<u64, String>;
    fn offer(&mut self, sends: &[Planned]) -> Result<u64, String> {
        self.offer_from(sends, &|earliest| earliest)
    }
    fn take(&mut self, into: &mut Vec<Answer>) -> Result<bool, String>;
    fn most(&self) -> (u32, u32, u32);
}

pub(super) struct Tenure<R> {
    pub(super) report: Result<R, String>,
    pub(super) phases: Vec<Stated>,
    pub(super) cut: Option<String>,
}

pub(super) struct Waits<'c> {
    pub(super) clock: &'c (dyn Fn() -> Option<u64> + Sync),
    pub(super) wait_ns: u64,
}

/// Between two looks for the end of a phase. Each sleep halts a processor of the guest and each end of one wakes it through the host below, so a short one costs every processor of the host.
const PAUSE: std::time::Duration = std::time::Duration::from_millis(1);

impl Waits<'_> {
    fn now(&self) -> Result<u64, String> {
        (self.clock)().ok_or_else(|| "the load's clock gave no reading".to_owned())
    }

    fn until(
        &self,
        until: u64,
        late: &str,
        mut done: impl FnMut() -> Result<bool, String>,
    ) -> Result<(), String> {
        loop {
            if done()? {
                return Ok(());
            }
            if self.now()? > until {
                return Err(late.to_owned());
            }
            #[cfg(test)]
            if turns::seated() {
                continue;
            }
            std::thread::sleep(PAUSE);
        }
    }
}

fn refused_of(sends: &[Planned], answers: &[Answer]) -> Vec<Planned> {
    let refused = |(send, answer): &(&Planned, &Answer)| {
        send.op == Op::Fill && matches!(answer.end_kind, End::Refused(_))
    };
    (sends.iter().zip(answers).filter(refused))
        .map(|(send, _)| Planned { at: 0, ..*send })
        .collect()
}

pub(super) type Ended<'e> = &'e (dyn Fn() -> Result<(), String> + Sync);

#[derive(Default)]
struct Ready {
    lives: usize,
    first: u64,
    gone: bool,
}

/// The lives of one phase, which begin at stated distances behind one instant that every one of them can keep.
struct Abreast {
    lives: usize,
    ready: Mutex<Ready>,
    all: Condvar,
}

/// One life's place in a phase. A life that leaves ahead of its begin holds no other one back.
struct Place<'a> {
    abreast: &'a Abreast,
    behind: u64,
}

impl Abreast {
    fn ready(&self) -> MutexGuard<'_, Ready> {
        self.ready.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Place<'_> {
    /// Waits until every life of the phase has come here or one has left.
    fn begin(&self, earliest: u64) -> u64 {
        let mut ready = self.abreast.ready();
        ready.lives += 1;
        ready.first = ready.first.max(earliest);
        self.abreast.all.notify_all();
        let short = |ready: &mut Ready| ready.lives < self.abreast.lives && !ready.gone;
        let ready = self.abreast.all.wait_while(ready, short);
        let first = ready.unwrap_or_else(PoisonError::into_inner).first;
        first.saturating_add(self.behind)
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.abreast.ready().gone = true;
        self.abreast.all.notify_all();
    }
}

fn rounds(
    (peer, ended, waits): (&mut impl Peer, Ended<'_>, &Waits<'_>),
    begins: Option<Begins<'_>>,
    stated: &mut Stated,
    (mut sends, mut lead): (Vec<Planned>, usize),
    again: bool,
) -> Result<(), String> {
    let uncounted = lead >= sends.len();
    let mut answers = Vec::new();
    (answers.try_reserve_exact(sends.len()))
        .map_err(|error| format!("the answers of {} sends: {error}", sends.len()))?;
    for round in 1..=LAY_ROUNDS {
        let begin = match begins.filter(|_| round == 1) {
            Some(begins) => peer.offer_from(&sends, begins)?,
            None => peer.offer(&sends)?,
        };
        let last = sends.last().map_or(0, |send| send.at);
        let until = begin.saturating_add(last).saturating_add(waits.wait_ns);
        answers.clear();
        let late = "the peer answered a part of the sends within the wait";
        waits.until(until, late, || {
            ended().and_then(|()| peer.take(&mut answers))
        })?;
        stated.count(&sends, lead, begin, &answers, again);
        if !again || stated.failed.is_some() {
            break;
        }
        sends = refused_of(&sends, &answers);
        lead = if uncounted { usize::MAX } else { 0 };
        if sends.is_empty() {
            break;
        }
        if round == LAY_ROUNDS {
            let left = sends.len();
            stated.fail(|| format!("{left} fills stayed refused through {LAY_ROUNDS} rounds"));
        }
    }
    Ok(())
}

pub(super) struct Beside<'b> {
    pub(super) step: Option<&'b mut Step>,
    pub(super) limit_ns: u64,
    pub(super) answers: Option<&'b std::path::Path>,
}

/// `Running` holds the load's view of an owner's life that another thread runs.
pub(super) struct Running<'l, F, P> {
    pub(super) flags: &'l F,
    pub(super) ended: Ended<'l>,
    pub(super) peer: &'l mut P,
    pub(super) load: &'l mut Load,
    pub(super) answers: Option<&'l std::path::Path>,
    pub(super) phases: Vec<Stated>,
}

impl<F: Flags, P: Peer> Running<'_, F, P> {
    fn served(&mut self, waits: &Waits<'_>) -> Result<(), String> {
        let Self {
            flags, ended, peer, ..
        } = self;
        let until = waits.now()?.saturating_add(waits.wait_ns);
        let unserved = "the owner reached no serving turn within the wait";
        waits.until(until, unserved, || ended().map(|()| flags.live()))?;
        let unready =
            "the peer reached no READY, or the owner's journal stayed closed, within the wait";
        waits.until(until, unready, || ended().and_then(|()| peer.ready()))
    }

    fn run(
        &mut self,
        planned: Phase,
        ask: Ask<'_>,
        waits: &Waits<'_>,
        place: &Place<'_>,
    ) -> Result<(), String> {
        let Phase {
            name,
            pace,
            mut sends,
            lead,
        } = planned;
        let index = self.phases.len() + 1;
        let index = u32::try_from(index).map_err(|_| "the load: phases past u32")?;
        let (flags, ended) = (self.flags, self.ended);
        let (peer, load) = (&mut *self.peer, &mut *self.load);
        let mut stated = Stated::new(name, pace, load.classes().len(), load.late_ns).of(load, ask);
        if self.answers.is_some() {
            stated = stated.keeping();
        }
        let sealed = ask.sealed().copied();
        let from = match sealed.is_some_and(|sealed| sealed.commanded) {
            true => Some(
                flags
                    .command()
                    .ok_or("the owner's start stated no instant")?,
            ),
            false => None,
        };
        peer.bound(sealed.map_or(Bound::default(), |sealed| Bound {
            most: Some(sealed.most),
            span_ns: sealed.span_ns,
            from,
        }));
        let longer = sealed.map_or(0, |sealed| {
            let span = sealed.span_ns.unwrap_or(0);
            sealed.patience_ns.saturating_add(span)
        });
        let waits = &Waits {
            clock: waits.clock,
            wait_ns: waits.wait_ns.saturating_add(longer),
        };
        let own = from.filter(|_| pace != Pace::Closed);
        let begins = |earliest: u64| own.unwrap_or_else(|| place.begin(earliest));
        flags.phase(index);
        let ran = (|| {
            let mut counted = (Vec::new(), 0);
            if pace == Pace::Closed && lead > 0 {
                counted.0 = sends.split_off(lead);
                rounds(
                    (&mut *peer, ended, waits),
                    None,
                    &mut stated,
                    (sends, lead),
                    true,
                )?;
            } else {
                counted = (sends, lead);
            }
            if stated.failed.is_some() {
                return Ok(());
            }
            rounds(
                (&mut *peer, ended, waits),
                Some(&begins),
                &mut stated,
                counted,
                ask.again(),
            )?;
            let full = ask == Ask::Standing && load.full;
            while full && stated.failed.is_none() && !flags.evicts() {
                if stated.topped >= (load.standing.len() as u64).max(TOP_UP) {
                    let sent = stated.topped;
                    stated.fail(|| {
                        format!("the owner evicted nothing behind {sent} further new keys")
                    });
                    break;
                }
                let further = load.top_up().ok_or("the load: no new key is left")?;
                stated.topped += further.len() as u64;
                rounds(
                    (&mut *peer, ended, waits),
                    None,
                    &mut stated,
                    (further, 0),
                    true,
                )?;
            }
            Ok(())
        })();
        flags.phase(0);
        if let Some(held) = stated.held.take() {
            load.held = held;
        }
        stated.most = peer.most();
        let ended = stated.failed.clone();
        stated.judge();
        let kept = self.answers.map(|dir| stated.publish(dir, index));
        self.phases.push(stated);
        ran.and(kept.unwrap_or(Ok(())))?;
        ended.map_or(Ok(()), |why| Err(format!("{name}: {why}")))
    }
}

pub(super) type Gate<'g> = (Option<&'g mut Step>, u64);

fn each<F: Flags, P: Peer>(
    mut lives: Vec<&mut Running<'_, F, P>>,
    ask: Ask<'_>,
    waits: &Waits<'_>,
    (step, limit_ns): &mut Gate<'_>,
) -> Result<(), String> {
    let count = lives.len();
    let planned = lives.iter_mut().map(|life| life.load.phase(ask));
    let mut planned = planned.collect::<Result<Vec<_>, _>>()?;
    let (Some(last), Some(phase)) = (lives.pop(), planned.pop()) else {
        return Ok(());
    };
    if let Some(step) = step.as_deref_mut() {
        let mut clock = || (waits.clock)().map(|ns| ns / 1_000);
        let gate = released(
            step,
            phase.name,
            (&mut clock, *limit_ns / 1_000),
            &mut || {},
        );
        gate.map_err(|cut| format!("{}: the gate: {}", phase.name, cut.what))?;
    }
    let abreast = Abreast {
        lives: count,
        ready: Mutex::default(),
        all: Condvar::new(),
    };
    let place = |at: usize, pace: Pace| Place {
        abreast: &abreast,
        behind: pace.behind(at, count),
    };
    std::thread::scope(|scope| {
        let others: Vec<_> = (lives.into_iter().zip(planned).enumerate())
            .map(|(at, (life, phase))| {
                let place = place(at, phase.pace);
                scope.spawn(move || life.run(phase, ask, waits, &place))
            })
            .collect();
        let place = place(count - 1, phase.pace);
        let ran = last.run(phase, ask, waits, &place);
        drop(place);
        let others = others.into_iter().map(|other| {
            let ended = other.join();
            ended.unwrap_or_else(|_| Err("a phase's thread panicked".to_owned()))
        });
        others
            .collect::<Vec<_>>()
            .into_iter()
            .chain([ran])
            .collect()
    })
}

/// All participating lives share one gate release when a gate is configured. `phase` runs their phases concurrently and waits for every started phase to finish, even if one returns an error.
pub(super) fn phase<F: Flags, P: Peer>(
    lives: &mut [Running<'_, F, P>],
    ask: Ask<'_>,
    waits: &Waits<'_>,
    gate: &mut Gate<'_>,
) -> Result<(), String> {
    if ask.gets() {
        let evicting = lives.iter_mut().filter(|life| life.load.evicting());
        each(evicting.collect(), Ask::Standing, waits, gate)?;
    }
    each(lives.iter_mut().collect(), ask, waits, gate)
}

pub(super) fn phased<F: Flags, P: Peer>(
    lives: &mut [Running<'_, F, P>],
    asks: &[Ask<'_>],
    waits: &Waits<'_>,
    gate: &mut Gate<'_>,
) -> Result<(), String> {
    lives.iter_mut().try_for_each(|life| life.served(waits))?;
    (asks.iter()).try_for_each(|&ask| phase(lives, ask, waits, gate))
}

#[cfg(test)]
pub(super) fn tenure<R: Send>(
    flags: &impl Flags,
    life: impl FnOnce() -> Result<R, String> + Send,
    peer: &mut impl Peer,
    load: &mut Load,
    asks: &[Ask<'_>],
    waits: &Waits<'_>,
    beside: Beside<'_>,
) -> Tenure<R> {
    std::thread::scope(|scope| {
        let owner = scope.spawn(life);
        let ended = || match owner.is_finished() {
            true => Err("the owner's life ended ahead of the load's stop".to_owned()),
            false => Ok(()),
        };
        let mut lives = [Running {
            flags,
            ended: &ended,
            peer,
            load,
            answers: beside.answers,
            phases: Vec::new(),
        }];
        let mut gate = (beside.step, beside.limit_ns);
        let cut = phased(&mut lives, asks, waits, &mut gate).err();
        let [Running { phases, .. }] = lives;
        flags.stop();
        let report = owner.join();
        let report = report.unwrap_or_else(|_| Err("the owner's thread panicked".to_owned()));
        Tenure {
            report,
            phases,
            cut,
        }
    })
}
