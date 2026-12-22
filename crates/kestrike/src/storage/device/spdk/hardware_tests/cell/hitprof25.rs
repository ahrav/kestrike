//! Verified hits of the cell's loop over the simulated disk, with the volume's polls timed by the processor's counter.

use std::num::NonZeroUsize;

use super::ops::{Class, Local, Op, Ops, Outcome, Request};
use super::owner::{Cut, Shape, Storages, open, stop};
use super::owner_tests::Scratch;
use super::sim::Sim;
use super::timed::{Bounds, Ends, Mode, Row, Sample, run};
use crate::net::{arm24, arm25};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::seeded::SplitMix64;

const SEED: u64 = 6;

fn var<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

fn ticks(clock: libc::clockid_t) -> u64 {
    crate::storage::os::clock_ticks(clock).expect("a clock")
}

/// The classes of `verification/measurement/targets/workload-ebs.json`.
fn classes() -> Vec<Class> {
    let body = [8192, 15743, 241_011, 8076];
    let metadata = [48, 48, 48, 0];
    (0..4)
        .map(|at| Class {
            metadata: metadata[at],
            body: body[at],
        })
        .collect()
}

fn bounds(concurrency: usize, filling: bool) -> Bounds {
    Bounds {
        concurrency: NonZeroUsize::new(concurrency).expect("a concurrency"),
        cut_us: u64::MAX,
        cut: "limit",
        phase: "hitprof",
        filling,
        ends: Ends::AtPoll,
    }
}

fn clock_us() -> Option<u64> {
    super::measure::clock_us()
}

fn request(op: Op, key: u64) -> Row {
    Row {
        offset_us: None,
        request: Request {
            op,
            key,
            version: 1,
            class: (key % 4) as usize,
        },
    }
}

/// `count` gets over the keys of `class` (every key for `None`) in a seeded order, repeated in that order.
fn gets(keys: u64, class: Option<usize>, count: usize) -> Vec<Row> {
    let mut picked: Vec<u64> = (0..keys)
        .filter(|key| class.is_none_or(|class| (key % 4) as usize == class))
        .collect();
    let mut stream = SplitMix64::new(0x6869_7470_726f_6600);
    for at in (1..picked.len()).rev() {
        let other = (stream.next_u64() % (at as u64 + 1)) as usize;
        picked.swap(at, other);
    }
    (0..count)
        .map(|at| request(Op::Get, picked[at % picked.len()]))
        .collect()
}

fn load<O: Ops>(ops: &mut O, classes: &[Class], keys: u64) {
    let rows: Vec<Row> = (0..keys).map(|key| request(Op::Fill, key)).collect();
    let mut clock = clock_us;
    let (mut acked, mut other) = (0u64, 0u64);
    let mut take = |sample: Sample| -> Result<(), Cut> {
        match sample.outcome {
            Outcome::Acked => acked += 1,
            _ => other += 1,
        }
        Ok(())
    };
    let ran = run(
        ops,
        &mut clock,
        (&rows, classes),
        Mode::Closed,
        bounds(8, true),
        &mut take,
    );
    let ran = ran.map_err(|cut| cut.what);
    println!("HITPROF25 mode=load keys={keys} acked={acked} other={other} ran={ran:?}");
    assert!(ran.is_ok() && acked == keys && other == 0);
}

pub(crate) fn hitprof25() {
    let keys: u64 = var("HITPROF_KEYS", 1024);
    let classes = classes();
    let mean = (classes.iter()).map(|class| (class.metadata + class.body) as u64);
    let mean = mean.sum::<u64>() / 4;
    let gib: u64 = var("HITPROF_GIB", ((keys * mean * 10 / 6) >> 30) + 1);
    let conc: usize = var("HITPROF_CONC", 8);
    let hits: usize = var("HITPROF_HITS", 20_000);
    let passes: u64 = var("HITPROF_PASSES", 5);
    let pick: String = var("HITPROF_CLASS", "0".to_owned());
    let arm: String = var("HITPROF_ARM", "tree".to_owned());
    let shape = Shape {
        bytes: gib << 30,
        keys,
        classes: classes.clone(),
        concurrency: 8,
        record: None,
        cpus: None,
    };
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    println!("HITPROF25 mode=shape values={:?}", shape.values());
    {
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).expect("a reader");
        load(&mut ops, &shape.classes, keys);
    }
    {
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).expect("a reader");
        let rows = gets(keys, pick.parse::<usize>().ok(), hits);
        for pass in 0..passes {
            arm24::reset();
            arm25::reset();
            let mut clock = clock_us;
            let (mut got, mut other, mut bytes) = (0u64, 0u64, 0u64);
            let mut take = |sample: Sample| -> Result<(), Cut> {
                match sample.outcome {
                    Outcome::Hit => {
                        got += 1;
                        bytes += sample.bytes;
                    }
                    _ => other += 1,
                }
                Ok(())
            };
            let from = (
                ticks(libc::CLOCK_MONOTONIC),
                ticks(libc::CLOCK_THREAD_CPUTIME_ID),
            );
            let ran = run(
                &mut ops,
                &mut clock,
                (&rows, &shape.classes),
                Mode::Closed,
                bounds(conc, false),
                &mut take,
            );
            let wall = ticks(libc::CLOCK_MONOTONIC) - from.0;
            let cpu = ticks(libc::CLOCK_THREAD_CPUTIME_ID) - from.1;
            let ran = ran.map_err(|cut| cut.what);
            let per = |sum: u64| sum as f64 / got.max(1) as f64;
            println!(
                "HITPROF25 mode=hit arm={arm} class={pick} conc={conc} keys={keys} pass={pass} hits={got} other={other} bytes={bytes} poll_ns_per_hit={:.1} polls_per_hit={:.4} device_ns_per_hit={:.1} device_writes={} terminals={} hints24={} hints25={} bursts25={} hist={:?} cpu_ns_per_hit={:.1} wall_ns_per_hit={:.1} ran={ran:?}",
                per(arm25::POLL_TICKS.get()),
                per(arm25::POLLS.get()),
                per(arm24::FLUSH_TICKS.get()),
                arm24::FLUSHED.get(),
                arm24::TERMINALS.get(),
                arm24::HINTS.get(),
                arm25::HINTS.get(),
                arm25::BURSTS.get(),
                arm25::HIST.get(),
                per(cpu),
                per(wall),
            );
            assert!(ran.is_ok() && other == 0 && got == hits as u64);
        }
    }
    stop(&mut rig, tenure).expect("a stop");
}
