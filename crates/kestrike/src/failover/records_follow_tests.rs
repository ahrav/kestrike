//! Shard format 8 stores the [`Follow`] fields after the eight-byte standby slot.

use super::tests::{SHARD_GOLDEN, STANDBY_GOLDEN, hex, host, shard, unhex};
use super::*;

const MEMBER_AT: usize = SHARD_MAX;
const COUNT_AT: usize = MEMBER_AT + 4;
const INDEX_AT: usize = COUNT_AT + 1;
const UNDER_AT: usize = INDEX_AT + 1;
const ATTEMPTS_AT: usize = 44;
const SPARE_AT: usize = 48;

pub(super) const FOLLOWER_GOLDEN: &str = concat!(
    "53485244",
    "0008",
    "00000007",
    "00000003",
    "06",
    "766f6c2d3061",
    "000000000000000000000000000000",
    "000000000000000b",
    "00000005",
    "00",
    "00",
    "000000000000000000000000000000000000000000",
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
    "00000008",
    "02",
    "01",
    "00000006",
);

fn shard_id(value: u32) -> Shard {
    Shard::new(value).unwrap()
}

fn follow(index: u8, under: u32) -> Follow {
    Follow {
        leader: shard_id(if index == 0 { 7 } else { 8 }),
        range: Split::new(2, index).unwrap(),
        under,
    }
}

pub(super) fn follower() -> ShardRecord {
    ShardRecord {
        spare: None,
        follow: Some(follow(1, 6)),
        ..shard()
    }
}

fn leader(standby: Option<Host>) -> ShardRecord {
    ShardRecord {
        standby,
        follow: Some(follow(0, 0)),
        ..shard()
    }
}

fn patched(record: &ShardRecord, at: usize, value: &[u8]) -> Result<ShardRecord, CodecError> {
    let mut bytes = record.encode();
    bytes[at..at + value.len()].copy_from_slice(value);
    ShardRecord::decode(&bytes)
}

#[test]
fn a_follower_s_record_encodes_its_golden_bytes_in_format_8() {
    let golden = unhex(FOLLOWER_GOLDEN);
    assert_eq!((golden.len(), FOLLOW_LEN), (277, 277));
    assert_eq!(hex(&follower().encode()), FOLLOWER_GOLDEN);
    assert_eq!(ShardRecord::decode(&golden), Ok(follower()));
}

#[test]
fn the_leader_s_record_is_format_3_with_its_own_range_behind_it() {
    for (standby, named) in [(None, 0u64), (Some(host(13)), 13)] {
        let mut expected = unhex(SHARD_GOLDEN);
        expected[5] = 8;
        expected.extend(named.to_be_bytes());
        expected.extend([0, 0, 0, 7, 2, 0, 0, 0, 0, 0]);
        let record = leader(standby);
        assert_eq!(hex(&record.encode()), hex(&expected), "{standby:?}");
        assert_eq!(ShardRecord::decode(&expected), Ok(record), "{standby:?}");
    }
}

#[test]
fn a_record_of_a_whole_volume_keeps_its_bytes_and_reads_no_range() {
    let named = ShardRecord {
        standby: Some(host(13)),
        ..shard()
    };
    for (record, golden) in [(shard(), SHARD_GOLDEN), (named, STANDBY_GOLDEN)] {
        assert_eq!(hex(&record.encode()), golden);
        let read = ShardRecord::decode(&unhex(golden)).unwrap();
        assert_eq!(
            (read.follow, read.follows(), read.under()),
            (None, None, None)
        );
    }
}

#[test]
fn the_pair_is_the_record_s_generation_and_the_leader_s_attempts() {
    let pair = |generation, attempts| Under {
        generation: ShardGeneration::new(generation).unwrap(),
        attempts,
    };
    assert_eq!(follower().under(), Some(pair(3, 6)));
    assert_eq!(follower().follows(), Some(follow(1, 6)));
    assert_eq!((leader(None).follows(), leader(None).under()), (None, None));
    assert!(
        pair(2, 9) < pair(3, 1),
        "a later volume is above every tenure of an earlier one"
    );
    assert!(pair(3, 5) < pair(3, 6));
}

#[test]
fn a_malformed_range_refuses() {
    let field = Err(CodecError::Field);
    let word = |value: u32| value.to_be_bytes();
    let (follower, led) = (follower(), leader(None));
    let past = word(ATTEMPTS_MAX + 1);
    let cases = [
        ("no leader", patched(&follower, MEMBER_AT, &word(0))),
        ("itself as leader", patched(&follower, MEMBER_AT, &word(7))),
        ("one range", patched(&follower, COUNT_AT, &[1])),
        ("nine ranges", patched(&follower, COUNT_AT, &[9])),
        ("a range past the count", patched(&follower, INDEX_AT, &[2])),
        ("another's first range", patched(&follower, INDEX_AT, &[0])),
        (
            "attempts, no follow",
            patched(&follower, UNDER_AT, &word(0)),
        ),
        ("a tenure past the cap", patched(&follower, UNDER_AT, &past)),
        (
            "a standby",
            patched(&follower, SHARD_LEN, &13u64.to_be_bytes()),
        ),
        (
            "the owner as standby",
            patched(&led, SHARD_LEN, &11u64.to_be_bytes()),
        ),
        ("a leader under a tenure", patched(&led, UNDER_AT, &word(1))),
        (
            "a leader that names another",
            patched(&led, MEMBER_AT, &word(8)),
        ),
    ];
    for (case, decoded) in cases {
        assert_eq!(decoded, field, "{case}");
    }
    let mut spare = vec![1, 6];
    spare.extend(b"vol-0b");
    spare.resize(23, 0);
    spare.extend(12u64.to_be_bytes());
    assert_eq!(patched(&follower, SPARE_AT, &spare), field, "a spare");
    let created = ShardRecord {
        attempts: 0,
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        follow: Some(follow(1, 0)),
        ..follower
    };
    assert_eq!(ShardRecord::decode(&created.encode()), Ok(created));
    let followed = patched(&created, UNDER_AT, &word(1));
    assert_eq!(followed, field, "a follow, no attempt");
    let attempted = patched(&created, ATTEMPTS_AT, &word(1));
    assert_eq!(attempted, field, "an attempt, no follow");
}

#[test]
fn a_corrupted_format_8_record_refuses_or_re_encodes_its_bytes() {
    for golden in [follower().encode(), leader(Some(host(13))).encode()] {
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

fn decoder_of_formats_2_to_7(bytes: &[u8]) -> Result<u16, CodecError> {
    let versions = match bytes.len() {
        259 => [2, 5],
        267 => [3, 6],
        313 => [4, 7],
        _ => return Err(CodecError::Length),
    };
    let stored = u16::from_be_bytes([bytes[4], bytes[5]]);
    match versions.contains(&stored) {
        true => Ok(stored),
        false => Err(CodecError::Version),
    }
}

#[test]
fn a_build_that_reads_formats_2_to_7_refuses_a_split_volume_s_records() {
    let older = decoder_of_formats_2_to_7;
    assert_eq!(older(&unhex(SHARD_GOLDEN)), Ok(2));
    assert_eq!(older(&unhex(STANDBY_GOLDEN)), Ok(3));
    let records = [follower(), leader(None), leader(Some(host(13)))];
    for bytes in records.map(|record| record.encode()) {
        assert_eq!(older(&bytes), Err(CodecError::Length));
        for len in [259, 267, 313] {
            let mut resized = bytes.clone();
            resized.resize(len, 0);
            let refused = Err(CodecError::Version);
            assert_eq!(older(&resized), refused, "{len} bytes");
            let read = ShardRecord::decode(&resized).map(|record| record.version());
            assert_eq!(read, refused, "{len} bytes");
        }
    }
}

#[test]
fn a_replacement_that_changes_the_range_breaks_the_tenure_rule() {
    let held = follower();
    assert_eq!(held.succeeds(&held), Ok(()));
    let (own, wide) = (follow(1, 6), Split::new(3, 1).unwrap());
    let leader = shard_id(9);
    let changed = [
        None,
        Some(Follow { leader, ..own }),
        Some(Follow { range: wide, ..own }),
        Some(follow(1, 5)),
        Some(follow(1, 7)),
    ];
    for follow in changed {
        let next = ShardRecord { follow, ..held };
        let refused = Err(SuccessorRule::Tenure);
        assert_eq!(next.succeeds(&held), refused, "{follow:?}");
        assert_eq!(held.succeeds(&next), refused, "{follow:?}");
    }
}

#[test]
fn formats_8_and_9_decode_at_277_bytes_alone_and_9_exactly_past_two_to_the_32_less_one() {
    const CUT_AT: usize = 100;
    const VERSION_AT: usize = 4;
    let narrow = unhex(FOLLOWER_GOLDEN);
    let stamped = |bytes: &[u8], version: u16| {
        let mut bytes = bytes.to_vec();
        bytes[VERSION_AT..VERSION_AT + 2].copy_from_slice(&version.to_be_bytes());
        ShardRecord::decode(&bytes).map(|record| record.version())
    };
    let ending = |cut: u64| {
        let mut bytes = narrow.clone();
        bytes[CUT_AT..CUT_AT + 8].copy_from_slice(&cut.to_be_bytes());
        bytes[SHARD_LEN - ANCESTRY..SHARD_LEN].fill(0);
        bytes
    };
    let (last, past) = (ending(0xFFFF_FFFF), ending(0x1_0000_0000));
    let version = Err(CodecError::Version);
    assert_eq!((stamped(&last, 8), stamped(&last, 9)), (Ok(8), version));
    let field = Err(CodecError::Field);
    assert_eq!((stamped(&past, 8), stamped(&past, 9)), (field, Ok(9)));
    for other in (0..=7).chain([10, 0x0800, 0x0900, u16::MAX]) {
        assert_eq!(stamped(&last, other), version, "version {other}");
        assert_eq!(stamped(&past, other), version, "version {other}");
    }
    let wide = {
        let mut bytes = past;
        bytes[VERSION_AT + 1] = 9;
        bytes
    };
    let read = ShardRecord::decode(&wide).unwrap();
    assert_eq!((read.cut, read.follow), (1 << 32, follower().follow));
    assert_eq!(read.encode(), wide);
}
