//! The host report: one authenticated, bounded value per period carrying what a host observes about each volume it
//! holds, its headroom and the build it runs, for the reconciler and the monitors. The report is an observation:
//! every recovery and serving decision rests on the store records and the device.
//!
//! The body uses big-endian values at fixed offsets behind a 4-byte magic and a 2-byte schema
//! version, a decoder that accepts exactly the encodings its encoder produces, and errors that name the first
//! failed check. A 48-byte header (`HRPT`, schema, writer host, boot nonce, sequence, seal time, entry count,
//! second-owner count) precedes the host part, one [`ENTRY_LEN`]-byte entry per volume in [`VolumeEntry::encode`]'s
//! format, one part per [`SecondOwner`] and a 32-byte tag.
//!
//! [`SCHEMA`] fixes the layout, the label tables, the unavailable encodings, the decoder's field rules and the
//! units, rate windows and counter reset points below. A production build's first sealed report freezes them. After
//! that, a change to any of them, an appended label included, uses a new schema. The
//! operator contract, `failover/report/contract.json`, pins the layout, each field's unit and reset identity, the
//! label tables, the unavailable encodings, the field set of [`SCHEMA`] and sealed fixtures:
//!
//! - `sealed_at_us` is the writer's wall-clock reading in microseconds since the Unix epoch at the seal, or the
//!   boot's previous stamp when the clock has stepped back below it, so a boot's stamps rise with its sequence. It
//!   is best-effort wall time: a consumer uses it to estimate a report's staleness, and a stepped clock skews it.
//!   The stamp also orders a host's boots at a [`Reader`]: when the reader keeps [`BOOTS`] boots of the host, a new
//!   boot's reports drop until its clock passes the lowest kept stamp, so a backward step can delay the next boot.
//!   The writer paces its period on a separate elapsed clock. Every other time is a duration in microseconds that
//!   the producer computes when it builds the entry or samples the host; sealing refreshes no value.
//! - `ram` is bytes in use, `MemTotal - MemAvailable`, of `MemTotal`. `cpu_load` is the one-minute load average in
//!   hundredths, of 100 per online CPU, saturating at the limit, so `used == limit` reads a load at or above the
//!   online CPU count; the load average counts runnable tasks and tasks in uninterruptible I/O wait, so a storage
//!   stall raises it with no CPU in use. `iops` is operations per second and `bandwidth` bytes per second, each
//!   averaged over the interval since the same writer boot's previous seal and summed over the host's owners, of
//!   the provisioned rate; each is unavailable in a boot's first report and when the owner set changed between the
//!   two seals, an owner's count fell, or at either seal an owner's reading is missing, failed or no newer than the
//!   reading at the seal before it. The producer measures that interval on the writer's elapsed clock.
//!   `attachments` (spares counted), `workers` and `recovery` count slots.
//! - Each pressure gauge counts the entries of one bounded resource in use, of its bound, when the producer builds
//!   the entry: `frontier` the delta blocks the last accepted shard record's replay still requires, of the own
//!   volume's delta region and saturating at it, `ancestry` the retained ancestry suffixes of that record, `quarantine` the checkpoint
//!   slots a tenure's possibly-named set holds quarantined or names for an unsettled Publish, of its layout's slots,
//!   and `full` how many of the ancestry, the delta history and the owner's recovery I/O share stand at their bound,
//!   of those three; the share is at its bound when its current window refused a charge. The frontier and full
//!   gauges read the recorded history, and an owner whose shard record names another volume active reports them
//!   unavailable, since that record's history lies on the active volume's region.
//! - An entry's counts restart from zero with each tenure `(g, a)` of its shard, which NoEpochReuse makes unique
//!   within the shard; the recovery attempt count and the detector's nomination count restart under a new
//!   `WriterId::boot`. The contract's `resets` map names each count's reset identity, and its `reset_identities`
//!   map gives the report fields that key each identity.
//! - HELD-SHAPE: a restart that ended held at a named check reports one diagnostic entry, whose shape
//!   [`VolumeEntry::held_shape`] names: role `Owner`, phase `Held`, the exit label `held`, its recovery part, and as
//!   its tenure the `(g, 2E)` of the `(g, owner, E)` its refusal names ([`held_tenure`]), a record the restart read
//!   or the one its acknowledged bump wrote. The tenure identifies that record and can equal the tenure of the
//!   earlier session that set `E`. Every other field reads null or unavailable, so the entry starts a series of
//!   its recovery part alone. The decoder accepts an entry of phase held beside a tenure and a refused recovery
//!   part whose next step is `hold` only in one of the held shapes.
//! - WAITING-TARGET: a waiting standby's entry whose last attempt is a takeover carries the [`held_tenure`] of the
//!   takeover's target `(g, owner, E)` as its tenure ([`VolumeEntry::waiting_takeover`]). That tenure is the
//!   predecessor's, the session the takeover would preempt.
//! - `report_age_us` is the authority's Report age on its serving clock. `checkpoint_age_us` counts on the owner's
//!   turn clock from the later of two times, this owner tenure's first read of a shard record naming the checkpoint
//!   and the last turn on which its capture duty found that checkpoint current, and restarts
//!   with each tenure, so a monitor compares checkpoint identity across reports for the checkpoint's age across
//!   tenures.
//! - `own_records` is the own host ID's record count among the rows the authority inspected in the last Report it
//!   evaluated, absent when that Report gave no count. The inspected rows stop at the registrant bound, so a count
//!   above one is a lower bound, and a count of one also covers one row under a wrong key.
//! - The recovery part's times count on the owner's turn clock from the first tick of the tenure's attach, each
//!   read at the observation that recorded its milestone, and its gauges and counts are the contract's units: each
//!   holds the value when the producer builds the entry. The host part's detector fields read the detector when the
//!   producer samples it.
//! - The volume, shard, tenure and operation identity are fields. A monitor aggregates by the labels: role, state
//!   and cause.
//!
//! Invariants owned here:
//!
//! - REPORT-AUTHENTICATED: the tag is HMAC-SHA256 under the writer's [`ReportKey`] over a 16-byte domain label and
//!   the body, which the `sha256` submodule computes. [`ReportKey::derive`] computes that key from the host key
//!   under a label of its own, so a verifier holds a key that authenticates reports only. [`Reader::accept`] reads only the magic, the schema, the
//!   entry count and the writer before the tag verifies in constant time.
//! - REPORT-BOUNDED: a report holds at most [`MAX_ENTRIES`] entries, one per volume, and is at most [`MAX_LEN`]
//!   bytes. `MAX_ENTRIES` is 128, the largest instance attachment limit, so one
//!   report covers every volume a host can hold. A [`Writer`]
//!   seals at most one report per period. A [`Reader`] keeps up to [`BOOTS`] high-waters for each host its key
//!   lookup names, so its state grows with the hosts it has accepted over its lifetime. The key lookup receives the
//!   header's host before the tag verifies, and [`Reader::accept`] requires it to be a bounded local lookup that
//!   grows nothing on a miss. Each delivered report then costs the reader one key lookup and one HMAC over at most
//!   `MAX_LEN` bytes, and the transport that carries reports bounds their arrival rate.
//! - CLOSED-LABELS: every label is a byte that selects from a closed table, code 0 naming an absent or unavailable
//!   value, and the decoder refuses any other byte. A label joins a table at its end and with a new schema, so each
//!   schema of [`READS`] holds a prefix of each table (`Tables`). The decoder selects each label from the tables of
//!   its report's schema and refuses a code that a later schema added. The conversions from the owner's withdrawal
//!   and refusal causes
//!   match exhaustively over their top-level variants, so a new top-level cause compiles only with a label or an
//!   aggregation into one; the registrant, metadata, store-class and clock-class conversions match the same way.
//!   An entry names a clock class exactly beside the load cause `clock`: one code holds the cause and the class, and
//!   the encoder writes that cause with no class, and a class beside another cause or none, as the one code the
//!   decoder refuses. `Report` and `Admission` aggregate their inner causes, and the recorded-holder hold, the
//!   no-holder hold and a lapsed
//!   deferral's withdrawal read `recorded-holder`, `unheld` and `unverified` with no flip request; the decoder refuses
//!   `unverified` beside a flip request or a serving state other than `Withdrawn` or `Closed`. A hold after a deposing status keeps `conflict` or
//!   `preempt-aborted` with no flip request, which a pending STATUS-REJUDGE and a status withdrawal followed by a
//!   successor observation (`SupersededRequestsNoFlip`) also show; the entry's [`Hold`] label tells them apart. An
//!   entry carries a refusal only while the authority's read gate refused at the entry's reading: the authority's
//!   last recorded cause, which need not explain the current withdrawal, or `admission` with none recorded. The
//!   serving and load-refusal lists also form
//!   exhaustive matches, so compilation fails when one omits a variant. An exhaustive match gives each exit status
//!   its position, so a new status compiles only with a position, and a compile-time check holds each status the
//!   exit table lists at its position. The volume-state and readiness tables come from the record and readiness
//!   modules. The encoder maps a value outside its table to code 255, which the decoder refuses. Every other field
//!   encodes without loss where each count is at most the largest that its field states, so an encoding the decoder
//!   accepts then decodes to the value encoded. A count above that reads back as that largest value, or as unknown
//!   where it is the installed, the omitted or the expired count of a retention account. [`Writer::seal`] refuses
//!   with [`SealError::Field`] exactly the encodings the decoder refuses, which keeps their bytes off the wire.
//! - NO-KEY-MATERIAL: report producers withhold keys, reservation keys, host attachment identifiers and request identifiers from report consumers.
//!   [`HostState::instance`] is the one instance identifier a report carries.
//!   The writer keeps its key private in `Debug` output.
//! - NO-INVENTED-VALUES: a field the producer has no source for is [`Gauge::Unavailable`],
//!   [`Enumeration::Unavailable`], [`Watermark::Unavailable`] or `None`, and no report type implements `Default`.
//! - WRITER-SEQUENCE: a writer is a fleet host and a boot nonce, its sequence rises by one per sealed report from
//!   1, and its seal time stamps are nondecreasing. A reader drops a report at or below the highest sequence it
//!   accepted from that writer. The reader keeps up to [`BOOTS`] boots per host, each with the highest seal time it
//!   accepted from that boot. When [`BOOTS`] boots are kept, the reader accepts a report of another boot whose seal
//!   time exceeds the lowest kept seal time, and that lowest boot leaves. Every accepted report's boot is kept with
//!   its sequence, and the lowest kept seal time is nondecreasing and at or above every seal time accepted from a
//!   boot that left, so every report of that boot sealed at or before them drops, a report of it that passes
//!   carries a higher sequence than any the reader accepted, and a replay of any accepted report drops. The same
//!   rule delays a host's next boot after a backward wall-clock step: when the reader keeps [`BOOTS`] boots stamped
//!   under the earlier, higher clock, the new boot's reports drop until the clock passes the lowest of those stamps.
//! - REPORTS-CONFER-NO-AUTHORITY: this module holds no store client, device handle or serving machine. Producing an
//!   entry reads the owner through a shared borrow. No write that changes a shard's owner, generation or tenure
//!   derives from a report, and no device write does. A report may select a candidate and its headroom and veto a
//!   host-lost verdict from silence. A host is lost only on a directory retirement, or on report silence together
//!   with control-plane instance evidence (`failover::zone_loop::evidence::host_evidence`).
//!   The reconciler's standby census reservation (`failover::reconcile::Reconciler::reserve`) takes its candidate
//!   host and headroom from a report its caller accepted and bounds in age, and that reservation names no owner or
//!   standby.

use core::num::{NonZeroU64, NonZeroU128};
use std::collections::BTreeMap;
use std::path::Path;

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::entropy::{EntropyError, nonce_from, os_entropy};
use crate::failover::assignment::hmac;
use crate::failover::attachments::{INSTANCE_FIELD, InstanceId};
use crate::failover::evidence::NotSole;
use crate::failover::records::{
    self, CHECKPOINT, CodecError, Host, NamedCheckpoint, Reader as Bytes, STATES, ShardRecord,
    VOLUME, VolumeId, VolumeState, index,
};
use crate::failover::retire::{Stale, Target};
use crate::failover::serving::{self, Cause, Deposing};
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};
use crate::storage::portable::ClockReason;
use crate::storage::store::StoreError;
use crate::storage::{
    AuthorityRefusal, AuthorityReport, LoadCause, LoadRefusal, MetadataOutcome, Readiness,
};

mod headroom;
mod observed;
mod recovery;
pub use headroom::{
    DeviceCounts, DeviceSample, HeadroomInputs, attached, host_recovery_io, producer_missing,
    recovering, shown_instance,
};
pub use observed::{Observed, absent_pairs, read_defects};
pub use recovery::{Barrier, FellBack, RecoveryRefusal, RecoveryStatus};

pub const SCHEMA: u16 = 17;
pub const READS: (u16, u16) = (9, 17);
/// The most entries one report holds.
pub const MAX_ENTRIES: usize = 128;
/// One entry, in wire order: the authority part, then the recovery part.
pub const ENTRY_9: usize = AUTHORITY_LEN + RECOVERY_LEN;
pub const ENTRY_10: usize = ENTRY_9 + ENDED_EXIT;
pub const ENTRY_11: usize = ENTRY_10 + DISPUTED;
pub const ENTRY_12: usize = ENTRY_11 + OWNER_COUNTS;
pub const ENTRY_13: usize = ENTRY_12 + VOLUME_COUNTS;
pub const ENTRY_15: usize = ENTRY_13 + CONNECT + UPLOAD_COUNTS + DEVICE_COUNTS;
pub const ENTRY_16: usize = ENTRY_15 + UNANSWERED + GET_COUNTS;
pub const ENTRY_LEN: usize = match entry_len(SCHEMA) {
    Some(len) => len,
    None => panic!("the sealed schema has an entry length"),
};
const ENDED_EXIT: usize = 1 + 16 + 8 + 1;
const DISPUTED: usize = 2 * 2;
/// Two flagged 8-byte counts and one flagged 4-byte count, each flag one byte, and two one-byte counts.
const OWNER_COUNTS: usize = 2 * 9 + 5 + 2;
/// Five 4-byte counts, one gauge and one flags byte.
const VOLUME_COUNTS: usize = 5 * 4 + GAUGE + 1;
const CONNECT: usize = 9;
const UPLOAD_COUNTS: usize = 9 * 4;
const DEVICE_COUNTS: usize = 5 * 8 + 1;
const UNANSWERED: usize = 4;
const GET_COUNTS: usize = 6 * 4;
const SECOND_LEN: usize = 3 + ENTRY_16 - VOLUME;
/// Volume, shard, role, `(g, a)`, the volume-state, serving, flags, withdrawal, refusal, enumeration and watermark
/// bytes, the flagged Report age (9), the flagged own-record count (5), the flagged checkpoint, the flagged
/// checkpoint age and capture counts (3 × 9), the exit code and operation (17) and four pressure gauges.
const AUTHORITY_LEN: usize =
    VOLUME + 4 + 1 + 8 + 7 + 9 + 5 + (1 + CHECKPOINT) + 3 * 9 + (1 + 16) + 4 * GAUGE;
/// Twelve label bytes, the second flags byte, the flagged attempt count (5) and age (9), five flagged recovery
/// times, the retention account, the suffix backlog gauge and flagged lag, the recovery I/O gauge and flagged
/// saturated windows, the attach gauge, four flagged store outcome counts, the two coverage gauges, the
/// invalidation gauge and the flagged read-defect, served and absent-pair counts.
const RECOVERY_LEN: usize =
    12 + 1 + 5 + 9 + 5 * 9 + RETENTION + 2 * (GAUGE + 9) + GAUGE + 4 * 9 + 3 * GAUGE + 3 * 9;
const DISPUTED_MOST: u16 = u16::MAX - 1;
const ERRORS_MOST: u8 = u8::MAX - 1;

pub fn command_errors(count: u64) -> u8 {
    u8::try_from(count).map_or(ERRORS_MOST, |count| count.min(ERRORS_MOST))
}
const EXPIRED_MOST: u64 = u32::MAX as u64 - 1;
/// [`COUNT_MOST`] represents a volume count of at least `u32::MAX - 1`.
pub const COUNT_MOST: u32 = u32::MAX - 1;

pub fn wide_count(count: u64) -> u32 {
    u32::try_from(count).map_or(COUNT_MOST, |count| count.min(COUNT_MOST))
}
/// A flag byte, the first-damage label, three 8-byte entry and unit counts, four 4-byte unit and suffix counts and
/// four 8-byte suffix and slot counts.
const RETENTION: usize = 2 + 3 * 8 + 4 * 4 + 4 * 8;
/// Magic (4), schema (2), writer host (8), boot (16), sequence (8), seal time (8), entry count (1), second-owner count (1).
const HEADER_LEN: usize = 48;
/// The era (4), the flagged digest (33), seven headroom gauges, the health label, the detector's peer gauge and
/// two flagged values, the producer gauge, the host recovery I/O gauge and the writer's instance field.
const HOST_10: usize = 4 + 33 + 7 * GAUGE + 1 + GAUGE + 2 * 9 + 2 * GAUGE + INSTANCE_FIELD + 1 + 9;
const HOST_11: usize = HOST_10 + 9;
const HOST_12: usize = HOST_11 + 9;
const HOST_LEN: usize = HOST_12 + 9;
const HOST_17: usize = HOST_LEN + GAUGE;
pub(crate) const TAG_LEN: usize = 32;
/// A flag byte, `used` (8) and `limit` (8).
const GAUGE: usize = 17;
pub const MAX_LEN: usize = match report_len(MAX_ENTRIES, READS.1) {
    Some(len) => len,
    None => panic!("the newest schema read has a report length"),
};
/// The boots per host a [`Reader`] keeps a high-water for.
pub const BOOTS: usize = 4;
const MAGIC: &[u8; 4] = b"HRPT";
const DOMAIN: &[u8; 16] = b"ebs-host-report1";
const KEY_DOMAIN: &[u8] = b"ebs-host-report-key";

const fn report_len(entries: usize, schema: u16) -> Option<usize> {
    match (host_len(schema), entry_len(schema)) {
        (Some(host), Some(entry)) => Some(HEADER_LEN + host + entries * entry + TAG_LEN),
        _ => None,
    }
}

const fn entry_len(schema: u16) -> Option<usize> {
    match schema {
        9 => Some(ENTRY_9),
        10 => Some(ENTRY_10),
        11 => Some(ENTRY_11),
        12 => Some(ENTRY_12),
        13 | 14 => Some(ENTRY_13),
        15 => Some(ENTRY_15),
        16 | 17 => Some(ENTRY_16),
        _ => None,
    }
}

const fn host_len(schema: u16) -> Option<usize> {
    match schema {
        9 | 10 => Some(HOST_10),
        11 => Some(HOST_11),
        12..=14 => Some(HOST_12),
        15 | 16 => Some(HOST_LEN),
        17 => Some(HOST_17),
        _ => None,
    }
}

const fn formed(len: usize) -> bool {
    matches!(entry_len(entry_schema(len)), Some(held) if held == len)
}

/// The newest schema whose entry is `len` bytes. Schemas 13 and 14 share a length and differ in a label table;
/// schemas 16 and 17 share a length and every label table.
const fn entry_schema(len: usize) -> u16 {
    match len {
        ENTRY_9 => 9,
        ENTRY_10 => 10,
        ENTRY_11 => 11,
        ENTRY_12 => 12,
        ENTRY_13 => 14,
        ENTRY_15 => 15,
        _ => 17,
    }
}

const _: () = {
    let mut schema = READS.0;
    while schema <= READS.1 {
        assert!(report_len(0, schema).is_some());
        let newest = match entry_len(schema) {
            Some(len) => {
                let newest = entry_schema(len);
                schema <= newest && matches!(entry_len(newest), Some(shared) if shared == len)
            }
            None => false,
        };
        assert!(
            newest,
            "an entry's bytes carry no schema: a report's reader and a status's reader select the label tables \
             by the schema their message names, and a caller that names a length alone reads the newest schema \
             of that length"
        );
        schema += 1;
    }
    assert!(
        tables(SCHEMA).equals(tables(entry_schema(ENTRY_LEN))),
        "`VolumeEntry::encode` and `VolumeEntry::decode` read the tables of the newest schema of the written \
         entry's length, which are the tables of the schema this build writes"
    );
    assert!(
        tables(16).equals(tables(17)),
        "schemas 16 and 17 share an entry's length and every label table: a status of link version 17 and a \
         second owner's part decode their entry under the tables of schema 16, and a report of schema 17 \
         decodes its entries under those of schema 17"
    );
};

const _: () = assert!(
    AUTHORITY_LEN == 189
        && ENTRY_9 == 518
        && ENTRY_10 == 544
        && ENTRY_11 == 548
        && ENTRY_12 == 573
        && ENTRY_13 == 611
        && ENTRY_15 == 697
        && ENTRY_16 == 725
        && HOST_10 == 256
        && HOST_11 == 265
        && HOST_12 == 274
        && HOST_LEN == 283
        && HOST_17 == 300
        && MAX_LEN == 93_180
        && SECOND_LEN == 706
);
const _: () = assert!(
    MAX_LEN <= 94_208
        && MAX_LEN <= crate::storage::store::ITEM_LIMIT / 4
        && MAX_ENTRIES <= u8::MAX as usize
        && READS.0 <= SCHEMA
        && SCHEMA <= READS.1
);
const _: () = assert!(
    94_208 - MAX_LEN == 1_028 && MAX_ENTRIES == 128,
    "REPORT-BOUNDED leaves 1,028 bytes at 128 entries, 8 an entry, and stands inside one quarter of the \
     store's item limit, so an entry that grows past them needs another form"
);

/// The key that authenticates one host's reports. It has no `Debug`, so no format string prints it.
#[derive(Clone, Copy)]
pub struct ReportKey(pub [u8; 32]);

impl ReportKey {
    /// The report key of `host_key` authenticates host reports in a separate HMAC domain.
    pub fn derive(host_key: &[u8; 32]) -> Self {
        Self(hmac(host_key, &[KEY_DOMAIN]))
    }
}

/// A report's writer: the fleet host and the nonzero nonce its writer drew at start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriterId {
    pub host: Host,
    pub boot: [u8; 16],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostReport {
    pub schema: u16,
    pub writer: WriterId,
    pub sequence: u64,
    /// The writer's wall-clock stamp in microseconds since the Unix epoch at the seal, or the boot's previous stamp
    /// when the wall clock fell below it, so stamps are nondecreasing within a boot.
    pub sealed_at_us: u64,
    pub host: HostState,
    pub entries: Vec<VolumeEntry>,
    pub second_owners: Vec<SecondOwner>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecondOwner {
    pub entry: u8,
    pub ranges: u8,
    pub index: u8,
    pub reading: VolumeEntry,
}

/// The host part: the build the host runs, its headroom, its heartbeat health bit, its detector census, its
/// producer health and its recovery I/O.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostState {
    pub build: BuildIdentity,
    pub headroom: Headroom,
    /// The host-wide health bit the host's heartbeat carries, `None` without a source.
    pub health: Option<Health>,
    pub detector: Detector,
    /// Assigned volumes with no fresh entry from their owner process, of the assigned volumes; a host assigned no
    /// volume reads 0 of 0.
    pub producer_missing: Members,
    /// The sum of [`RecoveryIo::peak`] bytes over the owners whose attach built a recovery I/O share, of twice the
    /// host share's bytes per interval; an owner with no share adds nothing. The limit saturates at `u64::MAX` and
    /// the sum at the limit, so `used == limit` reads a sum at or above the limit. The owners' peaks come from share
    /// windows that need not overlap. Unavailable when a share-holding owner's peak is unavailable or its owner has
    /// no fresh entry, and when the host share gives an owner no usable part: a zero interval, no owners, more than
    /// 128 owners, or bytes per owner below one delta block.
    pub recovery_io: Gauge,
    pub instance: Option<InstanceId>,
    /// The number of entries refused at this seal.
    pub entries_refused: Option<u64>,
    /// The frames the host's owner processes dropped because their version field names another wire version.
    pub other_version_frames: Option<u64>,
    pub other_version_statuses: Option<u64>,
    pub unstarted_owners: Option<u64>,
}

/// What the host's failure detector holds about its peers when the producer samples it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Detector {
    /// The peers that hold a suspicion, no ALIVE veto, no fresh declared reading and no recovery from a declared
    /// hold, which the detector's self-suspicion rule counts, of the peers it tracks; a detector tracking no peer
    /// reads 0 of 0.
    pub peers: Members,
    /// The self-suspicion dwell left at the detector's last successful tick, from that tick's repair demand, on its
    /// elapsed clock; 0 when that tick returned no repair demand.
    pub self_suspect_us: Option<u64>,
    /// Nominations the detector published since the writer's boot.
    pub nominations: Option<u64>,
    pub clock: Option<ClockTrust>,
    /// The declarations that stand at the detector, the host's own among them while it reads unhealthy, counted up
    /// to `limit`, the count at which DECLARED-BRAKE holds, so `used == limit` reads a count at or above it.
    /// Unavailable where the producer states none and in a report of a schema before 17, which has no place for it.
    pub declared: Gauge,
}

/// The binary era this build records in attachment events, [`records::ERA`], and the SHA-256 of its executable,
/// `None` when the executable could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildIdentity {
    pub era: u32,
    pub digest: Option<[u8; 32]>,
}

/// Host headroom; the module documentation states each gauge's unit and window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Headroom {
    pub ram: Gauge,
    /// The one-minute load average, counting runnable tasks and tasks in uninterruptible I/O wait, saturating at
    /// the online CPU count.
    pub cpu_load: Gauge,
    pub iops: Gauge,
    pub bandwidth: Gauge,
    /// Attachment slots, spares counted.
    pub attachments: Gauge,
    pub workers: Gauge,
    pub recovery: Gauge,
}

/// A reading of a bounded resource. The codec carries a known gauge only with `used` at most `limit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gauge {
    Unavailable,
    Known { used: u64, limit: NonZeroU64 },
}

/// A count of a population's members, of the population's size, which can be empty. The codec carries a known reading
/// only with `used` at most `limit`, so a known empty population reads 0 of 0. The status codec treats `used` and
/// `limit` as independent values in its census and pair gauges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Members {
    Unavailable,
    Known { used: u64, limit: u64 },
}

/// Defines a closed label enum and its code table, which lists every variant in code order.
macro_rules! labels {
    ($(#[$meta:meta])* $name:ident, $vis:vis $table:ident, [$($(#[$doc:meta])* $variant:ident),+ $(,)?]) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name {
            $($(#[$doc])* $variant,)+
        }

        /// Every value of the label, in code order.
        $vis const $table: &[$name] = &[$($name::$variant),+];
    };
}

labels! {
    /// The role the last accepted shard record and the last own-volume read give the host for the volume. In an
    /// owner process's entry, owner and replacement rank first and need only the shard record, and the others need
    /// an own-volume read. A waiting process's entry reads `Standby` or `Unrecorded` alone, by the rule each states.
    RecordedRole, ROLES, [
        /// The shard record names the volume active and the host its owner.
        Owner,
        /// The shard record names the volume active under another owner, and the volume record lists a registrant
        /// pair of the host. A deposed owner's pair on the same volume reads as standby until a fence drops it. The
        /// role reports enrollment: the shard record's named standby, which alone holds takeover authority, and any
        /// other enrolled host both read as standby. A waiting process's entry reads standby only on a volume whose
        /// record reads neither retired nor deleted and names no other shard than the shard record's, for an enrolled
        /// pair whose live attach binds the waiting host's instance or none.
        Standby,
        /// The shard record names the volume and host as its spare.
        Replacement,
        /// The records give the host none of the roles above. A waiting process's entry reads unrecorded wherever it
        /// does not read standby, a spare's host included.
        Unrecorded,
    ]
}

labels! {
    /// The serving machine's withdrawal cause, as a label. The recorded-holder and no-holder holds and the
    /// unverified registrant have labels of their own beside `Report`, which aggregates every other Report-triggered
    /// cause.
    Withdrawal, pub(crate) WITHDRAWALS, [
        Report, RecordedHolder, Unheld, Conflict, PreemptAborted, ForceDetach, Attachment, Modification,
        RestartCheck, ActivationRecord, Exhausted, Planned, Flipped, NewerFence, LaterTenure, Regression,
        /// LAPSE-UNVERIFIED: a lapsed deferral withdrew the tenure with no flip request, and the owner's poll
        /// judges the registrant against a later volume-record read.
        Unverified,
        HolderVolume,
        /// The serving clock detected a host suspend. A `Suspend` withdrawal requires a clear `flip` bit.
        Suspend,
    ]
}

impl Withdrawal {
    pub(crate) const fn requests_flip(self) -> bool {
        match self {
            Self::Report
            | Self::ForceDetach
            | Self::Attachment
            | Self::Modification
            | Self::RestartCheck
            | Self::Exhausted => true,
            Self::RecordedHolder
            | Self::Unheld
            | Self::Conflict
            | Self::PreemptAborted
            | Self::ActivationRecord
            | Self::Planned
            | Self::Flipped
            | Self::NewerFence
            | Self::LaterTenure
            | Self::Regression
            | Self::Unverified
            | Self::HolderVolume
            | Self::Suspend => false,
        }
    }
}

labels! {
    /// Why the authority's read gate refused when the producer built the entry, as a label: the authority's last
    /// recorded cause, or `Admission` with none recorded. An entry whose read gate admitted a read carries none.
    Refusal, REFUSALS, [
        Admission, ReportMalformed, ReportTimeout, ForeignLower, ForeignEqual, ForeignHigher,
        Conflict, PreemptAborted, OwnHostId, Clock, Boundary,
    ]
}

labels! {
    /// The attachment enumeration's result against the desired state, as `failover::attachments::check` judges a
    /// control-plane listing; `Foreign` and `Duplicate` are the results that retire a volume. Code 0 is
    /// `Unavailable`; this table has no separate absent code.
    Enumeration, ENUMERATIONS, [
        /// The producer has no enumeration result.
        Unavailable,
        /// The listing holds the own instance once, each admitted peer at most once, and no other record.
        Matches,
        /// The listing holds no record of the own instance and none outside the admitted set.
        Missing,
        /// A listed record names an instance outside the admitted set, or an instance the listing client could not
        /// read.
        Foreign,
        /// The own instance or an admitted peer is listed more than once.
        Duplicate,
        /// The control plane returned no listing.
        Unlisted,
    ]
}

labels! {
    /// The store client's watermark alarm, which keeps the first cause that withdrew the client. Code 0 is
    /// `Unavailable`; this table has no separate absent code.
    Watermark, WATERMARKS, [
        /// The producer has no watermark source.
        Unavailable,
        /// No alarm is raised.
        Clear,
        /// A read returned a version below the mark, a tracked value below the mark, or the mark's version with
        /// another value; a record whose mark is held was absent or failed to decode at or below the marked
        /// version; or a write committed at or below the held version or at a version other than the one it names.
        Regression,
        /// The log failed to record a raised watermark.
        Log,
        /// A shard record triggered [`Regression::Checkpoint`](crate::storage::store::Regression::Checkpoint).
        Checkpoint,
        /// A record named another store instance than the store's.
        Namespace,
    ]
}

labels! {
    /// The last evaluated Report's registrants, judged against the own pair and the volume record's pairs.
    Registrants, REGISTRANTS, [
        /// The own pair holds and is the only registrant.
        Sole,
        /// The own pair holds and every other registrant is a recorded pair.
        Recorded,
        Excess, Unreadable, ReservationType, DuplicateOwnRecord, ForeignHolder, ForeignRegistrant, NotHolder,
        /// Another registrant is a recorded pair that pins no live attach, or an admitted unrecorded pair under the key
        /// of a spent entry number no live attach holds, as the authority's `RegistrantJudgment::Ended` reads it.
        EndedRegistrant,
    ]
}

labels! {
    /// The serving machine's hold on the last evaluated Report.
    Hold, HOLDS, [
        /// The Report holds the tenure in no way.
        Clear,
        /// The Report shows a recorded pair of another attachment holding or nobody holding, and the tenure holds
        /// with no flip request.
        Held,
        /// A deposing status awaits its rejudge.
        Pending,
        /// A successor observation, before any flip request, superseded a status withdrawal or a rejudge a deposing
        /// status awaits, whatever the withdrawal cause; it requests no flip.
        Superseded,
    ]
}

labels! {
    /// The attach's metadata outcome, one label per top-level variant of [`MetadataOutcome`].
    Metadata, METADATA, [
        Bootstrapping, Unformatted, Open, SlotUnreadable, Unsupported, FormatMismatch, TiedRoots, StaleSession,
        Unfenced, EntropyUnavailable, MetadataFailed, Collided, Unloadable, ForeignFormat, OtherDevice,
        BlankDevice,
    ]
}

labels! {
    /// The class of the recovery clock's reason for a warm load refused with the cause `Clock`, one label per
    /// variant of [`ClockReason`].
    ClockClass, CLOCK_CLASSES, [MissingInput, WriterOrder, Contract, Other]
}

labels! {
    /// The sequence the last recovery attempt ran: a same-host restart, a takeover, a fresh first acquisition, or
    /// a restart that took the lineage arm and completed through it, or that the arm refused at its full-table check,
    /// its Register, its preempt, its Report #2 command or a Report #2 it refused as unreadable
    /// ([`NotSole::Unreadable`]). Any other refusal inside the arm, a Report #2 refused on what it shows included,
    /// reads as a same-host restart.
    /// An incarnation that refuses a single-reach record ahead of its sequence labels the attempt `Restart` or `Fresh`
    /// by its role.
    RecoveryKind, KINDS, [Restart, Takeover, Fresh, Lineage]
}

labels! {
    /// Where the last recovery attempt stands.
    RecoveryOutcome, OUTCOMES, [Running, Completed, Refused]
}

labels! {
    /// The check that refused the last recovery attempt: one label per top-level check variant of the restart, the
    /// takeover and the fresh first acquisition, a variant name the sequences share reading as one label. Three
    /// kinds of variant read another label than their name's. The restart's `Lineage` refusals read
    /// `RecordedHolder`, the hold they share with a recorded holder. The `Reach` of the restart and of the fresh first
    /// acquisition reads `Records`. The fresh first acquisition's `PageCap` reads `Fencing`, the label of the fence's
    /// refusal of the same page cap. One value of the driver check has a label of its own: a restart, a takeover
    /// or a single-reach sequence whose attach refused for the recorded size, which differs from the live one or
    /// is one the attach refuses in the record itself (`restart::Driver::GeometryMismatch`), reads
    /// `GeometryMismatch`, and every other driver value reads `Driver`.
    RecoveryCheck, CHECKS, [
        Records, Deposed, RecordedHolder, Unheld, Fresh, Volume, Exhausted, SuffixOnly, Local, Driver, Ready,
        HostId, FirstReport, NotHolding, Unobserved, Bump, Preempt, SecondReport, NotSole, Coverage, Stale,
        Restart, Predecessor, TakeOver, Unparsed, Holder, Register, SecondUnparsed, Superseded, Origin, Persist,
        EnrollWrite, EnrollRefused, Acquire, Report, Hold, Write, Read, Activation, Confirm, Named, Fencing,
        Fence, UnresolvedPage, Release, Retention, Unfenced, Window, GeometryMismatch,
    ]
}

labels! {
    /// The step after a refused recovery attempt, as the attempt's own sequence names it: a flip request, a hold
    /// with the volume retained, a same-host restart, or a stop. The owner process's exit after the refusal is a
    /// separate classification, the entry's [`Ended`] label, which parks or deposes some refusals whose sequence
    /// holds or restarts.
    RecoveryNext, NEXTS, [Flip, Hold, Restart, Stop]
}

labels! {
    /// The class of a store error, one label per variant of [`StoreError`].
    StoreClass, STORE_CLASSES, [
        Unavailable, Refused, Unknown, Absent, Codec, Successor, Flip, Stale, AttemptsExhausted, Regression,
        Withdrawn, Namespace, Log,
    ]
}

labels! {
    /// The owner process's phase.
    Phase, pub(crate) PHASES, [Starting, Recovering, Held, Standby, Serving, Withdrawn, Closing, Parked]
}

labels! {
    /// The kind of the one exit that ended the owner process's last incarnation.
    Ended, ENDINGS, [Stopped, Rerun, Held, Deposed, Retire, Refused, Retired, Fault, RoleChanged, Takeover]
}

labels! {
    /// The kind of a checkpoint slot's first damage: a unit's record header, its chunk checksum, its content, unit 0's
    /// unit count, or a unit the device could not read.
    Damage, DAMAGES, [Header, Chunk, Content, Units, Unread]
}

labels! {
    /// The host-wide health bit a heartbeat carries.
    Health, HEALTH, [Healthy, Unhealthy]
}

labels! {
    /// The detector's clock trust status at the seal.
    ClockTrust, CLOCK_TRUST, [Trusted, Untrusted]
}

/// Capture refusals and abandonments in the entry's tenure, each `None` without a counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Captures {
    pub refused: Option<u64>,
    pub abandoned: Option<u64>,
    /// Bit 6 of the flags byte encodes `entries.captures.side_list`. It stays set for the rest of the tenure after a
    /// capture pass ends abandoned at its side-list bound or ends with its side-list mark unread.
    /// A set `side_list` flag requires a positive `abandoned` count because the count includes that pass.
    pub side_list: bool,
}

/// Recovery-history pressure: the required delta history, the retained ancestry, the unresolved checkpoint slots in
/// `quarantine`, which [`Pressure::unresolved`] supplies, and the history resources at their bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pressure {
    pub frontier: Gauge,
    pub ancestry: Gauge,
    pub quarantine: Gauge,
    pub full: Gauge,
}

/// The resources `full` counts: the ancestry chain, the delta history and the recovery I/O share.
const HISTORY_RESOURCES: u64 = 3;

impl Pressure {
    /// The pressure of `record` over the delta region of `layout` and of the owner's recovery I/O share, which is
    /// full when its window open at the report refused a charge. `layout` is the own volume's recorded layout, and a
    /// producer passes `None` unless `record` names the own volume active, since the record's history lies on the
    /// active volume's region. A required history at or past a region of `J` blocks reads `frontier` as `J` of `J`
    /// and counts as at bound in `full`; a layout with no delta region holds no history, so `frontier` reads
    /// `Unavailable` and `full` counts the delta history as at bound. `full` is known only with both a record and a
    /// layout, so without them it reads `Unavailable` and carries no reading of the share.
    pub fn recorded(
        record: Option<&ShardRecord>,
        layout: Option<&records::Layout>,
        share_full: bool,
    ) -> Self {
        let chain = record.map(|record| record.ancestry.as_slice().len() as u64);
        let ancestry = chain.map_or(Gauge::Unavailable, |used| {
            Gauge::known(used, records::MAX_CHAIN as u64)
        });
        let history = record
            .zip(layout)
            .map(|(record, layout)| crate::storage::checkpoint::required_history(record, layout));
        let frontier = history.map_or(Gauge::Unavailable, |(used, limit)| {
            Gauge::known(used.min(limit), limit)
        });
        let full = match (chain, history) {
            (Some(chain), Some((used, limit))) => {
                let at_bound = u64::from(chain >= records::MAX_CHAIN as u64)
                    + u64::from(used >= limit)
                    + u64::from(share_full);
                Gauge::known(at_bound, HISTORY_RESOURCES)
            }
            _ => Gauge::Unavailable,
        };
        Self {
            frontier,
            ancestry,
            quarantine: Gauge::Unavailable,
            full,
        }
    }

    /// The `quarantine` gauge of a tenure's possibly-named set: the checkpoint slots that are quarantined or possibly
    /// named by a Publish whose outcome no success settled, of the layout's slots.
    pub fn unresolved(possible: &crate::storage::checkpoint::PossiblyNamed) -> Gauge {
        let (used, limit) = possible.unresolved();
        Gauge::known(used, limit)
    }
}

/// The nonzero, opaque identity of one owner-requested exit. Identities carry no order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitOperation(NonZeroU128);

impl ExitOperation {
    pub fn new(bytes: [u8; 16]) -> Option<Self> {
        NonZeroU128::new(u128::from_be_bytes(bytes)).map(Self)
    }

    pub fn bytes(self) -> [u8; 16] {
        self.0.get().to_be_bytes()
    }
}

/// Why an exit request ends in a restart: its retirement admission refused it, it requested a planned restart, or
/// its transfer write was refused or ended with an unknown outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restart {
    /// The report label `restarting-deadline`, which the report contract keeps and no code sets: a planned exit whose
    /// deadline passes before its withdrawal resumes with [`Resume::Deadline`].
    Deadline,
    Refused(Stale),
    /// A requested restart or an owner-raised roll.
    Planned,
    TransferRefused,
    TransferUnknown,
}

/// Why a planned exit resumed in place before its withdrawal: its deadline passed, its cut was not published and
/// certified, no standby was named, or a store request failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resume {
    Deadline,
    /// The exit requires a ready cut.
    Cut,
    /// The exit requires the record to name its standby.
    Standby,
    /// A failed store request, a record that names another shard or tenure, or an attempt counter without room for
    /// the exit's bumps.
    Store,
    /// The schema 12 report exit table assigns position 16 to `resumed-target`.
    Target,
}

/// What the owner did with an exit request: received it, stops admission in stages, withdrew, waits for a successor
/// tenure, exited once a successor tenure exists and its authority is withdrawn or closed, resumed in place before
/// its withdrawal, or restarts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitStatus {
    Received,
    Draining,
    Withdrawn,
    Waiting,
    Exited,
    Resumed(Resume),
    Restarting(Restart),
    Overtaken,
}

/// The last exit request the producer tracks and its status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exit {
    pub operation: ExitOperation,
    pub status: ExitStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndedExit {
    pub exit: Exit,
    pub tenure: (ShardGeneration, ActivatedEpoch),
    pub withdrawal: Option<Withdrawal>,
}

/// One volume the host holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeEntry {
    pub volume: VolumeId,
    pub shard: Shard,
    /// `None` without an accepted shard record, and without an own-volume read when the shard record names neither
    /// the owner nor the replacement role.
    pub role: Option<RecordedRole>,
    /// The `(g, a)` of the tenure's session; for a held restart's diagnostic entry ([`VolumeEntry::held_shape`]),
    /// the [`held_tenure`] of the record its refusal names; for a waiting standby's takeover entry
    /// ([`VolumeEntry::waiting_takeover`]), the [`held_tenure`] of its takeover's target.
    pub tenure: Option<(ShardGeneration, ActivatedEpoch)>,
    /// The state of the volume's last read record.
    pub volume_state: Option<VolumeState>,
    /// `None` makes `withheld`, `quarantine`, `flip` and `spent` unavailable.
    /// The codec carries an unavailable flag as `false` and refuses an entry that sets one with [`ReportError::Flag`].
    /// Under the phase `Parked` the state is the one the ended tenure's last turn left: it tells what that tenure
    /// did, and a reader that asks for present service reads [`VolumeEntry::in_service`] and not this field alone.
    pub serving: Option<serving::State>,
    /// Readiness is withheld; bit 0 of the flags byte.
    pub withheld: bool,
    /// Recovery readiness holds an integrity fault; bit 1. The owner producer writes false on every entry, since no
    /// readiness state records an integrity fault; the codec carries a true value under a serving state, and only false
    /// without one.
    pub quarantine: bool,
    /// The serving machine holds a flip request; bit 2.
    pub flip: bool,
    /// [`Observed::spent`]; bit 5. The decoder accepts a set `spent` flag only when `serving` is `Some`.
    pub spent: bool,
    pub withdrawal: Option<Withdrawal>,
    pub refusal: Option<Refusal>,
    pub enumeration: Enumeration,
    pub watermark: Watermark,
    pub report_age_us: Option<u64>,
    /// The own host ID's record count among the inspected rows of the last evaluated Report, `None` without a count.
    pub own_records: Option<u32>,
    /// The checkpoint the shard record names.
    pub checkpoint: Option<NamedCheckpoint>,
    /// The time on the owner's turn clock since the later of this owner tenure's first read of a shard record naming
    /// `checkpoint` and the last turn on which its capture duty found `checkpoint` current,
    /// present only with `checkpoint` and absent when the clock reads before that time; each tenure restarts it.
    pub checkpoint_age_us: Option<u64>,
    pub captures: Captures,
    /// The last exit request the producer tracks, `None` when it tracks none, either because it has received no
    /// request or because it has no exit source.
    pub exit: Option<Exit>,
    pub ended_exit: Option<EndedExit>,
    pub witness: Option<bool>,
    pub pressure: Pressure,
    /// The last evaluated Report's registrant judgment.
    pub registrants: Option<Registrants>,
    /// The serving machine's hold on the last evaluated Report.
    pub hold: Option<Hold>,
    /// The volume's readiness word.
    pub readiness: Option<Readiness>,
    /// The attach's metadata outcome.
    pub metadata: Option<Metadata>,
    /// The warm load's refusal.
    pub load_refusal: Option<LoadRefusal>,
    /// `load_cause` classifies the refusal recorded in `load_refusal`.
    pub load_cause: Option<LoadCause>,
    /// The class of the clock's reason beside the cause `Clock`, and `None` beside every other cause and beside
    /// none. Bits 3, 4 and 7 of the flags byte hold the cause and the class as one code, which has no value for the
    /// cause `Clock` with no class or for a class beside another cause or none: the encoder refuses both with
    /// [`ReportError::Flag`].
    pub clock_class: Option<ClockClass>,
    pub recovery: Recovery,
    /// The owner process's phase.
    pub phase: Option<Phase>,
    /// The exit that ended the owner process's last incarnation.
    pub ended: Option<Ended>,
    /// The shard record names the host its standby on the volume it names active; bit 0 of the second flags byte.
    /// Each of the four flags of that byte is `None` without a source, and its bit plus 4 marks it known.
    pub named: Option<bool>,
    /// The tenure stands at a bound that asks for a planned same-host restart; bit 1.
    pub roll_due: Option<bool>,
    /// A planned same-host restart runs; bit 2.
    pub roll_active: Option<bool>,
    /// The tenure owes a checkpoint publication that no Publish has settled: its suffix asks for one, its suffix
    /// reservation was refused and its log stays closed until one commits, it opened cold, over a record that
    /// names no checkpoint, and owes its first, its warm load holds its fills until one names another slot, its
    /// warm load left units out, which stay held while the tenure takes fills until one settles, or the capture
    /// start's reading of the log ahead found one due from the log's pace; bit 3.
    pub publication_due: Option<bool>,
    pub times: RecoveryTimes,
    /// The warm load's retention account, `None` until the load commits or ends `Unloadable`, `Collided` or
    /// `MetadataFailed` after its stage recorded the decoded load's account, and fixed for the tenure after; a load
    /// refused before its stage, awaiting its commit or stopped there reads `None`.
    pub retention: Option<Retention>,
    pub suffix: Backlog,
    pub recovery_io: RecoveryIo,
    /// Live attachments the volume record lists, of the attachments a volume admits.
    pub attaches: Gauge,
    pub store: StoreOutcomes,
    pub coverage: Coverage,
    /// Held INVALIDATEs awaiting their coverage write, and acknowledged ones whose INVALIDATED the owner keeps until
    /// the asker's reply ring has room, of the bound the two share.
    pub invalidations: Gauge,
    /// Reads of the tenure whose terminal outcome was a header or chunk mismatch. A key mismatch of the first extent,
    /// which the owner answers missing, counts among them, and a fingerprint's collision counts as one.
    pub read_defects: Option<u64>,
    /// Reads of the tenure that completed.
    pub served: Option<u64>,
    /// The volume's clock report supplies the tenure's absent-pair count.
    pub absent_pairs: Option<u64>,
    pub missed: Option<u64>,
    pub evicted: Option<u64>,
    pub reports_late: Option<u32>,
    pub read_errors: Option<u8>,
    pub write_errors: Option<u8>,
    pub read_failed: Option<u32>,
    pub write_failed: Option<u32>,
    pub holds_refused: Option<u32>,
    pub holdings: Holdings,
    pub connect_us: Option<u64>,
    pub put_refusals: PutRefusals,
    pub fills_waiting: Option<u32>,
    pub store_silent: Option<u32>,
    pub exceeded: Option<Exceeded>,
    pub grown_bytes: Option<u64>,
    pub unanswered: Option<u32>,
    pub get_refusals: GetRefusals,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Holdings {
    pub members: Option<u32>,
    pub free_slots: Option<u32>,
    pub free_units: Gauge,
    pub slots_floor: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PutRefusals {
    pub journal: Option<u32>,
    pub class: Option<u32>,
    pub slots: Option<u32>,
    pub runs: Option<u32>,
    pub retired: Option<u32>,
    pub client: Option<u32>,
    pub other: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GetRefusals {
    pub busy: Option<u32>,
    pub peer: Option<u32>,
    pub table: Option<u32>,
    pub reads: Option<u32>,
    pub deadline: Option<u32>,
    pub followers: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exceeded {
    pub volume_iops_us: u64,
    pub volume_throughput_us: u64,
    pub instance_iops_us: u64,
    pub instance_throughput_us: u64,
}

/// The last recovery attempt's status. `kind` is present whenever a field other than `attempts` is, and `check`,
/// `next` and `store` appear only with an outcome of `Refused` or `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recovery {
    pub kind: Option<RecoveryKind>,
    pub outcome: Option<RecoveryOutcome>,
    /// The check that refused the attempt.
    pub check: Option<RecoveryCheck>,
    pub next: Option<RecoveryNext>,
    /// The class of the store error the refusing check carries.
    pub store: Option<StoreClass>,
    /// Recovery attempts since the writer's boot.
    pub attempts: Option<u32>,
    /// The time since the attempt started, on the owner's turn clock, when the producer builds the entry.
    pub age_us: Option<u64>,
}

/// When the tenure's attach reached each recovery milestone, in microseconds on the owner's turn clock from the
/// attach's first tick. Each time is the turn-clock value of the owner's last turn when the recorder recorded the
/// milestone, so an observation between turns, a replay step or a close, carries the last turn's time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryTimes {
    /// The first observation at which the readiness word left `Detached` and `Loading`, whether the load completed,
    /// withheld or closed.
    pub loaded_us: Option<u64>,
    /// The observation at which the readiness word reached `Live`.
    pub live_us: Option<u64>,
    /// The observation after the first read that ended complete at `Live`.
    pub first_hit_us: Option<u64>,
    /// The `live_us` time of an attach that reached `Live` over restored bindings, absent when it restored none.
    pub retained_us: Option<u64>,
    /// The observation after the first payload write submitted at `Live`.
    pub fill_us: Option<u64>,
}

/// What a warm load kept and lost: the entry counts and the units by loss cause of the slot and its suffixes, with
/// the slot's first damage as a label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retention {
    pub first_damage: Option<Damage>,
    /// Entries installed at the commit, and entries the conversion omitted.
    pub installed: Option<u64>,
    pub omitted: Option<u64>,
    pub expired: Option<u64>,
    /// Units the warm bootstrap's allocator holds restored.
    pub held_units: u64,
    /// Slot units that failed a check, and slot units the device could not read.
    pub failed_units: u32,
    pub unread_units: u32,
    pub disputed_units: Option<u16>,
    pub disputed_blocks: Option<u16>,
    /// Suffixes whose first hole is damage, and suffixes whose first hole ends their unflushed tail.
    pub suffix_damage: u32,
    pub suffix_tails: u32,
    /// Suffix inserts behind their suffix's first hole, and the replay's unread markers: the LSNs whose read failed,
    /// the region end of each suffix recorded longer than its region, and the first LSN a replay that refused its
    /// limits leaves unread.
    pub suffix_dropped: u64,
    pub suffix_unread: u64,
    pub suffix_wide: Option<u64>,
    /// Slot entries a suffix entry superseded, and slot entries withheld for an unadmitted session.
    pub slot_superseded: u64,
    pub slot_withheld: u64,
}

/// The tenure's suffix blocks that are not yet durable, the open block included, of the suffix queue's bound, and
/// the time since the first record appended to the oldest of them, on the suffix log's clock in microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backlog {
    pub blocks: Gauge,
    pub flush_lag_us: Option<u64>,
}

/// The owner's recovery I/O share since the attach that built it: the most bytes charged in one share window, the
/// open window included, of the share's part plus its bucket capacity, saturating at `u64::MAX`, and the windows
/// that refused a charge, each counted once. A share window opens, on the owner's turn clock in microseconds, at the
/// first charge offered one share interval or more after the previous window opened. A recovery read or a
/// checkpoint-unit command the device turns away at its submit leaves the window's bytes. A suffix block counts
/// each time the suffix log hands it out for writing and stays counted when the device turns away or fails that
/// write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryIo {
    pub peak: Gauge,
    pub saturated: Option<u64>,
}

/// The tenure's final store results by error class: `unknown` the writes whose outcome is unknown, `unavailable`
/// the reads that returned no value, `refused` the writes the store reported not committed, and `log` the results
/// whose watermark log write failed. Each result after watermark settlement counts once, a batch counting each
/// element and the batch itself nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreOutcomes {
    pub unknown: Option<u64>,
    pub unavailable: Option<u64>,
    pub refused: Option<u64>,
    pub log: Option<u64>,
}

/// The shard's coverage pages as the tenure last knows them, from the values its acknowledged writes or its reads set:
/// the saturated pages of the page count, and the bytes of the largest page of the page capacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coverage {
    pub saturated: Gauge,
    pub largest: Gauge,
}

#[cfg(test)]
thread_local! {
    /// When true, [`Recovery::unknown_bump_hold`] reads every store class as `unknown`.
    pub(crate) static ANY_STORE_CLASS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Recovery {
    /// Whether this is the recovery part of a restart held after a bump whose reply is unknown: kind `restart`,
    /// outcome `refused`, check `bump`, next `hold` and store class `unknown`.
    pub fn unknown_bump_hold(&self) -> bool {
        #[cfg(test)]
        let store = (self.store).map(|class| match ANY_STORE_CLASS.get() {
            true => StoreClass::Unknown,
            false => class,
        });
        #[cfg(not(test))]
        let store = self.store;
        (self.kind, self.outcome, self.check, self.next, store)
            == (
                Some(RecoveryKind::Restart),
                Some(RecoveryOutcome::Refused),
                Some(RecoveryCheck::Bump),
                Some(RecoveryNext::Hold),
                Some(StoreClass::Unknown),
            )
    }

    /// [`VolumeEntry::held_unsent`] uses this predicate to recognize the recovery fields of a held restart.
    pub fn refused_bump_hold(&self) -> bool {
        (self.kind, self.outcome, self.check, self.next, self.store)
            == (
                Some(RecoveryKind::Restart),
                Some(RecoveryOutcome::Refused),
                Some(RecoveryCheck::Bump),
                Some(RecoveryNext::Hold),
                Some(StoreClass::Refused),
            )
    }

    pub fn held(&self) -> Option<HeldShape> {
        let hold =
            (self.outcome, self.next) == (Some(RecoveryOutcome::Refused), Some(RecoveryNext::Hold));
        match (self.kind, self.check) {
            _ if !hold => None,
            _ if self.unknown_bump_hold() => Some(HeldShape::BumpUnknown),
            _ if self.refused_bump_hold() => Some(HeldShape::BumpUnsent),
            (Some(RecoveryKind::Lineage), Some(RecoveryCheck::RecordedHolder)) => {
                Some(HeldShape::Lineage)
            }
            (Some(RecoveryKind::Restart), Some(_)) => Some(HeldShape::Refusal),
            _ => None,
        }
    }

    pub const UNAVAILABLE: Self = Self {
        kind: None,
        outcome: None,
        check: None,
        next: None,
        store: None,
        attempts: None,
        age_us: None,
    };

    /// The recovery part of the entry a waiting process publishes while its check of the host-local record refuses.
    pub const LOCAL_REFUSED: Self = Self {
        kind: Some(RecoveryKind::Takeover),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(RecoveryCheck::Local),
        next: Some(RecoveryNext::Stop),
        ..Self::UNAVAILABLE
    };
}

impl RecoveryTimes {
    pub const UNAVAILABLE: Self = Self {
        loaded_us: None,
        live_us: None,
        first_hit_us: None,
        retained_us: None,
        fill_us: None,
    };
}

impl Backlog {
    pub const UNAVAILABLE: Self = Self {
        blocks: Gauge::Unavailable,
        flush_lag_us: None,
    };
}

impl Holdings {
    pub const UNAVAILABLE: Self = Self {
        members: None,
        free_slots: None,
        free_units: Gauge::Unavailable,
        slots_floor: None,
    };
}

impl PutRefusals {
    pub const UNAVAILABLE: Self = Self {
        journal: None,
        class: None,
        slots: None,
        runs: None,
        retired: None,
        client: None,
        other: None,
    };
}

impl GetRefusals {
    pub const UNAVAILABLE: Self = Self {
        busy: None,
        peer: None,
        table: None,
        reads: None,
        deadline: None,
        followers: None,
    };
}

impl RecoveryIo {
    pub const UNAVAILABLE: Self = Self {
        peak: Gauge::Unavailable,
        saturated: None,
    };
}

impl StoreOutcomes {
    pub const UNAVAILABLE: Self = Self {
        unknown: None,
        unavailable: None,
        refused: None,
        log: None,
    };
}

impl Coverage {
    pub const UNAVAILABLE: Self = Self {
        saturated: Gauge::Unavailable,
        largest: Gauge::Unavailable,
    };
}

impl Detector {
    pub const UNAVAILABLE: Self = Self {
        peers: Members::Unavailable,
        self_suspect_us: None,
        nominations: None,
        clock: None,
        declared: Gauge::Unavailable,
    };
}

/// The first check a host report or a reconciler status failed. `status::StatusReader::accept` lists the status
/// conditions behind each variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportError {
    /// The length is outside the bounds, or differs from the entry count's layout.
    Length,
    Magic,
    /// A schema mismatch stops decoding at the schema field.
    Schema {
        found: u16,
    },
    /// A zero writer host or boot, or a host without a key.
    Writer,
    Tag,
    /// A flag or label byte outside its table, or nonzero bytes of an absent part.
    Flag,
    /// A present value that breaks its field's rule in the `unavailable` section of
    /// `failover/report/contract.json`, or two entries that name one volume.
    Field,
    SecondOwner(SecondOwnerRefusal),
    /// The sequence is at or below the writer's accepted high-water, or [`BOOTS`] boots of the host are kept, the
    /// report's boot is not among them and its seal time is at or below the lowest kept seal time.
    Duplicate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondOwnerRefusal {
    Entry,
    Order,
    Ranges,
    Index,
    Shard,
}

/// A failed report or status seal preserves the writer's state. `status::StatusWriter::seal` lists the status
/// conditions for each variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealError {
    /// The pacing clock is earlier than the writer's next due time.
    Early,
    /// More than [`MAX_ENTRIES`] entries in a report.
    Entries,
    /// The sequence has no successor, or the next due time does not fit.
    Exhausted,
    /// The decoder refuses the encoding with this error.
    Field(ReportError),
}

impl From<CodecError> for ReportError {
    fn from(error: CodecError) -> Self {
        match error {
            CodecError::Length => Self::Length,
            CodecError::Magic => Self::Magic,
            CodecError::Flag | CodecError::Version => Self::Flag,
            CodecError::Field
            | CodecError::Checksum
            | CodecError::Coverage { .. }
            | CodecError::PageCap { .. } => Self::Field,
        }
    }
}

impl From<Cause> for Withdrawal {
    fn from(cause: Cause) -> Self {
        match cause {
            Cause::Report(_) => Self::Report,
            Cause::RecordedHolder => Self::RecordedHolder,
            Cause::Unheld => Self::Unheld,
            Cause::Unverified => Self::Unverified,
            Cause::Status(Deposing::Conflict) => Self::Conflict,
            Cause::Status(Deposing::PreemptAborted) => Self::PreemptAborted,
            Cause::ForceDetach => Self::ForceDetach,
            Cause::Attachment => Self::Attachment,
            Cause::Modification => Self::Modification,
            Cause::RestartCheck => Self::RestartCheck,
            Cause::ActivationRecord => Self::ActivationRecord,
            Cause::Exhausted => Self::Exhausted,
            Cause::Planned => Self::Planned,
            Cause::Flipped => Self::Flipped,
            Cause::NewerFence { .. } => Self::NewerFence,
            Cause::LaterTenure => Self::LaterTenure,
            Cause::Regression => Self::Regression,
            Cause::HolderVolume => Self::HolderVolume,
            Cause::Suspend => Self::Suspend,
        }
    }
}

impl From<AuthorityRefusal> for Refusal {
    fn from(refusal: AuthorityRefusal) -> Self {
        match refusal {
            AuthorityRefusal::Admission(_) => Self::Admission,
            AuthorityRefusal::ReportMalformed => Self::ReportMalformed,
            AuthorityRefusal::ReportTimeout => Self::ReportTimeout,
            AuthorityRefusal::ForeignLower => Self::ForeignLower,
            AuthorityRefusal::ForeignEqual => Self::ForeignEqual,
            AuthorityRefusal::ForeignHigher => Self::ForeignHigher,
            AuthorityRefusal::Conflict => Self::Conflict,
            AuthorityRefusal::PreemptAborted => Self::PreemptAborted,
            AuthorityRefusal::OwnHostId => Self::OwnHostId,
            AuthorityRefusal::Clock => Self::Clock,
            AuthorityRefusal::Boundary => Self::Boundary,
        }
    }
}

impl From<NotSole> for Registrants {
    fn from(refusal: NotSole) -> Self {
        match refusal {
            NotSole::Excess => Self::Excess,
            NotSole::Unreadable => Self::Unreadable,
            NotSole::ReservationType => Self::ReservationType,
            NotSole::DuplicateOwnRecord => Self::DuplicateOwnRecord,
            NotSole::ForeignHolder => Self::ForeignHolder,
            NotSole::ForeignRegistrant => Self::ForeignRegistrant,
            NotSole::NotHolder => Self::NotHolder,
        }
    }
}

impl From<&MetadataOutcome> for Metadata {
    fn from(outcome: &MetadataOutcome) -> Self {
        match outcome {
            MetadataOutcome::Bootstrapping => Self::Bootstrapping,
            MetadataOutcome::Unformatted => Self::Unformatted,
            MetadataOutcome::Open => Self::Open,
            MetadataOutcome::SlotUnreadable { .. } => Self::SlotUnreadable,
            MetadataOutcome::Unsupported { .. } => Self::Unsupported,
            MetadataOutcome::FormatMismatch => Self::FormatMismatch,
            MetadataOutcome::TiedRoots => Self::TiedRoots,
            MetadataOutcome::StaleSession => Self::StaleSession,
            MetadataOutcome::Unfenced(_) => Self::Unfenced,
            MetadataOutcome::EntropyUnavailable => Self::EntropyUnavailable,
            MetadataOutcome::MetadataFailed => Self::MetadataFailed,
            MetadataOutcome::Collided => Self::Collided,
            MetadataOutcome::Unloadable(_) => Self::Unloadable,
            MetadataOutcome::ForeignFormat { .. } => Self::ForeignFormat,
            MetadataOutcome::OtherDevice => Self::OtherDevice,
            MetadataOutcome::BlankDevice => Self::BlankDevice,
        }
    }
}

impl From<ClockReason> for ClockClass {
    fn from(reason: ClockReason) -> Self {
        match reason {
            ClockReason::MissingInput(_) => Self::MissingInput,
            ClockReason::WriterOrder => Self::WriterOrder,
            ClockReason::Contract(_) => Self::Contract,
            ClockReason::Other(_) => Self::Other,
        }
    }
}

impl From<&StoreError> for StoreClass {
    fn from(error: &StoreError) -> Self {
        match error {
            StoreError::Unavailable => Self::Unavailable,
            StoreError::Refused(_) => Self::Refused,
            StoreError::Unknown | StoreError::Throttled => Self::Unknown,
            StoreError::Absent => Self::Absent,
            StoreError::Codec(_) => Self::Codec,
            StoreError::Successor(_) => Self::Successor,
            StoreError::Flip(_) => Self::Flip,
            StoreError::Stale(_) => Self::Stale,
            StoreError::AttemptsExhausted => Self::AttemptsExhausted,
            StoreError::Regression(_) => Self::Regression,
            StoreError::Withdrawn => Self::Withdrawn,
            StoreError::Namespace => Self::Namespace,
            StoreError::Log => Self::Log,
        }
    }
}

impl Gauge {
    /// The gauge of `used` out of `limit`, or `Unavailable` when `limit` is zero or below `used`.
    pub fn known(used: u64, limit: u64) -> Self {
        match NonZeroU64::new(if used <= limit { limit } else { 0 }) {
            Some(limit) => Self::Known { used, limit },
            None => Self::Unavailable,
        }
    }
}

impl Headroom {
    /// Samples `ram` as `MemTotal - MemAvailable` bytes of `MemTotal` and `cpu_load` as the one-minute load average
    /// over the online CPUs, saturating at the CPU count, each `Unavailable` when its source does not parse, the
    /// load is not finite and nonnegative, or the online list is not ascending and disjoint, and takes the other
    /// five gauges from `inputs` ([`Headroom::of`]). The sources are procfs and sysfs files, so a caller samples off
    /// the owner thread.
    pub fn sample(inputs: &HeadroomInputs) -> Self {
        let read = |path| crate::bind::Host::read(Path::new(path));
        let cpu_load = read("/proc/loadavg")
            .zip(read("/sys/devices/system/cpu/online"))
            .map_or(Gauge::Unavailable, |(load, online)| {
                cpu_load(&load, &online)
            });
        let ram = read("/proc/meminfo").map_or(Gauge::Unavailable, |info| ram(&info));
        Self::of(ram, cpu_load, inputs)
    }
}

/// Bytes in use, `MemTotal - MemAvailable`, out of `MemTotal`.
fn ram(meminfo: &str) -> Gauge {
    let bytes = |name| crate::bind::Host::meminfo_bytes(meminfo, name);
    match (bytes("MemTotal"), bytes("MemAvailable")) {
        (Some(total), Some(available)) if available <= total => {
            Gauge::known(total - available, total)
        }
        _ => Gauge::Unavailable,
    }
}

/// The one-minute load average out of the online CPUs, both in hundredths; a load above the CPU count reads as
/// the full limit, and an online list that does not parse, or whose ranges overlap or descend, reads as
/// `Unavailable`.
fn cpu_load(loadavg: &str, online: &str) -> Gauge {
    let cpus = online
        .trim()
        .split(',')
        .try_fold((0u64, 0), |(count, next), range| {
            let (low, high) = range.split_once('-').unwrap_or((range, range));
            let (low, high) = (low.parse::<u64>().ok()?, high.parse::<u64>().ok()?);
            let count = count.checked_add(high.checked_sub(low)?.checked_add(1)?)?;
            (low >= next).then_some((count, high.checked_add(1)?))
        });
    let load = loadavg
        .split_whitespace()
        .next()
        .and_then(|load| load.parse::<f64>().ok());
    match (cpus.and_then(|(cpus, _)| cpus.checked_mul(100)), load) {
        (Some(limit), Some(load)) if load.is_finite() && load >= 0.0 => {
            Gauge::known(((load * 100.0).round() as u64).min(limit), limit)
        }
        _ => Gauge::Unavailable,
    }
}

/// The SHA-256 of the bytes of the regular file at `path`, read in one pass: the digest a build's identity
/// states for its executable, for a reader that names the file by a path, as the kernel's link of a process's
/// executable or of a held descriptor is one. The open follows a link at `path` and does not wait for a
/// pipe's writer. The file's type is read through the opened descriptor, so the bytes hashed are those of the
/// file the open reached, whatever the path names by then. A regular file on a filesystem that stalls can
/// still hold the read.
///
/// # Errors
///
/// The error of the open, `NotFound` where no entry stands at the path; `InvalidInput` where the file the
/// open reached is no regular file; and the error of a read that failed.
pub fn executable_sha256(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut hash = Sha256::new();
    let file = crate::bind::Host::regular(path)?;
    crate::bind::Host::drain(file, |chunk| hash.update(chunk))?;
    Ok(hash.finalize().into())
}

impl BuildIdentity {
    /// The running build: [`records::ERA`] and the SHA-256 of `/proc/self/exe`. Each call reads the whole
    /// executable; callers should cache the result for the process lifetime.
    pub fn running() -> Self {
        Self::of(Path::new("/proc/self/exe"))
    }

    /// The build whose executable is the file at `executable`: [`records::ERA`] and the SHA-256 of that file's
    /// bytes ([`executable_sha256`]), with no digest where no regular file stands there or a read of it fails.
    /// The open does not wait for a pipe's writer: a named pipe with no writer gives no digest at once. A
    /// regular file on a filesystem that stalls can still hold the read.
    fn of(executable: &Path) -> Self {
        Self {
            era: records::ERA,
            digest: executable_sha256(executable).ok(),
        }
    }
}

/// The exhaustive match guarantees that `$table` includes every variant of `$name`.
macro_rules! listed {
    ($table:ident, $name:ident, [$($variant:ident),+ $(,)?]) => {
        const $table: &[$name] = &[$($name::$variant),+];
        const _: fn($name) = |value| match value {
            $($name::$variant)|+ => {}
        };
    };
}

type ServingState = serving::State;

listed! {
    SERVING, ServingState, [PreBoundary, Recovering, Serving, Withdrawn, Closed]
}
const EXITS: &[ExitStatus] = &[
    ExitStatus::Received,
    ExitStatus::Draining,
    ExitStatus::Withdrawn,
    ExitStatus::Waiting,
    ExitStatus::Exited,
    ExitStatus::Resumed(Resume::Deadline),
    ExitStatus::Resumed(Resume::Cut),
    ExitStatus::Resumed(Resume::Standby),
    ExitStatus::Resumed(Resume::Store),
    ExitStatus::Restarting(Restart::Deadline),
    ExitStatus::Restarting(Restart::Refused(Stale::Target)),
    ExitStatus::Restarting(Restart::Refused(Stale::Volume)),
    ExitStatus::Restarting(Restart::Planned),
    ExitStatus::Restarting(Restart::TransferRefused),
    ExitStatus::Restarting(Restart::TransferUnknown),
    ExitStatus::Overtaken,
    ExitStatus::Resumed(Resume::Target),
];
/// The position of `status` in [`EXITS`]. The match names every status with no wildcard arm, so a new status, a
/// nested one included, compiles only once it has a position, and the assertion below holds each listed status at
/// its position.
const fn exit_at(status: ExitStatus) -> usize {
    match status {
        ExitStatus::Received => 0,
        ExitStatus::Draining => 1,
        ExitStatus::Withdrawn => 2,
        ExitStatus::Waiting => 3,
        ExitStatus::Exited => 4,
        ExitStatus::Resumed(Resume::Deadline) => 5,
        ExitStatus::Resumed(Resume::Cut) => 6,
        ExitStatus::Resumed(Resume::Standby) => 7,
        ExitStatus::Resumed(Resume::Store) => 8,
        ExitStatus::Restarting(Restart::Deadline) => 9,
        ExitStatus::Restarting(Restart::Refused(Stale::Target)) => 10,
        ExitStatus::Restarting(Restart::Refused(Stale::Volume)) => 11,
        ExitStatus::Restarting(Restart::Planned) => 12,
        ExitStatus::Restarting(Restart::TransferRefused) => 13,
        ExitStatus::Restarting(Restart::TransferUnknown) => 14,
        ExitStatus::Overtaken => 15,
        ExitStatus::Resumed(Resume::Target) => 16,
    }
}

const _: () = {
    let mut at = 0;
    while at < EXITS.len() {
        assert!(
            exit_at(EXITS[at]) == at,
            "EXITS lists each status at its position"
        );
        at += 1;
    }
};

const READINESS: &[Readiness] = &Readiness::ALL_STATES;

listed! {
    LOAD_REFUSALS, LoadRefusal, [
        Limits, Memory, Bounds, Key, Slot, Overlap, Units, Entries, StaleWrite, Unreadable, Unrestorable,
        OtherEncoding,
    ]
}

/// An entry uses codes 1 through 3 for `Saved`, `Limit` and `Clock`, in that order.
const LOAD_CAUSES: &[LoadCause] = &[LoadCause::Saved, LoadCause::Limit, LoadCause::Clock];
const _: fn(LoadCause) = |cause| match cause {
    LoadCause::Saved | LoadCause::Limit | LoadCause::Clock | LoadCause::Later => {}
};

const _: () = assert!(
    LOAD_CAUSES.len() == 3,
    "the causes hold codes 1 to 3 and the clock's classes codes 3 to 6; a fourth cause would take the code of a class"
);

/// The first code of the cause `Clock` in the three-bit code that bits 3, 4 and 7 of the flags byte hold, bit 7 its
/// high bit: 0 is no cause, 1 and 2 are `Saved` and `Limit`, [`CLOCK`] to 6 are the cause `Clock` with the class at
/// each position of [`CLOCK_CLASSES`], and [`REFUSED`] names no pair.
const CLOCK: u8 = 3;
/// The one value of the three-bit code that stands for none of the seven pairs; the decoder refuses it.
const REFUSED: u8 = 7;

const _: () = assert!(
    matches!(LOAD_CAUSES[CLOCK as usize - 1], LoadCause::Clock)
        && CLOCK as usize + CLOCK_CLASSES.len() == REFUSED as usize,
    "the cause `Clock` with its four classes fills codes 3 to 6, and code 7 stays refused"
);

const SCHEMAS: usize = (READS.1 - READS.0) as usize + 1;

/// Each `Tables` instance stores one schema's labels in code order.
pub(crate) struct Tables {
    roles: &'static [RecordedRole],
    states: &'static [VolumeState],
    serving: &'static [ServingState],
    withdrawals: &'static [Withdrawal],
    refusals: &'static [Refusal],
    enumerations: &'static [Enumeration],
    watermarks: &'static [Watermark],
    exits: &'static [ExitStatus],
    registrants: &'static [Registrants],
    holds: &'static [Hold],
    readiness: &'static [Readiness],
    metadata: &'static [Metadata],
    load_refusals: &'static [LoadRefusal],
    kinds: &'static [RecoveryKind],
    outcomes: &'static [RecoveryOutcome],
    checks: &'static [RecoveryCheck],
    nexts: &'static [RecoveryNext],
    stores: &'static [StoreClass],
    pub(crate) phases: &'static [Phase],
    pub(crate) endings: &'static [Ended],
    damages: &'static [Damage],
    health: &'static [Health],
    clock_trust: &'static [ClockTrust],
}

impl Tables {
    /// Each row lists table lengths in ascending schema order, starting at schema 9. [`first`] requires the final length
    /// to equal `table.len()`. Each new schema requires one more length in every row.
    const fn at(schema: u16) -> Self {
        Self {
            roles: first(ROLES, schema, [4, 4, 4, 4, 4, 4, 4, 4, 4]),
            states: first(&STATES, schema, [5, 5, 5, 5, 5, 5, 5, 5, 5]),
            serving: first(SERVING, schema, [5, 5, 5, 5, 5, 5, 5, 5, 5]),
            withdrawals: first(WITHDRAWALS, schema, [18, 18, 19, 19, 19, 19, 19, 19, 19]),
            refusals: first(REFUSALS, schema, [11, 11, 11, 11, 11, 11, 11, 11, 11]),
            enumerations: first(ENUMERATIONS, schema, [6, 6, 6, 6, 6, 6, 6, 6, 6]),
            watermarks: first(WATERMARKS, schema, [6, 6, 6, 6, 6, 6, 6, 6, 6]),
            exits: first(EXITS, schema, [15, 16, 16, 17, 17, 17, 17, 17, 17]),
            registrants: first(REGISTRANTS, schema, [10, 10, 10, 10, 10, 10, 10, 10, 10]),
            holds: first(HOLDS, schema, [4, 4, 4, 4, 4, 4, 4, 4, 4]),
            readiness: first(READINESS, schema, [7, 7, 7, 7, 7, 7, 7, 7, 7]),
            metadata: first(METADATA, schema, [16, 16, 16, 16, 16, 16, 16, 16, 16]),
            load_refusals: first(LOAD_REFUSALS, schema, [12, 12, 12, 12, 12, 12, 12, 12, 12]),
            kinds: first(KINDS, schema, [4, 4, 4, 4, 4, 4, 4, 4, 4]),
            outcomes: first(OUTCOMES, schema, [3, 3, 3, 3, 3, 3, 3, 3, 3]),
            checks: first(CHECKS, schema, [48, 48, 48, 48, 48, 49, 49, 49, 49]),
            nexts: first(NEXTS, schema, [4, 4, 4, 4, 4, 4, 4, 4, 4]),
            stores: first(STORE_CLASSES, schema, [13, 13, 13, 13, 13, 13, 13, 13, 13]),
            phases: first(PHASES, schema, [8, 8, 8, 8, 8, 8, 8, 8, 8]),
            endings: first(ENDINGS, schema, [8, 10, 10, 10, 10, 10, 10, 10, 10]),
            damages: first(DAMAGES, schema, [5, 5, 5, 5, 5, 5, 5, 5, 5]),
            health: first(HEALTH, schema, [2, 2, 2, 2, 2, 2, 2, 2, 2]),
            clock_trust: first(CLOCK_TRUST, schema, [2, 2, 2, 2, 2, 2, 2, 2, 2]),
        }
    }

    /// Whether each table holds the labels of the same table of `other`. [`first`] cuts both from one list, so
    /// equal lengths are equal labels.
    const fn equals(&self, other: &Self) -> bool {
        let (held, others) = (self.lengths(), other.lengths());
        let mut at = 0;
        while at < held.len() {
            if held[at] != others[at] {
                return false;
            }
            at += 1;
        }
        true
    }

    const fn lengths(&self) -> [usize; 23] {
        [
            self.roles.len(),
            self.states.len(),
            self.serving.len(),
            self.withdrawals.len(),
            self.refusals.len(),
            self.enumerations.len(),
            self.watermarks.len(),
            self.exits.len(),
            self.registrants.len(),
            self.holds.len(),
            self.readiness.len(),
            self.metadata.len(),
            self.load_refusals.len(),
            self.kinds.len(),
            self.outcomes.len(),
            self.checks.len(),
            self.nexts.len(),
            self.stores.len(),
            self.phases.len(),
            self.endings.len(),
            self.damages.len(),
            self.health.len(),
            self.clock_trust.len(),
        ]
    }
}

/// `lengths` lists prefix lengths in [`READS`] order; the final length must equal `table.len()`.
const fn first<T>(table: &'static [T], schema: u16, lengths: [usize; SCHEMAS]) -> &'static [T] {
    assert!(
        lengths[SCHEMAS - 1] == table.len(),
        "a label joins a table with a new schema, which states the table's length"
    );
    table.split_at(lengths[(schema - READS.0) as usize]).0
}

/// A schema outside [`READS`] reads as the last one.
pub(crate) const fn tables(schema: u16) -> &'static Tables {
    const NINE: Tables = Tables::at(9);
    const TEN: Tables = Tables::at(10);
    const ELEVEN: Tables = Tables::at(11);
    const TWELVE: Tables = Tables::at(12);
    const THIRTEEN: Tables = Tables::at(13);
    const FOURTEEN: Tables = Tables::at(14);
    const FIFTEEN: Tables = Tables::at(15);
    const SIXTEEN: Tables = Tables::at(16);
    const SEVENTEEN: Tables = Tables::at(17);
    match schema {
        9 => &NINE,
        10 => &TEN,
        11 => &ELEVEN,
        12 => &TWELVE,
        13 => &THIRTEEN,
        14 => &FOURTEEN,
        15 => &FIFTEEN,
        16 => &SIXTEEN,
        _ => &SEVENTEEN,
    }
}

/// The code of an optional label: 0 for `None`, else one past its position in `table`, or 255, which no table
/// reaches, for a value `table` lacks.
fn code<T: PartialEq>(table: &[T], value: Option<&T>) -> u8 {
    let at = value.map(|value| table.iter().position(|listed| listed == value));
    at.map_or(0, |at| at.map_or(u8::MAX, |at| at as u8 + 1))
}

/// Writes the fields of `N` bytes in wire order. Every method is inlined into its encoder, where each field's
/// offset is a constant.
struct Wire<'a, const N: usize> {
    bytes: &'a mut [u8; N],
    /// The offset of the next field.
    at: usize,
}

impl<const N: usize> Wire<'_, N> {
    #[inline(always)]
    fn put<const M: usize>(&mut self, bytes: [u8; M]) {
        self.bytes[self.at..self.at + M].copy_from_slice(&bytes);
        self.at += M;
    }

    #[inline(always)]
    fn u8(&mut self, value: u8) {
        self.put([value]);
    }

    #[inline(always)]
    fn u32(&mut self, value: u32) {
        self.put(value.to_be_bytes());
    }

    #[inline(always)]
    fn u64(&mut self, value: u64) {
        self.put(value.to_be_bytes());
    }

    /// The code byte of an optional label, as [`code`] gives it.
    #[inline(always)]
    fn label<T: PartialEq>(&mut self, table: &[T], value: Option<T>) {
        self.u8(code(table, value.as_ref()));
    }

    /// A flag byte and `value`, or zero bytes for `None`.
    #[inline(always)]
    fn count(&mut self, value: Option<u64>) {
        self.u8(u8::from(value.is_some()));
        self.u64(value.unwrap_or(0));
    }

    /// A flag byte and `value`, or zero bytes for `None`.
    #[inline(always)]
    fn count32(&mut self, value: Option<u32>) {
        self.u8(u8::from(value.is_some()));
        self.u32(value.unwrap_or(0));
    }

    /// A flag byte, `used` and `limit`, or zero bytes for an unavailable gauge.
    #[inline(always)]
    fn gauge(&mut self, gauge: Gauge) {
        let (flag, used, limit) = match gauge {
            Gauge::Unavailable => (0, 0, 0),
            Gauge::Known { used, limit } => (1, used, limit.get()),
        };
        self.u8(flag);
        self.u64(used);
        self.u64(limit);
    }

    /// A flag byte, `used` and `limit`, or zero bytes for an unavailable count.
    #[inline(always)]
    fn members(&mut self, members: Members) {
        let (flag, used, limit) = match members {
            Members::Unavailable => (0, 0, 0),
            Members::Known { used, limit } => (1, used, limit),
        };
        self.u8(flag);
        self.u64(used);
        self.u64(limit);
    }
}

fn layout(bytes: &[u8], trailer: usize) -> Result<usize, ReportError> {
    let count = usize::from(*bytes.get(HEADER_LEN - 2).ok_or(ReportError::Length)?);
    let found = schema_of(bytes)?;
    let len = report_len(count, found).ok_or(ReportError::Schema { found })?;
    let seconds = match found {
        ..16 => 0,
        _ => usize::from(*bytes.get(HEADER_LEN - 1).ok_or(ReportError::Length)?),
    };
    let len = len + seconds * SECOND_LEN;
    (count + seconds <= MAX_ENTRIES && bytes.len() == len - TAG_LEN + trailer)
        .then_some(count)
        .ok_or(ReportError::Length)
}

fn schema_of(bytes: &[u8]) -> Result<u16, ReportError> {
    let found = bytes.get(4..6).ok_or(ReportError::Length)?;
    let found = u16::from_be_bytes([found[0], found[1]]);
    (READS.0..=READS.1)
        .contains(&found)
        .then_some(found)
        .ok_or(ReportError::Schema { found })
}

/// The tenure `(g, 2E)` a held restart's diagnostic entry carries for the `(g, owner, E)` its restart read, `None`
/// at `E = 0` or past the activated epochs.
pub fn held_tenure(read: Target) -> Option<(ShardGeneration, ActivatedEpoch)> {
    let epoch = ActivatedEpoch::new(read.attempts.checked_mul(2)?)?;
    epoch.is_activated().then_some((read.generation, epoch))
}

/// [`VolumeEntry::held_shape`] classifies the final entry of an incarnation that ended held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldShape {
    BumpUnknown,
    BumpUnsent,
    Lineage,
    Load,
    Refusal,
}

/// What a tenure whose warm load ended `unloadable`, `collided` or `metadata-failed` reports of it: the ending's
/// label, the refusal, which an unloadable load alone has, and its cause where the warm report names one, the
/// retention account when the load's stage recorded one, and the tenure's completed reads. The owner's entry and
/// the final entry of a bring-up held on the load ([`VolumeEntry::held_load`]) both read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefusedLoad {
    pub metadata: Metadata,
    pub refusal: Option<LoadRefusal>,
    pub cause: Option<LoadCause>,
    /// The class of the reason the load recorded beside the cause `Clock`; `None` beside every other cause.
    pub class: Option<ClockClass>,
    pub retention: Option<Retention>,
    pub served: u64,
}

impl VolumeEntry {
    /// The entry of `volume` and `shard` with every other field absent or unavailable (NO-INVENTED-VALUES), for a
    /// producer that fills the fields it has a source for.
    #[inline(always)]
    pub fn unobserved(volume: VolumeId, shard: Shard) -> Self {
        Self {
            volume,
            shard,
            role: None,
            tenure: None,
            volume_state: None,
            serving: None,
            withheld: false,
            quarantine: false,
            flip: false,
            spent: false,
            withdrawal: None,
            refusal: None,
            enumeration: Enumeration::Unavailable,
            watermark: Watermark::Unavailable,
            report_age_us: None,
            own_records: None,
            checkpoint: None,
            checkpoint_age_us: None,
            captures: Captures {
                refused: None,
                abandoned: None,
                side_list: false,
            },
            exit: None,
            ended_exit: None,
            witness: None,
            pressure: Pressure {
                frontier: Gauge::Unavailable,
                ancestry: Gauge::Unavailable,
                quarantine: Gauge::Unavailable,
                full: Gauge::Unavailable,
            },
            registrants: None,
            hold: None,
            readiness: None,
            metadata: None,
            load_refusal: None,
            load_cause: None,
            clock_class: None,
            recovery: Recovery::UNAVAILABLE,
            phase: None,
            ended: None,
            named: None,
            roll_due: None,
            roll_active: None,
            publication_due: None,
            times: RecoveryTimes::UNAVAILABLE,
            retention: None,
            suffix: Backlog::UNAVAILABLE,
            recovery_io: RecoveryIo::UNAVAILABLE,
            attaches: Gauge::Unavailable,
            store: StoreOutcomes::UNAVAILABLE,
            coverage: Coverage::UNAVAILABLE,
            invalidations: Gauge::Unavailable,
            read_defects: None,
            served: None,
            absent_pairs: None,
            missed: None,
            evicted: None,
            reports_late: None,
            read_errors: None,
            write_errors: None,
            read_failed: None,
            write_failed: None,
            holds_refused: None,
            holdings: Holdings::UNAVAILABLE,
            connect_us: None,
            put_refusals: PutRefusals::UNAVAILABLE,
            fills_waiting: None,
            store_silent: None,
            exceeded: None,
            grown_bytes: None,
            unanswered: None,
            get_refusals: GetRefusals::UNAVAILABLE,
        }
    }

    pub fn held_shape(&self) -> Option<HeldShape> {
        let activated = self.tenure.is_some_and(|(_, epoch)| epoch.is_activated());
        let diagnostic = Self {
            role: Some(RecordedRole::Owner),
            tenure: self.tenure,
            phase: Some(Phase::Held),
            ended: Some(Ended::Held),
            recovery: self.recovery,
            ended_exit: self.ended_exit,
            ..Self::unobserved(self.volume, self.shard)
        };
        match () {
            () if !activated => None,
            () if *self == diagnostic => self.recovery.held(),
            () if self.held_load() => Some(HeldShape::Load),
            () => None,
        }
    }

    /// Whether the entry states present service: the serving state `Serving` under no phase, or under a phase other
    /// than `Held` and `Parked`. The phase is read ahead of the serving state, as `entry_class` of `status::build`
    /// reads it for the shard's class: a parked status keeps the entry of the tenure that ended, with the serving
    /// state that tenure's last turn left, and a held process serves nothing whatever state its entry carries. An
    /// entry that reports no phase reads by its serving state alone. The withheld flag, a refusal and every other
    /// field stay with the caller. This is the question an admission and a release ask. A reader that asks what the
    /// entry's tenure did, as the grader's reading of a takeover does, reads the serving state itself.
    pub fn in_service(&self) -> bool {
        !matches!(self.phase, Some(Phase::Held | Phase::Parked))
            && self.serving == Some(serving::State::Serving)
    }

    /// Whether this is the diagnostic entry of a restart held after a bump whose reply is unknown (HELD-RESTART): role
    /// `Owner`, a tenure at an activated epoch, phase `Held`, the exit label `held`, the recovery part of
    /// [`Recovery::unknown_bump_hold`], and every other field absent or unavailable, so no serving state, flip, exit
    /// request, count or duration. Its tenure is [`held_tenure`] of the `(g, owner, E)` the restart read: the shard
    /// record stands at `E` or, when the bump committed, at `E + 1`. That tenure names no session of the held
    /// incarnation and can equal the tenure of the earlier session whose bump set `E`, so a reader that keys a series
    /// or a join on an entry's tenure tells this entry apart by this predicate. A decoded entry of phase `Held` beside
    /// that recovery part and a tenure meets it, since [`VolumeEntry::decode`] refuses that phase, recovery part and
    /// tenure in any other shape.
    pub fn held_restart(&self) -> bool {
        self.held_shape() == Some(HeldShape::BumpUnknown)
    }

    /// Whether this is the diagnostic entry of a restart held on a bump that was not sent (`Refusal::Unsent`).
    /// It has the shape of [`VolumeEntry::held_restart`] with the recovery part of [`Recovery::refused_bump_hold`].
    pub fn held_unsent(&self) -> bool {
        self.held_shape() == Some(HeldShape::BumpUnsent)
    }

    /// An entry reports a cold fallback when `load_refusal` is present, `load_cause` is a cause the fallback drops
    /// behind ([`LoadCause::droppable`]) and `metadata` is `Some(Metadata::Open)`.
    pub fn fell_back(&self) -> Option<FellBack> {
        let (refusal, cause) = (self.load_refusal?, self.load_cause?);
        let dropped = cause.droppable() && self.metadata == Some(Metadata::Open);
        dropped.then_some(FellBack { refusal, cause })
    }

    /// Whether the entry names a clock class exactly beside the load cause `Clock`, the one pairing the code of
    /// its flags byte holds. The encoder refuses an entry that fails it, and a seal refuses the whole report for
    /// one such entry, so [`VolumeEntry::held_load`] and the host agent admit an entry only where this holds.
    pub fn classed(&self) -> bool {
        (self.load_cause == Some(LoadCause::Clock)) == self.clock_class.is_some()
    }

    /// Whether this is the entry a waiting process publishes while its check of the host-local record refuses
    /// (`standing` in `host::recover`): role `Unrecorded`, unset tenure and serving state, and
    /// [`Recovery::LOCAL_REFUSED`].
    pub fn local_refused(&self) -> bool {
        self.role == Some(RecordedRole::Unrecorded)
            && self.tenure.is_none()
            && self.serving.is_none()
            && self.recovery == Recovery::LOCAL_REFUSED
    }

    /// Returns `true` when `tenure` identifies a waiting standby's takeover target (WAITING-TARGET).
    pub fn waiting_takeover(&self) -> bool {
        let activated = self.tenure.is_some_and(|(_, epoch)| epoch.is_activated());
        let waiting = matches!(
            self.role,
            Some(RecordedRole::Standby | RecordedRole::Unrecorded)
        ) && matches!(self.phase, None | Some(Phase::Standby));
        activated
            && waiting
            && self.serving.is_none()
            && self.recovery.kind == Some(RecoveryKind::Takeover)
    }

    /// Whether this is the final entry of a bring-up held on a warm load (HELD-LOAD):
    /// role `Owner`, a tenure at an activated epoch, phase `Held`, the exit label `held`, a served count of zero, a
    /// recovery part other than [`Recovery::unknown_bump_hold`], one of the two endings below, and every other field
    /// absent or unavailable, so no serving state, flag or duration. An ending is metadata `unloadable` with the
    /// load's refusal, its cause where the warm report names one and the retention account when the load's stage
    /// recorded one, or metadata `collided` or `metadata-failed` with no refusal, no cause, the retention account
    /// and the recovery part of a sequence that ended: its outcome is `completed` or absent, and it names no check,
    /// no next step and no store class ([`VolumeEntry::held_unrefused_load`]). The hand-over writes the recovery of
    /// the sequence that acquired the tenure, which completed, so an entry of either label beside a recovery that
    /// reads `refused` or `running` is none of its entries and reads by each reader's standing rule.
    /// Its tenure is the `(g, 2E)` of the session its own incarnation activated, so the entry stands at
    /// the record's tenure until a later write moves the record, and its served count is the first reading of that
    /// tenure's series.
    pub fn held_load(&self) -> bool {
        let activated = self.tenure.is_some_and(|(_, epoch)| epoch.is_activated());
        let held = Self {
            role: Some(RecordedRole::Owner),
            tenure: self.tenure,
            phase: Some(Phase::Held),
            ended: Some(Ended::Held),
            metadata: self.metadata,
            load_refusal: self.load_refusal,
            load_cause: self.load_cause,
            clock_class: self.clock_class,
            retention: self.retention,
            recovery: self.recovery,
            served: Some(0),
            ended_exit: self.ended_exit,
            ..Self::unobserved(self.volume, self.shard)
        };
        let bump = self.recovery.unknown_bump_hold() || self.recovery.refused_bump_hold();
        let ending = match self.metadata {
            Some(Metadata::Unloadable) => self.load_refusal.is_some(),
            Some(Metadata::Collided | Metadata::MetadataFailed) => {
                let recovery = &self.recovery;
                let ended = matches!(recovery.outcome, None | Some(RecoveryOutcome::Completed))
                    && (recovery.check, recovery.next, recovery.store) == (None, None, None);
                self.load_refusal.is_none()
                    && self.load_cause.is_none()
                    && self.retention.is_some()
                    && ended
            }
            _ => false,
        };
        activated && ending && !bump && self.classed() && *self == held
    }

    /// Whether this is a held load's final entry ([`VolumeEntry::held_load`]) whose load ended `collided` or
    /// `metadata-failed`: it carries the account and no refusal. The host agent's status table, the zone loop's
    /// device hold and the rollout grade each read such an entry as they read no entry of its process, by this
    /// predicate. The entry carries the load's account into a report; when its host reads unhealthy and what a
    /// rollout grades or halts on are decisions of their own, which the entry does not take (`docs/DECISIONS.md`,
    /// under checkpoint and recovery correctness).
    pub fn held_unrefused_load(&self) -> bool {
        use Metadata::{Collided, MetadataFailed};
        matches!(self.metadata, Some(Collided | MetadataFailed)) && self.held_load()
    }

    fn fits_6(&self) -> bool {
        let counted = |kept: Retention| {
            kept.installed.is_some() && kept.omitted.is_some() && kept.expired.is_none()
        };
        self.ended_exit.is_none() && self.witness.is_none() && self.retention.is_none_or(counted)
    }

    fn fits<const N: usize>(&self) -> bool {
        let undisputed =
            |kept: Retention| kept.disputed_units.is_none() && kept.disputed_blocks.is_none();
        let uncounted = self.missed.is_none()
            && self.evicted.is_none()
            && self.reports_late.is_none()
            && self.read_errors.is_none()
            && self.write_errors.is_none();
        match N {
            ENTRY_9 => uncounted && self.fits_6() && self.retention.is_none_or(undisputed),
            ENTRY_10 => uncounted && self.retention.is_none_or(undisputed),
            ENTRY_11 => uncounted,
            _ => true,
        }
    }

    /// The entry's fixed encoding in a schema-[`SCHEMA`] report, returned only when [`VolumeEntry::decode`] accepts
    /// it. The bytes carry no schema, so a sender that carries an entry outside a report names `SCHEMA` beside it.
    ///
    /// # Errors
    ///
    /// [`ReportError::Field`] or [`ReportError::Flag`], the error [`VolumeEntry::decode`] returns for the bytes.
    pub fn encode(&self) -> Result<[u8; ENTRY_LEN], ReportError> {
        self.encode_as()
    }

    pub fn encode_as<const N: usize>(&self) -> Result<[u8; N], ReportError> {
        field(self.witness.is_none() || self.retention.is_some())?;
        field(self.witness != Some(false) && self.fits::<N>())?;
        let bytes = entry_bytes(self);
        Self::decode_as(&bytes).map(|_| bytes)
    }

    /// Decodes one entry of a schema-[`SCHEMA`] report; it accepts every encoding [`VolumeEntry::encode`] returns.
    /// The bytes carry no schema: inside a report its header names it, and a receiver of an entry in another message
    /// decodes it only when that message's version selects this `SCHEMA`.
    ///
    /// # Errors
    ///
    /// [`ReportError::Field`] or [`ReportError::Flag`] for the first failing check in wire order, as
    /// [`Reader::accept`] reports it for an entry of a report.
    #[inline(always)]
    pub fn decode(bytes: &[u8; ENTRY_LEN]) -> Result<Self, ReportError> {
        Self::decode_as(bytes)
    }

    #[inline(always)]
    pub fn decode_as<const N: usize>(bytes: &[u8; N]) -> Result<Self, ReportError> {
        Self::decode_in(bytes, const { tables(entry_schema(N)) })
    }

    /// Decodes one entry under the label tables `held`, those of the schema that the entry's message names.
    /// [`VolumeEntry::decode_as`] reads the newest schema of the length.
    ///
    /// # Errors
    ///
    /// As [`VolumeEntry::decode`]; a label code past its table in `held` refuses with [`ReportError::Flag`].
    #[inline(always)]
    pub(crate) fn decode_in<const N: usize>(
        bytes: &[u8; N],
        held: &'static Tables,
    ) -> Result<Self, ReportError> {
        let mut entry = take_identity(bytes)?;
        take_fields(bytes, held, &mut entry)?;
        Ok(entry)
    }
}

/// The bytes of entry `e`.
fn entry_bytes<const N: usize>(e: &VolumeEntry) -> [u8; N] {
    let mut out = [0; N];
    put_entry(e, &mut out);
    out
}

/// Writes the bytes of entry `e` over `out`, every byte of it.
#[inline(always)]
fn put_entry<const N: usize>(e: &VolumeEntry, out: &mut [u8; N]) {
    const { assert!(formed(N)) };
    let mut w = Wire { bytes: out, at: 0 };
    w.put(e.volume.field());
    w.u32(e.shard.get());
    w.label(ROLES, e.role);
    let (g, a) = e.tenure.map_or((0, 0), |(g, a)| (g.get() as u32, a.get()));
    w.u32(g);
    w.u32(a);
    w.label(&STATES, e.volume_state);
    w.label(SERVING, e.serving);
    w.u8(u8::from(e.withheld)
        | u8::from(e.quarantine) << 1
        | u8::from(e.flip) << 2
        | cause_bits(e.load_cause, e.clock_class)
        | u8::from(e.spent) << 5
        | u8::from(e.captures.side_list) << 6);
    w.label(WITHDRAWALS, e.withdrawal);
    w.label(REFUSALS, e.refusal);
    w.u8(index(ENUMERATIONS, &e.enumeration));
    w.u8(index(WATERMARKS, &e.watermark));
    w.count(e.report_age_us);
    w.count32(e.own_records);
    let ck = e.checkpoint.unwrap_or_default();
    w.u8(u8::from(e.checkpoint.is_some()));
    w.u32(ck.slot);
    w.u64(ck.session);
    w.u32(ck.capture);
    w.u32(ck.units);
    w.count(e.checkpoint_age_us);
    w.count(e.captures.refused);
    w.count(e.captures.abandoned);
    w.label(EXITS, e.exit.map(|exit| exit.status));
    w.put(e.exit.map_or([0; 16], |exit| exit.operation.bytes()));
    let p = e.pressure;
    for gauge in [p.frontier, p.ancestry, p.quarantine, p.full] {
        w.gauge(gauge);
    }
    let r = e.recovery;
    w.label(REGISTRANTS, e.registrants);
    w.label(HOLDS, e.hold);
    w.label(READINESS, e.readiness);
    w.label(METADATA, e.metadata);
    w.label(LOAD_REFUSALS, e.load_refusal);
    w.label(KINDS, r.kind);
    w.label(OUTCOMES, r.outcome);
    w.label(CHECKS, r.check);
    w.label(NEXTS, r.next);
    w.label(STORE_CLASSES, r.store);
    w.label(PHASES, e.phase);
    w.label(ENDINGS, e.ended);
    w.u8(known_flags([
        e.named,
        e.roll_due,
        e.roll_active,
        e.publication_due,
    ]));
    w.count32(r.attempts);
    w.count(r.age_us);
    let t = e.times;
    for time in [
        t.loaded_us,
        t.live_us,
        t.first_hit_us,
        t.retained_us,
        t.fill_us,
    ] {
        w.count(time);
    }
    w.put(retention_bytes::<N>(e.retention.as_ref(), e.witness));
    w.gauge(e.suffix.blocks);
    w.count(e.suffix.flush_lag_us);
    w.gauge(e.recovery_io.peak);
    w.count(e.recovery_io.saturated);
    w.gauge(e.attaches);
    let s = e.store;
    for count in [s.unknown, s.unavailable, s.refused, s.log] {
        w.count(count);
    }
    for gauge in [e.coverage.saturated, e.coverage.largest, e.invalidations] {
        w.gauge(gauge);
    }
    w.count(e.read_defects);
    w.count(e.served);
    w.count(e.absent_pairs);
    if N != ENTRY_9 {
        let ended = e.ended_exit;
        w.label(EXITS, ended.map(|ended| ended.exit.status));
        w.put(ended.map_or([0; 16], |ended| ended.exit.operation.bytes()));
        let (g, a) = ended.map_or((0, 0), |ended| {
            (ended.tenure.0.get() as u32, ended.tenure.1.get())
        });
        w.u32(g);
        w.u32(a);
        w.label(WITHDRAWALS, ended.and_then(|ended| ended.withdrawal));
    }
    if N >= ENTRY_11 {
        let disputed = e.retention.map_or([Some(0); 2], |kept| {
            [kept.disputed_units, kept.disputed_blocks]
        });
        for count in disputed {
            let known = count.map_or(u16::MAX, |count| count.min(DISPUTED_MOST));
            w.put(known.to_be_bytes());
        }
    }
    if N >= ENTRY_12 {
        w.count(e.missed);
        w.count(e.evicted);
        w.count32(e.reports_late);
        for errors in [e.read_errors, e.write_errors] {
            w.u8(errors.map_or(u8::MAX, |count| count.min(ERRORS_MOST)));
        }
    }
    if N >= ENTRY_13 {
        let v = e.holdings;
        for count in [
            e.read_failed,
            e.write_failed,
            e.holds_refused,
            v.members,
            v.free_slots,
        ] {
            w.u32(count.map_or(u32::MAX, |count| count.min(COUNT_MOST)));
        }
        w.gauge(v.free_units);
        w.u8(known_flags([v.slots_floor, None, None, None]));
    }
    if N >= ENTRY_15 {
        w.count(e.connect_us);
        let p = e.put_refusals;
        for count in [
            p.journal,
            p.class,
            p.slots,
            p.runs,
            p.retired,
            p.client,
            p.other,
            e.fills_waiting,
            e.store_silent,
        ] {
            w.u32(count.map_or(u32::MAX, |count| count.min(COUNT_MOST)));
        }
        let times = e.exceeded.map_or([0; 4], |x| {
            [
                x.volume_iops_us,
                x.volume_throughput_us,
                x.instance_iops_us,
                x.instance_throughput_us,
            ]
        });
        for time in times {
            w.u64(time);
        }
        w.u64(e.grown_bytes.unwrap_or(0));
        w.u8(u8::from(e.exceeded.is_some()) | u8::from(e.grown_bytes.is_some()) << 1);
    }
    if N >= ENTRY_16 {
        let g = e.get_refusals;
        for count in [
            e.unanswered,
            g.busy,
            g.peer,
            g.table,
            g.reads,
            g.deadline,
            g.followers,
        ] {
            w.u32(count.map_or(u32::MAX, |count| count.min(COUNT_MOST)));
        }
    }
    debug_assert!(w.at == N, "the fields cover the entry");
}

/// Bits 3, 4 and 7 of the flags byte: the three-bit code of `cause` and `class`, its low two bits in bits 3 and 4
/// and its high bit in bit 7. The cause `Clock` with no class and a class beside another cause or none have no
/// code of their own: each writes [`REFUSED`].
#[inline(always)]
fn cause_bits(cause: Option<LoadCause>, class: Option<ClockClass>) -> u8 {
    let code = match (cause, class) {
        (Some(LoadCause::Clock), Some(class)) => CLOCK + index(CLOCK_CLASSES, &class),
        (Some(LoadCause::Clock), None) | (_, Some(_)) => REFUSED,
        (cause, None) => code(LOAD_CAUSES, cause.as_ref()),
    };
    (code & 3) << 3 | (code >> 2) << 7
}

/// For `Some(value)` at index `i`, bit `i` stores `value` and bit `i + 4` marks the flag as known. `None` encodes both
/// bits as zero.
fn known_flags(flags: [Option<bool>; 4]) -> u8 {
    let bit = |(at, flag): (usize, Option<bool>)| {
        flag.map_or(0, |value| 1 << (at + 4) | u8::from(value) << at)
    };
    flags
        .into_iter()
        .enumerate()
        .map(bit)
        .fold(0, |byte, bit| byte | bit)
}

/// `Some(r)` starts with byte `1`, followed by the `first_damage` code and the big-endian counts; `None` is
/// [`RETENTION`] zero bytes.
#[inline(always)]
fn retention_bytes<const N: usize>(
    retention: Option<&Retention>,
    witness: Option<bool>,
) -> [u8; RETENTION] {
    let mut out = [0; RETENTION];
    let Some(r) = retention else {
        return out;
    };
    let mut w = Wire {
        bytes: &mut out,
        at: 0,
    };
    w.u8(1 | u8::from(N != ENTRY_9 && witness == Some(true)) << 1);
    w.label(DAMAGES, r.first_damage);
    if N != ENTRY_9 {
        for count in [r.installed, r.omitted, r.expired] {
            let known = count.and_then(|count| u32::try_from(count).ok());
            w.u32(known.unwrap_or(u32::MAX));
        }
        let wide = (r.suffix_wide).map_or(u32::MAX, |count| count.min(EXPIRED_MOST) as u32);
        w.u32(if N >= ENTRY_13 { wide } else { 0 });
    } else {
        for count in [r.installed, r.omitted] {
            w.u64(count.unwrap_or(0));
        }
    }
    w.u64(r.held_units);
    for count in [
        r.failed_units,
        r.unread_units,
        r.suffix_damage,
        r.suffix_tails,
    ] {
        w.u32(count);
    }
    for count in [
        r.suffix_dropped,
        r.suffix_unread,
        r.slot_superseded,
        r.slot_withheld,
    ] {
        w.u64(count);
    }
    debug_assert!(w.at == RETENTION, "the fields cover the account");
    out
}

/// `Err(ReportError::Flag)` unless `valid`.
#[inline(always)]
fn flag(valid: bool) -> Result<(), ReportError> {
    if valid {
        Ok(())
    } else {
        Err(ReportError::Flag)
    }
}

/// `Err(ReportError::Field)` unless `valid`.
#[inline(always)]
fn field(valid: bool) -> Result<(), ReportError> {
    if valid {
        Ok(())
    } else {
        Err(ReportError::Field)
    }
}

/// `value` after its flag byte `present`, `None` for a clear flag. A flag other than 0 and 1, or a clear flag with a
/// nonzero value, refuses.
#[inline(always)]
fn flagged<T: Default + PartialEq>(present: u8, value: T) -> Result<Option<T>, ReportError> {
    flag((present == 1) | ((present == 0) & (value == T::default())))?;
    Ok((present == 1).then_some(value))
}

/// What a decoder does with the entries of a body.
trait Entries {
    /// Decodes the entry `bytes` under the label tables `held`.
    ///
    /// # Errors
    ///
    /// The entry's first failing check in wire order.
    fn take<const N: usize>(
        &mut self,
        bytes: &[u8; N],
        held: &'static Tables,
    ) -> Result<(), ReportError>;
}

/// Keeps every entry, in order. An entry whose fields refuse stays, partly decoded, as the last one.
impl Entries for Vec<VolumeEntry> {
    #[inline(always)]
    fn take<const N: usize>(
        &mut self,
        bytes: &[u8; N],
        held: &'static Tables,
    ) -> Result<(), ReportError> {
        let at = self.len();
        self.push(take_identity(bytes)?);
        take_fields(bytes, held, &mut self[at])
    }
}

/// Checks each entry and keeps none: a writer's check of the body it encoded.
struct Discard;

impl Entries for Discard {
    #[inline(always)]
    fn take<const N: usize>(
        &mut self,
        bytes: &[u8; N],
        held: &'static Tables,
    ) -> Result<(), ReportError> {
        VolumeEntry::decode_in(bytes, held).map(drop)
    }
}

/// Decodes a body that [`Reader::accept`] authenticated.
///
/// # Errors
///
/// The first failing check in layout order.
fn decode_body(body: &[u8]) -> Result<HostReport, ReportError> {
    let mut entries = Vec::with_capacity(MAX_ENTRIES.min(body.len() / ENTRY_9));
    let report = decode(body, &mut entries)?;
    Ok(HostReport { entries, ..report })
}

/// The bytes of a body between its writer and its first entry: the sequence, the seal time, the entry count, the
/// zero byte and the host part.
const SEALED_LEN: usize = HEADER_LEN + HOST_10 - WRITER_END;
/// The end of the writer in a body: the magic, the schema, the host and the boot.
const WRITER_END: usize = 4 + 2 + 8 + 16;

/// Decodes a body, passing each entry to `entries` in order; the report it returns holds no entries.
///
/// # Errors
///
/// The first failing check in layout order.
fn decode(body: &[u8], entries: &mut impl Entries) -> Result<HostReport, ReportError> {
    let count = layout(body, 0)?;
    let schema = schema_of(body)?;
    let mut r = Bytes::open(body, MAGIC, schema)?;
    let writer = take_writer(&mut r)?;
    // The layout check fixed the bytes after the writer at the rest of the header, the host part and the header's
    // entry count of entries.
    let (sealed, rest) =
        r.0.split_first_chunk::<SEALED_LEN>()
            .ok_or(ReportError::Length)?;
    let mut report = take_host(schema, writer, sealed)?;
    match schema {
        9 => take_entries::<ENTRY_9, 9>(rest.as_chunks().0, entries)?,
        10 => take_entries::<ENTRY_10, 10>(rest.as_chunks().0, entries)?,
        11..=17 => {
            let (bytes, rest) = rest.split_first_chunk().ok_or(ReportError::Length)?;
            report.host.other_version_frames = take_count(bytes)?;
            match schema {
                11 => take_entries::<ENTRY_11, 11>(rest.as_chunks().0, entries)?,
                _ => {
                    let (bytes, rest) = rest.split_first_chunk().ok_or(ReportError::Length)?;
                    report.host.other_version_statuses = take_count(bytes)?;
                    // Schemas 13 and 14 share the entry's bytes and differ in the table of the recovery check.
                    match schema {
                        12 => take_entries::<ENTRY_12, 12>(rest.as_chunks().0, entries)?,
                        13 => take_entries::<ENTRY_13, 13>(rest.as_chunks().0, entries)?,
                        14 => take_entries::<ENTRY_13, 14>(rest.as_chunks().0, entries)?,
                        _ => {
                            let (bytes, rest) =
                                rest.split_first_chunk().ok_or(ReportError::Length)?;
                            report.host.unstarted_owners = take_count(bytes)?;
                            match schema {
                                15 => take_entries::<ENTRY_15, 15>(rest.as_chunks().0, entries)?,
                                _ => {
                                    let rest = match schema {
                                        16 => rest,
                                        _ => {
                                            let (bytes, rest) = rest
                                                .split_first_chunk()
                                                .ok_or(ReportError::Length)?;
                                            report.host.detector.declared = take_gauge(bytes)?;
                                            rest
                                        }
                                    };
                                    let (own, seconds) = (rest.split_at_checked(count * ENTRY_16))
                                        .ok_or(ReportError::Length)?;
                                    let own = own.as_chunks().0;
                                    match schema {
                                        16 => take_entries::<ENTRY_16, 16>(own, entries)?,
                                        _ => take_entries::<ENTRY_16, 17>(own, entries)?,
                                    }
                                    let seconds = seconds.as_chunks().0;
                                    report.second_owners = take_second_owners(seconds, own)?;
                                }
                            }
                        }
                    }
                }
            }
        }
        found => return Err(ReportError::Schema { found }),
    }
    Ok(report)
}

fn take_count(bytes: &[u8; 9]) -> Result<Option<u64>, ReportError> {
    Fields { bytes, at: 0 }.count()
}

fn take_gauge(bytes: &[u8; GAUGE]) -> Result<Gauge, ReportError> {
    Fields { bytes, at: 0 }.gauge()
}

/// The report of `writer` whose sequence, seal time and host part are in `sealed`, with no entries.
///
/// # Errors
///
/// The first failing check in layout order.
fn take_host(
    schema: u16,
    writer: WriterId,
    sealed: &[u8; SEALED_LEN],
) -> Result<HostReport, ReportError> {
    let t = tables(schema);
    let mut f = Fields {
        bytes: sealed,
        at: 0,
    };
    let sequence = f.u64();
    field(sequence >= 1)?;
    let sealed_at_us = f.u64();
    let [_, seconds] = f.bytes();
    flag(schema >= 16 || seconds == 0)?;
    let build = BuildIdentity {
        era: f.u32(),
        digest: flagged(f.u8(), f.bytes())?,
    };
    let headroom = Headroom {
        ram: f.gauge()?,
        cpu_load: f.gauge()?,
        iops: f.gauge()?,
        bandwidth: f.gauge()?,
        attachments: f.gauge()?,
        workers: f.gauge()?,
        recovery: f.gauge()?,
    };
    let health = f.label(t.health)?;
    let (peers, self_suspect_us, nominations) = (f.members()?, f.count()?, f.count()?);
    let producer_missing = f.members()?;
    let recovery_io = f.gauge()?;
    let stated = f.bytes::<INSTANCE_FIELD>();
    let instance = InstanceId::from_field(&stated);
    field(instance.is_some() || stated == [0; INSTANCE_FIELD])?;
    let detector = Detector {
        peers,
        self_suspect_us,
        nominations,
        clock: f.label(t.clock_trust)?,
        declared: Gauge::Unavailable,
    };
    let entries_refused = f.count()?;
    debug_assert!(f.at == SEALED_LEN, "the fields cover the host part");
    Ok(HostReport {
        schema,
        writer,
        sequence,
        sealed_at_us,
        host: HostState {
            build,
            headroom,
            health,
            detector,
            producer_missing,
            recovery_io,
            instance,
            entries_refused,
            other_version_frames: None,
            other_version_statuses: None,
            unstarted_owners: None,
        },
        entries: Vec::new(),
        second_owners: Vec::new(),
    })
}

/// Decodes the entries `chunks` of one body in order, passing each to `entries`. The loop is its own function, so
/// its registers hold one entry's fields and none of the host part.
///
/// # Errors
///
/// The first failing check in layout order; an entry that names the volume of an earlier one refuses after its own
/// fields.
#[inline(never)]
fn take_entries<const N: usize, const S: u16>(
    chunks: &[[u8; N]],
    entries: &mut impl Entries,
) -> Result<(), ReportError> {
    const { assert!(matches!(entry_len(S), Some(len) if len == N)) };
    let mut slots = [0; 8 * MAX_ENTRIES];
    for at in 0..chunks.len() {
        entries.take(&chunks[at], const { tables(S) })?;
        if !first_volume(&mut slots, chunks, at) {
            return Err(ReportError::Field);
        }
    }
    Ok(())
}

#[inline(never)]
fn take_second_owners(
    chunks: &[[u8; SECOND_LEN]],
    own: &[[u8; ENTRY_16]],
) -> Result<Vec<SecondOwner>, ReportError> {
    let hold = |held: bool, refusal| (held.then_some(())).ok_or(ReportError::SecondOwner(refusal));
    let mut owners: Vec<SecondOwner> = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        let [entry, ranges, index] = field_at(chunk, 0);
        let beside = (own.get(usize::from(entry)))
            .ok_or(ReportError::SecondOwner(SecondOwnerRefusal::Entry))?;
        hold(
            owners.last().is_none_or(|last| last.entry < entry),
            SecondOwnerRefusal::Order,
        )?;
        hold(ranges == 2, SecondOwnerRefusal::Ranges)?;
        hold(index == 1, SecondOwnerRefusal::Index)?;
        let mut bytes = [0; ENTRY_16];
        bytes[..VOLUME].copy_from_slice(&beside[..VOLUME]);
        bytes[VOLUME..].copy_from_slice(&chunk[3..]);
        let shard = u32_at(&bytes, VOLUME);
        let taken = own.iter().any(|entry| u32_at(entry, VOLUME) == shard)
            || (owners.iter()).any(|earlier| earlier.reading.shard.get() == shard);
        hold(!taken, SecondOwnerRefusal::Shard)?;
        owners.push(SecondOwner {
            entry,
            ranges,
            index,
            reading: VolumeEntry::decode_in(&bytes, const { tables(16) })?,
        });
    }
    Ok(owners)
}

/// Records the volume field of `entries[at]` in `slots`, or returns false when an earlier entry holds the same
/// field. `slots` is an open-addressing table of the fields of every entry before `at`, each slot 0 or one past the
/// position of the entry stored there; `at` is below [`MAX_ENTRIES`], so at most an eighth of the slots fill and a
/// probe sequence always reaches an empty slot. A decoded volume field is canonical, so two entries name one volume
/// exactly when their fields are equal.
#[inline(always)]
fn first_volume<const N: usize>(
    slots: &mut [u8; 8 * MAX_ENTRIES],
    entries: &[[u8; N]],
    at: usize,
) -> bool {
    let field = &entries[at][..VOLUME];
    let word = |from: usize| u64::from_le_bytes(field_at(field, from));
    let mixed = (word(0) ^ word(7).rotate_left(21) ^ word(VOLUME - 8).rotate_left(42))
        .wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut slot = (mixed >> 54) as usize;
    while let Some(seen) = usize::from(slots[slot]).checked_sub(1) {
        if entries[seen][..VOLUME] == *field {
            return false;
        }
        slot = (slot + 1) % slots.len();
    }
    slots[slot] = at as u8 + 1;
    true
}

/// The writer after the schema: a nonzero host and a nonzero boot.
fn take_writer(r: &mut Bytes<'_>) -> Result<WriterId, ReportError> {
    let (host, boot) = (Host::new(r.u64()?), r.take()?);
    host.filter(|_| boot != [0; 16])
        .map(|host| WriterId { host, boot })
        .ok_or(ReportError::Writer)
}

/// The `N` bytes of `bytes` from `at`.
#[inline(always)]
pub(crate) fn field_at<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    let mut field = [0; N];
    field.copy_from_slice(&bytes[at..at + N]);
    field
}

#[inline(always)]
pub(crate) fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(field_at(bytes, at))
}

#[inline(always)]
pub(crate) fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_be_bytes(field_at(bytes, at))
}

/// Writes `bytes` over `out` from `at`.
#[inline(always)]
pub(crate) fn put(out: &mut [u8], at: usize, bytes: &[u8]) {
    out[at..at + bytes.len()].copy_from_slice(bytes);
}

/// Reads the fields of `N` bytes in wire order and refuses at a field's first failing check. Every method is
/// inlined into its decoder, where each field's offset is a constant.
struct Fields<'a, const N: usize> {
    bytes: &'a [u8; N],
    /// The offset of the next field.
    at: usize,
}

impl<const N: usize> Fields<'_, N> {
    /// The offset of the next field, `len` bytes long.
    #[inline(always)]
    fn next(&mut self, len: usize) -> usize {
        let at = self.at;
        self.at += len;
        at
    }

    #[inline(always)]
    fn u8(&mut self) -> u8 {
        self.bytes[self.next(1)]
    }

    #[inline(always)]
    fn u32(&mut self) -> u32 {
        u32_at(self.bytes, self.next(4))
    }

    #[inline(always)]
    fn u64(&mut self) -> u64 {
        u64_at(self.bytes, self.next(8))
    }

    #[inline(always)]
    fn bytes<const M: usize>(&mut self) -> [u8; M] {
        field_at(self.bytes, self.next(M))
    }

    /// The optional label of a code byte: `None` for 0, else the value one before the code in `table`. A code past
    /// the table refuses.
    #[inline(always)]
    fn label<T: Copy>(&mut self, table: &[T]) -> Result<Option<T>, ReportError> {
        let at = usize::from(self.u8());
        flag(at <= table.len())?;
        Ok(at.checked_sub(1).map(|at| table[at]))
    }

    /// The label of a code byte of a table without an absent code. A code past the table refuses.
    #[inline(always)]
    fn pick<T: Copy>(&mut self, table: &[T]) -> Result<T, ReportError> {
        let at = usize::from(self.u8());
        flag(at < table.len())?;
        Ok(table[at])
    }

    /// A flag byte and a 64-bit value, as [`flagged`] reads them.
    #[inline(always)]
    fn count(&mut self) -> Result<Option<u64>, ReportError> {
        flagged(self.u8(), self.u64())
    }

    /// A gauge: a flag byte, `used` and `limit`. A flag other than 0 and 1, or a clear flag with a nonzero value,
    /// refuses as a flag, and a set flag refuses as a field when `used` exceeds `limit` or `limit` is zero.
    #[inline(always)]
    fn gauge(&mut self) -> Result<Gauge, ReportError> {
        let (flag_byte, used, limit) = (self.u8(), self.u64(), self.u64());
        let present = flag_byte == 1;
        flag(present | ((flag_byte == 0) & ((used | limit) == 0)))?;
        let gauge = Gauge::known(used, if present { limit } else { 0 });
        field(!present | (gauge != Gauge::Unavailable))?;
        Ok(gauge)
    }

    /// A member count: a flag byte, `used` and `limit`. A flag other than 0 and 1, or a clear flag with a nonzero
    /// value, refuses as a flag, and a set flag refuses as a field when `used` exceeds `limit`.
    #[inline(always)]
    fn members(&mut self) -> Result<Members, ReportError> {
        let (flag_byte, used, limit) = (self.u8(), self.u64(), self.u64());
        let present = flag_byte == 1;
        flag(present | ((flag_byte == 0) & ((used | limit) == 0)))?;
        field(!present | (used <= limit))?;
        Ok(match present {
            true => Members::Known { used, limit },
            false => Members::Unavailable,
        })
    }
}

/// The entry that `e` names by its volume and shard, with every other field absent or unavailable until
/// [`take_fields`] decodes it.
#[inline(always)]
fn take_identity<const N: usize>(e: &[u8; N]) -> Result<VolumeEntry, ReportError> {
    let field = e
        .first_chunk()
        .expect("an entry begins with its volume field");
    let volume = VolumeId::from_field(field).ok_or(ReportError::Field)?;
    let shard = Shard::new(u32_at(e, VOLUME)).ok_or(ReportError::Field)?;
    Ok(VolumeEntry::unobserved(volume, shard))
}

/// Decodes the fields of the entry `e` after its volume and shard into `out`, checking them in wire order. Each
/// field is written into `out` once its bytes are read, the recovery status once its last part is, and a refusal
/// returns at the first failing check, which leaves the fields after it as they were.
#[inline(always)]
fn take_fields<const N: usize>(
    e: &[u8; N],
    t: &'static Tables,
    out: &mut VolumeEntry,
) -> Result<(), ReportError> {
    const { assert!(formed(N)) };
    let mut f = Fields {
        bytes: e,
        at: VOLUME + 4,
    };
    out.role = f.label(t.roles)?;
    let (g, a) = (f.u32(), f.u32());
    let tenure = ShardGeneration::new(g.into()).zip(ActivatedEpoch::new(a));
    out.tenure = tenure;
    field(tenure.is_some() | ((g, a) == (0, 0)))?;
    out.volume_state = f.label(t.states)?;
    let serving = f.label(t.serving)?;
    out.serving = serving;
    let flags = f.u8();
    let cause = (flags >> 3) & 3 | (flags >> 7) << 2;
    flag((cause != REFUSED) & (serving.is_some() | (flags & 0x27 == 0)))?;
    (out.load_cause, out.clock_class) = match cause {
        0 => (None, None),
        code if code < CLOCK => (Some(LOAD_CAUSES[usize::from(code) - 1]), None),
        code => (
            Some(LoadCause::Clock),
            Some(CLOCK_CLASSES[usize::from(code - CLOCK)]),
        ),
    };
    out.withheld = flags & 1 != 0;
    out.quarantine = flags & 2 != 0;
    out.flip = flags & 4 != 0;
    out.spent = flags & 0x20 != 0;
    let withdrawal = f.label(t.withdrawals)?;
    out.withdrawal = withdrawal;
    let withdrawn = matches!(
        serving,
        Some(serving::State::Withdrawn | serving::State::Closed)
    );
    let paired = withdrawal.is_none_or(|label| withdrawn & (label.requests_flip() == out.flip));
    field(paired)?;
    out.refusal = f.label(t.refusals)?;
    out.enumeration = f.pick(t.enumerations)?;
    out.watermark = f.pick(t.watermarks)?;
    out.report_age_us = f.count()?;
    out.own_records = flagged(f.u8(), f.u32())?;
    let present = f.u8();
    let listed = NamedCheckpoint {
        slot: f.u32(),
        session: f.u64(),
        capture: f.u32(),
        units: f.u32(),
    };
    let checkpoint = flagged(present, listed)?;
    out.checkpoint = checkpoint;
    let age = f.count()?;
    out.checkpoint_age_us = age;
    field(checkpoint.is_some() | age.is_none())?;
    let (refused, abandoned) = (f.count()?, f.count()?);
    let side_list = flags & 0x40 != 0;
    flag(!side_list | abandoned.is_some_and(|count| count > 0))?;
    out.captures = Captures {
        refused,
        abandoned,
        side_list,
    };
    let status = f.label(t.exits)?;
    let operation: [u8; 16] = f.bytes();
    flag(status.is_some() | (operation == [0; 16]))?;
    let exit = status
        .zip(ExitOperation::new(operation))
        .map(|(status, operation)| Exit { operation, status });
    out.exit = exit;
    field(status.is_none() | exit.is_some())?;
    let pressure = Pressure {
        frontier: f.gauge()?,
        ancestry: f.gauge()?,
        quarantine: f.gauge()?,
        full: f.gauge()?,
    };
    out.pressure = pressure;
    field(match pressure.full {
        Gauge::Known { limit, .. } => limit.get() == HISTORY_RESOURCES,
        Gauge::Unavailable => true,
    })?;
    out.registrants = f.label(t.registrants)?;
    out.hold = f.label(t.holds)?;
    out.readiness = f.label(t.readiness)?;
    out.metadata = f.label(t.metadata)?;
    out.load_refusal = f.label(t.load_refusals)?;
    field(out.load_cause.is_none() | out.load_refusal.is_some())?;
    let kind = f.label(t.kinds)?;
    let outcome = f.label(t.outcomes)?;
    let check = f.label(t.checks)?;
    let next = f.label(t.nexts)?;
    let store = f.label(t.stores)?;
    let refusing = matches!(outcome, None | Some(RecoveryOutcome::Refused));
    field(refusing | ((check, next, store) == (None, None, None)))?;
    field(store.is_none() | check.is_some())?;
    out.phase = f.label(t.phases)?;
    out.ended = f.label(t.endings)?;
    let more = f.u8();
    let (values, known) = (more & 0x0F, more >> 4);
    flag(values & !known == 0)?;
    let known_flag = |bit: u8| (known >> bit & 1 == 1).then_some(values >> bit & 1 == 1);
    out.named = known_flag(0);
    out.roll_due = known_flag(1);
    out.roll_active = known_flag(2);
    out.publication_due = known_flag(3);
    let attempts = flagged(f.u8(), f.u32())?;
    let age_us = f.count()?;
    let unlabelled = (outcome, check, next, store) == (None, None, None, None);
    field(kind.is_some() | (unlabelled & age_us.is_none()))?;
    out.recovery = Recovery {
        kind,
        outcome,
        check,
        next,
        store,
        attempts,
        age_us,
    };
    let times = RecoveryTimes {
        loaded_us: f.count()?,
        live_us: f.count()?,
        first_hit_us: f.count()?,
        retained_us: f.count()?,
        fill_us: f.count()?,
    };
    let ordered =
        |early: Option<u64>, later: Option<u64>| early.zip(later).is_none_or(|(a, b)| a <= b);
    out.times = times;
    let live = times.live_us.or(times.retained_us);
    field(
        ordered(times.loaded_us, live)
            & ordered(live, times.first_hit_us)
            & ordered(live, times.fill_us)
            & (times.live_us.zip(times.retained_us))
                .is_none_or(|(live, retained)| live == retained),
    )?;
    (out.retention, out.witness) = take_retention::<N>(&f.bytes(), t.damages)?;
    let suffix = Backlog {
        blocks: f.gauge()?,
        flush_lag_us: f.count()?,
    };
    let empty = matches!(suffix.blocks, Gauge::Known { used: 0, .. });
    out.suffix = suffix;
    field(!empty | suffix.flush_lag_us.is_none_or(|lag| lag == 0))?;
    out.recovery_io = RecoveryIo {
        peak: f.gauge()?,
        saturated: f.count()?,
    };
    out.attaches = f.gauge()?;
    out.store = StoreOutcomes {
        unknown: f.count()?,
        unavailable: f.count()?,
        refused: f.count()?,
        log: f.count()?,
    };
    out.coverage = Coverage {
        saturated: f.gauge()?,
        largest: f.gauge()?,
    };
    out.invalidations = f.gauge()?;
    out.read_defects = f.count()?;
    out.served = f.count()?;
    out.absent_pairs = f.count()?;
    if N != ENTRY_9 {
        let status = f.label(t.exits)?;
        let operation: [u8; 16] = f.bytes();
        let (g, a) = (f.u32(), f.u32());
        let withdrawal = f.label(t.withdrawals)?;
        let rest = (operation == [0; 16]) & ((g, a) == (0, 0)) & withdrawal.is_none();
        flag(status.is_some() | rest)?;
        let tenure = ShardGeneration::new(g.into()).zip(ActivatedEpoch::new(a));
        let ended = (status.zip(ExitOperation::new(operation)).zip(tenure)).map(
            |((status, operation), tenure)| EndedExit {
                exit: Exit { operation, status },
                tenure,
                withdrawal,
            },
        );
        out.ended_exit = ended;
        field(status.is_none() | ended.is_some())?;
        field(status.is_none_or(withdrew))?;
    }
    if N >= ENTRY_11 {
        let disputed = [f.bytes(), f.bytes()].map(u16::from_be_bytes);
        match out.retention.as_mut() {
            Some(kept) => {
                [kept.disputed_units, kept.disputed_blocks] =
                    disputed.map(|count| (count != u16::MAX).then_some(count));
                let [units, blocks] = [kept.disputed_units, kept.disputed_blocks];
                field(
                    units.is_none_or(|count| u32::from(count) <= kept.unread_units)
                        & blocks.is_none_or(|count| u64::from(count) <= kept.suffix_unread),
                )?;
            }
            None => flag(disputed == [0, 0])?,
        }
    }
    if N >= ENTRY_12 {
        out.missed = f.count()?;
        out.evicted = f.count()?;
        out.reports_late = flagged(f.u8(), f.u32())?;
        [out.read_errors, out.write_errors] =
            [f.u8(), f.u8()].map(|count| (count != u8::MAX).then_some(count));
    }
    if N >= ENTRY_13 {
        let counts = [f.u32(), f.u32(), f.u32(), f.u32(), f.u32()];
        let [
            read_failed,
            write_failed,
            holds_refused,
            members,
            free_slots,
        ] = counts.map(|count| (count != u32::MAX).then_some(count));
        (out.read_failed, out.write_failed, out.holds_refused) =
            (read_failed, write_failed, holds_refused);
        let level = |byte: Option<u8>, wide: Option<u32>| {
            (byte.zip(wide)).is_none_or(|(byte, wide)| u32::from(byte) == wide.min(254))
        };
        field(level(out.read_errors, read_failed) & level(out.write_errors, write_failed))?;
        let free_units = f.gauge()?;
        let floor = f.u8();
        let (value, known) = (floor & 0x0F, floor >> 4);
        flag(value & !known == 0 && known <= 1)?;
        out.holdings = Holdings {
            members,
            free_slots,
            free_units,
            slots_floor: (known == 1).then_some(value == 1),
        };
    }
    if N >= ENTRY_15 {
        out.connect_us = f.count()?;
        let counts = [
            f.u32(),
            f.u32(),
            f.u32(),
            f.u32(),
            f.u32(),
            f.u32(),
            f.u32(),
            f.u32(),
            f.u32(),
        ];
        let [
            journal,
            class,
            slots,
            runs,
            retired,
            client,
            other,
            fills_waiting,
            store_silent,
        ] = counts.map(|count| (count != u32::MAX).then_some(count));
        out.put_refusals = PutRefusals {
            journal,
            class,
            slots,
            runs,
            retired,
            client,
            other,
        };
        (out.fills_waiting, out.store_silent) = (fills_waiting, store_silent);
        let times = [f.u64(), f.u64(), f.u64(), f.u64()];
        let (grown, present) = (f.u64(), f.u8());
        let (timed, grew) = (present & 1 != 0, present & 2 != 0);
        flag(present <= 3 && (timed || times == [0; 4]) && (grew || grown == 0))?;
        let [
            volume_iops_us,
            volume_throughput_us,
            instance_iops_us,
            instance_throughput_us,
        ] = times;
        out.exceeded = timed.then_some(Exceeded {
            volume_iops_us,
            volume_throughput_us,
            instance_iops_us,
            instance_throughput_us,
        });
        out.grown_bytes = grew.then_some(grown);
    }
    if N >= ENTRY_16 {
        let counts = [
            f.u32(),
            f.u32(),
            f.u32(),
            f.u32(),
            f.u32(),
            f.u32(),
            f.u32(),
        ];
        let [unanswered, busy, peer, table, reads, deadline, followers] =
            counts.map(|count| (count != u32::MAX).then_some(count));
        out.unanswered = unanswered;
        out.get_refusals = GetRefusals {
            busy,
            peer,
            table,
            reads,
            deadline,
            followers,
        };
    }
    debug_assert!(f.at == N, "the fields cover the entry");
    let hold = (out.recovery.outcome, out.recovery.next)
        == (Some(RecoveryOutcome::Refused), Some(RecoveryNext::Hold));
    let reserved = out.phase == Some(Phase::Held) && out.tenure.is_some() && hold;
    field(!reserved || out.held_shape().is_some())
}

/// The retention account in `bytes`. An absent account uses the all-zero encoding. A present account's first damage
/// matches its unit counts: `None` requires `failed_units == 0` and `unread_units == 0`. `Unread` requires
/// `unread_units > 0`, and at `ENTRY_9` and `ENTRY_10` also `failed_units == 0`. `Header`, `Chunk` and `Units`
/// require `failed_units > 0`. `Content` accepts any counts.
#[inline(always)]
fn take_retention<const N: usize>(
    bytes: &[u8; RETENTION],
    damages: &'static [Damage],
) -> Result<(Option<Retention>, Option<bool>), ReportError> {
    let mut f = Fields { bytes, at: 0 };
    let first = f.u8();
    let witness = (N != ENTRY_9 && first == 3).then_some(true);
    let present = u8::from(first == 1 || witness.is_some());
    flag(present == 1 || (first == 0 && bytes[1..] == [0; RETENTION - 1]))?;
    let first_damage = f.label(damages)?;
    let (installed, omitted, expired, suffix_wide) = match N {
        ENTRY_9 => (Some(f.u64()), Some(f.u64()), None, None),
        _ => {
            let counts = [f.u32(), f.u32(), f.u32(), f.u32()];
            flag(N >= ENTRY_13 || counts[3] == 0)?;
            let [installed, omitted, expired, wide] =
                counts.map(|count| (count != u32::MAX).then_some(u64::from(count)));
            let wide = if N >= ENTRY_13 { wide } else { None };
            (installed, omitted, expired, wide)
        }
    };
    let wide = N >= ENTRY_11;
    field(
        wide || omitted
            .zip(expired)
            .is_none_or(|(omitted, expired)| expired <= omitted),
    )?;
    let held_units = f.u64();
    let (failed_units, unread_units) = (f.u32(), f.u32());
    field(match first_damage {
        None => (failed_units | unread_units) == 0,
        Some(Damage::Content) => true,
        Some(Damage::Unread) => (unread_units != 0) & (wide || failed_units == 0),
        Some(Damage::Header | Damage::Chunk | Damage::Units) => failed_units != 0,
    })?;
    let retention = Retention {
        first_damage,
        installed,
        omitted,
        expired,
        held_units,
        failed_units,
        unread_units,
        disputed_units: None,
        disputed_blocks: None,
        suffix_damage: f.u32(),
        suffix_tails: f.u32(),
        suffix_dropped: f.u64(),
        suffix_unread: f.u64(),
        suffix_wide,
        slot_superseded: f.u64(),
        slot_withheld: f.u64(),
    };
    debug_assert!(f.at == RETENTION, "the fields cover the account");
    Ok(((present == 1).then_some(retention), witness))
}

/// The sequence and pacing of one writer's sealed records, and the header and tag they share: a magic, a schema, the
/// writer host and boot, the sequence, the seal time, a part count and a zero byte, then the body, then the tag over
/// a 16-byte domain label and every byte before it (WRITER-SEQUENCE).
#[derive(Debug)]
pub(crate) struct Envelope {
    id: WriterId,
    period_us: NonZeroU64,
    next: u64,
    next_due: u64,
    /// The highest seal time stamped so far.
    sealed_at_us: u64,
}

/// The header values of the record an [`Envelope`] seals next, and the state it advances to after the seal.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Slot {
    sequence: u64,
    sealed_at_us: u64,
    next_due: u64,
}

impl Envelope {
    /// An envelope for `id` that seals its first record with sequence 1.
    pub(crate) fn new(id: WriterId, period_us: NonZeroU64) -> Self {
        Self {
            id,
            period_us,
            next: 1,
            next_due: 0,
            sealed_at_us: 0,
        }
    }

    /// The slot of the next record, sealed at `sealed_at_us` on the wall clock and `elapsed_us` on the pacing clock,
    /// when the record `fits` its writer's bounds; the stamp is the higher of `sealed_at_us` and the previous stamp.
    ///
    /// # Errors
    ///
    /// `slot` checks the pacing deadline ([`SealError::Early`]), then `fits` ([`SealError::Entries`]), then
    /// sequence and deadline overflow ([`SealError::Exhausted`]).
    pub(crate) fn slot(
        &self,
        fits: bool,
        sealed_at_us: u64,
        elapsed_us: u64,
    ) -> Result<Slot, SealError> {
        if elapsed_us < self.next_due {
            return Err(SealError::Early);
        }
        if !fits {
            return Err(SealError::Entries);
        }
        self.next.checked_add(1).ok_or(SealError::Exhausted)?;
        let next_due = elapsed_us
            .checked_add(self.period_us.get())
            .ok_or(SealError::Exhausted)?;
        Ok(Slot {
            sequence: self.next,
            sealed_at_us: sealed_at_us.max(self.sealed_at_us),
            next_due,
        })
    }

    /// The [`HEADER_LEN`] header bytes of the record in `slot` under `magic` and `schema`, with `parts` parts.
    pub(crate) fn header(
        &self,
        magic: &[u8; 4],
        schema: u16,
        slot: Slot,
        parts: usize,
    ) -> [u8; HEADER_LEN] {
        let mut header = [0; HEADER_LEN];
        let mut w = Wire {
            bytes: &mut header,
            at: 0,
        };
        w.put(*magic);
        w.put(schema.to_be_bytes());
        w.u64(self.id.host.get());
        w.put(self.id.boot);
        w.u64(slot.sequence);
        w.u64(slot.sealed_at_us);
        w.put([parts as u8, 0]);
        debug_assert!(w.at == HEADER_LEN, "the fields cover the header");
        header
    }

    /// Appends the tag under `key` and `domain` to `body`, the record of `slot`, and advances the sequence, the next
    /// due time and the stamp. The caller checks the body with its decoder first, so a refused body advances nothing.
    pub(crate) fn close(
        &mut self,
        key: &[u8; 32],
        domain: &[u8; 16],
        mut body: Vec<u8>,
        slot: Slot,
    ) -> Vec<u8> {
        let tag = sha256::tag(key, domain, &body);
        body.extend_from_slice(&tag);
        self.next = slot.sequence + 1;
        self.next_due = slot.next_due;
        self.sealed_at_us = slot.sealed_at_us;
        body
    }
}

/// Seals one host's reports under its report key, at most one per period, with sequences from 1.
pub struct Writer {
    key: ReportKey,
    envelope: Envelope,
    carried: Vec<Carried>,
}

/// `Carried` pairs a sealed entry's cold-fallback record with an attach target: `generation` comes from the entry's
/// tenure, `owner` is the writer's host, and `attempts` is `epoch.get() / 2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Carried {
    volume: VolumeId,
    shard: Shard,
    reported: FellBack,
    attach: Target,
}

impl Carried {
    fn of(host: Host, entry: &VolumeEntry) -> Option<Self> {
        let (generation, epoch) = entry.tenure?;
        Some(Self {
            volume: entry.volume,
            shard: entry.shard,
            reported: entry.fell_back()?,
            attach: Target {
                generation,
                owner: host,
                attempts: epoch.get() / 2,
            },
        })
    }

    pub fn volume(&self) -> VolumeId {
        self.volume
    }

    pub fn shard(&self) -> Shard {
        self.shard
    }
}

impl core::fmt::Debug for Writer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Writer")
            .field("envelope", &self.envelope)
            .finish_non_exhaustive()
    }
}

impl Writer {
    /// A writer for `host` under the report key derived from `host_key` and a boot nonce drawn from the operating
    /// system.
    ///
    /// # Errors
    ///
    /// The draw's error.
    pub fn new(
        host: Host,
        host_key: &[u8; 32],
        period_us: NonZeroU64,
    ) -> Result<Self, EntropyError> {
        let boot = nonce_from(os_entropy)?;
        Ok(Self {
            key: ReportKey::derive(host_key),
            envelope: Envelope::new(WriterId { host, boot }, period_us),
            carried: Vec::new(),
        })
    }

    pub fn due_at(&self) -> u64 {
        self.envelope.next_due
    }

    /// The body of this writer's report of `host` and `entries` in `slot`: every byte before the tag, in a buffer
    /// with room for the tag.
    fn encode(
        &self,
        host: &HostState,
        entries: &[VolumeEntry],
        second_owners: &[SecondOwner],
        slot: Slot,
    ) -> Vec<u8> {
        let mut out = self.encode_as::<ENTRY_LEN>(SCHEMA, host, entries, slot);
        out[HEADER_LEN - 1] = second_owners.len() as u8;
        out.reserve(second_owners.len() * SECOND_LEN + TAG_LEN);
        for second in second_owners {
            out.extend([second.entry, second.ranges, second.index]);
            out.extend_from_slice(&entry_bytes::<ENTRY_LEN>(&second.reading)[VOLUME..]);
        }
        out
    }

    fn encode_as<const N: usize>(
        &self,
        schema: u16,
        host: &HostState,
        entries: &[VolumeEntry],
        slot: Slot,
    ) -> Vec<u8> {
        let len = report_len(entries.len(), schema).expect("the writer encodes a schema it reads");
        let mut out = Vec::with_capacity(len);
        out.extend_from_slice(&self.envelope.header(MAGIC, schema, slot, entries.len()));
        out.resize(len - TAG_LEN, 0);
        let (head, rest) = out
            .split_first_chunk_mut::<{ HEADER_LEN + HOST_10 }>()
            .expect("a body holds its header and host part");
        let mut w = Wire {
            bytes: head,
            at: HEADER_LEN,
        };
        w.u32(host.build.era);
        w.u8(u8::from(host.build.digest.is_some()));
        w.put(host.build.digest.unwrap_or([0; 32]));
        let h = host.headroom;
        for gauge in [
            h.ram,
            h.cpu_load,
            h.iops,
            h.bandwidth,
            h.attachments,
            h.workers,
            h.recovery,
        ] {
            w.gauge(gauge);
        }
        let d = host.detector;
        w.label(HEALTH, host.health);
        w.members(d.peers);
        w.count(d.self_suspect_us);
        w.count(d.nominations);
        w.members(host.producer_missing);
        w.gauge(host.recovery_io);
        w.put(host.instance.map_or([0; INSTANCE_FIELD], |id| id.field()));
        w.label(CLOCK_TRUST, d.clock);
        w.count(host.entries_refused);
        debug_assert!(
            w.at == HEADER_LEN + HOST_10,
            "the fields cover the host part"
        );
        let behind = [
            host.other_version_frames,
            host.other_version_statuses,
            host.unstarted_owners,
        ];
        let counts = match host_len(schema) {
            Some(HOST_10) => 0,
            Some(HOST_11) => 1,
            Some(HOST_12) => 2,
            _ => 3,
        };
        let mut rest = rest;
        for count in &behind[..counts] {
            let (bytes, left) = rest
                .split_first_chunk_mut::<9>()
                .expect("a body holds each count of its schema's host part");
            let mut w = Wire { bytes, at: 0 };
            w.count(*count);
            rest = left;
        }
        if host_len(schema) == Some(HOST_17) {
            let (bytes, left) = rest
                .split_first_chunk_mut::<GAUGE>()
                .expect("a body holds the gauge at the end of its schema's host part");
            Wire { bytes, at: 0 }.gauge(d.declared);
            rest = left;
        }
        // The buffer holds one entry's bytes for each entry after the host part.
        for (bytes, entry) in (rest.as_chunks_mut::<N>().0.iter_mut()).zip(entries) {
            put_entry(entry, bytes);
        }
        out
    }

    /// Seals the next report of `host` and `entries`, then advances the sequence and the next due time.
    /// `sealed_at_us` is wall-clock microseconds since the Unix epoch and only stamps the report; the stamp is the
    /// higher of it and the previous stamp, so a boot's stamps rise with its sequence. `elapsed_us` is a
    /// nondecreasing elapsed clock, such as `CLOCK_BOOTTIME`, and paces the period, so a wall-clock step moves no
    /// seal.
    ///
    /// # Errors
    ///
    /// [`SealError::Early`] before [`SealError::Entries`] before [`SealError::Exhausted`] before
    /// [`SealError::Field`], which names the decoder's refusal of the encoding.
    pub fn seal(
        &mut self,
        host: &HostState,
        entries: &[VolumeEntry],
        sealed_at_us: u64,
        elapsed_us: u64,
    ) -> Result<Vec<u8>, SealError> {
        self.seal_owners(host, entries, &[], sealed_at_us, elapsed_us)
    }

    pub fn seal_owners(
        &mut self,
        host: &HostState,
        entries: &[VolumeEntry],
        second_owners: &[SecondOwner],
        sealed_at_us: u64,
        elapsed_us: u64,
    ) -> Result<Vec<u8>, SealError> {
        let fits = entries.len() + second_owners.len() <= MAX_ENTRIES;
        let slot = (self.envelope).slot(fits, sealed_at_us, elapsed_us)?;
        let placed = second_owners.iter().all(|second| {
            (entries.get(usize::from(second.entry)))
                .is_some_and(|entry| entry.volume == second.reading.volume)
        });
        let unplaced = SealError::Field(ReportError::SecondOwner(SecondOwnerRefusal::Entry));
        placed.then_some(()).ok_or(unplaced)?;
        let bytes = self.encode(host, entries, second_owners, slot);
        // A label its table lacks encodes to code 255, which the decoder refuses. Every other field encodes
        // without loss where each count is at most its field's largest value, so a body the decoder accepts
        // decodes to the report it encodes, except that a count above that largest decodes as it, or as unknown
        // for three counts of a retention account.
        decode(&bytes, &mut Discard).map_err(SealError::Field)?;
        let readings = || {
            entries
                .iter()
                .chain(second_owners.iter().map(|second| &second.reading))
        };
        let stated = readings()
            .all(|e| e.witness != Some(false) && (e.witness.is_none() || e.retention.is_some()));
        field(stated).map_err(SealError::Field)?;
        let host = self.envelope.id.host;
        self.carried = readings()
            .filter_map(|entry| Carried::of(host, entry))
            .collect();
        Ok(self.envelope.close(&self.key.0, DOMAIN, bytes, slot))
    }

    /// The cold-fallback records that the entries of the last sealed report carry.
    pub fn carried(&self) -> &[Carried] {
        &self.carried
    }
}

/// Accepts reports, keeping for each host up to [`BOOTS`] boots with their sequence and seal-time high-waters.
#[derive(Debug, Default)]
pub struct Reader {
    seen: BTreeMap<Host, Vec<KeptBoot>>,
}

/// How a [`Reader`] held the boot of a report it accepted, and the slot it keeps the boot in, below [`BOOTS`]. A
/// kept boot keeps its slot. A boot new to the reader takes the next slot while fewer than [`BOOTS`] boots are
/// kept, and otherwise the slot of the boot it replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootAdmission {
    /// The boot joined the boots the reader keeps with this report.
    New { slot: usize },
    /// The reader already kept the boot, and the report raised the boot's sequence high-water.
    Kept { slot: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeptBoot {
    boot: [u8; 16],
    /// The highest sequence accepted from the boot.
    sequence: u64,
    /// The highest seal time accepted from the boot.
    sealed_at_us: u64,
}

impl Reader {
    /// Authenticates and decodes `bytes` under the report key `key` returns for the writer's host, and records the
    /// sequence. `key` receives the unauthenticated header host, so it must be a bounded local lookup that makes no
    /// remote call and grows no state on a miss. The reader's state changes only on an accepted report.
    ///
    /// # Errors
    ///
    /// In order: [`ReportError::Length`] under 6 bytes, [`ReportError::Magic`], [`ReportError::Schema`] before any
    /// later field is read, [`ReportError::Length`] for a count or length outside the layout, which bounds a
    /// report at [`MAX_LEN`], [`ReportError::Writer`], [`ReportError::Tag`], the body's flag and field checks in
    /// layout order, then [`ReportError::Duplicate`].
    pub fn accept(
        &mut self,
        bytes: &[u8],
        key: impl FnOnce(Host) -> Option<ReportKey>,
    ) -> Result<HostReport, ReportError> {
        self.accept_boot(bytes, key).map(|(report, _)| report)
    }

    /// Accepts `bytes` as [`Reader::accept`] does, and also returns how the reader held the report's boot.
    ///
    /// # Errors
    ///
    /// The errors of [`Reader::accept`], in its order.
    pub fn accept_boot(
        &mut self,
        bytes: &[u8],
        key: impl FnOnce(Host) -> Option<ReportKey>,
    ) -> Result<(HostReport, BootAdmission), ReportError> {
        let layout = |bytes: &[u8]| layout(bytes, TAG_LEN).map(drop);
        let key = |host| key(host).map(|key| key.0);
        let body = authenticated(bytes, (MAGIC, READS, DOMAIN), layout, key)?;
        let report = decode_body(body)?;
        let admission = admit(
            &mut self.seen,
            report.writer,
            report.sequence,
            report.sealed_at_us,
        )?;
        Ok((report, admission))
    }
}

/// The body of `bytes` once its tag verifies: the checks every sealed record's reader makes before it reads a field
/// past the writer (REPORT-AUTHENTICATED). It reads the magic, the schema and the length `layout` checks, then the
/// writer, whose host `key` maps to the record's key, and verifies the tag under that key and `domain` in constant
/// time.
///
/// # Errors
///
/// In order: [`ReportError::Length`] under 6 bytes, [`ReportError::Magic`], [`ReportError::Schema`] before any later
/// field is read, the error `layout` returns, [`ReportError::Length`] under the header and the tag,
/// [`ReportError::Writer`] for a zero writer or a host without a key, and [`ReportError::Tag`].
pub(crate) fn authenticated<'a>(
    bytes: &'a [u8],
    (magic, schemas, domain): (&[u8; 4], (u16, u16), &[u8; 16]),
    layout: impl FnOnce(&[u8]) -> Result<(), ReportError>,
    key: impl FnOnce(Host) -> Option<[u8; 32]>,
) -> Result<&'a [u8], ReportError> {
    if bytes.len() < 6 {
        return Err(ReportError::Length);
    }
    if &bytes[..4] != magic {
        return Err(ReportError::Magic);
    }
    let found = u16::from_be_bytes([bytes[4], bytes[5]]);
    if !(schemas.0..=schemas.1).contains(&found) {
        return Err(ReportError::Schema { found });
    }
    layout(bytes)?;
    if bytes.len() < HEADER_LEN + TAG_LEN {
        return Err(ReportError::Length);
    }
    let (body, tag) = bytes.split_at(bytes.len() - TAG_LEN);
    let writer = take_writer(&mut Bytes(&body[6..]))?;
    let key = key(writer.host).ok_or(ReportError::Writer)?;
    if !bool::from(sha256::tag(&key, domain, body).ct_eq(tag)) {
        return Err(ReportError::Tag);
    }
    Ok(body)
}

/// Records an authenticated record of `writer` with `sequence` and `sealed_at_us` in `seen`, the boots a reader keeps
/// per host (WRITER-SEQUENCE); `seen` changes only when the record is admitted. It returns
/// [`BootAdmission::Kept`] when `seen` already kept the record's boot and [`BootAdmission::New`] otherwise, each
/// with the boot's slot in `seen`.
///
/// # Errors
///
/// [`ReportError::Duplicate`] when the sequence is at or below the boot's high-water, or when [`BOOTS`] boots of the
/// host are kept, the record's boot is not among them and its seal time is at or below the lowest kept seal time.
pub(crate) fn admit(
    seen: &mut BTreeMap<Host, Vec<KeptBoot>>,
    writer: WriterId,
    sequence: u64,
    sealed_at_us: u64,
) -> Result<BootAdmission, ReportError> {
    let boots = seen.entry(writer.host).or_default();
    let at = boots.iter().position(|kept| kept.boot == writer.boot);
    let oldest = boots
        .iter()
        .enumerate()
        .min_by_key(|(_, kept)| kept.sealed_at_us)
        .filter(|_| boots.len() == BOOTS)
        .map(|(at, kept)| (at, kept.sealed_at_us));
    let duplicate = match at {
        Some(at) => boots[at].sequence >= sequence,
        None => oldest.is_some_and(|(_, sealed)| sealed_at_us <= sealed),
    };
    if duplicate {
        return Err(ReportError::Duplicate);
    }
    let arrived = KeptBoot {
        boot: writer.boot,
        sequence,
        sealed_at_us,
    };
    match (at, oldest) {
        (Some(at), _) => {
            let kept = &mut boots[at];
            kept.sealed_at_us = kept.sealed_at_us.max(sealed_at_us);
            kept.sequence = sequence;
            Ok(BootAdmission::Kept { slot: at })
        }
        (None, None) => {
            boots.push(arrived);
            Ok(BootAdmission::New {
                slot: boots.len() - 1,
            })
        }
        (None, Some((oldest, _))) => {
            boots[oldest] = arrived;
            Ok(BootAdmission::New { slot: oldest })
        }
    }
}

/// Follows the last owner-requested exit of one shard's owner host by its operation identity. Its status is an
/// observation of what the owner did and admits nothing. The request's deadline belongs to the owner's planned
/// exit: the owner resumes at it before the withdrawal and records the resume through [`ExitTracker::resumed`].
#[derive(Debug, Clone, Copy)]
pub struct ExitTracker {
    shard: Shard,
    host: Host,
    /// The request, and the shard generation and attempt counter `E` it was received at.
    last: Option<(Exit, (ShardGeneration, u32))>,
    refused: Option<bool>,
}

impl ExitTracker {
    /// A tracker of the exit requests `host` receives as the owner of `shard`.
    pub fn new(shard: Shard, host: Host) -> Self {
        Self {
            shard,
            host,
            last: None,
            refused: None,
        }
    }

    /// Records `operation` as received at the authority's tenure `(g, a)`, with `E = a / 2`; a repeat of the last operation changes
    /// nothing, and another operation replaces it, so a redelivered earlier request replaces a later one.
    pub fn received(&mut self, operation: ExitOperation, authority: &AuthorityReport) {
        if self
            .last
            .is_none_or(|(exit, ..)| exit.operation != operation)
        {
            let exit = Exit {
                operation,
                status: ExitStatus::Received,
            };
            let (g, a) = authority.tenure;
            self.last = Some((exit, (g, a.get() / 2)));
            self.refused = None;
        }
    }

    pub fn transfer_answered(&mut self, refused: bool) {
        self.refused.get_or_insert(refused);
    }

    /// Records that retirement admission refused `operation`, while it is the last request and not ended.
    pub fn refused(&mut self, operation: ExitOperation, stale: Stale) {
        if let Some((exit, ..)) = self
            .last
            .as_mut()
            .filter(|(exit, ..)| exit.operation == operation && !ended(exit))
        {
            exit.status = ExitStatus::Restarting(Restart::Refused(stale));
        }
    }

    /// Records that the owner entered a drain stage for the tracked request, while it is received or draining.
    pub fn draining(&mut self) {
        self.before_withdrawal(ExitStatus::Draining);
    }

    /// Records that the owner resumed in place for `reason`, while the tracked request is received or draining.
    pub fn resumed(&mut self, reason: Resume) {
        self.before_withdrawal(ExitStatus::Resumed(reason));
    }

    /// Records that the tracked request restarts once for `reason`, while it has not ended.
    pub fn restarting(&mut self, reason: Restart) {
        if let Some((exit, ..)) = (self.last.as_mut()).filter(|(exit, ..)| !ended(exit)) {
            exit.status = ExitStatus::Restarting(reason);
        }
    }

    /// Records that the authority withdrew or closed while the tracked request is received or draining.
    pub fn withdrawn(&mut self) {
        self.before_withdrawal(ExitStatus::Withdrawn);
    }

    fn before_withdrawal(&mut self, status: ExitStatus) {
        if let Some((exit, ..)) = (self.last.as_mut()).filter(|(exit, ..)| pending(exit.status)) {
            exit.status = status;
        }
    }

    /// The first matching rule determines an active request's status: a successor record exits it under a withdrawn
    /// or closed authority; a withdrawn or closed authority withdraws a received or draining request; and a record
    /// for the tracked shard at the receipt's generation under the host sets a withdrawn request waiting. Every
    /// other observation preserves the status, however long after the receipt it arrives: an authority that is
    /// neither withdrawn nor closed preserves a received or draining request, and a withdrawn or waiting request
    /// stays until a successor record exits it or [`ExitTracker::restarting`] or [`ExitTracker::refused`] restarts
    /// it.
    pub fn observe(&mut self, authority: &AuthorityReport, shard: Option<&ShardRecord>) {
        self.observe_with(authority, shard, false, false);
    }

    /// [`ExitTracker::observe`] while the owner's planned transfer is outstanding or committed: every record of the
    /// tracked shard at a later `(g, E)` than the receipt's is a successor, whatever host it names, and only a record
    /// at the receipt's `(g, owner, E)` sets a withdrawn request waiting.
    pub fn observe_handoff(&mut self, authority: &AuthorityReport, shard: Option<&ShardRecord>) {
        self.observe_with(authority, shard, true, false);
    }

    pub fn observe_outstanding(
        &mut self,
        authority: &AuthorityReport,
        shard: Option<&ShardRecord>,
    ) {
        self.observe_with(authority, shard, true, self.refused.is_none());
    }

    fn observe_with(
        &mut self,
        authority: &AuthorityReport,
        shard: Option<&ShardRecord>,
        handoff: bool,
        unanswered: bool,
    ) {
        let overtaken = unanswered || self.refused == Some(true);
        let Some((exit, (generation, attempts))) =
            self.last.as_mut().filter(|(exit, ..)| !ended(exit))
        else {
            return;
        };
        let read = shard.filter(|record| record.shard == self.shard);
        // Under a handoff every later `(g, E)` supersedes the withdrawn tenure, a same-host restart's included, and
        // only the receipt's own tenure sets the request waiting.
        let successor = read.is_some_and(|record| {
            record.generation > *generation
                || (record.generation == *generation
                    && record.attempts > *attempts
                    && (handoff || record.owner != self.host))
        });
        let at_receipt = read.is_some_and(|r| {
            (r.generation, r.owner) == (*generation, self.host)
                && (!handoff || r.attempts == *attempts)
        });
        let withdrawn = matches!(
            authority.state,
            serving::State::Withdrawn | serving::State::Closed
        );
        exit.status = match exit.status {
            _ if successor && withdrawn && overtaken => ExitStatus::Overtaken,
            _ if successor && withdrawn => ExitStatus::Exited,
            status if withdrawn && pending(status) => ExitStatus::Withdrawn,
            ExitStatus::Withdrawn if at_receipt => ExitStatus::Waiting,
            status => status,
        };
    }

    pub fn last(&self) -> Option<Exit> {
        self.last.map(|(exit, ..)| exit)
    }
}

/// Whether the request precedes the withdrawal: received, or draining in place.
pub(crate) fn pending(status: ExitStatus) -> bool {
    matches!(status, ExitStatus::Received | ExitStatus::Draining)
}

pub(crate) fn withdrew(status: ExitStatus) -> bool {
    !pending(status) && !matches!(status, ExitStatus::Resumed(_))
}

/// Whether the request ended: it exited, resumed in place or restarts.
pub(crate) fn ended(exit: &Exit) -> bool {
    matches!(
        exit.status,
        ExitStatus::Exited
            | ExitStatus::Overtaken
            | ExitStatus::Resumed(_)
            | ExitStatus::Restarting(_)
    )
}

#[cfg(test)]
pub(crate) mod alarm_tests;
#[cfg(test)]
pub(crate) mod form_tests;
mod sha256;
#[cfg(test)]
mod sha256_tests;
pub mod status;
#[cfg(test)]
pub(crate) mod tests;
