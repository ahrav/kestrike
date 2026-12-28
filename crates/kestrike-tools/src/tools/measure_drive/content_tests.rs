//! The buffer `content::fill` writes a content into. A buffer shorter than the content's words of
//! eight bytes is grown to exactly those words, where a vector's own growth takes it to twice its
//! capacity, and a buffer that holds the words is used as it stands. The bytes written are the
//! content's, whatever the buffer held.
//!
//! The comparison `content::difference` reads every byte of both parts: a returned object with
//! one wrong byte differs at that byte's offset, at each offset of a content of each class of the
//! cases' workload. The generator hands the buffer a block of 256 bytes at a time, and a content
//! that ends inside a block, at its end or a byte around it is the rule's bytes in a buffer of
//! exactly its words.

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
        let content = alone(class as u64, whole);
        let differs = |returned: &[u8]| {
            let (metadata, body) = returned.split_at(split);
            content::difference(&content, split, metadata, body)
        };
        assert_eq!(differs(&content), None, "class {class}");
        let mut returned = content.clone();
        for at in 0..whole {
            returned[at] ^= 1;
            assert_eq!(differs(&returned), Some(at as u64), "class {class}");
            returned[at] ^= 1;
        }
    }
}
