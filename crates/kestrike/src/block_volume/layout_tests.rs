//! Hand-counted member images, including the first directory and the second page of results.

use super::{LayoutError, MemberLayout, Part, Step};

#[test]
fn each_extent_follows_the_previous_one_in_whole_media_steps() {
    // 205 blocks need two leaves under one directory; 169 calls occupy two result pages per image. Each of 676 log entries can name 32 payload blocks.
    let counts = [
        (Part::Super, 2),
        (Part::Hard, 4),
        (Part::Root, 2),
        (Part::Map, 12),
        (Part::Results, 8),
        (Part::Owed, 4),
        (Part::Records, 1352),
        (Part::Payload, 21632),
        (Part::Data, 615),
        (Part::Scratch, 23016),
        (Part::Events, 1463),
    ];
    for (step, unit) in [(Step::FourKiB, 4096), (Step::EightKiB, 8192)] {
        let layout = MemberLayout::new(205, 169, 676, step).unwrap();
        let mut start = 0;
        for (part, count) in counts {
            let end = start + count * unit;
            assert_eq!(layout.extent(part), start..end, "{part:?}");
            start = end;
        }
        assert_eq!(layout.bytes(), 48110 * unit);
        // A full four-level map has 270,549,121 pages. Each of four suffix entries can change two paths with one common root: nine pages, not five.
        let large = MemberLayout::new(54_760_833_024, 1, 4, step).unwrap();
        let map = large.extent(Part::Map);
        assert_eq!(map.end - map.start, 541_098_314 * unit);
    }
}

#[test]
fn a_booking_refuses_an_unrepresentable_image_or_log_bound() {
    for (blocks, calls, log, error) in [
        (0, 1, 4, LayoutError::Bounds),
        (1, 0, 4, LayoutError::Bounds),
        (1, 2, 7, LayoutError::Bounds),
        (1, u64::MAX, 4, LayoutError::Bounds),
        (204 * 128_u64.pow(4) + 1, 1, 4, LayoutError::Bounds),
        (1, 1, u64::MAX, LayoutError::Extent),
        (1, 1, 1 << 49, LayoutError::Extent),
    ] {
        assert_eq!(
            MemberLayout::new(blocks, calls, log, Step::FourKiB).unwrap_err(),
            error
        );
    }
}
