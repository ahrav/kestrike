super::super::binding::head_form! {
use std::collections::VecDeque;
use std::rc::Rc;

use super::*;
use super::super::owner::{CellRig, Refused, Storages, open};
use super::super::owner_tests::{INSTANT, Tight, all, clean_stop, drive, opened, shape, zero};
use super::super::ops::Outcome;
use super::super::sim::{Sim, SingleReach};
use crate::bind::DeviceKind;
use crate::bind::authority_tests::Setup;
use crate::failover::records::{
    EventKind, Label, LabelState, Layout, Reach, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::storage::device::sim::Media;
use crate::storage::store::{Key, StoreError};
use crate::storage::test_platform::TestPlatform;

pub(in super::super) struct Reached {
    pub(in super::super) reach: Reach,
    pub(in super::super) kind: DeviceKind,
    pci: (u16, u16),
    pub(in super::super) a: (&'static str, &'static str),
    pub(in super::super) b: (&'static str, &'static str),
}

pub(in super::super) const REACHES: [Reached; 2] = [
    Reached {
        reach: Reach::Instance,
        kind: DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        a: ("AWS1F2E3D4C5B6A7980", "vol-0123456789abcdef0"),
        b: ("AWS0B0B0B0B0B0B0B0B0", "vol-0b0b0b0b0b0b0b0b0"),
    },
    Reached {
        reach: Reach::Attached,
        kind: DeviceKind::Hdd,
        pci: (0x1d0f, 0x8061),
        a: ("vol0123456789abcdef0", "vol-0123456789abcdef0"),
        b: ("vol0b0b0b0b0b0b0b0b0", "vol-0b0b0b0b0b0b0b0b0"),
    },
];

impl Reached {
    pub(in super::super) fn serials(&self, a: &'static str, b: &'static str) -> Self {
        Self {
            reach: self.reach,
            kind: self.kind,
            pci: self.pci,
            a: (a, self.a.1),
            b: (b, self.b.1),
        }
    }
}

pub(in super::super) fn handed_back(setup: &Setup) {
    let path = setup.lock.directory().anchored().join("mappings");
    std::fs::remove_file(path).unwrap();
}

pub(in super::super) fn mapped(setup: &mut Setup, reached: &Reached, (serial, volume): (&str, &str)) {
    let mut mappings = (setup.lock.mappings())
        .unwrap_or_else(|_| crate::bind::mappings_tests::sample(None));
    let recorded = mappings.nvme.take().unwrap();
    mappings.nvme = Some(crate::bind::NvmeBinding {
        kind: reached.kind,
        pci: reached.pci,
        serial: serial.into(),
        volume: volume.into(),
        ..recorded
    });
    let path = setup.lock.directory().anchored().join("mappings");
    mappings.write(&path).unwrap();
}

pub(in super::super) struct Served {
    pub(in super::super) open: OpenRecord,
    pub(in super::super) media: Media,
    label: Option<Label>,
    first_reads: Vec<Outcome>,
}

fn reaching<'a>(setup: &'a mut Setup, reach: Reach) -> SingleReach<'a> {
    let pair = crate::storage::gate_fixture::own();
    let lock = &mut setup.lock;
    let time = Rc::new(std::cell::Cell::new(0));
    SingleReach {
        draw: Box::new(move || crate::soak::tenancy(lock, pair)),
        pair,
        reach,
        records: None,
        failed: None,
        closed: 0,
        turn: Some(Box::new(move |volume, _| {
            let Some(mark) = volume.serving_window().2 else {
                return;
            };
            let now = volume.serving_now();
            if now <= mark {
                time.set(now + 1_000_000);
                let clock = crate::storage::volume_fixture::ServingTime(Rc::clone(&time));
                volume.set_serving_clock(Box::new(clock));
            }
        })),
    }
}

pub(in super::super) enum Medium {
    Blank,
    Filled(u8),
    Of(Media),
}

pub(in super::super) fn unopened_or(setup: &mut Setup, reach: Reach, medium: Medium) -> (OpenRecord, bool) {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    zero(&mut rig, scratch.path(), &shape()).unwrap();
    match medium {
        Medium::Blank => {}
        Medium::Filled(byte) => rig.media.borrow_mut().fill(byte),
        Medium::Of(media) => rig.media = media,
    }
    rig.reach = Some(reaching(setup, reach));
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape(), &storages, &mut || Ok(()));
    let opened = tenure.is_some();
    if let Some(tenure) = tenure {
        clean_stop(&mut rig, tenure).unwrap();
    }
    (record, opened)
}

pub(in super::super) fn served(setup: &mut Setup, reach: Reach) -> Served {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    zero(&mut rig, scratch.path(), &shape()).unwrap();
    rig.reach = Some(reaching(setup, reach));
    let storages = Storages::default();
    let (open, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let enrolled = rig.records().and_then(|records| records.enrolled());
    let label = enrolled.and_then(|read| read.value().label);
    let first_reads = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Get));
    let filled = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    assert!(filled.iter().all(|&outcome| outcome == Outcome::Acked), "{filled:?}");
    clean_stop(&mut rig, tenure).unwrap();
    Served {
        open,
        media: Rc::clone(&rig.media),
        label,
        first_reads,
    }
}

pub(in super::super) fn cycle_of(setup: &Setup, serial: &str, first: &OpenRecord) -> Base {
    let base = base(&setup.state);
    publish(&setup.state, IDENTITY, &identity(&base, serial, NODE));
    started(&setup.state, &base, 1, first, Some(Ended::Clean));
    base
}

pub(in super::super) fn shard(setup: &Setup) -> ShardRecord {
    let (mut client, (shard, ..)) = crate::soak::gated_client(&setup.lock).unwrap();
    *client.read::<ShardRecord>(Key::Shard(shard)).unwrap().value()
}

fn at_generation_2(setup: &mut Setup, reached: &Reached) {
    use crate::failover::reconcile::Reconciler;
    use crate::failover::sim::layout;
    mapped(setup, reached, reached.a);
    served(setup, reached.reach);
    let (client, (shard, ..)) = crate::soak::gated_client(&setup.lock).unwrap();
    let active = VolumeId::new(reached.a.1).unwrap();
    (Reconciler::new(client).provision(shard, active, layout(), Reach::Shared)).unwrap();
    super::super::super::gated::zone_tests::moved(&setup.lock, reached.b.1);
    mapped(setup, reached, reached.b);
}

#[test]
fn a_store_that_fails_inside_the_wait_or_behind_it_ends_the_open_of_generation_2_at_the_read_bound() {
    use std::os::unix::fs::PermissionsExt as _;
    let _gated = crate::storage::gated();
    let reached = &REACHES[0];
    let _assumed = crate::storage::device::assume_supplies(reached.kind);
    for behind in [false, true] {
        let mut setup = Setup::new();
        at_generation_2(&mut setup, reached);
        let record = setup.state.join(crate::soak::STORE_DIR).join("shard-1");
        let moded = record.clone();
        let mode = move |mode| std::fs::set_permissions(&moded, std::fs::Permissions::from_mode(mode));
        let scratch = Scratch::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        zero(&mut rig, scratch.path(), &shape()).unwrap();
        let mut reach = reaching(&mut setup, reached.reach);
        let mut passes = reach.turn.take().unwrap();
        let failed = Rc::new(std::cell::Cell::new(None));
        let failed_at = Rc::clone(&failed);
        let time = Rc::new(std::cell::Cell::new(0));
        reach.turn = Some(Box::new(move |volume, records| {
            let Some(mark) = volume.serving_window().2 else {
                return;
            };
            let now = volume.serving_now();
            if failed_at.get().is_none() && behind && now <= mark {
                return passes(volume, records);
            }
            if failed_at.get().is_none() {
                mode(0o644).unwrap();
                failed_at.set(Some(now > mark));
            }
            time.set(now + 1_000_000);
            let clock = crate::storage::volume_fixture::ServingTime(Rc::clone(&time));
            volume.set_serving_clock(Box::new(clock));
        }));
        rig.reach = Some(reach);
        let storages = Storages::default();
        let (open, tenure) = open(&mut rig, scratch.path(), &shape(), &storages, &mut || Ok(()));
        assert!(tenure.is_none(), "{open:?}");
        assert_eq!(failed.get(), Some(behind), "premise: where the store fails");
        let unrenewed = "Unrenewed { reads: 3, store: Some(Unavailable) }";
        assert_eq!((open.generation, open.reason_code.as_str()), (Some(2), unrenewed));
        drop(rig);
        std::fs::set_permissions(record, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
}

#[test]
fn the_open_of_generation_2_has_the_wait_beside_its_rig_s_patience_and_generation_1_the_patience_alone() {
    let _gated = crate::storage::gated();
    let reached = &REACHES[0];
    let _assumed = crate::storage::device::assume_supplies(reached.kind);
    for (generation, ended) in [(1, (Opened::Refused, "Bootstrapping")), (2, (Opened::Cold, "Open"))] {
        let mut setup = Setup::new();
        match generation {
            1 => mapped(&mut setup, reached, reached.a),
            _ => at_generation_2(&mut setup, reached),
        }
        let scratch = Scratch::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut sim = Sim::new(&arena, shape().bytes);
        zero(&mut sim, scratch.path(), &shape()).unwrap();
        sim.reach = Some(reaching(&mut setup, reached.reach));
        let mut rig = Tight::<INSTANT>::over(sim);
        let storages = Storages::default();
        let (open, tenure) = open(&mut rig, scratch.path(), &shape(), &storages, &mut || Ok(()));
        assert_eq!((open.open, open.reason_code.as_str()), ended, "generation {generation}: {open:?}");
        if let Some(tenure) = tenure {
            clean_stop(&mut rig.sim, tenure).unwrap();
        }
    }
}

}
