//! Probe cases for the population a whole local disk holds.

use std::num::NonZeroUsize;
use std::time::Instant;

use super::ops::{Class, Local, Op, Ops, Outcome, Request};
use super::outside_probe_tests::{SEED, asked, classes};
use super::owner::{BUDGET, GUARD, Opened, Shape, Storages, open};
use super::owner_tests::Scratch;
use super::shape::Record;
use super::sim::Sim;
use super::timed::{Bounds, Ends, Mode, Row, Sample, run};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::seeded::SplitMix64;
use crate::storage::{IO_UNIT, Operation, StorageCharges};

const WIDE: &str = r#"{"read_ops":8,"read_commands":8,"read_ahead":0,"buffer_bytes":262144,"table_depth":16,"metadata_commands":1}"#;

const RAISED: usize = 1 << 44;

const HEADER_ROOM: usize = 116;

fn number(name: &str, default: u64) -> u64 {
    let read = std::env::var(name).ok().and_then(|text| text.parse().ok());
    read.unwrap_or(default)
}

fn one_unit() -> Vec<Class> {
    vec![Class {
        metadata: 0,
        body: 3900,
    }]
}

fn named(name: &str) -> Vec<Class> {
    match name {
        "one" => one_unit(),
        _ => classes(),
    }
}

fn device_bytes(class: &Class) -> u64 {
    ((class.staged() + HEADER_ROOM).div_ceil(IO_UNIT) * IO_UNIT) as u64
}

fn mean_bytes(classes: &[Class]) -> u64 {
    classes.iter().map(device_bytes).sum::<u64>() / classes.len() as u64
}

fn shaped(bytes: u64, keys: u64, classes: Vec<Class>, record: Option<&str>) -> Shape {
    Shape {
        bytes: bytes.next_multiple_of(1 << 20),
        keys,
        classes,
        concurrency: 8,
        record: record.map(|text| Record::parse(text.as_bytes()).expect("a shape record")),
        cpus: None,
    }
}

fn span(keys: u64, classes: &[Class]) -> u64 {
    let layout = shaped(1 << 40, keys, classes.to_vec(), None)
        .layout()
        .expect("a layout");
    let payload = keys * mean_bytes(classes);
    layout.units * IO_UNIT as u64 + payload + payload / 20 + (64 << 20)
}

fn request(op: Op, key: u64, classes: usize) -> Request {
    Request {
        op,
        key,
        version: 1,
        class: (key % classes as u64) as usize,
    }
}

fn bounds(phase: &'static str, filling: bool) -> Bounds {
    Bounds {
        concurrency: NonZeroUsize::new(8).expect("eight"),
        cut_us: u64::MAX,
        cut: "limit",
        phase,
        filling,
        ends: Ends::AtPoll,
    }
}

fn resident() -> u64 {
    let text = std::fs::read_to_string("/proc/self/statm").expect("the process's memory line");
    let pages: u64 = (text.split_whitespace().nth(1))
        .and_then(|pages| pages.parse().ok())
        .expect("the resident pages");
    pages * 4096
}

fn processor_us() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid timespec the call writes.
    let status = unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut now) };
    assert_eq!(status, 0);
    now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1000
}

fn charge_line(what: &str, bytes: u64, keys: u64, classes: &[Class]) {
    let shape = shaped(bytes, keys, classes.to_vec(), None);
    let head = format!(
        "WDCHARGE {what} bytes={bytes} keys={keys} classes={}",
        classes.len()
    );
    let (layout, validated, index) = match shape.plan(false) {
        Ok(plan) => plan,
        Err(refusal) => {
            println!("{head} refused={refusal:?}");
            return;
        }
    };
    let charges = StorageCharges::of(&validated, Some(&index)).expect("the plan's charges");
    let total = charges.total().expect("a total");
    let payload = shape.payload(&layout).expect("a payload");
    let words = (keys + 1).div_ceil(64) + (payload / IO_UNIT).div_ceil(64) as u64;
    let warm = match shape.plan(true) {
        Ok(_) => "planned".to_owned(),
        Err(refusal) => format!("{refusal:?}"),
    };
    let attach = if keys <= number("OUTSIDE_WD_ATTACH_MOST", 0) {
        format!("{:?}", super::shape::charged(&shape))
    } else {
        "unasked".to_owned()
    };
    println!(
        "{head} root={} control={} index={} startup={} total={total} per_key={:.1} prefix_bytes={} slot_units={} entries={} payload_units={} guard_bytes={} warm_plan={warm} attach_charge={attach}",
        charges.root,
        charges.control,
        charges.index,
        charges.startup,
        total as f64 / keys as f64,
        layout.units * IO_UNIT as u64,
        layout.slot_units,
        layout.entries,
        payload / IO_UNIT,
        words * 8,
    );
}

/// The case prints the charges `StorageCharges::of` gives the cell's plan at each stated span and population, and the largest population the cell's own budget and guard admit on each span.
#[test]
fn outside_probe_prints_the_engines_charge_of_a_whole_disk() {
    if !asked() {
        return;
    }
    let disks: [(&str, u64); 4] = [
        ("span64g", 68_719_476_736),
        ("nvme2", 1_900_000_000_000),
        ("nvme3", 5_625_000_000_000),
        ("hdd-direct", 13_980_000_000_000),
    ];
    for (name, classes) in [("four", classes()), ("one", one_unit())] {
        let mean = mean_bytes(&classes);
        for (disk, bytes) in disks {
            let fits = |keys: u64| {
                shaped(bytes, keys, classes.clone(), None)
                    .plan(false)
                    .is_ok()
            };
            let warms = |keys: u64| {
                shaped(bytes, keys, classes.clone(), None)
                    .plan(true)
                    .is_ok()
            };
            let attaches = |keys: u64| {
                let shape = shaped(bytes, keys, classes.clone(), None);
                super::shape::dry_checked(&shape).is_ok()
            };
            let searches: [(&str, &dyn Fn(u64) -> bool); 3] =
                [("cold", &fits), ("warm", &warms), ("attach", &attaches)];
            for (label, admits) in searches {
                if label == "attach" && number("OUTSIDE_WD_ATTACH_MOST", 0) == 0 {
                    continue;
                }
                let (mut low, mut high) = (0u64, bytes / mean);
                while low < high {
                    let middle = low + (high - low).div_ceil(2);
                    if admits(middle) {
                        low = middle;
                    } else {
                        high = middle - 1;
                    }
                }
                println!(
                    "WDADMIT classes={name} disk={disk} bytes={bytes} plan={label} most_keys={low} of_the_span={:.4}",
                    (low * mean) as f64 / bytes as f64
                );
            }
            BUDGET.with(|budget| budget.set(Some(RAISED)));
            GUARD.with(|guard| guard.set(Some(RAISED)));
            for share in [60u64, 97] {
                let keys = bytes / 100 * share / mean;
                charge_line(
                    &format!("classes={name} disk={disk} share={share}"),
                    bytes,
                    keys,
                    &classes,
                );
            }
            BUDGET.with(|budget| budget.set(None));
            GUARD.with(|guard| guard.set(None));
        }
    }
}

/// The resident bytes of `media`'s whole pages, by the kernel's `mincore`.
fn resident_media(media: &[u8]) -> u64 {
    let start = media.as_ptr().addr().next_multiple_of(4096);
    let end = (media.as_ptr().addr() + media.len()) / 4096 * 4096;
    if end <= start {
        return 0;
    }
    let mut pages = vec![0u8; (end - start) / 4096];
    // SAFETY: the range lies inside `media`'s live allocation, its start is page aligned, and `pages` holds one byte for each page of it.
    let status = unsafe {
        libc::mincore(
            std::ptr::with_exposed_provenance_mut(start),
            end - start,
            pages.as_mut_ptr(),
        )
    };
    assert_eq!(status, 0, "{:?}", std::io::Error::last_os_error());
    pages.iter().filter(|&&page| page & 1 == 1).count() as u64 * 4096
}

struct Lap {
    wall: Instant,
    processor: u64,
}

impl Lap {
    fn start() -> Self {
        Self {
            wall: Instant::now(),
            processor: processor_us(),
        }
    }

    /// The wall and the processor microseconds since the lap before, as one printed pair.
    fn turn(&mut self) -> String {
        let (wall, processor) = (self.wall.elapsed().as_micros(), processor_us());
        let spent = processor - self.processor;
        *self = Self::start();
        format!("{wall},{spent}")
    }
}

fn looped(ops: &mut impl Ops, rows: &[Row], classes: &[Class], phase: &'static str, want: Outcome) {
    let origin = Instant::now();
    let mut clock = move || Some(origin.elapsed().as_micros() as u64);
    run(
        ops,
        &mut clock,
        (rows, classes),
        Mode::Closed,
        bounds(phase, want == Outcome::Acked),
        &mut |sample: Sample| {
            assert_eq!(sample.outcome, want, "{phase} key {}", sample.key);
            Ok(())
        },
    )
    .unwrap_or_else(|cut| panic!("{}", cut.what));
}

/// One population through a cold open, a load, a closed loop of gets, a clean stop, a warm open and the same loop again. The case prints each step's device commands, its wall and processor microseconds and the process's resident bytes less the simulated media's, beside the charges `StorageCharges::of` gives the plan.
#[test]
fn outside_probe_runs_a_whole_disks_population() {
    let keys = number("OUTSIDE_WD_KEYS", 0);
    if !asked() || keys == 0 {
        return;
    }
    let name = std::env::var("OUTSIDE_WD_CLASSES").unwrap_or_else(|_| "one".to_owned());
    let classes = named(&name);
    let wide = std::env::var("OUTSIDE_WD_SHAPE").is_ok_and(|shape| shape == "buf256k");
    let gets = number("OUTSIDE_WD_GETS", 1_000_000);
    BUDGET.with(|budget| budget.set(Some(RAISED)));
    GUARD.with(|guard| guard.set(Some(RAISED)));
    super::owner::UNBOUNDED.with(|unbounded| unbounded.set(true));
    let helpers = number("OUTSIDE_WD_HELPERS", 0) as u32;
    super::owner::HELPERS.with(|count| count.set((helpers > 0).then_some(helpers)));
    let stated = std::env::var("OUTSIDE_WD_RECORD").ok();
    let record = stated.as_deref().or(wide.then_some(WIDE));
    let shape = shaped(span(keys, &classes), keys, classes.clone(), record);
    let (layout, validated, index) = shape.plan(false).expect("a plan");
    let charges = StorageCharges::of(&validated, Some(&index)).expect("the plan's charges");
    let head = format!(
        "WD keys={keys} classes={name} shape={} helpers={helpers} bytes={}",
        match (&stated, wide) {
            (Some(_), _) => "stated",
            (None, true) => "buf256k",
            (None, false) => "cell",
        },
        shape.bytes
    );
    let load: Vec<Row> = (0..keys)
        .map(|key| Row {
            offset_us: None,
            request: request(Op::Fill, key, classes.len()),
        })
        .collect();
    let mut draws = SplitMix64::new(SEED + 9);
    let hits: Vec<Row> = (0..gets)
        .map(|_| Row {
            offset_us: None,
            request: request(Op::Get, draws.next_u64() % keys, classes.len()),
        })
        .collect();
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    rig.budget = RAISED;
    let media = std::rc::Rc::clone(&rig.media);
    let engine = |base: u64| resident().saturating_sub(base + resident_media(&media.borrow()));
    let base = resident() - resident_media(&media.borrow());
    let mut lap = Lap::start();
    super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
    let zeroed = lap.turn();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    assert_eq!(record.open, Opened::Cold, "{record:?}");
    let cold = lap.turn();
    let loaded = rig.control().cloned().expect("an attached disk");
    let cold_commands = (
        loaded.accepted(Operation::Read),
        loaded.accepted(Operation::Write),
    );
    println!(
        "{head} step=cold zero_us={zeroed} open_us={cold} reads={} writes={} engine_resident={} charge_root={} charge_control={} charge_index={} charge_startup={} prefix_bytes={} media_resident={}",
        cold_commands.0,
        cold_commands.1,
        engine(base),
        charges.root,
        charges.control,
        charges.index,
        charges.startup,
        layout.units * IO_UNIT as u64,
        resident_media(&media.borrow()),
    );
    {
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
        lap.turn();
        looped(&mut ops, &load, &classes, "load", Outcome::Acked);
        let filled = lap.turn();
        let writes = loaded.accepted(Operation::Write) - cold_commands.1;
        println!(
            "{head} step=load us={filled} writes={writes} engine_resident={} media_resident={}",
            engine(base),
            resident_media(&media.borrow()),
        );
        let before = loaded.accepted(Operation::Read);
        lap.turn();
        looped(&mut ops, &hits, &classes, "gets", Outcome::Hit);
        let read = lap.turn();
        println!(
            "{head} step=gets gets={gets} us={read} reads={} engine_resident={}",
            loaded.accepted(Operation::Read) - before,
            engine(base),
        );
    }
    let before = (
        loaded.accepted(Operation::Read),
        loaded.accepted(Operation::Write),
    );
    lap.turn();
    super::owner::clean_stop(&mut rig, tenure, &mut || Ok(()))
        .unwrap_or_else(|cut| panic!("{}", cut.what));
    let stopped = lap.turn();
    println!(
        "{head} step=stop us={stopped} reads={} writes={} engine_resident={}",
        loaded.accepted(Operation::Read) - before.0,
        loaded.accepted(Operation::Write) - before.1,
        engine(base),
    );
    drop(storages);
    let released = engine(base);
    let storages = Storages::default();
    lap.turn();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let warm = lap.turn();
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    assert_eq!(record.open, Opened::Warm, "{record:?}");
    let opened = rig.control().cloned().expect("an attached disk");
    println!(
        "{head} step=warm us={warm} reads={} writes={} engine_resident={} released_resident={released}",
        opened.accepted(Operation::Read),
        opened.accepted(Operation::Write),
        engine(base),
    );
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
    let before = opened.accepted(Operation::Read);
    lap.turn();
    looped(&mut ops, &hits[..1], &classes, "first", Outcome::Hit);
    let first = lap.turn();
    looped(&mut ops, &hits, &classes, "gets", Outcome::Hit);
    let read = lap.turn();
    println!(
        "{head} step=warm-gets first_us={first} gets={gets} us={read} reads={} engine_resident={}",
        opened.accepted(Operation::Read) - before,
        engine(base),
    );
}

/// The cell's engine budget admits the workload's population on the 64 GiB span and refuses the population a 1.9 TB disk holds at the workload's sizes, whose plan under a raised budget charges more than ten such budgets.
#[test]
fn outside_probe_holds_the_cells_budget_below_a_whole_disks_population() {
    let classes = classes();
    let span = shaped(68_719_476_736, 600_000, classes.clone(), None);
    span.plan(false).expect("the workload's population plans");
    let disk = 1_900_000_000_000u64;
    let keys = disk / 100 * 97 / mean_bytes(&classes);
    let whole = shaped(disk, keys, classes, None);
    let refusal = whole.plan(false).expect_err("a whole disk's population");
    assert!(refusal.contains("Envelope"), "{refusal}");
    BUDGET.with(|budget| budget.set(Some(RAISED)));
    let planned = whole.plan(false);
    BUDGET.with(|budget| budget.set(None));
    let (_, validated, index) = planned.expect("a plan under the raised budget");
    let charges = StorageCharges::of(&validated, Some(&index)).expect("the plan's charges");
    let total = charges.total().expect("a total");
    assert!(total > 10 * super::owner::ENGINE_BUDGET, "{total}");
    assert!(total < 20 * super::owner::ENGINE_BUDGET, "{total}");
}
