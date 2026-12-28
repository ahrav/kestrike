//! These tests relate each device kind's suffix flush age to the number of journal blocks a fixed sequence of
//! changes occupies.

use std::sync::atomic::Ordering;

use super::{
    CEILING_ROUNDS, LAB, Round, Stepping, Volume, configured, hosted, opened, planned, planned_on,
    tenure_under,
};
use crate::bind::DeviceKind;
use crate::failover::fresh::tests as fresh_tests;
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::lane::Plane;
use crate::host::plan::SUFFIX;
use crate::host::recover::Role;
use crate::net::owner_tests::OWNER;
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
    for kind in [None, Some(DeviceKind::Ebs), Some(DeviceKind::Hdd)] {
        assert_eq!(bounds_of(&config, kind), SUFFIX, "{kind:?}");
    }
}

#[test]
fn a_plan_of_shared_reach_paces_its_seals_over_five_capture_ceilings_and_one_of_single_reach_paces_none()
 {
    let wide = Config {
        keys_max: 4_096,
        ..configured()
    };
    let region = |plan: &super::Plan| crate::failover::records::delta_blocks(&plan.layout());
    // 300 s over the 16,387 blocks less four margins of 32: 300,000,000,000 / 16,259, rounded down.
    let shared = planned(&wide).expect("the configuration plans");
    assert_eq!((region(&shared), shared.seal_pace_ns), (16_387, 18_451_319));
    // 300 s over the 4,099 blocks less 128 is 75.5 ms a block, which the longest hold of 20 ms cuts.
    let lab = planned(&configured()).expect("the configuration plans");
    assert_eq!((region(&lab), lab.seal_pace_ns), (4_099, 20_000_000));
    // The identity table gives an EBS volume shared reach, and instance storage and a rotating disk the reach of
    // one host.
    let paces = [
        (DeviceKind::Ebs, 18_451_319),
        (DeviceKind::Nvme, 0),
        (DeviceKind::Hdd, 0),
    ];
    for (kind, pace_ns) in paces {
        let plan = planned_on(&wide, kind).expect("the configuration plans");
        assert_eq!(plan.seal_pace_ns, pace_ns, "{kind:?}");
    }
}

#[test]
fn an_nvme_plan_holds_256_uncertified_blocks_a_step_of_256_and_a_margin_of_128_over_a_region_of_1024_blocks_or_more()
 {
    let sized = |keys_max| {
        let config = Config {
            keys_max,
            ..configured()
        };
        let plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
        let region = crate::failover::records::delta_blocks(&plan.layout());
        (region, bounds_of(&config, Some(DeviceKind::Nvme)))
    };
    let wide = SuffixBounds {
        limits: SuffixLimits {
            flush_ns: 250_000,
            uncertified: 256,
            ..SUFFIX.limits
        },
        step: 256,
        margin: 128,
    };
    let narrow = SuffixBounds {
        limits: SuffixLimits {
            flush_ns: 250_000,
            ..SUFFIX.limits
        },
        ..SUFFIX
    };
    assert_eq!(
        (SUFFIX.limits.uncertified, SUFFIX.step, SUFFIX.margin),
        (64, 64, 32)
    );
    assert_eq!(sized(256), (1027, wide));
    assert_eq!(sized(255), (1023, narrow));
    assert_eq!(sized(64), (259, narrow));
    for bounds in [wide, narrow] {
        assert_eq!(bounds.admitted(), Ok(()));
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

const SPREAD: u64 = 1_000;
const SPREAD_ROUNDS: u64 = 20;

/// Counts the journal blocks that the second half of [`SPREAD`] REMOVEs take on the plan's owner of a shared
/// volume, one REMOVE each [`SPREAD_ROUNDS`] rounds of 100 microseconds from a journal at rest, and returns the
/// plan's pace beside them.
fn blocks_of_the_second_half_of_a_spread_load() -> (u64, u64) {
    let config = Config {
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the lab configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let (mut rounds, mut open) = (0_u64, false);
    let (mut began, mut taken) = (None::<u64>, 0_u64);
    let (mut half, mut blocks) = (None::<u64>, None::<u64>);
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
        let began = match began {
            Some(began) => began,
            None if at_rest => *began.insert(rounds),
            None => return,
        };
        if taken < SPREAD {
            if (rounds - began).is_multiple_of(SPREAD_ROUNDS) {
                if taken == SPREAD / 2 {
                    half = Some(head);
                }
                let appended = round.storage.probe_append(round.now * 1_000);
                assert!(matches!(appended, Some(Ok(_))), "{taken}: {appended:?}");
                taken += 1;
            }
        } else if at_rest {
            blocks = half.map(|half| head - half);
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let serving = (1, Some(LAB));
    let (exit, _) = tenure_under(&plan, config.volume_bytes, fresh, serving, script);
    assert_eq!(exit, Exit::Stopped);
    let blocks = blocks.expect("the journal came to rest behind the changes");
    (blocks, plan.seal_pace_ns)
}

#[test]
fn the_plan_s_owner_of_a_shared_volume_seals_a_block_each_twenty_milliseconds_under_changes_two_milliseconds_apart()
 {
    let (blocks, pace_ns) = blocks_of_the_second_half_of_a_spread_load();
    assert_eq!(pace_ns, 20_000_000);
    assert!(
        (49..=51).contains(&blocks),
        "{blocks} blocks: the second 500 changes arrive over one second, behind the blocks the tenure earned \
         ahead of the load, so they take a block each 20 ms, ten to a block; a block each takes 500, and a \
         block sealed when full takes 9"
    );
}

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
    let shared = SuffixBounds {
        limits: SuffixLimits {
            flush_ns: nvme.limits.flush_ns,
            ..SUFFIX.limits
        },
        ..SUFFIX
    };
    let (taken, refused) = paced_under_a_store_of_five_milliseconds(shared);
    assert_eq!(taken + refused, offered);
    assert!(
        refused > 0,
        "premise: at this pace the shared volume's bounds refuse records"
    );
}
