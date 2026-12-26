use std::cell::RefCell;

use super::*;
use crate::failover::evidence::Registrant;
use crate::failover::serving::State;
use crate::storage::DeviceStatus;
use crate::storage::gate_fixture::{Control, Reserving, arena_with, attach_reserving, foreign};
use crate::storage::owner_fixture::{Fault, heap_storage_on};

const SEEDS: [u64; 20] = [
    0x5EED, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19,
];

const AT_CLOSE: usize = usize::MAX;

const AFTER: usize = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plant {
    None,
    Holder,
    Registrant,
    Silent,
    Jump,
    Failed(usize),
    Held(usize),
    SlowHolder(usize),
    SlowRegistrant(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum First {
    None,
    Interrupted,
    Receipt,
    Timed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hold {
    None,
    ToTheWithdrawal,
    ToTheClose,
}

#[derive(Clone, Default)]
struct Tape {
    bytes: Rc<RefCell<Vec<u8>>>,
    shut: Rc<Cell<bool>>,
}

impl Write for Tape {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.shut.get() {
            return Err(std::io::Error::from_raw_os_error(libc::ENOSPC));
        }
        self.bytes.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Tape {
    fn lifecycle(&self) -> String {
        let text = String::from_utf8(self.bytes.borrow().clone()).unwrap();
        let line = text.lines().rev().find(|line| line.contains("lifecycle"));
        line.unwrap_or("").to_owned()
    }
}

struct Jumping(Rc<Cell<u64>>);

impl crate::storage::ServingClock for Jumping {
    fn now_us(&self) -> Option<u64> {
        let now = self.0.get();
        self.0.set(now + RATE.get());
        Some(now)
    }
}

type Held<'s, 'a> = Soak<'s, 'a, TestPlatform, Reserving, Tape>;

#[derive(Debug, Clone, Default)]
struct Seen {
    steps: usize,
    first_serving: Option<usize>,
    trace: String,
    served: bool,
    at_loop: Option<SoakFailure>,
    withdrawal: String,
    outcome: String,
    taken: usize,
    reads: usize,
    publications: usize,
    medium: usize,
    reports: usize,
    planted: bool,
    delivered: bool,
    named: Option<SoakFailure>,
    replaced: Option<SoakFailure>,
    drained: bool,
    line: String,
}

fn act(failure: Option<SoakFailure>) -> &'static str {
    let Some(failure) = failure else {
        return "pass";
    };
    let text = failure.remedy(Reach::Shared);
    if text.starts_with("keep the receipt, the file of its name with .partial behind it") {
        "keep"
    } else if text.starts_with("this run proves nothing about the volume")
        || text.starts_with("this run is no verdict on the volume")
    {
        "again"
    } else {
        "step"
    }
}

fn letter(state: State) -> char {
    match state {
        State::PreBoundary => 'P',
        State::Recovering => 'R',
        State::Serving => 'S',
        State::Withdrawn => 'W',
        State::Closed => 'C',
    }
}

fn squeezed(trace: &[char]) -> String {
    let mut out = String::new();
    let mut at = 0;
    while at < trace.len() {
        let run = trace[at..].iter().take_while(|&&c| c == trace[at]).count();
        out.push_str(&format!("{}{run} ", trace[at]));
        at += run;
    }
    out.trim_end().to_owned()
}

fn tokens(control: &SimControl) -> Vec<CommandToken> {
    let mut all = crate::storage::owner_fixture::write_tokens(control);
    all.extend(crate::storage::owner_fixture::read_tokens(control));
    all
}

struct Scene<'s, 'a> {
    soak: Held<'s, 'a>,
    control: SimControl,
    registry: Control,
    clock: Rc<Cell<u64>>,
    tape: Tape,
    known: Vec<CommandToken>,
    seen: Seen,
    trace: Vec<char>,
}

fn scene<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    seed: u64,
    standby: bool,
) -> Scene<'s, 'a> {
    let authority = match standby {
        true => crate::storage::ServingAuthority::fixture_standby(),
        false => crate::storage::ServingAuthority::fixture(),
    };
    let (mut volume, control, registry) = attach_reserving(storage, arena, authority);
    let clock = Rc::new(Cell::new(0));
    volume.set_serving_clock(Box::new(Jumping(Rc::clone(&clock))));
    let reader = storage.register().unwrap();
    let tape = Tape::default();
    let patience = PATIENCE.get().unwrap_or(CONFIG.patience);
    let config = SoakConfig {
        seed,
        patience,
        ..CONFIG
    };
    let mut soak = Soak::new(storage, volume, reader, config, tape.clone());
    soak.device = Some(control.clone());
    soak.clock = Some(super::stepped::Stepped::by(NOW, 1_000));
    Scene {
        soak,
        control,
        registry,
        clock,
        tape,
        known: Vec::new(),
        seen: Seen::default(),
        trace: Vec::new(),
    }
}

impl Scene<'_, '_> {
    fn plant(&mut self, plant: Plant) {
        match plant {
            Plant::None | Plant::Failed(_) | Plant::Held(_) => return,
            Plant::Holder => another_host_holds(&self.registry),
            Plant::Registrant => self.registry.borrow_mut().entries.push(Registrant {
                cntlid: 11,
                holder: false,
                pair: foreign(),
            }),
            Plant::Silent => self.registry.borrow_mut().budget = Some(0),
            Plant::Jump => self.clock.set(self.clock.get() + 3_600_000_000),
            Plant::SlowHolder(answers) => {
                another_host_holds(&self.registry);
                self.registry.borrow_mut().budget = Some(answers);
            }
            Plant::SlowRegistrant(answers) => {
                let mut registry = self.registry.borrow_mut();
                registry.entries.push(Registrant {
                    cntlid: 11,
                    holder: false,
                    pair: foreign(),
                });
                registry.budget = Some(answers);
            }
        }
        self.seen.planted = true;
    }

    fn command(&mut self, plant: Plant) {
        let (at, fault) = match plant {
            Plant::Failed(at) => (at, true),
            Plant::Held(at) => (at, false),
            _ if HOLD_FIRST.get() != Hold::None => (0, false),
            _ => return,
        };
        for token in tokens(&self.control) {
            if self.known.contains(&token) {
                continue;
            }
            self.known.push(token);
            if self.known.len() - 1 != at {
                continue;
            }
            let status = Fault::Status(DeviceStatus::Kernel(-5));
            let taken = match fault {
                true => self.control.try_fault(token, status).is_ok(),
                false => self.control.try_hold(token).is_ok(),
            };
            self.seen.delivered = taken;
            if matches!(plant, Plant::Failed(_) | Plant::Held(_)) {
                self.seen.planted = taken;
            }
        }
    }
}

impl Scene<'_, '_> {
    fn step(&mut self, plant: Plant) {
        let _ = self.soak.step();
        self.command(plant);
        if HOLD_FIRST.get() == Hold::ToTheWithdrawal
            && self.soak.volume.authority_withdrawal().is_some()
        {
            for held in self.control.held() {
                self.control.release(held.token);
            }
        }
        let state = self.soak.volume.authority_state();
        if state == State::Serving && self.seen.first_serving.is_none() {
            self.seen.first_serving = Some(self.seen.steps);
        }
        self.trace.push(letter(state));
        self.seen.steps += 1;
        let taken = self
            .soak
            .filling
            .as_ref()
            .map_or(0, |filling| filling.taken);
        self.seen.taken = self.seen.taken.max(taken);
        self.seen.reads = self.seen.reads.max(self.soak.reads.len());
    }

    fn ended(mut self, first: First, plant: Option<Plant>) -> Seen {
        match first {
            First::None | First::Timed => {}
            First::Interrupted => self.soak.interrupt(),
            First::Receipt => {
                self.tape.shut.set(true);
                self.soak.checkpoint();
            }
        }
        if let Some(plant) = plant {
            self.plant(plant);
        }
        let mut seen = self.seen;
        seen.trace = squeezed(&self.trace);
        seen.served = self.soak.witnesses().served;
        seen.at_loop = self.soak.failure();
        seen.withdrawal = format!("{:?}", self.soak.volume.authority_withdrawal());
        seen.outcome = format!("{:?}", self.soak.volume.metadata_outcome());
        seen.publications = self.soak.published.iter().flatten().count();
        seen.medium = self.registry.borrow().medium;
        seen.reports = self.registry.borrow().reports();
        let (registry, control) = (Rc::clone(&self.registry), self.control.clone());
        AT_QUIESCE.set(Some(Box::new(move || {
            if registry.borrow().budget.is_some() {
                registry.borrow_mut().budget = None;
            }
            for held in control.held() {
                control.release(held.token);
            }
        })));
        let ended = self.soak.close();
        AT_QUIESCE.take();
        seen.named = ended.failure;
        seen.replaced = ended.replaced;
        seen.drained = matches!(ended.closed, Closed::Drained(_));
        let volume = match &ended.closed {
            Closed::Drained(volume) | Closed::Retained(volume) => volume,
        };
        seen.withdrawal = format!("{}/{:?}", seen.withdrawal, volume.authority_withdrawal());
        seen.outcome = format!("{}/{:?}", seen.outcome, volume.metadata_outcome());
        seen.line = self.tape.lifecycle();
        seen
    }
}

fn ground() -> (Storage<TestPlatform>, BufferArena<TestPlatform>) {
    (heap_storage_on(512 << 10, 64 << 10), arena_with(16, 8))
}

fn run(
    seed: u64,
    plant: Plant,
    at: usize,
    first: First,
    standby: bool,
    span: (usize, usize),
) -> Seen {
    let (storage, arena) = ground();
    let mut scene = scene(&storage, &arena, seed, standby);
    let (mut left, after) = span;
    while scene.soak.failure().is_none() && left > 0 {
        if scene.seen.steps == at {
            scene.plant(plant);
            if first != First::None {
                for _ in 0..after {
                    if scene.soak.failure().is_none() {
                        scene.step(plant);
                    }
                }
                break;
            }
            left = left.min(after);
        }
        scene.step(plant);
        left -= 1;
    }
    let late = (at == AT_CLOSE).then_some(plant);
    scene.ended(first, late)
}

fn attempt<T>(run: impl FnOnce() -> T) -> Result<T, String> {
    AT_QUIESCE.take();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
    AT_QUIESCE.take();
    caught.map_err(|panic| {
        let text = panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()));
        text.unwrap_or_else(|| "a panic with no text".to_owned())
    })
}

#[derive(Debug, Default, Clone, Copy)]
struct Sum {
    runs: u32,
    panics: u32,
    planted: u32,
    never_served: u32,
    observed: u32,
    keep: u32,
    again: u32,
    pass: u32,
    step: u32,
    weaker: u32,
    untrue: u32,
}

impl Sum {
    fn add(&mut self, other: Sum) {
        self.runs += other.runs;
        self.panics += other.panics;
        self.planted += other.planted;
        self.never_served += other.never_served;
        self.observed += other.observed;
        self.keep += other.keep;
        self.again += other.again;
        self.pass += other.pass;
        self.step += other.step;
        self.weaker += other.weaker;
        self.untrue += other.untrue;
    }
}

fn seeds() -> Vec<u64> {
    match std::env::var_os("OAR14_SEEDS") {
        Some(_) => SEEDS.to_vec(),
        None => vec![CONFIG.seed],
    }
}

fn quiet(outcome: &str) -> bool {
    ["Bootstrapping", "Open", "Unformatted"].contains(&outcome)
}

fn row(
    leg: &str,
    seed: u64,
    plant: Plant,
    at: usize,
    first: First,
    seen: &Result<Seen, String>,
) -> Sum {
    let mut sum = Sum {
        runs: 1,
        ..Sum::default()
    };
    let seen = match seen {
        Ok(seen) => seen,
        Err(panic) => {
            let text: String = panic.chars().take(160).collect();
            println!(
                "OAR14-PANIC leg={leg} seed={seed} plant={plant:?} at={at} first={first:?} {text}"
            );
            sum.panics = 1;
            return sum;
        }
    };
    let verdict = act(seen.named);
    let withdrawn = seen.withdrawal.split('/').any(|part| part != "None");
    let refused = seen.outcome.split('/').any(|part| !quiet(part));
    let command = matches!(plant, Plant::Failed(_) | Plant::Held(_)) && seen.planted;
    let observed = withdrawn || refused || command;
    let weaker = observed && matches!(verdict, "again" | "pass");
    let never = seen.named == Some(SoakFailure::NeverServing);
    let untrue = never
        && (seen.taken > 0
            || seen.reads > 0
            || seen.publications > 0
            || seen.first_serving.is_some()
            || withdrawn);
    sum.planted = u32::from(seen.planted);
    sum.never_served = u32::from(!seen.served);
    sum.observed = u32::from(observed);
    match verdict {
        "keep" => sum.keep = 1,
        "again" => sum.again = 1,
        "pass" => sum.pass = 1,
        _ => sum.step = 1,
    }
    sum.weaker = u32::from(weaker);
    sum.untrue = u32::from(untrue);
    println!(
        "OAR14-ROW leg={leg} seed={seed} plant={plant:?} at={at} first={first:?} steps={} serving_at={:?} \
         served={} trace=[{}] at_loop={:?} named={:?} act={verdict} replaced={:?} withdrawal={} outcome={} \
         taken={} reads={} pubs={} medium={} reports={} planted={} drained={} weaker={weaker} untrue={untrue}",
        seen.steps,
        seen.first_serving,
        seen.served,
        seen.trace,
        seen.at_loop,
        seen.named,
        seen.replaced,
        seen.withdrawal,
        seen.outcome,
        seen.taken,
        seen.reads,
        seen.publications,
        seen.medium,
        seen.reports,
        seen.planted,
        seen.drained
    );
    if weaker || untrue {
        println!(
            "OAR14-LINE leg={leg} seed={seed} plant={plant:?} at={at} first={first:?} {}",
            seen.line
        );
    }
    sum
}

const NEVER: usize = usize::MAX - 1;

const LONG: (usize, usize) = (600, AFTER);

thread_local! {
    static GAP: Cell<usize> = const { Cell::new(1) };
    static RATE: Cell<u64> = const { Cell::new(1) };
    static PATIENCE: Cell<Option<Duration>> = const { Cell::new(None) };
    static HOLD_FIRST: Cell<Hold> = const { Cell::new(Hold::None) };
}

fn tried(
    leg: &str,
    seed: u64,
    plant: Plant,
    at: usize,
    first: First,
    standby: bool,
    span: (usize, usize),
) -> Sum {
    let span = match first {
        First::None => span,
        _ => (span.0, GAP.get()),
    };
    let seen = attempt(|| run(seed, plant, at, first, standby, span));
    row(leg, seed, plant, at, first, &seen)
}

fn first_serving(seed: u64) -> usize {
    let clean = run(seed, Plant::None, NEVER, First::None, false, LONG);
    clean.first_serving.expect("premise: the clean run serves")
}

#[test]
fn oar14_clean_runs_and_the_step_at_which_each_seed_first_serves() {
    let mut total = Sum::default();
    for seed in seeds() {
        total.add(tried(
            "clean",
            seed,
            Plant::None,
            NEVER,
            First::None,
            false,
            LONG,
        ));
        total.add(tried(
            "clean-standby",
            seed,
            Plant::None,
            NEVER,
            First::None,
            true,
            LONG,
        ));
        for first in [First::Interrupted, First::Receipt] {
            total.add(tried(
                "clean-first",
                seed,
                Plant::None,
                3,
                first,
                false,
                LONG,
            ));
            total.add(tried(
                "clean-standby-first",
                seed,
                Plant::None,
                3,
                first,
                true,
                LONG,
            ));
        }
    }
    println!("OAR14-TOTAL leg=clean {total:?}");
}

const WITHDRAWALS: [Plant; 4] = [Plant::Holder, Plant::Registrant, Plant::Silent, Plant::Jump];

const FIRSTS: [First; 4] = [
    First::None,
    First::Interrupted,
    First::Receipt,
    First::Timed,
];

#[test]
fn oar14_w_a_withdrawal_ahead_of_the_first_serving() {
    let mut total = Sum::default();
    for seed in seeds() {
        let serving = first_serving(seed);
        for plant in WITHDRAWALS {
            let mut sum = Sum::default();
            for at in 0..serving {
                for first in FIRSTS {
                    sum.add(tried("W", seed, plant, at, first, false, LONG));
                }
            }
            for first in FIRSTS {
                let short = (serving.saturating_sub(1), AFTER);
                sum.add(tried("W-close", seed, plant, AT_CLOSE, first, false, short));
                sum.add(tried(
                    "W-standby",
                    seed,
                    plant,
                    AT_CLOSE,
                    first,
                    true,
                    (16, AFTER),
                ));
                sum.add(tried("W-standby-at", seed, plant, 8, first, true, LONG));
            }
            println!("OAR14-SUM leg=W seed={seed} plant={plant:?} serving_at={serving} {sum:?}");
            total.add(sum);
        }
    }
    println!("OAR14-TOTAL leg=W {total:?}");
    assert!(std::env::var_os("OAR14_STRICT").is_none() || total.weaker + total.untrue == 0);
}

#[test]
fn oar14_s_a_withdrawal_at_the_first_serving_and_behind_it() {
    let mut total = Sum::default();
    for seed in seeds() {
        let serving = first_serving(seed);
        for plant in WITHDRAWALS {
            for at in [serving, serving + 1, serving + 2, serving + 64] {
                for first in FIRSTS {
                    total.add(tried("S", seed, plant, at, first, false, LONG));
                }
            }
        }
    }
    println!("OAR14-TOTAL leg=S {total:?}");
    assert!(std::env::var_os("OAR14_STRICT").is_none() || total.weaker + total.untrue == 0);
}

#[test]
fn oar14_d_a_device_command_ahead_of_the_first_serving() {
    let mut total = Sum::default();
    PATIENCE.set(Some(Duration::from_millis(300)));
    for seed in seeds() {
        for at in 0..40 {
            for plant in [Plant::Failed(at), Plant::Held(at)] {
                for first in [First::None, First::Interrupted] {
                    let span = match first {
                        First::None => LONG,
                        _ => (600, 0),
                    };
                    total.add(tried("D", seed, plant, NEVER, first, false, span));
                }
            }
        }
    }
    PATIENCE.set(None);
    println!("OAR14-TOTAL leg=D {total:?}");
}

#[test]
fn oar14_f_the_failures_a_run_that_never_serves_records_by_itself() {
    let mut total = Sum::default();
    for seed in seeds() {
        total.add(tried(
            "F-standby",
            seed,
            Plant::None,
            NEVER,
            First::None,
            true,
            (40_000, AFTER),
        ));
        total.add(tried(
            "F-silent",
            seed,
            Plant::Silent,
            2,
            First::None,
            false,
            (40_000, 40_000),
        ));
    }
    println!("OAR14-TOTAL leg=F {total:?}");
}

const SLOW: [usize; 3] = [2, 10, 100];

const ENDS: [First; 3] = [First::Interrupted, First::Receipt, First::Timed];

fn slow(leg: &str, seed: u64, plant: Plant, at: usize) -> Sum {
    let mut sum = Sum::default();
    for gap in SLOW {
        GAP.set(gap);
        let leg = format!("{leg}-gap{gap}");
        for first in ENDS {
            sum.add(tried(&leg, seed, plant, at, first, false, LONG));
        }
    }
    GAP.set(1);
    sum
}

#[test]
fn oar14_q_a_slow_answer_of_the_gate_that_the_close_collects() {
    let mut total = Sum::default();
    for seed in seeds() {
        for answers in 0..6 {
            for plant in [Plant::SlowHolder(answers), Plant::SlowRegistrant(answers)] {
                let mut sum = slow("Q", seed, plant, 0);
                sum.add(tried("Q-none", seed, plant, 0, First::None, false, LONG));
                println!("OAR14-SUM leg=Q seed={seed} plant={plant:?} {sum:?}");
                total.add(sum);
            }
        }
    }
    println!("OAR14-TOTAL leg=Q {total:?}");
    assert!(std::env::var_os("OAR14_STRICT").is_none() || total.weaker + total.untrue == 0);
}

#[test]
fn oar14_c_the_same_slow_answers_behind_64_served_steps() {
    let mut total = Sum::default();
    for seed in seeds() {
        let at = first_serving(seed) + 64;
        for plant in [Plant::SlowHolder(0), Plant::SlowRegistrant(0)] {
            total.add(slow("C", seed, plant, at));
        }
    }
    println!("OAR14-TOTAL leg=C {total:?}");
    assert_eq!(total.weaker + total.untrue, 0, "the served control");
}

fn strict() -> bool {
    std::env::var_os("OAR14_STRICT").is_some()
}

fn slowed(plant: Plant, first: First) -> Seen {
    let seen = run(CONFIG.seed, plant, 0, first, false, (600, 10));
    println!(
        "OAR14-CASE plant={plant:?} first={first:?} steps={} trace=[{}] at_loop={:?} named={:?} act={} \
         replaced={:?} withdrawal={} outcome={} line={}",
        seen.steps,
        seen.trace,
        seen.at_loop,
        seen.named,
        act(seen.named),
        seen.replaced,
        seen.withdrawal,
        seen.outcome,
        seen.line
    );
    assert!(!seen.served, "premise: no poll read the authority serving");
    seen
}

#[test]
fn oar14_case_a_sigterm_while_the_acquire_is_out_on_a_volume_another_host_holds() {
    let seen = slowed(Plant::SlowHolder(1), First::Interrupted);
    assert_eq!(
        seen.at_loop,
        Some(SoakFailure::Interrupted),
        "premise: the SIGTERM is the run's first failure"
    );
    assert!(
        seen.withdrawal.ends_with("/Some(Status(Conflict))"),
        "premise: the close left the authority withdrawn on the Acquire's conflict: {}",
        seen.withdrawal
    );
    if strict() {
        assert_eq!(
            act(seen.named),
            "keep",
            "the run ends {:?} with nothing replaced, and its authority holds {}",
            seen.named,
            seen.withdrawal
        );
    }
}

#[test]
fn oar14_case_a_run_whose_time_ends_while_the_gate_s_report_is_out_beside_another_registrant() {
    let seen = slowed(Plant::SlowRegistrant(2), First::Timed);
    assert_eq!(
        seen.at_loop, None,
        "premise: the loop ended with no failure"
    );
    assert!(
        seen.withdrawal
            .contains("/Some(Report(ReportTrigger(ForeignRegistrant)))"),
        "premise: the close left the authority withdrawn on the Report's registrant: {}",
        seen.withdrawal
    );
    if strict() {
        assert_eq!(
            act(seen.named),
            "keep",
            "the run ends {:?}, and its authority holds {}",
            seen.named,
            seen.withdrawal
        );
    }
}

#[test]
fn oar14_clean_the_first_commands_of_a_run_by_kind() {
    use crate::storage::owner_fixture::{read_tokens, write_tokens};
    let (storage, arena) = ground();
    let mut scene = scene(&storage, &arena, CONFIG.seed, false);
    let (mut writes, mut reads) = (0, 0);
    for step in 0..14 {
        scene.step(Plant::None);
        let (written, read) = (
            write_tokens(&scene.control).len(),
            read_tokens(&scene.control).len(),
        );
        let state = letter(scene.soak.volume.authority_state());
        let log = scene.registry.borrow().log.len();
        println!(
            "OAR14-CMD step={step} state={state} new_writes={} new_reads={} reservation_commands={log} \
             outcome={:?} served={}",
            written - writes,
            read - reads,
            scene.soak.volume.metadata_outcome(),
            scene.soak.witnesses().served
        );
        (writes, reads) = (written, read);
    }
    let log = format!("{:?}", scene.registry.borrow().log);
    println!("OAR14-GATE {}", log.chars().take(600).collect::<String>());
    let seen = scene.ended(First::None, None);
    assert_eq!(seen.named, None, "premise: the clean run passes");
}

const LATE: [Plant; 4] = [
    Plant::Holder,
    Plant::Registrant,
    Plant::SlowHolder(0),
    Plant::SlowRegistrant(0),
];

fn recovering(name: &str, hold: Hold) -> Sum {
    let mut total = Sum::default();
    HOLD_FIRST.set(hold);
    for seed in seeds() {
        for plant in LATE {
            for at in [5, 20, 60] {
                let mut sum = Sum::default();
                for gap in [2, 10, 100, 200] {
                    GAP.set(gap);
                    let leg = format!("{name}-gap{gap}");
                    for first in ENDS {
                        sum.add(tried(&leg, seed, plant, at, first, false, LONG));
                    }
                }
                GAP.set(1);
                let leg = format!("{name}-none");
                sum.add(tried(&leg, seed, plant, at, First::None, false, LONG));
                println!("OAR14-SUM leg={name} seed={seed} plant={plant:?} at={at} {sum:?}");
                total.add(sum);
            }
        }
        let leg = format!("{name}-clean");
        total.add(tried(
            &leg,
            seed,
            Plant::None,
            NEVER,
            First::None,
            false,
            LONG,
        ));
    }
    HOLD_FIRST.set(Hold::None);
    println!("OAR14-TOTAL leg={name} {total:?}");
    total
}

#[test]
fn oar14_l_a_withdrawal_in_a_recovery_whose_slow_read_is_out_to_the_close() {
    let total = recovering("Lo", Hold::ToTheClose);
    assert!(!strict() || total.weaker + total.untrue == 0);
}

#[test]
fn oar14_l_a_withdrawal_in_a_recovery_whose_slow_read_answers_at_the_withdrawal() {
    let total = recovering("La", Hold::ToTheWithdrawal);
    assert!(!strict() || total.weaker + total.untrue == 0);
}

#[test]
fn oar14_case_another_host_takes_the_reservation_while_the_run_recovers() {
    HOLD_FIRST.set(Hold::ToTheClose);
    let seen = run(CONFIG.seed, Plant::Holder, 20, First::None, false, LONG);
    HOLD_FIRST.set(Hold::None);
    println!(
        "OAR14-CASE plant=Holder at=20 first=None steps={} trace=[{}] at_loop={:?} named={:?} act={} \
         replaced={:?} withdrawal={} outcome={} line={}",
        seen.steps,
        seen.trace,
        seen.at_loop,
        seen.named,
        act(seen.named),
        seen.replaced,
        seen.withdrawal,
        seen.outcome,
        seen.line
    );
    assert!(!seen.served, "premise: no poll read the authority serving");
    assert!(
        seen.trace.contains('R') && seen.trace.contains('W'),
        "premise: the authority withdrew behind the fencing boundary: {}",
        seen.trace
    );
    assert!(
        seen.withdrawal
            .starts_with("Some(Report(ReportTrigger(ForeignHolder)))/"),
        "premise: a Report of the run's loop showed another holder: {}",
        seen.withdrawal
    );
    assert_eq!(
        (seen.taken, seen.reads, seen.publications),
        (0, 0, 0),
        "premise: no fill byte, no read and no publication of the workload"
    );
    if strict() {
        assert_eq!(
            act(seen.named),
            "keep",
            "the run ends {:?} with {:?} replaced, and its authority holds {}",
            seen.named,
            seen.replaced,
            seen.withdrawal
        );
    }
}

#[test]
fn oar14_n_a_report_inside_a_recovery_with_no_slow_command() {
    let mut total = Sum::default();
    for rate in [2, 3, 5, 10, 20, 40] {
        RATE.set(rate);
        let mut sum = Sum::default();
        for seed in seeds() {
            let clean = attempt(|| run(seed, Plant::None, NEVER, First::None, false, LONG));
            let leg = format!("N{rate}-clean");
            sum.add(row(&leg, seed, Plant::None, NEVER, First::None, &clean));
            let Ok(clean) = clean else {
                continue;
            };
            let (Some(serving), None) = (clean.first_serving, clean.named) else {
                continue;
            };
            let leg = format!("N{rate}");
            for plant in [Plant::Holder, Plant::Registrant] {
                for at in 3..serving {
                    for gap in [1, 3] {
                        GAP.set(gap);
                        for first in FIRSTS {
                            if gap == 1 || first != First::None {
                                sum.add(tried(&leg, seed, plant, at, first, false, LONG));
                            }
                        }
                    }
                    GAP.set(1);
                }
            }
        }
        println!("OAR14-SUM leg=N rate={rate} {sum:?}");
        total.add(sum);
    }
    RATE.set(1);
    println!("OAR14-TOTAL leg=N {total:?}");
    assert!(!strict() || total.weaker + total.untrue == 0);
}
