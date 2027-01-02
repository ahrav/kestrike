use super::reach_tests::SINGLE_REACH_GOLDEN;
use super::tests::{SHARD_GOLDEN, STANDBY_GOLDEN, unhex};
use super::*;

const VERSION_AT: usize = 4;
/// The cut immediately follows the checkpoint field.
const CUT_AT: usize = 100;
const ANCESTRY_AT: usize = 130;
const SUFFIX_BYTES: usize = 32;
const SESSION: u64 = 3 << 32 | 10;

fn goldens() -> [(Vec<u8>, u16, u16); 3] {
    [
        (unhex(SHARD_GOLDEN), 2, 5),
        (unhex(STANDBY_GOLDEN), 3, 6),
        (unhex(SINGLE_REACH_GOLDEN), 4, 7),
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
fn each_golden_decodes_as_before_and_its_wide_form_decodes_under_the_wide_version_of_its_length() {
    for (golden, narrow, wide_version) in goldens() {
        let record = ShardRecord::decode(&golden).expect("the golden decodes");
        assert_eq!(golden[VERSION_AT..VERSION_AT + 2], narrow.to_be_bytes());
        let ends: Vec<u64> = (record.ancestry.as_slice().iter())
            .map(|suffix| suffix.end)
            .collect();
        assert_eq!((record.cut, &ends[..]), (100, &[140, 160][..]));
        assert_eq!(record.encode(), golden, "version {narrow}");
        let wide = planted(&golden, wide_version, CROSSING_CUT, &CROSSING);
        let expected = ShardRecord {
            cut: CROSSING_CUT,
            ancestry: Ancestry::new(&suffixes(&CROSSING)).unwrap(),
            ..record
        };
        assert_eq!(
            ShardRecord::decode(&wide),
            Ok(expected),
            "version {wide_version} at {} bytes",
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
fn two_to_the_32_less_one_stays_under_its_length_s_version_and_one_past_it_takes_the_wide_version()
{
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
    for (golden, narrow, wide_version) in goldens() {
        for (what, cut, end, under_narrow, under_wide) in &cases {
            let chain: Vec<[u64; 4]> = (end.iter()).map(|&end| [SESSION, 150, 150, end]).collect();
            for (version, expected) in [(narrow, under_narrow), (wide_version, under_wide)] {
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
fn a_wide_version_refuses_each_corrupted_byte_as_the_length_s_own_version_does() {
    for (golden, narrow, wide_version) in goldens() {
        let wide = planted(&golden, wide_version, CROSSING_CUT, &CROSSING);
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
fn each_version_from_2_to_7_decodes_at_its_own_length_alone() {
    let (mut admitted, mut refused) = (Vec::new(), Vec::new());
    for (golden, narrow, wide_version) in goldens() {
        for version in 2..=7u16 {
            let within = ShardRecord::decode(&planted(&golden, version, 100, &[]));
            let past = ShardRecord::decode(&planted(&golden, version, CROSSING_CUT, &CROSSING));
            let pair = (version, golden.len());
            match (within.map(drop), past.map(drop)) {
                (Ok(()), Err(CodecError::Field)) if version == narrow => admitted.push(pair),
                (Err(CodecError::Version), Ok(())) if version == wide_version => {
                    admitted.push(pair);
                }
                (Err(CodecError::Version), Err(CodecError::Version)) => refused.push(pair),
                other => panic!("version {version} at {} bytes: {other:?}", golden.len()),
            }
        }
        for version in [0, 1, 8, 0x0200, 0x0500, u16::MAX] {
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
    assert_eq!(
        admitted,
        [(2, 259), (5, 259), (3, 267), (6, 267), (4, 313), (7, 313)]
    );
    assert_eq!(
        refused,
        [
            (3, 259),
            (4, 259),
            (6, 259),
            (7, 259),
            (2, 267),
            (4, 267),
            (5, 267),
            (7, 267),
            (2, 313),
            (3, 313),
            (5, 313),
            (6, 313),
        ]
    );
}

#[test]
fn a_record_cut_to_a_shorter_record_length_refuses_version() {
    let [_, (standby, ..), (single_reach, ..)] = goldens();
    let cuts = [
        ("313 to 267", &single_reach, 7, 267),
        ("313 to 259", &single_reach, 7, 259),
        ("267 to 259", &standby, 6, 259),
    ];
    for (what, golden, wide_version, len) in cuts {
        let wide = planted(golden, wide_version, CROSSING_CUT, &CROSSING);
        for (form, whole) in [("narrow", golden), ("wide", &wide)] {
            assert!(
                ShardRecord::decode(whole).is_ok(),
                "premise: the {form} record decodes whole"
            );
            assert_eq!(
                ShardRecord::decode(&whole[..len]),
                Err(CodecError::Version),
                "a {form} record cut from {what} bytes"
            );
        }
    }
}

#[test]
fn the_encoder_writes_the_wide_version_of_the_record_s_length_exactly_past_two_to_the_32_less_one()
{
    const NARROW: u64 = 0xFFFF_FFFF;
    for (golden, narrow, wide_version) in goldens() {
        let wide = planted(&golden, wide_version, CROSSING_CUT, &CROSSING);
        let record = ShardRecord::decode(&wide).expect("the wide bytes decode");
        assert_eq!(record.encode(), wide, "version {wide_version}");
        let cases = [
            ("a cut at 2^32 - 1", NARROW, None, narrow),
            ("a cut at 2^32", NARROW + 1, None, wide_version),
            ("an end at 2^32 - 1", 100, Some(NARROW), narrow),
            ("an end at 2^32", 100, Some(NARROW + 1), wide_version),
        ];
        for (what, cut, end, version) in cases {
            let chain: Vec<[u64; 4]> = (end.iter()).map(|&end| [SESSION, 150, 150, end]).collect();
            let record = ShardRecord {
                cut,
                ancestry: Ancestry::new(&suffixes(&chain)).unwrap(),
                ..record
            };
            let written = record.encode();
            assert_eq!(
                written,
                planted(&golden, version, cut, &chain),
                "{what} at {} bytes",
                golden.len()
            );
            assert_eq!(ShardRecord::decode(&written), Ok(record), "{what}");
        }
    }
}

#[test]
fn a_record_is_within_the_limit_up_to_two_to_the_32_less_one_and_past_it_from_two_to_the_32() {
    const NARROW: u64 = 0xFFFF_FFFF;
    let past = |version: u16| PastLimit {
        shard: Shard::new(7).unwrap(),
        generation: ShardGeneration::new(3).unwrap(),
        session: (3 << 32) | 10,
        version,
        limit: 0xFFFF_FFFE,
    };
    for (golden, narrow, wide_version) in goldens() {
        let past = Err(past(wide_version));
        let cases = [
            ("a cut at 2^32 - 1", narrow, NARROW, None, Ok(())),
            ("a cut at 2^32", wide_version, NARROW + 1, None, past),
            ("an end at 2^32 - 1", narrow, 100, Some(NARROW), Ok(())),
            ("an end at 2^32", wide_version, 100, Some(NARROW + 1), past),
            ("a cut at 2^48 - 1", wide_version, (1 << 48) - 1, None, past),
        ];
        for (what, version, cut, end, expected) in cases {
            let chain: Vec<[u64; 4]> = (end.iter()).map(|&end| [SESSION, 150, 150, end]).collect();
            let record = ShardRecord::decode(&planted(&golden, version, cut, &chain));
            assert_eq!(
                record.map(|record| record.within_limit()),
                Ok(Ok(())),
                "{what} at {} bytes: this build's journal issues every LSN a decoded record holds",
                golden.len()
            );
            let _narrow = crate::storage::store_tests::narrow_writer();
            assert_eq!(
                record.map(|record| record.within_limit()),
                Ok(expected),
                "{what} at {} bytes, under a writer that ends at 2^32 - 2",
                golden.len()
            );
        }
    }
    assert_eq!(
        past(7).to_string(),
        "shard=7 generation=3 session=12884901898 version=7 limit=4294967294"
    );
}

#[test]
fn a_wide_version_keeps_the_cross_field_refusals_of_its_length() {
    const WIDE_CUT: u64 = 1 << 32;
    const ATTEMPTS_AT: usize = 44;
    const CHECKPOINT_AT: usize = 79;
    const LABEL_AT: usize = SHARD_MAX + 1;
    for (golden, narrow, wide_version) in goldens() {
        let wide = planted(&golden, wide_version, WIDE_CUT, &[]);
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

#[test]
fn the_store_client_writes_each_golden_s_bytes_and_the_wide_version_exactly_past_two_to_the_32_less_one()
 {
    use crate::storage::store::Key;
    use crate::storage::store_tests::{client, planted as stored};
    const NARROW: u64 = 0xFFFF_FFFF;
    for (golden, narrow, wide_version) in goldens() {
        let record = ShardRecord::decode(&golden).expect("the golden decodes");
        let key = Key::Shard(record.shard);
        let store = stored(&record);
        store.0.borrow_mut().namespace = record.namespace;
        let bytes = || store.0.borrow().current(&key).unwrap().value.clone();
        let mut writer = client(&store);
        let read = writer.read::<ShardRecord>(key).unwrap();
        let mut read = writer
            .replace(&read, record)
            .expect("a successor that keeps every field");
        assert_eq!(
            bytes(),
            golden,
            "version {narrow}: the client stores the golden's bytes"
        );
        let held = record.ancestry.as_slice();
        let words = |end: u64| -> Vec<[u64; 4]> {
            let mut chain: Vec<[u64; 4]> = (held.iter())
                .map(|suffix| [suffix.session, suffix.start, suffix.certified, suffix.end])
                .collect();
            chain.last_mut().expect("the golden holds a suffix")[3] = end;
            chain
        };
        let ends = [
            (NARROW - 1, narrow),
            (NARROW, narrow),
            (NARROW + 1, wide_version),
            ((1 << 48) - 1, wide_version),
        ];
        for (end, version) in ends {
            let chain = words(end);
            let next = ShardRecord {
                ancestry: Ancestry::new(&suffixes(&chain)).unwrap(),
                ..record
            };
            read = writer
                .replace(&read, next)
                .unwrap_or_else(|refused| panic!("an end at {end:#x}: {refused:?}"));
            assert_eq!(
                bytes(),
                planted(&golden, version, record.cut, &chain),
                "an end at {end:#x} at {} bytes is stored under version {version}",
                golden.len()
            );
        }
    }
}

const CHAIN: [[u64; 4]; 2] = [[3 << 32 | 8, 90, 140, 140], [SESSION, 140, 150, 160]];

/// The record of `golden` with the chain `chain`, whose suffixes `marks` marks by bit, under `version`.
fn marked(golden: &[u8], version: u16, chain: &[[u64; 4]], marks: u8) -> Vec<u8> {
    let mut bytes = planted(golden, version, 100, chain);
    bytes[ANCESTRY_AT] |= marks << 4;
    bytes
}

#[test]
fn a_record_that_marks_a_suffix_takes_the_packed_version_of_its_length_and_reads_back() {
    for (golden, narrow, wide_version) in goldens() {
        let packed = narrow + 6;
        for marks in 1..=3 {
            let bytes = marked(&golden, packed, &CHAIN, marks);
            let record = ShardRecord::decode(&bytes).expect("the marked bytes decode");
            assert_eq!(record.ancestry.as_slice(), suffixes(&CHAIN));
            let read = [0, 1, 2, 3, 4, 8].map(|at| record.ancestry.packs(at));
            let stated = [marks & 1 != 0, marks & 2 != 0, false, false, false, false];
            assert_eq!(read, stated, "version {packed}, marks {marks}");
            assert_eq!(record.encode(), bytes, "version {packed}, marks {marks}");
            assert!(record.storable(), "a build that reads a mark keeps it");
            for other in [narrow, wide_version] {
                let bytes = marked(&golden, other, &CHAIN, marks);
                let read = ShardRecord::decode(&bytes);
                assert_eq!(read, Err(CodecError::Version), "version {other}");
            }
        }
        let bare = ShardRecord::decode(&marked(&golden, packed, &CHAIN, 0));
        assert_eq!(bare, Err(CodecError::Version), "version {packed}, no mark");
        for marks in [4, 5, 8] {
            let past = ShardRecord::decode(&marked(&golden, packed, &CHAIN, marks));
            assert_eq!(past, Err(CodecError::Flag), "a mark of no suffix: {marks}");
        }
        let wide = marked(&golden, packed, &[[SESSION, 100, 1 << 33, 1 << 33]], 1);
        let record = ShardRecord::decode(&wide).expect("a packed version holds a wide end");
        assert_eq!(record.encode(), wide, "version {packed}");
    }
}

/// The versions that a decoder of shard versions 2 to 7 takes at each length: its layout's narrow and wide one.
#[test]
fn a_marked_record_has_no_version_that_a_decoder_of_versions_2_to_7_takes() {
    for (golden, narrow, wide_version) in goldens() {
        let bytes = marked(&golden, narrow + 6, &CHAIN, 2);
        let record = ShardRecord::decode(&bytes).expect("the marked bytes decode");
        let stored = record.encode();
        assert_eq!(stored.len(), golden.len(), "the length stays");
        let version = u16::from_be_bytes([stored[VERSION_AT], stored[VERSION_AT + 1]]);
        assert!(version > 7 && version != narrow && version != wide_version);
    }
}

#[test]
fn a_chain_carries_each_mark_with_its_session_and_a_successor_that_changes_one_is_refused() {
    let (golden, ..) = goldens()[0].clone();
    let read = |chain: &[[u64; 4]], marks: u8| {
        let version = if marks == 0 { 2 } else { 8 };
        ShardRecord::decode(&marked(&golden, version, chain, marks)).expect("the bytes decode")
    };
    let prior = read(&CHAIN, 0b10);
    let whole = suffixes(&CHAIN);
    let carried = |suffixes: &[Suffix]| {
        let chain = prior
            .ancestry
            .carried(suffixes)
            .expect("a chain within its cap");
        (0..MAX_CHAIN).map(|at| chain.packs(at)).collect::<Vec<_>>()
    };
    let next = Suffix {
        session: SESSION + 2,
        start: 160,
        certified: 160,
        end: 170,
    };
    let extended = Suffix {
        end: 180,
        ..whole[1]
    };
    for (what, suffixes, marks) in [
        ("the same chain", whole.clone(), [false, true, false, false]),
        (
            "its first suffix dropped",
            vec![whole[1]],
            [true, false, false, false],
        ),
        (
            "its last suffix extended",
            vec![whole[0], extended],
            [false, true, false, false],
        ),
        (
            "a suffix behind it",
            vec![whole[1], next],
            [true, false, false, false],
        ),
        ("its marked suffix dropped", vec![whole[0]], [false; 4]),
    ] {
        assert_eq!(carried(&suffixes), marks, "{what}");
    }
    assert_eq!(prior.ancestry.carried(&[next; MAX_CHAIN + 1]), None);
    assert_eq!(read(&CHAIN, 0b10).succeeds(&prior), Ok(()));
    for marks in [0b00, 0b01, 0b11] {
        let changed = read(&CHAIN, marks).succeeds(&prior);
        assert_eq!(changed, Err(SuccessorRule::Ancestry), "marks {marks:#b}");
    }
}
