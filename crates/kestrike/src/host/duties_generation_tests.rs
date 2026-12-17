//! The sweep runs a supersession after a power cut and the loss of the serving device.
//!
//! A tenure of generation `g` enrolls its device, serves FILLs and INVALIDATEs, captures and publishes, and loses
//! power at a round. The device is then lost: the owner's host starts over a blank device and its bring-up ends at
//! the committed label's refusal. That open outcome is the evidence of [`Reconciler::supersede`], whose successor
//! write starts generation `g + 1` on the same host under another volume name. The successor's host enrolls a
//! blank device and serves a tenure of its own.
//!
//! The marks:
//!
//! - SERVED-OLD: a GET at `g + 1` answers with bytes ahead of the successor's first FILL, or the cut's device
//!   under the new name reaches `Live` or changes a byte.
//! - REFILL: the successor's tenure acknowledges a FILL of an object whose INVALIDATE generation `g` acknowledged
//!   behind its coverage page. Each FILL of the sweep carries a version inside the covered interval.
//! - STUCK: the evidence's step does not start the generation, or the successor's host over a blank device ends
//!   three starts short of `Live`.
//! - RETURN: the owner of `g`, started over its own device behind the successor write, reaches `Live`, commits a
//!   store write or changes a byte of the device.
//! - The ledger's marks of the successor's own restart: PREFIX, DURABLE, BYTES and COVERED.

use super::single_reach_tests::{blank, reach_of, sealing, single_store};
use super::*;
use crate::failover::loss::Evidence;
use crate::failover::reconcile::{Reconciler, Successor, Supersession};
use crate::failover::records::{LabelState, VolumeId};
use crate::host::recover_reach_tests::{Locals, Staged, as_successor, logged, successor_volume};
use crate::host::serve::loop_tests::{Stopping, WRITE_STOP};
use crate::net::ownership::ShardGeneration;
use crate::storage::MetadataOutcome;
use crate::storage::store::WatermarkLog;
use crate::storage::store::sim::AsReconciler;

thread_local! {
    static ENDS: RefCell<BTreeMap<String, u64>> = const { RefCell::new(BTreeMap::new()) };
    /// The defect a control plants in the generation change.
    static DEFECT: Cell<Option<Defect>> = const { Cell::new(None) };
}

/// A defect a control plants in the generation change.
#[derive(Clone, Copy, Debug)]
enum Defect {
    /// The start of the cut's device under the new name decides its roots with the label ignored.
    IgnoresLabel,
    /// The step runs under this plant of the successor rule and its write.
    Step(crate::failover::loss::tests::Plant),
}

/// Runs `body` with `defect` planted.
fn defective<R>(defect: Defect, body: impl FnOnce() -> R) -> R {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            DEFECT.set(None);
        }
    }
    DEFECT.set(Some(defect));
    let _cleared = Cleared;
    body()
}

fn count(key: String) {
    count_by(key, 1);
}

fn count_by(key: String, times: u64) {
    ENDS.with_borrow_mut(|ends| *ends.entry(key).or_default() += times);
}

fn ends() -> BTreeMap<String, u64> {
    ENDS.with_borrow_mut(std::mem::take)
}

/// A log that holds the watermark `log` holds and shares nothing with it.
fn copied_log(log: &MemLog) -> MemLog {
    let mut copy = MemLog::default();
    copy.record(&log.held()).expect("a log's record");
    copy
}

/// One start of the staged single-reach host.
enum Started {
    Live(BTreeMap<u8, Got>, String),
    Short(Exit, Option<MetadataOutcome>),
    /// The recovery sequence ended ahead of a tenure, with the panic's text.
    Ended(String),
}

impl Started {
    fn end(&self) -> String {
        match self {
            Self::Live(served, reason) => {
                let shown = served.values().filter(|got| **got != Got::Missing).count();
                format!("Live {reason} serving {shown}")
            }
            Self::Short(exit, outcome) => {
                let exit: String = format!("{exit:?}")
                    .chars()
                    .take_while(|c| *c != ' ')
                    .collect();
                format!("Short {exit} {outcome:?}")
            }
            Self::Ended(panic) => {
                if let Some((_, error)) = panic.split_once("`Err` value: ") {
                    return format!("Ended the role read failed {error}");
                }
                let at = panic
                    .find("the sequence ended")
                    .or(panic.find("the role waits"));
                let text: String = panic[at.unwrap_or(0)..].chars().take(70).collect();
                format!("Ended {text}")
            }
        }
    }
}

/// The staged host's start over `device` and the store's records, with a GET of every key at `Live`.
fn started(store: &Shared, device: &Media) -> Started {
    let volume = (store.clone(), device.clone());
    let ran = crate::sim::unwind::caught(|| {
        replaying(|| {
            crate::host::serve::loop_tests::staged_single(
                volume,
                MADE.get().unwrap_or(plain_storage),
                |staged| match staged {
                    Err((exit, outcome)) => Started::Short(exit, outcome),
                    Ok(stage) => match read_keys(stage) {
                        Opened::Live { reason, served, .. } => Started::Live(served, reason),
                        other => Started::Ended(format!("{other:?}")),
                    },
                },
            )
        })
    });
    ran.unwrap_or_else(Started::Ended)
}

/// The volume name of the `nth` generation change of a sweep's history, counted from zero.
fn volume_of(nth: usize) -> VolumeId {
    match nth {
        0 => successor_volume(),
        _ => VolumeId::new(&format!("vol-0c0ff{nth:02x}")).expect("a volume name"),
    }
}

/// The successor generation the step names behind `held`: the same host under the volume name `volume`.
fn successor_of(held: &ShardRecord, volume: VolumeId) -> Successor {
    Successor {
        generation: ShardGeneration::new(held.generation.get() + 1).expect("a next generation"),
        volume,
        host: held.owner,
        layout: layout(),
        era: crate::failover::fresh::tests::volume_record().events[0].era,
    }
}

/// What a bring-up that ended at a label's refusal read: its outcome, the record's label and the refusing tenure.
#[derive(Clone, Copy)]
struct Seen {
    outcome: MetadataOutcome,
    held: ShardRecord,
    tenure: crate::failover::retire::Target,
}

/// The owner of generation `g` where an earlier generation change of the sweep's history named it: the volume
/// name that change gave it and its host-local records. `None` is the fixture's own host.
type Owner = Option<(VolumeId, Locals)>;

/// Runs `body` as the host `owner`, whose recovery sequence's client opens over `log` where one is carried.
fn owned<R>(owner: &Owner, log: Option<&MemLog>, body: impl FnOnce() -> R) -> R {
    match (owner, log) {
        (Some((volume, local)), _) => {
            let staged = Staged {
                local: local.clone(),
                log: log.cloned(),
                volume: Some(*volume),
            };
            as_successor(&staged, body)
        }
        (None, Some(log)) => logged(log, body),
        (None, None) => body(),
    }
}

/// One store and, where the host's watermark log is carried, that log, with the owner of generation `g` and the
/// volume name of `g + 1`. A fork holds copies of the store and the log.
struct Timeline {
    store: Shared,
    log: Option<MemLog>,
    owner: Owner,
    next: VolumeId,
}

impl Timeline {
    fn fork(&self) -> Self {
        self.over(copied_store(&self.store), self.log.as_ref().map(copied_log))
    }

    /// This timeline's owner and successor over `store` and `log`.
    fn over(&self, store: Shared, log: Option<MemLog>) -> Self {
        Self {
            store,
            log,
            owner: self.owner.clone(),
            next: self.next,
        }
    }

    /// Runs `body` as the host of generation `g`.
    fn as_owner<R>(&self, body: impl FnOnce(&Shared) -> R) -> R {
        owned(&self.owner, self.log.as_ref(), || body(&self.store))
    }

    /// Runs `body` as the successor generation's host, whose host-local records are `local`.
    fn as_next<R>(&self, local: &Locals, body: impl FnOnce(&Shared) -> R) -> R {
        let staged = Staged {
            local: local.clone(),
            log: self.log.clone(),
            volume: Some(self.next),
        };
        as_successor(&staged, || body(&self.store))
    }

    /// The owner's host starts over a blank device.
    fn lost(&self) -> (Started, Option<Seen>) {
        self.lost_over(&blank())
    }

    /// The owner's host starts over `device`, which is not its own.
    fn lost_over(&self, device: &Media) -> (Started, Option<Seen>) {
        let start = self.as_owner(|store| started(store, device));
        let seen = match &start {
            Started::Short(Exit::Held { recovery }, Some(outcome)) => Some(Seen {
                outcome: *outcome,
                held: stored_record(&self.store),
                tenure: *recovery,
            }),
            Started::Live(..) | Started::Short(..) | Started::Ended(_) => None,
        };
        (start, seen)
    }

    /// The reconciler's step on the evidence of `seen`: `Started`, `Retained`, the step's error, or `stopped`
    /// where the process ended at a store write under [`WRITE_STOP`].
    fn step(&self, seen: &Seen) -> String {
        let Some(evidence) = Evidence::opened(seen.outcome, seen.held.label, seen.tenure) else {
            return "no evidence".to_owned();
        };
        let log = self.log.clone().unwrap_or_default();
        let store = Stopping(self.store.clone());
        let ran = crate::sim::unwind::caught(|| {
            let client = Client::open(AsReconciler(store), log).expect("the step's client");
            let successor = successor_of(&seen.held, self.next);
            let step = || Reconciler::new(client).supersede(shard(), evidence, successor);
            match DEFECT.get() {
                Some(Defect::Step(plant)) => crate::failover::loss::tests::with_plant(plant, step),
                Some(Defect::IgnoresLabel) | None => step(),
            }
        });
        match ran {
            Ok(Ok(Supersession::Started(_))) => "Started".to_owned(),
            Ok(Ok(Supersession::Retained)) => "Retained".to_owned(),
            Ok(Err(error)) => format!("Err({error:?})"),
            Err(_) => "stopped".to_owned(),
        }
    }

    /// The successor's resume with no evidence: `Started`, `Retained`, the entry's error, or `stopped`.
    fn resume(&self, held: &ShardRecord) -> String {
        let log = self.log.clone().unwrap_or_default();
        let store = Stopping(self.store.clone());
        let successor = successor_of(held, self.next);
        let ran = crate::sim::unwind::caught(|| {
            let client = Client::open(AsReconciler(store), log).expect("the resume's client");
            Reconciler::new(client).resume(shard(), successor)
        });
        match ran {
            Ok(Ok(Supersession::Started(_))) => "Started".to_owned(),
            Ok(Ok(Supersession::Retained)) => "Retained".to_owned(),
            Ok(Err(error)) => format!("Err({error:?})"),
            Err(_) => "stopped".to_owned(),
        }
    }

    /// Up to three starts of the successor's host over `device`, and the count of those that ended short of `Live`.
    fn next_starts(&self, local: &Locals, device: &Media) -> (Started, usize, String) {
        let mut history = String::new();
        for short in 0..3 {
            let start = self.as_next(local, |store| started(store, device));
            match start {
                Started::Live(..) => return (start, short, history),
                other if short == 2 => return (other, 3, history),
                other => history.push_str(&format!(" {};", other.end())),
            }
        }
        unreachable!("the third start returns")
    }
}

/// Whether `device` holds `before`'s bytes.
fn unchanged(device: &Media, before: &Media) -> bool {
    *device.borrow() == *before.borrow()
}

/// The successor record's breaches of the successor write's form, against the record `held` it follows.
fn record_marks(held: &ShardRecord, (next, volume): (&ShardRecord, VolumeId)) -> Option<String> {
    let clean = (next.label, next.binding, next.checkpoint) == (None, None, None)
        && (next.cut, next.ancestry.as_slice().len(), next.attempts) == (0, 0, 0);
    let follows = next.generation.get() == held.generation.get() + 1
        && next.active == volume
        && (next.pages, next.page_cap) == (held.pages, held.page_cap);
    (!clean || !follows).then(|| format!("RECORD: the successor write left {next:?}"))
}

/// A cut of a tenure of `g`: what the cut left, the objects the tenure started over, and the objects whose
/// INVALIDATE `g` or an earlier generation acknowledged behind its coverage page.
#[derive(Clone, Copy)]
struct Cut<'a> {
    left: &'a Left,
    start_of: &'a Held,
    dead: &'a [u8],
}

/// The cut's device and the owner of `g` behind the successor write on `timeline`: the device under the new name,
/// started by the successor's host with the host-local records `local`, ends `OtherDevice` unwritten, and the
/// returning owner writes neither the store nor its device.
fn old_parts(
    left: &Left,
    timeline: &Timeline,
    (when, local): (&str, &Locals),
) -> (String, Vec<String>) {
    let mut marks = Vec::new();
    let renamed = timeline.fork();
    let device = copied_media(&left.media);
    let ignoring = matches!(DEFECT.get(), Some(Defect::IgnoresLabel));
    let plant = ignoring.then(crate::storage::IgnoredLabel::plant);
    let under = renamed.as_next(local, |store| started(store, &device));
    drop(plant);
    if !matches!(under, Started::Short(_, Some(MetadataOutcome::OtherDevice))) {
        marks.push(format!(
            "SERVED-OLD: the cut's device under the new name {when} ended {}",
            under.end()
        ));
    }
    if !unchanged(&device, &left.media) {
        marks.push(format!(
            "SERVED-OLD: the cut's device under the new name {when} was written"
        ));
    }
    let back = timeline.fork();
    let own = copied_media(&left.media);
    let before = commits(&back.store);
    let returned = back.as_owner(|store| started(store, &own));
    if matches!(returned, Started::Live(..)) {
        marks.push(format!("RETURN: the owner of g {when} reached Live"));
    }
    if commits(&back.store) != before {
        let wrote = commits(&back.store) - before;
        marks.push(format!(
            "RETURN: the owner of g {when} committed {wrote} store writes"
        ));
    }
    if !unchanged(&own, &left.media) {
        marks.push(format!("RETURN: the owner of g {when} wrote its device"));
    }
    count(format!("old device {when}: {}", under.end()));
    count(format!("returning owner {when}: {}", returned.end()));
    let line = format!(
        " [old {when}: {}; owner {when}: {}]",
        under.end(),
        returned.end()
    );
    (line, marks)
}

/// What a successor's tenure left, with its host's local records and watermark log.
type Served = (Left, Locals, Option<MemLog>);

/// The successor's tenure on a fork of `timeline`, cut where `at` names a round and a landing, and its host's
/// restart. It returns what the tenure left with its host's local records and watermark log.
fn successor_tenure(
    cut: &Cut<'_>,
    timeline: &Timeline,
    (seed, shape, wiped): (u64, Shape, bool),
    at: Option<(u64, u64)>,
) -> (String, Vec<String>, Option<Served>) {
    let mut marks = Vec::new();
    let left = cut.left;
    let run = timeline.fork();
    let local = Locals::default();
    SUPERSEDED.with_borrow_mut(BTreeMap::clear);
    let served = run.as_next(&local, |store| {
        tenure(
            (store.clone(), successor_device(left, wiped)),
            &Held::new(),
            &mut Choices::of(seed ^ 0x6e65_7874),
            &mut 1_000_000,
            Shape {
                cover: false,
                ..shape
            },
            &Start::Single,
            at,
        )
    });
    let refused = SUPERSEDED.with_borrow_mut(std::mem::take);
    let next = match served {
        Ok(next) => next,
        Err(failure) => {
            let text: String = failure.chars().take(160).collect();
            marks.push(format!("STUCK: the successor's tenure: {text}"));
            return (format!(" -> successor tenure failed: {text}"), marks, None);
        }
    };
    let covered = cut.dead;
    for n in covered {
        let filled = |mutation: &Mutation| matches!(mutation, Mutation::Fill(of, _) if of == n);
        if next.acked.iter().any(filled) {
            marks.push(format!(
                "REFILL: object {n}, invalidated at g, is filled at g + 1"
            ));
        }
    }
    let witnessed: u64 = covered.iter().filter_map(|n| refused.get(n)).sum();
    count(format!("refill refused: {}", witnessed.min(1)));
    let after = run.over(next.store.clone(), run.log.as_ref().map(copied_log));
    let (again, short, history) = after.next_starts(&local, &next.media);
    let mut line = format!(
        " -> successor ledger {} covers {}/{} refills refused {witnessed}{history} -> {}",
        next.acked.len(),
        next.covers_acked,
        next.covers.len(),
        again.end()
    );
    match &again {
        Started::Live(served, _) => {
            let (prefix, judged) = judged(&next, &Held::new(), served);
            line.push_str(&format!(" prefix {prefix:?}"));
            marks.extend(judged);
            if short > 0 {
                marks.push(format!(
                    "OPENS: {short} starts of the successor ended short of Live"
                ));
            }
        }
        Started::Short(..) | Started::Ended(_) => {
            marks.push(
                "STUCK: three starts of the successor's restart ended short of Live".to_owned(),
            );
        }
    }
    count(format!(
        "successor restart: {}",
        again.end().split(" serving").next().unwrap_or("")
    ));
    let (old, old_marks) = old_parts(left, &after, ("behind the commit", &local));
    line.push_str(&old);
    marks.extend(old_marks);
    let log = after.log.as_ref().map(copied_log);
    (line, marks, Some((next, local, log)))
}

/// The successor's enrollment behind the successor write on `timeline`, cut at each of its rounds with eight
/// landings and stopped at each of its store writes, with a blank device and another enrollment's device
/// substituted behind each: the sweeps of the single-reach enrollment, run as the successor's host. Those sweeps
/// copy the store for each start and no log with it, so each start's client opens over an empty log.
fn successor_enrollment(left: &Left, timeline: &Timeline, wiped: bool) -> (String, Vec<String>) {
    let mut marks = Vec::new();
    let mut cuts = 0;
    for stops in [false, true] {
        let run = timeline.over(copied_store(&timeline.store), None);
        let base = (run.store.clone(), successor_device(left, wiped));
        let swept = run.as_next(&Locals::default(), |_| match stops {
            false => {
                super::single_reach_tests::sweep_starts("successor", &base, &Held::new(), 8, true)
            }
            true => super::single_reach_tests::sweep_stops("successor", &base, &Held::new(), true),
        });
        cuts += swept.cuts;
        let marked = swept.lines.iter().filter(|line| line.contains("MARKS"));
        marks.extend(marked.map(|line| format!("ENROLL: {line}")));
    }
    count_by(
        "successor enrollment cuts and stops".to_owned(),
        cuts as u64,
    );
    (format!(" enrollment {cuts}"), marks)
}

/// What a sweep of generation changes runs behind each cut.
#[derive(Clone, Copy)]
struct Plan {
    /// Whether each host's watermark log is carried across its starts and across the generation change.
    carried: bool,
    /// The landings drawn at each round of the tenure of `g`.
    landings: u64,
    /// The cuts of the successor's tenure behind each cut of `g`, at rounds the cut's place draws.
    successor_cuts: u64,
    /// Whether the step is also stopped at each of its store writes behind each cut.
    stops: bool,
    /// Whether the successor enrolls the cut's own device with both root slots zeroed, in place of a blank one.
    wiped: bool,
    /// Whether the successor's enrollment is cut at each of its rounds and stopped at each of its store writes.
    enroll: bool,
    /// Whether the owner's restart over its own device races the step at each of the restart's store writes,
    /// where the step is also stopped.
    races: bool,
    /// Whether the owner's host finds another enrollment's device in place of a blank one.
    other: bool,
    /// Where the store applies the writes of the tenure of `g` it still holds parked at the cut: 1 behind the lost
    /// start, 2 behind the step, 0 nowhere.
    release: u8,
    /// The generation changes that follow one another: behind each cut of a successor's tenure the successor's
    /// device is lost in turn, while `depth` is below `chain`.
    chain: usize,
    depth: usize,
    /// Whether a stopped step whose successor write committed is finished by the resume that takes no evidence.
    resumes: bool,
}

/// Applies the store's parked writes and counts those that commit, by the kind of their key.
fn released(store: &Shared, when: &str) {
    let keys: Vec<Key> = (store.0.borrow().parked().iter())
        .map(|(key, _)| *key)
        .collect();
    let outcomes = store.release();
    for (key, outcome) in keys.iter().zip(outcomes) {
        let kind = match key {
            Key::Shard(_) => "shard record",
            Key::Page(..) => "page",
            Key::Volume(_) => "volume record",
            Key::Standbys(_) | Key::Replacement(_) => "other",
        };
        let committed = matches!(outcome, crate::storage::store::Outcome::Committed(_));
        count(format!(
            "parked {kind} write released {when}: committed {committed}"
        ));
    }
}

/// The successor's device behind the cut `left`: a blank one, or under `wiped` a copy of the cut's device whose
/// two root slots hold zeros, with the checkpoint units, the delta blocks and the payloads of `g` in place.
fn successor_device(left: &Left, wiped: bool) -> Media {
    if !wiped {
        return blank();
    }
    let device = copied_media(&left.media);
    let roots = crate::failover::records::ROOT_UNITS as usize * IO_UNIT;
    device.borrow_mut()[..roots].fill(0);
    device
}

/// The generation change behind the cut `left` of a tenure of `g` that started over the objects `start_of`, on
/// `timeline`, whose store is the cut's.
fn generation(
    cut: &Cut<'_>,
    timeline: &Timeline,
    at: (u64, u64),
    shape: Shape,
    plan: Plan,
) -> (String, Vec<String>) {
    let (left, start_of) = (cut.left, cut.start_of);
    let mut marks = Vec::new();
    let label = stored_record(&timeline.store)
        .label
        .map(|label| label.state);
    if label != Some(LabelState::Committed) {
        count(format!("no change under label {label:?}"));
        return (format!(" label {label:?}: no generation change"), marks);
    }
    let (start, seen) = match plan.other {
        true => timeline.lost_over(&super::single_reach_tests::other_device()),
        false => timeline.lost(),
    };
    let mut line = format!(" lost -> {}", start.end());
    count(format!("lost start: {}", start.end()));
    let Some(seen) = seen else {
        marks.push(format!(
            "STUCK: the start over a blank device ended {}",
            start.end()
        ));
        return (line, marks);
    };
    if plan.stops {
        let (stopped, stop_marks) = stopped_steps(timeline, &seen, plan.resumes);
        line.push_str(&stopped);
        marks.extend(stop_marks);
    }
    if plan.stops && plan.races {
        let (raced, race_marks) = raced(left, timeline, &seen, start_of);
        line.push_str(&raced);
        marks.extend(race_marks);
    }
    if plan.release == 1 {
        released(&timeline.store, "behind the lost start");
    }
    let step = timeline.step(&seen);
    if plan.release == 2 {
        released(&timeline.store, "behind the step");
    }
    count(format!("step: {step}"));
    line.push_str(&format!(" step {step}"));
    if step != "Started" {
        marks.push(format!(
            "STUCK: the step on the lost start's evidence ended {step}"
        ));
        return (line, marks);
    }
    let stored = stored_record(&timeline.store);
    marks.extend(record_marks(&seen.held, (&stored, timeline.next)));
    let fresh = Locals::default();
    let (old, old_marks) = old_parts(left, timeline, ("ahead of the label", &fresh));
    line.push_str(&old);
    marks.extend(old_marks);
    let first = timeline.fork();
    if plan.enroll {
        let (enrolled, enroll_marks) = successor_enrollment(left, timeline, plan.wiped);
        line.push_str(&enrolled);
        marks.extend(enroll_marks);
    }
    let device = successor_device(left, plan.wiped);
    let (opened, short, history) = first.next_starts(&Locals::default(), &device);
    count(format!(
        "successor's first start: {} after {short} short",
        opened.end()
    ));
    match &opened {
        Started::Live(served, _) if served.values().all(|got| *got == Got::Missing) => {}
        Started::Live(..) => marks.push(format!(
            "SERVED-OLD: the successor's first start answers a GET: {}",
            opened.end()
        )),
        Started::Short(..) | Started::Ended(_) => marks.push(format!(
            "STUCK: three starts of the successor over a blank device:{history} {}",
            opened.end()
        )),
    }
    if short > 0 {
        marks.push(format!(
            "OPENS: {short} starts of the successor ended short of Live:{history}"
        ));
    }
    let how = (at.0, shape, plan.wiped);
    let (whole, whole_marks, served) = successor_tenure(cut, timeline, how, None);
    line.push_str(&whole);
    marks.extend(whole_marks);
    let Some((whole, ..)) = served else {
        return (line, marks);
    };
    let mut draws = Choices::of(at.0 ^ at.1.wrapping_mul(0x9e37_79b9));
    for cut_seed in 0..plan.successor_cuts {
        let round = draws.next(whole.rounds - whole.first + 1);
        let (cut_line, cut_marks, taken) =
            successor_tenure(cut, timeline, how, Some((round, cut_seed)));
        count("successor cuts".to_owned());
        if !cut_marks.is_empty() {
            line.push_str(&format!(" [successor cut at {round}:{cut_line}]"));
        }
        marks.extend(cut_marks);
        let Some((next, local, log)) = taken.filter(|_| plan.depth < plan.chain) else {
            continue;
        };
        let mut dead = cut.dead.to_vec();
        dead.extend(&next.covers[..next.covers_acked]);
        let child = Timeline {
            store: copied_store(&next.store),
            log,
            owner: Some((timeline.next, local)),
            next: volume_of(plan.depth + 1),
        };
        let chained = Cut {
            left: &next,
            start_of: &Held::new(),
            dead: &dead,
        };
        let deeper = Plan {
            depth: plan.depth + 1,
            stops: false,
            enroll: false,
            ..plan
        };
        let (chain_line, chain_marks) = generation(&chained, &child, at, shape, deeper);
        count(format!("generation changes at depth {}", deeper.depth));
        if !chain_marks.is_empty() {
            line.push_str(&format!(
                " [chained behind the cut at {round}:{chain_line}]"
            ));
        }
        marks.extend(chain_marks.into_iter().map(|mark| format!("CHAIN {mark}")));
    }
    (line, marks)
}

/// The step on `seen`'s evidence, stopped at each of its store writes with and without the write's commit, with a
/// start of the owner's host, of the successor's host, of both or of neither laid behind the stop. The step then
/// runs again until it reads `Started`, on the evidence of the owner's latest start that ended at the label's
/// refusal, and the successor's host starts over a blank device. A rerun reads `Retained` behind a successor's
/// tenure that bumped `E`, which stands for `Started` there. Under `resumes` a stop behind the successor write's
/// commit is followed by the resume that takes no evidence, in place of the step's rerun.
fn stopped_steps(timeline: &Timeline, seen: &Seen, resumes: bool) -> (String, Vec<String>) {
    let mut marks = Vec::new();
    let mut stops = 0;
    'writes: for nth in 0..8u64 {
        for commits in [false, true] {
            for between in 0..4u8 {
                let stopped = timeline.fork();
                WRITE_STOP.with(|stop| stop.replace(Some((nth, commits, Box::new(|| {})))));
                let first = stopped.step(seen);
                if WRITE_STOP.with(|stop| stop.take()).is_some() {
                    count(format!("the step ran {nth} writes to its end: {first}"));
                    break 'writes;
                }
                stops += 1;
                let at = format!("stop at write {nth} commit {commits} between {between}");
                let moved = stored_record(&stopped.store).generation != seen.held.generation;
                count(format!(
                    "write {nth} commit {commits}: generation moved {moved}"
                ));
                let (local, device) = (Locals::default(), blank());
                let mut latest = *seen;
                if between & 1 != 0 {
                    let (start, again) = stopped.lost();
                    count(format!(
                        "write {nth} commit {commits}: owner's start {}",
                        start.end()
                    ));
                    latest = again.unwrap_or(latest);
                }
                if between & 2 != 0 {
                    let start = stopped.as_next(&local, |store| started(store, &device));
                    count(format!(
                        "write {nth} commit {commits}: successor's start {}",
                        start.end()
                    ));
                }
                let mut reruns = Vec::new();
                for attempt in 0..5 {
                    let end = match resumes && moved {
                        true => stopped.resume(&seen.held),
                        false => stopped.step(if attempt == 0 { seen } else { &latest }),
                    };
                    reruns.push(end.clone());
                    if end == "Started" {
                        break;
                    }
                    if attempt > 0
                        && stored_record(&stopped.store).generation == seen.held.generation
                    {
                        let (_, again) = stopped.lost();
                        latest = again.unwrap_or(latest);
                    }
                }
                count(format!(
                    "write {nth} commit {commits} between {between}: reruns {reruns:?}"
                ));
                let next = stored_record(&stopped.store);
                let retained_next = reruns.last().map(String::as_str) == Some("Retained")
                    && next.generation != seen.held.generation
                    && next.attempts > 0;
                if reruns.last().map(String::as_str) != Some("Started") && !retained_next {
                    marks.push(format!("STUCK: {at}: the step's reruns ended {reruns:?}"));
                    continue;
                }
                if next.generation.get() != seen.held.generation.get() + 1 {
                    marks.push(format!(
                        "TWO: {at}: the record stands at generation {:?}",
                        next.generation
                    ));
                }
                let (opened, short, history) = stopped.next_starts(&local, &device);
                count(format!(
                    "behind a stopped step: {} after {short} short",
                    opened.end()
                ));
                match &opened {
                    Started::Live(served, _) if served.values().all(|got| *got == Got::Missing) => {
                    }
                    Started::Live(..) => {
                        marks.push(format!("SERVED-OLD: {at}: the successor answers a GET"));
                    }
                    Started::Short(..) | Started::Ended(_) => marks.push(format!(
                        "STUCK: {at}: three starts of the successor:{history} {}",
                        opened.end()
                    )),
                }
            }
        }
    }
    (format!(" stops {stops}"), marks)
}

/// The device the lost start read as blank returns: the owner's host restarts over the cut's own device, and a
/// second decider runs the step on the lost start's evidence ahead of the restart's store write `nth`, for each
/// write of the restart. Ahead of the restart's bump the successor write commits on the read version the bump
/// names, and the bump loses. Behind the bump the evidence names an earlier attempt, the step retains, and the
/// restart serves the ledger of `g`. In the other order the whole restart runs ahead of the step's successor
/// write, behind the step's read: the write names a version the bump moved, and the step retains.
fn raced(left: &Left, timeline: &Timeline, seen: &Seen, start_of: &Held) -> (String, Vec<String>) {
    let mut marks = Vec::new();
    let mut races = 0;
    for nth in 0..16u64 {
        let run = timeline.fork();
        let own = copied_media(&left.media);
        let decider = run.over(run.store.clone(), None);
        let ended = Rc::new(RefCell::new(None::<String>));
        let (slot, evidence) = (Rc::clone(&ended), *seen);
        let ahead = Box::new(move || drop(slot.replace(Some(decider.step(&evidence)))));
        crate::host::serve::loop_tests::WRITE_RACE.with(|race| race.replace(Some((nth, ahead))));
        let start = run.as_owner(|store| started(store, &own));
        let unrun = crate::host::serve::loop_tests::WRITE_RACE.with(|race| race.take());
        if unrun.is_some() {
            break;
        }
        races += 1;
        let step = ended.take().unwrap_or_else(|| "not run".to_owned());
        let at = format!("race at write {nth}");
        count(format!(
            "race at write {nth}: step {step}, owner {}",
            start.end().split(" serving").next().unwrap_or("")
        ));
        match (step.as_str(), &start) {
            ("Started", Started::Live(..)) => {
                marks.push(format!(
                    "TWO: {at}: the step started g + 1 and the owner of g reached Live"
                ));
            }
            ("Started", _) => {
                if !unchanged(&own, &left.media) {
                    marks.push(format!(
                        "TWO: {at}: the restart whose bump lost wrote its device"
                    ));
                }
                let (opened, _, history) = run.next_starts(&Locals::default(), &blank());
                if !matches!(opened, Started::Live(..)) {
                    marks.push(format!(
                        "STUCK: {at}: the successor:{history} {}",
                        opened.end()
                    ));
                }
            }
            ("Retained", Started::Live(served, _)) => {
                marks.extend(judged(left, start_of, served).1);
                if stored_record(&run.store).generation != seen.held.generation {
                    marks.push(format!(
                        "TWO: {at}: the step retained and the generation moved"
                    ));
                }
            }
            (other, _) => {
                marks.push(format!(
                    "STUCK: {at}: the step ended {other} and the owner {}",
                    start.end()
                ));
            }
        }
    }
    let run = timeline.fork();
    let own = copied_media(&left.media);
    let decider = run.over(run.store.clone(), None);
    let restarted = Rc::new(RefCell::new(None::<Started>));
    let slot = Rc::clone(&restarted);
    let ahead = Box::new(move || {
        let start = run.as_owner(|store| started(store, &own));
        slot.replace(Some(start));
    });
    crate::host::serve::loop_tests::WRITE_RACE.with(|race| race.replace(Some((0, ahead))));
    let step = decider.step(seen);
    crate::host::serve::loop_tests::WRITE_RACE.with(|race| race.take());
    let start = restarted.take();
    let owner = start.as_ref().map_or("not run".to_owned(), Started::end);
    count(format!(
        "restart ahead of the successor write: step {step}, owner {}",
        owner.split(" serving").next().unwrap_or("")
    ));
    match (step.as_str(), &start) {
        ("Retained", Some(Started::Live(served, _))) => {
            marks.extend(judged(left, start_of, served).1);
            if stored_record(&decider.store).generation != seen.held.generation {
                marks.push("TWO: the step retained behind the owner's bump and the generation moved".to_owned());
            }
        }
        ("Started", _) => marks.push(format!(
            "TWO: the successor write committed behind the bump of the owner's restart, which ended {owner}"
        )),
        (other, _) => marks.push(format!(
            "STUCK: the step behind the owner's restart ended {other} and the owner {owner}"
        )),
    }
    (format!(" races {}", races + 1), marks)
}

/// The lines of a sweep, its cuts of the tenure of `g` and the cuts that raised a mark.
struct Changed {
    lines: Vec<String>,
    cuts: usize,
    marked: usize,
}

/// A cut at each round of a single-reach tenure behind `prior` earlier ones, and behind each cut the generation
/// change of `plan`.
fn sweep_generation(
    seed: u64,
    (sealed, attached): (bool, bool),
    prior: usize,
    shape: Shape,
    plan: Plan,
) -> Result<Changed, String> {
    let _facts = sealing(sealed);
    let owned = |log: Option<&MemLog>, run: &mut dyn FnMut() -> Result<Left, String>| match log {
        Some(log) => logged(log, run),
        None => run(),
    };
    let log = plan.carried.then(MemLog::default);
    let mut choices = Choices::of(seed);
    let mut fills = 0;
    let earlier = Shape {
        cover: false,
        ..shape
    };
    let mut base = (single_store(reach_of(attached)), blank());
    let mut held = Held::new();
    for at in 0..prior {
        let volume = (copied_store(&base.0), copied_media(&base.1));
        let mut volume = Some(volume);
        let next = owned(log.as_ref(), &mut || {
            let volume = volume.take().expect("one run");
            tenure(
                volume,
                &held,
                &mut choices,
                &mut fills,
                earlier,
                &Start::Single,
                None,
            )
        })
        .map_err(|failure| format!("prior tenure {at}: {failure}"))?;
        held = state_after(&held, &next.acked, next.acked.len());
        base = (next.store, next.media);
    }
    let run = |cut: Option<(u64, u64)>| {
        let log = log.as_ref().map(copied_log);
        let left = owned(log.as_ref(), &mut || {
            let volume = (copied_store(&base.0), copied_media(&base.1));
            let (mut choices, mut fills) = (Choices(choices.0), fills);
            tenure(
                volume,
                &held,
                &mut choices,
                &mut fills,
                shape,
                &Start::Single,
                cut,
            )
        });
        left.map(|left| (left, log))
    };
    let (whole, _) = run(None)?;
    let mut changed = Changed {
        lines: vec![format!(
            "generation sweep seed {seed} prior {prior}: rounds {}..={} ledger {}",
            whole.first,
            whole.rounds,
            whole.acked.len()
        )],
        cuts: 0,
        marked: 0,
    };
    let mut stopped_at = None;
    for round in whole.first..=whole.rounds {
        let mut seen = Vec::new();
        for cut_seed in 0..plan.landings {
            let (left, log) = run(Some((round - whole.first, cut_seed)))
                .map_err(|failure| format!("round {round} cut seed {cut_seed}: {failure}"))?;
            if seen.contains(&left.image) {
                continue;
            }
            seen.push(left.image.clone());
            changed.cuts += 1;
            let parked = left.store.0.borrow().parked().len();
            count(format!(
                "cuts whose store holds parked writes: {}",
                parked.min(1)
            ));
            damage(&left);
            let record = stored_record(&left.store);
            let state = (record.checkpoint, record.cut, left.covers_acked);
            let stops = plan.stops && stopped_at != Some(state);
            stopped_at = Some(state);
            let timeline = Timeline {
                store: copied_store(&left.store),
                log,
                owner: None,
                next: volume_of(0),
            };
            let dead = left.covers[..left.covers_acked].to_vec();
            let cut = Cut {
                left: &left,
                start_of: &held,
                dead: &dead,
            };
            let enroll =
                plan.enroll && cut_seed == 0 && (round == whole.first || round == whole.rounds);
            let plan = Plan {
                stops,
                enroll,
                ..plan
            };
            let (line, marks) = generation(&cut, &timeline, (seed, round), shape, plan);
            let mut line = format!(
                "round {round} seed {cut_seed}: ledger {} named {:?} covers {}/{}{line}",
                left.acked.len(),
                record.checkpoint.map(|named| (named.capture, named.slot)),
                left.covers_acked,
                left.covers.len()
            );
            if !marks.is_empty() {
                changed.marked += 1;
                line.push_str(&format!(" MARKS {marks:?}"));
            }
            changed.lines.push(line);
        }
    }
    Ok(changed)
}

const WHOLE: Plan = Plan {
    carried: false,
    landings: 2,
    successor_cuts: 1,
    stops: true,
    wiped: false,
    enroll: true,
    races: true,
    other: false,
    release: 0,
    chain: 0,
    depth: 0,
    resumes: false,
};

const COVERED: Shape = Shape {
    cover: true,
    ..PLAIN
};

/// The sealed metadata area on `Instance` reach and the atomic one on `Attached` reach.
const KINDS: [(bool, bool); 2] = [(true, false), (false, true)];

fn unmarked(name: &str, changed: &Changed) {
    let marked: Vec<&String> = (changed.lines.iter())
        .filter(|line| line.contains("MARKS"))
        .collect();
    assert!(marked.is_empty(), "{name}: {marked:#?}");
    assert_eq!(changed.marked, 0, "{name}");
    assert!(changed.cuts > 0, "{name}: the sweep cut no tenure");
}

#[test]
fn a_generation_change_behind_each_cut_of_a_single_reach_tenure_serves_nothing_of_the_lost_generation()
 {
    for kind in KINDS {
        for carried in [false, true] {
            ends();
            let plan = Plan { carried, ..WHOLE };
            let mut cuts = 0;
            for (name, prior, shape) in [("fresh", 0, PLAIN), ("covered", 1, COVERED)] {
                let changed = sweep_generation(1, kind, prior, shape, plan)
                    .unwrap_or_else(|failure| panic!("{name}: {failure}"));
                unmarked(name, &changed);
                cuts += changed.cuts as u64;
            }
            let ends = ends();
            let count = |end: &str| ends.get(end).copied().unwrap_or(0);
            assert_eq!(count("lost start: Short Held Some(BlankDevice)"), cuts);
            assert_eq!(count("step: Started"), cuts);
            assert_eq!(
                count("old device ahead of the label: Short Held Some(OtherDevice)"),
                cuts
            );
            let behind = count("old device behind the commit: Short Held Some(OtherDevice)");
            assert!(behind >= cuts, "{behind} of {cuts}");
            assert!(
                count("refill refused: 1") > 0,
                "a FILL of an object invalidated at g is refused at g + 1: {ends:#?}"
            );
            assert!(
                count("write 0 commit false between 1: reruns [\"Retained\", \"Started\"]") > 0
            );
            assert!(
                count(
                    "write 2 commit true: successor's start Live MetadataOutcome::Open serving 0"
                ) > 0
            );
            assert!(count("race at write 1: step Retained, owner Live MetadataOutcome::Open") > 0);
            assert!(count("successor enrollment cuts and stops") > 0);
            let lost: u64 = (ends.iter())
                .filter(|(end, _)| end.starts_with("race at write 0: step Started, owner Ended"))
                .map(|(_, times)| times)
                .sum();
            assert!(
                lost > 0,
                "a bump that loses to the successor write: {ends:#?}"
            );
            let outrun = "restart ahead of the successor write: step Retained, owner Live MetadataOutcome::Open";
            assert!(
                count(outrun) > 0,
                "a successor write that loses to the bump: {ends:#?}"
            );
        }
    }
}

#[test]
fn a_generation_change_onto_the_cut_s_own_device_with_zeroed_roots_serves_nothing_of_the_lost_generation()
 {
    for kind in KINDS {
        ends();
        let plan = Plan {
            wiped: true,
            successor_cuts: 2,
            ..WHOLE
        };
        let changed = sweep_generation(2, kind, 1, COVERED, plan).unwrap();
        unmarked("wiped", &changed);
        let ends = ends();
        let restarts = ends.get("successor restart: Live MetadataOutcome::Open");
        assert!(restarts.is_some_and(|live| *live >= changed.cuts as u64));
    }
}

#[test]
fn chains_of_generation_changes_keep_each_invalidation_of_the_first_and_serve_nothing_of_a_lost_one()
 {
    for kind in KINDS {
        ends();
        let plan = Plan {
            carried: true,
            successor_cuts: 2,
            stops: false,
            enroll: false,
            chain: 2,
            ..WHOLE
        };
        let changed = sweep_generation(3, kind, 1, COVERED, plan).unwrap();
        unmarked("chains", &changed);
        let ends = ends();
        let count = |end: &str| ends.get(end).copied().unwrap_or(0);
        let (first, second) = (
            count("generation changes at depth 1"),
            count("generation changes at depth 2"),
        );
        assert_eq!(first, 2 * changed.cuts as u64);
        assert_eq!(second, 2 * first);
        assert_eq!(count("step: Started"), changed.cuts as u64 + first + second);
        assert!(count("refill refused: 1") > first, "{ends:#?}");
        assert!(
            count("returning owner ahead of the label: Ended the role waits") >= first,
            "the owner of a superseded successor generation waits: {ends:#?}"
        );
    }
}

#[test]
fn a_generation_change_on_another_enrollment_s_device_and_one_behind_parked_store_writes_start_one_generation()
 {
    let kind = KINDS[0];
    ends();
    let other = Plan {
        other: true,
        ..WHOLE
    };
    let changed = sweep_generation(1, kind, 1, COVERED, other).unwrap();
    unmarked("another enrollment's device", &changed);
    assert_eq!(
        ends().get("lost start: Short Held Some(OtherDevice)"),
        Some(&(changed.cuts as u64))
    );
    let faulty = Shape {
        faults: Some(3_002),
        ..PLAIN
    };
    for (release, when) in [(1, "behind the lost start"), (2, "behind the step")] {
        let plan = Plan {
            release,
            stops: false,
            enroll: false,
            ..WHOLE
        };
        let changed = sweep_generation(2, (false, false), 1, faulty, plan).unwrap();
        unmarked(when, &changed);
        let ends = ends();
        let refused = format!("parked shard record write released {when}: committed false");
        assert!(
            ends.get(&refused).is_some_and(|times| *times > 0),
            "{ends:#?}"
        );
        assert!(
            !ends.keys().any(|end| end.ends_with("committed true")),
            "a write of the lost tenure commits {when}: {ends:#?}"
        );
    }
}

/// The clean stop of a covered tenure of `seed` behind one earlier tenure, its store, and what the owner's start
/// over a blank device read.
fn lost_behind_a_tenure(seed: u64, (sealed, attached): (bool, bool)) -> (Left, Timeline, Seen) {
    let _facts = sealing(sealed);
    let mut choices = Choices::of(seed);
    let mut fills = 0;
    let volume = (single_store(reach_of(attached)), blank());
    let first = tenure(
        volume,
        &Held::new(),
        &mut choices,
        &mut fills,
        PLAIN,
        &Start::Single,
        None,
    )
    .expect("the fresh tenure");
    let held = state_after(&Held::new(), &first.acked, first.acked.len());
    let volume = (first.store, first.media);
    let left = tenure(
        volume,
        &held,
        &mut choices,
        &mut fills,
        COVERED,
        &Start::Single,
        None,
    )
    .expect("the covered tenure");
    let timeline = Timeline {
        store: copied_store(&left.store),
        log: None,
        owner: None,
        next: volume_of(0),
    };
    let (start, seen) = timeline.lost();
    let seen = seen.unwrap_or_else(|| panic!("the lost start ended {}", start.end()));
    (left, timeline, seen)
}

/// The step on `seen`'s evidence over a fork of `timeline`, ended at its store write `nth`, behind that write's
/// commit where `commits` holds.
fn step_ended_at(timeline: &Timeline, seen: &Seen, (nth, commits): (u64, bool)) -> Timeline {
    let stopped = timeline.fork();
    WRITE_STOP.with(|stop| stop.replace(Some((nth, commits, Box::new(|| {})))));
    assert_eq!(stopped.step(seen), "stopped", "write {nth}");
    assert!(WRITE_STOP.with(|stop| stop.take()).is_none(), "write {nth}");
    stopped
}

/// The step's process ended between the successor write's commit and the attach event's commit.
const UNFINISHED: [(u64, bool); 4] = [(0, true), (1, false), (1, true), (2, false)];

#[test]
fn a_step_that_ends_between_its_successor_write_and_its_attach_event_leaves_a_generation_no_start_finishes()
 {
    for kind in KINDS {
        let (left, timeline, seen) = lost_behind_a_tenure(1, kind);
        let _facts = sealing(kind.0);
        for stop in UNFINISHED {
            let stopped = step_ended_at(&timeline, &seen, stop);
            let at_stop = stored_record(&stopped.store);
            assert_eq!(
                at_stop.generation.get(),
                seen.held.generation.get() + 1,
                "{stop:?}: the successor write committed"
            );
            let before = commits(&stopped.store);
            let local = Locals::default();
            let mut ends = BTreeMap::<String, u64>::new();
            for _ in 0..3 {
                let over_blank = stopped.lost();
                let over_own = stopped.lost_over(&copied_media(&left.media));
                for (start, read) in [over_blank, over_own] {
                    assert!(
                        read.is_none(),
                        "{stop:?}: a start of the owner read an open outcome"
                    );
                    *ends.entry(format!("owner: {}", start.end())).or_default() += 1;
                }
                let next = stopped.as_next(&local, |store| started(store, &blank()));
                assert!(
                    !matches!(next, Started::Live(..)),
                    "{stop:?}: {}",
                    next.end()
                );
                *ends
                    .entry(format!("successor: {}", next.end()))
                    .or_default() += 1;
            }
            assert_eq!(
                ends.get("owner: Ended the sequence ended Retired None"),
                Some(&6),
                "{stop:?}: {ends:#?}"
            );
            assert_eq!(
                ends.len(),
                2,
                "{stop:?}: each successor's start ends one way: {ends:#?}"
            );
            let unrecorded = stop.0 == 0 || stop == (1, false);
            let ended = match unrecorded {
                true => "successor: Ended the role read failed Absent",
                false => "successor: Ended the sequence ended Rerun(Unactivated)",
            };
            assert!(
                ends.keys().any(|end| end.starts_with(ended)),
                "{stop:?}: {ends:#?}"
            );
            assert_eq!(
                commits(&stopped.store),
                before,
                "{stop:?}: no start commits a store write"
            );
            assert_eq!(stored_record(&stopped.store), at_stop, "{stop:?}");
            assert_eq!(
                stopped.step(&seen),
                "Started",
                "{stop:?}: the remembered evidence finishes it"
            );
            let (opened, short, _) = stopped.next_starts(&local, &blank());
            assert!(
                matches!(opened, Started::Live(..)) && short == 0,
                "{stop:?}"
            );
        }
        let unsent = step_ended_at(&timeline, &seen, (0, false));
        assert_eq!(
            stored_record(&unsent.store).generation,
            seen.held.generation
        );
        assert!(
            unsent.lost().1.is_some(),
            "the owner's next start reads the outcome again"
        );
        let attached = step_ended_at(&timeline, &seen, (2, true));
        let (opened, short, _) = attached.next_starts(&Locals::default(), &blank());
        assert!(matches!(opened, Started::Live(..)) && short == 0);
    }
}

#[test]
fn a_resume_with_no_evidence_finishes_a_generation_whose_step_ended_behind_its_successor_write() {
    for kind in KINDS {
        let (_, timeline, seen) = lost_behind_a_tenure(1, kind);
        let facts = sealing(kind.0);
        for stop in UNFINISHED {
            let stopped = step_ended_at(&timeline, &seen, stop);
            let shard_commits =
                |store: &Shared| store.0.borrow().commit_count(&Key::Shard(shard()));
            let before = shard_commits(&stopped.store);
            assert_eq!(stopped.resume(&seen.held), "Started", "{stop:?}");
            assert_eq!(
                shard_commits(&stopped.store),
                before,
                "{stop:?}: no shard write"
            );
            let local = Locals::default();
            let (opened, short, _) = stopped.next_starts(&local, &blank());
            let Started::Live(served, _) = &opened else {
                panic!("{stop:?}: {}", opened.end())
            };
            assert!(
                short == 0 && served.values().all(|got| *got == Got::Missing),
                "{stop:?}"
            );
            let total = commits(&stopped.store);
            assert_eq!(
                stopped.resume(&seen.held),
                "Retained",
                "{stop:?}: behind the bump"
            );
            assert_eq!(
                commits(&stopped.store),
                total,
                "{stop:?}: a retained resume writes nothing"
            );
        }
        let unsent = step_ended_at(&timeline, &seen, (0, false));
        let total = commits(&unsent.store);
        assert_eq!(
            unsent.resume(&seen.held),
            "Retained",
            "the generation of g stands"
        );
        assert_eq!(commits(&unsent.store), total);
        let mut stops = 0;
        for nth in 0..4 {
            for commits in [false, true] {
                let resumed = step_ended_at(&timeline, &seen, (0, true));
                WRITE_STOP.with(|stop| stop.replace(Some((nth, commits, Box::new(|| {})))));
                let first = resumed.resume(&seen.held);
                if WRITE_STOP.with(|stop| stop.take()).is_some() {
                    assert_eq!(first, "Started", "the resume has {nth} writes");
                    continue;
                }
                stops += 1;
                assert_eq!(first, "stopped");
                assert_eq!(
                    resumed.resume(&seen.held),
                    "Started",
                    "write {nth} commit {commits}"
                );
                let (opened, short, _) = resumed.next_starts(&Locals::default(), &blank());
                assert!(matches!(opened, Started::Live(..)) && short == 0);
            }
        }
        assert_eq!(stops, 4, "a resume ended at each of its two writes");
        drop(facts);
        ends();
        let plan = Plan {
            resumes: true,
            enroll: false,
            races: false,
            ..WHOLE
        };
        let changed = sweep_generation(1, kind, 1, COVERED, plan).unwrap();
        unmarked("resumed", &changed);
        let ends = ends();
        let finished = "write 1 commit true between 2: reruns [\"Started\"]";
        assert!(
            ends.get(finished).is_some_and(|times| *times > 0),
            "{ends:#?}"
        );
    }
}

#[test]
fn control_each_planted_defect_of_a_generation_change_is_marked() {
    use crate::failover::loss::tests::Plant;
    use crate::storage::warm_sim::ReplayPlant;
    let kind = KINDS[0];
    let marks_of = |changed: &Changed, kind: &str| {
        let marked = |line: &&String| line.contains("MARKS") && line.contains(kind);
        changed.lines.iter().filter(marked).count()
    };
    let defects = [
        (Defect::IgnoresLabel, "SERVED-OLD"),
        (Defect::Step(Plant::KeepsCheckpoint), "STUCK"),
        (Defect::Step(Plant::ChangesPages), "RECORD"),
        (Defect::Step(Plant::KeepsLabel), "STUCK"),
        (Defect::Step(Plant::Unconditional), "TWO"),
    ];
    for (defect, kind_of) in defects {
        let changed = defective(defect, || sweep_generation(1, kind, 1, COVERED, WHOLE)).unwrap();
        assert!(marks_of(&changed, kind_of) > 0, "{defect:?}: {kind_of}");
    }
    let paged = planted(Planted::Pages, || {
        sweep_generation(1, kind, 1, COVERED, WHOLE)
    })
    .unwrap();
    assert!(
        marks_of(&paged, "REFILL") > 0,
        "the coverage pages rolled back"
    );
    let replay = Planted::Replay(ReplayPlant::DropInserts);
    let dropped = planted(replay, || sweep_generation(1, kind, 1, PLAIN, WHOLE)).unwrap();
    assert!(
        marks_of(&dropped, "PREFIX") > 0,
        "a replay that drops inserts"
    );
    ends();
    let clean = sweep_generation(1, kind, 1, COVERED, WHOLE).unwrap();
    unmarked("the plants are cleared", &clean);
}
