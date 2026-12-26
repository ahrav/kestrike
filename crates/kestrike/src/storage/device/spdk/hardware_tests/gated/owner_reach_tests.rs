use super::super::cell::cap::Capped;
use super::super::cell::measure::Stopped;
use super::super::cell::owner::{CellRig, Opened, Refused};
use super::super::cell::sim::Sim;
use super::owner::Inside;
use super::owner_tests::{Run, record, rig, shape, shard_record, tenured_by};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::bind::{DeviceKind, FreshRecords, NvmeBinding};
use crate::failover::evidence::Pair;
use crate::failover::records::{LabelState, Reach};
use crate::failover::single_reach::HoldSource;
use crate::storage::device::sim::SimDisk;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{Operation, ReservationLimits};

struct Alone {
    mapped: Option<NvmeBinding>,
    stated: Option<Reach>,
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

    fn single(&self, _: &Sim<'a>) -> Option<NvmeBinding> {
        self.mapped.clone()
    }
}

fn entry(kind: DeviceKind) -> NvmeBinding {
    let sample = crate::bind::mappings_tests::sample(None).nvme.unwrap();
    let pci = match kind {
        DeviceKind::Nvme => (0x1d0f, 0xcd01),
        DeviceKind::Ebs | DeviceKind::Hdd => sample.pci,
    };
    NvmeBinding {
        kind,
        pci,
        ..sample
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
        mapped: Some(mapped.clone()),
        stated: Some(reach_of(mapped)),
    }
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
