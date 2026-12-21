//! The probe compares warm-attach outcomes across fill-time and load-time clock readings.

use std::time::{Duration, Instant};

use super::*;
use crate::storage::os::clock_ticks;
use crate::storage::portable::outside_reader_tests::{Daemon, OrderedClock, number, shipped};
use crate::storage::portable::scripted::TEST_EARLIEST;
use crate::storage::portable::{PhysicalClock, Reading, Trust, Untrusted};
use crate::storage::recovery::Labeled;
use crate::storage::volume::clock::Clock;

const WIDTH: u64 = 2_000_000;
const SECOND: u64 = 1_000_000_000;

fn trusted(earliest: u64) -> Reading {
    Reading {
        earliest,
        latest: earliest + WIDTH,
        trust: Trust::Trusted,
    }
}

fn scripted(reading: Option<Reading>) -> Box<dyn PhysicalClock> {
    let (clock, script) = ScriptedClock::with_script();
    script.queue(reading.as_slice());
    clock
}

struct Pool {
    store: Media,
    named: NamedCheckpoint,
    layout: Layout,
    pairs: Vec<(u64, u32)>,
    absent: u64,
}

fn pool(fills: &[Option<Reading>]) -> Pool {
    let storage = storage_with(|volume| volume.metadata_commands = 2);
    let layout = layout(2);
    let store = media(crate::storage::volume_fixture::MEDIA);
    let buffers = arena_maintaining(2, crate::storage::volume_fixture::maintenance_len());
    let authority = crate::storage::ServingAuthority::fixture().laid_out(layout);
    let mut dev = Device::attached(&storage, &buffers, Rc::clone(&store), authority);
    let mut absent = 0;
    for (at, reading) in fills.iter().enumerate() {
        let n = u8::try_from(at + 1).expect("a count of keys");
        dev.volume.clock = Clock::new(scripted(*reading));
        let body = vec![n; 40];
        drop(
            crate::storage::publication_tests::publish(&storage, &mut dev, &key(n), &body).unwrap(),
        );
        let mut budget = crate::storage::budget::WorkBudget::new(1 << 20);
        storage
            .service_fills(crate::index::ShardIndex(0), 8, &mut budget)
            .unwrap();
        absent += dev.volume.report().clock.absent.total();
    }
    storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(&storage);
    assert_eq!(entries.len(), fills.len());
    let session = dev.volume.authority.session().get();
    let mut possible = PossiblyNamed::new((shard(), session), layout, None);
    let checkpoint = Checkpoint {
        shard: shard(),
        session,
        capture: 9,
    };
    let mut stage = StagedCheckpoint::new(
        (Crc32c::detect(), dev.volume.metadata.area.block_write()),
        &mut possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    for unit in 0..stage.units().len() as u32 {
        dev.volume
            .stage_unit_write(&possible, &mut stage, unit)
            .unwrap();
        let mut out = Vec::with_capacity(16);
        (0..1000)
            .find_map(|_| {
                crate::storage::volume_fixture::step(&mut dev.volume, &dev.control, &mut out);
                dev.volume.take_unit()
            })
            .expect("the unit write ends");
    }
    let pairs = entries
        .iter()
        .map(|entry| (entry.deadline_ns, entry.lifetime_ms))
        .collect();
    Pool {
        store,
        named: stage.named(),
        layout,
        pairs,
        absent,
    }
}

struct Opened {
    outcome: MetadataOutcome,
    readiness: State,
    report: WarmReport,
    whole: u32,
    missing: u32,
    other: u32,
    took: Duration,
}

fn opened(
    pool: &Pool,
    clock: Box<dyn PhysicalClock>,
    (built, wait, limit): (Instant, Duration, Duration),
) -> Opened {
    let (named, layout, count) = (pool.named, pool.layout, pool.pairs.len());
    let copy: Media = Rc::new(std::cell::RefCell::new(pool.store.borrow().clone()));
    relaunched_under(
        sourced(),
        (&copy, 1, true),
        Labeled::Shared,
        |session| {
            WarmSource::new(
                &manifest(named, 0, &[], session.generation().get()),
                layout,
                session,
                &fenced(&[]),
            )
        },
        |storage, volume, control| {
            volume.clock = Clock::new(clock);
            std::thread::sleep(wait);
            load(volume, control);
            while volume.readiness().initializing() && built.elapsed() < limit {
                std::thread::sleep(Duration::from_micros(500));
                load(volume, control);
            }
            let mut opened = Opened {
                outcome: volume.metadata_outcome(),
                readiness: volume.readiness(),
                report: volume.recovery_report().warm,
                whole: 0,
                missing: 0,
                other: 0,
                took: built.elapsed(),
            };
            if opened.readiness != State::Loaded {
                return opened;
            }
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            for at in 0..count {
                let n = u8::try_from(at + 1).expect("a count of keys");
                match lookup(&mut reader, &key(n), 4) {
                    Ok(lease) => {
                        let delivered = read_back(volume, control, &lease);
                        let expected = [&key(n)[..4], &[n; 40][..]].concat();
                        if delivered.status == ReadStatus::Complete && delivered.bytes == expected {
                            opened.whole += 1;
                        } else {
                            opened.other += 1;
                        }
                    }
                    Err(LookupError::Missing) => opened.missing += 1,
                    Err(_) => opened.other += 1,
                }
            }
            opened
        },
    )
}

fn line(opened: &Opened) -> String {
    let report = &opened.report;
    format!(
        "outcome={:?} readiness={:?} cause={:?} reason={:?} installed={} omitted={} whole={} missing={} other={}",
        opened.outcome,
        opened.readiness,
        report.cause,
        report.reason.map(|reason| reason.to_string()),
        report.installed,
        report.omitted,
        opened.whole,
        opened.missing,
        opened.other
    )
}

#[test]
fn outside_probe_a_warm_open_under_each_clock() {
    if std::env::var_os("OUTSIDE_CLOCK_MATRIX").is_none() {
        return;
    }
    let at = Some(trusted(TEST_EARLIEST));
    let width = sourced().clock.max_uncertainty_ns;
    let wide = Reading {
        earliest: TEST_EARLIEST,
        latest: TEST_EARLIEST + width + 1,
        trust: Trust::Trusted,
    };
    let fills: [(&str, [Option<Reading>; 3]); 4] = [
        ("trusted", [at; 3]),
        ("untrusted", [None; 3]),
        ("mixed", [at, None, at]),
        ("wide", [Some(wide); 3]),
    ];
    let untrusted = |cause| Some(Reading::untrusted(cause));
    let loads: [(&str, Option<Reading>); 13] = [
        ("trusted", at),
        ("trusted+1h", Some(trusted(TEST_EARLIEST + 3_600 * SECOND))),
        (
            "trusted+40d",
            Some(trusted(TEST_EARLIEST + 40 * 86_400 * SECOND)),
        ),
        (
            "trusted+60d",
            Some(trusted(TEST_EARLIEST + 60 * 86_400 * SECOND)),
        ),
        ("no-reading", None),
        ("Missing", untrusted(Untrusted::Missing)),
        ("Unknown", untrusted(Untrusted::Unknown)),
        ("NoWriterUpdate", untrusted(Untrusted::NoWriterUpdate)),
        ("Stale", untrusted(Untrusted::Stale)),
        ("MarkerMismatch", untrusted(Untrusted::MarkerMismatch)),
        ("UnorderedWriter", untrusted(Untrusted::UnorderedWriter)),
        ("wide", Some(wide)),
        ("behind", Some(trusted(TEST_EARLIEST - 10 * SECOND))),
    ];
    println!("OUTSIDE matrix contract max_uncertainty_ns={width}");
    for (fill, readings) in fills {
        let pool = pool(&readings);
        println!(
            "OUTSIDE matrix fill={fill} absent_counted={} pairs={:?}",
            pool.absent, pool.pairs
        );
        for (load, reading) in loads {
            let (clock, script) = ScriptedClock::with_script();
            script.queue(reading.as_slice());
            script.observe(|| 0);
            let opened = opened(
                &pool,
                clock,
                (Instant::now(), Duration::ZERO, Duration::ZERO),
            );
            println!(
                "OUTSIDE matrix fill={fill} load={load} reads={} {}",
                script.observed().len(),
                line(&opened)
            );
        }
    }
}

#[test]
fn outside_probe_a_warm_open_reads_the_segment() {
    let (Some(directory), Ok(reader)) = (
        std::env::var_os("OUTSIDE_CLOCK_DIR").map(std::path::PathBuf::from),
        std::env::var("OUTSIDE_CLOCK_OPEN"),
    ) else {
        return;
    };
    let period = Duration::from_millis(number("OUTSIDE_CLOCK_PERIOD_MS", 1000));
    let trials = number("OUTSIDE_CLOCK_TRIALS", 40);
    let shift = number("OUTSIDE_CLOCK_SHIFT", 0);
    let delays = std::env::var("OUTSIDE_CLOCK_DELAYS_MS").unwrap_or_else(|_| "0,220,1100".into());
    let awaits = std::env::var_os("OUTSIDE_CLOCK_AWAIT").is_some();
    let daemon = Daemon::start(&directory, period);
    let now = clock_ticks(libc::CLOCK_REALTIME).expect("the realtime clock");
    let pool = pool(&[Some(trusted(now - WIDTH / 2)); 3]);
    println!(
        "OUTSIDE open reader={reader} awaits={awaits} period_ms={} trials={trials} shift={shift} pairs={:?}",
        period.as_millis(),
        pool.pairs
    );
    let base = Instant::now();
    for delay in delays.split(',') {
        let delay = Duration::from_millis(delay.parse().expect("a delay in milliseconds"));
        let mut tally = std::collections::BTreeMap::<String, u32>::new();
        let mut took = Vec::new();
        for trial in 0..trials {
            let part = (trial as f64 + shift as f64 / 3.0) / trials as f64;
            let phase = period.mul_f64(part);
            let cycles = (base.elapsed().as_nanos() / period.as_nanos()) as u32;
            let mut start = base + period * cycles + phase;
            if start < Instant::now() {
                start += period;
            }
            std::thread::sleep(start.saturating_duration_since(Instant::now()));
            let clock: Box<dyn PhysicalClock> = if reader == "shipped" {
                Box::new(shipped(&daemon.segment, &daemon.marker))
            } else {
                Box::new(OrderedClock::open(&daemon.segment, &daemon.marker))
            };
            let built = Instant::now();
            if awaits {
                let mut twin = OrderedClock::open(&daemon.segment, &daemon.marker);
                let waiting = Trust::Untrusted(Untrusted::NoWriterUpdate);
                let defers = move || built.elapsed() < 2 * period && twin.read().trust == waiting;
                crate::storage::volume::warm::DEFER
                    .with(|defer| defer.replace(Some(Box::new(defers))));
            }
            let opened = opened(&pool, clock, (built, delay, 3 * period));
            crate::storage::volume::warm::DEFER.with(|defer| defer.replace(None));
            took.push(opened.took.as_micros() as u64);
            *tally.entry(line(&opened)).or_default() += 1;
        }
        took.sort_unstable();
        let at = |part: usize| took[(took.len() - 1) * part / 100];
        println!(
            "OUTSIDE open reader={reader} awaits={awaits} delay_ms={} took us min={} p50={} p90={} max={} mean={}",
            delay.as_millis(),
            at(0),
            at(50),
            at(90),
            at(100),
            took.iter().sum::<u64>() / took.len() as u64
        );
        for (line, count) in tally {
            println!(
                "OUTSIDE open reader={reader} awaits={awaits} delay_ms={} count={count} {line}",
                delay.as_millis()
            );
        }
    }
    println!("OUTSIDE open snapshots={}", daemon.stop());
}
