//! PUT READY carries an initial grant no greater than the manifest's fragment count and no greater than
//! `MAX_WINDOW`.
//!
//! Each test builds PUT READY frames at literal offsets, with the header crc sealed over the edited fields, and
//! reads what `parse`, the ordered checks (`checked`) and `encode` answer for each initial grant. The oracle is
//! the property's sentence, restated here: a grant is admitted exactly when it is at most the manifest's fragment
//! count and at most `MAX_WINDOW`. Each test collects the grants on which the frame code disagrees with that
//! sentence and asserts that there are none.

use super::datagram::HEADER_LEN;
use super::frame::{Field, FrameError, Kind, MAX_WINDOW, checked, encode, parse};
use super::frame_tests::{Raw, crc, header_of};

/// The refusal the property names: PUT READY's grant field.
const REFUSED: FrameError = FrameError::Field {
    kind: Kind::PutReady,
    field: Field::Grant,
};

/// The fragment count of a manifest of `metadata` and `body` bytes: 8192-byte fragments, the last one partial.
fn fragments(metadata: u32, body: u32) -> u32 {
    (u64::from(metadata) + u64::from(body)).div_ceil(8192) as u32
}

/// What the frame code answers for a PUT READY of this manifest and `grant`, against the property's sentence;
/// `None` when all three entries agree with it, otherwise what each answered.
fn disagreement(metadata: u32, body: u32, grant: u32) -> Option<String> {
    let count = fragments(metadata, body);
    let mut raw = Raw::put(15, metadata, body);
    raw.grant = grant;
    let bytes = raw.bytes();
    let parsed = parse(crc(), &bytes, false).map(|frame| {
        let header = frame.header();
        (header.kind, header.count, header.grant)
    });
    let ordered = checked(crc(), &bytes, false).map(|frame| frame.header().grant);
    let mut out = [0; HEADER_LEN];
    let encoded = encode(crc(), &header_of(&raw), [&[], &[]], &mut out);
    let agrees = if grant <= count && grant <= MAX_WINDOW {
        parsed == Ok((Kind::PutReady, count, grant))
            && ordered == Ok(grant)
            && encoded == Ok(())
            && out[..] == bytes[..HEADER_LEN]
    } else {
        parsed == Err(REFUSED) && ordered == Err(REFUSED) && encoded == Err(REFUSED)
    };
    (!agrees).then(|| {
        format!(
            "{metadata} + {body} bytes ({count} fragments), grant {grant}: parse {parsed:?}, ordered checks {ordered:?}, encode {encoded:?}"
        )
    })
}

/// Premise of every test below: the test's frames are canonical PUT READY frames apart from the grant, so
/// a refusal is about the grant and nothing else. With grant 0 each manifest parses, with the count the
/// test computed.
#[test]
fn each_manifest_of_the_scenario_is_a_canonical_put_ready_at_grant_zero() {
    let manifests = [
        (0, 0),
        (0, 1),
        (0, 8192),
        (10, 20_000),
        (100, 8 * 8192),
        (0, 4096 * 8192 + 1),
    ];
    let broken: Vec<_> = manifests
        .into_iter()
        .filter_map(|(metadata, body)| disagreement(metadata, body, 0))
        .collect();
    assert!(broken.is_empty(), "{broken:#?}");
}

/// For manifests of 0, 1, 3 and 9 fragments, every grant from 0 through the count is admitted by `parse`, by
/// the ordered checks and by `encode`, and the grant one above the count, far below `MAX_WINDOW`, is refused
/// by all three as PUT READY's grant field.
#[test]
fn every_grant_through_the_count_is_admitted_and_the_next_one_is_refused() {
    let mut broken = Vec::new();
    for (metadata, body) in [(0, 0), (0, 1), (0, 8192), (10, 20_000), (100, 8 * 8192)] {
        let count = fragments(metadata, body);
        for grant in 0..=count + 1 {
            broken.extend(disagreement(metadata, body, grant));
        }
        // Far above the count and still inside the window.
        broken.extend(disagreement(metadata, body, MAX_WINDOW));
    }
    assert!(broken.is_empty(), "{broken:#?}");
}

/// For a manifest of 4097 fragments, one more than `MAX_WINDOW`, the grants 0, 1 and `MAX_WINDOW` are admitted,
/// and `MAX_WINDOW + 1`, which equals the count, is refused, as is every larger grant tried.
#[test]
fn a_manifest_above_the_window_is_granted_at_most_the_window() {
    let (metadata, body) = (0, 4096 * 8192 + 1);
    let premise = fragments(metadata, body);
    let broken: Vec<_> = [
        0,
        1,
        MAX_WINDOW - 1,
        MAX_WINDOW,
        MAX_WINDOW + 1,
        MAX_WINDOW + 2,
        u32::MAX,
    ]
    .into_iter()
    .filter_map(|grant| disagreement(metadata, body, grant))
    .collect();
    assert_eq!(
        premise,
        MAX_WINDOW + 1,
        "premise: the manifest has one fragment more than the window"
    );
    assert!(broken.is_empty(), "{broken:#?}");
}
