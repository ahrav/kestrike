use super::*;
use crate::failover::records::{LabelState, Reach, VolumeRecord};
use crate::failover::single_reach::tests::{created, instance, reaches, single};
use crate::host::serve::loop_tests::{FALLEN, ROUND_START, WRITE_STOP};

pub(super) fn reach_of(attached: bool) -> Reach {
    match attached {
        true => reaches()[2],
        false => instance(),
    }
}

pub(super) fn single_store(reach: Reach) -> Shared {
    let volume = VolumeRecord {
        layout: layout(),
        ..crate::failover::fresh::tests::volume_record()
    };
    created(
        single(crate::failover::fresh::tests::shard_record(0), reach),
        |shared| crate::failover::fresh::tests::store(shared, volume),
    )
}

pub(super) fn blank() -> Media {
    crate::storage::device::sim::media(crate::storage::volume_fixture::MEDIA)
}

thread_local! {
    static OTHER: RefCell<Option<Media>> = const { RefCell::new(None) };
    pub(super) static STATS: RefCell<BTreeMap<String, u64>> = const { RefCell::new(BTreeMap::new()) };
}

fn count(key: String) {
    STATS.with(|stats| *stats.borrow_mut().entry(key).or_default() += 1);
}

pub(super) fn forget_other() {
    OTHER.with(|other| other.replace(None));
}

pub(super) fn other_device() -> Media {
    if let Some(media) = OTHER.with(|other| other.borrow().clone()) {
        return copied_media(&media);
    }
    let left = crate::host::recover_reach_tests::as_own(|| {
        tenure(
            (single_store(instance()), blank()),
            &Held::new(),
            &mut Choices::of(0x07e4),
            &mut 0,
            PLAIN,
            &Start::Single,
            None,
        )
    })
    .expect("another enrollment's tenure");
    OTHER.with(|other| other.replace(Some(copied_media(&left.media))));
    left.media
}

pub(super) fn restarts(store: &Shared, media: &Media) -> (Opened, String, usize) {
    let mut history = String::new();
    for incarnation in 1..=3 {
        FALLEN.with(|fallen| fallen.replace(Some(Vec::new())));
        let opened = restart_over(store, media, false, &Start::Single);
        let answers = FALLEN.with(|fallen| fallen.take()).unwrap_or_default();
        let short = match &opened {
            Opened::Short { exit, outcome } => Some(format!("Short {exit} {outcome}")),
            Opened::Panicked(panic) if panic.contains("the sequence ended") => {
                Some(format!("Ended {panic}"))
            }
            Opened::Live { .. } | Opened::Panicked(_) => None,
        };
        match short {
            Some(short) if incarnation < 3 => {
                history.push_str(&format!(" -> {short}; fallback {answers:?};"));
            }
            Some(_) | None => return (opened, history, incarnation),
        }
    }
    unreachable!("the third incarnation returns")
}

fn label_of(store: &Shared) -> &'static str {
    match stored_record(store).label.map(|label| label.state) {
        None => "none",
        Some(LabelState::Pending) => "pending",
        Some(LabelState::Committed) => "committed",
    }
}

pub(super) fn shown(served: &BTreeMap<u8, Got>) -> usize {
    (served.values())
        .filter(|got| **got != Got::Missing)
        .count()
}

pub(super) fn substituted(store: &Shared) -> (String, Vec<String>) {
    let label = label_of(store);
    let mut marks = Vec::new();
    let mut line = String::new();
    let devices = [("blank", blank()), ("other", other_device())];
    for (name, device) in devices {
        let before = device.borrow().clone();
        let kept = copied_store(store);
        let (opened, history, incarnations) = restarts(&kept, &device);
        let wrote = *device.borrow() != before;
        let end = match &opened {
            Opened::Live { reason, served, .. } => {
                let serving = shown(served);
                if serving > 0 {
                    marks.push(format!(
                        "SUBSTITUTE: a {name} device under a {label} label serves {serving} objects"
                    ));
                }
                if name == "other" || label == "committed" {
                    marks.push(format!(
                        "SUBSTITUTE: a {name} device under a {label} label reaches Live"
                    ));
                }
                format!("Live {reason} at {incarnations}")
            }
            Opened::Short { outcome, .. } => {
                if wrote {
                    marks.push(format!(
                        "SUBSTITUTE: a refused {name} device under a {label} label was written"
                    ));
                }
                if name == "blank" && label != "committed" {
                    marks.push(format!(
                        "BLANK: a blank device under a {label} label is not enrolled in three starts"
                    ));
                }
                format!("held {outcome}")
            }
            Opened::Panicked(panic) => {
                if wrote {
                    marks.push(format!(
                        "SUBSTITUTE: a refused {name} device under a {label} label was written"
                    ));
                }
                if !panic.contains("the sequence ended") {
                    marks.push(format!("PANIC: the start over a {name} device panicked"));
                }
                let cut: String = panic.chars().take(90).collect();
                format!("ended {cut}")
            }
        };
        count(format!("{name}/{label}: {end}"));
        line.push_str(&format!(" [{name}: {end}{history}]"));
    }
    (line, marks)
}

fn start_cut(base: &(Shared, Media), round: u64, seed: u64) -> Option<CutOpen> {
    let (store, media) = (copied_store(&base.0), copied_media(&base.1));
    let taken = Rc::new(RefCell::new(None::<CutOpen>));
    let (slot, at_store, at_media) = (Rc::clone(&taken), store.clone(), media.clone());
    ROUND_START.with(|observer| {
        observer.replace(Some(Box::new(move |turn, control| {
            if turn != round || slot.borrow().is_some() {
                return;
            }
            let waiting = waiting_on(control);
            let writes = control.accepted(Operation::Write);
            let cut = control.cut(seed);
            let mut landed: Vec<u64> = (cut.sectors.iter())
                .map(|sector| sector / IO_UNIT as u64)
                .collect();
            landed.dedup();
            slot.replace(Some(CutOpen {
                store: copied_store(&at_store),
                media: copied_media(&at_media),
                waiting,
                landed,
                writes,
            }));
        })));
    });
    let _ = crate::sim::unwind::caught(|| {
        staged_single(
            (store, media),
            MADE.get().unwrap_or(plain_storage),
            |staged| drop(staged),
        );
    });
    ROUND_START.with(|observer| observer.replace(None));
    taken.take()
}

fn start_stopped(base: &(Shared, Media), nth: u64, commits: bool) -> Option<(Shared, Media)> {
    let (store, media) = (copied_store(&base.0), copied_media(&base.1));
    let taken = Rc::new(RefCell::new(None::<(Shared, Media)>));
    let (slot, at_store, at_media) = (Rc::clone(&taken), store.clone(), media.clone());
    WRITE_STOP.with(|stop| {
        stop.replace(Some((
            nth,
            commits,
            Box::new(move || {
                slot.replace(Some((copied_store(&at_store), copied_media(&at_media))));
            }),
        )));
    });
    let _ = crate::sim::unwind::caught(|| {
        staged_single(
            (store, media),
            MADE.get().unwrap_or(plain_storage),
            |staged| drop(staged),
        );
    });
    WRITE_STOP.with(|stop| stop.replace(None));
    taken.take()
}

pub(super) fn sweep_stops(
    name: &str,
    base: &(Shared, Media),
    expected: &Held,
    substitute: bool,
) -> Swept {
    let mut lines = Vec::new();
    let mut rows = Vec::new();
    let (mut cuts, mut marked) = (0, 0);
    'writes: for nth in 0.. {
        for commits in [false, true] {
            let Some((store, media)) = start_stopped(base, nth, commits) else {
                break 'writes;
            };
            cuts += 1;
            let record = stored_record(&store);
            let mut line = format!(
                "{name} write {nth} commits {commits}: named {:?} attempts {} label {}",
                record.checkpoint.map(|named| (named.capture, named.slot)),
                { record.attempts },
                label_of(&store),
            );
            let mut marks = Vec::new();
            if substitute {
                let (text, found) = substituted(&store);
                line.push_str(&text);
                marks.extend(found);
            }
            let (opened, history, incarnations) = restarts(&store, &media);
            line.push_str(&history);
            if incarnations > 1 {
                marks.push(format!(
                    "OPENS: {} starts ended short of Live",
                    incarnations - 1
                ));
            }
            match opened {
                Opened::Live {
                    reason,
                    installed,
                    served,
                } => {
                    let odd = served.values().any(|got| matches!(got, Got::Other(_)));
                    let held = held_of(&served);
                    line.push_str(&format!(
                        " -> Live {reason} installed {installed} serving {}",
                        held.len()
                    ));
                    if odd || held != *expected {
                        marks.push(format!("SERVED: the start serves {:?}", held.keys()));
                    }
                    count(format!("{name}: Live {reason} at {incarnations}"));
                }
                Opened::Short { exit, outcome } => {
                    line.push_str(&format!(" -> Short {exit} {outcome}"));
                    marks.push("HELD: three starts in a row ended short of Live".to_owned());
                    count(format!("{name}: held {outcome}"));
                }
                Opened::Panicked(panic) => {
                    line.push_str(&format!(" -> panicked at {panic}"));
                    marks.push("PANIC: the start panicked".to_owned());
                    count(format!("{name}: panicked"));
                }
            }
            if !marks.is_empty() {
                marked += 1;
                line.push_str(&format!(" MARKS {marks:?}"));
            }
            lines.push(line);
            rows.push(Row {
                waiting: String::new(),
                landed: String::new(),
                named: record.checkpoint.is_some(),
                ledger: 0,
                prefix: None,
                covered: 0,
                marks,
            });
        }
    }
    Swept {
        lines,
        rows,
        cuts,
        marked,
    }
}

pub(super) fn held_of(served: &BTreeMap<u8, Got>) -> Held {
    (served.iter())
        .filter_map(|(n, got)| match got {
            Got::Bytes(bytes) => Some((*n, bytes.clone())),
            Got::Missing | Got::Other(_) => None,
        })
        .collect()
}

pub(super) fn sweep_starts(
    name: &str,
    base: &(Shared, Media),
    expected: &Held,
    draws: u64,
    substitute: bool,
) -> Swept {
    let mut lines = Vec::new();
    let mut rows = Vec::new();
    let (mut cuts, mut marked) = (0, 0);
    for round in 0.. {
        let mut seen = Vec::new();
        let mut ended = false;
        for seed in 0..draws {
            let Some(left) = start_cut(base, round, seed) else {
                ended = true;
                break;
            };
            let image = (left.landed.clone(), left.media.borrow().clone());
            if seen.contains(&image) {
                continue;
            }
            seen.push(image);
            cuts += 1;
            let landed: Vec<(u64, u64)> = left.landed.iter().map(|&unit| (unit, 1)).collect();
            let record = stored_record(&left.store);
            let mut line = format!(
                "{name} round {round} seed {seed}: writes {} waiting [{}] landed [{}] named {:?} attempts {} label {}",
                left.writes,
                regions(&left.waiting),
                regions(&landed),
                record.checkpoint.map(|named| (named.capture, named.slot)),
                { record.attempts },
                label_of(&left.store),
            );
            let mut marks = Vec::new();
            if substitute {
                let (text, found) = substituted(&left.store);
                line.push_str(&text);
                marks.extend(found);
            }
            let (opened, history, incarnations) = restarts(&left.store, &left.media);
            line.push_str(&history);
            if incarnations > 1 {
                marks.push(format!(
                    "OPENS: {} starts ended short of Live",
                    incarnations - 1
                ));
            }
            match opened {
                Opened::Live {
                    reason,
                    installed,
                    served,
                } => {
                    let odd = served.values().any(|got| matches!(got, Got::Other(_)));
                    let held = held_of(&served);
                    line.push_str(&format!(
                        " -> Live {reason} installed {installed} serving {}",
                        held.len()
                    ));
                    if odd || held != *expected {
                        marks.push(format!("SERVED: the start serves {:?}", held.keys()));
                    }
                    count(format!("{name}: Live {reason} at {incarnations}"));
                }
                Opened::Short { exit, outcome } => {
                    line.push_str(&format!(" -> Short {exit} {outcome}"));
                    marks.push("HELD: three starts in a row ended short of Live".to_owned());
                    count(format!("{name}: held {outcome}"));
                }
                Opened::Panicked(panic) => {
                    line.push_str(&format!(" -> panicked at {panic}"));
                    marks.push("PANIC: the start panicked".to_owned());
                    count(format!("{name}: panicked"));
                }
            }
            if !marks.is_empty() {
                marked += 1;
                line.push_str(&format!(" MARKS {marks:?}"));
            }
            lines.push(line);
            rows.push(Row {
                waiting: regions(&left.waiting),
                landed: regions(&landed),
                named: record.checkpoint.is_some(),
                ledger: 0,
                prefix: None,
                covered: 0,
                marks,
            });
        }
        if ended {
            break;
        }
    }
    Swept {
        lines,
        rows,
        cuts,
        marked,
    }
}

pub(super) fn enrolled(
    seed: u64,
    prior: usize,
    reach: Reach,
) -> Result<((Shared, Media), Held), String> {
    let mut choices = Choices::of(seed);
    let mut fills = 0;
    let mut held = Held::new();
    let mut base = (single_store(reach), blank());
    for at in 0..=prior {
        let volume = (copied_store(&base.0), copied_media(&base.1));
        let left = tenure(
            volume,
            &held,
            &mut choices,
            &mut fills,
            PLAIN,
            &Start::Single,
            None,
        )
        .map_err(|failure| format!("tenure {at}: {failure}"))?;
        held = state_after(&held, &left.acked, left.acked.len());
        base = (left.store, left.media);
    }
    Ok((base, held))
}

fn chained(seed: u64, depth: usize, span: u64, (sealed, attached): (bool, bool)) -> Swept {
    let _facts = sealed.then(|| {
        crate::storage::volume_fixture::OneBlock::hold(crate::storage::device::BlockWrite::Sealed)
    });
    let mut choices = Choices::of(seed);
    let mut draws = Choices::of(seed ^ 0x5eed_c0de);
    let mut fills = 0;
    let mut held = Held::new();
    let mut base = (single_store(reach_of(attached)), blank());
    let mut lines = Vec::new();
    let mut rows = Vec::new();
    let (mut cuts, mut marked) = (0, 0);
    for step in 0..depth {
        let round = draws.next(span);
        let cut_seed = draws.next(1 << 16);
        let inside_start = draws.next(3) == 0;
        let mut marks = Vec::new();
        let mut line;
        let (waiting, ledger);
        let probe;
        let left = if inside_start {
            let Some(cut) = start_cut(&base, round % 16, cut_seed) else {
                continue;
            };
            cuts += 1;
            line = format!(
                "chain seed {seed} step {step} start round {}: waiting [{}] label {}",
                round % 16,
                regions(&cut.waiting),
                label_of(&cut.store)
            );
            (waiting, ledger) = (regions(&cut.waiting), 0);
            probe = (copied_store(&cut.store), copied_media(&cut.media));
            base = (cut.store, cut.media);
            None
        } else {
            let volume = (copied_store(&base.0), copied_media(&base.1));
            let ran = tenure(
                volume,
                &held,
                &mut choices,
                &mut fills,
                PLAIN,
                &Start::Single,
                Some((round, cut_seed)),
            );
            let left = match ran {
                Ok(left) => left,
                Err(failure) => {
                    lines.push(format!(
                        "chain seed {seed} step {step} round {round}: ENDED {failure}"
                    ));
                    marked += 1;
                    rows.push(Row {
                        waiting: String::new(),
                        landed: String::new(),
                        named: false,
                        ledger: 0,
                        prefix: None,
                        covered: 0,
                        marks: vec![format!("ENDED: {failure}")],
                    });
                    break;
                }
            };
            cuts += usize::from(left.cut);
            line = format!(
                "chain seed {seed} step {step} {} round {}+{round}: waiting [{}] ledger {} durable {} named {:?} attempts {} label {}",
                if left.cut { "cut" } else { left.ended.as_str() },
                left.first,
                regions(&left.waiting),
                left.acked.len(),
                left.durable,
                left.record
                    .checkpoint
                    .map(|named| (named.capture, named.slot)),
                { left.record.attempts },
                label_of(&left.store),
            );
            (waiting, ledger) = (regions(&left.waiting), left.acked.len());
            probe = (copied_store(&left.store), copied_media(&left.media));
            base = (copied_store(&left.store), copied_media(&left.media));
            Some(left)
        };
        let (opened, history, incarnations) = restarts(&probe.0, &probe.1);
        line.push_str(&history);
        if incarnations > 1 {
            marks.push(format!(
                "OPENS: {} starts ended short of Live",
                incarnations - 1
            ));
        }
        let mut served_prefix = None;
        match opened {
            Opened::Live {
                reason,
                installed,
                served,
            } => {
                match &left {
                    Some(left) => {
                        let (prefix, found) = judged(left, &held, &served);
                        line.push_str(&format!(
                            " -> Live {reason} installed {installed} prefix {prefix:?}"
                        ));
                        marks.extend(found);
                        served_prefix = prefix;
                    }
                    None => {
                        let shown = held_of(&served);
                        line.push_str(&format!(
                            " -> Live {reason} installed {installed} serving {}",
                            shown.len()
                        ));
                        if shown != held {
                            marks.push(format!("SERVED: the start serves {:?}", shown.keys()));
                        }
                    }
                }
                held = held_of(&served);
            }
            Opened::Short { exit, outcome } => {
                line.push_str(&format!(" -> Short {exit} {outcome}"));
                marks.push("HELD: three starts in a row ended short of Live".to_owned());
                held = Held::new();
            }
            Opened::Panicked(panic) => {
                line.push_str(&format!(" -> panicked at {panic}"));
                marks.push("PANIC: the start panicked".to_owned());
                held = Held::new();
            }
        }
        if !marks.is_empty() {
            marked += 1;
            line.push_str(&format!(" MARKS {marks:?}"));
        }
        lines.push(line);
        rows.push(Row {
            waiting,
            landed: String::new(),
            named: false,
            ledger,
            prefix: served_prefix,
            covered: 0,
            marks,
        });
    }
    Swept {
        lines,
        rows,
        cuts,
        marked,
    }
}

fn staled(
    seed: u64,
    prior: usize,
    gaps: &[usize],
    (sealed, attached): (bool, bool),
) -> Result<Swept, String> {
    let _facts = sealed.then(|| {
        crate::storage::volume_fixture::OneBlock::hold(crate::storage::device::BlockWrite::Sealed)
    });
    let reach = reach_of(attached);
    let mut choices = Choices::of(seed);
    let mut fills = 0;
    let mut held = Held::new();
    let mut base = (single_store(reach), blank());
    let mut images = Vec::new();
    for at in 0..=prior {
        let volume = (copied_store(&base.0), copied_media(&base.1));
        let left = tenure(
            volume,
            &held,
            &mut choices,
            &mut fills,
            PLAIN,
            &Start::Single,
            None,
        )
        .map_err(|failure| format!("tenure {at}: {failure}"))?;
        held = state_after(&held, &left.acked, left.acked.len());
        base = (left.store, left.media);
        if at < prior {
            images.push((format!("tenure {at}"), copied_media(&base.1)));
        }
    }
    let run = |cut| {
        tenure(
            (copied_store(&base.0), copied_media(&base.1)),
            &held,
            &mut Choices(choices.0),
            &mut { fills },
            PLAIN,
            &Start::Single,
            cut,
        )
    };
    let whole = run(None)?;
    let lefts = (0..=whole.rounds - whole.first)
        .map(|offset| run(Some((offset, offset))))
        .collect::<Result<Vec<Left>, String>>()?;
    let (mut lines, mut rows) = (Vec::new(), Vec::new());
    let (mut cuts, mut marked) = (0, 0);
    for (at, newer) in lefts.iter().enumerate() {
        let earlier = (gaps.iter().filter(|&&gap| gap <= at))
            .map(|&gap| (format!("{gap} back"), copied_media(&lefts[at - gap].media)));
        let tenures = (images.iter()).map(|(name, media)| (name.clone(), copied_media(media)));
        for (name, media) in earlier.chain(tenures) {
            if *media.borrow() == *newer.media.borrow() {
                continue;
            }
            cuts += 1;
            let store = copied_store(&newer.store);
            let mut line = format!(
                "stale seed {seed} round {at} image {name}: ledger {} certified {} named {:?}",
                newer.acked.len(),
                newer.certified,
                (newer.record.checkpoint).map(|named| (named.capture, named.slot)),
            );
            let mut marks = Vec::new();
            let (opened, history, incarnations) = restarts(&store, &media);
            line.push_str(&history);
            let end = match opened {
                Opened::Live {
                    reason,
                    installed,
                    served,
                } => {
                    let (prefix, found) = judged(newer, &held, &served);
                    line.push_str(&format!(
                        " -> Live {reason} installed {installed} prefix {prefix:?}"
                    ));
                    let shown = shown(&served);
                    if incarnations == 1 {
                        marks.extend(
                            (found.into_iter()).filter(|mark| !mark.starts_with("DURABLE")),
                        );
                        if prefix.is_some_and(|prefix| prefix < newer.certified) {
                            marks.push(format!(
                                "STALE: the start serves prefix {prefix:?} below the certified prefix {}",
                                newer.certified
                            ));
                        }
                        "warm at once".to_owned()
                    } else {
                        if shown > 0 {
                            marks.push(format!(
                                "COLD: the start behind the drop answers {shown} GETs"
                            ));
                        }
                        format!("Live at {incarnations}")
                    }
                }
                Opened::Short { exit, outcome } => {
                    line.push_str(&format!(" -> Short {exit} {outcome}"));
                    marks.push("HELD: three starts in a row ended short of Live".to_owned());
                    format!("held {outcome}")
                }
                Opened::Panicked(panic) => {
                    line.push_str(&format!(" -> panicked at {panic}"));
                    marks.push("PANIC: the start panicked".to_owned());
                    "panicked".to_owned()
                }
            };
            let kind = if name.ends_with("back") {
                "earlier cut"
            } else {
                name.as_str()
            };
            count(format!("stale {kind}: {end}"));
            if !marks.is_empty() {
                marked += 1;
                line.push_str(&format!(" MARKS {marks:?}"));
            }
            lines.push(line);
            rows.push(Row {
                waiting: regions(&newer.waiting),
                landed: String::new(),
                named: newer.record.checkpoint.is_some(),
                ledger: newer.acked.len(),
                prefix: None,
                covered: 0,
                marks,
            });
        }
    }
    Ok(Swept {
        lines,
        rows,
        cuts,
        marked,
    })
}

fn dropped(
    seed: u64,
    prior: usize,
    draws: u64,
    (sealed, attached): (bool, bool),
) -> Result<Swept, String> {
    let _facts = sealed.then(|| {
        crate::storage::volume_fixture::OneBlock::hold(crate::storage::device::BlockWrite::Sealed)
    });
    let reach = reach_of(attached);
    let (earlier, held) = enrolled(seed, prior, reach)?;
    let later = tenure(
        (copied_store(&earlier.0), copied_media(&earlier.1)),
        &held,
        &mut Choices::of(seed ^ 0x1a7e),
        &mut 1_000,
        PLAIN,
        &Start::Single,
        None,
    )
    .map_err(|failure| format!("the later tenure: {failure}"))?;
    let pair = (later.store, earlier.1);
    FALLEN.with(|fallen| fallen.replace(Some(Vec::new())));
    let first = restart_over(&pair.0, &pair.1, false, &Start::Single);
    let answers = FALLEN.with(|fallen| fallen.take()).unwrap_or_default();
    let dropped = answers.iter().any(|answer| answer.starts_with("Dropped"));
    if !matches!(first, Opened::Short { .. }) || !dropped {
        return Err(format!("the older image: {first:?}, fallback {answers:?}"));
    }
    Ok(match draws {
        0 => sweep_stops("cold", &pair, &Held::new(), true),
        draws => sweep_starts("cold", &pair, &Held::new(), draws, true),
    })
}

fn based(sealed: bool, attached: bool, fresh: bool) -> Base {
    Base::Single {
        sealed,
        attached,
        fresh,
    }
}

#[test]
fn a_single_reach_owner_enrolls_serves_stops_and_restarts_warm() {
    let store = single_store(instance());
    let mut choices = Choices::of(1);
    let mut fills = 0;
    let first = tenure(
        (store, blank()),
        &Held::new(),
        &mut choices,
        &mut fills,
        PLAIN,
        &Start::Single,
        None,
    )
    .expect("the fresh tenure");
    let (opened, history, incarnations) = restarts(&first.store, &first.media);
    assert_eq!((history.as_str(), incarnations), ("", 1));
    let Opened::Live { served, .. } = opened else {
        panic!("the restart ended {opened:?}")
    };
    assert_eq!(
        held_of(&served),
        state_after(&Held::new(), &first.acked, first.acked.len())
    );
}

pub(super) fn standing<R>(lost: u32, refusals: u64, body: impl FnOnce() -> R) -> R {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            STANDSTILL.set(None);
        }
    }
    let _cleared = Cleared;
    STANDSTILL.set(Some((lost, refusals)));
    body()
}

fn fresh_losing(lost: u32, refusals: u64, seed: u64) -> Result<Left, String> {
    standing(lost, refusals, || {
        tenure(
            (single_store(instance()), blank()),
            &Held::new(),
            &mut Choices::of(seed),
            &mut 0,
            PLAIN,
            &Start::Single,
            None,
        )
    })
}

#[test]
fn a_single_reach_tenure_that_loses_a_publish_for_each_checkpoint_slot_refuses_every_later_fill_until_it_is_stopped()
 {
    let slots = layout().slots;
    for seed in 1..=4 {
        let left = fresh_losing(slots, 200, seed).expect("the tenure stops at the harness's stop");
        assert_eq!(left.ended, "Stopped", "seed {seed}: the tenure's own exit");
        assert_eq!(left.publications, 0, "seed {seed}");
        assert_eq!(left.record.checkpoint, None, "seed {seed}");
        assert!(
            left.refused >= 200,
            "seed {seed}: {} refusals",
            left.refused
        );
        let (starts_refused, slot_free) = left.stuck;
        assert!(!slot_free, "seed {seed}: a checkpoint slot stands free");
        assert!(
            starts_refused > 0,
            "seed {seed}: a capture start was refused"
        );
        assert!(
            !left.acked.is_empty(),
            "seed {seed}: a FILL was acknowledged"
        );
        let (opened, history, incarnations) = restarts(&left.store, &left.media);
        assert_eq!((history.as_str(), incarnations), ("", 1), "seed {seed}");
        let Opened::Live { served, .. } = opened else {
            panic!("seed {seed}: the restart ended {opened:?}")
        };
        assert_eq!(
            held_of(&served),
            Held::new(),
            "seed {seed}: the restart opens cold"
        );
    }
}

#[test]
fn control_a_single_reach_tenure_that_loses_one_publish_fewer_publishes_and_restarts_warm() {
    let slots = layout().slots;
    for seed in 1..=4 {
        let left = fresh_losing(slots - 1, 200, seed).expect("the tenure");
        assert!(left.publications > 0, "seed {seed}");
        assert!(left.record.checkpoint.is_some(), "seed {seed}");
        assert!(left.refused < 200, "seed {seed}: {} refusals", left.refused);
        let (opened, _, incarnations) = restarts(&left.store, &left.media);
        assert_eq!(incarnations, 1, "seed {seed}");
        let Opened::Live { served, .. } = opened else {
            panic!("seed {seed}: the restart ended {opened:?}")
        };
        assert_eq!(
            held_of(&served),
            state_after(&Held::new(), &left.acked, left.acked.len()),
            "seed {seed}"
        );
    }
}

fn ends() -> BTreeMap<String, u64> {
    forget_other();
    STATS.with(|stats| std::mem::take(&mut *stats.borrow_mut()))
}

pub(super) fn sealing(sealed: bool) -> Option<crate::storage::volume_fixture::OneBlock> {
    sealed.then(|| {
        crate::storage::volume_fixture::OneBlock::hold(crate::storage::device::BlockWrite::Sealed)
    })
}

const KINDS: [(bool, bool); 2] = [(true, false), (false, true)];

#[test]
fn a_cut_at_every_round_of_a_single_reach_tenure_restarts_on_a_durable_prefix_of_the_ledger() {
    for (sealed, attached) in KINDS {
        ends();
        let covered = Shape {
            cover: true,
            ..PLAIN
        };
        let sweeps = [
            ("warm", PLAIN, 1, false),
            ("covered", covered, 1, false),
            ("fresh", PLAIN, 0, true),
        ];
        let mut cuts = 0;
        for (name, shape, prior, fresh) in sweeps {
            let swept = sweep(1, prior, 4, shape, based(sealed, attached, fresh))
                .unwrap_or_else(|failure| panic!("{name}: {failure}"));
            unmarked(name, &swept);
            cuts += swept.cuts as u64;
        }
        let ends = ends();
        let refused = |end: &str| ends.get(end).copied().unwrap_or(0);
        assert_eq!(refused("blank/committed: held Some(BlankDevice)"), cuts);
        assert_eq!(refused("other/committed: held Some(OtherDevice)"), cuts);
    }
}

#[test]
fn a_cut_or_a_stop_at_every_step_of_a_single_reach_enrollment_leaves_a_device_that_enrolls_and_serves_nothing()
 {
    for (sealed, attached) in KINDS {
        let _facts = sealing(sealed);
        ends();
        let base = (single_store(reach_of(attached)), blank());
        let cut = sweep_starts("enroll", &base, &Held::new(), 8, true);
        unmarked("enroll", &cut);
        let stopped = sweep_stops("enroll", &base, &Held::new(), true);
        unmarked("enroll", &stopped);
        let ends = ends();
        let count = |end: &str| ends.get(end).copied().unwrap_or(0);
        assert_eq!(
            count("enroll: Live MetadataOutcome::Open at 1"),
            (cut.cuts + stopped.cuts) as u64
        );
        for label in ["none", "pending"] {
            assert!(count(&format!("blank/{label}: Live MetadataOutcome::Open at 1")) > 0);
            assert!(count(&format!("other/{label}: held Some(OtherDevice)")) > 0);
        }
        assert!(count("blank/committed: held Some(BlankDevice)") > 0);
        assert!(count("other/committed: held Some(OtherDevice)") > 0);
        assert!(cut.reached("root:0", "root:0") > 0 && cut.reached("root:1", "root:1") > 0);
    }
}

#[test]
fn a_cut_or_a_stop_at_every_step_of_a_single_reach_restart_serves_what_the_volume_held() {
    for (sealed, attached) in KINDS {
        let _facts = sealing(sealed);
        ends();
        let (base, expected) = enrolled(1, 1, reach_of(attached)).unwrap();
        assert!(!expected.is_empty());
        unmarked(
            "restart",
            &sweep_starts("restart", &base, &expected, 4, true),
        );
        unmarked("restart", &sweep_stops("restart", &base, &expected, true));
        ends();
    }
}

#[test]
fn a_single_reach_restart_over_an_older_image_serves_a_certified_prefix_or_drops_and_opens_cold() {
    for (sealed, attached) in KINDS {
        ends();
        let swept = staled(1, 2, &[1, 2, 3, 5, 8, 13, 21, 34], (sealed, attached)).unwrap();
        unmarked("stale", &swept);
        let ends = ends();
        let count = |end: &str| ends.get(end).copied().unwrap_or(0);
        assert!(count("stale earlier cut: warm at once") > 0);
        assert!(count("stale earlier cut: Live at 2") > 0);
        assert!(count("stale tenure 0: Live at 2") > 0 && count("stale tenure 1: Live at 2") > 0);
        assert_eq!(ends.len(), 4, "{ends:?}");
    }
}

#[test]
fn a_cut_or_a_stop_inside_the_cold_open_behind_a_drop_leaves_a_single_reach_volume_that_opens_cold()
{
    for (sealed, attached) in KINDS {
        ends();
        unmarked("cold", &dropped(1, 1, 8, (sealed, attached)).unwrap());
        unmarked("cold", &dropped(1, 1, 0, (sealed, attached)).unwrap());
        ends();
    }
}

#[test]
fn chains_of_cut_single_reach_tenures_restart_on_a_durable_prefix_of_each_ledger() {
    for (sealed, attached) in KINDS {
        let (mut inside, mut warm) = (0, 0);
        for seed in 1..=10 {
            let swept = chained(seed, 10, 40, (sealed, attached));
            unmarked("chain", &swept);
            let of = |text: &str| {
                swept
                    .lines
                    .iter()
                    .filter(|line| line.contains(text))
                    .count()
            };
            inside += of(" start round ");
            warm += swept.rows.iter().filter(|row| row.prefix > Some(0)).count();
        }
        assert!(inside > 0, "a cut fell inside a start");
        assert!(warm > 0, "a cut followed a durable mutation");
    }
}

#[test]
fn control_a_root_decision_that_ignores_the_label_is_marked_at_every_cut_of_the_enrollment() {
    let _facts = sealing(true);
    ends();
    let base = (single_store(instance()), blank());
    other_device();
    let _plant = crate::storage::IgnoredLabel::plant();
    let swept = sweep_starts("enroll", &base, &Held::new(), 4, true);
    assert!(swept.cuts > 0);
    assert_eq!(swept.marked("SUBSTITUTE"), swept.cuts);
    ends();
}

#[test]
fn control_each_planted_defect_behind_a_cut_of_a_single_reach_tenure_is_marked() {
    use crate::storage::warm_sim::ReplayPlant;
    let plants = [
        (Planted::Replay(ReplayPlant::DropInserts), "PREFIX"),
        (Planted::Replay(ReplayPlant::NoExclusion), "BYTES"),
        (Planted::DurableBlock, "DURABLE"),
        (Planted::Payload, "GET"),
    ];
    for (plant, kind) in plants {
        ends();
        let swept = planted(plant, || sweep(1, 1, 4, PLAIN, based(true, false, false))).unwrap();
        assert!(swept.marked(kind) > 0, "{plant:?}: {kind}");
        ends();
    }
}

#[test]
fn a_single_reach_tenure_publishes_once_for_each_checkpoint_slot_and_then_starts_no_capture() {
    let press = Press {
        keys: 40,
        span: 100_000,
        replace: true,
        probe: None,
        flush_ns: Some(6_250_000),
    };
    for seed in 1..=3 {
        let left = pressed(press, || {
            made(super::full_volume_tests::pressed_storage, || {
                tenure(
                    (single_store(instance()), blank()),
                    &Held::new(),
                    &mut Choices::of(seed),
                    &mut 0,
                    PLAIN,
                    &Start::Single,
                    None,
                )
            })
        })
        .expect("the tenure runs to its log's bound");
        assert_eq!(left.publications, u64::from(layout().slots), "seed {seed}");
        let (starts_refused, slot_free) = left.stuck;
        assert!(!slot_free, "seed {seed}: a checkpoint slot stands free");
        assert!(
            starts_refused > 0,
            "seed {seed}: a capture start was refused"
        );
        assert!(
            left.rounds - left.first > 1_000,
            "seed {seed}: the policy came due often"
        );
    }
}
