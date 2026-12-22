use super::clock::{Reading, Trust, Untrusted};
use super::reason::{ClockContractFailure, ClockInput, ClockOther, ClockReason, ProviderCause};
use super::recovery::Withheld;

const TRUSTED: Reading = Reading {
    earliest: 10,
    latest: 20,
    trust: Trust::Trusted,
};

/// `listed` checks `CAUSES` for exhaustiveness: omitting an `Untrusted` variant causes a compile error.
macro_rules! causes {
    ($($cause:ident),* $(,)?) => {
        const CAUSES: &[Untrusted] = &[$(Untrusted::$cause),*];

        fn listed(cause: Untrusted) -> Untrusted {
            match cause {
                $(Untrusted::$cause)|* => cause,
            }
        }
    };
}

causes!(
    Unknown,
    Disrupted,
    Stale,
    Unsupported,
    Malformed,
    Missing,
    DisruptionSupportOff,
    MarkerUnavailable,
    MarkerMismatch,
    Suspended,
    NoSnapshot,
    NoWriterUpdate,
    UnboundedBracket,
    UnorderedWriter,
);

#[unit_fixture]
fn printed(cause: Untrusted) -> &'static str {
    match cause {
        Untrusted::Unknown => "reason=Other sub_reason=Unknown",
        Untrusted::Disrupted => "reason=Other sub_reason=Disrupted",
        Untrusted::Stale => "reason=Other sub_reason=Stale",
        Untrusted::Unsupported => "reason=Other sub_reason=Unsupported",
        Untrusted::Malformed => "reason=Other sub_reason=Malformed",
        Untrusted::Missing => "reason=MissingInput sub_reason=Missing",
        Untrusted::DisruptionSupportOff => "reason=Other sub_reason=DisruptionSupportOff",
        Untrusted::MarkerUnavailable => "reason=MissingInput sub_reason=MarkerUnavailable",
        Untrusted::MarkerMismatch => "reason=Other sub_reason=MarkerMismatch",
        Untrusted::Suspended => "reason=Other sub_reason=Suspended",
        Untrusted::NoSnapshot => "reason=Other sub_reason=NoSnapshot",
        Untrusted::NoWriterUpdate => "reason=Other sub_reason=NoWriterUpdate",
        Untrusted::UnboundedBracket => "reason=Other sub_reason=UnboundedBracket",
        Untrusted::UnorderedWriter => "reason=WriterOrder sub_reason=UnorderedWriter",
    }
}

#[test]
fn an_untrusted_reading_s_cause_decides_the_reason() {
    for &cause in CAUSES {
        let reason = ClockReason::of(Withheld::Untrusted, &Reading::untrusted(listed(cause)));
        assert_eq!(
            reason.map(|reason| reason.to_string()).as_deref(),
            Some(printed(cause)),
            "{cause:?}"
        );
        match (cause, reason) {
            (Untrusted::Missing, Some(ClockReason::MissingInput(ClockInput::Segment)))
            | (Untrusted::MarkerUnavailable, Some(ClockReason::MissingInput(ClockInput::Marker)))
            | (Untrusted::UnorderedWriter, Some(ClockReason::WriterOrder)) => {}
            (
                Untrusted::Missing | Untrusted::MarkerUnavailable | Untrusted::UnorderedWriter,
                reason,
            ) => panic!("{cause:?} reads {reason:?}"),
            (cause, Some(ClockReason::Other(ClockOther::Provider(provider)))) => {
                assert_eq!(provider.cause(), cause);
            }
            (cause, reason) => panic!("{cause:?} reads {reason:?}"),
        }
    }
}

#[test]
fn a_trusted_reading_names_the_missing_sample_and_each_other_withhold_its_own_reason() {
    assert_eq!(
        ClockReason::of(Withheld::Untrusted, &TRUSTED),
        Some(ClockReason::MissingInput(ClockInput::Sample))
    );
    let rows = [
        (
            Withheld::WidthExceeded,
            Some(ClockReason::Contract(ClockContractFailure::WidthExceeded)),
        ),
        (
            Withheld::ContractMismatch,
            Some(ClockReason::Contract(
                ClockContractFailure::ContractMismatch,
            )),
        ),
        (
            Withheld::BackwardStep,
            Some(ClockReason::Other(ClockOther::BackwardStep)),
        ),
        (
            Withheld::Overflow,
            Some(ClockReason::Other(ClockOther::Overflow)),
        ),
        (Withheld::Malformed, None),
        (Withheld::Expired, None),
    ];
    for (withheld, expected) in rows {
        for reading in [TRUSTED, Reading::untrusted(Untrusted::Missing)] {
            assert_eq!(
                ClockReason::of(withheld, &reading),
                expected,
                "{withheld:?} under {reading:?}"
            );
        }
    }
}

#[test]
fn a_reason_prints_its_class_and_its_sub_reason() {
    let rows = [
        (
            ClockReason::MissingInput(ClockInput::Segment),
            "reason=MissingInput sub_reason=Missing",
        ),
        (
            ClockReason::MissingInput(ClockInput::Marker),
            "reason=MissingInput sub_reason=MarkerUnavailable",
        ),
        (
            ClockReason::MissingInput(ClockInput::Sample),
            "reason=MissingInput sub_reason=MissingSample",
        ),
        (
            ClockReason::WriterOrder,
            "reason=WriterOrder sub_reason=UnorderedWriter",
        ),
        (
            ClockReason::Contract(ClockContractFailure::WidthExceeded),
            "reason=Contract sub_reason=WidthExceeded",
        ),
        (
            ClockReason::Contract(ClockContractFailure::ContractMismatch),
            "reason=Contract sub_reason=ContractMismatch",
        ),
        (
            ClockReason::Other(ClockOther::Provider(
                ProviderCause::new(Untrusted::NoSnapshot).expect("a provider cause"),
            )),
            "reason=Other sub_reason=NoSnapshot",
        ),
        (
            ClockReason::Other(ClockOther::BackwardStep),
            "reason=Other sub_reason=BackwardStep",
        ),
        (
            ClockReason::Other(ClockOther::Overflow),
            "reason=Other sub_reason=Overflow",
        ),
    ];
    for (reason, printed) in rows {
        assert_eq!(reason.to_string(), printed, "{reason:?}");
    }
}
