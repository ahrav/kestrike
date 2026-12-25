use super::*;
use crate::failover::poll::Holder;
use crate::failover::reconcile::Successor;
use crate::host::duties::Records;
use crate::host::recover::Recovery;
use crate::host::recover_reach_tests::recovered_under;
use crate::host::serve::record_tests::label_tests::generation_tests::{
    Locals, reconciler, successor, successor_inputs, successor_volume,
};
use crate::host::serve::record_tests::no_instance;
use crate::storage::MetadataOutcome;
use crate::storage::device::sim::{SimControl, SimDisk, media};
use crate::storage::store::sim::{Recorder, Request};
use crate::storage::volume_fixture::MEDIA;

type SingleStage<'w> = Stage<'w, SimDisk>;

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
    store: &Shared,
    device: &Media,
    local: &Locals,
    body: impl for<'w> FnOnce(Result<SingleStage<'w>, crate::host::serve::loop_tests::Short>) -> R,
) -> R {
    staged_single_reach(
        (store.clone(), device.clone()),
        plain_storage,
        |store, device, arena, serving| {
            let sources = (&successor_inputs(), |_| local.clone());
            let (recovery, control) =
                recovered_under(store, (device, true), (arena, serving), sources);
            (crate::host::recover_reach_tests::tenure(recovery), control)
        },
        body,
    )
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
    cover: Option<u8>,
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
        cover: None,
    };
    let (mut at, mut turns, mut removed) = (0, 0, false);
    let failure = RefCell::new(None::<String>);
    let ended = Cell::new(false);
    let (served, _) = stage.serve_until(
        |_, _, stop| {
            if ended.get() || failure.borrow().is_some() {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, now| {
            let exit = duties.turn(owner, now);
            tick_fills(storage, now);
            turns += 1;
            if turns > CYCLE_TURNS {
                failure.replace(Some(format!("the successor stalled at step {at}")));
            }
            if exit.is_some() || duties.open != Open::Opened || ended.get() {
                return exit;
            }
            if let Some(&(n, was_covered)) = plan.get(at) {
                let bytes = payload.get_or_insert_with(|| sized(n, *fills, PLAIN.body));
                let filled = fill_sized(owner, storage, &mut filling, (n, bytes));
                let refusal = match filled {
                    None if filling.is_some() => return None,
                    None => Some("its reservation".to_owned()),
                    Some(Ok(())) => None,
                    Some(Err(FillPublishError::History)) => {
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
            if owner.held_invalidations() == 0 {
                left.cover = Some(n);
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
    if served.exit != Exit::Stopped {
        return Err(format!("the successor's tenure ended {:?}", served.exit));
    }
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

struct Plan {
    next: Successor,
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
    superseded: Option<u64>,
    shown: Option<(u64, Shown)>,
    early: Option<u8>,
    before: Option<Presented>,
    first: Opened,
    succeeded: Succeeded,
    snapshot: Snapshot,
    gets: Vec<(u8, u64, Got, Option<Vec<u8>>)>,
    acts: Vec<String>,
    fills: usize,
    writes: usize,
    pages: usize,
}

fn superseded_tenure(
    base: &Enrolled,
    (blank, local): (&Media, &Locals),
    plan: &Plan,
    fills: &mut u64,
) -> Result<Late, String> {
    use crate::failover::loss::Evidence;
    use crate::failover::zone_loop::evidence::InstanceState;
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
        let recorder = Recorder::new(&stage.store);
        let mut duties = step_duties_on(
            &stage,
            recorder.clone(),
            Some(policy_every(1_000_000)),
            STEP_US,
        );
        duties.records.instance = &no_instance;
        let storage = stage.storage;
        let turn_now = Cell::new(0_u64);
        let wanted = Cell::new(None::<u8>);
        let asked = RefCell::new(None::<(u8, RequestId, Vec<u8>, u64)>);
        let gets = RefCell::new(Vec::new());
        let old_held = RefCell::new(base.held.clone());
        let finished = Cell::new(false);
        let failure = RefCell::new(None::<String>);
        let shown = Cell::new(None::<(u64, Shown)>);
        let mut phase = Phase::Serving;
        let (mut views, mut writes, mut late_fills, mut waited) = (0_u64, 0_usize, 0_usize, 0);
        let mut pages = 0_usize;
        let mut superseded = None::<u64>;
        let mut covered = base.covered.clone();
        let mut early = None::<u8>;
        let mut nested = None::<(Opened, Succeeded, Snapshot)>;
        let mut before = None::<Presented>;
        let mut log = Vec::<String>::new();
        let mut filling: Filling<'_> = None;
        let mut payload = None::<Vec<u8>>;
        let mut answered = 0;
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                turn_now.set(turn);
                let mut asked = asked.borrow_mut();
                if let Some((n, id, bytes, sent)) = asked.as_mut()
                    && let Some(outcome) = rounds.fetched(*id, bytes)
                {
                    let got = match outcome {
                        Fetched::Complete => Got::Bytes(std::mem::take(bytes)),
                        Fetched::Missing if bytes.is_empty() => Got::Missing,
                        other => Got::Other(format!("{other:?}")),
                    };
                    let held = old_held.borrow().get(n).cloned();
                    gets.borrow_mut().push((*n, *sent, got, held));
                    *asked = None;
                }
                if asked.is_none()
                    && let Some(n) = wanted.take()
                {
                    match rounds.try_get(n) {
                        Ok(id) => *asked = Some((n, id, Vec::new(), turn)),
                        Err(refused) => {
                            let got = Got::Other(format!("refused {refused:?}"));
                            gets.borrow_mut().push((n, turn, got, None));
                        }
                    }
                }
                if finished.get() || failure.borrow().is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let turn = turn_now.get();
                let exit = duties.turn(owner, now);
                tick_fills(storage, now);
                for request in recorder.take() {
                    match request {
                        Request::Read(Key::Shard(_)) => {
                            views += 1;
                            if superseded.is_some() && shown.get().is_none() {
                                shown.set(Some((turn, Shown::View)));
                            }
                        }
                        Request::Write(Key::Shard(_), _) if superseded.is_some() => writes += 1,
                        Request::Write(Key::Page(..), _) if nested.is_some() => pages += 1,
                        _ => {}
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
                        let evidence = match (held.reach, held.binding) {
                            (Reach::Instance, Some(bound)) => {
                                Some(Evidence::instance(bound, InstanceState::Terminated))
                            }
                            (Reach::Attached, _) => Evidence::opened(
                                MetadataOutcome::BlankDevice,
                                held.label,
                                crate::failover::retire::Target::of(&held),
                            ),
                            _ => None,
                        };
                        let evidence = evidence.expect("evidence of the old tenure's loss");
                        let started = reconciler(&store).supersede(shard(), evidence, plan.next);
                        if !format!("{started:?}").starts_with("Ok(Started(") {
                            failure.replace(Some(format!("the successor write ended {started:?}")));
                        }
                        superseded = Some(turn);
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
                        if owner.held_invalidations() == 0 {
                            covered.push(n);
                            early = Some(n);
                            phase = Phase::Succeeding;
                        }
                    }
                    Phase::Succeeding => {
                        if PLANTED.get() == Some(Planted::Pages) {
                            first_pages(&store);
                        }
                        if plan.ahead {
                            let (mut text, mut marks) = presented(base, (blank, local), false);
                            if PLANTED.get() == Some(Planted::Relabelled) {
                                let again = presented(base, (blank, local), true);
                                text = format!("{text}, then {}", again.0);
                                marks.extend(again.1);
                            }
                            before = Some((text, marks));
                        }
                        let first = successor_stage(&store, blank, local, probed);
                        let second = successor_stage(&store, blank, local, |staged| match staged {
                            Ok(stage) => acknowledging(stage, (&covered, &plan.fresh), fills),
                            Err((exit, outcome)) => Err(format!(
                                "the successor's bring-up ended {exit:?} with {outcome:?}"
                            )),
                        });
                        match second {
                            Ok(succeeded) => {
                                nested = Some((first, succeeded, acknowledged(&store, blank)));
                                phase = Phase::Acting(0, false);
                                let named = PLANTED.get() == Some(Planted::Named);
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
                                    late_fills += 1;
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
                                    "held".to_owned()
                                }
                                Ok(None) => "queued".to_owned(),
                                Err(refused) => format!("refused {refused:?}"),
                            };
                            log.push(format!("cover of {n} {outcome}"));
                            phase = Phase::Acting(at + 1, false);
                        }
                        Some(Act::Renew) => {
                            let mut client = crate::storage::store_tests::client(&store);
                            let read =
                                crate::host::renewal::Renewal::new(&mut client).read(owner, now);
                            shown.set(shown.get().or(Some((turn, Shown::Renewal))));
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
        if let Some(failure) = failure.take() {
            return Err(failure);
        }
        let Some((first, succeeded, snapshot)) = nested else {
            return Err(format!(
                "the old owner's tenure ended {:?} ahead of the successor's first tenure",
                served.exit
            ));
        };
        let mut gets = gets.take();
        if let Some((n, _, _, sent)) = asked.take() {
            let unanswered = format!("unanswered: the tenure ended {:?}", served.exit);
            gets.push((n, sent, Got::Other(unanswered), None));
        }
        Ok(Late {
            exit: served.exit,
            superseded,
            shown: shown.get(),
            early,
            before,
            first,
            succeeded,
            snapshot,
            gets,
            acts: log,
            fills: late_fills,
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

fn presented(base: &Enrolled, (blank, local): (&Media, &Locals), relabelled: bool) -> Presented {
    use crate::failover::takeover::tests::rewrite;
    let stood = stored_record(&base.store).label;
    if relabelled {
        rewrite(&base.store, |record| ShardRecord {
            label: base.label,
            ..record
        });
    }
    let untouched = (base.old.borrow().clone(), blank.borrow().clone());
    let run = || successor_stage(&base.store, &base.old, local, probed);
    let opened = crate::sim::unwind::caught(run).unwrap_or_else(Opened::Panicked);
    if relabelled {
        rewrite(&base.store, |record| ShardRecord {
            label: stood,
            ..record
        });
    }
    let mut marks = Vec::new();
    if !matches!(&opened, Opened::Short { outcome, .. } if outcome.contains("OtherDevice")) {
        marks.push(format!(
            "DEVICE: the old device under the new name ended {}",
            brief(&opened)
        ));
    }
    if (base.old.borrow().clone(), blank.borrow().clone()) != untouched {
        marks.push(
            "DEVICE: the open of the old device under the new name wrote to a device".to_owned(),
        );
    }
    (brief(&opened), marks)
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
    counts: [usize; 9],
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
    while fresh.len() < 3 {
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
        next: Successor {
            layout: layout(),
            ..successor(&stored_record(&base.store))
        },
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
    let mut choices = Choices::of(seed);
    let mut draws = Choices::of(seed ^ 0x5eed_c0de);
    let mut fills = 0;
    let base = enrolled(kind, &mut choices, &mut fills)?;
    let generation = stored_record(&base.store).generation.get();
    let plan = plan_of(&base, &mut draws)?;
    let (blank, local) = (media(MEDIA), Locals::default());
    let late = superseded_tenure(&base, (&blank, &local), &plan, &mut fills)?;
    let mut marks = Vec::new();
    if !matches!(&late.first, Opened::Live { served, .. } if served.values().all(|got| *got == Got::Missing))
    {
        marks.push(format!(
            "ENTRY: the new generation's first open ended {}",
            brief(&late.first)
        ));
    }
    for n in &late.succeeded.published {
        marks.push(format!(
            "COVERED: object {n} is filled at g + 1 behind the INVALIDATE that generation g acknowledged"
        ));
    }
    let mut gap = 0;
    for (n, sent, got, held) in &late.gets {
        let Got::Bytes(bytes) = got else { continue };
        if late.shown.is_some_and(|(at, _)| *sent >= at + 2) {
            marks.push(format!(
                "OWNER: the old owner answered the GET of object {n} with bytes behind the record read that showed its successor"
            ));
        } else if held.as_ref() != Some(bytes) {
            marks.push(format!(
                "BYTES: the old owner served object {n} with bytes no FILL of generation g wrote"
            ));
        } else {
            gap += 1;
        }
    }
    if late.exit != Exit::Deposed {
        marks.push(format!(
            "UNDEPOSED: the old owner's tenure ended {:?}",
            late.exit
        ));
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
        let (recovery, _control): (_, SimControl) =
            recovered_under(&base.store, (&base.old, true), (&arena, clock), sources);
        match recovery {
            Recovery::Tenure(_) => None,
            Recovery::Ended(ended) => Some(format!("{:?}", ended.exit)),
            Recovery::Waits => Some("Waits".to_owned()),
        }
    });
    let returned = match returned {
        Ok(Some(exit)) => exit,
        Ok(None) => {
            marks.push("RETURNED: the old holder's restart took a tenure".to_owned());
            "a tenure".to_owned()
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
    let behind = (!plan.ahead).then(|| {
        let relabelled = PLANTED.get() == Some(Planted::Relabelled);
        presented(&base, (&blank, &local), relabelled)
    });
    if let Some((_, refused)) = &behind {
        marks.extend(refused.iter().cloned());
    }
    let last = caught(|| successor_stage(&base.store, &blank, &local, probed))
        .unwrap_or_else(Opened::Panicked);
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
                "the old owner's tenure ended {:?} behind no record read and no page write",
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
            .map(|(n, sent, got, _)| (n, sent, got))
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
         owner answered {gap} GETs ahead of the read that showed its successor, acknowledged {} late fills, held {covers} \
         late covers and sent {} record writes, and ended {:?} behind {shown}; generation {} opened with no entry, \
         refused {} fills behind covers of generation {generation} and served {served_last} objects behind a restart; \
         the old holder's restart ended {returned}; the old device under the new name {presentation}; identity \
         {identity:016x}",
        late.fills,
        late.writes,
        late.exit,
        generation + 1,
        late.succeeded.refused,
    );
    Ok(Replaced {
        line,
        marks,
        counts: [
            gap,
            late.fills,
            late.writes,
            late.succeeded.refused,
            usize::from(plan.ahead),
            usize::from(late.early.is_some()),
            ending[0],
            ending[1],
            ending[2],
        ],
    })
}

pub(crate) fn single_reach_replacements(
    reach: Reach,
    seeds: std::ops::RangeInclusive<u64>,
) -> Result<Vec<String>, String> {
    let (kind, named) = kind_of(reach);
    let mut lines = Vec::new();
    let mut totals = [0; 9];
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
        "single-reach replacements: {named}{} seeds; old owners answered {gap} GETs ahead of the read that showed the successor, \
         acknowledged {fills} late fills and sent {writes} record writes; successors refused {refused} fills behind covers \
         of the old generation, in {early} seeds one acknowledged behind the successor write; old owners ended behind a \
         renewal read {renewal}, a view {view} and a refused page write {fence}; the old device was refused ahead of \
         the successor's enrollment {ahead} and behind its tenure {}",
        seeds.clone().count(),
        seeds.count() - ahead,
    ));
    Ok(lines)
}

fn four_seeds_pass(reach: Reach) {
    let lines =
        single_reach_replacements(reach, 1..=4).unwrap_or_else(|failure| panic!("{failure}"));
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
    assert!(summary.contains("successors refused 10 fills"), "{summary}");
}

#[test]
fn a_replacement_on_instance_reach_deposes_the_old_owner_and_refuses_the_old_device() {
    four_seeds_pass(Reach::Instance);
}

#[test]
fn a_replacement_on_attached_reach_deposes_the_old_owner_and_refuses_the_old_device() {
    four_seeds_pass(Reach::Attached);
}

fn marks_under(plant: Planted, mark: &str) -> Vec<String> {
    marks_on(INSTANCE, plant, mark)
}

fn marks_on(kind: Kind, plant: Planted, mark: &str) -> Vec<String> {
    let run = || crate::host::serve::tests::inline(|| replacement(kind, 3));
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
