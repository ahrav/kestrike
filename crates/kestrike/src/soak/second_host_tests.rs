use std::rc::Rc;

use super::bound::{Recorded, SPDK, recorded, store_prepared, tenure};
use super::bound_tests::store_files;
use super::monitor_tests::{SimSoak, fixture};
use super::store::tests::shard_record;
use super::{SMOKE, Soak, SoakConfig, SoakFailure};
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
use crate::storage::gate_fixture::{OwnerClock, Strategy, bounds_with, limits, own};
use crate::storage::volume_fixture::{BUFFER, DEPTH, MEDIA, TICK, Unit, config_for, facts};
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
    reads: usize,
    published: usize,
    format: Option<FormatId>,
    record: ShardRecord,
    store_kept: bool,
    session: u64,
}

impl Run {
    fn code(&self, reason: &str) -> bool {
        self.line
            .contains(&format!("\"reason_code\": \"{reason}\""))
    }

    fn drained(&self) -> bool {
        self.line.contains("\"lifecycle\": \"drained\"")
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
    control.state_single_reach(own(), reach);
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
        own(),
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
    let text = String::from_utf8(ended.receipt).unwrap();
    Run {
        failure: ended.failure,
        line: text.lines().last().unwrap_or_default().to_owned(),
        served,
        writes: opening.control.accepted(Operation::Write),
        reads: opening.control.accepted(Operation::Read),
        published,
        format,
        record: shard_record(&setup.state),
        store_kept: store_files(&setup.state) == Some(opening.bumped),
        session: opening.session,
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
    assert!(fresh.reads > 0, "{fresh:?}");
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

fn refused_with_nothing_written(setup: &mut Setup, device: &Media, case: &str) -> Run {
    let before = device.borrow().clone();
    let run = run_over(setup, device);
    assert_eq!(run.failure, REFUSED, "{case}: {run:?}");
    assert!(run.code("MetadataOutcome::OtherDevice"), "{case}: {run:?}");
    assert_eq!(run.writes, 0, "{case}: no device write: {run:?}");
    assert!(
        *device.borrow() == before,
        "{case}: the device keeps every byte"
    );
    assert!(
        run.store_kept,
        "{case}: behind the bump the store keeps every byte: {run:?}"
    );
    assert_eq!(run.record.label, None, "{case}: the store holds no label");
    assert!(!run.served && run.published == 0, "{case}: {run:?}");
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
            let run = refused_with_nothing_written(&mut second, &device, &case);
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
            let run = refused_with_nothing_written(&mut second, &device, &case);
            assert_eq!(run.record.attempts, at + 1, "{case}: {run:?}");
        }
        scene.until(|_| false);
        closed(scene, first, opening)
    });
    assert_eq!(held.failure, None, "{held:?}");
    assert!(held.drained(), "{held:?}");
    assert_eq!(held.record.label, committed(&held), "{held:?}");
}

fn the_second_host_s_run_at_a_session_above_the_first_host_s(functions: [u8; 2]) {
    let _unit = Unit::hold(ST1_UNIT);
    let [mut first, mut second] = functions.map(|function| host(&format!("0000:5f:04.{function}")));
    let device = media(MEDIA);
    let fresh = formatted(&mut first, &device);
    let level = run_over(&mut second, &device);
    assert_eq!(level.session, fresh.session, "{level:?}");
    let above =
        refused_with_nothing_written(&mut second, &device, "above the first host's session");
    assert!(above.session > fresh.session, "{above:?}");
}

#[test]
fn a_second_host_s_run_at_a_session_above_the_first_host_s_ends_other_device_with_nothing_written()
{
    the_second_host_s_run_at_a_session_above_the_first_host_s([0, 1]);
}

#[test]
#[should_panic(expected = "left: None")]
fn negative_control_a_root_decision_that_ignores_the_label_runs_the_second_host_s_soak_on_the_first_host_s_volume()
 {
    let _plant = crate::storage::RootPlant::plant();
    the_second_host_s_run_at_a_session_above_the_first_host_s([2, 3]);
}
