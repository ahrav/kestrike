use crate::storage::EngineBudget;

use super::auth::{FRESH_FIRST_BLOCKS, KeyEntry, KeyRing};
use super::datagram::{HEADER_LEN, HEADER_TAG_LEN, PeerId};
use super::frame::tests::vectors;
use super::frame::{Direction, Field, FrameError, Kind, MacInput, canonical, checked, parse};
use super::frame_tests::{bitwise_crc32c, crc, goldens, reseal};
use super::tag_reference;

pub(super) const ENDPOINT: u32 = 0x00E1_0001;
const PRINCIPAL: u32 = 0x0102_0304;
const KEY_EPOCH: u32 = 9;
const KEY: [u8; 32] = [0x11; 32];
pub(super) const PEER: PeerId = PeerId(0);

pub(super) fn ring() -> KeyRing {
    let entry = KeyEntry {
        principal: PRINCIPAL,
        key: &KEY,
    };
    KeyRing::load(
        &[PRINCIPAL],
        &[entry],
        KEY_EPOCH,
        &mut EngineBudget::new(1 << 20),
    )
    .expect("a ring of one peer")
}

fn input<'b>(direction: Direction, header: &'b [u8; 176], body: [&'b [u8]; 2]) -> MacInput<'b> {
    MacInput {
        endpoint: ENDPOINT,
        direction,
        header,
        body,
    }
}

fn reference(input: &MacInput<'_>) -> [u8; 16] {
    tag_reference::tag(
        &KEY,
        input.endpoint,
        input.direction as u8,
        input.header,
        &input.body.concat(),
    )
}

pub(super) fn drawn(kind: u8, seed: &mut u64) -> [u8; 176] {
    let mut header = [0u8; 176];
    for byte in &mut header {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *byte = *seed as u8;
    }
    header[10] = kind;
    header
}

#[test]
fn every_kind_byte_and_body_length_tags_as_the_reference() {
    let ring = ring();
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let body: Vec<u8> = (0..200u32).map(|at| (at * 7 + 3) as u8).collect();
    let lengths = [
        0usize, 1, 8, 15, 16, 17, 32, 51, 52, 53, 55, 56, 57, 63, 64, 65, 128,
    ];
    let mut tagged = 0;
    for kind in 0..=255u8 {
        let header = drawn(kind, &mut seed);
        let neighbour = drawn(kind.wrapping_add(7), &mut seed);
        for len in lengths {
            for split in [0, len / 2, len] {
                for direction in [Direction::ClientToOwner, Direction::OwnerToClient] {
                    let one = input(direction, &header, [&body[..split], &body[split..len]]);
                    let other = input(direction, &neighbour, [&body[..len], &[]]);
                    let want = [reference(&one), reference(&other)];
                    assert_eq!(
                        ring.tag(PEER, &one),
                        Some(want[0]),
                        "kind {kind}, {len} bytes split at {split}"
                    );
                    assert_eq!(
                        ring.tag_pair([PEER; 2], [&one, &other]),
                        Some(want),
                        "kind {kind} beside kind {}, {len} bytes",
                        neighbour[10]
                    );
                    tagged += 3;
                }
            }
        }
    }
    assert_eq!(tagged, 256 * 17 * 3 * 2 * 3);
}

#[test]
fn two_inputs_that_differ_in_the_epoch_alone_get_two_tags_under_one_key() {
    let fresh = || FRESH_FIRST_BLOCKS.with(std::cell::Cell::get);
    let mut seed = 0x0E90_C4E9_0C4E_0001u64;
    let body: Vec<u8> = (0..80u32).map(|at| (at * 5 + 1) as u8).collect();
    let digest = [0xD1u8; 16];
    for (kind, covered) in [
        (Kind::Get as u8, &[][..]),
        (Kind::Data as u8, &digest[..]),
        (Kind::PutData as u8, &body[..]),
        (0xEE, &[][..]),
    ] {
        let ring = ring();
        let first = drawn(kind, &mut seed);
        let mut second = first;
        second[175] ^= 1;
        let one = input(Direction::OwnerToClient, &first, [covered, &[]]);
        let other = input(Direction::OwnerToClient, &second, [covered, &[]]);
        let before = fresh();
        let tags = [
            ring.tag(PEER, &one),
            ring.tag(PEER, &other),
            ring.tag(PEER, &one),
        ];
        assert_eq!(
            tags,
            [
                Some(reference(&one)),
                Some(reference(&other)),
                Some(reference(&one))
            ],
            "kind {kind}: each tag is its own input's"
        );
        assert_ne!(
            tags[0], tags[1],
            "kind {kind}: the epoch alone tells the two tags apart"
        );
        assert_eq!(
            fresh() - before,
            3,
            "kind {kind}: each change of the epoch compresses one first block"
        );
        assert_eq!(
            ring.tag_pair([PEER; 2], [&one, &other]),
            Some([reference(&one), reference(&other)]),
            "kind {kind}: the pair"
        );
    }
}

fn be32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

type Read = Result<u8, FrameError>;

fn roads(bytes: &[u8]) -> (Option<u8>, Read, Read) {
    let quick = bytes
        .split_first_chunk::<HEADER_LEN>()
        .and_then(|(head, body)| canonical(head, body))
        .map(|kind| kind as u8);
    let read = |frame: super::frame::Frame<'_>| frame.header().kind as u8;
    (
        quick,
        parse(crc(), bytes, false).map(read),
        checked(crc(), bytes, false).map(read),
    )
}

fn frames() -> Vec<(String, Vec<u8>)> {
    let golden = goldens()
        .into_iter()
        .map(|(name, raw)| (format!("golden {name}"), raw.bytes()));
    vectors()
        .into_iter()
        .map(|(name, bytes)| (name.to_owned(), bytes))
        .chain(golden)
        .collect()
}

const FIELDS: [(&str, std::ops::Range<usize>); 28] = [
    ("magic", 0..8),
    ("version", 8..10),
    ("kind", 10..11),
    ("flags", 11..12),
    ("header length", 12..14),
    ("reserved", 14..16),
    ("principal", 16..20),
    ("key epoch", 20..24),
    ("owner nonce", 24..40),
    ("client nonce", 40..56),
    ("request", 56..64),
    ("sequence", 64..72),
    ("allocation", 72..80),
    ("total", 80..88),
    ("metadata length", 88..92),
    ("body length", 92..96),
    ("index", 96..100),
    ("count", 100..104),
    ("offset", 104..112),
    ("datagram length", 112..116),
    ("grant", 116..120),
    ("status", 120..122),
    ("status reserved", 122..124),
    ("remaining", 124..128),
    ("key", 128..160),
    ("header crc", 160..164),
    ("body crc", 164..168),
    ("epoch", 168..176),
];

fn body_at(bytes: &[u8]) -> usize {
    if bytes[10] == Kind::PutData as u8 {
        HEADER_LEN + HEADER_TAG_LEN
    } else {
        HEADER_LEN
    }
}

fn covered(bytes: &[u8]) -> Vec<u8> {
    let body = &bytes[body_at(bytes)..];
    if digested(bytes) {
        tag_reference::polyval([0x5A; 16], body).to_vec()
    } else {
        body.to_vec()
    }
}

/// DATA and PUT DATA tags use the POLYVAL digest of the frame body.
fn digested(bytes: &[u8]) -> bool {
    [Kind::Data as u8, Kind::PutData as u8].contains(&bytes[10])
}

fn digested_frames() -> Vec<(String, Kind, Vec<u8>)> {
    let found: Vec<_> = frames()
        .into_iter()
        .filter(|(_, bytes)| digested(bytes))
        .map(|(name, bytes)| {
            (
                name,
                Kind::from_wire(bytes[10]).expect("a listed kind"),
                bytes,
            )
        })
        .collect();
    let of = |kind| found.iter().filter(|row| row.1 == kind).count();
    assert!(of(Kind::Data) >= 5, "two vectors and three goldens");
    assert!(of(Kind::PutData) >= 4, "a vector and three goldens");
    found
}

fn outside(bytes: &[u8]) -> Vec<&'static str> {
    let ring = ring();
    let covered = covered(bytes);
    let tag_of = |header: &[u8; 176]| {
        let one = input(Direction::OwnerToClient, header, [&covered, &[]]);
        let tag = ring.tag(PEER, &one).expect("the ring's peer");
        assert_eq!(tag, reference(&one));
        tag
    };
    let header: [u8; 176] = bytes[..176].try_into().expect("a header");
    let tag = tag_of(&header);
    let mut out = Vec::new();
    for (name, range) in FIELDS {
        let kept: Vec<bool> = range
            .flat_map(|at| (0..8).map(move |bit| (at, 1u8 << bit)))
            .map(|(at, bit)| {
                let mut changed = header;
                changed[at] ^= bit;
                tag_of(&changed) != tag
            })
            .collect();
        assert!(
            kept.iter().all(|&bit| bit == kept[0]),
            "{name}: every bit of a field stands on one side"
        );
        if !kept[0] {
            out.push(name);
        }
    }
    out
}

#[test]
fn the_fields_outside_the_hash_are_the_header_crc_and_a_data_frames_fixed_fields() {
    let mut kinds = [[0usize; 3]; 30];
    for (name, bytes) in frames() {
        let kind = Kind::from_wire(bytes[10]).expect("a listed kind");
        let (layout, want): (usize, &[&str]) = if digested(&bytes) {
            (
                1,
                &[
                    "datagram length",
                    "grant",
                    "status",
                    "status reserved",
                    "remaining",
                    "header crc",
                ],
            )
        } else if bytes.len() == HEADER_LEN {
            (0, &["header crc"])
        } else {
            (2, &[])
        };
        assert_eq!(outside(&bytes), want, "{name}");
        kinds[kind as usize][layout] += 1;
    }
    let of =
        |layout: usize| -> Vec<usize> { (1..30).filter(|&kind| kinds[kind][layout] > 0).collect() };
    assert_eq!(of(1), [7, 16], "the digest layout is DATA's and PUT DATA's");
    assert_eq!(
        of(2),
        [1, 2, 3, 4, 21, 22, 23, 24, 25, 26],
        "the kinds whose body is hashed behind the whole header"
    );
    assert_eq!(
        of(0),
        [5, 8, 10, 11, 12, 13, 14, 15, 17, 18, 19, 20, 27, 28, 29],
        "the kinds whose input ends in the third block"
    );
    let listed = (1..30).filter(|kind| !matches!(kind, 6 | 9));
    for (kind, layouts) in listed.map(|kind| (kind, kinds[kind])) {
        let layouts = layouts.iter().filter(|&&count| count > 0).count();
        assert_eq!(layouts, 1, "kind {kind} has one layout");
    }
}

fn field(kind: Kind, field: Field) -> FrameError {
    FrameError::Field { kind, field }
}

fn refused(bytes: &[u8], want: FrameError, what: &str) {
    let (quick, parsed, ordered) = roads(bytes);
    assert_eq!(parsed, Err(want), "{what}: parse");
    assert_eq!(ordered, Err(want), "{what}: the ordered checks");
    assert_eq!(quick, None, "{what}: the quick check's fields");
}

#[test]
fn a_planted_header_crc_is_refused_on_both_roads_at_every_other_value() {
    let mut planted = 0;
    for (name, bytes) in frames() {
        let kind = bytes[10];
        assert_eq!(roads(&bytes), (Some(kind), Ok(kind), Ok(kind)), "{name}");
        let computed = be32(&bytes, 160);
        for at in 160..164 {
            for value in (0..=255u8).filter(|&value| value != bytes[at]) {
                let mut changed = bytes.clone();
                changed[at] = value;
                let stored = be32(&changed, 160);
                let want = FrameError::HeaderCrc { stored, computed };
                assert_eq!(
                    roads(&changed),
                    (Some(kind), Err(want), Err(want)),
                    "{name} byte {at} holding {value}: the fields hold, so the checksum alone refuses"
                );
                planted += 1;
            }
        }
    }
    assert_eq!(planted, frames().len() * 4 * 255);
}

#[test]
fn a_planted_fixed_field_of_data_is_refused_on_both_roads_under_a_recomputed_header_crc() {
    for (name, kind, bytes) in &digested_frames() {
        let received = bytes.len() - body_at(bytes);
        for at in 112..128 {
            for value in (0..=255u8).filter(|&value| value != bytes[at]) {
                let mut changed = bytes.clone();
                changed[at] = value;
                reseal(&mut changed);
                let want = match at {
                    112..116 => FrameError::DatagramLen {
                        declared: be32(&changed, 112),
                        received,
                    },
                    116..120 => field(*kind, Field::Grant),
                    120..122 => field(*kind, Field::Status),
                    122..124 => FrameError::Reserved,
                    _ => field(*kind, Field::Remaining),
                };
                refused(&changed, want, &format!("{name} byte {at} holding {value}"));
            }
        }
    }
}

#[test]
fn a_data_frames_length_is_held_by_the_fragment_rule_apart_from_the_received_length() {
    let fragment = super::geometry::FRAGMENT_LEN as usize;
    let mut lengths = std::collections::BTreeSet::new();
    for (name, kind, bytes) in &digested_frames() {
        let lead = body_at(bytes);
        let held = bytes.len() - lead;
        let total = u64::from_be_bytes(bytes[80..88].try_into().expect("the total"));
        let offset = u64::from_be_bytes(bytes[104..112].try_into().expect("the offset"));
        assert_eq!(
            held as u64,
            (total - offset).min(fragment as u64),
            "{name}: the lesser of the fragment length and the total less the offset"
        );
        lengths.insert((*kind as u8, held));
        let far = [
            2 * fragment,
            65_535,
            65_536,
            65_536 + held,
            (1 << 24) + held,
        ];
        for declared in (0..=fragment + 1).chain(far).filter(|&len| len != held) {
            let mut changed = bytes[..HEADER_LEN].to_vec();
            changed[112..116].copy_from_slice(&(declared as u32).to_be_bytes());
            changed.resize(lead + declared, 0xB7);
            reseal(&mut changed);
            let want = field(*kind, Field::DatagramLen);
            refused(
                &changed,
                want,
                &format!("{name} declaring and holding {declared}"),
            );
        }
        let others = [0, held.saturating_sub(1), held + 1, held + fragment];
        for received in others.into_iter().filter(|&received| received != held) {
            let mut changed = bytes[..HEADER_LEN].to_vec();
            changed.resize(lead + received, 0xB7);
            let want = FrameError::DatagramLen {
                declared: held as u32,
                received,
            };
            refused(
                &changed,
                want,
                &format!("{name} holding {received} of {held}"),
            );
        }
    }
    for kind in [Kind::Data as u8, Kind::PutData as u8] {
        assert!(
            lengths.contains(&(kind, fragment))
                && lengths
                    .iter()
                    .any(|&(of, len)| of == kind && len < fragment),
            "kind {kind}: a whole fragment and a last one: {lengths:?}"
        );
    }
}

#[test]
fn the_data_keys_input_differs_from_every_version_4_frames_in_the_version_field() {
    let (owner, client) = ([0xA7u8; 16], [0xC3u8; 16]);
    let mut label = [0u8; 176];
    label[..16].copy_from_slice(b"IMGNET01DATA KEY");
    label[16..32].copy_from_slice(&owner);
    label[32..48].copy_from_slice(&client);
    let derivation =
        tag_reference::mac_input(ENDPOINT, Direction::OwnerToClient as u8, &label, &[]);
    assert_eq!(derivation.len(), 180, "the layout of an empty covered body");
    assert_eq!(
        &derivation[24..26],
        b"DA",
        "the label's bytes at the version field"
    );
    let ring = ring();
    let body: Vec<u8> = (0..100u32).map(|at| (at * 11 + 5) as u8).collect();
    let key = tag_reference::tag(&KEY, ENDPOINT, Direction::OwnerToClient as u8, &label, &[]);
    assert_eq!(key, tag_reference::data_key(&KEY, ENDPOINT, owner, client));
    assert_eq!(
        ring.data_digest(PEER, ENDPOINT, (owner, client), [&body[..37], &body[37..]]),
        Some(tag_reference::polyval(key, &body)),
        "the ring digests under the key this input derives"
    );
    for (name, bytes) in frames() {
        let header: &[u8; 176] = bytes[..176].try_into().expect("a header");
        let direction = Kind::from_wire(bytes[10])
            .expect("a listed kind")
            .direction();
        let input = tag_reference::mac_input(ENDPOINT, direction as u8, header, &covered(&bytes));
        assert_eq!(
            &input[24..26],
            [0, 5],
            "{name}: the version field in the first block"
        );
        assert_eq!(
            input[26], bytes[10],
            "{name}: the kind byte in the first block"
        );
        assert_eq!(
            input.len() == 180,
            bytes.len() == HEADER_LEN || digested(&bytes),
            "{name}: the input's length"
        );
    }
    let mut frame = label.to_vec();
    frame.resize(HEADER_LEN, 0);
    let found = u16::from_be_bytes(*b" K");
    refused(
        &frame,
        FrameError::HeaderLen { found },
        "the label as a header",
    );
    frame[12..14].copy_from_slice(&(HEADER_LEN as u16).to_be_bytes());
    let found = u16::from_be_bytes(*b"DA");
    refused(
        &frame,
        FrameError::Version { found },
        "the label with a header's length",
    );
}

#[test]
fn the_committed_tags_hold_on_the_lone_paired_grouped_portable_and_wide_paths() {
    let all = vectors();
    let mut kinds = std::collections::BTreeSet::new();
    for ring in [ring(), ring().with_portable_lanes()] {
        let frames: Vec<_> = all
            .iter()
            .map(|(name, bytes)| (*name, parse(crc(), bytes, false).expect("canonical")))
            .collect();
        let mut digests = vec![[0u8; 16]; frames.len()];
        let inputs: Vec<MacInput<'_>> = frames
            .iter()
            .zip(&all)
            .zip(&mut digests)
            .map(|(((_, frame), (_, bytes)), digest)| {
                let direction = frame.header().kind.direction();
                let header = bytes.first_chunk::<HEADER_LEN>().expect("a header");
                ring.mac_input(
                    PEER,
                    header,
                    [frame.raw_body(), &[]],
                    (ENDPOINT, direction),
                    digest,
                )
                .expect("a sender's input")
            })
            .collect();
        let sent: Vec<[u8; 16]> = frames.iter().map(|(_, frame)| frame.header().tag).collect();
        let count = frames.len();
        for (at, (name, frame)) in frames.iter().enumerate() {
            kinds.insert(frame.header().kind as u8);
            let direction = frame.header().kind.direction();
            assert_eq!(ring.tag(PEER, &inputs[at]), Some(sent[at]), "{name} alone");
            assert!(
                ring.authenticate(frame, PEER, ENDPOINT, direction).is_ok(),
                "{name} alone"
            );
            if frame.header().kind == Kind::Data {
                let header = frame.header();
                let nonces = (header.owner_nonce, header.client_nonce);
                let kept = ring
                    .data_digest(PEER, ENDPOINT, nonces, [frame.raw_body(), &[]])
                    .expect("the ring's peer");
                let encoded = all[at].1.first_chunk::<HEADER_LEN>().expect("a header");
                let ahead = ring
                    .mac_input_digested(
                        encoded,
                        frame.raw_body().len(),
                        (ENDPOINT, direction),
                        &kept,
                    )
                    .expect("a DATA frame's input");
                assert_eq!(
                    ring.tag(PEER, &ahead),
                    Some(sent[at]),
                    "{name} from a kept digest"
                );
            }
            let near: [usize; 4] = std::array::from_fn(|step| (at + step) % count);
            let pair = ring.tag_pair([PEER; 2], [&inputs[near[0]], &inputs[near[1]]]);
            assert_eq!(
                pair,
                Some([sent[near[0]], sent[near[1]]]),
                "{name} in a pair"
            );
            let three =
                ring.tag_group::<3>(std::array::from_fn(|step| (PEER, &inputs[near[step]])));
            assert_eq!(
                three,
                Some(std::array::from_fn(|step| sent[near[step]])),
                "{name} in three"
            );
            let four = ring.tag_group::<4>(std::array::from_fn(|step| (PEER, &inputs[near[step]])));
            assert_eq!(four, Some(near.map(|at| sent[at])), "{name} in four");
            let same: Vec<_> = (frames.iter().cycle().skip(at))
                .filter(|(_, other)| other.header().kind.direction() == direction)
                .take(4)
                .map(|(_, other)| (other, PEER))
                .collect();
            let (first, second) = ring.authenticate_pair(same[0], same[1], ENDPOINT, direction);
            assert!(first.is_ok() && second.is_ok(), "{name} checked in a pair");
            let three: [_; 3] = std::array::from_fn(|step| same[step]);
            let checked = ring.authenticate_group(three, ENDPOINT, direction);
            assert!(checked.iter().all(Result::is_ok), "{name} checked in three");
            let four: [_; 4] = std::array::from_fn(|step| same[step]);
            let checked = ring.authenticate_group(four, ENDPOINT, direction);
            assert!(checked.iter().all(Result::is_ok), "{name} checked in four");
        }
        for len in (1..=17).chain([count]) {
            for start in (0..count).step_by(7) {
                let batch: Vec<_> = (0..len)
                    .map(|step| inputs[(start + step) % count])
                    .collect();
                let want: Vec<_> = (0..len).map(|step| sent[(start + step) % count]).collect();
                let mut tags = vec![[0u8; 16]; len];
                assert_eq!(ring.tags(PEER, &batch, &mut tags), Some(()));
                assert_eq!(tags, want, "a batch of {len} from {start}");
                let mut tags = vec![[0u8; 16]; len];
                if len <= 16 && ring.vector_pass(PEER, &batch, &mut tags) {
                    assert_eq!(tags, want, "the vector pass over {len} from {start}");
                }
            }
        }
    }
    assert_eq!(kinds.len(), 27, "a vector of every kind");
}

#[test]
fn a_data_body_cut_at_a_trailing_zero_keeps_its_tag_and_is_refused_by_the_fragment_rule() {
    let ring = ring();
    for (vector, kind, direction) in [
        ("v5-data-final", Kind::Data, Direction::OwnerToClient),
        ("v5-put-data", Kind::PutData, Direction::ClientToOwner),
    ] {
        let header_tagged = |bytes: &mut [u8]| {
            if kind == Kind::PutData {
                let header = &bytes[..HEADER_LEN];
                let tag = tag_reference::header_tag(&KEY, ENDPOINT, direction as u8, header);
                bytes[HEADER_LEN..HEADER_LEN + HEADER_TAG_LEN].copy_from_slice(&tag);
            }
        };
        let sealed = |bytes: &mut Vec<u8>| {
            reseal(bytes);
            let header: [u8; HEADER_LEN] = bytes[..HEADER_LEN].try_into().expect("a header");
            let mut digest = [0; 16];
            let input = ring
                .mac_input(
                    PEER,
                    &header,
                    [&bytes[body_at(bytes)..], &[]],
                    (ENDPOINT, direction),
                    &mut digest,
                )
                .expect("a sender's input");
            let tag = ring.tag(PEER, &input).expect("the ring's peer");
            bytes[176..192].copy_from_slice(&tag);
            header_tagged(&mut bytes[..]);
            (digest, tag)
        };
        let authentic = |bytes: &[u8]| {
            let frame = parse(crc(), bytes, false).expect("canonical");
            ring.authenticate(&frame, PEER, ENDPOINT, direction)
                .map(|_| ())
        };
        let (_, mut sent) = (frames().into_iter())
            .find(|(name, _)| name == vector)
            .expect("the last fragment's vector");
        assert_eq!(sent[10], kind as u8, "{vector}");
        let lead = body_at(&sent);
        let held = sent.len() - lead;
        assert!(
            (4..15).contains(&(held % 16)),
            "{vector}: one byte less and one more stay inside the body's last block"
        );
        sent[lead + held - 3..].fill(0);
        let body_crc = bitwise_crc32c(&sent[lead..]);
        sent[164..168].copy_from_slice(&body_crc.to_be_bytes());
        let (digest, tag) = sealed(&mut sent);
        assert_eq!(authentic(&sent), Ok(()), "{vector}");
        let whole = parse(crc(), &sent, false).expect("canonical");
        assert!(
            whole.check_body(crc()).is_ok(),
            "{vector}: the whole body passes its crc"
        );

        for grown in [false, true] {
            let what = if grown { "grown by a zero" } else { "cut" };
            let mut changed = sent.clone();
            changed.resize(sent.len() + 1 - 2 * usize::from(!grown), 0);
            let len = (changed.len() - lead) as u32;
            changed[112..116].copy_from_slice(&len.to_be_bytes());
            assert_eq!(
                sealed(&mut changed),
                (digest, tag),
                "{vector}: the digest and the tag read the body {what} as the whole one"
            );
            refused(
                &changed,
                field(kind, Field::DatagramLen),
                &format!("{vector}: the body {what}"),
            );

            let step = |value: u64| if grown { value + 1 } else { value - 1 };
            let total = step(u64::from_be_bytes(
                changed[80..88].try_into().expect("the total"),
            ));
            changed[80..88].copy_from_slice(&total.to_be_bytes());
            let body = step(u64::from(be32(&changed, 92))) as u32;
            changed[92..96].copy_from_slice(&body.to_be_bytes());
            reseal(&mut changed);
            header_tagged(&mut changed[..]);
            assert_eq!(
                authentic(&changed),
                Err(super::auth::AuthError::Tag),
                "{vector}: a total that admits the body {what} changes the tag's input"
            );
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|at| u8::from_str_radix(&text[2 * at..2 * at + 2], 16).expect("a hex pair"))
        .collect()
}

#[test]
fn the_reference_meets_the_published_sha_256_hmac_and_polyval_vectors() {
    assert_eq!(
        hex(&tag_reference::sha256(b"abc")),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        hex(&tag_reference::sha256(b"")),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let two_blocks = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
    assert_eq!(
        hex(&tag_reference::sha256(two_blocks)),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    assert_eq!(
        hex(&tag_reference::hmac_sha256(&[0x0b; 20], b"Hi There")),
        "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
    );
    assert_eq!(
        hex(&tag_reference::hmac_sha256(
            b"Jefe",
            b"what do ya want for nothing?"
        )),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    assert_eq!(
        hex(&tag_reference::hmac_sha256(
            &[0xaa; 131],
            b"Test Using Larger Than Block-Size Key - Hash Key First"
        )),
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
    let key: [u8; 16] = unhex("25629347589242761d31f826ba4b757b")
        .try_into()
        .expect("a key");
    let blocks = unhex("4f4f95668c83dfb6401762bb2d01a262d1a24ddd2721d006bbe45f20d3c9f362");
    assert_eq!(
        hex(&tag_reference::polyval(key, &blocks)),
        "f7a3b47b846119fae5b7866cf5e5b77e"
    );
}

#[test]
fn an_invalidate_and_the_invalidated_that_answers_it_compress_one_first_block_each() {
    let fresh = || FRESH_FIRST_BLOCKS.with(std::cell::Cell::get);
    let mut seed = 0x0E90_C4E9_0C4E_0002u64;
    let ring = ring();
    let asked = drawn(Kind::Invalidate as u8, &mut seed);
    let answered = drawn(Kind::Invalidated as u8, &mut seed);
    let asks = input(Direction::ClientToOwner, &asked, [&[], &[]]);
    let answers = input(Direction::OwnerToClient, &answered, [&[], &[]]);
    let before = fresh();
    for _ in 0..3 {
        assert_eq!(ring.tag(PEER, &asks), Some(reference(&asks)));
        assert_eq!(ring.tag(PEER, &answers), Some(reference(&answers)));
    }
    assert_eq!(
        fresh() - before,
        2,
        "three invalidations answered one behind another compress each kind's first block once; the wrong form \
         keeps one memo place for both kinds and compresses six"
    );
}
