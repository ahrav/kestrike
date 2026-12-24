use std::collections::BTreeMap;

use super::*;
use crate::storage::IO_UNIT;
use crate::storage::device::sim::{Fault, Omission};

const TURNS: usize = 600;
const ROOT_UNITS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ground {
    Blank,
    Formatted,
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Lost,
    Landed,
    Torn(u64),
}

thread_local! {
    static SEALED: Cell<bool> = const { Cell::new(false) };
}

fn area() -> &'static str {
    if SEALED.get() { "sealed" } else { "atomic" }
}

fn sealed(run: impl FnOnce()) {
    use crate::storage::device::BlockWrite;
    let _held = crate::storage::volume_fixture::OneBlock::hold(BlockWrite::Sealed);
    SEALED.set(true);
    run();
}

fn root_sectors(device: &Media) -> usize {
    let bytes = device.borrow();
    bytes[..ROOT_UNITS * IO_UNIT]
        .chunks(512)
        .filter(|sector| sector.iter().any(|&byte| byte != 0))
        .count()
}

fn foreign_roots(seen: &Seen) -> bool {
    let named = seen.label_before.map(|label| label.id);
    seen.held_before.iter().any(|id| Some(*id) != named)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Which {
    First,
    Second,
    Every,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Image {
    Zero,
    OtherRoot,
    Payload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plant {
    None,
    Write { n: usize, fault: Fault },
    Read { nth: Option<usize>, fault: Fault },
    Unit { which: Which, image: Image },
    LabelWrite,
    CommitWrite,
    Mask { mask: u16, write: bool },
}

#[derive(Debug, Clone)]
struct Seen {
    planted: bool,
    hit: bool,
    closed: bool,
    failure: Option<SoakFailure>,
    line: String,
    served: bool,
    writes: usize,
    format: Option<FormatId>,
    label: Option<Label>,
    attempts: (u32, u32),
    readiness: Readiness,
    outcome: String,
    roots: usize,
    kept: bool,
    label_before: Option<Label>,
    held_before: Vec<FormatId>,
}

fn roots_on(device: &Media) -> Vec<usize> {
    let bytes = device.borrow();
    (0..ROOT_UNITS)
        .filter(|unit| {
            bytes[unit * IO_UNIT..(unit + 1) * IO_UNIT]
                .iter()
                .any(|&byte| byte != 0)
        })
        .collect()
}

fn payload_unit(device: &Media) -> Option<usize> {
    let bytes = device.borrow();
    (ROOT_UNITS..bytes.len() / IO_UNIT).find(|unit| {
        bytes[unit * IO_UNIT..(unit + 1) * IO_UNIT]
            .iter()
            .any(|&byte| byte != 0)
    })
}

fn reason(line: &str) -> String {
    let Some(at) = line.find("\"reason_code\": \"") else {
        return "none".to_owned();
    };
    let rest = &line[at + 16..];
    rest[..rest.find('"').unwrap_or(rest.len())].to_owned()
}

fn lifecycle_of(line: &str) -> &'static str {
    match line {
        line if line.contains("\"lifecycle\": \"drained\"") => "drained",
        line if line.contains("\"lifecycle\": \"retained\"") => "retained",
        _ => "other",
    }
}

#[derive(Default)]
struct Mark {
    hit: Cell<bool>,
    refused: Cell<usize>,
}

fn unit(at: usize) -> std::ops::Range<usize> {
    at * IO_UNIT..(at + 1) * IO_UNIT
}

fn swap(device: &Media, roots: &[usize], which: Which, image: Image) -> Vec<(usize, Vec<u8>)> {
    let payload = payload_unit(device);
    let mut bytes = device.borrow_mut();
    let chosen: Vec<usize> = match which {
        Which::First => roots.iter().take(1).copied().collect(),
        Which::Second => roots.iter().skip(1).take(1).copied().collect(),
        Which::Every => roots.to_vec(),
    };
    let images: Vec<(usize, Vec<u8>)> = chosen
        .iter()
        .map(|&at| {
            let with = match image {
                Image::Zero => vec![0; IO_UNIT],
                Image::OtherRoot => {
                    let other = roots.iter().copied().find(|&root| root != at);
                    bytes[unit(other.expect("premise: two root units"))].to_vec()
                }
                Image::Payload => bytes[unit(payload.expect("premise: a payload unit"))].to_vec(),
            };
            (at, with)
        })
        .collect();
    images
        .into_iter()
        .map(|(at, with)| {
            let saved = bytes[unit(at)].to_vec();
            bytes[unit(at)].copy_from_slice(&with);
            (at, saved)
        })
        .collect()
}

fn restore(device: &Media, saved: Vec<(usize, Vec<u8>)>) {
    let mut bytes = device.borrow_mut();
    for (at, image) in saved {
        bytes[unit(at)].copy_from_slice(&image);
    }
}

fn fault_of(
    control: &crate::storage::owner_fixture::SimControl,
    mark: &Mark,
    token: crate::storage::device::CommandToken,
    fault: Fault,
) {
    match control.try_fault(token, fault) {
        Ok(()) => mark.hit.set(true),
        Err(_) => mark.refused.set(mark.refused.get() + 1),
    }
}

fn drive<'p>(
    turns: usize,
    behind: Option<usize>,
    plant: Plant,
    device: &'p Media,
    roots: &'p [usize],
    mark: &'p Mark,
) -> impl FnOnce(&mut Scene<'_, '_, '_, '_>, &mut OwnerLock) + 'p {
    move |scene, lock| {
        let control = scene.soak.device.clone().unwrap();
        let (mut swapped, mut hit_at, mut read) = (None, None, 0);
        let (mut armed, mut wrote) = (false, false);
        match plant {
            Plant::Unit { which, image } => {
                swapped = Some(swap(device, roots, which, image));
                mark.hit.set(true);
                hit_at = Some(0);
            }
            Plant::LabelWrite => refuse_the_next_label_write(lock),
            _ => {}
        }
        for turn in 0..turns {
            scene.step();
            match plant {
                Plant::Write { n, fault } if hit_at.is_none() => {
                    if let Some(&token) = write_tokens(&control).get(n - 1) {
                        fault_of(&control, mark, token, fault);
                        hit_at = Some(turn);
                    }
                }
                Plant::Read { nth, fault } if control.accepted(Operation::Write) == 0 => {
                    let tokens = read_tokens(&control);
                    for (at, &token) in tokens.iter().enumerate().skip(read) {
                        let chosen = nth.is_none_or(|nth| nth == at);
                        if chosen {
                            fault_of(&control, mark, token, fault);
                            hit_at.get_or_insert(turn);
                        }
                    }
                    read = tokens.len();
                }
                Plant::LabelWrite if hit_at.is_none() && the_label_write_was_reached() => {
                    mark.hit.set(true);
                    hit_at = Some(turn);
                }
                Plant::CommitWrite if !armed => {
                    if shard_now(lock).label.is_some() {
                        refuse_the_next_label_write(lock);
                        armed = true;
                    }
                }
                Plant::CommitWrite if hit_at.is_none() && the_label_write_was_reached() => {
                    mark.hit.set(true);
                    hit_at = Some(turn);
                }
                Plant::Mask { mask, .. } if control.accepted(Operation::Write) == 0 => {
                    let tokens = read_tokens(&control);
                    for (at, &token) in tokens.iter().enumerate().skip(read) {
                        if mask >> at & 1 == 1 {
                            fault_of(&control, mark, token, Fault::CorruptSuccess);
                            hit_at.get_or_insert(turn);
                        }
                    }
                    read = tokens.len();
                }
                Plant::Mask { write: true, .. } if !wrote => {
                    if let Some(&token) = write_tokens(&control).first() {
                        fault_of(&control, mark, token, failed_write(5));
                        wrote = true;
                    }
                }
                _ => {}
            }
            let failed = scene.soak.failure().is_some();
            let decided = control.accepted(Operation::Write) > 0 || failed || turn >= 12;
            if decided && let Some(saved) = swapped.take() {
                restore(device, saved);
            }
            if failed {
                break;
            }
            if let (Some(behind), Some(hit)) = (behind, hit_at)
                && turn >= hit + behind
            {
                break;
            }
        }
        if let Some(saved) = swapped.take() {
            restore(device, saved);
        }
        if matches!(plant, Plant::Write { .. } | Plant::Mask { write: true, .. }) {
            scene.soak.config.patience = std::time::Duration::from_millis(20);
        }
        if matches!(plant, Plant::LabelWrite | Plant::CommitWrite) {
            crate::soak::open::AT_LABEL_WRITE.with_borrow_mut(|hook| *hook = None);
        }
    }
}

fn cut_run(
    lock: &mut OwnerLock,
    device: &Media,
    form: Form,
    drive: impl FnOnce(&mut Scene<'_, '_, '_, '_>, &mut OwnerLock),
) -> Result<Seen, String> {
    let before = device.borrow().clone();
    let _gated = crate::storage::gated();
    let Opened {
        session,
        mut client,
        read,
    } = open(lock, &nvme())?;
    let taken = read.read().value().attempts;
    let (storage, arena) = fixture();
    let (disk, control) = sim_attached(config_for(7), Rc::clone(device), facts(BUFFER));
    control.state_single_reach(own(), Reach::Instance);
    let now = Rc::new(Cell::new(0));
    let clock = Stepped(OwnerClock {
        strategy: Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        },
        now: Rc::clone(&now),
    });
    let mut records = Renewal::new(&mut client);
    records.enroll(Some(read));
    let bounds = bounds_with(limits(), WIDE, 0);
    let authority = tenure(bounds, session, own(), Box::new(clock), Some(&records));
    let volume = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        authority,
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, CONFIG, Vec::new());
    soak.device = Some(control.clone());
    let mut scene = Scene {
        soak,
        records: &mut records,
        now,
    };
    drive(&mut scene, lock);
    let Scene { soak, .. } = scene;
    let mut seen = Seen {
        planted: true,
        hit: true,
        closed: false,
        failure: soak.failure(),
        line: String::new(),
        served: soak.witnesses().served,
        writes: control.accepted(Operation::Write),
        format: soak.volume.format_id(),
        label: None,
        attempts: (0, taken),
        readiness: soak.volume.readiness(),
        outcome: format!("{:?}", soak.volume.metadata_outcome()),
        roots: 0,
        kept: false,
        label_before: None,
        held_before: Vec::new(),
    };
    match form {
        Form::Lost => {}
        Form::Landed => control.execute_tick(u32::MAX),
        Form::Torn(seed) => drop(control.cut(seed)),
    }
    drop(soak);
    drop(client);
    let record = shard_now(lock);
    seen.label = record.label;
    seen.attempts.0 = record.attempts;
    seen.roots = root_sectors(device);
    seen.kept = *device.borrow() == before;
    Ok(seen)
}

fn closed_run(
    lock: &mut OwnerLock,
    device: &Media,
    roots: &[usize],
    plant: Plant,
) -> Result<Seen, String> {
    let before = device.borrow().clone();
    let mark = Mark::default();
    let driven = drive(TURNS, None, plant, device, roots, &mark);
    let run = run_over(lock, device, WIDE, driven)?;
    Ok(Seen {
        planted: plant != Plant::None,
        hit: mark.hit.get(),
        closed: true,
        failure: run.failure,
        served: run.witnesses.served,
        writes: run.writes,
        format: run.format,
        label: run.label,
        attempts: run.attempts,
        readiness: run.readiness,
        outcome: String::new(),
        roots: root_sectors(device),
        kept: *device.borrow() == before,
        line: run.line,
        label_before: None,
        held_before: Vec::new(),
    })
}

type Base = Option<(u32, Option<Label>)>;
type Runs = Vec<Result<Seen, String>>;

struct Series {
    state: std::path::PathBuf,
    lock: OwnerLock,
    device: Media,
    roots: Vec<usize>,
    base: Base,
    known: Vec<FormatId>,
    runs: Runs,
}

fn held_on(device: &Media, known: &[FormatId]) -> Vec<FormatId> {
    let bytes = device.borrow();
    let area = &bytes[..ROOT_UNITS * IO_UNIT];
    let mut held: Vec<FormatId> = known
        .iter()
        .copied()
        .filter(|id| area.windows(16).any(|window| window == id.0))
        .collect();
    held.dedup();
    held
}

impl Series {
    fn new(ground: Ground, name: &str) -> Self {
        let (state, mut lock) = scratch(&format!("oar5-{name}"));
        let device = media(MEDIA);
        let base = match ground {
            Ground::Blank => None,
            Ground::Formatted => {
                let run = run_over(&mut lock, &device, WIDE, soak_for(300)).unwrap();
                assert_eq!(run.failure, None, "premise: the ground run drains: {run:?}");
                let state = run.label.map(|label| label.state);
                assert_eq!(state, Some(LabelState::Committed), "premise: {run:?}");
                Some((run.attempts.1, run.label))
            }
            Ground::Pending => {
                let seen = cut_run(&mut lock, &device, Form::Landed, |scene, _| {
                    let control = scene.soak.device.clone().unwrap();
                    for _ in 0..400 {
                        scene.step();
                        if write_tokens(&control).len() >= 2 {
                            break;
                        }
                    }
                })
                .unwrap();
                let state = seen.label.map(|label| label.state);
                assert_eq!(state, Some(LabelState::Pending), "premise: {seen:?}");
                assert!(seen.roots >= 2, "premise: both roots landed: {seen:?}");
                Some((seen.attempts.1, seen.label))
            }
        };
        let roots = roots_on(&device);
        let known = base.iter().filter_map(|base| base.1).map(|label| label.id);
        Self {
            state,
            lock,
            roots,
            known: known.collect(),
            base,
            device,
            runs: Vec::new(),
        }
    }

    fn took(
        &mut self,
        device: &Media,
        run: Result<Seen, String>,
        before: (Option<Label>, Vec<FormatId>),
    ) {
        let run = run.map(|mut seen| {
            (seen.label_before, seen.held_before) = before;
            self.known.extend(seen.format);
            self.known.extend(seen.label.map(|label| label.id));
            seen
        });
        self.known.sort_by_key(|id| id.0);
        self.known.dedup();
        let _ = device;
        self.runs.push(run);
    }

    fn before(&self, device: &Media) -> (Option<Label>, Vec<FormatId>) {
        let label = shard_now_or_none(&self.lock).and_then(|record| record.label);
        (label, held_on(device, &self.known))
    }

    fn cut(&mut self, turns: usize, form: Form, plant: Plant, behind: Option<usize>) {
        let device = Rc::clone(&self.device);
        self.cut_on(&device, turns, form, plant, behind);
    }

    fn cut_on(
        &mut self,
        device: &Media,
        turns: usize,
        form: Form,
        plant: Plant,
        behind: Option<usize>,
    ) {
        let before = self.before(device);
        let mark = Mark::default();
        let roots = roots_on(device);
        let driven = drive(turns, behind, plant, device, &roots, &mark);
        let run = cut_run(&mut self.lock, device, form, driven).map(|seen| Seen {
            hit: plant == Plant::None || mark.hit.get(),
            ..seen
        });
        self.took(device, run, before);
    }

    fn closed_on(&mut self, device: &Media, plant: Plant, planted: bool) {
        let before = self.before(device);
        let roots = roots_on(device);
        let run = closed_run(&mut self.lock, device, &roots, plant).map(|seen| Seen {
            planted,
            hit: plant == Plant::None || seen.hit,
            ..seen
        });
        let run = run.map_err(|error| match planted {
            true => format!("planted: {error}"),
            false => error,
        });
        self.took(device, run, before);
    }

    fn closed(&mut self, plant: Plant) {
        let device = Rc::clone(&self.device);
        self.closed_on(&device, plant, true);
    }

    fn clean(&mut self) {
        let device = Rc::clone(&self.device);
        self.closed_on(&device, Plant::None, false);
    }

    fn end(self) -> (Base, Runs) {
        drop(self.lock);
        remove(&self.state);
        (self.base, self.runs)
    }
}

fn committed(label: Option<Label>) -> Option<FormatId> {
    label
        .filter(|label| label.state == LabelState::Committed)
        .map(|label| label.id)
}

fn refused_whole(failure: Option<SoakFailure>) -> bool {
    use MetadataOutcome::{BlankDevice, FormatMismatch, OtherDevice, StaleSession};
    matches!(
        failure,
        Some(SoakFailure::Metadata {
            outcome: BlankDevice | OtherDevice | StaleSession | FormatMismatch
        })
    )
}

fn judge(base: &Base, runs: &[Result<Seen, String>]) -> Vec<String> {
    let mut breaks = Vec::new();
    let mut attempt = base.as_ref().map(|base| base.0);
    let mut first = base.as_ref().and_then(|base| committed(base.1));
    for (at, run) in runs.iter().enumerate() {
        let seen = match run {
            Ok(seen) => seen,
            Err(error) if error.starts_with("planted: ") => {
                attempt = None;
                continue;
            }
            Err(error) => {
                breaks.push(format!("check 1: run {at} did not open its store: {error}"));
                attempt = None;
                continue;
            }
        };
        if let Some(before) = attempt
            && seen.attempts.1 != before + 1
        {
            let took = seen.attempts.1;
            breaks.push(format!(
                "check 4: run {at} took attempt {took} behind {before}"
            ));
        }
        if seen.attempts.0 != seen.attempts.1 {
            breaks.push(format!("check 4: run {at} left {:?}", seen.attempts));
        }
        attempt = Some(seen.attempts.1);
        let judged = matches!(
            seen.failure,
            Some(
                SoakFailure::Bytes { .. }
                    | SoakFailure::Missing { .. }
                    | SoakFailure::Cancelled { .. }
                    | SoakFailure::Untracked
                    | SoakFailure::Credits { .. }
                    | SoakFailure::Coverage { .. }
            )
        );
        if judged {
            breaks.push(format!("check 2: run {at} ended {:?}", seen.failure));
        }
        let code = reason(&seen.line);
        if !seen.planted {
            let opened = matches!(code.as_str(), "opened fresh" | "opened cold");
            let drained = lifecycle_of(&seen.line) == "drained";
            if seen.failure.is_some() || !seen.served || !drained || !opened {
                breaks.push(format!(
                    "check 1: clean run {at} ended {:?}, served {}, {code}",
                    seen.failure, seen.served
                ));
            }
        }
        let now = committed(seen.label);
        if let Some(was) = first {
            if now != Some(was) {
                breaks.push(format!("check 3: run {at} left the label {:?}", seen.label));
            }
            if seen.closed && code == "opened fresh" {
                breaks.push(format!(
                    "check 3: run {at} formatted behind a committed label"
                ));
            }
        }
        if seen.closed
            && seen.failure.is_none()
            && seen.served
            && (now.is_none() || seen.format != now)
        {
            breaks.push(format!(
                "check 3: run {at} holds {:?} under {:?}",
                seen.format, seen.label
            ));
        }
        first = first.or(now);
        if refused_whole(seen.failure) && (seen.writes != 0 || !seen.kept) {
            breaks.push(format!(
                "check 5: run {at} wrote {} behind {:?}",
                seen.writes, seen.failure
            ));
        }
        if foreign_roots(seen) {
            let said = seen.closed && refused_whole(seen.failure);
            if seen.writes != 0 || !seen.kept || seen.served || (seen.closed && !said) {
                breaks.push(format!(
                    "check 7: run {at} under {:?} over {:?} wrote {}, served {}, ended {:?}",
                    seen.label_before, seen.held_before, seen.writes, seen.served, seen.failure
                ));
            }
        }
    }
    breaks
}

fn label_class(label: Option<Label>) -> &'static str {
    match label.map(|label| label.state) {
        None => "none",
        Some(LabelState::Pending) => "pending",
        Some(LabelState::Committed) => "committed",
    }
}

fn failure_class(failure: Option<SoakFailure>) -> String {
    let Some(failure) = failure else {
        return "None".to_owned();
    };
    let text = format!("{failure:?}");
    match failure {
        SoakFailure::Metadata { .. } | SoakFailure::Records { .. } => text,
        _ => text.split([' ', '(']).next().unwrap_or("").to_owned(),
    }
}

fn class_of(run: &Result<Seen, String>) -> String {
    let seen = match run {
        Ok(seen) => seen,
        Err(error) => return format!("store[{}]", error.chars().take(80).collect::<String>()),
    };
    let start = if foreign_roots(seen) {
        "other-roots "
    } else {
        ""
    };
    let unhit = if seen.hit { "" } else { " unhit" };
    if !seen.closed {
        return format!(
            "{start}cut[{:?} {} label={} roots={} writes={}{unhit}]",
            seen.readiness,
            seen.outcome,
            label_class(seen.label),
            seen.roots,
            seen.writes.min(3),
        );
    }
    let act = seen
        .failure
        .is_some_and(|failure| failure.remedy(Reach::Instance).is_some());
    format!(
        "{start}{}[{} {} '{}' label={} served={} act={act}{unhit}]",
        if seen.planted { "planted" } else { "clean" },
        failure_class(seen.failure),
        lifecycle_of(&seen.line),
        reason(&seen.line),
        label_class(seen.label),
        seen.served,
    )
}

struct Tally {
    name: String,
    series: usize,
    runs: usize,
    other: usize,
    unhit: usize,
    breaks: Vec<String>,
    classes: BTreeMap<String, usize>,
}

impl Tally {
    fn new(name: String) -> Self {
        Self {
            name: format!("{} {name}", area()),
            series: 0,
            runs: 0,
            other: 0,
            unhit: 0,
            breaks: Vec::new(),
            classes: BTreeMap::new(),
        }
    }

    fn take(&mut self, id: &str, series: Series) {
        let (base, runs) = series.end();
        let class = runs.iter().map(class_of).collect::<Vec<_>>().join(" -> ");
        self.series += 1;
        self.runs += runs.len();
        self.other += class.matches("other-roots").count();
        self.unhit += class.matches(" unhit").count();
        if std::env::var_os("OAR5_SERIES").is_some() {
            println!("SERIES {} {id}: {class}", self.name);
        }
        *self.classes.entry(class).or_default() += 1;
        for found in judge(&base, &runs) {
            println!("BREAK {} {id}: {found}", self.name);
            self.breaks.push(format!("{id}: {found}"));
        }
    }

    fn finish(self) {
        let breaks = self.counted();
        assert!(breaks.is_empty(), "{:?}", breaks.first());
    }

    fn counted(self) -> Vec<String> {
        let name = self.name.clone();
        for (class, count) in &self.classes {
            println!("CLASS {name} {count} {class}");
        }
        println!(
            "RESULT {name} series={} runs={} other_roots={} unhit={} breaks={}",
            self.series,
            self.runs,
            self.other,
            self.unhit,
            self.breaks.len()
        );
        self.breaks
    }
}

impl Series {
    fn cut_with(
        &mut self,
        form: Form,
        driven: impl FnOnce(&mut Scene<'_, '_, '_, '_>, &mut OwnerLock),
    ) {
        let device = Rc::clone(&self.device);
        let before = self.before(&device);
        let run = cut_run(&mut self.lock, &device, form, driven);
        self.took(&device, run, before);
    }

    fn mend(&self) {
        if shard_now_or_none(&self.lock).is_some() {
            shard_mode(&self.lock, 0o600);
        }
    }
}

fn assumed() -> impl Drop {
    crate::storage::device::assume_supplies(DeviceKind::Nvme)
}

fn live(soak: &SimSoak<'_, '_>) -> bool {
    soak.volume.readiness() == Readiness::Live
}

fn first_live(ground: Ground, name: &str) -> (usize, usize) {
    let mut series = Series::new(ground, name);
    let device = Rc::clone(&series.device);
    let found = Cell::new(None);
    let run = run_over(&mut series.lock, &device, WIDE, |scene, _| {
        let control = scene.soak.device.clone().unwrap();
        for turn in 0..TURNS {
            scene.step();
            if live(&scene.soak) {
                found.set(Some((turn + 1, control.accepted(Operation::Write))));
                break;
            }
        }
    })
    .unwrap();
    let _ = series.end();
    found
        .get()
        .unwrap_or_else(|| panic!("premise: a clean run goes live: {run:?}"))
}

#[test]
fn trace_of_a_clean_run_on_each_ground() {
    trace();
}

fn trace() {
    let _assumed = assumed();
    let area = area();
    for ground in [Ground::Blank, Ground::Formatted, Ground::Pending] {
        let mut series = Series::new(ground, &format!("trace-{ground:?}"));
        println!(
            "TRACE {area} {ground:?} ground: roots at units {:?}, base {:?}",
            series.roots, series.base
        );
        let device = Rc::clone(&series.device);
        let run = run_over(&mut series.lock, &device, WIDE, |scene, lock| {
            let control = scene.soak.device.clone().unwrap();
            let mut last = String::new();
            let mut roots = root_area(&device);
            for turn in 0..TURNS {
                scene.step();
                let line = format!(
                    "{:?} {:?} label={} reads={} writes={} pending={} roots={:?} sectors={} live={}",
                    scene.soak.volume.readiness(),
                    scene.soak.metadata_outcome(),
                    label_class(shard_now(lock).label),
                    control.accepted(Operation::Read),
                    control.accepted(Operation::Write),
                    control.pending(),
                    roots_on(&device),
                    root_sectors(&device),
                    live(&scene.soak),
                );
                if line != last && turn < 80 {
                    println!("TRACE {area} {ground:?} turn {turn}: {line}");
                    last = line;
                }
                let now = root_area(&device);
                if now != roots {
                    println!("TRACE {area} {ground:?} turn {turn}: the root area changed");
                    roots = now;
                }
            }
            println!("TRACE {area} {ground:?} at the last turn: writes={}", control.accepted(Operation::Write));
        })
        .unwrap();
        println!(
            "TRACE {area} {ground:?} end: {:?} {} attempts {:?} writes {}",
            run.failure,
            reason(&run.line),
            run.attempts,
            run.writes
        );
        println!(
            "TRACE {area} {ground:?} first live: {:?}",
            first_live(ground, &format!("trace-live-{ground:?}"))
        );
        let _ = series.end();
    }
}

fn k(ground: Ground, form: Form) {
    let _assumed = assumed();
    let tag = format!("k-{ground:?}-{form:?}").to_lowercase();
    let bound = first_live(ground, &format!("{tag}-probe")).0 + 40;
    let mut tally = Tally::new(format!("K {ground:?} {form:?}"));
    for turn in 0..=bound {
        let mut series = Series::new(ground, &format!("{tag}-{turn}"));
        series.cut(turn, form, Plant::None, None);
        series.clean();
        series.clean();
        tally.take(&format!("t={turn}"), series);
    }
    tally.finish();
}

macro_rules! cases {
    ($family:ident: $($name:ident($($argument:expr),*)),* $(,)?) => {
        $(#[test]
        fn $name() {
            $family($($argument),*);
        })*
    };
}

cases!(k:
    k_blank_lost(Ground::Blank, Form::Lost),
    k_blank_landed(Ground::Blank, Form::Landed),
    k_formatted_lost(Ground::Formatted, Form::Lost),
    k_formatted_landed(Ground::Formatted, Form::Landed),
    k_pending_lost(Ground::Pending, Form::Lost),
    k_pending_landed(Ground::Pending, Form::Landed),
);

fn k2(chunk: usize) {
    const CHUNKS: usize = 14;
    let _assumed = assumed();
    let bound = first_live(Ground::Blank, &format!("k2-{chunk}-probe")).0 + 40;
    let mut tally = Tally::new(format!("K2 chunk {chunk}"));
    let forms = [Form::Lost, Form::Landed];
    for first in (0..=bound).filter(|turn| turn % CHUNKS == chunk) {
        for second in 0..=bound {
            for (a, b) in forms
                .iter()
                .flat_map(|a| forms.iter().map(move |b| (*a, *b)))
            {
                let name = format!("k2-{first}-{second}-{a:?}{b:?}").to_lowercase();
                let mut series = Series::new(Ground::Blank, &name);
                series.cut(first, a, Plant::None, None);
                series.cut(second, b, Plant::None, None);
                series.clean();
                series.clean();
                tally.take(&format!("t=({first},{second}) {a:?} {b:?}"), series);
            }
        }
    }
    tally.finish();
}

cases!(k2:
    k2_00(0), k2_01(1), k2_02(2), k2_03(3), k2_04(4), k2_05(5), k2_06(6),
    k2_07(7), k2_08(8), k2_09(9), k2_10(10), k2_11(11), k2_12(12), k2_13(13),
);

fn w(ground: Ground, cut: bool) {
    let _assumed = assumed();
    let tag = format!("w-{ground:?}-{cut}").to_lowercase();
    let writes = first_live(ground, &format!("{tag}-probe")).1 + 8;
    let faults = [
        failed_write(5),
        Fault::DropCommand,
        Fault::DropCompletion,
        Fault::Omit(Omission::Episode),
    ];
    let mut tally = Tally::new(format!("W {ground:?} cut={cut}"));
    for n in 1..=writes {
        for (at, fault) in faults.into_iter().enumerate() {
            let mut series = Series::new(ground, &format!("{tag}-{n}-{at}"));
            let plant = Plant::Write { n, fault };
            match cut {
                true => series.cut(TURNS, Form::Lost, plant, Some(5)),
                false => series.closed(plant),
            }
            series.clean();
            series.clean();
            tally.take(&format!("n={n} {fault:?}"), series);
        }
    }
    tally.finish();
}

cases!(w:
    w_blank_closed(Ground::Blank, false),
    w_blank_cut(Ground::Blank, true),
    w_formatted_closed(Ground::Formatted, false),
    w_formatted_cut(Ground::Formatted, true),
    w_pending_closed(Ground::Pending, false),
    w_pending_cut(Ground::Pending, true),
);

fn r(ground: Ground, cut: bool) {
    let _assumed = assumed();
    let tag = format!("r-{ground:?}-{cut}").to_lowercase();
    let faults = [
        failed_write(5),
        Fault::Short { units: 0 },
        Fault::PartialReadFailure { sectors: 1 },
        Fault::CorruptSuccess,
    ];
    let mut plants = Vec::new();
    for nth in (0..8).map(Some).chain([None]) {
        plants.extend(faults.into_iter().map(|fault| Plant::Read { nth, fault }));
    }
    for which in [Which::First, Which::Second, Which::Every] {
        for image in [Image::Zero, Image::OtherRoot, Image::Payload] {
            if SEALED.get() {
                continue;
            }
            if ground == Ground::Formatted || image != Image::Payload {
                plants.push(Plant::Unit { which, image });
            }
        }
    }
    let mut tally = Tally::new(format!("R {ground:?} cut={cut}"));
    for (at, plant) in plants.into_iter().enumerate() {
        let mut series = Series::new(ground, &format!("{tag}-{at}"));
        match cut {
            true => series.cut(TURNS, Form::Lost, plant, Some(5)),
            false => series.closed(plant),
        }
        series.clean();
        series.clean();
        tally.take(&format!("{plant:?}"), series);
    }
    tally.finish();
}

cases!(r:
    r_formatted_closed(Ground::Formatted, false),
    r_formatted_cut(Ground::Formatted, true),
    r_pending_closed(Ground::Pending, false),
    r_pending_cut(Ground::Pending, true),
);

fn s(ground: Ground, cut: bool, mend: bool) {
    let _assumed = assumed();
    let tag = format!("s-{ground:?}-{cut}-{mend}").to_lowercase();
    let mut tally = Tally::new(format!("S {ground:?} cut={cut} mend={mend}"));
    let mut series = Series::new(ground, &tag);
    match cut {
        true => series.cut(TURNS, Form::Lost, Plant::LabelWrite, Some(5)),
        false => series.closed(Plant::LabelWrite),
    }
    if !mend {
        let device = Rc::clone(&series.device);
        series.closed_on(&device, Plant::None, true);
    }
    series.mend();
    series.clean();
    series.clean();
    tally.take("label write refused", series);
    tally.finish();
}

cases!(s:
    s_blank_closed(Ground::Blank, false, true),
    s_blank_cut(Ground::Blank, true, true),
    s_blank_closed_unmended(Ground::Blank, false, false),
    s_pending_closed(Ground::Pending, false, true),
    s_pending_cut(Ground::Pending, true, true),
    s_pending_closed_unmended(Ground::Pending, false, false),
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Own {
    Fresh,
    Bumped,
    PendingBlank,
    PendingRoots,
    Committed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Other {
    Committed,
    PendingRoots,
    OneRoot,
}

fn own_series(own: Own, name: &str) -> Series {
    let ground = match own {
        Own::Fresh | Own::Bumped | Own::PendingBlank => Ground::Blank,
        Own::PendingRoots => Ground::Pending,
        Own::Committed => Ground::Formatted,
    };
    let mut series = Series::new(ground, name);
    match own {
        Own::Bumped => series.cut(0, Form::Lost, Plant::None, None),
        Own::PendingBlank => series.cut_with(Form::Lost, |scene, lock| {
            for _ in 0..400 {
                scene.step();
                if shard_now(lock).label.is_some() {
                    break;
                }
            }
        }),
        Own::Fresh | Own::PendingRoots | Own::Committed => {}
    }
    series
}

fn other_series(other: Other, name: &str) -> Series {
    let ground = match other {
        Other::Committed => Ground::Formatted,
        Other::PendingRoots => Ground::Pending,
        Other::OneRoot => Ground::Blank,
    };
    let mut series = Series::new(ground, name);
    if other == Other::OneRoot {
        series.cut_with(Form::Landed, |scene, _| {
            let control = scene.soak.device.clone().unwrap();
            for _ in 0..400 {
                scene.step();
                if !write_tokens(&control).is_empty() {
                    break;
                }
            }
        });
        assert!(
            root_sectors(&series.device) >= 1,
            "premise: one root landed"
        );
    }
    series
}

fn l(cut: Option<Form>) {
    let _assumed = assumed();
    let owns = [
        Own::Fresh,
        Own::Bumped,
        Own::PendingBlank,
        Own::PendingRoots,
        Own::Committed,
    ];
    let others = [Other::Committed, Other::PendingRoots, Other::OneRoot];
    let turns: Vec<Option<usize>> = match cut {
        None => vec![None],
        Some(_) => (0..=20).map(Some).collect(),
    };
    let mut tally = Tally::new(format!("L cut={cut:?}"));
    for (o, own) in owns.into_iter().enumerate() {
        for (p, other) in others.into_iter().enumerate() {
            for turn in &turns {
                let name = format!("l-{o}-{p}-{}-{}", cut.is_some(), turn.unwrap_or(999));
                let mut series = own_series(own, &name);
                let foreign = other_series(other, &format!("{name}-o"));
                series.known.extend(foreign.known.iter().copied());
                let device = Rc::clone(&foreign.device);
                match (cut, turn) {
                    (Some(form), Some(turn)) => {
                        series.cut_on(&device, *turn, form, Plant::None, None);
                    }
                    _ => series.closed_on(&device, Plant::None, true),
                }
                series.clean();
                series.clean();
                tally.take(&format!("{own:?} over {other:?} t={turn:?}"), series);
                let _ = foreign.end();
            }
        }
    }
    tally.finish();
}

cases!(l:
    l_closed(None),
    l_cut_lost(Some(Form::Lost)),
    l_cut_landed(Some(Form::Landed)),
);

impl Series {
    fn late(&mut self, turn: usize, stale: &[(usize, Vec<u8>)]) {
        let device = Rc::clone(&self.device);
        let before = self.before(&device);
        let image = device.borrow().clone();
        let run = run_over(&mut self.lock, &device, WIDE, |scene, _| {
            for at in 0..TURNS {
                if at == turn {
                    restore(&device, stale.to_vec());
                }
                scene.step();
                if scene.soak.failure().is_some() {
                    break;
                }
            }
        });
        let run = run.map(|run| Seen {
            planted: true,
            hit: true,
            closed: true,
            failure: run.failure,
            served: run.witnesses.served,
            writes: run.writes,
            format: run.format,
            label: run.label,
            attempts: run.attempts,
            readiness: run.readiness,
            outcome: String::new(),
            roots: root_sectors(&device),
            kept: *device.borrow() == image,
            line: run.line,
            label_before: None,
            held_before: Vec::new(),
        });
        self.took(
            &device,
            run.map_err(|error| format!("planted: {error}")),
            before,
        );
    }
}

fn root_area(device: &Media) -> Vec<u8> {
    device.borrow()[..ROOT_UNITS * IO_UNIT].to_vec()
}

fn x(ground: Ground, second: bool) {
    let _assumed = assumed();
    let tag = format!("x-{ground:?}-{second}").to_lowercase();
    let mut tally = Tally::new(format!("X {ground:?} second={second}"));
    for turn in 0..=30 {
        let mut series = Series::new(ground, &format!("{tag}-{turn}"));
        let wanted = if second { 2 } else { 1 };
        let mut kept = root_area(&series.device);
        series.cut_with(Form::Lost, |scene, _| {
            let control = scene.soak.device.clone().unwrap();
            for _ in 0..400 {
                scene.step();
                if write_tokens(&control).len() >= wanted {
                    break;
                }
            }
            if second {
                kept = root_area(&device_of(scene));
            }
            control.execute_tick(u32::MAX);
        });
        let landed = root_area(&series.device);
        let stale: Vec<(usize, Vec<u8>)> = (0..ROOT_UNITS)
            .filter(|&at| kept[unit(at)] != landed[unit(at)])
            .map(|at| (at, landed[unit(at)].to_vec()))
            .collect();
        assert_eq!(stale.len(), 1, "premise: one root unit landed at the cut");
        series.device.borrow_mut()[..ROOT_UNITS * IO_UNIT].copy_from_slice(&kept);
        series.late(turn, &stale);
        series.clean();
        series.clean();
        tally.take(&format!("t={turn}"), series);
    }
    let _ = tally.counted();
}

fn device_of(scene: &Scene<'_, '_, '_, '_>) -> Media {
    scene.soak.device.clone().unwrap().shared_media()
}

cases!(x:
    x_blank_first(Ground::Blank, false),
    x_blank_second(Ground::Blank, true),
    x_formatted_first(Ground::Formatted, false),
    x_formatted_second(Ground::Formatted, true),
    x_pending_first(Ground::Pending, false),
    x_pending_second(Ground::Pending, true),
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Root {
    Own,
    Other,
    Third,
    Blank,
}

fn m() {
    let _assumed = assumed();
    let owns = [
        Own::Fresh,
        Own::Bumped,
        Own::PendingBlank,
        Own::PendingRoots,
        Own::Committed,
    ];
    let pairs = [
        (Root::Own, Root::Other),
        (Root::Other, Root::Own),
        (Root::Other, Root::Other),
        (Root::Other, Root::Third),
        (Root::Blank, Root::Other),
        (Root::Other, Root::Blank),
        (Root::Own, Root::Blank),
        (Root::Blank, Root::Own),
        (Root::Own, Root::Own),
    ];
    let mut tally = Tally::new("M".to_owned());
    for (o, own) in owns.into_iter().enumerate() {
        for (p, (a, b)) in pairs.into_iter().enumerate() {
            let rooted = matches!(own, Own::PendingRoots | Own::Committed);
            if !rooted && (a == Root::Own || b == Root::Own) {
                continue;
            }
            let name = format!("m-{o}-{p}");
            let mut series = own_series(own, &name);
            let other = other_series(Other::Committed, &format!("{name}-o"));
            let third = other_series(Other::Committed, &format!("{name}-t"));
            series
                .known
                .extend(other.known.iter().chain(&third.known).copied());
            let image = |root: Root, slot: usize| match root {
                Root::Own => series.device.borrow()[unit(slot)].to_vec(),
                Root::Other => other.device.borrow()[unit(slot)].to_vec(),
                Root::Third => third.device.borrow()[unit(slot)].to_vec(),
                Root::Blank => vec![0; IO_UNIT],
            };
            let mixed = media(MEDIA);
            let images = [image(a, 0), image(b, 1)];
            for (slot, image) in images.iter().enumerate() {
                mixed.borrow_mut()[unit(slot)].copy_from_slice(image);
            }
            series.closed_on(&mixed, Plant::None, true);
            series.clean();
            series.clean();
            tally.take(&format!("{own:?} over ({a:?}, {b:?})"), series);
            let _ = other.end();
            let _ = third.end();
        }
    }
    tally.finish();
}

#[test]
fn m_pairs() {
    m();
}

fn k_long(form: Form) {
    let _assumed = assumed();
    let tag = format!("kl-{form:?}")
        .to_lowercase()
        .replace(['(', ')'], "-");
    let mut tally = Tally::new(format!("KL {form:?}"));
    for turn in (54..=TURNS).step_by(2) {
        let mut series = Series::new(Ground::Blank, &format!("{tag}-{turn}"));
        series.cut(turn, form, Plant::None, None);
        series.clean();
        series.clean();
        tally.take(&format!("t={turn}"), series);
    }
    tally.finish();
}

cases!(k_long:
    k_long_lost(Form::Lost),
    k_long_landed(Form::Landed),
    k_long_torn(Form::Torn(7)),
);

fn k_torn(ground: Ground) {
    let _assumed = assumed();
    let tag = format!("kt-{ground:?}").to_lowercase();
    let bound = first_live(ground, &format!("{tag}-probe")).0 + 40;
    let mut tally = Tally::new(format!("KT {ground:?}"));
    for turn in 0..=bound {
        for seed in 1..=8 {
            let mut series = Series::new(ground, &format!("{tag}-{turn}-{seed}"));
            series.cut(turn, Form::Torn(seed), Plant::None, None);
            series.clean();
            series.clean();
            tally.take(&format!("t={turn} seed={seed}"), series);
        }
    }
    tally.finish();
}

cases!(k_torn:
    k_torn_blank(Ground::Blank),
    k_torn_formatted(Ground::Formatted),
    k_torn_pending(Ground::Pending),
);

macro_rules! sealed_cases {
    ($($name:ident => $run:expr),* $(,)?) => {
        $(#[test]
        fn $name() {
            sealed(|| $run);
        })*
    };
}

sealed_cases!(
    sealed_trace => trace(),
    sealed_k_blank_lost => k(Ground::Blank, Form::Lost),
    sealed_k_blank_landed => k(Ground::Blank, Form::Landed),
    sealed_k_formatted_lost => k(Ground::Formatted, Form::Lost),
    sealed_k_formatted_landed => k(Ground::Formatted, Form::Landed),
    sealed_k_pending_lost => k(Ground::Pending, Form::Lost),
    sealed_k_pending_landed => k(Ground::Pending, Form::Landed),
    sealed_k_torn_blank => k_torn(Ground::Blank),
    sealed_k_torn_formatted => k_torn(Ground::Formatted),
    sealed_k_torn_pending => k_torn(Ground::Pending),
    sealed_k_long_torn => k_long(Form::Torn(7)),
    sealed_w_blank_closed => w(Ground::Blank, false),
    sealed_w_blank_cut => w(Ground::Blank, true),
    sealed_w_formatted_closed => w(Ground::Formatted, false),
    sealed_w_formatted_cut => w(Ground::Formatted, true),
    sealed_w_pending_closed => w(Ground::Pending, false),
    sealed_w_pending_cut => w(Ground::Pending, true),
    sealed_r_formatted_closed => r(Ground::Formatted, false),
    sealed_r_formatted_cut => r(Ground::Formatted, true),
    sealed_r_pending_closed => r(Ground::Pending, false),
    sealed_r_pending_cut => r(Ground::Pending, true),
    sealed_l_closed => l(None),
    sealed_l_cut_lost => l(Some(Form::Lost)),
    sealed_l_cut_landed => l(Some(Form::Landed)),
    sealed_k2_00 => k2(0),
    sealed_k2_01 => k2(1),
    sealed_k2_02 => k2(2),
    sealed_k2_03 => k2(3),
    sealed_k2_04 => k2(4),
    sealed_k2_05 => k2(5),
    sealed_k2_06 => k2(6),
    sealed_k2_07 => k2(7),
    sealed_k2_08 => k2(8),
    sealed_k2_09 => k2(9),
    sealed_k2_10 => k2(10),
    sealed_k2_11 => k2(11),
    sealed_k2_12 => k2(12),
    sealed_k2_13 => k2(13),
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    Cut,
    Refused,
    Committed,
}

fn left_series(left: Left, name: &str) -> Series {
    match left {
        Left::Cut => Series::new(Ground::Pending, name),
        Left::Committed => Series::new(Ground::Formatted, name),
        Left::Refused => {
            let mut series = Series::new(Ground::Blank, name);
            series.closed(Plant::CommitWrite);
            series.mend();
            let label = shard_now(&series.lock).label.map(|label| label.state);
            assert_eq!(
                label,
                Some(LabelState::Pending),
                "premise: the commit was refused"
            );
            assert!(
                root_sectors(&series.device) >= 2,
                "premise: both roots landed"
            );
            series
        }
    }
}

fn reads() -> usize {
    if SEALED.get() { 5 } else { 8 }
}

fn p_subsets() {
    let _assumed = assumed();
    let mut tally = Tally::new("P subsets".to_owned());
    for mask in 1..1u16 << reads() {
        let mut series = left_series(Left::Cut, &format!("p1-{mask}"));
        series.closed(Plant::Mask { mask, write: false });
        series.clean();
        series.clean();
        tally.take(&format!("mask={mask:#010b}"), series);
    }
    tally.finish();
}

fn p_cut(left: Left) {
    let _assumed = assumed();
    let mask = (1u16 << reads()) - 1;
    let mut tally = Tally::new(format!("P cut {left:?}"));
    for turn in 0..=20 {
        for form in [Form::Lost, Form::Landed, Form::Torn(3)] {
            let mut series = left_series(left, &format!("p2-{turn}"));
            series.cut(turn, form, Plant::Mask { mask, write: false }, None);
            series.clean();
            series.clean();
            tally.take(&format!("t={turn} {form:?}"), series);
        }
    }
    let _ = tally.counted();
}

fn p_write(left: Left) {
    let _assumed = assumed();
    let mask = (1u16 << reads()) - 1;
    let mut tally = Tally::new(format!("P write {left:?}"));
    let mut series = left_series(left, "p3");
    series.closed(Plant::Mask { mask, write: true });
    series.clean();
    series.clean();
    tally.take("every read wrong, the first write failed", series);
    let _ = tally.counted();
}

fn p_zero(left: Left) {
    let _assumed = assumed();
    let mut tally = Tally::new(format!("P zero {left:?}"));
    let plant = Plant::Unit {
        which: Which::Every,
        image: Image::Zero,
    };
    for turn in 0..=20 {
        let mut series = left_series(left, &format!("p4-{turn}"));
        series.cut(turn, Form::Lost, plant, None);
        series.clean();
        series.clean();
        tally.take(&format!("t={turn}"), series);
    }
    let _ = tally.counted();
}

cases!(p_cut: p_cut_cut(Left::Cut), p_cut_refused(Left::Refused), p_cut_committed(Left::Committed));
cases!(p_write: p_write_cut(Left::Cut), p_write_refused(Left::Refused), p_write_committed(Left::Committed));
cases!(p_zero: p_zero_cut(Left::Cut), p_zero_refused(Left::Refused), p_zero_committed(Left::Committed));

#[test]
fn p_subsets_atomic() {
    p_subsets();
}

sealed_cases!(
    sealed_p_subsets => p_subsets(),
    sealed_p_cut_cut => p_cut(Left::Cut),
    sealed_p_cut_refused => p_cut(Left::Refused),
    sealed_p_cut_committed => p_cut(Left::Committed),
    sealed_p_write_cut => p_write(Left::Cut),
    sealed_p_write_refused => p_write(Left::Refused),
    sealed_p_write_committed => p_write(Left::Committed),
);

fn a(first_sealed: bool) {
    use crate::storage::device::BlockWrite;
    use crate::storage::volume_fixture::OneBlock;
    let _assumed = assumed();
    let hold = |on: bool| on.then(|| OneBlock::hold(BlockWrite::Sealed));
    let mut tally = Tally::new(format!("A first_sealed={first_sealed}"));
    for ground in [Ground::Formatted, Ground::Pending] {
        let mut series = {
            let _held = hold(first_sealed);
            Series::new(ground, &format!("a-{ground:?}"))
        };
        {
            let _held = hold(!first_sealed);
            let device = Rc::clone(&series.device);
            series.closed_on(&device, Plant::None, true);
        }
        {
            let _held = hold(first_sealed);
            series.clean();
            series.clean();
        }
        tally.take(&format!("{ground:?}"), series);
    }
    let _ = tally.counted();
}

cases!(a: a_atomic_first(false), a_sealed_first(true));

fn redrawn(left: Left, form: Form) {
    let _assumed = assumed();
    let mut tally = Tally::new(format!("redrawn {left:?} {form:?}"));
    let mut series = left_series(left, "redrawn");
    let first = shard_now(&series.lock)
        .label
        .expect("premise: a pending label");
    let turns = first_live(Ground::Pending, "redrawn-probe").0 - 2;
    series.cut(
        turns,
        form,
        Plant::Mask {
            mask: 0b11,
            write: false,
        },
        None,
    );
    let second = shard_now(&series.lock)
        .label
        .expect("premise: a pending label");
    assert_eq!(
        second.state,
        LabelState::Pending,
        "premise: the run drew a label"
    );
    assert_ne!(second.id, first.id, "premise: the run drew a new ID");
    let held = held_on(&series.device, &[first.id, second.id]);
    assert_eq!(
        held,
        [first.id],
        "premise: the device holds the first ID's roots alone"
    );
    series.clean();
    series.clean();
    tally.take(
        "two wrong root reads and a cut behind the new label",
        series,
    );
    tally.finish();
}

#[test]
fn the_own_volume_behind_two_wrong_root_reads_and_a_cut_behind_the_redrawn_label_is_soaked_again() {
    redrawn(Left::Refused, Form::Lost);
}

#[test]
fn the_own_volume_behind_a_cut_two_wrong_root_reads_and_a_cut_behind_the_redrawn_label_is_soaked_again()
 {
    redrawn(Left::Cut, Form::Lost);
}
