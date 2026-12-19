use super::*;
use crate::failover::records::Namespace;
use crate::host::serve::loop_tests::staged_unsettled_clocked_as;
use crate::storage::owner_fixture::{deadline_of, set_clock};
use crate::storage::portable::scripted::TEST_EARLIEST;
use crate::storage::portable::{Absent, ClockContract, ClockScale, Reading, Trust, Untrusted};
use crate::storage::store::sim::Arm;
use crate::storage::store::{Item, Key, Outcome, Refusal, Store, Unavailable, Write};
use crate::storage::{Decision, FillPublishError, PhysicalClock, ReceiveError, WritableFill};

const WIDE: u8 = 24;

#[derive(Debug, Clone, Copy)]
struct Shape {
    keys: u8,
    fills: u8,
    spans: bool,
}

const PLAIN: Shape = Shape {
    keys: WIDE,
    fills: WIDE,
    spans: false,
};

#[derive(Debug, Clone, Copy)]
struct HostClock {
    rate_ppb: i64,
    low_ns: u64,
    high_ns: u64,
    skew_ns: i64,
    trusted: bool,
}

struct Dial {
    now: Cell<u64>,
    host: Cell<HostClock>,
}

struct LiveClock(Rc<Dial>);

impl crate::storage::portable::clock_seal::Sealed for LiveClock {}

impl PhysicalClock for LiveClock {
    fn scale(&self) -> ClockScale {
        ClockScale::UtcSmeared
    }

    fn read(&mut self) -> Reading {
        let host = self.0.host.get();
        if !host.trusted {
            return Reading::untrusted(Untrusted::NoSnapshot);
        }
        let centre = self.0.now.get().saturating_add_signed(host.skew_ns);
        Reading {
            earliest: centre.saturating_sub(host.low_ns),
            latest: centre.saturating_add(host.high_ns),
            trust: Trust::Trusted,
        }
    }
}

const BILLION: i128 = 1_000_000_000;

#[derive(Clone)]
struct Era {
    dial: Rc<Dial>,
    truth: u64,
    mono: u64,
    lives: u64,
    contract: ClockContract,
}

impl Era {
    fn at(&self, now_us: u64) -> (u64, u64) {
        let elapsed = now_us * 1_000;
        let rate = i128::from(self.dial.host.get().rate_ppb);
        let local = i128::from(elapsed) * (BILLION + rate) / BILLION;
        (self.truth + elapsed, self.mono + local as u64)
    }

    fn truth_of(&self, (truth, mono): (u64, u64), local: u64) -> u64 {
        let rate = i128::from(self.dial.host.get().rate_ppb);
        let ahead = i128::from(local.saturating_sub(mono));
        truth + (ahead * BILLION / (BILLION + rate)) as u64
    }

    fn drift(&self, life: &Life) -> u64 {
        let rate = u128::from(self.contract.rate_error_ppb);
        (u128::from(life.ttl) * rate * 41 / 10 / BILLION as u128) as u64
    }

    fn bound(&self, life: &Life) -> u64 {
        1_003_000_000 + life.low + self.dial.host.get().high_ns + self.drift(life)
    }
}

thread_local! {
    static MADE: Cell<Option<(ClockContract, u64)>> = const { Cell::new(None) };
}

fn made() -> Storage<TestPlatform> {
    let (contract, sample) = MADE.get().expect("a contract for the stage's storage");
    crate::storage::warm_sim::storage_clocked(contract, sample)
}

const WIDTH_NS: u64 = 250_000_000;
const RATE_PPB: u32 = 200_000;
const SECOND: u64 = 1_000_000_000;
const DAY: u64 = 86_400 * SECOND;

const TTLS: [u64; 9] = [
    700_000_000,
    1_600_000_000,
    3 * SECOND,
    8 * SECOND,
    40 * SECOND,
    900 * SECOND,
    6 * 3_600 * SECOND,
    3 * DAY,
    30 * DAY,
];

const GAPS: [u64; 8] = [
    0,
    30_000_000,
    300_000_000,
    1_100_000_000,
    4 * SECOND,
    45 * SECOND,
    1_500 * SECOND,
    DAY + DAY / 3,
];

const AIMS: [i64; 8] = [
    -2_400_000_000,
    -1_050_000_000,
    -600_000_000,
    -150_000_000,
    -5_000_000,
    0,
    5_000_000,
    400_000_000,
];

struct Timeline {
    contract: ClockContract,
    truth: u64,
    rates: [i64; 2],
    draws: Choices,
    lives: u64,
    aimed: u64,
}

impl Timeline {
    fn under(seed: u64, (width, rate): (u64, u32)) -> Self {
        let mut draws = Choices::of(seed ^ 0x7f4a_7c15_51ed);
        let bound = i64::from(rate);
        let rates = [bound, -bound, 0, bound / 2, -bound / 2];
        let rates = [0, 1].map(|_| rates[draws.next(5) as usize]);
        Self {
            contract: ClockContract {
                scale: ClockScale::UtcSmeared,
                max_uncertainty_ns: width,
                rate_error_ppb: rate,
                provenance: 1,
            },
            truth: TEST_EARLIEST + 5 * SECOND + draws.next(SECOND),
            rates,
            draws,
            lives: 0,
            aimed: 0,
        }
    }

    fn host(&mut self, standby: bool) -> HostClock {
        let whole = self.contract.max_uncertainty_ns;
        let (low_ns, high_ns) = match self.draws.next(5) {
            0 => (0, whole),
            1 => (whole, 0),
            2 => (whole / 2, whole / 2),
            3 => (0, 0),
            _ => {
                let width = self.draws.next(whole + 1);
                let low = self.draws.next(width + 1);
                (low, width - low)
            }
        };
        HostClock {
            rate_ppb: self.rates[usize::from(standby)],
            low_ns,
            high_ns,
            skew_ns: 0,
            trusted: true,
        }
    }

    fn era(&mut self, host: HostClock) -> Era {
        let mono = SECOND / 2 + self.draws.next(1_000_000 * SECOND);
        Era {
            dial: Rc::new(Dial {
                now: Cell::new(self.truth),
                host: Cell::new(host),
            }),
            truth: self.truth,
            mono,
            lives: self.lives,
            contract: self.contract,
        }
    }

    fn pass(&mut self, book: &Book) {
        let alive: Vec<u64> = (book.held.iter())
            .filter_map(|(n, version)| book.lives.get(&(*n, *version)))
            .map(|life| life.dead)
            .filter(|dead| *dead > self.truth)
            .collect();
        if !alive.is_empty() && self.draws.next(3) == 0 {
            let dead = alive[self.draws.next(alive.len() as u64) as usize];
            let aim = dead.saturating_add_signed(AIMS[self.draws.next(8) as usize]);
            if aim > self.truth {
                self.truth = aim;
                self.aimed += 1;
                return;
            }
        }
        self.truth += GAPS[self.draws.next(8) as usize];
    }
}

#[derive(Debug, Clone, Copy)]
struct Life {
    dead: u64,
    ttl: u64,
    born: u64,
    low: u64,
}

const ABSENT: [Absent; 6] = [
    Absent::Untrusted,
    Absent::WidthExceeded,
    Absent::EarliestZero,
    Absent::MonotonicUnavailable,
    Absent::LiveDeadlinePassed,
    Absent::Overflow,
];

const BUCKETS: [u64; 7] = [
    1_000_000,
    10_000_000,
    100_000_000,
    SECOND,
    2 * SECOND,
    10 * SECOND,
    u64::MAX,
];

#[derive(Debug, Clone, Default)]
struct Tally {
    surveys: [u64; 2],
    returned: [u64; 2],
    fixed: u64,
    exact: u64,
    absent: [u64; 6],
    bound: u64,
    expired_at_birth: u64,
    crossed: [[u64; 7]; 3],
    worst: u64,
    over: u64,
    expired_alive: [u64; 2],
    absent_alive: [u64; 2],
    past: [u64; 3],
    late_gets: u64,
    gone: Vec<String>,
}

impl Tally {
    fn absorb(&mut self, other: &Tally) {
        for at in [0, 1] {
            self.surveys[at] += other.surveys[at];
        }
        self.exact += other.exact;
        self.returned[0] += other.returned[0];
        self.returned[1] = self.returned[1].max(other.returned[1]);
        self.fixed = self.fixed.max(other.fixed);
        for (sum, count) in self.absent.iter_mut().zip(other.absent) {
            *sum += count;
        }
        self.bound += other.bound;
        self.expired_at_birth += other.expired_at_birth;
        for (sum, row) in self.crossed.iter_mut().zip(other.crossed) {
            for (sum, count) in sum.iter_mut().zip(row) {
                *sum += count;
            }
        }
        self.worst = self.worst.max(other.worst);
        self.over = self.over.max(other.over);
        for at in [0, 1] {
            self.expired_alive[at] = match at {
                0 => self.expired_alive[0] + other.expired_alive[0],
                _ => self.expired_alive[1].max(other.expired_alive[1]),
            };
            self.absent_alive[at] = match at {
                0 => self.absent_alive[0] + other.absent_alive[0],
                _ => self.absent_alive[1].max(other.absent_alive[1]),
            };
        }
        for (sum, count) in self.past.iter_mut().zip(other.past) {
            *sum += count;
        }
        self.late_gets += other.late_gets;
        self.gone.extend(other.gone.iter().cloned());
    }
}

fn survey(
    storage: &Storage<TestPlatform>,
    (era, at): (&Era, (u64, u64)),
    (book, first): (&mut Book, &BTreeMap<u8, Option<u64>>),
    (tally, marks): (&mut Tally, &mut Vec<String>),
    (label, exact, keys): (&str, bool, u8),
) {
    book.back.clear();
    for n in 1..=keys {
        let hit = first.get(&n).copied().flatten();
        let found = deadline_of(storage, &object_key(n), at.1);
        let local = found.map(|seconds| u64::from(seconds) * SECOND);
        match (hit, local) {
            (Some(version), _) => {
                if let Some(since) = book.dormant.remove(&n) {
                    tally.returned[0] += 1;
                    tally.returned[1] = tally.returned[1].max(at.0.saturating_sub(since));
                    book.back.insert(n);
                    book.held.insert(n, version);
                }
            }
            (None, Some(local)) if local <= at.1 => {
                book.dormant.entry(n).or_insert(at.0);
            }
            (None, _) => {
                book.dormant.remove(&n);
            }
        }
        let Some(version) = hit.or(book.held.get(&n).copied().filter(|_| exact)) else {
            continue;
        };
        let Some(life) = book.lives.get(&(n, version)) else {
            continue;
        };
        let crossed = era.lives.saturating_sub(life.born);
        if crossed == 0 {
            continue;
        }
        let left = life.dead.saturating_sub(at.0);
        let short = left > era.bound(life);
        let what = format!("object {n} at version {version}, {crossed} loads behind its FILL");
        match local {
            Some(local) if local > at.1 => {
                let ends = era.truth_of(at, local);
                if ends > life.dead + 1 {
                    let past = ends - life.dead;
                    marks.push(format!(
                        "LATE {label}: {what}, reads live until {past} ns past its deadline"
                    ));
                    continue;
                }
                let cost = life.dead.saturating_sub(ends);
                let bucket = BUCKETS.iter().position(|edge| cost < *edge).unwrap_or(6);
                tally.crossed[crossed.min(3) as usize - 1][bucket] += 1;
                tally.bound += 1;
                tally.worst = tally.worst.max(cost);
                tally.over = tally.over.max(cost.saturating_sub(era.bound(life)));
                let fixed = cost.saturating_sub(era.drift(life));
                tally.fixed = tally.fixed.max(fixed);
            }
            Some(_) if left > 0 => {
                tally.expired_alive[0] += 1;
                tally.expired_alive[1] = tally.expired_alive[1].max(left);
                if short {
                    let gone = format!(
                        "GONE {label}: {what}, reads expired {left} ns ahead of its deadline"
                    );
                    tally.gone.push(gone);
                }
            }
            Some(_) => tally.past[0] += 1,
            None if left > 0 => {
                tally.absent_alive[0] += 1;
                tally.absent_alive[1] = tally.absent_alive[1].max(left);
                if short {
                    let gone =
                        format!("GONE {label}: {what}, is absent {left} ns ahead of its deadline");
                    tally.gone.push(gone);
                }
            }
            None => tally.past[1] += 1,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Rates {
    read_fail: u64,
    read_lie: u64,
    write_fail: u64,
    store: u64,
    pages: u64,
}

const READ_ARMS: [Arm; 2] = [Arm::Unavailable, Arm::Unsent];

const WRITE_ARMS: [Arm; 9] = [
    Arm::Timeout { commit: true },
    Arm::Timeout { commit: false },
    Arm::Failure { commit: true },
    Arm::Failure { commit: false },
    Arm::Unavailable,
    Arm::Unsent,
    Arm::Delay,
    Arm::Hold,
    Arm::Duplicate,
];

struct Faulty {
    inner: Shared,
    arms: Option<(Choices, u64)>,
    laid: Rc<Cell<u64>>,
    page_limit: Option<usize>,
    rejected: Rc<Cell<u64>>,
    pages: u64,
}

impl Faulty {
    fn arm(&mut self, arms: &[Arm]) {
        let Some((choices, rate)) = self.arms.as_mut() else {
            return;
        };
        if choices.next(10_000) >= *rate {
            return;
        }
        let arm = arms[choices.next(arms.len() as u64) as usize];
        let mut store = self.inner.0.borrow_mut();
        store.unschedule();
        store.schedule(arm);
        self.laid.set(self.laid.get() + 1);
    }
}

impl Store for Faulty {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.arm(&READ_ARMS);
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let (Write::Create(value) | Write::Exact { value, .. }) = write;
        let page = matches!(key, Key::Page(..));
        if page && self.page_limit.is_some_and(|limit| value.len() > limit) {
            self.rejected.set(self.rejected.get() + 1);
            return Outcome::NotCommitted(Refusal::Rejected);
        }
        if let Some((choices, _)) = self.arms.as_mut().filter(|_| page && self.pages > 0)
            && choices.next(10_000) < self.pages
        {
            let mut store = self.inner.0.borrow_mut();
            store.unschedule();
            store.schedule(Arm::Timeout { commit: true });
            self.laid.set(self.laid.get() + 1);
            drop(store);
            return self.inner.write(key, write);
        }
        self.arm(&WRITE_ARMS);
        self.inner.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }
}

#[derive(Debug, Clone, Default)]
struct Book {
    versions: BTreeMap<(u8, Vec<u8>), u64>,
    covered: BTreeMap<u8, Vec<(u64, u64)>>,
    held: BTreeMap<u8, u64>,
    serial: u64,
    acks: u64,
    saturated_at: Vec<(u64, usize)>,
    barred: BTreeMap<u8, u64>,
    lives: BTreeMap<(u8, u64), Life>,
    dormant: BTreeMap<u8, u64>,
    back: BTreeSet<u8>,
}

fn span(spans: &mut Vec<(u64, u64)>, (low, high): (u64, u64)) {
    if spans.iter().any(|(l, h)| *l <= low && high <= *h) {
        return;
    }
    spans.retain(|(l, h)| !(low <= *l && *h <= high));
    spans.push((low, high));
}

fn within(spans: Option<&Vec<(u64, u64)>>, version: u64) -> Option<(u64, u64)> {
    let found = (spans?.iter()).find(|(low, high)| (*low..=*high).contains(&version));
    found.copied()
}

fn top(spans: Option<&Vec<(u64, u64)>>) -> Option<u64> {
    spans?.iter().map(|(_, high)| *high).max()
}

impl Book {
    fn warm() -> Self {
        let mut book = Self::default();
        for (n, bytes) in warm_objects() {
            book.versions.insert((n, bytes), 0);
            book.held.insert(n, 0);
        }
        book
    }

    fn judge(
        &self,
        n: u8,
        bytes: &[u8],
        covered: Option<&Vec<(u64, u64)>>,
        at: &str,
    ) -> Result<u64, String> {
        let Some(version) = self.versions.get(&(n, bytes.to_vec())).copied() else {
            return Err(format!("BYTES {at}: object {n} served {bytes:?}"));
        };
        match within(covered, version) {
            Some((low, high)) => Err(format!(
                "COVERED {at}: object {n} served version {version} inside the acknowledged interval {low} to {high}"
            )),
            None => Ok(version),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Tenure {
    period_us: u64,
    flush_ns: u64,
    turns: u64,
    stop_at: Option<u64>,
    cut_at: Option<u64>,
    shape: Shape,
    swap: Option<(u64, HostClock)>,
    exact: bool,
}

const READ: Tenure = Tenure {
    period_us: super::super::step_tests::NEVER,
    flush_ns: 1,
    turns: 0,
    stop_at: None,
    cut_at: None,
    shape: PLAIN,
    swap: None,
    exact: false,
};

const WORK: Tenure = Tenure {
    period_us: 3_000,
    turns: 80,
    ..READ
};

#[derive(Default)]
struct Counts {
    gets: u64,
    fills: u64,
    asks: u64,
    acks: u64,
    raced: u64,
    stale: u64,
    gaps: u64,
    collateral: [u64; 2],
    shadowed: u64,
    barred_hits: u64,
    saturated: [usize; 2],
    publications: u64,
    refusals: BTreeMap<String, u64>,
    odd: BTreeMap<String, u64>,
    clock: Tally,
}

struct Served {
    exit: Exit,
    first: BTreeMap<u8, Option<u64>>,
    whole: bool,
    counts: Counts,
    entries: Vec<VolumeEntry>,
    marks: Vec<String>,
    cut: Option<(Shared, Media, Book)>,
    failed: Vec<(u8, String, Vec<u64>)>,
    warm: Option<RecoveryReport>,
    log: Option<(u64, u64)>,
    opened_at: u64,
}

struct Flight<'w> {
    fill: WritableFill<'w, 'w, TestPlatform>,
    n: u8,
    version: u64,
    body: Vec<u8>,
    taken: usize,
    turns: u64,
    raced: bool,
    named: bool,
    ttl: Option<u64>,
}

fn duties_over<'w>(
    stage: &Stage<'w>,
    tenure: Tenure,
    identity: Identity,
    link: &'w Link,
    faulty: Faulty,
) -> Duties<'w, Faulty, MemLog, TestPlatform> {
    let period_us = tenure.period_us;
    let client = Client::open(faulty, MemLog::default()).unwrap();
    let bounds = SuffixBounds {
        limits: SuffixLimits {
            flush_ns: tenure.flush_ns,
            ..wide().limits
        },
        ..wide()
    };
    let duties = Duties::new(
        (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        Lane::inline(client, stage.storage),
        records_for(identity.host),
        None,
        bounds,
        periods().with_step(NonZeroU64::new(STEP_US).unwrap()),
    )
    .capturing(policy_every(period_us), EngineBudget::unlimited())
    .unwrap();
    duties.linked(Linked {
        link,
        run: crate::host::link::tests::run(42),
        status_us: VIEW_US,
        recovery: Some(RecoveryStatus::NO_ATTEMPT),
        ended: None,
    })
}

fn begin<'w>(
    storage: &'w Storage<TestPlatform>,
    n: u8,
    version: u64,
) -> Result<WritableFill<'w, 'w, TestPlatform>, String> {
    let mut budget = WorkBudget::new(1 << 20);
    let attempt = storage
        .begin_fill(&object_key(n), CacheVersion(version), 4, &mut budget)
        .map_err(|refusal| format!("begin {refusal:?}"))?;
    let Decision::Admit(admitted) = storage.decide_admission(Some(4), Some(40)) else {
        return Err("admission".to_owned());
    };
    attempt
        .reserve_storage(admitted, Some(4), Some(40), 4, &mut budget)
        .map_err(|refusal| format!("reserve {refusal:?}"))
}

fn bump(counts: &mut BTreeMap<String, u64>, label: impl Into<String>) {
    *counts.entry(label.into()).or_insert(0) += 1;
}

fn ask(
    owner: &mut TestOwner<'_>,
    book: &mut Book,
    asked: &mut BTreeMap<u8, Vec<(u64, u64)>>,
    (n, (low, high)): (u8, (u64, u64)),
    counts: &mut Counts,
) {
    let interval =
        Interval::new(CacheVersion(low), CacheVersion(high)).expect("an ordered interval");
    let mut budget = WorkBudget::new(1 << 20);
    match owner.invalidate_interval(&object_key(n), interval, 4, &mut budget) {
        Ok(Some(_)) => {
            span(asked.entry(n).or_default(), (low, high));
            book.held.remove(&n);
            book.dormant.remove(&n);
            book.barred.remove(&n);
            counts.asks += 1;
        }
        Ok(None) => bump(&mut counts.refusals, "invalidate joined"),
        Err(refusal) => bump(&mut counts.refusals, format!("invalidate {refusal:?}")),
    }
}

fn drawn_span(choices: &mut Choices, serial: u64) -> (u64, u64) {
    if choices.next(4) == 0 {
        return (0, serial);
    }
    let low = 1 + choices.next(serial + 2);
    (low, low + [0, 0, 1, 3][choices.next(4) as usize])
}

fn saturated_for(owner: &mut TestOwner<'_>, n: u8) -> bool {
    let coverage = owner.coverage_mut().and_then(|fencing| fencing.coverage());
    coverage.is_some_and(|coverage| coverage.covers(&object_key(n), CacheVersion(u64::MAX)))
}

fn stored_excludes(store: &Shared, n: u8, version: u64) -> bool {
    use crate::failover::records::{CoveragePage, Record};
    use crate::storage::page_coverage::{decode_entries, page_of};
    let record = recorded(store);
    let key = object_key(n);
    let at = Key::Page(record.shard, page_of(&key, record.pages));
    let store = store.0.borrow();
    let Some(page) = (store.current(&at)).and_then(|item| CoveragePage::decode(&item.value).ok())
    else {
        return false;
    };
    let named = |entries: Vec<crate::storage::page_coverage::Entry>| {
        (entries.iter())
            .any(|(held, interval)| *held == key && interval.contains(CacheVersion(version)))
    };
    page.saturated || decode_entries(&page.entries).is_some_and(named)
}

fn step<'w>(
    owner: &mut TestOwner<'w>,
    (book, store): (&mut Book, &Shared),
    asked: &BTreeMap<u8, Vec<(u64, u64)>>,
    mut flight: Flight<'w>,
    (counts, marks): (&mut Counts, &mut Vec<String>),
    clock: Option<(&Era, (u64, u64))>,
) -> Option<Flight<'w>> {
    flight.turns += 1;
    let progress = owner.fill_progress(&flight.fill);
    if progress.failed || flight.turns > 200 {
        let label = match progress.failed {
            true => "fill write failed",
            false => "fill timed out",
        };
        flight.fill.abort();
        bump(&mut counts.refusals, label);
        return None;
    }
    if !progress.is_ready() {
        let staged = progress.submitted_units < progress.len_units;
        if flight.taken < flight.body.len() || staged {
            let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
            let rest = &flight.body[flight.taken..];
            match owner.receive_fill(&mut flight.fill, rest, &mut budget) {
                Ok(more) => flight.taken += more,
                Err(ReceiveError::Revoked) => {
                    flight.fill.abort();
                    bump(&mut counts.refusals, "receive Revoked");
                    if !flight.named {
                        counts.collateral[usize::from(saturated_for(owner, flight.n))] += 1;
                    }
                    return None;
                }
                Err(_) => {}
            }
        }
        return Some(flight);
    }
    let (n, version, named) = (flight.n, flight.version, flight.named);
    let mut budget = WorkBudget::new(1024);
    let lived = clock.zip(flight.ttl);
    let expires = lived.map_or(u64::MAX, |((_, (_, mono)), ttl)| mono + ttl);
    match owner.publish_fill(flight.fill, expires, 2, &mut budget) {
        Ok(_) => {
            if let Some(((era, at), ttl)) = lived {
                let life = Life {
                    dead: era.truth_of(at, expires / SECOND * SECOND),
                    ttl,
                    born: era.lives,
                    low: era.dial.host.get().low_ns,
                };
                book.lives.insert((n, version), life);
            }
            let inside = within(asked.get(&n), version).or(within(book.covered.get(&n), version));
            if let Some((low, high)) = inside {
                marks.push(format!(
                    "ADMITTED: the FILL of object {n} at version {version} inside the interval {low} to {high}"
                ));
            }
            let barred = (owner.coverage_mut())
                .is_some_and(|fencing| !fencing.admits(&object_key(n), CacheVersion(version)));
            if barred && inside.is_none() {
                marks.push(format!(
                    "ADMITTED: the FILL of object {n} at version {version}, which the tenure's coverage excludes at its acknowledgment"
                ));
            }
            if !barred && inside.is_none() && stored_excludes(store, n, version) {
                marks.push(format!(
                    "ADMITTED: the FILL of object {n} at version {version}, which the stored page excludes at its acknowledgment"
                ));
            }
            book.held.insert(n, version);
            book.dormant.remove(&n);
            counts.fills += 1;
        }
        Err(FillPublishError::Superseded) => {
            bump(&mut counts.refusals, "publish Superseded");
            if !named {
                counts.collateral[usize::from(saturated_for(owner, n))] += 1;
                bump(&mut counts.refusals, "publish Superseded, unnamed");
            }
        }
        Err(FillPublishError::Expired) => {
            counts.clock.expired_at_birth += 1;
            bump(&mut counts.refusals, "publish Expired");
        }
        Err(refusal) => bump(&mut counts.refusals, format!("publish {refusal:?}")),
    }
    None
}

type Asked = Option<(u8, RequestId, Vec<u8>, Option<Vec<(u64, u64)>>, usize, u64)>;

fn serve<'w>(
    mut stage: Stage<'w>,
    link: &'w Link,
    identity: Identity,
    (book, choices): (&RefCell<Book>, &mut Choices),
    (tenure, label): (Tenure, &str),
    (faulty, tap): (Faulty, &Rc<RefCell<Tap>>),
    era: Option<&Era>,
) -> Served {
    let mut duties = duties_over(&stage, tenure, identity, link, faulty);
    let storage = stage.storage;
    let (store, media) = (stage.store.clone(), stage.media.clone());
    let shape = tenure.shape;
    let keys: Vec<u8> = (1..=shape.keys).collect();
    let names: BTreeMap<[u8; 32], u8> = keys.iter().map(|n| (object_key(*n), *n)).collect();
    let (answered, ended, seen) = (Cell::new(0_usize), Cell::new(false), Cell::new(0_u64));
    let mut asking: Asked = None;
    let first = RefCell::new(BTreeMap::new());
    let (mut gets, mut odd, mut read_marks) = (0_u64, BTreeMap::new(), Vec::new());
    let mut barred_hits = 0_u64;
    let mut probe = 0_usize;
    let (mut counts, mut marks) = (Counts::default(), Vec::new());
    let (mut entries, mut cut) = (Vec::new(), None);
    let mut failed = Vec::new();
    let (mut warm, mut log) = (None, None);
    let mut flight: Option<Flight<'w>> = None;
    let mut asked: BTreeMap<u8, Vec<(u64, u64)>> = BTreeMap::new();
    let mut turn = 0_u64;
    let mut fenced = false;
    let (mut late, mut opened_at) = (Vec::new(), None);
    let mut pairless = [0_u64; 6];
    let (ending, _) = stage.serve_until(
        |rounds, _, stop| {
            seen.set(seen.get() + 1);
            if let Some((n, id, bytes, bound, from, sent)) = asking.as_mut()
                && let Some(outcome) = rounds.fetched(*id, bytes)
            {
                let at = format!("{label}, round {}", seen.get());
                let version = match got(outcome, bytes) {
                    Ok(Some(body)) => (book.borrow().judge(*n, &body, bound.as_ref(), &at))
                        .map(Some)
                        .map_err(|mark| read_marks.push(mark))
                        .ok(),
                    Ok(None) => Some(None),
                    Err(other) => {
                        let reads = tap.borrow().reads[*from..].to_vec();
                        failed.push((*n, other.clone(), reads));
                        bump(&mut odd, other);
                        None
                    }
                };
                gets += u64::from(version.is_some());
                if let Some(version) = version.flatten()
                    && let Some(life) = book.borrow().lives.get(&(*n, version))
                    && *sent > life.dead
                {
                    let past = *sent - life.dead;
                    late.push(format!(
                        "LATE {at}: a GET sent {past} ns past its deadline returned object {n} at version {version}"
                    ));
                }
                let barred = version.flatten().is_some_and(|version| book.borrow().barred.get(n) == Some(&version));
                barred_hits += u64::from(barred);
                if answered.get() < keys.len() {
                    first.borrow_mut().extend(version.map(|version| (*n, version)));
                    answered.set(answered.get() + 1);
                }
                asking = None;
            }
            let active = rounds.client.borrow().state() == SessionState::Active;
            if active && asking.is_none() && !ended.get() {
                let n = match answered.get() {
                    at if at < keys.len() => Some(keys[at]),
                    _ if tenure.turns > 0 => {
                        probe += 1;
                        Some(keys[probe % keys.len()])
                    }
                    _ => None,
                };
                if let Some(n) = n
                    && let Ok(id) = rounds.try_get(n)
                {
                    let bound = book.borrow().covered.get(&n).cloned();
                    let sent = era.map_or(0, |era| era.dial.now.get());
                    asking = Some((n, id, Vec::new(), bound, tap.borrow().reads.len(), sent));
                }
            }
            if ended.get() || seen.get() > 6_000 {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, now| {
            let read = answered.get() >= keys.len();
            if tenure.cut_at == Some(turn) && read && cut.is_none() {
                let book = book.borrow().clone();
                cut = Some((copied_store(&store), copied_media(&media), book));
            }
            let clock = era.map(|era| {
                if let Some((_, host)) = tenure.swap.filter(|(at, _)| turn >= *at) {
                    era.dial.host.set(host);
                }
                let at = era.at(now);
                era.dial.now.set(at.0);
                set_clock(storage, &[Some(at.1)]);
                (era, at)
            });
            let exit = duties.turn(owner, now);
            match clock {
                None => tick_fills(storage, now),
                Some(_) => {
                    for shard in 0..2 {
                        let mut budget = WorkBudget::new(1 << 12);
                        let shard = crate::index::ShardIndex(shard);
                        let _ = storage.service_fills(shard, 2, &mut budget);
                    }
                }
            }
            warm.get_or_insert_with(|| owner.recovery_report());
            let absent = owner.volume_report().clock.absent;
            pairless = ABSENT.map(|cause| absent.of(cause));
            log = (storage.with_suffix(|log| (log.head(), log.durable()))).ok();
            if let Some(status) = link.status.take() {
                entries.extend(status.entry);
            }
            let mut book = book.borrow_mut();
            for (key, interval) in duties.acknowledged() {
                let acknowledged = (interval.low().0, interval.high().0);
                span(book.covered.entry(names[key]).or_default(), acknowledged);
                counts.acks += 1;
                book.acks += 1;
            }
            if let Some(fencing) = owner.coverage_mut()
                && fencing.coverage().is_some()
            {
                let growth = fencing.growth();
                let pages = [growth.saturated_pages, growth.held_saturated_pages];
                counts.saturated = [0, 1].map(|at| counts.saturated[at].max(pages[at]));
                while book.saturated_at.len() < growth.saturated_pages {
                    let reached = (book.acks, book.covered.len());
                    book.saturated_at.push(reached);
                }
                if !fenced {
                    book.barred.clear();
                }
                let barred: Vec<(u8, u64)> = (book.held.iter())
                    .filter(|(n, version)| !fencing.admits(&object_key(**n), CacheVersion(**version)))
                    .map(|(n, version)| (*n, *version))
                    .collect();
                for (n, version) in barred {
                    book.held.remove(&n);
                    if fenced {
                        counts.shadowed += 1;
                        book.barred.insert(n, version);
                    } else {
                        marks.push(format!(
                            "LAID {label}: the fenced coverage excludes object {n} at version {version}, which the ledger held at the tenure's opening"
                        ));
                    }
                }
                fenced = true;
            }
            if !read || ended.get() || exit.is_some() {
                return exit;
            }
            if let Some((era, at)) = clock
                && opened_at.is_none()
            {
                opened_at = Some(at.0);
                let first = first.borrow();
                let ledger = (&mut *book, &*first);
                let tallies = (&mut counts.clock, &mut marks);
                let shape = (label, tenure.exact, tenure.shape.keys);
                survey(storage, (era, at), ledger, tallies, shape);
                counts.clock.surveys[usize::from(tenure.exact)] += 1;
                if tenure.exact {
                    counts.clock.exact += counts.clock.bound;
                }
                if tenure.exact {
                    marks.append(&mut counts.clock.gone);
                } else {
                    let served = first.iter().filter_map(|(n, version)| Some((*n, (*version)?)));
                    book.held = served.collect();
                }
            }
            turn += 1;
            if tenure.stop_at.is_some_and(|at| turn >= at) {
                ended.set(true);
            } else if turn > tenure.turns {
                if let Some(flight) = flight.take() {
                    flight.fill.abort();
                }
                let idle = storage.with_suffix(|log| log.idle()).unwrap_or(true);
                let waits = owner.held_invalidations() > 0;
                ended.set((idle && !waits) || turn > tenure.turns + 400);
            } else if let Some(mut flying) = flight.take() {
                if !flying.raced && choices.next(8) == 0 {
                    flying.raced = true;
                    flying.named = true;
                    counts.raced += 1;
                    let span = match shape.spans {
                        true => (flying.version, flying.version + choices.next(2)),
                        false => (0, book.serial),
                    };
                    ask(owner, &mut book, &mut asked, (flying.n, span), &mut counts);
                    flight = Some(flying);
                } else {
                    let ledger = (&mut *book, &store);
                    let tallies = (&mut counts, &mut marks);
                    flight = step(owner, ledger, &asked, flying, tallies, clock);
                }
            } else {
                let n = keys[choices.next(keys.len() as u64) as usize];
                if choices.next(4) == 0 {
                    let span = match shape.spans {
                        true => drawn_span(choices, book.serial),
                        false => (0, book.serial),
                    };
                    ask(owner, &mut book, &mut asked, (n, span), &mut counts);
                } else {
                    let n = 1 + (n - 1) % shape.fills;
                    let named = |version: u64, book: &Book| {
                        within(asked.get(&n), version).is_some()
                            || within(book.covered.get(&n), version).is_some()
                    };
                    let version = if shape.spans {
                        match choices.next(4) {
                            0 => {
                                let version = 1 + choices.next(book.serial + 2);
                                match named(version, &book) {
                                    true => counts.stale += 1,
                                    false => counts.gaps += 1,
                                }
                                version
                            }
                            _ => {
                                book.serial += 1;
                                book.serial
                            }
                        }
                    } else {
                        let bound = top(asked.get(&n)).max(top(book.covered.get(&n)));
                        match bound.filter(|_| choices.next(4) == 0) {
                            Some(bound) => {
                                counts.stale += 1;
                                choices.next(bound + 1)
                            }
                            None => {
                                book.serial += 1;
                                book.serial
                            }
                        }
                    };
                    let named = named(version, &book);
                    let body = body(n, version);
                    book.versions.entry((n, body.clone())).or_insert(version);
                    match begin(storage, n, version) {
                        Ok(fill) => {
                            flight = Some(Flight {
                                fill,
                                n,
                                version,
                                body,
                                taken: 0,
                                turns: 0,
                                raced: false,
                                named,
                                ttl: era.map(|_| TTLS[choices.next(9) as usize]),
                            });
                        }
                        Err(refusal) => bump(&mut counts.refusals, refusal),
                    }
                }
            }
            exit
        },
    );
    counts.gets = gets;
    counts.barred_hits = barred_hits;
    counts.odd = odd;
    counts.publications = (duties.capture.as_ref()).map_or(0, |capture| capture.published);
    counts.clock.late_gets = late.len() as u64;
    counts.clock.absent = pairless;
    marks.extend(late);
    marks.extend(read_marks);
    let first = first.into_inner();
    Served {
        exit: ending.exit,
        whole: first.len() == keys.len(),
        first,
        counts,
        entries,
        marks,
        cut,
        failed,
        warm,
        log,
        opened_at: opened_at.unwrap_or(0),
    }
}

fn recorded(store: &Shared) -> ShardRecord {
    use crate::failover::records::Record;
    let store = store.0.borrow();
    let key = (store.keys().copied())
        .find(|key| matches!(key, Key::Shard(_)))
        .expect("the store holds the shard record");
    let item = store.current(&key).expect("a committed shard record");
    ShardRecord::decode(&item.value).expect("the shard record decodes")
}

enum Ended {
    Live(Box<Served>),
    Short(Box<ShortEnd>),
    Unwound(String),
}

struct Step {
    ended: Ended,
    dropped: bool,
    laid: [u64; 4],
    armed: u64,
    rejected: u64,
    overflow: bool,
}

struct Site {
    volume: (Shared, Media),
    registry: Control,
    standby: bool,
    book: Book,
    choices: Choices,
    fault: Option<ReadFault>,
    page_limit: Option<usize>,
    time: Option<Timeline>,
    idle: bool,
    clock: Option<HostClock>,
}

fn staged<R>(
    identity: Identity,
    volume: ((Shared, Media), Control),
    link: &Link,
    era: Option<&Era>,
    body: impl for<'w> FnOnce(Result<Stage<'w>, Shorted<'w>>) -> R,
) -> R {
    let Some(era) = era else {
        return staged_unsettled_as(identity, volume, link, body);
    };
    MADE.set(Some((era.contract, era.mono)));
    let clock = Box::new(LiveClock(Rc::clone(&era.dial)));
    staged_unsettled_clocked_as(identity, volume, link, made, clock, body)
}

impl Site {
    fn seeded(seed: u64) -> Self {
        Self {
            volume: warm_volume_certified(0),
            registry: own_holds(),
            standby: false,
            book: Book::warm(),
            choices: Choices::of(seed),
            fault: None,
            page_limit: None,
            time: None,
            idle: false,
            clock: None,
        }
    }

    fn timed(seed: u64) -> Self {
        Self::clocked(seed, (WIDTH_NS, RATE_PPB))
    }

    fn clocked(seed: u64, clock: (u64, u32)) -> Self {
        let mut site = Self {
            time: Some(Timeline::under(seed, clock)),
            ..Self::seeded(seed)
        };
        let cap = u64::from(u32::MAX) * 1_000_000;
        let life = Life {
            dead: TEST_EARLIEST + cap,
            ttl: cap,
            born: 0,
            low: 0,
        };
        let warm: Vec<u8> = site.book.held.keys().copied().collect();
        for n in warm {
            site.book.lives.insert((n, 0), life);
        }
        site
    }

    fn pass(&mut self) {
        if let Some(time) = self.time.as_mut() {
            time.pass(&self.book);
        }
    }

    fn identity(&self) -> Identity {
        match self.standby {
            false => Identity::owner(),
            true => Identity::standby(),
        }
    }

    fn incarnate(&mut self, tenure: Tenure, label: &str, storm: Option<(Rates, u64)>) -> Step {
        let units = (self.volume.1.borrow().len() / IO_UNIT) as u64;
        let tap = Rc::new(RefCell::new(Tap {
            storm: storm.map(|(rates, seed)| Storm {
                choices: Choices::of(seed),
                read_fail: rates.read_fail,
                read_lie: rates.read_lie,
                write_fail: rates.write_fail,
                units,
                laid: [0; 4],
            }),
            fault: self.fault.take(),
            ..Tap::default()
        }));
        let armed = Rc::new(Cell::new(0));
        let rejected = Rc::new(Cell::new(0));
        let faulty = Faulty {
            inner: self.volume.0.clone(),
            arms: storm.map(|(rates, seed)| (Choices::of(seed ^ 0x5bd1_e995), rates.store)),
            laid: Rc::clone(&armed),
            page_limit: self.page_limit,
            rejected: Rc::clone(&rejected),
            pages: storm.map_or(0, |(rates, _)| rates.pages),
        };
        let before = recorded(&self.volume.0).checkpoint.is_some();
        let link: &'static Link = Box::leak(Box::default());
        let volume = (self.volume.0.clone(), self.volume.1.clone());
        let (registry, store) = (self.registry.clone(), self.volume.0.clone());
        let identity = self.identity();
        let over = self.clock.take();
        let standby = self.standby;
        let era = (self.time.as_mut()).map(|time| {
            let host = over.unwrap_or_else(|| time.host(standby));
            time.era(host)
        });
        let book = RefCell::new(std::mem::take(&mut self.book));
        let ledger = (&book, &mut self.choices);
        let ran = crate::sim::unwind::caught(|| {
            tapped(&tap, || {
                inline(|| {
                    let volume = (volume, registry);
                    staged(
                        identity,
                        volume,
                        link,
                        era.as_ref(),
                        |staged| match staged {
                            Ok(stage) => {
                                let run = (tenure, label);
                                let faults = (faulty, &tap);
                                let served =
                                    serve(stage, link, identity, ledger, run, faults, era.as_ref());
                                Ended::Live(Box::new(served))
                            }
                            Err(shorted) => Ended::Short(Box::new(short(shorted, link, &store))),
                        },
                    )
                })
            })
        });
        self.book = book.into_inner();
        if let (Some(time), Some(era)) = (self.time.as_mut(), era.as_ref()) {
            time.truth = time.truth.max(era.dial.now.get());
            time.lives += u64::from(matches!(ran, Ok(Ended::Live(_))));
        }
        let record = recorded(&self.volume.0);
        let after = record.checkpoint.is_some();
        let tap = tap.borrow();
        Step {
            ended: ran.unwrap_or_else(Ended::Unwound),
            dropped: before && !after,
            laid: tap.storm.as_ref().map_or([0; 4], |storm| storm.laid),
            armed: armed.get(),
            rejected: rejected.get(),
            overflow: tap.overflow,
        }
    }

    fn take_over(&mut self) -> Result<(), String> {
        let (registry, volume) = (&self.registry, &self.volume);
        crate::sim::unwind::caught(|| inline(|| take_over(registry, &volume.1, &volume.0)))?;
        self.standby = true;
        Ok(())
    }

    fn calm(&self) {
        let mut store = self.volume.0.0.borrow_mut();
        store.unschedule();
        store.release();
    }
}

#[derive(Default)]
struct Stats {
    incarnations: u64,
    lives: u64,
    ends: BTreeMap<String, u64>,
    unwound: Vec<String>,
    laid: [u64; 4],
    armed: u64,
    rejected: u64,
    ahead: u64,
    takeovers: u64,
    cuts: u64,
    drops: u64,
    counts: Counts,
    rows: BTreeMap<&'static str, u64>,
    overflow: u64,
}

fn exit_label(exit: &Exit) -> String {
    let text = format!("{exit:?}");
    let end = text.find([' ', '{']).unwrap_or(text.len());
    text[..end].to_owned()
}

impl Stats {
    fn absorb(&mut self, step: &Step, marks: &mut Vec<String>) {
        self.incarnations += 1;
        self.drops += u64::from(step.dropped);
        self.armed += step.armed;
        self.rejected += step.rejected;
        self.overflow += u64::from(step.overflow);
        for (sum, laid) in self.laid.iter_mut().zip(step.laid) {
            *sum += laid;
        }
        let entries = match &step.ended {
            Ended::Live(served) => {
                self.lives += 1;
                bump(&mut self.ends, format!("live {}", exit_label(&served.exit)));
                let (sum, counts) = (&mut self.counts, &served.counts);
                sum.gets += counts.gets;
                sum.fills += counts.fills;
                sum.asks += counts.asks;
                sum.acks += counts.acks;
                sum.raced += counts.raced;
                sum.stale += counts.stale;
                sum.gaps += counts.gaps;
                sum.shadowed += counts.shadowed;
                sum.barred_hits += counts.barred_hits;
                for at in [0, 1] {
                    sum.collateral[at] += counts.collateral[at];
                    sum.saturated[at] = sum.saturated[at].max(counts.saturated[at]);
                }
                sum.publications += counts.publications;
                sum.clock.absorb(&counts.clock);
                for (label, count) in &counts.refusals {
                    *sum.refusals.entry(label.clone()).or_insert(0) += count;
                }
                for (label, count) in &counts.odd {
                    *sum.odd.entry(label.clone()).or_insert(0) += count;
                }
                marks.extend(served.marks.iter().cloned());
                &served.entries
            }
            Ended::Short(end) => {
                let outcome = (end.outcome).map_or("none".to_owned(), |read| format!("{read:?}"));
                let label = format!("short {} {outcome} {}", exit_label(&end.exit), end.fell);
                bump(&mut self.ends, label);
                &end.entries
            }
            Ended::Unwound(text) => {
                let line = text.lines().next().unwrap_or_default();
                match line.split_once("the sequence ended ") {
                    Some((_, exit)) => bump(&mut self.ends, format!("sequence {exit}")),
                    None => self.unwound.push(line.chars().take(200).collect()),
                }
                return;
            }
        };
        for (row, count) in firing(entries) {
            *self.rows.entry(row).or_insert(0) += count as u64;
        }
    }
}

struct Chain {
    stats: Stats,
    marks: Vec<String>,
    starts: u64,
    work: [u64; 4],
    span: (u64, u64),
}

fn diff(first: &BTreeMap<u8, Option<u64>>, held: &BTreeMap<u8, u64>, keys: u8) -> Vec<String> {
    diff_but(first, held, keys, |_, _| false)
}

fn diff_but(
    first: &BTreeMap<u8, Option<u64>>,
    held: &BTreeMap<u8, u64>,
    keys: u8,
    ending: impl Fn(u8, u64) -> bool,
) -> Vec<String> {
    (1..=keys)
        .filter_map(|n| {
            let (got, want) = (first.get(&n).copied().flatten(), held.get(&n).copied());
            let differs = got != want && !(got.is_none() && want.is_some_and(|v| ending(n, v)));
            differs.then(|| format!("object {n}: served {got:?}, held {want:?}"))
        })
        .collect()
}

fn diff_at(served: &Served, book: &Book, keys: u8) -> Vec<String> {
    let ending = |n: u8, version: u64| {
        let life = book.lives.get(&(n, version));
        life.is_some_and(|life| life.dead < served.opened_at + 2 * SECOND + life.ttl / 1_000)
    };
    let mut differs = diff_but(&served.first, &book.held, keys, ending);
    differs.retain(|line| {
        let returned = |n: &u8| line.starts_with(&format!("object {n}: served Some"));
        !(line.ends_with("held None") && book.back.iter().any(returned))
    });
    differs
}

fn aftermath(
    site: &mut Site,
    shape: Shape,
    stats: &mut Stats,
    marks: &mut Vec<String>,
) -> (u64, [u64; 4]) {
    site.calm();
    let (read, work) = (Tenure { shape, ..READ }, Tenure { shape, ..WORK });
    let (mut opened, mut last) = (None, String::new());
    for start in 1..=3_u64 {
        site.pass();
        let step = site.incarnate(read, "the first honest tenure", None);
        stats.absorb(&step, marks);
        match step.ended {
            Ended::Live(served) => {
                opened = Some((start, served));
                break;
            }
            Ended::Short(end) => {
                let exit = exit_label(&end.exit);
                last = format!("{exit} {:?} {} {}", end.outcome, end.verdict, end.fell);
            }
            Ended::Unwound(text) => last = text.lines().next().unwrap_or_default().to_owned(),
        }
    }
    let Some((starts, served)) = opened else {
        marks.push(format!(
            "CLOSED: three honest starts ended short of Live, the last {last}"
        ));
        return (0, [0; 4]);
    };
    if !served.whole {
        let (answered, odd) = (served.first.len(), &served.counts.odd);
        let media = site.volume.1.borrow();
        let found: Vec<String> = (served.failed.iter())
            .map(|(n, ending, reads)| {
                let holds: Vec<String> = (reads.iter())
                    .filter(|unit| class_of(**unit) == Class::Payload)
                    .map(|unit| {
                        let at = usize::try_from(unit * UNIT).unwrap();
                        let bytes = &media[at..at + IO_UNIT];
                        let held: Vec<(u8, u64)> = (site.book.versions.iter())
                            .filter(|((_, body), _)| {
                                bytes.windows(body.len()).any(|window| window == &body[..])
                            })
                            .map(|((n, _), version)| (*n, *version))
                            .collect();
                        format!("unit {unit} holds {held:?}")
                    })
                    .collect();
                let (held, bound) = (site.book.held.get(n), site.book.covered.get(n));
                format!("object {n} ended {ending}, ledger {held:?}, bound {bound:?}, {holds:?}")
            })
            .collect();
        marks.push(format!(
            "UNREAD: the first honest tenure answered {answered} of {} keys: {odd:?} {found:?}",
            shape.keys
        ));
    }
    site.book.held = (served.first.iter())
        .filter_map(|(n, version)| version.map(|version| (*n, version)))
        .collect();
    site.pass();
    let exact = Tenure {
        exact: true,
        ..work
    };
    let step = site.incarnate(exact, "the second honest tenure", None);
    stats.absorb(&step, marks);
    let work = match &step.ended {
        Ended::Live(served) => {
            let counts = &served.counts;
            let work = [counts.fills, counts.asks, counts.acks, counts.publications];
            if work.contains(&0) || served.exit != Exit::Stopped {
                let (exit, refusals) = (exit_label(&served.exit), &counts.refusals);
                let kind = match counts.saturated[0] {
                    0 => "IDLE",
                    _ => "SATURATED",
                };
                marks.push(format!(
                    "{kind}: the second honest tenure ended {exit} with FILLs, asked and acknowledged INVALIDATEs and publications {work:?}, saturated pages {:?}: {refusals:?}",
                    counts.saturated
                ));
            }
            work
        }
        Ended::Short(end) => {
            let exit = exit_label(&end.exit);
            marks.push(format!(
                "CLOSED: the second honest tenure ended {exit} {:?}",
                end.outcome
            ));
            return (starts, [0; 4]);
        }
        Ended::Unwound(text) => {
            marks.push(format!("CLOSED: the second honest tenure unwound: {text}"));
            return (starts, [0; 4]);
        }
    };
    site.pass();
    let exact = Tenure {
        exact: true,
        ..read
    };
    let step = site.incarnate(exact, "the third honest tenure", None);
    stats.absorb(&step, marks);
    match &step.ended {
        Ended::Live(served) => {
            let differs = diff_at(served, &site.book, shape.keys);
            if !differs.is_empty() || !served.whole {
                let odd = &served.counts.odd;
                marks.push(format!(
                    "UNSTABLE: the third honest tenure differs from the second's ledger: {differs:?} {odd:?}"
                ));
            }
        }
        Ended::Short(end) => {
            let exit = exit_label(&end.exit);
            marks.push(format!(
                "CLOSED: the third honest tenure ended {exit} {:?}",
                end.outcome
            ));
        }
        Ended::Unwound(text) => {
            marks.push(format!("CLOSED: the third honest tenure unwound: {text}"));
        }
    }
    (starts, work)
}

fn chain(seed: u64, rates: Rates, steps: u64) -> Chain {
    chain_on(Site::seeded(seed), PLAIN, (seed, rates, steps))
}

fn chain_on(mut site: Site, shape: Shape, (seed, rates, steps): (u64, Rates, u64)) -> Chain {
    let (mut stats, mut marks) = (Stats::default(), Vec::new());
    let building = Tenure { shape, ..WORK };
    let built = site.incarnate(building, "the building tenure", None);
    stats.absorb(&built, &mut marks);
    let mut draws = Choices::of(seed ^ 0x51ed_270b);
    let stormy =
        rates.read_fail + rates.read_lie + rates.write_fail + rates.store + rates.pages > 0;
    let mut exact = !stormy;
    for at in 0..steps {
        site.pass();
        site.volume.0.0.borrow_mut().unschedule();
        if draws.next(6) == 0 {
            site.volume.0.release();
        }
        if !site.standby && draws.next(8) == 0 {
            match site.take_over() {
                Ok(()) => stats.takeovers += 1,
                Err(text) => {
                    let line = text.lines().next().unwrap_or_default();
                    bump(&mut stats.ends, format!("takeover unwound: {line}"));
                }
            }
        }
        if rates.store > 0 && draws.next(3) == 0 {
            let mut store = site.volume.0.0.borrow_mut();
            for _ in 0..draws.next(12) {
                store.schedule(Arm::Pass);
            }
            store.schedule(READ_ARMS[draws.next(2) as usize]);
            stats.ahead += 1;
        }
        let end = draws.next(10);
        let end = if site.idle { end.max(6) } else { end };
        let stop_at = (end < 3).then(|| 1 + draws.next(60));
        let cut_at = (3..6).contains(&end).then(|| draws.next(60));
        let tenure = Tenure {
            flush_ns: [1, 6_250_000][draws.next(2) as usize],
            turns: 60,
            stop_at,
            cut_at,
            shape,
            exact,
            ..WORK
        };
        exact = !stormy && end >= 6;
        let label = format!("seed {seed}, step {at}");
        let storm = stormy.then_some((rates, seed * 1_000 + at));
        let step = site.incarnate(tenure, &label, storm);
        stats.absorb(&step, &mut marks);
        if let Ended::Live(served) = step.ended
            && let Some((store, media, book)) = served.cut
        {
            site.volume = (store, media);
            site.book = book;
            stats.cuts += 1;
        }
    }
    let (starts, work) = aftermath(&mut site, shape, &mut stats, &mut marks);
    let span = (site.time.as_ref()).map_or((0, 0), |time| (time.aimed, time.truth - TEST_EARLIEST));
    Chain {
        stats,
        marks,
        starts,
        work,
        span,
    }
}

const CALM: Rates = Rates {
    read_fail: 0,
    read_lie: 0,
    write_fail: 0,
    store: 0,
    pages: 0,
};

const HONEST: Rates = Rates {
    read_fail: 500,
    write_fail: 500,
    store: 1_500,
    ..CALM
};

const LYING: Rates = Rates {
    read_fail: 300,
    read_lie: 500,
    write_fail: 300,
    store: 1_000,
    pages: 0,
};

const STEPS: u64 = 10;

fn settled(seed: u64, rates: Rates) -> Chain {
    let chain = chain(seed, rates, STEPS);
    assert!(chain.marks.is_empty(), "seed {seed}: {:?}", chain.marks);
    assert!(
        chain.stats.unwound.is_empty() && chain.stats.overflow == 0,
        "seed {seed}: {:?}",
        chain.stats.unwound
    );
    assert_eq!(
        chain.starts, 1,
        "seed {seed}: the first honest start serves"
    );
    assert!(
        chain.work.iter().all(|count| *count > 0),
        "seed {seed}: the honest tenure fills, invalidates and publishes: {:?}",
        chain.work
    );
    assert_eq!(
        chain.stats.incarnations,
        STEPS + 4,
        "seed {seed}: a building tenure, the storm's steps and three honest tenures"
    );
    chain
}

fn refused(counts: &Counts, label: &str) -> u64 {
    counts.refusals.get(label).copied().unwrap_or(0)
}

fn ended(stats: &Stats, label: &str) -> u64 {
    stats.ends.get(label).copied().unwrap_or(0)
}

#[test]
fn a_chain_with_no_fault_serves_its_versions_across_stops_cuts_and_a_takeover() {
    let (mut takeovers, mut cuts) = (0, 0);
    for seed in SEEDS {
        let chain = settled(seed, CALM);
        let (stats, counts) = (&chain.stats, &chain.stats.counts);
        assert_eq!((stats.laid, stats.armed, stats.ahead), ([0; 4], 0, 0));
        assert_eq!((stats.lives, stats.drops), (stats.incarnations, 0));
        assert!(
            counts.acks > 40 && counts.acks <= counts.asks,
            "seed {seed}: {} {}",
            counts.asks,
            counts.acks
        );
        assert!(counts.odd.is_empty(), "seed {seed}: {:?}", counts.odd);
        let ends = refused(counts, "publish Superseded") + refused(counts, "receive Revoked");
        assert!(
            ends > 0 && ends <= counts.raced + counts.stale && counts.stale > 0,
            "seed {seed}: a FILL ends refused only under a bound of its key: {} {} {ends}",
            counts.raced,
            counts.stale
        );
        assert!(counts.gets > 300 && counts.fills > 80 && counts.publications > 20);
        takeovers += stats.takeovers;
        cuts += stats.cuts;
    }
    assert!(
        takeovers > 0 && cuts > 0,
        "the seeds draw a takeover and a cut"
    );
}

#[test]
fn a_storm_of_failed_reads_failed_writes_and_store_faults_leaves_a_volume_that_opens_and_takes_work()
 {
    let (mut laid, mut armed, mut held, mut reruns) = ([0_u64; 4], 0, 0, 0);
    for seed in SEEDS {
        let chain = settled(seed, HONEST);
        let stats = &chain.stats;
        assert_eq!(
            stats.drops, 0,
            "seed {seed}: no failed read drops the checkpoint"
        );
        assert_eq!((stats.laid[1], stats.laid[2]), (0, 0));
        for (sum, laid) in laid.iter_mut().zip(stats.laid) {
            *sum += laid;
        }
        armed += stats.armed + stats.ahead;
        held += ended(stats, "short Held Unloadable(Unreadable) Held(Cause)");
        reruns += ended(stats, "sequence Rerun(Records)");
        assert!(
            stats.counts.fills > 20 && stats.counts.acks > 20,
            "seed {seed}"
        );
    }
    assert!(
        laid[0] > 20 && laid[3] > 0 && armed > 10,
        "{laid:?} {armed}"
    );
    assert!(
        held > 0 && reruns > 0,
        "the storm holds a load and ends a start at its records: {held} {reruns}"
    );
}

#[test]
fn a_storm_with_lying_reads_serves_no_byte_off_the_ledger_and_no_covered_version() {
    let (mut lies, mut defects) = (0, 0);
    for seed in SEEDS {
        let chain = settled(seed, LYING);
        let stats = &chain.stats;
        lies += stats.laid[1] + stats.laid[2];
        defects += (stats.counts.odd.get("Failed(IntegrityError)").copied()).unwrap_or(0);
        assert!(stats.counts.gets > 100, "seed {seed}");
    }
    assert!(lies > 20 && defects > 0, "{lies} {defects}");
}

struct Planted(fn(bool));

impl Drop for Planted {
    fn drop(&mut self) {
        (self.0)(false);
    }
}

fn planted(set: fn(bool)) -> Planted {
    set(true);
    Planted(set)
}

fn shrinks(on: bool) {
    crate::storage::page_coverage::SHRINKS.with(|plant| plant.set(on));
}

fn acks_unknown(on: bool) {
    crate::storage::page_coverage::ACK_ON_UNKNOWN.with(|plant| plant.set(on));
}

fn drops_inserts(on: bool) {
    use crate::storage::warm_sim::{REPLAY_PLANT, ReplayPlant};
    REPLAY_PLANT.with(|plant| plant.set(on.then_some(ReplayPlant::DropInserts)));
}

fn excludes_nothing(on: bool) {
    use crate::storage::warm_sim::{REPLAY_PLANT, ReplayPlant};
    REPLAY_PLANT.with(|plant| plant.set(on.then_some(ReplayPlant::NoExclusion)));
}

fn kinds(chain: &Chain) -> BTreeSet<String> {
    (chain.marks.iter())
        .filter_map(|mark| mark.split([' ', ':']).next().map(str::to_owned))
        .collect()
}

#[test]
fn control_each_planted_defect_of_the_coverage_and_of_the_replay_is_marked() {
    for seed in SEEDS {
        let _plant = planted(shrinks);
        let kinds = kinds(&chain(seed, CALM, STEPS));
        assert!(
            kinds.contains("ADMITTED") && kinds.contains("COVERED"),
            "seed {seed}: a coverage write that drops the page's entries: {kinds:?}"
        );
    }
    let acknowledged: Vec<u64> = (1..=15)
        .filter(|seed| {
            let _plant = planted(acks_unknown);
            let kinds = kinds(&chain(*seed, HONEST, STEPS));
            kinds.contains("ADMITTED") || kinds.contains("COVERED")
        })
        .collect();
    assert!(
        acknowledged.len() >= 2,
        "an INVALIDATE acknowledged on an unknown page write: {acknowledged:?}"
    );
    for seed in SEEDS {
        let _plant = planted(drops_inserts);
        let kinds = kinds(&chain(seed, CALM, STEPS));
        assert!(
            kinds.contains("UNSTABLE"),
            "seed {seed}: a replay that drops inserts: {kinds:?}"
        );
    }
    for seed in SEEDS {
        let _plant = planted(excludes_nothing);
        settled(seed, HONEST);
    }
}

#[test]
fn the_judge_marks_bytes_no_fill_wrote_and_a_version_at_or_below_an_acknowledged_bound() {
    let mut book = Book::warm();
    let warm = warm_objects();
    let (n, bytes) = warm.iter().next().expect("a warm object");
    assert_eq!(book.judge(*n, bytes, None, "here"), Ok(0));
    let covered = book
        .judge(*n, bytes, Some(&vec![(0, 0)]), "here")
        .unwrap_err();
    assert!(covered.starts_with("COVERED here"), "{covered}");
    let filled = body(*n, 7);
    let unknown = book.judge(*n, &filled, None, "here").unwrap_err();
    assert!(unknown.starts_with("BYTES here"), "{unknown}");
    book.versions.insert((*n, filled.clone()), 7);
    assert_eq!(book.judge(*n, &filled, Some(&vec![(0, 6)]), "here"), Ok(7));
    assert!(
        book.judge(*n, &filled, Some(&vec![(0, 7)]), "here")
            .is_err()
    );
    assert_eq!(
        book.judge(*n, &filled, Some(&vec![(1, 3), (8, 9)]), "here"),
        Ok(7)
    );
    assert!(
        book.judge(*n, &filled, Some(&vec![(1, 3), (7, 7)]), "here")
            .is_err()
    );
    assert!(book.judge(n + 1, &filled, None, "here").is_err());
    let first = BTreeMap::from([(1, Some(3)), (2, None), (3, Some(4))]);
    let held = BTreeMap::from([(1, 3), (2, 5)]);
    let differs = diff(&first, &held, WIDE);
    assert_eq!(differs.len(), 2, "{differs:?}");
    assert!(differs[0].starts_with("object 2:") && differs[1].starts_with("object 3:"));
}

fn fork(site: &Site) -> Site {
    Site {
        volume: (copied_store(&site.volume.0), copied_media(&site.volume.1)),
        registry: own_holds(),
        standby: false,
        book: site.book.clone(),
        choices: Choices::of(77),
        fault: None,
        page_limit: site.page_limit,
        time: None,
        idle: false,
        clock: None,
    }
}

fn live(step: Step) -> Box<Served> {
    match step.ended {
        Ended::Live(served) => served,
        Ended::Short(end) => panic!("the incarnation ended {:?}", end.exit),
        Ended::Unwound(text) => panic!("the incarnation unwound: {text}"),
    }
}

fn lost_to(control: &Served, first: &Served) -> Vec<u8> {
    (control.first.iter())
        .filter(|(n, version)| first.first.get(*n) != Some(*version))
        .map(|(n, _)| *n)
        .collect()
}

#[test]
fn one_misread_of_the_last_journal_block_costs_its_records_with_no_row_and_the_open_behind_it_seals_the_loss()
 {
    let mut most = 0;
    for seed in SEEDS {
        for flush_ns in [1, 6_250_000] {
            let mut site = Site::seeded(seed);
            let building = Tenure { flush_ns, ..WORK };
            let built = live(site.incarnate(building, "the building tenure", None));
            let (head, durable) = built.log.expect("the building tenure's log");
            assert_eq!(
                head, durable,
                "the building tenure stopped with its log idle"
            );
            let last = journal_unit(head - 1);
            let control = live(fork(&site).incarnate(READ, "the control", None));
            assert!(control.whole && control.failed.is_empty());
            let whole = control.warm.as_ref().expect("the control's report").warm;
            for bad in [Bad::Lying, Bad::Other(last - 1)] {
                let at = format!("seed {seed}, flush {flush_ns}, {bad:?}");
                let mut lossy = fork(&site);
                lossy.fault = Some(ReadFault {
                    unit: last,
                    bad,
                    times: 1,
                });
                let working = Tenure { turns: 40, ..WORK };
                let first = live(lossy.incarnate(working, "the misread tenure", None));
                let warm = first.warm.as_ref().expect("the misread load's report").warm;
                assert_eq!(
                    (warm.failed_units, warm.unread_units, warm.suffix_damage),
                    (0, 0, 0),
                    "{at}"
                );
                assert_eq!(warm.suffix_tails, whole.suffix_tails, "{at}");
                assert_eq!(firing(&first.entries), NONE, "{at}");
                assert!(
                    first.whole && first.marks.is_empty(),
                    "{at}: {:?}",
                    first.marks
                );
                let lost = lost_to(&control, &first);
                assert!(
                    !lost.is_empty() && warm.installed < whole.installed + whole.omitted,
                    "{at}: the block's records are gone: {lost:?}"
                );
                most = most.max(lost.len());
                assert_eq!(first.exit, Exit::Stopped, "{at}");
                let second = live(lossy.incarnate(READ, "the second load", None));
                assert!(second.whole && second.marks.is_empty(), "{at}");
                let back: Vec<&u8> = (lost.iter())
                    .filter(|n| second.first.get(*n) == control.first.get(*n))
                    .collect();
                assert!(back.is_empty(), "{at}: no lost record returns: {back:?}");
            }
        }
    }
    assert!(
        most >= 2,
        "a block of the slow flush holds several records: {most}"
    );
}

#[test]
fn a_misread_last_block_behind_an_open_that_does_not_commit_returns_its_entries_over_units_given_out()
 {
    let chain = chain(5_550, LYING, STEPS);
    assert_eq!(chain.marks.len(), 1, "{:?}", chain.marks);
    let mark = &chain.marks[0];
    assert!(
        mark.starts_with("UNREAD: the first honest tenure answered 23 of 24 keys")
            && mark.contains("object 17 ended Failed(IntegrityError)")
            && mark.contains("unit 50 holds [(17, 91)]"),
        "{mark}"
    );
    assert!(chain.stats.rows.get("read-defect").copied().unwrap_or(0) >= 1);
    assert_eq!(chain.starts, 1);
    assert!(
        chain.work.iter().all(|count| *count > 0),
        "{:?}",
        chain.work
    );
}

#[test]
fn an_invalidate_bars_its_versions_from_its_call_through_page_writes_of_unknown_outcome() {
    let (mut armed, mut revoked, mut stale) = (0, 0, 0);
    for seed in 4..=14 {
        let chain = settled(seed, HONEST);
        let (stats, counts) = (&chain.stats, &chain.stats.counts);
        armed += stats.armed;
        revoked += refused(counts, "receive Revoked");
        stale += counts.stale;
    }
    assert!(
        armed > 100 && revoked > 200 && stale > 200,
        "{armed} {revoked} {stale}"
    );
}

#[path = "duties_cover_bounds_tests.rs"]
mod bounds;

#[path = "duties_live_deadline_tests.rs"]
mod deadline;
