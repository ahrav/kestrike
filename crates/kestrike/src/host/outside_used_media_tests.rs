//! These tests check which record supplies each key after restart on reused shard media.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::*;
use crate::failover::records::{ACTIVATION_UNIT, ROOT_UNITS};

const FIRST: u8 = 0xA1;
const SECOND: u8 = 0xB2;
const LATER: u64 = 7;

fn body(tag: u8, key: u8, version: u64) -> Vec<u8> {
    let mut bytes = vec![tag; 1024];
    bytes[0] = key;
    bytes[1..9].copy_from_slice(&version.to_le_bytes());
    bytes
}

fn lab() -> Config {
    Config {
        endpoint: OWNER.endpoint,
        ..configured()
    }
}

/// `filled` cuts power after the journal reaches rest following the final published PUT. It expects the tenure to load a checkpoint exactly when `loads` is true. PUTs begin after the shard record names a checkpoint and its last ancestry suffix names a session that differs from the pre-tenure `earlier` value.
fn filled(
    plan: &Plan,
    bytes: u64,
    (role, volume): (Role, &Volume),
    (tag, version): (u8, u64),
    (keys, loads): (&[u8], bool),
) -> Volume {
    let earlier = last_suffix(volume).map(|suffix| suffix.session);
    let (mut upload, mut done, mut open) = (None, 0_usize, false);
    let (mut rounds, mut cut) = (0_u64, None::<Volume>);
    let script = &mut |round: &mut Round<'_, '_>| {
        if cut.is_some() {
            return;
        }
        rounds += 1;
        if !open {
            let own = last_suffix(volume).map(|suffix| suffix.session);
            open = volume.shard().checkpoint.is_some() && own.is_some() && own != earlier;
            assert!(rounds <= CEILING_ROUNDS + 1_000, "the suffix did not open");
            return;
        }
        if let Some(&key) = keys.get(done) {
            let object = (object_key(key), version);
            let bytes = body(tag, key, version);
            let client = &mut round.clients[0];
            if let (Some(outcome), _) = put(client, &mut upload, object, &bytes, round.now) {
                assert_eq!(outcome, UploadOutcome::Published);
                done += 1;
            }
            return;
        }
        if journal_at_rest(round) {
            round.control.cut(7);
            cut = Some(volume.copied());
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let (_, warm) = tenure(plan, bytes, (role, volume), (1, true), script);
    assert_eq!(
        warm, loads,
        "a tenure loads a checkpoint exactly when its record names one"
    );
    cut.expect("the power was cut behind the last PUT")
}

fn last_suffix(volume: &Volume) -> Option<Suffix> {
    volume.shard().ancestry.as_slice().last().copied()
}

fn read_back(plan: &Plan, bytes: u64, volume: &Volume, keys: &[u8]) -> Vec<(Fetched, Vec<u8>)> {
    let (mut fetch, mut served) = (None, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let Some(&key) = keys.get(served.len()) else {
            round.stop.store(true, Ordering::Relaxed);
            return;
        };
        served.extend(get(
            &mut round.clients[0],
            &mut fetch,
            object_key(key),
            round.now,
        ));
    };
    let (exit, warm) = tenure(plan, bytes, (Role::Restart, volume), (1, true), script);
    assert_eq!((exit, warm), (Exit::Stopped, true));
    served
}

fn zero(volume: &Volume, units: std::ops::Range<u64>) {
    let unit = u64::try_from(IO_UNIT).expect("the unit fits");
    let at = |unit_index: u64| usize::try_from(unit_index * unit).expect("the media fits memory");
    volume.media.borrow_mut()[at(units.start)..at(units.end)].fill(0);
}

#[derive(Debug, PartialEq, Eq)]
struct Served {
    own: usize,
    earlier: usize,
    replaced: usize,
}

fn history(clear: impl FnOnce(&Plan, &Volume), zeroes: bool) -> Served {
    let second: Vec<u8> = (31..=40).rev().collect();
    history_of((40, 0), &second, clear, (0, zeroes))
}

fn ended_short(plan: &Plan, bytes: u64, (role, volume): (Role, &Volume)) -> String {
    let idle = &mut |round: &mut Round<'_, '_>| round.stop.store(true, Ordering::Relaxed);
    let start = AssertUnwindSafe(|| tenure(plan, bytes, (role, volume), (1, true), idle));
    let ended = catch_unwind(start).expect_err("the start serves");
    ended.downcast_ref::<String>().cloned().unwrap_or_default()
}

/// `history_of` returns what the second record serves after restart for keys `1..=first + warm`. The first record publishes keys `1..=first` at version 0 during cold tenure. If `warm > 0`, it publishes the next `warm` keys at version 0 after restart. Between power cuts, `clear` modifies the shared media and the second record publishes `second` at [`LATER`]. The second record's first `refused` starts preserve the metadata prefix, and its next start performs the writes: the first ends at its look, and each later one ends held at the root of an earlier tenure at or above its session.
fn history_of(
    (first, warm): (u8, u8),
    second: &[u8],
    clear: impl FnOnce(&Plan, &Volume),
    (refused, zeroes): (u32, bool),
) -> Served {
    let config = lab();
    let plan = planned(&config).expect("the lab configuration plans");
    let bytes = config.volume_bytes;
    let cold: Vec<u8> = (1..=first).collect();
    let later: Vec<u8> = (first + 1..=first + warm).collect();
    let first: Vec<u8> = (1..=first + warm).collect();
    let fresh = Volume::fresh(&plan, bytes);
    let mut written = filled(
        &plan,
        bytes,
        (Role::Fresh, &fresh),
        (FIRST, 0),
        (&cold, false),
    );
    let mut warm_tenure = None;
    if !later.is_empty() {
        let restart = (Role::Restart, &written);
        written = filled(&plan, bytes, restart, (FIRST, 0), (&later, true));
        warm_tenure = last_suffix(&written);
    }
    clear(&plan, &written);
    let again = Volume {
        media: Rc::clone(&written.media),
        ..Volume::fresh(&plan, bytes)
    };
    let prefix = usize::try_from(plan.layout().units).expect("the prefix fits memory") * IO_UNIT;
    let mut role = Role::Fresh;
    for start in 0..refused {
        let before = again.media.borrow()[..prefix].to_vec();
        let held = ended_short(&plan, bytes, (role, &again));
        let ends = match start {
            0 => "the sequence ended Rerun(Unactivated)",
            _ => "the bring-up ended Held",
        };
        assert!(held.starts_with(ends), "start {start}: {held}");
        assert!(
            again.media.borrow()[..prefix] == before[..],
            "the held start wrote the prefix"
        );
        role = Role::Restart;
    }
    if zeroes {
        let before = again.media.borrow()[..prefix].to_vec();
        let ended = ended_short(&plan, bytes, (role, &again));
        assert!(
            ended.starts_with("the bring-up ended Rerun(Cleared)"),
            "{ended}"
        );
        let after = again.media.borrow()[..prefix].to_vec();
        let units = before
            .as_chunks::<IO_UNIT>()
            .0
            .iter()
            .zip(after.as_chunks::<IO_UNIT>().0);
        let changed: Vec<usize> = (0..)
            .zip(units)
            .filter_map(|(unit, (before, after))| (before != after).then_some(unit))
            .collect();
        let region = prefix / IO_UNIT - delta_blocks(&plan.layout()) as usize;
        let zero = |unit: &usize| {
            after[unit * IO_UNIT..][..IO_UNIT]
                .iter()
                .all(|&byte| byte == 0)
        };
        let roots = usize::try_from(ROOT_UNITS).expect("the root area fits memory");
        assert!(
            changed.iter().all(|unit| *unit >= roots),
            "the start that ended for a rerun wrote the root area: units {changed:?}"
        );
        let journal: Vec<usize> = changed.into_iter().filter(|unit| *unit >= region).collect();
        assert!(
            !journal.is_empty() && journal.iter().all(zero),
            "the start that ended for a rerun changed units {journal:?} of the delta region: each \
             reads zero"
        );
        role = Role::Restart;
    }
    let cut = filled(
        &plan,
        bytes,
        (role, &again),
        (SECOND, LATER),
        (second, false),
    );
    if let Some(earlier) = warm_tenure {
        let own = last_suffix(&cut).expect("the second record names its suffix");
        assert!(
            own.session > earlier.session && own.start < earlier.start && earlier.start < own.end,
            "the second record's suffix {own:?} runs under a later session over the units of the \
             first record's blocks of {earlier:?}"
        );
    }
    let served = read_back(&plan, bytes, &cut, &first);
    assert_eq!(served.len(), first.len());
    let mut counts = Served {
        own: 0,
        earlier: 0,
        replaced: 0,
    };
    for (&key, (outcome, bytes)) in first.iter().zip(&served) {
        let stored = second.contains(&key);
        let earlier = *bytes == body(FIRST, key, 0);
        match outcome {
            Fetched::Complete if stored && *bytes == body(SECOND, key, LATER) => counts.own += 1,
            Fetched::Complete if stored && earlier => counts.replaced += 1,
            Fetched::Complete if earlier => counts.earlier += 1,
            Fetched::Missing if !stored => {}
            other => panic!("the GET of key {key} ended {other:?}"),
        }
    }
    counts
}

const OWN_ALONE: Served = Served {
    own: 10,
    earlier: 0,
    replaced: 0,
};

#[test]
fn a_second_record_over_media_zeroed_through_the_prefix_serves_its_own_objects_alone() {
    let served = history(|plan, volume| zero(volume, 0..plan.layout().units), false);
    assert_eq!(served, OWN_ALONE);
}

#[test]
fn a_second_record_over_media_whose_roots_and_delta_region_were_zeroed_serves_its_own_objects_alone()
 {
    let zeroed = |plan: &Plan, volume: &Volume| {
        let layout = plan.layout();
        let units = layout.units;
        zero(volume, 0..ROOT_UNITS);
        zero(volume, units - delta_blocks(&layout)..units);
    };
    assert_eq!(history(zeroed, false), OWN_ALONE);
}

/// After the roots are cleared, replay serves only keys `31..=40`, which the second record published at [`LATER`].
#[test]
fn a_second_record_over_media_whose_roots_alone_were_zeroed_serves_no_object_of_the_first_record() {
    let served = history(|_, volume| zero(volume, 0..ROOT_UNITS), true);
    assert_eq!(
        served, OWN_ALONE,
        "the restart served the first record's objects under keys the second record never stored, or in \
         place of objects the second record published at a later version"
    );
}

#[test]
fn a_second_record_over_media_whose_first_megabyte_was_zeroed_serves_its_own_objects_alone() {
    let _pace = BlockAChange::held();
    let second: Vec<u8> = (51..=200).rev().collect();
    let megabyte = |plan: &Plan, volume: &Volume| {
        let layout = plan.layout();
        let cleared = 256 - (layout.units - delta_blocks(&layout));
        assert_eq!(
            cleared, 127,
            "the megabyte ends inside the first record's two hundred blocks"
        );
        zero(volume, 0..256);
    };
    let served = history_of((200, 0), &second, megabyte, (0, true));
    let own = Served {
        own: 150,
        earlier: 0,
        replaced: 0,
    };
    assert_eq!(served, own);
}

#[test]
fn a_second_record_over_untouched_media_of_a_one_tenure_record_is_held_once_and_then_serves_its_own_objects_alone()
 {
    let second: Vec<u8> = (31..=40).rev().collect();
    let served = history_of((40, 0), &second, |_, _| {}, (1, false));
    assert_eq!(served, OWN_ALONE);
}

#[test]
fn a_second_record_over_untouched_media_of_a_two_tenure_record_restarts_warm_on_its_own_objects_alone()
 {
    // The second start's session is the one that the earlier record's warm tenure wrote its blocks and its root under.
    let _pace = BlockAChange::held();
    let second: Vec<u8> = (11..=170).rev().collect();
    let served = history_of((10, 10), &second, |_, _| {}, (2, false));
    assert_eq!(served, OWN_ALONE);
}

#[test]
fn a_restart_over_foreign_bytes_where_a_killed_owner_was_writing_is_warm_and_returns_none_of_them()
{
    let _memory = super::holding_mib(330);
    let config = Config {
        volume_bytes: 1 << 26,
        ..lab()
    };
    let plan = planned(&config).expect("the lab configuration plans");
    let bytes = config.volume_bytes;
    let layout = plan.layout();
    let keys = [1, 2, 3];
    let prefix = usize::try_from(layout.units).expect("the prefix fits memory");
    let journal = prefix - delta_blocks(&layout) as usize;
    let last = |volume: &Volume, blank: &[u8], units: std::ops::Range<usize>| {
        let media = volume.media.borrow();
        let written = |unit: &usize| {
            let at = unit * IO_UNIT..(unit + 1) * IO_UNIT;
            media[at.clone()] != blank[at]
        };
        units.rev().find(written).expect("the owner wrote there")
    };
    super::on_threads(
        crate::storage::foreign_images::host_pages(),
        |(page, foreign)| {
            for len in [IO_UNIT, IO_UNIT / 2] {
                for place in 0..7 {
                    let fresh = Volume::fresh(&plan, bytes);
                    let blank = fresh.media.borrow().clone();
                    let owner = (Role::Fresh, &fresh);
                    let killed = filled(&plan, bytes, owner, (FIRST, 0), (&keys, false));
                    let named = killed.shard().checkpoint.expect("a named checkpoint").slot;
                    let slot = layout.prefix_unit(1 - named, 0).expect("a second slot");
                    let filled_unit = last(&killed, &blank, prefix..blank.len() / IO_UNIT);
                    let (name, unit) = [
                        ("root slot A", 0),
                        ("root slot B", 1),
                        ("the activation unit", ACTIVATION_UNIT as usize),
                        ("the slot no record names", slot as usize),
                        (
                            "the suffix's next block",
                            last(&killed, &blank, journal..prefix) + 1,
                        ),
                        ("a payload unit no entry names", filled_unit + 1),
                        ("a filled payload unit", filled_unit),
                    ][place];
                    let at = unit * IO_UNIT;
                    killed.media.borrow_mut()[at..at + len].copy_from_slice(&foreign[..len]);
                    let case = format!("{page}, {len} bytes at {name}");
                    let served = read_back(&plan, bytes, &killed, &keys);
                    assert_eq!(served.len(), keys.len(), "{case}");
                    let whole = |key: u8, (outcome, bytes): &(Fetched, Vec<u8>)| {
                        *outcome == Fetched::Complete && *bytes == body(FIRST, key, 0)
                    };
                    let lost: Vec<_> = (keys.iter().zip(&served))
                        .filter(|(key, served)| !whole(**key, served))
                        .map(|(_, served)| served.clone())
                        .collect();
                    let refused = (Fetched::Failed(Status::IntegrityError), Vec::new());
                    let expected = match unit == filled_unit {
                        true => vec![refused],
                        false => Vec::new(),
                    };
                    assert_eq!(lost, expected, "{case}");
                }
            }
        },
    );
}

#[path = "outside_first_format_guard_tests.rs"]
mod first_format_guard;

#[path = "single_reach_used_media_tests.rs"]
mod single_reach;
