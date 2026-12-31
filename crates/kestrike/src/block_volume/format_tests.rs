//! The seal against a page folded by another program and a bit-at-a-time sum, and the refusals that every kind of page shares.

use super::format::{
    Lineage, Misfit, Object, Region, Twin, close, get64, one_image, put64, seal_of, sealed,
    zero_until_seal,
};
use super::images::{self, seal};
use super::layout::Step;
use crate::storage::Crc32c;

/// One step of 4 KiB laid from its table by one program and sealed by a second one.
const PAGE: [u8; 4096] = *include_bytes!("fixtures/super-key.img");

/// The offsets are those of the page's table: the lineage at byte 16, the twin at 32 and the length of the place, 77 steps here, at 48. In this page the digest of the key ends at byte 376, and only zeros stand between it and the seal.
#[test]
fn a_laid_page_is_read_and_written_at_the_offsets_of_its_table() {
    assert_eq!(Lineage::from_metadata(&PAGE), Some(images::LINEAGE));
    assert_eq!(Lineage::from_metadata(&PAGE[..31]), None);
    assert_eq!(get64(&PAGE, 32), Twin::First as u64);
    assert_eq!(get64(&PAGE, 48), 77 * 4096);
    let mut laid = PAGE;
    laid[48..56].fill(0);
    put64(&mut laid, 48, 77 * 4096);
    assert_eq!(laid, PAGE);
    assert!(zero_until_seal(&PAGE, 376), "the seal is no zero");
    assert!(!zero_until_seal(&PAGE, 375), "the last byte of the digest");
    laid[4091] = 1;
    assert!(!zero_until_seal(&laid, 376), "the byte ahead of the seal");
}

/// A range ends below 2^63, holds whole steps and starts at a multiple of one. Its bytes count from its start on the device.
#[test]
fn a_region_is_whole_steps_that_end_below_2_to_the_63() {
    let four = |start, len| Region::new(start, len, Step::FourKiB);
    let end = 1_u64 << 63;
    assert!(four(end - 8192, 4096).is_some(), "the last end below 2^63");
    for (start, len) in [
        (512, 4096),
        (4096, 4097),
        (4096, 0),
        (end - 4096, 4096),
        (u64::MAX - 4095, 4096),
        (4096, u64::MAX - 4095),
    ] {
        assert_eq!(four(start, len), None, "{start} and {len}");
    }
    assert_eq!(Region::new(4096, 8192, Step::EightKiB), None);
    let region = Region::new(8192, 16384, Step::EightKiB).unwrap();
    assert_eq!((region.bytes(), region.step()), (16384, Step::EightKiB));
    assert_eq!((region.device(0), region.device(16384)), (8192, 24576));
}

/// A CRC-32C tells every single flipped bit of the step, its own four bytes among them. A seal that leaves the padding out, or that ends at the first 4 KiB of a longer step, passes some flip.
#[test]
fn each_flipped_bit_of_a_step_breaks_its_seal() {
    let crc = Crc32c::detect();
    let mut long = [0; 8192];
    long[..4000].copy_from_slice(&PAGE[..4000]);
    long[8187] = 0x5a;
    seal(&mut long);
    for page in [&PAGE[..], &long] {
        let mut laid = page.to_vec();
        let end = laid.len() - 4;
        laid[end..].fill(0x77);
        close(crc, &mut laid);
        assert_eq!(laid, page, "the seal of {} bytes", page.len());
        assert_eq!(seal_of(page).to_le_bytes(), page[end..]);
        assert!(sealed(crc, page));
        for bit in 0..8 * laid.len() {
            laid[bit / 8] ^= 1 << (bit % 8);
            assert!(!sealed(crc, &laid), "bit {bit} of {} bytes", laid.len());
            laid[bit / 8] ^= 1 << (bit % 8);
        }
    }
}

/// A page is asked for its length ahead of its seal and for its seal ahead of its magic, so a short page is not read behind its end and a damaged magic does not pass for another kind of page.
#[test]
fn a_page_is_refused_by_its_length_then_its_seal_then_its_magic() {
    let region = Region::new(4096, 4096, Step::FourKiB).unwrap();
    let crc = Crc32c::detect();
    let judged =
        |page: &[u8], magic| region.page_of(Object::Root, magic, page, |page| sealed(crc, page));
    let misfit = |field| Err(Misfit::Field(Object::Root, field));
    let mut damaged = PAGE;
    damaged[0] ^= 1;
    assert_eq!(judged(&PAGE, b"KBRPSUPR"), Ok(()));
    assert_eq!(judged(&PAGE[..2], b"KBRPSUPR"), misfit("length"));
    assert_eq!(judged(&damaged, b"KBRPSUPR"), misfit("seal"));
    assert_eq!(judged(&PAGE, b"KBRPROOT"), misfit("magic"));
}

/// The value 7 lies at byte 8 of a page whose fields start at 0, 8 and 16. A difference is named by the last field that starts at or ahead of it, the first of several differences is the one named, and the seal's four bytes are the seal's to judge.
#[test]
fn a_byte_off_the_one_image_is_named_by_its_field() {
    let mut page = [0; 4096];
    page[8] = 7;
    let held = |edits: &[(usize, u8)]| {
        let mut page = page;
        for (at, byte) in edits {
            page[*at] = *byte;
        }
        let fields = [(0, "magic"), (8, "value"), (16, "zeros")];
        one_image(Object::List, &fields, &page, |image| image[8] = 7)
    };
    assert_eq!(held(&[]), Ok(()));
    assert_eq!(held(&[(4092, 1), (4095, 1)]), Ok(()));
    for (edits, field) in [
        (&[(7, 1)][..], "magic"),
        (&[(8, 6)], "value"),
        (&[(15, 1)], "value"),
        (&[(16, 1)], "zeros"),
        (&[(4091, 1)], "zeros"),
        (&[(4091, 1), (9, 1)], "value"),
    ] {
        let misfit = Err(Misfit::Field(Object::List, field));
        assert_eq!(held(edits), misfit, "{edits:?}");
    }
}
