//! An image that yields `Held` stays byte-for-byte unchanged through two restarts. After the test zeros the first `LOOK_SPAN` bytes, the owner can format the volume on restart.

use super::*;
use crate::failover::records::ACTIVATION_UNIT;
use crate::storage::device::sim::Fill;
use crate::storage::foreign_images::{Held, images};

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
    assert!(
        words.starts_with("the bring-up ended Held"),
        "{case}: {words}"
    );
    changed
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
    let mut written = Vec::new();
    for index in 0..images(IO_UNIT).len() {
        let (name, verdict, volume) = laid(&plan, bytes, index);
        if verdict == Held::Formats {
            continue;
        }
        let (end, changed) = changed_by(&plan, bytes, Role::Fresh, &volume);
        assert!(end.is_err(), "{name}: the start served");
        if let (Some(&first), Some(&last)) = (changed.first(), changed.last()) {
            written.push((name, changed.len(), first, last));
        }
    }
    assert!(
        written.is_empty(),
        "{written:?}: each entry names an image whose first format the guard holds back, the count of \
         bytes its fresh start changed and the first and last of them. `Fresh::run` writes the \
         activation unit at byte 32,768 ahead of the bring-up that asks the guard"
    );
}

#[test]
fn a_held_first_format_stays_held_at_each_restart_and_formats_behind_a_zeroing_of_its_look_s_span()
{
    let (plan, bytes) = small_plan();
    let count = images(IO_UNIT).len();
    assert_eq!(count, 47);
    let unit = activation_unit();
    let outside = |changed: &[usize]| changed.iter().filter(|at| !unit.contains(at)).count();
    let (mut kept, mut formatted, mut held_past_the_root_area) = (0, 0, Vec::new());
    for index in 0..count {
        let (name, verdict, volume) = laid(&plan, bytes, index);
        if verdict == Held::Formats {
            serves_own(&plan, bytes, Role::Fresh, &volume);
            formatted += 1;
            continue;
        }
        let first = changed_by_held(&plan, bytes, Role::Fresh, &volume, &name);
        assert_eq!(
            outside(&first),
            0,
            "{name}: bytes outside the activation unit"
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
            let unit = activation_unit();
            assert!(first.iter().all(|at| unit.contains(at)), "{first:?}");
            let restart = changed_by_held(&plan, bytes, Role::Restart, &again, case);
            assert!(restart.is_empty(), "{restart:?}");
        } else {
            serves_own(&plan, bytes, Role::Fresh, &again);
        }
    }
}
