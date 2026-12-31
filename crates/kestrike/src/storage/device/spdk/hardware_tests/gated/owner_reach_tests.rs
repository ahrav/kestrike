use super::super::cell::cap::Capped;
use super::super::cell::device::asked_of;
use super::super::cell::measure::Stopped;
use super::super::cell::owner::{CellRig, Opened, Refused, Shape, variant};
use super::super::cell::sim::Sim;
use super::owner::{
    Admitting, Attacher, BOUNDS, Inside, RESTART_PLAYED, RESTART_REFUSED, Restarting,
    SHAPE_REFUSED, Stored, admitting, shaped,
};
use super::owner_tests::{
    Made, PATTERN, Run, alone as reached, entry, record, rig, shape, shard_record, tenured_by,
    widened,
};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::bind::{DeviceKind, FreshRecords, NvmeBinding};
use crate::failover::admission::AdmissionError;
use crate::failover::evidence::Pair;
use crate::failover::records::{LabelState, Reach, ShardRecord};
use crate::failover::restart::LocalSource;
use crate::failover::single_reach::HoldSource;
use crate::host::fencer::Admit;
use crate::host::incarnation::Single;
use crate::storage::SpdkAttachError;
use crate::storage::device::sim::SimDisk;
use crate::storage::device::spdk::connect::{Compared, FreshAdmission};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Key;
use crate::storage::{Operation, ReservationLimits};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

pub(super) struct Alone {
    mapped: Result<Option<NvmeBinding>, String>,
    stated: Option<Reach>,
    restarts: u32,
    at_restart: Option<Box<dyn FnMut()>>,
    rig_bound: bool,
    refusals: Option<Rc<RefCell<Vec<String>>>>,
    freshes: u32,
    /// `asked` records the queue-pair count requested at the latest fresh start.
    asked: Option<u32>,
    shaped: bool,
}

impl<'a> Inside<'a, Sim<'a>> for Alone {
    type Inner = SimDisk;

    fn limits(&self) -> ReservationLimits {
        ReservationLimits::new(8, 2, 1_000_000, 1_000_000).unwrap()
    }

    fn issued(&self, _: &Sim<'a>, caller: Pair) -> Pair {
        caller
    }

    fn gated(&mut self, rig: &mut Sim<'a>) -> Result<Capped<SimDisk>, Refused> {
        let capped = rig.driver()?;
        if let (Some(reach), Some(control)) = (self.stated, rig.control()) {
            control.state_single_reach(crate::failover::fresh::tests::own(), reach);
        }
        Ok(capped)
    }

    fn binds(&self, _: &Sim<'a>, _: &FreshRecords<'_>) -> Result<(), String> {
        Ok(())
    }

    fn unproven(&self, _: &Sim<'a>) -> bool {
        false
    }

    fn wrap(&mut self, capped: Capped<SimDisk>, _: Pair) -> Capped<SimDisk> {
        capped
    }

    fn unwrap(&mut self, disk: Capped<SimDisk>) -> Capped<SimDisk> {
        disk
    }

    fn single<'s>(
        &self,
        rig: &Sim<'a>,
        local: &FreshRecords<'s>,
    ) -> Result<Option<Single<'s>>, String> {
        let depth = rig.planner().table_depth;
        let Some(mapped) = self.mapped.clone()? else {
            return Ok(None);
        };
        let Some(refusals) = self.refusals.clone() else {
            return Ok(Some(assumed(local.lock, mapped, depth)));
        };
        let Single { mapped, mut admit } = admitting(mapped, local, depth);
        let admit = Box::new(move |reach| {
            admit(reach).inspect_err(|refusal| refusals.borrow_mut().push(format!("{refusal:?}")))
        });
        Ok(Some(Single { mapped, admit }))
    }

    fn fresh(
        &mut self,
        rig: &mut Sim<'a>,
        _: &FreshRecords<'_>,
        (admission, _): Admitting,
        storage: &Stored,
    ) -> Result<(Capped<SimDisk>, Attacher), Refused> {
        self.freshes += 1;
        self.asked = Some(admission.queue_pairs());
        let started = self.gated(rig).map(|disk| (disk, Attacher::Rig))?;
        match self.shaped {
            true => shaped(rig, started, storage),
            false => Ok(started),
        }
    }

    fn restart(
        &mut self,
        rig: &mut Sim<'a>,
        local: &FreshRecords<'_>,
        (record, reach, entry): Restarting<'_>,
        storage: &Stored,
    ) -> Result<(Capped<SimDisk>, Attacher), Refused> {
        self.restarts += 1;
        if self.rig_bound {
            return self.gated(rig).map(|disk| (disk, Attacher::Rig));
        }
        if let Some(hook) = self.at_restart.as_mut() {
            hook();
        }
        let own = record.pair();
        admitted(local, (record, reach, entry))?;
        let capped = rig.driver()?;
        if let Some(control) = rig.control() {
            control.state_single_reach(own, reach);
        }
        let started = (capped, Attacher::Cache(Compared::assumed()));
        match self.shaped {
            true => shaped(rig, started, storage),
            false => Ok(started),
        }
    }
}

impl Made for Alone {
    fn made() -> Self {
        alone(&reached().expect("a case that names the device's kind"))
    }
}

fn assumed(lock: &crate::bind::OwnerLock, mapped: NvmeBinding, depth: u16) -> Single<'_> {
    let entry = mapped.clone();
    let admit: Admit<'_> = Box::new(move |_| {
        let locked = lock.mappings().ok().and_then(|mappings| mappings.nvme);
        if locked.as_ref() != Some(&entry) {
            return Err(SpdkAttachError::Authority(AdmissionError::Binding));
        }
        let record = LocalSource::local(lock)
            .map_err(|_| SpdkAttachError::Authority(AdmissionError::Record))?;
        let authority = crate::bind::AttachAuthority::of(record, entry.clone());
        let pairs = crate::storage::AttachShape::queue_pairs(entry.kind);
        Ok(FreshAdmission::of(authority, asked_of(depth, Some(pairs))))
    });
    Single { mapped, admit }
}

pub(super) fn reach_of(mapped: &NvmeBinding) -> Reach {
    crate::bind::identity_reach(mapped.kind, mapped.pci)
}

pub(super) fn bound(mapped: &NvmeBinding) -> Setup {
    let setup = owner_setup();
    let mappings = crate::bind::Mappings {
        nvme: Some(mapped.clone()),
        ..crate::bind::mappings_tests::sample(None)
    };
    mappings.write(&setup.state.join("mappings")).unwrap();
    setup
}

pub(super) fn alone(mapped: &NvmeBinding) -> Alone {
    Alone {
        mapped: Ok(Some(mapped.clone())),
        stated: Some(reach_of(mapped)),
        restarts: 0,
        at_restart: None,
        rig_bound: false,
        refusals: None,
        freshes: 0,
        asked: None,
        shaped: false,
    }
}

/// The admission that the cache's restart attach runs ahead of its connect, over `held`.
fn admitted(local: &FreshRecords<'_>, held: Restarting<'_>) -> Result<(), Refused> {
    let (record, reach, entry) = held;
    let single = Some((reach, entry));
    let admitted = crate::storage::device::spdk::disk::restart_authority(
        local.host, local.lock, record, single,
    );
    admitted.map(drop).map_err(|error| Refused {
        reason: Some(format!("{RESTART_REFUSED}: {error:?}")),
        ..Refused::new(variant(&error))
    })
}

#[test]
fn a_tenure_whose_mappings_do_not_read_is_refused_and_seeds_no_shard_record() {
    let kind = DeviceKind::Nvme;
    let mapped = entry(kind);
    let _supplied = crate::storage::device::assume_supplies(kind);
    let setup = bound(&mapped);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let mut inside = Alone {
        mapped: Err("mappings Unread".to_owned()),
        ..alone(&mapped)
    };
    let refused = tenured_by(&mut rig, &mut inside, &setup, Run::of(1));
    assert_eq!(
        (
            refused.open,
            refused.code.as_str(),
            refused.reason.as_deref()
        ),
        (Opened::Refused, "binding", Some("mappings Unread"))
    );
    assert_eq!(drivers.get(), 0, "no driver started");
    let (mut client, (shard, ..)) = crate::soak::gated_client(&setup.lock).unwrap();
    let seeded = client.read::<ShardRecord>(Key::Shard(shard));
    assert!(seeded.is_err(), "the store holds a shard record");
}

#[test]
fn an_empty_store_over_a_device_one_host_reaches_opens_fresh_under_its_reach_and_reopens_warm() {
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let mapped = entry(kind);
        let reach = reach_of(&mapped);
        assert_ne!(reach, Reach::Shared, "{kind:?}: premise");
        let _supplied = crate::storage::device::assume_supplies(kind);
        let setup = bound(&mapped);
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, drivers) = rig(&arena);
        let mut inside = alone(&mapped);
        let first = tenured_by(&mut rig, &mut inside, &setup, Run::of(1));
        assert_eq!(
            (first.open, first.code.as_str(), &first.stopped),
            (Opened::Cold, "opened fresh", &Stopped::Clean),
            "{kind:?}: a driver with no reservation command serves the sequence: {:?}",
            first.reason
        );
        assert_eq!((rig.stops, drivers.get()), (1, 1), "{kind:?}");
        let seeded = shard_record(&setup);
        assert_eq!((seeded.reach, seeded.attempts), (reach, 1), "{kind:?}");
        let own = crate::failover::fresh::tests::local_record();
        let instance = crate::failover::attachments::InstanceId::new(&own.binding().instance);
        let named = super::owner_tests::first_attach(&setup).instance;
        assert!(
            instance.is_some() && named == instance,
            "{kind:?}: {named:?}"
        );
        assert_eq!(
            seeded.label.map(|label| label.state),
            Some(LabelState::Committed),
            "{kind:?}: the product wrote the label"
        );
        let named = seeded.checkpoint.expect("the open follows a publication");
        let open = record(&setup, "cell-open.1");
        assert_eq!(open["session"].as_u64(), Some(named.session), "{kind:?}");
        let local = crate::failover::restart::LocalSource::local(&setup.lock).unwrap();
        assert_eq!(setup.lock.held(&local), Ok(false), "{kind:?}: the hold");

        let second = tenured_by(&mut rig, &mut inside, &setup, Run::of(2));
        assert_eq!(
            (second.open, second.code.as_str(), &second.stopped),
            (Opened::Warm, "opened warm", &Stopped::Clean),
            "{kind:?}: {:?}",
            second.reason
        );
        assert_eq!((rig.stops, drivers.get()), (2, 2), "{kind:?}");
        let reopened = shard_record(&setup);
        assert_eq!(
            (reopened.reach, reopened.attempts, reopened.label),
            (reach, 2, seeded.label),
            "{kind:?}"
        );
    }
}

#[test]
fn a_store_whose_record_has_another_reach_than_the_bound_device_is_refused_with_no_driver() {
    let rows = [
        (DeviceKind::Nvme, Reach::Shared),
        (DeviceKind::Nvme, reach_of(&entry(DeviceKind::Hdd))),
        (DeviceKind::Hdd, reach_of(&entry(DeviceKind::Nvme))),
    ];
    for (kind, recorded) in rows {
        let mapped = entry(kind);
        assert_ne!(reach_of(&mapped), recorded, "{kind:?}: premise");
        let _supplied = crate::storage::device::assume_supplies(kind);
        let setup = bound(&mapped);
        super::owner_tests::seeded_for(&setup, |record| record.reach = recorded, true);
        let local = setup.state.join(crate::bind::AUTHORITY_NAME);
        let before = std::fs::read(&local).unwrap();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, drivers) = rig(&arena);
        let refused = tenured_by(&mut rig, &mut alone(&mapped), &setup, Run::of(1));
        let code = format!("Exit::Refused SingleReach(Reach({recorded:?}))");
        assert_eq!(
            (refused.open, refused.code.as_str()),
            (Opened::Refused, code.as_str()),
            "{kind:?}"
        );
        assert_eq!(drivers.get(), 0, "{kind:?}: no driver started");
        assert_eq!(shard_record(&setup).attempts, 0, "{kind:?}");
        assert_eq!(std::fs::read(&local).unwrap(), before, "{kind:?}");
    }
}

pub(super) fn rebound(setup: &Setup, mapped: &NvmeBinding) {
    let mappings = crate::bind::Mappings {
        nvme: Some(mapped.clone()),
        ..crate::bind::mappings_tests::sample(None)
    };
    mappings.write(&setup.state.join("mappings")).unwrap();
}

#[test]
fn a_device_whose_locked_entry_is_another_than_the_one_handed_is_refused_ahead_of_the_bump() {
    let kind = DeviceKind::Nvme;
    let mapped = entry(kind);
    let other = NvmeBinding {
        nsid: mapped.nsid + 1,
        ..mapped.clone()
    };
    let _supplied = crate::storage::device::assume_supplies(kind);
    let arena = shape().arena(TestPlatform::heap(4096));

    let setup = bound(&other);
    let (mut blank, unstarted) = rig(&arena);
    let fresh = tenured_by(&mut blank, &mut alone(&mapped), &setup, Run::of(1));
    assert_eq!(fresh.open, Opened::Refused, "{fresh:?}");
    assert_eq!(fresh.code, "Exit::Rerun Unactivated", "the admission");
    assert_eq!((unstarted.get(), shard_record(&setup).attempts), (0, 0));

    let setup = bound(&mapped);
    let (mut sim, drivers) = rig(&arena);
    let mut inside = alone(&mapped);
    let served = tenured_by(&mut sim, &mut inside, &setup, Run::of(1));
    assert_eq!(served.open, Opened::Cold, "premise: {served:?}");
    rebound(&setup, &other);
    let restart = tenured_by(&mut sim, &mut inside, &setup, Run::of(2));
    assert_eq!(
        (restart.open, restart.code.as_str()),
        (Opened::Refused, "binding"),
        "the connect: {restart:?}"
    );
    assert_eq!((drivers.get(), shard_record(&setup).attempts), (1, 1));
}

fn plays(setup: &Setup, ordinal: u64) -> serde_json::Value {
    record(setup, &format!("cell-gated.{ordinal}"))["played"].clone()
}

/// A restart over a device that one host reaches takes its driver through the admission of the cache's restart
/// attach, and its first medium command follows the gate pass: the simulated device refuses each command ahead
/// of the pass and counts none. A fresh start keeps the rig's bind. A connect that keeps the rig's bind for
/// the restart calls no `restart` here, and states the play in the record of its start.
#[test]
fn a_restart_attaches_through_the_cache_and_sends_its_first_medium_command_behind_the_gate_pass() {
    use crate::storage::device::sim::{Origin, SimControl};
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let mapped = entry(kind);
        let _supplied = crate::storage::device::assume_supplies(kind);
        let setup = bound(&mapped);
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let controls: Rc<RefCell<Vec<SimControl>>> = Rc::default();
        let kept = Rc::clone(&controls);
        rig.watch = Some(Box::new(move |control| {
            kept.borrow_mut().extend(control.cloned());
        }));
        let mut inside = alone(&mapped);
        let first = tenured_by(&mut rig, &mut inside, &setup, Run::of(1));
        assert_eq!(first.open, Opened::Cold, "{kind:?}: {first:?}");
        assert_eq!(inside.restarts, 0, "{kind:?}: a fresh start's bind");
        assert_eq!(plays(&setup, 1), json!(["attachment-listing"]), "{kind:?}");

        let second = tenured_by(&mut rig, &mut inside, &setup, Run::of(2));
        assert_eq!(
            (second.open, second.code.as_str(), &second.stopped),
            (Opened::Warm, "opened warm", &Stopped::Clean),
            "{kind:?}: {:?}",
            second.reason
        );
        assert_eq!(inside.restarts, 1, "{kind:?}: the restart's attach");
        assert_eq!(
            plays(&setup, 2),
            json!(["attachment-listing"]),
            "{kind:?}: the record states no play of the restart attach"
        );
        let controls = controls.borrow();
        let [_, restarted] = controls.as_slice() else {
            panic!("{kind:?}: one driver a tenure: {}", controls.len());
        };
        assert_eq!(
            restarted.refused(Origin::Model),
            0,
            "{kind:?}: no command reached the device ahead of the gate pass"
        );
        assert_eq!(
            restarted.admissions(),
            1,
            "{kind:?}: the sequence's gate pass"
        );
        let read = restarted.accepted(Operation::Read);
        assert!(read > 0, "{kind:?}: the warm load read the medium");
    }
}

/// The start's record of a restart whose driver came from the rig's own bind states that play.
#[test]
fn a_restart_that_keeps_the_rig_s_bind_states_the_play_in_its_start_s_record() {
    let kind = DeviceKind::Nvme;
    let mapped = entry(kind);
    let _supplied = crate::storage::device::assume_supplies(kind);
    let setup = bound(&mapped);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut inside = Alone {
        rig_bound: true,
        ..alone(&mapped)
    };
    let first = tenured_by(&mut rig, &mut inside, &setup, Run::of(1));
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    assert_eq!(plays(&setup, 1), json!(["attachment-listing"]));
    let second = tenured_by(&mut rig, &mut inside, &setup, Run::of(2));
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    assert_eq!(inside.restarts, 1);
    assert_eq!(
        plays(&setup, 2),
        json!(["attachment-listing", RESTART_PLAYED])
    );
}

/// The attach's admission refuses a local record of another volume than the mappings', a handed entry that
/// is another than the mappings', and a reach that is another than the entry's or shared, each with no
/// driver started, so with no command sent. A restart whose mappings change behind the connect's own
/// comparison ends refused, and its open names the attach and its refusal.
#[test]
fn a_local_record_an_entry_or_a_reach_that_disagrees_is_refused_by_the_attach_with_no_driver() {
    use crate::failover::record::Binding;
    use crate::failover::restart::LocalSource;
    let kind = DeviceKind::Nvme;
    let mapped = entry(kind);
    let reach = reach_of(&mapped);
    let _supplied = crate::storage::device::assume_supplies(kind);
    let setup = bound(&mapped);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut sim, drivers) = rig(&arena);
    let local = crate::bind::authority_tests::owner_records(&setup);
    let held = || LocalSource::local(&setup.lock).unwrap();
    assert_eq!(admitted(&local, (held(), reach, &mapped)).ok(), Some(()));
    let moved = {
        let own = held();
        let binding = Binding {
            volume: "vol-0fedcba9876543210".to_owned(),
            ..own.binding().clone()
        };
        super::authority::record(binding, own.pair())
    };
    let other = NvmeBinding {
        nsid: mapped.nsid + 1,
        ..mapped.clone()
    };
    let rows = [
        ("a record of another volume", moved, reach, &mapped),
        ("another entry than the mappings'", held(), reach, &other),
        (
            "another reach than the entry's",
            held(),
            reach_of(&entry(DeviceKind::Hdd)),
            &mapped,
        ),
        ("a shared reach", held(), Reach::Shared, &mapped),
    ];
    let named = format!("{RESTART_REFUSED}: Authority(Binding)");
    let serial = shape();
    let wide = widened(&serial);
    let sized = super::sizing::sized(&wide, PATTERN, &BOUNDS).unwrap();
    let storage = super::sizing::storage(&wide, PATTERN, &sized.layout).unwrap();
    for (arm, record, reach, entry) in rows {
        let held = (record, reach, entry);
        let refused = alone(&mapped).restart(&mut sim, &local, held, &storage);
        let Err(refused) = refused else {
            panic!("{arm}: admitted");
        };
        assert_eq!(
            (refused.code.as_str(), refused.reason.as_deref()),
            ("Authority", Some(named.as_str())),
            "{arm}"
        );
        assert_eq!(drivers.get(), 0, "{arm}: no driver started");
        assert!(sim.control().is_none(), "{arm}");
    }

    let mut inside = alone(&mapped);
    let served = tenured_by(&mut sim, &mut inside, &setup, Run::of(1));
    assert_eq!(served.open, Opened::Cold, "premise: {served:?}");
    let path = setup.state.join("mappings");
    inside.at_restart = Some(Box::new(move || {
        let mappings = crate::bind::Mappings {
            nvme: Some(other.clone()),
            ..crate::bind::mappings_tests::sample(None)
        };
        mappings.write(&path).unwrap();
    }));
    let restart = tenured_by(&mut sim, &mut inside, &setup, Run::of(2));
    assert_eq!(
        (restart.open, restart.code.as_str(), &restart.stopped),
        (Opened::Refused, "Authority", &Stopped::Clean),
        "{restart:?}"
    );
    assert_eq!(restart.reason.as_deref(), Some(named.as_str()));
    assert_eq!(inside.restarts, 1);
    assert_eq!(drivers.get(), 1, "the refused restart started no driver");
    let open = record(&setup, "cell-open.2");
    assert_eq!(
        (&open["open"], &open["reason_code"]),
        (&json!("refused"), &json!("Authority"))
    );
}

const KEY: [u8; 32] = [5; 32];

fn prepared(row: usize, bdf: &str) -> Setup {
    use super::authority::{Assigned, assigned};
    let mut setup = crate::storage::device::spdk::attach_tests::recorded_owner_attach(row, bdf);
    for name in ["host.key", "assignment", "authority"] {
        std::fs::remove_file(setup.state.join(name)).unwrap();
    }
    let mapped = setup.lock.mappings().unwrap().nvme.unwrap();
    let signed = Assigned::new("us-east-1a".to_owned(), reach_of(&mapped)).unwrap();
    let record = crate::failover::fresh::tests::local_record();
    let laid = assigned(&mut setup.lock, &record, (&signed, &KEY));
    assert_eq!(laid, Ok(()));
    setup
}

#[test]
fn the_cache_s_admission_refuses_another_volume_s_assignment_and_a_missing_one_ahead_of_the_bump() {
    use std::os::unix::fs::PermissionsExt;
    let other = |setup: &Setup| {
        let path = setup.state.join("assignment");
        let laid = setup.lock.verified_assignment().unwrap();
        let moved = crate::failover::assignment::Assignment {
            volume: "vol-0fffffffffffffff0".to_owned(),
            ..laid.fields().clone()
        };
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, moved.sign(&KEY).unwrap()).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    };
    let missing = |setup: &Setup| {
        std::fs::remove_file(setup.state.join("assignment")).unwrap();
    };
    let laid = |_: &Setup| {};
    type Change<'c> = &'c dyn Fn(&Setup);
    let cases: [(Change<'_>, Option<&str>); 3] = [
        (&other, Some("Authority(Volume)")),
        (&missing, Some("Authority(Assignment(Length))")),
        (&laid, None),
    ];
    let rows = [
        (DeviceKind::Nvme, 1, "0000:6d:10.1"),
        (DeviceKind::Hdd, 3, "0000:6d:10.3"),
    ];
    for (kind, row, bdf) in rows {
        let _supplied = crate::storage::device::assume_supplies(kind);
        let arena = shape().arena(TestPlatform::heap(4096));
        for (change, refusal) in cases {
            let setup = prepared(row, bdf);
            let mapped = setup.lock.mappings().unwrap().nvme.unwrap();
            assert_eq!(mapped.kind, kind, "premise");
            change(&setup);
            let refusals = Rc::new(RefCell::new(Vec::new()));
            let mut inside = Alone {
                refusals: Some(Rc::clone(&refusals)),
                ..alone(&mapped)
            };
            let (mut rig, drivers) = rig(&arena);
            let tenured = tenured_by(&mut rig, &mut inside, &setup, Run::of(1));
            let ended = (tenured.open, tenured.code.as_str());
            let started = (drivers.get(), inside.freshes, inside.restarts);
            let bumps = shard_record(&setup).attempts;
            let row = format!("{kind:?}, {refusal:?}: {tenured:?}");
            match refusal {
                Some(refusal) => {
                    assert_eq!(ended, (Opened::Refused, "Exit::Rerun Unactivated"), "{row}");
                    assert_eq!(*refusals.borrow(), [refusal], "{row}");
                    assert_eq!((started, bumps), ((0, 0, 0), 0), "{row}");
                    assert_eq!(inside.asked, None, "{row}");
                }
                None => {
                    assert_eq!(ended, (Opened::Cold, "opened fresh"), "{row}");
                    assert!(refusals.borrow().is_empty(), "{row}");
                    assert_eq!((started, bumps), ((1, 1, 0), 1), "{row}");
                    let pairs = match kind {
                        DeviceKind::Nvme => 2,
                        _ => 1,
                    };
                    assert_eq!(
                        inside.asked,
                        Some(pairs),
                        "{row}: the admission asks the pairs of the entry's kind"
                    );
                }
            }
        }
    }
}

const SHAPES: [(DeviceKind, [u32; 7]); 2] = [
    (DeviceKind::Nvme, [168, 168, 1, 131_072, 192, 1, 131_072]),
    (DeviceKind::Hdd, [8, 8, 0, 262_144, 48, 1, 262_144]),
];

fn members(shape: &Shape) -> [u32; 7] {
    let values = shape.values();
    [
        values.read_ops,
        values.read_commands,
        u32::from(values.read_ahead),
        values.buffer_bytes,
        u32::from(values.table_depth),
        values.metadata_commands,
        values.write_join,
    ]
}

#[test]
fn a_thread_that_selected_a_single_host_kind_sizes_its_tenure_under_that_kind_s_attach_shape() {
    assert_eq!(super::sizing::selected(), None);
    let unselected = super::sizing::kinded(shape()).unwrap();
    assert_eq!(
        unselected,
        shape(),
        "a thread with no selection keeps the exercise's shape"
    );
    for (kind, shape_of_kind) in SHAPES {
        let _labelled = crate::storage::device::assume_label(kind);
        assert_eq!(super::sizing::selected(), Some(kind));
        let kinded = super::sizing::kinded(shape()).unwrap();
        assert_eq!(members(&kinded), shape_of_kind, "{kind:?}");
        let rest = Shape {
            record: None,
            ..kinded
        };
        assert_eq!(rest, shape(), "{kind:?}: the record alone changes");
    }
    assert_eq!(super::sizing::selected(), None);
}

/// The facts of a device of `kind` whose largest transfer is `transfer` bytes.
pub(super) fn facts_of(
    kind: DeviceKind,
    capacity: u64,
    transfer: u32,
) -> Option<crate::storage::AttachFacts> {
    let facts = crate::storage::volume_fixture::facts_for(capacity, transfer);
    Some(crate::storage::AttachFacts { kind, ..facts })
}

pub(super) fn checking(mapped: &NvmeBinding) -> Alone {
    Alone {
        shaped: true,
        ..alone(mapped)
    }
}

fn grouped(value: u32) -> String {
    let digits = value.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

#[test]
fn the_guide_s_table_of_shapes_and_its_counts_of_puts_are_the_host_s_plan_s() {
    assert_eq!(
        [0, 999, 1000, 131_072, 1_048_576].map(grouped),
        ["0", "999", "1,000", "131,072", "1,048,576"]
    );
    let guide = include_str!("guide.md");
    let flowed = guide.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut counts = Vec::new();
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let _labelled = crate::storage::device::assume_label(kind);
        let kinded = super::sizing::kinded(shape()).unwrap();
        let [ops, commands, ahead, bytes, depth, metadata, join] = members(&kinded).map(grouped);
        let row = format!(
            "| `{kind}` | {ops} | {commands} | {ahead} | {bytes} | {depth} | {metadata} | {join} |\n"
        );
        assert_eq!(guide.matches(&row).count(), 1, "{row}");
        let word = kind.to_string();
        let puts = super::super::cell::binding::puts(&word, None).unwrap();
        let puts = puts.expect("the plan's PUTs");
        let buffers = kinded.values().write_buffers.expect("the plan's buffers");
        assert!(
            puts < buffers,
            "{kind}: {puts} PUTs beside {buffers} buffers"
        );
        assert_eq!(
            super::sizing::planned_puts(u32::MAX, Some((&word, puts))),
            Ok(puts)
        );
        counts.push(format!(
            "{puts} on `{kind}` beside {buffers} receive-write buffers"
        ));
    }
    let sentence = format!("that plan: {}. A wider workload", counts.join(" and "));
    assert_eq!(flowed.matches(&sentence).count(), 1, "{sentence}");
}

#[test]
fn a_gated_tenure_s_puts_are_its_width_within_the_least_and_the_plan_s_and_a_plan_below_the_least_is_refused()
 {
    use super::sizing::planned_puts;
    let least = crate::net::owner_tests::OWNER.put.puts;
    assert_eq!(least, 2, "premise: the standard test owner's PUT cap");
    for (width, planned, puts) in [
        (0, None, 2),
        (1, None, 2),
        (8, None, 8),
        (33, None, 33),
        (1, Some(4), 2),
        (4, Some(4), 4),
        (8, Some(4), 4),
        (8, Some(7), 7),
        (8, Some(32), 8),
        (8, Some(2), 2),
    ] {
        let planned = planned.map(|puts| ("hdd", puts));
        assert_eq!(
            planned_puts(width, planned),
            Ok(puts),
            "{width} {planned:?}"
        );
    }
    for width in [1, 2, 8] {
        for planned in [0, 1] {
            let refused = planned_puts(width, Some(("hdd", planned))).unwrap_err();
            assert_eq!(
                refused,
                format!(
                    "puts: the host's plan admits {planned} PUTs in flight on the kind hdd, below the 2 that a gated owner's endpoint holds at the least"
                ),
                "{width}"
            );
        }
    }
    assert_eq!(super::sizing::selected(), None);
    assert_eq!(super::sizing::puts_in_flight(8), Ok(8));
    assert_eq!(super::sizing::puts_in_flight(1), Ok(2));
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let _labelled = crate::storage::device::assume_label(kind);
        let planned = super::super::cell::binding::puts(&kind.to_string(), None).unwrap();
        let planned = planned.expect("the plan's PUTs");
        assert!(planned >= least, "{kind}: the plan's {planned} PUTs");
        for width in [1, 8, 1024] {
            let held = super::sizing::puts_in_flight(width);
            assert_eq!(held, Ok(width.clamp(least, planned)), "{kind} {width}");
        }
    }
    let command = include_str!("commands.rs");
    let taken = "    let puts = sizing::puts_in_flight(width).map_err(|why| {\n";
    assert_eq!(command.matches(taken).count(), 1);
    let handed = "    let wide = Wide {\n        shape: &shape,\n        width: puts,\n        cut: \
                  cut.map(|(_, fills)| fills),\n    };\n";
    assert_eq!(command.matches(handed).count(), 1);
    assert_eq!(command.matches("    Ok((pattern, puts))\n").count(), 1);
}

#[test]
fn a_tenure_that_kept_its_default_shape_ends_with_the_shape_s_refusal_and_a_proven_stop() {
    for (kind, shape_of_kind) in SHAPES {
        let mapped = entry(kind);
        let _supplied = crate::storage::device::assume_supplies(kind);
        let checking = |mapped: &NvmeBinding| Alone {
            shaped: true,
            ..alone(mapped)
        };

        let setup = bound(&mapped);
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, drivers) = rig(&arena);
        rig.facts = Some(match kind {
            DeviceKind::Nvme => |capacity| facts_of(DeviceKind::Nvme, capacity, 16_384),
            _ => |capacity| facts_of(DeviceKind::Hdd, capacity, 16_384),
        });
        let refused = tenured_by(&mut rig, &mut checking(&mapped), &setup, Run::of(1));
        assert_eq!(
            (refused.open, refused.code.as_str(), &refused.stopped),
            (Opened::Refused, SHAPE_REFUSED, &Stopped::Clean),
            "{kind:?}: {refused:?}"
        );
        let departs = format!(
            "Departs {{ member: ReadOps, held: 4, shape: {} }}",
            shape_of_kind[0]
        );
        assert_eq!(refused.reason, Some(departs), "{kind:?}");
        assert_eq!((drivers.get(), rig.stops), (1, 1), "{kind:?}");
        assert_eq!(SHAPE_REFUSED, "attach-shape");

        let kinded = super::sizing::kinded(shape()).unwrap();
        assert_eq!(members(&kinded), shape_of_kind, "{kind:?}: premise");
        let setup = bound(&mapped);
        let arena = kinded.arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &kinded);
        rig.facts = Some(match kind {
            DeviceKind::Nvme => |capacity| facts_of(DeviceKind::Nvme, capacity, 131_072),
            _ => |capacity| facts_of(DeviceKind::Hdd, capacity, 262_144),
        });
        let mut inside = checking(&mapped);
        for (ordinal, opened) in [
            (1, (Opened::Cold, "opened fresh")),
            (2, (Opened::Warm, "opened warm")),
        ] {
            let run = Run {
                shape: kinded.clone(),
                ..Run::of(ordinal)
            };
            let served = tenured_by(&mut rig, &mut inside, &setup, run);
            assert_eq!(
                (served.open, served.code.as_str()),
                opened,
                "{kind:?}, start {ordinal}: {served:?}"
            );
            assert_eq!(served.stopped, Stopped::Clean, "{kind:?}, start {ordinal}");
        }
        assert_eq!((inside.freshes, inside.restarts), (1, 1), "{kind:?}");
    }
}

fn granting(capacity: u64, pairs: u32) -> Option<crate::storage::AttachFacts> {
    let mut facts = facts_of(DeviceKind::Nvme, capacity, 131_072)?;
    facts.identify.grant(crate::storage::QueueGrant {
        entries: 128,
        commands: 96,
        pairs,
        part: 131_072,
    });
    Some(facts)
}

/// Each start record states 2 pairs requested and the granted `pairs`; a grant of one pair opens and stops clean.
#[test]
fn the_record_of_a_start_states_the_pairs_asked_and_the_pairs_granted_and_one_of_two_serves() {
    let kind = DeviceKind::Nvme;
    let mapped = entry(kind);
    let _supplied = crate::storage::device::assume_supplies(kind);
    let kinded = super::sizing::kinded(shape()).unwrap();
    type Facts = fn(u64) -> Option<crate::storage::AttachFacts>;
    let rows: [(u32, Facts); 2] = [
        (2, |capacity| granting(capacity, 2)),
        (1, |capacity| granting(capacity, 1)),
    ];
    for (pairs, facts) in rows {
        let setup = bound(&mapped);
        let arena = kinded.arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &kinded);
        rig.facts = Some(facts);
        let mut inside = Alone {
            shaped: true,
            ..alone(&mapped)
        };
        for (ordinal, opened) in [
            (1, (Opened::Cold, "opened fresh")),
            (2, (Opened::Warm, "opened warm")),
        ] {
            let run = Run {
                shape: kinded.clone(),
                ..Run::of(ordinal)
            };
            let served = tenured_by(&mut rig, &mut inside, &setup, run);
            let row = format!("{pairs} granted, start {ordinal}: {served:?}");
            assert_eq!((served.open, served.code.as_str()), opened, "{row}");
            assert_eq!(served.stopped, Stopped::Clean, "{row}");
            let start = record(&setup, &format!("cell-gated.{ordinal}"));
            let stated = json!({
                "pairs_requested": 2, "pairs": pairs, "entries": 128, "commands": 96,
            });
            assert_eq!(start["queue"], stated, "{row}");
            assert_eq!(start.as_object().unwrap().len(), 15, "{row}");
        }
    }
}

#[test]
fn the_owner_of_a_single_host_disk_states_its_connector_its_kind_and_its_shape_in_one_line() {
    use super::super::cell::inputs::Base;
    let base = Base {
        run: "run-1".to_owned(),
        cycle: 7,
        ..super::authority::based(std::path::PathBuf::new())
    };
    let stated = |setup: &Setup, shape: &Shape| {
        let line = super::commands::connecting((&base, 3), &setup.lock, &widened(shape), PATTERN)?;
        Some(serde_json::from_str::<serde_json::Value>(&line).unwrap())
    };
    let shared = owner_setup();
    assert_eq!(
        stated(&shared, &shape()),
        None,
        "a volume that several hosts reach"
    );
    let pairs = [
        (DeviceKind::Nvme, "1d0f:cd01"),
        (DeviceKind::Hdd, "1d0f:8061"),
    ];
    for ((kind, shape_of_kind), (_, pci)) in SHAPES.into_iter().zip(pairs) {
        let mapped = entry(kind);
        let setup = bound(&mapped);
        let _labelled = crate::storage::device::assume_label(kind);
        let kinded = super::sizing::kinded(shape()).unwrap();
        let line = stated(&setup, &kinded).expect("a single-host disk");
        let log = line["log_blocks"].as_u64().expect("the log's bound");
        // One delta block for each fill and invalidation of the pattern, and the suffix bounds' margins:
        // two steps and two margins of 64 and 32 blocks, and 64 uncertified blocks.
        let least = PATTERN.fills + PATTERN.invalidations + 2 * (64 + 32) + 64;
        assert!(log >= least, "{kind:?}: {log} blocks below {least}");
        let layout = super::sizing::sized(&widened(&kinded), PATTERN, &BOUNDS)
            .unwrap()
            .layout;
        let slots = u64::from(layout.slots) * u64::from(layout.slot_units);
        assert_eq!(log, layout.units - 9 - slots, "{kind:?}: {layout:?}");
        let [ops, commands, ahead, bytes, depth, metadata, join] = shape_of_kind;
        assert_eq!(
            line,
            json!({
                "run": "run-1",
                "cycle": 7,
                "ordinal": 3,
                "connector": "product",
                "kind": kind.to_string(),
                "pci": pci,
                "serial": mapped.serial,
                "shape": {
                    "read_ops": ops,
                    "read_commands": commands,
                    "read_ahead": ahead,
                    "buffer_bytes": bytes,
                    "table_depth": depth,
                    "metadata_commands": metadata,
                    "write_join": join,
                },
                "sizing": "carried",
                "fills_in_flight": 4,
                "log_blocks": log,
            }),
            "{kind:?}"
        );
    }
}
