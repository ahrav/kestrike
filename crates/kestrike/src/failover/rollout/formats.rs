//! [`compatible`] requires each build to read every format version the other writes, over each build's
//! [`FormatSet`]. It compares version numbers only, so it admits builds whose ranges match even when a layout
//! changed under an unchanged version.
//!
//! SELF-READABLE: every [`FormatSet`] reads each version it writes, family by family, so [`compatible`] admits a
//! build beside itself. [`FormatSet::new`] refuses a row that writes outside its own reads, and each row of
//! [`FormatSet::current`] reads at least the range it writes.
//!
//! FLEET-READ: each [`Family`] is a format that one build of the fleet, a host's processes or the zone's reconciler,
//! reads from another build: a record in the store, a structure on a cache volume or on the host, or a message
//! between two builds. The reconciler seals one status record per pass for operators and an external alarm
//! evaluator. The status record is operator telemetry (`report::status`).
//!
//! LOOP-RULES: a [`Family`] numbers a stored form or a rule between two processes. [`Family::TakeoverFence`] and
//! [`Family::WaveGrade`] number rules between the zone's loop and a host. A build writes the version its loop
//! keeps and reads that version and each later one. [`compatible`] compares two host builds and skips both
//! families. The deploy gate requires the target to read the takeover fence version its own build writes. At a
//! `Start`, the same requirement applies to the wave grade. The fence version rises
//! when a takeover requires an additional mark on the volume record. The grade version rises when a healthy grade
//! requires the report entry to satisfy a stricter condition or a halt reads an additional field.
//!
//! HOST-RULES: [`Family::GenerationWait`] numbers a rule between two hosts. A displaced single-reach owner serves
//! for at most the window ceiling of its build, and its successor on another host waits the generation wait of its
//! own build before it serves (`failover::single_reach`). A version names a ceiling that stays as declared. A build
//! writes the version whose declared ceiling bounds its own window ceiling, and
//! reads each version whose ceiling its wait outlasts. Both sides of this rule are hosts, so [`compatible`]
//! compares the family between two host builds in both directions. One side of each rule of LOOP-RULES is the
//! zone's loop, so the deploy gate compares those families with its own build. A window ceiling above the version's
//! declared ceiling takes a new version, and a lower window ceiling keeps its version. A generation wait that no
//! longer outlasts a version's ceiling leaves that version out of the reads, and for the build's own version that
//! takes a new version at a lower ceiling.
//!
//! [`Family::SuffixBound`] identifies the build-specific limit on the suffix a tenure records above a settled cut.

use crate::failover::rollout::grade;
use crate::failover::{
    assignment, detect, loss, planned, record, records, report, single_reach, standbys, takeover,
};
use crate::storage::AttachShape;

/// One persisted or exchanged format that a build of the fleet reads from another build (FLEET-READ).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    /// The shard record in the store. A build whose reads hold version 8, 9 or 10 stores a record that stands in one of
    /// them in the version it read, mark for mark, whether its writes hold that version or not: its writes name the
    /// versions that it can bring into a store (`keeps` of the gate).
    ShardRecord,
    /// The volume record in the store.
    VolumeRecord,
    /// A coverage page in the store.
    CoveragePage,
    /// The zone's standby census in the store.
    Census,
    /// A volume replacement receipt in the store.
    Receipt,
    /// The host-local record of one attachment.
    HostRecord,
    /// The activation record on a cache volume.
    Activation,
    /// The header of a cached record on a cache volume.
    RecordHeader,
    /// A recovery metadata block on a cache volume.
    RecoveryBlock,
    /// A checkpoint unit of a slot on a cache volume.
    CheckpointUnit,
    /// The store client's watermark log on the host and the log's staged file beside it.
    Watermark,
    /// The signed attachment assignment.
    Assignment,
    /// The client protocol's frame.
    Frame,
    /// The clock contract version of the portable deadlines a cache volume's roots carry.
    ClockContract,
    /// The device mappings file the bind step writes on the host.
    Mappings,
    /// The link between an owner process and its host's agent.
    Link,
    /// The sealed host report.
    Report,
    /// The sealed planned request the deploy phase sends an owner host.
    Request,
    /// The detector's heartbeat between hosts.
    Heartbeat,
    /// The detector's probe codec.
    Probe,
    /// The binary era of the attachment events a volume record holds. A build writes its own era and reads every era
    /// from its floor up, so a later era is compatible and a raised floor is a format change.
    AttachmentEra,
    /// The marks a takeover requires on the volume record; the zone loop's fence steps write them (LOOP-RULES).
    TakeoverFence,
    /// The demands of the deploy gate's grade on a restarted host's report entry (LOOP-RULES).
    WaveGrade,
    /// The window ceiling of a single-reach owner and the generation wait of its successor (HOST-RULES).
    GenerationWait,
    /// The run form of a suffix log, which bounds the blocks one write command of the log carries.
    SuffixRun,
    /// The limit on the suffix a tenure records above a settled cut. A warm start charges replay of that suffix
    /// (HOST-RULES).
    SuffixBound,
}

const CHECKPOINT_READS: (u32, u32) = (
    crate::storage::CHECKPOINT_LEAST_READ_FORM,
    crate::storage::CHECKPOINT_MARKED_VERSION,
);
const CHECKPOINT_WRITES: u32 = crate::storage::CHECKPOINT_WRITTEN_VERSION;
const CHECKPOINT_KEPT: u32 = {
    let kept = crate::storage::CHECKPOINT_KEPT_VERSION;
    if kept > CHECKPOINT_WRITES {
        kept
    } else {
        CHECKPOINT_WRITES
    }
};
const SHARED_PAGE_HEADER: u32 = 4;
const SHARED_PAGE_UNIT: u32 = 4;
const SHARED_PAGE_RECORD: u32 = 5;
const SHARED_PAGE_READ: bool = true;
const SHARED_PAGE_WRITTEN: bool = AttachShape::SHARES_TAILS;

const MOVED_PAGE_RECORD: u32 = 6;
const MOVED_PAGE_READ: bool = true;
const MOVED_PAGE_WRITTEN: bool = false;

const SHORT_REMOVAL_RECORD: u32 = 7;
const SHORT_REMOVAL_READ: bool = true;
const SHORT_REMOVAL_WRITTEN: bool = AttachShape::SHORTENS_REMOVALS;

/// The version of a journal block that holds runs of packed records.
const RUN_RECORD: u32 = 8;
/// The version of the suffix bound of a log whose blocks hold runs.
const RUN_BOUND: u32 = 3;
const RUN_READ: bool = true;
const RUN_WRITTEN: bool = false;

const _: () = assert!(
    SHARED_PAGE_READ || !SHARED_PAGE_WRITTEN,
    "a build that writes the forms of a shared page declares that it starts over a volume that holds them"
);
const _: () = assert!(
    SHARED_PAGE_HEADER == crate::storage::RECORD_HEADER_VERSION + 1
        && SHARED_PAGE_UNIT == crate::storage::CHECKPOINT_MARKED_VERSION + 1
        && SHARED_PAGE_RECORD == AttachShape::RUN_FORMS_READ.1 + 1,
    "each version of a shared page is the next one of its family, so a read range that reaches it has no gap"
);
const _: () = assert!(
    MOVED_PAGE_READ || !MOVED_PAGE_WRITTEN,
    "a build that writes a MOVE declares that it starts over a volume that holds one"
);
const _: () = assert!(
    MOVED_PAGE_RECORD == SHARED_PAGE_RECORD + 1
        && (SHARED_PAGE_READ || !MOVED_PAGE_READ)
        && (SHARED_PAGE_WRITTEN || !MOVED_PAGE_WRITTEN),
    "a MOVE's version follows that of the records with a place, so a range that reaches it holds theirs"
);
const _: () = assert!(
    SHORT_REMOVAL_READ || !SHORT_REMOVAL_WRITTEN,
    "a build that writes a short removal declares that it starts over a volume that holds one"
);
const _: () = assert!(
    SHORT_REMOVAL_RECORD == MOVED_PAGE_RECORD + 1 && (MOVED_PAGE_READ || !SHORT_REMOVAL_READ),
    "a short removal's version follows that of a MOVE, so a range that reaches it holds every version below it"
);
const _: () = assert!(
    RUN_READ || !RUN_WRITTEN,
    "a build that writes runs declares that it starts over a volume that holds them"
);
const _: () = assert!(
    RUN_RECORD == SHORT_REMOVAL_RECORD + 1 && (SHORT_REMOVAL_READ || !RUN_READ),
    "a run's version follows that of a short removal, so a range that reaches it holds every version below it"
);
const _: () = assert!(
    crate::storage::CHECKPOINT_WRITTEN_FORM != 1 || CHECKPOINT_WRITES.saturating_sub(1) != 0,
    "a build that writes checkpoint form 1 declares a family version above the reads of a build that loads it within the row charge"
);

impl Family {
    pub const COUNT: usize = 26;

    /// Every family, in declaration order.
    pub const ALL: [Self; Self::COUNT] = [
        Self::ShardRecord,
        Self::VolumeRecord,
        Self::CoveragePage,
        Self::Census,
        Self::Receipt,
        Self::HostRecord,
        Self::Activation,
        Self::RecordHeader,
        Self::RecoveryBlock,
        Self::CheckpointUnit,
        Self::Watermark,
        Self::Assignment,
        Self::Frame,
        Self::ClockContract,
        Self::Mappings,
        Self::Link,
        Self::Report,
        Self::Request,
        Self::Heartbeat,
        Self::Probe,
        Self::AttachmentEra,
        Self::TakeoverFence,
        Self::WaveGrade,
        Self::GenerationWait,
        Self::SuffixRun,
        Self::SuffixBound,
    ];

    /// Whether the family numbers a rule between the zone's loop and a host (LOOP-RULES).
    pub const fn loop_rule(self) -> bool {
        matches!(self, Self::TakeoverFence | Self::WaveGrade)
    }
}

impl Family {
    /// The family's place in [`Family::ALL`] and in a [`FormatSet`]. The exhaustive match binds one of
    /// [`Family::COUNT`] positions per variant, so a new family compiles only with a new position.
    pub const fn position(self) -> usize {
        let [
            shard_record,
            volume_record,
            coverage_page,
            census,
            receipt,
            host_record,
            activation,
            record_header,
            recovery_block,
            checkpoint_unit,
            watermark,
            assignment,
            frame,
            clock_contract,
            mappings,
            link,
            report,
            request,
            heartbeat,
            probe,
            attachment_era,
            takeover_fence,
            wave_grade,
            generation_wait,
            suffix_run,
            suffix_bound,
        ] = report::status::positions::<{ Self::COUNT }>();
        match self {
            Self::ShardRecord => shard_record,
            Self::VolumeRecord => volume_record,
            Self::CoveragePage => coverage_page,
            Self::Census => census,
            Self::Receipt => receipt,
            Self::HostRecord => host_record,
            Self::Activation => activation,
            Self::RecordHeader => record_header,
            Self::RecoveryBlock => recovery_block,
            Self::CheckpointUnit => checkpoint_unit,
            Self::Watermark => watermark,
            Self::Assignment => assignment,
            Self::Frame => frame,
            Self::ClockContract => clock_contract,
            Self::Mappings => mappings,
            Self::Link => link,
            Self::Report => report,
            Self::Request => request,
            Self::Heartbeat => heartbeat,
            Self::Probe => probe,
            Self::AttachmentEra => attachment_era,
            Self::TakeoverFence => takeover_fence,
            Self::WaveGrade => wave_grade,
            Self::GenerationWait => generation_wait,
            Self::SuffixRun => suffix_run,
            Self::SuffixBound => suffix_bound,
        }
    }
}

const _: () = {
    let mut at = 0;
    while at < Family::COUNT {
        assert!(Family::ALL[at].position() == at);
        at += 1;
    }
};

/// The versions one build declares it reads and writes for one family, each an inclusive range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Versions {
    pub reads: (u32, u32),
    pub writes: (u32, u32),
}

impl Versions {
    pub const fn one(version: u32) -> Self {
        Self::both(version, version)
    }

    pub const fn both(low: u32, high: u32) -> Self {
        Self {
            reads: (low, high),
            writes: (low, high),
        }
    }

    fn ranged((low, high): (u16, u16), written: u16) -> Self {
        let written = u32::from(written);
        Self {
            reads: (u32::from(low), u32::from(high)),
            writes: (written, written),
        }
    }

    fn reads_all(&self, writer: &Self) -> bool {
        self.reads.0 <= writer.writes.0 && writer.writes.1 <= self.reads.1
    }
}

/// One build's [`Versions`] per [`Family`], in [`Family::ALL`] order. Every range runs low to high and each family's
/// writes lie inside its own reads, so [`compatible`] admits the set beside itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatSet([Versions; Family::COUNT]);

/// The first family whose ranges [`compatible`] or [`FormatSet::new`] refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatRefusal {
    /// A range of the family runs high to low, or the family's writes hold a version outside its own reads.
    Range(Family),
    /// The target writes a version outside the present build's read range.
    PresentReads(Family),
    /// The present build writes a version outside the target's read range.
    TargetReads(Family),
}

impl FormatSet {
    /// `rows` holds one row per family in [`Family::ALL`] order. `new` admits a row when its writes run low to high
    /// and its reads hold every version it writes; the reads then run low to high as well. The gate compares a
    /// release's target with the set of each build a host reports, the target's own once a restarted host reports
    /// it, and an admitted set passes that comparison with itself.
    ///
    /// # Errors
    ///
    /// [`FormatRefusal::Range`] for the first family whose writes run high to low or hold a version outside its
    /// reads.
    pub fn new(rows: [Versions; Family::COUNT]) -> Result<Self, FormatRefusal> {
        for (family, row) in Family::ALL.into_iter().zip(&rows) {
            if row.writes.0 > row.writes.1 || !row.reads_all(row) {
                return Err(FormatRefusal::Range(family));
            }
        }
        Ok(Self(rows))
    }

    /// This build's set, read from its codecs' version constants and, for the attachment era, from the era this build
    /// writes and the floor its decoder accepts. `FormatSet::current()` advertises `VolumeRecord` read formats 2
    /// through 5 and write formats 2 through `records::LIMITS_VERSION`.
    /// [`compatible`] reads these ranges and no stored record, so it refuses a build that reads volume formats 2 and
    /// 3 only while the other build of the comparison declares writes of format 4. A stored volume record keeps the
    /// shard it names under every later build, and a build that reads formats 2 and 3 refuses that record at its
    /// length check, whichever builds a later comparison holds. Every row passes the rule of [`FormatSet::new`]:
    /// Each family reads every version it writes. The recovery block's reads and writes are one range. The watermark
    /// log reads a version below its write range: this build writes format 3 and reads formats 2 to 3, so
    /// [`compatible`] admits it beside a build that reads both and writes format 2, and refuses it, in both
    /// directions, beside a build that reads and writes format 2 alone.
    ///
    /// The receipt's write range names the formats this build may introduce.
    ///
    /// The coverage page's row reads formats 1 and 2 and writes format 2, the format that places a key's page by a
    /// hash of the whole key. The two formats hold one layout, so only the version tells them apart, and
    /// [`compatible`] refuses this build beside a build that reads format 1 alone, in both directions. The read
    /// of format 1 is narrower than the row states: a tenure takes a format-1 page of a one-page shard and an
    /// empty unsaturated one, and refuses the shard for any other (PLACEMENT in `storage::cache::coverage`), so
    /// the row admits a writer of format 1 whose pages on a shard of two or more pages this build would refuse.
    pub fn current() -> Self {
        let version = u32::from;
        Self(Family::ALL.map(|family| match family {
            Family::ShardRecord => Versions {
                reads: (
                    version(records::SHARD_VERSION),
                    version(records::SHARD_KEPT_MAX),
                ),
                writes: (
                    version(records::SHARD_VERSION),
                    version(records::SHARD_CREATE_MAX.max(records::SHARD_SUCCESSOR_MAX)),
                ),
            },
            Family::VolumeRecord => Versions {
                reads: (
                    version(records::VOLUME_VERSION),
                    version(records::LIMITS_VERSION),
                ),
                writes: (
                    version(records::VOLUME_VERSION),
                    version(records::LIMITS_VERSION),
                ),
            },
            Family::CoveragePage => Versions {
                reads: (
                    version(records::PREFIX_PAGE_VERSION),
                    version(records::PAGE_VERSION),
                ),
                writes: (
                    version(records::PAGE_VERSION),
                    version(records::PAGE_VERSION),
                ),
            },
            Family::Census => Versions::one(version(standbys::CENSUS_VERSION)),
            Family::Receipt => Versions {
                reads: (
                    version(loss::RECEIPT_VERSION),
                    version(loss::RECEIPT_CAUSE_VERSION),
                ),
                writes: (
                    version(loss::RECEIPT_VERSION),
                    version(loss::write_max([
                        loss::RECEIPT_WRITE_MAX,
                        loss::RECEIPT_JUDGED_WRITE_MAX,
                        loss::RECEIPT_CAUSE_WRITE_MAX,
                    ])),
                ),
            },
            Family::HostRecord => Versions::one(record::VERSION),
            Family::Activation => Versions::one(version(crate::storage::activation::VERSION)),
            Family::RecordHeader => Versions::one(crate::storage::RECORD_HEADER_VERSION),
            Family::RecoveryBlock => {
                let atomic = version(crate::storage::RECOVERY_BLOCK_VERSION);
                let sealed = version(crate::storage::RECOVERY_SEALED_VERSION);
                Versions::both(atomic, sealed)
            }
            Family::CheckpointUnit => Versions {
                reads: CHECKPOINT_READS,
                writes: (CHECKPOINT_WRITES, CHECKPOINT_KEPT),
            },
            Family::Watermark => Versions::ranged(
                crate::storage::store::WATERMARK_READS,
                crate::storage::store::WATERMARK_FORMAT,
            ),
            Family::Assignment => Versions::one(assignment::VERSION),
            Family::Frame => Versions::one(version(crate::net::VERSION)),
            Family::ClockContract => {
                Versions::one(u32::from(crate::storage::portable::CONTRACT_VERSION))
            }
            Family::Mappings => Versions {
                reads: crate::bind::MAPPINGS_READS,
                writes: (crate::bind::MAPPINGS_VERSION, crate::bind::MAPPINGS_VERSION),
            },
            Family::Link => Versions::ranged(crate::host::link::READS, crate::host::link::VERSION),
            Family::Report => Versions::ranged(report::READS, report::SCHEMA),
            Family::Request => Versions::one(version(planned::SCHEMA)),
            Family::Heartbeat => Versions::one(version(detect::beat::VERSION)),
            Family::Probe => Versions::one(version(detect::probe::VERSION)),
            Family::AttachmentEra => Versions {
                reads: (records::MIN_ERA, u32::MAX),
                writes: (records::ERA, records::ERA),
            },
            Family::TakeoverFence => Versions {
                reads: (takeover::FENCE, u32::MAX),
                writes: (takeover::FENCE, takeover::FENCE),
            },
            Family::WaveGrade => Versions {
                reads: (grade::VERSION, u32::MAX),
                writes: (grade::VERSION, grade::VERSION),
            },
            Family::GenerationWait => Versions {
                reads: single_reach::WAIT_COVERS,
                writes: (single_reach::WAIT_VERSION, single_reach::WAIT_VERSION),
            },
            Family::SuffixRun => Versions {
                reads: AttachShape::RUN_FORMS_READ,
                writes: (AttachShape::RUN_FORM_WRITTEN, AttachShape::RUN_FORM_LONG),
            },
            Family::SuffixBound => Versions {
                reads: crate::storage::SUFFIX_BOUNDS_CHARGED,
                writes: (
                    crate::storage::SUFFIX_BOUND_VERSION,
                    crate::storage::SUFFIX_BOUND_VERSION,
                ),
            },
        }))
        .sharing(SHARED_PAGE_READ, SHARED_PAGE_WRITTEN)
        .moving(MOVED_PAGE_READ, MOVED_PAGE_WRITTEN)
        .shortening(SHORT_REMOVAL_READ, SHORT_REMOVAL_WRITTEN)
        .packing(RUN_READ, RUN_WRITTEN)
    }

    pub(super) fn sharing(mut self, read: bool, written: bool) -> Self {
        for (family, version) in [
            (Family::RecordHeader, SHARED_PAGE_HEADER),
            (Family::CheckpointUnit, SHARED_PAGE_UNIT),
            (Family::SuffixRun, SHARED_PAGE_RECORD),
        ] {
            let row = &mut self.0[family.position()];
            if read {
                row.reads.1 = version;
            }
            if written {
                row.writes.1 = version;
            }
        }
        self
    }

    pub(super) fn moving(mut self, read: bool, written: bool) -> Self {
        let run = &mut self.0[Family::SuffixRun.position()];
        if read {
            run.reads.1 = MOVED_PAGE_RECORD;
        }
        if written {
            run.writes.1 = MOVED_PAGE_RECORD;
        }
        self
    }

    pub(super) fn shortening(mut self, read: bool, written: bool) -> Self {
        let run = &mut self.0[Family::SuffixRun.position()];
        if read {
            run.reads.1 = SHORT_REMOVAL_RECORD;
        }
        if written {
            run.writes.1 = SHORT_REMOVAL_RECORD;
        }
        self
    }

    /// Whether a build of this set takes a suffix that a shard record marks: it reads the runs of its blocks, and its
    /// warm start charges what such a suffix can hold.
    pub(super) fn takes_runs(&self) -> bool {
        let holds = |family, version| {
            let (low, high) = self.versions(family).reads;
            (low..=high).contains(&version)
        };
        holds(Family::SuffixRun, RUN_RECORD) && holds(Family::SuffixBound, RUN_BOUND)
    }

    pub(super) fn packing(mut self, read: bool, written: bool) -> Self {
        let run = &mut self.0[Family::SuffixRun.position()];
        if read {
            run.reads.1 = RUN_RECORD;
        }
        if written {
            run.writes.1 = RUN_RECORD;
        }
        self
    }

    pub fn versions(&self, family: Family) -> Versions {
        self.0[family.position()]
    }

    pub fn reads(&self, writer: &Self, family: Family) -> bool {
        self.versions(family).reads_all(&writer.versions(family))
    }
}

/// For [`Family::Link`], `target` must read every version `present` writes when `rollback` is false; `present`
/// must read every version `target` writes when `rollback` is true. [`compatible`] skips the families of
/// LOOP-RULES. For every other family, each build must read every version the other writes.
///
/// # Errors
///
/// [`compatible`] reports the first incompatible family in [`Family::ALL`] order. The refusal identifies which
/// build cannot read a version the other writes.
pub fn compatible(
    present: &FormatSet,
    target: &FormatSet,
    rollback: bool,
) -> Result<(), FormatRefusal> {
    for family in Family::ALL.into_iter().filter(|family| !family.loop_rule()) {
        #[cfg(test)]
        if super::tests::planted(super::tests::Plant::HostRowOut(family)) {
            continue;
        }
        let (old, new) = (present.versions(family), target.versions(family));
        let (reads, read) = (old.reads_all(&new), new.reads_all(&old));
        let ordered = family == Family::Link && if rollback { reads } else { read };
        if !reads && !ordered {
            return Err(FormatRefusal::PresentReads(family));
        }
        if !read && !ordered {
            return Err(FormatRefusal::TargetReads(family));
        }
    }
    Ok(())
}
