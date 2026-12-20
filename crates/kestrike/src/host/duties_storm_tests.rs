use super::*;
use crate::failover::records::Namespace;
use crate::storage::store::sim::Arm;
use crate::storage::store::{Item, Key, Outcome, Store, Unavailable, Write};
use crate::storage::{Decision, FillPublishError, ReceiveError, WritableFill};

const WIDE: u8 = 24;

thread_local! {
    static FLIGHTS: Cell<usize> = const { Cell::new(1) };
    static DEFECT: Cell<Option<Defect>> = const { Cell::new(None) };
}

#[derive(Debug, Clone, Copy, Default)]
struct Rates {
    read_fail: u64,
    read_lie: u64,
    write_fail: u64,
    store: u64,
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
    covered: BTreeMap<u8, u64>,
    held: BTreeMap<u8, u64>,
    serial: u64,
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

    fn judge(&self, n: u8, bytes: &[u8], bound: Option<u64>, at: &str) -> Result<u64, String> {
        let Some(version) = self.versions.get(&(n, bytes.to_vec())).copied() else {
            return Err(format!("BYTES {at}: object {n} served {bytes:?}"));
        };
        match bound {
            Some(bound) if version <= bound => Err(format!(
                "COVERED {at}: object {n} served version {version} under the bound {bound}"
            )),
            _ => Ok(version),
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
}

const READ: Tenure = Tenure {
    period_us: super::super::step_tests::NEVER,
    flush_ns: 1,
    turns: 0,
    stop_at: None,
    cut_at: None,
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
    publications: u64,
    writes: u64,
    members: u64,
    refusals: BTreeMap<String, u64>,
    odd: BTreeMap<String, u64>,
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
}

struct Flight<'w> {
    fill: WritableFill<'w, 'w, TestPlatform>,
    n: u8,
    version: u64,
    body: Vec<u8>,
    taken: usize,
    turns: u64,
    raced: bool,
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
    asked: &mut BTreeMap<u8, u64>,
    n: u8,
    counts: &mut Counts,
) {
    let interval =
        Interval::new(CacheVersion(0), CacheVersion(book.serial)).expect("an ordered interval");
    let mut budget = WorkBudget::new(1 << 20);
    match owner.invalidate_interval(&object_key(n), interval, 4, &mut budget) {
        Ok(Some(_)) => {
            let bound = asked.entry(n).or_insert(0);
            *bound = (*bound).max(book.serial);
            book.held.remove(&n);
            counts.asks += 1;
        }
        Ok(None) => bump(&mut counts.refusals, "invalidate joined"),
        Err(refusal) => bump(&mut counts.refusals, format!("invalidate {refusal:?}")),
    }
}

fn step<'w>(
    owner: &mut TestOwner<'w>,
    book: &mut Book,
    asked: &BTreeMap<u8, u64>,
    mut flight: Flight<'w>,
    (counts, marks): (&mut Counts, &mut Vec<String>),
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
                    return None;
                }
                Err(_) => {}
            }
        }
        return Some(flight);
    }
    let (n, version) = (flight.n, flight.version);
    let mut budget = WorkBudget::new(1024);
    match owner.publish_fill(flight.fill, u64::MAX, 2, &mut budget) {
        Ok(_) => {
            let bound = (asked.get(&n).copied()).max(book.covered.get(&n).copied());
            if bound.is_some_and(|bound| version <= bound) {
                marks.push(format!(
                    "ADMITTED: the FILL of object {n} at version {version} under the bound {bound:?}"
                ));
            }
            book.held.insert(n, version);
            counts.fills += 1;
        }
        Err(FillPublishError::Superseded) => bump(&mut counts.refusals, "publish Superseded"),
        Err(refusal) => bump(&mut counts.refusals, format!("publish {refusal:?}")),
    }
    None
}

type Asked = Option<(u8, RequestId, Vec<u8>, Option<u64>, usize)>;

fn serve<'w>(
    mut stage: Stage<'w>,
    link: &'w Link,
    identity: Identity,
    (book, choices): (&RefCell<Book>, &mut Choices),
    (tenure, label): (Tenure, &str),
    (faulty, tap): (Faulty, &Rc<RefCell<Tap>>),
) -> Served {
    let mut duties = duties_over(&stage, tenure, identity, link, faulty);
    let storage = stage.storage;
    let (store, media) = (stage.store.clone(), stage.media.clone());
    let keys: Vec<u8> = (1..=WIDE).collect();
    let names: BTreeMap<[u8; 32], u8> = keys.iter().map(|n| (object_key(*n), *n)).collect();
    let (answered, ended, seen) = (Cell::new(0_usize), Cell::new(false), Cell::new(0_u64));
    let mut asking: Asked = None;
    let mut first = BTreeMap::new();
    let (mut gets, mut odd, mut read_marks) = (0_u64, BTreeMap::new(), Vec::new());
    let mut probe = 0_usize;
    let (mut counts, mut marks) = (Counts::default(), Vec::new());
    let (mut entries, mut cut) = (Vec::new(), None);
    let mut failed = Vec::new();
    let mut flight: Option<Flight<'w>> = None;
    let mut wings: Vec<Flight<'w>> = Vec::new();
    let mut written = (0_u64, 0_u64);
    let mut asked: BTreeMap<u8, u64> = BTreeMap::new();
    let mut turn = 0_u64;
    let (ending, _) = stage.serve_until(
        |rounds, _, stop| {
            seen.set(seen.get() + 1);
            if let Some((n, id, bytes, bound, from)) = asking.as_mut()
                && let Some(outcome) = rounds.fetched(*id, bytes)
            {
                let at = format!("{label}, round {}", seen.get());
                let version = match got(outcome, bytes) {
                    Ok(Some(body)) => (book.borrow().judge(*n, &body, *bound, &at))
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
                if answered.get() < keys.len() {
                    first.extend(version.map(|version| (*n, version)));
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
                    let bound = book.borrow().covered.get(&n).copied();
                    asking = Some((n, id, Vec::new(), bound, tap.borrow().reads.len()));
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
            let exit = duties.turn(owner, now);
            tick_fills(storage, now);
            let report = owner.volume_report();
            written = (report.writes_submitted, report.write_members);
            if let Some(status) = link.status.take() {
                entries.extend(status.entry);
            }
            let mut book = book.borrow_mut();
            for (key, interval) in duties.acknowledged() {
                let bound = book.covered.entry(names[key]).or_insert(0);
                *bound = (*bound).max(interval.high().0);
                counts.acks += 1;
            }
            if !read || ended.get() || exit.is_some() {
                return exit;
            }
            turn += 1;
            let mut hatched = false;
            if tenure.stop_at.is_some_and(|at| turn >= at) {
                ended.set(true);
            } else if turn > tenure.turns {
                if let Some(flight) = flight.take() {
                    flight.fill.abort();
                }
                for wing in wings.drain(..) {
                    wing.fill.abort();
                }
                let idle = storage.with_suffix(|log| log.idle()).unwrap_or(true);
                let waits = owner.held_invalidations() > 0;
                ended.set((idle && !waits) || turn > tenure.turns + 400);
            } else if let Some(mut flying) = flight.take() {
                if !flying.raced && choices.next(8) == 0 {
                    flying.raced = true;
                    counts.raced += 1;
                    ask(owner, &mut book, &mut asked, flying.n, &mut counts);
                    flight = Some(flying);
                } else {
                    flight = step(owner, &mut book, &asked, flying, (&mut counts, &mut marks));
                }
            } else {
                let n = keys[choices.next(keys.len() as u64) as usize];
                if choices.next(4) == 0 {
                    ask(owner, &mut book, &mut asked, n, &mut counts);
                } else {
                    let bound = (asked.get(&n).copied()).max(book.covered.get(&n).copied());
                    let version = match bound.filter(|_| choices.next(4) == 0) {
                        Some(bound) => {
                            counts.stale += 1;
                            choices.next(bound + 1)
                        }
                        None => {
                            book.serial += 1;
                            book.serial
                        }
                    };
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
                            });
                            hatched = true;
                            for _ in 1..FLIGHTS.get() {
                                let from = choices.next(keys.len() as u64) as usize;
                                let other = (0..keys.len())
                                    .map(|step| keys[(from + step) % keys.len()])
                                    .find(|key| {
                                        *key != n && wings.iter().all(|wing| wing.n != *key)
                                    });
                                let Some(other) = other else { break };
                                book.serial += 1;
                                let version = book.serial;
                                let body = super::body(other, version);
                                book.versions
                                    .entry((other, body.clone()))
                                    .or_insert(version);
                                match begin(storage, other, version) {
                                    Ok(fill) => wings.push(Flight {
                                        fill,
                                        n: other,
                                        version,
                                        body,
                                        taken: 0,
                                        turns: 0,
                                        raced: false,
                                    }),
                                    Err(refusal) => bump(&mut counts.refusals, refusal),
                                }
                            }
                        }
                        Err(refusal) => bump(&mut counts.refusals, refusal),
                    }
                }
            }
            if !hatched && !ended.get() && turn <= tenure.turns {
                for wing in std::mem::take(&mut wings) {
                    wings.extend(step(
                        owner,
                        &mut book,
                        &asked,
                        wing,
                        (&mut counts, &mut marks),
                    ));
                }
            }
            exit
        },
    );
    counts.gets = gets;
    (counts.writes, counts.members) = written;
    counts.odd = odd;
    counts.publications = (duties.capture.as_ref()).map_or(0, |capture| capture.published);
    marks.extend(read_marks);
    Served {
        exit: ending.exit,
        whole: first.len() == keys.len(),
        first,
        counts,
        entries,
        marks,
        cut,
        failed,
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
    /// Write commands on the standing defect's units that the device failed in this step's tenure.
    defect_writes: u64,
    armed: u64,
    overflow: bool,
}

struct Site {
    volume: (Shared, Media),
    registry: Control,
    standby: bool,
    book: Book,
    choices: Choices,
    defect: Option<Defect>,
}

impl Site {
    fn seeded(seed: u64) -> Self {
        Self {
            volume: warm_volume_certified(0),
            registry: own_holds(),
            standby: false,
            book: Book::warm(),
            choices: Choices::of(seed),
            defect: DEFECT.get(),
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
            defect: self.defect,
            ..Tap::default()
        }));
        let armed = Rc::new(Cell::new(0));
        let faulty = Faulty {
            inner: self.volume.0.clone(),
            arms: storm.map(|(rates, seed)| (Choices::of(seed ^ 0x5bd1_e995), rates.store)),
            laid: Rc::clone(&armed),
        };
        let before = recorded(&self.volume.0).checkpoint.is_some();
        let link: &'static Link = Box::leak(Box::default());
        let volume = (self.volume.0.clone(), self.volume.1.clone());
        let (registry, store) = (self.registry.clone(), self.volume.0.clone());
        let identity = self.identity();
        let book = RefCell::new(std::mem::take(&mut self.book));
        let ledger = (&book, &mut self.choices);
        let ran = crate::sim::unwind::caught(|| {
            tapped(&tap, || {
                inline(|| {
                    staged_unsettled_as(identity, (volume, registry), link, |staged| match staged {
                        Ok(stage) => {
                            let run = (tenure, label);
                            let served = serve(stage, link, identity, ledger, run, (faulty, &tap));
                            Ended::Live(Box::new(served))
                        }
                        Err(shorted) => Ended::Short(Box::new(short(shorted, link, &store))),
                    })
                })
            })
        });
        self.book = book.into_inner();
        let record = recorded(&self.volume.0);
        let after = record.checkpoint.is_some();
        let tap = tap.borrow();
        Step {
            ended: ran.unwrap_or_else(Ended::Unwound),
            dropped: before && !after,
            laid: {
                let mut laid = tap.storm.as_ref().map_or([0; 4], |storm| storm.laid);
                laid[3] += tap.failed[1];
                laid
            },
            defect_writes: tap.failed[1],
            armed: armed.get(),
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
    ahead: u64,
    takeovers: u64,
    cuts: u64,
    drops: u64,
    counts: Counts,
    rows: BTreeMap<&'static str, u64>,
    overflow: u64,
    /// The largest count of failed write commands on the standing defect's units in one step's tenure.
    defect_most: u64,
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
        self.overflow += u64::from(step.overflow);
        for (sum, laid) in self.laid.iter_mut().zip(step.laid) {
            *sum += laid;
        }
        self.defect_most = self.defect_most.max(step.defect_writes);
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
                sum.publications += counts.publications;
                sum.writes += counts.writes;
                sum.members += counts.members;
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
}

fn diff(first: &BTreeMap<u8, Option<u64>>, held: &BTreeMap<u8, u64>) -> Vec<String> {
    (1..=WIDE)
        .filter_map(|n| {
            let (got, want) = (first.get(&n).copied().flatten(), held.get(&n).copied());
            (got != want).then(|| format!("object {n}: served {got:?}, held {want:?}"))
        })
        .collect()
}

fn aftermath(site: &mut Site, stats: &mut Stats, marks: &mut Vec<String>) -> (u64, [u64; 4]) {
    site.calm();
    let (mut opened, mut last) = (None, String::new());
    for start in 1..=3_u64 {
        let step = site.incarnate(READ, "the first honest tenure", None);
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
            "UNREAD: the first honest tenure answered {answered} of {WIDE} keys: {odd:?} {found:?}"
        ));
    }
    site.book.held = (served.first.iter())
        .filter_map(|(n, version)| version.map(|version| (*n, version)))
        .collect();
    let step = site.incarnate(WORK, "the second honest tenure", None);
    stats.absorb(&step, marks);
    let work = match &step.ended {
        Ended::Live(served) => {
            let counts = &served.counts;
            let work = [counts.fills, counts.asks, counts.acks, counts.publications];
            if work.contains(&0) || served.exit != Exit::Stopped {
                let (exit, refusals) = (exit_label(&served.exit), &counts.refusals);
                marks.push(format!(
                    "IDLE: the second honest tenure ended {exit} with FILLs, asked and acknowledged INVALIDATEs and publications {work:?}: {refusals:?}"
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
    let step = site.incarnate(READ, "the third honest tenure", None);
    stats.absorb(&step, marks);
    match &step.ended {
        Ended::Live(served) => {
            let differs = diff(&served.first, &site.book.held);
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
    let mut site = Site::seeded(seed);
    let (mut stats, mut marks) = (Stats::default(), Vec::new());
    let built = site.incarnate(WORK, "the building tenure", None);
    stats.absorb(&built, &mut marks);
    let mut draws = Choices::of(seed ^ 0x51ed_270b);
    let stormy = rates.read_fail + rates.read_lie + rates.write_fail + rates.store > 0;
    for at in 0..steps {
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
        let stop_at = (end < 3).then(|| 1 + draws.next(60));
        let cut_at = (3..6).contains(&end).then(|| draws.next(60));
        let tenure = Tenure {
            flush_ns: [1, 6_250_000][draws.next(2) as usize],
            turns: 60,
            stop_at,
            cut_at,
            ..WORK
        };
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
    let (starts, work) = aftermath(&mut site, &mut stats, &mut marks);
    Chain {
        stats,
        marks,
        starts,
        work,
    }
}

const CALM: Rates = Rates {
    read_fail: 0,
    read_lie: 0,
    write_fail: 0,
    store: 0,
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

/// Restores the thread's FILLs in flight, standing defect, `write_join` and watermarks when dropped.
struct Staged;

impl Drop for Staged {
    fn drop(&mut self) {
        FLIGHTS.set(1);
        DEFECT.set(None);
        crate::storage::warm_sim::WRITE_JOIN.with(|cell| cell.set(0));
        crate::storage::warm_sim::MARKS.with(|cell| cell.set(None));
    }
}

fn staged(flights: usize, write_join: u32) -> Staged {
    FLIGHTS.set(flights);
    crate::storage::warm_sim::WRITE_JOIN.with(|cell| cell.set(write_join));
    Staged
}

#[test]
fn a_payload_unit_that_fails_every_write_is_handed_out_again_and_fails_each_fill_of_its_command() {
    let unit = crate::storage::warm_sim::PREFIX + 20;
    let under = |write_join: u32| {
        let _staged = staged(4, write_join);
        crate::storage::warm_sim::MARKS.with(|cell| cell.set(Some((22, 4, 16))));
        DEFECT.set(Some(Defect {
            unit,
            span: 1,
            reads: false,
            writes: true,
            times: u64::MAX,
        }));
        let (mut commands, mut fills, mut most) = (0, 0, 0);
        for seed in SEEDS {
            let chain = settled(seed, CALM);
            let stats = &chain.stats;
            commands += stats.laid[3];
            fills += refused(&stats.counts, "fill write failed");
            most = stats.defect_most.max(most);
            let fired: Vec<&&str> = (stats.rows.keys())
                .filter(|row| **row != "handoff-due")
                .collect();
            assert!(fired.is_empty(), "seed {seed}: {fired:?}");
        }
        (commands, fills, most)
    };
    let (commands, fills, most) = under(0);
    assert!(
        commands > 0 && most <= 1,
        "a FILL takes the unit and the tenure holds it after its failed command: {commands} {most}"
    );
    assert!(
        fills <= commands,
        "a command of one member fails one FILL: {fills} {commands}"
    );
    let (commands, fills, most) = under(16_384);
    assert!(
        commands > 0 && most <= 1,
        "a joined command takes the unit once a tenure: {commands} {most}"
    );
    assert!(
        fills <= 4 * commands,
        "a failed command fails at most its four members: {fills} {commands}"
    );
}
