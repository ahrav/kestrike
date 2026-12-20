//! BREAKS-WRITTEN: each family in which [`compatible`] refuses the last landed build beside this build, in either
//! order, has its step in [`BREAKS`] with the change that made it and its migration.
//!
//! LANDED-PARENT: [`LANDED`] equals `FormatSet::current()` at the parent commit of the last change to the table.
//!
//! STATUS-STEPS: the breaks of `Status` in [`BREAKS`] are the steps of `report::status::SCHEMA` from 1 to this
//! build's value, one version each, in that order.

use super::*;

/// A family's variant name, its read range and its write range.
type Row = (&'static str, (u32, u32), (u32, u32));

const LANDED: &[Row] = &[
    ("ShardRecord", (2, 4), (2, 4)),
    ("VolumeRecord", (2, 4), (2, 4)),
    ("CoveragePage", (1, 1), (1, 1)),
    ("Census", (1, 1), (1, 1)),
    ("Receipt", (1, 1), (1, 1)),
    ("HostRecord", (2, 2), (2, 2)),
    ("Activation", (1, 1), (1, 1)),
    ("RecordHeader", (3, 3), (3, 3)),
    ("RecoveryBlock", (32772, 32773), (32772, 32772)),
    ("Watermark", (2, 2), (2, 2)),
    ("Assignment", (3, 3), (3, 3)),
    ("Frame", (3, 3), (3, 3)),
    ("ClockContract", (2, 2), (2, 2)),
    ("Mappings", (4, 4), (4, 4)),
    ("Link", (2, 2), (2, 2)),
    ("Report", (3, 3), (3, 3)),
    ("Status", (3, 3), (3, 3)),
    ("Request", (1, 1), (1, 1)),
    ("Heartbeat", (3, 3), (3, 3)),
    ("Probe", (1, 1), (1, 1)),
    ("AttachmentEra", (2, u32::MAX), (2, 2)),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Migration {
    /// The family is operator telemetry; the text states how its reader takes the new version.
    Telemetry(&'static str),
    /// The named work delivers the migration.
    Owed(&'static str),
}

#[derive(Debug, Clone, Copy)]
struct Break {
    /// The family's variant name in the table of the build that made the step.
    family: &'static str,
    /// The version written before the step, then the version written after it.
    step: (u32, u32),
    /// The change that made the step, named by what it delivers.
    change: &'static str,
    migration: Migration,
}

const STATUS_ROAD: &str = "the operator's evaluator takes a reader built from the status contract of the build that \
                           seals the new schema, beside its reader for the schema the running reconciler seals, \
                           ahead of that build's first start (the section on the sealed status's schema in \
                           docs/agents/reconciler.md and the status paragraph of RB-rollback)";

const BREAKS: [Break; 3] = [
    Break {
        family: "Mappings",
        step: (3, 4),
        change: "bind-by-kind",
        migration: Migration::Owed("format-step-migrations"),
    },
    Break {
        family: "Status",
        step: (1, 2),
        change: "status-foreign-volume-count",
        migration: Migration::Telemetry(STATUS_ROAD),
    },
    Break {
        family: "Status",
        step: (2, 3),
        change: "status-lsn-budget",
        migration: Migration::Telemetry(STATUS_ROAD),
    },
];

fn named(name: &str) -> Option<Family> {
    (Family::ALL.into_iter()).find(|family| format!("{family:?}") == name)
}

fn versions((_, reads, writes): &Row) -> Versions {
    Versions {
        reads: *reads,
        writes: *writes,
    }
}

fn unrecorded(landed: &[Row], breaks: &[Break]) -> Vec<String> {
    let current = FormatSet::current();
    let mut failures = Vec::new();
    for row in landed {
        let name = row.0;
        let last = row.2.1;
        let Some(family) = named(name) else {
            let recorded = (breaks.iter()).any(|each| {
                each.family == name
                    && each.step.1 == last
                    && matches!(each.migration, Migration::Telemetry(_))
            });
            if !recorded {
                failures.push(format!(
                    "{name} left the table at {last} with no telemetry break that ends there"
                ));
            }
            continue;
        };
        let mut rows = Family::ALL.map(|family| current.versions(family));
        rows[family.position()] = versions(row);
        let before = match FormatSet::new(rows) {
            Ok(before) => before,
            Err(refusal) => {
                failures.push(format!("{name}: the landed row is refused ({refusal:?})"));
                continue;
            }
        };
        let refused =
            compatible(&before, &current).is_err() || compatible(&current, &before).is_err();
        let step = (last, current.versions(family).writes.1);
        let recorded = (breaks.iter()).any(|each| {
            each.family == name && each.step == step && matches!(each.migration, Migration::Owed(_))
        });
        if refused && !recorded {
            failures.push(format!(
                "{name} {} to {} is refused with no recorded break",
                step.0, step.1
            ));
        }
    }
    for each in breaks {
        let listed = named(each.family).is_some();
        let Break {
            family,
            step,
            change,
            ..
        } = each;
        match each.migration {
            Migration::Telemetry(_) if listed => failures.push(format!(
                "{family} stands in the table beside its break {} to {} ({change}), whose migration holds for \
                 operator telemetry alone",
                step.0, step.1
            )),
            Migration::Owed(_) if !listed => failures.push(format!(
                "{family} names no family of the table in its break {} to {} ({change})",
                step.0, step.1
            )),
            _ => {}
        }
        let (Migration::Telemetry(text) | Migration::Owed(text)) = each.migration;
        if text.trim().is_empty() {
            failures.push(format!(
                "{family} {} to {} ({change}) names no migration",
                step.0, step.1
            ));
        }
    }
    failures
}

fn with_row(name: &'static str, version: u32) -> Vec<Row> {
    let mut rows: Vec<Row> = (LANDED.iter().copied())
        .filter(|row| row.0 != name)
        .collect();
    rows.push((name, (version, version), (version, version)));
    rows
}

#[test]
fn the_last_landed_build_and_this_build_are_compatible_outside_the_recorded_breaks() {
    assert_eq!(unrecorded(LANDED, &BREAKS), Vec::<String>::new());
    assert!(named("Status").is_none());
}

#[test]
fn the_status_breaks_are_the_steps_of_the_status_schema_up_to_the_one_this_build_seals() {
    let steps: Vec<(u32, u32)> = (BREAKS.iter())
        .filter(|each| each.family == "Status")
        .map(|each| each.step)
        .collect();
    let sealed = u32::from(crate::failover::report::status::SCHEMA);
    let expected: Vec<(u32, u32)> = (1..sealed).map(|from| (from, from + 1)).collect();
    assert_eq!(steps, expected);
}

#[test]
fn a_break_that_names_no_migration_is_reported() {
    let mut blank = BREAKS.to_vec();
    blank[0].migration = Migration::Owed(" ");
    blank[2].migration = Migration::Telemetry("");
    assert_eq!(
        unrecorded(LANDED, &blank),
        [
            "Mappings 3 to 4 (bind-by-kind) names no migration",
            "Status 2 to 3 (status-lsn-budget) names no migration"
        ]
    );
}

#[test]
fn a_refused_step_with_no_recorded_break_is_reported() {
    assert_eq!(
        unrecorded(&with_row("Probe", 2), &BREAKS),
        ["Probe 2 to 1 is refused with no recorded break"]
    );
    let without: Vec<Break> = (BREAKS.into_iter())
        .filter(|each| each.family != "Mappings")
        .collect();
    assert_eq!(unrecorded(&with_row("Mappings", 3), &BREAKS), [""; 0]);
    assert_eq!(
        unrecorded(&with_row("Mappings", 3), &without),
        ["Mappings 3 to 4 is refused with no recorded break"]
    );
    assert_eq!(
        unrecorded(&with_row("Mappings", 2), &BREAKS),
        ["Mappings 2 to 4 is refused with no recorded break"]
    );
}

#[test]
fn a_family_that_left_the_table_needs_a_telemetry_break_and_such_a_family_has_no_row() {
    let sealed = with_row("Status", 3);
    assert_eq!(unrecorded(&sealed, &BREAKS), [""; 0]);
    let without: Vec<Break> = (BREAKS.into_iter())
        .filter(|each| each.family != "Status")
        .collect();
    assert_eq!(
        unrecorded(&sealed, &without),
        ["Status left the table at 3 with no telemetry break that ends there"]
    );
    assert_eq!(
        unrecorded(&with_row("Status", 4), &BREAKS),
        ["Status left the table at 4 with no telemetry break that ends there"]
    );
    let mut listed = BREAKS.to_vec();
    listed[1].family = "Report";
    assert_eq!(
        unrecorded(&sealed, &listed),
        [
            "Report stands in the table beside its break 1 to 2 (status-foreign-volume-count), whose migration \
             holds for operator telemetry alone"
        ]
    );
    let mut owed = BREAKS.to_vec();
    owed[0].family = "Mapping";
    assert_eq!(
        unrecorded(&sealed, &owed),
        ["Mapping names no family of the table in its break 3 to 4 (bind-by-kind)"]
    );
}
