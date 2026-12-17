//! The buffer `content::fill` writes a content into. A buffer shorter than the content's words of
//! eight bytes is grown to exactly those words, where a vector's own growth takes it to twice its
//! capacity, and a buffer that holds the words is used as it stands. The bytes written are the
//! content's, whatever the buffer held.

use super::content;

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
