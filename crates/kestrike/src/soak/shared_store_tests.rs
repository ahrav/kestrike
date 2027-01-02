use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::bound::{renewing, tenure};
use super::monitor_tests::fixture;
use super::store::tests::{remove, state};
use super::store::{Opened, VolumeLabel, open, reach};
use super::{SMOKE, Soak, SoakConfig, SoakFailure};
use crate::bind::record_step::{RecordStep, Scripted, scripted_run};
use crate::bind::{DeviceKind, NvmeBinding, OwnerLock};
use crate::failover::evidence::Pair;
use crate::failover::records::Reach;
use crate::storage::device::sim::{Media, media, sim_attached};
use crate::storage::gate_fixture::{
    Control, OwnerClock, Strategy, bounds_with, foreign, limits, own, registry, reserving_as,
};
use crate::storage::volume_fixture::{BUFFER, DEPTH, MEDIA, TICK, config_for, facts};
use crate::storage::{EngineBudget, FormatId, MetadataOutcome, Operation, StoreLabel, Volume};

const CONFIG: SoakConfig = SoakConfig {
    seed: 0x5EED,
    keys: std::num::NonZeroU8::new(16).unwrap(),
    body_cap: 40_000,
    capacity: 8,
    pressure: 2,
    cut_every: 8,
    ..SMOKE
};

#[derive(Debug)]
pub(super) struct Run {
    pub(super) failure: Option<SoakFailure>,
    pub(super) line: String,
    pub(super) writes: usize,
    pub(super) format: Option<FormatId>,
    pub(super) attempts: u32,
    pub(super) session: u64,
    pub(super) label: String,
    pub(super) unmarked: bool,
}

impl Run {
    pub(super) fn code(&self, reason: &str) -> bool {
        self.line
            .contains(&format!("\"reason_code\": \"{reason}\""))
    }
}

pub(super) fn refused(outcome: MetadataOutcome) -> Option<SoakFailure> {
    Some(SoakFailure::Metadata { outcome })
}

fn shared() -> NvmeBinding {
    let serial = crate::bind::serial_of("vol-0a").unwrap();
    super::bound_tests::binding(DeviceKind::Ebs, 0x8061, &serial)
}

pub(super) fn scratch(name: &str) -> (PathBuf, OwnerLock) {
    let state = state(name);
    let lock = OwnerLock::acquire(&state).unwrap();
    (state, lock)
}

fn label_path(state: &Path) -> PathBuf {
    state.join("soak-store/label")
}

pub(super) fn label_text(word: &str, format: Option<FormatId>) -> String {
    let id = format.map_or([0; 16], FormatId::bytes);
    let digits: String = id.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("kestrike-soak-label 1\n{word} {digits}\n")
}

pub(super) fn run(lock: &mut OwnerLock, device: &Media, table: &Control) -> Run {
    run_as(lock, device, table, (own(), 10))
}

pub(super) fn run_as(
    lock: &mut OwnerLock,
    device: &Media,
    table: &Control,
    (pair, cntlid): (Pair, u16),
) -> Run {
    let bound = shared();
    assert_eq!(reach(&bound), Reach::Shared);
    let Opened {
        session,
        mut client,
        read,
        label,
    } = open(lock, &bound).unwrap();
    let attempts = read.read().value().attempts;
    let tenured = session.get();
    let records = renewing(&mut client, read);
    assert!(records.is_none(), "a shared run holds no store handle");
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
    let clock = OwnerClock {
        strategy: Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        },
        now: Rc::new(Cell::new(0)),
    };
    let bounds = bounds_with(limits(), 1 << 40, 0);
    let kept = (label.as_ref()).map_or(StoreLabel::Unstated, VolumeLabel::kept);
    let authority = tenure(bounds, session, pair, Box::new(clock), None).store_labeled(kept);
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
    soak.label = label;
    for _ in 0..600 {
        let _ = soak.step();
        if soak.failure().is_some() {
            break;
        }
    }
    let format = soak.volume.format_id();
    let ended = soak.close();
    let text = String::from_utf8(ended.receipt.clone()).unwrap();
    Run {
        failure: ended.failure,
        line: text.lines().last().unwrap_or_default().to_owned(),
        writes: control.accepted(Operation::Write),
        format,
        attempts,
        session: tenured,
        label: std::fs::read_to_string(label_path(lock.state_dir())).unwrap_or_default(),
        unmarked: ended.unmarked,
    }
}

pub(super) fn formatted(name: &str, runs: u32) -> (Media, Control, PathBuf, OwnerLock, FormatId) {
    let (device, table) = (media(MEDIA), registry());
    let (state, mut lock) = scratch(name);
    let first = run(&mut lock, &device, &table);
    assert_eq!(first.failure, None, "{first:?}");
    assert!(first.code("opened fresh"), "{first:?}");
    assert!(first.writes > 2, "fills wrote past the two roots");
    assert_eq!(first.label, label_text("committed", first.format));
    for at in 1..runs {
        let again = run(&mut lock, &device, &table);
        assert_eq!(again.failure, None, "{again:?}");
        assert!(again.code("opened cold"), "{again:?}");
        assert_eq!((again.format, again.attempts), (first.format, at + 1));
        assert_eq!(again.label, first.label);
    }
    let format = first.format.expect("the run's format");
    (device, table, state, lock, format)
}

fn refused_unchanged(
    lock: &mut OwnerLock,
    device: &Media,
    table: &Control,
    outcome: MetadataOutcome,
) -> Run {
    let before = device.borrow().clone();
    let run = run(lock, device, table);
    assert_eq!(run.failure, refused(outcome), "{run:?}");
    assert_eq!(run.writes, 0, "{run:?}");
    assert!(*device.borrow() == before, "a byte changed: {run:?}");
    run
}

#[test]
fn a_store_of_another_state_directory_ends_other_device_with_no_device_write() {
    let (device, table, first_state, first, _) = formatted("shared-first", 2);
    let (second_state, mut second) = scratch("shared-second");
    refused_unchanged(&mut second, &device, &table, MetadataOutcome::OtherDevice);
    let label = std::fs::read_to_string(label_path(&second_state)).unwrap();
    assert_eq!(label, label_text("none", None));
    drop((first, second));
    remove(&first_state);
    remove(&second_state);
}

#[test]
fn a_crash_at_each_step_of_the_label_s_life_opens_or_formats_at_the_next_run() {
    let (device, table, state, mut lock, format) = formatted("shared-label-life", 1);
    let roots = device.borrow().clone();
    let label = |word: &str, format: FormatId| {
        std::fs::write(label_path(&state), label_text(word, Some(format))).unwrap();
    };
    let committed = label_text("committed", Some(format));
    for landed in ["both roots", "slot A alone"] {
        device.borrow_mut().copy_from_slice(&roots);
        if landed == "slot A alone" {
            device.borrow_mut()[4096..8192].fill(0);
        }
        label("pending", format);
        let opened = run(&mut lock, &device, &table);
        assert_eq!(opened.failure, None, "{landed}: {opened:?}");
        assert!(opened.code("opened cold"), "{landed}: {opened:?}");
        assert_eq!(opened.label, committed, "{landed}");
    }
    device.borrow_mut().fill(0);
    label("pending", format);
    let again = run(&mut lock, &device, &table);
    assert_eq!(again.failure, None, "{again:?}");
    assert!(again.code("opened fresh"), "{again:?}");
    assert_eq!(again.label, committed);
    assert_eq!(again.format, Some(format), "the pending label's format");
    let (pending, none) = (
        label_text("pending", Some(format)),
        label_text("none", None),
    );
    for (slot, kept) in [(0, &pending), (4096, &pending), (0, &none)] {
        device.borrow_mut().fill(0);
        device.borrow_mut()[slot..slot + 512].fill(0xA5);
        std::fs::write(label_path(&state), kept).unwrap();
        refused_unchanged(&mut lock, &device, &table, MetadataOutcome::Unformatted);
        let held = std::fs::read_to_string(label_path(&state)).unwrap();
        assert_eq!(&held, kept, "slot byte {slot}");
    }
    device.borrow_mut().copy_from_slice(&roots);
    label("pending", FormatId([9; 16]));
    refused_unchanged(&mut lock, &device, &table, MetadataOutcome::OtherDevice);
    label("committed", FormatId([9; 16]));
    refused_unchanged(&mut lock, &device, &table, MetadataOutcome::OtherDevice);
    drop(lock);
    remove(&state);
}

#[test]
fn a_first_format_torn_in_slot_a_formats_or_opens_under_the_store_s_pending_label_over_each_fill() {
    use crate::storage::device::sim::Fill;
    use crate::storage::volume_fixture::Unit;
    let shapes = || {
        let fills = Fill::ALL.into_iter();
        fills.flat_map(|fill| [0, 512, 1024, 2048].map(|head| (fill, head)))
    };
    for (unit, (at, (fill, head))) in [4096_usize, 16_384]
        .into_iter()
        .flat_map(|unit| shapes().enumerate().map(move |shape| (unit, shape)))
    {
        let _unit = (unit != 4096).then(|| Unit::hold(unit as u32));
        let _fill = fill.hold();
        let name = format!("shared-torn-{unit}-{at}");
        let (device, table, state, mut lock, format) = formatted(&name, 1);
        let (roots, fresh) = (device.borrow().clone(), media(MEDIA));
        fresh.borrow_mut()[unit..][..head].fill(0);
        let seeded = fresh.borrow()[..unit].iter().any(|&byte| byte != 0);
        let torn = |sectors: usize| {
            device.borrow_mut().copy_from_slice(&fresh.borrow());
            device.borrow_mut()[..sectors * 512].copy_from_slice(&roots[..sectors * 512]);
        };
        let shape = format!("unit {unit} {fill:?}, {head} zero bytes at slot B");
        for sectors in 1..8 {
            torn(sectors);
            std::fs::write(label_path(&state), label_text("pending", Some(format))).unwrap();
            let again = run(&mut lock, &device, &table);
            let case = format!("{shape}, {sectors} sectors: {again:?}");
            assert_eq!(again.failure, None, "{case}");
            let code = if seeded {
                "opened fresh"
            } else {
                "opened cold"
            };
            assert!(again.code(code), "{case}");
            assert_eq!(again.format, Some(format), "{case}");
            assert_eq!(again.label, label_text("committed", Some(format)), "{case}");
        }
        let kept = fresh.borrow()[3 * 512..4096].iter().any(|&byte| byte != 0);
        if seeded {
            torn(3);
            std::fs::write(label_path(&state), label_text("none", None)).unwrap();
        }
        if kept {
            refused_unchanged(&mut lock, &device, &table, MetadataOutcome::Unformatted);
        } else if seeded {
            let again = run(&mut lock, &device, &table);
            let case = format!(
                "{shape}: under no label, a RESET root's first three sectors over a zero block 0 and \
                 seeded later blocks hold no counted sector with a pattern: {again:?}"
            );
            assert_eq!(again.failure, None, "{case}");
            assert!(again.code("opened fresh"), "{case}");
        }
        drop(lock);
        remove(&state);
    }
}

#[test]
fn a_healthy_store_opens_behind_a_first_run_cut_short_and_behind_a_gate_refusal() {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    for labelled in [false, true] {
        let (device, table) = (media(MEDIA), registry());
        let (state, mut lock) = scratch(&format!("shared-cut-short-{labelled}"));
        let store = state.join("soak-store");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&store)
            .unwrap();
        if labelled {
            let mut options = std::fs::OpenOptions::new();
            let file = options.write(true).create_new(true).mode(0o600);
            let mut file = file.open(store.join("label")).unwrap();
            std::io::Write::write_all(&mut file, label_text("none", None).as_bytes()).unwrap();
        }
        let first = run(&mut lock, &device, &table);
        assert_eq!(first.failure, None, "{labelled}: {first:?}");
        assert!(first.code("opened fresh"), "{labelled}: {first:?}");
        drop(lock);
        remove(&state);
    }
    let (device, table, state, mut lock, format) = formatted("shared-gate-refusal", 1);
    let held = table.borrow().entries.clone();
    for entry in &mut table.borrow_mut().entries {
        entry.holder = false;
    }
    table
        .borrow_mut()
        .entries
        .push(crate::failover::evidence::Registrant {
            cntlid: 11,
            holder: true,
            pair: foreign(),
        });
    let gated = run(&mut lock, &device, &table);
    assert!(
        matches!(
            gated.failure,
            Some(SoakFailure::Metadata {
                outcome: MetadataOutcome::Unfenced(_)
            })
        ),
        "{gated:?}"
    );
    assert_eq!((gated.writes, gated.attempts), (0, 2), "{gated:?}");
    table.borrow_mut().entries = held;
    let opened = run(&mut lock, &device, &table);
    assert_eq!(opened.failure, None, "{opened:?}");
    assert!(opened.code("opened cold"), "{opened:?}");
    assert_eq!((opened.format, opened.attempts), (Some(format), 3));
    drop(lock);
    remove(&state);
}

fn cut_at(
    reached: &[(RecordStep, Option<Scripted>)],
    back: usize,
    step: RecordStep,
) -> Vec<(RecordStep, Scripted)> {
    let starts = (0..reached.len()).filter(|&at| reached[at].0 == RecordStep::Create);
    let write = starts.rev().nth(back);
    let write = write.expect("premise: the run wrote that label record");
    let passes = reached[..write]
        .iter()
        .filter(|(at, _)| *at == step)
        .count();
    let mut outcomes = vec![(step, Scripted::Pass); passes];
    outcomes.push((step, Scripted::Errno(libc::EIO)));
    outcomes
}

const WRITE_STEPS: [RecordStep; 5] = [
    RecordStep::Create,
    RecordStep::FileSync,
    RecordStep::Link,
    RecordStep::Rename,
    RecordStep::DirectorySync,
];

/// [`cut_at`] uses the third return value as `back` to select the record write that starts at the last
/// `RecordStep::Create` at which `before` holds for the label's text.
fn watched(
    (lock, device, table): (&mut OwnerLock, &Media, &Control),
    outcomes: &[(RecordStep, Scripted)],
    before: impl Fn(Option<&str>) -> bool + 'static,
) -> (Run, Vec<(RecordStep, Option<Scripted>)>, usize) {
    let (seen, label) = (Rc::new(Cell::new((0, 0))), label_path(lock.state_dir()));
    let starts = Rc::clone(&seen);
    let observe = move |step| {
        if step == RecordStep::Create {
            let text = std::fs::read_to_string(&label).ok();
            let (all, last) = starts.get();
            starts.set((all + 1, if before(text.as_deref()) { all } else { last }));
        }
    };
    let (ran, reached) = scripted_run(outcomes, observe, || run(lock, device, table));
    let (all, last) = seen.get();
    (ran, reached, all - 1 - last)
}

#[test]
fn a_pending_write_cut_at_each_of_its_steps_ends_label_with_no_device_write_and_the_next_run_formats()
 {
    for fill in crate::storage::device::sim::Fill::ALL {
        let _fill = fill.hold();
        pending_write_cuts();
    }
}

fn pending_write_cuts() {
    let first_run = |name: &str, outcomes: &[(RecordStep, Scripted)]| {
        let (device, table) = (media(MEDIA), registry());
        let (state, mut lock) = scratch(name);
        let none = |text: Option<&str>| text.is_some_and(|text| text.contains("none"));
        let (cut, reached, back) = watched((&mut lock, &device, &table), outcomes, none);
        (cut, (reached, back), (device, table, state, lock))
    };
    let (whole, (reached, back), (_, _, state, lock)) = first_run("shared-pending", &[]);
    assert!(whole.code("opened fresh"), "{whole:?}");
    assert_eq!(whole.label, label_text("committed", whole.format));
    assert!(
        back > 0,
        "premise: the committed write follows the pending one"
    );
    drop(lock);
    remove(&state);
    for step in WRITE_STEPS {
        let name = format!("shared-pending-cut-{step:?}");
        let (cut, _, (device, table, state, mut lock)) =
            first_run(&name, &cut_at(&reached, back, step));
        assert_eq!(cut.failure, Some(SoakFailure::Label), "{step:?}: {cut:?}");
        assert_eq!(cut.writes, 0, "{step:?}: {cut:?}");
        assert!(*device.borrow() == *media(MEDIA).borrow(), "{step:?}");
        let renamed = matches!(step, RecordStep::DirectorySync);
        let word = if renamed { "pending " } else { "none " };
        let held = cut.label.strip_prefix("kestrike-soak-label 1\n");
        assert!(
            held.is_some_and(|held| held.starts_with(word)),
            "{step:?}: {cut:?}"
        );
        let next = run(&mut lock, &device, &table);
        assert_eq!(next.failure, None, "{step:?}: {next:?}");
        assert!(next.code("opened fresh"), "{step:?}: {next:?}");
        assert_eq!(next.label, label_text("committed", next.format), "{step:?}");
        let kept = cut.label.replace("pending", "committed");
        assert_eq!(next.label == kept, renamed, "{step:?}: {cut:?}");
        drop(lock);
        remove(&state);
    }
}

#[test]
fn a_committed_write_cut_at_each_of_its_steps_ends_label_behind_the_two_roots_and_the_next_run_opens()
 {
    let first_run = |name: &str, outcomes: &[(RecordStep, Scripted)]| {
        let (device, table) = (media(MEDIA), registry());
        let (state, mut lock) = scratch(name);
        let pending = |text: Option<&str>| text.is_some_and(|text| text.contains("pending"));
        let (cut, reached, back) = watched((&mut lock, &device, &table), outcomes, pending);
        (cut, (reached, back), (device, table, state, lock))
    };
    let (whole, (reached, back), (_, _, state, lock)) = first_run("shared-committed", &[]);
    assert!(whole.code("opened fresh"), "{whole:?}");
    assert_eq!(whole.label, label_text("committed", whole.format));
    assert!(whole.writes > 2, "premise: fills follow the two roots");
    drop(lock);
    remove(&state);
    for step in WRITE_STEPS {
        let name = format!("shared-committed-cut-{step:?}");
        let (cut, _, (device, table, state, mut lock)) =
            first_run(&name, &cut_at(&reached, back, step));
        assert_eq!(cut.failure, Some(SoakFailure::Label), "{step:?}: {cut:?}");
        assert_eq!(cut.writes, 2, "{step:?}: the two roots alone: {cut:?}");
        assert!(cut.format.is_some(), "{step:?}: {cut:?}");
        let held = ["pending", "committed"].map(|word| label_text(word, cut.format));
        assert!(held.contains(&cut.label), "{step:?}: {cut:?}");
        let next = run(&mut lock, &device, &table);
        assert_eq!(next.failure, None, "{step:?}: {next:?}");
        assert!(next.code("opened cold"), "{step:?}: {next:?}");
        assert_eq!(next.format, cut.format, "{step:?}: {next:?}");
        assert_eq!(next.label, label_text("committed", cut.format), "{step:?}");
        drop(lock);
        remove(&state);
    }
}

#[test]
fn an_earlier_form_store_adopts_the_volume_it_formatted_behind_a_cut_at_each_step_of_the_adoption()
{
    let (device, table, state, mut lock, format) = formatted("shared-earlier-form", 2);
    let committed = label_text("committed", Some(format));
    let adopted = format!(
        ", \"adopted_from_earlier_form\": \"{}\"",
        &committed[32..64]
    );
    for step in WRITE_STEPS {
        std::fs::remove_file(label_path(&state)).unwrap();
        let (whole, reached) = scripted_run(&[], |_| {}, || run(&mut lock, &device, &table));
        assert_eq!(whole.failure, None, "{step:?}: {whole:?}");
        assert!(whole.code("opened cold"), "{step:?}: {whole:?}");
        assert!(whole.line.contains(&adopted), "{step:?}: {whole:?}");
        assert_eq!(whole.label, committed, "{step:?}");
        std::fs::remove_file(label_path(&state)).unwrap();
        let before = device.borrow().clone();
        let outcomes = cut_at(&reached, 0, step);
        let (cut, _) = scripted_run(&outcomes, |_| {}, || run(&mut lock, &device, &table));
        assert_eq!(cut.failure, Some(SoakFailure::Label), "{step:?}: {cut:?}");
        assert_eq!(cut.writes, 0, "{step:?}: {cut:?}");
        assert!(*device.borrow() == before, "{step:?}: a byte changed");
        let next = run(&mut lock, &device, &table);
        assert_eq!(next.failure, None, "{step:?}: {next:?}");
        assert_eq!(next.label, committed, "{step:?}");
        let renamed = matches!(step, RecordStep::DirectorySync);
        assert_eq!(next.line.contains(&adopted), !renamed, "{step:?}: {next:?}");
        let settled = run(&mut lock, &device, &table);
        assert_eq!(settled.failure, None, "{step:?}: {settled:?}");
        assert!(
            !settled.line.contains("adopted_from"),
            "{step:?}: {settled:?}"
        );
    }
    drop(lock);
    remove(&state);
}

#[test]
fn an_earlier_form_store_refused_once_is_refused_at_every_later_run() {
    let (device, table, first_state, mut first, format) = formatted("shared-earlier-first", 3);
    let (second_state, mut second) = scratch("shared-earlier-second");
    refused_unchanged(&mut second, &device, &table, MetadataOutcome::OtherDevice);
    std::fs::remove_file(label_path(&second_state)).unwrap();
    refused_unchanged(&mut second, &device, &table, MetadataOutcome::StaleSession);
    let none = label_text("none", None);
    assert_eq!(
        std::fs::read_to_string(label_path(&second_state)).unwrap(),
        none
    );
    for _ in 0..8 {
        refused_unchanged(&mut second, &device, &table, MetadataOutcome::OtherDevice);
    }
    std::fs::remove_file(label_path(&second_state)).unwrap();
    let taken = run(&mut second, &device, &table);
    assert_eq!(taken.failure, None, "bumps past the roots adopt: {taken:?}");
    assert!(
        taken.line.contains("adopted_from_earlier_form"),
        "{taken:?}"
    );
    assert_eq!(taken.label, label_text("committed", Some(format)));
    refused_unchanged(&mut first, &device, &table, MetadataOutcome::StaleSession);
    assert_eq!(
        std::fs::read_to_string(label_path(&first_state)).unwrap(),
        none
    );
    for _ in 0..4 {
        refused_unchanged(&mut first, &device, &table, MetadataOutcome::OtherDevice);
    }
    let kept = run(&mut second, &device, &table);
    assert_eq!(kept.failure, None, "{kept:?}");
    drop((first, second));
    remove(&first_state);
    remove(&second_state);
}

#[test]
fn an_earlier_form_store_ends_format_mismatch_over_two_format_ids_at_every_run_while_its_session_passes_both_roots()
 {
    let (device, other) = (media(MEDIA), media(MEDIA));
    let (table, apart) = (registry(), registry());
    let (first_state, mut first) = scratch("shared-two-ids-first");
    let (second_state, mut second) = scratch("shared-two-ids-second");
    let lower = run(&mut first, &device, &table);
    let _ = run(&mut second, &other, &apart);
    let higher = run(&mut second, &other, &apart);
    assert_eq!((lower.failure, higher.failure), (None, None));
    assert!(
        lower.format.is_some() && higher.format.is_some() && lower.format != higher.format,
        "premise: two format IDs: {lower:?} {higher:?}"
    );
    assert!(
        lower.session < higher.session,
        "premise: two sessions: {lower:?} {higher:?}"
    );
    device.borrow_mut()[4096..8192].copy_from_slice(&other.borrow()[4096..8192]);
    let (state, mut lock) = scratch("shared-two-ids-earlier");
    let mismatch = MetadataOutcome::FormatMismatch;
    refused_unchanged(&mut lock, &device, &table, mismatch);
    std::fs::remove_file(label_path(&state)).unwrap();
    let mut past = 0;
    for _ in 0..6 {
        let held = refused_unchanged(&mut lock, &device, &table, mismatch);
        assert_eq!(held.label, "", "the store holds no label record: {held:?}");
        past += u32::from(held.session > higher.session);
    }
    assert!(
        past >= 2,
        "premise: two runs or more under a session above both roots, {past} seen"
    );
    drop((first, second, lock));
    remove(&first_state);
    remove(&second_state);
    remove(&state);
}

#[test]
fn a_marker_whose_write_fails_is_told_as_a_store_that_a_further_run_can_take_the_volume_under() {
    use super::bound::COMPLAINED;
    let (device, table, first_state, first, _) = formatted("shared-unmarked-first", 2);
    let earlier = |name: &str| {
        let (state, mut lock) = scratch(name);
        refused_unchanged(&mut lock, &device, &table, MetadataOutcome::OtherDevice);
        std::fs::remove_file(label_path(&state)).unwrap();
        (state, lock)
    };
    let (twin_state, mut twin) = earlier("shared-unmarked-twin");
    let (state, mut lock) = earlier("shared-unmarked-second");
    let stale = refused(MetadataOutcome::StaleSession);
    let absent = |text: Option<&str>| text.is_none();
    let (whole, reached, back) = watched((&mut twin, &device, &table), &[], absent);
    assert_eq!(whole.failure, stale, "{whole:?}");
    assert_eq!(whole.label, label_text("none", None));
    let before = device.borrow().clone();
    let outcomes = cut_at(&reached, back, RecordStep::Create);
    let (marker, label, starts) = (outcomes.len() - 1, label_path(&state), Cell::new(0));
    let observe = move |step| {
        if step == RecordStep::Create {
            if starts.get() == marker {
                std::fs::create_dir(&label).unwrap();
            }
            starts.set(starts.get() + 1);
        }
    };
    COMPLAINED.set(Some(Vec::new()));
    let (cut, _) = scripted_run(&outcomes, observe, || run(&mut lock, &device, &table));
    let lines = COMPLAINED.take().unwrap_or_default();
    std::fs::remove_dir(label_path(&state)).unwrap();
    assert_eq!(cut.failure, stale, "{cut:?}");
    assert_eq!((cut.writes, cut.label.as_str()), (0, ""), "{cut:?}");
    assert!(*device.borrow() == before, "a byte changed");
    let act = "A store that stays unmarked can take the volume at a further run: start no run under this state directory while its soak-store/label reads otherwise than `none`";
    let told = lines.iter().filter(|line| line.contains(act));
    assert!(told.count() > 0, "{lines:?}");
    // The run's own act is the closed one behind a mark that failed, and the restore behind a mark that stands.
    assert_eq!((whole.unmarked, cut.unmarked), (false, true));
    let act = |left| {
        let ended = Ok(Some((cut.failure.unwrap(), Reach::Shared, left)));
        let lines = super::bound::soak_status(ended, Path::new("/receipt")).1;
        let lines = lines.unwrap();
        lines
            .split_once("kestrike-soak: remedy: ")
            .unwrap()
            .1
            .to_owned()
    };
    assert!(act(None).contains("restore whole"));
    assert_eq!(
        act(Some(super::Left::Unmarked)),
        "the label record of this soak-store is not confirmed as marked behind this refusal, so this store can take the volume at a further run: start no run, restore nothing, release, bind and zero nothing for this volume, keep this state directory as it stands, and escalate with this failure's lines and the receipt"
    );
    let taken = run(&mut lock, &device, &table);
    assert_eq!(taken.failure, None, "{taken:?}");
    assert!(
        taken.line.contains("adopted_from_earlier_form"),
        "{taken:?}"
    );
    drop((first, twin, lock));
    remove(&first_state);
    remove(&twin_state);
    remove(&state);
}

pub(super) type Copy = Vec<(std::ffi::OsString, Vec<u8>)>;

pub(super) fn copied(state: &Path) -> Copy {
    let entries = std::fs::read_dir(state.join("soak-store")).unwrap();
    let copy = entries.map(|entry| {
        let entry = entry.unwrap();
        (entry.file_name(), std::fs::read(entry.path()).unwrap())
    });
    copy.collect()
}

pub(super) fn restored(state: &Path, copy: &Copy) {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let store = state.join("soak-store");
    for entry in std::fs::read_dir(&store).unwrap() {
        std::fs::remove_file(entry.unwrap().path()).unwrap();
    }
    std::fs::remove_dir(&store).unwrap();
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&store)
        .unwrap();
    for (name, bytes) in copy {
        let mut options = std::fs::OpenOptions::new();
        let file = options.write(true).create_new(true).mode(0o600);
        let mut file = file.open(store.join(name)).unwrap();
        std::io::Write::write_all(&mut file, bytes).unwrap();
    }
}

#[test]
fn a_store_restored_from_an_older_copy_is_refused_until_the_copy_behind_its_last_open_is_restored()
{
    let (device, table, state, mut lock, format) = formatted("shared-older-copy", 1);
    let older = copied(&state);
    for _ in 0..2 {
        let again = run(&mut lock, &device, &table);
        assert_eq!(again.failure, None, "{again:?}");
    }
    let last = copied(&state);
    let none = label_text("none", None);
    restored(&state, &older);
    refused_unchanged(&mut lock, &device, &table, MetadataOutcome::StaleSession);
    let marked = std::fs::read_to_string(label_path(&state)).unwrap();
    assert_eq!(marked, none, "the refusal marks the older copy");
    refused_unchanged(&mut lock, &device, &table, MetadataOutcome::OtherDevice);
    let mut early = older.clone();
    for (name, bytes) in &mut early {
        if name == "label" {
            *bytes = none.clone().into_bytes();
        }
    }
    restored(&state, &early);
    for _ in 0..2 {
        refused_unchanged(&mut lock, &device, &table, MetadataOutcome::OtherDevice);
    }
    restored(&state, &last);
    let opened = run(&mut lock, &device, &table);
    assert_eq!(opened.failure, None, "{opened:?}");
    assert!(opened.code("opened cold"), "{opened:?}");
    assert_eq!((opened.format, opened.attempts), (Some(format), 4));
    drop(lock);
    remove(&state);
}
