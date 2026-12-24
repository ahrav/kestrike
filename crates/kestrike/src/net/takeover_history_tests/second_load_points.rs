use super::*;
use std::collections::{BTreeMap, BTreeSet};

const QUIET: u64 = 400;
const SHARDS: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Script {
    LostKey,
    UnitTaken,
    Removed,
    Kept,
    Refill,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Failed,
    Short,
    Lying,
    Other,
    Unlike,
}

const KINDS: [Kind; 4] = [Kind::Failed, Kind::Short, Kind::Lying, Kind::Other];

#[derive(Clone, Default, Debug, PartialEq, Eq)]
struct Told {
    acked: Vec<u8>,
    held: Vec<u8>,
    filled: Vec<(u8, u64, usize, u64)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Sig {
    reads: usize,
    writes: usize,
    pending: usize,
    waiting: usize,
    store: usize,
    told: (usize, usize, usize),
}

struct Clock<'w> {
    left: u64,
    ran: u64,
    survey: bool,
    sigs: Vec<Sig>,
    marks: Vec<u64>,
    duties: Option<Box<StageDuties<'w>>>,
    exited: Option<String>,
    pending: Vec<(u8, u64)>,
    acked: Vec<(u8, u64)>,
}

type StageDuties<'w> =
    crate::host::Duties<'w, Shared, crate::storage::store::sim::MemLog, TestPlatform>;

fn duties_of<'w>(world: &World, serving: &Serving<'w>, host: Host) -> StageDuties<'w> {
    use crate::host::duties::Periods;
    use crate::host::duties::capture_tests::policy_bounded;
    let view_us = 256 * ROUND_US;
    let periods = Periods::new(&world.bounds, view_us, view_us, (1, ROUND_US));
    let ceiling_ns = (serving.time() + 12 * ROUND_US) * 1_000;
    capturing_duties(
        serving,
        host,
        store_client(&world.records),
        (
            periods.expect("premise: periods the world's bounds admit"),
            policy_bounded(ceiling_ns, 1 << 12),
        ),
    )
}

fn waiting(serving: &Serving<'_>) -> Vec<CommandToken> {
    (serving.control.held().iter())
        .filter(|command| {
            command.operation == Operation::Write && !command.moved && !command.posted
        })
        .map(|command| command.token)
        .collect()
}

fn sig(world: &World, serving: &Serving<'_>, told: &Told) -> Sig {
    let store = world.records.0.borrow();
    let versions = store.keys().map(|key| store.versions(key).len()).sum();
    Sig {
        reads: serving.control.accepted(Operation::Read),
        writes: serving.control.accepted(Operation::Write),
        pending: serving.control.pending(),
        waiting: waiting(serving).len(),
        store: versions,
        told: (told.acked.len(), told.held.len(), told.filled.len()),
    }
}

impl<'w> Clock<'w> {
    fn step(&mut self, world: &World, serving: &mut Serving<'w>, told: &Told) -> Option<u64> {
        if self.left == 0 {
            return None;
        }
        if self.survey {
            self.sigs.push(sig(world, serving, told));
        }
        self.left -= 1;
        self.ran += 1;
        let now = serving.step();
        if let Some(duties) = &mut self.duties {
            let exit = duties.turn(&mut serving.owner, now);
            for (key, _) in duties.acknowledged() {
                let acked = &mut self.acked;
                self.pending.retain(|&(n, last)| {
                    let other = object_key(n) != *key;
                    if !other {
                        acked.push((n, last));
                    }
                    other
                });
            }
            if let Some(exit) = exit {
                (self.exited, self.left) = (Some(format!("{exit:?}")), 0);
            }
        }
        Some(now)
    }
}

fn fill<'w>(
    world: &mut World,
    serving: &mut Serving<'w>,
    clock: &mut Clock<'w>,
    told: &mut Told,
    (n, version, label): (u8, u64, Label),
) -> Option<bool> {
    let key = object_key(n);
    let (metadata, body) = (METADATA as usize, BODY as usize);
    let version = CacheVersion(version);
    let reserve = std::panic::AssertUnwindSafe(|| {
        crate::storage::owner_fixture::reserve_at(serving.storage, &key, version, metadata, body)
    });
    let Ok(Ok(mut fill)) = std::panic::catch_unwind(reserve) else {
        return Some(false);
    };
    let payload = content(n, label);
    let mut taken = 0;
    for _ in 0..400 {
        if serving.owner.fill_progress(&fill).is_ready() {
            break;
        }
        let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        let rest = &payload[taken..];
        if !rest.is_empty()
            && let Ok(received) = serving.owner.receive_fill(&mut fill, rest, &mut budget)
        {
            taken += received;
        }
        if clock.step(world, serving, told).is_none() {
            std::mem::forget(fill);
            return None;
        }
    }
    if !serving.owner.fill_progress(&fill).is_ready() {
        return Some(false);
    }
    let mut budget = WorkBudget::new(1024);
    if (serving.owner.publish_fill(fill, u64::MAX, 2, &mut budget)).is_err() {
        return Some(false);
    }
    let tenure = Some(serving.tenure);
    world.events.push(Event::Publish { n, label, tenure });
    world.members.borrow_mut().set(serving.tenure, n, true);
    let fingerprint = serving
        .storage
        .fingerprint_of(&key)
        .expect("premise: the key routes")
        .2;
    let mut facts = Vec::new();
    (serving.storage.slot_facts_into(&mut facts)).expect("premise: a live pool");
    let slot = (facts.iter()).position(|fact| fact.resident && fact.fingerprint == fingerprint);
    let slot = slot.expect("premise: the fill is resident");
    let unit = facts[slot].device_unit;
    let later = (label != first(n)).then_some((label, unit as u32));
    match world.objects.iter_mut().find(|object| object.n == n) {
        Some(object) => object.later = later.or(object.later),
        None => world.objects.push(Object {
            n,
            units: None,
            later,
        }),
    }
    told.filled.push((n, label.0, slot, unit));
    Some(true)
}

fn cover<'w>(
    world: &mut World,
    serving: &mut Serving<'w>,
    clock: &mut Clock<'w>,
    told: &mut Told,
    n: u8,
) -> Option<bool> {
    let mut client = store_client(&world.records);
    let key = object_key(n);
    let mut acknowledged = Vec::new();
    for _ in 0..64 {
        let now = clock.step(world, serving, told)?;
        let covered = (serving.owner).cover_pending(&mut client, &mut acknowledged, now);
        if covered.is_err() {
            return Some(false);
        }
        if acknowledged.iter().any(|(of, _)| *of == key) {
            let tenure = Some(serving.tenure);
            world.events.push(Event::Invalidate { n, tenure });
            told.acked.push(n);
            return Some(true);
        }
    }
    Some(false)
}

fn quiet<'w>(
    world: &World,
    serving: &mut Serving<'w>,
    clock: &mut Clock<'w>,
    told: &Told,
) -> Option<()> {
    for _ in 0..QUIET {
        clock.step(world, serving, told)?;
    }
    assert_eq!(
        serving.control.outstanding(),
        0,
        "premise: C's medium is quiet"
    );
    clock.marks.push(clock.ran);
    Some(())
}

fn held(serving: &mut Serving<'_>, told: &mut Told, n: u8, last: u64) -> bool {
    let removed = hold_to(serving, n, last);
    told.held.push(n);
    removed.unwrap_or_else(|refused| {
        panic!("premise: C holds the INVALIDATE of object {n}: {refused}")
    })
}

fn run<'w>(
    world: &mut World,
    serving: &mut Serving<'w>,
    clock: &mut Clock<'w>,
    told: &mut Told,
    (script, lost, cut): (Script, &[u8], &[u8]),
) -> Option<()> {
    let key = lost[0];
    let (filled, version) = match script {
        Script::LostKey => (None, 0),
        Script::Refill => (Some((key, relabelled(key, 1))), 1),
        Script::UnitTaken | Script::Removed | Script::Kept => (Some((FILLED, first(FILLED))), 0),
    };
    let mut asked = key;
    if let Some((n, label)) = filled {
        let published = fill(world, serving, clock, told, (n, version, label))?;
        assert!(published, "premise: C publishes the fill of object {n}");
        let unit = told.filled[0].3;
        let taken = lost
            .iter()
            .copied()
            .find(|&of| u64::from(world.units(of).1) == unit);
        asked = taken.expect("premise: the fill took the payload unit of a lost object");
        serving.capture_pass();
        quiet(world, serving, clock, told)?;
    }
    let invalidated = match script {
        Script::LostKey | Script::Refill => key,
        Script::UnitTaken => asked,
        Script::Removed => FILLED,
        Script::Kept => {
            (cut.iter().copied().find(|n| !lost.contains(n))).expect("premise: an installed object")
        }
    };
    held(serving, told, invalidated, version);
    let acknowledged = cover(world, serving, clock, told, invalidated)?;
    assert!(
        acknowledged,
        "premise: C acknowledges the INVALIDATE of object {invalidated}"
    );
    serving.capture_pass();
    quiet(world, serving, clock, told)
}

struct Ended {
    told: Told,
    lost: Vec<u8>,
    cut: Vec<u8>,
    sigs: Vec<Sig>,
    marks: Vec<u64>,
    whole: bool,
    ran: u64,
    wrote: Vec<(u64, u64)>,
    waited: usize,
    landed: usize,
}

fn first_tenure(world: &mut World, script: Script, limit: Option<u64>, mask: u32) -> Ended {
    let faulted = row_unit(world.a.named, 0);
    let grounds = Grounds::over(storage(1));
    let pools = Pools::new(&grounds);
    let mut serving = attached_under_a_corrupt_read(world, (&grounds, &pools), faulted);
    let outcome = activate(world, &mut serving, Source::Named);
    let report = serving.owner.recovery_report().warm;
    assert!(
        outcome == MetadataOutcome::Open && (report.failed_units, report.unread_units) == (1, 0),
        "premise: C's load opens with the faulted unit alone failed: {outcome:?}, {report:?}"
    );
    let cut: Vec<u8> = world.objects.iter().map(|object| object.n).collect();
    let lost: Vec<u8> = world.rows_on(faulted).map(|object| object.n).collect();
    let bounds = SuffixBounds {
        step: RESERVED,
        ..suffix_bounds()
    };
    let opened = serving.open_suffix_under(&world.records, bounds);
    assert!(opened, "premise: C's suffix opens");
    let mut clock = Clock {
        left: limit.unwrap_or(u64::MAX),
        ran: 0,
        survey: limit.is_none(),
        sigs: Vec::new(),
        marks: Vec::new(),
        duties: None,
        exited: None,
        pending: Vec::new(),
        acked: Vec::new(),
    };
    let mut told = Told::default();
    let whole = run(
        world,
        &mut serving,
        &mut clock,
        &mut told,
        (script, &lost, &cut),
    )
    .is_some();
    if clock.survey {
        clock.sigs.push(sig(world, &serving, &told));
    }
    let capture = serving.control.capture();
    assert!(
        !capture.overflow,
        "premise: C's device capture holds every command"
    );
    let wrote = (capture.events.iter())
        .filter_map(|event| match *event {
            Captured::Submitted {
                operation: Operation::Write,
                device,
                ..
            } => Some((device.start(), device.end())),
            _ => None,
        })
        .collect();
    let waits = waiting(&serving);
    let mut landed = 0;
    for (at, token) in waits.iter().enumerate() {
        if mask & (1 << at) != 0 {
            serving.control.execute(*token);
            landed += 1;
        }
    }
    Ended {
        told,
        lost,
        cut,
        sigs: clock.sigs,
        marks: clock.marks,
        whole,
        ran: clock.ran,
        wrote,
        waited: waits.len(),
        landed,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Got {
    Hit(u64),
    Cut(u64),
    Foreign,
    Missing,
    Unreadable,
    Other,
}

fn got(n: u8, labels: &[Label], outcome: Fetched, bytes: &[u8]) -> Got {
    let whole = labels.iter().find(|&&label| content(n, label) == bytes);
    let begun = (labels.iter()).find(|&&label| content(n, label).starts_with(bytes));
    match outcome {
        Fetched::Complete => whole.map_or(Got::Foreign, |label| Got::Hit(label.0)),
        _ if !bytes.is_empty() => begun.map_or(Got::Foreign, |label| Got::Cut(label.0)),
        Fetched::Missing => Got::Missing,
        Fetched::Failed(Status::IntegrityError) => Got::Unreadable,
        _ => Got::Other,
    }
}

struct Load {
    outcome: MetadataOutcome,
    clean: bool,
    wrote: usize,
    owners: bool,
    excused: bool,
    report: String,
    got: Vec<(u8, Got)>,
}

fn look(
    world: &mut World,
    serving: &mut Serving<'_>,
    outcome: MetadataOutcome,
    known: &[(u8, Vec<Label>)],
) -> Load {
    let report = serving.owner.recovery_report().warm;
    let mut load = Load {
        outcome,
        clean: (report.failed_units, report.unread_units) == (0, 0),
        wrote: serving.control.accepted(Operation::Write),
        owners: true,
        excused: false,
        report: format!("{report:?}"),
        got: Vec::new(),
    };
    if outcome != MetadataOutcome::Open {
        return load;
    }
    let mut facts = Vec::new();
    (serving.storage.slot_facts_into(&mut facts)).expect("premise: a live pool");
    let mut units: Vec<(u64, u32)> = (facts.iter().filter(|fact| fact.resident))
        .map(|fact| (fact.device_unit, fact.len_units))
        .collect();
    units.sort_unstable();
    let apart = (units.windows(2)).all(|pair| pair[0].0 + u64::from(pair[0].1) <= pair[1].0);
    let held = |&(unit, len): &(u64, u32)| {
        let pooled = unit.checked_sub(PREFIX);
        pooled.is_some_and(|at| !units_free(serving.storage, (at, len)))
    };
    let kept = units.iter().all(held);
    load.owners = apart && kept;
    for (n, labels) in known {
        let mut get = serving.ask(*n, labels);
        let ended = serving.finish(world, &mut get);
        load.got
            .push((*n, got(*n, labels, ended.outcome, &get.bytes)));
    }
    load
}

#[derive(Default)]
struct Arming {
    seen: BTreeSet<u64>,
    reads: usize,
    fired: bool,
    again: Option<(u64, u64)>,
}

fn arm(serving: &Serving<'_>, arming: &mut Arming, plant: Option<(usize, Kind)>) {
    arm_under(serving, arming, plant, None);
}

fn arm_under(
    serving: &Serving<'_>,
    arming: &mut Arming,
    plant: Option<(usize, Kind)>,
    twice: Option<u32>,
) {
    let ready = serving.control.ready(Stage::Execute);
    let candidates = serving.control.candidates(Stage::Execute);
    for (token, candidate) in ready.into_iter().zip(candidates) {
        let bytes = candidate.0;
        let ordinal = u64::from_be_bytes(bytes[2..10].try_into().expect("eight bytes"));
        if bytes[10] != 0 || !arming.seen.insert(ordinal) {
            continue;
        }
        let at = arming.reads;
        arming.reads += 1;
        if twice.is_some_and(|unit| reads_unit(&candidate, unit)) {
            arming.fired |= serving
                .control
                .try_fault(token, Fault::CorruptSuccess)
                .is_ok();
            continue;
        }
        let len = u64::from(u16::from_be_bytes([bytes[11], bytes[12]])) * 512;
        let start =
            u64::from(u32::from_be_bytes([0, bytes[13], bytes[14], bytes[15]])) * IO_UNIT as u64;
        let source = if start >= len {
            start - len
        } else {
            start + len
        };
        if arming.again == Some((start, len)) {
            let other = Fault::MisdirectedRead { source };
            if serving.control.try_fault(token, other).is_err() {
                serving.control.fault(token, Fault::Short { units: 0 });
            }
            continue;
        }
        let Some((target, kind)) = plant else {
            continue;
        };
        if at != target {
            continue;
        }
        let fault = match kind {
            Kind::Failed => Fault::Status(DeviceStatus::Kernel(-5)),
            Kind::Short => Fault::Short { units: 0 },
            Kind::Lying | Kind::Unlike => Fault::CorruptSuccess,
            Kind::Other => Fault::MisdirectedRead { source },
        };
        if kind == Kind::Unlike {
            arming.again = Some((start, len));
        }
        arming.fired = true;
        if serving.control.try_fault(token, fault).is_err() {
            serving.control.fault(token, Fault::CorruptSuccess);
        }
    }
}

struct Shown {
    ended: Ended,
    expected: BTreeSet<u8>,
    d: Load,
    e: Option<Load>,
    reads: usize,
}

fn series(script: Script, limit: Option<u64>, mask: u32, plant: Option<(usize, Kind)>) -> Shown {
    let mut world = World::new(50, false);
    let ended = first_tenure(&mut world, script, limit, mask);
    let told = &ended.told;
    let spared = |n: &u8| {
        let unit = u64::from(world.units(*n).1) * IO_UNIT as u64;
        let written =
            (ended.wrote.iter()).any(|&(from, to)| from < unit + IO_UNIT as u64 && unit < to);
        let entry = (world.a.entries.iter()).find(|entry| entry.key == object_key(*n));
        let slot = entry.expect("premise: an entry of the cut").slot();
        let mate = told
            .filled
            .iter()
            .any(|fill| fill.2 == slot || fill.0 == *n);
        !written && !mate && !told.held.contains(n)
    };
    let expected: BTreeSet<u8> = ended.cut.iter().copied().filter(spared).collect();
    let known: Vec<(u8, Vec<Label>)> = (ended.cut.iter().copied().chain([FILLED]))
        .map(|n| {
            let later = told
                .filled
                .iter()
                .filter(|fill| fill.0 == n && Label(fill.1) != first(n));
            let mut labels: Vec<Label> = later.map(|fill| Label(fill.1)).collect();
            labels.push(first(n));
            (n, labels)
        })
        .collect();
    world.designate_fresh();
    let (taken, _) = world.takeover(d_host());
    let taken = taken.expect("premise: D's takeover");
    let mut arming = Arming::default();
    let d = serve_rounds(
        &mut world,
        taken,
        Source::Named,
        |_, serving| {
            arm(serving, &mut arming, plant);
            serving.step();
        },
        |world, serving, load| look(world, serving, load, &known),
    );
    let restarted = restart_of(&world, d_host());
    let e = restarted.ok().map(|restarted| {
        serve(
            &mut world,
            restarted,
            Source::Named,
            |world, serving, load| look(world, serving, load, &known),
        )
    });
    Shown {
        expected,
        d,
        e,
        reads: arming.reads,
        ended,
    }
}

#[derive(Default)]
struct Tally {
    series: u64,
    loads: u64,
    opens: u64,
    ends: BTreeMap<String, u64>,
    breaks: Vec<String>,
}

fn judge(tag: &str, shown: &Shown, load: &Load, honest: bool, tally: &mut Tally) -> String {
    let told = &shown.ended.told;
    let mut broke = |line: String| tally.breaks.push(format!("{tag}: {line}"));
    let open = load.outcome == MetadataOutcome::Open;
    let waits = matches!(
        load.outcome,
        MetadataOutcome::Unloadable(LoadRefusal::Unreadable)
            | MetadataOutcome::SlotUnreadable { .. }
    );
    if honest && !(open && load.clean) {
        broke(format!(
            "check 3: an honest load ended {:?}, {}",
            load.outcome, load.report
        ));
    }
    if !honest && !(open || waits) {
        broke(format!(
            "check 4: a planted load ended {:?}, {}",
            load.outcome, load.report
        ));
    }
    if !honest && load.wrote != 0 {
        broke(format!(
            "check 4: a planted load wrote {} commands",
            load.wrote
        ));
    }
    if !open {
        return format!("{:?}", load.outcome);
    }
    if !load.owners {
        broke(
            "check 5: two resident slots share a unit, or the allocator lists a resident unit free"
                .into(),
        );
    }
    let (mut hits, mut missing, mut unreadable, mut other) = (0, 0, 0, 0);
    let mut watch = String::new();
    for &(n, got) in &load.got {
        let acked = told.acked.contains(&n);
        let published = |label: u64| {
            (shown.ended.cut.contains(&n) && label == first(n).0)
                || told
                    .filled
                    .iter()
                    .any(|fill| fill.0 == n && fill.1 == label)
        };
        match got {
            Got::Hit(label) | Got::Cut(label) if acked => {
                broke(format!(
                    "check 1: object {n} is served label {label} behind its acknowledged INVALIDATE"
                ));
            }
            Got::Hit(label) | Got::Cut(label) if !published(label) => {
                broke(format!(
                    "check 2: object {n} is served label {label}, which no tenure published"
                ));
            }
            Got::Foreign => broke(format!(
                "check 2: object {n} is served bytes of no label of its own"
            )),
            _ => {}
        }
        if shown.expected.contains(&n) && got != Got::Hit(first(n).0) {
            broke(format!(
                "check 3: object {n}, which C left alone, answers {got:?}"
            ));
        }
        match got {
            Got::Hit(_) => hits += 1,
            Got::Missing => missing += 1,
            Got::Unreadable => unreadable += 1,
            _ => other += 1,
        }
        if !shown.expected.contains(&n) {
            watch.push_str(&format!(" {n}:{got:?}"));
        }
    }
    tally.opens += 1;
    format!(
        "Open clean={} h={hits} m={missing} u={unreadable} o={other} watch[{watch} ]",
        load.clean
    )
}

fn record(tag: &str, shown: &Shown, planted: bool, tally: &mut Tally) {
    tally.series += 1;
    tally.loads += 1 + u64::from(shown.e.is_some());
    let d = judge(&format!("{tag} D"), shown, &shown.d, !planted, tally);
    let e = match &shown.e {
        Some(load) => judge(&format!("{tag} E"), shown, load, true, tally),
        None => {
            tally
                .breaks
                .push(format!("{tag} E: the restart of D's host is refused"));
            "refused".to_string()
        }
    };
    let told = &shown.ended.told;
    let class = |line: &str| line.split(" watch[").next().unwrap_or(line).to_string();
    *tally
        .ends
        .entry(format!("D {} / E {}", class(&d), class(&e)))
        .or_default() += 1;
    println!(
        "SLP|{tag}|ran={} whole={} waited={} landed={}|acked={:?} held={:?} filled={:?}|expected={}|D {d}|E {e}",
        shown.ended.ran,
        shown.ended.whole,
        shown.ended.waited,
        shown.ended.landed,
        told.acked,
        told.held,
        told.filled,
        shown.expected.len(),
    );
}

fn surveyed(script: Script) -> (Vec<usize>, Ended) {
    let mut world = World::new(50, false);
    let ended = first_tenure(&mut world, script, None, 0);
    assert!(ended.whole, "premise: the script runs whole");
    let sigs = &ended.sigs;
    let points = (0..sigs.len())
        .filter(|&at| at == 0 || sigs[at] != sigs[at - 1])
        .collect();
    (points, ended)
}

fn close(name: &str, tally: &Tally) {
    println!(
        "SLP-SUM|{name}|series={} loads={} opens={} breaks={}",
        tally.series,
        tally.loads,
        tally.opens,
        tally.breaks.len()
    );
    for (end, count) in &tally.ends {
        println!("SLP-ENDS|{name}|{count}|{end}");
    }
    for line in tally.breaks.iter().take(60) {
        println!("SLP-BREAK|{name}|{line}");
    }
    assert!(
        tally.breaks.is_empty(),
        "{name}: {} breaks",
        tally.breaks.len()
    );
}

fn masks(waits: usize) -> Vec<u32> {
    let all = (1u32 << waits.min(16)) - 1;
    if waits <= 3 {
        return (0..=all).collect();
    }
    let singles = (0..waits.min(16)).flat_map(|at| [1 << at, all & !(1 << at)]);
    let set: BTreeSet<u32> = [0, all].into_iter().chain(singles).collect();
    set.into_iter().collect()
}

fn points_of(script: Script, shard: usize) {
    planted();
    let (points, survey) = surveyed(script);
    let most = survey.sigs.iter().map(|sig| sig.waiting).max().unwrap_or(0);
    println!(
        "SLP-SURVEY|{script:?}|rounds={} points={} marks={:?} most-waiting={most} lost={:?}",
        survey.ran,
        points.len(),
        survey.marks,
        survey.lost
    );
    let mut tally = Tally::default();
    for (at, &point) in points.iter().enumerate() {
        if at % SHARDS != shard {
            continue;
        }
        let waits = survey.sigs[point].waiting;
        for mask in masks(waits) {
            let shown = series(script, Some(point as u64), mask, None);
            assert_eq!(
                shown.ended.waited, waits,
                "premise: the run repeats the survey"
            );
            let tag = format!(
                "{script:?} point={point} mask={mask} sig={:?}",
                survey.sigs[point]
            );
            record(&tag, &shown, false, &mut tally);
        }
    }
    let every = if shard == 0 && setting("OAR7_EVERY", 0) == 1 {
        survey.sigs.len()
    } else {
        0
    };
    let mut last = String::new();
    for point in 0..every {
        let shown = series(script, Some(point as u64), 0, None);
        let later = shown
            .e
            .as_ref()
            .map(|load| (load.outcome, load.got.clone()));
        let line = format!("{:?}{:?}{later:?}", shown.d.outcome, shown.d.got);
        if point != 0 && survey.sigs[point] == survey.sigs[point - 1] && line != last {
            tally.breaks.push(format!("{script:?} point={point}: a round that the survey reads as the round before it ends otherwise"));
        }
        last = line;
        tally.series += 1;
        tally.loads += 2;
    }
    if every > 0 {
        println!("SLP-EVERY|{script:?}|rounds={every}");
    }
    close(&format!("points {script:?} shard={shard}"), &tally);
}

fn reads_of(script: Script, kind: Kind) {
    planted();
    let (points, survey) = surveyed(script);
    let mut chosen: BTreeSet<usize> = survey.marks.iter().map(|&mark| mark as usize).collect();
    chosen.extend(points.iter().copied());
    let mut tally = Tally::default();
    for point in chosen {
        let honest = series(script, Some(point as u64), 0, None);
        for read in 0..honest.reads {
            let shown = series(script, Some(point as u64), 0, Some((read, kind)));
            let tag = format!(
                "{script:?} point={point} read={read}/{} {kind:?}",
                honest.reads
            );
            record(&tag, &shown, true, &mut tally);
        }
    }
    close(&format!("reads {script:?} {kind:?}"), &tally);
}

macro_rules! cases {
    ($($name:ident: $run:expr;)*) => { $(#[test] fn $name() { $run; })* };
}

cases! {
    points_lost_key_0: points_of(Script::LostKey, 0);
    points_lost_key_1: points_of(Script::LostKey, 1);
    points_lost_key_2: points_of(Script::LostKey, 2);
    points_lost_key_3: points_of(Script::LostKey, 3);
    points_unit_taken_0: points_of(Script::UnitTaken, 0);
    points_unit_taken_1: points_of(Script::UnitTaken, 1);
    points_unit_taken_2: points_of(Script::UnitTaken, 2);
    points_unit_taken_3: points_of(Script::UnitTaken, 3);
    points_removed_0: points_of(Script::Removed, 0);
    points_removed_1: points_of(Script::Removed, 1);
    points_removed_2: points_of(Script::Removed, 2);
    points_removed_3: points_of(Script::Removed, 3);
    points_kept_0: points_of(Script::Kept, 0);
    points_kept_1: points_of(Script::Kept, 1);
    points_kept_2: points_of(Script::Kept, 2);
    points_kept_3: points_of(Script::Kept, 3);
    points_refill_0: points_of(Script::Refill, 0);
    points_refill_1: points_of(Script::Refill, 1);
    points_refill_2: points_of(Script::Refill, 2);
    points_refill_3: points_of(Script::Refill, 3);
}

cases! {
    reads_lost_key_failed: reads_of(Script::LostKey, Kind::Failed);
    reads_lost_key_short: reads_of(Script::LostKey, Kind::Short);
    reads_lost_key_lying: reads_of(Script::LostKey, Kind::Lying);
    reads_lost_key_other: reads_of(Script::LostKey, Kind::Other);
    reads_unit_taken_failed: reads_of(Script::UnitTaken, Kind::Failed);
    reads_unit_taken_short: reads_of(Script::UnitTaken, Kind::Short);
    reads_unit_taken_lying: reads_of(Script::UnitTaken, Kind::Lying);
    reads_unit_taken_other: reads_of(Script::UnitTaken, Kind::Other);
    reads_removed_failed: reads_of(Script::Removed, Kind::Failed);
    reads_removed_short: reads_of(Script::Removed, Kind::Short);
    reads_removed_lying: reads_of(Script::Removed, Kind::Lying);
    reads_removed_other: reads_of(Script::Removed, Kind::Other);
    reads_kept_failed: reads_of(Script::Kept, Kind::Failed);
    reads_kept_short: reads_of(Script::Kept, Kind::Short);
    reads_kept_lying: reads_of(Script::Kept, Kind::Lying);
    reads_kept_other: reads_of(Script::Kept, Kind::Other);
    reads_refill_failed: reads_of(Script::Refill, Kind::Failed);
    reads_refill_short: reads_of(Script::Refill, Kind::Short);
    reads_refill_lying: reads_of(Script::Refill, Kind::Lying);
    reads_refill_other: reads_of(Script::Refill, Kind::Other);
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Fill(u8, u64),
    Cover(u8, u64),
    Hold(u8, u64),
    Evict(u8),
    Capture,
    Rounds(u64),
}

#[derive(Default, Clone)]
struct Model {
    attempted: BTreeSet<(u8, u64)>,
    published: BTreeSet<(u8, u64)>,
    covered: BTreeMap<u8, u64>,
    touched: BTreeSet<u8>,
    slots: BTreeSet<usize>,
    wrote: Vec<(u64, u64)>,
    gone: BTreeSet<u8>,
    blind: bool,
}

fn label_of(n: u8, version: u64) -> Label {
    match version {
        0 => first(n),
        _ => relabelled(n, version),
    }
}

fn version_of(n: u8, label: u64) -> u64 {
    match label == first(n).0 {
        true => 0,
        false => {
            let later = label.checked_sub(100 + u64::from(n));
            later.expect("premise: a label of this harness") / 10
        }
    }
}

fn scripted(rng: &mut Rng, keys: &[u8], count: u64, long: bool) -> Vec<Op> {
    let mut ops = Vec::new();
    for _ in 0..count {
        let n = keys[rng.below(keys.len() as u64) as usize];
        let version = rng.below(3);
        ops.push(match rng.below(20) {
            0..=6 => Op::Fill(n, version),
            7..=10 => Op::Cover(n, version),
            11 => Op::Hold(n, version),
            12..=13 => Op::Evict(n),
            14..=17 => Op::Capture,
            _ => Op::Rounds(1 + rng.below(if long { 24 } else { 4 })),
        });
    }
    ops.extend([Op::Capture, Op::Rounds(if long { 120 } else { 4 })]);
    ops
}

fn capture(serving: &Serving<'_>) {
    let Ok(counter) = serving.storage.start_capture(1024, true, 1024) else {
        return;
    };
    while (serving.storage.capture_visit(counter, 64, |_| {})).unwrap_or(0) > 0 {}
    let _ = crate::storage::finish_test_capture(serving.storage, counter);
}

fn writes_of(serving: &Serving<'_>) -> Vec<(u64, u64)> {
    (serving.control.capture().events.iter())
        .filter_map(|event| match *event {
            Captured::Submitted {
                operation: Operation::Write,
                device,
                ..
            } => Some((device.start(), device.end())),
            _ => None,
        })
        .collect()
}

fn play<'w>(
    world: &mut World,
    serving: &mut Serving<'w>,
    clock: &mut Clock<'w>,
    model: &mut Model,
    ops: &[Op],
) -> Option<()> {
    let done = acts(world, serving, clock, model, ops);
    for (n, last) in clock.acked.drain(..) {
        let high = model.covered.entry(n).or_insert(last);
        *high = (*high).max(last);
    }
    done
}

fn acts<'w>(
    world: &mut World,
    serving: &mut Serving<'w>,
    clock: &mut Clock<'w>,
    model: &mut Model,
    ops: &[Op],
) -> Option<()> {
    let mut told = Told::default();
    for &op in ops {
        match op {
            Op::Fill(n, version) => {
                let label = label_of(n, version);
                model.attempted.insert((n, label.0));
                model.touched.insert(n);
                let before = told.filled.len();
                let published = fill(world, serving, clock, &mut told, (n, version, label));
                if let Some(&(_, _, slot, _)) = told.filled.get(before) {
                    model.published.insert((n, label.0));
                    model.slots.insert(slot);
                }
                published?;
            }
            Op::Hold(n, last) | Op::Cover(n, last) => {
                model.touched.insert(n);
                if hold_to(serving, n, last).is_ok() {
                    clock.pending.push((n, last));
                    told.held.push(n);
                }
                if matches!(op, Op::Hold(..)) {
                    continue;
                }
                let mut client = store_client(&world.records);
                for _ in 0..64 {
                    if clock.pending.is_empty() {
                        break;
                    }
                    let now = clock.step(world, serving, &told)?;
                    if clock.duties.is_some() {
                        continue;
                    }
                    let mut acknowledged = Vec::new();
                    let covered =
                        (serving.owner).cover_pending(&mut client, &mut acknowledged, now);
                    if covered.is_err() {
                        break;
                    }
                    for (key, _) in &acknowledged {
                        let acked = &mut clock.acked;
                        clock.pending.retain(|&(of, last)| {
                            let other = object_key(of) != *key;
                            if !other {
                                acked.push((of, last));
                                told.acked.push(of);
                            }
                            other
                        });
                    }
                }
            }
            Op::Evict(n) => {
                model.touched.insert(n);
                serving.drop_entry(n);
            }
            Op::Capture if clock.duties.is_none() => capture(serving),
            Op::Capture => {}
            Op::Rounds(rounds) => {
                for _ in 0..rounds {
                    clock.step(world, serving, &told)?;
                }
            }
        }
    }
    if clock.survey {
        clock.sigs.push(sig(world, serving, &told));
    }
    Some(())
}

fn spared(world: &World, model: &Model, cut: &[u8]) -> BTreeSet<u8> {
    let alone = |n: &u8| {
        let unit = u64::from(world.units(*n).1) * IO_UNIT as u64;
        let written =
            (model.wrote.iter()).any(|&(from, to)| from < unit + IO_UNIT as u64 && unit < to);
        let entry = (world.a.entries.iter()).find(|entry| entry.key == object_key(*n));
        let slot = entry.expect("premise: an entry of the cut").slot();
        !written && !model.slots.contains(&slot) && !model.touched.contains(n)
    };
    cut.iter().copied().filter(alone).collect()
}

fn verdict(
    tag: &str,
    (model, expected): (&Model, &BTreeSet<u8>),
    load: &Load,
    honest: bool,
    breaks: &mut Vec<String>,
) -> String {
    let mut broke = |line: String| breaks.push(format!("{tag}: {line}"));
    let open = load.outcome == MetadataOutcome::Open;
    let waits = matches!(
        load.outcome,
        MetadataOutcome::Unloadable(LoadRefusal::Unreadable)
            | MetadataOutcome::SlotUnreadable { .. }
    );
    if honest && !(open && load.clean) {
        broke(format!(
            "check 3: an honest load ended {:?}, {}",
            load.outcome, load.report
        ));
    }
    if !honest && !(open || waits || load.excused) {
        broke(format!(
            "check 4: a planted load ended {:?}, {}",
            load.outcome, load.report
        ));
    }
    if !honest && load.wrote != 0 {
        broke(format!(
            "check 4: a planted load wrote {} commands",
            load.wrote
        ));
    }
    if !open {
        return format!("{:?}", load.outcome);
    }
    if !load.owners {
        broke(
            "check 5: two resident slots share a unit, or the allocator lists a resident unit free"
                .into(),
        );
    }
    let (mut hits, mut missing, mut unreadable, mut other) = (0, 0, 0, 0);
    for &(n, got) in &load.got {
        match got {
            Got::Hit(label) | Got::Cut(label) => {
                let covered =
                    (model.covered.get(&n)).is_some_and(|&last| version_of(n, label) <= last);
                if covered {
                    broke(format!(
                        "check 1: object {n} is served label {label} behind its acknowledged INVALIDATE"
                    ));
                } else if !model.published.contains(&(n, label)) {
                    broke(format!(
                        "check 2: object {n} is served label {label}, which no tenure published"
                    ));
                }
            }
            Got::Foreign => broke(format!(
                "check 2: object {n} is served bytes of no label of its own"
            )),
            _ => {}
        }
        if expected.contains(&n) && got != Got::Hit(first(n).0) {
            broke(format!(
                "check 3: object {n}, which no tenure touched, answers {got:?}"
            ));
        }
        match got {
            Got::Hit(_) => hits += 1,
            Got::Missing => missing += 1,
            Got::Unreadable => unreadable += 1,
            _ => other += 1,
        }
    }
    format!(
        "Open clean={} h={hits} m={missing} u={unreadable} o={other}",
        load.clean
    )
}

fn known_of(model: &Model, cut: &[u8]) -> Vec<(u8, Vec<Label>)> {
    let named: BTreeSet<u8> = (cut.iter().copied())
        .chain(model.attempted.iter().map(|&(n, _)| n))
        .collect();
    let labels = |n: u8| {
        let tried = model
            .attempted
            .iter()
            .rev()
            .filter(|&&(of, label)| of == n && label != first(n).0);
        let mut labels: Vec<Label> = tried.map(|&(_, label)| Label(label)).collect();
        labels.push(first(n));
        (n, labels)
    };
    named.into_iter().map(labels).collect()
}

fn land(serving: &Serving<'_>, mask: u32) -> (usize, usize) {
    let waits = waiting(serving);
    let mut landed = 0;
    for (at, token) in waits.iter().enumerate() {
        if mask & (1 << at.min(31)) != 0 {
            serving.control.execute(*token);
            landed += 1;
        }
    }
    (waits.len(), landed)
}

type Fixed = fn(&[u8]) -> Vec<Op>;

struct Plan {
    seed: u64,
    index: usize,
    duties: (bool, bool),
    counts: (u64, u64),
    d_cut: (u64, u32),
    plant: Option<(usize, Kind)>,
    fixed: Option<Fixed>,
    twice: Option<usize>,
    restart: bool,
    honest: bool,
}

fn drawn(seed: u64) -> Plan {
    let mut rng = Rng(seed);
    let index = [0, 45][rng.below(2) as usize];
    let counts = (2 + rng.below(7), rng.below(6));
    let duties = (rng.below(3) == 0, rng.below(3) == 0);
    let d_cut = (
        rng.below(if duties.1 { 200 } else { 40 }),
        rng.below(4) as u32,
    );
    let planted = rng.below(4) == 0;
    let plant = (rng.below(14) as usize, KINDS[rng.below(4) as usize]);
    let plant = planted.then_some(plant);
    let twice = (plant.is_none() && rng.below(5) == 0).then(|| [0, 45][rng.below(2) as usize]);
    Plan {
        seed,
        index,
        duties,
        counts,
        d_cut,
        plant,
        fixed: None,
        twice,
        restart: rng.below(3) == 0,
        honest: false,
    }
}

fn published(keys: &[u8]) -> Vec<Op> {
    vec![
        Op::Cover(keys[0], 0),
        Op::Rounds(60),
        Op::Fill(FILLED, 0),
        Op::Rounds(20),
        Op::Cover(keys[1], 0),
        Op::Fill(keys[2], 1),
        Op::Rounds(120),
    ]
}

struct Chained {
    line: String,
    class: String,
    breaks: Vec<String>,
    sigs: Vec<Sig>,
    d_sigs: Vec<Sig>,
}

struct First {
    model: Model,
    cut: Vec<u8>,
    lost: Vec<u8>,
    keys: Vec<u8>,
    line: String,
    sigs: Vec<Sig>,
}

fn first_of(
    world: &mut World,
    rng: &mut Rng,
    plan: &Plan,
    (limit, mask): (Option<u64>, u32),
) -> First {
    let faulted = row_unit(world.a.named, plan.index);
    let grounds = Grounds::over(storage(1));
    let pools = Pools::new(&grounds);
    let mut serving = match plan.honest {
        true => attached_honest(world, (&grounds, &pools)),
        false => attached_under_a_corrupt_read(world, (&grounds, &pools), faulted),
    };
    let outcome = activate(world, &mut serving, Source::Named);
    let report = serving.owner.recovery_report().warm;
    let failed = report.failed_units != 0;
    assert!(
        outcome == MetadataOutcome::Open && failed != plan.honest && report.unread_units == 0,
        "premise: C's load opens, with the faulted unit alone failed where it is misread: {outcome:?}, {report:?}"
    );
    let cut: Vec<u8> = world.objects.iter().map(|object| object.n).collect();
    let rows: Vec<u8> = world.rows_on(faulted).map(|object| object.n).collect();
    let mut keys: Vec<u8> = rows.iter().copied().take(4).collect();
    keys.extend(cut.iter().copied().filter(|n| !rows.contains(n)).take(3));
    keys.extend([51, 52, 53]);
    let lost = if plan.honest { Vec::new() } else { rows };
    let ops = match plan.fixed {
        Some(fixed) => fixed(&keys),
        None => scripted(rng, &keys, plan.counts.0, plan.duties.0),
    };
    let duties = (plan.duties.0).then(|| Box::new(duties_of(world, &serving, c_host())));
    if duties.is_none() {
        let bounds = SuffixBounds {
            step: 4,
            ..suffix_bounds()
        };
        let opened = serving.open_suffix_under(&world.records, bounds);
        assert!(opened, "premise: C's suffix opens");
    }
    let mut model = Model::default();
    model.published.extend(cut.iter().map(|&n| (n, first(n).0)));
    let mut clock = Clock {
        left: limit.unwrap_or(u64::MAX),
        ran: 0,
        survey: limit.is_none(),
        sigs: Vec::new(),
        marks: Vec::new(),
        duties,
        exited: None,
        pending: Vec::new(),
        acked: Vec::new(),
    };
    let whole = play(world, &mut serving, &mut clock, &mut model, &ops).is_some();
    model.wrote.extend(writes_of(&serving));
    let (waited, landed) = land(&serving, mask);
    let first = [0, 45].map(|row| u64::from(row_unit(world.a.named, row)));
    let kept = first.iter().all(|&unit| world.as_written(unit));
    let line = format!(
        "row={} lost={} duties={} C{ops:?} ran={} whole={whole} exited={:?} waited={waited} landed={landed} first-kept={kept}",
        plan.index,
        lost.len(),
        plan.duties.0,
        clock.ran,
        clock.exited
    );
    First {
        model,
        cut,
        lost,
        keys,
        line,
        sigs: clock.sigs,
    }
}

fn expected_of(world: &World, model: &Model, cut: &[u8]) -> BTreeSet<u8> {
    let mut expected = spared(world, model, cut);
    if world.checkpoint_named() != Some(world.a.named) {
        expected.retain(|n| !model.gone.contains(n));
        if model.blind {
            expected.clear();
        }
    }
    expected
}

fn word(line: &str) -> &str {
    line.split(' ').next().unwrap_or(line)
}

type Cut = (Option<u64>, u32);

fn chain(plan: &Plan, (limit, mask): Cut, second: Option<Cut>) -> Chained {
    let (d_limit, d_mask) = second.unwrap_or((Some(plan.d_cut.0), plan.d_cut.1));
    let mut rng = Rng(plan.seed ^ 0x5EED_5EED);
    let mut world = World::new(50, false);
    let mut breaks = Vec::new();
    let tag = format!(
        "seed={} limit={limit:?} mask={mask} second={second:?}",
        plan.seed
    );
    let c = first_of(&mut world, &mut rng, plan, (limit, mask));
    let (cut, lost, c_line, sigs) = (c.cut, c.lost, c.line, c.sigs);
    let d_ops = match plan.fixed {
        Some(_) => vec![Op::Capture, Op::Rounds(4)],
        None => scripted(&mut rng, &c.keys, plan.counts.1, plan.duties.1),
    };
    let host = if plan.restart { c_host() } else { d_host() };
    let taken = match plan.restart {
        true => restart_of(&world, host).ok(),
        false => {
            world.designate_fresh();
            world.takeover(host).0.ok()
        }
    };
    let taken = taken.expect("premise: the second tenure's takeover or restart");
    let moved = world.checkpoint_named() != Some(world.a.named);
    let twice = (world.checkpoint_named()).zip(plan.twice);
    let twice = twice.map(|(named, index)| row_unit(named, index));
    let arming = RefCell::new(Arming::default());
    let mut model = c.model;
    model.gone.extend(lost.iter().copied());
    let (d_line, model, d_sigs) = serve_rounds(
        &mut world,
        taken,
        Source::Named,
        |_, serving| {
            arm_under(serving, &mut arming.borrow_mut(), plan.plant, twice);
            serving.step();
        },
        |world, serving, outcome| {
            let mut model = model;
            let honest = !arming.borrow().fired;
            let mut load = look(world, serving, outcome, &known_of(&model, &cut));
            let mut expected = expected_of(world, &model, &cut);
            if let Some(unit) = twice.filter(|_| !honest) {
                let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
                load.excused = moved && load.outcome == stale;
                if moved {
                    expected.clear();
                    model.blind = true;
                } else {
                    let rows: Vec<u8> = world.rows_on(unit).map(|object| object.n).collect();
                    expected.retain(|n| !rows.contains(n));
                    model.gone.extend(rows);
                }
            }
            let judged = (&model, &expected);
            let mut line = verdict(&format!("{tag} D"), judged, &load, honest, &mut breaks);
            line.push_str(&format!(
                " plant={:?} twice={:?}",
                plan.plant.filter(|_| !honest),
                plan.twice.filter(|_| !honest)
            ));
            if outcome != MetadataOutcome::Open {
                return (line, model, Vec::new());
            }
            let duties = (plan.duties.1).then(|| Box::new(duties_of(world, serving, host)));
            if duties.is_none() {
                let ends = serving.owner.certified().unwrap_or_default();
                let opened = open_under(serving, &world.records, suffix_bounds(), &ends);
                if !matches!(opened, Ok(true)) {
                    line.push_str(&format!(" unopened={opened:?}"));
                    return (line, model, Vec::new());
                }
            }
            let mut clock = Clock {
                left: d_limit.unwrap_or(u64::MAX),
                ran: 0,
                survey: d_limit.is_none(),
                sigs: Vec::new(),
                marks: Vec::new(),
                duties,
                exited: None,
                pending: Vec::new(),
                acked: Vec::new(),
            };
            let whole = play(world, serving, &mut clock, &mut model, &d_ops).is_some();
            model.wrote.extend(writes_of(serving));
            let (waited, landed) = land(serving, d_mask);
            line.push_str(&format!(
                " duties={} D{d_ops:?} ran={} whole={whole} exited={:?} waited={waited} landed={landed}",
                plan.duties.1, clock.ran, clock.exited
            ));
            (line, model, clock.sigs)
        },
    );
    let mut later: Vec<(String, Vec<(u8, Got)>)> = Vec::new();
    for name in ["E", "F"] {
        let restarted = restart_of(&world, host);
        let restarted = match restarted {
            Ok(restarted) => restarted,
            Err(refused) => {
                breaks.push(format!(
                    "{tag} {name}: the restart of the second tenure's host is refused: {refused:?}"
                ));
                break;
            }
        };
        let seen = serve(
            &mut world,
            restarted,
            Source::Named,
            |world, serving, outcome| {
                let load = look(world, serving, outcome, &known_of(&model, &cut));
                let expected = expected_of(world, &model, &cut);
                let judged = (&model, &expected);
                let line = verdict(&format!("{tag} {name}"), judged, &load, true, &mut breaks);
                (line, load.got)
            },
        );
        later.push(seen);
    }
    if let [(_, e), (_, f)] = later.as_slice()
        && e != f
    {
        breaks.push(format!("{tag}: note: the two restarts answer differently"));
    }
    let ends: Vec<&str> = later.iter().map(|(line, _)| line.as_str()).collect();
    let moved = world.checkpoint_named() != Some(world.a.named);
    let words: Vec<&str> = ends.iter().map(|line| word(line)).collect();
    let kind = plan
        .plant
        .filter(|_| arming.borrow().fired)
        .map(|plant| plant.1);
    let lossy = plan.twice.is_some() && arming.borrow().fired;
    let class = format!(
        "restart={} D {} plant={kind:?} twice={lossy} / {} / named-moved={moved}",
        plan.restart,
        word(&d_line),
        words.join(" / ")
    );
    let line = format!("{tag}|{c_line}|D {d_line}|{}|moved={moved}", ends.join("|"));
    Chained {
        line,
        class,
        breaks,
        sigs,
        d_sigs,
    }
}

fn attempt(plan: &Plan, (limit, mask): Cut, second: Option<Cut>) -> Result<Chained, String> {
    let run = std::panic::AssertUnwindSafe(|| chain(plan, (limit, mask), second));
    std::panic::catch_unwind(run).map_err(|payload| match payload.downcast::<String>() {
        Ok(message) => *message,
        Err(payload) => (payload.downcast::<&str>())
            .map_or("no message".to_string(), |text| (*text).to_string()),
    })
}

fn setting(name: &str, default: u64) -> u64 {
    match std::env::var(name) {
        Ok(value) => value
            .parse()
            .unwrap_or_else(|_| panic!("{name}: {value:?} is no count")),
        Err(std::env::VarError::NotPresent) => default,
        Err(unreadable) => panic!("{name}: {unreadable}"),
    }
}

#[derive(Default)]
struct Swept {
    series: u64,
    points: u64,
    panics: u64,
    classes: BTreeMap<String, u64>,
    breaks: Vec<String>,
}

impl Swept {
    fn take(&mut self, plan: &Plan, limit: Option<u64>, mask: u32) -> Vec<Sig> {
        self.run(plan, (limit, mask), None).0
    }

    fn run(&mut self, plan: &Plan, first: Cut, second: Option<Cut>) -> (Vec<Sig>, Vec<Sig>) {
        self.series += 1;
        match attempt(plan, first, second) {
            Ok(chained) => {
                if setting("OAR7_LINES", 1) == 1 || !chained.breaks.is_empty() {
                    println!("SLR|{}|breaks={}", chained.line, chained.breaks.len());
                }
                *self.classes.entry(chained.class).or_default() += 1;
                self.breaks.extend(chained.breaks);
                (chained.sigs, chained.d_sigs)
            }
            Err(message) => {
                self.panics += 1;
                let message = message.replace('\n', " ");
                println!(
                    "SLR-PANIC|seed={} first={first:?} second={second:?}|{message}",
                    plan.seed
                );
                (Vec::new(), Vec::new())
            }
        }
    }

    fn each_second_point(&mut self, plan: &Plan) {
        let (sigs, _) = self.run(plan, (None, 0), None);
        let distinct: Vec<usize> = (0..sigs.len())
            .filter(|&at| at == 0 || sigs[at] != sigs[at - 1])
            .collect();
        let middle = distinct.get(distinct.len() / 2);
        let middle = middle.map(|&point| (Some(point as u64), 0));
        for first in [Some((None, 0)), middle].into_iter().flatten() {
            let (_, later) = self.run(plan, first, Some((None, 0)));
            for point in 0..later.len() {
                if point != 0 && later[point] == later[point - 1] {
                    continue;
                }
                self.points += 1;
                for mask in masks(later[point].waiting) {
                    self.run(plan, first, Some((Some(point as u64), mask)));
                }
            }
        }
    }

    fn each_point(&mut self, plan: &Plan) {
        let sigs = self.take(plan, None, 0);
        for point in 0..sigs.len() {
            if point != 0 && sigs[point] == sigs[point - 1] {
                continue;
            }
            self.points += 1;
            for mask in masks(sigs[point].waiting) {
                self.take(plan, Some(point as u64), mask);
            }
        }
    }

    fn close(&self, name: &str) {
        println!(
            "SLR-SUM|{name}|series={} points={} panics={} breaks={}",
            self.series,
            self.points,
            self.panics,
            self.breaks.len()
        );
        for (class, count) in &self.classes {
            println!("SLR-CLASS|{name}|{count}|{class}");
        }
        for line in self.breaks.iter().take(80) {
            println!("SLR-BREAK|{line}");
        }
        let clean = self.breaks.is_empty() && self.panics == 0;
        assert!(
            clean,
            "{name}: {} breaks, {} panics",
            self.breaks.len(),
            self.panics
        );
    }
}

fn random_of(shard: u64) {
    planted();
    let (count, base) = (setting("OAR7_SEEDS", 2), setting("OAR7_BASE", 0));
    let mut swept = Swept::default();
    for at in 0..count {
        swept.each_point(&drawn(base + shard + 22 * at));
    }
    swept.close(&format!("random shard={shard} base={base} seeds={count}"));
}

fn published_of(index: usize, successor: bool) {
    published_under(index, successor, false);
}

fn published_under(index: usize, successor: bool, honest: bool) {
    planted();
    let plan = Plan {
        seed: 9_000_000 + index as u64 * 2 + u64::from(successor) + 1_000 * u64::from(honest),
        index,
        duties: (true, successor),
        counts: (0, 0),
        d_cut: (40, 0),
        plant: None,
        fixed: Some(published),
        twice: None,
        restart: false,
        honest,
    };
    let mut swept = Swept::default();
    swept.each_point(&plan);
    swept.close(&format!(
        "published unit={index} successor-duties={successor} honest={honest}"
    ));
}

cases! {
    published_control_with_an_honest_first_load: published_under(0, false, true);
    published_unit_0: published_of(0, false);
    published_unit_1: published_of(45, false);
    published_unit_0_successor_duties: published_of(0, true);
    published_unit_1_successor_duties: published_of(45, true);
    random_00: random_of(0);
    random_01: random_of(1);
    random_02: random_of(2);
    random_03: random_of(3);
    random_04: random_of(4);
    random_05: random_of(5);
    random_06: random_of(6);
    random_07: random_of(7);
    random_08: random_of(8);
    random_09: random_of(9);
    random_10: random_of(10);
    random_11: random_of(11);
    random_12: random_of(12);
    random_13: random_of(13);
    random_14: random_of(14);
    random_15: random_of(15);
    random_16: random_of(16);
    random_17: random_of(17);
    random_18: random_of(18);
    random_19: random_of(19);
    random_20: random_of(20);
    random_21: random_of(21);
}

fn planted() {
    use crate::storage::RECOVERY_KEEP_SUPERSEDED;
    use crate::storage::warm_sim::HOLD_SKIPS_RESTORE;
    let replay = |plant: DeltaReplayPlant| DELTA_REPLAY_PLANT.with(|cell| cell.set(Some(plant)));
    match setting("OAR7_CAL", 0) {
        4 => HOLD_SKIPS_RESTORE.with(|plant| plant.set(true)),
        6 => replay(DeltaReplayPlant::DropInserts),
        7 => replay(DeltaReplayPlant::NoExclusion),
        8 => RECOVERY_KEEP_SUPERSEDED.with(|plant| plant.set(true)),
        _ => {}
    }
}

fn hold_to(serving: &mut Serving<'_>, n: u8, last: u64) -> Result<bool, String> {
    let interval = Interval::new(CacheVersion(0), CacheVersion(last)).expect("an ordered interval");
    let mut budget = WorkBudget::new(1 << 20);
    let held = (serving.owner).invalidate_interval(&object_key(n), interval, 4, &mut budget);
    let held = held.map_err(|refused| format!("{refused:?}"))?;
    let removed = held.is_some_and(|invalidation| invalidation.removed.is_some());
    if removed {
        (serving.members.borrow_mut()).set(serving.tenure, n, false);
    }
    Ok(removed)
}

fn relabelled(n: u8, version: u64) -> Label {
    Label(100 + 10 * version + u64::from(n))
}

fn restart_of(world: &World, host: Host) -> Result<Restarted, String> {
    use crate::failover::takeover::tests::holder_of;
    let (mut card, local) = world.host(host);
    let path = restart_tests::restart_of(shard(), holder_of(host));
    let restarted = path.run(&mut store_client(&world.records), &local, &mut card);
    if let Ok(restarted) = &restarted {
        world.fence(restarted);
    }
    restarted.map_err(|refused| format!("{refused:?}"))
}

fn open_under(
    serving: &Serving<'_>,
    records: &Shared,
    bounds: SuffixBounds,
    ends: &[(u64, u64)],
) -> Result<bool, String> {
    use crate::storage::checkpoint::{PossiblyNamed, WriteRefused, open_suffix};
    let mut host = store_client(records);
    let key = crate::storage::store::Key::Shard(serving.shard);
    let read = (host.read::<crate::failover::records::ShardRecord>(key))
        .expect("premise: the shard's record");
    let record = *read.value();
    let session =
        crate::net::ownership::session_of(record.generation.get() as u32, record.attempts * 2);
    let layout = crate::storage::warm_sim::layout();
    let mut possible = PossiblyNamed::new((serving.shard, session), layout, record.checkpoint);
    let own = crate::failover::retire::Target::of(&record);
    let opened = open_suffix(
        &mut host,
        &mut possible,
        (read, own),
        (serving.storage, ends),
        bounds,
    )
    .0;
    match opened {
        Ok((_, opened)) => Ok(opened),
        Err(WriteRefused::Chain) => Ok(false),
        Err(refused) => Err(format!("{refused:?}")),
    }
}

fn attached_honest<'w>(world: &mut World, ground: (&'w Grounds, &'w Pools<'w>)) -> Serving<'w> {
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    let mut serving = open(world, ground, taken, Source::Named, 0);
    let _inline = Inline::set();
    for _ in 0..2_000 {
        if !serving.owner.readiness().initializing() {
            break;
        }
        serving.step();
    }
    let ended = !serving.owner.readiness().initializing();
    assert!(ended, "premise: C's bootstrap finished");
    serving
}

fn second_of(shard: u64) {
    planted();
    let (count, base) = (setting("OAR7_SECOND", 2), setting("OAR7_BASE", 0));
    let mut swept = Swept::default();
    for at in 0..count {
        swept.each_second_point(&drawn(base + shard + 22 * at));
    }
    swept.close(&format!("second shard={shard} base={base} seeds={count}"));
}

cases! {
    reads_lost_key_unlike: reads_of(Script::LostKey, Kind::Unlike);
    reads_unit_taken_unlike: reads_of(Script::UnitTaken, Kind::Unlike);
    reads_removed_unlike: reads_of(Script::Removed, Kind::Unlike);
    reads_kept_unlike: reads_of(Script::Kept, Kind::Unlike);
    reads_refill_unlike: reads_of(Script::Refill, Kind::Unlike);
    second_00: second_of(0);
    second_01: second_of(1);
    second_02: second_of(2);
    second_03: second_of(3);
    second_04: second_of(4);
    second_05: second_of(5);
    second_06: second_of(6);
    second_07: second_of(7);
    second_08: second_of(8);
    second_09: second_of(9);
    second_10: second_of(10);
    second_11: second_of(11);
    second_12: second_of(12);
    second_13: second_of(13);
    second_14: second_of(14);
    second_15: second_of(15);
    second_16: second_of(16);
    second_17: second_of(17);
    second_18: second_of(18);
    second_19: second_of(19);
    second_20: second_of(20);
    second_21: second_of(21);
}
