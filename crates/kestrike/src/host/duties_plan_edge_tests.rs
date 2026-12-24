use super::*;
use crate::host::serve::loop_tests::{STAGE_BUDGET, STAGE_MAKE, StageMake};
use crate::storage::warm_sim::{PREFIX, storage_changed, storage_of};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Value {
    Writer,
    Payload(u64),
    Body(usize),
    Slots(usize),
    Keys(usize),
    Budget(usize),
    Wide(usize),
}

impl Value {
    fn make(self) -> Option<StageMake> {
        let make: StageMake = match self {
            Self::Writer | Self::Budget(_) => return None,
            Self::Payload(units) => Rc::new(move || {
                storage_changed(|config| {
                    let slots = config.volume.slot_count;
                    config.volume.raw_bytes = (units + PREFIX) as usize * IO_UNIT;
                    config.volume.alloc_search_words = crate::storage::work_bound(units, slots, 1);
                })
            }),
            Self::Body(cap) => Rc::new(move || storage_changed(|config| config.body_cap = cap)),
            Self::Wide(cap) => Rc::new(move || {
                storage_changed(|config| {
                    let slots = config.volume.slot_count;
                    config.body_cap = cap;
                    config.volume.alloc_search_words = crate::storage::work_bound(65, slots, 4);
                })
            }),
            Self::Slots(slots) => {
                Rc::new(move || storage_of(slots, [slots.div_ceil(2), slots / 2]))
            }
            Self::Keys(keys) => Rc::new(move || storage_of(64, [keys, keys])),
        };
        Some(make)
    }

    fn admitted(self) -> bool {
        match self.make() {
            None => true,
            Some(make) => {
                let made = std::panic::AssertUnwindSafe(move || drop(make()));
                std::panic::catch_unwind(made).is_ok()
            }
        }
    }
}

struct Under;

impl Drop for Under {
    fn drop(&mut self) {
        STAGE_MAKE.with(|make| *make.borrow_mut() = None);
        STAGE_BUDGET.with(|budget| budget.set(1 << 26));
    }
}

fn under<R>(value: Value, run: impl FnOnce() -> R) -> R {
    let _under = Under;
    STAGE_MAKE.with(|make| *make.borrow_mut() = value.make());
    if let Value::Budget(bytes) = value {
        STAGE_BUDGET.with(|budget| budget.set(bytes));
    }
    run()
}

const WORK: Plan = Plan::of(3_000, 6);

#[derive(Debug, Default, Clone)]
struct Told {
    classes: Vec<String>,
    exits: Vec<String>,
    breaks: Vec<String>,
    live: u64,
    cold: u64,
    dropped: u64,
    short: u64,
    faults: u64,
    failed_gets: u64,
    rows: Vec<String>,
    leads: Vec<String>,
    refuses: Vec<String>,
    refusals: u64,
    joined: Vec<VolumeEntry>,
}

fn short_class(end: &ShortEnd) -> (String, String) {
    let exit = format!("{:?}", end.exit);
    let kind = exit.split([' ', '{', '(']).next().unwrap_or("").to_owned();
    let cause = end
        .warm
        .as_ref()
        .map(|warm| format!("{:?}", warm.warm.cause));
    let class = format!(
        "{kind} {:?} cause={} {} {}",
        end.outcome,
        cause.unwrap_or_else(|| "-".to_owned()),
        end.verdict,
        end.fell
    );
    (class, exit)
}

fn told(ground: &Ground, value: Value, mode: u8) -> Told {
    let mut scene = Scene {
        world: fork_of(&ground.world),
        later: Rc::clone(&ground.later),
    };
    let mut ever = ground.ever.clone();
    let mut identity = match mode == 1 {
        true => {
            scene.world.take_over();
            Identity::standby()
        }
        false => first_host(),
    };
    let mut told = Told::default();
    let mut limit_at = None;
    let work = match value {
        Value::Body(cap) | Value::Wide(cap) if cap < BODY_LEN.with(Cell::get) => VERIFY,
        _ => WORK,
    };
    let writer = WRITER.with(Cell::get);
    let plans = [
        (value, VERIFY),
        (value, work),
        (value, VERIFY),
        (writer, VERIFY),
    ];
    for (at, (value, plan)) in plans.into_iter().enumerate() {
        if at == 3 && mode == 2 {
            scene.world.take_over();
            identity = Identity::standby();
        }
        let ledger = scene.world.held.clone();
        let began = under(value, || {
            scene.start(identity, plan, None, Extra::default())
        });
        let named = |record: &ShardRecord| (record.checkpoint, record.cut, record.ancestry);
        match &began.opened {
            Opened::Live(ran) => {
                told.live += 1;
                told.classes.push(format!("Live {:?}", ran.exit));
                told.exits.push(String::new());
                ever.extend(ran.ever.iter().cloned());
                told.failed_gets += ran.odd.len() as u64;
                told.refusals += ran.refusals.values().sum::<u64>();
                let first = tally(ran, &ledger, &ever);
                if first != whole(&ledger) {
                    let seen = began.before.checkpoint.is_some();
                    told.breaks.push(format!(
                        "1: start {at} does not serve the ledger, checkpoint named {seen}: {first:?} {:?}",
                        ran.odd
                    ));
                }
                if ran.served.get(&covered()) != Some(&None) {
                    told.breaks
                        .push(format!("1: start {at} serves the covered object"));
                }
                told.cold += u64::from(began.before.checkpoint.is_none());
                told.refuses.push(format!("{:?}", began.probe.refuses));
                let fired: Vec<_> = (firing(&ran.entries).into_iter())
                    .filter(|(row, _)| *row != "handoff-due")
                    .collect();
                if !fired.is_empty() {
                    told.rows.push(format!("start {at} live: {fired:?}"));
                }
            }
            Opened::Short(end) => {
                told.short += 1;
                let (class, exit) = short_class(end);
                told.faults += u64::from(class.starts_with("Fault"));
                let limit = class.contains("cause=Some(Limit)");
                if at < 3 && limit && limit_at.is_none() {
                    limit_at = Some(at);
                }
                if at == 3 {
                    told.breaks.push(format!(
                        "3: the start under the writer's values ends {class}"
                    ));
                }
                told.classes.push(class);
                told.exits.push(exit);
                if end.fell == "Dropped" {
                    told.dropped += 1;
                    scene.world.held.clear();
                } else {
                    let same = named(&began.after) == named(&began.before);
                    if !(same && began.wrote.is_empty() && began.kept) {
                        told.breaks.push(format!(
                            "3: start {at} ends short with no drop and record equal {same}, writes {:?}, \
                             medium kept {}",
                            began.wrote, began.kept
                        ));
                    }
                }
                if at < 3 {
                    told.joined.extend(end.entries.iter().cloned());
                }
                if !end.entries.is_empty() {
                    let fault = fault_row(&end.entries);
                    let fired = firing(&end.entries);
                    told.rows
                        .push(format!("start {at} short: {fired:?} fault-row={fault}"));
                }
                told.leads.push(match leads(end) {
                    Ok(()) => "leads".to_owned(),
                    Err(why) => why,
                });
            }
        }
    }
    if !told.joined.is_empty() {
        let fault = fault_row(&told.joined);
        let fired = firing(&told.joined);
        told.rows
            .push(format!("joined short: {fired:?} fault-row={fault}"));
    }
    if let Some(at) = limit_at {
        let served = (told.classes[at + 1..3].iter()).any(|class| class.starts_with("Live"));
        if at < 2 && !served {
            told.breaks.push(format!(
                "2: a limit at start {at} and no service under the value"
            ));
        }
    }
    told
}

fn line(name: &str, seed: u64, standby: u8, value: Value, told: &Told) {
    eprintln!(
        "OAR4|{name}|{seed}|{standby}|{value:?}|{}|live={} cold={} dropped={} short={} faults={} \
         failed_gets={} refusals={}|rows={:?}|leads={:?}|refuses={:?}|exits={:?}|breaks={:?}",
        told.classes.join(" / "),
        told.live,
        told.cold,
        told.dropped,
        told.short,
        told.faults,
        told.failed_gets,
        told.refusals,
        told.rows,
        told.leads,
        told.refuses,
        told.exits,
        told.breaks
    );
}

fn swept_over(name: &str, seed: u64, ground: &Ground, values: &[Value]) {
    let mut breaks = Vec::new();
    let (mut series, mut refused) = (0_u64, 0_u64);
    for &value in values {
        if !value.admitted() {
            refused += 1;
            eprintln!("OAR4-REFUSED|{name}|{seed}|{value:?}");
            continue;
        }
        for &standby in hosts() {
            let told = told(ground, value, standby);
            series += 1;
            line(name, seed, standby, value, &told);
            let broke = told.breaks.iter();
            breaks.extend(broke.map(|broke| format!("{name} {seed} {standby} {value:?}: {broke}")));
        }
    }
    eprintln!(
        "OAR4-TOTAL|{name}|{seed}|series={series}|starts={}|refused={refused}|breaks={}",
        4 * series,
        breaks.len()
    );
    assert!(breaks.is_empty(), "{} breaks: {:#?}", breaks.len(), breaks);
}

fn swept_values(name: &str, seed: u64, values: &[Value]) {
    let ground = ground(seed, One::Fill).expect("a ground");
    swept_over(name, seed, &ground, values);
}

fn fault_row(entries: &[VolumeEntry]) -> usize {
    use crate::failover::report::alarm_tests::fired_on_entries;
    let fired = std::panic::catch_unwind(|| fired_on_entries("owner-ended-fault", entries));
    fired.unwrap_or(usize::MAX)
}

fn hosts() -> &'static [u8] {
    match SEALED.with(Cell::get) {
        true => &[0],
        false => &[0, 1, 2],
    }
}

fn first_class(ground: &Ground, value: Value) -> String {
    told(ground, value, 0).classes.join(" / ")
}

fn edges(ground: &Ground, low: (usize, &str), high: (usize, &str), out: &mut Vec<usize>) {
    if low.1 == high.1 {
        return;
    }
    if high.0 - low.0 == 1 {
        out.extend([low.0, high.0]);
        return;
    }
    let middle = low.0 + (high.0 - low.0) / 2;
    let class = first_class(ground, Value::Budget(middle));
    edges(ground, low, (middle, &class), out);
    edges(ground, (middle, &class), high, out);
}

const SEEDS_PLAN: [u64; 2] = [1, 2];

#[test]
fn a_start_under_fewer_payload_units_keeps_the_checks() {
    let values: Vec<Value> = [Value::Writer]
        .into_iter()
        .chain((2..=64).rev().map(Value::Payload))
        .collect();
    for seed in SEEDS_PLAN {
        swept_values("payload", seed, &values);
    }
}

#[test]
fn a_start_under_a_lower_body_cap_keeps_the_checks() {
    let values = [
        Value::Writer,
        Value::Body(40),
        Value::Body(39),
        Value::Body(20),
    ];
    let values: Vec<Value> = (values.into_iter())
        .chain([Value::Body(1), Value::Body(0)])
        .collect();
    for seed in SEEDS_PLAN {
        swept_values("body", seed, &values);
    }
}

#[test]
fn a_start_under_fewer_slots_keeps_the_checks() {
    let values: Vec<Value> = (2..=63).rev().map(Value::Slots).collect();
    for seed in SEEDS_PLAN {
        swept_values("slots", seed, &values);
    }
}

#[test]
fn a_start_under_fewer_index_keys_keeps_the_checks() {
    let values: Vec<Value> = (1..=31).rev().map(Value::Keys).collect();
    for seed in SEEDS_PLAN {
        swept_values("keys", seed, &values);
    }
}

#[test]
fn a_start_under_a_lower_budget_keeps_the_checks() {
    for seed in SEEDS_PLAN {
        let ground = ground(seed, One::Fill).expect("a ground");
        let powers: Vec<usize> = (10..=26).map(|power| 1 << power).collect();
        let classes: Vec<String> = (powers.iter())
            .map(|&bytes| first_class(&ground, Value::Budget(bytes)))
            .collect();
        let mut found = Vec::new();
        for at in 1..powers.len() {
            let (low, high) = (
                (powers[at - 1], &*classes[at - 1]),
                (powers[at], &*classes[at]),
            );
            edges(&ground, low, high, &mut found);
        }
        eprintln!("OAR4-EDGES|budget|{seed}|{found:?}");
        let values: Vec<Value> = (powers.iter().copied())
            .chain(found)
            .map(Value::Budget)
            .collect();
        swept_over("budget", seed, &ground, &values);
    }
}

fn asked(world: &World, later: &Later, budget: usize) -> Option<usize> {
    let mut probe = Scene {
        world: fork_of(world),
        later: Rc::clone(later),
    };
    let start = || probe.start(first_host(), VERIFY, None, Extra::default());
    let began = under(Value::Budget(budget), start);
    let Opened::Short(end) = &began.opened else {
        return None;
    };
    let exit = format!("{:?}", end.exit);
    let digits: String = (exit.rsplit("requested: ").next()?.chars())
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

#[test]
fn the_attach_charge_follows_the_records_suffixes() {
    for seed in SEEDS_PLAN {
        let ground = ground(seed, One::Fill).expect("a ground");
        for (name, plan) in [("verify", VERIFY), ("work", WORK)] {
            let mut scene = Scene {
                world: fork_of(&ground.world),
                later: Rc::clone(&ground.later),
            };
            for at in 0..10 {
                let record = shard_record(&scene.world.volume.0);
                let arrays = asked(&scene.world, &ground.later, 1).expect("the arrays' charge");
                let envelope = asked(&scene.world, &ground.later, arrays);
                let began = scene.start(first_host(), plan, None, Extra::default());
                eprintln!(
                    "OAR4-CHARGE|{seed}|{name}|{at}|arrays={arrays}|envelope={envelope:?}|suffixes={}|\
                     ancestry={:?}|cut={}|slot_units={:?}|{}",
                    record.ancestry.as_slice().len(),
                    record.ancestry.as_slice(),
                    record.cut,
                    record.checkpoint.map(|named| named.units),
                    began.class()
                );
                if !matches!(began.opened, Opened::Live(_)) {
                    break;
                }
            }
        }
    }
}

thread_local! {
    static WRITER: Cell<Value> = const { Cell::new(Value::Writer) };
}

struct Wider;

impl Drop for Wider {
    fn drop(&mut self) {
        BODY_LEN.with(|len| len.set(40));
        WRITER.with(|writer| writer.set(Value::Writer));
    }
}

const WIDE_CAP: usize = 12_000;

#[test]
fn a_start_under_a_body_cap_below_objects_of_several_units_keeps_the_checks() {
    let _wider = Wider;
    BODY_LEN.with(|len| len.set(9_000));
    WRITER.with(|writer| writer.set(Value::Wide(WIDE_CAP)));
    let caps = [
        WIDE_CAP, 9_000, 8_999, 8_192, 8_100, 8_000, 4_200, 4_096, 4_000, 200, 40, 0,
    ];
    let values: Vec<Value> = caps.into_iter().map(Value::Wide).collect();
    for seed in SEEDS_PLAN {
        let ground = under(Value::Wide(WIDE_CAP), || ground(seed, One::Fill)).expect("a ground");
        let units: Vec<(u8, usize)> = (ground.world.held.iter())
            .map(|(n, bytes)| (*n, bytes.len()))
            .collect();
        eprintln!("OAR4-WIDE|{seed}|ledger={units:?}");
        swept_over("wide", seed, &ground, &values);
    }
}

struct Span(u8);

impl Drop for Span {
    fn drop(&mut self) {
        KEYSPAN.with(|keys| keys.set(self.0));
    }
}

fn grown_values(name: &str, values: &[Value]) {
    let _span = Span(KEYSPAN.with(|span| span.replace(48)));
    for seed in SEEDS_PLAN {
        swept_values(name, seed, values);
    }
}

struct Open;

impl Drop for Open {
    fn drop(&mut self) {
        SEALED.with(|sealed| sealed.set(false));
    }
}

fn sealed_values(name: &str, values: &[Value]) {
    use crate::storage::device::BlockWrite;
    let _facts = crate::storage::volume_fixture::OneBlock::hold(BlockWrite::Sealed);
    SEALED.with(|sealed| sealed.set(true));
    let _open = Open;
    for seed in SEEDS_PLAN {
        swept_values(name, seed, values);
    }
}

fn payloads() -> Vec<Value> {
    (2..=64).rev().map(Value::Payload).collect()
}

fn slot_counts() -> Vec<Value> {
    (2..=63).rev().map(Value::Slots).collect()
}

fn key_counts() -> Vec<Value> {
    (1..=31).rev().map(Value::Keys).collect()
}

#[test]
fn on_a_grown_ledger_a_start_under_fewer_payload_units_keeps_the_checks() {
    grown_values("grown-payload", &payloads());
}

#[test]
fn on_a_grown_ledger_a_start_under_fewer_slots_keeps_the_checks() {
    grown_values("grown-slots", &slot_counts());
}

#[test]
fn on_a_grown_ledger_a_start_under_fewer_index_keys_keeps_the_checks() {
    grown_values("grown-keys", &key_counts());
}

#[test]
fn on_a_sealed_area_a_start_under_fewer_payload_units_keeps_the_checks() {
    sealed_values("sealed-payload", &payloads());
}

#[test]
fn on_a_sealed_area_a_start_under_fewer_slots_keeps_the_checks() {
    sealed_values("sealed-slots", &slot_counts());
}

#[test]
fn on_a_sealed_area_a_start_under_fewer_index_keys_keeps_the_checks() {
    sealed_values("sealed-keys", &key_counts());
}

#[test]
fn a_budget_below_the_warm_attach_faults_each_start_while_the_record_names_a_checkpoint() {
    use crate::failover::records::Ancestry;
    use crate::failover::takeover::tests::rewrite;
    for seed in SEEDS_PLAN {
        let ground = ground(seed, One::Fill).expect("a ground");
        let arrays = asked(&ground.world, &ground.later, 1).expect("the arrays' charge");
        let envelope = asked(&ground.world, &ground.later, arrays).expect("the envelope");
        let cold = arrays + 26_489;
        for budget in [arrays + envelope - 1, arrays + envelope / 2, cold, cold - 1] {
            let mut scene = Scene {
                world: fork_of(&ground.world),
                later: Rc::clone(&ground.later),
            };
            let first = shard_record(&scene.world.volume.0);
            let (mut classes, mut joined, mut quiet) = (Vec::new(), Vec::new(), true);
            for at in 0..12 {
                if at == 6 {
                    scene.world.take_over();
                }
                let identity = match at < 6 {
                    true => first_host(),
                    false => Identity::standby(),
                };
                let start = || scene.start(identity, VERIFY, None, Extra::default());
                let began = under(Value::Budget(budget), start);
                let named = |record: &ShardRecord| (record.checkpoint, record.cut, record.ancestry);
                quiet &= named(&began.after) == named(&began.before);
                quiet &= began.wrote.is_empty() && began.kept;
                match &began.opened {
                    Opened::Live(ran) => classes.push(format!("Live {:?}", ran.exit)),
                    Opened::Short(end) => {
                        classes.push(short_class(end).0);
                        joined.extend(end.entries.iter().cloned());
                    }
                }
            }
            let last = shard_record(&scene.world.volume.0);
            let mut distinct = classes.clone();
            distinct.dedup();
            let rows = (firing(&joined), fault_row(&joined));
            rewrite(&scene.world.volume.0, |record| ShardRecord {
                checkpoint: None,
                cut: 0,
                ancestry: Ancestry::default(),
                ..record
            });
            scene.world.held.clear();
            let start = || scene.start(Identity::standby(), VERIFY, None, Extra::default());
            let began = under(Value::Budget(budget), start);
            let cleared = match &began.opened {
                Opened::Live(ran) => format!(
                    "Live {:?} served {} odd {}",
                    ran.exit,
                    ran.served.values().flatten().count(),
                    ran.odd.len()
                ),
                Opened::Short(end) => format!("{} / {}", short_class(end).0, short_class(end).1),
            };
            eprintln!(
                "OAR4-STUCK|{seed}|budget={budget} arrays={arrays} envelope={envelope}|twelve starts: \
                 {distinct:?}|quiet={quiet}|attempts {} to {}|rows={rows:?}|entries={}|behind a cleared \
                 record: {cleared}",
                first.attempts,
                last.attempts,
                joined.len()
            );
            assert!(quiet, "seed {seed} budget {budget}");
        }
    }
}
