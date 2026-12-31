//! BREAKS-WRITTEN: each family in which [`compatible`] refuses the last landed build beside this build, in either
//! order, has its step in [`BREAKS`] with the change that made it and its migration.
//!
//! OWED-ROWS: a `Migration::Owed` break of [`BREAKS`] excuses a refusal for its family when the landed row equals
//! its `before` and this build's row equals its `after`.
//!
//! LANDED-PARENT: [`LANDED`] equals `FormatSet::current()` at the parent commit of the last change to [`TABLE`].
//!
//! LANDED-WHOLE: each family of this build's table has exactly one of two rows: a row of [`LANDED`], or a row of
//! [`ENTERED`] that equals the table's row. Each name has at most one row of [`LANDED`].
//!
//! STATUS-STEPS: the breaks of `Status` in [`BREAKS`] are the steps of `report::status::SCHEMA` from 1 to this
//! build's value, one version each, in that order.
//!
//! OWED-STEPS: the breaks of `Link` in [`BREAKS`] are the steps from 2, and the breaks of `Report` the steps from 3,
//! to the version this build writes, one version each, in that order.
//!
//! READERS-FIRST: from the step of the report's schema from 14 to 15 on, the two rows of each break of `Report` in
//! [`BREAKS`] read each other's writes: [`compatible`] joins, in both orders, two sets that hold those rows and are
//! equal in every other row, so the step's row excuses no refusal. The case compares the recorded rows and not
//! the builds of their time, whose other rows it does not hold.

use super::*;

/// A family's variant name, its read range and its write range.
type Row = (&'static str, (u32, u32), (u32, u32));

const LANDED: &[Row] = &[
    ("ShardRecord", (2, 7), (2, 7)),
    ("VolumeRecord", (2, 5), (2, 5)),
    ("CoveragePage", (1, 2), (2, 2)),
    ("Census", (1, 1), (1, 1)),
    ("Receipt", (1, 4), (1, 1)),
    ("HostRecord", (2, 2), (2, 2)),
    ("Activation", (1, 1), (1, 1)),
    ("RecordHeader", (3, 4), (3, 3)),
    ("RecoveryBlock", (32772, 32773), (32772, 32773)),
    ("CheckpointUnit", (0, 4), (3, 3)),
    ("Watermark", (2, 3), (3, 3)),
    ("Assignment", (3, 3), (3, 3)),
    ("Frame", (5, 5), (5, 5)),
    ("ClockContract", (2, 2), (2, 2)),
    ("Mappings", (4, 5), (5, 5)),
    ("Link", (10, 17), (16, 16)),
    ("Report", (9, 16), (15, 15)),
    ("Request", (1, 1), (1, 1)),
    ("Heartbeat", (3, 3), (3, 3)),
    ("Probe", (1, 1), (1, 1)),
    ("AttachmentEra", (2, u32::MAX), (2, 2)),
    ("TakeoverFence", (2, u32::MAX), (2, 2)),
    ("WaveGrade", (3, u32::MAX), (3, 3)),
    ("GenerationWait", (1, 1), (1, 1)),
    ("SuffixRun", (0, 6), (2, 3)),
    ("SuffixBound", (1, 2), (2, 2)),
];

/// `ENTERED` records the initial row for each family introduced in this build.
const ENTERED: &[Row] = &[];

/// `TABLE` is this build's `FormatSet::current()` written as rows, one for each family.
const TABLE: &[Row] = &[
    ("ShardRecord", (2, 7), (2, 7)),
    ("VolumeRecord", (2, 5), (2, 5)),
    ("CoveragePage", (1, 2), (2, 2)),
    ("Census", (1, 1), (1, 1)),
    ("Receipt", (1, 4), (1, 1)),
    ("HostRecord", (2, 2), (2, 2)),
    ("Activation", (1, 1), (1, 1)),
    ("RecordHeader", (3, 4), (3, 3)),
    ("RecoveryBlock", (32772, 32773), (32772, 32773)),
    ("CheckpointUnit", (0, 4), (3, 3)),
    ("Watermark", (2, 3), (3, 3)),
    ("Assignment", (3, 3), (3, 3)),
    ("Frame", (5, 5), (5, 5)),
    ("ClockContract", (2, 2), (2, 2)),
    ("Mappings", (4, 5), (5, 5)),
    ("Link", (10, 17), (17, 17)),
    ("Report", (9, 16), (16, 16)),
    ("Request", (1, 1), (1, 1)),
    ("Heartbeat", (3, 3), (3, 3)),
    ("Probe", (1, 1), (1, 1)),
    ("AttachmentEra", (2, u32::MAX), (2, 2)),
    ("TakeoverFence", (2, u32::MAX), (2, 2)),
    ("WaveGrade", (3, u32::MAX), (3, 3)),
    ("GenerationWait", (1, 1), (1, 1)),
    ("SuffixRun", (0, 7), (2, 3)),
    ("SuffixBound", (1, 2), (2, 2)),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Migration {
    /// The family is operator telemetry. `step` holds the schema sealed before the step, then the schema sealed
    /// after it. `reader` describes how the operator rolls out reader support for the new schema.
    Telemetry {
        step: (u32, u32),
        reader: &'static str,
    },
    /// `work` names the work that delivers the migration from the row `before` to the row `after`.
    Owed {
        before: Versions,
        after: Versions,
        work: &'static str,
    },
    /// `road` names the operator's procedure that carries a host from the row `before` to the row `after`.
    Crossing {
        before: Versions,
        after: Versions,
        road: &'static str,
    },
}

#[derive(Debug, Clone, Copy)]
struct Break {
    /// The family's variant name in the table of the build that made the step.
    family: &'static str,
    /// The change that made the step, named by what it delivers.
    change: &'static str,
    migration: Migration,
}

impl Break {
    /// The highest version written before the step, then the highest version written after it.
    fn step(&self) -> (u32, u32) {
        match self.migration {
            Migration::Telemetry { step, .. } => step,
            Migration::Owed { before, after, .. } | Migration::Crossing { before, after, .. } => {
                (before.writes.1, after.writes.1)
            }
        }
    }

    fn rows(&self) -> Option<(Versions, Versions)> {
        match self.migration {
            Migration::Telemetry { .. } => None,
            Migration::Owed { before, after, .. } | Migration::Crossing { before, after, .. } => {
                Some((before, after))
            }
        }
    }
}

const MAPPINGS_ROAD: &str = "\
a host crosses the step by step 9 of RB-wave: the build that wrote the host's mappings record releases the \
binding, the other build is installed and binds again, and the host is withheld where that step says so; the \
deploy gate refuses a Start and a Rollback between the two builds; the step releases no record of an earlier \
boot: one of format 4 is cleared first by the build that wrote it, by the item on AlreadyBound of \
RB-bind-volume step 3, stopped behind the read-back of the clear and ahead of that item's bind, and the \
host then crosses with no record, while one of format 3 and a record that names a network interface are \
withheld and escalated";

const STATUS_ROAD: &str = "\
ahead of each install of a reconciler executable at the path its unit starts, the operator's evaluator takes a \
reader for the schema that executable seals, built from the status contract of its build, \
with the alarm catalog of that build, which pins that contract, beside its reader for the schema the \
running reconciler seals, a check waived only where both schemas are read and equal, the executable's read from \
that executable, in a waiver that covers the reader and reads no catalog, and \
keeps the earlier reader until no reconciler process that runs seals its schema, \
no reconciler executable that a zone's deployment can start seals it and \
the evaluator has read each status sealed in it or that status is discarded on record \
(the section on the sealed status's schema in docs/agents/reconciler.md and the status paragraph of RB-rollback)";

const GRADE_ROAD: &str = "\
ahead of the first Start of a release whose target keeps the later wave grade, the zone's reconciler runs that \
target's build or a later one, by step 1 of RB-wave: the gate of a reconciler that keeps the earlier grade \
refuses that Start and holds such a release that a Start installed, and it admits a Rollback of another release; \
no landed build that keeps wave grade 1 has the generation wait's row, so this step's road serves no wave";

const PAIR_GRADE_ROAD: &str = "\
ahead of the first Start of a release whose target keeps wave grade 3, the zone's reconciler runs that \
target's build or a later one, by step 1 of RB-wave: the gate of a reconciler that keeps wave grade 2 \
refuses that Start and holds such a release that a Start installed, and it admits a Rollback of another release";

const LABEL_STEP_WORK: &str = "\
format-step-migrations; the build of this step writes report schema 14, which no build before it reads, so the \
gate joins the two builds in no wave; how a later step of the report schema rolls out stands in \
docs/decisions/2026-12-31-1920-report-schema-readers-first.md, which step 10 of RB-activation names";

const MAPPINGS_WRITER: Versions = Versions {
    reads: (4, 5),
    writes: (5, 5),
};

const BREAKS: [Break; 47] = [
    Break {
        family: "Mappings",
        change: "bind-by-kind",
        migration: Migration::Crossing {
            before: Versions::one(3),
            after: MAPPINGS_WRITER,
            road: MAPPINGS_ROAD,
        },
    },
    Break {
        family: "Status",
        change: "status-foreign-volume-count",
        migration: Migration::Telemetry {
            step: (1, 2),
            reader: STATUS_ROAD,
        },
    },
    Break {
        family: "Status",
        change: "status-lsn-budget",
        migration: Migration::Telemetry {
            step: (2, 3),
            reader: STATUS_ROAD,
        },
    },
    Break {
        family: "Status",
        change: "status-fence-alarms",
        migration: Migration::Telemetry {
            step: (3, 4),
            reader: STATUS_ROAD,
        },
    },
    Break {
        family: "Status",
        change: "status-standby-silent-count",
        migration: Migration::Telemetry {
            step: (4, 5),
            reader: STATUS_ROAD,
        },
    },
    Break {
        family: "Status",
        change: "status-alarm-beginnings-and-unserved-shards",
        migration: Migration::Telemetry {
            step: (5, 6),
            reader: STATUS_ROAD,
        },
    },
    Break {
        family: "Status",
        change: "status-owner-lost-unfenced-count",
        migration: Migration::Telemetry {
            step: (6, 7),
            reader: STATUS_ROAD,
        },
    },
    Break {
        family: "Status",
        change: "status-standby-stalled-count",
        migration: Migration::Telemetry {
            step: (7, 8),
            reader: STATUS_ROAD,
        },
    },
    Break {
        family: "Status",
        change: "status-move-bound-counts",
        migration: Migration::Telemetry {
            step: (8, 9),
            reader: STATUS_ROAD,
        },
    },
    Break {
        family: "Status",
        change: "status-gate-hold-alarm",
        migration: Migration::Telemetry {
            step: (9, 10),
            reader: STATUS_ROAD,
        },
    },
    Break {
        family: "Status",
        change: "status-held-receipt-count",
        migration: Migration::Telemetry {
            step: (10, 11),
            reader: STATUS_ROAD,
        },
    },
    Break {
        family: "Status",
        change: "status-late-surveys-and-retired-owner",
        migration: Migration::Telemetry {
            step: (11, 12),
            reader: STATUS_ROAD,
        },
    },
    Break {
        family: "Status",
        change: "status-owner-ended-reason",
        migration: Migration::Telemetry {
            step: (12, 13),
            reader: STATUS_ROAD,
        },
    },
    Break {
        family: "Link",
        change: "spent-sequence-stop",
        migration: Migration::Owed {
            before: Versions::one(2),
            after: Versions::one(3),
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Report",
        change: "spent-sequence-stop",
        migration: Migration::Owed {
            before: Versions::one(3),
            after: Versions::one(4),
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Link",
        change: "capture-side-list-flag",
        migration: Migration::Owed {
            before: Versions::one(3),
            after: Versions::one(4),
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Report",
        change: "capture-side-list-flag",
        migration: Migration::Owed {
            before: Versions::one(4),
            after: Versions::one(5),
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Link",
        change: "clock-class-in-the-host-report",
        migration: Migration::Owed {
            before: Versions::one(4),
            after: Versions::one(5),
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Report",
        change: "clock-class-in-the-host-report",
        migration: Migration::Owed {
            before: Versions::one(5),
            after: Versions::one(6),
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Link",
        change: "takeover-age-sample-clock",
        migration: Migration::Owed {
            before: Versions::one(5),
            after: Versions::one(6),
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Link",
        change: "held-refusal-final-status",
        migration: Migration::Owed {
            before: Versions::one(6),
            after: Versions::one(7),
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Frame",
        change: "three-compression-frame-tag",
        migration: Migration::Owed {
            before: Versions::one(3),
            after: Versions::one(4),
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Link",
        change: "absent-pair-count-in-the-host-report",
        migration: Migration::Owed {
            before: Versions::one(7),
            after: Versions::one(8),
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Report",
        change: "absent-pair-count-in-the-host-report",
        migration: Migration::Owed {
            before: Versions::one(6),
            after: Versions::one(7),
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Link",
        change: "host-states-its-instance",
        migration: Migration::Owed {
            before: Versions::one(8),
            after: Versions::one(9),
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Report",
        change: "host-states-its-instance",
        migration: Migration::Owed {
            before: Versions::one(7),
            after: Versions::one(8),
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Link",
        change: "host-states-clock-trust-and-refused-entries",
        migration: Migration::Owed {
            before: Versions::one(9),
            after: Versions::one(10),
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Report",
        change: "host-states-clock-trust-and-refused-entries",
        migration: Migration::Owed {
            before: Versions::one(8),
            after: Versions::one(9),
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Link",
        change: "ended-exit-in-the-host-report",
        migration: Migration::Owed {
            before: Versions::one(10),
            after: Versions {
                reads: (10, 11),
                writes: (11, 11),
            },
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Report",
        change: "ended-exit-in-the-host-report",
        migration: Migration::Owed {
            before: Versions::one(9),
            after: Versions {
                reads: (9, 10),
                writes: (10, 10),
            },
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Link",
        change: "disputed-read-counts-in-the-host-report",
        migration: Migration::Owed {
            before: Versions {
                reads: (10, 11),
                writes: (11, 11),
            },
            after: Versions {
                reads: (10, 12),
                writes: (12, 12),
            },
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Report",
        change: "disputed-read-counts-in-the-host-report",
        migration: Migration::Owed {
            before: Versions {
                reads: (9, 10),
                writes: (10, 10),
            },
            after: Versions {
                reads: (9, 11),
                writes: (11, 11),
            },
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Link",
        change: "owner-counts-in-the-host-report",
        migration: Migration::Owed {
            before: Versions {
                reads: (10, 12),
                writes: (12, 12),
            },
            after: Versions {
                reads: (10, 13),
                writes: (13, 13),
            },
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Report",
        change: "owner-counts-in-the-host-report",
        migration: Migration::Owed {
            before: Versions {
                reads: (9, 11),
                writes: (11, 11),
            },
            after: Versions {
                reads: (9, 12),
                writes: (12, 12),
            },
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Link",
        change: "volume-counts-in-the-host-report",
        migration: Migration::Owed {
            before: Versions {
                reads: (10, 14),
                writes: (13, 13),
            },
            after: Versions {
                reads: (10, 14),
                writes: (14, 14),
            },
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Report",
        change: "volume-counts-in-the-host-report",
        migration: Migration::Owed {
            before: Versions {
                reads: (9, 13),
                writes: (12, 12),
            },
            after: Versions {
                reads: (9, 13),
                writes: (13, 13),
            },
            work: "format-step-migrations",
        },
    },
    Break {
        family: "CheckpointUnit",
        change: "index-key-pair-in-the-checkpoint",
        migration: Migration::Owed {
            before: Versions {
                reads: (0, 1),
                writes: (0, 0),
            },
            after: Versions {
                reads: (0, 2),
                writes: (0, 2),
            },
            work: "format-step-migrations",
        },
    },
    Break {
        family: "WaveGrade",
        change: "parked-entry-is-no-standby",
        migration: Migration::Crossing {
            before: Versions {
                reads: (1, u32::MAX),
                writes: (1, 1),
            },
            after: Versions {
                reads: (2, u32::MAX),
                writes: (2, 2),
            },
            road: GRADE_ROAD,
        },
    },
    Break {
        family: "Frame",
        change: "hit-of-data-frames-alone",
        migration: Migration::Owed {
            before: Versions::one(4),
            after: Versions::one(5),
            work: "format-step-migrations",
        },
    },
    Break {
        family: "WaveGrade",
        change: "release-reads-both-sides-of-a-pair",
        migration: Migration::Crossing {
            before: Versions {
                reads: (2, u32::MAX),
                writes: (2, 2),
            },
            after: Versions {
                reads: (3, u32::MAX),
                writes: (3, 3),
            },
            road: PAIR_GRADE_ROAD,
        },
    },
    Break {
        family: "Link",
        change: "geometry-mismatch-check-label",
        migration: Migration::Owed {
            before: Versions {
                reads: (10, 14),
                writes: (14, 14),
            },
            after: Versions {
                reads: (10, 15),
                writes: (15, 15),
            },
            work: LABEL_STEP_WORK,
        },
    },
    Break {
        family: "Report",
        change: "geometry-mismatch-check-label",
        migration: Migration::Owed {
            before: Versions {
                reads: (9, 13),
                writes: (13, 13),
            },
            after: Versions {
                reads: (9, 14),
                writes: (14, 14),
            },
            work: LABEL_STEP_WORK,
        },
    },
    Break {
        family: "Link",
        change: "owner-counts-and-device-times-in-the-entry",
        migration: Migration::Owed {
            before: Versions {
                reads: (10, 16),
                writes: (15, 15),
            },
            after: Versions {
                reads: (10, 16),
                writes: (16, 16),
            },
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Report",
        change: "owner-counts-and-device-times-in-the-entry",
        migration: Migration::Owed {
            before: Versions {
                reads: (9, 15),
                writes: (14, 14),
            },
            after: Versions {
                reads: (9, 15),
                writes: (15, 15),
            },
            work: "format-step-migrations",
        },
    },
    Break {
        family: "CoveragePage",
        change: "coverage-page-by-whole-key-hash",
        migration: Migration::Owed {
            before: Versions::one(1),
            after: Versions {
                reads: (1, 2),
                writes: (2, 2),
            },
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Link",
        change: "unanswered-commands-and-refused-gets-in-the-entry",
        migration: Migration::Owed {
            before: Versions {
                reads: (10, 17),
                writes: (16, 16),
            },
            after: Versions {
                reads: (10, 17),
                writes: (17, 17),
            },
            work: "format-step-migrations",
        },
    },
    Break {
        family: "Report",
        change: "unanswered-commands-refused-gets-and-second-owners",
        migration: Migration::Owed {
            before: Versions {
                reads: (9, 16),
                writes: (15, 15),
            },
            after: Versions {
                reads: (9, 16),
                writes: (16, 16),
            },
            work: "format-step-migrations",
        },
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

fn roster(landed: &[Row], entered: &[Row]) -> Vec<String> {
    let current = FormatSet::current();
    let held = |rows: &[Row], name: &str| rows.iter().filter(|row| row.0 == name).count();
    let mut failures = Vec::new();
    for (at, row) in landed.iter().enumerate() {
        let rows = held(landed, row.0);
        if rows > 1 && held(&landed[..at], row.0) == 0 {
            failures.push(format!("{} holds {rows} landed rows", row.0));
        }
    }
    for family in Family::ALL {
        let name = format!("{family:?}");
        let enters: Vec<Versions> = (entered.iter())
            .filter(|row| row.0 == name)
            .map(versions)
            .collect();
        match held(landed, &name) {
            0 if enters != [current.versions(family)] => failures.push(format!(
                "{name} holds no landed row and enters with no row equal to the table's"
            )),
            1.. if !enters.is_empty() => {
                failures.push(format!("{name} holds a landed row and an entered row"));
            }
            _ => {}
        }
    }
    failures
}

fn unrecorded(landed: &[Row], breaks: &[Break]) -> Vec<String> {
    let current = FormatSet::current();
    let mut failures = roster(landed, ENTERED);
    for row in landed {
        let name = row.0;
        let last = row.2.1;
        let Some(family) = named(name) else {
            let recorded = (breaks.iter()).any(|each| {
                each.family == name
                    && matches!(each.migration, Migration::Telemetry { step, .. } if step.1 == last)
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
        let landed_set = match FormatSet::new(rows) {
            Ok(set) => set,
            Err(refusal) => {
                failures.push(format!("{name}: the landed row is refused ({refusal:?})"));
                continue;
            }
        };
        let kept = landed_set.reads(&current, family) && current.reads(&landed_set, family);
        let refused = (family.loop_rule() && !kept)
            || compatible(&landed_set, &current, false).is_err()
            || compatible(&current, &landed_set, true).is_err();
        let pair = (versions(row), current.versions(family));
        let recorded = (breaks.iter()).any(|each| each.family == name && each.rows() == Some(pair));
        if refused && !recorded {
            failures.push(format!(
                "{name} {last} to {} is refused with no break that holds its two rows",
                pair.1.writes.1
            ));
        }
    }
    for each in breaks {
        let listed = named(each.family).is_some();
        let Break { family, change, .. } = each;
        let step = each.step();
        match each.migration {
            Migration::Telemetry { .. } if listed => failures.push(format!(
                "{family} stands in the table beside its break {} to {} ({change}), whose migration holds for \
                 operator telemetry alone",
                step.0, step.1
            )),
            Migration::Owed { .. } | Migration::Crossing { .. } if !listed => {
                failures.push(format!(
                    "{family} names no family of the table in its break {} to {} ({change})",
                    step.0, step.1
                ));
            }
            _ => {}
        }
        let (Migration::Telemetry { reader: text, .. }
        | Migration::Owed { work: text, .. }
        | Migration::Crossing { road: text, .. }) = each.migration;
        if text.trim().is_empty() {
            failures.push(format!(
                "{family} {} to {} ({change}) names no migration",
                step.0, step.1
            ));
        }
    }
    failures
}

fn with_rows(name: &'static str, reads: (u32, u32), writes: (u32, u32)) -> Vec<Row> {
    let mut rows: Vec<Row> = (LANDED.iter().copied())
        .filter(|row| row.0 != name)
        .collect();
    rows.push((name, reads, writes));
    rows
}

fn with_row(name: &'static str, version: u32) -> Vec<Row> {
    with_rows(name, (version, version), (version, version))
}

#[test]
fn the_last_landed_build_and_this_build_are_compatible_outside_the_recorded_breaks() {
    assert_eq!(unrecorded(LANDED, &BREAKS), Vec::<String>::new());
    assert!(named("Status").is_none());
}

#[test]
fn a_build_at_link_version_6_is_refused_beside_this_build_in_both_orders() {
    let current = FormatSet::current();
    let mut rows = Family::ALL.map(|family| current.versions(family));
    rows[Family::Link.position()] = Versions::one(6);
    let before = FormatSet::new(rows).expect("the set of a build at link version 6");
    assert!(
        compatible(&before, &current, false).is_err(),
        "a version 6 agent beside this build's owner"
    );
    assert!(
        compatible(&current, &before, false).is_err(),
        "this build's agent beside a version 6 owner"
    );
}

#[test]
fn this_build_reads_the_forms_of_the_builds_before_it_and_no_wave_joins_it_with_a_build_that_reads_no_report_of_its_schema()
 {
    let current = FormatSet::current();
    let reads = |low: u32, high: u32, writes: u32| Versions {
        reads: (low, high),
        writes: (writes, writes),
    };
    let (link, report) = (Family::Link, Family::Report);
    let written = current.versions(link).writes.0;
    assert_eq!(current.versions(link), reads(written - 7, written, written));
    assert_eq!(current.versions(report), reads(9, 16, 16));
    let with = |link: Versions, report: Versions| {
        let mut rows = Family::ALL.map(|family| current.versions(family));
        rows[Family::Link.position()] = link;
        rows[Family::Report.position()] = report;
        FormatSet::new(rows).unwrap()
    };
    let one_form = with(Versions::one(written - 7), Versions::one(9));
    let readers = with(Versions::one(written - 7), reads(9, 10, 9));
    let writers = with(
        reads(written - 7, written - 6, written - 6),
        reads(9, 10, 10),
    );
    let sealing_12 = with(reads(10, 13, 13), reads(9, 12, 12));
    let reading_13 = with(reads(10, 14, 13), reads(9, 13, 12));
    let sealing_13 = with(reads(10, 14, 14), reads(9, 13, 13));
    let reading_14 = with(reads(10, 15, 14), reads(9, 14, 13));
    let sealing_14 = with(reads(10, 15, 15), reads(9, 14, 14));
    let reading_15 = with(reads(10, 16, 15), reads(9, 15, 14));
    let sealing_15 = with(reads(10, 16, 16), reads(9, 15, 15));
    let reading_16 = with(reads(10, 17, 16), reads(9, 16, 15));
    for (present, target, rollback) in [
        (&one_form, &readers, false),
        (&readers, &one_form, true),
        (&readers, &writers, false),
        (&writers, &readers, true),
    ] {
        assert_eq!(compatible(present, target, rollback), Ok(()));
    }
    for earlier in [
        &one_form,
        &readers,
        &writers,
        &sealing_12,
        &reading_13,
        &sealing_13,
        &reading_14,
        &sealing_14,
        &reading_15,
        &sealing_15,
    ] {
        assert_eq!(
            compatible(earlier, &current, false),
            Err(FormatRefusal::PresentReads(report)),
            "a start onto this build, whose report the earlier build's reader refuses"
        );
        assert_eq!(
            compatible(&current, earlier, true),
            Err(FormatRefusal::TargetReads(report))
        );
    }
    for rollback in [false, true] {
        assert_eq!(compatible(&reading_16, &current, rollback), Ok(()));
        assert_eq!(compatible(&current, &reading_16, rollback), Ok(()));
    }
    for earlier in [Versions::one(written - 7), writers.versions(link)] {
        let level = with(earlier, current.versions(report));
        assert_eq!(compatible(&level, &current, false), Ok(()));
        assert_eq!(compatible(&current, &level, true), Ok(()));
        assert_eq!(
            compatible(&current, &level, false),
            Err(FormatRefusal::TargetReads(link)),
            "a start onto a build whose agent reads no status of this build's owner"
        );
        assert_eq!(
            compatible(&level, &current, true),
            Err(FormatRefusal::PresentReads(link)),
            "a rollback onto this build, under the earlier build's agent"
        );
    }
    let apart = with(Versions::one(written + 1), current.versions(report));
    let neither = FormatRefusal::PresentReads(link);
    assert_eq!(compatible(&current, &apart, false), Err(neither));
    assert_eq!(compatible(&apart, &current, false), Err(neither));
}

#[test]
fn the_written_table_holds_this_build_s_rows_in_the_families_order() {
    let current = FormatSet::current();
    let built = Family::ALL.map(|family| (format!("{family:?}"), current.versions(family)));
    let written: Vec<(String, Versions)> = (TABLE.iter())
        .map(|row| (row.0.to_owned(), versions(row)))
        .collect();
    assert_eq!(written, built);
}

#[test]
fn a_family_of_the_table_holds_one_landed_row_or_enters_with_the_table_s_row() {
    let without: Vec<Row> = (LANDED.iter().copied())
        .filter(|row| row.0 != "Probe")
        .collect();
    let missing = ["Probe holds no landed row and enters with no row equal to the table's"];
    let entered = |rows: &[Row]| -> Vec<Row> { ENTERED.iter().chain(rows).copied().collect() };
    assert_eq!(unrecorded(&without, &BREAKS), missing);
    assert_eq!(roster(&without, ENTERED), missing);
    assert_eq!(roster(&[], &[]).len(), Family::COUNT);
    let probe = FormatSet::current().versions(Family::Probe);
    let enters = ("Probe", probe.reads, probe.writes);
    assert_eq!(roster(&without, &entered(&[enters])), [""; 0]);
    let later = probe.writes.1 + 1;
    let moved = ("Probe", (later, later), (later, later));
    assert_eq!(roster(&without, &entered(&[moved])), missing);
    assert_eq!(roster(&without, &entered(&[enters, enters])), missing);
    assert_eq!(
        roster(LANDED, &entered(&[enters])),
        ["Probe holds a landed row and an entered row"]
    );
    let mut twice = LANDED.to_vec();
    twice.push(enters);
    assert_eq!(roster(&twice, ENTERED), ["Probe holds 2 landed rows"]);
    assert_eq!(roster(LANDED, ENTERED), [""; 0]);
}

#[test]
fn an_owed_break_excuses_a_refusal_between_its_two_rows_alone() {
    let now = FormatSet::current().versions(Family::Frame);
    let last = (BREAKS.iter()).find_map(|each| match each.migration {
        Migration::Owed { before, after, .. } if each.family == "Frame" && after == now => {
            Some(before)
        }
        _ => None,
    });
    let before = last.expect("the frame's last step is an owed break");
    let (from, to) = (before.writes.1, now.writes.1);
    assert_eq!((before.writes, now.writes), ((from, from), (to, to)));
    let landed = with_rows("Frame", before.reads, before.writes);
    assert_eq!(unrecorded(&landed, &BREAKS), [""; 0]);
    let unexcused = [format!(
        "Frame {from} to {to} is refused with no break that holds its two rows"
    )];
    let wider = (from - 1, from);
    assert_eq!(
        unrecorded(&with_rows("Frame", wider, before.writes), &BREAKS),
        unexcused
    );
    assert_eq!(
        unrecorded(&with_rows("Frame", wider, wider), &BREAKS),
        unexcused
    );
    let without: Vec<Break> = (BREAKS.into_iter())
        .filter(|each| !(each.family == "Frame" && each.step() == (from, to)))
        .collect();
    assert_eq!(unrecorded(&landed, &without), unexcused);
}

#[test]
fn a_crossing_break_excuses_a_refusal_between_its_two_rows_alone() {
    let (three, four) = (Versions::one(3), MAPPINGS_WRITER);
    let crossing = (BREAKS.iter()).any(|each| {
        each.family == "Mappings"
            && matches!(each.migration, Migration::Crossing { before, after, .. } if (before, after) == (three, four))
    });
    assert!(crossing, "the mappings step from 3 is a crossing");
    assert_eq!(FormatSet::current().versions(Family::Mappings), four);
    assert_eq!(unrecorded(&with_row("Mappings", 3), &BREAKS), [""; 0]);
    assert_eq!(
        unrecorded(&with_rows("Mappings", (2, 4), (2, 3)), &BREAKS),
        ["Mappings 3 to 5 is refused with no break that holds its two rows"]
    );
    assert_eq!(
        unrecorded(&with_rows("Mappings", (2, 3), (3, 3)), &BREAKS),
        ["Mappings 3 to 5 is refused with no break that holds its two rows"]
    );
}

#[test]
fn the_checkpoint_unit_s_break_ends_at_the_reader_s_row_and_this_build_reads_what_it_wrote() {
    let name = "CheckpointUnit";
    let landed = (LANDED.iter()).find(|row| row.0 == name).map(versions);
    let current = FormatSet::current().versions(Family::CheckpointUnit);
    let ends: Vec<Versions> = (BREAKS.iter())
        .filter(|each| each.family == name)
        .filter_map(|each| match each.migration {
            Migration::Owed { after, .. } => Some(after),
            Migration::Telemetry { .. } | Migration::Crossing { .. } => None,
        })
        .collect();
    let reader = Versions {
        reads: (0, 2),
        writes: (0, 2),
    };
    let keyed = Versions {
        reads: (0, 2),
        writes: (2, 2),
    };
    let marked = Versions {
        reads: (0, 3),
        writes: (2, 2),
    };
    assert_eq!(ends, [reader]);
    let row = landed.expect("the family has a landed row");
    assert_eq!((row.reads, row.writes), ((0, 4), (3, 3)));
    assert_eq!((current.reads, current.writes), ((0, 4), (3, 3)));
    let without: Vec<Break> = (BREAKS.into_iter())
        .filter(|each| each.family != name)
        .collect();
    assert_eq!(unrecorded(LANDED, &without), [""; 0]);
    assert_eq!(
        unrecorded(&with_rows(name, marked.reads, marked.writes), &without),
        [""; 0]
    );
    for row in [reader, keyed] {
        assert_eq!(
            unrecorded(&with_rows(name, row.reads, row.writes), &BREAKS),
            ["CheckpointUnit 2 to 3 is refused with no break that holds its two rows"],
            "a landed row of reads {:?} and writes {:?}",
            row.reads,
            row.writes
        );
    }
    for reads in [(0, 1), (0, 0)] {
        assert_eq!(
            unrecorded(&with_rows(name, reads, (0, 0)), &BREAKS),
            ["CheckpointUnit 0 to 3 is refused with no break that holds its two rows"]
        );
    }
}

#[test]
fn the_status_breaks_are_the_steps_of_the_status_schema_up_to_the_one_this_build_seals() {
    let steps: Vec<(u32, u32)> = (BREAKS.iter())
        .filter(|each| each.family == "Status")
        .map(Break::step)
        .collect();
    let sealed = u32::from(crate::failover::report::status::SCHEMA);
    let expected: Vec<(u32, u32)> = (1..sealed).map(|from| (from, from + 1)).collect();
    assert_eq!(steps, expected);
}

#[test]
fn the_link_and_report_breaks_are_the_steps_up_to_the_versions_this_build_writes() {
    for (family, first) in [(Family::Link, 2), (Family::Report, 3)] {
        let name = format!("{family:?}");
        let steps: Vec<(u32, u32)> = (BREAKS.iter())
            .filter(|each| each.family == name)
            .map(Break::step)
            .collect();
        let written = FormatSet::current().versions(family).writes.1;
        let expected: Vec<(u32, u32)> = (first..written).map(|from| (from, from + 1)).collect();
        assert_eq!(steps, expected, "{name}");
    }
}

/// READERS-FIRST. The table this rejects: a step of the report's schema from 14 on whose reader and writer stand
/// in one build, so that the build ahead of the step reads no report of the build behind it, written into
/// [`BREAKS`] as a row that reads `Owed`. The cases of OWED-ROWS and OWED-STEPS pass that table: the row holds the
/// landed row and this build's, and the steps stay one version each.
#[test]
fn each_side_of_a_report_step_from_14_to_15_on_reads_what_the_other_writes() {
    let current = FormatSet::current();
    let build = |report: Versions| {
        let mut rows = Family::ALL.map(|family| current.versions(family));
        rows[Family::Report.position()] = report;
        FormatSet::new(rows).expect("a row of a report step reads what it writes")
    };
    let steps: Vec<(Versions, Versions)> = (BREAKS.iter())
        .filter(|each| each.family == "Report")
        .filter_map(Break::rows)
        .filter(|(before, _)| before.writes.1 >= 14)
        .collect();
    let written = current.versions(Family::Report).writes.1;
    assert_eq!(steps.len(), (14..written).count());
    for (before, after) in steps {
        let step = (before.writes.1, after.writes.1);
        let (earlier, later) = (build(before), build(after));
        for rollback in [false, true] {
            assert_eq!(compatible(&earlier, &later, rollback), Ok(()), "{step:?}");
            assert_eq!(compatible(&later, &earlier, rollback), Ok(()), "{step:?}");
        }
    }
}

#[test]
fn a_break_that_names_no_migration_is_reported() {
    let mut blank = BREAKS.to_vec();
    let frame = (BREAKS.iter()).position(|each| each.family == "Frame");
    let frame = frame.expect("the frame step is a break");
    assert!(matches!(blank[0].migration, Migration::Crossing { .. }));
    assert!(matches!(blank[frame].migration, Migration::Owed { .. }));
    for at in [0, 2, frame] {
        match &mut blank[at].migration {
            Migration::Owed { work: text, .. } | Migration::Crossing { road: text, .. } => {
                *text = " ";
            }
            Migration::Telemetry { reader, .. } => *reader = "",
        }
    }
    assert_eq!(
        unrecorded(LANDED, &blank),
        [
            "Mappings 3 to 5 (bind-by-kind) names no migration",
            "Status 2 to 3 (status-lsn-budget) names no migration",
            "Frame 3 to 4 (three-compression-frame-tag) names no migration"
        ]
    );
}

#[test]
fn a_refused_step_with_no_recorded_break_is_reported() {
    assert_eq!(
        unrecorded(&with_row("Probe", 2), &BREAKS),
        ["Probe 2 to 1 is refused with no break that holds its two rows"]
    );
    let without: Vec<Break> = (BREAKS.into_iter())
        .filter(|each| each.family != "Mappings")
        .collect();
    assert_eq!(unrecorded(&with_row("Mappings", 3), &BREAKS), [""; 0]);
    assert_eq!(
        unrecorded(&with_row("Mappings", 3), &without),
        ["Mappings 3 to 5 is refused with no break that holds its two rows"]
    );
    assert_eq!(
        unrecorded(&with_row("Mappings", 2), &BREAKS),
        ["Mappings 2 to 5 is refused with no break that holds its two rows"]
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
        unrecorded(&with_row("Status", 14), &BREAKS),
        ["Status left the table at 14 with no telemetry break that ends there"]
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
    let mut crossing = BREAKS.to_vec();
    assert!(matches!(crossing[0].migration, Migration::Crossing { .. }));
    crossing[0].family = "Mapping";
    assert_eq!(
        unrecorded(&sealed, &crossing),
        ["Mapping names no family of the table in its break 3 to 5 (bind-by-kind)"]
    );
    let mut owed = BREAKS.to_vec();
    let frame = (BREAKS.iter()).position(|each| each.family == "Frame");
    let frame = frame.expect("the frame step is a break");
    assert!(matches!(owed[frame].migration, Migration::Owed { .. }));
    owed[frame].family = "Frames";
    assert_eq!(
        unrecorded(&sealed, &owed),
        ["Frames names no family of the table in its break 3 to 4 (three-compression-frame-tag)"]
    );
}

#[test]
fn the_mappings_break_s_road_names_the_wave_runbook_s_step_on_a_host_s_crossing() {
    let runbook = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/runbooks/failover/RB-wave.md"
    );
    let runbook = std::fs::read_to_string(runbook).expect("premise: the wave runbook");
    let heading = "\n### Step 9: Cross a host over a mappings format step\n";
    assert_eq!(
        runbook.matches(heading).count(),
        1,
        "the wave runbook's step 9"
    );
    assert_eq!(crate::bind::CROSSING, "step 9 of RB-wave");
    let road = (BREAKS.iter()).find_map(|each| match each.migration {
        Migration::Crossing { road, .. } if each.family == "Mappings" => Some(road),
        _ => None,
    });
    let road = road.expect("the mappings break names a crossing");
    assert!(road.contains(crate::bind::CROSSING), "{road}");
    let stop = "ahead of that item's bind";
    assert!(road.contains(stop), "{road}");
    let step = runbook.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        step.contains(stop),
        "the wave runbook holds the road's stop behind the clear of an earlier boot's record"
    );
}

#[test]
fn a_rule_number_that_moved_with_no_recorded_break_is_reported() {
    let rule = |version: u32| Versions {
        reads: (version, u32::MAX),
        writes: (version, version),
    };
    let moved = |name: &'static str, version: u32| {
        with_rows(name, rule(version).reads, rule(version).writes)
    };
    let fence = moved("TakeoverFence", 1);
    assert_eq!(
        unrecorded(&fence, &BREAKS),
        ["TakeoverFence 1 to 2 is refused with no break that holds its two rows"]
    );
    assert_eq!(
        unrecorded(&moved("WaveGrade", 4), &BREAKS),
        ["WaveGrade 4 to 3 is refused with no break that holds its two rows"]
    );
    let landed = (LANDED.iter()).find(|row| row.0 == "WaveGrade");
    assert_eq!(landed.map(versions), Some(rule(3)), "the landed grade");
    let without: Vec<Break> = (BREAKS.into_iter())
        .filter(|each| each.family != "WaveGrade")
        .collect();
    assert_eq!(unrecorded(LANDED, &without), [""; 0]);
    assert_eq!(unrecorded(&moved("WaveGrade", 2), &BREAKS), [""; 0]);
    assert_eq!(
        unrecorded(&moved("WaveGrade", 2), &without),
        ["WaveGrade 2 to 3 is refused with no break that holds its two rows"]
    );
    assert_eq!(
        unrecorded(&moved("WaveGrade", 1), &BREAKS),
        ["WaveGrade 1 to 3 is refused with no break that holds its two rows"]
    );
    for (name, version) in [("TakeoverFence", 2), ("WaveGrade", 3)] {
        assert_eq!(
            unrecorded(&moved(name, version), &BREAKS),
            [""; 0],
            "{name}"
        );
    }
    let mut recorded = BREAKS.to_vec();
    recorded.push(Break {
        family: "TakeoverFence",
        change: "takeover-fence-marks",
        migration: Migration::Crossing {
            before: rule(1),
            after: rule(2),
            road: "the zone's reconciler runs the later build ahead of the first Start",
        },
    });
    assert_eq!(unrecorded(&fence, &recorded), [""; 0]);
    let wait = unrecorded(&with_row("GenerationWait", 2), &BREAKS);
    let refused = "GenerationWait 2 to 1 is refused with no break that holds its two rows";
    assert!(wait.iter().any(|line| line == refused), "{wait:?}");
}

#[test]
fn this_build_writes_run_form_3_on_hdd_alone_and_is_refused_beside_each_build_that_reads_run_forms_below_3_in_both_roles_and_both_orders()
 {
    use crate::bind::DeviceKind;
    use crate::storage::AttachShape;
    let current = FormatSet::current();
    let run = Family::SuffixRun;
    let with = |reads: (u32, u32), writes: (u32, u32)| {
        let mut rows = Family::ALL.map(|family| current.versions(family));
        rows[run.position()] = Versions { reads, writes };
        FormatSet::new(rows).expect("a set that reads what it writes")
    };
    let single = with((0, 0), (0, 0));
    let earlier = with((0, 1), (0, 0));
    let named_reader = with((0, 2), (0, 0));
    let named_writer = with((0, 2), (2, 2));
    let long_reader = with((0, 3), (2, 2));
    let writer = with((0, 7), (2, 3));
    assert_eq!(
        current, writer,
        "this build reads versions 0 to 7 and writes 2 and 3"
    );
    assert_eq!(
        [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd].map(AttachShape::run_form),
        [2, 2, 3],
        "form 3 is the form of hdd alone"
    );
    for rollback in [false, true] {
        for (one, other, named) in [
            (
                &earlier,
                &named_reader,
                "a reader of run forms 0 to 1 and the reader of named runs",
            ),
            (
                &named_reader,
                &named_writer,
                "the reader of named runs and their writer",
            ),
            (
                &single,
                &named_reader,
                "a reader of single blocks and the reader of named runs",
            ),
            (
                &named_writer,
                &long_reader,
                "the writer of named runs and the reader of longer commands",
            ),
            (
                &long_reader,
                &writer,
                "the reader of longer commands and this build",
            ),
        ] {
            assert_eq!(compatible(one, other, rollback), Ok(()), "{named}");
            assert_eq!(compatible(other, one, rollback), Ok(()), "{named}");
        }
        for (less, named) in [
            (&single, "single blocks"),
            (&earlier, "run forms 0 to 1"),
            (&named_reader, "run forms 0 to 2, which writes form 0"),
            (&named_writer, "run forms 0 to 2, which writes form 2"),
        ] {
            assert_eq!(
                compatible(&writer, less, rollback),
                Err(FormatRefusal::TargetReads(run)),
                "a rollback or a start from this build to a reader of {named}"
            );
            assert_eq!(
                compatible(less, &writer, rollback),
                Err(FormatRefusal::PresentReads(run)),
                "a start or a rollback of this build over a reader of {named}"
            );
        }
    }
}

#[test]
fn this_build_writes_mappings_format_5_beside_the_reader_s_build_and_is_refused_beside_format_4_alone()
 {
    let current = FormatSet::current();
    let mappings = Family::Mappings;
    assert_eq!(current.versions(mappings), MAPPINGS_WRITER);
    let with = |row: Versions| {
        let mut rows = Family::ALL.map(|family| current.versions(family));
        rows[mappings.position()] = row;
        FormatSet::new(rows).expect("a set that reads what it writes")
    };
    let reader = with(Versions {
        reads: (4, 5),
        writes: (4, 4),
    });
    let four = with(Versions::one(4));
    for rollback in [false, true] {
        assert_eq!(compatible(&current, &reader, rollback), Ok(()));
        assert_eq!(compatible(&reader, &current, rollback), Ok(()));
        assert_eq!(compatible(&reader, &four, rollback), Ok(()));
        assert_eq!(compatible(&four, &reader, rollback), Ok(()));
        assert_eq!(
            compatible(&current, &four, rollback),
            Err(FormatRefusal::TargetReads(mappings)),
            "a rollback or a start from this writer of format 5 to a build of format 4 alone"
        );
        assert_eq!(
            compatible(&four, &current, rollback),
            Err(FormatRefusal::PresentReads(mappings)),
            "a start or a rollback over a build of format 4 alone"
        );
    }
}
