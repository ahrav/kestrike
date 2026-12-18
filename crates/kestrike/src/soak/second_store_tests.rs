//! A second soak store over a shared-reach volume that another store formatted.

use std::cell::Cell;
use std::rc::Rc;

use super::bound::{composed, tenure};
use super::monitor_tests::fixture;
use super::store::tests::{remove, state};
use super::store::{Opened, open, reach};
use super::{SMOKE, Soak, SoakConfig, SoakFailure};
use crate::bind::{DeviceKind, NvmeBinding, OwnerLock};
use crate::failover::evidence::Pair;
use crate::failover::records::Reach;
use crate::storage::device::sim::{Media, media, sim_attached};
use crate::storage::gate_fixture::{
    Control, OwnerClock, Strategy, bounds_with, foreign, limits, own, registry, reserving_as,
};
use crate::storage::volume_fixture::{BUFFER, DEPTH, MEDIA, TICK, config_for, facts};
use crate::storage::{EngineBudget, FormatId, MetadataOutcome, Operation, Volume};

const CONFIG: SoakConfig = SoakConfig {
    seed: 0x5EED,
    keys: std::num::NonZeroU8::new(16).unwrap(),
    body_cap: 40_000,
    capacity: 8,
    pressure: 2,
    cut_every: 8,
    ..SMOKE
};

const STEPS: usize = 600;

#[derive(Debug)]
struct Run {
    failure: Option<SoakFailure>,
    line: String,
    writes: usize,
    format: Option<FormatId>,
    /// The store's `attempts` value at session open.
    attempts: u32,
    /// The soak's keys that a lookup through a fresh registration finds after the close.
    resident: Vec<u8>,
    table: String,
}

impl Run {
    fn code(&self, reason: &str) -> bool {
        self.line
            .contains(&format!("\"reason_code\": \"{reason}\""))
    }

    fn stale(&self) -> bool {
        self.failure
            == Some(SoakFailure::Metadata {
                outcome: MetadataOutcome::StaleSession,
            })
    }
}

/// An `ebs` binding of the multi-attach device ID, whose reach is shared.
fn shared() -> NvmeBinding {
    let serial = crate::bind::serial_of("vol-0a").unwrap();
    super::bound_tests::binding(DeviceKind::Ebs, 0x8061, &serial)
}

fn scratch(name: &str) -> (std::path::PathBuf, OwnerLock) {
    let state = state(name);
    let lock = OwnerLock::acquire(&state).unwrap();
    (state, lock)
}

fn run(lock: &mut OwnerLock, device: &Media, table: &Control, host: (Pair, u16)) -> Run {
    run_driven(lock, device, table, host, 1 << 40, &mut |_, _| {})
}

fn run_driven(
    lock: &mut OwnerLock,
    device: &Media,
    table: &Control,
    (pair, cntlid): (Pair, u16),
    window: u64,
    each: &mut dyn FnMut(usize, &Cell<u64>),
) -> Run {
    let bound = shared();
    assert_eq!(reach(&bound), Reach::Shared);
    let Opened {
        session,
        mut client,
        read,
    } = open(lock, &bound).unwrap();
    let attempts = read.read().value().attempts;
    let reservations = crate::storage::ReservationLimits::new(3, 2, 10, 20).unwrap();
    let (records, kept) = composed(Reach::Shared, &mut client, read, Some(reservations));
    assert!(records.is_none(), "a shared run holds no store handle");
    assert_eq!(kept, Some(reservations));
    let (storage, _) = fixture();
    let arena = crate::storage::volume_fixture::pools_with(
        crate::storage::test_platform::TestPlatform::heap(4096),
        (16, BUFFER),
        (8, BUFFER),
        crate::storage::owner_fixture::HARDWARE_UNIT,
        2,
    );
    let (inner, control) = sim_attached(config_for(7), Rc::clone(device), facts(BUFFER));
    let disk = reserving_as(inner, table, pair, cntlid);
    let now = Rc::new(Cell::new(0));
    let clock = OwnerClock {
        strategy: Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        },
        now: Rc::clone(&now),
    };
    let bounds = bounds_with(limits(), window, 0);
    let authority = tenure(bounds, session, pair, Box::new(clock), None);
    let volume = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        authority,
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, CONFIG, Vec::new());
    soak.device = Some(control.clone());
    for step in 0..STEPS {
        each(step, &now);
        let _ = soak.step();
        if soak.failure().is_some() {
            break;
        }
    }
    let format = soak.volume.format_id();
    let ended = soak.close();
    let resident = storage.register().ok().map_or_else(Vec::new, |mut reader| {
        (0..CONFIG.keys.get())
            .filter(|&n| {
                reader
                    .lookup(&super::key(n), super::TRIES, &mut super::budget())
                    .is_ok()
            })
            .collect()
    });
    let text = String::from_utf8(ended.receipt.clone()).unwrap();
    Run {
        failure: ended.failure,
        line: text.lines().last().unwrap_or_default().to_owned(),
        writes: control.accepted(Operation::Write),
        format,
        attempts,
        resident,
        table: table_text(table),
    }
}

fn table_text(table: &Control) -> String {
    let registry = table.borrow();
    let entries: Vec<String> = registry
        .entries
        .iter()
        .map(|entry| {
            let host = if entry.pair.exhid == own().exhid {
                "first"
            } else {
                "second"
            };
            format!("{host}{}", if entry.holder { "*" } else { "" })
        })
        .collect();
    format!("rtype={} [{}]", registry.rtype, entries.join(","))
}

fn row(scene: &str, store: &str, at: usize, run: &Run) {
    let reason = ["opened fresh", "opened cold"]
        .into_iter()
        .find(|reason| run.code(reason))
        .unwrap_or("none");
    println!(
        "ROW scene={scene} store={store} run={at} E={} failure={:?} reason={reason:?} writes={} format={:?} resident={} table={}",
        run.attempts,
        run.failure,
        run.writes,
        run.format.map(|id| id.0[0]),
        run.resident.len(),
        run.table
    );
}

const FIRST: (u16, &str) = (10, "first");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Second {
    SamePair,
    OtherPairBehindTheEnd,
    OtherPairBeside,
}

fn end_first_registration(table: &Control) {
    let mut registry = table.borrow_mut();
    let held = registry
        .entries
        .iter()
        .any(|entry| entry.holder && entry.pair.exhid == own().exhid);
    registry
        .entries
        .retain(|entry| entry.pair.exhid != own().exhid);
    if held {
        registry.rtype = 0;
    }
}

fn measure(scene: Second, first_runs: usize) -> (usize, Run, Run) {
    let name = format!("second-store-{scene:?}-{first_runs}").to_lowercase();
    let text = format!("{scene:?}/{first_runs}");
    let device = media(MEDIA);
    let table = registry();
    let (first_state, mut first) = scratch(&format!("{name}-first"));
    let mut format = None;
    for at in 0..first_runs {
        let run = run(&mut first, &device, &table, (own(), FIRST.0));
        row(&text, FIRST.1, at, &run);
        assert_eq!(run.failure, None, "{run:?}");
        format = format.or(run.format);
        assert_eq!(run.format, format, "{run:?}");
    }
    let (second_state, mut second) = scratch(&format!("{name}-second"));
    let pair = match scene {
        Second::SamePair => (own(), 10),
        Second::OtherPairBehindTheEnd | Second::OtherPairBeside => (foreign(), 11),
    };
    let mut at = 0;
    if scene == Second::OtherPairBehindTheEnd {
        end_first_registration(&table);
    }
    if scene == Second::OtherPairBeside {
        for _ in 0..=first_runs {
            let run = run(&mut second, &device, &table, pair);
            row(&text, "second", at, &run);
            assert!(run.failure.is_some() && !run.stale(), "{run:?}");
            assert_eq!(run.writes, 0, "{run:?}");
            at += 1;
        }
        let beside = run(&mut first, &device, &table, (own(), FIRST.0));
        row(&text, "first-beside", 0, &beside);
        end_first_registration(&table);
    }
    let mut refused = 0;
    let admitted = loop {
        let run = run(&mut second, &device, &table, pair);
        row(&text, "second", at, &run);
        at += 1;
        if !run.stale() {
            break run;
        }
        assert_eq!(run.writes, 0, "a refused run writes nothing: {run:?}");
        refused += 1;
        assert!(refused <= 4 * first_runs + 4, "never admitted");
    };
    let again = run(&mut first, &device, &table, (own(), FIRST.0));
    row(&text, "first-again", 0, &again);
    if scene == Second::SamePair {
        for turn in 1..=4 {
            let (store, lock) = match turn % 2 {
                1 => ("first-again", &mut first),
                _ => ("second-again", &mut second),
            };
            let mut tries = 0;
            loop {
                let run = run(lock, &device, &table, (own(), FIRST.0));
                row(&text, store, turn * 10 + tries, &run);
                tries += 1;
                if !run.stale() || tries > 3 {
                    break;
                }
            }
        }
    }
    drop((first, second));
    remove(&first_state);
    remove(&second_state);
    assert_eq!(admitted.format, format, "{admitted:?}");
    (refused, admitted, again)
}

#[test]
fn research_a_second_store_is_admitted_once_its_bumps_pass_the_roots_session() {
    for scene in [
        Second::SamePair,
        Second::OtherPairBehindTheEnd,
        Second::OtherPairBeside,
    ] {
        for first_runs in [1, 2, 3, 5] {
            let (refused, admitted, again) = measure(scene, first_runs);
            println!(
                "SUMMARY scene={scene:?} first_runs={first_runs} stale_refusals={refused} admitted_failure={:?} admitted_cold={} admitted_writes={} admitted_resident={} first_again={:?}",
                admitted.failure,
                admitted.code("opened cold"),
                admitted.writes,
                admitted.resident.len(),
                again.failure
            );
        }
    }
}

fn foreign_registrant(holder: bool) -> crate::failover::evidence::Registrant {
    crate::failover::evidence::Registrant {
        cntlid: 11,
        holder,
        pair: foreign(),
    }
}

#[derive(Debug, Clone, Copy)]
enum Beside {
    Nothing,
    Registrant,
    Holder,
}

fn beside(name: &str, change: Beside, at: usize) -> Run {
    let device = media(MEDIA);
    let table = registry();
    let (state, mut lock) = scratch(name);
    let changed = Rc::clone(&table);
    let run = run_driven(
        &mut lock,
        &device,
        &table,
        (own(), FIRST.0),
        1_000,
        &mut |step, now| {
            now.set(now.get() + 5);
            if step == at {
                let mut registry = changed.borrow_mut();
                match change {
                    Beside::Nothing => {}
                    Beside::Registrant => registry.entries.push(foreign_registrant(false)),
                    Beside::Holder => {
                        for entry in &mut registry.entries {
                            entry.holder = false;
                        }
                        registry.entries.push(foreign_registrant(true));
                    }
                }
            }
        },
    );
    drop(lock);
    remove(&state);
    run
}

#[test]
fn research_a_shared_run_beside_another_host_s_registration() {
    for change in [Beside::Nothing, Beside::Registrant, Beside::Holder] {
        let mut tally = std::collections::BTreeMap::<String, usize>::new();
        for at in (100..600).step_by(10) {
            let name = format!("shared-beside-{change:?}-{at}").to_lowercase();
            let run = beside(&name, change, at);
            let failure = match run.failure {
                Some(SoakFailure::Fill { .. }) => "Fill".to_owned(),
                failure => format!("{failure:?}"),
            };
            *tally.entry(failure).or_default() += 1;
        }
        println!("BESIDE change={change:?} tally={tally:?}");
    }
}

#[test]
fn research_one_shared_run_beside_a_registrant_in_full() {
    for at in [300, 570, 580, 590] {
        let run = beside(&format!("shared-beside-full-{at}"), Beside::Registrant, at);
        println!("FULL at={at} failure={:?} line={}", run.failure, run.line);
    }
}
