use std::sync::LazyLock;

use super::super::step_tests::versioned;
use super::*;
use crate::failover::report::alarm_tests::{
    EntryRows, entry_rows, fired_on_entries, timed_fired_on_entries,
};
use crate::storage::page_coverage::Interval;
use crate::storage::{CacheVersion, Decision, FillPublishError, ReceiveError, WritableFill};

/// All tenures share one parse of the catalog's entry-scoped report rows.
static ROWS: LazyLock<EntryRows> = LazyLock::new(entry_rows);

/// `entries` must contain at least one entry and preserve publication order within one tenure. The rows are judged
/// for a monitor whose first report of the writer boot carries the tenure's first entry, so each tenure count's
/// first reading is its baseline. For that monitor, when `entries.store.unknown` stays constant throughout the
/// tenure, every time window has zero gain, so `store-unknown-rate` stays silent. A monitor that holds the writer's
/// report one sequence below with no entry of the tenure counts that first reading from zero, and no case here
/// judges it.
/// The reference evaluator checks `store-refused-rate` and `store-unavailable-rate` with successive entries one
/// fixture step apart.
fn firing(entries: &[VolumeEntry]) -> Vec<(&'static str, usize)> {
    let (counted, timed) = &*ROWS;
    let timed: Vec<(&str, &str)> = (timed.iter())
        .map(|(id, signal)| (id.as_str(), signal.as_str()))
        .collect();
    assert_eq!(
        timed,
        [
            ("store-unknown-rate", "entries.store.unknown"),
            ("store-refused-rate", "entries.store.refused"),
            ("store-unavailable-rate", "entries.store.unavailable"),
        ]
    );
    let unknown = entries[0].store.unknown;
    let gained = entries.iter().any(|entry| entry.store.unknown != unknown);
    let evaluated = (timed[1..].iter()).map(|(id, _)| (*id, timed_fired_on_entries(id, entries)));
    (counted.iter())
        .map(|id| (id.as_str(), fired_on_entries(id, entries)))
        .chain([(timed[0].0, usize::from(gained))])
        .chain(evaluated)
        .filter(|(_, count)| *count != 0)
        .collect()
}

const WIDE: u8 = 24;

thread_local! {
    static FLIGHTS: Cell<usize> = const { Cell::new(1) };
    static DEFECT: Cell<Option<Defect>> = const { Cell::new(None) };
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
    fills: u64,
    asks: u64,
    acks: u64,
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
    raced: bool,
}

fn duties_over<'w>(
    stage: &Stage<'w>,
    tenure: Tenure,
    identity: Identity,
    link: &'w Link,
) -> Duties<'w, Shared, MemLog, TestPlatform> {
    let period_us = tenure.period_us;
    let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
    let bounds = SuffixBounds {
        limits: SuffixLimits {
            flush_ns: u32::try_from(tenure.flush_ns).expect("the interval fits 32 bits"),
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
    let progress = owner.fill_progress(&flight.fill);
    if progress.failed {
        flight.fill.abort();
        bump(&mut counts.refusals, FILL_WRITE_FAILED);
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
    tap: &Rc<RefCell<Tap>>,
) -> Served {
    stage.patience = 1_000 * crate::host::serve::loop_tests::ROUND_US;
    let mut duties = duties_over(&stage, tenure, identity, link);
    let storage = stage.storage;
    let (store, media) = (stage.store.clone(), stage.media.clone());
    let keys: Vec<u8> = (1..=WIDE).collect();
    let names: BTreeMap<[u8; 32], u8> = keys.iter().map(|n| (object_key(*n), *n)).collect();
    let (answered, ended, seen) = (Cell::new(0_usize), Cell::new(false), Cell::new(0_u64));
    let mut asking: Asked = None;
    let mut first = BTreeMap::new();
    let (mut odd, mut read_marks) = (BTreeMap::new(), Vec::new());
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
                        Some(bound) => choices.next(bound + 1),
                        None => {
                            book.serial += 1;
                            book.serial
                        }
                    };
                    let body = versioned(n, version);
                    book.versions.entry((n, body.clone())).or_insert(version);
                    match begin(storage, n, version) {
                        Ok(fill) => {
                            flight = Some(Flight {
                                fill,
                                n,
                                version,
                                body,
                                taken: 0,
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
                                let body = versioned(other, version);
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

enum Ended {
    Live(Box<Served>),
    Short(Box<ShortEnd>),
    Unwound(String),
}

struct Step {
    ended: Ended,
    /// Write commands on the standing defect's units that the device failed in this step's tenure.
    defect_writes: u64,
    /// Write commands on the standing defect's units that ran normally in this step's tenure because the device
    /// refused the fault injection.
    defect_missed: u64,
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

    fn incarnate(&mut self, tenure: Tenure, label: &str) -> Step {
        let tap = Rc::new(RefCell::new(Tap {
            defect: self.defect,
            ..Tap::default()
        }));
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
                            let served = serve(stage, link, identity, ledger, run, &tap);
                            Ended::Live(Box::new(served))
                        }
                        Err(shorted) => Ended::Short(Box::new(short(shorted, link, &store))),
                    })
                })
            })
        });
        self.book = book.into_inner();
        let tap = tap.borrow();
        Step {
            ended: ran.unwrap_or_else(Ended::Unwound),
            defect_writes: tap.failed[1],
            defect_missed: tap.missed,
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
    unwound: Vec<String>,
    rows: BTreeMap<&'static str, u64>,
    overflow: u64,
    /// The failed write commands on the standing defect's units, summed over the steps.
    defect_writes: u64,
    /// The largest count of failed write commands on the standing defect's units in one step's tenure.
    defect_most: u64,
    /// The sum of [`Step::defect_missed`] over the steps.
    defect_missed: u64,
    /// The largest count of FILLs that one step's tenure refused with [`FILL_WRITE_FAILED`].
    fills_most: u64,
    /// The write commands the steps' volumes submitted.
    writes: u64,
    /// The members of the commands that `writes` counts. A joined command carries more than one.
    members: u64,
}

fn exit_label(exit: &Exit) -> String {
    let text = format!("{exit:?}");
    let end = text.find([' ', '{']).unwrap_or(text.len());
    text[..end].to_owned()
}

impl Stats {
    fn absorb(&mut self, step: &Step, marks: &mut Vec<String>) {
        self.incarnations += 1;
        self.overflow += u64::from(step.overflow);
        self.defect_writes += step.defect_writes;
        self.defect_most = self.defect_most.max(step.defect_writes);
        self.defect_missed += step.defect_missed;
        let entries = match &step.ended {
            Ended::Live(served) => {
                let counts = &served.counts;
                self.fills_most = (self.fills_most).max(refused(counts, FILL_WRITE_FAILED));
                self.writes += counts.writes;
                self.members += counts.members;
                marks.extend(served.marks.iter().cloned());
                if served.entries.is_empty() {
                    let tenure = self.incarnations;
                    marks.push(format!(
                        "SILENT: tenure {tenure} served and published no status entry"
                    ));
                }
                &served.entries
            }
            Ended::Short(end) => &end.entries,
            Ended::Unwound(text) => {
                let line = text.lines().next().unwrap_or_default();
                if !line.contains("the sequence ended ") {
                    self.unwound.push(line.chars().take(200).collect());
                }
                return;
            }
        };
        if entries.is_empty() {
            return;
        }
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
        let step = site.incarnate(READ, "the first honest tenure");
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
    let step = site.incarnate(WORK, "the second honest tenure");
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
    let step = site.incarnate(READ, "the third honest tenure");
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

fn chain(seed: u64, steps: u64) -> Chain {
    let mut site = Site::seeded(seed);
    let (mut stats, mut marks) = (Stats::default(), Vec::new());
    let built = site.incarnate(WORK, "the building tenure");
    stats.absorb(&built, &mut marks);
    let mut draws = Choices::of(seed ^ 0x51ed_270b);
    for at in 0..steps {
        site.volume.0.0.borrow_mut().unschedule();
        if draws.next(6) == 0 {
            site.volume.0.release();
        }
        if !site.standby
            && draws.next(8) == 0
            && let Err(text) = site.take_over()
        {
            let line = text.lines().next().unwrap_or_default();
            stats.unwound.push(format!("takeover unwound: {line}"));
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
        let step = site.incarnate(tenure, &label);
        stats.absorb(&step, &mut marks);
        if let Ended::Live(served) = step.ended
            && let Some((store, media, book)) = served.cut
        {
            site.volume = (store, media);
            site.book = book;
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

const STEPS: u64 = 10;

fn settled(seed: u64) -> Chain {
    let chain = chain(seed, STEPS);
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
    assert_eq!(
        chain.stats.defect_missed, 0,
        "seed {seed}: the device fails every write command on the bad unit"
    );
    chain
}

const FILL_WRITE_FAILED: &str = "fill write failed";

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

#[derive(Default)]
struct Told {
    commands: u64,
    most: u64,
    fills_most: u64,
    writes: u64,
    members: u64,
}

#[test]
fn a_payload_unit_that_fails_every_write_is_handed_out_again_and_fails_each_fill_of_its_command() {
    let unit = crate::storage::warm_sim::prefix() + 20;
    let under = |write_join: u32| {
        let _staged = staged(4, write_join);
        crate::storage::warm_sim::MARKS.with(|cell| cell.set(Some((22, 4, 16))));
        DEFECT.set(Some(Defect {
            unit,
            span: 1,
            reads: false,
            writes: true,
            times: u64::MAX,
            bad: Bad::Failed,
            least: 1,
        }));
        let mut told = Told::default();
        for seed in SEEDS {
            let chain = settled(seed);
            let stats = &chain.stats;
            told.commands += stats.defect_writes;
            told.most = told.most.max(stats.defect_most);
            told.fills_most = told.fills_most.max(stats.fills_most);
            told.writes += stats.writes;
            told.members += stats.members;
            let fired: Vec<&str> = (stats.rows.keys().copied())
                .filter(|row| *row != "handoff-due")
                .collect();
            let failed: &[&str] = match stats.defect_writes {
                0 => &[],
                _ => &["write-failed"],
            };
            assert_eq!(fired, failed, "seed {seed}");
        }
        told
    };
    let joins = [0, 16_384];
    let read = crate::storage::warm_sim::on_case_threads(joins.len(), |at| under(joins[at]));
    let told = &read[0];
    assert!(
        told.commands > 0 && told.most <= 1,
        "a FILL takes the unit and the tenure holds it after its failed command: {} {}",
        told.commands,
        told.most
    );
    assert_eq!(
        told.fills_most, 1,
        "a tenure's one failed command, of one member, fails one FILL"
    );
    assert_eq!(
        told.members, told.writes,
        "each write command carries one member at write_join 0"
    );
    let told = &read[1];
    assert!(
        told.commands > 0 && told.most <= 1,
        "a joined command takes the unit once a tenure: {} {}",
        told.commands,
        told.most
    );
    assert!(
        (2..=4).contains(&told.fills_most),
        "a tenure's one failed command joins members and fails their FILLs, four at most: {}",
        told.fills_most
    );
    assert!(
        told.members > told.writes,
        "write commands join members at write_join 16,384: {} {}",
        told.members,
        told.writes
    );
}
