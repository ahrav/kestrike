//! The sweep cuts power at the start of each round of one serving tenure and checks what a same-host restart serves.
//!
//! The tenure runs the composed host over the warm fixture volume: `recover`, `bring_up`, `serve` and the capture
//! duties. The seed determines the tenure's FILL publications and INVALIDATEs. The tenure's capture pass writes
//! checkpoint units and publishes the checkpoint's name to the store, and the tenure's suffix log writes delta
//! blocks. At the start of round `r` the writes that the owner submitted in the previous turn wait on the simulated
//! device. The cut lands each waiting qualified write whole or keeps the old bytes of the write's range, as the
//! cut's seed decides, and drops every command. The sweep copies the media bytes and the store's records at that
//! instant and runs the restart over the copies.
//!
//! The oracle is the tenure's ledger of acknowledged mutations, in acknowledgment order:
//!
//! - PREFIX: the restart serves exactly the objects that stand after some prefix of the ledger.
//! - DURABLE: that prefix is at least as long as the ledger was when the suffix log last read idle.
//! - BYTES: each served object holds exactly the bytes that the object's FILL wrote.
//! - OPENS: the restart reaches `Live`, or the fallback drops the checkpoint and the next restart reaches `Live`.

use std::collections::BTreeMap;

use super::*;
use crate::failover::evidence::Registrant;
use crate::host::fallback::{Fallback, fall_back};
use crate::host::serve::Custody;
use crate::host::serve::loop_tests::{
    TRUSTED, staged_fresh, staged_over_on, staged_reading_on, staged_restart_as,
};
use crate::storage::device::Operation;
use crate::storage::device::sim::Captured;
use crate::storage::gate_fixture::Control;
use crate::storage::{IO_UNIT, SECTOR};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Mutation {
    Fill(u8, Vec<u8>),
    Invalidate(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Got {
    Bytes(Vec<u8>),
    Missing,
    Other(String),
}

/// The state a tenure left at its cut, or at its clean stop when it ran uncut.
struct Left {
    store: Shared,
    media: Media,
    /// The acknowledged mutations before the cut, in order.
    acked: Vec<Mutation>,
    /// The FILL awaiting publication at the cut.
    pending: Option<(u8, Vec<u8>)>,
    /// The ledger's length at the last turn that found the suffix log idle under a store record that holds the
    /// tenure's suffix.
    durable: usize,
    /// The ledger's length at the last idle turn whose store record certified the log's durable end.
    certified: usize,
    /// The first device unit and the unit count of each write waiting at the cut, in acceptance order.
    waiting: Vec<(u64, u64)>,
    /// The device units the cut changed.
    landed: Vec<u64>,
    /// The media bytes of the waiting writes' ranges after the cut.
    image: Vec<u8>,
    /// The cut's round, or the last round of an uncut tenure.
    rounds: u64,
    /// The first round of the serving loop.
    first: u64,
    /// The checkpoint publications the duties counted before the cut.
    publications: u64,
    record: ShardRecord,
    /// The keys whose covered INVALIDATE the tenure issued, in order.
    covers: Vec<u8>,
    /// The length of `covers` at the last turn that found no INVALIDATE held toward its acknowledgment.
    covers_acked: usize,
    /// The reservation table's registrants and reservation type.
    table: (Vec<Registrant>, u8),
    /// The FILL publishes and INVALIDATEs the suffix log refused `History`.
    refused: u64,
    /// Whether the tenure ended at a cut; a tenure that stopped before its cut's round ended at its clean stop.
    cut: bool,
    /// The exit of a tenure that ended before its cut's round.
    ended: String,
    /// The serving turn of the tenure's first acknowledged mutation.
    first_ack: Option<u64>,
    /// The start of the tenure's suffix in the store's record and the log's durable end, once the record holds
    /// the suffix.
    own: Option<(u64, u64)>,
}

/// A defect a control plants behind a cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Planted {
    /// The judging restart replays the suffix under this planted defect of the replay.
    Replay(crate::storage::warm_sim::ReplayPlant),
    /// The cut's copy of the media loses the last durable block of the tenure's suffix.
    DurableBlock,
    /// The cut's copy of the media holds flipped bytes in the first sector of every payload unit.
    Payload,
    /// The cut's copy of the store holds each coverage page at the page's first version.
    Pages,
}

thread_local! {
    static PLANTED: Cell<Option<Planted>> = const { Cell::new(None) };
}

/// Runs `body` with `planted` set and clears the plant when `body` returns or unwinds.
fn planted<R>(planted: Planted, body: impl FnOnce() -> R) -> R {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            PLANTED.set(None);
        }
    }
    let _cleared = Cleared;
    PLANTED.set(Some(planted));
    body()
}

/// Applies the planted media damage to the copies `left` holds.
fn damage(left: &Left) {
    let mut media = left.media.borrow_mut();
    match PLANTED.get() {
        Some(Planted::DurableBlock) => {
            if let Some((start, durable)) = left.own
                && durable > start
            {
                let unit = crate::storage::warm_sim::block_unit(durable - 1) as usize;
                media[unit * IO_UNIT..(unit + 1) * IO_UNIT].fill(0);
            }
        }
        Some(Planted::Payload) => {
            let first = layout().units as usize;
            for unit in first..media.len() / IO_UNIT {
                for byte in &mut media[unit * IO_UNIT..unit * IO_UNIT + SECTOR] {
                    *byte ^= 0x5a;
                }
            }
        }
        Some(Planted::Pages) => {
            use crate::storage::store::Store;
            use crate::storage::store::sim::SimStore;
            let held = left.store.0.borrow().clone();
            let mut rebuilt = SimStore::new();
            rebuilt.namespace = held.namespace;
            for key in held.keys() {
                let versions = held.versions(key);
                let item = match key {
                    Key::Page(..) => versions.first(),
                    _ => versions.last(),
                };
                let value = item
                    .expect("a key of the store holds a version")
                    .value
                    .clone();
                let _ = rebuilt.write(key, &crate::storage::store::Write::Create(value));
            }
            *left.store.0.borrow_mut() = rebuilt;
        }
        Some(Planted::Replay(_)) | None => {}
    }
}

/// Runs a judging restart under the planted replay defect, if one is set.
fn replaying<R>(restart: impl FnOnce() -> R) -> R {
    use crate::storage::warm_sim::REPLAY_PLANT;
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            REPLAY_PLANT.with(|cell| cell.set(None));
        }
    }
    let _cleared = Cleared;
    if let Some(Planted::Replay(plant)) = PLANTED.get() {
        REPLAY_PLANT.with(|cell| cell.set(Some(plant)));
    }
    restart()
}

/// How a tenure acquires its volume.
#[derive(Clone, Debug)]
enum Start {
    /// A same-host restart of the restart fixtures' owner, which holds the reservation.
    Owner,
    /// A fresh first acquisition, which formats blank media.
    Fresh,
    /// A same-host restart over the reservation table an earlier tenure of the volume left.
    Table(Vec<Registrant>, u8),
}

fn table_of(registry: &Control) -> (Vec<Registrant>, u8) {
    let registry = registry.borrow();
    (registry.entries.clone(), registry.rtype)
}

fn registry_of(start: &Start) -> Control {
    match start {
        Start::Owner | Start::Fresh => crate::host::recover_tests::own_holds(),
        Start::Table(entries, rtype) => {
            let registry = crate::storage::gate_fixture::registry();
            registry.borrow_mut().entries = entries.clone();
            registry.borrow_mut().rtype = *rtype;
            registry
        }
    }
}

fn plain_storage() -> Storage<TestPlatform> {
    crate::storage::warm_sim::storage(1)
}

/// The shape of a tenure's mutations.
#[derive(Clone, Copy, Debug)]
struct Shape {
    /// The body bytes of each FILL.
    body: usize,
    /// Whether each INVALIDATE holds a coverage entry and waits for its page write, as a client's INVALIDATE does.
    cover: bool,
    /// Whether the named standby takes the volume over behind each cut; otherwise the owner's host restarts.
    takeover: bool,
    /// Whether the displaced owner's host restarts behind the standby's takeover, and the standby restarts behind
    /// the owner's return.
    returned: bool,
    /// The seed of the store's fault schedule: about one serving turn in six arms the store's next request with an
    /// unknown reply, a refusal or a held write. `None` leaves every request to pass.
    faults: Option<u64>,
}

impl Shape {
    /// Whether the tenure and its restarts run over the storage whose body cap admits a body of several units.
    fn wide(self) -> bool {
        self.body > 200
    }
}

const PLAIN: Shape = Shape {
    body: 40,
    cover: false,
    takeover: false,
    returned: false,
    faults: None,
};

fn sized(n: u8, fill: u64, body: usize) -> Vec<u8> {
    let mut bytes = vec![0xa5; body];
    bytes[1..9].copy_from_slice(&fill.to_le_bytes());
    for (at, byte) in bytes.iter_mut().enumerate().skip(9) {
        *byte = (at as u8) ^ n ^ (fill as u8);
    }
    [&object_key(n)[..4], &bytes[..]].concat()
}

fn fill_sized<'w>(
    owner: &mut TestOwner<'w>,
    storage: &'w Storage<TestPlatform>,
    filling: &mut Filling<'w>,
    (n, payload): (u8, &[u8]),
) -> Option<Result<(), FillPublishError>> {
    if filling.is_none() {
        let fill = try_reserve_at(storage, &object_key(n), 4, payload.len() - 4)?;
        *filling = Some((fill, 0));
    }
    let (fill, taken) = filling.as_mut()?;
    if !owner.fill_progress(fill).is_ready() {
        let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        if *taken < payload.len() {
            match owner.receive_fill(fill, &payload[*taken..], &mut budget) {
                Ok(more) => *taken += more,
                Err(crate::storage::ReceiveError::Revoked) => {
                    let (fill, _) = filling.take()?;
                    fill.abort();
                    return Some(Err(FillPublishError::Superseded));
                }
                Err(_) => {}
            }
        }
        return None;
    }
    let (fill, _) = filling.take()?;
    let mut budget = WorkBudget::new(1024);
    Some(owner.publish_fill(fill, u64::MAX, 2, &mut budget).map(drop))
}

fn state_after(start: &Held, acked: &[Mutation], prefix: usize) -> Held {
    let mut held = start.clone();
    for mutation in &acked[..prefix] {
        match mutation {
            Mutation::Fill(n, payload) => {
                held.insert(*n, payload.clone());
            }
            Mutation::Invalidate(n) => {
                held.remove(n);
            }
        }
    }
    held
}

fn copied_store(store: &Shared) -> Shared {
    Shared(Rc::new(RefCell::new(store.0.borrow().clone())))
}

/// The shard record of the store's newest committed version. The read takes none of the store's scheduled arms.
fn stored_record(store: &Shared) -> ShardRecord {
    use crate::failover::records::Record;
    let store = store.0.borrow();
    let item = (store.current(&Key::Shard(shard()))).expect("the store holds the shard record");
    ShardRecord::decode(&item.value).expect("the shard record decodes")
}

/// The duties' store handle: it arms about one request in six of the wrapped store, as the fault schedule
/// draws, and passes every request with no schedule. A write takes an unknown reply, with or without its commit, a
/// refusal or a held write; a read takes a refusal.
struct Faulty {
    inner: Shared,
    arms: Option<Choices>,
}

impl crate::storage::store::Store for Faulty {
    fn read(
        &mut self,
        key: &Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        if let Some(arms) = self.arms.as_mut()
            && arms.next(6) == 0
        {
            self.inner
                .schedule([Arm::Unavailable, Arm::Unsent][arms.next(2) as usize]);
        }
        self.inner.read(key)
    }

    fn write(
        &mut self,
        key: &Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        if let Some(arms) = self.arms.as_mut()
            && arms.next(6) == 0
        {
            let arm = [
                Arm::Timeout { commit: true },
                Arm::Timeout { commit: false },
                Arm::Failure { commit: true },
                Arm::Failure { commit: false },
                Arm::Unavailable,
                Arm::Unsent,
                Arm::Delay,
                Arm::Hold,
                Arm::Duplicate,
            ][arms.next(9) as usize];
            self.inner.schedule(arm);
        }
        self.inner.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }
}

fn image_of(media: &Media, ranges: &[(u64, u64)]) -> Vec<u8> {
    let media = media.borrow();
    (ranges.iter())
        .flat_map(|&(unit, count)| {
            let start = unit as usize * IO_UNIT;
            media[start..start + count as usize * IO_UNIT]
                .iter()
                .copied()
        })
        .collect()
}

fn copied_media(media: &Media) -> Media {
    Rc::new(RefCell::new(media.borrow().clone()))
}

fn region_of(unit: u64) -> String {
    use crate::failover::records::{ACTIVATION_UNIT, FIRST_SLOT_UNIT, ROOT_UNITS};
    let layout = layout();
    let (slots, slot_units) = (u64::from(layout.slots), u64::from(layout.slot_units));
    let slots_end = FIRST_SLOT_UNIT + slots * slot_units;
    let prefix = layout.units;
    if unit < ROOT_UNITS {
        format!("root:{unit}")
    } else if unit == ACTIVATION_UNIT {
        "activation".to_owned()
    } else if unit < slots_end {
        let at = unit - FIRST_SLOT_UNIT;
        format!("slot{}.unit{}", at / slot_units, at % slot_units)
    } else if unit < prefix {
        format!("delta:{}", unit - slots_end)
    } else {
        format!("payload:{}", unit - prefix)
    }
}

/// Runs one tenure over `volume`. With `cut` set to a round offset and a seed, the tenure's device loses power at the
/// start of the serving loop's round of that offset, and the returned copies hold the media and the store as the
/// cut left them. A tenure that stops before that round returns the state of its clean stop.
fn tenure(
    volume: (Shared, Media),
    start: &Held,
    choices: &mut Choices,
    fills: &mut u64,
    shape: Shape,
    acquire: &Start,
    cut: Option<(u64, u64)>,
) -> Result<Left, String> {
    let identity = crate::host::recover_tests::Identity::owner();
    let registry = registry_of(acquire);
    let left = Rc::new(RefCell::new(None::<Left>));
    let taken = Rc::clone(&left);
    let ran = crate::sim::unwind::caught(|| {
        let served = |mut stage: Stage<'_>| {
            let faulty = Faulty {
                inner: stage.store.clone(),
                arms: shape.faults.map(Choices::of),
            };
            let mut duties = step_duties_on(&stage, faulty, Some(policy_every(1_000_000)), STEP_US);
            if matches!(acquire, Start::Owner) {
                duties.records = crate::host::duties::tests::records_for(identity.host);
            }
            let published = |duties: &Duties<'_, Faulty, MemLog, TestPlatform>| {
                duties
                    .capture
                    .as_ref()
                    .map_or(0, |capture| capture.published)
            };
            let table = stage.registry.clone();
            let storage = stage.storage;
            let (store, media) = (stage.store.clone(), stage.media.clone());
            let keys: Vec<u8> = KEYS.collect();
            let mut held = start.clone();
            let failure = RefCell::new(None::<String>);
            let (mut mutations, mut published_at) = (0, None);
            let mut filling: Filling<'_> = None;
            let mut target = None::<(u8, Vec<u8>)>;
            let (ended, dead) = (Cell::new(false), Cell::new(false));
            let acked = RefCell::new(Vec::<Mutation>::new());
            let pending = RefCell::new(None::<(u8, Vec<u8>)>);
            let floors = Cell::new((0, 0));
            let publications = Cell::new(0);
            let covers = RefCell::new(Vec::<u8>::new());
            let last = RefCell::new(String::new());
            let histories = Cell::new(0);
            let own = Cell::new(None::<(u64, u64)>);
            let first_ack = Cell::new(None::<u64>);
            let covers_acked = Cell::new(0);
            let span = Cell::new((u64::MAX, 0));
            let mut turns = 0;
            let (served, _) = stage.serve_until(
                |rounds, turn, stop| {
                    span.set((span.get().0.min(turn), turn));
                    if let Some((offset, seed)) = cut
                        && turn == span.get().0 + offset
                        && !dead.get()
                    {
                        let waiting = waiting_on(&rounds.control);
                        let landed = rounds.control.cut(seed);
                        let mut units: Vec<u64> = (landed.sectors.iter())
                            .map(|sector| sector / IO_UNIT as u64)
                            .collect();
                        units.dedup();
                        let (durable, certified) = floors.get();
                        let image = image_of(&media, &waiting);
                        let kept = copied_store(&store);
                        kept.0.borrow_mut().unschedule();
                        if seed & 1 == 1 {
                            kept.release();
                        }
                        *taken.borrow_mut() = Some(Left {
                            store: kept,
                            media: copied_media(&media),
                            image,
                            acked: acked.borrow().clone(),
                            pending: pending.borrow().clone(),
                            durable,
                            certified,
                            waiting,
                            landed: units,
                            rounds: turn,
                            first: span.get().0,
                            publications: publications.get(),
                            record: stored_record(&store),
                            covers: covers.borrow().clone(),
                            covers_acked: covers_acked.get(),
                            table: table_of(&table),
                            refused: histories.get(),
                            cut: true,
                            ended: String::new(),
                            first_ack: first_ack.get(),
                            own: own.get(),
                        });
                        dead.set(true);
                    }
                    if dead.get() || ended.get() || failure.borrow().is_some() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    if dead.get() {
                        return None;
                    }
                    let exit = duties.turn(owner, now);
                    turns += 1;
                    if turns > CYCLE_TURNS {
                        failure.replace(Some(format!(
                            "the tenure stalled past {CYCLE_TURNS} turns at {mutations} mutations: {}",
                            last.borrow()
                        )));
                    }
                    set_clock(storage, &[Some(nanos(now))]);
                    for shard in 0..2 {
                        let mut budget = WorkBudget::new(1 << 12);
                        let _ = storage.service_fills(crate::index::ShardIndex(shard), 2, &mut budget);
                    }
                    publications.set(published(&duties));
                    if owner.held_invalidations() == 0 {
                        covers_acked.set(covers.borrow().len());
                    }
                    let position = storage.with_suffix(|log| (log.idle(), log.durable()));
                    let record = stored_record(&store);
                    let session = owner.tenure().get();
                    let recorded = (record.ancestry.as_slice().iter()).find(|suffix| suffix.session == session);
                    if let (Ok((_, durable)), Some(recorded)) = (position, recorded) {
                        own.set(Some((recorded.start, durable)));
                    }
                    if let (Ok((true, durable)), Some(own)) = (position, recorded) {
                        let done = acked.borrow().len();
                        let before = floors.get().1;
                        floors.set((done, if own.certified == durable { done } else { before }));
                    }
                    if duties.open != Open::Opened || ended.get() {
                        return exit;
                    }
                    if published_at.is_none() && mutations >= 4 && published(&duties) > 0 {
                        published_at = Some(mutations);
                    }
                    let mutating = published_at.is_none_or(|at| mutations < at + 3);
                    if mutating {
                        let (n, payload) = target.get_or_insert_with(|| {
                            let n = keys[choices.next(keys.len() as u64) as usize];
                            (n, sized(n, *fills, shape.body))
                        });
                        let n = *n;
                        match held.entry(n) {
                            Entry::Occupied(object) => {
                                let mut budget = WorkBudget::new(1 << 20);
                                let removed = match shape.cover {
                                    false => owner.invalidate(&object_key(n), 4, &mut budget),
                                    true => {
                                        let interval = Interval::new(CacheVersion(0), CacheVersion(5))
                                            .expect("an ordered interval");
                                        let held = owner.invalidate_interval(&object_key(n), interval, 4, &mut budget);
                                        match held {
                                            Ok(Some(removal)) => {
                                                covers.borrow_mut().push(n);
                                                Ok(removal)
                                            }
                                            Ok(None) => Err(InvalidateError::Contended),
                                            Err(refusal) => {
                                                last.replace(format!("cover of {n}: {refusal:?}"));
                                                Err(refusal)
                                            }
                                        }
                                    }
                                };
                                match removed {
                                    Ok(removal) if removal.removed.is_some() => {
                                        object.remove();
                                        acked.borrow_mut().push(Mutation::Invalidate(n));
                                        mutations += 1;
                                    }
                                    Ok(_) => {
                                        failure.replace(Some(format!(
                                            "object {n}: the INVALIDATE of a held object removed nothing"
                                        )));
                                    }
                                    Err(InvalidateError::History) => histories.set(histories.get() + 1),
                                    Err(InvalidateError::Contended) => {}
                                    Err(InvalidateError::Closed | InvalidateError::Withdrawn)
                                        if shape.faults.is_some() => {}
                                    Err(other) => {
                                        failure.replace(Some(format!(
                                            "object {n}: the INVALIDATE refused {other:?}"
                                        )));
                                    }
                                }
                                target = None;
                            }
                            Entry::Vacant(object) => {
                                let filled = fill_sized(owner, storage, &mut filling, (n, payload));
                                pending.replace(filling.is_some().then(|| (n, payload.clone())));
                                match filled {
                                    None if filling.is_none() => target = None,
                                    None => {}
                                    Some(Ok(())) => {
                                        object.insert(payload.clone());
                                        acked.borrow_mut().push(Mutation::Fill(n, payload.clone()));
                                        *fills += 1;
                                        mutations += 1;
                                        target = None;
                                    }
                                    Some(Err(
                                        refusal @ (FillPublishError::History | FillPublishError::Superseded),
                                    )) => {
                                        last.replace(format!("fill of {n}: {refusal:?}"));
                                        if refusal == FillPublishError::History {
                                            histories.set(histories.get() + 1);
                                        }
                                        target = None;
                                    }
                                    Some(Err(FillPublishError::Closed)) if shape.faults.is_some() => {
                                        target = None;
                                    }
                                    Some(Err(other)) => {
                                        failure.replace(Some(format!(
                                            "object {n}: the FILL refused {other:?}"
                                        )));
                                        target = None;
                                    }
                                }
                            }
                        }
                    }
                    if first_ack.get().is_none() && !acked.borrow().is_empty() {
                        first_ack.set(Some(turns));
                    }
                    let idle = storage.with_suffix(|log| log.idle()).unwrap_or(false);
                    ended.set(!mutating && idle);
                    exit
                },
            );
            if let Some(failure) = failure.take() {
                return Err(failure);
            }
            if dead.get() {
                return Ok(None);
            }
            if served.exit != Exit::Stopped && shape.faults.is_none() {
                return Err(format!("the tenure ended {:?}", served.exit));
            }
            stage.store.0.borrow_mut().unschedule();
            let (durable, certified) = floors.get();
            Ok(Some(Left {
                store: stage.store.clone(),
                media: stage.media.clone(),
                acked: acked.take(),
                pending: None,
                durable,
                certified,
                waiting: Vec::new(),
                landed: Vec::new(),
                image: Vec::new(),
                rounds: span.get().1,
                first: span.get().0,
                publications: publications.get(),
                record: stored_record(&stage.store),
                covers: covers.take(),
                covers_acked: covers_acked.get(),
                table: table_of(&stage.registry),
                refused: histories.get(),
                cut: false,
                ended: format!("{:?}", served.exit),
                first_ack: first_ack.get(),
                own: own.get(),
            }))
        };
        match (acquire, shape.wide()) {
            (Start::Owner, false) => staged_restart_as(identity, (volume, registry), served),
            (Start::Owner, true) => staged_over_on(
                volume,
                registry,
                crate::storage::warm_sim::wide_storage,
                served,
            ),
            (Start::Fresh, _) => staged_fresh(volume.0, served),
            (Start::Table(..), _) => staged_over_on(volume, registry, plain_storage, served),
        }
    });
    let cut_left = left.borrow_mut().take();
    match (ran, cut_left) {
        (_, Some(left)) => Ok(left),
        (Ok(Ok(Some(left))), None) => Ok(left),
        (Ok(Ok(None)), None) => Err("the tenure ended before the cut's round".to_owned()),
        (Ok(Err(failure)), None) => Err(failure),
        (Err(panic), None) => Err(format!("panicked at {panic}")),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Opened {
    Live {
        reason: String,
        installed: String,
        served: BTreeMap<u8, Got>,
    },
    Short {
        exit: String,
        outcome: String,
    },
    Panicked(String),
}

fn read_keys(mut stage: Stage<'_>) -> Opened {
    let owner = stage.owner.as_ref().expect("a Live stage holds its owner");
    let reason = owner.open_reason().to_string();
    let installed = format!("{:?}", owner.recovery_report().warm.installed);
    let keys: Vec<u8> = KEYS.collect();
    let mut served = BTreeMap::new();
    let mut pending: Option<(u8, RequestId, Vec<u8>)> = None;
    stage.serve_until(
        |rounds, _, stop| {
            let active = rounds.client.borrow().state() == SessionState::Active;
            if active && pending.is_none() && served.len() < keys.len() {
                let n = keys[served.len()];
                pending = Some((n, rounds.get(n), Vec::new()));
            }
            if let Some((n, id, bytes)) = pending.as_mut()
                && let Some(outcome) = rounds.fetched(*id, bytes)
            {
                let got = match outcome {
                    Fetched::Complete => Got::Bytes(std::mem::take(bytes)),
                    Fetched::Missing => Got::Missing,
                    other => Got::Other(format!("{other:?}")),
                };
                served.insert(*n, got);
                pending = None;
            }
            if served.len() == keys.len() {
                stop.store(true, Ordering::Release);
            }
        },
        |_, _| None,
    );
    Opened::Live {
        reason,
        installed,
        served,
    }
}

fn restart(store: &Shared, media: &Media) -> Opened {
    restart_over(store, media, false, &Start::Owner)
}

fn restart_over(store: &Shared, media: &Media, wide: bool, acquire: &Start) -> Opened {
    let registry = registry_of(acquire);
    let volume = (store.clone(), media.clone());
    let ran = crate::sim::unwind::caught(|| {
        replaying(|| match (acquire, wide) {
            (Start::Owner, true) => staged_over_on(
                volume,
                registry,
                crate::storage::warm_sim::wide_storage,
                read_keys,
            ),
            (Start::Owner, false) => {
                staged_reading_on(volume, registry, TRUSTED, |staged| match staged {
                    Err((exit, outcome)) => Opened::Short {
                        exit: format!("{exit:?}"),
                        outcome: format!("{outcome:?}"),
                    },
                    Ok(stage) => read_keys(stage),
                })
            }
            (Start::Fresh | Start::Table(..), _) => {
                staged_over_on(volume, registry, plain_storage, read_keys)
            }
        })
    });
    ran.unwrap_or_else(Opened::Panicked)
}

/// The named standby's takeover of the volume and its tenure's answers to a GET of every key.
fn taken_over(store: &Shared, media: &Media) -> Opened {
    use crate::host::recover_tests::Identity;
    use crate::host::serve::loop_tests::take_over;
    let registry = crate::host::recover_tests::own_holds();
    let volume = (store.clone(), media.clone());
    let ran = crate::sim::unwind::caught(|| {
        take_over(&registry, media, store);
        replaying(|| staged_restart_as(Identity::standby(), (volume, registry), read_keys))
    });
    ran.unwrap_or_else(Opened::Panicked)
}

/// The commits the store holds, summed over its keys.
fn commits(store: &Shared) -> usize {
    let store = store.0.borrow();
    store.keys().map(|key| store.versions(key).len()).sum()
}

/// The named standby's takeover and first tenure, then the displaced owner's restart, then the standby's restart,
/// all over one reservation table. The marks name each breach: the displaced owner reached `Live`, its restart
/// committed a store write or changed the media, or the standby's second tenure served another set than its first.
fn returned(store: &Shared, media: &Media) -> (Opened, Vec<String>) {
    use crate::host::recover_tests::Identity;
    use crate::host::serve::loop_tests::take_over;
    let registry = crate::host::recover_tests::own_holds();
    let volume = || (store.clone(), media.clone());
    let first = crate::sim::unwind::caught(|| {
        take_over(&registry, media, store);
        replaying(|| {
            staged_restart_as(Identity::standby(), (volume(), registry.clone()), read_keys)
        })
    })
    .unwrap_or_else(Opened::Panicked);
    let before = (commits(store), media.borrow().clone());
    let owner = crate::sim::unwind::caught(|| {
        staged_restart_as(Identity::owner(), (volume(), registry.clone()), read_keys)
    })
    .unwrap_or_else(Opened::Panicked);
    let mut marks = Vec::new();
    if let Opened::Live { served, .. } = &owner {
        let shown = served.values().filter(|got| **got != Got::Missing).count();
        marks.push(format!(
            "RETURNED: the displaced owner reached Live and answered {shown} GETs with bytes"
        ));
    }
    if commits(store) != before.0 {
        let committed = commits(store) - before.0;
        marks.push(format!(
            "WROTE: the displaced owner's restart committed {committed} store writes"
        ));
    }
    if *media.borrow() != before.1 {
        marks.push("WROTE: the displaced owner's restart changed the media".to_owned());
    }
    let second = crate::sim::unwind::caught(|| {
        replaying(|| {
            staged_restart_as(Identity::standby(), (volume(), registry.clone()), read_keys)
        })
    })
    .unwrap_or_else(Opened::Panicked);
    let served = |opened: &Opened| match opened {
        Opened::Live { served, .. } => Some(served.clone()),
        Opened::Short { .. } | Opened::Panicked(_) => None,
    };
    if served(&first).is_none() || served(&first) != served(&second) {
        marks.push(format!(
            "SECOND: the standby's second tenure ended {second:?}"
        ));
    }
    RETURNS.with(|returns| returns.borrow_mut().push(format!("{owner:?}")));
    (first, marks)
}

thread_local! {
    /// How each displaced owner's restart ended, in the order of the cuts, for the sweeps that return the owner.
    static RETURNS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn fallen(store: &Shared, media: &Media) -> String {
    let registry = crate::host::recover_tests::own_holds();
    let ran = crate::sim::unwind::caught(|| {
        let world = (store, &registry, media);
        crate::host::fallback::tests::incarnation(world, |brought, _, _| match brought {
            Ok(_) => "Live".to_owned(),
            Err(unbrought) => {
                let reason = match &unbrought.custody {
                    Custody::Owner(owner) => owner.open_reason().to_string(),
                    Custody::Driver { .. } | Custody::Volume { .. } => "no owner".to_owned(),
                };
                let fallen = fall_back(
                    &HostGate::qualified(),
                    unbrought,
                    &mut crate::storage::store_tests::client(store),
                    &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT },
                );
                let answer = match fallen {
                    Fallback::Dropped(_) => "Dropped".to_owned(),
                    other => format!("{other:?}"),
                };
                format!("{answer} after {reason}")
            }
        })
    });
    ran.unwrap_or_else(|panic| format!("panicked at {panic}"))
}

fn judged(left: &Left, start: &Held, served: &BTreeMap<u8, Got>) -> (Option<usize>, Vec<String>) {
    let mut marks = Vec::new();
    let mut shown = Held::new();
    for (n, got) in served {
        match got {
            Got::Missing => {}
            Got::Other(outcome) => marks.push(format!("GET: object {n} ended {outcome}")),
            Got::Bytes(bytes) => {
                let wrote = |mutation: &Mutation| matches!(mutation, Mutation::Fill(of, payload) if of == n && payload == bytes);
                let pending = (left.pending.as_ref())
                    .is_some_and(|(of, payload)| of == n && payload == bytes);
                if start.get(n) != Some(bytes) && !left.acked.iter().any(wrote) && !pending {
                    marks.push(format!("BYTES: object {n} serves bytes no FILL wrote"));
                }
                shown.insert(*n, bytes.clone());
            }
        }
    }
    for n in &left.covers[..left.covers_acked] {
        if shown.contains_key(n) {
            marks.push(format!(
                "COVERED: object {n} is served behind an acknowledged INVALIDATE"
            ));
        }
    }
    let uncovered = |held: Held| -> Held {
        (held.into_iter())
            .filter(|(n, _)| !left.covers.contains(n))
            .collect()
    };
    let shown = uncovered(shown);
    let state_after = |start: &Held, acked: &[Mutation], prefix: usize| {
        uncovered(state_after(start, acked, prefix))
    };
    let prefix = (0..=left.acked.len())
        .rev()
        .find(|&prefix| state_after(start, &left.acked, prefix) == shown);
    match prefix {
        Some(prefix) if prefix < left.durable => marks.push(format!(
            "DURABLE: the served prefix {prefix} is below the durable prefix {}",
            left.durable
        )),
        Some(_) => {}
        None => {
            let mut whole = state_after(start, &left.acked, left.acked.len());
            if let Some((n, payload)) = &left.pending {
                whole.insert(*n, payload.clone());
            }
            if whole == shown {
                marks.push(
                    "PENDING: the restart serves the FILL that awaited publication".to_owned(),
                );
            } else {
                let last = state_after(start, &left.acked, left.acked.len());
                let differs: Vec<u8> = (KEYS.clone())
                    .filter(|n| last.get(n) != shown.get(n))
                    .collect();
                marks.push(format!(
                    "PREFIX: the served set equals no prefix; objects {differs:?} differ from the whole ledger"
                ));
            }
        }
    }
    (prefix, marks)
}

/// One cut of a sweep and the judgment of the restart over the cut's copies.
#[derive(Debug)]
struct Row {
    /// The regions of the writes that waited at the cut.
    waiting: String,
    /// The regions the cut changed.
    landed: String,
    /// Whether the store's record named a checkpoint at the cut.
    named: bool,
    ledger: usize,
    /// The longest prefix of the ledger the restart's served set equals.
    prefix: Option<usize>,
    /// The INVALIDATEs acknowledged behind their coverage page before the cut.
    covered: usize,
    marks: Vec<String>,
}

struct Swept {
    lines: Vec<String>,
    rows: Vec<Row>,
    cuts: usize,
    marked: usize,
}

impl Swept {
    /// The rows whose waiting writes name `waiting` and whose landing names `landed`; an empty `landed` selects the
    /// rows whose cut changed no unit.
    fn reached(&self, waiting: &str, landed: &str) -> usize {
        let landed = |row: &&Row| match landed {
            "" => row.landed.is_empty(),
            region => row.landed.contains(region),
        };
        (self.rows.iter())
            .filter(|row| row.waiting.contains(waiting))
            .filter(landed)
            .count()
    }

    fn marked(&self, kind: &str) -> usize {
        let of_kind = |row: &&Row| row.marks.iter().any(|mark| mark.starts_with(kind));
        self.rows.iter().filter(of_kind).count()
    }
}

fn regions(units: &[(u64, u64)]) -> String {
    let named: Vec<String> = (units.iter())
        .map(|&(unit, count)| match count {
            1 => region_of(unit),
            _ => format!("{}x{count}", region_of(unit)),
        })
        .collect();
    named.join(",")
}

/// The volume a sweep's tenures run over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Base {
    /// The warm fixture volume, whose record names a checkpoint of four objects.
    Warm,
    /// The warm fixture volume behind a refused warm load and the fallback's drop, so the next restart opens cold.
    Dropped,
    /// A volume a fresh first acquisition formatted over a device of one-sector atomic writes, whose metadata area
    /// is sealed.
    Sealed,
}

fn sweep(
    seed: u64,
    prior: usize,
    cut_seeds: u64,
    shape: Shape,
    over: Base,
) -> Result<Swept, String> {
    let sealed = over == Base::Sealed;
    let _facts = sealed.then(|| {
        crate::storage::volume_fixture::OneBlock::hold(crate::storage::device::BlockWrite::Sealed)
    });
    let mut choices = Choices::of(seed);
    let mut reached = Reached::default();
    let from = |base: &(Shared, Media)| (copied_store(&base.0), copied_media(&base.1));
    let (base, held, acquire) = match sealed {
        false => {
            let (mut base, mut held) = match over {
                Base::Dropped => {
                    let (store, media, _) = crate::host::serve::tests::warm_volume_with(true);
                    let refused = restart(&store, &media);
                    let answer = fallen(&store, &media);
                    if !matches!(refused, Opened::Short { .. }) || !answer.starts_with("Dropped") {
                        return Err(format!("the damaged volume: {refused:?}, then {answer}"));
                    }
                    ((store, media), Held::new())
                }
                Base::Warm | Base::Sealed => (warm_volume_certified(0), warm_objects()),
            };
            for at in 0..prior {
                (base, _, _) = contained((seed, at), || {
                    cycle(base, &mut held, &mut choices, &mut reached)
                })?;
            }
            (base, held, Start::Owner)
        }
        true => {
            let blank = crate::storage::device::sim::media(crate::storage::volume_fixture::MEDIA);
            let store = crate::host::duties::capture_tests::fresh_store();
            let fills = &mut reached.fills;
            let earlier = Shape {
                cover: false,
                ..shape
            };
            let first = tenure(
                (store, blank),
                &Held::new(),
                &mut choices,
                fills,
                earlier,
                &Start::Fresh,
                None,
            )
            .map_err(|failure| format!("the fresh tenure: {failure}"))?;
            let mut held = state_after(&Held::new(), &first.acked, first.acked.len());
            let mut base = (first.store, first.media);
            let acquire = Start::Table(first.table.0, first.table.1);
            for at in 0..prior {
                let next = tenure(
                    from(&base),
                    &held,
                    &mut choices,
                    fills,
                    earlier,
                    &acquire,
                    None,
                )
                .map_err(|failure| format!("prior tenure {at}: {failure}"))?;
                held = state_after(&held, &next.acked, next.acked.len());
                base = (next.store, next.media);
            }
            (base, held, acquire)
        }
    };
    let whole = tenure(
        from(&base),
        &held,
        &mut Choices(choices.0),
        &mut { reached.fills },
        shape,
        &acquire,
        None,
    )?;
    let mut lines = vec![format!(
        "sweep seed {seed} prior {prior}: rounds {}..={} ledger {} publications {} start {:?}",
        whole.first,
        whole.rounds,
        whole.acked.len(),
        whole.publications,
        held.keys()
    )];
    let (mut cuts, mut marked) = (0, 0);
    let mut rows = Vec::new();
    for round in whole.first..=whole.rounds {
        let mut seen = Vec::new();
        for cut_seed in 0..cut_seeds {
            let cut = Some((round - whole.first, cut_seed));
            let left = tenure(
                from(&base),
                &held,
                &mut Choices(choices.0),
                &mut { reached.fills },
                shape,
                &acquire,
                cut,
            )
            .map_err(|failure| format!("round {round} cut seed {cut_seed}: {failure}"))?;
            if seen.contains(&left.image) {
                continue;
            }
            seen.push(left.image.clone());
            cuts += 1;
            damage(&left);
            let landed: Vec<(u64, u64)> = left.landed.iter().map(|&unit| (unit, 1)).collect();
            let mut line = format!(
                "round {round} seed {cut_seed}: waiting [{}] landed [{}] ledger {} durable {} certified {} named {:?} cut {} pubs {} covers {}/{}",
                regions(&left.waiting),
                regions(&landed),
                left.acked.len(),
                left.durable,
                left.certified,
                left.record
                    .checkpoint
                    .map(|named| (named.capture, named.slot)),
                { left.record.cut },
                left.publications,
                left.covers_acked,
                left.covers.len(),
            );
            let mut marks = Vec::new();
            let mut served_prefix = None;
            let again = match &acquire {
                Start::Owner => Start::Owner,
                Start::Fresh | Start::Table(..) => Start::Table(left.table.0.clone(), left.table.1),
            };
            let (opened, behind) = match (shape.returned, shape.takeover) {
                (true, _) => returned(&left.store, &left.media),
                (false, true) => (taken_over(&left.store, &left.media), Vec::new()),
                (false, false) => {
                    let opened = restart_over(&left.store, &left.media, shape.wide(), &again);
                    (opened, Vec::new())
                }
            };
            match opened {
                Opened::Live {
                    reason,
                    installed,
                    served,
                } => {
                    let (prefix, judged) = judged(&left, &held, &served);
                    line.push_str(&format!(
                        " -> Live {reason} installed {installed} prefix {prefix:?}"
                    ));
                    marks = judged;
                    served_prefix = prefix;
                }
                Opened::Short { exit, outcome } => {
                    let answer = fallen(&left.store, &left.media);
                    line.push_str(&format!(" -> Short {exit} {outcome}; fallback {answer}"));
                    marks.push("OPENS: the restart ended short of Live".to_owned());
                    match restart_over(&left.store, &left.media, shape.wide(), &again) {
                        Opened::Live { reason, served, .. } => {
                            let shown = served.values().filter(|got| **got != Got::Missing).count();
                            line.push_str(&format!("; next Live {reason} serving {shown}"));
                        }
                        other => {
                            line.push_str(&format!("; next {other:?}"));
                            marks.push("HELD: the next restart ended short of Live".to_owned());
                        }
                    }
                }
                Opened::Panicked(panic) => {
                    line.push_str(&format!(" -> panicked at {panic}"));
                    marks.push("PANIC: the restart panicked".to_owned());
                }
            }
            marks.extend(behind);
            if !marks.is_empty() {
                marked += 1;
                line.push_str(&format!(" MARKS {marks:?}"));
            }
            lines.push(line);
            rows.push(Row {
                waiting: regions(&left.waiting),
                landed: regions(&landed),
                named: left.record.checkpoint.is_some(),
                ledger: left.acked.len(),
                prefix: served_prefix,
                covered: left.covers_acked,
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

fn waiting_on(control: &crate::storage::device::sim::SimControl) -> Vec<(u64, u64)> {
    let events = control.capture().events;
    let range = |ordinal: u64| {
        events.iter().find_map(|event| match event {
            Captured::Submitted {
                device,
                ordinal: at,
                ..
            } if *at == ordinal => Some((
                device.start() / IO_UNIT as u64,
                u64::from(device.byte_len()).div_ceil(IO_UNIT as u64),
            )),
            _ => None,
        })
    };
    (control.held().iter())
        .filter(|held| held.operation == Operation::Write && !held.moved)
        .filter_map(|held| range(held.ordinal))
        .collect()
}

struct CutOpen {
    store: Shared,
    media: Media,
    waiting: Vec<(u64, u64)>,
    landed: Vec<u64>,
    writes: usize,
}

/// Runs one restart over copies of `base` whose device loses power at the start of round `round`. `None` when the
/// restart ended before that round.
fn restart_cut(base: &(Shared, Media), round: u64, seed: u64) -> Option<CutOpen> {
    use crate::host::serve::loop_tests::ROUND_START;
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
            let mut landed: Vec<u64> = cut
                .sectors
                .iter()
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
    let registry = crate::host::recover_tests::own_holds();
    let _ = crate::sim::unwind::caught(|| {
        staged_reading_on((store, media), registry, TRUSTED, |staged| drop(staged));
    });
    ROUND_START.with(|observer| observer.replace(None));
    taken.take()
}

/// Cuts power at every round of a restart over `base` and restarts over each cut's copies. `expected` holds the
/// objects a restart over `base` serves.
fn sweep_open(name: &str, base: &(Shared, Media), expected: &Held, draws: u64) -> Swept {
    let mut lines = Vec::new();
    let mut rows = Vec::new();
    let (mut cuts, mut marked) = (0, 0);
    for round in 0.. {
        let mut seen = Vec::new();
        let mut ended = false;
        for seed in 0..draws {
            let Some(left) = restart_cut(base, round, seed) else {
                ended = true;
                break;
            };
            if seen.contains(&left.landed) {
                continue;
            }
            seen.push(left.landed.clone());
            cuts += 1;
            let landed: Vec<(u64, u64)> = left.landed.iter().map(|&unit| (unit, 1)).collect();
            let record = stored_record(&left.store);
            let mut line = format!(
                "{name} round {round} seed {seed}: writes {} waiting [{}] landed [{}] named {:?} attempts {}",
                left.writes,
                regions(&left.waiting),
                regions(&landed),
                record.checkpoint.map(|named| (named.capture, named.slot)),
                { record.attempts },
            );
            let mut marks = Vec::new();
            let mut tries = 0;
            loop {
                tries += 1;
                match restart(&left.store, &left.media) {
                    Opened::Live {
                        reason,
                        installed,
                        served,
                    } => {
                        let shown: Held = (served.iter())
                            .filter_map(|(n, got)| match got {
                                Got::Bytes(bytes) => Some((*n, bytes.clone())),
                                Got::Missing | Got::Other(_) => None,
                            })
                            .collect();
                        let odd = served.values().any(|got| matches!(got, Got::Other(_)));
                        line.push_str(&format!(
                            " -> Live {reason} installed {installed} serving {}",
                            shown.len()
                        ));
                        if odd || shown != *expected {
                            marks.push(format!("SERVED: the restart serves {:?}", shown.keys()));
                        }
                        break;
                    }
                    Opened::Short { exit, outcome } => {
                        let answer = fallen(&left.store, &left.media);
                        line.push_str(&format!(" -> Short {exit} {outcome}; fallback {answer};"));
                        marks.push("OPENS: a restart ended short of Live".to_owned());
                        if tries == 3 {
                            marks.push("HELD: three restarts ended short of Live".to_owned());
                            break;
                        }
                    }
                    Opened::Panicked(panic) => {
                        line.push_str(&format!(" -> panicked at {panic}"));
                        marks.push("PANIC: the restart panicked".to_owned());
                        break;
                    }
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

/// Runs `depth` tenures in a row over one volume, each cut at a round and landing the seed draws, each starting from
/// the copies the cut before it left. A restart over further copies judges each cut.
fn chain(seed: u64, depth: usize, shape: Shape, span: u64) -> Swept {
    let mut choices = Choices::of(seed);
    let mut draws = Choices::of(seed ^ 0x5eed_c0de);
    let mut fills = 0;
    let mut held = warm_objects();
    let mut base = warm_volume_certified(0);
    let mut lines = Vec::new();
    let mut rows = Vec::new();
    let (mut cuts, mut marked) = (0, 0);
    for step in 0..depth {
        let round = draws.next(span);
        let cut_seed = draws.next(1 << 16);
        let shape = Shape {
            faults: shape.faults.map(|_| seed * 1000 + step as u64),
            ..shape
        };
        let ran = tenure(
            base,
            &held,
            &mut choices,
            &mut fills,
            shape,
            &Start::Owner,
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
        let record = left.record;
        let mut line = format!(
            "chain seed {seed} step {step} {} round {}+{round}: waiting [{}] ledger {} refused {} first ack {:?} durable {} named {:?} cut {} ancestry {} attempts {}",
            match left.cut {
                true => "cut",
                false => left.ended.as_str(),
            },
            left.first,
            regions(&left.waiting),
            left.acked.len(),
            left.refused,
            left.first_ack,
            left.durable,
            record.checkpoint.map(|named| (named.capture, named.slot)),
            { record.cut },
            record.ancestry.as_slice().len(),
            { record.attempts },
        );
        let probe = (copied_store(&left.store), copied_media(&left.media));
        let (waiting, ledger) = (regions(&left.waiting), left.acked.len());
        let mut served_prefix = None;
        let mut marks = Vec::new();
        match restart_over(&probe.0, &probe.1, shape.wide(), &Start::Owner) {
            Opened::Live {
                reason,
                installed,
                served,
            } => {
                let (prefix, judged) = judged(&left, &held, &served);
                line.push_str(&format!(
                    " -> Live {reason} installed {installed} prefix {prefix:?}"
                ));
                marks = judged;
                served_prefix = prefix;
                held = (served.into_iter())
                    .filter_map(|(n, got)| match got {
                        Got::Bytes(bytes) => Some((n, bytes)),
                        Got::Missing | Got::Other(_) => None,
                    })
                    .collect();
                base = (left.store, left.media);
            }
            Opened::Short { exit, outcome } => {
                let answer = fallen(&left.store, &left.media);
                line.push_str(&format!(" -> Short {exit} {outcome}; fallback {answer}"));
                marks.push("OPENS: the restart ended short of Live".to_owned());
                held = Held::new();
                base = (left.store, left.media);
            }
            Opened::Panicked(panic) => {
                line.push_str(&format!(" -> panicked at {panic}"));
                marks.push("PANIC: the restart panicked".to_owned());
                held = Held::new();
                base = (left.store, left.media);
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
            named: record.checkpoint.is_some(),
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

/// Pairs the store's copy of each cut of one warm tenure with the media copy of the cut `gap` rounds earlier, for
/// each gap, and judges a restart over each pair whose media differ. The pair is a volume that came back with an
/// older image under the store's newer record. A restart that reaches `Live` must serve a prefix of the ledger no
/// shorter than the prefix the store's record had certified at the later cut.
fn sweep_stale(seed: u64, prior: usize, gaps: &[usize]) -> Result<Swept, String> {
    let mut choices = Choices::of(seed);
    let mut held = warm_objects();
    let mut reached = Reached::default();
    let mut base = warm_volume_certified(0);
    for at in 0..prior {
        (base, _, _) = contained((seed, at), || {
            cycle(base, &mut held, &mut choices, &mut reached)
        })?;
    }
    let from = |base: &(Shared, Media)| (copied_store(&base.0), copied_media(&base.1));
    let run = |cut| {
        let (choices, fills) = (&mut Choices(choices.0), &mut { reached.fills });
        tenure(
            from(&base),
            &held,
            choices,
            fills,
            PLAIN,
            &Start::Owner,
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
        for &gap in gaps.iter().filter(|&&gap| gap <= at) {
            let older = &lefts[at - gap];
            if *older.media.borrow() == *newer.media.borrow() {
                continue;
            }
            cuts += 1;
            let (store, media) = (copied_store(&newer.store), copied_media(&older.media));
            let mut line = format!(
                "stale seed {seed} round {at} image {gap} back: ledger {} certified {} image ledger {} named {:?}",
                newer.acked.len(),
                newer.certified,
                older.acked.len(),
                newer
                    .record
                    .checkpoint
                    .map(|named| (named.capture, named.slot)),
            );
            let (mut marks, mut served_prefix, mut tries) = (Vec::new(), None, 0);
            loop {
                tries += 1;
                match restart(&store, &media) {
                    Opened::Live {
                        reason,
                        installed,
                        served,
                    } => {
                        let (prefix, judged) = judged(newer, &held, &served);
                        line.push_str(&format!(
                            " -> Live {reason} installed {installed} prefix {prefix:?}"
                        ));
                        let shown = served.values().filter(|got| **got != Got::Missing).count();
                        if tries == 1 {
                            marks.extend(
                                judged
                                    .into_iter()
                                    .filter(|mark| !mark.starts_with("DURABLE")),
                            );
                            if prefix.is_some_and(|prefix| prefix < newer.certified) {
                                marks.push(format!(
                                    "STALE: the restart serves prefix {prefix:?} below the certified prefix {}",
                                    newer.certified
                                ));
                            }
                        } else if shown > 0 {
                            marks.push(format!(
                                "COLD: the restart behind the drop answers {shown} GETs"
                            ));
                        }
                        served_prefix = prefix;
                        break;
                    }
                    Opened::Short { exit, outcome } => {
                        let answer = fallen(&store, &media);
                        line.push_str(&format!(" -> Short {exit} {outcome}; fallback {answer};"));
                        if tries == 3 {
                            marks.push("HELD: three restarts ended short of Live".to_owned());
                            break;
                        }
                    }
                    Opened::Panicked(panic) => {
                        line.push_str(&format!(" -> panicked at {panic}"));
                        marks.push("PANIC: the restart panicked".to_owned());
                        break;
                    }
                }
            }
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
                prefix: served_prefix,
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

/// Pairs the store's copy of each cut of one warm tenure with the media as each earlier tenure of the volume found
/// them at its start, and with the media the cut tenure found at its own start, and judges a restart over each
/// pair. A restart that reaches `Live` at once must serve a certified prefix of the cut tenure's ledger. A served
/// set that equals a state of an earlier tenure is marked OLDER, and any other set PREFIX.
fn sweep_stale_tenures(seed: u64, prior: usize) -> Result<Swept, String> {
    let mut choices = Choices::of(seed);
    let mut fills = 0;
    let mut held = warm_objects();
    let mut base = warm_volume_certified(0);
    let from = |base: &(Shared, Media)| (copied_store(&base.0), copied_media(&base.1));
    let mut history = vec![held.clone()];
    let mut images = Vec::new();
    for at in 0..prior {
        images.push(copied_media(&base.1));
        let earlier = tenure(
            from(&base),
            &held,
            &mut choices,
            &mut fills,
            PLAIN,
            &Start::Owner,
            None,
        )
        .map_err(|failure| format!("earlier tenure {at}: {failure}"))?;
        history.extend(
            (1..=earlier.acked.len()).map(|prefix| state_after(&held, &earlier.acked, prefix)),
        );
        held = state_after(&held, &earlier.acked, earlier.acked.len());
        base = (earlier.store, earlier.media);
    }
    images.push(copied_media(&base.1));
    let run = |cut| {
        let (choices, fills) = (&mut Choices(choices.0), &mut { fills });
        tenure(
            from(&base),
            &held,
            choices,
            fills,
            PLAIN,
            &Start::Owner,
            cut,
        )
    };
    let whole = run(None)?;
    let (mut lines, mut rows) = (Vec::new(), Vec::new());
    let (mut cuts, mut marked) = (0, 0);
    for offset in 0..=whole.rounds - whole.first {
        let newer = run(Some((offset, offset)))?;
        for (back, image) in images.iter().rev().enumerate() {
            if *image.borrow() == *newer.media.borrow() {
                continue;
            }
            cuts += 1;
            let (store, media) = (copied_store(&newer.store), copied_media(image));
            let mut line = format!(
                "older seed {seed} round {offset} image of {back} tenures back: ledger {} certified {} named {:?}",
                newer.acked.len(),
                newer.certified,
                newer
                    .record
                    .checkpoint
                    .map(|named| (named.capture, named.slot)),
            );
            let (mut marks, mut served_prefix, mut tries) = (Vec::new(), None, 0);
            loop {
                tries += 1;
                match restart(&store, &media) {
                    Opened::Live {
                        reason,
                        installed,
                        served,
                    } => {
                        let (prefix, judged) = judged(&newer, &held, &served);
                        line.push_str(&format!(
                            " -> Live {reason} installed {installed} prefix {prefix:?}"
                        ));
                        let shown: Held = (served.iter())
                            .filter_map(|(n, got)| match got {
                                Got::Bytes(bytes) => Some((*n, bytes.clone())),
                                Got::Missing | Got::Other(_) => None,
                            })
                            .collect();
                        if tries > 1 {
                            if !shown.is_empty() {
                                marks.push(format!(
                                    "COLD: the restart behind the drop answers {} GETs",
                                    shown.len()
                                ));
                            }
                        } else if prefix.is_none() && history.contains(&shown) {
                            let at = history.iter().position(|state| *state == shown);
                            marks.push(format!(
                                "OLDER: the restart serves state {at:?} of {} earlier states",
                                history.len()
                            ));
                        } else {
                            marks.extend(
                                judged
                                    .into_iter()
                                    .filter(|mark| !mark.starts_with("DURABLE")),
                            );
                            if prefix.is_some_and(|prefix| prefix < newer.certified) {
                                marks.push(format!(
                                    "STALE: prefix {prefix:?} below certified {}",
                                    newer.certified
                                ));
                            }
                        }
                        served_prefix = prefix;
                        break;
                    }
                    Opened::Short { exit, outcome } => {
                        let answer = fallen(&store, &media);
                        line.push_str(&format!(" -> Short {exit} {outcome}; fallback {answer};"));
                        if tries == 3 {
                            marks.push("HELD: three restarts ended short of Live".to_owned());
                            break;
                        }
                    }
                    Opened::Panicked(panic) => {
                        line.push_str(&format!(" -> panicked at {panic}"));
                        marks.push("PANIC: the restart panicked".to_owned());
                        break;
                    }
                }
            }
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
                prefix: served_prefix,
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

fn swept(seed: u64, prior: usize, draws: u64, shape: Shape, over: Base) -> Swept {
    crate::host::serve::tests::inline(|| sweep(seed, prior, draws, shape, over))
        .unwrap_or_else(|failure| panic!("seed {seed} prior {prior} {shape:?} {over:?}: {failure}"))
}

fn unmarked(name: &str, swept: &Swept) {
    let marked: Vec<&String> = (swept.lines.iter())
        .filter(|line| line.contains("MARKS") || line.contains("ENDED"))
        .collect();
    assert!(marked.is_empty(), "{name}: {marked:#?}");
    assert_eq!(swept.marked, 0, "{name}");
    assert!(swept.cuts > 0, "{name}: the sweep cut no tenure");
}

#[test]
fn a_cut_at_every_round_of_a_warm_tenure_restarts_on_a_durable_prefix_of_the_ledger() {
    for (seed, prior) in [(1, 0), (2, 0), (1, 1), (3, 2)] {
        let swept = swept(seed, prior, 4, PLAIN, Base::Warm);
        unmarked("warm", &swept);
        for region in ["payload", "delta", "slot"] {
            assert!(swept.reached(region, region) > 0, "{region} landed");
            assert!(swept.reached(region, "") > 0, "{region} kept its old bytes");
        }
        let short = |row: &&Row| row.prefix.is_some_and(|prefix| prefix < row.ledger);
        assert!(swept.rows.iter().any(|row| short(&row)), "seed {seed}");
    }
}

#[test]
fn a_cut_at_every_round_over_a_sealed_metadata_area_restarts_on_a_durable_prefix_of_the_ledger() {
    let swept = swept(1, 1, 8, PLAIN, Base::Sealed);
    unmarked("sealed", &swept);
    for region in ["payload", "delta", "slot"] {
        assert!(swept.reached(region, region) > 0, "{region}");
    }
}

#[test]
fn a_cut_at_every_round_of_a_tenure_of_two_unit_bodies_restarts_on_a_durable_prefix_of_the_ledger()
{
    let shape = Shape {
        body: 6000,
        ..PLAIN
    };
    let swept = swept(1, 1, 8, shape, Base::Warm);
    unmarked("two-unit bodies", &swept);
    assert!(swept.reached("x2", "payload") > 0);
}

#[test]
fn a_cut_at_every_round_keeps_each_acknowledged_covered_invalidate() {
    let shape = Shape {
        cover: true,
        ..PLAIN
    };
    for seed in [1, 2] {
        let swept = swept(seed, 0, 4, shape, Base::Warm);
        unmarked("covered", &swept);
        assert!(swept.rows.iter().any(|row| row.covered > 0), "seed {seed}");
    }
}

#[test]
fn a_cut_before_a_cold_tenure_s_first_named_checkpoint_restarts_cold_and_a_later_cut_on_a_durable_prefix()
 {
    let swept = swept(1, 0, 4, PLAIN, Base::Dropped);
    unmarked("dropped", &swept);
    let unnamed: Vec<&Row> = swept.rows.iter().filter(|row| !row.named).collect();
    assert!(unnamed.iter().any(|row| row.ledger > 0));
    assert!(
        unnamed.iter().all(|row| row.prefix == Some(0)),
        "{unnamed:#?}"
    );
}

#[test]
fn a_cut_at_every_round_taken_over_by_the_standby_serves_a_durable_prefix_of_the_ledger() {
    let shape = Shape {
        takeover: true,
        ..PLAIN
    };
    for (seed, prior) in [(1, 0), (2, 1)] {
        unmarked("takeover", &swept(seed, prior, 4, shape, Base::Warm));
    }
}

#[test]
fn a_cut_at_every_round_under_store_faults_restarts_on_a_durable_prefix_of_the_ledger() {
    let shape = Shape {
        faults: Some(7),
        ..PLAIN
    };
    for (seed, prior) in [(1, 0), (2, 1)] {
        unmarked("store faults", &swept(seed, prior, 4, shape, Base::Warm));
    }
}

#[test]
fn a_cut_at_every_round_of_a_warm_restart_and_of_a_cold_open_leaves_a_volume_that_opens() {
    use crate::host::serve::tests::{inline, warm_volume_with};
    inline(|| {
        let warm = sweep_open("warm", &warm_volume_certified(0), &warm_objects(), 4);
        unmarked("warm restart", &warm);
        assert_eq!(
            warm.reached("", ""),
            warm.rows.len(),
            "a warm restart writes nothing"
        );
        let (store, media, _) = warm_volume_with(true);
        assert!(matches!(restart(&store, &media), Opened::Short { .. }));
        assert!(fallen(&store, &media).starts_with("Dropped"));
        let cold = sweep_open("cold", &(store, media), &Held::new(), 4);
        unmarked("cold open", &cold);
        for root in ["root:0", "root:1"] {
            assert!(cold.reached(root, root) > 0, "{root} landed");
            assert!(cold.reached(root, "") > 0, "{root} kept its old bytes");
        }
    });
}

#[test]
fn chains_of_cut_tenures_restart_on_a_durable_prefix_of_each_ledger() {
    let faulted = Shape {
        faults: Some(0),
        ..PLAIN
    };
    for shape in [PLAIN, faulted] {
        for seed in 1..=12 {
            let swept = crate::host::serve::tests::inline(|| chain(seed, 8, shape, 40));
            unmarked("chain", &swept);
        }
    }
}

#[test]
fn control_each_planted_defect_behind_a_cut_is_marked() {
    use crate::storage::warm_sim::ReplayPlant;
    let under = |plant: Planted| planted(plant, || swept(1, 0, 4, PLAIN, Base::Warm));
    let dropped = under(Planted::Replay(ReplayPlant::DropInserts));
    assert_eq!(dropped.marked("PREFIX"), dropped.rows.len());
    let unexcluded = under(Planted::Replay(ReplayPlant::NoExclusion));
    assert!(unexcluded.marked("PREFIX") > 0 && unexcluded.marked("DURABLE") > 0);
    let lost = under(Planted::DurableBlock);
    assert!(lost.marked("DURABLE") > 0 && lost.marked("OPENS") > 0);
    let flipped = under(Planted::Payload);
    assert_eq!(flipped.marked("GET"), flipped.rows.len());
    let covering = Shape {
        cover: true,
        ..PLAIN
    };
    let paged = planted(Planted::Pages, || swept(1, 0, 4, covering, Base::Warm));
    assert!(paged.marked("COVERED") > 0);
    assert_eq!(
        swept(1, 0, 4, PLAIN, Base::Warm).marked,
        0,
        "the plants are cleared"
    );
}

#[test]
fn a_displaced_owner_s_restart_behind_a_takeover_behind_each_cut_ends_deposed_and_writes_nothing() {
    let shape = Shape {
        returned: true,
        ..PLAIN
    };
    for (seed, prior) in [(1, 0), (2, 1)] {
        RETURNS.with(|returns| returns.borrow_mut().clear());
        let swept = swept(seed, prior, 4, shape, Base::Warm);
        unmarked("returned", &swept);
        let ends = RETURNS.with(|returns| returns.take());
        assert_eq!(ends.len(), swept.rows.len());
        let deposed = |end: &String| end.contains("the sequence ended Deposed");
        assert!(ends.iter().all(deposed), "{ends:#?}");
    }
}

#[test]
fn a_restart_over_an_older_image_under_a_newer_record_serves_a_certified_prefix_or_drops_and_opens_cold()
 {
    for (seed, prior) in [(1, 0), (2, 1)] {
        let swept = crate::host::serve::tests::inline(|| sweep_stale(seed, prior, &[1, 3, 8, 21]))
            .unwrap_or_else(|failure| panic!("seed {seed} prior {prior}: {failure}"));
        unmarked("older image", &swept);
        let warm = |line: &&String| !line.contains("Short") && line.contains("-> Live");
        let dropped =
            |line: &&String| line.contains("fallback Dropped") && line.contains("installed 0");
        assert!(
            swept.lines.iter().any(|line| warm(&line)),
            "seed {seed}: no warm open"
        );
        assert!(
            swept.lines.iter().any(|line| dropped(&line)),
            "seed {seed}: no drop"
        );
    }
}

#[test]
fn a_restart_over_an_earlier_tenure_s_image_under_a_later_record_drops_and_opens_cold() {
    let swept = crate::host::serve::tests::inline(|| sweep_stale_tenures(1, 2))
        .unwrap_or_else(|failure| panic!("{failure}"));
    unmarked("earlier tenure's image", &swept);
    let earlier: Vec<&String> = (swept.lines.iter())
        .filter(|line| !line.contains("image of 0 tenures back"))
        .collect();
    assert!(!earlier.is_empty());
    let dropped =
        |line: &&&String| line.contains("fallback Dropped") && line.contains("installed 0");
    assert_eq!(
        earlier.iter().filter(dropped).count(),
        earlier.len(),
        "{earlier:#?}"
    );
}
