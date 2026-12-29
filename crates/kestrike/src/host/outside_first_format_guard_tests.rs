//! An image that yields `Held` stays byte-for-byte unchanged through two restarts. After the test zeros the first `LOOK_SPAN` bytes, the owner can format the volume on restart.

use super::*;
use crate::failover::fresh::Check;
use crate::failover::records::ACTIVATION_UNIT;
use crate::failover::restart::Failed;
use crate::host::cause::Cause;
use crate::host::recover::Recovery;
use crate::storage::activation::Fault as Refused;
use crate::storage::device::sim::{Fault, Fill};
use crate::storage::foreign_images::{Held, images};
use crate::storage::store::sim::Arm;
use crate::storage::{DeviceStatus, HeldBack, MetadataOutcome, Unwritten};

const LOOK_SPAN: usize = 262_144;
const ROOT_AREA: usize = 32_768;
const OWN: [u8; 3] = [4, 5, 6];
const EARLIER: [u8; 3] = [1, 2, 3];

fn seeded(plan: &Plan, bytes: u64) -> Volume {
    let _fill = Fill::RANDOM.hold();
    Volume::fresh(plan, bytes)
}

fn words(panic: Box<dyn std::any::Any + Send>) -> String {
    let text = panic.downcast_ref::<String>().cloned();
    text.or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
        .unwrap_or_default()
}

fn idle(plan: &Plan, bytes: u64, role: Role, volume: &Volume) -> Result<bool, String> {
    let script = &mut |round: &mut Round<'_, '_>| round.stop.store(true, Ordering::Relaxed);
    let start = AssertUnwindSafe(|| tenure(plan, bytes, (role, volume), (1, true), script));
    match catch_unwind(start) {
        Ok((_, warm)) => Ok(warm),
        Err(panic) => Err(words(panic)),
    }
}

fn activation_unit() -> std::ops::Range<usize> {
    let at = usize::try_from(ACTIVATION_UNIT).expect("the unit fits") * IO_UNIT;
    at..at + IO_UNIT
}

fn changed_by(
    plan: &Plan,
    bytes: u64,
    role: Role,
    volume: &Volume,
) -> (Result<bool, String>, Vec<usize>) {
    let before = volume.media.borrow().clone();
    let end = idle(plan, bytes, role, volume);
    let media = volume.media.borrow();
    let changed = (0..media.len())
        .filter(|&at| media[at] != before[at])
        .collect();
    (end, changed)
}

fn changed_by_held(plan: &Plan, bytes: u64, role: Role, volume: &Volume, case: &str) -> Vec<usize> {
    let (end, changed) = changed_by(plan, bytes, role, volume);
    let words = end.expect_err(case);
    let ended = match role {
        Role::Fresh => "the sequence ended Rerun(Unactivated)",
        _ => "the bring-up ended Held",
    };
    assert!(words.starts_with(ended), "{case}: {words}");
    changed
}

fn stored_attempts(volume: &Volume) -> u32 {
    let key = crate::storage::store::Key::Shard(crate::storage::store_tests::shard());
    let item = volume.store.0.borrow().current(&key).cloned();
    let record = <ShardRecord as crate::failover::records::Record>::decode(&item.unwrap().value);
    record.unwrap().attempts
}

fn acquisition(
    plan: &Plan,
    bytes: u64,
    volume: &Volume,
    faults: Vec<Option<Fault>>,
) -> (Exit, Option<Cause>, Vec<usize>) {
    let before = volume.media.borrow().clone();
    let (_storage, arena) = initialized(plan, Role::Fresh);
    let gate = HostGate::serving();
    let sim = SimConfig {
        seed: 7,
        capacity: bytes,
        queue_depth: 16,
        max_transfer: 262_144,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    let (disk, control) = sim_attached(sim, Rc::clone(&volume.media), facts_for(bytes, 262_144));
    let disk = reserving_as(disk, &volume.registry, fresh_own(), 1);
    let fencing = Driving::new(&control, faults);
    let log = fresh_tests::Log::default();
    let (role, mut local) = match stored_attempts(volume) {
        0 => (Role::Fresh, fresh_tests::records(&log)),
        _ => {
            let record = fresh_tests::local_record();
            (Role::Restart, fresh_tests::holding(&log, record))
        }
    };
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let limits = disk.reservation_limits().expect("a reserving driver");
    let fencer = Fencer::new(
        &gate,
        connected(disk, fresh_own()),
        limits,
        &arena,
        &fencing,
    );
    let recovered = recover(
        (&gate, &Source::INITIAL),
        (role, reached_over(&volume.store)),
        (&inputs(), &[]),
        Sources {
            client: &mut client(&volume.store),
            local: &mut local,
            plane: &mut fresh_tests::plane(),
            refusals: &mut Refusals::default(),
        },
        fencer,
        serving_clock(&Rc::new(Cell::new(0_u64))),
        (&mut attempts, 0),
    );
    let Recovery::Ended(ended) = recovered else {
        panic!("the acquisition activated");
    };
    let media = volume.media.borrow();
    let changed = (0..media.len())
        .filter(|&at| media[at] != before[at])
        .collect();
    (ended.exit.clone(), ended.cause.clone(), changed)
}

fn tally(keys: &[u8], served: &[(Fetched, Vec<u8>)], tag: u8, version: u64) -> (usize, usize) {
    let (mut own, mut missing) = (0, 0);
    for (&key, (outcome, bytes)) in keys.iter().zip(served) {
        match outcome {
            Fetched::Complete if *bytes == body(tag, key, version) => own += 1,
            Fetched::Missing => missing += 1,
            other => panic!("the GET of key {key} ended {other:?}"),
        }
    }
    (own, missing)
}

fn serves_own(plan: &Plan, bytes: u64, role: Role, volume: &Volume) {
    let cut = filled(plan, bytes, (role, volume), (SECOND, LATER), (&OWN, false));
    let (served_own, served_earlier) = (
        read_back(plan, bytes, &cut, &OWN),
        read_back(plan, bytes, &cut, &EARLIER),
    );
    assert_eq!(tally(&OWN, &served_own, SECOND, LATER), (3, 0));
    assert_eq!(tally(&EARLIER, &served_earlier, FIRST, 0), (0, 3));
}

fn zero_bytes(volume: &Volume, len: usize) {
    volume.media.borrow_mut()[..len].fill(0);
}

fn laid(plan: &Plan, bytes: u64, index: usize) -> (String, Held, Volume) {
    let image = images(IO_UNIT).swap_remove(index);
    let volume = seeded(plan, bytes);
    image.written(&mut volume.media.borrow_mut());
    (image.name.clone(), image.held, volume)
}

fn small_plan() -> (Plan, u64) {
    let config = six_keys();
    let plan = planned(&config).expect("the configuration of six keys plans");
    (plan, config.volume_bytes)
}

#[test]
fn a_fresh_start_over_a_volume_whose_first_format_the_guard_holds_back_changes_no_byte_of_it() {
    let (plan, bytes) = small_plan();
    let new_disk = seeded(&plan, bytes);
    let (end, changed) = changed_by(&plan, bytes, Role::Fresh, &new_disk);
    assert_eq!(end, Ok(false), "a new disk formats");
    let unit = activation_unit();
    assert!(
        changed.iter().any(|at| unit.contains(at)),
        "the comparison sees the activation record of a start that serves"
    );
    let mut written = Vec::new();
    for index in 0..images(IO_UNIT).len() {
        let (name, verdict, volume) = laid(&plan, bytes, index);
        if verdict == Held::Formats {
            continue;
        }
        let changed = changed_by_held(&plan, bytes, Role::Fresh, &volume, &name);
        if let (Some(&first), Some(&last)) = (changed.first(), changed.last()) {
            written.push((name, changed.len(), first, last));
        }
    }
    assert!(
        written.is_empty(),
        "{written:?}: each entry names an image whose first format the guard holds back, the count of \
         bytes its fresh start changed and the first and last of them"
    );
}

#[test]
fn a_fresh_acquisition_ends_at_its_look_with_the_check_its_image_states_and_at_a_read_that_fails() {
    let (plan, bytes) = small_plan();
    let held = |cause: Option<Cause>| match cause {
        Some(Cause::Fresh(Check::Activation(Refused::Held(Unwritten::Guard(held))))) => held,
        other => panic!("the acquisition ended on {other:?}"),
    };
    let unactivated = Exit::Rerun(Rerun::Unactivated);
    let mut checks = (0, 0);
    for index in 0..images(IO_UNIT).len() {
        let (name, verdict, volume) = laid(&plan, bytes, index);
        if verdict == Held::Formats {
            continue;
        }
        let (exit, cause, changed) = acquisition(&plan, bytes, &volume, Vec::new());
        assert_eq!(exit, unactivated, "{name}");
        match (verdict, held(cause)) {
            (
                Held::Pattern(slot, block),
                HeldBack::Pattern {
                    slot: at,
                    block: found,
                    ..
                },
            ) => {
                assert_eq!((at, found), (slot, block), "{name}");
                checks.0 += 1;
            }
            (Held::Signature, HeldBack::Signature) => checks.1 += 1,
            (stated, found) => panic!("{name}: the image states {stated:?}, the look {found:?}"),
        }
        assert!(
            changed.is_empty(),
            "{name}: {} bytes changed",
            changed.len()
        );
        assert_eq!(
            volume.shard().attempts,
            1,
            "{name}: the look follows the bump"
        );
    }
    assert_eq!(checks.0 + checks.1, 35);
    assert!(checks.0 > 0 && checks.1 > 0, "{checks:?}");

    let failing = DeviceStatus::Kernel(-5);
    let place = vec![None, None, Some(Fault::Status(failing))];
    let (exit, cause, changed) = acquisition(&plan, bytes, &seeded(&plan, bytes), place);
    assert_eq!((exit, held(cause)), (unactivated.clone(), HeldBack::Unread));
    assert!(changed.is_empty(), "a failed read of a signature place");

    let slot = vec![Some(Fault::Status(failing))];
    let (exit, cause, changed) = acquisition(&plan, bytes, &seeded(&plan, bytes), slot);
    let read = Check::Read(Failed(Some(failing)));
    assert_eq!((exit, cause), (unactivated, Some(Cause::Fresh(read))));
    assert!(changed.is_empty(), "a failed read of root slot A");
}

#[test]
fn a_fresh_acquisition_that_settled_its_first_bump_ends_over_foreign_bytes_as_an_undisturbed_one() {
    let (plan, bytes) = small_plan();
    let lost = |volume: &Volume| {
        (0..3).for_each(|_| volume.store.schedule(Arm::Pass));
        volume.store.schedule(Arm::Timeout { commit: false });
    };
    let mut held = 0;
    for index in 0..images(IO_UNIT).len() {
        let (name, verdict, undisturbed) = laid(&plan, bytes, index);
        if verdict == Held::Formats {
            continue;
        }
        let (_, _, settled) = laid(&plan, bytes, index);
        lost(&settled);
        let end = acquisition(&plan, bytes, &settled, Vec::new());
        assert_eq!(settled.shard().attempts, 1, "{name}: the second bump");
        assert_eq!(end, acquisition(&plan, bytes, &undisturbed, Vec::new()));
        assert_eq!(end.2, Vec::<usize>::new(), "{name}: a byte changed");
        held += 1;
    }
    assert_eq!(held, 35);
}

#[test]
fn a_resume_ends_over_foreign_bytes_as_a_first_acquisition_does() {
    let (plan, bytes) = small_plan();
    let _resuming = crate::failover::fresh::resume::Resuming::set();
    let mut held = 0;
    for index in 0..images(IO_UNIT).len() {
        let (name, verdict, undisturbed) = laid(&plan, bytes, index);
        if verdict == Held::Formats {
            continue;
        }
        let (_, _, ended) = laid(&plan, bytes, index);
        (0..3).for_each(|_| ended.store.schedule(Arm::Pass));
        ended.store.schedule(Arm::Timeout { commit: true });
        let first = acquisition(&plan, bytes, &ended, Vec::new());
        assert_eq!(first.0, Exit::Rerun(Rerun::Records), "{name}");
        assert_eq!(ended.shard().attempts, 1, "{name}: the first bump landed");
        let resumed = acquisition(&plan, bytes, &ended, Vec::new());
        assert_eq!(ended.shard().attempts, 2, "{name}: the resume's bump");
        assert_eq!(resumed, acquisition(&plan, bytes, &undisturbed, Vec::new()));
        assert_eq!(resumed.2, Vec::<usize>::new(), "{name}: a byte changed");
        held += 1;
    }
    assert_eq!(held, 35);
}

const ANOTHER_VERSION: u16 = 0x8001;

fn another_version(volume: &Volume) {
    let crc = crate::storage::Crc32c::detect();
    for slot in 0..2 {
        let block = &mut volume.media.borrow_mut()[slot * IO_UNIT..(slot + 1) * IO_UNIT];
        block[8..10].copy_from_slice(&ANOTHER_VERSION.to_le_bytes());
        block[64..68].fill(0);
        let sum = crc.checksum(block);
        block[64..68].copy_from_slice(&sum.to_le_bytes());
    }
}

fn under_generation(plan: &Plan, bytes: u64, served: &Volume, generation: u64) -> Volume {
    let record = ShardRecord {
        generation: crate::net::ownership::ShardGeneration::new(generation).expect("nonzero"),
        ..fresh_tests::shard_record(0)
    };
    let layout = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    Volume {
        store: fresh_tests::store(record, layout),
        media: Rc::clone(&served.media),
        ..Volume::fresh(plan, bytes)
    }
}

#[test]
fn a_fresh_start_ahead_of_a_cold_end_that_writes_nothing_ends_at_its_look_and_changes_no_byte() {
    let (plan, bytes) = small_plan();
    let own = fresh_tests::shard_record(0).generation.get();
    let stale = served_first(&plan, bytes);
    let mismatched = served_first(&plan, bytes);
    let other = served_first(&plan, bytes);
    mismatched.media.borrow_mut()[IO_UNIT..2 * IO_UNIT]
        .copy_from_slice(&other.media.borrow()[IO_UNIT..2 * IO_UNIT]);
    let foreign = served_first(&plan, bytes);
    another_version(&foreign);
    let foreign_format = MetadataOutcome::ForeignFormat {
        slot: crate::storage::Slot::A,
        version: ANOTHER_VERSION,
    };
    let ends = [
        (
            "stale-session",
            stale,
            MetadataOutcome::StaleSession,
            "Held",
        ),
        (
            "format-mismatch",
            mismatched,
            MetadataOutcome::FormatMismatch,
            "Held",
        ),
        ("foreign-format", foreign, foreign_format, "Retire"),
    ];
    for (name, served, outcome, restarted) in ends {
        let second = under_generation(&plan, bytes, &served, own - 1);
        let (exit, cause, changed) = acquisition(&plan, bytes, &second, Vec::new());
        let roots = Check::Activation(Refused::Held(Unwritten::Roots(outcome)));
        assert_eq!(
            (exit, cause),
            (Exit::Rerun(Rerun::Unactivated), Some(Cause::Fresh(roots))),
            "{name}"
        );
        assert!(changed.is_empty(), "{name}: {changed:?}");
        let (end, restart) = changed_by(&plan, bytes, Role::Restart, &second);
        let words = end.expect_err(name);
        let ended = format!("the bring-up ended {restarted}");
        assert!(words.starts_with(&ended), "{name}: {words}");
        assert!(
            restart.is_empty(),
            "{name}: the restart changed {restart:?}"
        );
    }
    let reset = served_first(&plan, bytes);
    let above = under_generation(&plan, bytes, &reset, own + 1);
    serves_own(&plan, bytes, Role::Fresh, &above);
}

#[test]
fn a_held_first_format_stays_held_at_each_restart_and_formats_behind_a_zeroing_of_its_look_s_span()
{
    let (plan, bytes) = small_plan();
    let count = images(IO_UNIT).len();
    assert_eq!(count, 47);
    let (mut kept, mut formatted, mut held_past_the_root_area) = (0, 0, Vec::new());
    for index in 0..count {
        let (name, verdict, volume) = laid(&plan, bytes, index);
        if verdict == Held::Formats {
            serves_own(&plan, bytes, Role::Fresh, &volume);
            formatted += 1;
            continue;
        }
        let first = changed_by_held(&plan, bytes, Role::Fresh, &volume, &name);
        assert!(
            first.is_empty(),
            "{name}: the fresh start changed {} bytes",
            first.len()
        );
        for restart in 1..=2 {
            let changed = changed_by_held(&plan, bytes, Role::Restart, &volume, &name);
            assert!(
                changed.is_empty(),
                "{name}: restart {restart} behind the held start changed {} bytes",
                changed.len()
            );
        }

        let (_, _, volume) = laid(&plan, bytes, index);
        changed_by_held(&plan, bytes, Role::Fresh, &volume, &name);
        zero_bytes(&volume, LOOK_SPAN);
        serves_own(&plan, bytes, Role::Restart, &volume);

        let (_, _, volume) = laid(&plan, bytes, index);
        changed_by_held(&plan, bytes, Role::Fresh, &volume, &name);
        zero_bytes(&volume, ROOT_AREA);
        match idle(&plan, bytes, Role::Restart, &volume) {
            Ok(warm) => {
                assert!(!warm, "{name}: a restart with no checkpoint is cold");
            }
            Err(words) => {
                assert!(
                    words.starts_with("the bring-up ended Held"),
                    "{name}: {words}"
                );
                held_past_the_root_area.push(name.clone());
            }
        }
        kept += 1;
    }
    assert_eq!((kept, formatted), (35, 12));
    assert_eq!(
        held_past_the_root_area,
        ["Btrfs", "a ZFS uberblock"],
        "a zeroing of the root area's 32,768 bytes leaves the Btrfs place at 65,600 and the uberblock \
         place at 135,168, and clears each root slot and the name-value list's place at 16,384"
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Damage {
    Crc,
    Ext4,
    Zeroed,
}

fn damaged(volume: &Volume, damage: Damage) {
    let mut media = volume.media.borrow_mut();
    match damage {
        Damage::Crc => {
            media[64] ^= 1;
            media[IO_UNIT + 64] ^= 1;
        }
        Damage::Ext4 => {
            let mut scratch = vec![0; 1 << 20];
            let ext4 = images(IO_UNIT)
                .into_iter()
                .find(|image| image.name == "ext4 with 4,096-byte blocks");
            ext4.expect("the ext4 image").written(&mut scratch);
            media[..2 * IO_UNIT].copy_from_slice(&scratch[..2 * IO_UNIT]);
        }
        Damage::Zeroed => media[..ROOT_AREA].fill(0),
    }
}

fn served_first(plan: &Plan, bytes: u64) -> Volume {
    let fresh = seeded(plan, bytes);
    filled(
        plan,
        bytes,
        (Role::Fresh, &fresh),
        (FIRST, 0),
        (&EARLIER, false),
    )
}

#[test]
fn a_served_volume_whose_root_blocks_were_changed_restarts_under_its_record_and_under_a_second_one()
{
    let (plan, bytes) = small_plan();
    for damage in [Damage::Crc, Damage::Ext4, Damage::Zeroed] {
        let written = served_first(&plan, bytes);
        damaged(&written, damage);
        let served = read_back(&plan, bytes, &written, &EARLIER);
        assert_eq!(
            tally(&EARLIER, &served, FIRST, 0),
            (3, 0),
            "{damage:?}: the record's warm restart reads its checkpoint whatever the root blocks hold"
        );

        let written = served_first(&plan, bytes);
        damaged(&written, damage);
        let again = Volume {
            media: Rc::clone(&written.media),
            ..Volume::fresh(&plan, bytes)
        };
        if damage == Damage::Ext4 {
            let case = "a second record over ext4 blocks";
            let first = changed_by_held(&plan, bytes, Role::Fresh, &again, case);
            assert!(first.is_empty(), "{first:?}");
            let restart = changed_by_held(&plan, bytes, Role::Restart, &again, case);
            assert!(restart.is_empty(), "{restart:?}");
        } else {
            let zeroed = ended_short(&plan, bytes, (Role::Fresh, &again));
            assert!(
                zeroed.starts_with("the bring-up ended Rerun(Cleared)"),
                "{damage:?}: a second record's first start zeros the blocks at or above its session: {zeroed}"
            );
            serves_own(&plan, bytes, Role::Restart, &again);
        }
    }
}
