//! These tests relate each device kind's suffix flush age to the number of journal blocks a fixed sequence of
//! changes occupies.

use std::sync::atomic::Ordering;

use super::{
    CEILING_ROUNDS, LAB, Round, Stepping, Volume, configured, opened, planned, planned_on,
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
    plan.serving(plane, config.periods).bounds
}

#[test]
fn a_plan_seals_a_suffix_block_at_100_microseconds_on_nvme_and_at_one_nanosecond_on_the_other_kinds()
 {
    let config = configured();
    let nvme = bounds_of(&config, Some(DeviceKind::Nvme));
    assert_eq!(nvme.limits.flush_ns, 100_000);
    let limits = SuffixLimits {
        flush_ns: 1,
        ..nvme.limits
    };
    assert_eq!(
        SuffixBounds { limits, ..nvme },
        SUFFIX,
        "the kinds differ in the flush age alone"
    );
    for kind in [None, Some(DeviceKind::Ebs), Some(DeviceKind::Hdd)] {
        assert_eq!(bounds_of(&config, kind), SUFFIX, "{kind:?}");
    }
}

const CHANGES: u64 = 600;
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

/// On `DeviceKind::Nvme`, the sixth REMOVE's poll seals the block at age 100 microseconds. On the other kinds the
/// second REMOVE's poll seals the block.
#[test]
fn changes_twenty_microseconds_apart_share_a_block_by_six_on_nvme_and_by_two_on_the_other_kinds() {
    let config = configured();
    let blocks = |kind| blocks_of(bounds_of(&config, kind));
    assert_eq!(blocks(Some(DeviceKind::Nvme)), CHANGES / 6);
    for kind in [None, Some(DeviceKind::Hdd)] {
        assert_eq!(blocks(kind), CHANGES / 2, "{kind:?}");
    }
}
