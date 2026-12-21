//! `Watermark::decode` refuses nonzero header padding and a kind byte outside its values with `Flag`, and two slots of one key or an adopted checkpoint at generation zero with `Field`, each on an otherwise valid 64-slot file with the digest over the changed bytes resealed: the header's for padding, the slot's for a mark.

use sha2::{Digest, Sha256};

use super::{ENTRY, Entry, FREE, HEAD_BODY, MIN_SLOTS, Mark, Regression, SLOT, Watermark, sealed};
use crate::failover::records::{CodecError, NamedCheckpoint};
use crate::net::ownership::{Shard, ShardGeneration};
use crate::storage::store::{Key, Version};

/// The header's bytes before its padding: the magic, the format version and the slot count.
const HEAD_FIELDS: usize = 4 + 2 + 4;
/// The entry's offset of the adopted checkpoint's generation, its last four bytes.
const GENERATION: usize = ENTRY - 4;
/// The marks the valid file holds, which fill its first slots in key order: two shard records, the first with an adopted checkpoint, then a page.
const MARKS: usize = 3;

/// A watermark of [`MARKS`] marks and its encoding, a 64-slot file that decodes to it.
fn valid() -> (Watermark, Vec<u8>) {
    let shard = |n| Shard::new(n).unwrap();
    let mark = |version, value, adopted| Mark {
        version: Version::new(version).unwrap(),
        value,
        adopted,
        seen: super::Presence::default(),
    };
    let named = NamedCheckpoint {
        slot: 1,
        session: (3 << 32) | 2,
        capture: 1,
        units: 4,
    };
    let adopted = Some((ShardGeneration::new(5).unwrap(), named));
    let mut watermark = Watermark::default();
    watermark
        .marks
        .insert(Entry::Shard(shard(1)), mark(7, (5, 2), adopted));
    watermark
        .marks
        .insert(Entry::Shard(shard(2)), mark(3, (1, 1), None));
    watermark
        .marks
        .insert(Entry::Page(shard(1), 4), mark(9, (6, 0), None));
    assert_eq!(watermark.marks.len(), MARKS);
    let file = watermark.encode();
    assert_eq!(file.len(), SLOT * (1 + MIN_SLOTS));
    assert_eq!(MIN_SLOTS, 64);
    assert_eq!(Watermark::decode(&file).as_ref(), Ok(&watermark));
    (watermark, file)
}

/// `file` with its header digest recomputed over its header body.
fn resealed_header(mut file: Vec<u8>) -> Vec<u8> {
    let digest = Sha256::digest(&file[..HEAD_BODY]);
    file[HEAD_BODY..SLOT].copy_from_slice(&digest);
    file
}

/// `file` with the slot at `index` holding `entry` under a digest of that index and those bytes.
fn with_slot(mut file: Vec<u8>, index: usize, entry: &[u8]) -> Vec<u8> {
    file[SLOT * (1 + index)..][..SLOT].copy_from_slice(&sealed(index, entry));
    file
}

/// The entry bytes of the slot at `index` of `file`.
fn entry(file: &[u8], index: usize) -> Vec<u8> {
    file[SLOT * (1 + index)..][..ENTRY].to_vec()
}

/// Each header padding byte, set to each of several nonzero values under a resealed header digest, is refused with `Flag`; resealing the unchanged header still decodes.
#[test]
fn nonzero_header_padding_under_a_resealed_digest_is_refused_with_flag() {
    let (watermark, file) = valid();
    assert_eq!(
        Watermark::decode(&resealed_header(file.clone())).as_ref(),
        Ok(&watermark)
    );
    assert!(file[HEAD_FIELDS..HEAD_BODY].iter().all(|&byte| byte == 0));
    for at in HEAD_FIELDS..HEAD_BODY {
        for value in [1, 0x80, 0xFF] {
            let mut padded = file.clone();
            padded[at] = value;
            assert_eq!(
                Watermark::decode(&resealed_header(padded)),
                Err(CodecError::Flag),
                "padding byte {at} = {value:#x}"
            );
        }
    }
}

/// A mark whose kind byte is neither a shard's 0, a page's 1 nor the free marker, under a resealed slot digest, is refused with `Flag`, in a shard's slot and in a page's.
#[test]
fn a_kind_byte_outside_its_values_under_a_resealed_digest_is_refused_with_flag() {
    let (watermark, file) = valid();
    for index in 0..MARKS {
        let held = entry(&file, index);
        assert_eq!(
            Watermark::decode(&with_slot(file.clone(), index, &held)).as_ref(),
            Ok(&watermark),
            "resealing slot {index} unchanged"
        );
        for kind in [2, 3, 0x7F, 0x80, FREE - 1] {
            let mut bad = held.clone();
            bad[0] = kind;
            assert_eq!(
                Watermark::decode(&with_slot(file.clone(), index, &bad)),
                Err(CodecError::Flag),
                "slot {index} kind {kind:#x}"
            );
        }
    }
}

/// A second slot of a key the file already holds, sealed at its own index, is refused with `Field`: in the first free slot, and in place of another mark, with the same mark or another version.
#[test]
fn two_slots_of_one_key_under_resealed_digests_are_refused_with_field() {
    let (_, file) = valid();
    assert_eq!(entry(&file, MARKS)[0], FREE, "the first free slot");
    for from in 0..MARKS {
        let held = entry(&file, from);
        let mut raised = held.clone();
        // The version's low byte: the same key at another version.
        raised[1 + 4 + 2 + 7] ^= 0x10;
        for to in (0..=MARKS).filter(|to| *to != from) {
            for repeat in [&held, &raised] {
                assert_eq!(
                    Watermark::decode(&with_slot(file.clone(), to, repeat)),
                    Err(CodecError::Field),
                    "the key of slot {from} repeated in slot {to}"
                );
            }
        }
    }
}

/// A shard mark that names an adopted checkpoint at generation zero, under a resealed slot digest, is refused with `Field`.
#[test]
fn an_adopted_checkpoint_at_generation_zero_under_a_resealed_digest_is_refused_with_field() {
    let (watermark, file) = valid();
    let held = entry(&file, 0);
    assert_eq!(held[GENERATION..], 5u32.to_be_bytes(), "the generation");
    let mut later = held.clone();
    later[GENERATION..].copy_from_slice(&6u32.to_be_bytes());
    let decoded = Watermark::decode(&with_slot(file.clone(), 0, &later)).unwrap();
    assert_ne!(decoded, watermark, "the bytes are the generation's");
    let mut zero = held;
    zero[GENERATION..].fill(0);
    assert_eq!(
        Watermark::decode(&with_slot(file, 0, &zero)),
        Err(CodecError::Field)
    );
}

#[test]
fn a_header_of_fewer_than_the_least_slots_under_a_resealed_digest_is_refused_with_length() {
    let (watermark, file) = valid();
    let header = |count: u32| {
        let mut header = file[..SLOT].to_vec();
        header[6..HEAD_FIELDS].copy_from_slice(&count.to_be_bytes());
        resealed_header(header)
    };
    let least = u32::try_from(MIN_SLOTS).unwrap();
    let whole = [header(least), file[SLOT..].to_vec()].concat();
    assert_eq!(Watermark::decode(&whole).as_ref(), Ok(&watermark));
    let below = [header(least - 1), file[SLOT..SLOT * MIN_SLOTS].to_vec()].concat();
    for short in [header(0), below] {
        assert_eq!(
            Watermark::decode(&short),
            Err(CodecError::Length),
            "{} slots",
            short.len() / SLOT - 1
        );
    }
}

#[test]
fn a_page_mark_whose_second_word_is_nonzero_under_a_resealed_digest_is_refused_with_field() {
    const SECOND_WORD: usize = 1 + 4 + 2 + 8 + 8;
    let (_, file) = valid();
    let page = entry(&file, MARKS - 1);
    assert_eq!(page[0], 1, "the slot holds the page's mark");
    assert_eq!(page[SECOND_WORD..][..4], [0; 4]);
    let shard = entry(&file, 1);
    let mut both = shard.clone();
    both[SECOND_WORD..][..4].copy_from_slice(&9u32.to_be_bytes());
    assert!(
        Watermark::decode(&with_slot(file.clone(), 1, &both)).is_ok(),
        "a shard's E takes a value up to its maximum"
    );
    for word in [1u32, 7, u32::MAX] {
        let mut worded = page.clone();
        worded[SECOND_WORD..][..4].copy_from_slice(&word.to_be_bytes());
        assert_eq!(
            Watermark::decode(&with_slot(file.clone(), MARKS - 1, &worded)),
            Err(CodecError::Field),
            "a page's second word {word}"
        );
    }
}

#[test]
fn a_page_value_whose_second_word_is_nonzero_is_refused_at_its_observation_and_enters_no_encoding()
{
    let key = Key::Page(Shard::new(1).unwrap(), 4);
    let mut watermark = Watermark::default();
    let refused = watermark.observe(key, (Version::FIRST, (6, 1)));
    let held = watermark.held(&key);
    let loaded = Watermark::decode(&watermark.encode());
    assert_eq!(
        (refused, held, loaded),
        (Err(Regression::Value(key)), None, Ok(Watermark::default())),
        "the observation, the mark behind it, and the decode of the watermark's encoding"
    );
    let admitted = watermark.observe(key, (Version::FIRST, (6, 0)));
    let loaded = Watermark::decode(&watermark.encode());
    assert_eq!(
        (admitted, loaded.as_ref()),
        (Ok(true), Ok(&watermark)),
        "control: the same key and version with a zero second word"
    );
}

#[test]
fn a_table_past_the_least_slots_that_no_whole_record_and_no_raise_leaves_is_refused_with_length() {
    let header = |count: usize| {
        let (_, file) = valid();
        let mut header = file[..SLOT].to_vec();
        header[6..HEAD_FIELDS].copy_from_slice(&u32::try_from(count).unwrap().to_be_bytes());
        resealed_header(header)
    };
    let free = |from: usize, count: usize| -> Vec<u8> {
        (from..count)
            .flat_map(|index| sealed(index, [FREE]))
            .collect()
    };
    let page = |n: u16| Entry::Page(Shard::new(1).unwrap(), n);
    let filled = |marks: u16| {
        let mut watermark = Watermark::default();
        for n in 0..marks {
            let mark = Mark {
                version: Version::new(3).unwrap(),
                value: (7, 0),
                adopted: None,
                seen: super::Presence::default(),
            };
            watermark.marks.insert(page(n), mark);
        }
        watermark
    };
    let least = [header(MIN_SLOTS), free(0, MIN_SLOTS)].concat();
    assert_eq!(Watermark::decode(&least), Ok(Watermark::default()));
    for count in [MIN_SLOTS + 1, MIN_SLOTS + 2, 2 * MIN_SLOTS] {
        let all_free = [header(count), free(0, count)].concat();
        assert_eq!(
            Watermark::decode(&all_free),
            Err(CodecError::Length),
            "{count} free slots"
        );
    }
    let (marks, slots) = (40, 80);
    let whole = filled(marks).encode();
    assert_eq!(whole.len(), SLOT * (1 + slots));
    assert_eq!(Watermark::decode(&whole), Ok(filled(marks)));
    let fewer = with_slot(whole.clone(), usize::from(marks) - 1, &[FREE]);
    assert_eq!(
        Watermark::decode(&fewer),
        Err(CodecError::Length),
        "one mark fewer than half the slots"
    );
    let odd = [
        header(slots + 1),
        whole[SLOT..].to_vec(),
        free(slots, slots + 1),
    ]
    .concat();
    assert_eq!(
        Watermark::decode(&odd),
        Err(CodecError::Length),
        "an odd count of slots"
    );
    let mut raised = filled(marks);
    let next = Mark {
        version: Version::new(3).unwrap(),
        value: (7, 0),
        adopted: None,
        seen: super::Presence::default(),
    };
    let entry = page(marks);
    let slot = super::slot(usize::from(marks), entry, &next);
    raised.marks.insert(entry, next);
    let mut in_place = whole;
    in_place[SLOT * (1 + usize::from(marks))..][..SLOT].copy_from_slice(&slot);
    assert_eq!(
        Watermark::decode(&in_place),
        Ok(raised),
        "control: one mark raised in place"
    );
}

#[test]
fn a_shard_mark_outside_its_generation_or_its_attempts_under_a_resealed_digest_is_refused_with_field()
 {
    const FIRST_WORD: usize = 1 + 4 + 2 + 8;
    const SECOND_WORD: usize = FIRST_WORD + 8;
    let (_, file) = valid();
    let shard = entry(&file, 1);
    assert_eq!(shard[0], 0, "the slot holds a shard's mark");
    let with = |generation: u64, attempts: u32| {
        let mut valued = shard.clone();
        valued[FIRST_WORD..][..8].copy_from_slice(&generation.to_be_bytes());
        valued[SECOND_WORD..][..4].copy_from_slice(&attempts.to_be_bytes());
        Watermark::decode(&with_slot(file.clone(), 1, &valued)).map(drop)
    };
    let most = crate::failover::records::ATTEMPTS_MAX;
    let rows = [
        (1, 0, Ok(())),
        (u64::from(u32::MAX), most, Ok(())),
        (0, 1, Err(CodecError::Field)),
        (1 << 32, 1, Err(CodecError::Field)),
        (u64::MAX, 1, Err(CodecError::Field)),
        (1, most + 1, Err(CodecError::Field)),
        (1, u32::MAX, Err(CodecError::Field)),
    ];
    for (generation, attempts, decoded) in rows {
        assert_eq!(
            with(generation, attempts),
            decoded,
            "(g, E) = ({generation}, {attempts})"
        );
    }
}

#[test]
fn a_shard_value_outside_its_generation_or_its_attempts_is_refused_at_its_observation_and_enters_no_encoding()
 {
    let key = Key::Shard(Shard::new(1).unwrap());
    let most = crate::failover::records::ATTEMPTS_MAX;
    let mut watermark = Watermark::default();
    for value in [(0, 1), (1 << 32, 1), (1, most + 1)] {
        let refused = watermark.observe(key, (Version::FIRST, value));
        assert_eq!(refused, Err(Regression::Value(key)), "{value:?}");
        assert_eq!(watermark.held(&key), None, "{value:?}");
    }
    assert_eq!(
        Watermark::decode(&watermark.encode()),
        Ok(Watermark::default())
    );
    let admitted = watermark.observe(key, (Version::FIRST, (u64::from(u32::MAX), most)));
    let loaded = Watermark::decode(&watermark.encode());
    assert_eq!(
        (admitted, loaded.as_ref()),
        (Ok(true), Ok(&watermark)),
        "control: the same key and version at the greatest generation and attempts"
    );
}

#[test]
fn an_odd_table_past_the_least_slots_is_refused_with_length_where_its_marks_reach_half_its_slots() {
    let (marks, slots) = (41u16, 82);
    let mut watermark = Watermark::default();
    for n in 0..marks {
        let mark = Mark {
            version: Version::new(3).unwrap(),
            value: (7, 0),
            adopted: None,
            seen: super::Presence::default(),
        };
        let entry = Entry::Page(Shard::new(1).unwrap(), n);
        watermark.marks.insert(entry, mark);
    }
    let whole = watermark.encode();
    assert_eq!(whole.len(), SLOT * (1 + slots));
    assert_eq!(
        Watermark::decode(&whole),
        Ok(watermark),
        "control: {marks} marks in the {slots} slots of a whole record"
    );
    let (_, file) = valid();
    let mut header = file[..SLOT].to_vec();
    let count = u32::try_from(slots - 1).unwrap();
    header[6..HEAD_FIELDS].copy_from_slice(&count.to_be_bytes());
    let odd = [resealed_header(header), whole[SLOT..SLOT * slots].to_vec()].concat();
    assert_eq!(
        Watermark::decode(&odd),
        Err(CodecError::Length),
        "{marks} marks in {count} slots: more than half of an odd count"
    );
}
