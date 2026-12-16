//! A mutation flood on one serving tenure's suffix: each key takes a FILL and then an INVALIDATE.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::num::NonZeroU64;
use std::sync::atomic::Ordering;

use super::capture::nanos;
use super::capture_tests::{CaptureDuties, policy_every, published};
use super::step_tests::{NEVER, STEP_US, fill, wide};
use super::tests::{Filling, periods, records};
use super::{Duties, Open};
use crate::host::lane::Lane;
use crate::host::serve::loop_tests::Stage;
use crate::host::serve::loop_tests::{Rounds, TestOwner, staged_over};
use crate::host::serve::tests::{content, warm_volume_certified};
use crate::host::{Exit, HostGate};
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::checkpoint::{SuffixBounds, SuffixLimits};
use crate::storage::owner_fixture::set_clock;
use crate::storage::store::Client;
use crate::storage::store::sim::MemLog;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{object_key, region};
use crate::storage::{EngineBudget, Storage, WorkBudget};

const FIXTURE_FLUSH_NS: u64 = 1;

/// The stage's serve loop panics on a tenure that still serves near 20,000 turns, so each run stops itself at this turn.
const LIMIT: u64 = 19_000;

fn duties_flushing<'w>(stage: &Stage<'w>, flush_ns: u64) -> CaptureDuties<'w> {
    let limits = SuffixLimits {
        flush_ns,
        ..wide().limits
    };
    let bounds = SuffixBounds { limits, ..wide() };
    let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
    let gates = (
        &HostGate::qualified(),
        crate::failover::reconcile::StandbyGate::qualified(),
    );
    let step = NonZeroU64::new(STEP_US).unwrap();
    let lane = Lane::inline(client, stage.storage);
    let duties = Duties::new(
        gates,
        lane,
        records(),
        None,
        bounds,
        periods().with_step(step),
    );
    (duties.capturing(policy_every(NEVER), EngineBudget::unlimited())).unwrap()
}

#[derive(Default)]
struct Flood<'w> {
    key: u8,
    filling: Filling<'w>,
    started: u64,
    pairs: u64,
    refusing: u32,
    refused: BTreeMap<String, u64>,
    /// While set, each step runs one certification call and one slot service call, which return retired slots.
    reclaiming: bool,
}

impl<'w> Flood<'w> {
    fn next(&mut self) {
        self.key = if self.key >= 60 { 11 } else { self.key + 1 };
    }

    fn noted(&mut self, place: &str, error: &dyn std::fmt::Debug, probe: &dyn std::fmt::Debug) {
        let cause = format!("{place}:{error:?}:{probe:?}");
        *self.refused.entry(cause).or_default() += 1;
        self.refusing += 1;
    }

    fn step(
        &mut self,
        owner: &mut TestOwner<'w>,
        storage: &'w Storage<TestPlatform>,
        (now, admitted): (u64, bool),
    ) {
        set_clock(storage, &[Some(nanos(now))]);
        for shard in 0..2 {
            let mut budget = WorkBudget::new(1 << 12);
            let _ = storage.service_fills(crate::index::ShardIndex(shard), 2, &mut budget);
        }
        if self.reclaiming {
            let _ = storage.certify(&mut WorkBudget::new(1 << 20));
            let _ = storage.service(&mut WorkBudget::new(1 << 20));
        }
        if self.filling.is_none() {
            if !admitted {
                return;
            }
            self.started += 1;
        }
        let payload = content(self.key, self.key);
        match fill(owner, storage, &mut self.filling, (self.key, &payload)) {
            None if self.filling.is_none() => {
                self.noted("begin", &"refused", &"unread");
                self.next();
            }
            None => {}
            Some(Ok(())) => {
                let mut budget = WorkBudget::new(1 << 20);
                match owner.invalidate(&object_key(self.key), 4, &mut budget) {
                    Ok(_) => (self.pairs, self.refusing) = (self.pairs + 1, 0),
                    Err(refused) => {
                        let probe = storage.probe_append(nanos(now));
                        self.noted("invalidate", &refused, &probe);
                    }
                }
                self.next();
            }
            Some(Err(refused)) => {
                let probe = storage.probe_append(nanos(now));
                self.noted("fill", &refused, &probe);
                self.next();
            }
        }
    }
}

#[derive(Default)]
struct Gets {
    pending: Option<(RequestId, Vec<u8>)>,
    served: u64,
    served_at_bound: u64,
}

impl Gets {
    fn step(&mut self, rounds: &Rounds<'_>, at_bound: bool) {
        let active = rounds.client.borrow().state() == SessionState::Active;
        if active && self.pending.is_none() {
            self.pending = Some((rounds.get(1), Vec::new()));
        }
        if let Some((id, bytes)) = self.pending.as_mut()
            && let Some(outcome) = rounds.fetched(*id, bytes)
        {
            assert_eq!(outcome, Fetched::Complete);
            self.served += 1;
            self.served_at_bound += u64::from(at_bound);
            self.pending = None;
        }
    }
}

#[derive(Debug, Default)]
struct Ran {
    turns: u64,
    pairs: u64,
    started: u64,
    blocks: u64,
    captures: u64,
    first_refusal: Option<u64>,
    roll_due: Option<u64>,
    bound: Option<u64>,
    gets: (u64, u64),
    refused: BTreeMap<String, u64>,
    exit: Option<Exit>,
}

/// `pace` of zero starts a pair as soon as the last one ended; a positive `pace` starts at most one pair each `pace` turns.
fn flooded(name: &str, (pace, flush_ns, reclaiming): (u64, u64, bool), limit: u64) -> Ran {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = duties_flushing(&stage, flush_ns);
        let storage = stage.storage;
        let mut flood = Flood {
            key: 11,
            reclaiming,
            ..Flood::default()
        };
        let mut gets = Gets::default();
        let (ended, at_bound) = (Cell::new(false), Cell::new(false));
        let (mut turn, mut opened_at, mut blocks) = (0u64, None, 0);
        let (mut first_refusal, mut roll_due, mut bound) = (None, None, None);
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                gets.step(rounds, at_bound.get());
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                turn += 1;
                let exit = duties.turn(owner, now);
                if exit.is_some() || duties.open != Open::Opened {
                    return exit;
                }
                let since = turn - *opened_at.get_or_insert(turn);
                let admitted = pace == 0 || flood.started < since / pace + 1;
                flood.step(owner, storage, (now, admitted));
                if !flood.refused.is_empty() {
                    first_refusal.get_or_insert(since);
                }
                if duties.roll_due() {
                    roll_due.get_or_insert(since);
                }
                let (head, start) = storage
                    .with_suffix(|log| (log.head(), log.recorded().start))
                    .unwrap();
                blocks = head - start;
                if blocks == region() && flood.refusing >= 8 {
                    bound.get_or_insert(since);
                }
                at_bound.set(bound.is_some());
                ended.set(bound.is_some_and(|at| since >= at + 2000) || since >= limit);
                exit
            },
        );
        let ran = Ran {
            turns: turn - opened_at.unwrap_or(turn),
            pairs: flood.pairs,
            started: flood.started,
            blocks,
            captures: published(&duties),
            first_refusal,
            roll_due,
            bound,
            gets: (gets.served, gets.served_at_bound),
            refused: flood.refused,
            exit: Some(served.exit),
        };
        println!(
            "FLOOD case=tenure-{name} pace_turns={pace} flush_ns={flush_ns} reclaiming={reclaiming} region_blocks={} turns={} started={} pairs={} blocks={} captures={} first_refusal={:?} roll_due={:?} bound={:?} gets={:?} refused={:?} exit={:?}",
            region(),
            ran.turns,
            ran.started,
            ran.pairs,
            ran.blocks,
            ran.captures,
            ran.first_refusal,
            ran.roll_due,
            ran.bound,
            ran.gets,
            ran.refused,
            ran.exit,
        );
        ran
    })
}

#[test]
fn a_mutation_flood_ends_at_the_tenures_bound_with_typed_refusals_while_hits_are_served() {
    let ran = flooded("flood", (0, FIXTURE_FLUSH_NS, true), LIMIT);
    assert_eq!(ran.exit, Some(Exit::Stopped));
    assert!(ran.bound.is_some(), "{ran:?}");
    assert_eq!(ran.blocks, region());
    assert!(ran.roll_due.is_some(), "{ran:?}");
    assert!(ran.pairs > 0 && ran.gets.1 > 0, "{ran:?}");
    let exhausted = |cause: &&String| cause.ends_with("Some(Err(Exhausted))");
    assert!(ran.refused.keys().any(|cause| exhausted(&cause)), "{ran:?}");
}

/// The fixture's turn is 100 µs, so a pair each 167 turns is the sealed `ebs` 60 fills a second, each with an invalidation.
#[test]
fn outside_flood_paces_pairs_to_the_tenures_bound() {
    if std::env::var_os("OUTSIDE_FLOOD").is_none() {
        return;
    }
    for reclaiming in [true, false] {
        for flush_ns in [FIXTURE_FLUSH_NS, 1_000_000, 10_000_000, 100_000_000] {
            for (name, pace) in [("x1", 167), ("x10", 17), ("x100", 2), ("max", 0)] {
                flooded(name, (pace, flush_ns, reclaiming), LIMIT);
            }
        }
    }
}
