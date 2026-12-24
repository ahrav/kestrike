use super::*;
use crate::storage::conservation::Holdings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Status,
    ShortNone,
    ShortOne,
    TornOne,
    TornSeven,
    StatusShort,
}

impl Kind {
    fn fault(self) -> Fault {
        match self {
            Self::Status => Fault::Status(DeviceStatus::Kernel(-5)),
            Self::ShortNone => Fault::Short { units: 0 },
            Self::ShortOne => Fault::Short { units: 1 },
            Self::TornOne => Fault::TornWrite { sectors: 1 },
            Self::TornSeven => Fault::TornWrite { sectors: 7 },
            Self::StatusShort => Fault::Status(DeviceStatus::Kernel(512)),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Cause {
    nth: u64,
    kind: Kind,
    lasting: bool,
    many: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum End {
    Stop,
    Cut,
    Takeover,
}

#[derive(Default)]
struct Eye {
    cause: Option<Cause>,
    armed: bool,
    wrote: Vec<(u64, u64)>,
    first: Option<(u64, u64, u64)>,
    fresh: u64,
    bad: Vec<u64>,
    failed: Vec<(u64, u64)>,
    missed: u64,
    before: Option<Vec<u8>>,
    after: Option<Vec<u8>>,
}

impl Eye {
    fn open(&mut self) {
        self.wrote.clear();
        self.failed.clear();
    }

    fn range(control: &SimControl, unit: u64, units: u64) -> Vec<u8> {
        let start = usize::try_from(unit * UNIT).unwrap();
        let len = usize::try_from(units * UNIT).unwrap();
        control.device(start, len)
    }

    fn observe(&mut self, round: u64, control: &SimControl) {
        if let Some((at, unit, units)) = self.first
            && self.after.is_none()
            && round > at
        {
            self.after = Some(Self::range(control, unit, units));
        }
        let capture = control.capture();
        for event in &capture.events {
            let Captured::Submitted {
                token,
                operation,
                device,
                ..
            } = *event
            else {
                continue;
            };
            let unit = device.start() / UNIT;
            let units = (device.end() - device.start()).div_ceil(UNIT);
            if operation != Operation::Write || class_of(unit) != Class::Payload {
                continue;
            }
            self.wrote.push((unit, units));
            let Some(cause) = self.cause else { continue };
            let standing = (self.bad.iter()).any(|bad| (unit..unit + units).contains(bad));
            let due = self.armed
                && self.fresh < cause.many
                && self.wrote.len() as u64 >= cause.nth
                && (cause.kind != Kind::ShortOne || units >= 2);
            let kind = match (standing, due) {
                (true, _) => Kind::Status,
                (false, true) => cause.kind,
                (false, false) => continue,
            };
            if control.try_fault(token, kind.fault()).is_err() {
                self.missed += 1;
                continue;
            }
            self.failed.push((unit, units));
            if standing {
                continue;
            }
            self.fresh += 1;
            if cause.lasting {
                self.bad.push(unit);
            }
            if self.first.is_none() {
                self.first = Some((round, unit, units));
                self.before = Some(Self::range(control, unit, units));
            }
        }
    }
}

fn watched<R>(tap: &Rc<RefCell<Tap>>, eye: &Rc<RefCell<Eye>>, run: impl FnOnce() -> R) -> R {
    let (seen, eye) = (Rc::clone(tap), Rc::clone(eye));
    ROUND_START.with(|observer| {
        *observer.borrow_mut() = Some(Box::new(move |round, control| {
            eye.borrow_mut().observe(round, control);
            seen.borrow_mut().observe(control);
        }));
    });
    let _untap = Untap;
    run()
}

type Holds = (Vec<(u64, u64)>, u64);

struct Seen {
    wrote: Vec<(u64, u64)>,
    failed: Vec<(u64, u64)>,
    judged: String,
    holds: Option<Holds>,
}

fn closed(storage: &Storage<TestPlatform>) -> (String, Option<Holds>) {
    let mut holdings = Holdings::default();
    storage.holdings_into(&mut holdings);
    let judged = match holdings.judge(&[]) {
        Ok(()) => "ok".to_owned(),
        Err(fault) => format!("{fault:?}"),
    };
    let holds = (!judged.starts_with("Unreadable"))
        .then(|| crate::storage::owner_fixture::write_holds(storage));
    (judged, holds)
}

fn incarnate(site: &mut Site, eye: &Rc<RefCell<Eye>>, tenure: Tenure, label: &str) -> (Step, Seen) {
    eye.borrow_mut().open();
    let missed = eye.borrow().missed;
    let tap = Rc::new(RefCell::new(Tap::default()));
    let link: &'static Link = Box::leak(Box::default());
    let volume = (site.volume.0.clone(), site.volume.1.clone());
    let (registry, store) = (site.registry.clone(), site.volume.0.clone());
    let identity = site.identity();
    let book = RefCell::new(std::mem::take(&mut site.book));
    let ledger = (&book, &mut site.choices);
    let left = RefCell::new(None);
    let ran = crate::sim::unwind::caught(|| {
        watched(&tap, eye, || {
            inline(|| {
                staged_unsettled_as(identity, (volume, registry), link, |staged| match staged {
                    Ok(stage) => {
                        let storage = stage.storage;
                        let served = serve(stage, link, identity, ledger, (tenure, label), &tap);
                        *left.borrow_mut() = Some(closed(storage));
                        Ended::Live(Box::new(served))
                    }
                    Err(shorted) => Ended::Short(Box::new(short(shorted, link, &store))),
                })
            })
        })
    });
    site.book = book.into_inner();
    let (judged, holds) = (left.into_inner()).unwrap_or_else(|| ("unread".to_owned(), None));
    let eye = eye.borrow();
    let step = Step {
        ended: ran.unwrap_or_else(Ended::Unwound),
        defect_writes: eye.failed.len() as u64,
        defect_missed: eye.missed - missed,
        overflow: tap.borrow().overflow,
    };
    let seen = Seen {
        wrote: eye.wrote.clone(),
        failed: eye.failed.clone(),
        judged,
        holds,
    };
    (step, seen)
}

#[derive(Default)]
struct Honest {
    starts: u64,
    firsts: Vec<BTreeMap<u8, Option<u64>>>,
    seens: Vec<Seen>,
    entries: Vec<Vec<VolumeEntry>>,
    work: Option<[u64; 3]>,
}

fn honest(
    site: &mut Site,
    eye: &Rc<RefCell<Eye>>,
    stats: &mut Stats,
    marks: &mut Vec<String>,
) -> Honest {
    site.calm();
    let mut out = Honest::default();
    let (mut opened, mut last) = (None, String::new());
    for start in 1..=3_u64 {
        let (step, seen) = incarnate(site, eye, READ, "the first honest tenure");
        stats.absorb(&step, marks);
        out.seens.push(seen);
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
        return out;
    };
    out.starts = starts;
    if !served.whole {
        let (answered, odd) = (served.first.len(), &served.counts.odd);
        marks.push(format!(
            "UNREAD: the first honest tenure answered {answered} of {WIDE} keys: {odd:?}"
        ));
    }
    site.book.held = (served.first.iter())
        .filter_map(|(n, version)| version.map(|version| (*n, version)))
        .collect();
    out.firsts.push(served.first.clone());
    out.entries.push(served.entries.clone());
    let (step, seen) = incarnate(site, eye, WORK, "the second honest tenure");
    stats.absorb(&step, marks);
    out.seens.push(seen);
    match &step.ended {
        Ended::Live(served) => {
            let counts = &served.counts;
            let work = [counts.fills, counts.asks, counts.acks, counts.publications];
            let failed = refused(counts, FILL_WRITE_FAILED);
            out.work = Some([counts.fills, failed, counts.writes]);
            if work.contains(&0) || served.exit != Exit::Stopped {
                let (exit, refusals) = (exit_label(&served.exit), &counts.refusals);
                marks.push(format!(
                    "IDLE: the second honest tenure ended {exit} with {work:?}: {refusals:?}"
                ));
            }
            out.firsts.push(served.first.clone());
            out.entries.push(served.entries.clone());
        }
        Ended::Short(end) => {
            let exit = exit_label(&end.exit);
            marks.push(format!(
                "CLOSED: the second honest tenure ended {exit} {:?}",
                end.outcome
            ));
            return out;
        }
        Ended::Unwound(text) => {
            marks.push(format!("CLOSED: the second honest tenure unwound: {text}"));
            return out;
        }
    }
    let (step, seen) = incarnate(site, eye, READ, "the third honest tenure");
    stats.absorb(&step, marks);
    out.seens.push(seen);
    match &step.ended {
        Ended::Live(served) => {
            let differs = diff(&served.first, &site.book.held);
            if !differs.is_empty() || !served.whole {
                let odd = &served.counts.odd;
                marks.push(format!(
                    "UNSTABLE: the third honest tenure differs from the second's ledger: {differs:?} {odd:?}"
                ));
            }
            out.firsts.push(served.first.clone());
            out.entries.push(served.entries.clone());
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
    out
}

fn stands(bytes: &[u8], body: &[u8]) -> bool {
    bytes.windows(body.len()).any(|window| window == body)
}

fn meets(range: (u64, u64), other: (u64, u64)) -> bool {
    range.0 < other.0 + other.1 && other.0 < range.0 + range.1
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

struct Ran {
    exit: String,
    entries: Vec<VolumeEntry>,
    toll: [u64; 3],
    seen: Seen,
    cut: Option<(Shared, Media, Book)>,
}

type Tally<'t> = (&'t mut Stats, &'t mut Vec<String>);

fn ended(
    site: &mut Site,
    eye: &Rc<RefCell<Eye>>,
    (stats, marks): Tally<'_>,
    (end, at, flush_ns): (End, u64, u64),
    label: &str,
) -> Ran {
    let cut = end == End::Cut;
    let tenure = Tenure {
        flush_ns,
        turns: 60,
        stop_at: Some(at + u64::from(cut)),
        cut_at: cut.then_some(at),
        ..WORK
    };
    let (step, seen) = incarnate(site, eye, tenure, label);
    stats.absorb(&step, marks);
    let (exit, entries, toll, cut) = match step.ended {
        Ended::Live(served) => {
            let served = *served;
            let counts = &served.counts;
            let toll = [
                counts.fills,
                refused(counts, FILL_WRITE_FAILED),
                counts.writes,
            ];
            let exit = exit_label(&served.exit);
            (exit, served.entries.clone(), toll, served.cut)
        }
        Ended::Short(end) => (
            format!("short-{}", exit_label(&end.exit)),
            end.entries.clone(),
            [0; 3],
            None,
        ),
        Ended::Unwound(text) => (
            format!("unwound-{}", first_line(&text)),
            Vec::new(),
            [0; 3],
            None,
        ),
    };
    Ran {
        exit,
        entries,
        toll,
        seen,
        cut,
    }
}

fn apply_end(
    site: &mut Site,
    marks: &mut Vec<String>,
    end: End,
    cut: Option<(Shared, Media, Book)>,
) {
    if let Some((store, media, book)) = cut {
        site.volume = (store, media);
        site.book = book;
    }
    if end == End::Takeover
        && !site.standby
        && let Err(text) = site.take_over()
    {
        marks.push(format!("TAKEOVER: {}", first_line(&text)));
    }
}

fn series(
    (seed, join): (u64, u32),
    cause: Cause,
    (end, at): (End, u64),
    then: Option<(End, u64)>,
    grid: &Grid,
) -> Vec<String> {
    let flush_ns = grid.flush_ns;
    let _staged = staged(grid.flights, join);
    crate::storage::warm_sim::MARKS.with(|cell| cell.set(grid.marks));
    let mut site = Site::seeded(seed);
    let eye = Rc::new(RefCell::new(Eye {
        cause: Some(cause),
        ..Eye::default()
    }));
    let (mut stats, mut marks) = (Stats::default(), Vec::new());
    let (built, _) = incarnate(&mut site, &eye, WORK, "the building tenure");
    stats.absorb(&built, &mut marks);
    eye.borrow_mut().armed = true;
    let label = format!("seed {seed}, the tenure of the failed command");
    let tally = (&mut stats, &mut marks);
    let mut failing = ended(&mut site, &eye, tally, (end, at, flush_ns), &label);
    eye.borrow_mut().armed = false;
    let first = eye.borrow().first;
    let landed: Vec<(u8, u64)> = {
        let eye = eye.borrow();
        match (&eye.before, &eye.after) {
            (Some(before), Some(after)) => (site.book.versions.iter())
                .filter(|((_, body), _)| stands(after, body) && !stands(before, body))
                .map(|((n, _), version)| (*n, *version))
                .collect(),
            _ => Vec::new(),
        }
    };
    apply_end(&mut site, &mut marks, end, failing.cut.take());
    let mut window = failing.entries.clone();
    let second = then.map(|(end, at)| {
        let label = format!("seed {seed}, the second ended tenure");
        let tally = (&mut stats, &mut marks);
        let mut ran = ended(&mut site, &eye, tally, (end, at, flush_ns), &label);
        apply_end(&mut site, &mut marks, end, ran.cut.take());
        ran
    });
    let ledger = site.book.held.clone();
    let behind = honest(&mut site, &eye, &mut stats, &mut marks);
    let kept = (behind.firsts.first())
        .map(|first| first.values().filter(|version| version.is_some()).count());
    let lost = behind.firsts.first().map(|first| {
        let gone = (ledger.iter()).filter(|(n, version)| first.get(n) != Some(&Some(**version)));
        gone.count()
    });
    let tag = format!(
        "grid={} seed={seed} join={join} nth={} kind={:?} lasting={} many={} end={end:?} at={at} then={then:?}",
        grid.name, cause.nth, cause.kind, cause.lasting, cause.many
    );
    let mut breaks = Vec::new();
    if !marks.is_empty() {
        breaks.push(format!("MARKS {tag}: {marks:?}"));
    }
    if !stats.unwound.is_empty() || stats.overflow != 0 {
        let (unwound, overflow) = (&stats.unwound, stats.overflow);
        breaks.push(format!("UNWOUND {tag}: {unwound:?} overflow {overflow}"));
    }
    if behind.starts != 1 {
        breaks.push(format!("STARTS {tag}: {}", behind.starts));
    }
    for (tenure, firsts) in behind.firsts.iter().enumerate() {
        for (n, version) in &landed {
            if firsts.get(n) == Some(&Some(*version)) {
                let held = site.book.held.get(n);
                breaks.push(format!(
                    "SERVED-FAILED {tag}: honest tenure {} served object {n} at version {version}, ledger {held:?}",
                    tenure + 1
                ));
            }
        }
    }
    let between = second.as_ref().map(|ran| &ran.seen);
    let counts: Vec<usize> = (std::iter::once(&failing.seen).chain(between))
        .chain(&behind.seens)
        .map(|seen| seen.failed.len())
        .collect();
    let most = usize::try_from(cause.many).unwrap();
    if cause.lasting && counts.iter().any(|count| *count > most) {
        let (holds, judged) = (&failing.seen.holds, &failing.seen.judged);
        breaks.push(format!(
            "SECOND {tag}: failed commands a tenure {counts:?}, holds {holds:?}, judged {judged}"
        ));
    }
    let range = first.map(|(_, unit, units)| (unit, units));
    let reused: Option<Vec<usize>> = range.map(|range| {
        (behind.seens.iter())
            .map(|seen| {
                let again = seen.wrote.iter().filter(|other| meets(range, **other));
                again.count()
            })
            .collect()
    });
    let rows: Vec<&&str> = (stats.rows.keys())
        .filter(|row| **row != "handoff-due")
        .collect();
    if !rows.is_empty() {
        breaks.push(format!("ROWS {tag}: {rows:?}"));
    }
    if let Some(ran) = &second {
        window.extend(ran.entries.iter().copied());
    }
    window.extend(behind.entries.iter().take(2).flatten().copied());
    let mut joined = match window.is_empty() {
        true => Vec::new(),
        false => firing(&window),
    };
    joined.retain(|(row, _)| *row != "handoff-due");
    let judged: String = failing.seen.judged.chars().take(48).collect();
    let working = usize::try_from(behind.starts).ok();
    let after = working
        .and_then(|at| behind.seens.get(at))
        .map(|seen| &seen.holds);
    let exits = match &second {
        Some(ran) => format!("{}+{}", failing.exit, ran.exit),
        None => failing.exit.clone(),
    };
    println!(
        "EXT {tag} first={first:?} landed={landed:?} exit={exits} failed={counts:?} wrote={} toll={:?} work={:?} holds={:?} after={after:?} judged={judged} reused={reused:?} starts={} ledger={} kept={kept:?} lost={lost:?} joined={joined:?} marks={} breaks={}",
        failing.seen.wrote.len(),
        failing.toll,
        behind.work,
        failing.seen.holds,
        behind.starts,
        ledger.len(),
        marks.len(),
        breaks.len()
    );
    breaks
}

const TURNS: u64 = 30;

#[derive(Clone, Copy)]
struct Grid {
    name: &'static str,
    nths: &'static [u64],
    lastings: &'static [bool],
    manys: &'static [u64],
    flush_ns: u64,
    flights: usize,
    marks: Option<(u64, usize, u64)>,
    bounded: bool,
    thens: &'static [Option<(End, u64)>],
    every: usize,
}

const FIXED: Grid = Grid {
    name: "fixed",
    nths: &[1, 4],
    lastings: &[false, true],
    manys: &[1],
    flush_ns: 1,
    flights: 4,
    marks: Some((22, 4, 16)),
    bounded: true,
    thens: &[None],
    every: 1,
};

const CONTROL: Grid = Grid {
    name: "control",
    nths: &[u64::MAX],
    lastings: &[false],
    ..FIXED
};

const CONTROL_SLOW: Grid = Grid {
    name: "control-slow",
    flush_ns: 6_250_000,
    ..CONTROL
};

const CHAIN: Grid = Grid {
    name: "chain",
    nths: &[1],
    thens: &[
        Some((End::Stop, 5)),
        Some((End::Cut, 5)),
        Some((End::Takeover, 5)),
        Some((End::Stop, 20)),
        Some((End::Cut, 20)),
        Some((End::Takeover, 20)),
    ],
    every: 3,
    ..FIXED
};

const SLOW: Grid = Grid {
    name: "slow",
    flush_ns: 6_250_000,
    ..FIXED
};

const LATER: Grid = Grid {
    name: "later",
    nths: &[2, 8, 16],
    ..FIXED
};

const SEVERAL: Grid = Grid {
    name: "several",
    nths: &[1],
    lastings: &[true],
    manys: &[2, 3, 5, 8],
    bounded: false,
    ..FIXED
};

const ALONE: Grid = Grid {
    name: "alone",
    flights: 1,
    ..FIXED
};

const BARE: Grid = Grid {
    name: "bare",
    marks: None,
    ..FIXED
};

const SEVERAL_ALONE: Grid = Grid {
    name: "several-alone",
    flights: 1,
    ..SEVERAL
};

fn sweep(seed: u64, join: u32, kind: Kind, grid: Grid) {
    let (mut breaks, mut ran) = (Vec::new(), 0_u64);
    for end in [End::Stop, End::Cut, End::Takeover] {
        for &nth in grid.nths {
            for &lasting in grid.lastings {
                for &many in grid.manys {
                    for &then in grid.thens {
                        for at in (1..=TURNS).step_by(grid.every) {
                            let cause = Cause {
                                nth,
                                kind,
                                lasting,
                                many,
                            };
                            let found = series((seed, join), cause, (end, at), then, &grid);
                            let kept = (found.into_iter())
                                .filter(|line| grid.bounded || !line.starts_with("SECOND"));
                            breaks.extend(kept);
                            ran += 1;
                        }
                    }
                }
            }
        }
    }
    println!(
        "EXT-SWEEP grid={} seed={seed} join={join} kind={kind:?} series={ran} breaks={}",
        grid.name,
        breaks.len()
    );
    assert!(
        breaks.is_empty(),
        "{} breaks, the first: {}",
        breaks.len(),
        breaks[0]
    );
}

#[test]
fn ground_one_failed_command_then_a_stop() {
    let cause = Cause {
        nth: 1,
        kind: Kind::Status,
        lasting: true,
        many: 1,
    };
    let breaks = series((1, 0), cause, (End::Stop, 30), None, &FIXED);
    assert!(breaks.is_empty(), "{breaks:?}");
}

macro_rules! sweeps {
    ($($name:ident($seed:literal, $join:literal, $kind:ident, $grid:ident);)*) => {
        $(
            #[test]
            fn $name() {
                sweep($seed, $join, Kind::$kind, $grid);
            }
        )*
    };
}

sweeps! {
    fixed_seed_1_join_0_status(1, 0, Status, FIXED);
    fixed_seed_1_join_0_short_none(1, 0, ShortNone, FIXED);
    fixed_seed_1_join_0_short_one(1, 0, ShortOne, FIXED);
    fixed_seed_1_join_0_torn_one(1, 0, TornOne, FIXED);
    fixed_seed_1_join_0_torn_seven(1, 0, TornSeven, FIXED);
    fixed_seed_1_join_0_status_short(1, 0, StatusShort, FIXED);
    fixed_seed_1_join_16384_status(1, 16_384, Status, FIXED);
    fixed_seed_1_join_16384_short_none(1, 16_384, ShortNone, FIXED);
    fixed_seed_1_join_16384_short_one(1, 16_384, ShortOne, FIXED);
    fixed_seed_1_join_16384_torn_one(1, 16_384, TornOne, FIXED);
    fixed_seed_1_join_16384_torn_seven(1, 16_384, TornSeven, FIXED);
    fixed_seed_1_join_16384_status_short(1, 16_384, StatusShort, FIXED);
    fixed_seed_2_join_0_status(2, 0, Status, FIXED);
    fixed_seed_2_join_0_short_none(2, 0, ShortNone, FIXED);
    fixed_seed_2_join_0_short_one(2, 0, ShortOne, FIXED);
    fixed_seed_2_join_0_torn_one(2, 0, TornOne, FIXED);
    fixed_seed_2_join_0_torn_seven(2, 0, TornSeven, FIXED);
    fixed_seed_2_join_0_status_short(2, 0, StatusShort, FIXED);
    fixed_seed_2_join_16384_status(2, 16_384, Status, FIXED);
    fixed_seed_2_join_16384_short_none(2, 16_384, ShortNone, FIXED);
    fixed_seed_2_join_16384_short_one(2, 16_384, ShortOne, FIXED);
    fixed_seed_2_join_16384_torn_one(2, 16_384, TornOne, FIXED);
    fixed_seed_2_join_16384_torn_seven(2, 16_384, TornSeven, FIXED);
    fixed_seed_2_join_16384_status_short(2, 16_384, StatusShort, FIXED);
    fixed_seed_3_join_0_status(3, 0, Status, FIXED);
    fixed_seed_3_join_0_short_none(3, 0, ShortNone, FIXED);
    fixed_seed_3_join_0_short_one(3, 0, ShortOne, FIXED);
    fixed_seed_3_join_0_torn_one(3, 0, TornOne, FIXED);
    fixed_seed_3_join_0_torn_seven(3, 0, TornSeven, FIXED);
    fixed_seed_3_join_0_status_short(3, 0, StatusShort, FIXED);
    fixed_seed_3_join_16384_status(3, 16_384, Status, FIXED);
    fixed_seed_3_join_16384_short_none(3, 16_384, ShortNone, FIXED);
    fixed_seed_3_join_16384_short_one(3, 16_384, ShortOne, FIXED);
    fixed_seed_3_join_16384_torn_one(3, 16_384, TornOne, FIXED);
    fixed_seed_3_join_16384_torn_seven(3, 16_384, TornSeven, FIXED);
    fixed_seed_3_join_16384_status_short(3, 16_384, StatusShort, FIXED);
    slow_seed_1_join_0_status(1, 0, Status, SLOW);
    slow_seed_1_join_16384_status(1, 16_384, Status, SLOW);
    slow_seed_1_join_16384_torn_one(1, 16_384, TornOne, SLOW);
    later_seed_1_join_0_status(1, 0, Status, LATER);
    later_seed_1_join_16384_status(1, 16_384, Status, LATER);
    several_seed_1_join_0_status(1, 0, Status, SEVERAL);
    several_seed_1_join_16384_status(1, 16_384, Status, SEVERAL);
    slow_seed_2_join_0_status(2, 0, Status, SLOW);
    slow_seed_2_join_16384_status(2, 16_384, Status, SLOW);
    slow_seed_2_join_16384_torn_one(2, 16_384, TornOne, SLOW);
    later_seed_2_join_0_status(2, 0, Status, LATER);
    later_seed_2_join_16384_status(2, 16_384, Status, LATER);
    several_seed_2_join_0_status(2, 0, Status, SEVERAL);
    several_seed_2_join_16384_status(2, 16_384, Status, SEVERAL);
    slow_seed_3_join_0_status(3, 0, Status, SLOW);
    slow_seed_3_join_16384_status(3, 16_384, Status, SLOW);
    slow_seed_3_join_16384_torn_one(3, 16_384, TornOne, SLOW);
    later_seed_3_join_0_status(3, 0, Status, LATER);
    later_seed_3_join_16384_status(3, 16_384, Status, LATER);
    several_seed_3_join_0_status(3, 0, Status, SEVERAL);
    several_seed_3_join_16384_status(3, 16_384, Status, SEVERAL);
    alone_seed_1_join_0_status(1, 0, Status, ALONE);
    alone_seed_1_join_16384_status(1, 16_384, Status, ALONE);
    bare_seed_1_join_0_status(1, 0, Status, BARE);
    bare_seed_1_join_16384_status(1, 16_384, Status, BARE);
    several_alone_seed_1_join_0_status(1, 0, Status, SEVERAL_ALONE);
    several_alone_seed_1_join_16384_status(1, 16_384, Status, SEVERAL_ALONE);
    alone_seed_2_join_0_status(2, 0, Status, ALONE);
    alone_seed_2_join_16384_status(2, 16_384, Status, ALONE);
    bare_seed_2_join_0_status(2, 0, Status, BARE);
    bare_seed_2_join_16384_status(2, 16_384, Status, BARE);
    several_alone_seed_2_join_0_status(2, 0, Status, SEVERAL_ALONE);
    several_alone_seed_2_join_16384_status(2, 16_384, Status, SEVERAL_ALONE);
    alone_seed_3_join_0_status(3, 0, Status, ALONE);
    alone_seed_3_join_16384_status(3, 16_384, Status, ALONE);
    bare_seed_3_join_0_status(3, 0, Status, BARE);
    bare_seed_3_join_16384_status(3, 16_384, Status, BARE);
    several_alone_seed_3_join_0_status(3, 0, Status, SEVERAL_ALONE);
    several_alone_seed_3_join_16384_status(3, 16_384, Status, SEVERAL_ALONE);
    control_seed_1_join_0_status(1, 0, Status, CONTROL);
    control_seed_1_join_16384_status(1, 16_384, Status, CONTROL);
    control_slow_seed_1_join_0_status(1, 0, Status, CONTROL_SLOW);
    control_slow_seed_1_join_16384_status(1, 16_384, Status, CONTROL_SLOW);
    chain_seed_1_join_0_status(1, 0, Status, CHAIN);
    chain_seed_1_join_16384_status(1, 16_384, Status, CHAIN);
    chain_seed_1_join_16384_torn_one(1, 16_384, TornOne, CHAIN);
    control_seed_2_join_0_status(2, 0, Status, CONTROL);
    control_seed_2_join_16384_status(2, 16_384, Status, CONTROL);
    control_slow_seed_2_join_0_status(2, 0, Status, CONTROL_SLOW);
    control_slow_seed_2_join_16384_status(2, 16_384, Status, CONTROL_SLOW);
    chain_seed_2_join_0_status(2, 0, Status, CHAIN);
    chain_seed_2_join_16384_status(2, 16_384, Status, CHAIN);
    chain_seed_2_join_16384_torn_one(2, 16_384, TornOne, CHAIN);
    control_seed_3_join_0_status(3, 0, Status, CONTROL);
    control_seed_3_join_16384_status(3, 16_384, Status, CONTROL);
    control_slow_seed_3_join_0_status(3, 0, Status, CONTROL_SLOW);
    control_slow_seed_3_join_16384_status(3, 16_384, Status, CONTROL_SLOW);
    chain_seed_3_join_0_status(3, 0, Status, CHAIN);
    chain_seed_3_join_16384_status(3, 16_384, Status, CHAIN);
    chain_seed_3_join_16384_torn_one(3, 16_384, TornOne, CHAIN);
}
