//! At all three golden record lengths, version 5 accepts a suffix ending at `2^32 + 8`.

use super::reach_tests::SINGLE_REACH_GOLDEN;
use super::tests::{SHARD_GOLDEN, STANDBY_GOLDEN, unhex};
use super::*;

const VERSION_AT: usize = 4;
/// The cut immediately follows the checkpoint field.
const CUT_AT: usize = 100;
const ANCESTRY_AT: usize = 130;
const SUFFIX_BYTES: usize = 32;
const SESSION: u64 = 3 << 32 | 10;

fn goldens() -> [(Vec<u8>, u16); 3] {
    [
        (unhex(SHARD_GOLDEN), 2),
        (unhex(STANDBY_GOLDEN), 3),
        (unhex(SINGLE_REACH_GOLDEN), 4),
    ]
}

fn put(bytes: &mut [u8], at: usize, word: u64) {
    bytes[at..at + 8].copy_from_slice(&word.to_be_bytes());
}

fn planted(golden: &[u8], version: u16, cut: u64, chain: &[[u64; 4]]) -> Vec<u8> {
    let mut bytes = golden.to_vec();
    bytes[VERSION_AT..VERSION_AT + 2].copy_from_slice(&version.to_be_bytes());
    put(&mut bytes, CUT_AT, cut);
    bytes[ANCESTRY_AT] = chain.len() as u8;
    bytes[ANCESTRY_AT + 1..ANCESTRY_AT + 1 + SUFFIX_BYTES * MAX_CHAIN].fill(0);
    for (slot, words) in chain.iter().enumerate() {
        for (word, value) in words.iter().enumerate() {
            put(
                &mut bytes,
                ANCESTRY_AT + 1 + SUFFIX_BYTES * slot + 8 * word,
                *value,
            );
        }
    }
    bytes
}

const CROSSING: [[u64; 4]; 2] = [
    [3 << 32 | 8, 0xFFFF_FFE0, 0xFFFF_FFF8, 0xFFFF_FFF8],
    [SESSION, 0xFFFF_FFF8, 0x1_0000_0004, 0x1_0000_0008],
];
const CROSSING_CUT: u64 = 0xFFFF_FFF0;

fn suffixes(chain: &[[u64; 4]]) -> Vec<Suffix> {
    let suffix = |&[session, start, certified, end]: &[u64; 4]| Suffix {
        session,
        start,
        certified,
        end,
    };
    chain.iter().map(suffix).collect()
}

#[test]
fn each_golden_decodes_as_before_and_its_wide_form_decodes_under_version_5() {
    for (golden, narrow) in goldens() {
        let record = ShardRecord::decode(&golden).expect("the golden decodes");
        assert_eq!(golden[VERSION_AT..VERSION_AT + 2], narrow.to_be_bytes());
        let ends: Vec<u64> = (record.ancestry.as_slice().iter())
            .map(|suffix| suffix.end)
            .collect();
        assert_eq!((record.cut, &ends[..]), (100, &[140, 160][..]));
        assert_eq!(record.encode(), golden, "version {narrow}");
        let wide = planted(&golden, 5, CROSSING_CUT, &CROSSING);
        let expected = ShardRecord {
            cut: CROSSING_CUT,
            ancestry: Ancestry::new(&suffixes(&CROSSING)).unwrap(),
            ..record
        };
        assert_eq!(
            ShardRecord::decode(&wide),
            Ok(expected),
            "version 5 at {} bytes",
            golden.len()
        );
        let unwidened = planted(&golden, narrow, CROSSING_CUT, &CROSSING);
        assert_eq!(
            ShardRecord::decode(&unwidened),
            Err(CodecError::Field),
            "version {narrow} with an end past 2^32 - 1"
        );
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Decoded {
    Holds,
    Refuses(CodecError),
}

fn decoded(bytes: &[u8], cut: u64, end: Option<u64>) -> Decoded {
    match ShardRecord::decode(bytes) {
        Ok(record) => {
            let last = record.ancestry.as_slice().last().map(|suffix| suffix.end);
            assert_eq!((record.cut, last), (cut, end));
            Decoded::Holds
        }
        Err(error) => Decoded::Refuses(error),
    }
}

#[test]
fn two_to_the_32_less_one_stays_under_its_length_s_version_and_one_past_it_takes_version_5() {
    use CodecError::{Field, Version};
    use Decoded::{Holds, Refuses};
    const NARROW: u64 = 0xFFFF_FFFF;
    const READ_END: u64 = 0xFFFF_FFFF_FFFF;
    let cases = [
        ("a cut at 2^32 - 1", NARROW, None, Holds, Refuses(Version)),
        ("a cut at 2^32", NARROW + 1, None, Refuses(Field), Holds),
        (
            "an end at 2^32 - 1",
            100,
            Some(NARROW),
            Holds,
            Refuses(Version),
        ),
        (
            "an end at 2^32",
            100,
            Some(NARROW + 1),
            Refuses(Field),
            Holds,
        ),
        ("a cut at 2^48 - 1", READ_END, None, Refuses(Field), Holds),
        (
            "a cut at 2^48",
            READ_END + 1,
            None,
            Refuses(Field),
            Refuses(Field),
        ),
        (
            "an end at 2^48 - 1",
            100,
            Some(READ_END),
            Refuses(Field),
            Holds,
        ),
        (
            "an end at 2^48",
            100,
            Some(READ_END + 1),
            Refuses(Field),
            Refuses(Field),
        ),
    ];
    for (golden, narrow) in goldens() {
        for (what, cut, end, under_narrow, under_wide) in &cases {
            let chain: Vec<[u64; 4]> = (end.iter()).map(|&end| [SESSION, 150, 150, end]).collect();
            for (version, expected) in [(narrow, under_narrow), (5, under_wide)] {
                assert_eq!(
                    decoded(&planted(&golden, version, *cut, &chain), *cut, *end),
                    *expected,
                    "{what} under version {version} at {} bytes",
                    golden.len()
                );
            }
        }
    }
}

#[test]
fn version_5_refuses_each_corrupted_byte_as_the_length_s_own_version_does() {
    for (golden, narrow) in goldens() {
        let wide = planted(&golden, 5, CROSSING_CUT, &CROSSING);
        let bare = |bytes: &[u8]| {
            ShardRecord::decode(bytes).map(|record| ShardRecord {
                cut: 0,
                ancestry: Ancestry::default(),
                ..record
            })
        };
        let manifest = (CUT_AT..CUT_AT + 8).chain(ANCESTRY_AT..SHARD_LEN);
        let held: Vec<usize> = (6..golden.len())
            .filter(|at| !manifest.clone().any(|skipped| skipped == *at))
            .collect();
        let mut kinds = Vec::new();
        for at in held {
            for mask in [0x01, 0x80, 0xFF] {
                let (mut old, mut new) = (golden.clone(), wide.clone());
                old[at] ^= mask;
                new[at] ^= mask;
                let refused = bare(&old);
                assert_eq!(
                    bare(&new),
                    refused,
                    "byte {at} under mask {mask:#04x} at {} bytes",
                    golden.len()
                );
                kinds.push(refused.err());
            }
        }
        let saw = |kind: Option<CodecError>| kinds.contains(&kind);
        assert!(
            saw(None) && saw(Some(CodecError::Field)) && saw(Some(CodecError::Flag)),
            "version {narrow}: the sweep decodes some bytes and refuses others as Field and as Flag"
        );
    }
}

#[test]
fn a_version_other_than_5_and_the_length_s_own_refuses_version() {
    for (golden, narrow) in goldens() {
        for version in [0, 1, 2, 3, 4, 6, 0x0500, u16::MAX] {
            if version == narrow {
                continue;
            }
            for (cut, chain) in [(100, &[][..]), (CROSSING_CUT, &CROSSING[..])] {
                assert_eq!(
                    ShardRecord::decode(&planted(&golden, version, cut, chain)),
                    Err(CodecError::Version),
                    "version {version} at {} bytes",
                    golden.len()
                );
            }
        }
    }
}

#[test]
fn the_encoder_writes_a_wide_record_under_its_length_s_version_and_those_bytes_refuse_field() {
    for (golden, narrow) in goldens() {
        let wide = planted(&golden, 5, CROSSING_CUT, &CROSSING);
        let record = ShardRecord::decode(&wide).expect("the version-5 bytes decode");
        let written = record.encode();
        assert_eq!(written, planted(&golden, narrow, CROSSING_CUT, &CROSSING));
        assert_eq!(ShardRecord::decode(&written), Err(CodecError::Field));
    }
}

#[test]
fn a_record_is_within_the_limit_up_to_two_to_the_32_less_one_and_past_it_from_two_to_the_32() {
    const NARROW: u64 = 0xFFFF_FFFF;
    let past = PastLimit {
        shard: Shard::new(7).unwrap(),
        generation: ShardGeneration::new(3).unwrap(),
        session: (3 << 32) | 10,
        version: 5,
        limit: 0xFFFF_FFFE,
    };
    for (golden, narrow) in goldens() {
        let cases = [
            ("a cut at 2^32 - 1", narrow, NARROW, None, Ok(())),
            ("a cut at 2^32", 5, NARROW + 1, None, Err(past)),
            ("an end at 2^32 - 1", narrow, 100, Some(NARROW), Ok(())),
            ("an end at 2^32", 5, 100, Some(NARROW + 1), Err(past)),
        ];
        for (what, version, cut, end, expected) in cases {
            let chain: Vec<[u64; 4]> = (end.iter()).map(|&end| [SESSION, 150, 150, end]).collect();
            let record = ShardRecord::decode(&planted(&golden, version, cut, &chain));
            assert_eq!(
                record.map(|record| record.within_limit()),
                Ok(expected),
                "{what} at {} bytes",
                golden.len()
            );
        }
    }
    assert_eq!(
        past.to_string(),
        "shard=7 generation=3 session=12884901898 version=5 limit=4294967294"
    );
}

#[test]
fn version_5_keeps_the_cross_field_refusals_of_its_length() {
    const WIDE_CUT: u64 = 1 << 32;
    const ATTEMPTS_AT: usize = 44;
    const CHECKPOINT_AT: usize = 79;
    const LABEL_AT: usize = SHARD_MAX + 1;
    for (golden, narrow) in goldens() {
        let wide = planted(&golden, 5, WIDE_CUT, &[]);
        let decoded = ShardRecord::decode(&wide).expect("a wide cut with no suffix decodes");
        assert_eq!(
            (decoded.cut, decoded.ancestry.as_slice().len()),
            (WIDE_CUT, 0)
        );
        let mut unnamed = wide.clone();
        unnamed[CHECKPOINT_AT..CUT_AT].fill(0);
        assert_eq!(
            ShardRecord::decode(&unnamed),
            Err(CodecError::Field),
            "a wide cut with no checkpoint at {} bytes",
            golden.len()
        );
        if narrow != 4 {
            continue;
        }
        assert_ne!(wide[LABEL_AT], 0, "premise: the golden holds a label");
        let mut unattempted = wide.clone();
        unattempted[ATTEMPTS_AT..ATTEMPTS_AT + 4].fill(0);
        assert_eq!(
            ShardRecord::decode(&unattempted),
            Err(CodecError::Field),
            "a label at attempt zero"
        );
        unattempted[LABEL_AT..LABEL_AT + 1 + LABEL_ID].fill(0);
        let unlabelled =
            ShardRecord::decode(&unattempted).expect("no label at attempt zero decodes");
        assert_eq!((unlabelled.attempts, unlabelled.label), (0, None));
    }
}
