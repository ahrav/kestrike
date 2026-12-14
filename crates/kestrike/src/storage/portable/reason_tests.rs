use super::clock::{Reading, Trust, Untrusted};
use super::reason::{ClockBound, ClockInput, ClockOther, ClockReason, ProviderCause};
use super::recovery::Withheld;

const TRUSTED: Reading = Reading {
    earliest: 10,
    latest: 20,
    trust: Trust::Trusted,
};

const CAUSES: [Untrusted; 14] = [
    Untrusted::Unknown,
    Untrusted::Disrupted,
    Untrusted::Stale,
    Untrusted::Unsupported,
    Untrusted::Malformed,
    Untrusted::Missing,
    Untrusted::DisruptionSupportOff,
    Untrusted::MarkerUnavailable,
    Untrusted::MarkerMismatch,
    Untrusted::Suspended,
    Untrusted::NoSnapshot,
    Untrusted::NoWriterUpdate,
    Untrusted::UnboundedBracket,
    Untrusted::UnorderedWriter,
];

#[test]
fn an_untrusted_reading_s_cause_decides_the_reason() {
    for cause in CAUSES {
        let expected = match cause {
            Untrusted::Missing => ClockReason::MissingInput(ClockInput::Segment),
            Untrusted::MarkerUnavailable => ClockReason::MissingInput(ClockInput::Marker),
            Untrusted::UnorderedWriter => ClockReason::WriterOrder,
            cause => ClockReason::Other(ClockOther::Provider(
                ProviderCause::new(cause).expect("a cause of no class of its own"),
            )),
        };
        let reading = Reading::untrusted(cause);
        assert_eq!(
            ClockReason::of(Withheld::Untrusted, &reading),
            Some(expected),
            "{cause:?}"
        );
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
            Some(ClockReason::Contract(ClockBound::WidthExceeded)),
        ),
        (
            Withheld::ContractMismatch,
            Some(ClockReason::Contract(ClockBound::ContractMismatch)),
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
            ClockReason::Contract(ClockBound::WidthExceeded),
            "reason=Contract sub_reason=WidthExceeded",
        ),
        (
            ClockReason::Contract(ClockBound::ContractMismatch),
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

fn position(cause: Untrusted) -> usize {
    match cause {
        Untrusted::Unknown => 0,
        Untrusted::Disrupted => 1,
        Untrusted::Stale => 2,
        Untrusted::Unsupported => 3,
        Untrusted::Malformed => 4,
        Untrusted::Missing => 5,
        Untrusted::DisruptionSupportOff => 6,
        Untrusted::MarkerUnavailable => 7,
        Untrusted::MarkerMismatch => 8,
        Untrusted::Suspended => 9,
        Untrusted::NoSnapshot => 10,
        Untrusted::NoWriterUpdate => 11,
        Untrusted::UnboundedBracket => 12,
        Untrusted::UnorderedWriter => 13,
    }
}

#[test]
fn the_table_lists_every_provider_cause_once_in_its_declared_order() {
    for (at, cause) in CAUSES.iter().enumerate() {
        assert_eq!(position(*cause), at, "{cause:?}");
    }
}

#[test]
fn a_provider_cause_holds_no_cause_of_a_class_of_its_own() {
    for cause in CAUSES {
        let classed = matches!(
            cause,
            Untrusted::Missing | Untrusted::MarkerUnavailable | Untrusted::UnorderedWriter
        );
        let held = ProviderCause::new(cause).map(ProviderCause::cause);
        assert_eq!(held, (!classed).then_some(cause), "{cause:?}");
    }
}
