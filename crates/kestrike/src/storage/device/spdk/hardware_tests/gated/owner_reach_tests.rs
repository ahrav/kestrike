use super::super::cell::cap::Capped;
use super::super::cell::measure::Stopped;
use super::super::cell::owner::{CellRig, Opened, Refused, variant};
use super::super::cell::sim::Sim;
use super::owner::{Attacher, Inside, RESTART_PLAYED, RESTART_REFUSED, Restarting};
use super::owner_tests::{
    Made, Run, alone as reached, entry, record, rig, shape, shard_record, tenured_by,
};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::bind::{DeviceKind, FreshRecords, NvmeBinding};
use crate::failover::evidence::Pair;
use crate::failover::records::{LabelState, Reach, ShardRecord};
use crate::failover::single_reach::HoldSource;
use crate::storage::device::sim::SimDisk;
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

    fn single(&self, _: &Sim<'a>) -> Result<Option<NvmeBinding>, String> {
        self.mapped.clone()
    }

    fn restart(
        &mut self,
        rig: &mut Sim<'a>,
        local: &FreshRecords<'_>,
        (record, reach, entry): Restarting<'_>,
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
        Ok((capped, Attacher::Restart))
    }
}

impl Made for Alone {
    fn made() -> Self {
        alone(&reached().expect("a case that names the device's kind"))
    }
}

fn reach_of(mapped: &NvmeBinding) -> Reach {
    crate::bind::identity_reach(mapped.kind, mapped.pci)
}

fn bound(mapped: &NvmeBinding) -> Setup {
    let setup = owner_setup();
    let mappings = crate::bind::Mappings {
        nvme: Some(mapped.clone()),
        ..crate::bind::mappings_tests::sample(None)
    };
    mappings.write(&setup.state.join("mappings")).unwrap();
    setup
}

fn alone(mapped: &NvmeBinding) -> Alone {
    Alone {
        mapped: Ok(Some(mapped.clone())),
        stated: Some(reach_of(mapped)),
        restarts: 0,
        at_restart: None,
        rig_bound: false,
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

fn rebound(setup: &Setup, mapped: &NvmeBinding) {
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
    for (arm, record, reach, entry) in rows {
        let refused = alone(&mapped).restart(&mut sim, &local, (record, reach, entry));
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
