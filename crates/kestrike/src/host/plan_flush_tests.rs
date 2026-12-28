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
    blocks_under(configured().keys_max, APART_NS, bounds)
}

/// [`blocks_of`] for a sizing of `keys_max` keys, with the storage's clock advanced `apart_ns` a round.
fn blocks_under(keys_max: u64, apart_ns: u64, bounds: SuffixBounds) -> u64 {
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max,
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
        let now = base + (rounds - began) * apart_ns;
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

/// BLOCKS-ON-PACE at the plan. On a shared volume a tenure takes each delta block once, so the owner of 4,096
/// keys, whose region holds 16,387 blocks, lets a block seal by its age each 14,645,755 ns, 240 s over the region.
/// The 700 changes come 5,600,000 ns apart, as the changes of an owner that takes 178.6 a second do. The writer
/// first finds a record in the round of the second change, 5,600,000 ns behind the first, so block `k` turns
/// `5,600,000 + k · 14,645,755` ns behind the first change, which the round `⌈ 1 + k · 2.6153 ⌉` is the first to
/// reach: block 266 seals in round 697, and block 267, which holds the last two changes, in round 700. That is
/// 268 blocks, where two changes a block, the script's count with no pace, are 350. A sizing of 1,024 keys shows
/// those 350: its region of 4,099 blocks has no pace.
#[test]
fn changes_5600_microseconds_apart_take_268_blocks_over_a_shared_region_of_16387_and_350_over_one_with_no_pace()
 {
    assert_eq!(blocks_under(4_096, 5_600_000, SUFFIX), 268);
    assert_eq!(blocks_under(1_024, 5_600_000, SUFFIX), CHANGES / 2);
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
