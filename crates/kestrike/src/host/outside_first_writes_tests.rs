//! For each foreign image, the single-reach test compares media bytes before and after startup, even when startup panics.

use super::*;
use crate::failover::evidence::{Pair, Registrant};
use crate::failover::fresh::tests::registrant;
use crate::failover::records::ACTIVATION_UNIT;
use crate::host::fencer_tests::commands;
use crate::host::recover_reach_tests::local_for;
use crate::net::ownership::ShardGeneration;
use crate::storage::device::sim::Fill;
use crate::storage::foreign_images::{Held, images};
use crate::storage::gate_fixture::foreign;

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

/// The second tuple element counts medium commands after `recovered_clocked` returns and before `served` runs.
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
        control,
        time,
        renewal: Some(&mut renewal),
    };
    let script = &mut |round: &mut Round<'_, '_>| round.stop.store(true, Ordering::Relaxed);
    let exit = served(plan, (&storage, volume), acquired, (2, None), script);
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

fn shared_start(
    plan: &Plan,
    bytes: u64,
    role: Role,
    volume: &Volume,
) -> (Result<(Exit, bool), String>, Vec<usize>) {
    let before = volume.media.borrow().clone();
    let script = &mut |round: &mut Round<'_, '_>| round.stop.store(true, Ordering::Relaxed);
    let start = AssertUnwindSafe(|| tenure(plan, bytes, (role, volume), (1, true), script));
    let end = catch_unwind(start).map_err(words);
    (end, changed_since(&before, volume))
}

fn held(end: Result<(Exit, impl std::fmt::Debug), String>, case: &str) {
    let words = end.expect_err(case);
    assert!(
        words.starts_with("the bring-up ended Held"),
        "{case}: {words}"
    );
}

#[test]
fn a_single_reach_start_over_an_image_the_guard_holds_back_is_held_three_times_and_changes_no_byte()
{
    let config = Config {
        volume_bytes: 1 << 24,
        object_bytes: 253_888,
        ..six_keys()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
    let bytes = config.volume_bytes;
    let (mut kept, mut formatted) = (0, 0);
    for image in images(IO_UNIT) {
        let volume = single_volume(&plan, bytes);
        image.written(&mut volume.media.borrow_mut());
        if image.held == Held::Formats {
            let (end, _) = single_start(&plan, bytes, Role::Fresh, &volume);
            assert_eq!(end, Ok((Exit::Stopped, 0)), "{}", image.name);
            formatted += 1;
            continue;
        }
        for (start, role) in [Role::Fresh, Role::Restart, Role::Restart]
            .into_iter()
            .enumerate()
        {
            let (end, changed) = single_start(&plan, bytes, role, &volume);
            held(end, &image.name);
            assert!(
                changed.is_empty(),
                "{}: start {start} changed {} bytes from byte {}",
                image.name,
                changed.len(),
                changed[0]
            );
        }
        kept += 1;
    }
    assert_eq!((kept, formatted), (35, 12));
}

#[test]
fn a_fresh_start_that_its_reservation_commands_refuse_sends_no_medium_command_and_changes_no_byte()
{
    let config = six_keys();
    let plan = planned(&config).expect("the configuration of six keys plans");
    let bytes = config.volume_bytes;
    let (own, other) = (fresh_own(), foreign());
    let alias = Pair {
        exhid: own.exhid,
        key: other.key,
    };
    let holds = |pair, cntlid| registrant(pair, cntlid, true);
    let waits = |pair, cntlid| registrant(pair, cntlid, false);
    type Table = (Vec<Registrant>, u8);
    let cases: [(&str, Table, &[&str], Table); 4] = [
        (
            "another pair holds",
            (vec![holds(other, 2)], 2),
            &["register", "acquire"],
            (vec![holds(other, 2), waits(own, 1)], 2),
        ),
        (
            "another pair is registered and none holds",
            (vec![waits(other, 2)], 0),
            &["register", "acquire", "report"],
            (vec![waits(other, 2), holds(own, 1)], 2),
        ),
        (
            "the own host ID holds under another key",
            (vec![holds(alias, 3)], 2),
            &["register"],
            (vec![holds(alias, 3)], 2),
        ),
        (
            "the own host ID is registered under another key",
            (vec![waits(alias, 3)], 0),
            &["register"],
            (vec![waits(alias, 3)], 0),
        ),
    ];
    for (case, (entries, rtype), sent, left) in cases {
        let volume = Volume {
            media: seeded_media(bytes),
            registry: shared_table(entries),
            ..Volume::fresh(&plan, bytes)
        };
        volume.registry.borrow_mut().rtype = rtype;
        let (end, changed) = shared_start(&plan, bytes, Role::Fresh, &volume);
        let words = end.expect_err(case);
        assert!(
            words.starts_with("the sequence ended Retire"),
            "{case}: {words}"
        );
        assert!(
            changed.is_empty(),
            "{case}: {} bytes changed",
            changed.len()
        );
        assert_eq!(commands(&volume.registry), sent, "{case}");
        let registry = volume.registry.borrow();
        assert_eq!(registry.medium, 0, "{case}");
        assert_eq!(
            (registry.entries.clone(), registry.rtype),
            left,
            "{case}: the table behind the refused start"
        );
    }
}

fn second_record(plan: &Plan, first: &Volume, generation: u64) -> Volume {
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = ShardRecord {
        generation: ShardGeneration::new(generation).expect("a generation above zero"),
        ..fresh_tests::shard_record(0)
    };
    Volume {
        store: fresh_tests::store(shard, record),
        media: Rc::clone(&first.media),
        registry: shared_table(Vec::new()),
    }
}

fn served_once(plan: &Plan, bytes: u64) -> Volume {
    let first = Volume {
        media: seeded_media(bytes),
        ..Volume::fresh(plan, bytes)
    };
    let (end, _) = shared_start(plan, bytes, Role::Fresh, &first);
    assert_eq!(end, Ok((Exit::Stopped, false)));
    first
}

#[test]
fn a_second_record_of_a_lower_generation_than_a_volume_s_roots_is_held_at_each_of_five_starts() {
    let config = six_keys();
    let plan = planned(&config).expect("the configuration of six keys plans");
    let bytes = config.volume_bytes;
    let first = served_once(&plan, bytes);
    let lower = first.shard().generation.get() - 1;
    let second = second_record(&plan, &first, lower);
    let unit = usize::try_from(ACTIVATION_UNIT).expect("the unit fits") * IO_UNIT;
    for (start, role) in [
        Role::Fresh,
        Role::Restart,
        Role::Restart,
        Role::Restart,
        Role::Restart,
    ]
    .into_iter()
    .enumerate()
    {
        let (end, changed) = shared_start(&plan, bytes, role, &second);
        held(end, "a record of a lower generation");
        let outside = (changed.iter())
            .filter(|&&at| !(unit..unit + IO_UNIT).contains(&at))
            .count();
        assert_eq!(
            outside, 0,
            "start {start}: bytes outside the activation unit"
        );
        assert!(
            start == 0 || changed.is_empty(),
            "start {start}: a restart changed {} bytes",
            changed.len()
        );
    }
}

#[test]
fn a_start_over_another_record_s_roots_is_held_once_for_each_reset_of_the_volume_and_serves_at_the_next()
 {
    let config = six_keys();
    let plan = planned(&config).expect("the configuration of six keys plans");
    let bytes = config.volume_bytes;
    for resets in 1..=3_usize {
        for (above, holds) in [(0, resets), (1, 0)] {
            let first = served_once(&plan, bytes);
            for _ in 1..resets {
                let (end, _) = shared_start(&plan, bytes, Role::Restart, &first);
                assert_eq!(end, Ok((Exit::Stopped, false)), "a cold restart");
            }
            let generation = first.shard().generation.get() + above;
            let second = second_record(&plan, &first, generation);
            let case = format!("{resets} resets, a record {above} generations above");
            let mut role = Role::Fresh;
            for start in 0..holds {
                let (end, changed) = shared_start(&plan, bytes, role, &second);
                held(end, &case);
                assert!(
                    changed.is_empty(),
                    "{case}: held start {start} changed {} bytes",
                    changed.len()
                );
                role = Role::Restart;
            }
            let (end, changed) = shared_start(&plan, bytes, role, &second);
            assert_eq!(
                end,
                Ok((Exit::Stopped, false)),
                "{case}: start {holds} is the first whose session stands above the roots' generation"
            );
            assert!(!changed.is_empty(), "{case}: the reset writes both roots");
        }
    }
}
