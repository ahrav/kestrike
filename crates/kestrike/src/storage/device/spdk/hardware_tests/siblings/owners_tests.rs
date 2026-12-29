//! Each owner runs the cell's phases on its own simulated device.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::super::cell::ops::Class;
use super::super::cell::owner::Shape;
use super::super::cell::phases::{End, Plan, Ran, Step, gated_pooled};
use super::super::cell::samples::FILE_LIMIT;
use super::super::cell::sim::Sim;
use super::super::cell::tape::Tape;
use super::owners::{Owner, Range, Void, run};
use super::record::{Served, Stated, record};
use crate::storage::CpuSet;
use crate::storage::test_platform::TestPlatform;

pub(super) const GIB: u64 = 1 << 30;
const TAPE: &str = include_str!("../cell/fixtures/tape.jsonl");
const LARGE: usize = 200_000;
const STEP_US: u64 = 250;
const FIRST_US: u64 = 1_000_000_000;

/// This `Scratch` stays apart from the tools crate's checked helper: that helper is test-build code of the
/// tools crate, and this crate has no dependency edge to it.
pub(super) struct Scratch(PathBuf);

impl Scratch {
    pub(super) fn new() -> Self {
        let base = crate::bind::fixture::temp_base();
        Self(crate::scratch::own_dir(&base, "siblings", 0o700))
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn plan() -> Plan {
    let classes = vec![
        Class {
            metadata: 64,
            body: 4096,
        },
        Class {
            metadata: 256,
            body: LARGE,
        },
    ];
    Plan {
        shape: Shape {
            bytes: 64 * 1024 * 1024,
            keys: 8 + 9,
            classes,
            concurrency: 2,
            record: None,
            cpus: None,
        },
        run: "made-run-1".to_owned(),
        population: 8,
        rate: 3,
        steady_s: 2,
        saturation_s: 1,
        restart_span_s: 3,
        refill_cap_s: 60,
        limit_us: u64::MAX,
        samples_limit: FILE_LIMIT,
        fills: None,
        full: false,
    }
}

pub(super) type Phases<'b> = Box<dyn FnOnce(&mut Step) -> Ran + Send + 'b>;

pub(super) struct Bench {
    pub(super) tape: Tape,
    clock: Mutex<Turns>,
    pub(super) dirs: Vec<Scratch>,
}

struct Turns {
    steps: u64,
    seen: Vec<Option<bool>>,
}

struct Away<'c>(&'c Bench, usize);

impl Drop for Away<'_> {
    fn drop(&mut self) {
        self.0.turns().seen[self.1] = None;
    }
}

impl Bench {
    pub(super) fn new(owners: usize) -> Self {
        let turns = Turns {
            steps: 0,
            seen: vec![None; owners],
        };
        Self {
            tape: Tape::parse(TAPE).unwrap(),
            clock: Mutex::new(turns),
            dirs: (0..owners).map(|_| Scratch::new()).collect(),
        }
    }

    fn turns(&self) -> MutexGuard<'_, Turns> {
        self.clock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The clock advances when every participating owner has read it since the last step. If a sibling still
    /// owes a read, the caller releases `turns`, yields, and returns the unchanged time.
    fn now(&self, at: usize) -> u64 {
        let mut turns = self.turns();
        turns.seen[at] = Some(true);
        let stepped = turns.seen.iter().flatten().all(|&seen| seen);
        if stepped {
            turns.steps += 1;
            turns
                .seen
                .iter_mut()
                .flatten()
                .for_each(|seen| *seen = false);
        }
        let now = FIRST_US + STEP_US * turns.steps;
        drop(turns);
        if !stepped {
            std::thread::yield_now();
        }
        now
    }

    pub(super) fn range(&self, at: usize) -> Range {
        Range {
            name: format!("vol-0123456789abcde{}{at}", self.dirs.len()),
            base: at as u64 * GIB,
            length: GIB,
        }
    }

    pub(super) fn phases<'b>(
        &'b self,
        at: usize,
        plan: &'b Plan,
        ahead: impl FnOnce(&mut Sim<'_>) + Send + 'b,
        mut paused: usize,
    ) -> Phases<'b> {
        Box::new(move |step| {
            let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
            let mut sim = Sim::shaped(&arena, &plan.shape);
            ahead(&mut sim);
            let _away = Away(self, at);
            let now = || {
                if let Some(left) = paused.checked_sub(1) {
                    paused = left;
                    std::thread::sleep(Duration::from_micros(50));
                }
                Some(self.now(at))
            };
            let dir = self.dirs[at].path();
            let pooled = (None, End::Saturation, None);
            gated_pooled(&mut sim, dir, plan, &self.tape, now, Some(step), pooled)
        })
    }

    pub(super) fn owner<'b>(&'b self, at: usize, plan: &'b Plan) -> Owner<'b> {
        Owner {
            range: self.range(at),
            processor: None,
            phases: self.phases(at, plan, |_| {}, 0),
        }
    }
}

fn span(ran: &Ran, phase: &str) -> (u64, u64) {
    let spanned = ran.samples.spanned(phase).unwrap();
    (spanned.begin_us, spanned.end_us)
}

const HELD: &str = "an owner began a phase ahead of a sibling's end of the phase before";

fn in_step(rans: &[Ran]) {
    for (before, phase) in [("load", "steady"), ("steady", "saturation")] {
        let ended = rans.iter().map(|ran| span(ran, before).1).max();
        let began = rans.iter().map(|ran| span(ran, phase).0).min();
        assert!(
            began >= ended,
            "{HELD}: {phase} at {began:?}, {before} to {ended:?}"
        );
    }
}

fn staggered(barrier: bool) -> Vec<Ran> {
    let (bench, plan) = (Bench::new(2), plan());
    let late = |_: &mut Sim<'_>| std::thread::sleep(Duration::from_millis(50));
    let slow = Owner {
        phases: bench.phases(1, &plan, late, 400),
        ..bench.owner(1, &plan)
    };
    let owners = [bench.owner(0, &plan), slow];
    if barrier {
        return run(owners.into()).unwrap();
    }
    let alone = |owner: Owner<'_>| run(vec![owner]).unwrap().remove(0);
    owners.map(alone).into()
}

#[test]
fn every_owner_begins_a_phase_behind_the_last_owner_s_end_of_the_phase_before() {
    in_step(&staggered(true));
}

#[test]
#[should_panic(expected = "an owner began a phase ahead of a sibling's end of the phase before")]
fn negative_control_owners_run_apart_begin_their_steady_phase_ahead_of_a_sibling_s_load() {
    in_step(&staggered(false));
}

#[test]
fn one_to_four_owners_give_one_record_whose_sum_is_its_owners() {
    let allowed: Vec<usize> = CpuSet::current().unwrap().cpus().collect();
    for owners in 1..=4usize {
        let (bench, plan) = (Bench::new(owners), plan());
        let cpu = |at: usize| allowed[at % allowed.len()];
        let owner = |at: usize| {
            let pinned = move |_: &mut Sim<'_>| {
                let on: Vec<usize> = CpuSet::current().unwrap().cpus().collect();
                assert_eq!(on, [cpu(at)]);
            };
            Owner {
                range: bench.range(at),
                processor: Some(cpu(at)),
                phases: bench.phases(at, &plan, pinned, 0),
            }
        };
        let rans = run((0..owners).map(owner).collect()).unwrap();
        assert_eq!(rans.len(), owners);
        in_step(&rans);
        let served = |(at, ran): (usize, Ran)| Served::of(bench.range(at), Some(cpu(at)), ran);
        let served: Vec<Served> = rans.into_iter().enumerate().map(served).collect();
        let stated: Stated = super::record_tests::stated();
        let record = record(&stated, &served, [100_000; 2]).unwrap();
        let ranges = record["owners"].as_array().unwrap();
        assert_eq!(ranges.len(), owners);
        assert_eq!(ranges[owners - 1]["base"], (owners as u64 - 1) * GIB);
        assert_eq!(ranges[owners - 1]["processor"], cpu(owners - 1));
        for phase in record["phases"].as_array().unwrap() {
            let parts = phase["owners"].as_array().unwrap();
            assert_eq!(parts.len(), owners, "{phase}");
            for member in ["count", "per_second"] {
                let read = |part: &serde_json::Value| part["hits"][member].as_u64().unwrap();
                let each: u64 = parts.iter().map(read).sum();
                let sum = read(&phase["sum"]);
                assert!(
                    each > 0 && sum >= each && sum - each < owners as u64,
                    "{phase}"
                );
            }
            let thread = |part: &serde_json::Value| part["thread_ns"].as_u64().unwrap();
            let each: u64 = parts.iter().map(thread).sum();
            assert_eq!(thread(&phase["sum"]), each, "{phase}");
        }
    }
}
