use super::*;
use crate::failover::poll::Holder;
use crate::failover::supersede_tests::replace;
use crate::host::duties::Records;
use crate::host::recover::Recovery;
use crate::host::recover_reach_tests::{recovered_past_the_wait, recovered_under};
use crate::host::serve::record_tests::label_tests::generation_tests::{
    Locals, successor, successor_inputs, successor_volume,
};
use crate::host::serve::record_tests::no_instance;
use crate::storage::MetadataOutcome;
use crate::storage::device::sim::{SimControl, SimDisk, media};
use crate::storage::volume_fixture::MEDIA;

type SingleStage<'w> = Stage<'w, SimDisk>;

enum Answer {
    Read(Option<u64>),
    Wrote,
    Paged(bool),
}

#[derive(Clone)]
struct Heard {
    inner: Shared,
    answers: Rc<RefCell<Vec<Answer>>>,
    stale: Rc<RefCell<Option<crate::storage::store::Item>>>,
}

impl Heard {
    fn new(inner: &Shared) -> Self {
        Self {
            inner: inner.clone(),
            answers: Rc::default(),
            stale: Rc::default(),
        }
    }

    fn take(&self) -> Vec<Answer> {
        self.answers.take()
    }
}

impl crate::storage::store::Store for Heard {
    fn read(
        &mut self,
        key: &Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        use crate::failover::records::Record;
        let shard = matches!(key, Key::Shard(_));
        let read = match self.stale.borrow().clone() {
            Some(stood) if shard => Ok(Some(stood)),
            _ => self.inner.read(key),
        };
        if shard {
            let item = read.as_ref().ok().and_then(Option::as_ref);
            let record = item.and_then(|item| ShardRecord::decode(&item.value).ok());
            let generation = record.map(|record| record.generation.get());
            self.answers.borrow_mut().push(Answer::Read(generation));
        }
        read
    }

    fn write(
        &mut self,
        key: &Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        let outcome = self.inner.write(key, write);
        let refused = matches!(outcome, crate::storage::store::Outcome::NotCommitted(_));
        match key {
            Key::Shard(_) => self.answers.borrow_mut().push(Answer::Wrote),
            Key::Page(..) => self.answers.borrow_mut().push(Answer::Paged(refused)),
            _ => {}
        }
        outcome
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

fn other_reach(reach: Reach) -> Reach {
    match reach {
        Reach::Instance => Reach::Attached,
        Reach::Attached | Reach::Shared => Reach::Instance,
    }
}

struct Enrolled {
    kind: Kind,
    store: Shared,
    old: Media,
    held: Held,
    covered: Vec<u8>,
    covers: Vec<u8>,
    label: Option<crate::failover::records::Label>,
}

fn enrolled(kind: Kind, choices: &mut Choices, fills: &mut u64) -> Result<Enrolled, String> {
    let blank = media(MEDIA);
    let left = tenure(
        (single_store(kind.0), blank),
        &Held::new(),
        choices,
        fills,
        COVERING,
        &Start::Single(kind),
        None,
    )
    .map_err(|failure| format!("the enrolling tenure: {failure}"))?;
    if !labeled(&left.record, kind.0) {
        return Err(format!(
            "the enrolling tenure's record states {:?} under {:?}",
            left.record.reach, left.record.label
        ));
    }
    Ok(Enrolled {
        kind,
        label: left.record.label,
        held: state_after(&Held::new(), &left.acked, left.acked.len()),
        covered: left.covers_acked,
        covers: left.covers,
        store: left.store,
        old: left.media,
    })
}

fn successor_stage<R>(
    kind: Kind,
    store: &Shared,
    device: &Media,
    local: &Locals,
    body: impl for<'w> FnOnce(Result<SingleStage<'w>, crate::host::serve::loop_tests::Short>) -> R,
) -> Result<(R, usize), String> {
    let before = stored_record(store);
    if before.reach != kind.0 {
        return Err(format!("{KIND} record states {:?}", before.reach));
    }
    let held = RefCell::new(None::<SimControl>);
    let ran = staged_single_reach(
        (store.clone(), device.clone()),
        plain_storage,
        |store, device, arena, serving| {
            let sources = (&successor_inputs(), |_| local.clone());
            let (recovery, control) =
                recovered_past_the_wait(store, (device, true), (arena, serving), sources);
            held.replace(Some(control.clone()));
            (crate::host::recover_reach_tests::tenure(recovery), control)
        },
        |staged| {
            let live = staged.as_ref().ok();
            match live.and_then(|stage| other_kind(stage, kind, &before)) {
                Some(premise) => Err(premise),
                None => Ok(body(staged)),
            }
        },
    )?;
    let writes = held
        .take()
        .map_or(0, |control| control.accepted(Operation::Write));
    Ok((ran, writes))
}

fn successor_duties<'w>(stage: &SingleStage<'w>) -> Duties<'w, Shared, MemLog, TestPlatform> {
    let mut duties = step_duties_on(
        stage,
        stage.store.clone(),
        Some(policy_every(1_000_000)),
        STEP_US,
    );
    duties.records = Records {
        holder: Holder {
            volume: successor_volume(),
            ..crate::failover::fresh::tests::holder()
        },
        instance: &no_instance,
    };
    duties
}

struct Succeeded {
    held: Held,
    refused: usize,
    published: Vec<u8>,
    kept: bool,
}

const FRESH: usize = 3;

fn entering<'w>(
    stage: SingleStage<'w>,
    covered: Option<u8>,
    fills: &mut u64,
) -> (Opened, Option<(u8, String)>) {
    let mut duties = successor_duties(&stage);
    let storage = stage.storage;
    let mut filling: Filling<'w> = None;
    let mut payload = None::<Vec<u8>>;
    let mut ended = None::<(u8, String)>;
    let mut turns = 0;
    let mut fill = |owner: &mut TestOwner<'w, SimDisk>, now: u64| {
        let Some(n) = covered else { return true };
        let exit = duties.turn(owner, now);
        tick_fills(storage, now);
        turns += 1;
        if exit.is_some() || turns > CYCLE_TURNS {
            ended = Some((n, format!("waited {turns} turns to the exit {exit:?}")));
            return true;
        }
        if duties.open != Open::Opened {
            return false;
        }
        let bytes = payload.get_or_insert_with(|| sized(n, *fills, PLAIN.body));
        let outcome = match fill_sized(owner, storage, &mut filling, (n, bytes)) {
            None if filling.is_some() => return false,
            None => "refused its reservation".to_owned(),
            Some(Ok(())) => {
                *fills += 1;
                "acknowledged".to_owned()
            }
            Some(Err(FillPublishError::History(_))) => {
                payload = None;
                return false;
            }
            Some(Err(refused)) => format!("{refused:?}"),
        };
        ended = Some((n, outcome));
        true
    };
    let opened = read_keys_then(stage, Some(&mut fill));
    (opened, ended)
}

fn interval() -> Interval {
    Interval::new(CacheVersion(0), CacheVersion(5)).expect("an ordered interval")
}

fn acknowledging(
    mut stage: SingleStage<'_>,
    (covered, fresh): (&[u8], &[u8]),
    fills: &mut u64,
) -> Result<Succeeded, String> {
    let mut duties = successor_duties(&stage);
    if PLANTED.get() == Some(Planted::Impatient) {
        stage.patience = 0;
    }
    let (storage, store) = (stage.storage, stage.store.clone());
    let plan: Vec<(u8, bool)> = (covered.iter().map(|&n| (n, true)))
        .chain(fresh.iter().map(|&n| (n, false)))
        .collect();
    let mut filling: Filling<'_> = None;
    let mut payload = None::<Vec<u8>>;
    let mut left = Succeeded {
        held: Held::new(),
        refused: 0,
        published: Vec::new(),
        kept: false,
    };
    let (mut at, mut turns, mut removed) = (0, 0, false);
    let (mut fresh_filled, mut covered_at) = (0, false);
    let mut acked = Vec::<u8>::new();
    let failure = RefCell::new(None::<String>);
    let ended = Cell::new(false);
    let halted = Cell::new(false);
    let mut asked = None::<RequestId>;
    let (served, _) = stage.serve_until(
        |rounds, _, stop| {
            if PLANTED.get() == Some(Planted::Impatient) && ended.get() {
                rounds.frozen.set(true);
                asked = asked.or_else(|| rounds.try_get(*fresh.last()?).ok());
                if rounds.control.pending() == 0 {
                    return;
                }
            }
            if ended.get() || halted.get() || failure.borrow().is_some() {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, now| {
            let exit = duties.turn(owner, now);
            tick_fills(storage, now);
            acked.extend(covered_by(duties.acknowledged()));
            turns += 1;
            if turns > CYCLE_TURNS {
                failure.replace(Some(format!("the successor stalled at step {at}")));
                return exit;
            }
            if exit.is_some() || duties.open != Open::Opened || ended.get() {
                return exit;
            }
            if PLANTED.get() == Some(Planted::Stopped) {
                halted.set(true);
                return None;
            }
            if let Some(&(n, was_covered)) = plan.get(at) {
                let bytes = payload.get_or_insert_with(|| sized(n, *fills, PLAIN.body));
                let filled = fill_sized(owner, storage, &mut filling, (n, bytes));
                let refusal = match filled {
                    None if filling.is_some() => return None,
                    None => Some("its reservation".to_owned()),
                    Some(Ok(())) => None,
                    Some(Err(FillPublishError::History(_))) => {
                        payload = None;
                        return None;
                    }
                    Some(Err(refused)) => Some(format!("{refused:?}")),
                };
                match (refusal, was_covered) {
                    (None, _) => {
                        left.held.insert(n, bytes.clone());
                        *fills += 1;
                        if was_covered {
                            left.published.push(n);
                        } else {
                            fresh_filled += 1;
                        }
                    }
                    (Some(refusal), true) if refusal == "Superseded" => left.refused += 1,
                    (Some(refusal), _) => {
                        failure
                            .replace(Some(format!("object {n}: the FILL was refused {refusal}")));
                    }
                }
                (at, payload) = (at + 1, None);
                return None;
            }
            let Some(&n) = fresh.first() else {
                ended.set(true);
                return None;
            };
            if !removed {
                let mut budget = WorkBudget::new(1 << 20);
                match owner.invalidate_interval(&object_key(n), interval(), 4, &mut budget) {
                    Ok(Some(removal)) if removal.removed.is_some() => {
                        left.held.remove(&n);
                        removed = true;
                    }
                    Ok(_) | Err(InvalidateError::Contended | InvalidateError::History) => {}
                    Err(other) => {
                        failure.replace(Some(format!(
                            "object {n}: the INVALIDATE refused {other:?}"
                        )));
                    }
                }
                return None;
            }
            if acked.contains(&n) {
                covered_at = true;
                let idle = storage.with_suffix(|log| log.idle()).unwrap_or(false);
                let session = owner.tenure().get();
                let record = stored_record(&store);
                let recorded =
                    (record.ancestry.as_slice().iter()).any(|suffix| suffix.session == session);
                ended.set(idle && recorded && published(&duties) > 0);
            }
            None
        },
    );
    if let Some(failure) = failure.take() {
        return Err(failure);
    }
    if !ended.get() {
        return Err(format!(
            "the successor's tenure ended {:?} ahead of its workload's end",
            served.exit
        ));
    }
    if served.exit != Exit::Stopped {
        return Err(format!("the successor's tenure ended {:?}", served.exit));
    }
    if (fresh_filled, removed, covered_at) != (FRESH, true, true) {
        return Err(format!(
            "the successor's tenure acknowledged {fresh_filled} FILLs of {FRESH}, with its INVALIDATE held {removed} \
             and acknowledged by a page {covered_at}"
        ));
    }
    left.kept = served.teardown.is_err();
    Ok(left)
}

type Snapshot = (Vec<u8>, Vec<(String, String, Vec<u8>)>);

fn acknowledged(store: &Shared, device: &Media) -> Snapshot {
    let held = store.0.borrow();
    let kept = |key: &&Key| match key {
        Key::Shard(_) | Key::Page(..) => true,
        Key::Volume(volume) => *volume == successor_volume(),
        _ => false,
    };
    let records = (held.keys().filter(kept))
        .map(|key| {
            let item = held.current(key).expect("a listed key holds a version");
            (
                format!("{key:?}"),
                format!("{:?}", item.version),
                item.value.clone(),
            )
        })
        .collect();
    (device.borrow().clone(), records)
}

fn changed(before: &Snapshot, after: &Snapshot) -> Vec<String> {
    let mut changed = Vec::new();
    if before.0 != after.0 {
        changed.push("the successor's device".to_owned());
    }
    for record in &after.1 {
        if !before.1.contains(record) {
            changed.push(record.0.clone());
        }
    }
    if before.1.len() != after.1.len() && changed.is_empty() {
        changed.push("the set of records".to_owned());
    }
    changed
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Get(u8),
    Fill(u8),
    Cover(u8),
    Renew,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    View,
    Renewal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Serving,
    Delayed(u64),
    Early(u8, bool),
    Succeeding,
    Acting(usize, bool),
    Lingering(bool),
}

const ANSWER_ROUNDS: u64 = 16;

struct Plan {
    views: u64,
    delay: u64,
    early: Option<u8>,
    ahead: bool,
    fresh: Vec<u8>,
    acts: Vec<Act>,
    late: u8,
}

struct Late {
    exit: Exit,
    kept: bool,
    superseded: Option<u64>,
    shown: Option<(u64, Shown)>,
    early: Option<u8>,
    before: Option<Presented>,
    first: Opened,
    entry: Option<(u8, String)>,
    succeeded: Succeeded,
    snapshot: Snapshot,
    gets: Vec<Asked>,
    acts: Vec<String>,
    fills: Vec<(u8, u64)>,
    covers: Vec<(u8, u64)>,
    writes: usize,
    pages: usize,
}

type Asked = (u8, u64, Got, Option<Vec<u8>>, Vec<u8>);

fn names(answer: &Answer, generation: u64) -> bool {
    matches!(answer, Answer::Read(Some(named)) if *named > generation)
}

fn evidence_of(held: &ShardRecord) -> crate::failover::loss::Evidence {
    use crate::failover::loss::tests::single_reach::{ended, opened};
    match held.reach {
        Reach::Instance => ended(held),
        _ => opened(held),
    }
}

fn superseded_tenure(
    base: &Enrolled,
    (blank, local): (&Media, &Locals),
    plan: &Plan,
    fills: &mut u64,
) -> Result<Late, String> {
    let (store, old) = (base.store.clone(), base.old.clone());
    let stood = stored_record(&store);
    let _named = NamesAny;
    let staged = |staged: Result<SingleStage<'_>, _>| -> Result<Late, String> {
        let mut stage = match staged {
            Ok(stage) => match other_kind(&stage, base.kind, &stood) {
                Some(premise) => return Err(premise),
                None => stage,
            },
            Err((exit, outcome)) => {
                return Err(format!(
                    "the old owner's bring-up ended {exit:?} with {outcome:?}"
                ));
            }
        };
        if PLANTED.get() == Some(Planted::Impatient) {
            stage.patience = 0;
        }
        let heard = Heard::new(&stage.store);
        let mut duties = step_duties_on(
            &stage,
            heard.clone(),
            Some(policy_every(1_000_000)),
            STEP_US,
        );
        duties.records.instance = &no_instance;
        let storage = stage.storage;
        let turn_now = Cell::new(0_u64);
        let wanted = Cell::new(None::<u8>);
        let asked = RefCell::new(Vec::<(u8, RequestId, Vec<u8>, u64)>::new());
        let duty_ran = Cell::new(None::<u64>);
        let last_sent = Cell::new(0_u64);
        let gets = RefCell::new(Vec::new());
        let old_held = RefCell::new(base.held.clone());
        let finished = Cell::new(false);
        let failure = RefCell::new(None::<String>);
        let shown = Cell::new(None::<(u64, Shown)>);
        let mut phase = Phase::Serving;
        let (mut views, mut writes, mut waited) = (0_u64, 0_usize, 0);
        let mut turns = 0;
        let mut late_fills = Vec::<(u8, u64)>::new();
        let mut acked = Vec::<(u8, u64)>::new();
        let mut pages = 0_usize;
        let mut superseded = None::<u64>;
        let mut covered = base.covered.clone();
        let mut early = None::<u8>;
        let mut nested = None::<(Opened, Option<(u8, String)>, Succeeded, Snapshot)>;
        let mut before = None::<Presented>;
        let mut log = Vec::<String>::new();
        let mut filling: Filling<'_> = None;
        let mut payload = None::<Vec<u8>>;
        let mut answered = 0;
        let client = |rounds: &Rounds<'_>, turn: u64| {
            turn_now.set(turn);
            let over = duty_ran.get().is_some_and(|ran| turn > ran + 1);
            let mut asked = asked.borrow_mut();
            asked.retain_mut(|(n, id, bytes, sent)| {
                let Some(outcome) = rounds.fetched_late(*id, bytes) else {
                    return true;
                };
                let (got, partial) = match outcome {
                    Fetched::Complete if PLANTED.get() == Some(Planted::Incomplete) => (
                        Got::Other("Complete, read as ended incomplete".to_owned()),
                        std::mem::take(bytes),
                    ),
                    Fetched::Complete => (Got::Bytes(std::mem::take(bytes)), Vec::new()),
                    Fetched::Missing if bytes.is_empty() => (Got::Missing, Vec::new()),
                    other => (Got::Other(format!("{other:?}")), std::mem::take(bytes)),
                };
                let held = old_held.borrow().get(n).cloned();
                gets.borrow_mut().push((*n, *sent, got, held, partial));
                false
            });
            let due = |(at, _)| turn >= at + 2 && last_sent.get() < at + 2;
            if over && shown.get().is_some_and(due) {
                wanted.set(Some(plan.late));
            }
            if let Some(n) = wanted.take() {
                match rounds.try_get(n) {
                    Ok(id) => {
                        last_sent.set(turn);
                        asked.push((n, id, Vec::new(), turn));
                    }
                    Err(refused) if over => {
                        let refused = format!("the late GET of object {n} was refused {refused:?}");
                        failure.replace(Some(refused));
                    }
                    Err(refused) => {
                        let got = Got::Other(format!("refused {refused:?}"));
                        gets.borrow_mut().push((n, turn, got, None, Vec::new()));
                    }
                }
            }
        };
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                client(rounds, turn);
                if finished.get() || failure.borrow().is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let turn = turn_now.get();
                duty_ran.set(Some(turn));
                let exit = duties.turn(owner, now);
                tick_fills(storage, now);
                acked.extend((covered_by(duties.acknowledged()).into_iter()).map(|n| (n, turn)));
                turns += 1;
                if turns > CYCLE_TURNS {
                    failure.replace(Some(format!("the old owner stalled in {phase:?}")));
                    return exit;
                }
                for answer in heard.take() {
                    let named = names(&answer, stood.generation.get());
                    match answer {
                        Answer::Read(_) => {
                            views += 1;
                            if named && shown.get().is_none() {
                                shown.set(Some((turn, Shown::View)));
                            }
                        }
                        Answer::Wrote if superseded.is_some() => writes += 1,
                        Answer::Paged(true) => pages += 1,
                        Answer::Wrote | Answer::Paged(false) => {}
                    }
                }
                if exit.is_some() || duties.open != Open::Opened {
                    return exit;
                }
                match phase {
                    Phase::Serving if views >= plan.views => phase = Phase::Delayed(plan.delay),
                    Phase::Serving => {}
                    Phase::Delayed(0) => {
                        let held = stored_record(&store);
                        let evidence = evidence_of(&held);
                        let stood = store.0.borrow().current(&Key::Shard(shard())).cloned();
                        let started = replace(&store, &evidence, successor());
                        if !matches!(started, Ok(Some(_))) {
                            failure.replace(Some(format!("the successor write ended {started:?}")));
                        }
                        superseded = Some(turn);
                        if PLANTED.get() == Some(Planted::Unread) {
                            heard.stale.replace(stood);
                        }
                        phase = plan
                            .early
                            .map_or(Phase::Succeeding, |n| Phase::Early(n, false));
                    }
                    Phase::Delayed(left) => phase = Phase::Delayed(left - 1),
                    Phase::Early(n, false) => {
                        let mut budget = WorkBudget::new(1 << 20);
                        match owner.invalidate_interval(&object_key(n), interval(), 4, &mut budget)
                        {
                            Ok(Some(_)) => {
                                old_held.borrow_mut().remove(&n);
                                phase = Phase::Early(n, true);
                            }
                            Ok(None) | Err(InvalidateError::Contended) => {}
                            Err(other) => {
                                log.push(format!("early cover of {n} refused {other:?}"));
                                phase = Phase::Succeeding;
                            }
                        }
                    }
                    Phase::Early(n, true) => {
                        if acked.iter().any(|(acked, _)| *acked == n) {
                            covered.push(n);
                            early = Some(n);
                            phase = Phase::Succeeding;
                        }
                    }
                    Phase::Succeeding => {
                        if PLANTED.get() == Some(Planted::Pages) {
                            first_pages(&store);
                        }
                        if PLANTED.get() == Some(Planted::Reached) {
                            crate::failover::takeover::tests::rewrite(&store, |record| {
                                ShardRecord {
                                    reach: other_reach(record.reach),
                                    ..record
                                }
                            });
                        }
                        if plan.ahead {
                            let shown = presented(base, (blank, local), false).and_then(
                                |(mut text, mut marks)| {
                                    if PLANTED.get() == Some(Planted::Relabelled) {
                                        let again = presented(base, (blank, local), true)?;
                                        text = format!("{text}, then {}", again.0);
                                        marks.extend(again.1);
                                    }
                                    Ok((text, marks))
                                },
                            );
                            match shown {
                                Ok(shown) => before = Some(shown),
                                Err(premise) => {
                                    failure.replace(Some(premise));
                                    return None;
                                }
                            }
                        }
                        let key = covered.first().copied();
                        let first =
                            successor_stage(
                                base.kind,
                                &store,
                                blank,
                                local,
                                |staged| match staged {
                                    Ok(stage) => entering(stage, key, fills),
                                    short => (probed(short), None),
                                },
                            );
                        let second = first.and_then(|((first, entry), _)| {
                            let acknowledge = |staged: Result<SingleStage<'_>, _>| match staged {
                                Ok(stage) => acknowledging(stage, (&covered, &plan.fresh), fills),
                                Err((exit, outcome)) => Err(format!(
                                    "the successor's bring-up ended {exit:?} with {outcome:?}"
                                )),
                            };
                            let (succeeded, _) =
                                successor_stage(base.kind, &store, blank, local, acknowledge)?;
                            Ok((first, entry, succeeded?))
                        });
                        match second {
                            Ok((first, entry, succeeded)) => {
                                let snapshot = acknowledged(&store, blank);
                                nested = Some((first, entry, succeeded, snapshot));
                                phase = Phase::Acting(0, false);
                                let named = matches!(
                                    PLANTED.get(),
                                    Some(Planted::Named | Planted::Incomplete | Planted::Hasty)
                                );
                                crate::storage::store::plant::NAMES_ANY.set(named);
                            }
                            Err(refusal) => {
                                failure.replace(Some(refusal));
                            }
                        }
                    }
                    Phase::Acting(at, waiting) => match plan.acts.get(at) {
                        None => phase = Phase::Lingering(false),
                        Some(&Act::Get(n)) if !waiting => {
                            wanted.set(Some(n));
                            answered = gets.borrow().len();
                            phase = Phase::Acting(at, true);
                        }
                        Some(Act::Get(_)) => {
                            if gets.borrow().len() > answered {
                                phase = Phase::Acting(at + 1, false);
                            }
                        }
                        Some(&Act::Fill(n)) => {
                            let bytes = payload.get_or_insert_with(|| sized(n, *fills, PLAIN.body));
                            let filled = fill_sized(owner, storage, &mut filling, (n, bytes));
                            let outcome = match filled {
                                None if filling.is_some() => return None,
                                None => "refused its reservation".to_owned(),
                                Some(Ok(())) => {
                                    old_held.borrow_mut().insert(n, bytes.clone());
                                    *fills += 1;
                                    late_fills.push((n, turn));
                                    "acknowledged".to_owned()
                                }
                                Some(Err(refused)) => format!("refused {refused:?}"),
                            };
                            log.push(format!("fill of {n} {outcome}"));
                            payload = None;
                            phase = Phase::Acting(at + 1, false);
                        }
                        Some(&Act::Cover(n)) => {
                            let mut budget = WorkBudget::new(1 << 20);
                            let held = owner.invalidate_interval(
                                &object_key(n),
                                interval(),
                                4,
                                &mut budget,
                            );
                            let outcome = match held {
                                Ok(Some(_)) => {
                                    old_held.borrow_mut().remove(&n);
                                    if PLANTED.get() == Some(Planted::Hasty) {
                                        acked.push((n, turn));
                                    }
                                    "held".to_owned()
                                }
                                Ok(None) => "queued".to_owned(),
                                Err(refused) => format!("refused {refused:?}"),
                            };
                            log.push(format!("cover of {n} {outcome}"));
                            phase = Phase::Acting(at + 1, false);
                        }
                        Some(Act::Renew) => {
                            let mut client = crate::storage::store::Client::open(
                                heard.clone(),
                                MemLog::default(),
                            )
                            .expect("a client over the old owner's store");
                            let read =
                                crate::host::renewal::Renewal::new(&mut client).read(owner, now);
                            let generation = stood.generation.get();
                            if heard.take().iter().any(|answer| names(answer, generation)) {
                                shown.set(shown.get().or(Some((turn, Shown::Renewal))));
                            }
                            log.push(format!("renewal read {read:?}"));
                            phase = Phase::Acting(at + 1, false);
                        }
                    },
                    Phase::Lingering(sent) => {
                        waited += 1;
                        let due = shown.get().is_some_and(|(at, _)| turn >= at + 2);
                        if !sent && due {
                            wanted.set(Some(plan.late));
                            answered = gets.borrow().len();
                            phase = Phase::Lingering(true);
                        }
                        if waited > 120 || (sent && gets.borrow().len() > answered) {
                            finished.set(true);
                        }
                    }
                }
                None
            },
        );
        let answered_by = shown.get().map_or(0, |(at, _)| at + 2 + ANSWER_ROUNDS);
        for turn in turn_now.get() + 1..=answered_by {
            client(&stage.rounds, turn);
            stage.rounds.round();
        }
        if let Some(failure) = failure.take() {
            return Err(failure);
        }
        let Some((first, entry, succeeded, snapshot)) = nested else {
            return Err(format!(
                "the old owner's tenure ended {:?} ahead of the successor's first tenure",
                served.exit
            ));
        };
        let mut gets = gets.take();
        for (n, _, handed, sent) in asked.take() {
            let unanswered = format!("unanswered: the tenure ended {:?}", served.exit);
            let held = old_held.borrow().get(&n).cloned();
            gets.push((n, sent, Got::Other(unanswered), held, handed));
        }
        Ok(Late {
            exit: served.exit,
            kept: served.teardown.is_err(),
            superseded,
            shown: shown.get(),
            early,
            before,
            first,
            entry,
            succeeded,
            snapshot,
            gets,
            acts: log,
            fills: late_fills,
            covers: acked,
            writes,
            pages,
        })
    };
    staged_single_reach(
        (store.clone(), old.clone()),
        plain_storage,
        |store, old, arena, serving| single_tenure((store, old), arena, serving),
        staged,
    )
}

type Presented = (String, Vec<String>);

fn presented(
    base: &Enrolled,
    (blank, local): (&Media, &Locals),
    relabelled: bool,
) -> Result<Presented, String> {
    use crate::failover::takeover::tests::rewrite;
    let stood = stored_record(&base.store).label;
    if relabelled {
        rewrite(&base.store, |record| ShardRecord {
            label: base.label,
            ..record
        });
    }
    let untouched = (base.old.borrow().clone(), blank.borrow().clone());
    let run = || {
        successor_stage(base.kind, &base.store, &base.old, local, |staged| {
            let staged = match staged {
                Err((_, outcome)) if PLANTED.get() == Some(Planted::Unheld) => {
                    Err((Exit::Deposed, outcome))
                }
                staged => staged,
            };
            let other = Some(MetadataOutcome::OtherDevice);
            let refused = matches!(
                &staged,
                Err((Exit::Refused(crate::host::Refusal::Device { .. }), outcome)) if *outcome == other
            );
            (refused, probed(staged))
        })
    };
    let ran = crate::sim::unwind::caught(run);
    if relabelled {
        rewrite(&base.store, |record| ShardRecord {
            label: stood,
            ..record
        });
    }
    let ((refused, opened), writes) = match ran {
        Ok(staged) => staged?,
        Err(panic) => ((false, Opened::Panicked(panic)), 0),
    };
    let mut marks = Vec::new();
    if !refused {
        marks.push(format!(
            "DEVICE: the old device under the new name ended {}",
            brief(&opened)
        ));
    }
    if writes > 0 {
        marks.push(format!(
            "DEVICE: the open of the old device under the new name sent {writes} writes that the device accepted"
        ));
    }
    if (base.old.borrow().clone(), blank.borrow().clone()) != untouched {
        marks.push(
            "DEVICE: the open of the old device under the new name wrote to a device".to_owned(),
        );
    }
    Ok((brief(&opened), marks))
}

struct NamesAny;

impl Drop for NamesAny {
    fn drop(&mut self) {
        crate::storage::store::plant::NAMES_ANY.set(false);
    }
}

struct Replaced {
    line: String,
    marks: Vec<String>,
    counts: [usize; 10],
}

fn brief(opened: &Opened) -> String {
    match opened {
        Opened::Live { reason, served, .. } => {
            let shown = served.values().filter(|got| **got != Got::Missing).count();
            format!("Live {reason} serving {shown}")
        }
        Opened::Short { exit, outcome } => format!("Short {exit} {outcome}"),
        Opened::Panicked(panic) => format!("panicked at {panic}"),
    }
}

fn plan_of(base: &Enrolled, draws: &mut Choices) -> Result<Plan, String> {
    let keys: Vec<u8> = KEYS.collect();
    let held: Vec<u8> = base.held.keys().copied().collect();
    let mut pick = |from: &[u8]| from[draws.next(from.len() as u64) as usize];
    if held.len() < 2 {
        return Err(format!(
            "generation g holds {} objects, short of the two its late acts name",
            held.len()
        ));
    }
    let early = (pick(&[0, 1]) == 0).then(|| pick(&held));
    let rest: Vec<u8> = (held.iter().copied())
        .filter(|n| Some(*n) != early)
        .collect();
    let open: Vec<u8> = (keys.iter().copied())
        .filter(|n| !base.covers.contains(n) && Some(*n) != early)
        .collect();
    let mut fresh = Vec::new();
    while fresh.len() < FRESH {
        let n = pick(&open);
        if !fresh.contains(&n) {
            fresh.push(n);
        }
    }
    let mut acts = vec![
        Act::Get(pick(&rest)),
        Act::Fill(pick(&open)),
        Act::Get(pick(&keys)),
    ];
    let cover = Act::Cover(pick(&rest));
    if pick(&[0, 1]) == 0 {
        acts.push(cover);
    }
    if pick(&[0, 1]) == 0 {
        acts.push(Act::Renew);
    }
    for at in (1..acts.len()).rev() {
        acts.swap(at, pick(&[0, 1, 2, 3, 4][..=at]) as usize);
    }
    Ok(Plan {
        views: 1 + u64::from(pick(&[0, 1])),
        delay: u64::from(pick(&[0, 1, 2, 3])),
        early,
        ahead: pick(&[0, 1]) == 0,
        fresh,
        acts,
        late: pick(&rest),
    })
}

fn replacement(kind: Kind, seed: u64) -> Result<Replaced, String> {
    use crate::host::recover_reach_tests::local_for;
    use crate::sim::unwind::caught;
    let _facts = facts_of(kind.1);
    let _run = crate::storage::device::sim::Run::hold(seed);
    let mut choices = Choices::of(seed);
    let mut draws = Choices::of(seed ^ 0x5eed_c0de);
    let mut fills = 0;
    let base = enrolled(kind, &mut choices, &mut fills)?;
    let generation = stored_record(&base.store).generation.get();
    let plan = plan_of(&base, &mut draws)?;
    let (blank, local) = (media(MEDIA), Locals::default());
    let late = superseded_tenure(&base, (&blank, &local), &plan, &mut fills)?;
    let renamed = stored_record(&base.store).label.map(|label| label.id);
    if renamed == base.label.map(|label| label.id) {
        return Err(format!("the two devices hold one format ID, {renamed:?}"));
    }
    let mut marks = Vec::new();
    if !matches!(&late.first, Opened::Live { served, .. } if served.values().all(|got| *got == Got::Missing))
    {
        marks.push(format!(
            "ENTRY: the new generation's first open ended {}",
            brief(&late.first)
        ));
    }
    let mut refused = late.succeeded.refused;
    match &late.entry {
        None => {}
        Some((_, outcome)) if outcome == "Superseded" => refused += 1,
        Some((n, outcome)) if outcome == "acknowledged" => marks.push(format!(
            "COVERED: the first Live owner of generation g + 1 filled object {n} behind the INVALIDATE that \
             generation g acknowledged"
        )),
        Some((n, outcome)) => {
            return Err(format!(
                "object {n}: the FILL through the first Live owner of generation g + 1 {outcome}"
            ));
        }
    }
    for n in &late.succeeded.published {
        marks.push(format!(
            "COVERED: object {n} is filled at g + 1 behind the INVALIDATE that generation g acknowledged"
        ));
    }
    let behind = |turn: u64| late.shown.is_some_and(|(at, _)| turn >= at + 2);
    if late.shown.is_some() && !late.gets.iter().any(|(_, sent, ..)| behind(*sent)) {
        return Err(
            "no GET was sent two rounds behind the record read that showed the successor"
                .to_owned(),
        );
    }
    let (mut gap, mut unread) = (0, 0);
    for (n, sent, got, held, partial) in &late.gets {
        let (handed, whole) = match got {
            Got::Bytes(bytes) => (bytes, true),
            Got::Other(_) if !partial.is_empty() => (partial, false),
            Got::Missing | Got::Other(_) => continue,
        };
        let written = held.as_ref().is_some_and(|held| match whole {
            true => held == handed,
            false => held.starts_with(handed),
        });
        if behind(*sent) && whole {
            marks.push(format!(
                "OWNER: the old owner answered the GET of object {n} with bytes behind the record read that showed its successor"
            ));
        } else if behind(*sent) {
            marks.push(format!(
                "OWNER: the old owner handed bytes to the GET of object {n}, which ended incomplete, behind the \
                 record read that showed its successor"
            ));
        } else if !written {
            marks.push(format!(
                "BYTES: the old owner served object {n} with bytes no FILL of generation g wrote"
            ));
        } else if late.shown.is_some() {
            gap += 1;
        } else {
            unread += 1;
        }
    }
    let mut late_fills = 0;
    for (n, at) in &late.fills {
        if behind(*at) {
            marks.push(format!(
                "OWNER: the old owner acknowledged the FILL of object {n} behind the record read that showed its successor"
            ));
        } else {
            late_fills += 1;
        }
    }
    for (n, _) in late.covers.iter().filter(|(_, at)| behind(*at)) {
        marks.push(format!(
            "OWNER: the old owner acknowledged the INVALIDATE of object {n} behind the record read that showed its successor"
        ));
    }
    if late.exit != Exit::Deposed {
        marks.push(format!(
            "UNDEPOSED: the old owner's tenure ended {:?}",
            late.exit
        ));
    }
    for (who, kept) in [("old owner", late.kept), ("successor", late.succeeded.kept)] {
        if kept {
            marks.push(format!("SHUT: the {who}'s shutdown kept its owner"));
        }
    }
    for what in changed(&late.snapshot, &acknowledged(&base.store, &blank)) {
        marks.push(format!("WROTE: the old owner's late work changed {what}"));
    }
    if let Some((_, behind)) = &late.before {
        marks.extend(behind.iter().cloned());
    }
    let state = || {
        (
            acknowledged(&base.store, &blank),
            base.old.borrow().clone(),
            commits(&base.store),
        )
    };
    let untouched = state();
    let returned = caught(|| {
        let arena = crate::storage::gate_fixture::arena_with(16, 9);
        let log = crate::failover::fresh::tests::Log::default();
        let inputs = crate::host::recover_tests::inputs();
        let sources = (&inputs, |role| local_for(role, &base.store, &log));
        let clock: Box<dyn crate::storage::ServingClock> =
            Box::new(crate::storage::gate_fixture::ZeroClock);
        let (recovery, control): (_, SimControl) =
            recovered_under(&base.store, (&base.old, true), (&arena, clock), sources);
        let exit = match recovery {
            Recovery::Tenure(_) => None,
            Recovery::Ended(ended) => Some(format!("{:?}", ended.exit)),
            Recovery::Waits => Some("Waits".to_owned()),
        };
        (exit, control.accepted(Operation::Write))
    });
    let returned = match returned {
        Ok((exit, writes)) => {
            if writes > 0 {
                marks.push(format!(
                    "WROTE: the old holder's restart sent {writes} writes that its device accepted"
                ));
            }
            exit.unwrap_or_else(|| {
                marks.push("RETURNED: the old holder's restart took a tenure".to_owned());
                "a tenure".to_owned()
            })
        }
        Err(panic) => {
            marks.push(format!(
                "PANIC: the old holder's restart panicked at {panic}"
            ));
            "a panic".to_owned()
        }
    };
    if state() != untouched {
        marks.push("WROTE: the old holder's restart changed a device or a record".to_owned());
    }
    let behind = match plan.ahead {
        true => None,
        false => {
            let relabelled = PLANTED.get() == Some(Planted::Relabelled);
            Some(presented(&base, (&blank, &local), relabelled)?)
        }
    };
    if let Some((_, refused)) = &behind {
        marks.extend(refused.iter().cloned());
    }
    let last = match caught(|| successor_stage(kind, &base.store, &blank, &local, probed)) {
        Ok(staged) => staged?.0,
        Err(panic) => Opened::Panicked(panic),
    };
    let mut served_last = 0;
    match &last {
        Opened::Live { served, .. } => {
            for (n, got) in served {
                let wanted = late.succeeded.held.get(n);
                let agrees = match got {
                    Got::Bytes(bytes) => wanted == Some(bytes),
                    Got::Missing => wanted.is_none(),
                    Got::Other(_) => false,
                };
                served_last += usize::from(matches!(got, Got::Bytes(_)));
                if !agrees {
                    marks.push(format!(
                        "SERVED: the restart of generation g + 1 answers the GET of object {n} with other than its first tenure left"
                    ));
                }
            }
        }
        other => marks.push(format!(
            "SERVED: the restart of generation g + 1 ended {}",
            brief(other)
        )),
    }
    let ended = |(text, refused): &Presented| match refused.is_empty() {
        true => "OtherDevice".to_owned(),
        false => text.clone(),
    };
    let presentation = match (&late.before, &behind) {
        (Some(before), _) => format!(
            "ahead of the successor's enrollment ended {}",
            ended(before)
        ),
        (None, Some(behind)) => format!("behind the successor's tenure ended {}", ended(behind)),
        (None, None) => "was not presented".to_owned(),
    };
    let (shown, ending) = match late.shown {
        Some((_, Shown::Renewal)) => ("a renewal read", [1, 0, 0]),
        Some((_, Shown::View)) => ("a view", [0, 1, 0]),
        None if late.pages > 0 => ("a refused page write", [0, 0, 1]),
        None => {
            return Err(format!(
                "the old owner's tenure ended {:?} behind no record read that named its successor and no refused \
                 page write",
                late.exit
            ));
        }
    };
    let covers = late
        .acts
        .iter()
        .filter(|act| act.ends_with(" held"))
        .count();
    let detail = format!(
        "{:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
        late.superseded,
        late.shown.map(|(at, _)| at),
        plan.acts,
        late.acts,
        late.gets
            .iter()
            .map(|(n, sent, got, _, _)| (n, sent, got))
            .collect::<Vec<_>>(),
        late.succeeded.held,
        late.early,
        presentation,
    );
    let mut identity = 0xcbf2_9ce4_8422_2325_u64;
    for byte in detail.bytes() {
        identity = (identity ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
    }
    let line = format!(
        "single-reach replacements: seed {seed}: generation {generation} superseded with its owner running; the old \
         owner answered {gap} GETs ahead of the read that showed its successor and {unread} where no read showed it, \
         acknowledged {late_fills} late fills, held {covers} \
         late covers and sent {} record writes, and ended {:?} behind {shown}; generation {} opened with no entry, \
         refused {refused} fills behind covers of generation {generation} and served {served_last} objects behind a restart; \
         the old holder's restart ended {returned}; the old device under the new name {presentation}; identity \
         {identity:016x}",
        late.writes,
        late.exit,
        generation + 1,
    );
    Ok(Replaced {
        line,
        marks,
        counts: [
            gap,
            unread,
            late_fills,
            late.writes,
            refused,
            usize::from(plan.ahead),
            usize::from(late.early.is_some()),
            ending[0],
            ending[1],
            ending[2],
        ],
    })
}

pub(crate) fn single_reach_replacements(
    kind: Kind,
    seeds: std::ops::RangeInclusive<u64>,
) -> Result<Vec<String>, String> {
    let named = named(kind);
    let mut lines = Vec::new();
    let mut totals = [0; 10];
    for seed in seeds.clone() {
        let replaced = crate::host::serve::tests::inline(|| replacement(kind, seed))
            .map_err(|failure| format!("seed {seed}: {failure}"))?;
        if !replaced.marks.is_empty() {
            return Err(format!("seed {seed}: marked {:#?}", replaced.marks));
        }
        for (total, count) in totals.iter_mut().zip(replaced.counts) {
            *total += count;
        }
        lines.push(replaced.line.replacen("seed ", &format!("{named}seed "), 1));
    }
    let [
        gap,
        unread,
        fills,
        writes,
        refused,
        ahead,
        early,
        renewal,
        view,
        fence,
    ] = totals;
    lines.push(format!(
        "single-reach replacements: {named}{} seeds; old owners answered {gap} GETs ahead of the read that showed the successor \
         and {unread} where no read showed it, \
         acknowledged {fills} late fills and sent {writes} record writes; successors refused {refused} fills behind covers \
         of the old generation, in {early} seeds one acknowledged behind the successor write; old owners ended behind a \
         renewal read {renewal}, a view {view} and a refused page write {fence}; the old device was refused ahead of \
         the successor's enrollment {ahead} and behind its tenure {}",
        seeds.clone().count(),
        seeds.count() - ahead,
    ));
    Ok(lines)
}

fn four_seeds_pass(kind: Kind) {
    let lines =
        single_reach_replacements(kind, 1..=4).unwrap_or_else(|failure| panic!("{failure}"));
    let reached = [
        [
            "ended Deposed behind a view;",
            "ahead of the successor's enrollment ended OtherDevice;",
        ],
        [
            "ended Deposed behind a refused page write;",
            "ahead of the successor's enrollment ended OtherDevice;",
        ],
        [
            "ended Deposed behind a renewal read;",
            "ahead of the successor's enrollment ended OtherDevice;",
        ],
        [
            "ended Deposed behind a refused page write;",
            "behind the successor's tenure ended OtherDevice;",
        ],
    ];
    for (line, reached) in lines.iter().zip(reached) {
        for text in reached.into_iter().chain([
            "opened with no entry,",
            "served 2 objects behind a restart;",
            "the old holder's restart ended Retired;",
        ]) {
            assert!(line.contains(text), "{text}: {line}");
        }
    }
    let summary = lines.last().expect("a summary line");
    assert!(summary.contains("old owners answered 1 GETs"), "{summary}");
    assert!(summary.contains("successors refused 14 fills"), "{summary}");
}

#[test]
fn a_replacement_on_instance_reach_deposes_the_old_owner_and_refuses_the_old_device() {
    four_seeds_pass(INSTANCE);
}

#[test]
fn a_replacement_on_attached_reach_deposes_the_old_owner_and_refuses_the_old_device() {
    four_seeds_pass(ATTACHED);
}

fn marks_under(plant: Planted, mark: &str) -> Vec<String> {
    marks_on(INSTANCE, plant, mark)
}

fn marks_on(kind: Kind, plant: Planted, mark: &str) -> Vec<String> {
    marks_at(kind, 3, plant, mark)
}

fn marks_at(kind: Kind, seed: u64, plant: Planted, mark: &str) -> Vec<String> {
    let run = || crate::host::serve::tests::inline(|| replacement(kind, seed));
    let replaced = planted(plant, run).unwrap_or_else(|failure| panic!("{failure}"));
    let other: Vec<&String> = (replaced.marks.iter())
        .filter(|found| !found.starts_with(mark))
        .collect();
    assert!(other.is_empty(), "{other:#?}");
    replaced.marks
}

#[test]
fn control_an_old_owner_that_names_every_record_answers_a_get_behind_the_read_that_showed_its_successor()
 {
    let marks = marks_under(Planted::Named, "OWNER");
    let answered = "OWNER: the old owner answered the GET of object";
    assert!(
        marks.iter().any(|mark| mark.starts_with(answered)),
        "{marks:#?}"
    );
}

#[test]
fn control_a_record_that_names_the_old_device_s_label_serves_that_device_at_the_new_generation() {
    let marks = marks_under(Planted::Relabelled, "DEVICE");
    let served = "DEVICE: the old device under the new name ended Live";
    assert!(
        marks.iter().any(|mark| mark.starts_with(served)),
        "{marks:#?}"
    );
}

#[test]
fn control_coverage_pages_rolled_back_ahead_of_the_successor_admit_a_fill_the_old_generation_invalidated()
 {
    let marks = marks_under(Planted::Pages, "COVERED");
    assert!(
        marks.iter().any(|mark| mark.starts_with("COVERED: object")),
        "{marks:#?}"
    );
}

#[test]
fn control_an_old_owner_of_attached_reach_that_names_every_record_answers_a_get_behind_the_read_that_showed_its_successor()
 {
    let marks = marks_on(ATTACHED, Planted::Named, "OWNER");
    let answered = "OWNER: the old owner answered the GET of object";
    assert!(
        marks.iter().any(|mark| mark.starts_with(answered)),
        "{marks:#?}"
    );
}

fn told(plant: Planted) -> Result<String, String> {
    let run = || crate::host::serve::tests::inline(|| replacement(INSTANCE, 3));
    planted(plant, run).map(|replaced| format!("{} {:?}", replaced.line, replaced.marks))
}

#[test]
fn control_a_record_rewritten_to_the_other_reach_ahead_of_the_successor_s_open_fails_the_kind_s_premise()
 {
    let failure = told(Planted::Reached).expect_err("the rewritten reach fails the kind's premise");
    let premise = "KIND: the single-reach tenure's record states Attached";
    assert!(failure.contains(premise), "{failure}");
}

#[test]
fn control_an_old_owner_whose_record_reads_answer_the_old_record_is_shown_its_successor_by_no_read()
{
    let told = told(Planted::Unread).unwrap_or_else(|failure| failure);
    for read in [
        "behind a view",
        "behind a renewal read",
        "the record read that showed",
    ] {
        assert!(!told.contains(read), "{read}: {told}");
    }
    let unshown = "behind no record read that named its successor and no refused page write";
    assert!(told.contains(unshown), "{told}");
}

#[test]
fn control_an_old_owner_that_names_every_record_acknowledges_a_fill_behind_the_read_that_showed_its_successor()
 {
    let marks = marks_under(Planted::Named, "OWNER");
    let acknowledged = "OWNER: the old owner acknowledged the FILL of object";
    assert!(
        marks.iter().any(|mark| mark.starts_with(acknowledged)),
        "{marks:#?}"
    );
}

#[test]
fn control_an_old_owner_that_answers_a_cover_ahead_of_its_page_acknowledges_an_invalidate_behind_the_read_that_showed_its_successor()
 {
    let marks = marks_at(INSTANCE, 10, Planted::Hasty, "OWNER");
    let acknowledged = "OWNER: the old owner acknowledged the INVALIDATE of object";
    assert!(
        marks.iter().any(|mark| mark.starts_with(acknowledged)),
        "{marks:#?}"
    );
}

#[test]
fn control_a_get_that_hands_bytes_and_ends_incomplete_behind_the_read_that_showed_the_successor_is_marked()
 {
    let marks = marks_under(Planted::Incomplete, "OWNER");
    let handed = "OWNER: the old owner handed bytes to the GET of object";
    assert!(
        marks.iter().any(|mark| mark.starts_with(handed)),
        "{marks:#?}"
    );
}

#[test]
fn control_a_tenure_whose_shutdown_keeps_its_owner_fails_the_history() {
    let marks = marks_under(Planted::Impatient, "SHUT");
    assert_eq!(marks, ["SHUT: the successor's shutdown kept its owner"]);
}

#[test]
fn control_an_old_device_refused_as_another_device_through_another_exit_than_held_is_marked() {
    let marks = marks_under(Planted::Unheld, "DEVICE");
    let ended = "DEVICE: the old device under the new name ended Short Deposed";
    assert!(
        marks.iter().any(|mark| mark.starts_with(ended)),
        "{marks:#?}"
    );
}

#[test]
fn control_coverage_pages_rolled_back_ahead_of_the_successor_admit_a_covered_fill_in_its_first_live_tenure()
 {
    let marks = marks_under(Planted::Pages, "COVERED");
    let first = "COVERED: the first Live owner of generation g + 1 filled object";
    assert!(
        marks.iter().any(|mark| mark.starts_with(first)),
        "{marks:#?}"
    );
}

#[test]
fn control_an_acknowledging_tenure_stopped_ahead_of_its_workload_fails_the_history() {
    let failure = told(Planted::Stopped).expect_err("a workload stopped short fails the history");
    assert!(failure.contains("ahead of its workload's end"), "{failure}");
}

const TRUE_ROUND_US: u64 = 50_000;

struct Rated {
    true_us: Rc<Cell<u64>>,
    ppm: u64,
}

impl crate::storage::ServingClock for Rated {
    fn now_us(&self) -> Option<u64> {
        Some(self.true_us.get() * self.ppm / 1_000_000)
    }
}

struct Moving;

impl Moving {
    fn over(true_us: &Rc<Cell<u64>>) -> Self {
        let true_us = Rc::clone(true_us);
        let moved: crate::host::serve::loop_tests::RoundObserver =
            Box::new(move |_, _| true_us.set(true_us.get() + TRUE_ROUND_US));
        crate::host::serve::loop_tests::ROUND_START.set(Some(moved));
        Self
    }
}

impl Drop for Moving {
    fn drop(&mut self) {
        crate::host::serve::loop_tests::ROUND_START.set(None);
    }
}

#[derive(Debug, Default)]
struct Overlap {
    superseded: Cell<Option<u64>>,
    last_get: Cell<u64>,
    live: Cell<u64>,
}

fn slow_old_owner(kind: Kind, waits: bool) -> Result<Overlap, String> {
    let _facts = facts_of(kind.1);
    let (mut choices, mut draws, mut fills) = (Choices::of(3), Choices::of(4), 0);
    let base = enrolled(kind, &mut choices, &mut fills)?;
    let plan = plan_of(&base, &mut draws)?;
    let (n, held) = base.held.iter().next().expect("an object of generation g");
    let (blank, local) = (media(MEDIA), Locals::default());
    let true_us = Rc::new(Cell::new(0));
    let _moving = Moving::over(&true_us);
    let rated = |ppm| {
        let true_us = Rc::clone(&true_us);
        Box::new(Rated { true_us, ppm }) as Box<dyn crate::storage::ServingClock>
    };
    let overlap = Overlap::default();
    let succeed = |fills: &mut u64| {
        staged_single_reach(
            (base.store.clone(), blank.clone()),
            plain_storage,
            |store, device, arena, _| {
                let sources = (&successor_inputs(), |_| local.clone());
                let clocked = (arena, rated(1_226_000));
                let (recovery, control) = match waits {
                    true => recovered_under(store, (device, true), clocked, sources),
                    false => recovered_past_the_wait(store, (device, true), clocked, sources),
                };
                (crate::host::recover_reach_tests::tenure(recovery), control)
            },
            |staged| {
                overlap.live.set(true_us.get());
                let stage = staged.map_err(|short| format!("the successor ended {short:?}"))?;
                acknowledging(stage, (&base.covered, &plan.fresh), fills)
            },
        )
    };
    let served = staged_single_reach(
        (base.store.clone(), base.old.clone()),
        plain_storage,
        |store, old, arena, _| single_tenure((store, old), arena, rated(774_000)),
        |staged| {
            let mut stage = staged.map_err(|short| format!("the old owner ended {short:?}"))?;
            let heard = Heard::new(&stage.store);
            let mut duties = step_duties_on(&stage, heard.clone(), None, STEP_US);
            duties.records.instance = &no_instance;
            let mut asked = None::<(RequestId, Vec<u8>)>;
            let refused = Cell::new(false);
            let failure = RefCell::new(None::<String>);
            let (served, _) = stage.serve_until(
                |rounds, _, stop| {
                    if let Some((id, bytes)) = asked.as_mut()
                        && let Some(outcome) = rounds.fetched(*id, bytes)
                    {
                        match outcome == Fetched::Complete && bytes == held {
                            true => overlap.last_get.set(true_us.get()),
                            false => refused.set(true),
                        }
                        asked = None;
                    }
                    if asked.is_none() && !refused.get() {
                        asked = rounds.try_get(*n).ok().map(|id| (id, Vec::new()));
                    }
                    if failure.borrow().is_some() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    let exit = duties.turn(owner, now);
                    let requests = heard.take().len();
                    if exit.is_some() || duties.open != Open::Opened {
                        return exit;
                    }
                    if overlap.superseded.get().is_none() {
                        if requests == 0 {
                            return None;
                        }
                        duties.lane.inline_mut().defer();
                        let written = true_us.get();
                        overlap.superseded.set(Some(written));
                        let evidence = evidence_of(&stored_record(&base.store));
                        let started = replace(&base.store, &evidence, successor());
                        assert!(matches!(started, Ok(Some(_))), "{started:?}");
                        failure.replace(succeed(&mut fills).err());
                        true_us.set(written);
                    } else if requests > 0 {
                        failure.replace(Some("the old owner's view was answered".to_owned()));
                    } else if refused.get() {
                        assert!(
                            duties.lane.inline_mut().release_deferred(),
                            "premise: the old owner's view stood outstanding"
                        );
                        heard.take();
                    }
                    None
                },
            );
            failure.take().map_or(Ok(served.exit), Err)
        },
    )?;
    if served != Exit::Deposed {
        return Err(format!("the old owner's tenure ended {served:?}"));
    }
    let (ended, marks) = presented(&base, (&blank, &local), false)?;
    match marks.is_empty() {
        true => Ok(overlap),
        false => Err(format!("the old device ended {ended}: {marks:?}")),
    }
}

fn last_get_ahead_of_live(kind: Kind, waits: bool) -> u64 {
    let overlap = crate::host::serve::tests::inline(|| slow_old_owner(kind, waits))
        .unwrap_or_else(|failure| panic!("{kind:?}: {failure}"));
    let written = overlap.superseded.get().expect("the successor write");
    let last_get = overlap.last_get.get() - written;
    let live = overlap.live.get() - written;
    assert!(
        (10_000_000..13_500_000).contains(&last_get),
        "{kind:?}: the slow clock stretches the old owner's 10 s window past 10 s: {last_get}"
    );
    assert!(
        last_get < live,
        "{kind:?}: the old owner answers its last GET at {last_get}, behind its successor's Live at {live}"
    );
    live
}

#[test]
fn an_old_owner_on_the_slowest_clock_answers_its_last_get_ahead_of_the_successor_s_first_acknowledgment()
 {
    for kind in [INSTANCE, ATTACHED] {
        let live = last_get_ahead_of_live(kind, true);
        assert!(
            live >= 16_313_000,
            "{kind:?}: the fast clock's 20 s take 16.313 s: {live}"
        );
    }
}

#[test]
#[should_panic(expected = "behind its successor's Live")]
fn negative_control_a_successor_whose_clock_jumps_the_wait_is_live_while_the_old_owner_answers() {
    last_get_ahead_of_live(INSTANCE, false);
}
