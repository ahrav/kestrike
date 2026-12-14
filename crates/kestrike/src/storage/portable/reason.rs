//! A refused warm load records its clock reason beside `LoadCause::Clock`.
//!
//! For `Withheld::Untrusted`, recovery uses the provider's cause when the reading is untrusted and reports
//! `ClockInput::Sample` when the reading is trusted.

use std::fmt;

use super::clock::{Reading, Trust, Untrusted};
use super::recovery::Withheld;

/// `ClockReason` classifies warm-load refusals reported as [`LoadCause::Clock`](crate::storage::LoadCause::Clock).
///
/// `Display` writes `reason=<class> sub_reason=<sub-reason>`: [`Self::WriterOrder`] writes the sub-reason
/// `UnorderedWriter`, and [`ClockOther::Provider`] the provider's cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClockReason {
    /// Recovery lacks a usable segment, a readable disruption marker, or a monotonic sample preceding a trusted
    /// reading.
    MissingInput(ClockInput),
    /// The provider cannot vouch for its writer's store order ([`Untrusted::UnorderedWriter`]).
    WriterOrder,
    /// The reading or the root's clock contract fails the local contract.
    Contract(ClockBound),
    /// `Other` preserves a provider cause or identifies `BackwardStep` or `Overflow` from a refused pair conversion.
    Other(ClockOther),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClockInput {
    /// [`Untrusted::Missing`]: the provider finds its source absent or short.
    Segment,
    /// [`Untrusted::MarkerUnavailable`]: the provider cannot read the disruption marker.
    Marker,
    /// The provider trusts the reading, and no monotonic sample precedes it.
    Sample,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClockBound {
    /// The reading is wider than the local maximum uncertainty, or its bounds are reversed.
    WidthExceeded,
    /// The root's contract fails to decode or names another scale.
    ContractMismatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClockOther {
    /// `Provider` preserves the original `Untrusted` cause as the sub-reason.
    Provider(Untrusted),
    /// The reading's latest bound lies below the pair's earliest bound.
    BackwardStep,
    /// The pair's local deadline, or the sample's whole second, reaches the `u32::MAX` clamp.
    Overflow,
}

impl ClockReason {
    /// The warm stage supplies the verdict's `Withheld` value; a refused conversion supplies the pair's `Withheld`
    /// value. `Malformed` and `Expired` map to `None`.
    pub(crate) fn of(withheld: Withheld, reading: &Reading) -> Option<Self> {
        Some(match withheld {
            Withheld::ContractMismatch => Self::Contract(ClockBound::ContractMismatch),
            Withheld::WidthExceeded => Self::Contract(ClockBound::WidthExceeded),
            Withheld::Untrusted => match reading.trust {
                Trust::Untrusted(Untrusted::Missing) => Self::MissingInput(ClockInput::Segment),
                Trust::Untrusted(Untrusted::MarkerUnavailable) => {
                    Self::MissingInput(ClockInput::Marker)
                }
                Trust::Untrusted(Untrusted::UnorderedWriter) => Self::WriterOrder,
                Trust::Untrusted(cause) => Self::Other(ClockOther::Provider(cause)),
                Trust::Trusted => Self::MissingInput(ClockInput::Sample),
            },
            Withheld::BackwardStep => Self::Other(ClockOther::BackwardStep),
            Withheld::Overflow => Self::Other(ClockOther::Overflow),
            Withheld::Malformed | Withheld::Expired => return None,
        })
    }
}

impl fmt::Display for ClockReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (class, sub): (&str, &dyn fmt::Debug) = match self {
            Self::MissingInput(input) => ("MissingInput", input),
            Self::WriterOrder => ("WriterOrder", &Untrusted::UnorderedWriter),
            Self::Contract(bound) => ("Contract", bound),
            Self::Other(ClockOther::Provider(cause)) => ("Other", cause),
            Self::Other(other) => ("Other", other),
        };
        write!(f, "reason={class} sub_reason={sub:?}")
    }
}
