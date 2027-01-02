//! The words of a first memory region, over a file of the case's own that holds what `resource0` would.
//!
//! Each expected byte and word is written out by hand in the case: the region's image is laid byte by byte, and a word is the four bytes at its offset, low byte first.

use std::path::PathBuf;

use super::first_region::{self, Refused};

/// A directory of the case's own that holds the region's file, removed when the case ends.
struct Region(PathBuf);

impl Region {
    /// A region file that holds `image`.
    fn holding(image: &[u8]) -> Self {
        let base = crate::bind::fixture::temp_base();
        let region = Self(crate::scratch::own_dir(&base, "first-region", 0o700));
        std::fs::write(region.file(), image).unwrap();
        region
    }

    fn file(&self) -> PathBuf {
        self.0.join("resource0")
    }

    fn bytes(&self) -> Vec<u8> {
        std::fs::read(self.file()).unwrap()
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An image of 0x40 bytes in which byte `n` holds `n`.
fn counted() -> [u8; 0x40] {
    std::array::from_fn(|at| at as u8)
}

/// A read gives each word asked for, in the order asked, low byte first; and a 64-bit register, as the admin queue's address at 0x28, is its two words, the low one at its offset and the high one four bytes behind it. A reader that took the bytes high byte first, that gave the words in the region's order, or that read the high word of a 64-bit register from its low word's place gives other words.
#[test]
fn a_read_gives_each_word_in_the_order_asked_and_a_64_bit_register_as_its_two_words() {
    let region = Region::holding(&counted());
    let words = first_region::read(&region.file(), [0x1c, 0x14, 0x28, 0x2c]).unwrap();
    assert_eq!(words, [0x1f1e_1d1c, 0x1716_1514, 0x2b2a_2928, 0x2f2e_2d2c]);
    assert_eq!(region.bytes(), counted(), "a read writes nothing");
}

/// LENGTH-FIRST: a region that ends ahead of the last word asked for gives no word, whatever the order of the offsets, and one that ends with that word gives it. A reader that mapped first would give zeros for the bytes behind the file's end within its last page.
#[test]
fn a_region_that_ends_ahead_of_the_last_word_asked_for_gives_none() {
    let image = counted();
    for holds in [0, 1, 0x1f] {
        let region = Region::holding(&image[..holds]);
        for offsets in [[0x14, 0x1c], [0x1c, 0x14]] {
            match first_region::read(&region.file(), offsets) {
                Err(Refused::Short { holds: read, needs }) => {
                    assert_eq!((read, needs), (holds as u64, 0x20));
                }
                other => panic!("{holds} bytes give no word at 0x1c, and not {other:?}"),
            }
        }
    }
    let region = Region::holding(&image[..0x20]);
    let words = first_region::read(&region.file(), [0x14, 0x1c]).unwrap();
    assert_eq!(words, [0x1716_1514, 0x1f1e_1d1c]);
}

/// A write stores each word at its offset, low byte first, and leaves every other byte of the region; a 64-bit register is written as its two words. A writer that stored a word high byte first, at another word's place or over a neighbor leaves another image.
#[test]
fn a_write_stores_each_word_at_its_offset_and_leaves_every_other_byte() {
    let region = Region::holding(&counted());
    let words = [
        (0x14, 0x0046_0001),
        (0x28, 0xffff_f000),
        (0x2c, 0x8899_aabb),
    ];
    first_region::write(&region.file(), &words).unwrap();
    let mut expected = counted();
    expected[0x14..0x18].copy_from_slice(&[0x01, 0x00, 0x46, 0x00]);
    expected[0x28..0x2c].copy_from_slice(&[0x00, 0xf0, 0xff, 0xff]);
    expected[0x2c..0x30].copy_from_slice(&[0xbb, 0xaa, 0x99, 0x88]);
    assert_eq!(region.bytes(), expected);
    let read = first_region::read(&region.file(), [0x14, 0x28, 0x2c]).unwrap();
    assert_eq!(read, [0x0046_0001, 0xffff_f000, 0x8899_aabb]);
}

/// LENGTH-FIRST at a write: a region that ends ahead of the last word named takes no word, the ones inside it among them.
#[test]
fn a_write_to_a_region_that_ends_ahead_of_its_last_word_stores_nothing() {
    let image = counted();
    let region = Region::holding(&image[..0x2f]);
    let refused = first_region::write(&region.file(), &[(0x14, 0), (0x2c, 0)]);
    assert!(
        matches!(
            refused,
            Err(Refused::Short {
                holds: 0x2f,
                needs: 0x30
            })
        ),
        "{refused:?}"
    );
    assert_eq!(region.bytes(), image[..0x2f]);
}

/// A path that names no regular file gives no word and takes none: a directory in the region's place, and no entry at all.
#[test]
fn a_path_that_names_no_regular_file_is_refused_at_its_open() {
    let region = Region::holding(&counted());
    for path in [region.0.clone(), region.0.join("absent")] {
        let read = first_region::read(&path, [0x14]);
        assert!(matches!(read, Err(Refused::Open(_))), "{read:?}");
        let written = first_region::write(&path, &[(0x14, 0)]);
        assert!(matches!(written, Err(Refused::Open(_))), "{written:?}");
    }
    assert_eq!(region.bytes(), counted());
}
