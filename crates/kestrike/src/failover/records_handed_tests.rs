use super::tests::{STANDBY_GOLDEN, unhex};
use super::*;

const DIGEST: [u8; HANDED] = [
    0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xb0, 0xb1, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7,
];

/// The format-3 golden under version 8 with its standby field at `standby` and the digest behind it.
fn golden(standby: u64) -> Vec<u8> {
    let mut bytes = unhex(STANDBY_GOLDEN);
    bytes[4..6].copy_from_slice(&8u16.to_be_bytes());
    bytes[SHARD_LEN..SHARD_MAX].copy_from_slice(&standby.to_be_bytes());
    bytes.extend_from_slice(&DIGEST);
    bytes
}

fn named() -> ShardRecord {
    ShardRecord::decode(&unhex(STANDBY_GOLDEN)).expect("the format-3 golden decodes")
}

fn handed() -> ShardRecord {
    ShardRecord {
        standby: None,
        handed: Some(Handed::new(DIGEST)),
        ..named()
    }
}

#[test]
fn a_record_with_a_digest_is_format_3_s_layout_under_version_8_and_the_digest_with_or_without_a_standby()
 {
    let standby = named().standby.expect("the golden names a standby");
    for (named, field) in [(None, 0), (Some(standby), standby.get())] {
        let record = ShardRecord {
            standby: named,
            ..handed()
        };
        let bytes = golden(field);
        assert_eq!((bytes.len(), HANDED_LEN), (283, 283));
        assert_eq!(record.encode(), bytes, "{named:?}");
        assert_eq!(ShardRecord::decode(&bytes), Ok(record), "{named:?}");
    }
}

/// One version holds the record on both sides of `2^32`, where formats 2, 3 and 4 each have a second one.
#[test]
fn a_record_with_a_digest_keeps_version_8_past_two_to_the_32() {
    let session = 3 << 32 | 10;
    for end in [1 << 20, NARROW_END, NARROW_END + 1, LSN_READ_LIMIT + 1] {
        let suffix = Suffix {
            session,
            start: 150,
            certified: 150,
            end,
        };
        let record = ShardRecord {
            ancestry: Ancestry::new(&[suffix]).unwrap(),
            ..handed()
        };
        let bytes = record.encode();
        assert_eq!((record.version(), &bytes[4..6]), (8, &[0, 8][..]), "{end}");
        assert_eq!(ShardRecord::decode(&bytes), Ok(record), "{end}");
    }
    let past = Suffix {
        session,
        start: 150,
        certified: 150,
        end: LSN_READ_LIMIT + 2,
    };
    let record = ShardRecord {
        ancestry: Ancestry::new(&[past]).unwrap(),
        ..handed()
    };
    assert_eq!(
        ShardRecord::decode(&record.encode()),
        Err(CodecError::Field)
    );
}

#[test]
fn format_8_refuses_every_record_no_transfer_writes() {
    let held = handed();
    let cases = [
        (
            "no checkpoint",
            ShardRecord {
                checkpoint: None,
                cut: 0,
                ancestry: Ancestry::default(),
                ..held
            },
            CodecError::Field,
        ),
        (
            "the first attempt, which no transfer ends",
            ShardRecord {
                attempts: 1,
                ancestry: Ancestry::default(),
                ..held
            },
            CodecError::Field,
        ),
        (
            "the owner as standby",
            ShardRecord {
                standby: Some(held.owner),
                ..held
            },
            CodecError::Field,
        ),
        (
            "a single reach",
            ShardRecord {
                spare: None,
                reach: Reach::Instance,
                ..held
            },
            CodecError::Version,
        ),
    ];
    for (what, record, refusal) in cases {
        assert_eq!(
            ShardRecord::decode(&record.encode()),
            Err(refusal),
            "{what}"
        );
    }
    let second = ShardRecord {
        attempts: 2,
        ancestry: Ancestry::default(),
        ..held
    };
    assert_eq!(ShardRecord::decode(&second.encode()), Ok(second));
}

#[test]
fn version_8_and_283_bytes_stand_together_alone() {
    let bytes = golden(0);
    for version in (0..=7).chain([9, 0x0800, u16::MAX]) {
        let mut other = bytes.clone();
        other[4..6].copy_from_slice(&version.to_be_bytes());
        assert_eq!(
            ShardRecord::decode(&other),
            Err(CodecError::Version),
            "version {version} at 283 bytes"
        );
    }
    for len in [SHARD_LEN, SHARD_MAX, SINGLE_REACH_LEN] {
        let mut other = bytes.clone();
        other.resize(len, 0);
        assert_eq!(
            ShardRecord::decode(&other),
            Err(CodecError::Version),
            "version 8 at {len} bytes"
        );
    }
    for len in [HANDED_LEN - 1, HANDED_LEN + 1] {
        let mut other = bytes.clone();
        other.resize(len, 0);
        assert_eq!(
            ShardRecord::decode(&other),
            Err(CodecError::Length),
            "{len}"
        );
    }
}

/// Only a tenure change writes or removes the digest, so a replacement of any other kind that does either is refused.
#[test]
fn a_plain_successor_keeps_the_digest_it_finds() {
    let (without, with) = (named(), handed());
    let with = ShardRecord {
        standby: without.standby,
        ..with
    };
    let other = ShardRecord {
        handed: Some(Handed::new([0; HANDED])),
        ..with
    };
    assert_eq!(with.succeeds(&with), Ok(()));
    for (next, prior) in [(with, without), (without, with), (other, with)] {
        assert_eq!(next.succeeds(&prior), Err(SuccessorRule::Tenure));
    }
}

#[test]
fn no_create_introduces_format_8() {
    assert!(!handed().creatable());
    assert!(handed().storable());
}
