//! Shard format 4: a record whose reach is `Instance` or `Attached` encodes 313 bytes and decodes back for every
//! label state and binding, each malformed part of the format refuses with its codec error, a format-4 record that
//! names a spare or a standby refuses `Field`, and a replace that changes the reach, the label or the binding breaks
//! the tenure rule.

use super::tests::{SHARD_GOLDEN, hex, host, shard, unhex};
use super::*;

const SINGLE: [Reach; 2] = [Reach::Instance, Reach::Attached];

fn instance() -> InstanceId {
    InstanceId::new("i-0123456789abcdef0").unwrap()
}

fn single(reach: Reach, label: Option<Label>, binding: Option<TenureBinding>) -> ShardRecord {
    ShardRecord {
        spare: None,
        reach,
        label,
        binding,
        ..shard()
    }
}

fn labels() -> [Option<Label>; 3] {
    let label = |state| Label {
        state,
        id: FormatId(core::array::from_fn(|i| 0x50 + i as u8)),
    };
    [
        None,
        Some(label(LabelState::Pending)),
        Some(label(LabelState::Committed)),
    ]
}

fn bindings() -> [Option<TenureBinding>; 2] {
    let binding = TenureBinding {
        instance: instance(),
        execution: Execution::new(core::array::from_fn(|i| 0xc0 + i as u8)),
    };
    [None, Some(binding)]
}

fn expected(record: &ShardRecord) -> Vec<u8> {
    let mut bytes = ShardRecord {
        reach: Reach::Shared,
        label: None,
        binding: None,
        ..*record
    }
    .encode();
    assert_eq!(bytes.len(), SHARD_LEN);
    bytes[5] = 4;
    bytes.extend([0; 8]);
    bytes.push(match record.reach {
        Reach::Shared => 0,
        Reach::Instance => 1,
        Reach::Attached => 2,
    });
    bytes.push(match record.label.map(|label| label.state) {
        None => 0,
        Some(LabelState::Pending) => 1,
        Some(LabelState::Committed) => 2,
    });
    bytes.extend(record.label.map_or([0; LABEL_ID], |label| label.id.0));
    bytes.extend(
        record
            .binding
            .map_or([0; INSTANCE_FIELD], |b| b.instance.field()),
    );
    bytes.extend(
        record
            .binding
            .map_or([0; EXECUTION], |b| b.execution.bytes()),
    );
    bytes
}

#[test]
fn each_reach_has_its_own_word() {
    assert_eq!(REACHES.map(Reach::word), ["shared", "instance", "attached"]);
}

#[test]
fn a_single_reach_record_encodes_format_4_and_round_trips_for_both_reach_values() {
    for reach in SINGLE {
        for label in labels() {
            for binding in bindings() {
                let record = single(reach, label, binding);
                let bytes = record.encode();
                assert_eq!((bytes.len(), SINGLE_REACH_LEN), (313, 313));
                assert_eq!(bytes, expected(&record), "{reach:?} {label:?} {binding:?}");
                assert_eq!(ShardRecord::decode(&bytes), Ok(record));
            }
        }
    }
    let short = TenureBinding {
        instance: InstanceId::new("i-01234567").unwrap(),
        ..bindings()[1].unwrap()
    };
    let record = single(Reach::Instance, None, Some(short));
    let bytes = record.encode();
    assert_eq!(
        &bytes[BINDING_AT..BINDING_AT + INSTANCE_FIELD],
        b"\x0ai-01234567\0\0\0\0\0\0\0\0\0"
    );
    assert_eq!(
        &bytes[BINDING_AT + INSTANCE_FIELD..],
        &short.execution.bytes()
    );
    assert_eq!(ShardRecord::decode(&bytes), Ok(record));
    assert_eq!(hex(&shard().encode()), SHARD_GOLDEN);
    let shared = ShardRecord::decode(&unhex(SHARD_GOLDEN)).unwrap();
    assert_eq!(
        (shared.reach, shared.label, shared.binding),
        (Reach::Shared, None, None)
    );
}

/// The byte range of a shard record's spare part: its flag, its volume field and its host.
const SPARE: core::ops::Range<usize> =
    HEAD + 8 + VOLUME + 12..HEAD + 8 + VOLUME + 12 + 1 + VOLUME + 8;
const BINDING_AT: usize = SHARD_MAX + 1 + 1 + LABEL_ID;

#[test]
fn a_label_id_whose_last_byte_alone_is_nonzero_round_trips_under_pending_and_committed() {
    let mut id = [0; LABEL_ID];
    id[LABEL_ID - 1] = 1;
    for reach in SINGLE {
        for state in [LabelState::Pending, LabelState::Committed] {
            let label = Label {
                state,
                id: FormatId(id),
            };
            let record = single(reach, Some(label), None);
            let bytes = record.encode();
            assert_eq!(bytes.len(), SINGLE_REACH_LEN);
            assert_eq!(bytes[SHARD_MAX + 2..SHARD_MAX + 2 + LABEL_ID], id);
            assert_eq!(
                ShardRecord::decode(&bytes),
                Ok(record),
                "{reach:?} {state:?}"
            );
        }
    }
}

#[test]
fn format_4_decoding_refuses_each_malformed_part() {
    let bound = single(Reach::Attached, labels()[2], bindings()[1]);
    let pending = single(Reach::Instance, labels()[1], None);
    let bare = single(Reach::Instance, None, None);
    let patched = |record: &ShardRecord, at: usize, value: &[u8]| {
        let mut bytes = record.encode();
        bytes[at..at + value.len()].copy_from_slice(value);
        ShardRecord::decode(&bytes)
    };
    let mut unparsed = [0; INSTANCE_FIELD];
    unparsed[0] = 10;
    unparsed[1..11].copy_from_slice(b"i-0123456z");
    let mut padded = instance().field();
    padded[0] = 10;
    let cases = [
        (
            "reach byte 0",
            patched(&bound, SHARD_MAX, &[0]),
            CodecError::Flag,
        ),
        (
            "reach byte 3",
            patched(&bound, SHARD_MAX, &[3]),
            CodecError::Flag,
        ),
        (
            "label state 3",
            patched(&bound, SHARD_MAX + 1, &[3]),
            CodecError::Flag,
        ),
        (
            "an ID under no label",
            patched(&bare, SHARD_MAX + 2, &[1]),
            CodecError::Flag,
        ),
        (
            "a zero ID under a pending label",
            patched(&pending, SHARD_MAX + 2, &[0; LABEL_ID]),
            CodecError::Flag,
        ),
        (
            "a zero ID under a committed label",
            patched(&bound, SHARD_MAX + 2, &[0; LABEL_ID]),
            CodecError::Flag,
        ),
        (
            "an instance byte behind a zero length",
            patched(&bare, BINDING_AT + 4, &[1]),
            CodecError::Flag,
        ),
        (
            "execution bytes with no instance",
            patched(&bare, BINDING_AT + INSTANCE_FIELD, &[1]),
            CodecError::Flag,
        ),
        (
            "an instance field that does not parse",
            patched(&bare, BINDING_AT, &unparsed),
            CodecError::Field,
        ),
        (
            "an instance field with nonzero padding",
            patched(&bare, BINDING_AT, &padded),
            CodecError::Field,
        ),
        (
            "a nonzero standby",
            patched(&bare, SHARD_LEN, &13u64.to_be_bytes()),
            CodecError::Field,
        ),
        (
            "version 3 at 313 bytes",
            patched(&bound, 5, &[3]),
            CodecError::Version,
        ),
    ];
    for (why, decoded, error) in cases {
        assert_eq!(decoded, Err(error), "{why}");
    }
    let bytes = bound.encode();
    for len in [SINGLE_REACH_LEN - 1, SINGLE_REACH_LEN + 1] {
        let mut resized = bytes.clone();
        resized.resize(len, 0);
        assert_eq!(
            ShardRecord::decode(&resized),
            Err(CodecError::Length),
            "{len}"
        );
    }
    let mut version_4 = ShardRecord {
        standby: Some(host(13)),
        ..shard()
    }
    .encode();
    version_4[5] = 4;
    assert_eq!(ShardRecord::decode(&version_4), Err(CodecError::Version));
}

/// Asserts that `decode` refuses `Field` for the format-4 encoding of a record that names a spare and of one that
/// names a standby, each of which the encoder writes as given.
fn names_no_second_host(decode: impl Fn(&[u8]) -> Result<ShardRecord, CodecError>) {
    for reach in SINGLE {
        let spared = ShardRecord {
            spare: shard().spare,
            ..single(reach, None, None)
        };
        let standby = ShardRecord {
            standby: Some(host(13)),
            ..single(reach, None, None)
        };
        for (part, record) in [("spare", spared), ("standby", standby)] {
            let bytes = record.encode();
            assert_eq!(bytes.len(), SINGLE_REACH_LEN);
            assert_eq!(
                decode(&bytes),
                Err(CodecError::Field),
                "a format-4 record that names a {part} refuses"
            );
        }
    }
}

#[test]
fn a_format_4_record_that_names_a_spare_or_a_standby_refuses_field() {
    names_no_second_host(ShardRecord::decode);
}

#[test]
#[should_panic(expected = "a format-4 record that names a spare refuses\n  left: Ok(ShardRecord")]
fn negative_control_a_decoder_without_the_spare_rule_admits_a_record_that_names_a_spare() {
    names_no_second_host(|bytes| {
        let mut cleared = bytes.to_vec();
        cleared[SPARE].fill(0);
        ShardRecord::decode(&cleared)
    });
}

#[test]
#[should_panic(expected = "a format-4 record that names a standby refuses\n  left: Ok(ShardRecord")]
fn negative_control_a_decoder_without_the_standby_rule_admits_a_record_that_names_a_standby() {
    names_no_second_host(|bytes| {
        let mut cleared = bytes.to_vec();
        cleared[SHARD_LEN..SHARD_MAX].fill(0);
        ShardRecord::decode(&cleared)
    });
}

#[test]
fn a_reach_label_or_binding_change_breaks_the_tenure_rule() {
    let prior = single(Reach::Instance, labels()[1], bindings()[1]);
    let (label, bound) = (labels()[1].unwrap(), bindings()[1].unwrap());
    let changed = [
        ShardRecord {
            reach: Reach::Attached,
            ..prior
        },
        ShardRecord {
            reach: Reach::Shared,
            label: None,
            binding: None,
            ..prior
        },
        ShardRecord {
            label: labels()[2],
            ..prior
        },
        ShardRecord {
            label: None,
            ..prior
        },
        ShardRecord {
            binding: None,
            ..prior
        },
        ShardRecord {
            label: Some(Label {
                id: FormatId([0xa5; LABEL_ID]),
                ..label
            }),
            ..prior
        },
        ShardRecord {
            binding: Some(TenureBinding {
                instance: InstanceId::new("i-0fedcba9876543210").unwrap(),
                ..bound
            }),
            ..prior
        },
        ShardRecord {
            binding: Some(TenureBinding {
                execution: Execution::new([0x3c; EXECUTION]),
                ..bound
            }),
            ..prior
        },
    ];
    for next in changed {
        assert_eq!(
            next.succeeds(&prior),
            Err(SuccessorRule::Tenure),
            "{next:?}"
        );
        assert_eq!(
            prior.succeeds(&next),
            Err(SuccessorRule::Tenure),
            "{next:?}"
        );
    }
    assert_eq!(prior.succeeds(&prior), Ok(()));
}

pub(super) const SINGLE_REACH_GOLDEN: &str = concat!(
    "53485244",
    "0004",
    "00000007",
    "00000003",
    "06",
    "766f6c2d3061",
    "000000000000000000000000000000",
    "000000000000000b",
    "00000005",
    "00",
    "00000000000000000000000000000000000000000000",
    "0000000000000000",
    "01",
    "00000002",
    "000000030000000a",
    "00000009",
    "00000028",
    "0000000000000064",
    "0004",
    "00010000",
    "11111111111111111111111111111111",
    "02",
    "0000000300000008000000000000005a000000000000008c000000000000008c",
    "000000030000000a000000000000008c000000000000009600000000000000a0",
    "00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000",
    "02",
    "02",
    "505152535455565758595a5b5c5d5e5f",
    "13",
    "692d3031323334353637383961626364656630",
    "c0c1c2c3c4c5c6c7",
);

#[test]
fn a_format_4_record_encodes_its_golden_bytes() {
    let record = single(Reach::Attached, labels()[2], bindings()[1]);
    let golden = SINGLE_REACH_GOLDEN;
    assert_eq!(hex(&record.encode()), golden);
    assert_eq!(ShardRecord::decode(&unhex(golden)), Ok(record));
}

#[test]
fn a_corrupted_format_4_record_refuses_or_re_encodes_its_bytes() {
    let fixtures = [
        single(Reach::Attached, labels()[2], bindings()[1]).encode(),
        single(Reach::Instance, None, None).encode(),
    ];
    for golden in &fixtures {
        assert_eq!(golden.len(), SINGLE_REACH_LEN);
        for mask in 1..=u8::MAX {
            for at in 0..golden.len() {
                let mut bytes = golden.clone();
                bytes[at] ^= mask;
                if let Ok(value) = ShardRecord::decode(&bytes) {
                    assert_eq!(value.encode(), bytes, "byte {at} mask {mask:#x}");
                }
            }
        }
    }
}
