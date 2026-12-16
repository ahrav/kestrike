//! The flood drives one owner's storage path above the sealed `ebs` fill and invalidation rates. Each case totals outcomes by operation and refusals by storage error. It also reports peak operations in flight, peak outstanding device commands, and the number of owner polls. Each simulated device tick completes all outstanding commands. The clock for open rows advances by [`TICK_US`] per owner poll.
//!
//! The crate runs the assertions by default. Set `OUTSIDE_FLOOD` to run the sweeps and `OUTSIDE_FLOOD_TAPE` to run the two cases that read a tape. With `OUTSIDE_FLOOD_SCENE` set, the eviction sweep runs the one scene of that name.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::rc::Rc;

use super::ops::{Class, Local, Op, Ops, Outcome, Request};
use super::owner::{Shape, Storages, open};
use super::owner_tests::Scratch;
use super::sim::Sim;
use super::timed::{Bounds, Ends, Mode, Row, Sample, run};
use crate::storage::device::sim::SimControl;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::seeded::SplitMix64;
use crate::storage::{DomainReport, IO_UNIT, Operation, Storage, VolumeWatermarks};

const SEED: u64 = 17;

/// Each poll models one device round trip using the sealed `ebs.hit-latency-p50` rounded from 347 to 350 µs.
const TICK_US: u64 = 350;

const SEALED_FILLS_PER_S: u64 = 60;

const SEALED_CONCURRENCY: u32 = 8;

mod evict;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Marks {
    pub(crate) reserve_units: u64,
    pub(crate) watermarks: VolumeWatermarks,
}

thread_local! {
    /// When `MARKS` contains a value, `Shape::plan` uses that value's `reserve_units` and `watermarks` for every storage it plans on this thread.
    pub(crate) static MARKS: Cell<Option<Marks>> = const { Cell::new(None) };
}

struct Marked;

impl Marked {
    fn set(marks: Option<Marks>) -> Self {
        MARKS.set(marks);
        Self
    }
}

impl Drop for Marked {
    fn drop(&mut self) {
        MARKS.set(None);
    }
}

fn ebs_classes() -> Vec<Class> {
    let class = |body, metadata| Class { metadata, body };
    vec![
        class(8192, 48),
        class(15743, 48),
        class(241_011, 48),
        class(8076, 0),
    ]
}

fn charged(class: &Class) -> u64 {
    ((class.staged() + 128).next_multiple_of(IO_UNIT)) as u64
}

fn shaped(classes: Vec<Class>, slots: u64, residents: u64, spare_units: u64) -> Shape {
    let mean = classes.iter().map(charged).sum::<u64>() / classes.len() as u64;
    let payload = residents * mean + spare_units * IO_UNIT as u64;
    Shape {
        bytes: (payload + (8 << 20)).next_multiple_of(1 << 20),
        keys: slots - 1,
        classes,
        concurrency: SEALED_CONCURRENCY,
        record: None,
        cpus: None,
    }
}

fn row(op: Op, (key, version): (u64, u64), class: usize, offset_us: Option<u64>) -> Row {
    let request = Request {
        op,
        key,
        version,
        class,
    };
    Row { offset_us, request }
}

fn offset(at: usize, per_s: Option<u64>) -> Option<u64> {
    per_s.map(|rate| at as u64 * 1_000_000 / rate)
}

fn rows_of(
    op: Op,
    (keys, version): (std::ops::Range<u64>, u64),
    classes: &[usize],
    per_s: Option<u64>,
) -> Vec<Row> {
    let rows = keys.enumerate();
    rows.map(|(at, key)| {
        let class = classes[key as usize % classes.len()];
        row(op, (key, version), class, offset(at, per_s))
    })
    .collect()
}

fn fills(keys: std::ops::Range<u64>, classes: &[usize], per_s: Option<u64>) -> Vec<Row> {
    rows_of(Op::Fill, (keys, 1), classes, per_s)
}

fn marks(low_units: u64, retired_units: u64) -> Option<Marks> {
    Some(Marks {
        reserve_units: 1,
        watermarks: VolumeWatermarks {
            low_units,
            min_free_slots: 16,
            retired_units,
        },
    })
}

fn asked() -> bool {
    std::env::var_os("OUTSIDE_FLOOD").is_some()
}

#[derive(Debug, Default)]
struct Tally {
    ends: BTreeMap<(&'static str, &'static str), u64>,
    acked_bytes: u64,
    waits_us: BTreeMap<&'static str, Vec<u64>>,
    most_late_us: u64,
    refused: Vec<Request>,
    longest: Option<Sample>,
    spans_us: Vec<u64>,
    span_bytes: Vec<u64>,
}

impl Tally {
    fn take(&mut self, sample: Sample) {
        *self
            .ends
            .entry((sample.op.word(), sample.outcome.word()))
            .or_default() += 1;
        self.most_late_us = (self.most_late_us).max(sample.start_us - sample.intended_us);
        let span = |sample: &Sample| sample.end_us - sample.start_us;
        self.spans_us.push(span(&sample));
        self.span_bytes.push(sample.bytes);
        if self
            .longest
            .is_none_or(|longest| span(&longest) < span(&sample))
        {
            self.longest = Some(sample);
        }
        if matches!(sample.outcome, Outcome::Acked | Outcome::Hit) {
            let waits = self.waits_us.entry(sample.op.word()).or_default();
            waits.push(sample.end_us - sample.intended_us);
            if sample.op == Op::Fill {
                self.acked_bytes += sample.bytes;
            }
        }
    }

    fn errors(&self) -> u64 {
        let errors = self
            .ends
            .iter()
            .filter(|((_, outcome), _)| *outcome == "error");
        errors.map(|(_, count)| *count).sum()
    }

    fn count(&self, op: Op, outcome: Outcome) -> u64 {
        (self.ends.get(&(op.word(), outcome.word()))).map_or(0, |count| *count)
    }

    fn wait_at(&mut self, op: Op, share: f64) -> u64 {
        let waits = self.waits_us.entry(op.word()).or_default();
        waits.sort_unstable();
        let last = waits.len().max(1) - 1;
        let at = ((waits.len() as f64 * share) as usize).min(last);
        waits.get(at).copied().unwrap_or(0)
    }

    fn waits(&mut self) -> String {
        let mut shown = Vec::new();
        for op in [Op::Fill, Op::Get, Op::Invalidate] {
            let shares = [0.5, 0.99, 1.0].map(|share| self.wait_at(op, share));
            let [p50, p99, most] = shares;
            shown.push(format!("{}:{p50}/{p99}/{most}", op.word()));
        }
        shown.join(",")
    }
}

type Flood<'t, 's, 'a> = Local<'t, 's, 'a, Sim<'a>>;

struct Watched<'t, 's, 'a> {
    ops: Flood<'t, 's, 'a>,
    control: SimControl,
    storage: &'s Storage<TestPlatform>,
    clock: Rc<Cell<u64>>,
    polls: u64,
    most_outstanding: usize,
    most_in_flight: usize,
    most_retired_units: u64,
    most_in_flight_units: u64,
    /// The fewest residents a settle read since the last `rebased`.
    least_members: usize,
    most_members: usize,
    /// The sum and the count of the resident counts the settles read since the last `rebased`.
    members_read: (u64, u64),
    /// With `Some((draws, most))`, each command completes 1 to `most` device ticks after its submit, by a seeded draw.
    jitter: Option<(SplitMix64, u64)>,
}

impl Watched<'_, '_, '_> {
    fn staggered(&mut self) {
        let Some((draws, most)) = &mut self.jitter else {
            return;
        };
        let now = self.control.now();
        for held in self.control.held() {
            if !held.moved && !held.posted {
                let ticks = 1 + draws.next_u64() % *most;
                let _ = self.control.try_delay(held.token, now + ticks);
            }
        }
        self.control.advance_to(now + 1);
    }

    fn domain(&self) -> Option<DomainReport> {
        self.storage.domain_report()
    }

    fn sampled(&mut self) {
        self.most_in_flight = self.most_in_flight.max(self.ops.in_flight());
        self.most_outstanding = self.most_outstanding.max(self.control.outstanding());
        if let Some(domain) = self.domain() {
            self.most_retired_units = self.most_retired_units.max(domain.retired_units);
            self.most_in_flight_units = self.most_in_flight_units.max(domain.in_flight_units);
            self.least_members = self.least_members.min(domain.members);
            self.most_members = self.most_members.max(domain.members);
            let (sum, count) = self.members_read;
            self.members_read = (sum + domain.members as u64, count + 1);
        }
    }

    fn rebased(&mut self) {
        (self.polls, self.most_outstanding, self.most_in_flight) = (0, 0, 0);
        (self.most_retired_units, self.most_in_flight_units) = (0, 0);
        self.least_members = usize::MAX;
        (self.most_members, self.members_read) = (0, (0, 0));
        self.ops.causes.clear();
    }

    fn causes(&self) -> String {
        let causes = self.ops.causes.iter();
        let listed: Vec<String> = causes
            .map(|(cause, count)| format!("{cause}={count}"))
            .collect();
        match listed.is_empty() {
            true => "none".to_owned(),
            false => listed.join(","),
        }
    }
}

impl Ops for Watched<'_, '_, '_> {
    fn prepare(&mut self, request: Request) {
        self.ops.prepare(request);
    }

    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        let outcome = self.ops.start(id, request);
        self.most_in_flight = self.most_in_flight.max(self.ops.in_flight());
        outcome
    }

    fn poll(&mut self) {
        self.staggered();
        self.ops.poll();
        self.polls += 1;
        self.clock.set(self.clock.get() + TICK_US);
    }

    fn failed(&self) -> Option<String> {
        self.ops.failed()
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.ops.settle(ended);
        self.sampled();
    }
}

fn with_owner<T>(
    shape: &Shape,
    marks: Option<Marks>,
    body: impl FnOnce(&mut Watched<'_, '_, '_>) -> T,
) -> T {
    let _marked = Marked::set(marks);
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, shape);
    super::owner::zero(&mut rig, scratch.path(), shape, &mut || Ok(())).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let control = rig.control().cloned().expect("an attached disk");
    let storage = tenure.volume().storage();
    let classes = shape.classes.clone();
    let ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
    let mut watched = Watched {
        ops,
        control,
        storage,
        clock: Rc::new(Cell::new(0)),
        polls: 0,
        most_outstanding: 0,
        most_in_flight: 0,
        most_retired_units: 0,
        most_in_flight_units: 0,
        least_members: usize::MAX,
        most_members: 0,
        members_read: (0, 0),
        jitter: None,
    };
    body(&mut watched)
}

fn drive(
    watched: &mut Watched<'_, '_, '_>,
    rows: &[Row],
    mode: Mode,
    slots: usize,
    phase: &'static str,
) -> (Tally, Result<u64, String>) {
    let clock = Rc::clone(&watched.clock);
    let mut read = move || Some(clock.get());
    let classes = watched.ops.classes.to_vec();
    let mut tally = Tally::default();
    let bounds = Bounds {
        concurrency: NonZeroUsize::new(slots).expect("a slot"),
        cut_us: u64::MAX,
        cut: "limit",
        phase,
        filling: false,
        ends: Ends::AtPoll,
    };
    let ended = run(
        watched,
        &mut read,
        (rows, &classes),
        mode,
        bounds,
        &mut |sample| {
            if sample.outcome == Outcome::Refused {
                let class = rows.iter().find(|row| row.request.key == sample.key);
                tally.refused.extend(class.map(|row| Request {
                    op: sample.op,
                    ..row.request
                }));
            }
            tally.take(sample);
            Ok(())
        },
    );
    (tally, ended.map_err(|cut| cut.what))
}

fn mode(watched: &Watched<'_, '_, '_>, open: bool) -> Mode {
    match open {
        true => Mode::Open {
            begin_us: watched.clock.get(),
            until_us: None,
        },
        false => Mode::Closed,
    }
}

struct Load {
    tally: Tally,
    cut: Option<String>,
    polls: u64,
    span_us: u64,
    writes: usize,
}

fn loaded(
    watched: &mut Watched<'_, '_, '_>,
    name: &str,
    rows: &[Row],
    open: bool,
    slots: usize,
) -> Load {
    watched.rebased();
    let begin_us = watched.clock.get();
    let began = std::time::Instant::now();
    let writes = watched.control.accepted(Operation::Write);
    let mode = mode(watched, open);
    let (mut tally, ended) = drive(watched, rows, mode, slots, "flood");
    let load = Load {
        cut: ended.err(),
        polls: watched.polls,
        span_us: watched.clock.get() - begin_us,
        writes: watched.control.accepted(Operation::Write) - writes,
        tally: Tally::default(),
    };
    let wall_us = began.elapsed().as_micros();
    let waits = tally.waits();
    let acked = tally.count(Op::Fill, Outcome::Acked);
    println!(
        "FLOOD case={name} rows={} slots={slots} ends={:?} acked_bytes={} polls={} span_ms={} acked_fills_per_poll={:.3} device_writes={} most_in_flight={} most_outstanding={} most_retired_units={} most_evicting_units={} waits_us_p50_p99_max={waits} most_late_us={} longest={} wall_us={wall_us} maintained={:?} causes={} cut={:?}",
        rows.len(),
        tally.ends,
        tally.acked_bytes,
        load.polls,
        load.span_us / 1000,
        acked as f64 / load.polls.max(1) as f64,
        load.writes,
        watched.most_in_flight,
        watched.most_outstanding,
        watched.most_retired_units,
        watched.most_in_flight_units,
        tally.most_late_us,
        tally.longest.map_or(String::new(), |longest| format!(
            "{}:key{}:bytes{}:start{}:end{}",
            longest.op.word(),
            longest.key,
            longest.bytes,
            longest.start_us - begin_us,
            longest.end_us - begin_us
        )),
        watched.ops.maintained,
        watched.causes(),
        load.cut,
    );
    if let Some(domain) = watched.domain() {
        println!(
            "FLOOD case={name} domain free_units={} placeable_units={} claimable_units={} retired_units={} retired_limit={} evicting_units={} members={} free_slots={} low_units={} longest_run={} totals={:?}",
            domain.free_units,
            domain.placeable_units,
            domain.claimable_units,
            domain.retired_units,
            domain.retired_limit,
            domain.in_flight_units,
            domain.members,
            domain.free_slots,
            domain.low_units,
            domain.longest_run,
            watched.storage.maintain_totals(),
        );
    }
    Load { tally, ..load }
}

/// The sweep offers fills of fresh keys at the sealed rate and at 10, 100, 1,000 and 10,000 times it, with the loop's slots at the sealed concurrency and at 512.
#[test]
fn outside_flood_sweeps_the_fill_rate_on_a_volume_with_room() {
    if !asked() {
        return;
    }
    const ROWS: u64 = 2000;
    for (name, classes, order) in [
        ("small", vec![ebs_classes()[0]], vec![0usize]),
        ("ebs", ebs_classes(), vec![0, 1, 2, 3]),
    ] {
        let steps: Vec<(u64, usize)> = [1u64, 10, 100, 1000, 10_000]
            .into_iter()
            .flat_map(|times| [(times, SEALED_CONCURRENCY as usize), (times, 512)])
            .collect();
        let keys = ROWS * steps.len() as u64;
        let shape = shaped(classes, keys + 1, keys, 4096);
        with_owner(&shape, None, |watched| {
            for (step, (times, slots)) in steps.iter().enumerate() {
                let first = step as u64 * ROWS;
                let rate = SEALED_FILLS_PER_S * times;
                let rows = fills(first..first + ROWS, &order, Some(rate));
                let name = format!("rate-{name}-x{times}");
                loaded(watched, &name, &rows, true, *slots);
            }
        });
    }
}

const GENEROUS: usize = 1 << 20;

fn churned(
    name: &str,
    (marked, work): (Option<Marks>, Option<usize>),
    (residents, resident_classes): (u64, &[usize]),
    (churn, churn_classes, times): (u64, &[usize], &[u64]),
) {
    let classes = ebs_classes();
    let held: u64 = (0..residents)
        .map(|key| charged(&classes[resident_classes[key as usize % resident_classes.len()]]))
        .sum();
    let mean = classes.iter().map(charged).sum::<u64>() / classes.len() as u64;
    let slots = residents + churn * times.len() as u64 + 64;
    let shape = shaped(classes, slots, held / mean, 64);
    with_owner(&shape, marked, |watched| {
        watched.ops.maintain_work = match work {
            Some(0) => watched.storage.maintain_minimum(),
            Some(work) => work,
            None => 0,
        };
        let load = fills(0..residents, resident_classes, None);
        loaded(watched, &format!("{name}-load"), &load, false, 8);
        let mut first = residents;
        for times in times {
            let rate = SEALED_FILLS_PER_S * times;
            let rows = fills(first..first + churn, churn_classes, Some(rate));
            loaded(watched, &format!("{name}-churn-x{times}"), &rows, true, 512);
            first += churn;
        }
    });
}

/// A full volume takes fills of fresh keys: under the cell's composition, and under watermarks with one maintenance call a poll funded at the storage's minimum and at 2^20 steps.
#[test]
fn outside_flood_churns_a_full_volume() {
    if !asked() {
        return;
    }
    let mixed = [0usize, 1, 2, 3];
    let watermarks = marks(1024, 256);
    churned(
        "full-cell",
        (None, None),
        (2000, &mixed),
        (1000, &mixed, &[1, 10]),
    );
    churned(
        "full-kept",
        (watermarks, Some(GENEROUS)),
        (2000, &mixed),
        (1000, &mixed, &[1, 10, 100]),
    );
    churned(
        "full-kept-min",
        (watermarks, Some(0)),
        (2000, &mixed),
        (1000, &mixed, &[1, 10, 100]),
    );
    churned(
        "full-small-large",
        (watermarks, Some(GENEROUS)),
        (8000, &[0]),
        (500, &[2], &[1, 10, 100]),
    );
    churned(
        "full-small-large-min",
        (watermarks, Some(0)),
        (8000, &[0]),
        (500, &[2], &[1, 10]),
    );
}

/// An invalidation of every resident at 512 slots, gets behind it, a refill at version 2, then invalidations, refills and gets together at 1 and 100 times the sealed fill rate.
#[test]
fn outside_flood_invalidates_every_resident_and_refills() {
    if !asked() {
        return;
    }
    let mixed = [0usize, 1, 2, 3];
    const RESIDENTS: u64 = 2000;
    for (name, marked, work) in [
        ("storm-cell", None, 0),
        ("storm-kept", marks(1024, 256), GENEROUS),
    ] {
        let shape = shaped(ebs_classes(), RESIDENTS + 64, RESIDENTS, 2048);
        with_owner(&shape, marked, |watched| {
            watched.ops.maintain_work = work;
            let load = fills(0..RESIDENTS, &mixed, None);
            loaded(watched, &format!("{name}-load"), &load, false, 8);
            let storm = rows_of(Op::Invalidate, (0..RESIDENTS, 1), &mixed, None);
            loaded(watched, &format!("{name}-invalidate"), &storm, false, 512);
            let gets = rows_of(Op::Get, (0..RESIDENTS, 1), &mixed, None);
            loaded(
                watched,
                &format!("{name}-gets-behind-storm"),
                &gets,
                false,
                8,
            );
            let refill = rows_of(Op::Fill, (0..RESIDENTS, 2), &mixed, None);
            loaded(watched, &format!("{name}-refill"), &refill, false, 8);
            loaded(
                watched,
                &format!("{name}-gets-behind-refill"),
                &gets,
                false,
                8,
            );
            for times in [1u64, 100] {
                let rate = Some(SEALED_FILLS_PER_S * times);
                let version = 2 + times;
                let mut rows = Vec::new();
                for at in 0..RESIDENTS as usize {
                    let key = at as u64;
                    let class = mixed[at % mixed.len()];
                    rows.push(row(Op::Invalidate, (key, 1), class, offset(2 * at, rate)));
                    rows.push(row(
                        Op::Fill,
                        (key, version),
                        class,
                        offset(2 * at + 1, rate),
                    ));
                    let read = (key + RESIDENTS / 2) % RESIDENTS;
                    let class = mixed[read as usize % mixed.len()];
                    rows.push(row(Op::Get, (read, 1), class, offset(2 * at + 1, rate)));
                }
                loaded(watched, &format!("{name}-mixed-x{times}"), &rows, true, 512);
            }
        });
    }
}

/// Hits at the sealed 1,200 requests a second, alone and beside fills of fresh keys at the sealed fill rate, 10 times it and 100 times it.
#[test]
fn outside_flood_reads_hits_beside_a_fill_flood() {
    if !asked() {
        return;
    }
    const RESIDENTS: u64 = 2000;
    const GETS: usize = 2000;
    const REQUESTS_PER_S: u64 = 1200;
    let mixed = [0usize, 1, 2, 3];
    let shape = shaped(ebs_classes(), RESIDENTS + 11_200, RESIDENTS + 6000, 4096);
    with_owner(&shape, None, |watched| {
        let load = fills(0..RESIDENTS, &mixed, None);
        loaded(watched, "hits-load", &load, false, 8);
        let gets = || -> Vec<Row> {
            let rows = (0..GETS).map(|at| {
                let key = (at as u64 * 7919) % RESIDENTS;
                let class = mixed[key as usize % mixed.len()];
                row(Op::Get, (key, 1), class, offset(at, Some(REQUESTS_PER_S)))
            });
            rows.collect()
        };
        loaded(watched, "hits-alone", &gets(), true, 8);
        let mut first = RESIDENTS;
        for times in [1u64, 10, 100] {
            let rate = SEALED_FILLS_PER_S * times;
            let count = rate * GETS as u64 / REQUESTS_PER_S;
            let mut rows = gets();
            rows.extend(fills(first..first + count, &mixed, Some(rate)));
            rows.sort_by_key(|row| row.offset_us);
            loaded(
                watched,
                &format!("hits-beside-fills-x{times}"),
                &rows,
                true,
                512,
            );
            first += count;
        }
    });
}

fn one(watched: &mut Watched<'_, '_, '_>, id: u64, request: Request) -> Outcome {
    let mut ended = Vec::new();
    ended.extend(watched.start(id, request).map(|outcome| (id, outcome)));
    let mut rounds = 0;
    while ended.is_empty() {
        rounds += 1;
        assert!(rounds < 65_536, "{request:?}");
        watched.poll();
        watched.settle(&mut ended);
    }
    ended[0].1
}

#[test]
fn a_fill_flood_past_the_fill_table_is_refused_by_the_table_and_every_refused_key_then_fills() {
    const KEYS: u64 = 512;
    let shape = shaped(vec![ebs_classes()[0]], KEYS + 1, KEYS, 256);
    with_owner(&shape, None, |watched| {
        let flood = fills(0..KEYS, &[0], None);
        let load = loaded(watched, "assert-flood", &flood, false, KEYS as usize);
        let acked = load.tally.count(Op::Fill, Outcome::Acked);
        let refused = load.tally.count(Op::Fill, Outcome::Refused);
        assert_eq!(load.cut, None);
        assert_eq!(load.tally.errors(), 0);
        assert_eq!(acked + refused, KEYS);
        assert!(acked >= u64::from(SEALED_CONCURRENCY), "{acked} acked");
        assert!(refused > 0, "the flood stayed inside the fill table");
        let causes: Vec<&str> = watched.ops.causes.keys().map(String::as_str).collect();
        assert_eq!(causes, ["fill.begin:FillSlotsFull"]);
        assert!(watched.most_in_flight <= SEALED_CONCURRENCY as usize);
        assert!(watched.most_outstanding <= usize::from(super::shape::TABLE_DEPTH));
        let again: Vec<Row> = (load.tally.refused.iter())
            .map(|request| Row {
                offset_us: None,
                request: *request,
            })
            .collect();
        let refill = loaded(watched, "assert-flood-refill", &again, false, 8);
        assert_eq!(refill.tally.count(Op::Fill, Outcome::Acked), refused);
        let gets = rows_of(Op::Get, (0..KEYS, 1), &[0], None);
        let read = loaded(watched, "assert-flood-gets", &gets, false, 8);
        assert_eq!(read.tally.count(Op::Get, Outcome::Hit), KEYS);
    });
}

#[test]
fn an_invalidation_flood_ends_every_resident_and_a_refill_serves_the_new_version() {
    const KEYS: u64 = 256;
    let mixed = [0usize, 1, 2, 3];
    let shape = shaped(ebs_classes(), KEYS + 1, KEYS, 2048);
    with_owner(&shape, None, |watched| {
        let load = loaded(
            watched,
            "assert-storm-load",
            &fills(0..KEYS, &mixed, None),
            false,
            8,
        );
        assert_eq!(load.tally.count(Op::Fill, Outcome::Acked), KEYS);
        let storm = rows_of(Op::Invalidate, (0..KEYS, 1), &mixed, None);
        let ended = loaded(watched, "assert-storm", &storm, false, 512);
        assert_eq!(ended.cut, None);
        assert_eq!(ended.tally.count(Op::Invalidate, Outcome::Acked), KEYS);
        assert_eq!(watched.ops.in_flight(), 0);
        let get =
            |key: u64| row(Op::Get, (key, 1), mixed[key as usize % mixed.len()], None).request;
        for key in 0..KEYS {
            assert_eq!(
                watched.start(key, get(key)),
                Some(Outcome::Miss),
                "key {key}"
            );
        }
        let refill = rows_of(Op::Fill, (0..KEYS, 2), &mixed, None);
        let refilled = loaded(watched, "assert-storm-refill", &refill, false, 8);
        assert_eq!(refilled.tally.count(Op::Fill, Outcome::Acked), KEYS);
        watched.ops.keep_hits = true;
        for key in 0..KEYS {
            assert_eq!(one(watched, key, get(key)), Outcome::Hit, "key {key}");
            let verified = watched.ops.verified.take().expect("a verified read");
            assert_eq!(verified.version, 2, "key {key}");
        }
    });
}

struct Spans {
    polls: u64,
    most: u64,
    past_64: usize,
    past_512: usize,
}

fn closed_load(
    name: &str,
    (fills_of, mixed, slots): (u64, &[usize], usize),
    order: (bool, u64),
) -> Spans {
    let rows = fills(0..fills_of, mixed, None);
    let named = format!("{name} classes={mixed:?}");
    closed_rows(&named, &rows, slots, order)
}

fn shape_for(rows: &[Row]) -> Shape {
    let classes = ebs_classes();
    let held: u64 = (rows.iter())
        .map(|row| charged(&classes[row.request.class]))
        .sum();
    let mean = classes.iter().map(charged).sum::<u64>() / classes.len() as u64;
    shaped(classes, rows.len() as u64 + 1, held / mean + 1, 4096)
}

fn closed_rows(name: &str, rows: &[Row], slots: usize, (keep_order, jitter): (bool, u64)) -> Spans {
    let fills_of = rows.len() as u64;
    let shape = shape_for(rows);
    with_owner(&shape, None, |watched| {
        watched.ops.keep_order = keep_order;
        watched.jitter = (jitter > 1).then(|| (SplitMix64::new(SEED), jitter));
        let load = loaded(watched, name, rows, false, slots);
        assert_eq!(load.tally.count(Op::Fill, Outcome::Acked), fills_of);
        let polls = |span_us: &u64| span_us / TICK_US;
        let past = |bound: u64| {
            let spans = load.tally.spans_us.iter();
            spans.filter(|span_us| polls(span_us) > bound).count()
        };
        let spans = Spans {
            polls: load.polls,
            most: load.tally.spans_us.iter().map(polls).max().unwrap_or(0),
            past_64: past(64),
            past_512: past(512),
        };
        println!(
            "FLOOD case={name} keep_order={keep_order} most_command_ticks={jitter} fills={fills_of} slots={slots} load_polls={} longest_fill_polls={} fills_past_64_polls={} fills_past_512_polls={} table_full_waits={}",
            spans.polls, spans.most, spans.past_64, spans.past_512, watched.ops.waits
        );
        spans
    })
}

#[test]
fn a_closed_load_that_keeps_its_fills_in_start_order_ends_every_fill_within_64_polls() {
    let sealed = (2000, &[0usize, 1, 2, 3][..], SEALED_CONCURRENCY as usize);
    let spans = closed_load("order-kept", sealed, (true, 1));
    assert!(spans.most <= 64, "{} polls", spans.most);
}

/// Closed loads in both orders of the pending fills: the four `ebs` classes at 8, 6 and 4 slots, class subsets at 8 slots, and uneven command times.
#[test]
fn outside_flood_times_each_fill_of_a_closed_load_in_both_orders() {
    if !asked() {
        return;
    }
    let sealed = SEALED_CONCURRENCY as usize;
    let ebs = &[0usize, 1, 2, 3][..];
    let loads = [
        (2000, ebs, sealed),
        (20_000, ebs, sealed),
        (2000, ebs, 4),
        (2000, ebs, 6),
        (2000, &[0usize, 1, 3][..], sealed),
        (2000, &[2usize][..], sealed),
    ];
    for load in loads {
        for keep_order in [false, true] {
            closed_load("order", load, (keep_order, 1));
        }
    }
    for jitter in [2, 3, 8] {
        for fills_of in [2000, 20_000] {
            for keep_order in [false, true] {
                closed_load(
                    "order-jitter",
                    (fills_of, ebs, sealed),
                    (keep_order, jitter),
                );
            }
        }
    }
}

/// `OUTSIDE_FLOOD_TAPE` names a tape that `measure-tape` wrote; the case runs the first rows of its load section at the sealed concurrency.
#[test]
fn outside_flood_times_the_fills_of_a_tapes_load_in_both_orders() {
    let Some(path) = std::env::var_os("OUTSIDE_FLOOD_TAPE") else {
        return;
    };
    let text = std::fs::read_to_string(&path).expect("the tape's text");
    let tape = super::tape::Tape::parse(&text).expect("a tape");
    let seed = tape.header().seed;
    for rows_of in [2000usize, 20_000, 100_000] {
        let rows = &tape.load()[..rows_of];
        for order in [(false, 1), (true, 1), (false, 3), (true, 3)] {
            let name = format!("tape-load seed={seed}");
            closed_rows(&name, rows, SEALED_CONCURRENCY as usize, order);
        }
    }
}

/// `OUTSIDE_FLOOD_TAPE` names a tape that `measure-tape` wrote; the case fills the first rows of its load section and runs the first rows of its saturation section, each key folded onto those residents, in a closed loop.
#[test]
fn outside_flood_times_the_gets_of_a_tapes_saturation() {
    const RESIDENTS: usize = 20_000;
    const GETS: usize = 60_000;
    const LARGE: u64 = 241_011;
    let Some(path) = std::env::var_os("OUTSIDE_FLOOD_TAPE") else {
        return;
    };
    let text = std::fs::read_to_string(&path).expect("the tape's text");
    let tape = super::tape::Tape::parse(&text).expect("a tape");
    let load = &tape.load()[..RESIDENTS];
    let folded = tape.saturation()[..GETS].iter().map(|taped| {
        let key = taped.request.key % RESIDENTS as u64;
        row(Op::Get, (key, 1), load[key as usize].request.class, None)
    });
    let gets: Vec<Row> = folded.collect();
    for (slots, jitter) in [(8usize, 1u64), (8, 3), (64, 1), (64, 3)] {
        with_owner(&shape_for(load), None, |watched| {
            watched.jitter = (jitter > 1).then(|| (SplitMix64::new(SEED), jitter));
            let filled = loaded(watched, "saturation-load", load, false, 8);
            assert_eq!(
                filled.tally.count(Op::Fill, Outcome::Acked),
                RESIDENTS as u64
            );
            let read = loaded(watched, "saturation-gets", &gets, false, slots);
            let spans = read.tally.spans_us.iter().zip(&read.tally.span_bytes);
            let polls: Vec<(bool, u64)> = spans
                .map(|(span_us, bytes)| (*bytes == LARGE, span_us / TICK_US))
                .collect();
            let longest = |large: bool| {
                let of = polls.iter().filter(|(is, _)| *is == large);
                of.map(|(_, polls)| *polls).max().unwrap_or(0)
            };
            let past = |bound: u64| polls.iter().filter(|(_, polls)| *polls > bound).count();
            println!(
                "FLOOD case=saturation seed={} slots={slots} most_command_ticks={jitter} gets={GETS} hits={} refused={} polls={} longest_large_get_polls={} longest_other_get_polls={} gets_past_64_polls={} gets_past_512_polls={} most_in_flight={} most_outstanding={} causes={}",
                tape.header().seed,
                read.tally.count(Op::Get, Outcome::Hit),
                read.tally.count(Op::Get, Outcome::Refused),
                read.polls,
                longest(true),
                longest(false),
                past(64),
                past(512),
                watched.most_in_flight,
                watched.most_outstanding,
                watched.causes(),
            );
        });
    }
}
