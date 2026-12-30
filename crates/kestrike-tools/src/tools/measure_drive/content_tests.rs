//! The buffer `content::fill` writes a content into. A buffer shorter than the content's words of
//! eight bytes is grown to exactly those words, where a vector's own growth takes it to twice its
//! capacity, and a buffer that holds the words is used as it stands. The bytes written are the
//! content's, whatever the buffer held.
//!
//! The comparison `content::difference` reads every byte of both parts against the words of the
//! key's stream: the rule's bytes for a key differ nowhere, and a returned object with one wrong
//! byte differs at that byte's offset, at each offset of a content of each class of the cases'
//! workload and of contents whose metadata ends inside a word of the stream and whose body ends
//! inside a group of the comparison's words, at its end or a word around it. The generator hands
//! the buffer a block of 256 bytes at a time, and a content that ends inside a block, at its end
//! or a byte around it is the rule's bytes in a buffer of exactly its words.

use super::content;
use super::support_tests::{WORKLOAD, content as rule};
use crate::measure::workload::Workload;

/// The content of `key` in a buffer of its own.
fn alone(key: u64, bytes: usize) -> Vec<u8> {
    let mut out = Vec::new();
    content::fill(&mut out, key, bytes);
    out
}

#[test]
fn a_reused_buffer_grows_to_exactly_a_longer_content_s_words_and_holds_a_shorter_one_as_it_stands()
{
    // A content of 112 bytes, then one of 171 bytes in the same buffer: the buffer's 112 bytes
    // stand between half and all of the 176 bytes of the second content's words, so twice the
    // buffer is 224 bytes.
    let mut out = Vec::new();
    content::fill(&mut out, 13, 112);
    assert_eq!((out.len(), out.capacity()), (112, 112));
    content::fill(&mut out, 14, 171);
    assert_eq!((out.len(), out.capacity()), (171, 176));
    assert_eq!(out, alone(14, 171));
    // A content the buffer holds is written into the same allocation.
    let held = out.as_ptr();
    content::fill(&mut out, 15, 63);
    assert_eq!((out.len(), out.capacity(), out.as_ptr()), (63, 176, held));
    assert_eq!(out, alone(15, 63));
}

/// The expected bytes come from the cases' second copy of the rule, which computes each byte
/// from its own word and knows no block. The sizes stand around the first blocks' ends, around
/// word 256 of the stream, at the four body sizes of the kind's workload and at the three sums
/// of 48 bytes of metadata and a body that the driver fills for the classes that hold metadata;
/// the fourth class holds none, so its sum is its body size.
#[test]
fn a_content_that_ends_inside_a_block_at_its_end_or_around_it_is_the_rule_s_bytes() {
    #[rustfmt::skip]
    let sizes = [
        0, 1, 7, 8, 9, 255, 256, 257, 263, 264, 265, 511, 512, 513, 1931,
        2047, 2048, 2049, 2056, 8076, 8192, 15743, 241_011,
        8240, 15791, 241_059,
    ];
    for bytes in sizes {
        let out = alone(21, bytes);
        assert_eq!(out, rule(21, bytes), "{bytes} bytes");
        assert_eq!(out.capacity(), bytes.next_multiple_of(8), "{bytes} bytes");
    }
}

/// A size whose words pass the address width is no content: the generator dies in its
/// reservation, with the vector's own words, and returns no empty buffer.
#[test]
#[should_panic(expected = "capacity overflow")]
fn a_size_whose_words_pass_the_address_width_dies_in_the_reservation() {
    alone(21, usize::MAX - 3);
}

/// Holds the comparison to a content of `whole` bytes of `key` whose metadata ends at `split`:
/// the rule's bytes differ nowhere, and with one wrong byte they differ at that byte's offset,
/// for each offset. The returned bytes come from the cases' second copy of the rule, which
/// computes each byte from its own word and knows neither a group of words nor a part's start.
fn each_wrong_byte_differs_at_its_offset(key: u64, split: usize, whole: usize) {
    let differs = |returned: &[u8]| {
        let (metadata, body) = returned.split_at(split);
        content::difference(key, split, whole - split, metadata, body)
    };
    let mut returned = rule(key, whole);
    assert_eq!(differs(&returned), None, "{split} of {whole} bytes");
    for at in 0..whole {
        returned[at] ^= 1;
        let named = differs(&returned);
        assert_eq!(named, Some(at as u64), "{split} of {whole} bytes");
        returned[at] ^= 1;
    }
}

/// A driver's run plants a wrong byte at a few offsets of a hit. Here the comparison itself is
/// asked for every offset: a comparison that leaves a range of the metadata or of the body
/// unread takes a wrong byte there as the content's, and names no difference or a later one.
#[test]
fn a_wrong_byte_at_each_offset_of_a_content_of_each_class_differs_at_that_offset() {
    let workload = Workload::read(WORKLOAD.as_bytes()).expect("the workload reads");
    let sizes = workload
        .metadata_bytes()
        .iter()
        .zip(workload.object_bytes());
    for (class, (&metadata, &body)) in sizes.enumerate() {
        let (split, whole) = (metadata as usize, (metadata + body) as usize);
        each_wrong_byte_differs_at_its_offset(class as u64, split, whole);
    }
}

/// The workload's metadata ends on a word of the stream, and the comparison gathers the words of
/// a body eight at a time. Here a metadata ends on a word and at bytes inside one, so a body
/// begins inside a word as well, and a body ends ahead of its first whole word, inside a group
/// of eight words, at a group's end and a word around it. A comparison that takes a body's
/// first byte for the first byte of the word it stands in names a difference in the rule's own
/// bytes; one that begins at the body's first whole word, or ends at its last whole group,
/// takes a wrong byte outside those as the content's.
#[test]
fn a_body_that_begins_inside_a_word_and_ends_around_a_group_is_held_to_each_byte() {
    for split in [0, 1, 3, 5, 7, 8, 13] {
        for body in [
            0, 1, 2, 7, 8, 9, 55, 56, 57, 63, 64, 65, 71, 72, 73, 127, 128, 129, 200,
        ] {
            each_wrong_byte_differs_at_its_offset(29, split, split + body);
        }
    }
}

/// A part that comes back short or long differs at the end of the shorter of the two, and a
/// body is judged only behind a metadata of the content's bytes and length, where the body
/// begins inside a word as where it begins on one. The offsets are the lengths the case states.
#[test]
fn a_short_and_a_long_part_differ_at_the_end_of_the_shorter_behind_a_whole_metadata() {
    for (split, whole) in [(5, 133), (48, 112), (0, 63)] {
        let content = rule(31, whole);
        let differs = |metadata: &[u8], body: &[u8]| {
            content::difference(31, split, whole - split, metadata, body).map(|at| at as usize)
        };
        let (metadata, body) = content.split_at(split);
        let long = [body, &[0]].concat();
        assert_eq!(differs(metadata, &body[..body.len() - 1]), Some(whole - 1));
        assert_eq!(differs(metadata, &long), Some(whole));
        assert_eq!(differs(metadata, &[]), Some(split));
        let more = [metadata, &[0]].concat();
        assert_eq!(differs(&more, body), Some(split));
        if split > 0 {
            assert_eq!(differs(&metadata[..split - 1], body), Some(split - 1));
            assert_eq!(differs(&[], body), Some(0));
            // A wrong byte of the body stands behind a wrong byte of the metadata.
            let (mut wrong_metadata, mut wrong_body) = (metadata.to_vec(), body.to_vec());
            (wrong_metadata[split - 1], wrong_body[0]) = (!metadata[split - 1], !body[0]);
            assert_eq!(differs(&wrong_metadata, &wrong_body), Some(split - 1));
        }
    }
}
