//! An expiry wave on a serving journaled tenure. The storage runs under headroom watermarks. The tenure fills
//! `doomed` residents with deadline [`DEADLINE_NS`], waits for that deadline, and then offers fills through the
//! turns in which the expiry sweep removes them. Two controls run beside it on the same pool. The first control
//! publishes the same residents with deadline `u64::MAX`, and headroom eviction removes one resident per offered
//! fill. The second control publishes fewer such residents, so every offered fill finds free units. A case prints
//! its rows when `OUTSIDE_FLOOD` is set.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::Ordering;

use super::Open;
use super::capture::{Pass, nanos};
use super::capture_tests::published;
use super::roll_flood_tests::{Shape, flood_duties, flood_duties_under, printing};
use super::step_tests::NEVER;
use super::tests::Filling;
use crate::host::recover_tests::{Identity, own_holds};
use crate::host::serve::loop_tests::{ROUND_US, TestOwner, staged_restart_made_as};
use crate::host::serve::tests::warm_volume_certified;
use crate::host::{Exit, Rerun};
use crate::net::{Outcome as Fetched, RequestId, SessionState, UploadOutcome};
use crate::storage::device::sim::Media;
use crate::storage::owner_fixture::{TestPlatform, set_clock};
use crate::storage::page_coverage::Interval;
use crate::storage::store::sim::Shared;
use crate::storage::warm_sim::{region, storage_changed};
use crate::storage::{
    CacheVersion, CaptureConfig, CapturePolicy, Decision, EngineBudget, Storage, VolumeWatermarks,
    WorkBudget,
};

/// In `Mode::Expiry`, doomed residents expire at the one-second mark on the tenure's clock.
const DEADLINE_NS: u64 = 1_000_000_000;

/// `Mode` selects the removal mechanism during offered fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// The residents carry [`DEADLINE_NS`], and the expiry sweep removes them once the clock reaches it.
    Expiry,
    /// The tenure publishes the residents with deadline `u64::MAX`; headroom eviction removes one resident per fill
    /// that needs room.
    Held,
    /// With `wire` disabled, the owner attempts up to `burst` resident-key INVALIDATEs per turn starting when the
    /// clock reaches [`DEADLINE_NS`].
    Invalidated,
}

#[derive(Debug, Clone, Copy)]
struct Wave {
    flood: Shape,
    mode: Mode,
    low_units: u64,
    retired_units: u64,
    /// Residents the tenure fills ahead of the deadline.
    doomed: u64,
    /// When true, the offered fills name the doomed keys, newest first. When false, they name fresh keys.
    refill: bool,
    /// The tenure stops `window` turns after the clock reaches the deadline.
    window: u64,
    /// A GET of the next doomed key starts `get_gap` turns after the last one started, or when that one ends if it
    /// runs longer. The value zero disables these GETs.
    get_gap: u64,
    /// Resident `serial` carries the deadline `DEADLINE_NS + serial * spread_ns` in `Mode::Expiry`.
    spread_ns: u64,
    /// When `held_clock` is true, the storage clock retains its previous value on turns with
    /// `nanos(now) >= DEADLINE_NS`.
    held_clock: bool,
    wire: bool,
    burst: u64,
    side_cap: usize,
    ceiling_ns: u64,
    on_walk: bool,
}

impl Wave {
    fn new(mode: Mode, doomed: u64, retired_units: u64, flush_ns: u64) -> Self {
        let mut flood = Shape::plain(1, 0, 0);
        flood.flush_ns = flush_ns;
        flood.limit = 19_000;
        Self {
            flood,
            mode,
            low_units: 25,
            retired_units,
            doomed,
            refill: false,
            window: 400,
            get_gap: 4,
            spread_ns: 0,
            held_clock: false,
            wire: false,
            burst: 1,
            side_cap: 0,
            ceiling_ns: NEVER,
            on_walk: false,
        }
    }
}

thread_local! {
    static MARKS: Cell<Option<VolumeWatermarks>> = const { Cell::new(None) };
}

fn marked() -> Storage<TestPlatform> {
    let marks = MARKS.get();
    storage_changed(|config| config.volume.maintenance = marks)
}

/// The key of doomed resident `serial`, or of offered fill `serial` past the doomed ones.
fn key(serial: u64) -> [u8; 32] {
    let mut key = [0x7e; 32];
    key[..8].copy_from_slice(&serial.to_le_bytes());
    key
}

fn payload(serial: u64, fill: u64) -> Vec<u8> {
    let mut bytes = [0xa9; 44];
    bytes[4..12].copy_from_slice(&serial.to_le_bytes());
    bytes[12..20].copy_from_slice(&fill.to_le_bytes());
    bytes.to_vec()
}

/// Turn numbers count from the tenure's first duties turn.
#[derive(Debug, Default, Clone)]
struct Seen {
    turns: u64,
    opened_at: Option<u64>,
    loaded: u64,
    loaded_at: Option<u64>,
    load_refused: BTreeMap<String, u64>,
    blocks_loaded: u64,
    /// `wave_at` is the first turn whose clock reached [`DEADLINE_NS`].
    wave_at: Option<u64>,
    blocks_at_wave: u64,
    removed: u64,
    first_removal_at: Option<u64>,
    last_removal_at: Option<u64>,
    evicted: u64,
    offered: u64,
    acked: u64,
    /// `acked_in_wave` counts fill acknowledgments from `wave_at` through `last_removal_at`, inclusive.
    acked_in_wave: u64,
    first_ack_at: Option<u64>,
    last_ack_at: Option<u64>,
    refused: BTreeMap<String, u64>,
    /// `pressed` counts turns when storage returned `RetiredPressure` for an offered fill while the claimable units
    /// covered that fill.
    pressed: u64,
    pressed_run: u64,
    claimable_least: u64,
    retired_peak: u64,
    at_allowance: u64,
    blocks: u64,
    due_at: Option<u64>,
    rolling_at: Option<u64>,
    /// `gets[0]` counts outcomes for doomed-key GETs started before `wave_at`; `gets[1]` counts those started at or
    /// after it.
    gets: [BTreeMap<String, u64>; 2],
    members_end: usize,
    free_end: u64,
    /// `trace` holds one mark per turn from `wave_at`: `A` acknowledged, `p` `RetiredPressure`, `h` `History`, `c`
    /// `Closed`, `x` another refusal, `.` fill in progress, `-` idle.
    trace: String,
    dry: u64,
    invalidated: u64,
    abandoned: u64,
    side_peak: usize,
    walks: u64,
    captures: u64,
    roll_starts: u32,
    exit: Option<Exit>,
}

fn fill_key<'w>(
    owner: &mut TestOwner<'w>,
    storage: &'w Storage<TestPlatform>,
    filling: &mut Filling<'w>,
    (key, bytes): (&[u8; 32], &[u8]),
    expires_at: u64,
) -> Option<Result<(), String>> {
    if filling.is_none() {
        let mut budget = WorkBudget::new(1 << 12);
        let attempt = match storage.begin_fill(key, CacheVersion(0), 2, &mut budget) {
            Ok(attempt) => attempt,
            Err(refused) => return Some(Err(format!("begin:{refused:?}"))),
        };
        let admitted = match storage.decide_admission(Some(4), Some(40)) {
            Decision::Admit(admitted) => admitted,
            other => return Some(Err(format!("admission:{other:?}"))),
        };
        let mut budget = WorkBudget::new(1 << 12);
        match attempt.reserve_storage(admitted, Some(4), Some(40), 2, &mut budget) {
            Ok(fill) => *filling = Some((fill, 0)),
            Err(refused) => return Some(Err(format!("reserve:{refused:?}"))),
        }
    }
    let (fill, taken) = filling.as_mut()?;
    if !owner.fill_progress(fill).is_ready() {
        let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        if *taken < bytes.len()
            && let Ok(more) = owner.receive_fill(fill, &bytes[*taken..], &mut budget)
        {
            *taken += more;
        }
        return None;
    }
    let (fill, _) = filling.take()?;
    let mut budget = WorkBudget::new(1024);
    let published = owner.publish_fill(fill, expires_at, 2, &mut budget);
    Some(
        published
            .map(drop)
            .map_err(|refused| format!("publish:{refused:?}")),
    )
}

/// `Lives` maps each filled key's serial to its last acknowledged bytes, a flag indicating whether that fill
/// used `Mode::Expiry`, and the turn of that acknowledgment.
type Lives = BTreeMap<u64, (Vec<u8>, bool, u64)>;

struct Wired {
    id: RequestId,
    serial: u64,
    ttl_ms: u32,
    prepared: bool,
    loading: bool,
}

fn mark(refused: &str) -> char {
    match refused {
        refused if refused.ends_with("RetiredPressure") => 'p',
        refused if refused.ends_with("History") => 'h',
        refused if refused.ends_with("Closed") => 'c',
        _ => 'x',
    }
}

fn tenure(
    volume: (Shared, Media),
    shape: Wave,
    behind: bool,
    lives: &mut Lives,
) -> Result<((Shared, Media), Seen), String> {
    let identity = Identity::owner();
    MARKS.set(Some(VolumeWatermarks {
        low_units: shape.low_units,
        min_free_slots: 4,
        retired_units: shape.retired_units,
    }));
    staged_restart_made_as(identity, (volume, own_holds()), marked, |mut stage| {
        super::roll_tests::reset();
        let mut duties = match shape.side_cap {
            0 => flood_duties(&stage, shape.flood, identity),
            side_cap => {
                let config = CaptureConfig {
                    n_max: 1 << 12,
                    slot_bound: 1 << 12,
                    byte_trigger: u64::MAX,
                    time_ceiling_ns: shape.ceiling_ns,
                    paced_unit_ns: 100_000,
                    fast_unit_ns: 100_000,
                    decision_ns: 1,
                    max_removals_per_second: 1,
                    q_cap: side_cap,
                    extent_words: 1 << 12,
                };
                let policy = CapturePolicy::new(config, 0, &mut EngineBudget::unlimited())
                    .expect("a side list at or above the policy's floor");
                flood_duties_under(&stage, shape.flood, identity, policy)
            }
        };
        if shape.flood.round_trip > 0 {
            duties.lane.inline_mut().hold();
        }
        let storage = stage.storage;
        let before = storage.maintain_totals();
        let seen = RefCell::new(Seen {
            claimable_least: u64::MAX,
            loaded: if behind { shape.doomed } else { 0 },
            ..Seen::default()
        });
        let lives = RefCell::new(lives);
        let failure = RefCell::new(None::<String>);
        let ended = Cell::new(false);
        let waving = Cell::new(behind);
        let last_turn = Cell::new(0_u64);
        let mut get: Option<(u64, RequestId, Vec<u8>, bool, u64)> = None;
        let (mut get_started, mut next_get) = (0_u64, 0_usize);
        let mut landing: VecDeque<u64> = VecDeque::new();
        let mut filling: Filling<'_> = None;
        let mut target: Option<(u64, Vec<u8>)> = None;
        let (mut run, mut stuck) = (0_u64, 0_u64);
        let mut walked = 0_u64;
        let mut turn = 0_u64;
        let mut wired: Option<Wired> = None;
        let mut retiring: Vec<RequestId> = Vec::new();
        let dry_from = Cell::new(None::<u64>);
        let (served, _) = stage.serve_until(
            |rounds, round, stop| {
                let active = rounds.client.borrow().state() == SessionState::Active;
                if shape.wire && active {
                    let mut client = rounds.client.borrow_mut();
                    let mut seen = seen.borrow_mut();
                    retiring.retain(|id| !client.retire(*id));
                    let at = last_turn.get();
                    if waving.get() && dry_from.get().is_none() {
                        dry_from.set(Some(at));
                    }
                    let loading = seen.loaded_at.is_none();
                    let since = at.saturating_sub(seen.wave_at.unwrap_or(at));
                    let paced = shape.flood.pace == 0 || seen.offered <= since / shape.flood.pace;
                    let next = match (loading, waving.get() && paced) {
                        (true, _) if seen.loaded < shape.doomed => Some(seen.loaded),
                        (false, true) if shape.refill => {
                            Some(seen.loaded - 1 - seen.offered % seen.loaded.max(1))
                        }
                        (false, true) => Some(shape.doomed + seen.offered),
                        _ => None,
                    };
                    if wired.is_none()
                        && let Some(serial) = next
                    {
                        let begun =
                            client.put(key(serial), CacheVersion(0), round * ROUND_US, 30_000_000);
                        if let Err(refused) = begun {
                            *seen
                                .load_refused
                                .entry(format!("put:{refused:?}"))
                                .or_default() += 1;
                        }
                        if let Ok(id) = begun {
                            let ttl_ms = match (loading, shape.mode) {
                                (true, Mode::Expiry) => 1_000,
                                _ => 3_600_000,
                            };
                            seen.offered += u64::from(!loading);
                            wired = Some(Wired {
                                id,
                                serial,
                                ttl_ms,
                                prepared: false,
                                loading,
                            });
                        }
                    }
                    if let Some(upload) = wired.as_mut()
                        && !upload.prepared
                    {
                        upload.prepared = client.prepare(upload.id, 0, 0, upload.ttl_ms).is_ok();
                    }
                    let ended = (wired.as_ref()).and_then(|upload| client.put_outcome(upload.id));
                    if let (Some(outcome), Some(upload)) =
                        (ended, wired.take_if(|_| ended.is_some()))
                    {
                        if outcome == UploadOutcome::Unknown {
                            client.abandon(upload.id);
                        }
                        retiring.push(upload.id);
                        let doomed = upload.loading && shape.mode == Mode::Expiry;
                        let published = outcome == UploadOutcome::Published;
                        if published {
                            (lives.borrow_mut()).insert(upload.serial, (Vec::new(), doomed, at));
                        }
                        let name = format!("{outcome:?}");
                        match (published, upload.loading) {
                            (true, true) => seen.loaded += 1,
                            (false, true) => *seen.load_refused.entry(name).or_default() += 1,
                            (true, false) => {
                                seen.acked += 1;
                                seen.first_ack_at.get_or_insert(at);
                                seen.last_ack_at = Some(at);
                                seen.dry = seen.dry.max(at - dry_from.get().unwrap_or(at));
                                dry_from.set(Some(at));
                                seen.trace.push('A');
                            }
                            (false, false) => {
                                let pressed = name.contains("StoragePressure");
                                seen.trace.push(if pressed { 'p' } else { 'x' });
                                *seen.refused.entry(name).or_default() += 1;
                            }
                        }
                    }
                }
                let due = shape.get_gap > 0 && round >= get_started + shape.get_gap;
                if active && get.is_none() && due {
                    let lives = lives.borrow();
                    let named = lives.keys().nth(next_get % lives.len().max(1)).copied();
                    if let Some(serial) = named
                        && let Ok(id) = rounds.try_get_key(key(serial))
                    {
                        get = Some((serial, id, Vec::new(), waving.get(), last_turn.get()));
                        get_started = round;
                        next_get += 1;
                    }
                }
                if let Some((serial, id, bytes, late, started)) = get.as_mut()
                    && let Some(outcome) = rounds.fetched(*id, bytes)
                {
                    let lives = lives.borrow();
                    let (held, doomed, filled) = lives.get(serial).expect("a filled key");
                    let name = match outcome {
                        _ if filled >= started => "Overlapped".to_owned(),
                        Fetched::Complete if bytes != held => {
                            (failure.borrow_mut())
                                .get_or_insert(format!("key {serial}: served {bytes:?}"));
                            "Other".to_owned()
                        }
                        Fetched::Complete if *late && *doomed => {
                            (failure.borrow_mut())
                                .get_or_insert(format!("key {serial}: served past its deadline"));
                            "Stale".to_owned()
                        }
                        Fetched::Missing if !*doomed => "Gone".to_owned(),
                        other => format!("{other:?}"),
                    };
                    *seen.borrow_mut().gets[usize::from(*late)]
                        .entry(name)
                        .or_default() += 1;
                    get = None;
                }
                if ended.get() || failure.borrow().is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                turn += 1;
                while (landing.front()).is_some_and(|&at| turn - at >= shape.flood.round_trip) {
                    duties.lane.inline_mut().release();
                    landing.pop_front();
                }
                let exit = duties.turn(owner, now);
                while landing.len() < duties.lane.inline_mut().held() {
                    landing.push_back(turn);
                }
                let mut seen = seen.borrow_mut();
                seen.turns = turn;
                last_turn.set(turn);
                let pass = duties.capture.as_ref().map(|capture| &capture.pass);
                walked = match pass {
                    Some(Pass::Walking { counter, .. }) => {
                        let saved = storage.capture_side_len(*counter).unwrap_or(0);
                        seen.side_peak = seen.side_peak.max(saved);
                        seen.walks += u64::from(walked == 0);
                        walked + 1
                    }
                    _ => 0,
                };
                if duties.open == Open::Opened {
                    seen.opened_at.get_or_insert(turn);
                }
                if duties.roll_due() {
                    seen.due_at.get_or_insert(turn);
                }
                if duties.roll_active() {
                    seen.rolling_at.get_or_insert(turn);
                }
                let totals = storage.maintain_totals();
                let removed = totals.expired - before.expired;
                if removed > seen.removed {
                    seen.first_removal_at.get_or_insert(turn);
                    seen.last_removal_at = Some(turn);
                }
                seen.removed = removed;
                seen.evicted = totals.evicted - before.evicted;
                if let Some(report) = storage.domain_report() {
                    seen.members_end = report.members;
                    seen.free_end = report.free_units;
                    if seen.wave_at.is_some() {
                        seen.retired_peak = seen.retired_peak.max(report.retired_units);
                        seen.at_allowance +=
                            u64::from(report.retired_units >= report.retired_limit);
                    }
                }
                if exit.is_some() {
                    return exit;
                }
                let over = (seen.wave_at).is_some_and(|at| turn >= at + shape.window);
                if over || turn >= shape.flood.limit {
                    ended.set(true);
                    return None;
                }
                if !(shape.held_clock && nanos(now) >= DEADLINE_NS) {
                    set_clock(storage, &[Some(nanos(now))]);
                }
                if let Ok(blocks) = storage.with_suffix(|log| log.head() - log.recorded().start) {
                    seen.blocks = blocks;
                }
                if duties.open != Open::Opened {
                    return None;
                }
                if seen.loaded_at.is_none() {
                    if seen.loaded == shape.doomed || stuck > 2_000 {
                        seen.loaded_at = Some(turn);
                        seen.blocks_loaded = seen.blocks;
                        return None;
                    }
                    if shape.wire {
                        stuck += 1;
                        return None;
                    }
                    let serial = seen.loaded;
                    let bytes = payload(serial, 0);
                    let expires_at = match shape.mode {
                        Mode::Expiry => DEADLINE_NS + serial * shape.spread_ns,
                        Mode::Held | Mode::Invalidated => u64::MAX,
                    };
                    let named = (&key(serial), &bytes[..]);
                    match fill_key(owner, storage, &mut filling, named, expires_at) {
                        None => stuck = 0,
                        Some(Ok(())) => {
                            let doomed = shape.mode == Mode::Expiry;
                            (lives.borrow_mut()).insert(serial, (bytes, doomed, turn));
                            seen.loaded += 1;
                            stuck = 0;
                        }
                        Some(Err(refused)) => {
                            *seen.load_refused.entry(refused).or_default() += 1;
                            stuck += 1;
                        }
                    }
                    return None;
                }
                if !behind && nanos(now) < DEADLINE_NS {
                    return None;
                }
                if seen.wave_at.is_none() {
                    seen.wave_at = Some(turn);
                    seen.blocks_at_wave = seen.blocks;
                    waving.set(true);
                }
                if shape.wire {
                    return None;
                }
                for _ in 0..shape.burst {
                    let taken = seen.invalidated;
                    let held = shape.on_walk && walked != 2;
                    if shape.mode != Mode::Invalidated || taken >= seen.loaded || held {
                        break;
                    }
                    let serial = match shape.on_walk {
                        true => seen.loaded - 1 - taken,
                        false => taken,
                    };
                    let version = CacheVersion(0);
                    let interval = Interval::new(version, version).expect("one version");
                    let mut budget = WorkBudget::new(1024);
                    match owner.invalidate_interval(&key(serial), interval, 2, &mut budget) {
                        Ok(_) => {
                            if let Some(life) = lives.borrow_mut().get_mut(&serial) {
                                (life.1, life.2) = (true, turn);
                            }
                            seen.invalidated += 1;
                            seen.first_removal_at.get_or_insert(turn);
                            seen.last_removal_at = Some(turn);
                        }
                        Err(refused) => {
                            let name = format!("invalidate:{refused:?}");
                            *seen.refused.entry(name).or_default() += 1;
                            break;
                        }
                    }
                }
                let since = turn - seen.wave_at.unwrap_or(turn);
                if target.is_none() {
                    if shape.flood.pace > 0 && seen.offered > since / shape.flood.pace {
                        seen.trace.push('-');
                        return None;
                    }
                    let serial = match shape.refill {
                        true => seen.loaded - 1 - seen.offered % seen.loaded.max(1),
                        false => shape.doomed + seen.offered + if behind { 1_000 } else { 0 },
                    };
                    target = Some((serial, payload(serial, 1 + seen.offered)));
                    seen.offered += 1;
                }
                let (serial, bytes) = target.clone().expect("a fill in hand");
                let named = (&key(serial), &bytes[..]);
                let outcome = fill_key(owner, storage, &mut filling, named, u64::MAX);
                let pressed = matches!(&outcome, Some(Err(refused)) if mark(refused) == 'p');
                let claimable =
                    (storage.domain_report()).map_or(0, |report| report.claimable_units);
                run = if pressed && claimable >= 1 {
                    run + 1
                } else {
                    0
                };
                seen.pressed += u64::from(run > 0);
                seen.pressed_run = seen.pressed_run.max(run);
                if pressed {
                    seen.claimable_least = seen.claimable_least.min(claimable);
                }
                let traced = match outcome {
                    None => '.',
                    Some(Ok(())) => {
                        (lives.borrow_mut()).insert(serial, (bytes, false, turn));
                        seen.acked += 1;
                        let last = seen.last_removal_at.unwrap_or(0);
                        seen.acked_in_wave += u64::from(turn <= last + 1);
                        seen.first_ack_at.get_or_insert(turn);
                        seen.last_ack_at = Some(turn);
                        target = None;
                        'A'
                    }
                    Some(Err(refused)) => {
                        if refused.starts_with("publish:") {
                            target = None;
                        }
                        let traced = mark(&refused);
                        *seen.refused.entry(refused).or_default() += 1;
                        traced
                    }
                };
                seen.trace.push(traced);
                None
            },
        );
        let mut seen = seen.into_inner();
        seen.dry = (seen.dry).max(seen.turns - dry_from.get().unwrap_or(seen.turns));
        seen.exit = Some(served.exit);
        seen.captures = published(&duties);
        seen.abandoned = duties.captures().abandoned.unwrap_or(0);
        seen.roll_starts = super::roll_tests::starts();
        match failure.into_inner() {
            Some(failure) => Err(failure),
            None => Ok(((stage.store.clone(), stage.media.clone()), seen)),
        }
    })
}

impl Seen {
    fn row(&self) -> String {
        let at = |turn: Option<u64>| turn.map_or("-".to_owned(), |turn| turn.to_string());
        let wave = self.wave_at.unwrap_or(0);
        let since = |turn: Option<u64>| {
            turn.map_or("-".to_owned(), |turn| {
                (turn as i64 - wave as i64).to_string()
            })
        };
        format!(
            "turns={} opened={} loaded={}@{} load_refused={:?} blocks_loaded={} wave_at={} blocks_at_wave={} \
             removed={} removals={}..{} evicted={} offered={} acked={} acked_in_wave={} acks={}..{} refused={:?} \
             pressed={} pressed_run={} claimable_least={} retired_peak={} at_allowance={} blocks={} due={} \
             rolling={} gets_before={:?} gets_after={:?} members_end={} free_end={} dry={} captures={} \
             roll_starts={} exit={:?}",
            self.turns,
            at(self.opened_at),
            self.loaded,
            at(self.loaded_at),
            self.load_refused,
            self.blocks_loaded,
            at(self.wave_at),
            self.blocks_at_wave,
            self.removed,
            since(self.first_removal_at),
            since(self.last_removal_at),
            self.evicted,
            self.offered,
            self.acked,
            self.acked_in_wave,
            since(self.first_ack_at),
            since(self.last_ack_at),
            self.refused,
            self.pressed,
            self.pressed_run,
            self.claimable_least,
            self.retired_peak,
            self.at_allowance,
            self.blocks,
            since(self.due_at),
            since(self.rolling_at),
            self.gets[0],
            self.gets[1],
            self.members_end,
            self.free_end,
            self.dry,
            self.captures,
            self.roll_starts,
            self.exit,
        )
    }
}

fn tag(name: &str, shape: Wave) -> String {
    format!(
        "case={name} mode={:?} wire={} doomed={} refill={} low={} retired={} pace={} flush_ns={} round_trip={} \
         window={} spread_ns={} region={}",
        shape.mode,
        shape.wire,
        shape.doomed,
        shape.refill,
        shape.low_units,
        shape.retired_units,
        shape.flood.pace,
        shape.flood.flush_ns,
        shape.flood.round_trip,
        shape.window,
        shape.spread_ns,
        region(),
    )
}

fn chained(name: &str, shape: Wave, behind: u64) -> Vec<Seen> {
    crate::host::serve::tests::inline(|| {
        let mut lives = Lives::new();
        let mut tenures = Vec::new();
        let mut volume = warm_volume_certified(0);
        for at in 0..=usize::from(behind > 0) {
            let mut shape = shape;
            if at > 0 {
                shape.window = behind;
            }
            let (next, seen) = tenure(volume, shape, at > 0, &mut lives)
                .unwrap_or_else(|failure| panic!("{name} tenure {at}: {failure}"));
            if printing() {
                let tag = tag(name, shape);
                let taken = match shape.mode {
                    Mode::Invalidated => {
                        format!(" burst={} invalidated={}", shape.burst, seen.invalidated)
                    }
                    _ => String::new(),
                };
                let passes = match shape.side_cap {
                    0 => String::new(),
                    side_cap => format!(
                        " side_cap={side_cap} ceiling_ns={} walks={} side_peak={} abandoned={}",
                        shape.ceiling_ns, seen.walks, seen.side_peak, seen.abandoned,
                    ),
                };
                println!(
                    "OUTSIDE expiry-wave {tag} tenure={at} {}{taken}{passes}",
                    seen.row()
                );
                let shown: String = seen.trace.chars().take(240).collect();
                println!("OUTSIDE expiry-trace {tag} tenure={at} trace={shown}");
            }
            volume = next;
            let restarts = matches!(seen.exit, Some(Exit::Stopped | Exit::Rerun(Rerun::Planned)));
            tenures.push(seen);
            if !restarts {
                break;
            }
        }
        tenures
    })
}

fn waved(name: &str, shape: Wave) -> Seen {
    chained(name, shape, 0).remove(0)
}

const FLUSH_10_MS: u64 = 10_000_000;

#[test]
fn outside_wave_prints_the_fills_beside_an_expiry_wave() {
    if !printing() {
        return;
    }
    for retired in [1, 2, 4, 8, 16, 22] {
        waved("wave", Wave::new(Mode::Expiry, 36, retired, FLUSH_10_MS));
        waved("evict", Wave::new(Mode::Held, 36, retired, FLUSH_10_MS));
        waved("quiet", Wave::new(Mode::Held, 12, retired, FLUSH_10_MS));
    }
    for flush_ns in [1, 500_000, 1_000_000, 2_000_000] {
        for retired in [1, 2, 4, 8, 16] {
            waved("flush", Wave::new(Mode::Expiry, 36, retired, flush_ns));
            waved("flush-evict", Wave::new(Mode::Held, 36, retired, flush_ns));
        }
    }
    for doomed in [1, 2, 4, 8] {
        for retired in [1, 2, 4, 8] {
            for mode in [Mode::Expiry, Mode::Held] {
                for flush_ns in [1_000_000, FLUSH_10_MS] {
                    let mut shape = Wave::new(mode, doomed, retired, flush_ns);
                    (shape.flood.pace, shape.window) = (4, 110);
                    waved("room", shape);
                }
            }
        }
    }
    for doomed in [1, 4, 12, 24, 36, 48, 56] {
        let mut shape = Wave::new(Mode::Expiry, doomed, 1, FLUSH_10_MS);
        shape.low_units = 4;
        waved("count", shape);
        shape.flood.flush_ns = 1_000_000;
        waved("count", shape);
    }
    for retired in [1, 4, 16] {
        let mut shape = Wave::new(Mode::Expiry, 36, retired, FLUSH_10_MS);
        shape.flood.round_trip = 4;
        waved("lane", shape);
        shape.flood.round_trip = 0;
        shape.refill = true;
        waved("refill", shape);
    }
    for doomed in [4, 8, 12] {
        waved("tick", Wave::new(Mode::Expiry, doomed, 16, 1));
        waved("tick-held", Wave::new(Mode::Held, doomed, 16, 1));
        waved("tick", Wave::new(Mode::Expiry, doomed, 1, 1));
        waved("tick-held", Wave::new(Mode::Held, doomed, 1, 1));
    }
    let mut spread = Wave::new(Mode::Expiry, 36, 16, FLUSH_10_MS);
    spread.spread_ns = 25_000_000;
    waved("spread", spread);
    let mut refilled = Wave::new(Mode::Expiry, 24, 16, FLUSH_10_MS);
    (refilled.refill, refilled.flood.pace, refilled.window) = (true, 4, 240);
    chained("behind-refill", refilled, 200);
    chained("behind-bound", Wave::new(Mode::Expiry, 12, 16, 1), 200);
    for flush_ns in [1_000_000, FLUSH_10_MS] {
        let mut cut = Wave::new(Mode::Expiry, 36, 1, flush_ns);
        cut.window = 20;
        chained("behind-cut", cut, 200);
    }
    for flush_ns in [1, 1_000_000, FLUSH_10_MS] {
        for retired in [1, 2, 4, 8, 16] {
            let mut shape = Wave::new(Mode::Held, 8, retired, flush_ns);
            (shape.refill, shape.flood.pace, shape.window) = (true, 4, 110);
            waved("overwrite", shape);
        }
    }
}

#[test]
fn outside_wave_prints_the_uploads_beside_an_expiry_wave() {
    if !printing() {
        return;
    }
    for retired in [1, 4, 16] {
        for (mode, doomed) in [(Mode::Expiry, 36), (Mode::Held, 36), (Mode::Held, 8)] {
            let mut shape = Wave::new(mode, doomed, retired, FLUSH_10_MS);
            shape.wire = true;
            waved("wire", shape);
        }
    }
    for doomed in [1, 8] {
        for retired in [1, 4, 16] {
            for mode in [Mode::Expiry, Mode::Held] {
                waved("wire-room", uploaded(mode, doomed, retired));
            }
        }
    }
}

fn uploaded(mode: Mode, doomed: u64, retired: u64) -> Wave {
    let mut shape = Wave::new(mode, doomed, retired, FLUSH_10_MS);
    (shape.wire, shape.window) = (true, 110);
    shape
}

#[test]
fn outside_wave_prints_the_fills_beside_invalidated_residents() {
    if !printing() {
        return;
    }
    for doomed in [1, 8] {
        for retired in [1, 4, 16] {
            waved("invalidate-room", roomy(Mode::Invalidated, doomed, retired));
        }
    }
    for flush_ns in [1_000_000, FLUSH_10_MS] {
        for retired in [1, 16] {
            for burst in [1, 36] {
                let mut shape = Wave::new(Mode::Invalidated, 36, retired, flush_ns);
                shape.burst = burst;
                waved("invalidate", shape);
            }
        }
    }
}

fn passing(mode: Mode, side_cap: usize, turns: u64) -> Wave {
    let mut shape = Wave::new(mode, 55, 1, FLUSH_10_MS);
    (shape.low_units, shape.window) = (4, 300);
    (shape.side_cap, shape.ceiling_ns) = (side_cap, DEADLINE_NS + turns * 100_000);
    shape
}

#[test]
fn outside_wave_prints_a_capture_pass_beside_the_removals() {
    if !printing() {
        return;
    }
    waved("pass", passing(Mode::Held, 2, 20));
    for turns in [0, 20, 36, 37, 38, 39, 40, 45] {
        waved("pass", passing(Mode::Expiry, 2, turns));
    }
    for side_cap in [2, 1 << 12] {
        for burst in [2, 3, 18] {
            let mut shape = passing(Mode::Invalidated, side_cap, 20);
            (shape.on_walk, shape.burst) = (true, burst);
            waved("pass", shape);
        }
    }
}

#[test]
fn one_turns_invalidates_ahead_of_a_walk_abandon_a_pass_whose_side_list_is_the_policys_floor() {
    let mut shape = passing(Mode::Invalidated, 2, 20);
    (shape.on_walk, shape.burst) = (true, 18);
    let floor = waved("pass", shape);
    assert_eq!((floor.invalidated, floor.walks), (18, 1), "{}", floor.row());
    assert_eq!((floor.abandoned, floor.captures), (1, 0), "{}", floor.row());
    shape.side_cap = 1 << 12;
    let wide = waved("pass", shape);
    assert_eq!((wide.abandoned, wide.captures), (0, 1), "{}", wide.row());
    assert!(wide.side_peak > 2, "{}", wide.row());
    let swept = waved("pass", passing(Mode::Expiry, 2, 40));
    assert_eq!((swept.removed, swept.abandoned, swept.captures), (55, 0, 1));
    assert!((1..=2).contains(&swept.side_peak), "{}", swept.row());
}

#[test]
fn one_invalidated_resident_at_the_allowance_refuses_the_fills_of_a_flush_interval() {
    let wave = waved("invalidate-room", roomy(Mode::Invalidated, 1, 1));
    assert_eq!(
        (wave.invalidated, wave.removed, wave.evicted),
        (1, 0, 0),
        "{}",
        wave.row()
    );
    assert!(wave.acked <= 5 && wave.pressed_run >= 95, "{}", wave.row());
    assert!(
        wave.retired_peak == 1 && wave.free_end >= 50,
        "{}",
        wave.row()
    );
    assert!(counted(&wave.gets[1], "Missing") > 0, "{}", wave.row());
    let above = waved("invalidate-room", roomy(Mode::Invalidated, 1, 2));
    assert_eq!(
        (above.invalidated, above.acked, above.pressed),
        (1, 28, 0),
        "{}",
        above.row()
    );
}

#[test]
fn uploads_behind_one_expired_upload_at_the_allowance_end_storage_pressure() {
    let control = waved("wire-room", uploaded(Mode::Held, 1, 1));
    assert!(
        control.acked >= 15 && control.refused.is_empty(),
        "{}",
        control.row()
    );
    let wave = waved("wire-room", uploaded(Mode::Expiry, 1, 1));
    assert_eq!(
        (wave.loaded, wave.removed, wave.evicted),
        (1, 1, 0),
        "{}",
        wave.row()
    );
    assert!(
        wave.first_removal_at.unwrap() <= wave.wave_at.unwrap() + 3,
        "{}",
        wave.row()
    );
    let pressed = counted(&wave.refused, "Failed(StoragePressure)");
    assert!(
        pressed >= 15 && wave.acked <= 3 && wave.dry >= 95,
        "{}",
        wave.row()
    );
    assert_eq!(
        pressed,
        wave.refused.values().sum::<u64>(),
        "{}",
        wave.row()
    );
    assert!(wave.free_end >= 50, "{}", wave.row());
}

fn roomy(mode: Mode, doomed: u64, retired: u64) -> Wave {
    let mut shape = Wave::new(mode, doomed, retired, FLUSH_10_MS);
    (shape.flood.pace, shape.window) = (4, 110);
    shape
}

fn counted(outcomes: &BTreeMap<String, u64>, name: &str) -> u64 {
    outcomes.get(name).copied().unwrap_or(0)
}

#[test]
fn one_expired_resident_at_the_allowance_refuses_the_fills_of_a_flush_interval() {
    let control = waved("room", roomy(Mode::Held, 1, 1));
    assert_eq!(
        (control.offered, control.acked, control.pressed),
        (28, 28, 0)
    );
    let wave = waved("room", roomy(Mode::Expiry, 1, 1));
    assert_eq!((wave.removed, wave.retired_peak, wave.evicted), (1, 1, 0));
    assert!(wave.acked <= 5, "{}", wave.row());
    assert!(wave.pressed_run >= 95, "{}", wave.row());
    assert!(
        wave.claimable_least >= 30 && wave.free_end >= 50,
        "{}",
        wave.row()
    );
    let above = waved("room", roomy(Mode::Expiry, 1, 2));
    assert_eq!(
        (above.removed, above.acked, above.pressed),
        (1, 28, 0),
        "an allowance above the expired units: {}",
        above.row(),
    );
}

#[test]
fn the_sweep_retires_past_the_allowance_and_eviction_stays_at_it() {
    let wave = waved("wave", Wave::new(Mode::Expiry, 36, 1, FLUSH_10_MS));
    assert_eq!(
        (wave.removed, wave.retired_peak),
        (36, 36),
        "{}",
        wave.row()
    );
    let span = wave.last_removal_at.unwrap() - wave.first_removal_at.unwrap();
    assert_eq!(span, 35, "one removal each turn: {}", wave.row());
    let evict = waved("evict", Wave::new(Mode::Held, 36, 1, FLUSH_10_MS));
    assert!(
        evict.evicted >= 3 && evict.retired_peak == 1,
        "{}",
        evict.row()
    );
}

#[test]
fn a_wave_at_the_least_allowance_refuses_fills_for_its_length() {
    for doomed in [24, 36] {
        let wave = waved("flush", Wave::new(Mode::Expiry, doomed, 1, 1_000_000));
        assert_eq!(wave.removed, doomed, "{}", wave.row());
        assert!(wave.pressed_run >= doomed, "{}", wave.row());
        assert_eq!(wave.acked_in_wave, 0, "{}", wave.row());
        let evict = waved("flush-evict", Wave::new(Mode::Held, doomed, 1, 1_000_000));
        assert!(
            evict.acked >= 3 && evict.pressed_run <= 12,
            "{}",
            evict.row()
        );
    }
}

#[test]
fn deadlines_inside_one_second_expire_in_one_wave() {
    let mut spread = Wave::new(Mode::Expiry, 36, 16, FLUSH_10_MS);
    spread.spread_ns = 25_000_000;
    let wave = waved("spread", spread);
    let (first, last) = (
        wave.first_removal_at.unwrap(),
        wave.last_removal_at.unwrap(),
    );
    assert_eq!((wave.removed, last - first), (36, 35), "{}", wave.row());
    assert!(first <= wave.wave_at.unwrap() + 3, "{}", wave.row());
    assert!(counted(&wave.gets[1], "Missing") >= 30, "{}", wave.row());
}

#[test]
fn an_overwrite_charges_the_allowance_on_a_pool_with_room() {
    let control = waved("room", roomy(Mode::Held, 8, 1));
    assert_eq!(
        (control.offered, control.acked, control.pressed),
        (28, 28, 0)
    );
    let mut shape = roomy(Mode::Held, 8, 1);
    shape.refill = true;
    let over = waved("overwrite", shape);
    assert_eq!((over.removed, over.evicted), (0, 0), "{}", over.row());
    assert!(over.acked <= 3 && over.pressed_run >= 95, "{}", over.row());
    assert!(
        over.retired_peak == 1 && over.free_end >= 50,
        "{}",
        over.row()
    );
}

#[test]
fn a_get_past_the_deadline_misses_and_a_refill_serves_its_bytes_through_a_restart() {
    let mut refilled = Wave::new(Mode::Expiry, 24, 16, FLUSH_10_MS);
    (refilled.refill, refilled.flood.pace, refilled.window) = (true, 4, 240);
    let tenures = chained("behind-refill", refilled, 200);
    assert_eq!(tenures.len(), 2);
    for seen in &tenures {
        let late = &seen.gets[1];
        assert!(counted(late, "Complete") > 0, "{}", seen.row());
        assert_eq!(counted(late, "Stale") + counted(late, "Other"), 0);
    }
    let (first, next) = (&tenures[0], &tenures[1]);
    assert!(
        counted(&first.gets[0], "Complete") > 1_000,
        "{}",
        first.row()
    );
    assert!(counted(&first.gets[1], "Missing") > 0, "{}", first.row());
    assert!(first.removed > 0 && next.removed == 0, "{}", next.row());
}

#[test]
fn a_storage_clock_held_before_the_deadline_fails_the_chain_for_a_get_served_past_it() {
    let mut shape = Wave::new(Mode::Expiry, 8, 16, FLUSH_10_MS);
    shape.held_clock = true;
    let ended = crate::host::serve::tests::inline(|| {
        tenure(warm_volume_certified(0), shape, false, &mut Lives::new())
    });
    let failure = ended.err().expect("a GET served past its deadline");
    assert!(failure.ends_with("served past its deadline"), "{failure}");
}

#[test]
fn the_residents_a_spent_log_left_expired_are_swept_in_the_next_tenure() {
    let tenures = chained("behind-bound", Wave::new(Mode::Expiry, 12, 16, 1), 200);
    assert_eq!(tenures.len(), 2);
    let (first, next) = (&tenures[0], &tenures[1]);
    assert_eq!(
        first.exit,
        Some(Exit::Rerun(Rerun::Planned)),
        "{}",
        first.row()
    );
    assert!(
        first.removed < 12 && first.blocks >= region() - 3,
        "{}",
        first.row()
    );
    assert_eq!(first.removed + next.removed, 12, "{}", next.row());
    assert!(counted(&next.gets[1], "Missing") > 0, "{}", next.row());
}
