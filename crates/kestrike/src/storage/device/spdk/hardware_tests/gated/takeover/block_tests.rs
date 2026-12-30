use super::block::{Block, Tag, extents};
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

/// A block is one word of 32 bytes, 128 times: the tag in eight bytes, then the session, the extent and the
/// sequence, each a little-endian number of eight.
#[test]
fn a_block_repeats_its_word_of_tag_session_extent_and_sequence() {
    let block = Block {
        tag: Tag::Pending,
        session: 0x0102_0304_0506_0708,
        extent: 3,
        sequence: 0x0a0b,
    };
    let word: [u8; 32] = [
        b'p', b'e', b'n', b'd', b'i', b'n', b'g', 0, 8, 7, 6, 5, 4, 3, 2, 1, 3, 0, 0, 0, 0, 0, 0,
        0, 0x0b, 0x0a, 0, 0, 0, 0, 0, 0,
    ];
    assert_eq!(UNIT, 4_096);
    assert_eq!(block.bytes(), word.repeat(128));
}
