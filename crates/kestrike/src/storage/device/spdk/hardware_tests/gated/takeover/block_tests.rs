use super::block::{Block, Tag, extents, start_of};
use super::form::UNIT;

/// The named extents are the four units directly below the owner's bytes. The numbers are worked by hand for
/// 64 MiB, 67,108,864 bytes.
#[test]
fn the_named_extents_are_the_last_four_units_of_the_owner_s_bytes() {
    assert_eq!(
        extents(67_108_864),
        Some([67_092_480, 67_096_576, 67_100_672, 67_104_768])
    );
    // The bytes hold the four units from 16,384 on, where the first begins at 0.
    assert_eq!(extents(16_384), Some([0, 4_096, 8_192, 12_288]));
    for bytes in [0, 12_288, 16_383] {
        assert_eq!(extents(bytes), None, "{bytes}");
    }
}

/// A block is one word of 64 bytes, 64 times: the tag in eight bytes, then the session, the extent and the
/// sequence, each a little-endian number of eight, and the 32 digits that name the start.
#[test]
fn a_block_repeats_its_word_of_tag_session_extent_sequence_and_start() {
    let block = Block {
        tag: Tag::Pending,
        session: 0x0102_0304_0506_0708,
        extent: 3,
        sequence: 0x0a0b,
        start: *b"0123456789abcdef0123456789abcdef",
    };
    let numbers: [u8; 32] = [
        b'p', b'e', b'n', b'd', b'i', b'n', b'g', 0, 8, 7, 6, 5, 4, 3, 2, 1, 3, 0, 0, 0, 0, 0, 0,
        0, 0x0b, 0x0a, 0, 0, 0, 0, 0, 0,
    ];
    let word = [numbers, *b"0123456789abcdef0123456789abcdef"].concat();
    assert_eq!(UNIT, 4_096);
    assert_eq!(block.bytes(), word.repeat(64));
}

/// The block that an earlier run left on the volume repeats this one's tag, session, extent and sequence number, since
/// each run begins both counts anew. It differs in the name of its start, so a write that the device acknowledged and lost
/// does not read as verified from the run before.
#[test]
fn a_block_of_another_start_with_the_same_numbers_differs() {
    let started = [
        "a".repeat(64),
        format!("{}b", "a".repeat(31)) + &"a".repeat(32),
    ];
    let [own, earlier] = started.map(|started| Block {
        tag: Tag::Verified,
        session: 9,
        extent: 1,
        sequence: 7,
        start: start_of(&started),
    });
    let unit: [u8; UNIT] = earlier.bytes().try_into().unwrap();
    let differs = own.differs(&unit).expect("another start's block");
    assert_eq!((differs.offset, differs.sequence), (63, Some(7)));
    assert_eq!(earlier.differs(&unit), None);
}

/// The first differing byte names the word it stands in: the sequence of another block, whose own bytes start at
/// 24, a write of the stream or a late one that landed there by its tag, no block at all, and a word whose tag is
/// damaged.
#[test]
fn a_unit_differs_at_its_first_other_byte_and_names_the_block_that_word_carries() {
    let block = |sequence| Block {
        tag: Tag::Verified,
        session: 9,
        extent: 1,
        sequence,
        start: [b'c'; 32],
    };
    let read = |change: &dyn Fn(&mut [u8; UNIT])| {
        let mut unit: [u8; UNIT] = block(7).bytes().try_into().unwrap();
        change(&mut unit);
        let differs = block(7).differs(&unit);
        differs.map(|differs| (differs.offset, differs.tag, differs.sequence))
    };
    assert_eq!(read(&|_| ()), None);
    let other = |unit: &mut [u8; UNIT]| unit.copy_from_slice(&block(8).bytes());
    assert_eq!(read(&other), Some((24, Some(Tag::Verified), Some(8))));
    for (tag, word) in [(Tag::Pending, b"pending\0"), (Tag::Late, b"late\0\0\0\0")] {
        let landed = Block { tag, ..block(8) }.bytes();
        assert_eq!(&landed[..8], word);
        let landed = |unit: &mut [u8; UNIT]| unit.copy_from_slice(&landed);
        assert_eq!(read(&landed), Some((0, Some(tag), Some(8))));
    }
    assert_eq!(read(&|unit| unit.fill(0)), Some((0, None, None)));
    assert_eq!(read(&|unit| unit[67] ^= 1), Some((67, None, None)));
}
