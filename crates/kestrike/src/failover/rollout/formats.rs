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

use crate::failover::{assignment, detect, loss, planned, record, records, report, standbys};

/// One persisted or exchanged format that a build of the fleet reads from another build (FLEET-READ).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    /// The shard record in the store.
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
}

const CHECKPOINT_READS: (u32, u32) = (
    crate::storage::CHECKPOINT_LEAST_READ_FORM,
    crate::storage::CHECKPOINT_READ_FORM,
);
const CHECKPOINT_WRITES: u32 = crate::storage::CHECKPOINT_WRITTEN_FORM;
const _: () = assert!(
    crate::storage::CHECKPOINT_WRITTEN_FORM != 1 || CHECKPOINT_WRITES.saturating_sub(1) != 0,
    "a build that writes checkpoint form 1 declares a family version above the reads of a build that loads it within the row charge"
);

impl Family {
    pub const COUNT: usize = 21;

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
    ];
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

/// The versions one build reads and writes for one family, each an inclusive range.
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
    /// writes and the floor its decoder accepts. The volume record's write range holds every version this build's
    /// writers give a record: it runs to format 4, which a writer gives every record that names a shard.
    /// [`compatible`] reads these ranges and no stored record, so it refuses a build that reads volume formats 2 and
    /// 3 only while the other build of the comparison declares writes of format 4. A stored volume record keeps the
    /// shard it names under every later build, and a build that reads formats 2 and 3 refuses that record at its
    /// length check, whichever builds a later comparison holds. Every row passes the rule of [`FormatSet::new`]:
    /// Each family reads every version it writes. The recovery block and the checkpoint unit also read a version above
    /// their write ranges, and so does the watermark log: this build writes format 2 and reads formats 2 to 3, so
    /// [`compatible`] admits it beside a build that reads and writes format 2 alone and beside one that reads both and
    /// writes format 3.
    ///
    /// The shard record's write range holds every version this build's writers give a record. A create introduces
    /// formats 2 and 3 alone (CREATE-WITHIN-WRITES in `records`). A successor write keeps format 4 on a stored
    /// single-reach record, as the owner's bound bump does (`records::SHARD_SUCCESSOR_MAX`), so the range runs
    /// to format 4. [`compatible`] compares the builds' declared ranges, so it refuses a build that reads
    /// shard formats 2 and 3 only beside this one, in both directions, whatever the store holds.
    /// This build declares shard formats 2 through 7 readable.
    pub fn current() -> Self {
        let version = u32::from;
        Self(Family::ALL.map(|family| match family {
            Family::ShardRecord => Versions {
                reads: (
                    version(records::SHARD_VERSION),
                    version(records::WIDE_SINGLE_REACH_VERSION),
                ),
                writes: (
                    version(records::SHARD_VERSION),
                    version(records::SHARD_CREATE_MAX.max(records::SHARD_SUCCESSOR_MAX)),
                ),
            },
            Family::VolumeRecord => Versions::both(
                version(records::VOLUME_VERSION),
                version(records::STAMP_VERSION),
            ),
            Family::CoveragePage => Versions::one(version(records::PAGE_VERSION)),
            Family::Census => Versions::one(version(standbys::CENSUS_VERSION)),
            Family::Receipt => Versions {
                reads: (
                    version(loss::RECEIPT_VERSION),
                    version(loss::RECEIPT_FENCE_VERSION),
                ),
                writes: (
                    version(loss::RECEIPT_VERSION),
                    version(loss::RECEIPT_WRITE_MAX),
                ),
            },
            Family::HostRecord => Versions::one(record::VERSION),
            Family::Activation => Versions::one(version(crate::storage::activation::VERSION)),
            Family::RecordHeader => Versions::one(crate::storage::RECORD_HEADER_VERSION),
            Family::RecoveryBlock => {
                let atomic = version(crate::storage::RECOVERY_BLOCK_VERSION);
                let sealed = version(crate::storage::RECOVERY_SEALED_VERSION);
                let written = if cfg!(feature = "measure") {
                    sealed
                } else {
                    atomic
                };
                Versions {
                    reads: (atomic, sealed),
                    writes: (atomic, written),
                }
            }
            Family::CheckpointUnit => Versions {
                reads: CHECKPOINT_READS,
                writes: (CHECKPOINT_WRITES, CHECKPOINT_WRITES),
            },
            Family::Watermark => {
                let (low, high) = crate::storage::store::WATERMARK_READS;
                let written = version(crate::storage::store::WATERMARK_FORMAT);
                Versions {
                    reads: (version(low), version(high)),
                    writes: (written, written),
                }
            }
            Family::Assignment => Versions::one(assignment::VERSION),
            Family::Frame => Versions::one(version(crate::net::VERSION)),
            Family::ClockContract => {
                Versions::one(u32::from(crate::storage::portable::CONTRACT_VERSION))
            }
            Family::Mappings => Versions::one(crate::bind::MAPPINGS_VERSION),
            Family::Link => {
                let (low, high) = crate::host::link::READS;
                let written = version(crate::host::link::VERSION);
                Versions {
                    reads: (version(low), version(high)),
                    writes: (written, written),
                }
            }
            Family::Report => {
                let (low, high) = report::READS;
                let written = version(report::SCHEMA);
                Versions {
                    reads: (version(low), version(high)),
                    writes: (written, written),
                }
            }
            Family::Request => Versions::one(version(planned::SCHEMA)),
            Family::Heartbeat => Versions::one(version(detect::beat::VERSION)),
            Family::Probe => Versions::one(version(detect::probe::VERSION)),
            Family::AttachmentEra => Versions {
                reads: (records::MIN_ERA, u32::MAX),
                writes: (records::ERA, records::ERA),
            },
        }))
    }

    pub fn versions(&self, family: Family) -> Versions {
        self.0[family.position()]
    }

    pub fn reads(&self, writer: &Self, family: Family) -> bool {
        self.versions(family).reads_all(&writer.versions(family))
    }
}

/// Whether the builds of `present` and `target` each read every version the other writes. For [`Family::Link`]
/// the check passes when one of the two builds reads every version the other writes.
///
/// # Errors
///
/// [`compatible`] reports the first incompatible family in [`Family::ALL`] order. The refusal identifies which
/// build cannot read a version the other writes. A refusal that names [`Family::Link`] states that neither build
/// reads the other's link version. When link compatibility holds in only one direction, the wave relies on restart
/// order on each host: the agent restarts before the first owner process during rollout and after the last owner
/// process during rollback.
pub fn compatible(present: &FormatSet, target: &FormatSet) -> Result<(), FormatRefusal> {
    for family in Family::ALL {
        let (old, new) = (present.versions(family), target.versions(family));
        let (reads, read) = (old.reads_all(&new), new.reads_all(&old));
        let newest = family == Family::Link && (reads || read);
        if !reads && !newest {
            return Err(FormatRefusal::PresentReads(family));
        }
        if !read && !newest {
            return Err(FormatRefusal::TargetReads(family));
        }
    }
    Ok(())
}
