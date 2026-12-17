//! FILLs and removals drive each tenure of a chain to its suffix bound, and the tenure rolls. Each tenure restarts
//! on the preceding tenure's volume. During FILLs and removals, the chain also sends wire INVALIDATEs for keys the
//! cache has never held. The lane lands each completion `round_trip` turns after submission; `round_trip == 0`
//! lands it on the next poll. A case prints its rows when `OUTSIDE_FLOOD` is set.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::num::NonZeroU64;
use std::sync::atomic::Ordering;

use super::capture::nanos;
use super::capture_tests::{CaptureDuties, policy_every, published, shard_record};
use super::cover_tests::pages;
use super::roll_tests::deadline;
use super::step_tests::{Held, NEVER, STEP_US, fill, judged, warm_objects, wide};
use super::tests::{Filling, periods, records_for};
use super::{Duties, Open};
use crate::host::lane::Lane;
use crate::host::recover_tests::{Identity, own_holds};
use crate::host::serve::loop_tests::{Stage, staged_restart_as};
use crate::host::serve::tests::warm_volume_certified;
use crate::host::{Exit, HostGate, Rerun};
use crate::net::{DrainStage, Outcome as Fetched, RequestId, SessionState};
use crate::storage::checkpoint::{SuffixBounds, SuffixLimits};
use crate::storage::device::sim::Media;
use crate::storage::owner_fixture::set_clock;
use crate::storage::page_coverage::{Entry, Interval};
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::warm_sim::{object_key, region};
use crate::storage::{CacheVersion, EngineBudget, WorkBudget};

pub(super) fn printing() -> bool {
    std::env::var_os("OUTSIDE_FLOOD").is_some()
}

/// The chain stops a tenure after `LIMIT` turns.
const LIMIT: u64 = 18_000;

/// The chain's object numbers; `Chain::advance` wraps from `*FLOODED.end()` to `*FLOODED.start()`.
const FLOODED: std::ops::RangeInclusive<u8> = 5..=20;

#[derive(Debug, Clone, Copy)]
pub(super) struct Shape {
    pub(super) tenures: usize,
    /// The flood offers a mutation every `pace` turns starting at the first admission. With `pace == 0`, the flood
    /// offers the next mutation as soon as the previous one ends.
    pub(super) pace: u64,
    pub(super) flush_ns: u64,
    pub(super) round_trip: u64,
    /// The chain offers this many wire INVALIDATEs each turn, from the turn `From` names.
    pub(super) covers: (u32, From),
    /// `None` uses `deadline()` as the bound roll's cap; `Some` specifies the cap in microseconds.
    pub(super) deadline_us: Option<u64>,
    pub(super) limit: u64,
}

/// The turn a chain's wire INVALIDATEs start at in each tenure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum From {
    /// The tenure's first turn.
    Start,
    /// The turn the tenure's roll is due.
    Due,
}

impl Shape {
    pub(super) fn plain(tenures: usize, pace: u64, round_trip: u64) -> Self {
        Self {
            tenures,
            pace,
            flush_ns: 1,
            round_trip,
            covers: (0, From::Start),
            deadline_us: None,
            limit: LIMIT,
        }
    }
}

/// Turn numbers count from the tenure's first duties turn.
#[derive(Debug, Default, Clone)]
struct Tenure {
    opened_at: Option<u64>,
    /// The flood begins once the open is at `Opened` and the tenure answered every check.
    flood_at: Option<u64>,
    first_ack_at: Option<u64>,
    last_ack_at: Option<u64>,
    due_at: Option<u64>,
    rolling_at: Option<u64>,
    fills_stopped_at: Option<u64>,
    mutations_stopped_at: Option<u64>,
    turns: u64,
    acked: u64,
    offered: u64,
    refused: BTreeMap<String, u64>,
    blocks: u64,
    captures: u64,
    /// Completed GETs of a warm object, indexed by drain stage: none, fills stopped, mutations stopped.
    hits: [u64; 3],
    other_gets: BTreeMap<String, u64>,
    covers_offered: u64,
    covers_held: u64,
    covers_acked: u64,
    covers_refused: BTreeMap<String, u64>,
    views: u64,
    roll_starts: u32,
    resumed: Option<crate::failover::report::Resume>,
    /// `named` counts changes to the stored shard record's `checkpoint` between consecutive turns.
    named: u64,
    /// `cuts` counts changes to the stored shard record's `cut` between consecutive turns.
    cuts: u64,
    residents: usize,
    attempts: (u32, u32),
    exit: Option<Exit>,
}

struct Chain {
    held: Held,
    /// Each FILL body records the chain's acknowledged mutation count.
    acked: u64,
    next: u8,
    covers_held: u64,
}

impl Chain {
    fn advance(&mut self) {
        self.next = match self.next == *FLOODED.end() {
            true => *FLOODED.start(),
            false => self.next + 1,
        };
    }
}

pub(super) fn flood_duties<'w>(
    stage: &Stage<'w>,
    shape: Shape,
    identity: Identity,
) -> CaptureDuties<'w> {
    flood_duties_under(stage, shape, identity, policy_every(NEVER))
}

pub(super) fn flood_duties_under<'w>(
    stage: &Stage<'w>,
    shape: Shape,
    identity: Identity,
    policy: crate::storage::CapturePolicy,
) -> CaptureDuties<'w> {
    let limits = SuffixLimits {
        flush_ns: shape.flush_ns,
        ..wide().limits
    };
    let bounds = SuffixBounds { limits, ..wide() };
    let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
    let gates = (
        &HostGate::qualified(),
        crate::failover::reconcile::StandbyGate::qualified(),
    );
    let step = NonZeroU64::new(STEP_US).unwrap();
    let duties = Duties::new(
        gates,
        Lane::inline(client, stage.storage),
        records_for(identity.host),
        None,
        bounds,
        periods().with_step(step),
    );
    let duties = duties.capturing(policy, EngineBudget::unlimited());
    let cap = shape.deadline_us.map_or(deadline(), |cap_us| {
        crate::failover::planned::Deadline::new(cap_us).expect("a positive cap")
    });
    duties.unwrap().rolling(cap)
}

/// Wire INVALIDATE `n` names one of sixteen cold keys on page `n % pages`. The version rises by one each time the
/// chain has named all `16 * pages` keys.
pub(super) fn absent(n: u64, pages: u64) -> Entry {
    let head = n % pages + pages * (1 + (n / pages) % 16);
    let mut key = [0x5a; 32];
    key[..8].copy_from_slice(&head.to_le_bytes());
    let version = CacheVersion(10 + n / (16 * pages));
    (key, Interval::new(version, version).unwrap())
}

fn payload(n: u8, serial: u64) -> Vec<u8> {
    let mut body = [0xa5; 40];
    body[1..9].copy_from_slice(&serial.to_le_bytes());
    [&object_key(n)[..4], &body[..]].concat()
}

/// On success, `tenure` returns the resulting volume and the observations collected in `Tenure`. `Err` names a
/// check whose GET read other bytes than `chain.held` holds.
fn tenure(
    volume: (Shared, Media),
    shape: Shape,
    chain: &mut Chain,
) -> Result<((Shared, Media), Tenure), String> {
    let identity = Identity::owner();
    staged_restart_as(identity, (volume, own_holds()), |mut stage| {
        let attempts = shard_record(&stage.store).attempts;
        super::roll_tests::reset();
        let mut duties = flood_duties(&stage, shape, identity);
        if shape.round_trip > 0 {
            duties.lane.inline_mut().hold();
        }
        let storage = stage.storage;
        let store = stage.store.clone();
        let mut stored = None;
        let keys: Vec<u8> = (1..=*FLOODED.end()).collect();
        let expected = chain.held.clone();
        let seen = RefCell::new(Tenure::default());
        let failure = RefCell::new(None::<String>);
        let (checked_all, ended, drain) = (Cell::new(false), Cell::new(false), Cell::new(0));
        let mut checked = 0;
        let mut pending: Option<(u8, RequestId, Vec<u8>)> = None;
        let mut hit: Option<(RequestId, Vec<u8>)> = None;
        let mut landing: VecDeque<u64> = VecDeque::new();
        let mut filling: Filling<'_> = None;
        let mut target: Option<(u8, Vec<u8>)> = None;
        let mut turn = 0_u64;
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                let active = rounds.client.borrow().state() == SessionState::Active;
                if !checked_all.get() {
                    if active && pending.is_none() && checked < keys.len() {
                        let n = keys[checked];
                        pending = Some((n, rounds.get(n), Vec::new()));
                    }
                    if let Some((n, id, bytes)) = pending.as_mut()
                        && let Some(outcome) = rounds.fetched(*id, bytes)
                    {
                        let got = (*n, outcome, std::mem::take(bytes));
                        if let Err(mismatch) = judged(&expected, got) {
                            failure.borrow_mut().get_or_insert(mismatch);
                        }
                        checked += 1;
                        pending = None;
                        checked_all.set(checked == keys.len());
                    }
                } else {
                    if active && hit.is_none() {
                        hit = rounds.try_get(1).ok().map(|id| (id, Vec::new()));
                    }
                    if let Some((id, bytes)) = hit.as_mut()
                        && let Some(outcome) = rounds.fetched(*id, bytes)
                    {
                        let mut seen = seen.borrow_mut();
                        match outcome {
                            Fetched::Complete => seen.hits[drain.get()] += 1,
                            other => {
                                *seen.other_gets.entry(format!("{other:?}")).or_default() += 1;
                            }
                        }
                        hit = None;
                    }
                }
                if ended.get() || failure.borrow().is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                turn += 1;
                while (landing.front()).is_some_and(|&at| turn - at >= shape.round_trip) {
                    duties.lane.inline_mut().release();
                    landing.pop_front();
                }
                let exit = duties.turn(owner, now);
                while landing.len() < duties.lane.inline_mut().held() {
                    landing.push_back(turn);
                }
                let mut seen = seen.borrow_mut();
                seen.turns = turn;
                let record = shard_record(&store);
                let now_stored = (record.checkpoint, record.cut);
                if let Some((checkpoint, cut)) = stored.replace(now_stored) {
                    seen.named += u64::from(checkpoint != now_stored.0);
                    seen.cuts += u64::from(cut != now_stored.1);
                }
                seen.covers_acked += duties.acknowledged().len() as u64;
                if duties.open == Open::Opened {
                    seen.opened_at.get_or_insert(turn);
                }
                if duties.roll_due() {
                    seen.due_at.get_or_insert(turn);
                }
                if duties.roll_active() {
                    seen.rolling_at.get_or_insert(turn);
                }
                match owner.draining() {
                    Some(DrainStage::Fills) => {
                        seen.fills_stopped_at.get_or_insert(turn);
                        drain.set(1);
                    }
                    Some(DrainStage::Mutations) => {
                        seen.mutations_stopped_at.get_or_insert(turn);
                        drain.set(2);
                    }
                    None => drain.set(0),
                }
                if exit.is_some() {
                    return exit;
                }
                if turn >= shape.limit {
                    ended.set(true);
                    return None;
                }
                set_clock(storage, &[Some(nanos(now))]);
                for shard in 0..2 {
                    let mut budget = WorkBudget::new(1 << 12);
                    let _ = storage.service_fills(crate::index::ShardIndex(shard), 2, &mut budget);
                }
                let _ = storage.certify(&mut WorkBudget::new(1 << 20));
                let _ = storage.service(&mut WorkBudget::new(1 << 20));
                if let Ok(blocks) = storage.with_suffix(|log| log.head() - log.recorded().start) {
                    seen.blocks = blocks;
                }
                let covering = shape.covers.1 == From::Start || seen.due_at.is_some();
                for _ in 0..if covering { shape.covers.0 } else { 0 } {
                    let (key, interval) = absent(chain.covers_held, u64::from(pages(owner).get()));
                    seen.covers_offered += 1;
                    let mut budget = WorkBudget::new(1024);
                    match owner.invalidate_interval(&key, interval, 2, &mut budget) {
                        Ok(_) => {
                            seen.covers_held += 1;
                            chain.covers_held += 1;
                        }
                        Err(refused) => {
                            *seen
                                .covers_refused
                                .entry(format!("{refused:?}"))
                                .or_default() += 1;
                        }
                    }
                }
                if !checked_all.get() || duties.open != Open::Opened {
                    return None;
                }
                let since = turn - *seen.flood_at.get_or_insert(turn);
                if target.is_none() {
                    if shape.pace > 0 && seen.offered > since / shape.pace {
                        return None;
                    }
                    target = Some((chain.next, payload(chain.next, chain.acked)));
                    seen.offered += 1;
                }
                let (n, bytes) = target.clone().expect("a mutation under way");
                let outcome = match chain.held.contains_key(&n) {
                    true => {
                        let mut budget = WorkBudget::new(1 << 20);
                        match owner.invalidate(&object_key(n), 4, &mut budget) {
                            Ok(removal) if removal.removed.is_some() => {
                                chain.held.remove(&n);
                                Some(Ok(()))
                            }
                            Ok(_) => Some(Err("invalidate:removed nothing".to_owned())),
                            Err(refused) => Some(Err(format!("invalidate:{refused:?}"))),
                        }
                    }
                    false => match fill(owner, storage, &mut filling, (n, &bytes)) {
                        None if filling.is_none() => {
                            let probe = storage.probe_append(nanos(now));
                            Some(Err(format!("begin:{probe:?}")))
                        }
                        None => None,
                        Some(Ok(())) => {
                            chain.held.insert(n, bytes);
                            Some(Ok(()))
                        }
                        Some(Err(refused)) => Some(Err(format!("fill:{refused:?}"))),
                    },
                };
                match outcome {
                    None => return None,
                    Some(Ok(())) => {
                        seen.acked += 1;
                        chain.acked += 1;
                        seen.first_ack_at.get_or_insert(turn);
                        seen.last_ack_at = Some(turn);
                    }
                    Some(Err(refused)) => *seen.refused.entry(refused).or_default() += 1,
                }
                chain.advance();
                target = None;
                None
            },
        );
        let mut seen = seen.into_inner();
        seen.exit = Some(served.exit);
        seen.captures = published(&duties);
        seen.views = duties.views;
        seen.roll_starts = super::roll_tests::starts();
        seen.resumed = super::roll_tests::resumed_reason();
        seen.residents = chain.held.len();
        seen.attempts = (attempts, shard_record(&stage.store).attempts);
        match failure.into_inner() {
            Some(failure) => Err(failure),
            None => Ok(((stage.store.clone(), stage.media.clone()), seen)),
        }
    })
}

impl Tenure {
    fn row(&self) -> String {
        let at = |turn: Option<u64>| turn.map_or("-".to_owned(), |turn| turn.to_string());
        format!(
            "turns={} opened={} flood={} first_ack={} last_ack={} due={} rolling={} fills_stopped={} \
             mutations_stopped={} offered={} acked={} blocks={} captures={} views={} hits={:?} other_gets={:?} \
             refused={:?} covers={}/{}/{} covers_refused={:?} roll_starts={} resumed={:?} named={} cuts={} \
             residents={} attempts={}->{} exit={:?}",
            self.turns,
            at(self.opened_at),
            at(self.flood_at),
            at(self.first_ack_at),
            at(self.last_ack_at),
            at(self.due_at),
            at(self.rolling_at),
            at(self.fills_stopped_at),
            at(self.mutations_stopped_at),
            self.offered,
            self.acked,
            self.blocks,
            self.captures,
            self.views,
            self.hits,
            self.other_gets,
            self.refused,
            self.covers_offered,
            self.covers_held,
            self.covers_acked,
            self.covers_refused,
            self.roll_starts,
            self.resumed,
            self.named,
            self.cuts,
            self.residents,
            self.attempts.0,
            self.attempts.1,
            self.exit,
        )
    }
}

/// Each successive tenure inherits its predecessor's volume. The chain advances after
/// `Some(Exit::Rerun(Rerun::Planned))`, up to `shape.tenures` tenures.
fn chained(name: &str, shape: Shape) -> Result<Vec<Tenure>, String> {
    crate::host::serve::tests::inline(|| {
        let mut volume = warm_volume_certified(0);
        let mut chain = Chain {
            held: warm_objects(),
            acked: 0,
            next: *FLOODED.start(),
            covers_held: 0,
        };
        let mut tenures = Vec::new();
        for at in 0..shape.tenures {
            let (next, seen) = tenure(volume, shape, &mut chain)
                .map_err(|failure| format!("{name} tenure {at}: {failure}"))?;
            if printing() {
                println!(
                    "OUTSIDE roll-flood case={name} pace={} flush_ns={} round_trip={} covers={:?} cap_us={:?} \
                     region={} tenure={at} {}",
                    shape.pace,
                    shape.flush_ns,
                    shape.round_trip,
                    shape.covers,
                    shape.deadline_us,
                    region(),
                    seen.row(),
                );
            }
            volume = next;
            let rolled = seen.exit == Some(Exit::Rerun(Rerun::Planned));
            tenures.push(seen);
            if !rolled {
                break;
            }
        }
        Ok(tenures)
    })
}

/// Returns `(admitting, closed, acked)` summed over the tenures. When both `flood_at` and `last_ack_at` are
/// present, `admitting` counts their inclusive interval and `closed` counts the turns before `opened_at` plus the
/// turns after `last_ack_at`.
fn shares(tenures: &[Tenure]) -> (u64, u64, u64) {
    let mut sums = (0, 0, 0);
    for seen in tenures {
        let opened = seen.opened_at.unwrap_or(seen.turns);
        let (admitting, closed) = match (seen.flood_at, seen.last_ack_at) {
            (Some(flood), Some(last)) => (last + 1 - flood, opened + seen.turns - last),
            _ => (0, seen.turns),
        };
        sums = (sums.0 + admitting, sums.1 + closed, sums.2 + seen.acked);
    }
    sums
}

fn cases() -> Vec<(String, Shape)> {
    let mut cases = Vec::new();
    for round_trip in [0, 1, 2, 4, 5, 8, 16] {
        for (name, pace) in [("x1", 167), ("x10", 17), ("x100", 2), ("max", 0)] {
            let shape = Shape::plain(6, pace, round_trip);
            cases.push((format!("plain-{name}"), shape));
        }
    }
    for flush_ns in [1_000_000, 10_000_000, 100_000_000] {
        for (name, pace) in [("x10", 17), ("x100", 2), ("max", 0)] {
            let shape = Shape {
                flush_ns,
                ..Shape::plain(6, pace, 4)
            };
            cases.push((format!("flush-{name}"), shape));
        }
    }
    for round_trip in [0, 1, 2, 4, 5, 8, 16] {
        for (name, covers) in [("start", (64, From::Start)), ("due", (64, From::Due))] {
            for (pace_name, pace) in [("x10", 17), ("max", 0)] {
                let shape = Shape {
                    covers,
                    ..Shape::plain(6, pace, round_trip)
                };
                cases.push((format!("covers-{name}-{pace_name}"), shape));
            }
        }
    }
    for round_trip in [4, 5] {
        for deadline_us in [
            8_000, 6_000, 5_500, 5_000, 4_500, 4_000, 3_500, 3_000, 2_500, 2_000, 1_500, 1_200,
            1_000, 900, 800, 700, 600, 500, 400, 100,
        ] {
            for (name, covers) in [("plain", (0, From::Start)), ("covers", (64, From::Start))] {
                let shape = Shape {
                    covers,
                    deadline_us: Some(deadline_us),
                    ..Shape::plain(6, 0, round_trip)
                };
                cases.push((format!("cap-{name}"), shape));
            }
        }
    }
    for round_trip in [8, 16] {
        for deadline_us in [
            20_000, 12_000, 10_000, 9_000, 8_000, 7_000, 6_000, 5_000, 4_000, 2_000, 1_900, 1_800,
            1_700, 1_200, 1_100, 1_000, 900,
        ] {
            let shape = Shape {
                deadline_us: Some(deadline_us),
                ..Shape::plain(6, 0, round_trip)
            };
            cases.push(("cap-plain".to_owned(), shape));
        }
    }
    for deadline_us in [8_000, 3_000] {
        let shape = Shape {
            deadline_us: Some(deadline_us),
            ..Shape::plain(6, 167, 4)
        };
        cases.push(("cap-x1".to_owned(), shape));
    }
    cases
}

#[test]
fn outside_flood_chains_tenures_through_their_rolls() {
    if !printing() {
        return;
    }
    for (name, shape) in cases() {
        match chained(&name, shape) {
            Ok(tenures) => {
                let (admitting, closed, acked) = shares(&tenures);
                let rolled = (tenures.iter())
                    .filter(|seen| seen.exit == Some(Exit::Rerun(Rerun::Planned)))
                    .count();
                let sum = |of: fn(&Tenure) -> u64| tenures.iter().map(of).sum::<u64>();
                println!(
                    "OUTSIDE roll-flood-chain case={name} pace={} flush_ns={} round_trip={} covers={:?} cap_us={:?} \
                     tenures={} rolled={rolled} admitting={admitting} closed={closed} acked={acked} share={:.3} \
                     acked_a_turn={:.4} captures={} roll_starts={} turns={}",
                    shape.pace,
                    shape.flush_ns,
                    shape.round_trip,
                    shape.covers,
                    shape.deadline_us,
                    tenures.len(),
                    admitting as f64 / (admitting + closed).max(1) as f64,
                    acked as f64 / (admitting + closed).max(1) as f64,
                    sum(|seen| seen.captures),
                    sum(|seen| u64::from(seen.roll_starts)),
                    sum(|seen| seen.turns),
                );
            }
            Err(failure) => println!("OUTSIDE roll-flood-chain case={name} FAILED {failure}"),
        }
    }
}

fn planned(seen: &Tenure) -> bool {
    seen.exit == Some(Exit::Rerun(Rerun::Planned))
}

/// The flood sends 64 wire INVALIDATEs per turn with a four-turn lane round trip. Each of the six tenures spends
/// its full block budget, starts one roll, and serves hits in every drain stage. Any recorded refusal is for a
/// fill or invalidate with cause `History` or `Closed`.
#[test]
fn a_flooded_chain_rolls_each_tenure_once_and_keeps_every_acknowledged_mutation() {
    let shape = Shape {
        covers: (64, From::Start),
        ..Shape::plain(6, 0, 4)
    };
    let tenures = chained("kept", shape).unwrap_or_else(|failure| panic!("{failure}"));
    assert_eq!(tenures.len(), 6);
    let typed = [
        "fill:History",
        "fill:Closed",
        "invalidate:History",
        "invalidate:Closed",
    ];
    for (at, seen) in tenures.iter().enumerate() {
        let row = seen.row();
        assert!(planned(seen), "tenure {at}: {row}");
        assert_eq!((seen.roll_starts, seen.resumed), (1, None), "{row}");
        assert_eq!(seen.attempts, (5 + at as u32, 5 + at as u32), "{row}");
        assert_eq!(seen.blocks, region(), "{row}");
        assert!(seen.acked >= region() && seen.covers_acked > 0, "{row}");
        assert!(seen.hits.iter().all(|&hits| hits > 0), "{row}");
        assert!(seen.other_gets.is_empty(), "{row}");
        assert!(
            (seen.refused.keys()).all(|cause| typed.contains(&cause.as_str())),
            "{row}"
        );
    }
}

/// With a four-turn lane round trip, each tenure after the first starts one roll and records one capture under the
/// 40-turn cap. Under the 30-turn cap each such tenure starts four rolls and records three captures, whose three
/// checkpoints share one cut.
#[test]
fn a_roll_cap_under_the_rolls_length_spends_each_free_slot_on_one_cut() {
    let capped = |cap_us| Shape {
        deadline_us: Some(cap_us),
        ..Shape::plain(4, 0, 4)
    };
    let wide = chained("wide", capped(4_000)).unwrap_or_else(|failure| panic!("{failure}"));
    let short = chained("short", capped(3_000)).unwrap_or_else(|failure| panic!("{failure}"));
    assert_eq!((wide.len(), short.len()), (4, 4));
    for seen in &wide[1..] {
        let counts = (seen.roll_starts, seen.captures, seen.named, seen.cuts);
        assert_eq!(
            (counts, seen.resumed),
            ((1, 1, 1, 1), None),
            "{}",
            seen.row()
        );
    }
    for seen in &short[1..] {
        let row = seen.row();
        assert!(planned(seen), "{row}");
        let counts = (seen.roll_starts, seen.captures, seen.named, seen.cuts);
        assert_eq!(counts, (4, 3, 3, 1), "{row}");
        assert_eq!(
            seen.resumed,
            Some(crate::failover::report::Resume::Deadline),
            "{row}"
        );
    }
    let (closed_wide, closed_short) = (shares(&wide[1..]).1, shares(&short[1..]).1);
    assert!(
        closed_short > 3 * closed_wide,
        "turns closed to mutations: {closed_short} under the 30-turn cap, {closed_wide} under the 40-turn cap"
    );
}

/// With a four-turn lane round trip and a 6-turn cap, the tenure stays at its bound until the test stops it. Under
/// a 7-turn cap the tenure exits by its roll.
#[test]
fn a_roll_cap_two_turns_above_the_certifys_round_trip_leaves_the_tenure_at_its_bound() {
    let capped = |cap_us| Shape {
        deadline_us: Some(cap_us),
        limit: 4_000,
        ..Shape::plain(1, 0, 4)
    };
    let held = chained("held", capped(600)).unwrap_or_else(|failure| panic!("{failure}"));
    let seen = &held[0];
    let row = seen.row();
    assert_eq!(seen.exit, Some(Exit::Stopped), "{row}");
    assert_eq!(seen.turns, 4_001, "{row}");
    assert!(seen.roll_starts > 100, "{row}");
    assert_eq!(
        seen.resumed,
        Some(crate::failover::report::Resume::Deadline),
        "{row}"
    );
    assert_eq!((seen.attempts, seen.blocks), ((5, 5), region()), "{row}");
    assert!(seen.last_ack_at < seen.rolling_at, "{row}");
    assert!(seen.hits[0] > 500 && seen.other_gets.is_empty(), "{row}");
    for cause in ["fill:History", "invalidate:History"] {
        assert!(
            seen.refused.get(cause).is_some_and(|&count| count > 500),
            "{cause}: {row}"
        );
    }
    let left = chained("left", capped(700)).unwrap_or_else(|failure| panic!("{failure}"));
    assert!(planned(&left[0]), "{}", left[0].row());
}

/// With a five-turn lane round trip and a 50-turn cap, each tenure starts one roll. Beside 64 wire INVALIDATEs per
/// turn, each tenure after the first starts two rolls, reports `Resume::Deadline`, and records two captures over
/// one cut.
#[test]
fn wire_invalidates_lengthen_a_roll_past_a_cap_the_roll_alone_meets() {
    let alone = Shape {
        deadline_us: Some(5_000),
        ..Shape::plain(4, 0, 5)
    };
    let beside = Shape {
        covers: (64, From::Start),
        ..alone
    };
    let alone = chained("alone", alone).unwrap_or_else(|failure| panic!("{failure}"));
    let beside = chained("beside", beside).unwrap_or_else(|failure| panic!("{failure}"));
    assert_eq!((alone.len(), beside.len()), (4, 4));
    for seen in &alone {
        assert_eq!(
            (seen.roll_starts, seen.resumed),
            (1, None),
            "{}",
            seen.row()
        );
    }
    for seen in &beside[1..] {
        let row = seen.row();
        assert!(planned(seen), "{row}");
        let counts = (seen.roll_starts, seen.captures, seen.named, seen.cuts);
        assert_eq!(counts, (2, 2, 2, 1), "{row}");
        assert_eq!(
            seen.resumed,
            Some(crate::failover::report::Resume::Deadline),
            "{row}"
        );
    }
}
