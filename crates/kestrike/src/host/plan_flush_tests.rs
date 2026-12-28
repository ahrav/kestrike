//! These tests relate each device kind's suffix flush age to the number of journal blocks a fixed sequence of
//! changes occupies.

use std::sync::atomic::Ordering;

use super::{
    CEILING_ROUNDS, LAB, Round, Stepping, Volume, configured, get, hosted, journal_at_rest, opened,
    planned, planned_on, put, tenure_under,
};
use crate::bind::DeviceKind;
use crate::failover::fresh::tests as fresh_tests;
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::lane::Plane;
use crate::host::plan::{SUFFIX, SUFFIX_SMALL};
use crate::host::recover::Role;
use crate::net::owner_tests::OWNER;
use crate::net::{Outcome as Fetched, SessionState, UploadOutcome};
use crate::storage::SuffixRefusal;
use crate::storage::checkpoint::{SuffixBounds, SuffixLimits};
use crate::storage::owner_fixture::set_clock;

/// `None` plans a shared volume.
fn bounds_of(config: &Config, kind: Option<DeviceKind>) -> SuffixBounds {
    let plan = match kind {
        Some(kind) => planned_on(config, kind),
        None => planned(config),
    };
    let plan = plan.expect("the configuration plans");
    let plane = Plane(Box::new(fresh_tests::plane()));
    let hosted = hosted(&plan, &std::rc::Rc::default());
    plan.serving(plane, config.periods, hosted).bounds
}

#[test]
fn a_plan_seals_a_suffix_block_at_250_microseconds_on_nvme_and_at_one_nanosecond_on_the_other_kinds()
 {
    let config = configured();
    let nvme = bounds_of(&config, Some(DeviceKind::Nvme));
    assert_eq!(nvme.limits.flush_ns, 250_000);
    for kind in [None, Some(DeviceKind::Ebs)] {
        assert_eq!(bounds_of(&config, kind), SUFFIX, "{kind:?}");
    }
    let hdd = bounds_of(&config, Some(DeviceKind::Hdd));
    assert_eq!(hdd.limits.flush_ns, 1);
}

#[test]
fn an_hdd_plan_queues_144_blocks_and_holds_256_uncertified_over_a_region_of_1024_blocks_or_more() {
    let sized = |keys_max| {
        let config = Config {
            keys_max,
            ..configured()
        };
        let plan = planned_on(&config, DeviceKind::Hdd).expect("the configuration plans");
        let region = crate::failover::records::delta_blocks(&plan.layout());
        (region, bounds_of(&config, Some(DeviceKind::Hdd)))
    };
    let wide = SuffixBounds {
        limits: SuffixLimits {
            queue_blocks: 144,
            uncertified: 256,
            ..SUFFIX.limits
        },
        step: 256,
        margin: 128,
    };
    assert_eq!(SUFFIX.limits.queue_blocks, 8);
    assert_eq!(sized(256), (1027, wide));
    assert_eq!(sized(255), (1023, SUFFIX_SMALL));
    assert_eq!(wide.admitted(), Ok(()));
}

#[test]
fn a_plan_of_every_kind_holds_256_uncertified_blocks_a_step_of_256_and_a_margin_of_128_over_a_region_of_1024_blocks_or_more()
 {
    let sized = |keys_max, kind: Option<DeviceKind>| {
        let config = Config {
            keys_max,
            ..configured()
        };
        let plan = match kind {
            Some(kind) => planned_on(&config, kind),
            None => planned(&config),
        };
        let plan = plan.expect("the configuration plans");
        let region = crate::failover::records::delta_blocks(&plan.layout());
        let bounds = bounds_of(&config, kind);
        let blocks = (bounds.limits.uncertified, bounds.step, bounds.margin);
        assert_eq!(bounds.admitted(), Ok(()), "{keys_max} keys on {kind:?}");
        (region, blocks, bounds.limits.flush_ns)
    };
    assert_eq!(2 * (256 + 128) + 256, 1_024);
    let kinds = [
        (None, 1),
        (Some(DeviceKind::Ebs), 1),
        (Some(DeviceKind::Hdd), 1),
        (Some(DeviceKind::Nvme), 250_000),
    ];
    for (kind, flush_ns) in kinds {
        let (wide, small) = ((256, 256, 128), (64, 64, 32));
        assert_eq!(sized(256, kind), (1_027, wide, flush_ns), "{kind:?}");
        assert_eq!(sized(255, kind), (1_023, small, flush_ns), "{kind:?}");
        assert_eq!(sized(64, kind), (259, small, flush_ns), "{kind:?}");
    }
}

const CHANGES: u64 = 700;
const APART_NS: u64 = 20_000;

/// Counts the journal blocks occupied by [`CHANGES`] REMOVEs under `bounds`, starting with the journal at rest and
/// appending one REMOVE per round. From the first REMOVE the script advances the storage's clock, which the
/// journal reads, by [`APART_NS`] a round.
fn blocks_of(bounds: SuffixBounds) -> u64 {
    let config = Config {
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the lab configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let (mut rounds, mut open) = (0_u64, false);
    let (mut from, mut taken, mut blocks) = (None::<(u64, u64, u64)>, 0_u64, None::<u64>);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !open {
            open = rounds % 50 == 0 && opened(&volume);
            if !open && rounds == CEILING_ROUNDS + 1_000 {
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        let log = round
            .storage
            .with_suffix(|log| (log.idle(), log.head(), log.durable()));
        let (idle, head, durable) = log.expect("the capture mutex is free ahead of the poll");
        let at_rest = idle && head == durable;
        let (began, base, first) = match from {
            Some(from) => from,
            None if at_rest => *from.insert((rounds, round.now * 1_000, head)),
            None => return,
        };
        let now = base + (rounds - began) * APART_NS;
        set_clock(round.storage, &[Some(now)]);
        if taken < CHANGES {
            let appended = round.storage.probe_append(now);
            assert!(matches!(appended, Some(Ok(_))), "{taken}: {appended:?}");
            taken += 1;
        } else if at_rest {
            blocks = Some(head - first);
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        bounds: Some(bounds),
        ..LAB
    };
    let fresh = (Role::Fresh, &volume);
    let serving = (1, Some(stepping));
    let (exit, _) = tenure_under(&plan, config.volume_bytes, fresh, serving, script);
    assert_eq!(exit, Exit::Stopped);
    blocks.expect("the journal came to rest behind the changes")
}

#[test]
fn changes_twenty_microseconds_apart_share_a_block_by_fourteen_on_nvme_and_by_two_on_the_other_kinds()
 {
    let config = configured();
    let blocks = |kind| blocks_of(bounds_of(&config, kind));
    assert_eq!(blocks(Some(DeviceKind::Nvme)), CHANGES / 14);
    for kind in [None, Some(DeviceKind::Hdd)] {
        assert_eq!(blocks(kind), CHANGES / 2, "{kind:?}");
    }
}

const PACE_ROUNDS: u64 = 1_800;
const A_ROUND: u64 = 18;

fn paced_under_a_store_of_five_milliseconds(bounds: SuffixBounds) -> (u64, u64) {
    let config = Config {
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the lab configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let (mut rounds, mut open, mut began) = (0_u64, false, None::<u64>);
    let (mut taken, mut refused) = (0_u64, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !open {
            open = rounds % 50 == 0 && opened(&volume);
            assert!(rounds < 20 * CEILING_ROUNDS, "the suffix never opened");
            return;
        }
        let log = round
            .storage
            .with_suffix(|log| (log.idle(), log.head(), log.durable()));
        let (idle, head, durable) = log.expect("the capture mutex is free ahead of the poll");
        let began = match began {
            Some(began) => began,
            None if idle && head == durable => *began.insert(rounds),
            None => return,
        };
        if rounds >= began + PACE_ROUNDS {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        for _ in 0..A_ROUND {
            match round.storage.probe_append(round.now * 1_000) {
                Some(Ok(_)) => taken += 1,
                Some(Err(SuffixRefusal::Reserved | SuffixRefusal::Uncertified)) => refused += 1,
                other => panic!("{taken} taken, {refused} refused: {other:?}"),
            }
        }
    };
    let stepping = Stepping {
        bounds: Some(bounds),
        store_us: 5_000,
        ..LAB
    };
    let fresh = (Role::Fresh, &volume);
    let serving = (1, Some(stepping));
    let (exit, _) = tenure_under(&plan, config.volume_bytes, fresh, serving, script);
    assert_eq!(exit, Exit::Stopped);
    (taken, refused)
}

#[test]
fn under_a_store_of_five_milliseconds_an_nvme_plan_s_bounds_refuse_no_record_of_a_block_each_third_round()
 {
    let config = configured();
    let nvme = bounds_of(&config, Some(DeviceKind::Nvme));
    let offered = PACE_ROUNDS * A_ROUND;
    assert_eq!(paced_under_a_store_of_five_milliseconds(nvme), (offered, 0));
    let small = SuffixBounds {
        limits: SuffixLimits {
            flush_ns: nvme.limits.flush_ns,
            ..SUFFIX_SMALL.limits
        },
        ..SUFFIX_SMALL
    };
    let (taken, refused) = paced_under_a_store_of_five_milliseconds(small);
    assert_eq!(taken + refused, offered);
    assert!(
        refused > 0,
        "premise: at this pace the bounds of a region under 1,024 blocks refuse records"
    );
}

fn start_key(n: u64) -> [u8; 32] {
    let mut key = [0x53_u8; 32];
    key[..8].copy_from_slice(&n.to_le_bytes());
    key
}

fn start_object(n: u64, version: u64) -> Vec<u8> {
    let mut bytes = vec![0xC3_u8; 1024];
    bytes[..8].copy_from_slice(&n.to_le_bytes());
    bytes[8..16].copy_from_slice(&version.to_le_bytes());
    bytes
}

#[test]
fn a_restart_just_above_and_just_below_1024_delta_blocks_serves_what_a_tenure_under_the_other_bounds_published()
 {
    const KEYS: u64 = 120;
    for (keys_max, region, own, other) in [
        (256, 1_027, (256, 256, 128), SUFFIX_SMALL),
        (255, 1_023, (64, 64, 32), SUFFIX),
    ] {
        let config = Config {
            endpoint: OWNER.endpoint,
            keys_max,
            ..configured()
        };
        let plan = planned(&config).expect("the configuration plans");
        let row = format!("{keys_max} keys");
        assert_eq!(
            crate::failover::records::delta_blocks(&plan.layout()),
            region,
            "{row}"
        );
        let bounds = bounds_of(&config, None);
        let blocks = (bounds.limits.uncertified, bounds.step, bounds.margin);
        assert_eq!(blocks, own, "{row}: the plan's own bounds");
        assert_ne!(
            bounds, other,
            "{row}: the writer runs under the other bounds"
        );
        let volume = Volume::fresh(&plan, config.volume_bytes);
        let wanted = other.margin * 3 / 4;
        let (mut upload, mut sent) = (None, 0_u64);
        let mut published = std::collections::BTreeMap::new();
        let (mut cut, mut above, mut rounds) = (None::<Volume>, 0_u64, 0_u64);
        let script = &mut |round: &mut Round<'_, '_>| {
            rounds += 1;
            if cut.is_some() {
                return;
            }
            if !opened(&volume) {
                assert!(
                    rounds <= CEILING_ROUNDS + 1_000,
                    "{row}: the suffix did not open"
                );
                return;
            }
            let head = round.storage.with_suffix(|log| log.head()).unwrap_or(0);
            let certified =
                (volume.shard().ancestry.as_slice().last()).map_or(0, |own| own.certified);
            let tail = head.saturating_sub(certified);
            if upload.is_none() && sent >= KEYS && tail >= wanted {
                if journal_at_rest(round) {
                    above = tail;
                    round.control.cut(7);
                    cut = Some(volume.copied());
                    round.stop.store(true, Ordering::Relaxed);
                }
                return;
            }
            let client = &mut round.clients[0];
            if client.state() != SessionState::Active {
                return;
            }
            let (n, version) = (sent % KEYS, 1 + sent / KEYS);
            let object = start_object(n, version);
            let named = (start_key(n), version);
            if let Some(outcome) = put(client, &mut upload, named, &object, round.now).0 {
                assert_eq!(outcome, UploadOutcome::Published, "{row}: PUT {sent}");
                published.insert(n, version);
                sent += 1;
            }
        };
        let writer = Stepping {
            view_us: 500_000,
            bounds: Some(other),
            ..LAB
        };
        let fresh = (Role::Fresh, &volume);
        tenure_under(&plan, config.volume_bytes, fresh, (1, Some(writer)), script);
        let cut = cut.unwrap_or_else(|| panic!("{row}: the power was cut behind {sent} PUTs"));
        assert!(
            above >= wanted && above <= other.limits.uncertified,
            "{row}: the premise: the cut leaves {above} blocks above the certified end, three quarters \
             of the writer's margin or more"
        );
        if other == SUFFIX {
            assert!(
                above > SUFFIX_SMALL.limits.uncertified,
                "{row}: the premise: the tail of {above} blocks passes the blocks the restart's own \
                 bounds hold above a certified end"
            );
        }
        let wanted: Vec<(u64, u64)> = published.into_iter().collect();
        assert_eq!(wanted.len() as u64, KEYS, "{row}");
        let (mut fetch, mut served) = (None, Vec::new());
        let (mut again, mut taken) = (None, None);
        let script = &mut |round: &mut Round<'_, '_>| {
            let client = &mut round.clients[0];
            if let Some(&(n, _)) = wanted.get(served.len()) {
                served.extend(get(client, &mut fetch, start_key(n), round.now));
                return;
            }
            if client.state() != SessionState::Active {
                return;
            }
            let object = start_object(0, u64::MAX);
            let named = (start_key(0), u64::MAX);
            if let Some(outcome) = put(client, &mut again, named, &object, round.now).0 {
                taken = Some(outcome);
                round.stop.store(true, Ordering::Relaxed);
            }
        };
        let restart = (Role::Restart, &cut);
        let ended = tenure_under(&plan, config.volume_bytes, restart, (1, Some(LAB)), script);
        assert_eq!(
            ended,
            (Exit::Stopped, true),
            "{row}: the restart loads warm"
        );
        let expected: Vec<_> = (wanted.iter())
            .map(|&(n, version)| (Fetched::Complete, start_object(n, version)))
            .collect();
        assert!(
            served == expected,
            "{row}: the restart serves each key's last published version, the tail of {above} blocks \
             above the certified end among them"
        );
        assert_eq!(
            taken,
            Some(UploadOutcome::Published),
            "{row}: the restart's tenure takes a PUT under its own bounds"
        );
    }
}
