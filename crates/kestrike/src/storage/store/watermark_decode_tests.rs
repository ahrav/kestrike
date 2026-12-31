//! `Watermark::decode` refuses nonzero header padding and a kind byte outside its values with `Flag`, and two slots of one key or an adopted checkpoint at generation zero with `Field`, each on an otherwise valid 64-slot file of the format this build writes with the digest over the changed bytes resealed: the header's for padding, the slot's for a mark.

use sha2::{Digest, Sha256};

use super::{
    ENTRY, Entry, FREE, HEAD_BODY, MIN_SLOTS, Mark, Regression, WRITTEN_SLOT, Watermark, sealed,
};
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
    let file = watermark.encode().unwrap();
    assert_eq!(file.len(), WRITTEN_SLOT * (1 + MIN_SLOTS));
    assert_eq!(MIN_SLOTS, 64);
    assert_eq!(Watermark::decode(&file).as_ref(), Ok(&watermark));
    (watermark, file)
}

/// `file` with its header digest recomputed over its header body.
fn resealed_header(mut file: Vec<u8>) -> Vec<u8> {
    let digest = Sha256::digest(&file[..HEAD_BODY]);
    file[HEAD_BODY..HEAD_BODY + 32].copy_from_slice(&digest);
    file
}

/// `file` with the slot at `index` holding `entry` under a digest of that index and those bytes.
fn with_slot(mut file: Vec<u8>, index: usize, entry: &[u8]) -> Vec<u8> {
    file[WRITTEN_SLOT * (1 + index)..][..WRITTEN_SLOT].copy_from_slice(&sealed(index, entry));
    file
}

/// The entry bytes of the slot at `index` of `file`.
fn entry(file: &[u8], index: usize) -> Vec<u8> {
    file[WRITTEN_SLOT * (1 + index)..][..ENTRY].to_vec()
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
    let mut earlier = held.clone();
    earlier[GENERATION..].copy_from_slice(&4u32.to_be_bytes());
    let decoded = Watermark::decode(&with_slot(file.clone(), 0, &earlier)).unwrap();
    assert_ne!(decoded, watermark, "the bytes are the generation's");
    let mut zero = held;
    zero[GENERATION..].fill(0);
    assert_eq!(
        Watermark::decode(&with_slot(file, 0, &zero)),
        Err(CodecError::Field)
    );
}

#[test]
fn an_adopted_checkpoint_above_its_mark_s_generation_decodes_and_one_in_a_page_s_slot_is_refused_with_field()
 {
    const CHECKPOINT_FLAG: usize = 1 + 4 + 2 + 8 + 8 + 4;
    let (_, file) = valid();
    let shard = entry(&file, 0);
    assert_eq!(shard[GENERATION..], 5u32.to_be_bytes(), "adopted at 5");
    let at = |generation: u32| -> Result<Option<u64>, CodecError> {
        let mut adopted = shard.clone();
        adopted[GENERATION..].copy_from_slice(&generation.to_be_bytes());
        let decoded = Watermark::decode(&with_slot(file.clone(), 0, &adopted))?;
        let held = decoded.marks[&Entry::Shard(Shard::new(1).unwrap())].adopted;
        Ok(held.map(|(generation, _)| generation.get()))
    };
    assert_eq!(at(5), Ok(Some(5)), "adopted at the mark's generation");
    assert_eq!(at(1), Ok(Some(1)), "adopted at an earlier generation");
    assert_eq!(at(6), Ok(Some(6)), "one generation above the mark's");
    let last = u32::MAX;
    assert_eq!(at(last), Ok(Some(last.into())), "the last generation");
    let page = entry(&file, 2);
    assert_eq!((page[0], page[CHECKPOINT_FLAG]), (1, 0), "a page's slot");
    let mut adopting = page.clone();
    adopting[CHECKPOINT_FLAG..].copy_from_slice(&shard[CHECKPOINT_FLAG..]);
    assert_eq!(
        Watermark::decode(&with_slot(file.clone(), 2, &adopting)),
        Err(CodecError::Field),
        "a page whose fence, 6, lies above the adopted generation"
    );
    assert_eq!(
        Watermark::decode(&with_slot(file, 2, &page)).map(drop),
        Ok(()),
        "control: the page's own slot"
    );
}

#[test]
fn a_record_of_a_later_generation_than_its_shard_s_mark_adopts_no_checkpoint() {
    let named = NamedCheckpoint {
        slot: 1,
        session: (3 << 32) | 2,
        capture: 1,
        units: 4,
    };
    let record = |generation: u64| crate::failover::records::ShardRecord {
        generation: ShardGeneration::new(generation).unwrap(),
        checkpoint: Some(named),
        ..crate::storage::store_tests::record()
    };
    let shard = record(5).shard;
    let mut watermark = Watermark::default();
    let observed = watermark.observe(Key::Shard(shard), (Version::FIRST, (5, 0)));
    assert_eq!(observed, Ok(true));
    let mut seen = Vec::new();
    for generation in [6, 5, 6] {
        watermark.adopt_checkpoint(&record(generation));
        let adopted = watermark.marks[&Entry::Shard(shard)].adopted;
        let loaded = Watermark::decode(&watermark.encode().unwrap());
        seen.push((adopted, loaded == Ok(watermark.clone())));
    }
    let at_the_mark = Some((ShardGeneration::new(5).unwrap(), named));
    assert_eq!(
        seen,
        [(None, true), (at_the_mark, true), (at_the_mark, true)],
        "(the adopted checkpoint, the encoding decodes to the watermark): a record one generation above the \
         mark, then one at the mark's generation, then one above the mark again, which leaves the adoption"
    );
}

#[test]
fn a_header_of_fewer_than_the_least_slots_under_a_resealed_digest_is_refused_with_length() {
    let (watermark, file) = valid();
    let header = |count: u32| {
        let mut header = file[..WRITTEN_SLOT].to_vec();
        header[6..HEAD_FIELDS].copy_from_slice(&count.to_be_bytes());
        resealed_header(header)
    };
    let least = u32::try_from(MIN_SLOTS).unwrap();
    let whole = [header(least), file[WRITTEN_SLOT..].to_vec()].concat();
    assert_eq!(Watermark::decode(&whole).as_ref(), Ok(&watermark));
    let below = [
        header(least - 1),
        file[WRITTEN_SLOT..WRITTEN_SLOT * MIN_SLOTS].to_vec(),
    ]
    .concat();
    for short in [header(0), below] {
        assert_eq!(
            Watermark::decode(&short),
            Err(CodecError::Length),
            "{} slots",
            short.len() / WRITTEN_SLOT - 1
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
    let loaded = Watermark::decode(&watermark.encode().unwrap());
    assert_eq!(
        (refused, held, loaded),
        (Err(Regression::Value(key)), None, Ok(Watermark::default())),
        "the observation, the mark behind it, and the decode of the watermark's encoding"
    );
    let admitted = watermark.observe(key, (Version::FIRST, (6, 0)));
    let loaded = Watermark::decode(&watermark.encode().unwrap());
    assert_eq!(
        (admitted, loaded.as_ref()),
        (Ok(true), Ok(&watermark)),
        "control: the same key and version with a zero second word"
    );
}

#[test]
fn a_table_of_each_slot_count_and_fill_that_a_record_a_raise_or_a_converting_reload_leaves_decodes()
{
    let header = |count: usize| {
        let (_, file) = valid();
        let mut header = file[..WRITTEN_SLOT].to_vec();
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
    let all_free = |count: usize| [header(count), free(0, count)].concat();
    assert_eq!(
        Watermark::default().encode().unwrap(),
        all_free(MIN_SLOTS),
        "a record of no mark writes the least table"
    );
    assert_eq!(
        Watermark::decode(&all_free(MIN_SLOTS)),
        Ok(Watermark::default()),
        "the table a record of no mark writes, which a converting reload keeps at its source's count"
    );
    for count in [MIN_SLOTS + 1, MIN_SLOTS + 2, 2 * MIN_SLOTS] {
        assert_eq!(
            Watermark::decode(&all_free(count)),
            Err(CodecError::Length),
            "{count} free slots and no mark: more slots than a record of no mark writes"
        );
    }
    let below = [header(MIN_SLOTS - 1), free(0, MIN_SLOTS - 1)].concat();
    assert_eq!(
        Watermark::decode(&below),
        Err(CodecError::Length),
        "control: one slot fewer than the least"
    );
    let (marks, slots) = (40, 80);
    let whole = filled(marks).encode().unwrap();
    assert_eq!(whole.len(), WRITTEN_SLOT * (1 + slots));
    assert_eq!(Watermark::decode(&whole), Ok(filled(marks)));
    for count in [65, 79, 81, 201] {
        let converted = filled(marks).encoded(count);
        assert_eq!(
            Watermark::decode(&converted),
            Ok(filled(marks)),
            "forty marks in key order in {count} slots, a converted table"
        );
    }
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
    in_place[WRITTEN_SLOT * (1 + usize::from(marks))..][..WRITTEN_SLOT].copy_from_slice(&slot);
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
        Watermark::decode(&watermark.encode().unwrap()),
        Ok(Watermark::default())
    );
    let admitted = watermark.observe(key, (Version::FIRST, (u64::from(u32::MAX), most)));
    let loaded = Watermark::decode(&watermark.encode().unwrap());
    assert_eq!(
        (admitted, loaded.as_ref()),
        (Ok(true), Ok(&watermark)),
        "control: the same key and version at the greatest generation and attempts"
    );
}

#[test]
fn a_merge_of_two_clients_marks_keeps_the_later_version_value_and_adopted_checkpoint_of_the_two() {
    let shard = Shard::new(1).unwrap();
    let named = |session: u64, capture| NamedCheckpoint {
        slot: 1,
        session: (5 << 32) | session,
        capture,
        units: 4,
    };
    let at = |generation, named| Some((ShardGeneration::new(generation).unwrap(), named));
    let marked = |(version, value, adopted)| {
        let mark = Mark {
            version: Version::new(version).unwrap(),
            value,
            adopted,
            seen: super::Presence::default(),
        };
        let mut watermark = Watermark::default();
        watermark.marks.insert(Entry::Shard(shard), mark);
        watermark
    };
    let (early, late) = (at(5, named(2, 1)), at(5, named(2, 3)));
    let mut seen = Vec::new();
    let rows = [
        // A later version with no checkpoint, one with an earlier capture, and one of a later generation.
        ((6, (5, 2), late), (7, (5, 3), None), (7, (5, 3), late)),
        ((6, (5, 2), late), (7, (5, 3), early), (7, (5, 3), late)),
        (
            (6, (5, 2), late),
            (7, (6, 0), at(6, named(0, 1))),
            (7, (6, 0), at(6, named(0, 1))),
        ),
    ];
    for (one, other, merged) in rows {
        for (held, from) in [(one, other), (other, one)] {
            let mut floor = marked(held);
            let agreed = floor.adopt(&marked(from), &[Key::Shard(shard)]);
            let loads = Watermark::decode(&floor.encode().unwrap()).as_ref() == Ok(&floor);
            seen.push((agreed, floor == marked(merged), loads));
        }
    }
    assert_eq!(
        seen,
        [(true, true, true); 6],
        "(the merge is accepted, the merged mark is the row's, its encoding loads), each row in both orders"
    );
    let other = |slot, units| {
        let named = NamedCheckpoint {
            slot,
            units,
            ..named(2, 3)
        };
        at(5, named)
    };
    let conflicts = [
        ("another value at one version", (6, (5, 3), late)),
        ("a later version of a lower value", (7, (4, 9), late)),
        ("another slot of one checkpoint", (7, (5, 3), other(2, 4))),
        (
            "another unit count of one checkpoint",
            (7, (5, 3), other(1, 5)),
        ),
    ];
    let covering = [
        ("the same mark", (6, (5, 2), late), true),
        ("a later version of the same value", (7, (5, 2), late), true),
        ("a later version and value", (7, (5, 3), late), true),
        ("a later checkpoint", (6, (5, 2), at(5, named(2, 4))), true),
        ("an earlier version", (5, (5, 2), late), false),
        ("a lower value", (6, (5, 1), late), false),
        ("no checkpoint", (7, (5, 3), None), false),
        ("an earlier checkpoint", (7, (5, 3), early), false),
    ];
    let live = marked((6, (5, 2), late));
    for (what, mark) in conflicts {
        let candidate = marked(mark);
        for (held, from) in [(&live, &candidate), (&candidate, &live)] {
            let mut floor = held.clone();
            let adopted = floor.adopt(from, &[Key::Shard(shard)]);
            assert_eq!((adopted, &floor), (false, held), "{what}: a merge");
            assert!(!held.covers(from), "{what}: a comparison");
        }
    }
    let mut more = live.clone();
    more.marks
        .extend(marked((6, (5, 2), late)).marks.into_values().map(|mark| {
            let page = Mark {
                value: (5, 0),
                adopted: None,
                ..mark
            };
            (Entry::Page(shard, 0), page)
        }));
    assert_eq!(
        (more.covers(&live), live.covers(&more)),
        (true, false),
        "one mark more"
    );
    for (what, mark, covers) in covering {
        assert_eq!(marked(mark).covers(&live), covers, "{what}");
    }
}
