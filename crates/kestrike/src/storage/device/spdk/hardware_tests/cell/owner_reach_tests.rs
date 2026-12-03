use super::*;

/// Over a device that states single reach, the owner's cold open enrolls the label through the soak store, reaches
/// `Live` behind a shard-record read, and its fills are acknowledged.
#[test]
fn a_single_reach_device_opens_cold_through_the_soak_s_composition_and_serves_fills() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use crate::failover::records::{LabelState, Reach};
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let mut mappings = setup.lock.mappings().unwrap();
    let recorded = mappings.nvme.take().unwrap();
    mappings.nvme = Some(crate::bind::NvmeBinding {
        kind: crate::bind::DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        serial: "AWS1F2E3D4C5B6A7980".into(),
        ..recorded
    });
    mappings.write(&setup.state.join("mappings")).unwrap();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    zero(&mut rig, scratch.path(), &shape()).unwrap();
    let pair = crate::storage::gate_fixture::own();
    let lock = &mut setup.lock;
    rig.reach = Some(super::super::sim::SingleReach {
        draw: Box::new(move || crate::soak::tenancy(lock, pair)),
        pair,
        reach: Reach::Instance,
        records: None,
        failed: None,
        turn: None,
    });
    let storages = Storages::default();
    let (first, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(
        (first.open, first.reason_code.as_str()),
        (Opened::Cold, "Open")
    );
    let records = rig.records().expect("the tenure's store handle");
    assert!(records.sent_at().is_some(), "a read opened the window");
    let label = records.enrolled().and_then(|read| read.value().label);
    assert_eq!(
        label.map(|label| label.state),
        Some(LabelState::Committed),
        "the open committed the label ahead of Live"
    );
    let acked = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    assert!(
        acked.iter().all(|&outcome| outcome == Outcome::Acked),
        "{acked:?}"
    );
}

fn single_reach<'a>(
    setup: &'a mut crate::bind::authority_tests::Setup,
    arena: &'a BufferArena<TestPlatform>,
    dir: &std::path::Path,
    superseded: bool,
) -> Sim<'a> {
    let mut mappings = setup.lock.mappings().unwrap();
    let recorded = mappings.nvme.take().unwrap();
    mappings.nvme = Some(crate::bind::NvmeBinding {
        kind: crate::bind::DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        serial: "AWS1F2E3D4C5B6A7980".into(),
        ..recorded
    });
    mappings.write(&setup.state.join("mappings")).unwrap();
    let mut rig = Sim::new(arena, shape().bytes);
    zero(&mut rig, dir, &shape()).unwrap();
    let pair = crate::storage::gate_fixture::own();
    let lock = &mut setup.lock;
    rig.reach = Some(super::super::sim::SingleReach {
        draw: Box::new(move || {
            let drawn = crate::soak::tenancy(lock, pair);
            if superseded {
                drop(crate::soak::tenancy(lock, pair));
            }
            drawn
        }),
        pair,
        reach: crate::failover::records::Reach::Instance,
        records: None,
        failed: None,
        turn: None,
    });
    rig
}

#[test]
fn a_cold_single_reach_open_whose_window_closes_at_loaded_goes_live_behind_the_next_read() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use crate::storage::Readiness;
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = single_reach(&mut setup, &arena, scratch.path(), false);
    let (mut closed, mut waited) = (false, 0);
    let reads = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = std::rc::Rc::clone(&reads);
    rig.reach.as_mut().unwrap().turn = Some(Box::new(move |volume, records| {
        if !closed && volume.readiness() == Readiness::Loaded {
            let now = volume.serving_now();
            volume.authority_event(crate::failover::serving::Event::Expire { now });
            closed = true;
        } else if closed && waited < 3 {
            waited += 1;
            if waited == 3 {
                records.read(volume, 0).expect("a naming read");
                counted.set(counted.get() + 1);
            }
        }
    }));
    let storages = Storages::default();
    let (first, tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    assert_eq!(
        (first.open, first.reason_code.as_str()),
        (Opened::Cold, "Open"),
        "{first:?}"
    );
    assert_eq!(reads.get(), 1, "the open waited for the next read");
    assert!(!first.fallback);
    clean_stop(&mut rig, tenure.unwrap()).unwrap();
}

#[test]
fn a_cold_single_reach_open_whose_window_closes_at_unformatted_formats_behind_the_next_read() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use crate::storage::MetadataOutcome;
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = single_reach(&mut setup, &arena, scratch.path(), false);
    let (mut closed, mut waited) = (false, 0);
    let reads = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = std::rc::Rc::clone(&reads);
    rig.reach.as_mut().unwrap().turn = Some(Box::new(move |volume, records| {
        if !closed && volume.metadata_outcome() == MetadataOutcome::Unformatted {
            let now = volume.serving_now();
            volume.authority_event(crate::failover::serving::Event::Expire { now });
            assert!(!volume.record_window_open(), "premise: the window closed");
            closed = true;
        } else if closed && waited < 3 {
            waited += 1;
            if waited == 3 {
                assert_eq!(
                    volume.metadata_outcome(),
                    MetadataOutcome::Unformatted,
                    "premise: the format waits for the window"
                );
                records.read(volume, 0).expect("a naming read");
                counted.set(counted.get() + 1);
            }
        }
    }));
    let storages = Storages::default();
    let (first, tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    assert_eq!(
        (first.open, first.reason_code.as_str()),
        (Opened::Cold, "Open"),
        "{first:?}"
    );
    assert_eq!(reads.get(), 1, "the format waited for the next read");
    assert!(!first.fallback);
    clean_stop(&mut rig, tenure.unwrap()).unwrap();
}

#[test]
fn a_cold_single_reach_open_whose_tenure_is_superseded_ends_with_the_withdrawal() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = single_reach(&mut setup, &arena, scratch.path(), true);
    let storages = Storages::default();
    let (first, tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    assert!(tenure.is_none(), "{first:?}");
    assert_eq!(
        (first.open, first.reason_code.as_str()),
        (Opened::Refused, "Withdrawn { cause: Flipped }"),
        "{first:?}"
    );
}

#[test]
fn a_warm_single_reach_open_spends_one_wait_on_its_load_and_its_replay() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use crate::storage::Readiness;
    const POLLS: usize = 512;
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut sim = single_reach(&mut setup, &arena, scratch.path(), false);
    let storages = Storages::default();
    let (first, mut tenure) = opened(&mut sim, scratch.path(), &storages);
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    drive(&mut sim, scratch.path(), &mut tenure, &all(Op::Fill));
    clean_stop(&mut sim, tenure).unwrap();
    let steps = std::rc::Rc::new(std::cell::Cell::new(0_usize));
    let counted = std::rc::Rc::clone(&steps);
    let mut closed = false;
    sim.reach.as_mut().unwrap().turn = Some(Box::new(move |volume, _| {
        counted.set(counted.get() + 1);
        if !closed && volume.readiness() == Readiness::Loaded {
            let now = volume.serving_now();
            volume.authority_event(crate::failover::serving::Event::Expire { now });
            closed = true;
        }
    }));
    let mut rig = Tight::<POLLS> {
        sim,
        steps: 0,
        fail_at: None,
    };
    let storages = Storages::default();
    let (second, tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    assert!(tenure.is_none(), "{second:?}");
    assert_eq!(
        (second.open, second.reason_code.as_str(), second.fallback),
        (Opened::Refused, "Replay", false),
        "the warm open's replay ran out with no cold fallback: {second:?}"
    );
    assert!(
        state::read(scratch.path(), state::OWNER).unwrap().is_some(),
        "a verified warm load keeps its owner file"
    );
    let warm = steps.get();
    assert!(
        (POLLS - 8..=POLLS + 8).contains(&warm),
        "the warm open stepped {warm} times against one wait of {POLLS}"
    );
}

#[test]
fn a_read_failure_at_the_warm_wait_s_last_step_refuses_the_open_with_that_failure() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use crate::storage::Readiness;
    const POLLS: usize = 512;
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut sim = single_reach(&mut setup, &arena, scratch.path(), false);
    let storages = Storages::default();
    let (first, mut tenure) = opened(&mut sim, scratch.path(), &storages);
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    drive(&mut sim, scratch.path(), &mut tenure, &all(Op::Fill));
    clean_stop(&mut sim, tenure).unwrap();
    let mut closed = false;
    sim.reach.as_mut().unwrap().turn = Some(Box::new(move |volume, _| {
        if !closed && volume.readiness() == Readiness::Loaded {
            let now = volume.serving_now();
            volume.authority_event(crate::failover::serving::Event::Expire { now });
            closed = true;
        }
    }));
    let mut rig = Tight::<POLLS> {
        sim,
        steps: 0,
        fail_at: Some(POLLS),
    };
    let storages = Storages::default();
    let (second, tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    assert!(tenure.is_none(), "{second:?}");
    assert!(
        !second.fallback,
        "the warm open read the failure of its last step: {second:?}"
    );
    assert_eq!(
        (second.open, second.reason_code.as_str()),
        (Opened::Refused, "Planted"),
        "{second:?}"
    );
    assert!(
        state::read(scratch.path(), state::OWNER).unwrap().is_some(),
        "the warm open's terminal refusal keeps the owner file"
    );
}

/// Writes a slot at the shard record file's offset zero whose digest holds and whose value does not decode as a
/// shard record, under a version above any the store wrote, so the store's next read of the shard is that value.
fn plant_undecodable_shard(state: &std::path::Path) {
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::FileExt;
    let (version, value) = (1_u64 << 40, [0xff_u8; 7]);
    let len = value.len() as u32;
    let digest = Sha256::new()
        .chain_update(0_u64.to_be_bytes())
        .chain_update(version.to_be_bytes())
        .chain_update(len.to_be_bytes())
        .chain_update(value)
        .finalize();
    let mut slot = Vec::new();
    slot.extend_from_slice(&version.to_be_bytes());
    slot.extend_from_slice(&len.to_be_bytes());
    slot.extend_from_slice(&digest);
    slot.extend_from_slice(&value);
    let path = state.join(crate::soak::STORE_DIR).join("shard-1");
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.write_all_at(&slot, 0).unwrap();
    file.sync_all().unwrap();
}

#[test]
fn a_shard_record_that_does_not_decode_ends_the_exercise_loop_with_the_store_s_refusal() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let state = setup.state.clone();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = single_reach(&mut setup, &arena, scratch.path(), false);
    let storages = Storages::default();
    let (first, tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    plant_undecodable_shard(&state);
    std::thread::sleep(std::time::Duration::from_millis(110));
    let started = std::time::Instant::now();
    let served = super::super::exercise::serve(
        &mut rig,
        scratch.path(),
        (&shape(), 7),
        ("made-run-1", 1),
        tenure,
        || started.elapsed() > std::time::Duration::from_secs(10),
        (|| Some(0), || true, 60),
    );
    let cut = served.expect_err("a shard record that does not decode gave a clean stop");
    assert!(
        cut.what.starts_with("read-step Records"),
        "the loop ends on the store's refusal: {cut:?}"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "the refusal ended the loop ahead of the stop request"
    );
}

#[test]
fn a_single_reach_rig_zeroes_behind_an_enrolled_tenure_and_the_next_open_enrolls_again() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let state = setup.state.clone();
    let mut rig = single_reach(&mut setup, &arena, scratch.path(), false);
    let storages = Storages::default();
    let (first, tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    clean_stop(&mut rig, tenure).unwrap();
    assert_eq!(zero(&mut rig, scratch.path(), &shape()), Ok(()));
    std::fs::remove_dir_all(state.join(crate::soak::STORE_DIR)).unwrap();
    let storages = Storages::default();
    let (second, tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(
        (second.open, second.reason_code.as_str()),
        (Opened::Cold, "Open"),
        "{second:?}"
    );
    clean_stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_damaged_warm_load_that_ends_on_the_wait_s_last_poll_takes_the_cold_fallback() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    const LOAD_POLLS: usize = 13;
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut sim = single_reach(&mut setup, &arena, scratch.path(), false);
    let storages = Storages::default();
    let (first, mut tenure) = opened(&mut sim, scratch.path(), &storages);
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    drive(&mut sim, scratch.path(), &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut sim, tenure).unwrap();
    let layout = shape().layout().unwrap();
    let unit = layout.prefix_unit(file.captured.named.slot, 0).unwrap() as usize;
    sim.media.borrow_mut()[unit * crate::storage::IO_UNIT + 64] ^= 0xFF;
    let mut rig = Tight::<LOAD_POLLS> {
        sim,
        steps: 0,
        fail_at: None,
    };
    let storages = Storages::default();
    let (second, _tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    assert!(
        second.fallback,
        "the damaged load takes the fallback: {second:?}"
    );
    assert_ne!(second.reason_code, "Replay", "{second:?}");
}

/// Under `OwnerLock`, `held` rejects a mappings record with kind `nvme` and PCI ID `1d0f:cd01`, and `attachable`
/// refuses it with the code `mappings` before the soak store exists.
#[test]
fn the_device_rig_refuses_a_single_reach_mapping_at_its_admission_ahead_of_the_soak_store() {
    use super::super::binding::{Check, OwnerLock, held};
    use super::super::device::attachable;
    use super::super::measure_steps_tests::{freed, made_host};
    let _quiet = super::super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = super::super::binding::Record::sample();
    mappings.write(&state);
    let (instance, boot) = mappings.pair();
    let host = made_host(&scratch.path().join("now"), instance, boot);
    let (ebs, _) = mappings.standing(Check::Current).unwrap();
    let path = super::super::binding::mappings_path(&state);
    let mut single = crate::bind::Mappings::read_regular(&path).unwrap();
    single.nvme = single.nvme.map(|nvme| crate::bind::NvmeBinding {
        kind: crate::bind::DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        serial: "AWS1F2E3D4C5B6A7980".into(),
        ..nvme
    });
    single.write(&path).unwrap();
    let lock =
        freed(|| OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned())).unwrap();
    assert_eq!(
        held(&lock, (instance, boot)),
        Err("the mappings file records a device of another kind".to_owned())
    );
    drop(lock);
    let admitted = freed(|| match attachable(&host, &state, &ebs) {
        Ok(_) => Ok(None),
        Err(refused) if refused.code == "lock" => Err("the owner lock".to_owned()),
        Err(refused) => Ok(Some(refused.code)),
    });
    assert_eq!(admitted, Ok(Some("mappings".to_owned())));
    assert!(!state.join(crate::soak::STORE_DIR).exists());
}
