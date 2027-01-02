//! [`OpenReason`]: one code for each end of an open, accepted or refused.
//!
//! `coded!` writes `Enum::Variant`, then formats named fields as ` field=value` using `Debug`. For a tuple field
//! marked `: fields`, it writes a space followed by the field's `Display` output. A variant listed after `wraps`
//! writes its inner value's code. An enum given `= "name"` writes that name in place of its own: the three
//! ownership sequences each name their refusal `Check`, so each writes its module before it.

use std::fmt;

use super::report::FailedReads;
use super::{AttachError, GateRefusal};
use crate::bind::IdentityError;
use crate::failover::single_reach::SingleReachCheck;
use crate::failover::{fresh, restart, takeover};
use crate::storage::device::{
    AtomicsRefusal, DeriveRefusal, ProfileRefusal, SpdkAttachError, SupplyRefusal,
};
use crate::storage::portable::ClockReason;
use crate::storage::recovery::checkpoint::ReadEnd;
use crate::storage::recovery::{AreaRefusal, LoadCause, LoadRefusal, MetadataOutcome, TileRefusal};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenReason {
    Identity(IdentityError),
    Driver(SpdkAttachError),
    Attach(AttachError),
    Area(AreaRefusal),
    Tile(TileRefusal),
    Profile(ProfileRefusal),
    Atomics(AtomicsRefusal),
    Derive(DeriveRefusal),
    Supply(SupplyRefusal),
    Gate(GateRefusal),
    Metadata(MetadataOutcome),
    Load(LoadRefusal),
    OwnerLock(std::io::ErrorKind),
    SingleReach(SingleReachCheck),
    /// `Caused` formats a warm load's refusal code followed by ` cause={cause:?}`.
    Caused(LoadRefusal, LoadCause),
    /// `Clocked` formats a warm load's refusal code followed by ` cause=Clock {reason}`, then the fields of an
    /// [`Unread`] it holds.
    Clocked(LoadRefusal, ClockReason, Option<Box<Unread>>),
    Unfit,
    SharedPages {
        lacks_bytes: u64,
    },
    /// `Unread` formats a warm load's refusal code, then ` cause={cause:?}` for a recorded cause, then the fields
    /// of [`Unread`]. The account stands behind a box in both variants that hold one, so its fields add nothing
    /// to the size of an open reason or of a cause that carries one.
    Unread(LoadRefusal, Option<LoadCause>, Box<Unread>),
    Stopped(MetadataOutcome, FailedReads),
    OpenedWarm,
    OpenedCold,
    OpenedFresh,
}

/// `Unread` summarizes unread slot units and suffix blocks for a refused warm load. `unit_read` and `lsn_read`
/// state what left `first_unit` and `first_lsn` unread; each is `None` where nothing is unread and where two
/// completed reads of the place returned other bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unread {
    pub units: u32,
    pub first_unit: Option<u32>,
    pub blocks: u64,
    pub first_lsn: Option<u64>,
    pub disputed_units: u32,
    pub disputed_blocks: u64,
    pub second_reads: u32,
    pub unit_read: Option<ReadEnd>,
    pub lsn_read: Option<ReadEnd>,
    pub failed_reads: FailedReads,
}

impl Unread {
    pub(super) fn of(warm: &super::report::WarmReport) -> Option<Self> {
        let unread = warm.unread_units > 0 || warm.suffix_missed > 0;
        (unread || warm.failed_reads.count() > 0).then_some(Self {
            units: warm.unread_units,
            first_unit: warm.first_unread_unit,
            blocks: warm.suffix_missed,
            first_lsn: warm.first_unread_lsn,
            disputed_units: warm.disputed_units,
            disputed_blocks: warm.disputed_blocks,
            second_reads: warm.second_reads,
            unit_read: warm.first_unit_read,
            lsn_read: warm.first_lsn_read,
            failed_reads: warm.failed_reads,
        })
    }
}

impl fmt::Display for Unread {
    /// Each `Option` prints `-` for `None`. `first_unit_read` and `first_lsn_read` print `unit_read` and
    /// `lsn_read` as [`ReadEnd`] formats them.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let first = |first: Option<u64>| first.map_or_else(|| "-".to_owned(), |at| at.to_string());
        let ended =
            |read: Option<ReadEnd>| read.map_or_else(|| "-".to_owned(), |end| end.to_string());
        write!(
            f,
            "unread_units={} first_unread_unit={} unread_blocks={} first_unread_lsn={} disputed_units={} \
             disputed_blocks={} second_reads={} first_unit_read={} first_lsn_read={}",
            self.units,
            first(self.first_unit.map(u64::from)),
            self.blocks,
            first(self.first_lsn),
            self.disputed_units,
            self.disputed_blocks,
            self.second_reads,
            ended(self.unit_read),
            ended(self.lsn_read)
        )?;
        self.failed_reads.named(f)
    }
}

/// `coded!` lists variant names in invocation order.
pub(crate) trait Coded {
    const ENUM: &'static str;
    fn write_code(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result;
}

macro_rules! field {
    ($f:ident, $name:ident) => {
        write!($f, concat!(" ", stringify!($name), "={:?}"), $name)
    };
    ($f:ident, $name:ident, fields) => {
        write!($f, " {}", $name)
    };
}

#[cfg(test)]
macro_rules! carries {
    () => {
        false
    };
    ($($carried:tt)+) => {
        true
    };
}

/// Each variant is `V` for a unit variant, `V(field)` for a one-value tuple variant, `V { a, b }` for a struct
/// variant, or `V [..]`. An explicit `V { a, b }` pattern must name every struct field, and adding a variant makes
/// the match non-exhaustive.
macro_rules! coded {
    (@name $enum:ty) => {
        stringify!($enum)
    };
    (@name $enum:ty, $name:literal) => {
        $name
    };
    (
        $enum:ty $(= $name:literal)?:
        $($variant:ident $(($tuple:ident $(: $how:ident)?))? $({ $($field:ident),* })? $([$skip:tt])?),*
        $(; wraps $($wrap:ident),*)? $(,)?
    ) => {
        impl Coded for $enum {
            const ENUM: &'static str = coded!(@name $enum $(, $name)?);
            fn write_code(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                match self {
                    $(
                        Self::$variant $(($tuple))? $({ $($field),* })? $({ $skip })? => {
                            write!(f, "{}::{}", Self::ENUM, stringify!($variant))?;
                            $(field!(f, $tuple $(, $how)?)?;)?
                            $($(field!(f, $field)?;)*)?
                            Ok(())
                        }
                    )*
                    $($(Self::$wrap(inner) => inner.write_code(f),)*)?
                }
            }
        }

        #[cfg(test)]
        impl Listed for $enum {
            const VARIANTS: &'static [&'static str] = &[$(stringify!($variant)),*];
            const WRAPS: &'static [&'static str] = &[$($(stringify!($wrap)),*)?];
            const CARRIES: &'static [bool] = &[$(carries!($(($tuple))? $({ $($field),* })?)),*];
        }
    };
}

#[cfg(test)]
pub(crate) trait Listed {
    const VARIANTS: &'static [&'static str];
    const WRAPS: &'static [&'static str];
    const CARRIES: &'static [bool];
}

coded!(IdentityError:
    VolumeId, SerialGrammar, NotFound, Duplicate, KindModel { kind, read }, KindPci { kind, read },
    SerialStated { kind }, SerialMissing { kind }, Namespaces(count), Attribute(attribute), InUse(holder),
    Unverifiable(source), InotifyInstance(errno), Substituted(namespace), OpenFile(namespace)
);
coded!(SpdkAttachError:
    Config, Authority(error), ExtendedReportUnsupported, ReservationLimits, Mappings, Stale, AlreadyAttached,
    OtherController, DeviceLock(error), OverflowUser(refusal: fields), Connect, Identity(part: fields),
    Limits(error), Geometry, Capture, Qpair [..], HostIdMismatch,
    HostIdUnconfirmed(failure), KernelBinding, Unsupplied [..]
);
coded!(AttachError:
    AuthorityBounds, AuthoritySession, TornDown, Closed, MissingKind(kind), ZeroTickField,
    BurstAboveDepth { burst, depth }, ReadCommandsOutOfRange { read_commands, depth },
    ReadAheadOutOfRange { read_ahead }, NoAttachFacts, ZeroMetadataField,
    MaintenanceShort { buffers, buffer_len },
    MetadataCommandsOutOfRange { read_commands, metadata_commands, reservation_commands, depth },
    ClockScale { provider, contract }, ChunkLenNotDividingBuffer { chunk_len, buffer_len },
    ReadCommandFit { needed, limit }, ReceiveBuffersBelowFills { buffers, needed }, Table(error),
    VolumeExceedsDevice { raw_bytes, capacity }, Envelope(error), WriteJoin { write_join, write_max },
    AlreadyAttached, RecoveryLimits { unit },
    NamedSlot { units, metadata_units };
    wraps Profile, Metadata
);
coded!(TileRefusal: UnitBelowIoUnit, PrefixOverflow, NotUnitMultiple, TooFewBlocks);

impl Coded for AreaRefusal {
    const ENUM: &'static str = "AreaRefusal";
    fn write_code(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Layout { refusal, unit } => {
                refusal.write_code(f)?;
                field!(f, unit)
            }
            Self::Unqualified { block } => {
                write!(f, "{}::Unqualified", Self::ENUM)?;
                field!(f, block)
            }
            Self::RootArea { unit } => {
                write!(f, "{}::RootArea", Self::ENUM)?;
                field!(f, unit)
            }
            Self::Prefix { units } => {
                write!(f, "{}::Prefix", Self::ENUM)?;
                field!(f, units)
            }
            Self::SealedUnit { unit } => {
                write!(f, "{}::SealedUnit", Self::ENUM)?;
                field!(f, unit)
            }
        }
    }
}

#[cfg(test)]
impl Listed for AreaRefusal {
    const VARIANTS: &'static [&'static str] = &["Unqualified", "RootArea", "Prefix", "SealedUnit"];
    const WRAPS: &'static [&'static str] = &["Layout"];
    const CARRIES: &'static [bool] = &[true; 4];
}
coded!(ProfileRefusal: Incomplete, Malformed(malformed), Mismatch, VolatileWriteCache);
coded!(AtomicsRefusal:
    UnitsDisagree { standard, vendor }, BoundaryOffset { offset, period }, SectorSize { sector_size },
    UnitExceedsCommand { unit_bytes, command }, UnitNotGranularityPower { unit, granularity },
    StripeNotPowerOfTwo { stripe }, NoQualifyingRange
);
coded!(DeriveRefusal: ; wraps Ineligible, Atomics);
coded!(SupplyRefusal: NoMechanism, SharedNamespace, BelowRootSpan { capacity, least }; wraps Derive);
coded!(GateRefusal:
    Unsupported, CommandFailed(step), AuthorityLost, ReportUnreadable, ReservationType, ForeignHolder,
    ForeignRegistrant, DuplicateOwnRecord, NotHolder
);
coded!(MetadataOutcome:
    Bootstrapping, Unformatted, Open, SlotUnreadable { slot }, Unsupported { slot, version }, FormatMismatch,
    TiedRoots, StaleSession, RecordBehind, EntropyUnavailable, MetadataFailed, Collided, ForeignFormat { slot, version },
    OtherDevice, BlankDevice;
    wraps Unfenced, Unloadable
);
coded!(SingleReachCheck:
    Records(error), Deposed, Reach(reach), PastLimit(past: fields), Window(window_us), Fresh, Restart, Volume(trigger), AttachPending,
    Exhausted(refusal),
    SuffixOnly, Origin, Local(local), Persist(error), EnrollRefused(refusal), EnrollWrite(error), Driver(driver),
    Ready(failed), Statement(statement), Mapped(reach), Bump(error), Mint, Confirm(error), Reread(error), Superseded, Named,
    Coverage(refused), Unsupplied, Unconfirmed, Hold(error), Release(error);
    wraps Attach
);
coded!(LoadRefusal:
    Limits, Memory, Bounds, Key, Slot, Overlap, Units, Entries, StaleWrite, Unreadable, Unrestorable,
    OtherEncoding
);
coded!(restart::Check = "restart::Check":
    Records(error), Deposed, RecordedHolder, Lineage(step), Unheld, Unfenced, Fresh, Reach(reach),
    PastLimit(past: fields), Volume(trigger),
    Exhausted(refusal), SuffixOnly, Named, Local(local), Driver(driver), Ready(failed), HostId(failed),
    FirstReport(failed), NotHolding(refusal), Unobserved, Bump(error), Preempt(failed), SecondReport(failed),
    NotSole(refusal), Coverage(refused), Confirm(error)
);
coded!(fresh::Check = "fresh::Check":
    Records(error), Unobserved, Deposed, Restart, Reach(reach), PastLimit(past: fields), Volume(trigger), Origin,
    Exhausted(refusal),
    PageCap, Persist(error), EnrollWrite(error), EnrollRefused(refusal), Bump(error), Local(local), HostId(failed),
    Register(failed), Acquire(failed), Report(failed), NotSole(refusal), Write(failed), Read(failed),
    Activation(fault), Confirm(error), Superseded, Named, Fencing(refusal), Fence(withdraw),
    UnresolvedPage { page }, Retention { original, error }
);
coded!(takeover::Check = "takeover::Check":
    Records(error), Stale, Restart, PastLimit(past: fields), Exhausted(refusal), Volume(trigger), Predecessor,
    Unfenced, Local(local),
    TakeOver(error), Driver(driver), Ready(failed), HostId(failed), FirstReport(failed), Unparsed(refusal),
    Holder(refusal), Register(failed), Preempt(failed), SecondReport(failed), NotSole(refusal),
    SecondUnparsed(refusal), Superseded, Coverage(refused), SuffixOnly, Named, Unvetted(reason: fields)
);

impl OpenReason {
    /// A warm load ending in `Unloadable(refusal)` reports the metadata outcome's code when `cause` is `None`. For
    /// `Some(cause)`, it reports the refusal code followed by ` cause={cause:?}`, and then ` {reason}` when the cause
    /// is `LoadCause::Clock` and `reason` is `Some(reason)`.
    pub fn unloadable(
        refusal: LoadRefusal,
        cause: Option<LoadCause>,
        reason: Option<ClockReason>,
    ) -> Self {
        Self::refused(refusal, cause, reason, None)
    }

    /// `refused` returns `Clocked` for a clock cause with a reason, `Unread` for any other load with an unread
    /// account, `Unfit` for a `Memory` refusal of cause `Limit`, and otherwise `Caused` for `Some(cause)` or `Metadata(MetadataOutcome::Unloadable(refusal))` for `None`.
    pub(super) fn refused(
        refusal: LoadRefusal,
        cause: Option<LoadCause>,
        reason: Option<ClockReason>,
        unread: Option<Unread>,
    ) -> Self {
        match (cause, reason, unread.map(Box::new)) {
            (Some(LoadCause::Clock), Some(reason), unread) => {
                Self::Clocked(refusal, reason, unread)
            }
            (cause, _, Some(unread)) => Self::Unread(refusal, cause, unread),
            (Some(LoadCause::Limit), _, None) if refusal == LoadRefusal::Memory => Self::Unfit,
            (Some(cause), _, None) => Self::Caused(refusal, cause),
            (None, _, None) => Self::Metadata(MetadataOutcome::Unloadable(refusal)),
        }
    }
}

/// What an operator reads behind the code of a start that the volume's roots held.
const HELD: &str = "the volume's highest root lies above every session that this shard's record names; this start \
                    cannot tell a store that went back from another volume under this name or from another shard's \
                    root; leave this shard as it is, with no start, no stop and no write for it, while the \
                    escalation owner compares the shard's record, the volume and the table's history";

impl fmt::Display for OpenReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Identity(error) => error.write_code(f),
            Self::Driver(error) => error.write_code(f),
            Self::Attach(error) => error.write_code(f),
            Self::Area(refusal) => refusal.write_code(f),
            Self::Tile(refusal) => refusal.write_code(f),
            Self::Profile(refusal) => refusal.write_code(f),
            Self::Atomics(refusal) => refusal.write_code(f),
            Self::Derive(refusal) => refusal.write_code(f),
            Self::Supply(refusal) => refusal.write_code(f),
            Self::Gate(refusal) => refusal.write_code(f),
            Self::Metadata(outcome) => {
                outcome.write_code(f)?;
                match outcome {
                    MetadataOutcome::RecordBehind => write!(f, " {HELD}"),
                    _ => Ok(()),
                }
            }
            Self::Load(refusal) => refusal.write_code(f),
            Self::OwnerLock(kind) => write!(f, "OpenReason::OwnerLock error={kind:?}"),
            Self::SingleReach(check) => check.write_code(f),
            Self::Caused(refusal, cause) => {
                refusal.write_code(f)?;
                write!(f, " cause={cause:?}")
            }
            Self::Clocked(refusal, reason, unread) => {
                refusal.write_code(f)?;
                write!(f, " cause={:?} {reason}", LoadCause::Clock)?;
                (unread.as_ref()).map_or(Ok(()), |unread| write!(f, " {unread}"))
            }
            Self::Unfit => f.write_str(
                "OpenReason::Unfit warm plan past the engine budget, cold plan attached",
            ),
            Self::SharedPages { lacks_bytes } => write!(
                f,
                "OpenReason::SharedPages lacks_bytes={lacks_bytes} engine_bytes has no room for the tables of the \
                 shared tail pages that hold objects of this volume; the checkpoint is kept; start under the file of \
                 the start before"
            ),
            Self::Unread(refusal, cause, unread) => {
                refusal.write_code(f)?;
                if let Some(cause) = cause {
                    write!(f, " cause={cause:?}")?;
                }
                write!(f, " {unread}")
            }
            Self::Stopped(outcome, failed_reads) => {
                outcome.write_code(f)?;
                failed_reads.named(f)
            }
            Self::OpenedWarm => f.write_str("opened warm"),
            Self::OpenedCold => f.write_str("opened cold"),
            Self::OpenedFresh => f.write_str("opened fresh"),
        }
    }
}

#[cfg(test)]
#[path = "open_tests.rs"]
mod tests;
