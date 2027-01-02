use std::rc::Rc;

use super::bound::{Recorded, SPDK, recorded, store_prepared, tenure};
use super::bound_tests::store_files;
use super::monitor_tests::{SimSoak, fixture};
use super::store::tests::shard_record;
use super::{Closed, SMOKE, Soak, SoakConfig, SoakFailure};
use crate::bind::DeviceKind;
use crate::bind::authority_tests::{Placement, Setup};
use crate::failover::records::{Label, LabelState, Reach, ShardRecord};
use crate::host::renewal::Renewal;
use crate::native::{Environment, registration_tests};
use crate::storage::device::connect::stop;
use crate::storage::device::sim::{Media, media, sim_attached};
use crate::storage::device::{
    AttachFacts, DeviceAcceptance, Live, Scripted, recorded_attach, scripted_attached,
};
use crate::storage::gate_fixture::{OwnerClock, Strategy, bounds_with, limits};
use crate::storage::volume_fixture::{
    BUFFER, BootstrapPlant, DEPTH, MEDIA, TICK, Unit, config_for, facts, planted,
};
use crate::storage::{EngineBudget, FormatId, MetadataOutcome, Operation, SpdkDisk, Volume};

const CONFIG: SoakConfig = SoakConfig {
    seed: 0x5EED,
    keys: std::num::NonZeroU8::new(16).unwrap(),
    body_cap: 40_000,
    capacity: 8,
    pressure: 2,
    cut_every: 8,
    ..SMOKE
};

const ST1: (u16, u16) = (0x1d0f, 0x8061);

const ST1_UNIT: u32 = 16_384;

const WINDOW: u64 = 1 << 40;

const STEPS: usize = 600;

fn host(bdf: &str) -> Setup {
    recorded_attach(3, Live::Recorded, bdf)
}

fn st1_facts() -> AttachFacts {
    let stated = facts(BUFFER);
    DeviceAcceptance::form_over(
        DeviceKind::Hdd,
        String::new(),
        String::new(),
        ST1,
        stated,
        true,
    )
    .0
}

#[derive(Debug)]
struct Run {
    failure: Option<SoakFailure>,
    line: String,
    served: bool,
    writes: usize,
    complete: u64,
    published: usize,
    format: Option<FormatId>,
    record: ShardRecord,
    store_kept: bool,
    session: u64,
    drained_close: bool,
}

impl Run {
    fn code(&self, reason: &str) -> bool {
        self.line
            .contains(&format!("\"reason_code\": \"{reason}\""))
    }

    fn drained(&self) -> bool {
        self.drained_close && self.line.contains("\"lifecycle\": \"drained\"")
    }
}

struct Scene<'r, 'c, 's, 'a> {
    soak: SimSoak<'s, 'a>,
    records: &'r mut Renewal<'c>,
}

impl Scene<'_, '_, '_, '_> {
    fn step(&mut self) {
        let _ = self.soak.step_with(Some(&mut *self.records));
    }

    fn until(&mut self, done: impl Fn(&SimSoak<'_, '_>) -> bool) {
        for _ in 0..STEPS {
            if self.soak.failure().is_some() || done(&self.soak) {
                break;
            }
            self.step();
        }
    }
}

struct Opening {
    control: crate::storage::owner_fixture::SimControl,
    bumped: Vec<(std::ffi::OsString, Vec<u8>)>,
    session: u64,
}

fn attached_over<R>(
    setup: &mut Setup,
    device: &Media,
    run: impl FnOnce(Scene<'_, '_, '_, '_>, &Setup, Opening) -> R,
) -> R {
    let _gated = crate::storage::gated();
    let host = setup.host().clone();
    let Recorded { nvme, .. } = recorded(&host, &setup.lock).expect("the mappings");
    let (nvme, reach, prepared, claim) =
        store_prepared(&host, &mut setup.lock, nvme).expect("the admission and the store's open");
    assert_eq!(
        (nvme.kind, nvme.pci, reach),
        (DeviceKind::Hdd, ST1, Reach::Attached)
    );
    let claim = claim.expect("a single-reach open takes the device claim");
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let share = claim.share().expect("a share of the run's claim");
    let attached = SpdkDisk::<Scripted>::attach_mapped(
        &host,
        &setup.lock,
        &Placement,
        &mut registration,
        SPDK,
        (None, &nvme, Some(share)),
    )
    .expect("the soak's attach under the host's local record");
    let record = attached.acceptance();
    assert!(
        record.kind() == DeviceKind::Hdd && record.accepted(),
        "{record}"
    );
    let pair = attached.own();
    assert_eq!(
        pair,
        crate::failover::assignment_tests::record().pair(),
        "the attached driver holds the pair of the host's local record"
    );
    drop(stop(attached, registration, CONFIG.patience).expect("the proven stop"));
    assert!(!scripted_attached(&nvme.bdf));
    let super::store::Opened {
        session,
        mut client,
        read,
        ..
    } = prepared.activate().expect("the bump");
    let bumped = store_files(&setup.state).expect("the soak store behind the bump");
    let (storage, arena) = fixture();
    let (disk, control) = sim_attached(config_for(7), Rc::clone(device), st1_facts());
    control.state_single_reach(pair, reach);
    let clock = OwnerClock {
        strategy: Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        },
        now: Rc::new(std::cell::Cell::new(0)),
    };
    let mut records = Renewal::new(&mut client);
    records.enroll(Some(read));
    let tenured = session.get();
    let authority = tenure(
        bounds_with(limits(), WINDOW, 0),
        session,
        pair,
        Box::new(clock),
        Some(&records),
    );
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
    };
    let opening = Opening {
        control,
        bumped,
        session: tenured,
    };
    run(scene, setup, opening)
}

fn closed(scene: Scene<'_, '_, '_, '_>, setup: &Setup, opening: Opening) -> Run {
    let Scene { soak, .. } = scene;
    let (served, format) = (soak.witnesses().served, soak.volume.format_id());
    let published = soak.published.iter().flatten().count();
    let ended = soak.close();
    let (Closed::Drained(volume) | Closed::Retained(volume)) = &ended.closed;
    let complete = volume.report().complete;
    let text = String::from_utf8(ended.receipt).unwrap();
    Run {
        failure: ended.failure,
        line: text.lines().last().unwrap_or_default().to_owned(),
        served,
        writes: opening.control.accepted(Operation::Write),
        complete,
        published,
        format,
        record: shard_record(&setup.state),
        store_kept: store_files(&setup.state) == Some(opening.bumped),
        session: opening.session,
        drained_close: matches!(ended.closed, Closed::Drained(_)),
    }
}

fn run_over(setup: &mut Setup, device: &Media) -> Run {
    attached_over(setup, device, |mut scene, setup, opening| {
        scene.until(|_| false);
        closed(scene, setup, opening)
    })
}

const REFUSED: Option<SoakFailure> = Some(SoakFailure::Metadata {
    outcome: MetadataOutcome::OtherDevice,
});

fn committed(run: &Run) -> Option<Label> {
    run.format.map(|id| Label {
        state: LabelState::Committed,
        id,
    })
}

fn formatted(setup: &mut Setup, device: &Media) -> Run {
    let fresh = run_over(setup, device);
    assert_eq!(fresh.failure, None, "{fresh:?}");
    assert!(fresh.code("opened fresh") && fresh.drained(), "{fresh:?}");
    assert!(fresh.served, "{fresh:?}");
    assert!(
        fresh.published > 0 && fresh.writes > 2,
        "fills wrote past the two roots: {fresh:?}"
    );
    assert!(
        fresh.complete > 0,
        "a GET of a published object ended whole: {fresh:?}"
    );
    assert!(fresh.format.is_some(), "{fresh:?}");
    assert_eq!(fresh.record.label, committed(&fresh), "{fresh:?}");
    fresh
}

fn opened_cold(setup: &mut Setup, device: &Media, fresh: &Run) -> Run {
    let cold = run_over(setup, device);
    assert_eq!(cold.failure, None, "{cold:?}");
    assert!(cold.code("opened cold") && cold.drained(), "{cold:?}");
    assert!(cold.served && cold.published > 0, "{cold:?}");
    assert_eq!(cold.format, fresh.format, "{cold:?}");
    assert_eq!(cold.record.label, fresh.record.label, "{cold:?}");
    cold
}

fn observed(setup: &mut Setup, device: &Media) -> (Run, bool) {
    let before = device.borrow().clone();
    let run = run_over(setup, device);
    let unchanged = *device.borrow() == before;
    (run, unchanged)
}

fn assert_refused(run: &Run, unchanged: bool, label: Option<Label>, case: &str) {
    assert_eq!(run.failure, REFUSED, "{case}: {run:?}");
    assert!(run.code("MetadataOutcome::OtherDevice"), "{case}: {run:?}");
    assert!(run.drained(), "{case}: a drained close: {run:?}");
    assert_eq!(run.writes, 0, "{case}: no device write: {run:?}");
    assert!(unchanged, "{case}: the device keeps every byte");
    assert!(
        run.store_kept,
        "{case}: behind the bump the store keeps every byte: {run:?}"
    );
    assert_eq!(run.record.label, label, "{case}: the store's label");
    assert!(!run.served && run.published == 0, "{case}: {run:?}");
}

fn refused_with_nothing_written(
    setup: &mut Setup,
    device: &Media,
    label: Option<Label>,
    case: &str,
) -> Run {
    let (run, unchanged) = observed(setup, device);
    assert_refused(&run, unchanged, label, case);
    run
}

#[test]
fn a_soak_formats_fills_reads_and_drains_on_the_simulated_st1_volume_and_its_next_run_opens_cold() {
    let _unit = Unit::hold(ST1_UNIT);
    let mut setup = host("0000:5f:01.0");
    let device = media(MEDIA);
    let fresh = formatted(&mut setup, &device);
    assert_eq!(
        (fresh.record.reach, fresh.record.attempts),
        (Reach::Attached, 1)
    );
    let cold = opened_cold(&mut setup, &device, &fresh);
    assert_eq!(cold.record.attempts, 2, "{cold:?}");
}

#[test]
fn a_second_host_s_soak_over_an_st1_volume_that_a_first_host_s_soak_formatted_ends_other_device_with_nothing_written()
 {
    use std::cmp::Ordering::{Equal, Greater, Less};
    let _unit = Unit::hold(ST1_UNIT);
    for (first_runs, function) in [(1u32, 2), (3, 4)] {
        let mut first = host(&format!("0000:5f:02.{function}"));
        let mut second = host(&format!("0000:5f:02.{}", function + 1));
        let device = media(MEDIA);
        let fresh = formatted(&mut first, &device);
        let mut last = fresh.session;
        for _ in 1..first_runs {
            last = opened_cold(&mut first, &device, &fresh).session;
        }
        let mut sessions = Vec::new();
        for at in 0..first_runs + 2 {
            let case = format!("{first_runs} runs of the first host, run {at} of the second");
            let run = refused_with_nothing_written(&mut second, &device, None, &case);
            assert_eq!(run.record.attempts, at + 1, "{case}: {run:?}");
            sessions.push(run.session.cmp(&last));
        }
        let expected = match first_runs {
            1 => vec![Equal, Greater, Greater],
            _ => vec![Less, Less, Equal, Greater, Greater],
        };
        assert_eq!(
            sessions, expected,
            "the second host's sessions against the first host's last"
        );
        opened_cold(&mut first, &device, &fresh);
        let control = formatted(&mut second, &media(MEDIA));
        assert_ne!(control.format, fresh.format, "{control:?}");
    }
}

#[test]
fn a_second_host_s_soak_over_an_st1_volume_that_a_first_host_s_soak_still_holds_ends_other_device_with_nothing_written()
 {
    let _unit = Unit::hold(ST1_UNIT);
    let (mut first, mut second) = (host("0000:5f:03.0"), host("0000:5f:03.1"));
    let device = media(MEDIA);
    let held = attached_over(&mut first, &device, |mut scene, first, opening| {
        let control = opening.control.clone();
        scene.until(|soak| soak.witnesses().served && control.accepted(Operation::Write) > 8);
        assert_eq!(scene.soak.failure(), None, "premise: the first host serves");
        assert!(
            scene.soak.witnesses().served && control.accepted(Operation::Write) > 8,
            "premise: the first host serves and wrote fills"
        );
        for at in 0..3 {
            let case = format!("the first host's soak open, run {at} of the second");
            let run = refused_with_nothing_written(&mut second, &device, None, &case);
            assert_eq!(run.record.attempts, at + 1, "{case}: {run:?}");
            let against = match at {
                0 => std::cmp::Ordering::Equal,
                _ => std::cmp::Ordering::Greater,
            };
            assert_eq!(
                run.session.cmp(&opening.session),
                against,
                "{case}: the run's session against the open run's: {run:?}"
            );
        }
        scene.until(|_| false);
        closed(scene, first, opening)
    });
    assert_eq!(held.failure, None, "{held:?}");
    assert!(held.drained(), "{held:?}");
    assert_eq!(held.record.label, committed(&held), "{held:?}");
}

fn pending(setup: &Setup) -> Label {
    match shard_record(&setup.state).label {
        Some(label) if label.state == LabelState::Pending => label,
        other => panic!("premise: the first host's shard record holds a pending label: {other:?}"),
    }
}

#[test]
fn a_second_host_s_soak_formats_an_st1_volume_on_which_a_first_host_s_pending_format_landed_no_root_and_the_first_host_then_ends_other_device()
 {
    let _unit = Unit::hold(ST1_UNIT);
    let (mut first, mut second) = (host("0000:5f:05.0"), host("0000:5f:05.1"));
    let device = media(MEDIA);
    let blank = device.borrow().clone();
    let state = first.state.clone();
    attached_over(&mut first, &device, |mut scene, _, _| {
        scene.until(|_| shard_record(&state).label.is_some());
    });
    let label = pending(&first);
    assert!(
        *device.borrow() == blank,
        "premise: no byte of the first host's format landed"
    );
    let other = formatted(&mut second, &device);
    assert_ne!(other.format, Some(label.id), "{other:?}");
    let case = "the first host behind the second host's format";
    refused_with_nothing_written(&mut first, &device, Some(label), case);
}

#[test]
fn a_second_host_s_soak_over_an_st1_volume_that_holds_one_root_of_a_first_host_s_format_beside_an_unwritten_slot_ends_other_device_with_nothing_written()
 {
    let _unit = Unit::hold(ST1_UNIT);
    let (mut first, mut second) = (host("0000:5f:06.0"), host("0000:5f:06.1"));
    let device = media(MEDIA);
    let blank = device.borrow().clone();
    let unit = ST1_UNIT as usize;
    let slots = |media: &[u8]| [media[..unit].to_vec(), media[unit..2 * unit].to_vec()];
    let unwritten = slots(&blank);
    attached_over(&mut first, &device, |mut scene, _, _| {
        scene.until(|_| {
            let landed = slots(&device.borrow());
            landed[0] != unwritten[0] && landed[1] != unwritten[1]
        });
    });
    let label = shard_record(&first.state).label;
    assert!(
        label.is_some(),
        "premise: the first host's store holds a label"
    );
    device.borrow_mut()[unit..2 * unit].copy_from_slice(&unwritten[1]);
    let landed = slots(&device.borrow());
    assert!(
        landed[0] != unwritten[0] && landed[1] == unwritten[1],
        "premise: slot A holds the first host's root and slot B the bytes of the unwritten volume"
    );
    let case = "one root of the first host's format";
    refused_with_nothing_written(&mut second, &device, None, case);
    let finished = run_over(&mut first, &device);
    assert_eq!(finished.failure, None, "{finished:?}");
    assert!(finished.served && finished.drained(), "{finished:?}");
    assert_eq!(finished.record.label, label, "{finished:?}");
}

/// The creator's own cut: its first root landed, its second did not, and its store holds the label `Pending`. A
/// second host refuses that volume with nothing written. The creator's next run finishes the format under the
/// same ID and serves.
#[test]
fn a_creator_cut_between_its_two_roots_finishes_its_own_format_and_a_second_host_refuses_it_ahead_of_that()
 {
    let _unit = Unit::hold(ST1_UNIT);
    let (mut first, mut second) = (host("0000:5f:07.0"), host("0000:5f:07.1"));
    let device = media(MEDIA);
    let blank = device.borrow().clone();
    let unit = ST1_UNIT as usize;
    let written = |media: &Media| {
        let media = media.borrow();
        [0..unit, unit..2 * unit].map(|slot| media[slot.clone()] != blank[slot])
    };
    attached_over(&mut first, &device, |mut scene, _, _| {
        scene.until(|_| written(&device)[0]);
    });
    assert_eq!(
        written(&device),
        [true, false],
        "premise: the first root landed and the second slot is unwritten"
    );
    let label = pending(&first);
    let case = "the creator's first root beside an unwritten slot";
    refused_with_nothing_written(&mut second, &device, None, case);
    let finished = run_over(&mut first, &device);
    assert_eq!(finished.failure, None, "{finished:?}");
    assert!(finished.served && finished.drained(), "{finished:?}");
    assert_eq!(finished.format, Some(label.id), "{finished:?}");
    assert_eq!(finished.record.label, committed(&finished), "{finished:?}");
}

fn the_second_host_s_run_at_a_session_above_the_first_host_s(functions: [u8; 2], plant: bool) {
    let _unit = Unit::hold(ST1_UNIT);
    let [mut first, mut second] = functions.map(|function| host(&format!("0000:5f:04.{function}")));
    let device = media(MEDIA);
    let fresh = formatted(&mut first, &device);
    let case = "at the first host's session";
    let level = refused_with_nothing_written(&mut second, &device, None, case);
    assert_eq!(level.session, fresh.session, "{level:?}");
    let (above, unchanged) = match plant {
        true => {
            let _root = crate::storage::RootPlant::plant();
            planted(BootstrapPlant::LabelUnread, || {
                observed(&mut second, &device)
            })
        }
        false => observed(&mut second, &device),
    };
    assert!(above.session > fresh.session, "{above:?}");
    assert!(
        !(above.failure.is_none() && above.served),
        "the second host's run above the first host's session served on the first host's volume: {above:?}"
    );
    assert_refused(&above, unchanged, None, "above the first host's session");
}

#[test]
fn a_second_host_s_run_at_a_session_above_the_first_host_s_ends_other_device_with_nothing_written()
{
    the_second_host_s_run_at_a_session_above_the_first_host_s([0, 1], false);
}

#[test]
#[should_panic(
    expected = "the second host's run above the first host's session served on the first host's volume"
)]
fn negative_control_a_root_decision_that_ignores_the_label_runs_the_second_host_s_soak_on_the_first_host_s_volume()
 {
    the_second_host_s_run_at_a_session_above_the_first_host_s([2, 3], true);
}
