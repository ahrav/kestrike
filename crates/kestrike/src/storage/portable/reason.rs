//! A refused warm load records its clock reason beside `LoadCause::Clock`.
//!
//! For `Withheld::Untrusted`, a trusted reading indicates that recovery lacks a preceding monotonic sample.

use std::fmt;

use super::clock::{Reading, Trust, Untrusted};
use super::recovery::Withheld;

/// `ClockReason` classifies warm-load refusals reported as [`LoadCause::Clock`](crate::storage::LoadCause::Clock).
///
/// `ClockReason` formats as `reason=<class> sub_reason=<sub-reason>`. `MissingInput` prints `Missing`,
/// `MarkerUnavailable` or `MissingSample`; `WriterOrder` prints `UnorderedWriter`; `Contract` prints `WidthExceeded`
/// or `ContractMismatch`; `Other` prints the provider's cause, `BackwardStep` or `Overflow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClockReason {
    /// Recovery lacks a usable segment, a readable disruption marker, or a monotonic sample preceding a trusted
    /// reading.
    MissingInput(ClockInput),
    /// The provider cannot vouch for its writer's store order ([`Untrusted::UnorderedWriter`]).
    WriterOrder,
    /// The reading or the root's clock contract fails the local contract.
    Contract(ClockContractFailure),
    /// `Other` preserves a provider cause or identifies `BackwardStep` or `Overflow` from a refused pair conversion.
    Other(ClockOther),
}

/// The provider reports `Missing` or `MarkerUnavailable`. Recovery reports `Sample` when a trusted reading lacks a
/// preceding monotonic sample.
///
/// [`ClockReason::of`] selects `Sample` for [`Withheld::Untrusted`] beside a trusted reading: the per-reading checks
/// of `Recovery::new` return that cause for a trusted reading only when the monotonic sample is `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClockInput {
    /// [`Untrusted::Missing`]: the provider finds its source absent or short.
    Segment,
    /// [`Untrusted::MarkerUnavailable`]: the provider cannot read the disruption marker.
    Marker,
    /// The provider trusts the reading, and no monotonic sample precedes it.
    Sample,
}

/// `ClockReason::Contract` prints the `ClockContractFailure` variant name as `sub_reason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClockContractFailure {
    /// The reading is wider than the local maximum uncertainty, or its bounds are reversed.
    WidthExceeded,
    /// The root's contract fails to decode or names another scale.
    ContractMismatch,
}

/// `ClockOther` preserves the provider's cause or identifies `BackwardStep` or `Overflow` as the reason pair
/// conversion failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClockOther {
    /// `Provider` preserves the original `Untrusted` cause as the sub-reason.
    Provider(ProviderCause),
    /// The reading's latest bound lies below the pair's earliest bound.
    BackwardStep,
    /// The pair's local deadline, or the sample's whole second, reaches the `u32::MAX` clamp.
    Overflow,
}

/// `ProviderCause` carries an `Untrusted` cause that `ClockReason::of` classifies as [`ClockOther::Provider`].
/// `Missing` and `MarkerUnavailable` map to `MissingInput` and `UnorderedWriter` maps to `WriterOrder`; each other
/// `Untrusted` cause keeps its identity here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProviderCause(Untrusted);

impl ProviderCause {
    pub fn cause(self) -> Untrusted {
        self.0
    }

    #[cfg(test)]
    pub(crate) fn new(cause: Untrusted) -> Option<Self> {
        match ClockReason::of(Withheld::Untrusted, &Reading::untrusted(cause)) {
            Some(ClockReason::Other(ClockOther::Provider(provider))) => Some(provider),
            _ => None,
        }
    }
}

impl ClockReason {
    /// Callers must supply `withheld` and `reading` from the same recovery check. The warm stage supplies its
    /// verdict's `Withheld` value, and a refused conversion supplies the pair's. `Withheld::Untrusted` beside a trusted
    /// reading names the missing monotonic sample. `Malformed` and `Expired` map to `None`.
    pub(crate) fn of(withheld: Withheld, reading: &Reading) -> Option<Self> {
        Some(match withheld {
            Withheld::ContractMismatch => Self::Contract(ClockContractFailure::ContractMismatch),
            Withheld::WidthExceeded => Self::Contract(ClockContractFailure::WidthExceeded),
            Withheld::Untrusted => match reading.trust {
                Trust::Untrusted(cause) => Self::provided(cause),
                Trust::Trusted => Self::MissingInput(ClockInput::Sample),
            },
            Withheld::BackwardStep => Self::Other(ClockOther::BackwardStep),
            Withheld::Overflow => Self::Other(ClockOther::Overflow),
            Withheld::Malformed | Withheld::Expired => return None,
        })
    }

    fn provided(cause: Untrusted) -> Self {
        match cause {
            Untrusted::Missing => Self::MissingInput(ClockInput::Segment),
            Untrusted::MarkerUnavailable => Self::MissingInput(ClockInput::Marker),
            Untrusted::UnorderedWriter => Self::WriterOrder,
            Untrusted::Unknown
            | Untrusted::Disrupted
            | Untrusted::Stale
            | Untrusted::Unsupported
            | Untrusted::Malformed
            | Untrusted::DisruptionSupportOff
            | Untrusted::MarkerMismatch
            | Untrusted::Suspended
            | Untrusted::NoSnapshot
            | Untrusted::NoWriterUpdate
            | Untrusted::UnboundedBracket => {
                Self::Other(ClockOther::Provider(ProviderCause(cause)))
            }
        }
    }
}

impl fmt::Display for ClockReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let class = match self {
            Self::MissingInput(_) => "MissingInput",
            Self::WriterOrder => "WriterOrder",
            Self::Contract(_) => "Contract",
            Self::Other(_) => "Other",
        };
        write!(f, "reason={class} sub_reason=")?;
        match self {
            Self::MissingInput(ClockInput::Segment) => write!(f, "{:?}", Untrusted::Missing),
            Self::MissingInput(ClockInput::Marker) => {
                write!(f, "{:?}", Untrusted::MarkerUnavailable)
            }
            Self::MissingInput(ClockInput::Sample) => f.write_str("MissingSample"),
            Self::WriterOrder => write!(f, "{:?}", Untrusted::UnorderedWriter),
            Self::Contract(bound) => write!(f, "{bound:?}"),
            Self::Other(ClockOther::Provider(provider)) => write!(f, "{:?}", provider.cause()),
            Self::Other(other) => write!(f, "{other:?}"),
        }
    }
}
