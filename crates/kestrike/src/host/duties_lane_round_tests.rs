use std::collections::VecDeque;

use super::super::Periods;
use super::super::cover_tests::{key_on, pages};
use super::*;
use crate::host::serve::loop_tests::ROUND_CAP;
use crate::storage::gate_fixture::{bounds_of, limits};
use crate::storage::store::sim::{Asked, Asking};
use crate::storage::store::{Ask, Pace};
use crate::storage::warm_sim::on_case_threads;

/// `span` gives each lane job this many rounds of the stage, then moves the stage's clock to the job's landing.
const WORK: u64 = 30;
const VIEW_PERIOD_US: u64 = 50_000;
const BRISK_US: u64 = 4_000;
const SECOND_US: u64 = 1_000_000;
/// The keys of a page that the INVALIDATEs of `span` take in turn, each time under a wider interval. A page that took
/// a new key each time would saturate, and a saturated page refuses every FILL of its keys.
const REWRITTEN: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    View,
    Listing,
    Write,
}

/// `span_us` starts at the first listing that uses the cell's timings.
#[derive(Debug, Clone, Copy)]
struct Lengths {
    listing_us: u64,
    store_us: u64,
    period_us: u64,
    span_us: u64,
    waiting: bool,
    rests: bool,
}

impl Lengths {
    fn length(&self, kind: Kind) -> u64 {
        match kind {
            Kind::Listing => self.listing_us,
            Kind::View | Kind::Write => self.store_us,
        }
    }

    /// `round_us` takes the larger of two bounds: a listing, a store job and their queued views; or one listing
    /// period plus a listing and its queued view.
    fn round_us(&self) -> u64 {
        let floor = WORK * ROUND_US;
        let listing = self.listing_us.max(floor) + self.store_us.max(floor);
        let round = listing + 2 * self.store_us.max(floor) + 4 * ROUND_US;
        round.max(self.period_us + listing)
    }

    fn need_us(&self) -> u64 {
        4 * self.store_us.max(WORK * ROUND_US)
    }

    fn rounds(&self) -> u64 {
        self.span_us / self.round_us()
    }
}

#[derive(Debug, Default)]
struct Seen {
    views: u64,
    listings: u64,
    writes: u64,
    late: u64,
    needs: u64,
    need_us: u64,
    steps: u64,
    committed: u64,
    certified: u64,
    held: u64,
    acknowledged: u64,
    fills: u32,
    fills_behind: u32,
    refused: usize,
    passes: u64,
    asks: Vec<((Ask, Pace), u64)>,
    exit: Option<Exit>,
}

type TimedDuties<'w> = Duties<'w, Asking, MemLog, TestPlatform>;

fn timed_duties<'w>(
    stage: &Stage<'w>,
    store: Asking,
    plane: Listing,
    period_us: u64,
) -> TimedDuties<'w> {
    let client = Client::open(store, MemLog::default()).unwrap();
    let periods = Periods::new(
        &bounds_of(limits()),
        VIEW_PERIOD_US,
        period_us,
        (5_000, 6_000),
    );
    let duties = Duties::new(
        (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        Lane::inline(client, stage.storage),
        records(),
        Some(Plane(Box::new(plane))),
        wide(),
        periods.unwrap(),
    );
    duties
        .capturing(policy_every(1_000_000_000), EngineBudget::unlimited())
        .unwrap()
}

fn passes(duties: &TimedDuties<'_>) -> u64 {
    (duties.capture.as_ref()).map_or(0, |capture| capture.published)
}

fn certified_end(storage: &Storage<TestPlatform>) -> u64 {
    storage
        .with_suffix(|log| log.recorded().certified)
        .unwrap_or(0)
}

fn tally(asks: &[Asked]) -> Vec<((Ask, Pace), u64)> {
    let mut counts = Vec::<((Ask, Pace), u64)>::new();
    for &(_, ask, pace) in asks {
        match counts.iter_mut().find(|(kind, _)| *kind == (ask, pace)) {
            Some((_, count)) => *count += 1,
            None => counts.push(((ask, pace), 1)),
        }
    }
    counts
}

fn span(lengths: Lengths) -> Seen {
    let _reserve = plan_reserve_in_small();
    let marks = lengths.rests.then_some((22, 4, 16));
    crate::storage::warm_sim::MARKS.with(|cell| cell.set(marks));
    ROUND_CAP.with(|cap| cap.set(u64::MAX));
    let seen = staged_over(warm_volume_certified(0), |mut stage| {
        let plane = Listing::new(&Events::default());
        let asking = Asking::over(&stage.store);
        let mut duties = timed_duties(&stage, asking.clone(), plane.clone(), lengths.period_us);
        duties.lane.inline_mut().defer();
        let storage = stage.storage;
        let jump = Cell::new(None::<u64>);
        let mut churn = Churn::new();
        let mut queue = VecDeque::<Kind>::new();
        let (mut until, mut since) = (None::<u64>, 0_u64);
        let mut listed_until = None::<u64>;
        let (mut slow, mut from, mut switched) = (false, None::<u64>, 0_u64);
        let mut base = (0_u64, 0_u64, 0_u32, 0_usize, 0_usize);
        let (mut needed, mut keys, mut warm) = (None::<u64>, 0_usize, 0_u64);
        let mut seen = Seen::default();
        let mut stepped = None::<u32>;
        let (served, _) = stage.serve_until(
            |rounds, turn, _| {
                if let Some(at) = jump.take() {
                    let ahead = at.saturating_sub(turn * ROUND_US);
                    rounds.skip.set(rounds.skip.get().max(ahead));
                }
            },
            |owner, now| {
                let length = |slow: bool, kind: Kind| match slow {
                    true => lengths.length(kind),
                    false => BRISK_US,
                };
                if until.is_some_and(|until| now >= until) {
                    assert!(duties.lane.inline_mut().release_deferred());
                    queue.pop_front();
                    until = queue.front().map(|&kind| now + length(slow, kind));
                    since = 0;
                }
                if listed_until.is_some_and(|until| now >= until) {
                    assert!(duties.lane.inline_mut().release_listing());
                    listed_until = None;
                }
                let need = duties.open == Open::Opened && duties.asked(now);
                let (views, stepping) = (duties.views, duties.stepping);
                let queued = duties.lane.inline_mut().deferred_len();
                let exit = duties.turn(owner, now);
                let grew = duties.lane.inline_mut().deferred_len() - queued;
                assert!(grew <= 1, "a turn of these tenures submits one job");
                let lists = listed_until.is_none() && duties.lane.inline_mut().lists();
                if lists {
                    listed_until = Some(now + length(slow, Kind::Listing));
                }
                let kind = match duties.views > views {
                    _ if grew == 0 => None,
                    true => Some(Kind::View),
                    false => Some(Kind::Write),
                };
                if let Some(kind) = kind {
                    queue.push_back(kind);
                    if until.is_none() {
                        until = Some(now + length(slow, kind));
                        since = 0;
                    }
                }
                if slow && from.is_none() && lists {
                    from = Some(now);
                    base = (
                        certified_end(storage),
                        passes(&duties),
                        churn.published,
                        churn.refused.len(),
                        asking.asks.borrow().len(),
                    );
                }
                if from.is_some() {
                    seen.needs += u64::from(need);
                    seen.listings += u64::from(lists);
                    let late = duties.plane.is_some() && !duties.dropping;
                    seen.late += u64::from(late && now >= duties.listing_at);
                    seen.views += u64::from(kind == Some(Kind::View));
                    seen.writes += u64::from(kind == Some(Kind::Write));
                    if need && !stepping {
                        let asked = *needed.get_or_insert(now);
                        seen.need_us = seen.need_us.max(now - asked);
                    }
                    if duties.stepping {
                        needed = None;
                    }
                    if stepping && !duties.stepping {
                        seen.steps += 1;
                        seen.committed += u64::from(duties.step_refusal.is_none());
                        if duties.step_refusal.is_none() {
                            stepped.get_or_insert(churn.published);
                        }
                    }
                    seen.acknowledged += duties.acknowledged().len() as u64;
                }
                warm += u64::from(stepping && !duties.stepping);
                if duties.open == Open::Opened {
                    churn.step(owner, storage, now);
                    if owner.held_invalidations() == 0 {
                        let count = pages(owner);
                        let each = usize::from(count.get());
                        let page = u16::try_from(keys % each).unwrap();
                        let (nth, high) = (keys / each % REWRITTEN, keys / each / REWRITTEN);
                        let key = key_on(page, count, nth);
                        let interval =
                            Interval::new(CacheVersion(3), CacheVersion(5 + high as u64));
                        let interval = interval.unwrap();
                        let mut budget = WorkBudget::new(1024);
                        if (owner.invalidate_interval(&key, interval, 2, &mut budget)).is_ok() {
                            keys += 1;
                            seen.held += u64::from(from.is_some());
                        }
                    }
                }
                if !slow && warm >= 2 && plane.calls() >= 1 && queue.is_empty() {
                    slow = true;
                    switched = now;
                    storage.fills_wait(lengths.waiting);
                    if lengths.rests {
                        let rest = crate::storage::Rest { units: 0, slots: 2 };
                        storage
                            .rest_until_certified(rest)
                            .expect("the marks hold the rest");
                    }
                    asking.every.set(Some(Arm::Takes {
                        us: lengths.store_us,
                    }));
                }
                since += 1;
                let next = [until, listed_until].into_iter().flatten().min();
                if since >= WORK && until.is_some() && next > Some(now + ROUND_US) {
                    jump.set(next);
                }
                // The stage's teardown waits for the journal's last block with no bound, and the block waits for the
                // completion of a pass's unit command, which no duty takes behind the stop.
                let writes = (duties.capture.as_ref())
                    .is_some_and(|capture| matches!(capture.pass, Pass::Writing { .. }));
                let spanned = now >= from.unwrap_or(switched) + lengths.span_us;
                let ended = slow && spanned && !writes;
                exit.or(ended.then_some(Exit::Stopped))
            },
        );
        seen.certified = certified_end(storage) - base.0;
        seen.passes = passes(&duties) - base.1;
        seen.fills = churn.published - base.2;
        seen.fills_behind = churn.published - stepped.unwrap_or(churn.published);
        seen.refused = churn.refused.len() - base.3;
        seen.asks = tally(&asking.asks.borrow()[base.4..]);
        seen.exit = Some(served.exit);
        seen
    });
    crate::storage::warm_sim::MARKS.with(|cell| cell.set(None));
    seen
}

fn each_duty_ran(lengths: Lengths) -> Seen {
    let seen = span(lengths);
    let rounds = lengths.rounds();
    assert_eq!(seen.exit, Some(Exit::Stopped), "{lengths:?} {seen:?}");
    assert!(
        seen.listings + 1 >= rounds && seen.late == 0,
        "a due listing goes out on its turn: {lengths:?} {seen:?}"
    );
    assert!(
        seen.writes + 1 >= seen.listings.min(rounds),
        "a shard-record or page job goes between two listings: {lengths:?} {seen:?}"
    );
    assert!(
        seen.need_us <= lengths.need_us(),
        "a step due by need waits for the lane's store calls alone: {lengths:?} {seen:?}"
    );
    assert!(
        seen.committed * 3 >= rounds && seen.acknowledged * 3 >= rounds,
        "the step and the page writes each have a third of the rounds: {lengths:?} {seen:?}"
    );
    assert!(
        seen.passes >= 1 && seen.fills_behind >= 1,
        "a pass publishes and FILLs publish behind a committed step: {lengths:?} {seen:?}"
    );
    seen
}

/// The rounds that `cell` runs. A listing that waits for the lane, a step by need that waits for its period and a pass that
/// waits for the pages each end a case within them.
const ROUNDS: u64 = 4;

fn cell(listing_us: u64, store_us: u64, waiting: bool) -> Lengths {
    let mut lengths = Lengths {
        listing_us,
        store_us,
        period_us: SECOND_US,
        span_us: 0,
        waiting,
        rests: false,
    };
    lengths.span_us = ROUNDS * lengths.round_us();
    lengths
}

/// The test pairs each listing duration (1, 5, or 10 s) with each store-job duration (4, 50, or 900 ms) at a 1 s
/// listing period.
#[test]
fn each_duty_of_the_lane_has_its_turn_beside_a_listing_that_lasts_its_period_or_longer() {
    let listings = [SECOND_US, 5 * SECOND_US, 10 * SECOND_US];
    let stores = [BRISK_US, 50_000, 900_000];
    on_case_threads(listings.len() * stores.len(), |at| {
        each_duty_ran(cell(listings[at / 3], stores[at % 3], false));
    });
}

#[test]
fn a_step_due_by_need_waits_for_the_store_calls_ahead_of_it_and_for_no_listing() {
    let stores = [BRISK_US, 900_000];
    on_case_threads(stores.len(), |at| {
        let store_us = stores[at];
        let waiting = cell(SECOND_US, store_us, true);
        let rests = Lengths {
            waiting: false,
            rests: true,
            ..waiting
        };
        for lengths in [waiting, rests] {
            let seen = each_duty_ran(lengths);
            assert!(
                seen.needs >= lengths.rounds(),
                "the storage asks for a certified end in each round: {lengths:?} {seen:?}"
            );
        }
    });
}

/// The first write outlasts the short deadline and costs one step.
#[test]
fn an_hour_of_calls_of_500_ms_costs_one_step_and_certifies_with_one_ask_a_write() {
    let seen = each_duty_ran(Lengths {
        span_us: 3_600 * SECOND_US,
        ..cell(500_000, 500_000, false)
    });
    assert_eq!(seen.steps, seen.committed + 1, "{seen:?}");
    let [lost, second, (full, writes)] = seen.asks[..] else {
        panic!("three kinds of ask: {seen:?}");
    };
    assert_eq!(
        (lost, second, full),
        (
            ((Ask::Short, Pace::Silent), 1),
            ((Ask::Rest, Pace::Slow), 1),
            (Ask::Full, Pace::Slow)
        ),
        "{seen:?}"
    );
    assert!(writes >= 1 && seen.certified >= 1, "{seen:?}");
}
