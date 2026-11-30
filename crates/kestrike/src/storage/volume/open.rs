//! [`OpenReason`]: one code for each end of an open, accepted or refused.
//!
//! `coded!` writes `Enum::Variant` followed by ` field=value` for each field named in the invocation, with values
//! in `Debug` form.

use std::fmt;

use super::{AttachError, GateRefusal};
use crate::bind::IdentityError;
use crate::storage::device::{
    AtomicsRefusal, DeriveRefusal, ProfileRefusal, SpdkAttachError, SupplyRefusal,
};
use crate::storage::recovery::{LoadRefusal, MetadataOutcome};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenReason {
    Identity(IdentityError),
    Driver(SpdkAttachError),
    Attach(AttachError),
    Profile(ProfileRefusal),
    Atomics(AtomicsRefusal),
    Derive(DeriveRefusal),
    Supply(SupplyRefusal),
    Gate(GateRefusal),
    Metadata(MetadataOutcome),
    Load(LoadRefusal),
    OwnerLock(std::io::ErrorKind),
    OpenedWarm,
    OpenedCold,
    OpenedFresh,
}

/// `coded!` lists variant names in invocation order.
pub(crate) trait Coded {
    const ENUM: &'static str;
    fn write_code(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result;
}

/// Each variant is `V` for a unit variant, `V(field)` for a one-value tuple variant, or `V { a, b }` for a struct
/// variant. `V {}` prints only `Enum::Variant`. The match is exhaustive, so a variant added to the enum fails the
/// build until its line is added here.
macro_rules! coded {
    ($enum:ident: $($variant:ident $(($tuple:ident))? $({ $($field:ident),* })?),* $(,)?) => {
        impl Coded for $enum {
            const ENUM: &'static str = stringify!($enum);
            fn write_code(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                match self {
                    $(
                        Self::$variant $(($tuple))? $({ $($field,)* .. })? => {
                            write!(f, "{}::{}", Self::ENUM, stringify!($variant))?;
                            $(write!(f, concat!(" ", stringify!($tuple), "={:?}"), $tuple)?;)?
                            $($(write!(f, concat!(" ", stringify!($field), "={:?}"), $field)?;)*)?
                            Ok(())
                        }
                    )*
                }
            }
        }

        #[cfg(test)]
        impl Listed for $enum {
            const VARIANTS: &'static [&'static str] = &[$(stringify!($variant)),*];
        }
    };
}

#[cfg(test)]
pub(crate) trait Listed {
    const VARIANTS: &'static [&'static str];
}

coded!(IdentityError:
    VolumeId, SerialGrammar, NotFound, Duplicate, KindModel { kind, read }, KindPci { kind, read },
    SerialStated { kind }, SerialMissing { kind }, Namespaces(count), Attribute(attribute), InUse(holder),
    Unverifiable(source), Substituted(namespace),
);
coded!(SpdkAttachError:
    Config, Authority(error), ExtendedReportUnsupported, ReservationLimits, Mappings, Stale, AlreadyAttached,
    DeviceLock(error), Connect, Identity(part), Limits(error), Geometry, Capture, Qpair, HostIdMismatch,
    HostIdUnconfirmed(failure), KernelBinding, Unsupplied {},
);
coded!(AttachError:
    AuthorityBounds, AuthoritySession, TornDown, Closed, MissingKind(kind), ZeroTickField,
    BurstAboveDepth { burst, depth }, ReadCommandsOutOfRange { read_commands, depth },
    ReadAheadOutOfRange { read_ahead }, NoAttachFacts, Profile(refusal), Metadata(refusal), ZeroMetadataField,
    MaintenanceShort { buffers, buffer_len },
    MetadataCommandsOutOfRange { read_commands, metadata_commands, reservation_commands, depth },
    ClockScale { provider, contract }, ChunkLenNotDividingBuffer { chunk_len, buffer_len },
    ReadCommandFit { needed, limit }, ReceiveBuffersBelowFills { buffers, needed }, Table(error),
    VolumeExceedsDevice { raw_bytes, capacity }, Envelope(error), AlreadyAttached, RecoveryLimits { unit },
    NamedSlot { units, metadata_units },
);
coded!(ProfileRefusal: Incomplete, Malformed(malformed), Mismatch, VolatileWriteCache);
coded!(AtomicsRefusal:
    UnitsDisagree { standard, vendor }, BoundaryOffset { offset, period }, SectorSize { sector_size },
    UnitExceedsCommand { unit_bytes, command }, UnitNotGranularityPower { unit, granularity },
    StripeNotPowerOfTwo { stripe }, NoQualifyingRange,
);
coded!(DeriveRefusal: Ineligible(refusal), Atomics(refusal));
coded!(SupplyRefusal: NoMechanism, Derive(refusal));
coded!(GateRefusal:
    Unsupported, CommandFailed(step), AuthorityLost, ReportUnreadable, ReservationType, ForeignHolder,
    ForeignRegistrant, DuplicateOwnRecord, NotHolder,
);
coded!(MetadataOutcome:
    Bootstrapping, Unformatted, Open, SlotUnreadable { slot }, Unsupported { slot, version }, FormatMismatch,
    TiedRoots, StaleSession, Unfenced(refusal), EntropyUnavailable, MetadataFailed, Collided,
    ForeignFormat { slot, version }, Unloadable(refusal),
);
coded!(LoadRefusal:
    Limits, Memory, Bounds, Key, Slot, Overlap, Units, Entries, StaleWrite, Unreadable, Unrestorable,
);

fn derive_code(refusal: &DeriveRefusal, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match refusal {
        DeriveRefusal::Ineligible(refusal) => refusal.write_code(f),
        DeriveRefusal::Atomics(refusal) => refusal.write_code(f),
    }
}

impl fmt::Display for OpenReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Identity(error) => error.write_code(f),
            Self::Driver(SpdkAttachError::Identity(part)) => {
                write!(f, "SpdkAttachError::Identity {part}")
            }
            Self::Driver(error) => error.write_code(f),
            Self::Attach(AttachError::Profile(refusal))
            | Self::Supply(SupplyRefusal::Derive(refusal))
            | Self::Derive(refusal) => derive_code(refusal, f),
            Self::Attach(error) => error.write_code(f),
            Self::Profile(refusal) => refusal.write_code(f),
            Self::Atomics(refusal) => refusal.write_code(f),
            Self::Supply(refusal) => refusal.write_code(f),
            Self::Gate(refusal) | Self::Metadata(MetadataOutcome::Unfenced(refusal)) => {
                refusal.write_code(f)
            }
            Self::Load(refusal) | Self::Metadata(MetadataOutcome::Unloadable(refusal)) => {
                refusal.write_code(f)
            }
            Self::Metadata(outcome) => outcome.write_code(f),
            Self::OwnerLock(kind) => write!(f, "OpenReason::OwnerLock error={kind:?}"),
            Self::OpenedWarm => f.write_str("opened warm"),
            Self::OpenedCold => f.write_str("opened cold"),
            Self::OpenedFresh => f.write_str("opened fresh"),
        }
    }
}

macro_rules! wraps {
    ($($variant:ident($inner:ty)),* $(,)?) => {
        $(impl From<$inner> for OpenReason {
            fn from(inner: $inner) -> Self {
                Self::$variant(inner)
            }
        })*
    };
}

wraps!(
    Identity(IdentityError),
    Driver(SpdkAttachError),
    Attach(AttachError),
    Profile(ProfileRefusal),
    Atomics(AtomicsRefusal),
    Derive(DeriveRefusal),
    Supply(SupplyRefusal),
    Gate(GateRefusal),
    Metadata(MetadataOutcome),
    Load(LoadRefusal),
);

#[cfg(test)]
#[path = "open_tests.rs"]
mod tests;
