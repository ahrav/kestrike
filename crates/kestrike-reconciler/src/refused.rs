//! The sentence behind a refused start: what the failed check compared, in the words of the files an operator
//! edits. A zone configuration's check ([`zone`]) names each value by its field of the configuration file, states
//! the value in force, and marks a value the file does not state, so a refusal that rests on a default says so. A
//! directory's check ([`directory`]) names the member of the directory file and the host or shard number.
//!
//! Each sentence follows the refusal's own name on the line and replaces none of it: the name is the check of
//! `ZoneConfig::validate` or `Directory::new`, and the sentence restates that check over the values it read. A
//! bound the check reads from a constant is printed from that constant. A bound the check writes as a literal, 2
//! periods, 2 ticks or 3 pairs, is a literal here too, and the cases of `config` hold each sentence to its check
//! on both sides of the bound.
//!
//! NO-KEY-TEXT: a directory's sentence carries the numbers the refusal carries and no text of the file.

use std::fmt::Display;

use kestrike::failover::bounds::{BoundsError, Parameter};
use kestrike::failover::records::{FIRST_SLOT_UNIT, LayoutRefusal, MIN_SLOTS, UNIT_ENTRIES};
use kestrike::failover::report::MAX_ENTRIES;
use kestrike::failover::standbys::MAX_SLOTS;
use kestrike::failover::zone_loop::config::{
    ConfigRefusal, DETACH_SETTLE_FLOOR_US, FENCE_PERIODS, Field, ZoneConfig,
};
use kestrike::failover::zone_loop::directory::{DirectoryRefusal, MAX_HOSTS};

/// The name of `field` in the configuration file.
fn spelled(field: Field) -> &'static str {
    match field {
        Field::ReportPeriodUs => "report_period_us",
        Field::TickUs => "tick_us",
        Field::FreshPeriods => "fresh_periods",
        Field::SilentPeriods => "silent_periods",
        Field::StoppedDwellUs => "stopped_dwell_us",
        Field::ImpairedDwellUs => "impaired_dwell_us",
        Field::AbsentTicks => "absent_ticks",
        Field::LossTicks => "loss_ticks",
        Field::AttachSettleUs => "attach_settle_us",
        Field::AttachStuckUs => "attach_stuck_us",
        Field::DetachSettleUs => "detach_settle_us",
        Field::DebtMaxUs => "debt_max_us",
        Field::EnrollStuckUs => "enroll_stuck_us",
        Field::CreateSettleUs => "create_settle_us",
        Field::StandbyTargetUs => "standby_target_us",
        Field::ReplacementsInflightMax => "replacements_inflight_max",
        Field::CreateAttemptsMax => "create_attempts_max",
        Field::CreateBackoffUs => "create_backoff_us",
        Field::CreateBackoffMaxUs => "create_backoff_max_us",
        Field::EnrollInflightMax => "enroll_inflight_max",
        Field::AttachStartsPerWindow => "attach_starts_per_window",
        Field::AttachWindowUs => "attach_window_us",
        Field::HostHold => "host_hold",
        Field::StandbysPerHostMax => "standbys_per_host_max",
        Field::PopulationCap => "population_cap",
        Field::WritesPerTick => "writes_per_tick",
        Field::CallsPerTick => "calls_per_tick",
    }
}

/// The name of the owners' bound `parameter` in the configuration file.
fn owner(parameter: Parameter) -> &'static str {
    match parameter {
        Parameter::RegistrantMax => "owner.registrant_max",
        Parameter::RetryMax => "owner.retry_max",
        Parameter::Window => "owner.window",
        Parameter::ReportDeadline => "owner.report_deadline",
        Parameter::ReportPeriod => "owner.report_period",
    }
}

/// What a layout's check compared, with `of` ahead of each member's name: `replacement.` for the configuration's
/// layout, nothing for a shard's.
fn layout(refusal: &LayoutRefusal, of: &str) -> String {
    match *refusal {
        LayoutRefusal::TooFewSlots { slots } => {
            format!("{of}slots {slots} is below {MIN_SLOTS}")
        }
        LayoutRefusal::SlotUnits { recorded, required } => format!(
            "{of}slot_units {recorded} is not {required}, which is 1 + {of}entries / {UNIT_ENTRIES}, rounded up"
        ),
        LayoutRefusal::BelowFloor { units, floor } => format!(
            "{of}units {units} is below {floor}, {FIRST_SLOT_UNIT} + {of}slots * {of}slot_units"
        ),
        LayoutRefusal::NoDeltaBlock { units } => format!(
            "{of}units {units} is {FIRST_SLOT_UNIT} + {of}slots * {of}slot_units, which leaves no unit behind the \
             checkpoint slots"
        ),
        LayoutRefusal::TooWide { units, max } => format!("{of}units {units} is above {max}"),
        LayoutRefusal::Tag { .. } => {
            format!(
                "{of}units, slots, slot_units and entries differ from a listed volume's layout tag"
            )
        }
    }
}

/// What the check `refusal` names compared in `config`, the zone configuration `ZoneConfig::validate` refused with
/// it. `defaulted` lists the fields the configuration file leaves to their defaults; a value of one is marked.
pub(crate) fn zone(refusal: ConfigRefusal, config: &ZoneConfig, defaulted: &[&str]) -> String {
    let value = |field: &str, value: &dyn Display| {
        if !defaulted.contains(&field) {
            format!("{field} {value}")
        } else if field == "population_cap" {
            format!("{field} {value} (the directory file's shard count, the file states none)")
        } else {
            format!("{field} {value} (default, the file states none)")
        }
    };
    let target = || value("standby_target_us", &config.standby_target_us);
    let o = config.owner;
    match refusal {
        ConfigRefusal::Name => "name is empty, is longer than 63 bytes or holds a byte other than a lowercase \
                                ASCII letter, a digit or `-`"
            .to_owned(),
        ConfigRefusal::Directory => "directory is not an absolute path".to_owned(),
        ConfigRefusal::Zero(Field::HostHold) => {
            "host_hold has a numerator or a denominator of 0".to_owned()
        }
        // The cause stands in the directory file, so the sentence opens with it: a cap stated in the configuration
        // passes this check and leaves the zone with no shard.
        ConfigRefusal::Zero(Field::PopulationCap) if defaulted.contains(&"population_cap") => {
            "the directory file lists no shard, its `shards` is empty, so population_cap, which the \
             configuration leaves to the directory's shard count, is 0; a population_cap stated in the \
             configuration adds no shard"
                .to_owned()
        }
        ConfigRefusal::Zero(field) => format!("{} is 0", spelled(field)),
        ConfigRefusal::Bounds(BoundsError::Zero(parameter)) => format!("{} is 0", owner(parameter)),
        ConfigRefusal::Bounds(BoundsError::Overflow) => format!(
            "owner.report_period {} + owner.report_deadline {} + owner.clock_error {} is above {}",
            o.report_period,
            o.report_deadline,
            o.clock_error,
            u64::MAX
        ),
        ConfigRefusal::Bounds(BoundsError::WindowTooShort { window, needed_above }) => format!(
            "owner.window {window} is not above {needed_above}, owner.report_period {} + owner.report_deadline {} \
             + owner.clock_error {}",
            o.report_period, o.report_deadline, o.clock_error
        ),
        ConfigRefusal::PairCap => format!("owner.registrant_max {} is below 3", o.registrant_max),
        ConfigRefusal::Layout(refusal) => layout(&refusal, "replacement."),
        ConfigRefusal::FreshPeriods => {
            format!("{} is below 2", value("fresh_periods", &config.fresh_periods))
        }
        ConfigRefusal::SilentPeriods => format!(
            "{} is not above {}",
            value("silent_periods", &config.silent_periods),
            value("fresh_periods", &config.fresh_periods)
        ),
        ConfigRefusal::LossTicks => format!("{} is below 2", value("loss_ticks", &config.loss_ticks)),
        ConfigRefusal::Tick => format!(
            "{} is above report_period_us {}",
            value("tick_us", &config.tick_us),
            config.report_period_us
        ),
        ConfigRefusal::Dwell(field @ (Field::StoppedDwellUs | Field::ImpairedDwellUs)) => {
            let dwell = match field {
                Field::StoppedDwellUs => config.stopped_dwell_us,
                _ => config.impaired_dwell_us,
            };
            format!("{} is not below {}", value(spelled(field), &dwell), target())
        }
        ConfigRefusal::Dwell(field @ (Field::AbsentTicks | Field::LossTicks)) => {
            let ticks = match field {
                Field::AbsentTicks => config.absent_ticks,
                _ => config.loss_ticks,
            };
            format!(
                "({} - 1) * {} is {}, which is not below {}",
                value(spelled(field), &ticks),
                value("tick_us", &config.tick_us),
                u64::from(ticks.saturating_sub(1)).saturating_mul(config.tick_us),
                target()
            )
        }
        ConfigRefusal::Dwell(field) => format!("{} is not below {}", spelled(field), target()),
        ConfigRefusal::AttachStuck => format!(
            "{} is not above {}",
            value("attach_stuck_us", &config.attach_stuck_us),
            value("attach_settle_us", &config.attach_settle_us)
        ),
        ConfigRefusal::DetachSettle => format!(
            "{} is not above {DETACH_SETTLE_FLOOR_US}",
            value("detach_settle_us", &config.detach_settle_us)
        ),
        ConfigRefusal::FenceBound => format!(
            "{} * {FENCE_PERIODS} is above {}",
            value("detach_settle_us", &config.detach_settle_us),
            u64::MAX
        ),
        ConfigRefusal::DebtMax => format!(
            "{} is not above {}",
            value("debt_max_us", &config.debt_max_us),
            value("detach_settle_us", &config.detach_settle_us)
        ),
        ConfigRefusal::Backoff => format!(
            "{} is below {}",
            value("create_backoff_max_us", &config.create_backoff_max_us),
            value("create_backoff_us", &config.create_backoff_us)
        ),
        ConfigRefusal::CreateAttempts => format!(
            "{} is above {}",
            value("create_attempts_max", &config.create_attempts_max),
            u32::MAX - 1
        ),
        ConfigRefusal::HostHold => format!(
            "host_hold {}/{} is not below 1",
            config.host_hold.numerator, config.host_hold.denominator
        ),
        ConfigRefusal::PopulationCap => format!(
            "{} is above {MAX_SLOTS}",
            value("population_cap", &config.population_cap)
        ),
        ConfigRefusal::Calls => format!(
            "{} is not above {}",
            value("calls_per_tick", &config.calls_per_tick),
            value("enroll_inflight_max", &config.enroll_inflight_max)
        ),
        ConfigRefusal::Overflow => {
            let fresh = config.report_period_us.checked_mul(config.fresh_periods.into());
            let periods = match fresh {
                None => value("fresh_periods", &config.fresh_periods),
                Some(_) => value("silent_periods", &config.silent_periods),
            };
            format!("report_period_us {} * {periods} is above {}", config.report_period_us, u64::MAX)
        }
        ConfigRefusal::Silence => format!(
            "report_period_us {} * {} is {}, which is not below {}",
            config.report_period_us,
            value("silent_periods", &config.silent_periods),
            config.report_period_us.saturating_mul(config.silent_periods.into()),
            target()
        ),
    }
}

/// What the check `refusal` names found in the directory file, by the file's members.
pub(crate) fn directory(refusal: &DirectoryRefusal) -> String {
    match refusal {
        // The file's two key lists are the reconciler projection's two kinds of key.
        DirectoryRefusal::TooMany => format!(
            "more than {MAX_HOSTS} entries of `hosts`, more than {} of `report_keys` and `request_keys` \
             together, or more than {MAX_SLOTS} of `shards`",
            2 * MAX_HOSTS
        ),
        DirectoryRefusal::RolesMax => format!("host_roles_max is 0 or above {MAX_ENTRIES}"),
        DirectoryRefusal::DuplicateHost(host) => {
            format!("`hosts` lists host {} twice", host.get())
        }
        DirectoryRefusal::DuplicateInstance(host) => format!(
            "the instance of host {} is the instance of another entry of `hosts` too",
            host.get()
        ),
        DirectoryRefusal::DuplicateShard(shard) => {
            format!("`shards` lists shard {} twice", shard.get())
        }
        DirectoryRefusal::ForeignShard(shard) => {
            format!(
                "shard {} belongs to another zone than the file's `zone`",
                shard.get()
            )
        }
        DirectoryRefusal::Layout(shard, refusal) => {
            format!(
                "the layout of shard {}: {}",
                shard.get(),
                layout(refusal, "")
            )
        }
        DirectoryRefusal::MissingKey(host) => format!(
            "host {} has no entry in `report_keys` or none in `request_keys`; a host that `hosts` or either list \
             names has one in each",
            host.get()
        ),
        DirectoryRefusal::ForeignKey(host) => format!(
            "a key of host {} is neither a report key nor a request key",
            host.get()
        ),
        DirectoryRefusal::DuplicateKey(host) => format!(
            "`report_keys` or `request_keys` holds two entries of host {}",
            host.get()
        ),
        DirectoryRefusal::SharedKey(host) => format!(
            "a key of host {} repeats the key of an earlier entry of `report_keys` or `request_keys`; no two \
             keys of the file are equal",
            host.get()
        ),
        DirectoryRefusal::UnlistedKey(host) => format!(
            "`report_keys` and `request_keys` hold a key of host {}, which `hosts` does not list",
            host.get()
        ),
    }
}
