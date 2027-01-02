use std::path::PathBuf;

use crate::failover::bounds::{Bounds, BoundsError, Parameter};

use crate::failover::single_reach::WINDOW_MAX_US;
use crate::failover::standbys::{MAX_SLOTS, Zone};
use crate::failover::zone_loop::config::*;
use crate::failover::zone_loop::directory::{Directory, ReconcilerProjection};

use super::directory::{directory, listing, report_keys};

pub(crate) const REPORT_PERIOD_US: u64 = TICK_US;

fn owner() -> OwnerBounds {
    OwnerBounds {
        registrant_max: 8,
        retry_max: 2,
        window: 36,
        report_deadline: 10,
        report_period: 20,
        clock_error: 5,
    }
}

fn config_with(shards: usize, report_period_us: u64) -> ZoneConfig {
    let directory = PathBuf::from("/etc/kestrike/zone-1.directory");
    let name = "us-east-1a".into();
    ZoneConfig::defaults(
        Zone(1),
        name,
        shards,
        owner(),
        directory,
        report_period_us,
        Controller::Absent,
    )
}

pub(crate) fn config_of(shards: usize) -> ZoneConfig {
    config_with(shards, REPORT_PERIOD_US)
}

pub(crate) fn bounds() -> ZoneBounds {
    config_of(8).validate().unwrap()
}

fn refusal(change: impl FnOnce(&mut ZoneConfig)) -> ConfigRefusal {
    let mut config = config_of(8);
    change(&mut config);
    config.validate().unwrap_err()
}

#[test]
fn the_default_configuration_validates() {
    let bounds = bounds();
    let c = bounds.config();
    assert_eq!(c.report_period_us, 10_000_000);
    assert_eq!(c.tick_us, 10_000_000);
    assert_eq!((c.fresh_periods, c.silent_periods), (3, 6));
    assert_eq!(
        (c.stopped_dwell_us, c.impaired_dwell_us),
        (300_000_000, 180_000_000)
    );
    assert_eq!((c.absent_ticks, c.loss_ticks), (2, 2));
    assert_eq!(
        (c.attach_settle_us, c.attach_stuck_us),
        (30_000_000, 900_000_000)
    );
    assert_eq!(c.detach_settle_us, 300_000_000);
    assert_eq!(c.debt_max_us, 3 * c.detach_settle_us);
    assert_eq!(
        (c.enroll_stuck_us, c.create_settle_us),
        (300_000_000, 300_000_000)
    );
    assert_eq!(c.standby_target_us, 600_000_000);
    assert_eq!((c.replacements_inflight_max, c.create_attempts_max), (1, 3));
    assert_eq!(
        (c.create_backoff_us, c.create_backoff_max_us),
        (60_000_000, 600_000_000)
    );
    assert_eq!(c.enroll_inflight_max, 4);
    assert_eq!(
        (c.attach_starts_per_window, c.attach_window_us),
        (16, 600_000_000)
    );
    assert_eq!(
        c.host_hold,
        Fraction {
            numerator: 1,
            denominator: 4
        }
    );
    assert_eq!((c.standbys_per_host_max, HOST_ROLES_MAX), (10, 10));
    assert_eq!(c.population_cap, 8);
    assert_eq!((c.writes_per_tick, c.calls_per_tick), (32, 8));
    assert_eq!(c.controller, Controller::Absent);
    assert_eq!(bounds.fresh_us(), 30_000_000);
    assert_eq!(bounds.silent_us(), 60_000_000);
    assert_eq!(bounds.unserved_us(), 1_083_000_000);
    assert_eq!(bounds.cap_below_shards(&directory(4, 8)), None);
    assert_eq!(*bounds.bounds(), Bounds::new(8, 2, 36, 10, 20, 5).unwrap());
    assert_eq!(bounds.bounds().pair_cap(), 8);
}

/// A configuration that names a deploy controller validates to bounds that differ from the default's in that
/// value alone.
#[test]
fn a_configuration_that_names_a_deploy_controller_validates_with_every_other_bound_unchanged() {
    let mut config = config_of(8);
    config.controller = Controller::Serves;
    let served = config.validate().unwrap();
    assert_eq!(served.config().controller, Controller::Serves);
    assert_eq!(served, bounds().served());
    assert_ne!(served, bounds());
}

#[test]
fn defaults_keep_the_report_period_and_take_the_census_cap_from_the_shard_count() {
    let mut config = config_with(5, 20_000_000);
    assert_eq!(
        (config.tick_us, config.report_period_us),
        (10_000_000, 20_000_000)
    );
    assert_eq!(config.population_cap, 5);
    config.fresh_periods = 4;
    config.silent_periods = 5;
    config.owner.registrant_max = 3;
    let bounds = config.validate().unwrap();
    assert_eq!(
        (bounds.fresh_us(), bounds.silent_us()),
        (80_000_000, 100_000_000)
    );
    let owner = bounds.bounds();
    assert_eq!(
        (owner.registrant_max(), owner.pair_cap(), owner.retry_max()),
        (3, 3, 2)
    );
    assert_eq!(
        (
            owner.window(),
            owner.report_deadline(),
            owner.report_period()
        ),
        (36, 10, 20)
    );
    assert!(config_of(1).validate().is_ok());
    assert!(config_of(MAX_SLOTS).validate().is_ok());
    assert_eq!(
        config_of(0).validate().unwrap_err(),
        ConfigRefusal::Zero(Field::PopulationCap)
    );
    assert_eq!(
        config_of(MAX_SLOTS + 1).validate().unwrap_err(),
        ConfigRefusal::PopulationCap
    );
}

fn zone_directory(zone: Zone, shards: u32) -> Directory<ReconcilerProjection> {
    let mut listing = listing(4, shards);
    listing.zone = zone;
    (listing.hosts.iter_mut()).for_each(|h| h.placement.zone = zone);
    (listing.shards.iter_mut()).for_each(|s| s.zone = zone);
    let keys = report_keys(&listing);
    Directory::new(listing, keys).unwrap()
}

#[test]
fn validation_keeps_the_values_the_caller_supplies() {
    let mut config = ZoneConfig::defaults(
        Zone(2),
        "eu-west-3c".into(),
        8,
        owner(),
        PathBuf::from("/srv/zone-2/directory"),
        REPORT_PERIOD_US,
        Controller::Serves,
    );
    config.loss_ticks = 3;
    config.population_cap = 5;
    let bounds = config.validate().unwrap();
    let c = bounds.config();
    assert_eq!((c.zone, c.name.as_str()), (Zone(2), "eu-west-3c"));
    assert_eq!(c.directory, PathBuf::from("/srv/zone-2/directory"));
    assert_eq!(c.controller, Controller::Serves);
    assert_eq!((c.loss_ticks, c.population_cap), (3, 5));
    assert_eq!(
        bounds.cap_below_shards(&zone_directory(Zone(2), 8)),
        Some(CapBelowShards { cap: 5, shards: 8 })
    );
    assert_eq!(bounds.cap_below_shards(&directory(4, 8)), None);
}

#[test]
fn the_default_timers_admit_report_periods_from_the_tick_to_below_a_sixth_of_the_target() {
    let period = |report_period_us| config_with(8, report_period_us).validate().err();
    assert_eq!(period(TICK_US - 1), Some(ConfigRefusal::Tick));
    assert_eq!(period(TICK_US), None);
    assert_eq!(period(99_999_999), None);
    assert_eq!(period(100_000_000), Some(ConfigRefusal::Silence));
}

#[test]
fn a_zero_value_refuses_naming_its_field() {
    type Change = fn(&mut ZoneConfig);
    let cases: [(Change, Field); 27] = [
        (|c| c.report_period_us = 0, Field::ReportPeriodUs),
        (|c| c.tick_us = 0, Field::TickUs),
        (|c| c.fresh_periods = 0, Field::FreshPeriods),
        (|c| c.silent_periods = 0, Field::SilentPeriods),
        (|c| c.stopped_dwell_us = 0, Field::StoppedDwellUs),
        (|c| c.impaired_dwell_us = 0, Field::ImpairedDwellUs),
        (|c| c.absent_ticks = 0, Field::AbsentTicks),
        (|c| c.loss_ticks = 0, Field::LossTicks),
        (|c| c.attach_settle_us = 0, Field::AttachSettleUs),
        (|c| c.attach_stuck_us = 0, Field::AttachStuckUs),
        (|c| c.detach_settle_us = 0, Field::DetachSettleUs),
        (|c| c.debt_max_us = 0, Field::DebtMaxUs),
        (|c| c.enroll_stuck_us = 0, Field::EnrollStuckUs),
        (|c| c.create_settle_us = 0, Field::CreateSettleUs),
        (|c| c.standby_target_us = 0, Field::StandbyTargetUs),
        (
            |c| c.replacements_inflight_max = 0,
            Field::ReplacementsInflightMax,
        ),
        (|c| c.create_attempts_max = 0, Field::CreateAttemptsMax),
        (|c| c.create_backoff_us = 0, Field::CreateBackoffUs),
        (|c| c.create_backoff_max_us = 0, Field::CreateBackoffMaxUs),
        (|c| c.enroll_inflight_max = 0, Field::EnrollInflightMax),
        (
            |c| c.attach_starts_per_window = 0,
            Field::AttachStartsPerWindow,
        ),
        (|c| c.attach_window_us = 0, Field::AttachWindowUs),
        (|c| c.host_hold.denominator = 0, Field::HostHold),
        (|c| c.standbys_per_host_max = 0, Field::StandbysPerHostMax),
        (|c| c.population_cap = 0, Field::PopulationCap),
        (|c| c.writes_per_tick = 0, Field::WritesPerTick),
        (|c| c.calls_per_tick = 0, Field::CallsPerTick),
    ];
    for (change, field) in cases {
        assert_eq!(refusal(change), ConfigRefusal::Zero(field), "{field:?}");
    }
    for pair in cases.windows(2) {
        let [(first, field), (second, _)] = pair else {
            unreachable!("windows(2) yields pairs")
        };
        let both = refusal(|c| {
            first(c);
            second(c);
        });
        assert_eq!(both, ConfigRefusal::Zero(*field), "{field:?}");
    }
    assert_eq!(
        refusal(|c| c.host_hold.numerator = 0),
        ConfigRefusal::Zero(Field::HostHold)
    );
}

#[test]
fn each_invalid_relation_refuses_naming_it() {
    assert_eq!(
        refusal(|c| c.fresh_periods = 1),
        ConfigRefusal::FreshPeriods
    );
    assert_eq!(
        refusal(|c| c.silent_periods = c.fresh_periods),
        ConfigRefusal::SilentPeriods
    );
    assert_eq!(
        refusal(|c| c.silent_periods = c.fresh_periods - 1),
        ConfigRefusal::SilentPeriods
    );
    assert_eq!(refusal(|c| c.loss_ticks = 1), ConfigRefusal::LossTicks);
    assert_eq!(
        refusal(|c| c.owner.registrant_max = 1),
        ConfigRefusal::PairCap
    );
    assert_eq!(
        refusal(|c| c.owner.registrant_max = 2),
        ConfigRefusal::PairCap
    );
    assert_eq!(
        refusal(|c| c.tick_us = c.report_period_us + 1),
        ConfigRefusal::Tick
    );
    assert_eq!(
        refusal(|c| c.stopped_dwell_us = c.standby_target_us),
        ConfigRefusal::Dwell(Field::StoppedDwellUs)
    );
    assert_eq!(
        refusal(|c| c.impaired_dwell_us = c.standby_target_us),
        ConfigRefusal::Dwell(Field::ImpairedDwellUs)
    );
    assert_eq!(
        refusal(|c| c.absent_ticks = 61),
        ConfigRefusal::Dwell(Field::AbsentTicks)
    );
    assert_eq!(
        refusal(|c| c.absent_ticks = u32::MAX),
        ConfigRefusal::Dwell(Field::AbsentTicks)
    );
    assert_eq!(
        refusal(|c| c.loss_ticks = 61),
        ConfigRefusal::Dwell(Field::LossTicks)
    );
    assert_eq!(
        refusal(|c| c.standby_target_us = c.stopped_dwell_us),
        ConfigRefusal::Dwell(Field::StoppedDwellUs)
    );
    assert_eq!(
        refusal(|c| c.attach_stuck_us = c.attach_settle_us),
        ConfigRefusal::AttachStuck
    );
    assert_eq!(
        refusal(|c| c.attach_stuck_us = c.attach_settle_us - 1),
        ConfigRefusal::AttachStuck
    );
    assert_eq!(
        refusal(|c| c.detach_settle_us = DETACH_SETTLE_FLOOR_US),
        ConfigRefusal::DetachSettle
    );
    assert_eq!(
        refusal(|c| c.detach_settle_us = 1),
        ConfigRefusal::DetachSettle
    );
    assert_eq!(
        refusal(|c| c.debt_max_us = c.detach_settle_us),
        ConfigRefusal::DebtMax
    );
    assert_eq!(refusal(|c| c.debt_max_us = 1), ConfigRefusal::DebtMax);
    assert_eq!(
        refusal(|c| c.detach_settle_us = c.debt_max_us),
        ConfigRefusal::DebtMax
    );
    assert_eq!(
        refusal(|c| c.create_backoff_max_us = c.create_backoff_us - 1),
        ConfigRefusal::Backoff
    );
    assert_eq!(
        refusal(|c| c.create_attempts_max = u32::MAX),
        ConfigRefusal::CreateAttempts
    );
    for (numerator, denominator) in [(1, 1), (4, 4), (5, 4)] {
        assert_eq!(
            refusal(|c| c.host_hold = Fraction {
                numerator,
                denominator
            }),
            ConfigRefusal::HostHold,
            "{numerator}/{denominator}"
        );
    }
    assert_eq!(
        refusal(|c| c.population_cap = MAX_SLOTS + 1),
        ConfigRefusal::PopulationCap
    );
    for below in [0, 1, 3] {
        assert_eq!(
            refusal(|c| c.calls_per_tick = c.enroll_inflight_max - below),
            ConfigRefusal::Calls,
            "{below} below the enrollments in flight"
        );
    }
    assert_eq!(
        refusal(|c| c.enroll_inflight_max = c.calls_per_tick),
        ConfigRefusal::Calls
    );
    let mut admitted = config_of(8);
    admitted.calls_per_tick = admitted.enroll_inflight_max + 1;
    assert_eq!(admitted.validate().err(), None, "one call above");
    assert_eq!(
        refusal(|c| c.report_period_us = u64::MAX / 4),
        ConfigRefusal::Overflow
    );
    assert_eq!(
        refusal(|c| c.report_period_us = c.standby_target_us / 6),
        ConfigRefusal::Silence
    );
    assert_eq!(
        refusal(|c| c.report_period_us = c.standby_target_us / 6 + 1),
        ConfigRefusal::Silence
    );
    assert_eq!(
        refusal(|c| {
            c.standby_target_us = 60_000_000;
            c.stopped_dwell_us = 50_000_000;
            c.impaired_dwell_us = 50_000_000;
        }),
        ConfigRefusal::Silence
    );
    assert_eq!(
        refusal(|c| {
            c.detach_settle_us = c.standby_target_us;
            c.debt_max_us = c.detach_settle_us + 1;
        }),
        ConfigRefusal::Dwell(Field::DetachSettleUs)
    );
    assert_eq!(
        refusal(|c| c.create_settle_us = c.standby_target_us),
        ConfigRefusal::Dwell(Field::CreateSettleUs)
    );
    assert_eq!(
        refusal(|c| c.enroll_stuck_us = STANDBY_WAIT_US),
        ConfigRefusal::EnrollStuck
    );
}

#[test]
fn an_absence_span_past_u64_refuses_and_one_below_it_validates() {
    let span = |tick_us: u64| {
        let mut config = config_with(8, tick_us);
        config.tick_us = tick_us;
        config.absent_ticks = u32::MAX;
        config.standby_target_us = u64::MAX;
        config.detach_settle_us = DETACH_SETTLE_FLOOR_US + tick_us + 1;
        config.debt_max_us = config.detach_settle_us + 1;
        config.validate().err()
    };
    assert_eq!(span(1 << 32), None);
    assert_eq!(
        span(1 << 33),
        Some(ConfigRefusal::Dwell(Field::AbsentTicks))
    );
}

#[test]
fn each_relation_validates_at_its_inside_edge() {
    let inside: [fn(&mut ZoneConfig); 25] = [
        |c| c.report_period_us = c.standby_target_us / 6 - 1,
        |c| c.fresh_periods = 2,
        |c| c.silent_periods = c.fresh_periods + 1,
        |c| c.tick_us = c.report_period_us,
        |c| c.stopped_dwell_us = c.standby_target_us - 1,
        |c| c.impaired_dwell_us = c.standby_target_us - 1,
        |c| c.absent_ticks = 60,
        |c| c.absent_ticks = 1,
        |c| c.loss_ticks = 60,
        |c| c.owner.registrant_max = 3,
        |c| {
            c.standby_target_us = 700_000_000;
            c.stopped_dwell_us = 650_000_000;
        },
        |c| c.attach_stuck_us = c.attach_settle_us + 1,
        |c| c.detach_settle_us = DETACH_SETTLE_FLOOR_US + c.tick_us + 1,
        |c| c.debt_max_us = c.detach_settle_us + 1,
        |c| c.create_backoff_max_us = c.create_backoff_us,
        |c| {
            c.host_hold = Fraction {
                numerator: 3,
                denominator: 4,
            }
        },
        |c| c.population_cap = MAX_SLOTS,
        |c| c.create_attempts_max = u32::MAX - 1,
        |c| c.name = "a".repeat(63),
        |c| c.name = "us-west-2-lax-1a".into(),
        |c| c.name = "0".into(),
        |c| c.silent_periods = 4,
        |c| c.detach_settle_us = c.standby_target_us - 1,
        |c| c.create_settle_us = c.standby_target_us - 1,
        |c| c.enroll_stuck_us = STANDBY_WAIT_US + 1,
    ];
    for (row, change) in inside.into_iter().enumerate() {
        let mut config = config_with(8, 2 * TICK_US);
        change(&mut config);
        assert_eq!(config.validate().err(), None, "row {row}");
    }
}

/// The default debt bound passes its relation at each settle time the fence's bound admits, up to the largest,
/// `u64::MAX / FENCE_PERIODS`, whose fence bound is `u64::MAX` itself. The settle time one above it, and every
/// larger one, is refused `FenceBound` ahead of the debt's relation.
#[test]
fn the_default_debt_bound_passes_its_relation_at_each_settle_time_the_fence_bound_admits() {
    assert_eq!(debt_max_default(DETACH_SETTLE_US), DEBT_MAX_US);
    let validated = |settle_us: u64| {
        let mut config = config_of(8);
        config.standby_target_us = u64::MAX;
        config.detach_settle_us = settle_us;
        config.debt_max_us = debt_max_default(settle_us);
        config.validate()
    };
    let largest = u64::MAX / FENCE_PERIODS;
    for (settle_us, bound_us) in [
        (DETACH_SETTLE_FLOOR_US + TICK_US + 1, DEBT_MAX_US),
        (DEBT_MAX_US / 3 + 1, DEBT_MAX_US + 3),
        (DEBT_MAX_US, 3 * DEBT_MAX_US),
        (largest, u64::MAX),
    ] {
        assert_eq!(debt_max_default(settle_us), bound_us, "{settle_us}");
        let bounds = validated(settle_us).unwrap_or_else(|error| panic!("{settle_us}: {error:?}"));
        assert_eq!(bounds.fence_us(), FENCE_PERIODS * settle_us, "{settle_us}");
    }
    assert_eq!(
        validated(largest).map(|bounds| bounds.fence_us()),
        Ok(u64::MAX)
    );
    for settle_us in [largest + 1, u64::MAX - 1, u64::MAX] {
        let refused = validated(settle_us).err();
        assert_eq!(refused, Some(ConfigRefusal::FenceBound), "{settle_us}");
    }
}

#[test]
fn the_first_failed_check_in_the_documented_order_names_the_refusal() {
    type Change = fn(&mut ZoneConfig);
    let cases: [(Change, ConfigRefusal); 33] = [
        (
            |c| {
                c.name.clear();
                c.directory = PathBuf::from("zone-1.directory");
            },
            ConfigRefusal::Name,
        ),
        (
            |c| {
                c.directory = PathBuf::from("zone-1.directory");
                c.tick_us = 0;
            },
            ConfigRefusal::Directory,
        ),
        (
            |c| {
                c.tick_us = 0;
                c.loss_ticks = 0;
            },
            ConfigRefusal::Zero(Field::TickUs),
        ),
        (
            |c| {
                c.calls_per_tick = 0;
                c.owner.retry_max = 0;
            },
            ConfigRefusal::Zero(Field::CallsPerTick),
        ),
        (
            |c| {
                c.owner.retry_max = 0;
                c.owner.registrant_max = 1;
            },
            ConfigRefusal::Bounds(BoundsError::Zero(Parameter::RetryMax)),
        ),
        (
            |c| {
                c.owner.registrant_max = 1;
                c.fresh_periods = 1;
            },
            ConfigRefusal::PairCap,
        ),
        (
            |c| {
                c.fresh_periods = 1;
                c.silent_periods = 1;
            },
            ConfigRefusal::FreshPeriods,
        ),
        (
            |c| {
                c.fresh_periods = 1;
                c.loss_ticks = 1;
            },
            ConfigRefusal::FreshPeriods,
        ),
        (
            |c| {
                c.silent_periods = c.fresh_periods;
                c.loss_ticks = 1;
            },
            ConfigRefusal::SilentPeriods,
        ),
        (
            |c| {
                c.loss_ticks = 1;
                c.tick_us = c.report_period_us + 1;
            },
            ConfigRefusal::LossTicks,
        ),
        (
            |c| {
                c.tick_us = c.report_period_us + 1;
                c.stopped_dwell_us = c.standby_target_us;
            },
            ConfigRefusal::Tick,
        ),
        (
            |c| {
                c.report_period_us = 3_000_000;
                c.tick_us = 3_000_001;
            },
            ConfigRefusal::ReportPeriod,
        ),
        (
            |c| {
                c.report_period_us = 3_000_000;
                c.tick_us = 1_000_000;
                c.stopped_dwell_us = c.standby_target_us;
            },
            ConfigRefusal::ReportPeriod,
        ),
        (
            |c| {
                c.stopped_dwell_us = c.standby_target_us;
                c.impaired_dwell_us = c.standby_target_us;
            },
            ConfigRefusal::Dwell(Field::StoppedDwellUs),
        ),
        (
            |c| {
                c.impaired_dwell_us = c.standby_target_us;
                c.absent_ticks = 61;
            },
            ConfigRefusal::Dwell(Field::ImpairedDwellUs),
        ),
        (
            |c| {
                c.absent_ticks = 61;
                c.loss_ticks = 61;
            },
            ConfigRefusal::Dwell(Field::AbsentTicks),
        ),
        (
            |c| {
                c.loss_ticks = 61;
                c.attach_stuck_us = c.attach_settle_us;
            },
            ConfigRefusal::Dwell(Field::LossTicks),
        ),
        (
            |c| {
                c.attach_stuck_us = c.attach_settle_us;
                c.detach_settle_us = DETACH_SETTLE_FLOOR_US;
            },
            ConfigRefusal::AttachStuck,
        ),
        (
            |c| {
                c.detach_settle_us = DETACH_SETTLE_FLOOR_US;
                c.debt_max_us = 1;
            },
            ConfigRefusal::DetachSettle,
        ),
        (
            |c| {
                c.detach_settle_us = DETACH_SETTLE_FLOOR_US;
                c.owner.window = DETACH_SETTLE_FLOOR_US;
            },
            ConfigRefusal::DetachSettle,
        ),
        (
            |c| {
                c.detach_settle_us = u64::MAX / FENCE_PERIODS + 1;
                c.owner.window = u64::MAX;
            },
            ConfigRefusal::FenceBound,
        ),
        (
            |c| {
                c.owner.window = 300_000_000;
                c.debt_max_us = c.detach_settle_us;
            },
            ConfigRefusal::WindowSettle {
                window: 300_000_000,
                detach_settle_us: 300_000_000,
            },
        ),
        (
            |c| {
                c.detach_settle_us = u64::MAX / FENCE_PERIODS + 1;
                c.debt_max_us = 1;
            },
            ConfigRefusal::FenceBound,
        ),
        (
            |c| {
                c.debt_max_us = c.detach_settle_us;
                c.create_backoff_max_us = c.create_backoff_us - 1;
            },
            ConfigRefusal::DebtMax,
        ),
        (
            |c| {
                c.create_backoff_max_us = c.create_backoff_us - 1;
                c.create_attempts_max = u32::MAX;
            },
            ConfigRefusal::Backoff,
        ),
        (
            |c| {
                c.create_attempts_max = u32::MAX;
                c.host_hold.numerator = c.host_hold.denominator;
            },
            ConfigRefusal::CreateAttempts,
        ),
        (
            |c| {
                c.host_hold.numerator = c.host_hold.denominator;
                c.population_cap = MAX_SLOTS + 1;
            },
            ConfigRefusal::HostHold,
        ),
        (
            |c| {
                c.population_cap = MAX_SLOTS + 1;
                c.calls_per_tick = c.enroll_inflight_max;
            },
            ConfigRefusal::PopulationCap,
        ),
        (
            |c| {
                c.calls_per_tick = c.enroll_inflight_max;
                c.report_period_us = u64::MAX / 4;
            },
            ConfigRefusal::Calls,
        ),
        (
            |c| {
                c.report_period_us = u64::MAX / 4;
                c.standby_target_us = u64::MAX;
            },
            ConfigRefusal::Overflow,
        ),
        (
            |c| {
                c.report_period_us = c.standby_target_us / 6;
                c.create_settle_us = c.standby_target_us;
            },
            ConfigRefusal::Silence,
        ),
        (
            |c| {
                c.detach_settle_us = c.standby_target_us;
                c.create_settle_us = c.standby_target_us;
            },
            ConfigRefusal::Dwell(Field::DetachSettleUs),
        ),
        (
            |c| {
                c.create_settle_us = c.standby_target_us;
                c.enroll_stuck_us = STANDBY_WAIT_US;
            },
            ConfigRefusal::Dwell(Field::CreateSettleUs),
        ),
    ];
    for (row, (change, expected)) in cases.into_iter().enumerate() {
        assert_eq!(refusal(change), expected, "row {row}");
    }
}

#[test]
fn the_name_path_and_owner_bounds_refuse() {
    let names = [
        String::new(),
        "us east".into(),
        "a".repeat(64),
        "US-EAST-1A".into(),
        "us_east_1a".into(),
        "us-east-\u{e9}".into(),
        "us\u{7f}east".into(),
    ];
    for name in names {
        assert_eq!(
            refusal(|c| c.name = name.clone()),
            ConfigRefusal::Name,
            "{name:?}"
        );
    }
    assert_eq!(
        refusal(|c| c.directory = PathBuf::from("zone-1.directory")),
        ConfigRefusal::Directory
    );
    assert_eq!(
        refusal(|c| c.owner.retry_max = 0),
        ConfigRefusal::Bounds(BoundsError::Zero(Parameter::RetryMax))
    );
    assert_eq!(
        refusal(|c| c.owner.clock_error = 6),
        ConfigRefusal::Bounds(BoundsError::WindowTooShort {
            window: 36,
            needed_above: 36
        })
    );
}

#[test]
fn a_cap_below_the_shard_count_validates_and_is_reported() {
    let mut config = config_of(8);
    config.population_cap = 5;
    let bounds = config.validate().unwrap();
    assert_eq!(
        bounds.cap_below_shards(&directory(4, 8)),
        Some(CapBelowShards { cap: 5, shards: 8 })
    );
    assert_eq!(bounds.cap_below_shards(&directory(4, 5)), None);
    assert_eq!(bounds.cap_below_shards(&directory(4, 4)), None);
    let mut foreign = config_of(8);
    foreign.zone = Zone(2);
    foreign.population_cap = 5;
    let foreign = foreign.validate().unwrap();
    assert_eq!(foreign.cap_below_shards(&directory(4, 8)), None);
}

#[test]
fn the_host_hold_is_exceeded_only_above_its_fraction() {
    assert!(HOST_HOLD.exceeded_by(5, 16));
    assert!(!HOST_HOLD.exceeded_by(4, 16));
    assert!(!HOST_HOLD.exceeded_by(0, 0));
    assert!(HOST_HOLD.exceeded_by(1, 0));
    let mut config = config_of(8);
    config.host_hold = Fraction {
        numerator: 2,
        denominator: 3,
    };
    let hold = config.validate().unwrap().config().host_hold;
    assert!(!hold.exceeded_by(3, 5));
    assert!(hold.exceeded_by(4, 5));
    assert!(!hold.exceeded_by(6, 9));
    assert!(hold.exceeded_by(7, 9));
    let unchecked = Fraction {
        numerator: 1,
        denominator: 0,
    };
    assert!(!unchecked.exceeded_by(5, 16));
    let half = Fraction {
        numerator: 1,
        denominator: 2,
    };
    assert!(!half.exceeded_by(usize::MAX / 2, usize::MAX));
    assert!(half.exceeded_by(usize::MAX / 2 + 1, usize::MAX));
}

/// Under the production floor the test seam refuses and admits what `validate` does: the default configuration, a
/// settle time at the floor, one microsecond above it, a settle time of one microsecond, and an attach stuck time
/// under its settle time each read the same from both.
#[test]
fn the_settle_floor_seam_under_the_production_floor_judges_as_validate() {
    let changes: [fn(&mut ZoneConfig); 5] = [
        |_| {},
        |c| c.detach_settle_us = DETACH_SETTLE_FLOOR_US,
        |c| c.detach_settle_us = DETACH_SETTLE_FLOOR_US + 1,
        |c| c.detach_settle_us = 1,
        |c| c.attach_stuck_us = c.attach_settle_us - 1,
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let mut config = config_of(8);
        change(&mut config);
        let validated = config
            .clone()
            .validate()
            .map(|bounds| bounds.config().clone());
        let floor_us = DETACH_SETTLE_FLOOR_US + config.tick_us;
        let seamed =
            (config.validate_under_settle_floor(floor_us)).map(|bounds| bounds.config().clone());
        assert_eq!(seamed, validated, "change {at}");
    }
    let at_floor = |c: &mut ZoneConfig| c.detach_settle_us = DETACH_SETTLE_FLOOR_US;
    assert_eq!(refusal(at_floor), ConfigRefusal::DetachSettle);
}

/// The seam refuses a settle time at or under the floor it is given and admits one a microsecond above it.
#[test]
fn the_settle_floor_seam_refuses_a_settle_time_at_or_under_its_floor() {
    const FLOOR_US: u64 = 3_500;
    let judged = |settle_us: u64| {
        let mut config = config_of(8);
        config.detach_settle_us = settle_us;
        config
            .validate_under_settle_floor(FLOOR_US)
            .map(|bounds| bounds.config().detach_settle_us)
    };
    assert_eq!(judged(FLOOR_US), Err(ConfigRefusal::DetachSettle));
    assert_eq!(judged(FLOOR_US - 1), Err(ConfigRefusal::DetachSettle));
    assert_eq!(judged(FLOOR_US + 1), Ok(FLOOR_US + 1));
}

#[test]
fn validation_refuses_a_settle_time_at_or_under_the_settle_floor_plus_a_tick_period() {
    const TICK: u64 = 30_000_000;
    const FLOOR: u64 = DETACH_SETTLE_FLOOR_US + TICK;
    let judged = |settle_us: u64| {
        let mut config = config_with(8, TICK);
        config.tick_us = TICK;
        config.standby_target_us = u64::MAX;
        config.debt_max_us = u64::MAX;
        config.detach_settle_us = settle_us;
        config
            .validate()
            .map(|bounds| bounds.config().detach_settle_us)
    };
    assert_eq!(
        judged(DETACH_SETTLE_FLOOR_US + 1),
        Err(ConfigRefusal::DetachSettle)
    );
    assert_eq!(judged(FLOOR), Err(ConfigRefusal::DetachSettle));
    assert_eq!(judged(FLOOR + 1), Ok(FLOOR + 1));
}

#[test]
fn a_tick_under_one_millisecond_is_refused_and_the_test_seam_admits_it() {
    let judged = |tick_us: u64, seam: bool| {
        let mut config = config_of(8);
        config.tick_us = tick_us;
        let bounds = match seam {
            true => config.validate_under_settle_floor(DETACH_SETTLE_FLOOR_US),
            false => config.validate(),
        };
        bounds.map(|bounds| bounds.config().tick_us)
    };
    assert_eq!(TICK_FLOOR_US, 1_000);
    for tick_us in [1, 10, 999] {
        assert_eq!(judged(tick_us, false), Err(ConfigRefusal::TickFloor));
        assert_eq!(judged(tick_us, true), Ok(tick_us));
    }
    assert_eq!(judged(1_000, false), Ok(1_000));
    assert_eq!(judged(0, true), Err(ConfigRefusal::Zero(Field::TickUs)));
}

#[test]
fn a_report_period_at_or_under_three_seconds_is_refused_and_the_test_seam_admits_it() {
    const TICK: u64 = 1_000_000;
    let judged = |report_period_us: u64, seam: bool| {
        let mut config = config_with(8, report_period_us);
        config.tick_us = TICK;
        let bounds = match seam {
            true => config.validate_under_settle_floor(DETACH_SETTLE_FLOOR_US + TICK),
            false => config.validate(),
        };
        bounds.map(|bounds| bounds.config().report_period_us)
    };
    assert_eq!(REPORT_PERIOD_FLOOR_US, 3_000_000);
    for report_period_us in [TICK, 2_999_999, 3_000_000] {
        let refused = Err(ConfigRefusal::ReportPeriod);
        assert_eq!(judged(report_period_us, false), refused);
        assert_eq!(judged(report_period_us, true), Ok(report_period_us));
    }
    assert_eq!(judged(3_000_001, false), Ok(3_000_001));
}

#[test]
fn the_unserved_bound_follows_the_silent_window_and_the_settle_time_and_saturates() {
    let of = |report_period_us, detach_settle_us: u64| {
        let mut config = config_with(8, report_period_us);
        (config.detach_settle_us, config.debt_max_us) = (detach_settle_us, u64::MAX);
        config.standby_target_us = u64::MAX;
        config.validate().unwrap().unserved_us()
    };
    let s = 1_000_000;
    assert_eq!(of(20 * s, 150 * s), (120 + 63 + 450 + 120) * s);
    assert_eq!(of(10 * s, u64::MAX / 3), u64::MAX);
}

#[test]
fn a_window_that_reaches_the_settle_time_on_drifting_clocks_is_refused_and_one_microsecond_less_validates()
 {
    const SETTLE_US: u64 = 306_500_000;
    const WINDOW_US: u64 = 193_500_000;
    let judged = |window: u64, detach_settle_us: u64| {
        let mut config = config_of(8);
        (config.owner.window, config.detach_settle_us) = (window, detach_settle_us);
        config.validate().map(|bounds| bounds.bounds().window())
    };
    let refused = |window, detach_settle_us| {
        Err(ConfigRefusal::WindowSettle {
            window,
            detach_settle_us,
        })
    };
    let bound = "both fields in microseconds: 193,500,000 times 1,226,000 and 306,500,000 times 774,000 are \
                 237,231,000,000,000 each";
    assert_eq!(
        judged(WINDOW_US - 1, SETTLE_US),
        Ok(WINDOW_US - 1),
        "{bound}"
    );
    assert_eq!(
        judged(WINDOW_US, SETTLE_US),
        refused(WINDOW_US, SETTLE_US),
        "{bound}"
    );
    assert_eq!(
        judged(WINDOW_US + 1, SETTLE_US),
        refused(WINDOW_US + 1, SETTLE_US),
        "{bound}"
    );
    assert_eq!(judged(SETTLE_US, SETTLE_US), refused(SETTLE_US, SETTLE_US));
    assert_eq!(
        judged(SETTLE_US - 1, SETTLE_US),
        refused(SETTLE_US - 1, SETTLE_US)
    );
    let default =
        "232,200,000,000,000 / 1,226,000 is 189,396,411.09 under the default settle time of 300 s";
    assert_eq!(
        judged(189_396_411, DETACH_SETTLE_US),
        Ok(189_396_411),
        "{default}"
    );
    assert_eq!(
        judged(189_396_412, DETACH_SETTLE_US),
        refused(189_396_412, DETACH_SETTLE_US),
        "{default}"
    );
    let least_us = DETACH_SETTLE_FLOOR_US + TICK_US + 1;
    for settle_us in [DETACH_SETTLE_US, least_us] {
        assert_eq!(
            judged(WINDOW_MAX_US, settle_us),
            Ok(WINDOW_MAX_US),
            "a window of 10 s under a settle time of {settle_us} us"
        );
    }
}

#[test]
fn a_window_whose_scaled_product_passes_64_bits_is_refused() {
    for window in [15_046_283_910_041, u64::MAX - 5, u64::MAX] {
        let mut config = config_of(8);
        (config.owner.window, config.owner.clock_error) = (window, 0);
        assert_eq!(
            config.validate().err(),
            Some(ConfigRefusal::WindowSettle {
                window,
                detach_settle_us: DETACH_SETTLE_US,
            }),
            "a window of {window} us: 15,046,283,910,041 times 1,226,000 is 2^64 + 714,384, and 714,384 is below \
             the default settle time's 232,200,000,000,000"
        );
    }
}

/// A refusal's text is the requirement of its check and holds no value of the configuration: the two window
/// refusals, whose variants carry the window they judged, print neither that window nor the bound or the
/// settle time beside it. The line of a window that reaches its settle time names, behind its relation, the
/// fields to change. The line of a window too short ends at its relation and names no field to change: the
/// bound is summed from three other fields of `owner`, and the check cannot tell which of the four holds the
/// wrong value.
#[test]
fn the_window_refusals_state_their_relation_and_no_value() {
    let settle = ConfigRefusal::WindowSettle {
        window: 250_000_000,
        detach_settle_us: 300_000_000,
    };
    assert_eq!(
        settle.to_string(),
        "`owner.window` times 1226000 must be below `detach_settle_us` times 774000: raise \
         `detach_settle_us`, or lower each owner's window and `owner.window` with it"
    );
    let short = ConfigRefusal::Bounds(BoundsError::WindowTooShort {
        window: 250_000_000,
        needed_above: 300_000_000,
    });
    assert_eq!(
        short.to_string(),
        "`owner.window` must be above the larger of `owner.report_period` and `owner.report_deadline`, plus \
         `owner.report_deadline` plus `owner.clock_error`"
    );
}

/// WINDOW-BELOW-SETTLE over the defaults. A serving window at the single-reach ceiling, on a clock 226,000 parts
/// per million slow, ends inside the default settle time and the default stopped dwell, each on a clock as fast.
/// The least settle time `validate` admits passes the same comparison, so each settle time a zone runs with
/// covers a window at that ceiling. A default lowered to an owner's window fails here, and so does a ceiling
/// raised to the settle floor.
#[test]
fn the_default_settle_time_and_stopped_dwell_outlast_a_window_at_the_ceiling_on_drifting_clocks() {
    let config = config_of(8);
    let (fastest, slowest) = (1_000_000 - 226_000, 1_000_000 + 226_000);
    for (name, time_us) in [
        ("the default `detach_settle_us`", config.detach_settle_us),
        ("the default `stopped_dwell_us`", config.stopped_dwell_us),
        ("`DETACH_SETTLE_FLOOR_US`", DETACH_SETTLE_FLOOR_US),
    ] {
        assert!(
            time_us * fastest > WINDOW_MAX_US * slowest,
            "{name}, {time_us} us on the fastest clock, outlasts a window of {WINDOW_MAX_US} us on the slowest"
        );
    }
}

/// WINDOW-WAIT: `window_outlasted_us` is the least time a window does not reach. The rows are worked by hand:
/// a window times 1,226,000 over 774,000, rounded down, plus one. 774,000 us times 1,226,000 is 1,226,000 us times
/// 774,000, so that window reaches 1,226,000 us and its wait is one more. A wait of the window alone, which counts
/// on the displaced owner's clock, fails every row but the first.
#[test]
fn the_time_a_window_does_not_reach_is_the_least_one_on_drifting_clocks() {
    for (window_us, outlasted_us) in [
        (0, 1),
        (1_000, 1_584),
        (10_000, 15_840),
        (50_000, 79_199),
        (774_000, 1_226_001),
        (10_000_000, 15_839_794),
        (u64::MAX, u64::MAX),
    ] {
        assert_eq!(window_outlasted_us(window_us), outlasted_us, "{window_us}");
    }
    for window_us in [1, 999, 1_000, 774_000, 10_000_000, 75_758_564] {
        let outlasted_us = window_outlasted_us(window_us);
        assert!(
            !window_reaches(window_us, outlasted_us) && window_reaches(window_us, outlasted_us - 1),
            "{window_us}: the window reaches one microsecond less and not {outlasted_us}"
        );
    }
}
