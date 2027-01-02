//! Soak cases on a simulated disk that one host reaches.

use std::cell::Cell;
use std::rc::Rc;

use super::bound::tenure;
use super::monitor_tests::{SimSoak, captured_reads, fixture, held_first};
use super::store::tests::{remove, state};
use super::store::{Shared, open_shared as open};
use super::{
    AbortSite, Aborted, FillCause, PLANT_NO_READ, SMOKE, Soak, SoakConfig, SoakFailure, Witnesses,
};
use crate::bind::{DeviceKind, NvmeBinding, OwnerLock};
use crate::failover::records::{Label, LabelState, Reach, ShardRecord};
use crate::failover::serving::Cause;
use crate::host::renewal::Renewal;
use crate::storage::device::BlockWrite;
use crate::storage::device::sim::{Media, media, sim_attached};
use crate::storage::gate_fixture::{OwnerClock, Strategy, bounds_with, limits, own};
use crate::storage::owner_fixture::{last_read, read_tokens, write_tokens, writes_logged_from};
use crate::storage::volume_fixture::{BUFFER, DEPTH, MEDIA, OneBlock, TICK, config_for, facts};
use crate::storage::{
    EngineBudget, FormatId, IO_UNIT, LookupError, MetadataOutcome, Operation, Readiness, Volume,
};

type Opened = super::store::Opened<Shared, Shared>;

const CONFIG: SoakConfig = SoakConfig {
    seed: 0x5EED,
    keys: std::num::NonZeroU8::new(16).unwrap(),
    body_cap: 40_000,
    capacity: 8,
    pressure: 2,
    cut_every: 8,
    ..SMOKE
};

const WIDE: u64 = 1 << 40;

const WINDOW: u64 = 10_000;

const SERIAL: &str = "AWS1F2E3D4C5B6A7980";

/// An `ebs` binding carries the serial its volume ID names, as the identity row's serial rule requires; the local
/// kinds carry [`SERIAL`].
fn binding(kind: DeviceKind, device: u16) -> NvmeBinding {
    let ebs = crate::bind::serial_of("vol-0a").unwrap();
    let serial = if kind == DeviceKind::Ebs {
        &ebs
    } else {
        SERIAL
    };
    super::bound_tests::binding(kind, device, serial)
}

fn nvme() -> NvmeBinding {
    binding(DeviceKind::Nvme, 0xcd01)
}

#[derive(Debug)]
struct Run {
    failure: Option<SoakFailure>,
    line: String,
    cuts: Vec<String>,
    witnesses: Witnesses,
    windows: u64,
    writes: usize,
    /// The reads the volume ended `Cancelled`, over its life.
    reads_cancelled: u64,
    readiness: Readiness,
    format: Option<FormatId>,
    label: Option<Label>,
    /// The shard record's `E` after the close, then the `E` of the run's session.
    attempts: (u32, u32),
    /// The soak's keys that a lookup through a fresh registration finds after the close, or `None` where the
    /// storage refuses the registration.
    resident: Option<Vec<u8>>,
    /// `missing` is `None` if reader registration fails. Otherwise, it lists the soak key indices for which the same
    /// reader used for `resident` returned `Err(LookupError::Missing)`.
    missing: Option<Vec<u8>>,
    write_ends: (u64, u64),
    /// Whether the close drained the volume. A close that retains it is no pass, whatever `failure` reads.
    drained: bool,
}

struct Scene<'r, 'c, 's, 'a> {
    soak: SimSoak<'s, 'a>,
    records: &'r mut Renewal<'c>,
    now: Rc<Cell<u64>>,
}

impl Scene<'_, '_, '_, '_> {
    fn step(&mut self) {
        let _ = self.soak.step_with(Some(&mut *self.records));
    }

    fn step_at_zero_age(&mut self) {
        step_at_zero_age(&mut self.soak, Some(&mut *self.records));
    }

    fn until(&mut self, steps: usize, done: impl Fn(&SimSoak<'_, '_>) -> bool) -> bool {
        for _ in 0..steps {
            if done(&self.soak) {
                return true;
            }
            self.step();
        }
        done(&self.soak)
    }
}

fn lifecycle(receipt: &[u8]) -> String {
    let text = String::from_utf8(receipt.to_vec()).unwrap();
    text.lines().last().unwrap().to_owned()
}

/// With `AGE_FILL` set to zero, `advance` restarts the open fill's age.
fn step_at_zero_age(soak: &mut SimSoak<'_, '_>, records: Option<&mut Renewal<'_>>) {
    super::AGE_FILL.set(Some(std::time::Duration::ZERO));
    let _ = soak.step_with(records);
    super::AGE_FILL.set(None);
}

fn shard_now(lock: &OwnerLock) -> ShardRecord {
    super::store::tests::shard_record(lock.state_dir())
}

thread_local! {
    /// `(n, at)`: the serving clock's `n`th reading from the arming sets the scene's time to `at` ahead of that
    /// reading.
    static STEP_AT: Cell<Option<(u32, u64)>> = const { Cell::new(None) };
    /// The serving clock runs the hook just before its next sample.
    static AT_READING: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    /// The serving clock's samples fail and it reports a suspend, until the authority acknowledges the suspend.
    static SUSPEND: Cell<bool> = const { Cell::new(false) };
}

struct Stepped(OwnerClock);

impl crate::storage::ServingClock for Stepped {
    fn now_us(&self) -> Option<u64> {
        if let Some(step) = AT_READING.take() {
            step();
        }
        if let Some((n, at)) = STEP_AT.get() {
            if n <= 1 {
                self.0.now.set(at);
                STEP_AT.set(None);
            } else {
                STEP_AT.set(Some((n - 1, at)));
            }
        }
        if SUSPEND.get() {
            return None;
        }
        self.0.now_us()
    }

    fn clear_suspend(&mut self) {
        SUSPEND.set(false);
    }

    fn suspended(&self) -> bool {
        SUSPEND.get()
    }
}

/// Arms the serving clock to report a suspend at its `n`th reading from here.
fn suspend_at_reading(n: u32) {
    AT_READING.set(Some(Box::new(move || match n {
        0 | 1 => SUSPEND.set(true),
        _ => suspend_at_reading(n - 1),
    })));
}

/// Whether the reading that [`suspend_at_reading`] armed was taken and the authority withdrew for the suspend it
/// reported.
fn suspend_seen(soak: &SimSoak<'_, '_>) -> bool {
    AT_READING.take().is_none()
        && !SUSPEND.get()
        && soak.volume.authority_withdrawal() == Some(Cause::Suspend)
}

fn run_over(
    lock: &mut OwnerLock,
    device: &Media,
    window: u64,
    drive: impl FnOnce(&mut Scene<'_, '_, '_, '_>, &mut OwnerLock),
) -> Result<Run, String> {
    run_with(lock, device, (window, None), drive)
}

struct Attached<'s> {
    storage: &'s crate::storage::Storage<crate::storage::owner_fixture::TestPlatform>,
    control: crate::storage::owner_fixture::SimControl,
    taken: u32,
}

fn attached_over<R>(
    lock: &mut OwnerLock,
    device: &Media,
    window: u64,
    run: impl FnOnce(Scene<'_, '_, '_, '_>, &mut OwnerLock, Attached<'_>) -> R,
) -> Result<R, String> {
    let _gated = crate::storage::gated();
    let Opened {
        session,
        mut client,
        read,
        ..
    } = open(lock, &nvme())?;
    let taken = read.read().value().attempts;
    let (storage, arena) = fixture();
    let (disk, control) = sim_attached(config_for(7), Rc::clone(device), facts(BUFFER));
    control.state_single_reach(own(), Reach::Instance);
    let now = Rc::new(Cell::new(0));
    let clock = Stepped(OwnerClock {
        strategy: Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        },
        now: Rc::clone(&now),
    });
    let mut records = Renewal::new(&mut client);
    if let Some(foreign) = FOREIGN.take() {
        records.enroll(Some(foreign));
    } else if !UNENROLLED.get() {
        records.enroll(Some(read));
    }
    let bounds = bounds_with(limits(), window, 0);
    let authority = tenure(bounds, session, own(), Box::new(clock), Some(&records));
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
    let scene = Scene {
        soak,
        records: &mut records,
        now,
    };
    let attached = Attached {
        storage: &storage,
        control,
        taken,
    };
    Ok(run(scene, lock, attached))
}

/// `cut_over` drops the soak when `drive` returns, leaving commands still held by the device unapplied.
fn cut_over(
    lock: &mut OwnerLock,
    device: &Media,
    drive: impl FnOnce(&mut Scene<'_, '_, '_, '_>, &mut OwnerLock),
) -> Result<(), String> {
    attached_over(lock, device, WIDE, |mut scene, lock, _| {
        drive(&mut scene, lock)
    })
}

fn run_with(
    lock: &mut OwnerLock,
    device: &Media,
    (window, looped): (u64, Option<std::time::Duration>),
    drive: impl FnOnce(&mut Scene<'_, '_, '_, '_>, &mut OwnerLock),
) -> Result<Run, String> {
    attached_over(lock, device, window, |mut scene, lock, attached| {
        drive(&mut scene, lock);
        closed(scene, lock, attached, looped)
    })
}

fn closed(
    scene: Scene<'_, '_, '_, '_>,
    lock: &OwnerLock,
    attached: Attached<'_>,
    looped: Option<std::time::Duration>,
) -> Run {
    let Attached {
        storage,
        control,
        taken,
    } = attached;
    let Scene { soak, records, .. } = scene;
    let (readiness, format) = (soak.volume.readiness(), soak.volume.format_id());
    let (ended, witnesses, windows) = match looped {
        Some(run) => {
            let ended = super::bound::soaked(soak, run, Some(records));
            let cuts = String::from_utf8_lossy(&ended.receipt)
                .lines()
                .filter(|line| line.contains("\"cut\""))
                .count();
            let served = lifecycle(&ended.receipt).contains("served: true");
            let witnesses = Witnesses {
                served,
                ..Witnesses::default()
            };
            (ended, witnesses, cuts as u64)
        }
        None => {
            let (witnesses, windows) = (soak.witnesses(), soak.windows());
            (soak.close(), witnesses, windows)
        }
    };
    let record = shard_now(lock);
    let drained = matches!(ended.closed, super::Closed::Drained(_));
    let (super::Closed::Drained(volume) | super::Closed::Retained(volume)) = &ended.closed;
    let report = volume.report();
    let lookups = storage.register().ok().map(|mut reader| {
        (0..CONFIG.keys.get())
            .map(|n| {
                let found = reader.lookup(&super::key(n), super::TRIES, &mut super::budget());
                (n, found.map(drop))
            })
            .collect::<Vec<_>>()
    });
    let answered = |answer: fn(&Result<(), LookupError>) -> bool| {
        let keys = |lookups: &Vec<(u8, Result<(), LookupError>)>| {
            let answered = lookups.iter().filter(|(_, found)| answer(found));
            answered.map(|&(n, _)| n).collect()
        };
        lookups.as_ref().map(keys)
    };
    let resident = answered(Result::is_ok);
    let missing = answered(|found| *found == Err(LookupError::Missing));
    let cuts = String::from_utf8_lossy(&ended.receipt)
        .lines()
        .filter(|line| line.contains("\"cut\""))
        .map(str::to_owned)
        .collect();
    Run {
        failure: ended.failure,
        line: lifecycle(&ended.receipt),
        cuts,
        witnesses,
        windows,
        writes: control.accepted(Operation::Write),
        reads_cancelled: report.cancelled,
        readiness,
        format,
        label: record.label,
        attempts: (record.attempts, taken),
        resident,
        missing,
        write_ends: (report.writes_failed, report.writes_done),
        drained,
    }
}

fn soak_for(steps: usize) -> impl FnOnce(&mut Scene<'_, '_, '_, '_>, &mut OwnerLock) {
    move |scene, _| {
        for _ in 0..steps {
            scene.step();
            if scene.soak.failure().is_some() {
                break;
            }
        }
    }
}

fn scratch(name: &str) -> (std::path::PathBuf, OwnerLock) {
    let state = state(name);
    let lock = OwnerLock::acquire(&state).unwrap();
    (state, lock)
}

fn code(line: &str, reason: &str) -> bool {
    line.contains(&format!("\"reason_code\": \"{reason}\""))
}

fn aborted(key: u8, failed: bool, outstanding: u32, site: AbortSite) -> Option<Aborted> {
    Some(Aborted {
        key,
        failed,
        outstanding,
        site,
    })
}

fn unpublished(run: &Run, key: u8) -> bool {
    let missing = run.missing.as_ref();
    let missing = missing.expect("premise: the storage admits a reader behind the close");
    missing.contains(&key)
}

fn names_failure(line: &str, failure: Option<SoakFailure>) -> bool {
    line.contains(&format!("\"failure\": \"{failure:?}\", "))
}

fn root_version(area: BlockWrite) -> u16 {
    match area {
        BlockWrite::Atomic => crate::storage::RECOVERY_BLOCK_VERSION,
        BlockWrite::Sealed => crate::storage::RECOVERY_SEALED_VERSION,
    }
}

/// A root block holds its encoding version as a little-endian `u16` behind its eight-byte magic; slot A starts at
/// byte 0 of `device` and slot B at byte [`IO_UNIT`].
fn root_versions(device: &Media) -> [u16; 2] {
    let bytes = device.borrow();
    [0, IO_UNIT].map(|slot| u16::from_le_bytes([bytes[slot + 8], bytes[slot + 9]]))
}

#[test]
fn a_soak_over_a_single_reach_disk_drains_opened_fresh_and_its_next_run_opens_cold() {
    for area in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for (at, fill) in crate::storage::device::sim::Fill::ALL
            .into_iter()
            .enumerate()
        {
            let _fill = fill.hold();
            let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
            let name = format!("reach-drains-{area:?}-{at}");
            a_single_reach_soak_drains_fresh_and_then_cold(&name, area);
        }
    }
}

fn a_single_reach_soak_drains_fresh_and_then_cold(name: &str, area: BlockWrite) {
    let (state, mut lock) = scratch(name);
    let device = media(MEDIA);
    let first = run_over(&mut lock, &device, WIDE, soak_for(600)).unwrap();
    assert_eq!(first.failure, None, "{first:?}");
    assert!(
        first.line.contains("\"lifecycle\": \"drained\""),
        "{first:?}"
    );
    assert!(first.line.contains("\"failure\": \"None\""), "{first:?}");
    assert!(code(&first.line, "opened fresh"), "{first:?}");
    assert!(first.witnesses.served, "{first:?}");
    assert!(first.windows >= 8, "the run cut many windows: {first:?}");
    assert!(first.writes > 2, "fills wrote past the two RESET roots");
    let id = first.format.expect("the volume's format ID");
    assert_eq!(
        first.label,
        Some(Label {
            state: LabelState::Committed,
            id
        }),
        "the store holds the label of the roots the run formatted"
    );
    assert_eq!(
        first.attempts.0, first.attempts.1,
        "both label writes left the tenure the run's own bump committed"
    );
    assert_eq!(
        root_versions(&device),
        [root_version(area); 2],
        "{area:?}: the roots the run formatted record the area's encoding"
    );
    let second = run_over(&mut lock, &device, WIDE, soak_for(600)).unwrap();
    assert_eq!(second.failure, None, "{second:?}");
    assert!(code(&second.line, "opened cold"), "{second:?}");
    assert!(second.line.contains("\"lifecycle\": \"drained\""));
    assert_eq!(second.format, Some(id), "the roots keep their format ID");
    assert_eq!(second.label, first.label, "the label stands");
    assert_eq!(second.attempts.1, first.attempts.1 + 1);
    drop(lock);
    remove(&state);
}

struct NoRead;
impl NoRead {
    fn planted() -> Self {
        PLANT_NO_READ.set(true);
        Self
    }
}
impl Drop for NoRead {
    fn drop(&mut self) {
        PLANT_NO_READ.set(false);
    }
}

/// The planted break: a loop whose step makes no shard-record read opens no window, so the volume stays short of
/// `Live` and the run ends `NeverServing`.
#[test]
fn negative_control_a_loop_that_never_reads_the_shard_record_ends_never_serving() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-unrenewed");
    let device = media(MEDIA);
    let planted = NoRead::planted();
    let run = run_over(&mut lock, &device, WIDE, soak_for(600)).unwrap();
    drop(planted);
    assert_eq!(run.failure, Some(SoakFailure::NeverServing), "{run:?}");
    assert!(run.line.contains("\"failure\": \"Some(NeverServing)\""));
    assert!(code(&run.line, "MetadataOutcome::Bootstrapping"), "{run:?}");
    assert_eq!(run.readiness, Readiness::Loading, "{run:?}");
    assert_eq!(run.writes, 0, "no window admitted a root write");
    assert_eq!(run.label, None, "no label was enrolled");
    assert!(!run.witnesses.served);
    assert!(run.line.contains("\"lifecycle\": \"drained\""), "{run:?}");
    drop(lock);
    remove(&state);
}

/// A record window that closed while the last RESET root was in flight keeps the soak from the replay transition,
/// and the transition follows the first read that opens a window.
#[test]
fn a_closed_record_window_keeps_the_soak_from_the_replay_transition_until_a_read_opens_it() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-window");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let control = scene.soak.device.clone().unwrap();
        let mut held = None;
        for _ in 0..400 {
            scene.step();
            held = write_tokens(&control).get(1).copied();
            if let Some(token) = held {
                control.hold(token);
                break;
            }
        }
        let held = held.expect("slot B's RESET write");
        let planted = NoRead::planted();
        scene.now.set(WINDOW);
        control.release(held);
        for _ in 0..50 {
            scene.step();
        }
        assert_eq!(scene.soak.metadata_outcome(), MetadataOutcome::Open);
        assert_eq!(
            scene.soak.volume.readiness(),
            Readiness::Loaded,
            "held short"
        );
        assert_eq!(scene.soak.failure(), None);
        assert_eq!(
            shard_now(lock).label.map(|label| label.state),
            Some(LabelState::Pending),
            "the closed window admits no label commit"
        );
        drop(planted);
        scene.step();
        assert_eq!(scene.soak.volume.readiness(), Readiness::Live);
        assert_eq!(
            shard_now(lock).label.map(|label| label.state),
            Some(LabelState::Committed)
        );
        for _ in 0..200 {
            scene.step();
        }
    })
    .unwrap();
    assert_eq!(run.failure, None, "{run:?}");
    assert!(code(&run.line, "opened fresh"), "{run:?}");
    drop(lock);
    remove(&state);
}

/// The run ends with `SoakFailure::Label` when the pending label's ID differs from the volume's format ID. The store
/// retains the pending label.
#[test]
fn a_pending_label_of_another_format_id_ends_label_and_the_store_commits_nothing() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-pending-other-id");
    let device = media(MEDIA);
    let other = FormatId([7; 16]);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let control = scene.soak.device.clone().unwrap();
        let mut held = None;
        for _ in 0..400 {
            scene.step();
            held = write_tokens(&control).get(1).copied();
            if let Some(token) = held {
                control.hold(token);
                break;
            }
        }
        let held = held.expect("slot B's RESET write");
        let planted = NoRead::planted();
        scene.now.set(WINDOW);
        control.release(held);
        for _ in 0..50 {
            scene.step();
        }
        assert_eq!(scene.soak.volume.readiness(), Readiness::Loaded);
        assert_ne!(scene.soak.volume.format_id(), Some(other));
        let tenure = scene.soak.volume.tenure();
        (scene.records)
            .write_label(tenure, other, LabelState::Pending)
            .expect("premise: a pending label takes another pending ID");
        drop(planted);
        scene.step();
        assert_eq!(scene.soak.failure(), Some(SoakFailure::Label));
        assert_eq!(
            shard_now(lock).label,
            Some(Label {
                state: LabelState::Pending,
                id: other
            })
        );
    })
    .unwrap();
    assert_eq!(run.failure, Some(SoakFailure::Label), "{run:?}");
    assert_eq!(run.readiness, Readiness::Loaded, "{run:?}");
    assert!(!run.witnesses.served, "{run:?}");
    assert_eq!(
        run.label.map(|label| label.state),
        Some(LabelState::Pending)
    );
    drop(lock);
    remove(&state);
}

#[test]
fn a_run_that_ends_unformatted_or_with_its_last_root_in_flight_closes_never_serving() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let mut unformatted = Vec::new();
    for n in 0..56 {
        let (state, mut lock) = scratch(&format!("reach-ends-unformatted-{n}"));
        let device = media(MEDIA);
        let planted = std::cell::RefCell::new(None);
        let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
            let control = scene.soak.device.clone().unwrap();
            let mut held = None;
            for _ in 0..400 {
                scene.step();
                held = read_tokens(&control).get(n).copied();
                let probing = scene.soak.metadata_outcome() == MetadataOutcome::Bootstrapping;
                if held.is_some() || !probing {
                    break;
                }
            }
            let Some(held) = held else {
                return;
            };
            control.hold(held);
            *planted.borrow_mut() = Some(NoRead::planted());
            scene.now.set(WINDOW);
            control.release(held);
            for _ in 0..50 {
                scene.step();
            }
            if scene.soak.metadata_outcome() == MetadataOutcome::Unformatted {
                assert!(!scene.soak.formatted, "the closed window held the format");
                assert_eq!(scene.soak.failure(), None);
                unformatted.push(n);
            }
        })
        .unwrap();
        drop(planted.take());
        if unformatted.last() == Some(&n) {
            assert!(code(&run.line, "MetadataOutcome::Unformatted"), "{run:?}");
            assert_eq!(run.failure, Some(SoakFailure::NeverServing), "{run:?}");
            assert_eq!((run.label, run.writes), (None, 0), "{run:?}");
        }
        drop(lock);
        remove(&state);
    }
    assert!(
        !unformatted.is_empty(),
        "premise: a run ended unformatted behind a closed window"
    );

    let (state, mut lock) = scratch("reach-ends-root-in-flight");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WIDE, |scene, _| {
        let control = scene.soak.device.clone().unwrap();
        for _ in 0..400 {
            scene.step();
            if write_tokens(&control).len() >= 2 {
                break;
            }
        }
        assert_eq!(
            write_tokens(&control).len(),
            2,
            "premise: slot B's RESET write"
        );
        assert_ne!(scene.soak.volume.readiness(), Readiness::Loaded, "premise");
        assert_eq!(scene.soak.failure(), None);
    })
    .unwrap();
    assert!(
        code(&run.line, "MetadataOutcome::Open"),
        "premise: the close's poll ended the root write: {run:?}"
    );
    assert_eq!(run.failure, Some(SoakFailure::NeverServing), "{run:?}");
    let label = run.label.map(|label| label.state);
    assert_eq!(label, Some(LabelState::Pending), "{run:?}");
    drop(lock);
    remove(&state);
}

#[test]
fn a_volume_loaded_but_never_live_reads_the_open_outcome_and_no_acceptance_code() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-never-live");
    let device = media(MEDIA);
    let planted = std::cell::RefCell::new(None);
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let control = scene.soak.device.clone().unwrap();
        let mut held = None;
        for _ in 0..400 {
            scene.step();
            held = write_tokens(&control).get(1).copied();
            if let Some(token) = held {
                control.hold(token);
                break;
            }
        }
        let held = held.expect("slot B's RESET write");
        *planted.borrow_mut() = Some(NoRead::planted());
        scene.now.set(WINDOW);
        control.release(held);
        for _ in 0..50 {
            scene.step();
        }
        assert_eq!(scene.soak.volume.readiness(), Readiness::Loaded);
    })
    .unwrap();
    drop(planted.take());
    assert!(code(&run.line, "MetadataOutcome::Open"), "{run:?}");
    assert!(!code(&run.line, "opened fresh"), "{run:?}");
    drop(lock);
    remove(&state);
}

/// `writes_in` returns tokens in submission order for accepted writes whose first byte lies in `bytes`.
fn writes_in(
    control: &crate::storage::device::sim::SimControl,
    bytes: std::ops::Range<u64>,
) -> Vec<crate::storage::device::CommandToken> {
    let from = crate::storage::owner_fixture::writes_from(control, bytes.start);
    let past = crate::storage::owner_fixture::writes_from(control, bytes.end);
    from.into_iter()
        .filter(|token| !past.contains(token))
        .collect()
}

/// After the volume reaches `Live`, `reason_code` retains `opened fresh` or `opened cold` even when a later suffix
/// block write exhausts its retries.
#[test]
fn a_run_that_reached_live_keeps_its_acceptance_code_beside_a_later_metadata_failure() {
    use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix, UNIT_ENTRIES};
    use crate::storage::checkpoint::SuffixLimits;
    use crate::storage::device::sim::Fault;
    use crate::storage::{Crc32c, DeviceStatus, IO_UNIT, TEST_METADATA_UNITS};
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-late-metadata");
    let device = media(MEDIA);
    let layout = Layout {
        units: TEST_METADATA_UNITS,
        slots: 1,
        slot_units: 1,
        entries: UNIT_ENTRIES as u32,
    };
    let limits = SuffixLimits {
        flush_ns: 0,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 16,
        rest_ns: 50_000_000,
    };
    let delta = (FIRST_SLOT_UNIT + 1) * IO_UNIT as u64..TEST_METADATA_UNITS * IO_UNIT as u64;
    let failed = SoakFailure::Metadata {
        outcome: MetadataOutcome::MetadataFailed,
    };
    for reason in ["opened fresh", "opened cold"] {
        let run = run_over(&mut lock, &device, WIDE, |scene, _| {
            let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
            assert!(scene.until(400, live), "premise: the run reaches Live");
            assert_eq!(scene.soak.metadata_outcome(), MetadataOutcome::Open);
            let tenure = scene.soak.volume.tenure();
            let own = Suffix {
                session: tenure.get(),
                start: 0,
                certified: 0,
                end: 16,
            };
            let identity = (Crc32c::detect(), tenure.shard());
            // The soak's authority carries no layout, so the case records the one its log opens over as bound.
            (scene.soak.storage).set_attached_layout(layout).unwrap();
            let opened = (scene.soak.storage)
                .with_suffix(|log| log.open(identity, (limits, &layout), own, 0));
            assert_eq!(opened, Ok(true), "premise: the tenure's suffix log opens");
            let control = scene.soak.device.clone().unwrap();
            let mut faulted = 0;
            for _ in 0..2_000 {
                scene.step();
                for token in writes_in(&control, delta.clone()).into_iter().skip(faulted) {
                    control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                    faulted += 1;
                }
                if scene.soak.metadata_outcome() != MetadataOutcome::Open {
                    break;
                }
            }
            assert!(faulted > 0, "premise: the fault met a suffix block's write");
            assert_eq!(
                scene.soak.metadata_outcome(),
                MetadataOutcome::MetadataFailed,
                "premise: the suffix block's write failed past its retries"
            );
        })
        .unwrap();
        assert_eq!(run.failure, Some(failed), "{run:?}");
        assert!(
            (run.line).contains("\"failure\": \"Some(Metadata { outcome: MetadataFailed })\""),
            "{run:?}"
        );
        assert!(code(&run.line, reason), "{run:?}");
        assert!(run.witnesses.served, "{run:?}");
    }
    drop(lock);
    remove(&state);
}

/// A volume whose gate passed on a Report begins replay before its first shard-record read.
#[test]
fn a_report_basis_soak_begins_replay_with_no_record_read() {
    let (storage, arena) = fixture();
    let (disk, control) = sim_attached(config_for(7), media(MEDIA), facts(BUFFER));
    let volume = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture(),
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, CONFIG, Vec::new());
    soak.device = Some(control);
    for _ in 0..200 {
        let _ = soak.step();
    }
    assert_eq!(soak.failure(), None);
    assert_eq!(soak.volume.readiness(), Readiness::Live);
    let ended = soak.close();
    assert_eq!(ended.failure, None);
    assert!(code(&lifecycle(&ended.receipt), "opened fresh"));
}

/// A read that names another tenure ends the run withdrawn, with the withdrawal in the receipt.
#[test]
fn a_record_read_that_names_another_tenure_ends_the_run_withdrawn() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-withdrawn");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live), "the first read opens the window");
        assert_eq!(scene.soak.failure(), None);
        let successor = open(lock, &nvme()).unwrap();
        assert_eq!(scene.soak.failure(), None, "no read since the bump");
        scene.now.set(99);
        scene.step();
        assert_eq!(scene.soak.failure(), None, "no read is due inside a period");
        scene.now.set(100);
        scene.step();
        drop(successor);
    })
    .unwrap();
    let withdrawn = SoakFailure::Withdrawn {
        cause: Cause::Flipped,
    };
    assert_eq!(run.failure, Some(withdrawn), "{run:?}");
    assert!(
        run.line
            .contains("\"failure\": \"Some(Withdrawn { cause: Flipped })\""),
        "{run:?}"
    );
    assert!(code(&run.line, "opened fresh"), "{run:?}");
    assert_eq!(run.attempts.0, run.attempts.1 + 1, "the successor's bump");
    assert!(run.line.contains("\"lifecycle\": \"drained\""), "{run:?}");
    drop(lock);
    remove(&state);
}

/// The loop reads the shard record at its first turn behind the crossing, and then at the first turn whose serving
/// clock sample reaches the last send sample plus the report period.
#[test]
fn the_loop_reads_the_shard_record_once_a_report_period_of_the_serving_clock() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-period");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        assert_eq!(scene.records.sent_at(), None);
        scene.now.set(7);
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        assert_eq!(scene.records.sent_at(), Some(7), "one read at the crossing");
        for (now, sent) in [
            (7 + PERIOD - 1, 7),
            (7 + PERIOD, 7 + PERIOD),
            (7 + 2 * PERIOD - 1, 7 + PERIOD),
            (7 + 5 * PERIOD, 7 + 5 * PERIOD),
            (7 + 5 * PERIOD + WINDOW, 7 + 5 * PERIOD + WINDOW),
        ] {
            scene.now.set(now);
            scene.step();
            scene.step();
            assert_eq!(scene.records.sent_at(), Some(sent), "at {now}");
            assert_eq!(scene.soak.failure(), None, "at {now}");
        }
    })
    .unwrap();
    assert_eq!(run.failure, None, "{run:?}");
    drop(lock);
    remove(&state);
}

fn refused_with_no_write(lock: &mut OwnerLock, device: &Media, outcome: MetadataOutcome) -> Run {
    let before = device.borrow().clone();
    let record = shard_now_or_none(lock);
    let run = run_over(lock, device, WIDE, soak_for(600)).unwrap();
    assert_eq!(
        run.failure,
        Some(SoakFailure::Metadata { outcome }),
        "{run:?}"
    );
    assert!(
        code(&run.line, &format!("MetadataOutcome::{outcome:?}")),
        "{run:?}"
    );
    assert_eq!(run.writes, 0, "a refusal writes nothing to the device");
    assert!(*device.borrow() == before, "the device keeps every byte");
    assert_eq!(run.label, record.and_then(|record| record.label));
    assert!(!run.witnesses.served);
    assert!(run.line.contains("\"lifecycle\": \"drained\""), "{run:?}");
    run
}

fn shard_now_or_none(lock: &OwnerLock) -> Option<ShardRecord> {
    let dir = lock.state_dir().join(super::STORE_DIR);
    dir.join("shard-1").exists().then(|| shard_now(lock))
}

fn formatted(name: &str) -> (std::path::PathBuf, OwnerLock, Media) {
    let (state, mut lock) = scratch(name);
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WIDE, soak_for(300)).unwrap();
    assert_eq!(run.failure, None, "premise: the device enrolls: {run:?}");
    let committed = run.format.map(|id| Label {
        state: LabelState::Committed,
        id,
    });
    assert_eq!(
        run.label, committed,
        "premise: the store committed the run's label"
    );
    (state, lock, device)
}

#[test]
fn a_device_with_roots_under_no_label_ends_other_device_with_no_device_write() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (other_state, other_lock, other) = formatted("reach-other-source");
    let (state, mut lock) = scratch("reach-other");
    refused_with_no_write(&mut lock, &other, MetadataOutcome::OtherDevice);
    assert_eq!(shard_now(&lock).label, None, "no label is enrolled");
    drop((lock, other_lock));
    remove(&state);
    remove(&other_state);
}

#[test]
fn a_device_with_other_roots_under_a_committed_label_ends_other_device_with_no_device_write() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (other_state, other_lock, other) = formatted("reach-foreign-source");
    let (state, mut lock, _own) = formatted("reach-foreign");
    refused_with_no_write(&mut lock, &other, MetadataOutcome::OtherDevice);
    drop((lock, other_lock));
    remove(&state);
    remove(&other_state);
}

#[test]
fn a_wiped_device_under_a_kept_soak_store_ends_blank_device_with_no_device_write() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock, _own) = formatted("reach-blank");
    let blank = media(MEDIA);
    refused_with_no_write(&mut lock, &blank, MetadataOutcome::BlankDevice);
    drop(lock);
    remove(&state);
}

fn store_bytes(state: &std::path::Path) -> Vec<(std::ffi::OsString, Vec<u8>)> {
    super::bound_tests::store_files(state).expect("the soak store")
}

/// A first create writes the bound kind's reach, and a record of the other reach ends the open with the reach code
/// ahead of the bump, in both directions.
#[test]
fn the_store_s_first_create_sets_the_bound_reach_and_each_mismatch_ends_with_the_reach_code() {
    let ebs = binding(DeviceKind::Ebs, 0x8061);
    let volume_serial = crate::bind::serial_of("vol-0a").unwrap();
    let attached = super::bound_tests::binding(DeviceKind::Hdd, 0x8061, &volume_serial);
    for (name, assumed, first, second, created, code) in [
        (
            "reach-shared-store",
            DeviceKind::Nvme,
            &ebs,
            &nvme(),
            Reach::Shared,
            "reach=Shared",
        ),
        (
            "reach-single-store",
            DeviceKind::Nvme,
            &nvme(),
            &ebs,
            Reach::Instance,
            "reach=Instance",
        ),
        (
            "reach-attached-store",
            DeviceKind::Hdd,
            &attached,
            &ebs,
            Reach::Attached,
            "reach=Attached",
        ),
    ] {
        let _assumed = crate::storage::device::assume_supplies(assumed);
        let (state, mut lock) = scratch(name);
        let opened = open(&mut lock, first).unwrap();
        assert_eq!(opened.read.read().value().reach, created, "{name}");
        assert_eq!(opened.read.read().value().label, None);
        assert_eq!(opened.read.read().value().binding, None);
        drop(opened);
        let before = store_bytes(&state);
        let refused = open(&mut lock, second).map(drop).unwrap_err();
        assert!(
            refused.contains(&format!("SingleReachCheck::Reach {code}")),
            "{name}: {refused}"
        );
        assert_eq!(store_bytes(&state), before, "{name}: no bump");
        let again = open(&mut lock, first).unwrap();
        assert_eq!(again.read.read().value().attempts, 2, "{name}");
        drop((again, lock));
        remove(&state);
    }
}

#[test]
fn the_bound_run_takes_its_handle_on_single_reach_and_its_reservation_limits_on_shared_reach() {
    let limits = crate::storage::ReservationLimits::new(3, 2, 10, 20).unwrap();
    let volume_serial = crate::bind::serial_of("vol-0a").unwrap();
    let attached = super::bound_tests::binding(DeviceKind::Hdd, 0x8061, &volume_serial);
    for (name, assumed, bound, reach) in [
        (
            "composed-shared",
            DeviceKind::Nvme,
            binding(DeviceKind::Ebs, 0x8061),
            Reach::Shared,
        ),
        (
            "composed-instance",
            DeviceKind::Nvme,
            nvme(),
            Reach::Instance,
        ),
        (
            "composed-attached",
            DeviceKind::Hdd,
            attached,
            Reach::Attached,
        ),
    ] {
        let _assumed = crate::storage::device::assume_supplies(assumed);
        let (state, mut lock) = scratch(name);
        let held = super::store::Hold::take(&lock);
        let prepared = super::store::open_held(&mut lock, held, &bound).unwrap();
        assert_eq!(super::store::reach(&bound), reach, "{name}");
        let mut client = None;
        let line = |session| format!("session {session}");
        let super::bound::Activated {
            session,
            records,
            line,
            label: _,
        } = super::bound::activated(prepared, &mut client, line).unwrap();
        let persisted = super::store::tests::shard_record(&state);
        assert_eq!(
            (persisted.generation.get(), persisted.attempts),
            (1, 1),
            "{name}: the persisted bump"
        );
        assert_eq!(
            (session.get(), line.as_str()),
            ((1 << 32) | 2, "session 4294967298"),
            "{name}: the session g * 2^32 + 2E of generation 1 and E = 1, and the line built from it"
        );
        let kept = super::bound::reserved(reach, Some(limits));
        match reach {
            Reach::Shared => {
                assert!(records.is_none(), "{name}: a shared run holds no handle");
                assert_eq!(kept, Some(limits), "{name}");
            }
            Reach::Instance | Reach::Attached => {
                let mut records = records.expect("a single-reach run holds a handle");
                let enrolled = records.enrolled().map(|read| *read.value());
                assert!(
                    enrolled == Some(persisted),
                    "{name}: the handle's enrolled read is the persisted bump"
                );
                assert_eq!(
                    records.enrolled_own(&session),
                    Ok(crate::host::renewal::Own::Matched),
                    "{name}: the handle's enrolled read carries the version the store holds the bump at"
                );
                assert_eq!(kept, None, "{name}");
            }
        }
        drop(lock);
        remove(&state);
    }
}

fn stepped_once_by_the_loop(lock: &mut OwnerLock, device: &Media, ahead: impl FnOnce()) -> Run {
    let one_step = Some(std::time::Duration::ZERO);
    run_with(lock, device, (WINDOW, one_step), |scene, _| {
        let now = Rc::clone(&scene.now);
        super::open::AT_COMMIT.set(Some(Box::new(move || now.set(WINDOW))));
        let loaded = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Loaded;
        assert!(scene.until(400, loaded), "the volume loads");
        assert!(
            super::open::AT_COMMIT.with_borrow(Option::is_none),
            "the window closed behind the label commit"
        );
        assert_eq!(scene.soak.failure(), None);
        assert!(!scene.soak.witnesses().served, "no step has served");
        ahead();
    })
    .unwrap()
}

#[test]
fn the_shipped_loop_serves_behind_a_delay_ahead_of_its_first_serving_step() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-loop-delayed");
    let run = stepped_once_by_the_loop(&mut lock, &media(MEDIA), || {
        AT_READING.set(Some(Box::new(|| {
            std::thread::sleep(std::time::Duration::from_millis(250));
        })));
    });
    assert!(AT_READING.take().is_none(), "the delay ran: {run:?}");
    assert_eq!(run.failure, None, "{run:?}");
    assert!(run.witnesses.served, "{run:?}");
    drop(lock);
    remove(&state);
}

#[test]
fn the_shipped_loop_steps_with_its_store_handle_and_drains_over_a_single_reach_disk() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    for area in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let (state, mut lock) = scratch("reach-loop");
        let device = media(MEDIA);
        let run = stepped_once_by_the_loop(&mut lock, &device, || {});
        assert_eq!(run.failure, None, "{area:?}: {run:?}");
        assert!(run.witnesses.served, "{area:?}: {run:?}");
        assert!(code(&run.line, "opened fresh"), "{area:?}: {run:?}");
        assert!(
            run.line.contains("\"lifecycle\": \"drained\""),
            "{area:?}: {run:?}"
        );
        assert_eq!(
            root_versions(&device),
            [root_version(area); 2],
            "{area:?}: the roots of the formatted volume record the area's encoding"
        );
        drop(lock);
        remove(&state);
        let (state, mut lock) = scratch("reach-loop-unread");
        let mut planted = None;
        let unread = stepped_once_by_the_loop(&mut lock, &media(MEDIA), || {
            planted = Some(NoRead::planted());
        });
        drop(planted);
        assert_eq!(
            unread.failure,
            Some(SoakFailure::NeverServing),
            "{area:?}: {unread:?}"
        );
        drop(lock);
        remove(&state);
    }
}

#[test]
fn the_shipped_loop_hands_its_store_handle_to_the_step_that_writes_the_pending_label() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-loop-handed");
    let backstop = Some(std::time::Duration::from_secs(30));
    let run = run_with(&mut lock, &media(MEDIA), (WIDE, backstop), |_, lock| {
        refuse_the_next_label_write(lock);
    })
    .unwrap();
    assert_eq!(run.failure, Some(UNSENT), "{run:?}");
    drop(lock);
    remove(&state);
}

/// Tenancies drawn ahead of their opens each take their session at the open, so each names the shard record its
/// own bump left and a second draw standing beside the first supersedes nothing.
#[test]
fn tenancies_drawn_ahead_take_their_sessions_in_the_order_they_open() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let mut setup = crate::bind::authority_tests::Setup::new();
    let mut mappings = setup.lock.mappings().unwrap();
    let recorded = mappings.nvme.take().unwrap();
    mappings.nvme = Some(NvmeBinding {
        kind: DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        serial: "AWS1F2E3D4C5B6A7980".into(),
        ..recorded
    });
    mappings.write(&setup.state.join("mappings")).unwrap();
    let draws = [(); 2].map(|()| super::draw(&mut setup.lock, own()));
    for (at, draw) in draws.into_iter().enumerate() {
        let tenancy = draw.take(&setup.lock).unwrap();
        let record = shard_now(&setup.lock);
        let mut records = tenancy.records.expect("a single-reach store handle");
        let read = records.enrolled().expect("the bump's read");
        assert_eq!(record.attempts as usize, at + 1);
        assert_eq!(read.value(), &record, "draw {at} holds the current record");
        assert_eq!(
            records.enrolled_own(tenancy.authority.session()),
            Ok(crate::host::renewal::Own::Matched),
            "draw {at} holds the current record at the version the store holds it at"
        );
        assert_eq!(
            tenancy.authority.session().target().attempts,
            record.attempts,
            "draw {at} names the record its own bump left"
        );
    }
}

thread_local! {
    static UNENROLLED: Cell<bool> = const { Cell::new(false) };
    static FOREIGN: std::cell::RefCell<Option<crate::host::recover::Enrollment>> =
        const { std::cell::RefCell::new(None) };
}

/// A store handle that holds no enrolled read ends a record-basis run `Label` at its first step: the device with
/// another store's roots takes no write and keeps every byte.
#[test]
fn a_record_basis_run_with_an_unenrolled_store_handle_ends_before_any_device_write() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (other_state, other_lock, other) = formatted("reach-unenrolled-source");
    let (state, mut lock) = scratch("reach-unenrolled");
    let before = other.borrow().clone();
    UNENROLLED.set(true);
    let run = run_over(&mut lock, &other, WIDE, soak_for(600));
    UNENROLLED.set(false);
    let run = run.unwrap();
    assert_eq!(run.failure, Some(SoakFailure::Label), "{run:?}");
    assert_eq!(run.writes, 0, "{run:?}");
    assert!(*other.borrow() == before, "the device keeps every byte");
    assert!(!run.witnesses.served);
    assert!(run.line.contains("\"lifecycle\": \"drained\""), "{run:?}");
    drop((lock, other_lock));
    remove(&state);
    remove(&other_state);
}

#[test]
fn a_record_basis_run_whose_handle_enrolled_another_store_s_read_ends_label_before_any_device_write()
 {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (other_state, mut other_lock, other) = formatted("reach-foreign-source");
    let foreign = open(&mut other_lock, &nvme()).unwrap().read;
    let (state, mut lock) = scratch("reach-foreign");
    for _ in 0..2 {
        open(&mut lock, &nvme()).unwrap();
    }
    assert_ne!(
        foreign.read().value().attempts,
        shard_now(&lock).attempts + 1,
        "premise: the two stores' bumps name different tenures"
    );
    let before = other.borrow().clone();
    FOREIGN.set(Some(foreign));
    let run = run_over(&mut lock, &other, WIDE, soak_for(600));
    FOREIGN.take();
    let run = run.unwrap();
    assert_eq!(run.failure, Some(SoakFailure::Label), "{run:?}");
    assert_eq!(run.writes, 0, "{run:?}");
    assert!(*other.borrow() == before, "the device keeps every byte");
    assert!(!run.witnesses.served);
    assert!(run.line.contains("\"lifecycle\": \"drained\""), "{run:?}");
    drop((lock, other_lock));
    remove(&state);
    remove(&other_state);
}

/// A handle given another store's bump read at the run's own `(g, owner, E)` and active volume ends the run `Label`:
/// the read names the tenure, the handle's own store holds another record, and the device that carries the foreign
/// label's roots stays unchanged.
#[test]
fn a_record_basis_run_whose_handle_enrolled_another_store_s_read_at_its_own_attempt_ends_label() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (other_state, mut other_lock, other) = formatted("reach-foreign-equal-source");
    let foreign = open(&mut other_lock, &nvme()).unwrap().read;
    let (state, mut lock) = scratch("reach-foreign-equal");
    open(&mut lock, &nvme()).unwrap();
    assert_eq!(
        foreign.read().value().attempts,
        shard_now(&lock).attempts + 1,
        "premise: the foreign read names the attempt the run's own bump takes"
    );
    assert_eq!(foreign.read().value().active, shard_now(&lock).active);
    assert!(foreign.read().value().label.is_some() && shard_now(&lock).label.is_none());
    let (before, foreign_label) = (other.borrow().clone(), shard_now(&other_lock).label);
    FOREIGN.set(Some(foreign));
    let run = run_over(&mut lock, &other, WIDE, soak_for(600));
    FOREIGN.take();
    let run = run.unwrap();
    assert_eq!(run.failure, Some(SoakFailure::Label), "{run:?}");
    assert_eq!(run.writes, 0, "{run:?}");
    assert!(*other.borrow() == before, "the device keeps every byte");
    assert!(!run.witnesses.served);
    assert!(run.line.contains("\"lifecycle\": \"drained\""), "{run:?}");
    assert_eq!(
        shard_now(&lock).label,
        None,
        "the run's store takes no label"
    );
    assert_eq!(shard_now(&other_lock).label, foreign_label);
    drop((lock, other_lock));
    remove(&state);
    remove(&other_state);
}

#[test]
fn a_label_commit_that_outlasts_the_record_window_leaves_the_volume_loaded_until_the_next_read() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-commit-window");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let fired = Rc::new(Cell::new(false));
        let (now, at) = (Rc::clone(&scene.now), Rc::clone(&fired));
        super::open::AT_COMMIT.with_borrow_mut(|hook| {
            *hook = Some(Box::new(move || {
                now.set(WINDOW);
                at.set(true);
            }));
        });
        for _ in 0..400 {
            scene.step();
            if fired.get() {
                break;
            }
        }
        super::open::AT_COMMIT.with_borrow_mut(Option::take);
        assert!(fired.get(), "the run committed its label");
        assert_eq!(
            scene.soak.volume.readiness(),
            Readiness::Loaded,
            "held short"
        );
        assert_eq!(scene.soak.failure(), None);
        let label = shard_now(lock).label.map(|label| label.state);
        assert_eq!(label, Some(LabelState::Committed));
        scene.step();
        assert_eq!(scene.soak.volume.readiness(), Readiness::Live);
        for _ in 0..200 {
            scene.step();
        }
    })
    .unwrap();
    assert_eq!(run.failure, None, "{run:?}");
    assert!(code(&run.line, "opened fresh"), "{run:?}");
    drop(lock);
    remove(&state);
}

#[test]
fn begin_replay_on_a_live_volume_answers_a_refusal_with_no_store_write() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    use super::open::begin_replay;
    let (state, mut lock) = scratch("reach-replay-answer");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        assert!(scene.soak.volume.record_window_open(), "premise: open");
        let before = shard_now(lock);
        assert_eq!(
            begin_replay(&mut scene.soak.volume, Some(&mut *scene.records)),
            Ok(Some(false)),
            "a live volume answers a refusal behind an open window"
        );
        assert_eq!(shard_now(lock).attempts, before.attempts);
        assert_eq!(shard_now(lock).label, before.label);
    })
    .unwrap();
    drop(run);
    drop(lock);
    remove(&state);
}

const PERIOD: u64 = 100;

fn shard_mode(lock: &OwnerLock, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let shard = lock.state_dir().join(super::STORE_DIR).join("shard-1");
    std::fs::set_permissions(shard, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn refuse_the_next_label_write(lock: &OwnerLock) {
    use std::os::unix::fs::PermissionsExt;
    let shard = lock.state_dir().join(super::STORE_DIR).join("shard-1");
    let refuse = move || {
        std::fs::set_permissions(&shard, std::fs::Permissions::from_mode(0o644)).unwrap();
    };
    super::open::AT_LABEL_WRITE.with_borrow_mut(|hook| *hook = Some(Box::new(refuse)));
}

fn the_label_write_was_reached() -> bool {
    super::open::AT_LABEL_WRITE.with_borrow(Option::is_none)
}

fn paused_for_fifty_turns(
    scene: &mut Scene<'_, '_, '_, '_>,
    close: impl FnOnce(&mut Scene<'_, '_, '_, '_>),
) {
    let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
    assert!(scene.until(400, live));
    for _ in 0..200 {
        scene.step();
    }
    assert_eq!(scene.soak.failure(), None);
    assert!(
        scene.soak.published.iter().any(Option::is_some),
        "premise: published keys"
    );
    close(scene);
    assert!(
        !scene.soak.volume.record_window_open(),
        "the window reads closed"
    );
    let admitted = scene.soak.next_id;
    for _ in 0..50 {
        scene.step();
    }
    assert_eq!(scene.soak.failure(), None, "a closed window is no failure");
    assert_eq!(
        scene.soak.next_id, admitted,
        "no operation was admitted while closed"
    );
}

#[test]
fn an_unavailable_shard_read_pauses_a_live_soak_until_the_next_read_renews_it() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-unavailable");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        paused_for_fifty_turns(scene, |scene| {
            shard_mode(lock, 0o644);
            scene.now.set(PERIOD);
            scene.step();
        });
        shard_mode(lock, 0o600);
        scene.now.set(2 * PERIOD);
        scene.step();
        assert!(
            scene.soak.volume.record_window_open(),
            "the next read renews"
        );
        let admitted = scene.soak.next_id;
        for _ in 0..200 {
            scene.step();
        }
        assert!(scene.soak.next_id > admitted, "the workload goes on");
    })
    .unwrap();
    assert_eq!(run.failure, None, "{run:?}");
    let counts = ["paused_turns", "closed_reads", "closures"].map(|field| {
        let at = run.line.find(&format!("\"{field}\": ")).expect(field) + field.len() + 4;
        let digits = run.line[at..].split(|c: char| !c.is_ascii_digit()).next();
        digits
            .and_then(|digits| digits.parse::<u64>().ok())
            .expect(field)
    });
    assert!(counts[0] >= 50, "the fifty paused turns: {counts:?}");
    assert_eq!(counts[1..], [1, 1], "one closed read, one closure");
    assert!(code(&run.line, "opened fresh"), "{run:?}");
    drop(lock);
    remove(&state);
}

#[test]
fn a_record_window_past_its_end_pauses_a_live_soak_until_the_next_read_renews_it() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-expired");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let planted = std::cell::RefCell::new(None);
        paused_for_fifty_turns(scene, |scene| {
            *planted.borrow_mut() = Some(NoRead::planted());
            scene.now.set(WINDOW);
            scene.step();
        });
        drop(planted.take());
        scene.step();
        assert!(
            scene.soak.volume.record_window_open(),
            "the next read renews"
        );
        for _ in 0..200 {
            scene.step();
        }
    })
    .unwrap();
    assert_eq!(run.failure, None, "{run:?}");
    drop(lock);
    remove(&state);
}

#[test]
fn a_store_unavailable_for_the_closed_read_bound_ends_the_run_unrenewed() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-unrenewed-bound");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        shard_mode(lock, 0o644);
        for read in 1..=u64::from(super::CLOSED_READS) {
            assert_eq!(scene.soak.failure(), None, "before read {read}");
            scene.now.set(read * PERIOD);
            scene.step();
        }
        shard_mode(lock, 0o600);
    })
    .unwrap();
    let class =
        crate::failover::report::StoreClass::from(&crate::storage::store::StoreError::Unavailable);
    let unrenewed = SoakFailure::Unrenewed {
        reads: super::CLOSED_READS,
        store: Some(class),
    };
    assert_eq!(run.failure, Some(unrenewed), "{run:?}");
    assert!(run.line.contains("\"lifecycle\": \"drained\""), "{run:?}");
    drop(lock);
    remove(&state);
}

/// `close` reports `Unrenewed` when the closed-read count is one, below `CLOSED_READS`.
#[test]
fn a_close_behind_one_closed_read_fails_the_run_unrenewed_with_that_read_s_count_and_store_class() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    for interrupted in [false, true] {
        let (state, mut lock) = scratch("reach-unrenewed-at-close");
        let device = media(MEDIA);
        let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
            let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
            assert!(scene.until(400, live));
            shard_mode(lock, 0o644);
            scene.now.set(PERIOD);
            scene.step();
            shard_mode(lock, 0o600);
            assert_eq!(
                scene.soak.failure(),
                None,
                "premise: one closed read is below the bound"
            );
            assert!(
                scene.soak.paused(),
                "premise: the record window reads closed"
            );
            if interrupted {
                scene.soak.interrupt();
            }
        })
        .unwrap();
        drop(lock);
        remove(&state);
        let class = crate::failover::report::StoreClass::from(
            &crate::storage::store::StoreError::Unavailable,
        );
        let unrenewed = Some(SoakFailure::Unrenewed {
            reads: 1,
            store: Some(class),
        });
        assert_eq!(run.failure, unrenewed, "interrupted={interrupted}: {run:?}");
        assert!(names_failure(&run.line, unrenewed), "{run:?}");
        assert_eq!(
            run.line.contains("\"replaced\": \"Interrupted\""),
            interrupted,
            "a SIGTERM ahead of the close is the replaced failure: {run:?}"
        );
    }
}

#[test]
fn a_close_behind_two_closed_reads_fails_the_run_unrenewed_with_their_count_and_the_last_read_s_store_class()
 {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let class =
        crate::failover::report::StoreClass::from(&crate::storage::store::StoreError::Unavailable);
    for (name, unavailable, last) in [
        ("reach-unrenewed-close-answered-last", [true, false], None),
        (
            "reach-unrenewed-close-unavailable-last",
            [false, true],
            Some(class),
        ),
    ] {
        let (state, mut lock) = scratch(name);
        let device = media(MEDIA);
        let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
            let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
            assert!(scene.until(400, live));
            for (read, unavailable) in (1..).zip(unavailable) {
                scene.now.set(2 * u64::from(read) * WINDOW);
                if unavailable {
                    shard_mode(lock, 0o644);
                } else {
                    STEP_AT.set(Some((3, (2 * u64::from(read) + 1) * WINDOW)));
                }
                let ended = scene.soak.renew(scene.records);
                let stepped = STEP_AT.take().is_none();
                shard_mode(lock, 0o600);
                assert!(
                    stepped,
                    "{name}: premise: the clock step armed for read {read} ran"
                );
                assert!(!ended, "{name}: premise: read {read} is below the bound");
                assert_eq!(
                    scene.soak.closed_reads, read,
                    "{name}: premise: read {read} answered closed"
                );
            }
            assert_eq!(scene.soak.failure(), None, "{name}: premise: no failure");
            assert!(
                scene.soak.paused(),
                "{name}: premise: the record window reads closed"
            );
        })
        .unwrap();
        drop(lock);
        remove(&state);
        let unrenewed = Some(SoakFailure::Unrenewed {
            reads: 2,
            store: last,
        });
        assert_eq!(run.failure, unrenewed, "{name}: {run:?}");
        assert!(names_failure(&run.line, unrenewed), "{name}: {run:?}");
    }
}

#[test]
fn a_deferred_draw_taken_behind_the_store_s_removal_opens_a_fresh_record() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let mut setup = crate::bind::authority_tests::Setup::new();
    let mut mappings = setup.lock.mappings().unwrap();
    let recorded = mappings.nvme.take().unwrap();
    mappings.nvme = Some(NvmeBinding {
        kind: DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        serial: "AWS1F2E3D4C5B6A7980".into(),
        ..recorded
    });
    mappings.write(&setup.state.join("mappings")).unwrap();
    let first = super::draw(&mut setup.lock, own()).take(&setup.lock);
    assert_eq!(first.map(|_| shard_now(&setup.lock).attempts), Ok(1));
    let draw = super::draw(&mut setup.lock, own());
    std::fs::remove_dir_all(setup.state.join(super::STORE_DIR)).unwrap();
    let tenancy = draw
        .take(&setup.lock)
        .expect("the take recreates the store");
    let record = shard_now(&setup.lock);
    assert_eq!(record.attempts, 1, "a fresh record's first bump");
    assert_eq!(record.label, None);
    assert_eq!(tenancy.authority.session().target().attempts, 1);
}

#[test]
fn a_deferred_draw_taken_under_another_state_directory_s_lock_refuses_before_that_store() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let mut setup = crate::bind::authority_tests::Setup::new();
    let mut mappings = setup.lock.mappings().unwrap();
    let recorded = mappings.nvme.take().unwrap();
    mappings.nvme = Some(NvmeBinding {
        kind: DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        serial: "AWS1F2E3D4C5B6A7980".into(),
        ..recorded
    });
    mappings.write(&setup.state.join("mappings")).unwrap();
    let draw = super::draw(&mut setup.lock, own());
    let (other_state, other_lock) = scratch("reach-draw-other-lock");
    std::fs::copy(setup.state.join("mappings"), other_state.join("mappings")).unwrap();
    assert_eq!(
        other_lock.mappings().unwrap().nvme,
        setup.lock.mappings().unwrap().nvme,
        "premise: both directories record the drawn mapping"
    );
    let taken = draw.take(&other_lock).map(drop);
    let refusal = taken.expect_err("the take refuses the other directory's lock");
    assert!(
        refusal.contains("taken under the lock of"),
        "the refusal names both state directories: {refusal}"
    );
    assert!(
        !other_state.join(super::STORE_DIR).exists(),
        "the other directory's store stays absent"
    );
    drop(other_lock);
    remove(&other_state);
}

fn staged_fill(scene: &mut Scene<'_, '_, '_, '_>) -> Option<crate::storage::device::CommandToken> {
    let control = scene.soak.device.clone().unwrap();
    for _ in 0..400 {
        let before = control.logged();
        scene.step_at_zero_age();
        if scene.soak.filling.is_some()
            && let Some(&token) = writes_logged_from(&control, before).first()
        {
            return Some(token);
        }
    }
    None
}

/// Returns the token of a staged fill that has exactly one outstanding command.
fn staged_fill_of_one_write(
    scene: &mut Scene<'_, '_, '_, '_>,
) -> Option<crate::storage::device::CommandToken> {
    for _ in 0..CONFIG.keys.get() {
        let token = staged_fill(scene)?;
        let fill = scene.soak.filling.as_ref()?;
        if fill.fill.outstanding_commands(&scene.soak.volume) == 1 {
            return Some(token);
        }
        let ended = (0..400).any(|_| {
            scene.step_at_zero_age();
            scene.soak.filling.is_none()
        });
        if !ended {
            return None;
        }
    }
    None
}

fn close_by_an_unavailable_read(scene: &mut Scene<'_, '_, '_, '_>, lock: &OwnerLock) {
    shard_mode(lock, 0o644);
    scene.now.set(PERIOD);
    scene.step_at_zero_age();
    shard_mode(lock, 0o600);
}

#[test]
fn a_fill_whose_device_write_failed_ends_the_soak_fill_at_the_pause() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    use crate::storage::device::sim::Fault;
    let (state, mut lock) = scratch("reach-pause-failed-fill");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        let control = scene.soak.device.clone().unwrap();
        let token = staged_fill(scene).expect("a staged fill's write");
        control.fault(
            token,
            Fault::Status(crate::storage::DeviceStatus::Kernel(-5)),
        );
        scene.step();
        assert_eq!(scene.soak.failure(), None, "premise: the failure is unseen");
        close_by_an_unavailable_read(scene, lock);
    })
    .unwrap();
    assert!(
        matches!(
            run.failure,
            Some(SoakFailure::Fill {
                cause: FillCause::Write,
                ..
            })
        ),
        "{run:?}"
    );
    drop(lock);
    remove(&state);
}

#[test]
fn a_fill_open_when_the_pause_begins_is_aborted_and_the_soak_resumes() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    super::ABORTED.set(None);
    let (state, mut lock) = scratch("reach-pause-open-fill");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        staged_fill_of_one_write(scene).expect("a staged fill's write");
        let key = scene.soak.filling.as_ref().expect("an open fill").key;
        let (failed, done) = write_ends(&scene.soak);
        close_by_an_unavailable_read(scene, lock);
        let ends = write_ends(&scene.soak);
        assert_eq!(ends, (failed + 1, done), "one refused write");
        let ended = aborted(key, false, 0, AbortSite::Poll);
        assert_eq!(super::ABORTED.get(), ended, "the poll ended the fill");
        assert!(scene.soak.filling.is_none(), "the pause aborted the fill");
        assert!(scene.soak.aborted_fill);
        assert_eq!(scene.soak.failure(), None);
        scene.now.set(2 * PERIOD);
        scene.step();
        assert!(scene.soak.volume.record_window_open());
        let admitted = scene.soak.next_id;
        for _ in 0..200 {
            scene.step();
        }
        assert!(scene.soak.next_id > admitted, "the workload goes on");
    })
    .unwrap();
    assert_eq!(run.failure, None, "{run:?}");
    assert!(run.line.contains("\"aborted_fill\": true"), "{run:?}");
    drop(lock);
    remove(&state);
}

const UNSENT: SoakFailure = SoakFailure::Records {
    class: crate::failover::report::StoreClass::Refused,
    error: crate::storage::store::StoreError::Refused(crate::storage::store::Refusal::Unsent),
};

#[test]
fn a_store_that_refuses_the_pending_label_ends_records_with_no_device_write() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-pending-refused");
    let device = media(MEDIA);
    let before = device.borrow().clone();
    let run = run_over(&mut lock, &device, WIDE, |scene, lock| {
        for _ in 0..400 {
            if scene.records.sent_at().is_some() {
                break;
            }
            scene.step();
        }
        assert!(scene.records.sent_at().is_some(), "the first read was sent");
        let control = scene.soak.device.clone().unwrap();
        assert_eq!(
            control.accepted(Operation::Write),
            0,
            "premise: no write yet"
        );
        refuse_the_next_label_write(lock);
        for _ in 0..400 {
            scene.step();
            if scene.soak.failure().is_some() {
                break;
            }
        }
        assert!(the_label_write_was_reached(), "premise: a label write");
        shard_mode(lock, 0o600);
    })
    .unwrap();
    assert_eq!(run.failure, Some(UNSENT), "{run:?}");
    assert!(
        code(&run.line, "SingleReachCheck::Records error=Refused(Unsent)"),
        "{run:?}"
    );
    assert_eq!(run.writes, 0, "{run:?}");
    assert!(*device.borrow() == before, "the device keeps every byte");
    assert_eq!(run.label, None, "no label was written");
    drop(lock);
    remove(&state);
}

fn commit_refused(scene: &mut Scene<'_, '_, '_, '_>, lock: &mut OwnerLock) {
    let control = scene.soak.device.clone().unwrap();
    let mut held = None;
    for _ in 0..400 {
        scene.step();
        held = write_tokens(&control).get(1).copied();
        if let Some(token) = held {
            control.hold(token);
            break;
        }
    }
    let held = held.expect("slot B's RESET write");
    refuse_the_next_label_write(lock);
    control.release(held);
    for _ in 0..50 {
        scene.step();
        if scene.soak.failure().is_some() {
            break;
        }
    }
    assert!(the_label_write_was_reached(), "premise: a label write");
    assert_ne!(scene.soak.volume.readiness(), Readiness::Live);
    shard_mode(lock, 0o600);
}

#[test]
fn a_store_that_refuses_the_label_commit_ends_records_short_of_live() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-commit-refused");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WIDE, commit_refused).unwrap();
    assert_eq!(run.failure, Some(UNSENT), "{run:?}");
    assert!(
        code(&run.line, "SingleReachCheck::Records error=Refused(Unsent)"),
        "{run:?}"
    );
    assert_eq!(
        run.label.map(|label| label.state),
        Some(LabelState::Pending),
        "{run:?}"
    );
    drop(lock);
    remove(&state);
}

#[test]
fn a_run_cut_behind_two_misread_roots_under_a_pending_label_leaves_the_enrollment_to_finish_under_its_first_id()
 {
    use crate::storage::device::sim::Fault;
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    for behind in 0..3 {
        let (state, mut lock) = scratch(&format!("reach-misread-{behind}"));
        let device = media(MEDIA);
        run_over(&mut lock, &device, WIDE, commit_refused).unwrap();
        let first = shard_now(&lock).label.expect("premise: a label");
        let roots = crate::storage::volume_fixture::root_formats(&device, 4096);
        assert_eq!(
            (first.state, roots),
            (LabelState::Pending, [Some(first.id); 2]),
            "premise: a pending label over both of its roots"
        );
        let before = device.borrow().clone();
        cut_over(&mut lock, &device, |scene, lock| {
            let control = scene.soak.device.clone().unwrap();
            let (mut misread, mut left) = (0, None);
            for _ in 0..400 {
                let reads = read_tokens(&control);
                for &token in reads.iter().take(2).skip(misread) {
                    control.fault(token, Fault::CorruptSuccess);
                }
                misread = reads.len().min(2);
                scene.step();
                let drawn = shard_now(lock).label != Some(first);
                let decided = drawn || scene.soak.failure().is_some();
                left = left.or(decided.then_some(behind));
                match left {
                    Some(0) => break,
                    Some(turns) => left = Some(turns - 1),
                    None => {}
                }
            }
            assert_eq!(misread, 2, "premise: both nominal reads were misread");
            assert_eq!(left, Some(0), "premise: the run drew a label or ended");
        })
        .unwrap();
        let cut = (shard_now(&lock).label, *device.borrow() == before);
        let clean = [(); 2].map(|()| {
            let run = run_over(&mut lock, &device, WIDE, soak_for(600)).unwrap();
            (run.failure, run.witnesses.served, run.label, run.format)
        });
        let committed = Some(Label {
            state: LabelState::Committed,
            id: first.id,
        });
        assert_eq!(
            (cut, clean),
            (
                (Some(first), true),
                [(None, true, committed, Some(first.id)); 2]
            ),
            "cut {behind} turns behind its decision: the misreading run leaves the record and the device as they were, and each clean run serves under the first ID"
        );
        drop(lock);
        remove(&state);
    }
}

#[test]
fn a_record_window_that_closes_inside_a_turn_aborts_the_open_fill_with_no_failure() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    super::ABORTED.set(None);
    let (state, mut lock) = scratch("reach-close-in-turn");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        staged_fill_of_one_write(scene).expect("a staged fill's write");
        let key = scene.soak.filling.as_ref().expect("an open fill").key;
        let (failed, done) = write_ends(&scene.soak);
        let planted = NoRead::planted();
        let now = Rc::clone(&scene.now);
        super::AT_ADVANCE.with_borrow_mut(|hook| *hook = Some(Box::new(move || now.set(WINDOW))));
        scene.step_at_zero_age();
        assert!(
            super::AT_ADVANCE.with_borrow(Option::is_none),
            "premise: the clock moved inside the turn"
        );
        let ends = write_ends(&scene.soak);
        assert_eq!(ends, (failed + 1, done), "one refused write");
        let ended = aborted(key, false, 0, AbortSite::Poll);
        assert_eq!(super::ABORTED.get(), ended, "the poll ended the fill");
        drop(planted);
        scene.step();
        assert!(
            scene.soak.volume.record_window_open(),
            "premise: the next turn's read renews"
        );
        assert_eq!(
            scene.soak.failure(),
            None,
            "a closure inside a turn is no failure"
        );
        assert!(scene.soak.aborted_fill, "the pause aborted the fill");
        for _ in 0..200 {
            scene.step();
        }
    })
    .unwrap();
    assert_eq!(run.failure, None, "{run:?}");
    drop(lock);
    remove(&state);
}

#[test]
fn a_device_write_that_fails_after_the_pause_began_ends_the_soak_fill() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    use crate::storage::device::sim::Fault;
    let (state, mut lock) = scratch("reach-pause-late-failure");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        let control = scene.soak.device.clone().unwrap();
        let token = staged_fill(scene).expect("a staged fill's write");
        control.fault(
            token,
            Fault::Status(crate::storage::DeviceStatus::Kernel(-5)),
        );
        close_by_an_unavailable_read(scene, lock);
        for _ in 0..20 {
            scene.step();
        }
    })
    .unwrap();
    assert!(
        matches!(
            run.failure,
            Some(SoakFailure::Fill {
                cause: FillCause::Write,
                ..
            })
        ),
        "{run:?}"
    );
    drop(lock);
    remove(&state);
}

/// Returns `[held, second]` for two writes of the same fill. The caller must release `held`.
fn fill_with_two_writes(
    scene: &mut Scene<'_, '_, '_, '_>,
) -> Option<[crate::storage::device::CommandToken; 2]> {
    let control = scene.soak.device.clone().unwrap();
    for _ in 0..40 {
        let first = staged_fill(scene)?;
        control.hold(first);
        for _ in 0..8 {
            let outstanding = scene.soak.filling.as_ref().map_or(0, |filling| {
                filling.fill.outstanding_commands(&scene.soak.volume)
            });
            if outstanding == 2 {
                let tokens = write_tokens(&control);
                let at = tokens.iter().position(|token| *token == first)?;
                return tokens.get(at + 1).map(|second| [first, *second]);
            }
            scene.step_at_zero_age();
        }
        control.release(first);
    }
    None
}

#[test]
fn a_device_write_that_fails_beside_an_outstanding_write_of_a_paused_fill_ends_the_soak_fill() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    use crate::storage::device::sim::Fault;
    let (state, mut lock) = scratch("reach-pause-failure-beside-held");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        let control = scene.soak.device.clone().unwrap();
        let [held, failed] =
            fill_with_two_writes(scene).expect("premise: a fill with two writes at the device");
        control.fault(
            failed,
            Fault::Status(crate::storage::DeviceStatus::Kernel(-5)),
        );
        close_by_an_unavailable_read(scene, lock);
        let filling = scene.soak.filling.as_ref();
        let filling = filling.expect("premise: the pause holds the fill for its outstanding write");
        assert!(filling.paused, "premise: the fill is the pause's");
        assert!(
            filling.fill.terminal_failed(&scene.soak.volume),
            "premise: the device failed one write"
        );
        assert_eq!(
            filling.fill.outstanding_commands(&scene.soak.volume),
            1,
            "premise: the held write is outstanding"
        );
        assert!(
            matches!(
                scene.soak.failure(),
                Some(SoakFailure::Fill {
                    cause: FillCause::Write,
                    ..
                })
            ),
            "the pause recorded the failed write: {:?}",
            scene.soak.failure()
        );
        control.release(held);
    })
    .unwrap();
    assert!(
        matches!(
            run.failure,
            Some(SoakFailure::Fill {
                cause: FillCause::Write,
                ..
            })
        ),
        "{run:?}"
    );
    drop(lock);
    remove(&state);
}

#[test]
fn a_run_that_ends_paused_after_it_served_ends_unrenewed() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-end-paused");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        close_by_an_unavailable_read(scene, lock);
        assert!(!scene.soak.volume.record_window_open(), "premise: paused");
        assert_eq!(scene.soak.failure(), None, "premise: one closed read");
    })
    .unwrap();
    assert!(
        matches!(
            run.failure,
            Some(SoakFailure::Unrenewed { reads, store: Some(_) }) if reads < super::CLOSED_READS
        ),
        "{run:?}"
    );
    drop(lock);
    remove(&state);
}

#[test]
fn a_run_whose_last_turn_reached_live_and_whose_window_expired_ends_unrenewed() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-live-last-turn");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        for _ in 0..400 {
            scene.step();
            if live(&scene.soak) {
                break;
            }
        }
        assert!(live(&scene.soak), "premise: the last turn reached Live");
        assert!(scene.soak.volume.record_window_open(), "premise: open");
        assert_eq!(scene.soak.failure(), None);
        scene.now.set(WINDOW);
        assert!(!scene.soak.volume.record_window_open(), "premise: expired");
    })
    .unwrap();
    let unrenewed = SoakFailure::Unrenewed {
        reads: 0,
        store: None,
    };
    assert_eq!(run.failure, Some(unrenewed), "{run:?}");
    assert!(
        names_failure(&run.line, Some(unrenewed)),
        "the lifecycle line names the failure whole: {run:?}"
    );
    assert!(code(&run.line, "opened fresh"), "{run:?}");
    drop(lock);
    remove(&state);
}

#[test]
fn asking_whether_the_soak_is_paused_counts_no_closure_and_a_paused_turn_counts_one() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-ask-paused");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        scene.step();
        let before = scene.soak.closures;
        scene.now.set(WINDOW);
        assert!(scene.soak.paused() && scene.soak.paused());
        assert_eq!(scene.soak.closures, before, "asking counts nothing");
        shard_mode(lock, 0o644);
        scene.step();
        shard_mode(lock, 0o600);
        assert_eq!(scene.soak.closures, before + 1, "the turn counts one");
        assert!(scene.soak.paused() && scene.soak.paused());
        assert_eq!(scene.soak.closures, before + 1, "asking counts nothing");
    })
    .unwrap();
    drop(run);
    drop(lock);
    remove(&state);
}

#[test]
fn begin_replay_ahead_of_loaded_writes_no_label() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    use crate::storage::Readiness as State;
    let (state, mut lock) = scratch("reach-replay-early");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WIDE, |scene, lock| {
        let pending = |lock: &OwnerLock| {
            shard_now(lock).label.map(|label| label.state) == Some(LabelState::Pending)
        };
        let mut early = false;
        for _ in 0..400 {
            scene.step();
            if pending(lock) && scene.soak.volume.readiness() == State::Loading {
                early = true;
                break;
            }
        }
        assert!(early, "premise: the run formatted under a pending label");
        let before = shard_now(lock);
        assert_eq!(
            super::open::begin_replay(&mut scene.soak.volume, Some(&mut *scene.records)),
            Ok(Some(false))
        );
        assert!(pending(lock), "the label stays pending ahead of Loaded");
        assert_eq!(shard_now(lock).attempts, before.attempts);
        assert_eq!(scene.soak.volume.readiness(), State::Loading);
    })
    .unwrap();
    drop(run);
    drop(lock);
    remove(&state);
}

#[test]
fn a_read_whose_first_command_meets_the_window_s_end_pauses_the_soak() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let mut refused_paused = Vec::new();
    for n in 1..=16 {
        let (state, mut lock) = scratch(&format!("reach-submit-closed-{n}"));
        let device = media(MEDIA);
        let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
            let published = |soak: &SimSoak<'_, '_>| {
                soak.volume.readiness() == Readiness::Live
                    && soak.published.iter().any(Option::is_some)
            };
            assert!(scene.until(2000, published), "premise: a published key");
            let key = scene
                .soak
                .published
                .iter()
                .position(Option::is_some)
                .unwrap() as u8;
            let planted = NoRead::planted();
            let admitted = scene.soak.next_id;
            let control = scene.soak.device.clone().unwrap();
            let commands = control.accepted(Operation::Read) + control.pending();
            STEP_AT.set(Some((n, WINDOW)));
            let _ = scene.soak.read(key);
            let reached = STEP_AT.take().is_none();
            assert_eq!(
                scene.soak.failure(),
                None,
                "reading {n} past the window's end"
            );
            if reached && scene.soak.next_id == admitted {
                refused_paused.push(n);
                assert!(
                    scene.soak.paused(),
                    "reading {n}: the refusal is the pause's"
                );
                assert_eq!(
                    control.accepted(Operation::Read) + control.pending(),
                    commands,
                    "reading {n}: the volume sent no device command"
                );
            }
            drop(planted);
        });
        let _ = run;
        drop(lock);
        remove(&state);
    }
    assert!(
        refused_paused.contains(&1),
        "reading 1 meets the window's end at the read's first command: {refused_paused:?}"
    );
}

#[test]
fn a_deferred_draw_taken_behind_a_rewrite_of_the_mappings_refuses_before_the_store() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let mut setup = crate::bind::authority_tests::Setup::new();
    let mut mappings = setup.lock.mappings().unwrap();
    let recorded = mappings.nvme.take().unwrap();
    let single = NvmeBinding {
        kind: DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        serial: "AWS1F2E3D4C5B6A7980".into(),
        ..recorded
    };
    mappings.nvme = Some(single.clone());
    mappings.write(&setup.state.join("mappings")).unwrap();
    let draw = super::draw(&mut setup.lock, own());
    mappings.nvme = Some(NvmeBinding {
        volume: "vol-0b".into(),
        ..single
    });
    mappings.write(&setup.state.join("mappings")).unwrap();
    let taken = draw.take(&setup.lock).map(drop);
    assert!(taken.is_err(), "{taken:?}");
    assert!(
        !setup.state.join(super::STORE_DIR).exists(),
        "the store stays absent"
    );
}

#[test]
fn a_fill_whose_publish_meets_a_window_that_closed_inside_the_turn_is_aborted_with_no_failure() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-publish-closed");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        let ready = |soak: &SimSoak<'_, '_>| {
            soak.filling
                .as_ref()
                .is_some_and(|fill| !fill.paused && fill.fill.progress(&soak.volume).is_ready())
        };
        assert!(scene.until(2000, ready), "premise: a fill ready to publish");
        let key = scene.soak.filling.as_ref().unwrap().key;
        let now = Rc::clone(&scene.now);
        super::AT_ADVANCE.with_borrow_mut(|hook| {
            *hook = Some(Box::new(move || now.set(WINDOW)));
        });
        scene.step();
        let unfired = super::AT_ADVANCE.with_borrow_mut(Option::take).is_some();
        assert!(!unfired, "premise: the window closed in the turn's advance");
        assert!(scene.soak.paused(), "premise: the window reads closed");
        assert!(scene.soak.filling.is_none(), "the fill ended");
        assert!(scene.soak.aborted_fill, "the refused publish is an abort");
        assert!(
            scene.soak.published[usize::from(key)].is_none(),
            "the fill did not publish"
        );
        assert_eq!(scene.soak.failure(), None);
    })
    .unwrap();
    assert!(run.line.contains("\"aborted_fill\": true"), "{run:?}");
    drop(lock);
    remove(&state);
}

#[test]
fn a_paused_fill_whose_write_outlasts_the_patience_ends_the_soak_fill() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-pause-patience");
    let device = media(MEDIA);
    let mut held_key = None;
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        let control = scene.soak.device.clone().unwrap();
        let token = staged_fill(scene).expect("a staged fill's write");
        control.hold(token);
        let key = scene.soak.filling.as_ref().unwrap().key;
        held_key = Some(key);
        close_by_an_unavailable_read(scene, lock);
        let marked = |soak: &SimSoak<'_, '_>| soak.filling.as_ref().is_some_and(|fill| fill.paused);
        assert!(marked(&scene.soak), "premise: the pause holds the fill");
        scene.step_at_zero_age();
        assert!(marked(&scene.soak), "premise: it waits inside the patience");
        assert_eq!(scene.soak.failure(), None);
        let patience = scene.soak.config.patience;
        scene.soak.config.patience = std::time::Duration::ZERO;
        scene.step();
        scene.soak.config.patience = patience;
        assert_eq!(
            scene.soak.failure(),
            Some(SoakFailure::Fill {
                key,
                cause: FillCause::Overdue
            })
        );
        assert!(scene.soak.filling.is_none(), "the fill ended");
        assert!(scene.soak.aborted_fill);
        control.release(token);
    })
    .unwrap();
    let key = held_key.expect("the drive ran");
    assert_eq!(
        run.failure,
        Some(SoakFailure::Fill {
            key,
            cause: FillCause::Overdue
        }),
        "{run:?}"
    );
    drop(lock);
    remove(&state);
}

#[test]
fn a_fill_the_pause_held_for_its_write_is_aborted_when_the_window_renews_first() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-pause-renew-held");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        let control = scene.soak.device.clone().unwrap();
        let token = staged_fill(scene).expect("a staged fill's write");
        control.hold(token);
        let key = scene.soak.filling.as_ref().unwrap().key;
        close_by_an_unavailable_read(scene, lock);
        assert!(
            scene
                .soak
                .filling
                .as_ref()
                .is_some_and(|filling| filling.paused),
            "premise: the pause holds the fill for its write"
        );
        scene.now.set(2 * PERIOD);
        scene.step_at_zero_age();
        assert!(scene.soak.volume.record_window_open(), "premise: renewed");
        control.release(token);
        for _ in 0..20 {
            scene.step_at_zero_age();
        }
        assert!(scene.soak.aborted_fill, "the held fill was aborted");
        assert!(
            scene.soak.published[usize::from(key)].is_none(),
            "the held fill did not publish"
        );
        assert_eq!(scene.soak.failure(), None);
    })
    .unwrap();
    assert_eq!(run.failure, None, "{run:?}");
    drop(lock);
    remove(&state);
}

/// The next turn that draws an action selects a read of key `n`.
fn feed_read(soak: &mut SimSoak<'_, '_>, n: u8) {
    let read = crate::sim::action::ActionKind::Read;
    let at = super::WORKLOAD.iter().position(|&action| action == read);
    let sites = [super::ACTION, super::KEY, super::LENGTH];
    let mut chooser = crate::sim::choice::Chooser::fed(&sites, vec![at.unwrap() as u8, n]);
    chooser.launch(super::ACTOR);
    soak.chooser = chooser;
}

fn accepted_and_pending(control: &crate::storage::device::sim::SimControl) -> [usize; 3] {
    [
        control.accepted(Operation::Read),
        control.accepted(Operation::Write),
        control.pending(),
    ]
}

/// The passing turn establishes that a read of the published key reaches the device when the handle check succeeds.
#[test]
fn a_handle_that_fails_its_check_while_the_window_reads_open_starts_no_work_in_that_turn() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (other_state, mut other_lock) = scratch("reach-swap-source");
    let foreign = (0..3)
        .map(|_| open(&mut other_lock, &nvme()).unwrap().read)
        .last()
        .unwrap();
    let (state, mut lock) = scratch("reach-swap");
    let device = media(MEDIA);
    let mut foreign = Some(foreign);
    let run = run_over(&mut lock, &device, WIDE, |scene, _| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live), "the first read opens the window");
        for _ in 0..200 {
            scene.step();
        }
        assert_eq!(scene.soak.failure(), None);
        assert!(
            scene.soak.volume.record_window_open(),
            "premise: the window reads open"
        );
        let published = |soak: &SimSoak<'_, '_>| soak.published.iter().any(Option::is_some);
        assert!(scene.until(2000, published), "premise: a published key");
        let key = scene.soak.published.iter().position(Option::is_some);
        let key = key.unwrap() as u8;
        let control = scene.soak.device.clone().unwrap();
        feed_read(&mut scene.soak, key);
        let (admitted, reads) = (scene.soak.next_id, control.accepted(Operation::Read));
        scene.step();
        assert_eq!(scene.soak.failure(), None);
        assert!(
            scene.soak.next_id == admitted + 1 && control.accepted(Operation::Read) > reads,
            "premise: a turn whose handle passes admits the fed read and the device accepts it"
        );
        assert!(
            scene.soak.is_published(key) && scene.soak.room().is_ok(),
            "premise: the same read is open to the next turn"
        );
        feed_read(&mut scene.soak, key);
        let before = (scene.soak.next_id, accepted_and_pending(&control));
        scene.records.enroll(foreign.take());
        scene.step();
        assert_eq!(scene.soak.failure(), Some(SoakFailure::Label));
        assert_eq!(
            (scene.soak.next_id, accepted_and_pending(&control)),
            before,
            "the failing turn admits nothing and the device's accepted and pending commands stand"
        );
        assert_ne!(
            scene.soak.volume.readiness(),
            Readiness::Live,
            "the failing turn closes the volume"
        );
    })
    .unwrap();
    assert_eq!(run.failure, Some(SoakFailure::Label), "{run:?}");
    drop((lock, other_lock));
    remove(&state);
    remove(&other_state);
}

/// After the volume reaches `Readiness::Live`, enrolling another store's read with the run's attempt count causes
/// `SoakFailure::Label` on the next turn.
#[test]
fn a_checked_handle_that_takes_another_store_s_read_at_its_own_attempt_ends_label() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (other_state, mut other_lock) = scratch("reach-swap-equal-source");
    let foreign = (0..2)
        .map(|_| open(&mut other_lock, &nvme()).unwrap().read)
        .last()
        .unwrap();
    let (state, mut lock) = scratch("reach-swap-equal");
    open(&mut lock, &nvme()).unwrap();
    assert_eq!(
        foreign.read().value().attempts,
        shard_now(&lock).attempts + 1,
        "premise: the foreign read names the attempt the run's own bump takes"
    );
    let device = media(MEDIA);
    let mut foreign = Some(foreign);
    let run = run_over(&mut lock, &device, WIDE, |scene, _| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live), "the first read opens the window");
        assert_eq!(scene.soak.failure(), None);
        let admitted = scene.soak.next_id;
        scene.records.enroll(foreign.take());
        scene.step();
        assert_eq!(scene.soak.failure(), Some(SoakFailure::Label));
        assert_eq!(
            scene.soak.next_id, admitted,
            "the failing turn admits nothing"
        );
    })
    .unwrap();
    assert_eq!(run.failure, Some(SoakFailure::Label), "{run:?}");
    drop((lock, other_lock));
    remove(&state);
    remove(&other_state);
}

/// Enrolling the store's later bump read, which names the next attempt, causes `SoakFailure::Label` before the
/// handle sends a shard-record read or the device accepts a write.
#[test]
fn a_handle_enrolled_for_a_later_tenure_of_its_own_store_ends_label_ahead_of_any_read() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-later-tenure");
    let device = media(MEDIA);
    let before = device.borrow().clone();
    let run = run_over(&mut lock, &device, WIDE, |scene, lock| {
        let later = open(lock, &nvme()).unwrap().read;
        assert_eq!(
            later.read().value().attempts,
            scene.soak.volume.tenure().target().attempts + 1,
            "premise: the later bump names the next attempt"
        );
        scene.records.enroll(Some(later));
        scene.step();
        assert_eq!(scene.soak.failure(), Some(SoakFailure::Label));
        assert_eq!(scene.records.sent_at(), None, "no read was sent");
    })
    .unwrap();
    assert_eq!(run.failure, Some(SoakFailure::Label), "{run:?}");
    assert_eq!(run.writes, 0, "{run:?}");
    assert!(*device.borrow() == before, "the device keeps every byte");
    assert_eq!(run.label, None, "{run:?}");
    drop(lock);
    remove(&state);
}

#[test]
fn an_own_store_check_whose_client_read_fails_ends_the_turn_records_ahead_of_any_naming_read() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-own-read-fails");
    let device = media(MEDIA);
    let before = device.borrow().clone();
    let unavailable = SoakFailure::Records {
        class: crate::failover::report::StoreClass::Unavailable,
        error: crate::storage::store::StoreError::Unavailable,
    };
    let run = run_over(&mut lock, &device, WIDE, |scene, lock| {
        shard_mode(lock, 0o644);
        scene.step();
        shard_mode(lock, 0o600);
        assert_eq!(scene.soak.failure(), Some(unavailable));
        assert_eq!(scene.records.sent_at(), None, "no naming read was sent");
        assert_ne!(
            scene.soak.volume.readiness(),
            Readiness::Live,
            "the failing turn closes the volume"
        );
    })
    .unwrap();
    assert_eq!(run.failure, Some(unavailable), "{run:?}");
    assert_eq!(run.writes, 0, "{run:?}");
    assert!(*device.borrow() == before, "the device keeps every byte");
    assert_eq!(run.label, None, "{run:?}");
    drop(lock);
    remove(&state);
}

/// The returned `ReadOp` identifies the read admitted before the window closed.
fn a_read_behind_a_renewed_closure(
    scene: &mut Scene<'_, '_, '_, '_>,
    withdraw: bool,
) -> crate::storage::ReadOp {
    let published = |soak: &SimSoak<'_, '_>| {
        soak.volume.readiness() == Readiness::Live && soak.published.iter().any(Option::is_some)
    };
    assert!(scene.until(2000, published), "premise: a published key");
    let key = scene
        .soak
        .published
        .iter()
        .position(Option::is_some)
        .unwrap() as u8;
    let admitted = scene.soak.next_id;
    let _ = scene.soak.read(key);
    assert!(
        scene.soak.next_id > admitted,
        "premise: the read is admitted"
    );
    let read = scene.soak.reads.last().unwrap();
    let (op, closures) = (read.op, read.closures);
    scene.now.set(WINDOW);
    assert!(scene.soak.observed_pause(), "the window closes");
    assert_eq!(scene.soak.closures, closures + 1);
    assert_eq!(
        super::open::read_step(&mut scene.soak.volume, scene.records),
        Ok(super::open::Step::Renewed)
    );
    assert!(
        !scene.soak.observed_pause(),
        "the next due read renews the window"
    );
    if withdraw {
        scene
            .soak
            .volume
            .authority_event(crate::failover::serving::Event::Withdraw(Cause::Flipped));
        assert_eq!(
            scene.soak.volume.authority_withdrawal(),
            Some(Cause::Flipped)
        );
    }
    op
}

#[test]
fn a_withdrawal_outside_a_due_read_behind_a_renewed_closure_fails_the_run_withdrawn() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-withdrawn-behind-closure");
    let device = media(MEDIA);
    let withdrawn = Some(SoakFailure::Withdrawn {
        cause: Cause::Flipped,
    });
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        a_read_behind_a_renewed_closure(scene, true);
        scene.step();
        assert_eq!(scene.soak.failure(), withdrawn);
    })
    .unwrap();
    assert_eq!(run.failure, withdrawn, "{run:?}");
    drop(lock);
    remove(&state);
}

#[test]
fn a_quiesced_read_behind_a_renewed_closure_is_the_pause_s_only_while_no_withdrawal_stands() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    use crate::storage::ReadStatus;
    for withdraw in [false, true] {
        let (state, mut lock) = scratch(&format!("reach-quiesced-behind-closure-{withdraw}"));
        let device = media(MEDIA);
        let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
            let op = a_read_behind_a_renewed_closure(scene, withdraw);
            scene.soak.done(op, ReadStatus::Quiesced);
            let failure = scene.soak.failure();
            let withdrawn = withdraw.then_some(SoakFailure::Withdrawn {
                cause: Cause::Flipped,
            });
            assert_eq!(
                failure, withdrawn,
                "withdraw={withdraw}: a read that ends Quiesced behind the planted withdrawal fails the run \
                 with its cause, and one behind a renewed closure alone is the pause's"
            );
        })
        .unwrap();
        drop(run);
        drop(lock);
        remove(&state);
    }
}

/// The record window expires after a turn's pause check with no fill open, and that turn's poll refuses a read's
/// next command. The poll counts the closure, so the read's `Quiesced` end is the pause's even when the next turn's
/// shard read reopens the window before that end arrives. Reading `n` of the serving clock inside the poll moves
/// the clock to the window's end; the case holds for each `n` and names the readings that met the later command.
#[test]
fn a_later_command_refused_at_a_closure_the_next_read_renews_ends_its_read_as_the_pause_s() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let several = |len: usize| len > 2 * BUFFER as usize;
    let mut refused_later = Vec::new();
    for n in 1..=24 {
        let (state, mut lock) = scratch(&format!("reach-closure-inside-poll-{n}"));
        let device = media(MEDIA);
        let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
            let long = |soak: &SimSoak<'_, '_>| {
                soak.volume.readiness() == Readiness::Live
                    && soak.filling.is_none()
                    && soak.reads.is_empty()
                    && soak
                        .published
                        .iter()
                        .flatten()
                        .any(|published| several(published.len))
            };
            assert!(
                scene.until(4000, long),
                "premise: a published body of several commands with nothing in flight"
            );
            let key = scene
                .soak
                .published
                .iter()
                .position(|published| published.is_some_and(|published| several(published.len)))
                .unwrap() as u8;
            let control = scene.soak.device.clone().unwrap();
            let _ = scene.soak.read(key);
            let read = scene.soak.reads.last();
            let read = read.expect("premise: the read is admitted");
            let (op, closures) = (read.op, read.closures);
            let sent = control.accepted(Operation::Read);
            STEP_AT.set(Some((n, WINDOW)));
            scene.soak.poll();
            if STEP_AT.take().is_some() {
                return;
            }
            let later = scene
                .soak
                .reads
                .iter()
                .find(|read| read.op == op)
                .is_some_and(|read| !read.bytes.is_empty() && read.bytes.len() < read.len)
                && control.accepted(Operation::Read) == sent;
            scene.step();
            assert!(
                scene.soak.volume.record_window_open(),
                "reading {n}: the next turn's read renews"
            );
            for _ in 0..4 {
                scene.step();
            }
            assert_eq!(
                scene.soak.failure(),
                None,
                "reading {n}: a Quiesced end behind the closure is the pause's"
            );
            if later {
                refused_later.push(n);
                assert!(
                    scene.soak.reads.iter().all(|read| read.op != op),
                    "reading {n}: the read ended"
                );
                assert_eq!(
                    scene.soak.closures,
                    closures + 1,
                    "reading {n}: the poll counted the closure"
                );
            }
        })
        .unwrap();
        assert_eq!(run.failure, None, "reading {n}: {run:?}");
        drop(lock);
        remove(&state);
    }
    assert!(
        !refused_later.is_empty(),
        "a reading inside the poll meets the window's end at the read's later command"
    );
}

/// What [`watch`] did at the serving clock's samples.
#[derive(Default)]
struct Watched {
    posted: Cell<bool>,
    moved: Cell<bool>,
}

/// The sample of the serving clock at which [`watch`] moves the scene's clock to the window's end.
#[derive(Clone, Copy)]
enum End {
    /// The first sample behind the device's acceptance of this many read commands.
    Accepted(usize),
    /// A sample behind this many calls of the driver, the first such sample once `skip` of them have passed.
    Behind(usize, u32),
    /// No sample: the window stays open.
    Open,
}

/// Watches each sample of the serving clock up to the selected reading or its disarming. The first sample behind
/// a call that the driver took since it had taken `calls` posts the completions of `held`: the first call of a
/// poll with no command to submit is its pick, so that pick hands none of them over and the collection's first
/// take reaps them. The clock moves to `at`, the window's end, at the sample `end` names.
fn watch(
    control: crate::storage::device::sim::SimControl,
    calls: usize,
    held: Vec<crate::storage::device::CommandToken>,
    (end, at): (End, u64),
    watched: Rc<Watched>,
) {
    AT_READING.set(Some(Box::new(move || {
        let made = control.driver_calls() - calls;
        if made >= 1 && !watched.posted.replace(true) {
            for token in &held {
                control.release(*token);
                control.post(*token);
            }
        }
        let reached = match end {
            End::Accepted(reads) => control.accepted(Operation::Read) >= reads,
            End::Behind(behind, _) => made >= behind,
            End::Open => false,
        };
        match (reached, end) {
            (true, End::Behind(behind, skip)) if skip > 0 => {
                let end = End::Behind(behind, skip - 1);
                watch(control, calls, held, (end, at), watched);
            }
            (true, _) => {
                STEP_AT.set(Some((1, at)));
                watched.moved.set(true);
            }
            (false, _) => watch(control, calls, held, (end, at), watched),
        }
    })));
}

/// The key of a published body of at most three quarters of a read buffer, and the key of each published body of
/// more than one buffer and at most one and three quarters, where the volume is live, the soak's ledger holds no
/// read, and a fill is open or not as `filling` says. A record's header lies within the quarter, so a read of the
/// first body takes one command and a read of each other takes two.
fn one_and_twos(soak: &SimSoak<'_, '_>, filling: bool) -> Option<(u8, Vec<u8>)> {
    if soak.volume.readiness() != Readiness::Live
        || !soak.reads.is_empty()
        || soak.filling.is_some() != filling
    {
        return None;
    }
    let buffer = BUFFER as usize;
    let sized = |fits: &dyn Fn(usize) -> bool| -> Vec<u8> {
        let lens = soak.published.iter().enumerate();
        let fitting = lens.filter(|(_, published)| {
            (published.as_ref()).is_some_and(|published| fits(published.len))
        });
        fitting.map(|(at, _)| at as u8).collect()
    };
    let one = *sized(&|len| len <= buffer - buffer / 4).first()?;
    let twos = sized(&|len| len > buffer && len <= 2 * buffer - buffer / 4);
    (!twos.is_empty()).then_some((one, twos))
}

/// The first two keys of [`one_and_twos`].
fn one_and_two(soak: &SimSoak<'_, '_>, filling: bool) -> Option<(u8, u8)> {
    one_and_twos(soak, filling).map(|(one, twos)| (one, twos[0]))
}

/// The place of the window's end in [`a_collection_with_held_grants`].
#[derive(Debug, Clone, Copy, PartialEq)]
enum Place {
    /// The second held grant's submit. The device accepts the first held grant's command, and the next reading of
    /// the serving clock, which that acceptance alone selects, is the window's end.
    SecondGrant,
    /// The reading that opens the collection's second take, ahead of the held grants. A sample ahead of the
    /// grants sees this end as one behind them does.
    SecondTake,
    /// The first reading behind the device's acceptance of the last held grant's command. The device accepts each
    /// held grant's command, and a sample ahead of the last grant reads the window open.
    BehindGrants,
    /// No reading: the window stays open and the device accepts each held grant's command.
    Nowhere,
}

/// What [`a_collection_with_held_grants`] read behind its poll.
struct Collected {
    /// Each read of two commands, by its operation, its key and the generation it reads.
    held: Vec<(crate::storage::ReadOp, u8, u32)>,
    /// The held reads whose second command the device accepted, by the range the command reads.
    taken: Vec<crate::storage::ReadOp>,
    /// The closure count at the held reads' admission.
    admitted: u64,
    /// The closure count behind the poll, ahead of any renewal.
    counted: u64,
    /// For each time the soak asked inside the poll whether it is paused, the held grants' commands that the
    /// device had accepted by then.
    asked: Vec<usize>,
    /// The failure behind the poll.
    failure: Option<SoakFailure>,
}

/// Runs a deadline's collection that holds a grant back for each key of `twos` and attempts each behind its
/// judgment.
///
/// A read of one command, of key `one`, stands at its deadline, and a read of two commands of each key of `twos`
/// is admitted behind it; the device holds the first command of each. The poll at the deadline picks none of
/// the completions. They are posted behind its pick, so the first take reaps them: it credits the due read and
/// holds the grant of each later read back. The taking ends at its second take, which is idle.
fn a_collection_with_held_grants(
    scene: &mut Scene<'_, '_, '_, '_>,
    one: u8,
    twos: &[u8],
    place: Place,
) -> Collected {
    let control = scene.soak.device.clone().unwrap();
    control.clear_capture();
    let mut tokens = vec![held_first(&mut scene.soak, &control, one)];
    let read = scene.soak.reads.last_mut().expect("the due read");
    read.deadline = read.admitted_at;
    tokens.extend(
        twos.iter()
            .map(|key| held_first(&mut scene.soak, &control, *key)),
    );
    let reads = &scene.soak.reads[scene.soak.reads.len() - twos.len()..];
    let held: Vec<_> = (reads.iter())
        .map(|read| (read.op, read.key, read.generation))
        .collect();
    let lens: Vec<usize> = reads.iter().map(|read| read.len).collect();
    let admitted = reads[0].closures;
    let firsts = captured_reads(&control);
    assert_eq!(
        firsts.iter().map(|(token, _)| *token).collect::<Vec<_>>(),
        tokens,
        "premise: the capture holds the first commands in the order of their reads"
    );
    let mut starts: Vec<_> = (firsts[1..].iter())
        .map(|(_, first)| first.start())
        .collect();
    starts.sort_unstable();
    starts.dedup();
    assert_eq!(
        starts.len(),
        twos.len(),
        "premise: each held read starts at a range of its own, which ties a later command to its read"
    );
    let sent = control.accepted(Operation::Read);
    let (end, taken) = match place {
        Place::SecondGrant => (End::Accepted(sent + 1), 1),
        Place::SecondTake => (End::Behind(2, 1), 0),
        Place::BehindGrants => (End::Accepted(sent + twos.len()), twos.len()),
        Place::Nowhere => (End::Open, twos.len()),
    };
    let watched = Rc::new(Watched::default());
    let calls = control.driver_calls();
    let window = scene.soak.volume.serving_window();
    let at = window.1.expect("premise: the record window has an end");
    watch(
        control.clone(),
        calls,
        tokens,
        (end, at),
        Rc::clone(&watched),
    );
    let asked = Rc::new(std::cell::RefCell::new(Vec::new()));
    let (asks, counts) = (Rc::clone(&asked), control.clone());
    super::AT_PAUSE_CHECK.set(Some(Box::new(move || {
        let accepted = counts.accepted(Operation::Read) - sent;
        asks.borrow_mut().push(accepted);
    })));
    scene.soak.poll();
    super::AT_PAUSE_CHECK.take();
    AT_READING.take();
    // The window's end lies behind the last grant whether or not the collection took a reading there.
    let moved = watched.moved.get() || place == Place::BehindGrants;
    if place == Place::BehindGrants {
        scene.now.set(at);
    }
    let first_buffer_alone = (held.iter().zip(&lens)).all(|((op, ..), len)| {
        let mut reads = scene.soak.reads.iter();
        reads.any(|read| read.op == *op && !read.bytes.is_empty() && read.bytes.len() < *len)
    });
    let closed = scene.soak.paused();
    assert_eq!(
        (
            watched.posted.get(),
            moved,
            scene.soak.reads.len(),
            first_buffer_alone,
            control.accepted(Operation::Read) - sent,
            closed,
        ),
        (
            true,
            place != Place::Nowhere,
            twos.len(),
            true,
            taken,
            place != Place::Nowhere
        ),
        "premise: (the completions were posted behind the poll's pick, the clock moved, the reads the ledger \
         holds, whether each later read holds its first buffer and no more, the read commands the device \
         accepted behind the first ones, whether the window reads closed): a take credited the due read and \
         held each grant, and the collection attempted them with the window's end at {place:?}"
    );
    // A read's second command starts where its first ended, which ties a command the device accepted to its read.
    let seconds = captured_reads(&control).split_off(firsts.len());
    let taken = seconds.iter().map(|(_, second)| {
        let first = firsts[1..]
            .iter()
            .position(|(_, first)| first.end() == second.start());
        held[first.expect("premise: the accepted command continues a held read")].0
    });
    Collected {
        taken: taken.collect(),
        held,
        admitted,
        counted: scene.soak.closures,
        asked: asked.take(),
        failure: scene.soak.failure(),
    }
}

/// Takes the renewal in a real turn and runs real turns until the ledger holds none of the held reads, then
/// returns for each held read whether the device took its held grant's command and whether its key reads whole
/// in the soak's own mark, sorted. The soak sets that mark at a `Complete` end whose bytes match the generation
/// its key publishes, and it lets a read of that generation leave the ledger with no mark and no failure at a
/// `Quiesced` end alone, since a turn asks no cancel.
fn ends_in_real_turns(
    scene: &mut Scene<'_, '_, '_, '_>,
    collected: &Collected,
) -> Vec<(bool, bool)> {
    let ours = |op| collected.held.iter().any(|(held, ..)| *held == op);
    let keyed = |key| collected.held.iter().any(|(_, held, _)| *held == key);
    let strangers =
        |soak: &SimSoak<'_, '_>| (soak.reads.iter()).any(|read| keyed(read.key) && !ours(read.op));
    let live = |soak: &SimSoak<'_, '_>| soak.reads.iter().any(|read| ours(read.op));
    scene.step();
    assert!(
        scene.soak.volume.record_window_open(),
        "premise: the next turn's read renews"
    );
    let mut alone = !strangers(&scene.soak);
    for _ in 0..8 {
        if !live(&scene.soak) {
            break;
        }
        scene.step();
        alone &= !strangers(&scene.soak);
    }
    let republished = collected.held.iter().any(|(_, key, generation)| {
        let published = scene.soak.published[usize::from(*key)].as_ref();
        published.map(|published| published.generation) != Some(*generation)
    });
    assert!(
        !live(&scene.soak) && alone && !republished,
        "premise: each held read ended within eight turns, no other read of their keys stood in the ledger, \
         and each key still publishes the generation its read read"
    );
    let mut ends: Vec<(bool, bool)> = (collected.held.iter())
        .map(|(op, key, _)| {
            (
                collected.taken.contains(op),
                scene.soak.whole[usize::from(*key)],
            )
        })
        .collect();
    ends.sort_unstable();
    ends
}

/// A deadline's collection gives the grants its takes held back behind its judgment, where no poll stands to
/// sample the record window. Two reads of two commands, of two keys, earn their second grants in a take. The
/// window's end is the second grant's own submit, which the volume refuses, and the next turn's shard read
/// reopens the window before that read's `Quiesced` end arrives. The collection counts the closure behind the
/// grants it attempted, so the end is the pause's, and the read whose command the device took ends whole. A soak
/// that samples the window in its poll alone, or ahead of the grants, counts no closure there and fails the run
/// `Read` with status `Quiesced`. A second leg puts the window's end ahead of both grants, at the reading that
/// opens the second take: the volume refuses both, both reads end `Quiesced`, and the closure is counted once. A
/// sample ahead of the grants passes that leg by its nature, since the window reads closed there already. A
/// third leg holds one grant with the window's end at that reading: the volume refuses it, its read ends
/// `Quiesced`, and the closure is counted once. A fourth leg puts the window's end behind both grants, at the
/// first reading once the device has accepted the last grant's command: both reads end whole, and the collection
/// counts the closure ahead of the renewal. A soak that samples ahead of each grant reads the window open at its
/// last sample and counts no closure there. Each leg also reads where the soak asked whether it is paused inside
/// the poll, by the held grants' commands the device had accepted by then: once behind the poll's events, ahead
/// of every grant, and once behind the last attempt. A soak that samples behind each grant it attempts asks more
/// often; the closure count does not tell it, since repeated samples of one closure count once, and a sample
/// can be the first to see a suspend.
#[test]
fn a_held_grant_refused_at_a_closure_the_next_read_renews_ends_its_read_as_the_pause_s() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (refused, taken) = ((false, false), (true, true));
    let legs = [
        (Place::SecondGrant, vec![refused, taken]),
        (Place::SecondTake, vec![refused, refused]),
        (Place::SecondTake, vec![refused]),
        (Place::BehindGrants, vec![taken, taken]),
    ];
    for (place, ended) in legs {
        let grants = ended.len();
        let (state, mut lock) = scratch(&format!("reach-closure-at-held-grant-{place:?}-{grants}"));
        let device = media(MEDIA);
        let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
            let bodies = |soak: &SimSoak<'_, '_>| {
                one_and_twos(soak, false).filter(|(_, twos)| twos.len() >= grants)
            };
            assert!(
                scene.until(4000, |soak| bodies(soak).is_some()),
                "premise: a published body of one command and {grants} of two, with no read in flight"
            );
            let (one, twos) = bodies(&scene.soak).unwrap();
            scene.soak.whole.fill(false);
            let collected = a_collection_with_held_grants(scene, one, &twos[..grants], place);
            assert_eq!(collected.failure, None, "{place:?} of {grants}: premise");
            assert_eq!(
                collected.asked,
                [0, collected.taken.len()],
                "{place:?} of {grants}: (the held grants' commands the device had accepted, at each time the \
                 soak asked inside the poll whether it is paused): the poll's sample stands ahead of every \
                 grant, and the collection takes one more, behind its last attempt"
            );
            let ends = ends_in_real_turns(scene, &collected);
            assert_eq!(
                scene.soak.failure(),
                None,
                "{place:?} of {grants}: a Quiesced end behind a closure that a held grant met is the pause's"
            );
            assert_eq!(
                ends, ended,
                "{place:?} of {grants}: (whether the device took the operation's held grant, whether its key reads \
                 whole), by operation: an operation whose grant the volume refused ended Quiesced, and \
                 one whose command the device took ended Complete"
            );
            assert_eq!(
                (collected.counted, scene.soak.closures),
                (collected.admitted + 1, collected.admitted + 1),
                "{place:?} of {grants}: (the closures counted behind the collection and ahead of the renewal, those \
                 counted behind it): the collection counted the closure once"
            );
        })
        .unwrap();
        assert_eq!(
            (run.failure, run.drained),
            (None, true),
            "{place:?} of {grants}: (the failure, whether the close drained the volume): {run:?}"
        );
        drop(lock);
        remove(&state);
    }
}

/// What the soak holds of a read where the read ends, against what it expects of the read's key.
#[derive(Debug, Clone, Copy, PartialEq)]
enum FirstPart {
    /// The first bytes of the key's content.
    Right,
    /// Bytes of another generation: the soak expects the generation behind the one the volume holds.
    Other,
    /// More bytes than the record the soak expects, each equal to the content's byte at its place.
    Longer,
}

/// The ground on which the soak takes a read's `Quiesced` end for the pause's.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Ground {
    /// The window reads closed where the soak hears of the end: the end comes in the poll that meets the window's
    /// end, ahead of that poll's count of the closure.
    Pause,
    /// A closure was counted since the read's admission: a held grant met the window's end, and the next shard
    /// read reopened the window ahead of the read's end.
    Closure,
}

/// Starts a read of `key`, a body of two commands, and polls until the read holds its first buffer, with its
/// second command at the device; then sets the clock to the window's end and polls once. That poll's deadline
/// pass reads the window's end ahead of its terminals, so the volume ends the read `Quiesced`, and the soak hears
/// of the end ahead of the poll's own sample. Returns the bytes the read held where it ended.
fn a_first_buffer_ended_in_the_poll_at_the_window_s_end(
    scene: &mut Scene<'_, '_, '_, '_>,
    key: u8,
) -> usize {
    let admitted = scene.soak.next_id;
    let _ = scene.soak.read(key);
    assert!(
        scene.soak.next_id > admitted,
        "premise: the read is admitted"
    );
    let op = scene.soak.reads.last().expect("the read").op;
    let held = |soak: &SimSoak<'_, '_>| {
        let read = soak.reads.iter().find(|read| read.op == op);
        read.map(|read| (read.bytes.len(), read.closures == soak.closures))
    };
    for _ in 0..8 {
        if held(&scene.soak).is_none_or(|(given, _)| given > 0) {
            break;
        }
        scene.soak.poll();
    }
    let (given, uncounted) = held(&scene.soak).expect("premise: the read is live");
    scene.now.set(WINDOW);
    scene.soak.poll();
    assert!(
        given > 0 && uncounted && held(&scene.soak).is_none() && scene.soak.paused(),
        "premise: the read held {given} bytes with no closure counted since its admission, the poll at the \
         window's end ended it, and the window reads closed"
    );
    given
}

/// Runs [`a_collection_with_held_grants`] with the window's end at the second held grant's submit, which the
/// volume refuses, reopens the window by a shard read and polls until the refused read ends. The collection
/// counted the closure, so that end comes on an open window, behind a closure counted since the read's
/// admission. The refused read is the one of `twos[0]`, which the premise holds. Returns the bytes it held where
/// it ended.
fn a_first_buffer_ended_behind_a_renewed_closure(
    scene: &mut Scene<'_, '_, '_, '_>,
    one: u8,
    twos: &[u8],
) -> usize {
    let collected = a_collection_with_held_grants(scene, one, twos, Place::SecondGrant);
    let refused = collected
        .held
        .iter()
        .filter(|(op, ..)| !collected.taken.contains(op));
    let refused: Vec<_> = refused.map(|(op, key, _)| (*op, *key)).collect();
    assert!(
        collected.failure.is_none()
            && collected.counted == collected.admitted + 1
            && refused.len() == 1
            && refused[0].1 == twos[0],
        "premise: the collection recorded no failure and counted the closure, and the grant the volume \
         refused is the one of key {}: {refused:?}, {:?}",
        twos[0],
        collected.failure
    );
    let op = refused[0].0;
    let live = |soak: &SimSoak<'_, '_>| {
        soak.reads
            .iter()
            .find(|read| read.op == op)
            .map(|read| read.bytes.len())
    };
    let given = live(&scene.soak).expect("premise: the refused read is live behind the collection");
    assert_eq!(
        super::open::read_step(&mut scene.soak.volume, scene.records),
        Ok(super::open::Step::Renewed),
        "premise: the next shard read renews"
    );
    for _ in 0..16 {
        if live(&scene.soak).is_none() {
            break;
        }
        scene.soak.poll();
    }
    assert!(
        live(&scene.soak).is_none() && !scene.soak.paused(),
        "premise: the refused read ended behind the renewal, on an open window"
    );
    given
}

/// Runs a read of a body of two commands to a `Quiesced` end on `ground`, with `part` as the first buffer it holds
/// there, and closes the run. The key is invalidated behind the end, so no later read of it stands between that
/// end and the run's verdict. Where the part is the right one, the end is the pause's: the run records no failure,
/// the key is not marked whole, and the rest that never came is no failure. Where it is not, the run fails
/// `Bytes`, as a complete read of those bytes does.
fn a_first_part_at_a_quiesced_end(ground: Ground, part: FirstPart) {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch(&format!("reach-first-part-{ground:?}-{part:?}"));
    let device = media(MEDIA);
    let mut wrong = None;
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
            let bodies = |soak: &SimSoak<'_, '_>| {
                one_and_twos(soak, false).filter(|(_, twos)| twos.len() >= 2)
            };
            assert!(
                scene.until(4000, |soak| bodies(soak).is_some()),
                "premise: a published body of one command and two of two, with no read in flight"
            );
            let (one, twos) = bodies(&scene.soak).unwrap();
            let (key, at) = (twos[0], usize::from(twos[0]));
            let len = scene.soak.published[at].as_ref().expect("published").len;
            match part {
                FirstPart::Right => {}
                FirstPart::Other => scene.soak.misremember(key, 1, 0),
                FirstPart::Longer => scene.soak.published[at].as_mut().expect("published").len = 1,
            }
            let published = scene.soak.published[at].as_ref().expect("published");
            let generation = published.generation;
            wrong = (part != FirstPart::Right).then_some(SoakFailure::Bytes { key, generation });
            scene.soak.whole.fill(false);
            let given = match ground {
                Ground::Pause => a_first_buffer_ended_in_the_poll_at_the_window_s_end(scene, key),
                Ground::Closure => {
                    a_first_buffer_ended_behind_a_renewed_closure(scene, one, &twos[..2])
                }
            };
            assert!(
                given > 1 && given < len,
                "premise: the read held its first buffer and no more, {given} bytes of {len}"
            );
            assert_eq!(
                (scene.soak.failure(), scene.soak.whole[at]),
                (wrong, false),
                "{ground:?}, {part:?}: (the failure at the read's Quiesced end, whether its key reads whole)"
            );
            let _ = scene.soak.invalidate(key);
            assert!(
                scene.soak.published[at].is_none(),
                "premise: no later read of the key stands ahead of the run's verdict"
            );
            if ground == Ground::Pause {
                assert_eq!(
                    super::open::read_step(&mut scene.soak.volume, scene.records),
                    Ok(super::open::Step::Renewed),
                    "premise: the next shard read renews, so the close finds the window open"
                );
            }
        })
        .unwrap();
    assert_eq!(
        (run.failure, run.drained),
        (wrong, true),
        "{ground:?}, {part:?}: (the failure, whether the close drained the volume): {run:?}"
    );
    drop(lock);
    remove(&state);
}

/// A read that the window's end ends `Quiesced` with the right first part is the pause's on both grounds, the
/// window that reads closed at the end and the closure counted since the read's admission: the run passes and the
/// key is not marked whole.
#[test]
fn a_read_that_a_closure_ends_with_the_first_part_of_its_content_is_the_pause_s_and_not_whole() {
    a_first_part_at_a_quiesced_end(Ground::Pause, FirstPart::Right);
    a_first_part_at_a_quiesced_end(Ground::Closure, FirstPart::Right);
}

/// The bytes that a read was given are compared whatever ends it. A read whose first buffer holds bytes of
/// another generation ends `Quiesced` in the poll that meets the window's end, where the window reads closed. A
/// soak that excuses the end with no look at the bytes records no failure, and the run passes.
#[test]
fn a_read_that_ends_at_the_window_s_end_with_a_wrong_first_part_fails_the_run_as_bytes() {
    a_first_part_at_a_quiesced_end(Ground::Pause, FirstPart::Other);
}

/// A first buffer that holds more bytes than the record the soak expects is no first part of it, though each byte
/// equals the content's byte at its place. A soak that compares only as many bytes as it expects passes the run.
#[test]
fn a_read_that_ends_at_the_window_s_end_with_more_bytes_than_its_record_fails_the_run_as_bytes() {
    a_first_part_at_a_quiesced_end(Ground::Pause, FirstPart::Longer);
}

/// The held-grant order: the second read holds a wrong first part where its held grant meets the window's end,
/// the collection counts the closure, and the next shard read reopens the window ahead of the read's `Quiesced`
/// end. The counted closure makes that end the pause's, and the bytes are compared ahead of it. A soak that
/// excuses the end with no look at the bytes records no failure, and the run passes.
#[test]
fn a_read_that_ends_behind_a_renewed_closure_with_a_wrong_first_part_fails_the_run_as_bytes() {
    a_first_part_at_a_quiesced_end(Ground::Closure, FirstPart::Other);
}

/// Runs a workload read of a body of two commands into the close's cancel and closes the run. With `given` the
/// read holds that first buffer and its second command is at the device; with none its first command is, and it
/// holds no byte. The key is invalidated ahead of the close, so the read-back reads no record of it, and the read
/// is not due at the close's collection: the close cancels it, its command returns there, and the volume ends it
/// `Cancelled` under the soak's own request. Returns the key, the generation the soak expects of it, and the run.
fn a_read_that_the_close_cancels(name: &str, given: Option<FirstPart>) -> (u8, u32, Run) {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch(&format!("reach-cancelled-read-{name}"));
    let device = media(MEDIA);
    let mut read_of = None;
    let mut cancelled = 0;
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        assert!(
            scene.until(4000, |soak| one_and_two(soak, false).is_some()),
            "premise: a published body of two commands, with no read in flight"
        );
        let (_, key) = one_and_two(&scene.soak, false).unwrap();
        let at = usize::from(key);
        if given == Some(FirstPart::Other) {
            scene.soak.misremember(key, 1, 0);
        }
        let published = scene.soak.published[at].as_ref().expect("published");
        let (generation, len) = (published.generation, published.len);
        read_of = Some((key, generation));
        let control = scene.soak.device.clone().unwrap();
        let first = held_first(&mut scene.soak, &control, key);
        let op = scene.soak.reads.last().expect("the read").op;
        let bytes = |soak: &SimSoak<'_, '_>| {
            let read = soak.reads.iter().find(|read| read.op == op);
            read.map(|read| read.bytes.len())
        };
        let held = match given {
            None => first,
            Some(_) => {
                // The first command returns, the poll hands its buffer over and gives the read its second
                // command, which the device holds.
                control.release(first);
                for _ in 0..8 {
                    if bytes(&scene.soak) != Some(0) {
                        break;
                    }
                    scene.soak.poll();
                }
                let second = last_read(&control).filter(|token| *token != first);
                let second = second.expect("premise: the read's second command reached the device");
                control.hold(second);
                second
            }
        };
        assert_eq!(
            (
                bytes(&scene.soak).map(|bytes| (bytes > 0, bytes < len)),
                scene.soak.failure()
            ),
            (Some((given.is_some(), true)), None),
            "premise: ((whether the read holds a buffer, whether it holds less than its record), the \
             failure): the read is live with a command at the device"
        );
        let _ = scene.soak.invalidate(key);
        assert!(
            scene.soak.published[at].is_none(),
            "premise: the read-back reads no record of the key"
        );
        cancelled = scene.soak.volume.report().cancelled;
        HELD_TO_CANCEL.set(Some((control, held)));
        scene.soak.observe_cancel = Some(release_at_cancel);
    })
    .unwrap();
    assert!(
        HELD_TO_CANCEL.take().is_none() && run.reads_cancelled == cancelled + 1,
        "premise: the read was live where the close asked its cancel, its command returned there, and the \
         volume ended one read more Cancelled: {run:?}"
    );
    assert!(
        run.line.contains("\"unsettled\": 0, \"reads\": 0, ")
            && run.line.contains("\"cancelled\": 0, "),
        "premise: the read left the ledger, and the soak counted no cancel that was not its own: {run:?}"
    );
    drop(lock);
    remove(&state);
    let (key, generation) = read_of.expect("the drive ran");
    (key, generation, run)
}

/// The bytes that a read was given are compared where the close cancels the read. A workload read holds a first
/// buffer of another generation than the soak expects, its key is invalidated, and the close cancels it with its
/// second command still out. The run fails `Bytes`, as a complete read of those bytes does. A soak that lets a
/// read it cancelled leave with no look at its bytes passes the run.
#[test]
fn a_read_that_the_close_cancels_with_a_wrong_first_part_fails_the_run_as_bytes() {
    let (key, generation, run) = a_read_that_the_close_cancels("other", Some(FirstPart::Other));
    let wrong = SoakFailure::Bytes { key, generation };
    assert_eq!(run.failure, Some(wrong), "{run:?}");
}

/// A read that the close cancels with the first bytes of its key's content is no failure, and neither is the rest
/// that never came.
#[test]
fn a_read_that_the_close_cancels_with_the_first_part_of_its_content_is_no_failure() {
    let (.., run) = a_read_that_the_close_cancels("right", Some(FirstPart::Right));
    assert_eq!(
        (run.failure, run.drained),
        (None, true),
        "(the failure, whether the close drained the volume): {run:?}"
    );
}

/// A read that the close cancels with no byte given has nothing to compare and is no failure.
#[test]
fn a_read_that_the_close_cancels_with_no_byte_is_no_failure() {
    let (.., run) = a_read_that_the_close_cancels("none", None);
    assert_eq!(
        (run.failure, run.drained),
        (None, true),
        "(the failure, whether the close drained the volume): {run:?}"
    );
}

/// The collection's sample behind the grants it attempted pauses an open fill at a closed window, as a poll's
/// sample does. A fill whose whole body is submitted waits for its one write, which the device holds, when the
/// second held grant meets the window's end. The collection marks the fill paused there; the next turn's shard
/// read reopens the window, the write returns, and a poll aborts the fill unpublished with no failure. A soak
/// that only counts the closure behind its grants leaves the fill unpaused, and the fill publishes behind a
/// closure the soak counted.
#[test]
fn a_fill_open_at_a_closure_that_a_held_grant_meets_is_paused_there_and_aborted_with_no_failure() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    super::ABORTED.set(None);
    let (state, mut lock) = scratch("reach-closure-at-held-grant-fill");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let (write, key, (one, twos)) = a_fill_of_one_held_write(scene, 2);
        let control = scene.soak.device.clone().unwrap();
        scene.soak.whole.fill(false);
        let collected = a_collection_with_held_grants(scene, one, &twos[..2], Place::SecondGrant);
        assert_eq!(collected.failure, None, "premise");
        assert!(
            (scene.soak.filling.as_ref()).is_some_and(|filling| filling.paused),
            "the collection's sample paused the fill for its write"
        );
        assert_eq!(
            collected.counted,
            collected.admitted + 1,
            "the collection counted the closure ahead of the renewal"
        );
        let ends = ends_in_real_turns(scene, &collected);
        assert_eq!(
            ends,
            [(false, false), (true, true)],
            "premise: (whether the device took the operation's held grant, whether its key reads whole)"
        );
        control.release(write);
        for _ in 0..20 {
            scene.step_at_zero_age();
        }
        let ended = aborted(key, false, 0, AbortSite::Poll);
        assert_eq!(super::ABORTED.get(), ended, "a poll aborted the fill");
        assert!(
            scene.soak.published[usize::from(key)].is_none(),
            "the paused fill did not publish"
        );
        assert_eq!(scene.soak.failure(), None);
    })
    .unwrap();
    assert_eq!(
        (run.failure, run.drained),
        (None, true),
        "(the failure, whether the close drained the volume): {run:?}"
    );
    assert!(run.line.contains("\"aborted_fill\": true"), "{run:?}");
    drop(lock);
    remove(&state);
}

/// Stages a fill of one write, which the device holds, beside a published body of one read command and `twos`
/// of two, with no read in flight, and returns the write's token, the fill's key and the bodies' keys. The fill
/// is not paused and its whole body is submitted.
fn a_fill_of_one_held_write(
    scene: &mut Scene<'_, '_, '_, '_>,
    twos: usize,
) -> (crate::storage::device::CommandToken, u8, (u8, Vec<u8>)) {
    let bodies = |soak: &SimSoak<'_, '_>, filling| {
        one_and_twos(soak, filling).filter(|(_, keys)| keys.len() >= twos)
    };
    assert!(
        scene.until(4000, |soak| bodies(soak, false).is_some()),
        "premise: a published body of one command and {twos} of two"
    );
    let control = scene.soak.device.clone().unwrap();
    let write = staged_fill_of_one_write(scene).expect("a staged fill's write");
    control.hold(write);
    assert!(
        scene.until(4000, |soak| bodies(soak, true).is_some()),
        "premise: the bodies stand published beside the open fill, with no read in flight"
    );
    let keys = bodies(&scene.soak, true).unwrap();
    let filling = scene.soak.filling.as_ref().expect("the open fill");
    let progress = filling.fill.progress(&scene.soak.volume);
    assert_eq!(
        (
            filling.paused,
            progress.len_units - progress.submitted_units,
            filling.fill.outstanding_commands(&scene.soak.volume),
            scene.soak.aborted_fill,
        ),
        (false, 0, 1, false),
        "premise: (whether the fill is paused, its units not yet submitted, its commands at the device, \
         whether the run aborted a fill)"
    );
    (write, filling.key, keys)
}

/// A collection with no held grant to attempt, and with no write that the volume refused, takes no sample behind
/// the takes, so an open fill that passes its patience is left to the next turn's poll. The soak's clock steps
/// one second a reading: the poll reads the fill's age inside the patience, the due read and the fill's one
/// write return in the first take, under an open window, which leaves no read for a second take and none for a
/// grant, and a reading behind that take stands past the patience. A reading of the serving clock behind that
/// take, inside the collection, would be the window's end: the case requires that the collection takes none
/// there, and sets the window's end behind its return. The next turn's shard read reopens the window, and its
/// poll fails the fill `Overdue`. A collection that samples the window with no grant attempted, for every fill
/// or for one past its patience alone, pauses the fill at the closed sample and aborts it with its write
/// returned, and the run records no failure; one that reads the window there and does nothing with the answer
/// still takes the reading, which can be the first to see a suspend.
#[test]
fn a_collection_with_no_grant_to_attempt_leaves_a_fill_past_its_patience_to_the_next_turn() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-no-grant-overdue-fill");
    let device = media(MEDIA);
    let mut overdue = None;
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let (write, key, (one, _)) = a_fill_of_one_held_write(scene, 1);
        overdue = Some(SoakFailure::Fill {
            key,
            cause: FillCause::Overdue,
        });
        let control = scene.soak.device.clone().unwrap();
        let (closures, (failed, done)) = (scene.soak.closures, write_ends(&scene.soak));
        // The soak's clock steps one second a reading from here. The poll's first reading sets the fill's age and
        // its service of the fill reads the age one second on, inside the patience; the poll's own reading is
        // the third, and each reading behind the take stands three seconds or more on, past the patience.
        let second = std::time::Duration::from_secs(1);
        scene.soak.clock = Some(super::stepped::Stepped::by(scene.soak.now(), 1_000_000));
        super::AGE_FILL.set(Some(scene.soak.config.patience - 5 * second / 2));
        let due = held_first(&mut scene.soak, &control, one);
        let read = scene.soak.reads.last_mut().expect("the due read");
        read.deadline = read.admitted_at;
        let watched = Rc::new(Watched::default());
        let calls = control.driver_calls();
        let ends = (End::Behind(2, 1), WINDOW);
        watch(control.clone(), calls, vec![due, write], ends, Rc::clone(&watched));
        scene.soak.poll();
        AT_READING.take();
        assert!(
            !watched.moved.get(),
            "the collection took no reading of the serving clock behind its takes"
        );
        scene.now.set(WINDOW);
        let closed = scene.soak.paused();
        let age = scene.soak.filling.as_ref().map(|filling| scene.soak.age(filling.begun));
        assert_eq!(
            (
                watched.posted.get(),
                super::AGE_FILL.take(),
                scene.soak.failure(),
                scene.soak.reads.len(),
                write_ends(&scene.soak),
                closed,
                age.is_none_or(|age| scene.soak.past(age)),
            ),
            (true, None, None, 0, (failed, done + 1), true, true),
            "premise: (the completions were posted behind the poll's pick, the fill's age left to set, the \
             failure behind the collection, the reads the ledger holds, the write ends, whether the window \
             reads closed, whether a fill still open stands past its patience): the take credited the due \
             read and applied the fill's write, and left no read for a grant"
        );
        scene.step();
        let now = scene.soak.now();
        scene.soak.clock = Some(super::stepped::Stepped::still(now));
        assert!(
            scene.soak.volume.record_window_open(),
            "premise: the next turn's read renews"
        );
        assert_eq!(
            scene.soak.failure(),
            overdue,
            "the next turn's poll judges the fill that passed its patience"
        );
        assert_eq!(
            scene.soak.closures, closures,
            "the collection took no sample behind the takes, so no closure is counted"
        );
    })
    .unwrap();
    assert_eq!(run.failure, overdue, "{run:?}");
    drop(lock);
    remove(&state);
}

/// A take can apply a fill's write behind the window's end with no grant to attempt, and the collection samples
/// the window for that fill. The volume reads its deadlines ahead of the terminals a take applies: the first
/// reading behind the take's pick is the window's end, so the volume refuses the write, which no device failed,
/// and ends the due read of one command `Quiesced`, which leaves no read for a grant. The fill stands inside its
/// patience. The collection counts the closure ahead of the next turn's shard read and pauses the fill, and the
/// pause ends a fill with no write outstanding as aborted, with no failure, as a poll's pause does. A collection
/// that samples the window behind an attempted grant alone leaves the fill unpaused and the closure uncounted:
/// the next turn's shard read reopens the window, that turn's poll reads the refusal on an open window, and the
/// run fails `Fill` with cause `Write`.
#[test]
fn a_write_that_a_take_applies_behind_the_window_s_end_pauses_its_fill_at_the_collection() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    super::ABORTED.set(None);
    let (state, mut lock) = scratch("reach-no-grant-refused-write");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let (write, key, (one, _)) = a_fill_of_one_held_write(scene, 1);
        let control = scene.soak.device.clone().unwrap();
        let (closures, (failed, done)) = (scene.soak.closures, write_ends(&scene.soak));
        let due = held_first(&mut scene.soak, &control, one);
        let read = scene.soak.reads.last_mut().expect("the due read");
        read.deadline = read.admitted_at;
        let watched = Rc::new(Watched::default());
        let calls = control.driver_calls();
        // The first reading behind the first take's pick is the deadline pass ahead of the terminals it applies.
        let end = (End::Behind(2, 0), WINDOW);
        watch(control.clone(), calls, vec![due, write], end, Rc::clone(&watched));
        scene.soak.poll();
        AT_READING.take();
        let collected = (
            scene.soak.failure(),
            super::ABORTED.get(),
            scene.soak.closures - closures,
        );
        assert_eq!(
            (
                watched.posted.get(),
                watched.moved.get(),
                scene.soak.reads.len(),
                write_ends(&scene.soak),
            ),
            (true, true, 0, (failed + 1, done)),
            "premise: (the completions were posted behind the poll's pick, the clock moved, the reads the ledger \
             holds, the write ends): the take ended the due read and applied the fill's write behind the \
             window's end, which refused it, and left no read for a grant"
        );
        scene.step();
        assert!(
            scene.soak.volume.record_window_open(),
            "premise: the next turn's read renews"
        );
        assert_eq!(
            (collected, scene.soak.failure()),
            ((None, aborted(key, false, 0, AbortSite::Poll), 1), None),
            "((the failure behind the collection, the fill's abort there, the closures the collection counted), \
             the failure behind the renewing turn): the collection paused the fill at the closure it counted, \
             and a write that the closed window refused fails no run"
        );
    })
    .unwrap();
    assert_eq!(
        (run.failure, run.drained),
        (None, true),
        "(the failure, whether the close drained the volume): {run:?}"
    );
    assert!(run.line.contains("\"aborted_fill\": true"), "{run:?}");
    drop(lock);
    remove(&state);
}

/// Runs a deadline's collection whose first take meets the window's end with the open fill's one write already
/// applied. The device hands `write` over at the poll's own pick, under an open window, so the volume applies it
/// as written. The due read of one command, of key `one`, returns in the first take, whose deadline pass ahead of
/// its terminals reads the window's end: the read ends `Quiesced`, which leaves no read for a grant, and no take
/// ends a write. Returns the fill's abort, the closures the collection counted and whether the fill stands open
/// and not paused behind it.
fn a_take_at_the_window_s_end_behind_a_write_that_succeeded(
    scene: &mut Scene<'_, '_, '_, '_>,
    write: crate::storage::device::CommandToken,
    one: u8,
) -> (Option<Aborted>, u64, bool) {
    super::ABORTED.set(None);
    let control = scene.soak.device.clone().unwrap();
    let (closures, (failed, done)) = (scene.soak.closures, write_ends(&scene.soak));
    let due = held_first(&mut scene.soak, &control, one);
    let read = scene.soak.reads.last_mut().expect("the due read");
    read.deadline = read.admitted_at;
    // The device hands a released command over at its next pick, which is the poll's.
    control.release(write);
    let watched = Rc::new(Watched::default());
    let calls = control.driver_calls();
    // The first reading behind the first take's pick is the deadline pass ahead of the terminals it applies.
    let end = (End::Behind(2, 0), WINDOW);
    watch(control.clone(), calls, vec![due], end, Rc::clone(&watched));
    scene.soak.poll();
    AT_READING.take();
    assert_eq!(
        (
            watched.posted.get(),
            watched.moved.get(),
            scene.soak.failure(),
            scene.soak.reads.len(),
            write_ends(&scene.soak),
        ),
        (true, true, None, 0, (failed, done + 1)),
        "premise: (the read's completion was posted behind the poll's pick, the clock moved, the failure, the \
         reads the ledger holds, the write ends): the poll applied the fill's write as written, and the take \
         ended the due read behind the window's end and left no read for a grant"
    );
    let open = (scene.soak.filling.as_ref()).is_some_and(|filling| !filling.paused);
    (super::ABORTED.get(), scene.soak.closures - closures, open)
}

/// What the volume reports of the open fill behind [`a_take_at_the_window_s_end_behind_a_write_that_succeeded`]:
/// whether its progress reads failed, whether a device failed a write of it, its commands at the device and
/// whether every unit of it is written.
fn reads_failed_with_every_write_written(
    soak: &SimSoak<'_, '_>,
) -> Option<(bool, bool, u32, bool)> {
    let filling = soak.filling.as_ref()?;
    let progress = filling.fill.progress(&soak.volume);
    Some((
        progress.failed,
        filling.fill.terminal_failed(&soak.volume),
        progress.outstanding_commands,
        progress.completed_units == progress.len_units,
    ))
}

/// A take that meets the window's end is no refusal of a write that succeeded ahead of it. The fill's one write
/// returns at the poll's pick, under an open window, and the volume applies it as written; the first take then
/// reads the window's end and ends the due read `Quiesced`, with no grant left to attempt. From that pass on the
/// volume's progress for the fill reads failed, since the window admits no fill at its latest sample, and no
/// write of the fill was refused. The collection takes no sample for such a fill: it counts no closure and leaves
/// the fill open. The soak's clock steps one second a reading, as in
/// [`a_collection_with_no_grant_to_attempt_leaves_a_fill_past_its_patience_to_the_next_turn`], so the fill stands
/// past its patience behind the take. The next turn's shard read reopens the window and its poll fails the fill
/// `Overdue`. A collection that takes the progress's failed flag for a refused write samples the window, counts
/// the closure and aborts the fill with its write returned, and the run records no failure.
#[test]
fn a_fill_past_its_patience_whose_write_succeeded_ahead_of_a_take_at_the_window_s_end_ends_overdue()
{
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-written-ahead-of-a-closed-take-overdue");
    let device = media(MEDIA);
    let mut overdue = None;
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let (write, key, (one, _)) = a_fill_of_one_held_write(scene, 1);
        overdue = Some(SoakFailure::Fill {
            key,
            cause: FillCause::Overdue,
        });
        let closures = scene.soak.closures;
        let second = std::time::Duration::from_secs(1);
        scene.soak.clock = Some(super::stepped::Stepped::by(scene.soak.now(), 1_000_000));
        super::AGE_FILL.set(Some(scene.soak.config.patience - 5 * second / 2));
        let left = a_take_at_the_window_s_end_behind_a_write_that_succeeded(scene, write, one);
        assert_eq!(
            left,
            (None, 0, true),
            "(the fill's abort, the closures the collection counted, whether the fill stands open and not \
             paused): a fill whose write succeeded ahead of the takes gets no sample behind them"
        );
        let age = (scene.soak.filling.as_ref()).map(|filling| scene.soak.age(filling.begun));
        assert_eq!(
            (
                reads_failed_with_every_write_written(&scene.soak),
                super::AGE_FILL.take(),
                age.is_some_and(|age| scene.soak.past(age)),
            ),
            (Some((true, false, 0, true)), None, true),
            "premise: ((whether the fill's progress reads failed, whether a device failed a write of it, its \
             commands at the device, whether every unit is written), the fill's age left to set, whether the \
             fill stands past its patience)"
        );
        scene.step();
        let now = scene.soak.now();
        scene.soak.clock = Some(super::stepped::Stepped::still(now));
        assert!(
            scene.soak.volume.record_window_open(),
            "premise: the next turn's read renews"
        );
        assert_eq!(
            (scene.soak.failure(), scene.soak.closures - closures),
            (overdue, 0),
            "(the failure behind the renewing turn, the closures counted since the collection began): the \
             next turn's poll judges the fill that passed its patience"
        );
    })
    .unwrap();
    assert_eq!(run.failure, overdue, "{run:?}");
    drop(lock);
    remove(&state);
}

/// The collection of the case above with the fill inside its patience and its one write changed by the device
/// under a reported success. The collection leaves the fill open, the next turn's shard read reopens the window,
/// that turn's poll publishes the fill, and the close's read-back of its key ends at the header the write
/// changed. A collection that takes the progress's failed flag for a refused write aborts the fill unpublished:
/// no read ever meets the changed write, and the run passes.
#[test]
fn a_write_the_device_changed_that_succeeded_ahead_of_a_take_at_the_window_s_end_fails_the_read_back()
 {
    use crate::storage::ReadStatus;
    use crate::storage::owner_fixture::Fault;
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-written-ahead-of-a-closed-take-changed");
    let device = media(MEDIA);
    let mut changed = None;
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let (write, key, (one, _)) = a_fill_of_one_held_write(scene, 1);
        changed = Some(key);
        let control = scene.soak.device.clone().unwrap();
        control.fault(write, Fault::CorruptSuccess);
        let left = a_take_at_the_window_s_end_behind_a_write_that_succeeded(scene, write, one);
        assert_eq!(
            left,
            (None, 0, true),
            "(the fill's abort, the closures the collection counted, whether the fill stands open and not \
             paused): a fill whose write succeeded ahead of the takes gets no sample behind them"
        );
        assert_eq!(
            reads_failed_with_every_write_written(&scene.soak),
            Some((true, false, 0, true)),
            "premise: (whether the fill's progress reads failed, whether a device failed a write of it, its \
             commands at the device, whether every unit is written)"
        );
        scene.step();
        assert!(
            scene.soak.volume.record_window_open(),
            "premise: the next turn's read renews"
        );
        assert_eq!(
            (
                scene.soak.published[usize::from(key)].is_some(),
                scene.soak.failure()
            ),
            (true, None),
            "(whether the fill's key is published, the failure): the renewing turn's poll published the fill \
             that the collection left open"
        );
    })
    .unwrap();
    let key = changed.expect("the drive ran");
    assert!(
        matches!(
            run.failure,
            Some(SoakFailure::Read {
                key: read,
                status: ReadStatus::HeaderMismatch(_)
            }) if read == key
        ),
        "the read-back's read of the fill ends at the header the write changed: {run:?}"
    );
    drop(lock);
    remove(&state);
}

/// Stages a fill that a turn's pause holds for its one write, which the device keeps, behind a window that the
/// next shard read reopened, beside a published body of one read command and two of two, with no read in flight.
/// Returns the write's token, the fill's key and the bodies' keys.
fn a_fill_paused_on_an_earlier_turn(
    scene: &mut Scene<'_, '_, '_, '_>,
    lock: &OwnerLock,
) -> (crate::storage::device::CommandToken, u8, (u8, Vec<u8>)) {
    let (write, key, _) = a_fill_of_one_held_write(scene, 2);
    close_by_an_unavailable_read(scene, lock);
    assert!(
        fill_paused(&scene.soak),
        "premise: a turn's pause holds the fill"
    );
    scene.now.set(2 * PERIOD);
    scene.step();
    assert!(scene.soak.volume.record_window_open(), "premise: renewed");
    let bodies =
        |soak: &SimSoak<'_, '_>| one_and_twos(soak, true).filter(|(_, twos)| twos.len() >= 2);
    assert!(
        scene.until(4000, |soak| bodies(soak).is_some()),
        "premise: the three bodies stand published beside the paused fill, with no read in flight"
    );
    assert!(
        fill_paused(&scene.soak) && scene.soak.failure().is_none(),
        "premise: the fill waits inside the patience: {:?}",
        scene.soak.failure()
    );
    (write, key, bodies(&scene.soak).unwrap())
}

/// Whether the soak holds an open fill that is paused.
fn fill_paused(soak: &SimSoak<'_, '_>) -> bool {
    soak.filling.as_ref().is_some_and(|fill| fill.paused)
}

/// The collection's sample behind its grants judges no fill that an earlier turn paused. A turn's pause holds a
/// fill for its one write, which the device keeps, and the next shard read reopens the window. A later
/// collection attempts two held grants, of two keys; the fill's age lies inside the patience where the
/// collection's poll services it and past the patience behind the takes. In one leg the window stays open. In
/// the other the renewed window ends at the second grant's submit: the collection counts that closure and leaves
/// the paused fill as it stands, with no failure at its return. The fill keeps its start, so it stands past its
/// patience from there on with its write still at the device, and the next turn's poll, which services a paused
/// fill, fails the run `Fill` with cause `Overdue` and aborts the fill with that write out. A collection that
/// services a paused fill behind its grants reads the write as outstanding past the patience there and fails the
/// run at the collection's own return: one that services it at every sample, as a poll does, fails both legs
/// there, and one that pauses it again at a sample that reads closed fails the second.
#[test]
fn a_fill_paused_on_an_earlier_turn_is_not_judged_behind_the_grants_of_a_later_collection() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    for (place, closures) in [(Place::Nowhere, 0), (Place::SecondGrant, 1)] {
        super::ABORTED.set(None);
        let (state, mut lock) = scratch(&format!("reach-paused-fill-behind-grants-{place:?}"));
        let device = media(MEDIA);
        let mut overdue = None;
        let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
            let (write, key, (one, twos)) = a_fill_paused_on_an_earlier_turn(scene, lock);
            overdue = Some(SoakFailure::Fill {
                key,
                cause: FillCause::Overdue,
            });
            let control = scene.soak.device.clone().unwrap();
            scene.soak.whole.fill(false);
            // The soak's clock steps one second a reading from here. The poll's first reading sets the fill's
            // age, its two pauses of the fill read the age one and three readings on, inside the patience, and
            // a pause behind the grants would read it six readings on, past the patience.
            let second = std::time::Duration::from_secs(1);
            scene.soak.clock = Some(super::stepped::Stepped::by(scene.soak.now(), 1_000_000));
            super::AGE_FILL.set(Some(scene.soak.config.patience - 9 * second / 2));
            let collected = a_collection_with_held_grants(scene, one, &twos[..2], place);
            assert!(
                super::AGE_FILL.take().is_none(),
                "premise: the collection's poll set the fill's age"
            );
            assert_eq!(
                (
                    collected.failure,
                    fill_paused(&scene.soak),
                    collected.counted - collected.admitted,
                ),
                (None, true, closures),
                "{place:?}: (the failure behind the collection, whether the fill stands paused for its write, \
                 the closures the collection counted): the sample behind the grants judged no fill that an \
                 earlier turn paused"
            );
            // The soak's clock stands still from here, and the fill keeps the start the collection's poll set.
            let now = scene.soak.now();
            scene.soak.clock = Some(super::stepped::Stepped::still(now));
            let age = (scene.soak.filling.as_ref()).map(|filling| scene.soak.age(filling.begun));
            assert!(
                age.is_some_and(|age| scene.soak.past(age)),
                "premise: the fill stands past its patience behind the collection: {age:?}"
            );
            scene.step();
            assert_eq!(
                (scene.soak.failure(), super::ABORTED.get()),
                (overdue, aborted(key, false, 1, AbortSite::Poll)),
                "{place:?}: (the failure behind the next turn, the fill's abort there): the next turn's poll \
                 judges the paused fill, whose write is still out past the patience"
            );
            control.release(write);
        })
        .unwrap();
        assert_eq!(run.failure, overdue, "{place:?}: {run:?}");
        drop(lock);
        remove(&state);
    }
}

/// A fill that an earlier turn paused waits through a later collection and through real turns while it stands
/// inside its patience, and ends in the close. The history is the one above with the fill's age left to the
/// run's own clock, which stays inside the patience throughout. The collection judges no fill, in the leg with
/// the window open and in the one whose window ends at the second grant's submit. Real turns then renew the
/// window and end the held reads, with the fill still paused and no failure. The write returns where the run
/// closes: the close's entry keeps the fill for the write that is still out, a poll of the read-back takes the
/// write's terminal and aborts the fill with no failure, and the read-back's return finds that abort recorded
/// with no command out. A close that ends such a fill at its entry, or leaves it to the final take, records
/// another abort there.
#[test]
fn a_paused_fill_whose_write_returns_in_the_close_is_aborted_in_the_read_back_with_no_failure() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (refused, taken) = ((false, false), (true, true));
    let legs = [
        (Place::Nowhere, 0, [taken, taken]),
        (Place::SecondGrant, 1, [refused, taken]),
    ];
    for (place, closures, ended) in legs {
        super::ABORTED.set(None);
        let (state, mut lock) = scratch(&format!("reach-paused-fill-ends-in-close-{place:?}"));
        let device = media(MEDIA);
        let mut held_key = None;
        let at_return = Rc::new(Cell::new(None));
        let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
            let (write, key, (one, twos)) = a_fill_paused_on_an_earlier_turn(scene, lock);
            held_key = Some(key);
            let control = scene.soak.device.clone().unwrap();
            scene.soak.whole.fill(false);
            let collected = a_collection_with_held_grants(scene, one, &twos[..2], place);
            assert_eq!(
                (
                    collected.failure,
                    fill_paused(&scene.soak),
                    collected.counted - collected.admitted,
                ),
                (None, true, closures),
                "{place:?}: (the failure behind the collection, whether the fill stands paused for its write, \
                 the closures the collection counted)"
            );
            let ends = ends_in_real_turns(scene, &collected);
            let age = (scene.soak.filling.as_ref()).map(|filling| scene.soak.age(filling.begun));
            assert_eq!(
                (
                    ends,
                    scene.soak.failure(),
                    fill_paused(&scene.soak),
                    age.is_some_and(|age| !scene.soak.past(age)),
                ),
                (ended.to_vec(), None, true, true),
                "{place:?}: ((whether the device took the operation's held grant, whether its key reads \
                 whole) by operation, the failure, whether the fill stands paused, whether it stands inside \
                 its patience)"
            );
            control.release(write);
            let seen = Rc::clone(&at_return);
            super::AT_READ_BACK_END.set(Some(Box::new(move || {
                seen.set(Some(super::ABORTED.get()));
            })));
        })
        .unwrap();
        super::AT_READ_BACK_END.take();
        let key = held_key.expect("the drive ran");
        assert_eq!(
            at_return.get(),
            Some(aborted(key, false, 0, AbortSite::Poll)),
            "{place:?}: (the fill's abort as the read-back's return found it): a poll of the read-back took \
             the write's terminal and aborted the fill with no command out: {run:?}"
        );
        assert_eq!(
            (run.failure, run.drained),
            (None, true),
            "{place:?}: (the failure, whether the close drained the volume): {run:?}"
        );
        assert!(
            unpublished(&run, key),
            "{place:?}: the run published: {run:?}"
        );
        assert!(
            run.line.contains("\"aborted_fill\": true"),
            "{place:?}: {run:?}"
        );
        drop(lock);
        remove(&state);
    }
}

/// Leaves one published key, a body of two commands, with a workload read of it live, and arms the read-back's
/// hook: it holds the first command of the read-back's own read of the key, and two passes behind the workload
/// read's second completion it moves the clock to the window's end and lets the held command return, setting
/// `closed`. Returns the key. `retried` counts the reads that the read-back goes on to attempt behind that
/// release: a pass asks for its patience ahead of each attempt and for no other key.
fn a_read_back_read_owed_on_a_key_already_whole(
    scene: &mut Scene<'_, '_, '_, '_>,
    closed: Rc<Cell<bool>>,
    retried: Rc<Cell<u32>>,
) -> u8 {
    assert!(
        scene.until(4000, |soak| one_and_two(soak, false).is_some()),
        "premise: a published body of two commands, with no read in flight"
    );
    let (_, key) = one_and_two(&scene.soak, false).unwrap();
    for n in (0..CONFIG.keys.get()).filter(|n| *n != key) {
        let _ = scene.soak.invalidate(n);
    }
    assert_eq!(
        (
            scene.soak.published.iter().flatten().count(),
            scene.soak.failure()
        ),
        (1, None),
        "premise: the read-back reads one key"
    );
    let control = scene.soak.device.clone().unwrap();
    let accepted = control.accepted(Operation::Read);
    let delivered = control.delivered(Operation::Read);
    let _ = scene.soak.read(key);
    assert_eq!(
        scene.soak.reads.len(),
        1,
        "premise: the workload read is live at the read-back's start"
    );
    let now = Rc::clone(&scene.now);
    let (mut held, mut behind) = (None, 0);
    let released = Rc::clone(&closed);
    super::AT_EXPIRY.set(Some(Box::new(move |head| {
        retried.set(retried.get() + u32::from(!head && released.get()));
    })));
    super::AT_READ_BACK.set(Some(Box::new(move || match held {
        None => {
            assert_eq!(
                control.accepted(Operation::Read),
                accepted + 2,
                "premise: the device took the first command of the workload read and of the read-back's"
            );
            let token = last_read(&control).expect("the read-back's first command");
            control.hold(token);
            held = Some(token);
        }
        Some(token) if !closed.get() && control.delivered(Operation::Read) == delivered + 2 => {
            behind += 1;
            if behind == 2 {
                now.set(WINDOW);
                control.release(token);
                closed.set(true);
            }
        }
        Some(_) => {}
    })));
    key
}

/// The read-back ends with no success while the record window reads closed. One key is published, a body of two
/// commands. A workload read of it is live and the read-back admits its own read of it, whose first command the
/// device holds. The workload read completes, which makes the key whole; two passes later the window closes
/// with the read-back's read still owed, and the held command returns. Under the closed window the volume
/// refuses to verify that command's bytes and ends the read `Quiesced`, which is the pause's, and the
/// read-back's next pass owes nothing and is not blocked: it samples the window and fails the run `Unrenewed`.
/// One leg calls `read_back` and reads the failure at its return; a read-back that samples the window only
/// where a pass is blocked returns there with no failure, and so does one whose caller takes the sample behind
/// the call. The other leg runs the close, whose read-back meets the same closure, and reads the run's failure;
/// a close that skips its read-back never moves the clock and ends with no failure. A read-back that takes the
/// key for unread behind the workload read's end attempts it again, is blocked at the closed window and fails
/// the run `Unrenewed` from its blocked pass: each leg requires that the read-back attempts no read behind the
/// release, and the first reads the key's whole mark and an empty ledger at the return.
#[test]
fn a_window_that_closes_with_the_read_back_s_read_owed_on_a_key_already_whole_ends_the_run_unrenewed()
 {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let unrenewed = Some(SoakFailure::Unrenewed {
        reads: 0,
        store: None,
    });
    for direct in [true, false] {
        let (state, mut lock) = scratch(&format!("reach-closure-in-read-back-{direct}"));
        let device = media(MEDIA);
        let closed = Rc::new(Cell::new(false));
        let retried = Rc::new(Cell::new(0));
        let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
            let (closes, retries) = (Rc::clone(&closed), Rc::clone(&retried));
            let key = a_read_back_read_owed_on_a_key_already_whole(scene, closes, retries);
            if direct {
                let _ = scene.soak.read_back();
                super::AT_READ_BACK.take();
                assert!(
                    closed.get(),
                    "premise: the window closed two passes behind the workload read's second completion, \
                     with the read-back's first command still held"
                );
                assert_eq!(
                    (
                        scene.soak.whole[usize::from(key)],
                        scene.soak.reads.len(),
                        scene.soak.failure(),
                    ),
                    (true, 0, unrenewed),
                    "(whether the key reads whole, the reads the ledger holds, the failure): the pass that \
                     owed nothing holds the failure at the read-back's own return"
                );
            }
        })
        .unwrap();
        super::AT_READ_BACK.take();
        super::AT_EXPIRY.take();
        assert_eq!(
            (closed.get(), retried.get(), run.failure),
            (true, 0, unrenewed),
            "direct call {direct}: (whether the window closed with the read-back's read owed, the reads a \
             read-back attempted behind the release, the run's failure): {run:?}"
        );
        drop(lock);
        remove(&state);
    }
}

/// A closure behind the read-back's last sample yields no `Unrenewed`. In one leg the read-back returns on an open
/// window with every record it held still held and whole, the window's end is set just behind that return, and
/// the steps the close takes behind its read-back run on the closed window: the cut, the collection ahead of the
/// cancels, the cancels and the drain's polls. None of them samples the window for this verdict, so the soak
/// holds no failure. A drain step that fails a closed window fails this case `Unrenewed`. That leg calls the pass
/// and the steps, and not the close. The other leg runs the close with a workload read live, whose first command
/// the device holds: the window's end comes where the pass that ends the read-back returns, behind its sample,
/// so each step of the close behind that return runs on the closed window. The read is still live where the
/// close asks its cancel, and its command returns there; a poll of the drain takes its completion from the
/// device ahead of the volume's stop. The run ends with no failure and a drained volume. A close that samples
/// the window for this verdict behind its read-back's return, behind its cut or in a poll of its drain fails
/// that leg `Unrenewed`.
#[test]
fn a_window_that_closes_just_behind_the_read_back_s_return_yields_no_unrenewed() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-closure-behind-read-back");
    let device = media(MEDIA);
    attached_over(&mut lock, &device, WINDOW, |mut scene, _, _| {
        assert!(
            scene.until(4000, |soak| one_and_two(soak, false).is_some()),
            "premise: published records to read back, with no read in flight"
        );
        assert!(scene.soak.witnesses.served, "premise: the volume served");
        let held = |soak: &SimSoak<'_, '_>| -> Vec<(usize, u32)> {
            let keys = soak.published.iter().enumerate();
            keys.filter_map(|(at, published)| Some((at, published.as_ref()?.generation)))
                .collect()
        };
        let ahead = held(&scene.soak);
        let _ = scene.soak.read_back();
        let whole = ahead.iter().all(|(at, _)| scene.soak.whole[*at]);
        assert_eq!(
            (
                scene.soak.failure(),
                scene.soak.reads.len(),
                !ahead.is_empty() && held(&scene.soak) == ahead,
                whole,
                scene.soak.paused()
            ),
            (None, 0, true, true, false),
            "premise: (the failure, the reads the ledger holds, whether the soak holds the records it held \
             ahead of the read-back, one at least, whether each of them reads whole, whether the window reads \
             closed): the read-back returned on an open window with every record whole"
        );
        scene.now.set(WINDOW);
        assert!(
            scene.soak.paused(),
            "premise: the window's end lies just behind the return"
        );
        scene.soak.checkpoint();
        scene.soak.collect_ready(None, true, None, true);
        for at in 0..scene.soak.reads.len() {
            scene.soak.cancel(at);
        }
        for _ in 0..8 {
            scene.soak.poll();
        }
        assert_eq!(
            scene.soak.failure(),
            None,
            "no step of the drain samples the window for `Unrenewed`"
        );
    })
    .unwrap();
    drop(lock);
    remove(&state);
    let (state, mut lock) = scratch("reach-closure-behind-read-back-in-the-close");
    let device = media(MEDIA);
    let (returns, flushes) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let at_stop = Rc::new(Cell::new(None));
    DELIVERED_AT_CANCEL.set(None);
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let read_back_and_cut = |soak: &SimSoak<'_, '_>| {
            one_and_two(soak, false).is_some() && soak.witnesses.served && soak.stepped > 0
        };
        assert!(
            scene.until(4000, read_back_and_cut),
            "premise: published records for the read-back, with no read in flight, and a step for the close's cut"
        );
        let (one, _) = one_and_two(&scene.soak, false).unwrap();
        let control = scene.soak.device.clone().unwrap();
        let held = held_first(&mut scene.soak, &control, one);
        HELD_TO_CANCEL.set(Some((control.clone(), held)));
        scene.soak.observe_cancel = Some(release_at_cancel);
        let (now, returned) = (Rc::clone(&scene.now), Rc::clone(&returns));
        super::AT_READ_BACK_END.set(Some(Box::new(move || {
            now.set(WINDOW);
            returned.set(returned.get() + 1);
        })));
        let flushed = Rc::clone(&flushes);
        super::AT_FLUSH.set(Some(Box::new(move || {
            flushed.set(flushed.get() + 1);
            false
        })));
        let stops = Rc::clone(&at_stop);
        super::AT_QUIESCE.set(Some(Box::new(move || {
            if stops.get().is_none() {
                stops.set(Some(control.delivered(Operation::Read)));
            }
        })));
    })
    .unwrap();
    super::AT_READ_BACK_END.take();
    super::AT_FLUSH.take();
    super::AT_QUIESCE.take();
    assert!(
        HELD_TO_CANCEL.take().is_none(),
        "premise: the workload read was live where the close asked its cancel, behind the read-back and the \
         cut, and its command returned there"
    );
    let drained =
        (at_stop.get().zip(DELIVERED_AT_CANCEL.take())).map(|(stop, cancel)| stop - cancel);
    assert_eq!(
        (returns.get(), flushes.get(), drained),
        (1, 2, Some(1)),
        "premise: (the returns of the pass that ends the read-back, where the clock went to the window's end; \
         the flushes of the close, its cut's and its last line's; the read completions the device handed over \
         between the close's cancel and the first step of the volume's stop): the cut, the cancel and a poll \
         of the drain ran on the closed window"
    );
    assert_eq!(
        (run.failure, run.drained),
        (None, true),
        "(the failure, whether the close drained the volume): {run:?}"
    );
    assert!(
        run.line.contains("\"unsettled\": 0, \"reads\": 0, "),
        "the drain's polls ended the read: {run:?}"
    );
    drop(lock);
    remove(&state);
}

thread_local! {
    /// The command that [`release_at_cancel`] lets return.
    static HELD_TO_CANCEL: std::cell::RefCell<Option<Held>> = const { std::cell::RefCell::new(None) };
    /// The read completions the device had handed over where [`release_at_cancel`] let its command return.
    static DELIVERED_AT_CANCEL: Cell<Option<usize>> = const { Cell::new(None) };
}

type Held = (
    crate::storage::device::sim::SimControl,
    crate::storage::device::CommandToken,
);

/// Lets the command of [`HELD_TO_CANCEL`] return where the close asks the cancel of its first read.
fn release_at_cancel(_: &super::Read) {
    if let Some((control, held)) = HELD_TO_CANCEL.take() {
        DELIVERED_AT_CANCEL.set(Some(control.delivered(Operation::Read)));
        control.release(held);
    }
}

/// Runs the workload until the volume served and invalidates each record: the soak holds no record, no read in
/// flight, no fill, no failure and no withdrawal, so a read-back of it owes nothing.
fn a_served_volume_with_no_record(scene: &mut Scene<'_, '_, '_, '_>) {
    assert!(
        scene.until(4000, |soak| one_and_two(soak, false).is_some()),
        "premise: a live volume that served, with no read in flight and no fill open"
    );
    for n in 0..CONFIG.keys.get() {
        let _ = scene.soak.invalidate(n);
    }
    assert_eq!(
        (
            scene.soak.published.iter().flatten().count(),
            scene.soak.witnesses.served,
            scene.soak.failure(),
            scene.soak.volume.authority_withdrawal(),
        ),
        (0, true, None, None),
        "premise: (the records held, whether the volume served, the failure, the withdrawal)"
    );
}

/// A withdrawal that the read-back's last sample is the first to see is the close's to report, not `Unrenewed`.
/// No record is published, so the read-back's one pass owes nothing and makes one check of the window. The first
/// reading of that check detects a suspend: the authority closes the window and withdraws.
/// The read-back records no failure there, and the close that follows fails the run `Withdrawn` with cause
/// `Suspend`, as the help text states for a withdrawal the close learns of. A read-back that reads the
/// withdrawal ahead of its sample takes the closed window for an unrenewed one and fails the run `Unrenewed`.
/// One leg calls the read-back and reads the failure at its return; the close that follows runs a read-back of
/// its own, which finds the withdrawal standing at its loop's head. The other leg runs the close alone: a hook at
/// the head of its read-back's first pass arms the suspend behind the close's entry check, so the one read-back
/// of that run is the first to see it. A close that collects no withdrawal behind its read-back ends that leg
/// with no failure. That leg also reads, where the pass that ends the read-back returns, that the armed reading
/// was taken and the suspend acknowledged: a read-back that takes no sample where it made no submit attempt
/// leaves the reading armed at its return, the close's next poll takes it, and the run ends `Withdrawn` all the
/// same.
#[test]
fn a_suspend_that_the_read_back_s_last_sample_is_first_to_see_fails_the_run_withdrawn() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-suspend-at-read-back");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        a_served_volume_with_no_record(scene);
        AT_READING.set(Some(Box::new(|| SUSPEND.set(true))));
        let _ = scene.soak.read_back();
        assert!(
            AT_READING.take().is_none() && !SUSPEND.get(),
            "premise: the read-back sampled the serving clock, and the authority acknowledged the suspend"
        );
        assert_eq!(
            scene.soak.volume.authority_withdrawal(),
            Some(Cause::Suspend),
            "premise: that sample was the first to see the suspend"
        );
        assert_eq!(
            scene.soak.failure(),
            None,
            "the read-back leaves a withdrawal that its sample was first to see to the close"
        );
    })
    .unwrap();
    let withdrawn = SoakFailure::Withdrawn {
        cause: Cause::Suspend,
    };
    assert_eq!(run.failure, Some(withdrawn), "{run:?}");
    drop(lock);
    remove(&state);
    let (state, mut lock) = scratch("reach-suspend-at-read-back-in-the-close");
    let device = media(MEDIA);
    let armed = Rc::new(Cell::new(false));
    let at_return = Rc::new(Cell::new(None));
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        a_served_volume_with_no_record(scene);
        let arms = Rc::clone(&armed);
        super::AT_EXPIRY.set(Some(Box::new(move |head| {
            if head && !arms.replace(true) {
                suspend_at_reading(1);
            }
        })));
        let (arms, seen) = (Rc::clone(&armed), Rc::clone(&at_return));
        super::AT_READ_BACK_END.set(Some(Box::new(move || {
            let taken = AT_READING.with_borrow(Option::is_none);
            seen.set(Some((arms.get(), taken, SUSPEND.get())));
        })));
    })
    .unwrap();
    super::AT_EXPIRY.take();
    super::AT_READ_BACK_END.take();
    assert_eq!(
        at_return.get(),
        Some((true, true, false)),
        "(whether the suspend was armed behind the close's entry check, whether its reading was taken, \
         whether the suspend stood unacknowledged), where the pass that ends the read-back returned: the \
         read-back's own sample read the serving clock, and the authority acknowledged the suspend there"
    );
    assert!(
        armed.get() && AT_READING.take().is_none() && !SUSPEND.get(),
        "premise: the close's read-back began its pass behind the entry check, its sample read the serving \
         clock, and the authority acknowledged the suspend"
    );
    assert_eq!(
        run.failure,
        Some(withdrawn),
        "the close collects the withdrawal that its one read-back left to it: {run:?}"
    );
    drop(lock);
    remove(&state);
}

/// A suspend that the close's entry sample is the first to see fails the run `Withdrawn`, not `Unrenewed`. The
/// volume served on the record basis and the run holds no failure, no record and no fill, so the read-back owes
/// nothing. The close's first reading of the serving clock is its entry check, and that reading detects a
/// suspend: the authority closes the window and withdraws. `Unrenewed` is the verdict of a window that read
/// closed with no withdrawal behind the sample, so the entry records nothing and the close reports the
/// withdrawal. A close that asks for a withdrawal ahead of its entry sample alone takes the closed window for an
/// unrenewed one, and the `Withdrawn` behind it does not replace that. The read-back behind the entry finds the
/// withdrawal standing at the head of its first pass and returns ahead of that pass's patience check, and the
/// case counts those checks: a close that takes no sample at its entry leaves the suspend to the read-back's own
/// sample, which a pass reaches only behind its patience check, and the run ends `Withdrawn` all the same.
#[test]
fn a_suspend_that_the_close_s_entry_sample_is_first_to_see_fails_the_run_withdrawn() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-suspend-at-close-entry");
    let device = media(MEDIA);
    let checks = Rc::new(Cell::new(0));
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        a_served_volume_with_no_record(scene);
        let checked = Rc::clone(&checks);
        super::AT_EXPIRY.set(Some(Box::new(move |_| checked.set(checked.get() + 1))));
        suspend_at_reading(1);
    })
    .unwrap();
    super::AT_EXPIRY.take();
    assert!(
        AT_READING.take().is_none() && !SUSPEND.get(),
        "premise: the close sampled the serving clock, and the authority acknowledged the suspend"
    );
    assert_eq!(
        checks.get(),
        0,
        "the patience checks of the read-back: its first pass found the withdrawal standing at its head, so \
         the reading that saw the suspend is the entry's, ahead of it"
    );
    let withdrawn = SoakFailure::Withdrawn {
        cause: Cause::Suspend,
    };
    assert_eq!(run.failure, Some(withdrawn), "{run:?}");
    drop(lock);
    remove(&state);
}

/// A suspend that a blocked pass of the read-back is the first to see fails the run `Withdrawn`, not `Unrenewed`,
/// and no `Inconclusive` stands ahead of it. The ledger takes no entry, so the read-back's first pass admits no
/// read and is blocked with nothing owed. The patience has run out at the head of the second pass, which is
/// blocked for that, and its sample of the window is the first reading to detect a suspend. The pass records
/// nothing and goes to the loop's head, which reports the withdrawal. The case calls the read-back, reads the
/// failure at its return and then runs the close. A blocked pass that asks for a withdrawal ahead of its sample
/// alone fails the run `Unrenewed`; one that goes on behind the withdrawal it saw records `Inconclusive` for
/// the spent patience, which the close then replaces.
#[test]
fn a_suspend_that_a_blocked_pass_of_the_read_back_is_first_to_see_fails_the_run_withdrawn() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-suspend-at-blocked-pass");
    let device = media(MEDIA);
    let withdrawn = Some(SoakFailure::Withdrawn {
        cause: Cause::Suspend,
    });
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        assert!(
            scene.until(4000, |soak| one_and_two(soak, false).is_some()),
            "premise: published records to read back, with no read in flight"
        );
        assert_eq!(
            (
                scene.soak.witnesses.served,
                scene.soak.failure(),
                scene.soak.volume.authority_withdrawal(),
            ),
            (true, None, None),
            "premise: (whether the volume served, the failure, the withdrawal)"
        );
        let (capacity, patience) = (scene.soak.config.capacity, scene.soak.config.patience);
        scene.soak.config.capacity = 0;
        scene.soak.config.patience = std::time::Duration::from_nanos(1);
        let heads = Rc::new(Cell::new(0));
        let passed = Rc::clone(&heads);
        super::AT_EXPIRY.set(Some(Box::new(move |head| {
            passed.set(passed.get() + u32::from(head));
            if head && passed.get() == 2 {
                suspend_at_reading(1);
            }
        })));
        let _ = scene.soak.read_back();
        super::AT_EXPIRY.take();
        scene.soak.config.capacity = capacity;
        scene.soak.config.patience = patience;
        assert!(
            heads.get() >= 2 && suspend_seen(&scene.soak),
            "premise: the second pass began with the patience spent, and its sample was the first reading to \
             see the suspend"
        );
        assert_eq!(
            scene.soak.failure(),
            withdrawn,
            "the blocked pass left the withdrawal to the loop's head"
        );
    })
    .unwrap();
    assert_eq!(run.failure, withdrawn, "{run:?}");
    assert!(!run.line.contains("\"replaced\""), "{run:?}");
    drop(lock);
    remove(&state);
}

/// What a call of the soak did with a suspend that stood armed for one of its readings of the serving clock.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Seen {
    /// The call took no such reading: the suspend still stood armed behind it.
    NotReached,
    /// The call took the reading, and the authority acknowledged the suspend and withdrew for it. Holds the
    /// failure the call left.
    Withdrew(Option<SoakFailure>),
    /// The call took the reading and the suspend is not accounted for. Holds whether it stood unacknowledged
    /// behind the call, and the withdrawal the authority held there.
    Lost(bool, Option<Cause>),
}

/// The failure of a run whose authority withdrew for a suspend.
const SUSPENDED: SoakFailure = SoakFailure::Withdrawn {
    cause: Cause::Suspend,
};

/// Runs `call` over a volume of the record basis and then closes the run. `call` arms a suspend
/// ([`suspend_at_reading`]) and makes one call of the soak. Returns what the call did with the suspend; a run
/// whose call saw it ends `Withdrawn` with cause `Suspend`.
///
/// The soak asks whether it is paused where a refusal may be the pause's. A withdrawal that stands ahead of
/// that check makes the refusal a failure, which the soak records as `Withdrawn` at once. A window that the
/// check's own sample finds closed reads as the pause's, also where that sample is the first reading to see a
/// suspend: the call then leaves no failure. A check that asks for the withdrawal behind its sample leaves
/// `Withdrawn` at each such call.
fn a_call_that_sees_a_suspend(name: &str, call: impl FnOnce(&mut Scene<'_, '_, '_, '_>)) -> Seen {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch(&format!("reach-suspend-in-call-{name}"));
    let device = media(MEDIA);
    let mut seen = Seen::NotReached;
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        call(scene);
        let taken = AT_READING.take().is_none();
        let withdrawal = scene.soak.volume.authority_withdrawal();
        seen = match (taken, SUSPEND.replace(false), withdrawal) {
            (false, ..) => Seen::NotReached,
            (true, false, Some(Cause::Suspend)) => Seen::Withdrew(scene.soak.failure()),
            (true, stands, withdrawal) => Seen::Lost(stands, withdrawal),
        };
    })
    .unwrap();
    if matches!(seen, Seen::Withdrew(_)) {
        assert_eq!(run.failure, Some(SUSPENDED), "{name}: {run:?}");
    }
    drop(lock);
    remove(&state);
    seen
}

/// What one call of the soak does with a suspend at each of its first `readings` readings of the serving clock,
/// by reading. `call` makes the call behind the window's end with the suspend armed for the reading it is given.
/// A deadline pass of the volume that sees the suspend ahead of the pause check withdraws there, and the call
/// leaves `Withdrawn`; a reading the call does not take leaves the suspend armed.
fn a_suspend_at_each_reading(
    name: &str,
    readings: u32,
    call: impl Fn(&mut Scene<'_, '_, '_, '_>, u32),
) -> Vec<Seen> {
    let seen = |reading| {
        let name = format!("{name}-{reading}");
        a_call_that_sees_a_suspend(&name, |scene| call(scene, reading))
    };
    (1..=readings).map(seen).collect()
}

/// A turn's pause check is its second reading of the serving clock where no shard read is due: the first asks
/// whether one is. Where the check is the first reading to see a suspend, the turn counts as paused, counts the
/// closure once and draws no action: the workload does not act on a withdrawn volume. The window's decision tape
/// stands as it stood ahead of the turn, so a turn that draws an action and drops it is told from one that draws
/// none, which the count of steps does not tell.
#[test]
fn a_turn_whose_pause_check_is_first_to_see_a_suspend_is_paused_and_draws_no_action() {
    let seen = a_call_that_sees_a_suspend("turn", |scene| {
        assert!(
            scene.until(4000, |soak| one_and_two(soak, false).is_some()),
            "premise: a live volume with no read in flight and no fill open"
        );
        let soak = &scene.soak;
        let (turns, closures) = (soak.paused_turns, soak.closures);
        let (stepped, windows) = (soak.stepped, soak.windows());
        let tape = soak.chooser.recorded().to_vec();
        suspend_at_reading(2);
        scene.step();
        let soak = &scene.soak;
        assert_eq!(
            (
                soak.paused_turns,
                soak.closures,
                soak.stepped,
                soak.windows(),
                soak.chooser.recorded() == tape,
            ),
            (turns + 1, closures + 1, stepped, windows, true),
            "(the paused turns, the closures, the steps since the last cut, the windows cut, whether the \
             window's decision tape stands as it stood)"
        );
    });
    assert_eq!(
        seen,
        Seen::Withdrew(None),
        "the paused turn recorded no failure"
    );
}

/// A fill's bytes meet a window that closed inside the turn. The turn's read meets the window's end first and is
/// refused, which is the pause's; the volume then refuses the fill's bytes `Closed` with no reading of its own,
/// and `advance` asks whether the soak is paused. That check is the call's first reading. Where it is the first
/// to see a suspend, the refusal is the pause's and the fill ends aborted with no failure.
#[test]
fn a_refused_receive_at_the_first_sight_of_a_suspend_is_the_pause_s() {
    let seen = a_call_that_sees_a_suspend("receive", |scene| {
        assert!(
            scene.until(4000, |soak| one_and_two(soak, false).is_some()),
            "premise: a published record, with no read in flight and no fill open"
        );
        let (key, _) = one_and_two(&scene.soak, false).unwrap();
        for n in 0..CONFIG.keys.get() {
            if scene.soak.filling.is_none() {
                let _ = scene.soak.fill(n);
            }
        }
        let fill = scene.soak.filling.as_ref().expect("premise: a fill begun");
        let submitted = fill.fill.progress(&scene.soak.volume).submitted_units;
        let admitted = scene.soak.next_id;
        scene.now.set(WINDOW);
        let _ = scene.soak.read(key);
        assert_eq!(
            (submitted, scene.soak.next_id, scene.soak.failure()),
            (0, admitted, None),
            "premise: (the units the fill has sent, the last identity admitted, the failure): the volume \
             refused the read at the window's end"
        );
        suspend_at_reading(1);
        scene.soak.advance();
        assert!(
            scene.soak.filling.is_none() && scene.soak.aborted_fill,
            "the volume refused the bytes, and the pause ended the fill"
        );
    });
    assert_eq!(
        seen,
        Seen::Withdrew(None),
        "the refused bytes recorded no failure"
    );
}

/// An open fill reads failed at the volume's latest sample where the window closed inside the turn, though no
/// write of it ended. The turn's read meets the window's end first and is refused, which is the pause's; from
/// that sample on the volume's progress for the fill reads failed, since the window admits no fill there.
/// `advance` asks whether the soak is paused, and that check is the call's first reading. Where it is the first
/// to see a suspend, the fill's state is the pause's. In one leg the fill's one write is still at the device: the
/// fill stands paused for it, with no failure. In the other the volume applied the write as written and the fill
/// is ready: the pause ends it aborted and unpublished at that check, with no failure. A check that takes the
/// withdrawal its own sample saw for "not paused" fails the fill `Write` at that call, which the run records as
/// `Withdrawn` there. An `advance` that lets the ready fill go on to its publication has the volume refuse it
/// `Closed` and ends the fill with no abort of the pause's.
#[test]
fn a_fill_that_reads_failed_at_the_first_sight_of_a_suspend_is_the_pause_s() {
    for ready in [false, true] {
        super::ABORTED.set(None);
        let name = format!("fill-reads-failed-{ready}");
        let seen = a_call_that_sees_a_suspend(&name, |scene| {
            let (write, key, (one, _)) = a_fill_of_one_held_write(scene, 1);
            let control = scene.soak.device.clone().unwrap();
            let (failed, done) = write_ends(&scene.soak);
            if ready {
                control.release(write);
                scene.soak.poll();
            }
            let admitted = scene.soak.next_id;
            scene.now.set(WINDOW);
            let _ = scene.soak.read(one);
            assert_eq!(
                (
                    reads_failed_with_every_write_written(&scene.soak),
                    write_ends(&scene.soak),
                    scene.soak.next_id,
                    scene.soak.failure(),
                ),
                (
                    Some((true, false, u32::from(!ready), ready)),
                    (failed, done + u64::from(ready)),
                    admitted,
                    None
                ),
                "ready {ready}: premise: ((whether the fill's progress reads failed, whether a device failed a \
                 write of it, its commands at the device, whether every unit is written), the write ends, \
                 the last identity admitted, the failure): the volume refused the read at the window's end, \
                 and no write of the fill was refused"
            );
            suspend_at_reading(1);
            scene.soak.advance();
            let ended = match ready {
                false => (true, None, false),
                true => (false, aborted(key, false, 0, AbortSite::Poll), true),
            };
            assert_eq!(
                (
                    fill_paused(&scene.soak),
                    super::ABORTED.get(),
                    scene.soak.aborted_fill,
                    scene.soak.published[usize::from(key)].is_some(),
                ),
                (ended.0, ended.1, ended.2, false),
                "ready {ready}: (whether the fill stands paused, its abort, whether the run aborted a fill, \
                 whether its key is published)"
            );
            control.release(write);
        });
        assert_eq!(
            seen,
            Seen::Withdrew(None),
            "ready {ready}: the call recorded no failure"
        );
    }
}

/// A fill ready to publish meets the window's end: the volume refuses the publication `Closed` at its own
/// reading, the call's first, and `advance` asks whether the soak is paused, the call's second. The volume's
/// check of an operation refuses at a reading that reports a suspend and withdraws nothing; the deadline pass
/// behind it withdraws, and the pause check takes that pass. So a suspend at either reading is first seen at
/// the pause check: the refusal is the pause's, and the fill ends aborted and unpublished with no failure. The
/// call takes those two readings and no third.
#[test]
fn a_refused_publish_at_the_first_sight_of_a_suspend_is_the_pause_s() {
    let seen = a_suspend_at_each_reading("publish", 4, |scene, reading| {
        let ready = |soak: &SimSoak<'_, '_>| {
            soak.filling
                .as_ref()
                .is_some_and(|fill| !fill.paused && fill.fill.progress(&soak.volume).is_ready())
        };
        assert!(scene.until(4000, ready), "premise: a fill ready to publish");
        let key = scene.soak.filling.as_ref().unwrap().key;
        scene.now.set(WINDOW);
        suspend_at_reading(reading);
        scene.soak.advance();
        assert!(
            scene.soak.filling.is_none() && scene.soak.published[usize::from(key)].is_none(),
            "reading {reading}: the volume refused the publication and the fill ended unpublished"
        );
    });
    assert_eq!(
        seen,
        [
            Seen::Withdrew(None),
            Seen::Withdrew(None),
            Seen::NotReached,
            Seen::NotReached
        ],
        "what the call did with a suspend at each of its readings"
    );
}

/// A read's first command meets the window's end: the volume refuses the read `Closed` at its own reading, the
/// call's first, and the soak asks whether it is paused, the call's second. A suspend at either reading is first
/// seen at the pause check, as for a publication, and the refusal is the pause's. The call takes those two
/// readings and no third.
#[test]
fn a_refused_read_at_the_first_sight_of_a_suspend_is_the_pause_s() {
    let seen = a_suspend_at_each_reading("read", 4, |scene, reading| {
        assert!(
            scene.until(4000, |soak| one_and_two(soak, false).is_some()),
            "premise: a published record, with no read in flight"
        );
        let (key, _) = one_and_two(&scene.soak, false).unwrap();
        let admitted = scene.soak.next_id;
        scene.now.set(WINDOW);
        suspend_at_reading(reading);
        let _ = scene.soak.read(key);
        assert_eq!(
            scene.soak.next_id, admitted,
            "reading {reading}: the volume refused the read"
        );
    });
    assert_eq!(
        seen,
        [
            Seen::Withdrew(None),
            Seen::Withdrew(None),
            Seen::NotReached,
            Seen::NotReached
        ],
        "what the call did with a suspend at each of its readings"
    );
}

/// A read of one command ends `Quiesced` in the poll that meets the window's end, and the soak asks whether it is
/// paused where it hears of that end. The poll's first two readings are the volume's deadline passes, which
/// withdraw at a suspend, so the read's end then fails the run `Withdrawn`; the third is the pause check. Where
/// the check is the first reading to see a suspend, the end is the pause's. A volume that loses the suspend at
/// one of its own passes, with the window closed all the same, takes the reading and withdraws nothing, which
/// this case reads as such.
#[test]
fn a_quiesced_read_that_ends_at_the_first_sight_of_a_suspend_is_the_pause_s() {
    let seen = a_suspend_at_each_reading("quiesced", 8, |scene, reading| {
        assert!(
            scene.until(4000, |soak| one_and_two(soak, false).is_some()),
            "premise: a published record of one command, with no read in flight"
        );
        let (key, _) = one_and_two(&scene.soak, false).unwrap();
        let _ = scene.soak.read(key);
        let read = scene.soak.reads.last();
        let op = read.expect("premise: the read is admitted").op;
        scene.now.set(WINDOW);
        suspend_at_reading(reading);
        scene.soak.poll();
        assert!(
            scene.soak.reads.iter().all(|read| read.op != op),
            "reading {reading}: the read ended in the poll"
        );
    });
    let withdrawn = Seen::Withdrew(Some(SUSPENDED));
    assert_eq!(
        seen[..3],
        [withdrawn, withdrawn, Seen::Withdrew(None)],
        "what the poll did with a suspend at each of its first three readings"
    );
    assert!(
        (seen[3..].iter()).all(|seen| [Seen::NotReached, withdrawn].contains(seen)),
        "a reading of the poll behind the pause check leaves `Withdrawn` where the poll takes it: {seen:?}"
    );
}

#[test]
fn a_closed_storage_at_a_closed_window_fails_the_run_at_its_read_and_its_fill() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let published = |soak: &SimSoak<'_, '_>| {
        soak.volume.readiness() == Readiness::Live && soak.published.iter().any(Option::is_some)
    };
    let (state, mut lock) = scratch("reach-storage-closed-in-pause");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        assert!(scene.until(2000, published), "premise: a published key");
        let key = scene
            .soak
            .published
            .iter()
            .position(Option::is_some)
            .unwrap() as u8;
        scene.now.set(WINDOW);
        assert!(scene.soak.paused(), "premise: the window reads closed");
        super::CLOSE_AT_LOOKUP.set(true);
        let _ = scene.soak.read(key);
        assert!(
            !super::CLOSE_AT_LOOKUP.get(),
            "premise: the lookup took the lease"
        );
        assert!(scene.soak.storage.is_closed(), "premise");
        assert!(
            matches!(scene.soak.failure(), Some(SoakFailure::Refused { .. })),
            "{:?}",
            scene.soak.failure()
        );
    })
    .unwrap();
    drop(run);
    drop(lock);
    remove(&state);
    let (state, mut lock) = scratch("reach-storage-closed-fill");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        assert!(scene.until(2000, published), "premise: a published key");
        let fresh: Vec<u8> = (0..=u8::MAX)
            .filter(|n| {
                scene
                    .soak
                    .published
                    .get(usize::from(*n))
                    .is_some_and(Option::is_none)
            })
            .collect();
        for n in fresh {
            if scene.soak.filling.is_some() {
                break;
            }
            let _ = scene.soak.fill(n);
        }
        let key = scene
            .soak
            .filling
            .as_ref()
            .expect("premise: a fill in progress")
            .key;
        scene.now.set(WINDOW);
        assert!(scene.soak.paused(), "premise: the window reads closed");
        scene.soak.storage.close();
        scene.soak.advance();
        assert_eq!(
            scene.soak.failure(),
            Some(SoakFailure::Fill {
                key,
                cause: FillCause::Receive
            })
        );
    })
    .unwrap();
    drop(run);
    drop(lock);
    remove(&state);
}

#[test]
fn a_pending_label_waits_for_the_record_window_and_formats_behind_the_next_renewal() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    // `readings` counts the serving clock's samples from the `STEP_AT` assignment until the metadata outcome is
    // `Open`, in a run where `STEP_AT` stays unfired. The loop below closes the window at each of those samples in
    // turn.
    let (state, mut lock) = scratch("reach-format-window-readings");
    let device = media(MEDIA);
    let mut readings = 0;
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        STEP_AT.set(Some((u32::MAX, WINDOW)));
        let open = |soak: &SimSoak<'_, '_>| soak.metadata_outcome() == MetadataOutcome::Open;
        assert!(scene.until(400, open), "premise: the run opens");
        let left = STEP_AT.take().map_or(0, |(left, _)| left);
        readings = u32::MAX - left;
    });
    drop(run.unwrap());
    drop(lock);
    remove(&state);
    let mut waited = Vec::new();
    for n in 1..=readings {
        let (state, mut lock) = scratch(&format!("reach-format-window-{n}"));
        let device = media(MEDIA);
        let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
            STEP_AT.set(Some((n, WINDOW)));
            for _ in 0..400 {
                if scene.soak.volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
                    break;
                }
                scene.step();
            }
            STEP_AT.set(None);
            if scene.soak.volume.metadata_outcome() != MetadataOutcome::Unformatted {
                return;
            }
            waited.push(n);
            assert_eq!(shard_now(lock).label, None, "reading {n}: no label write");
            assert_eq!(scene.soak.failure(), None, "reading {n}");
            assert!(!scene.soak.formatted, "reading {n}: no format began");
            let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
            assert!(scene.until(400, live), "reading {n}: the next read renews");
            assert_eq!(
                shard_now(lock).label.map(|label| label.state),
                Some(LabelState::Committed),
                "reading {n}"
            );
            assert!(scene.soak.formatted, "reading {n}");
        });
        let run = run.unwrap();
        if waited.last() == Some(&n) {
            assert_eq!(run.failure, None, "reading {n}: {run:?}");
        }
        drop(lock);
        remove(&state);
    }
    assert!(
        !waited.is_empty(),
        "premise: a reading closes the window ahead of the label write"
    );
}

#[test]
fn a_renewing_read_between_closed_reads_restarts_the_closed_read_count() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-unrenewed-consecutive");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        let mut read = 0;
        let mut due = |scene: &mut Scene<'_, '_, '_, '_>| {
            read += 1;
            scene.now.set(read * PERIOD);
            scene.step();
            scene.step();
        };
        for round in 0..3 {
            shard_mode(lock, 0o644);
            for _ in 1..super::CLOSED_READS {
                due(scene);
            }
            assert_eq!(
                scene.soak.closed_reads,
                super::CLOSED_READS - 1,
                "round {round}: idle turns keep the count"
            );
            shard_mode(lock, 0o600);
            due(scene);
            assert_eq!(
                scene.soak.closed_reads, 0,
                "round {round}: the renewal resets it"
            );
            assert_eq!(scene.soak.failure(), None, "round {round}");
        }
        shard_mode(lock, 0o644);
        for _ in 0..super::CLOSED_READS {
            due(scene);
        }
        shard_mode(lock, 0o600);
    })
    .unwrap();
    assert!(
        matches!(
            run.failure,
            Some(SoakFailure::Unrenewed {
                reads: super::CLOSED_READS,
                store: Some(_)
            })
        ),
        "{run:?}"
    );
    drop(lock);
    remove(&state);
}

#[test]
fn successful_reads_that_leave_the_window_closed_end_the_run_unrenewed_with_no_store_class() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-unrenewed-storeless");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        for read in 1..=u64::from(super::CLOSED_READS) {
            assert_eq!(scene.soak.failure(), None, "before read {read}");
            scene.now.set(2 * read * WINDOW);
            STEP_AT.set(Some((3, (2 * read + 1) * WINDOW)));
            let ended = scene.soak.renew(scene.records);
            STEP_AT.set(None);
            assert_eq!(ended, read == u64::from(super::CLOSED_READS), "read {read}");
        }
    })
    .unwrap();
    let unrenewed = SoakFailure::Unrenewed {
        reads: super::CLOSED_READS,
        store: None,
    };
    assert_eq!(run.failure, Some(unrenewed), "{run:?}");
    drop(lock);
    remove(&state);
}

#[test]
fn a_pause_longer_than_a_window_of_turns_cuts_no_empty_window() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-long-pause");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        close_by_an_unavailable_read(scene, lock);
        assert!(scene.soak.paused(), "premise: the window reads closed");
        let window = scene.soak.window;
        for _ in 0..=super::STEPS_PER_WINDOW {
            scene.step();
        }
        assert!(scene.soak.paused(), "no read was due");
        assert_eq!(scene.soak.window, window, "the pause cut no window");
        assert_eq!(scene.soak.failure(), None);
    })
    .unwrap();
    drop(run);
    drop(lock);
    remove(&state);
}

#[test]
fn settlements_of_trailing_paused_turns_stand_in_the_close_s_cut() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-paused-cut");
    let device = media(MEDIA);
    let (mut window, mut settled) = (0, 0);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        staged_fill(scene).expect("a staged fill's write");
        scene.soak.checkpoint();
        window = scene.soak.window;
        close_by_an_unavailable_read(scene, lock);
        for _ in 0..20 {
            if scene.soak.filling.is_none() {
                break;
            }
            scene.step_at_zero_age();
        }
        assert!(scene.soak.paused(), "premise: paused");
        assert!(
            scene.soak.aborted_fill,
            "premise: the pause settled the fill"
        );
        assert_eq!(scene.soak.stepped, 0, "premise: paused turns alone");
        assert!(scene.soak.settled > 0, "premise: a settlement uncut");
        assert_eq!(scene.soak.window, window, "premise: no cut yet");
        settled = scene.soak.settled;
    })
    .unwrap();
    let cut = format!("\"windows\": {},", window + 1);
    assert!(run.line.contains(&cut), "the close cuts them: {run:?}");
    let row = format!("\"soak\": {{\"cut\": {window}, \"settled\": {settled}, ");
    let last = run.cuts.last().expect("a cut row");
    assert!(last.contains(&row), "the close's cut row: {last}");
    assert_eq!(
        run.cuts.iter().filter(|cut| cut.contains(&row)).count(),
        1,
        "one row for the window: {:?}",
        run.cuts
    );
    drop(lock);
    remove(&state);
}

#[test]
fn a_withdrawing_read_that_lands_with_a_fill_write_in_flight_drains_the_write_at_close() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-withdrawn-in-flight");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live), "the first read opens the window");
        let control = scene.soak.device.clone().unwrap();
        let token = staged_fill(scene).expect("a staged fill's write");
        control.hold(token);
        let successor = open(lock, &nvme()).unwrap();
        scene.now.set(PERIOD);
        scene.step();
        assert_eq!(
            scene.soak.failure(),
            Some(SoakFailure::Withdrawn {
                cause: Cause::Flipped
            })
        );
        assert!(scene.soak.filling.is_some(), "the fill is in flight");
        assert!(
            control.held().iter().any(|held| held.token == token),
            "its write is held at the device"
        );
        control.release(token);
        drop(successor);
    })
    .unwrap();
    assert_eq!(
        run.failure,
        Some(SoakFailure::Withdrawn {
            cause: Cause::Flipped
        }),
        "{run:?}"
    );
    assert!(run.line.contains("\"lifecycle\": \"drained\""), "{run:?}");
    drop(lock);
    remove(&state);
}

#[test]
fn format_and_begin_replay_refuse_label_at_their_own_boundary_with_no_device_write() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    use crate::failover::records::VolumeId;
    use crate::net::ownership::Shard;
    let (state, mut lock) = scratch("reach-label-boundary");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WIDE, |scene, lock| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live), "the first read opens the window");
        assert!(scene.soak.volume.record_window_open());
        let control = scene.soak.device.clone().unwrap();
        let (writes, label) = (write_tokens(&control).len(), shard_now(lock).label);
        let session = scene.soak.volume.tenure();
        let (target, active) = (session.target(), session.active());
        let naming = ShardRecord {
            shard: session.shard(),
            generation: target.generation,
            owner: target.owner,
            attempts: target.attempts,
            active,
            ..crate::storage::store_tests::record()
        };
        let rows = [
            (
                "another shard",
                ShardRecord {
                    shard: Shard::new(session.shard().get() + 1).unwrap(),
                    ..naming
                },
            ),
            (
                "another active volume",
                ShardRecord {
                    active: VolumeId::new("vol-0fedcba9876543210").unwrap(),
                    ..naming
                },
            ),
            (
                "another attempt",
                ShardRecord {
                    attempts: target.attempts + 1,
                    ..naming
                },
            ),
        ];
        let refusals = |scene: &mut Scene<'_, '_, '_, '_>, handle: Option<&mut Renewal<'_>>| {
            let mut handle = handle;
            let formatted = super::open::format(&mut scene.soak.volume, handle.as_deref_mut());
            let replayed = super::open::begin_replay(&mut scene.soak.volume, handle);
            (formatted, replayed.map(drop))
        };
        let label_err = (Err(SoakFailure::Label), Err(SoakFailure::Label));
        assert_eq!(refusals(scene, None), label_err, "no handle");
        let store = crate::storage::store::sim::Shared::new();
        let mut client = crate::storage::store_tests::client(&store);
        let mut unenrolled = Renewal::new(&mut client);
        assert_eq!(
            refusals(scene, Some(&mut unenrolled)),
            label_err,
            "an unenrolled handle"
        );
        for (name, record) in rows {
            let store = crate::storage::store::sim::Shared::new();
            let mut client = crate::storage::store_tests::client(&store);
            let read = client.create_shard(record).unwrap();
            let mut foreign = Renewal::new(&mut client);
            foreign.enroll(Some(crate::host::recover::Enrollment::planted(read)));
            assert_eq!(refusals(scene, Some(&mut foreign)), label_err, "{name}");
        }
        assert_eq!(write_tokens(&control).len(), writes, "no device write");
        assert_eq!(shard_now(lock).label, label, "the run's label stands");
    })
    .unwrap();
    drop(run);
    drop(lock);
    remove(&state);
}

#[test]
fn a_handle_whose_store_names_a_later_attempt_starts_no_format_and_no_replay() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    use crate::storage::store::Key;
    let (state, mut lock) = scratch("reach-superseded");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WIDE, |scene, _| {
        let unformatted =
            |soak: &SimSoak<'_, '_>| soak.volume.metadata_outcome() == MetadataOutcome::Unformatted;
        for _ in 0..400 {
            if scene.soak.volume.record_window_open() {
                break;
            }
            scene.step();
        }
        for _ in 0..400 {
            if unformatted(&scene.soak) {
                break;
            }
            let _ = scene.soak.step_with(None);
        }
        assert!(unformatted(&scene.soak), "premise: unformatted");
        assert!(scene.soak.volume.record_window_open(), "premise: open");
        let session = scene.soak.volume.tenure();
        let (shard, target) = (session.shard(), session.target());
        let naming = ShardRecord {
            shard,
            generation: target.generation,
            owner: target.owner,
            attempts: target.attempts,
            active: session.active(),
            ..crate::storage::store_tests::record()
        };
        let store = crate::storage::store::sim::Shared::new();
        let mut client = crate::storage::store_tests::client(&store);
        let read = client.create_shard(naming).unwrap();
        let mut writer = crate::storage::store_tests::client(&store);
        let current = writer.read(Key::Shard(shard)).unwrap();
        writer.bump(&current).unwrap();
        let later = writer.read::<ShardRecord>(Key::Shard(shard)).unwrap();
        assert_eq!(later.value().attempts, target.attempts + 1);
        let mut handle = Renewal::new(&mut client);
        handle.enroll(Some(crate::host::recover::Enrollment::planted(read)));
        let control = scene.soak.device.clone().unwrap();
        let writes = write_tokens(&control).len();

        let formatted = super::open::format(&mut scene.soak.volume, Some(&mut handle));
        assert_eq!(
            formatted,
            Ok(()),
            "the format leaves the answer to the read"
        );
        assert!(unformatted(&scene.soak), "the volume starts no RESET");

        let loaded = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Loaded;
        scene.step();
        assert!(
            !unformatted(&scene.soak),
            "premise: the run's own handle formats"
        );
        for _ in 0..400 {
            if loaded(&scene.soak) {
                break;
            }
            let _ = scene.soak.step_with(None);
        }
        assert!(loaded(&scene.soak), "premise: loaded");
        assert!(scene.soak.volume.record_window_open(), "premise: open");
        let replayed = super::open::begin_replay(&mut scene.soak.volume, Some(&mut handle));
        assert_eq!(
            replayed,
            Ok(None),
            "the replay leaves the answer to the read"
        );
        assert!(loaded(&scene.soak), "the volume starts no replay");

        let read = super::open::read_step(&mut scene.soak.volume, &mut handle);
        let withdrawn = SoakFailure::Withdrawn {
            cause: Cause::Flipped,
        };
        assert_eq!(read, Err(withdrawn), "the due read withdraws the tenure");
        assert_eq!(
            writer.read::<ShardRecord>(Key::Shard(shard)).unwrap(),
            later,
            "the handle's store takes no write"
        );
        assert_eq!(
            write_tokens(&control).len() - writes,
            2,
            "the run's own RESET"
        );
    })
    .unwrap();
    drop(run);
    drop(lock);
    remove(&state);
}

#[test]
fn a_store_bumped_behind_a_handle_s_first_match_starts_no_format_and_no_replay() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    use crate::host::renewal::Own;
    use crate::storage::store::Key;
    let (state, mut lock) = scratch("reach-bumped-behind-a-match");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WIDE, |scene, _| {
        unformatted_under_an_open_window(scene);
        let session = scene.soak.volume.tenure();
        let (shard, target) = (session.shard(), session.target());
        let naming = ShardRecord {
            shard,
            generation: target.generation,
            owner: target.owner,
            attempts: target.attempts,
            active: session.active(),
            ..crate::storage::store_tests::record()
        };
        let stores = [(); 2].map(|()| crate::storage::store::sim::Shared::new());
        let mut clients = stores.each_ref().map(crate::storage::store_tests::client);
        let reads = clients
            .each_mut()
            .map(|client| client.create_shard(naming).unwrap());
        let [first, second] = clients.each_mut();
        let [read, again] = reads;
        let matched_then_bumped = |session: &crate::storage::Session, client, read, store| {
            let mut handle = Renewal::new(client);
            handle.enroll(Some(crate::host::recover::Enrollment::planted(read)));
            assert_eq!(handle.enrolled_own(session), Ok(Own::Matched));
            let mut writer = crate::storage::store_tests::client(store);
            let current = writer.read(Key::Shard(shard)).unwrap();
            writer.bump(&current).unwrap();
            let later = writer.read::<ShardRecord>(Key::Shard(shard)).unwrap();
            assert_eq!(later.value().attempts, target.attempts + 1);
            assert_eq!(
                handle.enrolled_own(session),
                Ok(Own::Matched),
                "premise: the handle keeps its first match"
            );
            (handle, writer, later)
        };
        let unformatted =
            |soak: &SimSoak<'_, '_>| soak.volume.metadata_outcome() == MetadataOutcome::Unformatted;
        let (mut handle, mut writer, later) =
            matched_then_bumped(scene.soak.volume.tenure(), first, read, &stores[0]);
        let formatted = super::open::format(&mut scene.soak.volume, Some(&mut handle));
        assert_eq!(formatted, Ok(()), "the format reads the record itself");
        assert!(unformatted(&scene.soak), "the volume starts no RESET");
        assert_eq!(
            writer.read::<ShardRecord>(Key::Shard(shard)).unwrap(),
            later,
            "the handle's store takes no label"
        );

        let loaded = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Loaded;
        scene.step();
        for _ in 0..400 {
            if loaded(&scene.soak) {
                break;
            }
            let _ = scene.soak.step_with(None);
        }
        assert!(loaded(&scene.soak), "premise: loaded");
        assert!(scene.soak.volume.record_window_open(), "premise: open");
        let (mut handle, ..) =
            matched_then_bumped(scene.soak.volume.tenure(), second, again, &stores[1]);
        let replayed = super::open::begin_replay(&mut scene.soak.volume, Some(&mut handle));
        assert_eq!(replayed, Ok(None), "the replay reads the record itself");
        assert!(loaded(&scene.soak), "the volume starts no replay");
    })
    .unwrap();
    drop(run);
    drop(lock);
    remove(&state);
}

#[test]
fn a_handle_whose_store_holds_another_active_volume_at_the_enrolled_version_ends_label_at_each_boundary()
 {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    use crate::failover::records::VolumeId;
    use crate::host::renewal::Own;
    use crate::storage::store::Key;
    let (state, mut lock) = scratch("reach-same-version-other-volume");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WIDE, |scene, lock| {
        unformatted_under_an_open_window(scene);
        let session = scene.soak.volume.tenure();
        let (shard, target) = (session.shard(), session.target());
        let naming = ShardRecord {
            shard,
            generation: target.generation,
            owner: target.owner,
            attempts: target.attempts,
            active: session.active(),
            ..crate::storage::store_tests::record()
        };
        let other = ShardRecord {
            active: VolumeId::new("vol-0fedcba9876543210").unwrap(),
            ..naming
        };
        assert_ne!(other.active, naming.active, "premise: two volumes");
        let stores = [(); 3].map(|()| crate::storage::store::sim::Shared::new());
        let mut clients = stores.each_ref().map(crate::storage::store_tests::client);
        let [enrolling, holding, bumped] = clients.each_mut();
        let read = enrolling.create_shard(naming).unwrap();
        let held = holding.create_shard(other).unwrap();
        assert_eq!(read.version(), held.version(), "premise: one version");
        assert!(read.names_tenure(session) && !held.names_tenure(session));
        let first = bumped.create_shard(other).unwrap();
        bumped.bump(&first).unwrap();
        let later = bumped.read::<ShardRecord>(Key::Shard(shard)).unwrap();
        assert!(later.version() > read.version() && !later.names_tenure(session));
        let mut control_handle = Renewal::new(bumped);
        control_handle.enroll(Some(crate::host::recover::Enrollment::planted(
            read.clone(),
        )));
        assert_eq!(
            control_handle.enrolled_own(session),
            Ok(Own::Superseded),
            "control: another store's record at a later version reads as a later tenure"
        );
        let mut handle = Renewal::new(holding);
        handle.enroll(Some(crate::host::recover::Enrollment::planted(
            read.clone(),
        )));

        let control = scene.soak.device.clone().unwrap();
        let unformatted =
            |soak: &SimSoak<'_, '_>| soak.volume.metadata_outcome() == MetadataOutcome::Unformatted;
        let (commands, calls) = (accepted_and_pending(&control), control.driver_calls());
        let label = shard_now(lock).label;
        let formatted = super::open::format(&mut scene.soak.volume, Some(&mut handle));
        assert_eq!(formatted, Err(SoakFailure::Label), "the format's boundary");
        assert!(unformatted(&scene.soak), "the volume starts no RESET");
        assert_eq!(
            (accepted_and_pending(&control), control.driver_calls()),
            (commands, calls),
            "the refused format reaches no device command"
        );

        let loaded = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Loaded;
        scene.step();
        assert!(
            !unformatted(&scene.soak),
            "premise: the run's own handle formats"
        );
        for _ in 0..400 {
            if loaded(&scene.soak) {
                break;
            }
            let _ = scene.soak.step_with(None);
        }
        assert!(loaded(&scene.soak), "premise: loaded");
        assert!(scene.soak.volume.record_window_open(), "premise: open");
        let (commands, calls) = (accepted_and_pending(&control), control.driver_calls());
        let pending = shard_now(lock).label;
        assert_ne!(pending, label, "premise: the run's own pending label");
        let replayed = super::open::begin_replay(&mut scene.soak.volume, Some(&mut handle));
        assert_eq!(replayed, Err(SoakFailure::Label), "the replay's boundary");
        assert!(loaded(&scene.soak), "the volume starts no replay");
        let stepped = super::open::read_step(&mut scene.soak.volume, &mut handle);
        assert_eq!(stepped, Err(SoakFailure::Label), "the read step");
        assert_eq!(
            (accepted_and_pending(&control), control.driver_calls()),
            (commands, calls),
            "the refused replay and read step reach no device command"
        );
        assert_eq!(shard_now(lock).label, pending, "the run's label stands");
        let stored = |store| {
            let mut reader = crate::storage::store_tests::client(store);
            reader.read::<ShardRecord>(Key::Shard(shard)).unwrap()
        };
        assert_eq!(stored(&stores[0]), read, "the enrolled read's store");
        assert_eq!(stored(&stores[1]), held, "the handle's store");
    })
    .unwrap();
    drop(run);
    drop(lock);
    remove(&state);
}

fn unformatted_under_an_open_window(scene: &mut Scene<'_, '_, '_, '_>) {
    let unformatted =
        |soak: &SimSoak<'_, '_>| soak.volume.metadata_outcome() == MetadataOutcome::Unformatted;
    for _ in 0..400 {
        if scene.soak.volume.record_window_open() {
            break;
        }
        scene.step();
    }
    for _ in 0..400 {
        if unformatted(&scene.soak) {
            break;
        }
        let _ = scene.soak.step_with(None);
    }
    assert!(unformatted(&scene.soak), "premise: unformatted");
    assert!(scene.soak.volume.record_window_open(), "premise: open");
}

/// Returns the later tenure's open and the handle's `sent_at`. The scene stands unformatted under an open window
/// inside the report period, and the format's read of the shard record has answered for the later tenure.
fn superseded_inside_the_period(
    scene: &mut Scene<'_, '_, '_, '_>,
    lock: &mut OwnerLock,
) -> (Opened, Option<u64>) {
    unformatted_under_an_open_window(scene);
    let sent = scene.records.sent_at();
    assert!(sent.is_some(), "premise: the first naming read was sent");
    let successor = open(lock, &nvme()).unwrap();
    scene.now.set(PERIOD - 1);
    let kept = super::open::read_step(&mut scene.soak.volume, scene.records);
    assert_eq!(
        (kept, scene.records.sent_at()),
        (Ok(super::open::Step::Idle), sent),
        "premise: a handle that keeps its first match sends no read inside the period"
    );
    let formatted = super::open::format(&mut scene.soak.volume, Some(&mut *scene.records));
    assert_eq!(formatted, Ok(()), "premise: the format reads the record");
    assert_eq!(
        scene.soak.volume.metadata_outcome(),
        MetadataOutcome::Unformatted,
        "premise: the format starts no RESET"
    );
    assert!(
        !scene.records.due(&mut scene.soak.volume, 0),
        "premise: no read is due"
    );
    assert!(
        scene.soak.volume.record_window_open(),
        "premise: the earlier tenure's window reads open"
    );
    (successor, sent)
}

#[test]
fn a_later_tenure_the_ownership_check_read_withdraws_the_run_at_the_next_read_step_inside_the_period()
 {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let withdrawn = SoakFailure::Withdrawn {
        cause: Cause::Flipped,
    };
    for turn in [false, true] {
        let (state, mut lock) = scratch("reach-superseded-step");
        let device = media(MEDIA);
        let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
            let (successor, sent) = superseded_inside_the_period(scene, lock);
            let control = scene.soak.device.clone().unwrap();
            let before = accepted_and_pending(&control);
            if turn {
                scene.step();
                assert_eq!(scene.soak.failure(), Some(withdrawn), "the turn");
            } else {
                let step = super::open::read_step(&mut scene.soak.volume, scene.records);
                assert_eq!(step, Err(withdrawn), "the step");
            }
            assert_eq!(
                scene.records.sent_at(),
                Some(PERIOD - 1),
                "the naming read was sent at this step's sample, {sent:?} being the first read's"
            );
            assert_eq!(
                scene.soak.volume.authority_withdrawal(),
                Some(Cause::Flipped),
                "the naming read's record supplies the cause"
            );
            assert!(
                !scene.soak.volume.record_window_open(),
                "the earlier tenure's window reads closed"
            );
            assert_eq!(
                accepted_and_pending(&control),
                before,
                "the device takes no command: turn {turn}"
            );
            drop(successor);
        })
        .unwrap();
        assert_eq!(run.writes, 0, "no root was written: turn {turn}, {run:?}");
        if turn {
            assert_eq!(run.failure, Some(withdrawn), "{run:?}");
        }
        assert_eq!(run.attempts.0, run.attempts.1 + 1, "the later tenure");
        drop(lock);
        remove(&state);
    }
}

#[test]
fn a_superseded_handle_whose_naming_read_finds_the_store_unavailable_ends_the_step_records() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-superseded-unavailable");
    let device = media(MEDIA);
    let unavailable = SoakFailure::Records {
        class: crate::failover::report::StoreClass::Unavailable,
        error: crate::storage::store::StoreError::Unavailable,
    };
    run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let (successor, _) = superseded_inside_the_period(scene, lock);
        let shard = lock.state_dir().join(super::STORE_DIR).join("shard-1");
        AT_READING.set(Some(Box::new(move || {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(shard, std::fs::Permissions::from_mode(0o644)).unwrap();
        })));
        let step = super::open::read_step(&mut scene.soak.volume, scene.records);
        let sampled = AT_READING.take().is_none();
        shard_mode(lock, 0o600);
        assert!(sampled, "the step sampled the clock for a naming read");
        assert_eq!(
            step,
            Err(unavailable),
            "the step ends with the read's error"
        );
        assert_eq!(
            scene.soak.volume.authority_withdrawal(),
            None,
            "no record withdrew the tenure"
        );
        assert!(
            !scene.soak.volume.record_window_open(),
            "the failed read closed the window"
        );
        drop(successor);
    })
    .unwrap();
    drop(lock);
    remove(&state);
}

struct NamesAny;
impl NamesAny {
    fn planted() -> Self {
        crate::storage::store::plant::NAMES_ANY.set(true);
        Self
    }
}
impl Drop for NamesAny {
    fn drop(&mut self) {
        crate::storage::store::plant::NAMES_ANY.set(false);
    }
}

#[test]
fn a_superseded_handle_whose_read_is_taken_as_naming_the_tenure_ends_the_step_label() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-superseded-named");
    let device = media(MEDIA);
    run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let (successor, _) = superseded_inside_the_period(scene, lock);
        let planted = NamesAny::planted();
        let step = super::open::read_step(&mut scene.soak.volume, scene.records);
        drop(planted);
        assert_eq!(
            scene.records.sent_at(),
            Some(PERIOD - 1),
            "premise: the read was sent"
        );
        assert_eq!(
            scene.soak.volume.authority_withdrawal(),
            None,
            "premise: the planted comparison withdrew nothing"
        );
        assert_eq!(step, Err(SoakFailure::Label));
        drop(successor);
    })
    .unwrap();
    drop(lock);
    remove(&state);
}

#[test]
fn a_format_retried_during_the_reset_and_at_loaded_refuses_ahead_of_the_label_write_and_the_roots_keep_the_pending_id()
 {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    use crate::storage::volume_fixture::root_formats;
    for window_open in [true, false] {
        let (state, mut lock) = scratch(&format!("reach-second-format-{window_open}"));
        let device = media(MEDIA);
        let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
            unformatted_under_an_open_window(scene);
            let first = super::open::format(&mut scene.soak.volume, Some(&mut *scene.records));
            assert_eq!(first, Ok(()));
            let id = scene.soak.volume.format_id().expect("the RESET's format");
            let pending = Label {
                id,
                state: LabelState::Pending,
            };
            let (record, read) = (shard_now(lock), scene.records.enrolled().cloned());
            assert_eq!(record.label, Some(pending), "premise: the pending label");
            let second = super::open::format(&mut scene.soak.volume, Some(&mut *scene.records));
            let refused = SoakFailure::Metadata {
                outcome: MetadataOutcome::Bootstrapping,
            };
            assert_eq!(second, Err(refused));
            assert_eq!(shard_now(lock), record, "the record stands");
            assert_eq!(scene.records.enrolled().cloned(), read, "the read stands");
            assert_eq!(scene.soak.volume.format_id(), Some(id));

            let loaded = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Loaded;
            for _ in 0..400 {
                if loaded(&scene.soak) {
                    break;
                }
                let _ = scene.soak.step_with(None);
            }
            assert!(loaded(&scene.soak), "premise: the RESET's load completed");
            assert_eq!(
                shard_now(lock),
                record,
                "premise: no turn committed the pending label"
            );
            let control = scene.soak.device.clone().unwrap();
            assert_eq!(write_tokens(&control).len(), 2, "premise: one RESET");
            let roots = root_formats(&device, 4096);
            assert_eq!(
                roots,
                [Some(id); 2],
                "both persisted roots carry the pending label's ID"
            );
            if !window_open {
                scene.now.set(WINDOW);
            }
            assert_eq!(scene.soak.volume.record_window_open(), window_open);
            let commands = accepted_and_pending(&control);
            label_write_armed();
            let third = super::open::format(&mut scene.soak.volume, Some(&mut *scene.records));
            let refused = SoakFailure::Metadata {
                outcome: MetadataOutcome::Open,
            };
            assert_eq!(third, Err(refused), "window_open={window_open}");
            assert!(
                !label_write_reached(),
                "window_open={window_open}: the retry reaches no label write"
            );
            assert_eq!(shard_now(lock), record, "the record stands at Loaded");
            assert_eq!(scene.records.enrolled().cloned(), read, "the read stands");
            assert_eq!(
                accepted_and_pending(&control),
                commands,
                "window_open={window_open}: the retry submits no device command"
            );
            assert_eq!(write_tokens(&control).len(), 2, "no second RESET");
            assert!(loaded(&scene.soak), "the volume stays Loaded");
            assert_eq!(scene.soak.volume.format_id(), Some(id));
            assert_eq!(root_formats(&device, 4096), roots, "the roots stand");
            if !window_open {
                return;
            }
            let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
            assert!(scene.until(400, live), "the run's replay follows");
            let committed = Label {
                id,
                state: LabelState::Committed,
            };
            assert_eq!(
                shard_now(lock).label,
                Some(committed),
                "the replay commits the label of the persisted roots"
            );
        })
        .unwrap();
        drop(run);
        drop(lock);
        remove(&state);
    }
}

fn readings_of_one_window_sample(scene: &mut Scene<'_, '_, '_, '_>) -> u32 {
    const ARMED: u32 = 1_000;
    STEP_AT.set(Some((ARMED, 0)));
    assert!(super::open::window_open(&mut scene.soak.volume));
    let (left, _) = STEP_AT.take().expect("the arming outlasts one sample");
    assert!(
        left < ARMED,
        "premise: a window sample reads the serving clock"
    );
    ARMED - left
}

fn label_write_armed() {
    super::open::AT_LABEL_WRITE.with_borrow_mut(|hook| *hook = Some(Box::new(|| {})));
}

fn label_write_reached() -> bool {
    super::open::AT_LABEL_WRITE
        .with_borrow_mut(Option::take)
        .is_none()
}

#[test]
fn a_window_that_closes_behind_the_first_sample_writes_no_pending_label() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    for second_sample_open in [false, true] {
        let (state, mut lock) = scratch(&format!("reach-pending-resample-{second_sample_open}"));
        let device = media(MEDIA);
        let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
            unformatted_under_an_open_window(scene);
            let sample = readings_of_one_window_sample(scene);
            let closing = match second_sample_open {
                false => sample + 1,
                true => 2 * sample + 1,
            };
            STEP_AT.set(Some((closing, WINDOW)));
            label_write_armed();
            let formatted = super::open::format(&mut scene.soak.volume, Some(&mut *scene.records));
            assert_eq!(formatted, Ok(()));
            let label = shard_now(lock).label.map(|label| label.state);
            if second_sample_open {
                assert!(
                    STEP_AT.take().is_some_and(|(left, _)| left == 1),
                    "control: the write follows the second sample with no further reading"
                );
                assert!(label_write_reached(), "control: the label write");
                assert_eq!(label, Some(LabelState::Pending), "control: written");
                return;
            }
            assert_eq!(STEP_AT.take(), None, "the format samples the window twice");
            assert!(
                !label_write_reached(),
                "the second sample stands ahead of the write"
            );
            assert_eq!(label, None, "no label write");
            assert_eq!(
                scene.soak.volume.metadata_outcome(),
                MetadataOutcome::Unformatted
            );
        })
        .unwrap();
        drop(run);
        drop(lock);
        remove(&state);
    }
}

#[test]
fn a_window_that_closes_behind_the_first_sample_commits_no_label() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    for second_sample_open in [false, true] {
        let (state, mut lock) = scratch(&format!("reach-commit-resample-{second_sample_open}"));
        let device = media(MEDIA);
        let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
            unformatted_under_an_open_window(scene);
            let formatted = super::open::format(&mut scene.soak.volume, Some(&mut *scene.records));
            assert_eq!(formatted, Ok(()));
            let loaded = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Loaded;
            for _ in 0..400 {
                if loaded(&scene.soak) {
                    break;
                }
                let _ = scene.soak.step_with(None);
            }
            assert!(loaded(&scene.soak), "premise: loaded");
            let pending = shard_now(lock).label;
            assert_eq!(pending.map(|label| label.state), Some(LabelState::Pending));
            let sample = readings_of_one_window_sample(scene);
            let closing = match second_sample_open {
                false => sample + 1,
                true => 2 * sample + 1,
            };
            STEP_AT.set(Some((closing, WINDOW)));
            label_write_armed();
            let replayed =
                super::open::begin_replay(&mut scene.soak.volume, Some(&mut *scene.records));
            assert_eq!(STEP_AT.take(), None, "the replay samples the window again");
            assert_eq!(replayed, Ok(None));
            assert!(loaded(&scene.soak), "the volume starts no replay");
            let label = shard_now(lock).label;
            if second_sample_open {
                assert!(label_write_reached(), "control: the commit's write");
                let state = label.map(|label| label.state);
                assert_eq!(state, Some(LabelState::Committed), "control: committed");
                return;
            }
            assert!(
                !label_write_reached(),
                "the second sample stands ahead of the write"
            );
            assert_eq!(label, pending, "no commit");
        })
        .unwrap();
        drop(run);
        drop(lock);
        remove(&state);
    }
}

fn failed_write(kind: i32) -> crate::storage::device::sim::Fault {
    crate::storage::device::sim::Fault::Status(crate::storage::DeviceStatus::Kernel(kind))
}

fn a_marked_fill_behind_a_renewal(
    scene: &mut Scene<'_, '_, '_, '_>,
    lock: &OwnerLock,
) -> crate::storage::device::CommandToken {
    let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
    assert!(scene.until(400, live));
    let control = scene.soak.device.clone().unwrap();
    let token = staged_fill(scene).expect("a staged fill's write");
    control.hold(token);
    control.fault(token, failed_write(-5));
    close_by_an_unavailable_read(scene, lock);
    let marked = |soak: &SimSoak<'_, '_>| soak.filling.as_ref().is_some_and(|fill| fill.paused);
    assert!(marked(&scene.soak), "premise: the pause holds the fill");
    scene.now.set(2 * PERIOD);
    scene.step_at_zero_age();
    assert!(scene.soak.volume.record_window_open(), "premise: renewed");
    assert!(marked(&scene.soak), "premise: the fill waits for its write");
    assert_eq!(scene.soak.failure(), None);
    token
}

#[test]
fn the_device_failure_mark_follows_the_device_s_verdict_and_not_a_closed_window_s_refusal() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    for failing in [false, true] {
        let (state, mut lock) = scratch(&format!("reach-mark-placement-{failing}"));
        let device = media(MEDIA);
        let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
            let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
            assert!(scene.until(400, live));
            let control = scene.soak.device.clone().unwrap();
            let token = staged_fill(scene).expect("a staged fill's write");
            control.hold(token);
            if failing {
                control.fault(token, failed_write(-5));
            }
            close_by_an_unavailable_read(scene, lock);
            assert!(scene.soak.paused(), "premise: the window reads closed");
            let recorded = scene.soak.volume.report();
            control.release(token);
            let outstanding = |soak: &SimSoak<'_, '_>| {
                let fill = soak
                    .filling
                    .as_ref()
                    .expect("premise: the pause holds the fill");
                fill.fill.outstanding_commands(&soak.volume)
            };
            for _ in 0..8 {
                if outstanding(&scene.soak) == 0 {
                    break;
                }
                control.tick(64);
                let soak = &mut scene.soak;
                let now = soak.now();
                soak.volume.poll_storage(now, &mut soak.events);
            }
            assert_eq!(outstanding(&scene.soak), 0, "premise: the terminal arrived");
            let report = scene.soak.volume.report();
            assert_eq!(
                (
                    report.writes_failed - recorded.writes_failed,
                    report.writes_done - recorded.writes_done
                ),
                (1, 0),
                "failing={failing}: the terminal's own record counts one failed write"
            );
            let fill = scene.soak.filling.as_ref().unwrap();
            assert!(
                fill.fill.progress(&scene.soak.volume).failed,
                "failing={failing}: the device or the closed window failed the set"
            );
            assert_eq!(
                fill.fill.terminal_failed(&scene.soak.volume),
                failing,
                "the mark is the device's verdict"
            );
            scene.step();
            let fatal = matches!(
                scene.soak.failure(),
                Some(SoakFailure::Fill {
                    cause: FillCause::Write,
                    ..
                })
            );
            assert_eq!(fatal, failing, "{:?}", scene.soak.failure());
            assert!(scene.soak.filling.is_none() && scene.soak.aborted_fill);
        })
        .unwrap();
        drop(run);
        drop(lock);
        remove(&state);
    }
}

#[test]
fn a_cut_that_waits_on_its_receipt_renews_the_record_window_as_a_turn_does() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-cut-renews");
    let device = media(MEDIA);
    let mut seen = None;
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live), "premise: the run reaches live");
        let closures = scene.soak.closures;
        let (now, until) = (scene.now.clone(), scene.now.get() + 3 * WINDOW);
        let clock = now.clone();
        super::AT_FLUSH.set(Some(Box::new(move || {
            clock.set(clock.get() + PERIOD);
            clock.get() < until
        })));
        // With `patience` at `Duration::MAX`, the `AT_FLUSH` hook ends the cut's wait when the scene's clock
        // reaches `until`.
        let patience = scene.soak.config.patience;
        scene.soak.config.patience = std::time::Duration::MAX;
        scene.soak.cut(Some(&mut *scene.records));
        scene.soak.config.patience = patience;
        super::AT_FLUSH.take();
        assert!(now.get() >= until, "premise: the cut waited three windows");
        seen = Some((scene.soak.failure(), scene.soak.closures - closures));
        assert!(
            !scene.soak.paused(),
            "the window stands open behind the cut"
        );
    })
    .unwrap();
    drop(lock);
    remove(&state);
    assert_eq!(seen, Some((None, 0)), "(failure, closures of the window)");
    assert_eq!(run.failure, None, "{run:?}");
}

#[test]
fn a_marked_fill_s_failed_write_behind_a_renewal_fails_the_turn_whose_poll_collects_it() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-marked-last-turn");
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let token = a_marked_fill_behind_a_renewal(scene, lock);
        scene.soak.device.clone().unwrap().release(token);
        let outstanding = |soak: &SimSoak<'_, '_>| {
            soak.filling
                .as_ref()
                .map_or(0, |fill| fill.fill.outstanding_commands(&soak.volume))
        };
        for _ in 0..8 {
            if outstanding(&scene.soak) == 0 {
                break;
            }
            scene.step_at_zero_age();
        }
        assert_eq!(outstanding(&scene.soak), 0, "premise: the terminal arrived");
        assert!(
            matches!(
                scene.soak.failure(),
                Some(SoakFailure::Fill {
                    cause: FillCause::Write,
                    ..
                })
            ),
            "the turn that collected the terminal: {:?}",
            scene.soak.failure()
        );
    })
    .unwrap();
    assert!(
        matches!(
            run.failure,
            Some(SoakFailure::Fill {
                cause: FillCause::Write,
                ..
            })
        ),
        "{run:?}"
    );
    drop(lock);
    remove(&state);
}

#[test]
fn a_marked_fill_s_failed_write_in_the_close_s_polls_fails_the_run() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-marked-close");
    let device = media(MEDIA);
    let mut key = None;
    let begun = Cell::new(None);
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let token = a_marked_fill_behind_a_renewal(scene, lock);
        key = scene.soak.filling.as_ref().map(|fill| fill.key);
        let control = scene.soak.device.clone().unwrap();
        super::AT_ADVANCE
            .with_borrow_mut(|hook| *hook = Some(Box::new(move || control.release(token))));
        begun.set(Some(std::time::Instant::now()));
    })
    .unwrap();
    let closed_in = begun.get().expect("premise: the drive ran").elapsed();
    assert!(
        super::AT_ADVANCE.with_borrow(Option::is_none),
        "premise: the close's first poll released the write behind its device tick"
    );
    let key = key.expect("premise: the marked fill's key");
    assert_eq!(
        run.failure,
        Some(SoakFailure::Fill {
            key,
            cause: FillCause::Write
        }),
        "{run:?}"
    );
    assert!(
        names_failure(
            &run.line,
            Some(SoakFailure::Fill {
                key,
                cause: FillCause::Write
            })
        ),
        "the lifecycle line names the failed fill's key: {run:?}"
    );
    assert_eq!(
        super::ABORTED.get(),
        aborted(key, true, 0, AbortSite::Poll),
        "the close applied the failed terminal while it held the fill: {run:?}"
    );
    assert!(
        closed_in < CONFIG.patience,
        "the close read the failed terminal inside its patience: {closed_in:?}"
    );
    assert!(unpublished(&run, key), "the close published: {run:?}");
    assert!(run.line.contains("\"aborted_fill\": true"), "{run:?}");
    assert!(run.line.contains("\"lifecycle\": \"drained\""), "{run:?}");
    assert!(run.line.contains("\"commands_pending\": 0, "), "{run:?}");
    drop(lock);
    remove(&state);
}

#[test]
fn a_marked_fill_whose_writes_complete_in_the_close_s_polls_is_aborted_and_never_published() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-marked-close-written");
    let device = media(MEDIA);
    let (mut marked, mut published) = (None, Vec::new());
    let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
        let some_key = |soak: &SimSoak<'_, '_>| {
            soak.volume.readiness() == Readiness::Live && soak.published.iter().any(Option::is_some)
        };
        assert!(scene.until(2000, some_key), "premise: a published key");
        let control = scene.soak.device.clone().unwrap();
        let submitted = |soak: &SimSoak<'_, '_>| {
            soak.filling.as_ref().is_some_and(|fill| {
                let progress = fill.fill.progress(&soak.volume);
                progress.submitted_units == progress.len_units
            })
        };
        let mut held = Vec::new();
        for _ in 0..2000 {
            if submitted(&scene.soak) {
                break;
            }
            let before = control.logged();
            scene.step_at_zero_age();
            if scene.soak.filling.is_some() {
                for token in writes_logged_from(&control, before) {
                    control.hold(token);
                    held.push(token);
                }
            }
        }
        assert!(
            submitted(&scene.soak) && !held.is_empty(),
            "premise: a fill whose whole body stands in held writes"
        );
        marked = scene.soak.filling.as_ref().map(|fill| fill.key);
        close_by_an_unavailable_read(scene, lock);
        let paused = |soak: &SimSoak<'_, '_>| soak.filling.as_ref().is_some_and(|fill| fill.paused);
        assert!(paused(&scene.soak), "premise: the pause holds the fill");
        scene.now.set(2 * PERIOD);
        scene.step_at_zero_age();
        assert!(scene.soak.volume.record_window_open(), "premise: renewed");
        assert!(
            paused(&scene.soak),
            "premise: the fill waits for its writes"
        );
        assert_eq!(scene.soak.failure(), None);
        let resident = |n: &u8| {
            let publication = scene.soak.published[usize::from(*n)].as_ref();
            publication.is_some_and(|publication| publication.resident)
        };
        published = (0..CONFIG.keys.get()).filter(resident).collect();
        let last = held.pop().expect("premise: a held write");
        for token in held {
            control.release(token);
        }
        super::AT_ADVANCE
            .with_borrow_mut(|hook| *hook = Some(Box::new(move || control.release(last))));
    })
    .unwrap();
    assert!(
        super::AT_ADVANCE.with_borrow(Option::is_none),
        "premise: the close's first poll released the last write behind its device tick"
    );
    let marked = marked.expect("premise: a marked fill");
    let resident = run.resident.as_ref();
    let resident = resident.expect("premise: the storage admits a reader behind the close");
    assert!(
        unpublished(&run, marked),
        "the close published the paused fill: {run:?}"
    );
    assert_eq!(run.failure, None, "{run:?}");
    assert!(run.line.contains("\"aborted_fill\": true"), "{run:?}");
    assert!(run.line.contains("\"lifecycle\": \"drained\""), "{run:?}");
    assert!(!published.is_empty(), "premise: keys the run published");
    for key in published {
        assert!(
            resident.contains(&key),
            "control: a lookup behind the close finds key {key}: {run:?}"
        );
    }
    drop(lock);
    remove(&state);
}

#[test]
fn an_unmarked_fill_whose_write_failed_on_the_last_turn_s_poll_fails_the_run_at_the_close() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-unmarked-close");
    let device = media(MEDIA);
    let mut key = None;
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        let control = scene.soak.device.clone().unwrap();
        let token = staged_fill(scene).expect("a staged fill's write");
        key = scene.soak.filling.as_ref().map(|fill| fill.key);
        control.hold(token);
        control.fault(token, failed_write(-5));
        control.release(token);
        let failed = |soak: &SimSoak<'_, '_>| {
            let fill = soak.filling.as_ref().expect("premise: the fill stays open");
            assert!(!fill.paused, "premise: no pause marked the fill");
            fill.fill.terminal_failed(&soak.volume)
        };
        assert!(!failed(&scene.soak), "premise: the write is outstanding");
        scene.step();
        assert!(
            failed(&scene.soak),
            "premise: the turn's poll applied the failed terminal"
        );
        assert!(scene.soak.volume.record_window_open(), "premise: open");
        assert_eq!(scene.soak.failure(), None, "premise: no turn read the mark");
    })
    .unwrap();
    let key = key.expect("premise: the fill's key");
    assert_eq!(
        run.failure,
        Some(SoakFailure::Fill {
            key,
            cause: FillCause::Write
        }),
        "{run:?}"
    );
    assert!(
        names_failure(
            &run.line,
            Some(SoakFailure::Fill {
                key,
                cause: FillCause::Write
            })
        ),
        "the lifecycle line names the failed fill's key: {run:?}"
    );
    assert_eq!(
        super::ABORTED.get(),
        aborted(key, true, 0, AbortSite::Entry),
        "the close's entry read the failed terminal an earlier poll applied: {run:?}"
    );
    assert!(unpublished(&run, key), "the close published: {run:?}");
    assert!(run.line.contains("\"aborted_fill\": true"), "{run:?}");
    assert!(run.line.contains("\"lifecycle\": \"drained\""), "{run:?}");
    drop(lock);
    remove(&state);
}

fn an_unmarked_fill_whose_failed_write_the_close_s_first_poll_collects(old: bool) {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch(&format!("reach-unmarked-close-poll-{old}"));
    let device = media(MEDIA);
    let mut key = None;
    let begun = Cell::new(None);
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        assert!(scene.until(400, live));
        let control = scene.soak.device.clone().unwrap();
        let token = staged_fill_of_one_write(scene).expect("a staged fill's write");
        key = scene.soak.filling.as_ref().map(|fill| fill.key);
        control.hold(token);
        control.fault(token, failed_write(-5));
        control.release(token);
        let fill = scene.soak.filling.as_ref().expect("premise: an open fill");
        assert!(!fill.paused, "premise: no pause marked the fill");
        assert!(
            !fill.fill.terminal_failed(&scene.soak.volume)
                && fill.fill.outstanding_commands(&scene.soak.volume) == 1,
            "premise: no poll ahead of the close collected the write's terminal"
        );
        assert!(scene.soak.volume.record_window_open(), "premise: open");
        assert_eq!(scene.soak.failure(), None);
        if old {
            aged(&mut scene.soak);
        }
        begun.set(Some(std::time::Instant::now()));
    })
    .unwrap();
    let closed_in = begun.get().expect("premise: the drive ran").elapsed();
    let key = key.expect("premise: the fill's key");
    assert_eq!(
        run.failure,
        Some(SoakFailure::Fill {
            key,
            cause: FillCause::Write
        }),
        "{run:?}"
    );
    assert!(
        names_failure(
            &run.line,
            Some(SoakFailure::Fill {
                key,
                cause: FillCause::Write
            })
        ),
        "the lifecycle line names the failed fill's key: {run:?}"
    );
    assert_eq!(
        super::ABORTED.get(),
        aborted(key, true, 0, AbortSite::Poll),
        "the close applied the failed terminal while it held the fill: {run:?}"
    );
    assert!(
        closed_in < CONFIG.patience,
        "the close read the failed terminal inside its patience: {closed_in:?}"
    );
    assert!(unpublished(&run, key), "the close published: {run:?}");
    assert!(run.line.contains("\"aborted_fill\": true"), "{run:?}");
    assert!(run.line.contains("\"lifecycle\": \"drained\""), "{run:?}");
    assert!(run.line.contains("\"commands_pending\": 0, "), "{run:?}");
    drop(lock);
    remove(&state);
}

#[test]
fn an_unmarked_fill_whose_write_fails_on_the_close_s_first_poll_fails_the_run_with_its_key() {
    an_unmarked_fill_whose_failed_write_the_close_s_first_poll_collects(false);
}

#[test]
fn an_aged_fill_whose_queued_failure_the_close_s_first_poll_collects_fails_the_run_by_the_terminal()
{
    an_unmarked_fill_whose_failed_write_the_close_s_first_poll_collects(true);
}

fn a_record_basis_close_behind_a_refused_write(site: AbortSite) {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    super::ABORTED.set(None);
    let (state, mut lock) = scratch(&format!("reach-unmarked-close-refused-{site:?}"));
    let device = media(MEDIA);
    let mut open = None;
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let records = Some(&mut *scene.records);
        open = Some(refused_write(&mut scene.soak, records, site));
    })
    .unwrap();
    let (key, ends) = open.expect("premise: the fill's key");
    let withdrawn = Some(SoakFailure::Withdrawn {
        cause: Cause::Planned,
    });
    let closed = (ends, run.write_ends);
    aborted_unfailed((run.failure, withdrawn), &run.line, key, closed, site);
    assert!(unpublished(&run, key), "the run published: {run:?}");
    drop(lock);
    remove(&state);
}

/// When a withdrawal refuses the write's terminal, `progress().failed` is `true` while `terminal_failed()` is
/// `false`, and the close aborts the unmarked fill at entry.
#[test]
fn an_unmarked_fill_whose_terminal_a_withdrawal_refused_is_aborted_at_the_close_and_the_read_back_fails_withdrawn()
 {
    a_record_basis_close_behind_a_refused_write(AbortSite::Entry);
}

/// When a withdrawal stands with the write outstanding, the close's poll applies the refused terminal and aborts
/// the fill.
#[test]
fn a_fill_whose_write_a_withdrawal_refuses_in_the_close_s_poll_is_aborted_there_and_the_read_back_fails_withdrawn()
 {
    a_record_basis_close_behind_a_refused_write(AbortSite::Poll);
}

fn a_report_basis_close_behind_a_refused_write(site: AbortSite) {
    super::ABORTED.set(None);
    let mut open = None;
    let closed = report_basis_closed(|soak, _| {
        let write = refused_write(soak, None, site);
        let held = soak.published.iter().flatten().count();
        open = Some((write, held));
    });
    let ((key, ends), held) = open.expect("premise: the fill's key");
    let line = &closed.line;
    assert_eq!(held, 0, "premise: the run holds no record to read back");
    let withdrawn = Some(SoakFailure::Withdrawn {
        cause: Cause::Planned,
    });
    aborted_unfailed(
        (closed.failure, withdrawn),
        line,
        key,
        (ends, closed.write_ends),
        site,
    );
    let found = closed.lookup(key);
    assert_eq!(found, Err(LookupError::Missing), "key {key}: {line}");
}

#[test]
fn a_report_basis_close_behind_a_withdrawal_fails_withdrawn_with_no_record_to_read_back_and_aborts_the_open_fill()
 {
    a_report_basis_close_behind_a_refused_write(AbortSite::Entry);
}

#[test]
fn a_report_basis_read_back_with_no_record_held_records_the_withdrawal_itself() {
    report_basis(|mut soak, _| {
        refused_write(&mut soak, None, AbortSite::Entry);
        let held = soak.published.iter().flatten().count();
        assert_eq!(held, 0, "premise: the run holds no record to read back");
        assert!(soak.witnesses.served, "premise: the volume served");
        assert_eq!(soak.failure(), None, "premise: no failure recorded yet");
        let _ = soak.read_back();
        let withdrawn = Some(SoakFailure::Withdrawn {
            cause: Cause::Planned,
        });
        assert_eq!(soak.failure(), withdrawn);
    });
}

#[test]
fn a_report_basis_close_whose_poll_applies_a_write_a_withdrawal_refuses_fails_withdrawn_and_aborts_the_fill()
 {
    a_report_basis_close_behind_a_refused_write(AbortSite::Poll);
}

/// The renewal read ends the turn before `advance`, leaving the fill open.
#[test]
fn a_record_basis_turn_behind_a_refused_write_records_the_standing_withdrawal_as_withdrawn() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    super::ABORTED.set(None);
    let (state, mut lock) = scratch("reach-turn-behind-refused");
    let device = media(MEDIA);
    let mut turned = None;
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let records = Some(&mut *scene.records);
        refused_write(&mut scene.soak, records, AbortSite::Entry);
        scene.step_at_zero_age();
        let open = scene.soak.filling.is_some();
        turned = Some((scene.soak.failure(), open, super::ABORTED.get()));
    })
    .unwrap();
    drop(lock);
    remove(&state);
    let withdrawn = Some(SoakFailure::Withdrawn {
        cause: Cause::Planned,
    });
    assert_eq!(
        turned,
        Some((withdrawn, true, None)),
        "(the turn's failure, the fill still open, the abort): {run:?}"
    );
    assert_eq!(run.failure, withdrawn, "the close keeps it: {run:?}");
    assert!(names_failure(&run.line, withdrawn), "{run:?}");
}

/// `advance` ends the fill whose write the withdrawal refused, and the turn records `Withdrawn` with the cause
/// the withdrawal holds.
#[test]
fn a_report_basis_turn_behind_a_refused_write_records_the_withdrawal_through_advance() {
    super::ABORTED.set(None);
    let (turned, failure, line) = report_basis(|mut soak, _| {
        let _ = refused_write(&mut soak, None, AbortSite::Entry);
        step_at_zero_age(&mut soak, None);
        let turned = (soak.failure(), soak.filling.is_some(), super::ABORTED.get());
        let ended = soak.close();
        (turned, ended.failure, lifecycle(&ended.receipt))
    });
    let withdrawn = Some(SoakFailure::Withdrawn {
        cause: Cause::Planned,
    });
    assert_eq!(
        turned,
        (withdrawn, false, None),
        "(the turn's failure, the fill still open, the abort): {line}"
    );
    assert_eq!(failure, withdrawn, "the close keeps it: {line}");
    assert!(names_failure(&line, withdrawn), "{line}");
}

#[test]
fn a_failure_that_stands_on_its_own_keeps_its_name_behind_a_withdrawal_and_stays_the_run_s_first() {
    let (first, second) = report_basis(|mut soak, _| {
        let (key, _) = refused_write(&mut soak, None, AbortSite::Entry);
        assert!(soak.witnesses().served, "premise: the volume served");
        let bytes = SoakFailure::Bytes { key, generation: 0 };
        soak.fail(bytes);
        let first = (soak.failure(), Some(bytes));
        soak.fail(SoakFailure::Read {
            key,
            status: crate::storage::ReadStatus::Quiesced,
        });
        (first, (soak.failure(), Some(bytes)))
    });
    assert_eq!(
        first.0, first.1,
        "bytes that differ stand on their own behind a withdrawal"
    );
    assert_eq!(second.0, second.1, "the first failure stands");
}

#[test]
fn a_run_that_never_served_keeps_a_refused_operation_s_name_behind_a_withdrawal_and_ends_on_the_close_s_lost_authority()
 {
    use crate::storage::gate_fixture::{arena_with, attach_reserving};
    for recorded in [false, true] {
        let (storage, _) = fixture();
        let arena = arena_with(16, 8);
        let standby = crate::storage::ServingAuthority::fixture_standby();
        let (volume, control, _registry) = attach_reserving(&storage, &arena, standby);
        let reader = storage.register().unwrap();
        let mut soak = Soak::new(&storage, volume, reader, CONFIG, Vec::new());
        soak.device = Some(control);
        for _ in 0..16 {
            let _ = soak.step();
        }
        assert_eq!(
            (soak.witnesses().served, soak.failure()),
            (false, None),
            "premise: the authority never served"
        );
        let event = crate::failover::serving::Event::Withdraw(Cause::Planned);
        let _ = soak.volume.authority_event(event);
        assert_eq!(
            soak.volume.authority_withdrawal(),
            Some(Cause::Planned),
            "premise: the authority holds a withdrawal"
        );
        let refused = SoakFailure::Read {
            key: 2,
            status: crate::storage::ReadStatus::Quiesced,
        };
        if recorded {
            soak.fail(refused);
            assert_eq!(soak.failure(), Some(refused));
        }
        let ended = soak.close();
        let lost = SoakFailure::Metadata {
            outcome: MetadataOutcome::Unfenced(crate::storage::GateRefusal::AuthorityLost),
        };
        assert_eq!(
            (ended.failure, ended.replaced),
            (Some(lost), recorded.then_some(refused)),
            "recorded={recorded}: the close's refusal at the gate is the run's with and without a recorded \
             failure that a volume that never served explains"
        );
    }
}

/// `AGE_FILL` supplies the open fill's age for the turn. `advance` records `SoakFailure::Fill` when the fill's age
/// exceeds `patience`.
#[test]
fn a_turn_s_advance_fails_a_fill_aged_past_patience_and_keeps_a_fill_aged_inside_it() {
    let (key, inside, past, failure, line) = report_basis(|mut soak, control| {
        let (key, token) = staged_write(&mut soak, control, None);
        control.hold(token);
        let patience = soak.config.patience;
        let turn = |soak: &mut SimSoak<'_, '_>, age| {
            super::AGE_FILL.set(Some(age));
            let _ = soak.step_with(None);
            super::AGE_FILL.set(None);
            (soak.failure(), soak.filling.is_some())
        };
        let inside = turn(&mut soak, patience / 2);
        let past = turn(&mut soak, 2 * patience);
        control.release(token);
        let ended = soak.close();
        (key, inside, past, ended.failure, lifecycle(&ended.receipt))
    });
    let fill = Some(SoakFailure::Fill {
        key,
        cause: FillCause::Overdue,
    });
    assert_eq!(
        inside,
        (None, true),
        "(the turn's failure, the fill still open) at half the patience: {line}"
    );
    assert_eq!(
        past,
        (fill, false),
        "(the turn's failure, the fill still open) at twice the patience: {line}"
    );
    assert_eq!(failure, fill, "the close keeps it: {line}");
    assert!(names_failure(&line, fill), "{line}");
}

/// `apply_write` stores the serving token's refusal on the write set, so `progress().failed` stays `true` while the
/// renewed window admits the set's token again.
#[test]
fn a_write_set_whose_completed_write_the_token_refused_reads_failed_once_the_token_admits_again() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch("reach-write-set-latch");
    let device = media(MEDIA);
    run_over(&mut lock, &device, WINDOW, |scene, _| {
        open_write(&mut scene.soak, Some(&mut *scene.records));
        let soak = &mut scene.soak;
        let control = soak.device.clone().unwrap();
        let token = soak.volume.serving_token();
        let admits = |soak: &SimSoak<'_, '_>| {
            let fill = crate::failover::serving::Operation::Fill;
            soak.volume.admit_authority_at_sample(fill, token).is_ok()
        };
        let (failed, done) = write_ends(soak);
        scene.now.set(WINDOW);
        for _ in 0..8 {
            control.tick(64);
            let now = soak.now();
            soak.volume.poll_storage(now, &mut soak.events);
        }
        assert!(!admits(soak), "premise: the token is refused");
        let ends = write_ends(soak);
        assert_eq!(ends, (failed + 1, done), "premise: one refused write");
        let read = super::open::read_step(&mut soak.volume, scene.records);
        assert_eq!(read, Ok(super::open::Step::Renewed), "premise: renewed");
        assert_eq!(soak.volume.serving_token(), token, "premise: one token");
        assert!(admits(soak), "premise: the token admits fills again");
        let fill = &soak.filling.as_ref().expect("the set's fill is open").fill;
        let progress = fill.progress(&soak.volume);
        assert!(progress.failed, "the set's latch: {progress:?}");
        assert_eq!(progress.outstanding_commands, 0, "{progress:?}");
        assert!(!fill.terminal_failed(&soak.volume), "no device failure");
    })
    .unwrap();
    drop(lock);
    remove(&state);
}

const UNRENEWED: Option<SoakFailure> = Some(SoakFailure::Unrenewed {
    reads: 0,
    store: None,
});

#[test]
fn a_record_window_that_closes_inside_the_close_s_read_back_fails_the_run_unrenewed_and_aborts_the_open_fill()
 {
    let (run, key, ends) = closed_at_the_close_s_reading("reach-close-in-close", 2);
    let site = AbortSite::Poll;
    let closed = (ends, run.write_ends);
    aborted_unfailed((run.failure, UNRENEWED), &run.line, key, closed, site);
    assert!(unpublished(&run, key), "the run published: {run:?}");
    assert!(run.line.contains("\"closures\": 1}"), "{run:?}");
}

/// At entry, the close checks the record window on its first serving-clock reading.
#[test]
fn a_record_window_that_closes_at_the_close_s_first_clock_reading_fails_the_run_unrenewed_and_counts_the_write_failed()
 {
    let (run, key, (failed, done)) = closed_at_the_close_s_reading("reach-close-at-entry", 1);
    let unrenewed = UNRENEWED;
    assert_eq!(run.failure, unrenewed, "{run:?}");
    assert!(names_failure(&run.line, unrenewed), "{run:?}");
    assert_eq!(
        run.write_ends,
        (failed + 1, done),
        "the closed window refused the write: {run:?}"
    );
    assert_eq!(
        super::ABORTED.get(),
        aborted(key, false, 0, AbortSite::Poll),
        "a poll's pause step ended the fill with no write outstanding: {run:?}"
    );
    assert!(unpublished(&run, key), "the run published: {run:?}");
    assert!(run.line.contains("\"aborted_fill\": true"), "{run:?}");
    assert!(run.line.contains("\"lifecycle\": \"drained\""), "{run:?}");
    assert!(run.line.contains("\"closures\": 1}"), "{run:?}");
}

/// In this fixture the close reads the serving clock 19 times: its 18th reading is the read-back's sample where
/// it owes nothing, and its 19th is the one reading behind the read-back's return.
#[test]
fn a_record_window_that_closes_behind_the_write_s_terminal_counts_the_write_written_and_fails_the_run_only_ahead_of_the_read_back_s_end()
 {
    let readings = [(7, UNRENEWED, 1), (18, UNRENEWED, 0), (19, None, 0)];
    for (reading, failure, closures) in readings {
        let name = format!("reach-close-behind-write-{reading}");
        let (run, key, (failed, done)) = closed_at_the_close_s_reading(&name, reading);
        assert_eq!(run.failure, failure, "reading {reading}: {run:?}");
        assert!(names_failure(&run.line, failure), "{run:?}");
        assert_eq!(
            run.write_ends,
            (failed, done + 1),
            "reading {reading}: the write completed ahead of the closure: {run:?}"
        );
        assert_eq!(
            super::ABORTED.get(),
            aborted(key, false, 0, AbortSite::Poll),
            "a poll's pause step ended the fill with no write outstanding: {run:?}"
        );
        assert!(unpublished(&run, key), "the run published: {run:?}");
        assert!(run.line.contains("\"aborted_fill\": true"), "{run:?}");
        assert!(run.line.contains("\"lifecycle\": \"drained\""), "{run:?}");
        assert!(
            run.line.contains(&format!("\"closures\": {closures}}}")),
            "reading {reading}: the last line counts {closures} closures, one that the read-back's polls \
             observed and none else: {run:?}"
        );
    }
}

/// The close needs a published key for read-back. The helper stages a fill of one outstanding write on the record
/// basis, arms `STEP_AT` to close the record window at the close's `reading`th serving-clock reading, and runs the
/// close. It returns the run, the fill's key and the write ends read ahead of the close.
fn closed_at_the_close_s_reading(name: &str, reading: u32) -> (Run, u8, (u64, u64)) {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    super::ABORTED.set(None);
    let (state, mut lock) = scratch(name);
    let device = media(MEDIA);
    let mut open = None;
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let published = scene.until(400, |soak| soak.published.iter().any(Option::is_some));
        assert!(
            published,
            "premise: the close's read-back has a key to read"
        );
        let key = open_write(&mut scene.soak, Some(&mut *scene.records));
        open = Some((key, write_ends(&scene.soak)));
        STEP_AT.set(Some((reading, WINDOW)));
    })
    .unwrap();
    let stepped = STEP_AT.take();
    drop(lock);
    remove(&state);
    assert_eq!(stepped, None, "premise: the clock stepped");
    let (key, ends) = open.expect("premise: the fill's key");
    (run, key, ends)
}

/// `open_write` searches at most `CONFIG.keys.get()` staged fills for one with exactly one outstanding command. It
/// steps a fill staged with more commands to its end before it stages the next.
fn open_write(soak: &mut SimSoak<'_, '_>, mut records: Option<&mut Renewal<'_>>) -> u8 {
    let control = soak.device.clone().unwrap();
    for _ in 0..CONFIG.keys.get() {
        staged_write(soak, &control, records.as_deref_mut());
        let fill = soak.filling.as_ref().expect("premise: an open fill");
        if fill.fill.outstanding_commands(&soak.volume) == 1 {
            break;
        }
        let ended = (0..400).any(|_| {
            step_at_zero_age(soak, records.as_deref_mut());
            soak.filling.is_none()
        });
        assert!(ended, "premise: the fill of several writes ends");
    }
    let record = soak.volume.window_basis() == Some(crate::storage::Basis::Record);
    assert_eq!(record, records.is_some(), "premise: the fixture's basis");
    let fill = soak.filling.as_ref().expect("premise: an open fill");
    let outstanding = fill.fill.outstanding_commands(&soak.volume);
    assert!(!fill.paused && outstanding == 1, "premise: one write");
    fill.key
}

fn write_ends(soak: &SimSoak<'_, '_>) -> (u64, u64) {
    let report = soak.volume.report();
    (report.writes_failed, report.writes_done)
}

fn refused_write(
    soak: &mut SimSoak<'_, '_>,
    records: Option<&mut Renewal<'_>>,
    site: AbortSite,
) -> (u8, (u64, u64)) {
    let control = soak.device.clone().unwrap();
    let key = open_write(soak, records);
    let event = crate::failover::serving::Event::Withdraw(Cause::Planned);
    let _ = soak.volume.authority_event(event);
    let withdrawn = soak.volume.authority_withdrawal().is_some();
    assert!(withdrawn, "premise: withdrawn");
    let applied = site == AbortSite::Entry;
    if applied {
        let (failed, done) = write_ends(soak);
        // These volume polls model the remainder of the withdrawal's soak poll after `advance`.
        for _ in 0..8 {
            control.tick(64);
            let now = soak.now();
            soak.volume.poll_storage(now, &mut soak.events);
        }
        let ends = write_ends(soak);
        assert_eq!(ends, (failed + 1, done), "premise: one refused write");
    }
    assert!(
        !soak.paused(),
        "premise: a withdrawn authority pauses no poll"
    );
    let fill = soak.filling.as_ref().expect("premise: the fill stays open");
    assert!(!fill.paused, "premise: no pause marked the fill");
    let outstanding = fill.fill.outstanding_commands(&soak.volume);
    assert!(
        fill.fill.progress(&soak.volume).failed
            && !fill.fill.terminal_failed(&soak.volume)
            && outstanding == u32::from(!applied),
        "premise: the authority refuses the write and the device failed none"
    );
    assert_eq!(soak.failure(), None, "premise: no turn read the terminal");
    (key, write_ends(soak))
}

fn aborted_unfailed(
    (failure, expected): (Option<SoakFailure>, Option<SoakFailure>),
    line: &str,
    key: u8,
    ((failed, done), closed): ((u64, u64), (u64, u64)),
    site: AbortSite,
) {
    assert_eq!(failure, expected, "{line}");
    assert!(names_failure(line, expected), "{line}");
    assert_eq!(
        super::ABORTED.get(),
        aborted(key, false, 0, site),
        "the fill's abort, with no device failure and no write outstanding: {line}"
    );
    let refused = u64::from(site == AbortSite::Poll);
    let ends = (failed + refused, done);
    assert_eq!(closed, ends, "the close's write ends: {line}");
    assert!(line.contains("\"aborted_fill\": true"), "{line}");
    assert!(line.contains("\"lifecycle\": \"drained\""), "{line}");
}

fn leave_the_close_one_held_write(soak: &mut SimSoak<'_, '_>) {
    for n in 0..CONFIG.keys.get() {
        soak.invalidate(n).expect("premise: an invalidation");
    }
    let published = soak.published.iter().flatten().count();
    let fill = soak.filling.as_ref().expect("premise: an open fill");
    let outstanding = fill.fill.outstanding_commands(&soak.volume);
    assert_eq!(
        (published, soak.reads.len(), outstanding, soak.failure()),
        (0, 0, 1, None),
        "premise: (the keys to read back, the live reads, the fill's outstanding commands, the failure) ahead \
         of the close"
    );
}

#[test]
fn a_fill_whose_write_is_outstanding_at_the_close_s_bound_fails_the_run_and_leaves_its_command_pending()
 {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    for marked in [false, true] {
        super::ABORTED.set(None);
        let (state, mut lock) = scratch(&format!("reach-close-pending-{marked}"));
        let device = media(MEDIA);
        let mut key = None;
        let run = run_over(&mut lock, &device, WINDOW, |scene, lock| {
            let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
            assert!(scene.until(400, live));
            let control = scene.soak.device.clone().unwrap();
            let token = staged_fill_of_one_write(scene).expect("a staged fill's write");
            key = scene.soak.filling.as_ref().map(|fill| fill.key);
            control.hold(token);
            if marked {
                close_by_an_unavailable_read(scene, lock);
                scene.now.set(2 * PERIOD);
                scene.step_at_zero_age();
                assert!(scene.soak.volume.record_window_open(), "premise: renewed");
            }
            let fill = scene.soak.filling.as_ref().expect("premise: an open fill");
            assert_eq!(fill.paused, marked, "premise: the fill's mark");
            assert!(
                !fill.fill.terminal_failed(&scene.soak.volume)
                    && fill.fill.outstanding_commands(&scene.soak.volume) == 1,
                "premise: the held write has no terminal"
            );
            assert_eq!(scene.soak.failure(), None);
            leave_the_close_one_held_write(&mut scene.soak);
            scene.soak.config.patience = std::time::Duration::from_millis(20);
        })
        .unwrap();
        let key = key.expect("premise: the fill's key");
        let fill = Some(SoakFailure::Fill {
            key,
            cause: FillCause::Overdue,
        });
        assert_eq!(run.failure, fill, "marked={marked}: {run:?}");
        assert!(names_failure(&run.line, fill), "marked={marked}: {run:?}");
        assert_eq!(
            super::ABORTED.get(),
            aborted(key, false, 1, AbortSite::FinalTake),
            "marked={marked}: the close's final take ended the fill with its write outstanding"
        );
        assert!(
            run.line.contains("\"lifecycle\": \"retained\"")
                && run.line.contains("\"commands_pending\": 1, "),
            "marked={marked}: the receipt counts the write the device still owes: {run:?}"
        );
        assert!(run.line.contains("\"aborted_fill\": true"), "{run:?}");
        assert!(
            unpublished(&run, key),
            "marked={marked}: the close published: {run:?}"
        );
        drop(lock);
        remove(&state);
    }
}

enum History {
    FailedBeforeTheClose,
    FailedInTheClose,
    Pending,
}

struct Closed {
    failure: Option<SoakFailure>,
    line: String,
    closed_in: std::time::Duration,
    lookups: Option<Vec<Result<(), LookupError>>>,
    write_ends: (u64, u64),
}

impl Closed {
    fn lookup(&self, key: u8) -> Result<(), LookupError> {
        let lookups = self.lookups.as_ref();
        lookups.expect("premise: the storage admits a reader behind the close")[usize::from(key)]
    }
}

fn report_basis<T>(
    drive: impl FnOnce(SimSoak<'_, '_>, &crate::storage::device::sim::SimControl) -> T,
) -> T {
    let (storage, arena) = fixture();
    let (disk, control) = sim_attached(config_for(7), media(MEDIA), facts(BUFFER));
    let volume = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture(),
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, CONFIG, Vec::new());
    soak.device = Some(control.clone());
    drive(soak, &control)
}

fn report_basis_closed(
    drive: impl FnOnce(&mut SimSoak<'_, '_>, &crate::storage::device::sim::SimControl),
) -> Closed {
    report_basis(|mut soak, control| {
        drive(&mut soak, control);
        assert_eq!(
            soak.volume.window_basis(),
            Some(crate::storage::Basis::Report)
        );
        assert_eq!(soak.failure(), None, "premise: no turn failed the run");
        let storage = soak.storage;
        let begun = std::time::Instant::now();
        let ended = soak.close();
        let closed_in = begun.elapsed();
        let (super::Closed::Drained(volume) | super::Closed::Retained(volume)) = &ended.closed;
        let report = volume.report();
        let lookups = storage.register().ok().map(|mut reader| {
            let lookup = |n| {
                let found = reader.lookup(&super::key(n), super::TRIES, &mut super::budget());
                found.map(drop)
            };
            (0..CONFIG.keys.get()).map(lookup).collect()
        });
        Closed {
            failure: ended.failure,
            line: lifecycle(&ended.receipt),
            closed_in,
            lookups,
            write_ends: (report.writes_failed, report.writes_done),
        }
    })
}

/// `staged_write` returns the open fill's key and the first write token added during the turn. Callers pass the
/// token to `control.hold` to keep that write pending.
fn staged_write(
    soak: &mut SimSoak<'_, '_>,
    control: &crate::storage::device::sim::SimControl,
    mut records: Option<&mut Renewal<'_>>,
) -> (u8, crate::storage::device::CommandToken) {
    for _ in 0..400 {
        let before = control.logged();
        step_at_zero_age(soak, records.as_deref_mut());
        if soak.filling.is_some()
            && let Some(&staged) = writes_logged_from(control, before).first()
        {
            let fill = soak.filling.as_ref().expect("premise: an open fill");
            assert!(!fill.paused, "premise: no pause marked the fill");
            return (fill.key, staged);
        }
    }
    panic!("premise: a staged fill's write");
}

fn aged(soak: &mut SimSoak<'_, '_>) {
    let twice = i128::try_from(2 * soak.config.patience.as_micros()).unwrap();
    let now = i128::from(soak.now());
    let fill = soak.filling.as_mut().expect("premise: an open fill");
    fill.begun = now - twice;
    let begun = fill.begun;
    assert!(
        soak.age(begun) > soak.config.patience.as_micros(),
        "premise: the fill is older than the patience"
    );
}

fn a_report_basis_close_with_an_open_fill(history: History, old: bool) {
    use History::{FailedBeforeTheClose, FailedInTheClose, Pending};
    let mut key = None;
    let closed = report_basis_closed(|soak, control| {
        let (open, token) = staged_write(soak, control, None);
        control.hold(token);
        key = Some(open);
        let collected = |soak: &SimSoak<'_, '_>| {
            let fill = soak.filling.as_ref().expect("premise: the fill stays open");
            fill.fill.terminal_failed(&soak.volume)
        };
        match history {
            FailedBeforeTheClose => {
                control.fault(token, failed_write(-5));
                control.release(token);
                soak.poll();
                assert!(
                    collected(soak),
                    "premise: a poll ahead of the close applied the failed terminal"
                );
            }
            FailedInTheClose => {
                control.fault(token, failed_write(-5));
                control.release(token);
                assert!(
                    !collected(soak),
                    "premise: no poll ahead of the close collected the terminal"
                );
            }
            Pending => {
                assert!(!collected(soak), "premise: the held write has no terminal");
                leave_the_close_one_held_write(soak);
                soak.config.patience = std::time::Duration::from_millis(20);
            }
        }
        if old {
            aged(soak);
        }
    });
    let key = key.expect("premise: the fill's key");
    let (ending, pending, ended, cause) = match history {
        FailedBeforeTheClose => (
            "drained",
            0,
            aborted(key, true, 0, AbortSite::Entry),
            FillCause::Write,
        ),
        FailedInTheClose => (
            "drained",
            0,
            aborted(key, true, 0, AbortSite::Poll),
            FillCause::Write,
        ),
        Pending => (
            "retained",
            1,
            aborted(key, false, 1, AbortSite::FinalTake),
            FillCause::Overdue,
        ),
    };
    let line = &closed.line;
    let fill = Some(SoakFailure::Fill { key, cause });
    assert_eq!(closed.failure, fill, "{line}");
    assert!(names_failure(line, fill), "{line}");
    assert_eq!(
        super::ABORTED.get(),
        ended,
        "where the close ended the fill, with which terminal applied and how many writes outstanding: {line}"
    );
    assert!(
        closed.closed_in < CONFIG.patience,
        "the close read the write inside its patience: {:?}",
        closed.closed_in
    );
    assert!(line.contains("\"aborted_fill\": true"), "{line}");
    assert!(
        line.contains(&format!("\"lifecycle\": \"{ending}\""))
            && line.contains(&format!("\"commands_pending\": {pending}, ")),
        "the receipt tells a write the device failed from one it still owes: {line}"
    );
    assert_eq!(
        closed.lookup(key),
        Err(LookupError::Missing),
        "the close published key {key}: {line}"
    );
}

#[test]
fn a_report_basis_close_fails_the_run_fill_for_a_write_whose_failure_an_earlier_poll_applied() {
    a_report_basis_close_with_an_open_fill(History::FailedBeforeTheClose, false);
}

#[test]
fn a_report_basis_close_fails_the_run_fill_for_a_write_that_fails_on_its_first_poll() {
    a_report_basis_close_with_an_open_fill(History::FailedInTheClose, false);
}

#[test]
fn a_report_basis_close_fails_an_aged_fill_by_the_queued_failure_its_first_poll_collects() {
    a_report_basis_close_with_an_open_fill(History::FailedInTheClose, true);
}

#[test]
fn a_report_basis_close_fails_the_run_fill_for_a_write_outstanding_at_its_bound() {
    a_report_basis_close_with_an_open_fill(History::Pending, false);
}

fn whole_fill_held(
    soak: &mut SimSoak<'_, '_>,
    mut records: Option<&mut Renewal<'_>>,
) -> (u8, Vec<crate::storage::device::CommandToken>) {
    let control = soak.device.clone().unwrap();
    let submitted = |soak: &SimSoak<'_, '_>| {
        soak.filling.as_ref().is_some_and(|fill| {
            let progress = fill.fill.progress(&soak.volume);
            progress.submitted_units == progress.len_units
        })
    };
    let mut held = Vec::new();
    for _ in 0..2000 {
        if submitted(soak) {
            break;
        }
        let before = control.logged();
        step_at_zero_age(soak, records.as_deref_mut());
        if soak.filling.is_some() {
            for token in writes_logged_from(&control, before) {
                control.hold(token);
                held.push(token);
            }
        }
    }
    assert!(
        submitted(soak) && !held.is_empty(),
        "premise: a fill whose whole body stands in held writes"
    );
    let fill = soak.filling.as_ref().expect("premise: an open fill");
    assert!(!fill.paused, "premise: no pause marked the fill");
    (fill.key, held)
}

fn resident_keys(soak: &SimSoak<'_, '_>) -> Vec<u8> {
    let resident = |n: &u8| {
        let publication = soak.published[usize::from(*n)].as_ref();
        publication.is_some_and(|publication| publication.resident)
    };
    (0..CONFIG.keys.get()).filter(resident).collect()
}

fn an_unmarked_fill_whose_writes_the_close_s_first_poll_collects(old: bool) {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock) = scratch(&format!("reach-unmarked-close-written-{old}"));
    let device = media(MEDIA);
    let (mut key, mut published) = (None, Vec::new());
    let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
        let some_key = |soak: &SimSoak<'_, '_>| {
            soak.volume.readiness() == Readiness::Live && soak.published.iter().any(Option::is_some)
        };
        assert!(scene.until(2000, some_key), "premise: a published key");
        let (open, held) = whole_fill_held(&mut scene.soak, Some(&mut *scene.records));
        key = Some(open);
        published = resident_keys(&scene.soak);
        let control = scene.soak.device.clone().unwrap();
        for token in held {
            control.release(token);
        }
        assert!(scene.soak.volume.record_window_open(), "premise: open");
        assert_eq!(scene.soak.failure(), None);
        if old {
            aged(&mut scene.soak);
        }
    })
    .unwrap();
    let key = key.expect("premise: the open fill's key");
    let resident = run.resident.as_ref().expect("premise: a reader");
    assert_eq!(run.failure, None, "{run:?}");
    assert!(names_failure(&run.line, None), "{run:?}");
    assert!(unpublished(&run, key), "the close published: {run:?}");
    assert_eq!(
        super::ABORTED.get(),
        aborted(key, false, 0, AbortSite::Poll),
        "a poll's pause step ended the fill with every write's terminal applied: {run:?}"
    );
    assert!(run.line.contains("\"aborted_fill\": true"), "{run:?}");
    assert!(run.line.contains("\"lifecycle\": \"drained\""), "{run:?}");
    assert!(!published.is_empty(), "premise: keys the run published");
    for key in published {
        assert!(
            resident.contains(&key),
            "control: a lookup behind the close finds key {key}: {run:?}"
        );
    }
    drop(lock);
    remove(&state);
}

#[test]
fn an_unmarked_fill_whose_writes_complete_on_the_close_s_first_poll_is_aborted_and_never_published()
{
    an_unmarked_fill_whose_writes_the_close_s_first_poll_collects(false);
}

#[test]
fn an_aged_fill_whose_queued_successes_the_close_s_first_poll_collects_ends_with_no_failure() {
    an_unmarked_fill_whose_writes_the_close_s_first_poll_collects(true);
}

fn a_report_basis_close_whose_first_poll_collects_an_open_fill_s_successes(old: bool) {
    let (mut key, mut published) = (None, Vec::new());
    let closed = report_basis_closed(|soak, control| {
        for _ in 0..2000 {
            if soak.published.iter().any(Option::is_some) {
                break;
            }
            let _ = soak.step();
        }
        let (open, held) = whole_fill_held(soak, None);
        key = Some(open);
        published = resident_keys(soak);
        for token in held {
            control.release(token);
        }
        if old {
            aged(soak);
        }
    });
    let key = key.expect("premise: the open fill's key");
    let line = &closed.line;
    assert_eq!(closed.failure, None, "{line}");
    assert!(names_failure(line, None), "{line}");
    assert_eq!(
        closed.lookup(key),
        Err(LookupError::Missing),
        "the close published key {key}: {line}"
    );
    assert_eq!(
        super::ABORTED.get(),
        aborted(key, false, 0, AbortSite::Poll),
        "a poll's pause step ended the fill with every write's terminal applied: {line}"
    );
    assert!(line.contains("\"aborted_fill\": true"), "{line}");
    assert!(line.contains("\"lifecycle\": \"drained\""), "{line}");
    assert!(!published.is_empty(), "premise: keys the run published");
    for key in published {
        assert_eq!(
            closed.lookup(key),
            Ok(()),
            "control: a lookup behind the close finds key {key}"
        );
    }
}

#[test]
fn a_report_basis_close_aborts_an_open_fill_whose_writes_complete_on_its_first_poll_unpublished() {
    a_report_basis_close_whose_first_poll_collects_an_open_fill_s_successes(false);
}

#[test]
fn a_report_basis_close_ends_an_aged_fill_whose_queued_successes_it_collects_with_no_failure() {
    a_report_basis_close_whose_first_poll_collects_an_open_fill_s_successes(true);
}

fn at_the_next_two_advances(
    mut first: impl FnMut() + 'static,
    mut second: impl FnMut() + 'static,
) -> Rc<Cell<u32>> {
    let ran = Rc::new(Cell::new(0));
    let (earlier, later) = (Rc::clone(&ran), Rc::clone(&ran));
    let mut second: Option<Box<dyn FnMut()>> = Some(Box::new(move || {
        second();
        later.set(later.get() + 1);
    }));
    super::AT_ADVANCE.set(Some(Box::new(move || {
        first();
        earlier.set(earlier.get() + 1);
        super::AT_ADVANCE.set(second.take());
    })));
    ran
}

fn budget_ending_between_two_close_polls(
    soak: &mut SimSoak<'_, '_>,
    token: crate::storage::device::CommandToken,
) -> Rc<Cell<u32>> {
    let control = soak.device.clone().unwrap();
    let age = 2 * soak.config.patience;
    super::IN_BUDGET.take();
    at_the_next_two_advances(
        move || control.release(token),
        move || super::AGE_FILL.set(Some(age)),
    )
}

#[test]
fn a_fill_whose_budget_ends_between_two_close_polls_is_judged_by_the_terminal_the_later_poll_collects()
 {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    for failing in [false, true] {
        super::ABORTED.set(None);
        let (state, mut lock) = scratch(&format!("reach-close-budget-{failing}"));
        let device = media(MEDIA);
        let (mut key, mut ran) = (None, None);
        let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
            let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
            assert!(scene.until(400, live));
            let control = scene.soak.device.clone().unwrap();
            let token = staged_fill(scene).expect("a staged fill's write");
            key = scene.soak.filling.as_ref().map(|fill| fill.key);
            control.hold(token);
            if failing {
                control.fault(token, failed_write(-5));
            }
            assert_eq!(scene.soak.failure(), None);
            ran = Some(budget_ending_between_two_close_polls(
                &mut scene.soak,
                token,
            ));
        })
        .unwrap();
        assert_eq!(
            ran.map(|ran| ran.get()),
            Some(2),
            "premise: the close held the fill at the second poll, whose tick delivers the terminal"
        );
        let key = key.expect("premise: the fill's key");
        let expected = failing.then_some(SoakFailure::Fill {
            key,
            cause: FillCause::Write,
        });
        assert_eq!(run.failure, expected, "failing={failing}: {run:?}");
        assert!(names_failure(&run.line, expected), "{run:?}");
        assert_eq!(
            super::ABORTED.get(),
            aborted(key, failing, 0, AbortSite::Poll),
            "failing={failing}: the close ended the fill by its terminal"
        );
        assert_eq!(
            super::IN_BUDGET.take(),
            [true, true, true, false, false],
            "the fill stands inside its budget at the entry and at the first poll's pause steps, and past it at the second poll's"
        );
        assert!(unpublished(&run, key), "the close published: {run:?}");
        assert!(run.line.contains("\"lifecycle\": \"drained\""), "{run:?}");
        assert!(run.line.contains("\"commands_pending\": 0, "), "{run:?}");
        drop(lock);
        remove(&state);
    }
}

#[test]
fn a_report_basis_close_judges_a_fill_whose_budget_ends_between_two_polls_by_the_later_poll_s_terminal()
 {
    for failing in [false, true] {
        super::ABORTED.set(None);
        let (mut key, mut ran) = (None, None);
        let closed = report_basis_closed(|soak, control| {
            let (open, token) = staged_write(soak, control, None);
            control.hold(token);
            key = Some(open);
            if failing {
                control.fault(token, failed_write(-5));
            }
            ran = Some(budget_ending_between_two_close_polls(soak, token));
        });
        assert_eq!(
            ran.map(|ran| ran.get()),
            Some(2),
            "premise: the close held the fill at the second poll, whose tick delivers the terminal"
        );
        let key = key.expect("premise: the fill's key");
        let line = &closed.line;
        let expected = failing.then_some(SoakFailure::Fill {
            key,
            cause: FillCause::Write,
        });
        assert_eq!(closed.failure, expected, "failing={failing}: {line}");
        assert!(names_failure(line, expected), "{line}");
        assert_eq!(
            super::ABORTED.get(),
            aborted(key, failing, 0, AbortSite::Poll),
            "failing={failing}: the close ended the fill by its terminal"
        );
        assert_eq!(
            super::IN_BUDGET.take(),
            [true, true, true, false, false],
            "the fill stands inside its budget at the entry and at the first poll's pause steps, and past it at the second poll's"
        );
        assert_eq!(closed.lookup(key), Err(LookupError::Missing), "{line}");
        assert!(line.contains("\"lifecycle\": \"drained\""), "{line}");
        assert!(line.contains("\"commands_pending\": 0, "), "{line}");
    }
}

const NO_CLOCK: SoakFailure = SoakFailure::Maintenance {
    contended: 0,
    clock_unavailable: true,
};

#[test]
fn a_failed_terminal_applied_ahead_of_the_close_stands_ahead_of_a_failure_its_first_poll_raises() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    for latched in [true, false] {
        super::ABORTED.set(None);
        let (state, mut lock) = scratch(&format!("reach-close-entry-{latched}"));
        let device = media(MEDIA);
        let mut key = None;
        let run = run_over(&mut lock, &device, WINDOW, |scene, _| {
            let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
            assert!(scene.until(400, live));
            let control = scene.soak.device.clone().unwrap();
            let token = staged_fill(scene).expect("a staged fill's write");
            key = scene.soak.filling.as_ref().map(|fill| fill.key);
            control.hold(token);
            if latched {
                control.fault(token, failed_write(-5));
                control.release(token);
                scene.step();
            } else {
                control.release(token);
            }
            let fill = scene.soak.filling.as_ref().expect("premise: an open fill");
            assert_eq!(
                fill.fill.terminal_failed(&scene.soak.volume),
                latched,
                "premise: a poll ahead of the close applied the failed terminal"
            );
            assert!(scene.soak.volume.record_window_open(), "premise: open");
            assert_eq!(scene.soak.failure(), None, "premise: no turn read the mark");
            crate::storage::owner_fixture::set_clock(scene.soak.storage, &[None]);
        })
        .unwrap();
        let key = key.expect("premise: the fill's key");
        let expected = match latched {
            true => SoakFailure::Fill {
                key,
                cause: FillCause::Write,
            },
            false => NO_CLOCK,
        };
        assert_eq!(run.failure, Some(expected), "latched={latched}: {run:?}");
        assert!(names_failure(&run.line, Some(expected)), "{run:?}");
        let ended = match latched {
            true => aborted(key, true, 0, AbortSite::Entry),
            false => aborted(key, false, 0, AbortSite::Poll),
        };
        assert_eq!(super::ABORTED.get(), ended, "latched={latched}: {run:?}");
        drop(lock);
        remove(&state);
    }
}

#[test]
fn a_report_basis_close_records_a_failed_terminal_applied_ahead_of_it_ahead_of_its_first_poll_s_failure()
 {
    for latched in [true, false] {
        super::ABORTED.set(None);
        let mut key = None;
        let closed = report_basis_closed(|soak, control| {
            let (open, token) = staged_write(soak, control, None);
            control.hold(token);
            key = Some(open);
            if latched {
                control.fault(token, failed_write(-5));
                control.release(token);
                soak.poll();
            } else {
                control.release(token);
            }
            let fill = soak.filling.as_ref().expect("premise: an open fill");
            assert_eq!(
                fill.fill.terminal_failed(&soak.volume),
                latched,
                "premise: a poll ahead of the close applied the failed terminal"
            );
            crate::storage::owner_fixture::set_clock(soak.storage, &[None]);
        });
        let key = key.expect("premise: the fill's key");
        let line = &closed.line;
        let expected = match latched {
            true => SoakFailure::Fill {
                key,
                cause: FillCause::Write,
            },
            false => NO_CLOCK,
        };
        assert_eq!(closed.failure, Some(expected), "latched={latched}: {line}");
        assert!(names_failure(line, Some(expected)), "{line}");
        let ended = match latched {
            true => aborted(key, true, 0, AbortSite::Entry),
            false => aborted(key, false, 0, AbortSite::Poll),
        };
        assert_eq!(super::ABORTED.get(), ended, "latched={latched}: {line}");
    }
}

#[test]
fn a_report_basis_run_whose_last_reset_terminal_the_close_s_first_poll_collects_ends_never_serving()
{
    enum End {
        Turns,
        Twin,
        Close,
    }
    let run = |turns: Option<usize>, end: End| {
        let (storage, arena) = fixture();
        let (disk, control) = sim_attached(config_for(7), media(MEDIA), facts(BUFFER));
        let volume = Volume::attach(
            &storage,
            &arena,
            disk,
            crate::storage::portable::scripted::ScriptedClock::trusted(),
            crate::storage::ServingAuthority::fixture(),
            DEPTH,
            TICK,
            &mut EngineBudget::new(1 << 24),
        )
        .map_err(|(error, _)| error)
        .expect("attach");
        let reader = storage.register().unwrap();
        let mut soak = Soak::new(&storage, volume, reader, CONFIG, Vec::new());
        soak.device = Some(control.clone());
        let live = |soak: &SimSoak<'_, '_>| soak.volume.readiness() == Readiness::Live;
        let mut taken = 0;
        while !live(&soak) && turns.is_none_or(|turns| taken + 1 < turns) {
            assert!(taken < 400, "premise: the run reaches Live");
            let _ = soak.step();
            taken += 1;
        }
        if matches!(end, End::Turns) {
            drop(soak.close());
            return (taken, 0, 0, None, String::new());
        }
        let last = *write_tokens(&control).last().expect("a RESET write");
        control.hold(last);
        let _ = soak.step();
        assert!(
            !live(&soak) && !soak.witnesses().served,
            "premise: the last timed turn ends short of Live"
        );
        assert!(soak.reads.is_empty() && soak.filling.is_none());
        assert_ne!(
            soak.volume.window_basis(),
            Some(crate::storage::Basis::Record)
        );
        control.release(last);
        let before = control.driver_calls();
        if matches!(end, End::Twin) {
            soak.poll();
            let polled = control.driver_calls() - before;
            assert!(live(&soak), "premise: one poll reaches Live");
            let quiesced = matches!(
                soak.volume.close(),
                crate::storage::QuiesceProgress::Quiesced(_)
            );
            assert!(quiesced, "premise: the first close quiesces");
            let closed = control.driver_calls() - before - polled;
            drop(soak.close());
            return (taken, polled, closed, None, String::new());
        }
        let ended = soak.close();
        let calls = control.driver_calls() - before;
        (taken, calls, 0, ended.failure, lifecycle(&ended.receipt))
    };
    let (turns, ..) = run(None, End::Turns);
    assert!(turns > 1, "premise: turn {turns} reaches Live");
    let (_, polled, closed, ..) = run(Some(turns), End::Twin);
    let (_, calls, _, failure, line) = run(Some(turns), End::Close);
    assert_eq!(
        calls,
        polled + closed,
        "the close made one poll and one quiesce: {line}"
    );
    assert!(
        line.contains("\"reason_code\": \"opened fresh\""),
        "premise: the close's poll reached Live: {line}"
    );
    assert_eq!(failure, Some(SoakFailure::NeverServing), "{line}");
    assert!(
        names_failure(&line, Some(SoakFailure::NeverServing)),
        "the lifecycle line names the failure whole: {line}"
    );
    assert!(line.contains("served: false"), "{line}");
    assert!(line.contains("\"lifecycle\": \"drained\""), "{line}");
}

#[test]
fn on_the_report_basis_a_turn_whose_replay_reaches_serving_sets_the_served_mark_itself() {
    let (storage, arena) = fixture();
    let (disk, control) = sim_attached(config_for(7), media(MEDIA), facts(BUFFER));
    let volume = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture(),
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, CONFIG, Vec::new());
    soak.device = Some(control);
    let serving = |soak: &SimSoak<'_, '_>| {
        soak.volume.authority_state() == crate::failover::serving::State::Serving
    };
    let mut taken = 0;
    while !serving(&soak) {
        assert!(taken < 400, "premise: the run reaches Serving");
        let _ = soak.step();
        taken += 1;
    }
    assert_ne!(
        soak.volume.window_basis(),
        Some(crate::storage::Basis::Record)
    );
    assert!(
        soak.witnesses().served,
        "the turn whose replay reached Serving set the mark"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, None);
}

type ReservingSoak<'s, 'a, W> = Soak<
    's,
    'a,
    crate::storage::owner_fixture::TestPlatform,
    crate::storage::gate_fixture::Reserving,
    W,
>;

fn reserving<'s, 'a, W: std::io::Write>(
    storage: &'s crate::storage::Storage<crate::storage::owner_fixture::TestPlatform>,
    arena: &'a crate::storage::BufferArena<crate::storage::owner_fixture::TestPlatform>,
    receipt: W,
) -> (
    ReservingSoak<'s, 'a, W>,
    crate::storage::device::sim::SimControl,
    crate::storage::gate_fixture::Control,
    Rc<Cell<u64>>,
) {
    let (mut volume, control, registry) = crate::storage::gate_fixture::attach_reserving(
        storage,
        arena,
        crate::storage::ServingAuthority::fixture(),
    );
    let now = Rc::new(Cell::new(0));
    volume.set_serving_clock(Box::new(OwnerClock {
        strategy: Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        },
        now: Rc::clone(&now),
    }));
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(storage, volume, reader, CONFIG, receipt);
    soak.device = Some(control.clone());
    (soak, control, registry, now)
}

const REPORT_PERIOD_US: u64 = 100;

fn turns_to_serving<W: std::io::Write>(
    soak: &mut ReservingSoak<'_, '_, W>,
    clock: &Cell<u64>,
    limit: usize,
) -> usize {
    let serving = crate::failover::serving::State::Serving;
    let mut taken = 0;
    while soak.volume.authority_state() != serving && taken < limit {
        clock.set(clock.get() + REPORT_PERIOD_US);
        let _ = soak.step();
        taken += 1;
    }
    taken
}

#[test]
fn on_the_report_basis_another_holder_s_report_at_the_first_poll_behind_serving_fails_the_run_withdrawn()
 {
    use crate::soak_tests::{Shut, another_holder, another_host_holds, printed};
    let ended = |shut: bool| {
        let storage = crate::storage::owner_fixture::heap_storage_on(512 << 10, 64 << 10);
        let arena = crate::storage::gate_fixture::arena_with(16, 8);
        let full = Rc::new(Cell::new(false));
        let (mut soak, _control, registry, clock) =
            reserving(&storage, &arena, Shut(Rc::clone(&full)));
        let asked = registry.borrow().reports();
        let taken = turns_to_serving(&mut soak, &clock, 400);
        assert!(taken < 400, "premise: the run reaches Serving");
        assert!(
            registry.borrow().reports() > asked,
            "premise: the turn that reached Serving left a Report at the driver"
        );
        another_host_holds(&registry);
        soak.poll();
        assert_eq!(
            soak.volume.authority_withdrawal(),
            Some(another_holder()),
            "premise: the first poll behind Serving applied the other holder's Report"
        );
        if shut {
            full.set(true);
            soak.checkpoint();
        }
        let failure = soak.close().failure;
        (failure, printed(failure))
    };
    let keep = "kestrike-soak: remedy: keep the receipt, the file of its name with .partial behind it where one \
                stands, and the volume as they stand";
    let (failure, lines) = ended(false);
    assert_eq!(
        failure,
        Some(SoakFailure::Withdrawn {
            cause: another_holder()
        }),
        "{lines}"
    );
    assert!(lines.contains(keep), "{lines}");
    let (failure, lines) = ended(true);
    let error = super::ReceiptError::of(&std::io::Error::from_raw_os_error(libc::ENOSPC));
    assert_eq!(
        failure,
        Some(SoakFailure::Receipt {
            error,
            withdrawn: Some(another_holder())
        }),
        "{lines}"
    );
    assert!(lines.contains(keep), "{lines}");
}

#[test]
fn a_report_basis_run_that_first_serves_inside_its_close_ends_never_serving_behind_the_close_s_second_poll()
 {
    use crate::storage::device::sim::QuiesceMode;
    let storage = crate::storage::owner_fixture::heap_storage_on(512 << 10, 64 << 10);
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let turns = {
        let (mut twin, _control, _registry, clock) = reserving(&storage, &arena, Vec::new());
        turns_to_serving(&mut twin, &clock, 400)
    };
    assert!(
        turns > 1 && turns < 400,
        "premise: turn {turns} reaches Serving"
    );
    let storage = crate::storage::owner_fixture::heap_storage_on(512 << 10, 64 << 10);
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let (mut soak, control, registry, clock) = reserving(&storage, &arena, Vec::new());
    let taken = turns_to_serving(&mut soak, &clock, turns - 1);
    assert_eq!(taken, turns - 1);
    assert!(
        !soak.witnesses().served,
        "premise: the last timed turn ends short of Serving"
    );
    clock.set(clock.get() + REPORT_PERIOD_US);
    registry.borrow_mut().budget = Some(1);
    control.set_quiesce(QuiesceMode::Reset);
    let ended = soak.close();
    let line = lifecycle(&ended.receipt);
    assert_eq!(
        registry.borrow().budget,
        Some(0),
        "premise: the close's first poll took the last answer, so its own Report stood at the device's stop: {line}"
    );
    assert!(
        line.contains("\"reason_code\": \"opened fresh\""),
        "premise: the close's first poll reached Live: {line}"
    );
    assert_eq!(ended.failure, Some(SoakFailure::NeverServing), "{line}");
    assert!(line.contains("served: false"), "{line}");
}

fn remapped(setup: &crate::bind::authority_tests::Setup, serial: &str) {
    remapped_as(setup, (DeviceKind::Nvme, (0x1d0f, 0xcd01)), None, serial);
}

fn remapped_as(
    setup: &crate::bind::authority_tests::Setup,
    (kind, pci): (DeviceKind, (u16, u16)),
    volume: Option<&str>,
    serial: &str,
) {
    let mut mappings = setup.lock.mappings().unwrap();
    let recorded = mappings.nvme.take().unwrap();
    mappings.nvme = Some(NvmeBinding {
        kind,
        pci,
        volume: volume.map_or(recorded.volume.clone(), str::to_owned),
        serial: serial.into(),
        ..recorded
    });
    mappings.write(&setup.state.join("mappings")).unwrap();
}

#[test]
fn a_store_opens_again_once_a_deferred_draw_s_tenancy_has_ended() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let mut setup = crate::bind::authority_tests::Setup::new();
    remapped(&setup, SERIAL);
    let nvme = setup.lock.mappings().unwrap().nvme.unwrap();
    let draw = super::draw(&mut setup.lock, own());
    assert!(matches!(draw, super::Draw::Deferred { .. }));
    let tenancy = draw.take(&setup.lock).unwrap();
    let during = super::store::open(&mut setup.lock, &nvme).map(drop);
    drop(tenancy);
    let behind = super::store::open(&mut setup.lock, &nvme).map(drop);
    let locked = during.is_err_and(|refusal| refusal.contains("is locked by another store value"));
    assert_eq!(
        (locked, behind),
        (true, Ok(())),
        "(a second store value is refused while the tenancy lives; the open behind the tenancy's end)"
    );
}

#[test]
fn a_deferred_draw_of_a_serial_the_identity_row_refuses_ends_at_its_take_ahead_of_the_store() {
    use super::bound_tests::store_files;
    const WRONG: &str = "vol0123456789abcdef012";
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let refused = |setup: &mut crate::bind::authority_tests::Setup| {
        remapped(setup, WRONG);
        let nvme = setup.lock.mappings().unwrap().nvme.unwrap();
        assert!(
            crate::storage::device::recorded_identity(&nvme).is_err(),
            "premise: the identity row refuses the serial"
        );
        let draw = super::draw(&mut setup.lock, own());
        assert!(matches!(draw, super::Draw::Deferred { .. }));
        let taken = draw.take(&setup.lock).map(drop);
        assert_eq!(
            setup.lock.mappings().unwrap().nvme,
            Some(nvme.clone()),
            "premise: the mappings stand across the draw and the take"
        );
        let expected = format!(
            "the mappings record kind {} with serial {:?}, whose identity row the driver refuses for volume {}",
            nvme.kind, nvme.serial, nvme.volume
        );
        assert_eq!(taken, Err(expected));
    };
    let mut absent = crate::bind::authority_tests::Setup::new();
    refused(&mut absent);
    assert_eq!(store_files(&absent.state), None, "no soak store");

    let mut kept = crate::bind::authority_tests::Setup::new();
    remapped(&kept, SERIAL);
    let first = super::draw(&mut kept.lock, own()).take(&kept.lock);
    assert_eq!(first.map(|_| shard_now(&kept.lock).attempts), Ok(1));
    let before = store_files(&kept.state);
    assert!(before.is_some(), "premise: a store of one take");
    refused(&mut kept);
    assert_eq!(store_files(&kept.state), before, "the store's bytes");
}

#[test]
fn a_deferred_draw_of_an_hdd_whose_serial_names_another_volume_ends_at_its_take_ahead_of_the_store()
{
    use super::bound_tests::store_files;
    use crate::bind::authority_tests::Setup;
    const HDD: (DeviceKind, (u16, u16)) = (DeviceKind::Hdd, (0x1d0f, 0x8061));
    const VOLUME: &str = "vol-0a";
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Hdd);
    let refused = |setup: &mut Setup| {
        remapped_as(setup, HDD, Some(VOLUME), "vol0b");
        let nvme = setup.lock.mappings().unwrap().nvme.unwrap();
        assert!(
            crate::storage::device::attaches_kind(nvme.kind, nvme.pci),
            "premise: the driver attaches the kind under its assumed supplies"
        );
        assert!(
            crate::storage::device::recorded_identity(&nvme).is_err(),
            "premise: the identity row refuses the serial of another volume"
        );
        let draw = super::draw(&mut setup.lock, own());
        assert!(matches!(draw, super::Draw::Deferred { .. }));
        let taken = draw.take(&setup.lock).map(drop);
        assert_eq!(
            setup.lock.mappings().unwrap().nvme,
            Some(nvme),
            "premise: the mappings stand across the draw and the take"
        );
        let expected = "the mappings record kind hdd with serial \"vol0b\", whose identity row the driver refuses for volume vol-0a";
        assert_eq!(taken, Err(expected.to_owned()));
    };
    let mut absent = Setup::new();
    refused(&mut absent);
    assert_eq!(store_files(&absent.state), None, "no soak store");

    let mut kept = Setup::new();
    let matching = crate::bind::serial_of(VOLUME).unwrap();
    remapped_as(&kept, HDD, Some(VOLUME), &matching);
    let first = super::draw(&mut kept.lock, own()).take(&kept.lock);
    let record = first.map(|_| shard_now(&kept.lock));
    assert_eq!(
        record.map(|record| (record.attempts, record.reach)),
        Ok((1, Reach::Attached)),
        "control: the serial of the mapped volume admits the take"
    );
    let before = store_files(&kept.state);
    assert!(before.is_some(), "premise: a store of one take");
    refused(&mut kept);
    assert_eq!(store_files(&kept.state), before, "the store's bytes");
}

#[test]
fn a_deferred_draw_of_a_malformed_volume_id_ends_at_its_take_with_the_store_s_refusal() {
    use super::bound_tests::store_files;
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let setup = crate::bind::authority_tests::Setup::new();
    remapped(&setup, SERIAL);
    let mut mappings = setup.lock.mappings().unwrap();
    mappings.nvme.as_mut().unwrap().volume = "vol-of-another-form".into();
    mappings.write(&setup.state.join("mappings")).unwrap();
    let mut setup = setup;
    let nvme = setup.lock.mappings().unwrap().nvme.unwrap();
    assert!(
        crate::failover::records::VolumeId::new(&nvme.volume).is_none(),
        "premise: the recorded volume is no volume ID"
    );
    let draw = super::draw(&mut setup.lock, own());
    assert!(matches!(draw, super::Draw::Deferred { .. }));
    let taken = draw.take(&setup.lock).map(drop);
    let expected = "soak store: the mappings' volume ID";
    assert_eq!(taken, Err(expected.to_owned()));
    assert_eq!(store_files(&setup.state), None, "no soak store");
}

#[test]
fn a_deferred_draw_of_a_kind_the_driver_does_not_attach_ends_at_its_take_ahead_of_the_store() {
    use super::bound_tests::store_files;
    let mut setup = crate::bind::authority_tests::Setup::new();
    let nvme = super::policy::tests::mapped(&setup, DeviceKind::Hdd, (0x1d0f, 0xcd02));
    assert!(
        !crate::storage::device::attaches_kind(nvme.kind, nvme.pci),
        "premise: the driver does not attach the kind"
    );
    let draw = super::draw(&mut setup.lock, own());
    assert!(matches!(draw, super::Draw::Deferred { .. }));
    let taken = draw.take(&setup.lock).map(drop);
    let expected = "the mappings record kind hdd, which the driver does not attach";
    assert_eq!(taken, Err(expected.to_owned()));
    assert_eq!(store_files(&setup.state), None, "no soak store");
}

#[test]
fn an_older_copy_of_a_single_reach_store_is_refused_until_its_attempt_passes_the_roots_and_then_opens_cold()
 {
    use super::shared_store_tests::{copied, restored};
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, mut lock, device) = formatted("single-older-copy");
    let older = copied(&state);
    for attempt in [2, 3] {
        let run = run_over(&mut lock, &device, WIDE, soak_for(300)).unwrap();
        assert_eq!((run.failure, run.attempts.0), (None, attempt), "{run:?}");
    }
    restored(&state, &older);
    for attempt in [2, 3] {
        let refused = refused_with_no_write(&mut lock, &device, MetadataOutcome::StaleSession);
        assert_eq!(refused.attempts.0, attempt, "{refused:?}");
    }
    let opened = run_over(&mut lock, &device, WIDE, soak_for(300)).unwrap();
    assert_eq!(
        (opened.failure, opened.attempts.0),
        (None, 4),
        "the first attempt above the roots of attempt 3: {opened:?}"
    );
    assert!(code(&opened.line, "opened cold"), "{opened:?}");
    drop(lock);
    remove(&state);
}

#[test]
fn a_second_store_over_a_single_reach_device_is_refused_at_every_run() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (other_state, mut other_lock, other) = formatted("single-second-source");
    for _ in 0..2 {
        let run = run_over(&mut other_lock, &other, WIDE, soak_for(300)).unwrap();
        assert_eq!(run.failure, None, "{run:?}");
    }
    let (state, mut lock) = scratch("single-second");
    for _ in 0..8 {
        refused_with_no_write(&mut lock, &other, MetadataOutcome::OtherDevice);
    }
    drop((lock, other_lock));
    remove(&state);
    remove(&other_state);
}
