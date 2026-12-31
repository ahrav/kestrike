//! For each foreign image, the single-reach test compares media bytes before and after startup, even when startup panics.

use super::*;
use crate::failover::sim::on_threads;
use crate::host::recover_reach_tests::local_for;
use crate::storage::device::sim::Fill;
use crate::storage::foreign_images::{Held, images};

fn words(panic: Box<dyn std::any::Any + Send>) -> String {
    let text = panic.downcast_ref::<String>().cloned();
    text.or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
        .unwrap_or_default()
}

fn seeded_media(bytes: u64) -> Media {
    let _fill = Fill::RANDOM.hold();
    media(bytes)
}

fn changed_since(before: &[u8], volume: &Volume) -> Vec<usize> {
    let media = volume.media.borrow();
    (0..media.len())
        .filter(|&at| media[at] != before[at])
        .collect()
}

fn single_volume(plan: &Plan, bytes: u64) -> Volume {
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: seeded_media(bytes),
        registry: shared_table(Vec::new()),
    }
}

/// The second tuple element records the medium-command count as of `recovered_clocked`'s return, before `served` runs.
fn single_tenure(plan: &Plan, bytes: u64, role: Role, volume: &Volume) -> (Exit, usize) {
    let _assumed = assume_label(DeviceKind::Nvme);
    let (storage, arena) = initialized(plan, role);
    let sim = SimConfig {
        seed: 7,
        capacity: bytes,
        queue_depth: plan.spdk().queue_depth,
        max_transfer: 131_072,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    let (disk, control) = sim_attached(sim, Rc::clone(&volume.media), nvme_facts(bytes));
    let (record, own) = (volume.shard(), fresh_own());
    control.state_single_reach(own, record.reach);
    let probe = control.clone();
    let connect = Admitted(move |_| Ok((disk, own, compared())));
    let time = Rc::new(Cell::new(0_u64));
    let log = fresh_tests::Log::default();
    let mut local = local_for(role, &volume.store, &log);
    let recovered = recovered_clocked(
        &volume.store,
        (role, record),
        (&inputs(), &mut local),
        connect,
        (&arena, serving_clock(&time)),
    );
    let ahead = crate::storage::gate_fixture::medium(&probe);
    let mut records = client(&volume.store);
    let mut renewal = Renewal::new(&mut records);
    let acquired = Acquired {
        tenure: recover_reach_tests::tenure(recovered),
        arena: &arena,
        control,
        time,
        renewal: Some(&mut renewal),
    };
    let script = &mut |round: &mut Round<'_, '_>| round.stop.store(true, Ordering::Relaxed);
    let exit = served(
        plan,
        &storage,
        acquired,
        (2, None),
        script,
        |_, _, storage| {
            let client = StoreClient::open(volume.store.clone(), MemLog::default());
            Lane::inline(client.unwrap(), storage)
        },
        None,
    );
    (exit, ahead)
}

fn single_start(
    plan: &Plan,
    bytes: u64,
    role: Role,
    volume: &Volume,
) -> (Result<(Exit, usize), String>, Vec<usize>) {
    let before = volume.media.borrow().clone();
    let start = AssertUnwindSafe(|| single_tenure(plan, bytes, role, volume));
    let end = catch_unwind(start).map_err(words);
    (end, changed_since(&before, volume))
}

#[test]
fn a_single_reach_start_over_each_image_the_guard_holds_back_is_held_at_a_fresh_start_and_two_restarts_with_no_byte_changed()
 {
    let config = Config {
        volume_bytes: 1 << 25,
        object_bytes: 253_888,
        ..six_keys()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
    let bytes = config.volume_bytes;
    let _memory = holding_mib(1_130);
    let images = images(IO_UNIT);
    let kept = on_threads(images.len(), |at| {
        let image = &images[at];
        let volume = single_volume(&plan, bytes);
        image.written(&mut volume.media.borrow_mut());
        if image.held == Held::Formats {
            let (end, _) = single_start(&plan, bytes, Role::Fresh, &volume);
            assert_eq!(end, Ok((Exit::Stopped, 0)), "{}", image.name);
            return false;
        }
        for (start, role) in [Role::Fresh, Role::Restart, Role::Restart]
            .into_iter()
            .enumerate()
        {
            let (end, changed) = single_start(&plan, bytes, role, &volume);
            let words = end.expect_err(&image.name);
            assert!(
                words.starts_with("the bring-up ended Held"),
                "{}: start {start}: {words}",
                image.name
            );
            assert!(
                changed.is_empty(),
                "{}: start {start} changed {} bytes from byte {}",
                image.name,
                changed.len(),
                changed[0]
            );
            assert_eq!(
                volume.shard().label,
                None,
                "{}: start {start} wrote a label",
                image.name
            );
        }
        true
    });
    let kept = kept.iter().filter(|&&kept| kept).count();
    assert_eq!((kept, images.len() - kept), (35, 12));
}
