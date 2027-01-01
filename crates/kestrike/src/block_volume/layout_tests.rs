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
    let bytes = |layout: &MemberLayout, part| {
        let extent = layout.extent(part);
        extent.end - extent.start
    };
    for (step, unit) in [(Step::FourKiB, 4096), (Step::EightKiB, 8192)] {
        let layout = MemberLayout::new(205, 169, 676, step).unwrap();
        let mut start = 0;
        for (part, count) in counts {
            let end = start + count * unit;
            assert_eq!(layout.extent(part), start..end, "{part:?}");
            start = end;
        }
        assert_eq!(layout.bytes(), 48110 * unit);
        // An entry of a volume of one block has one payload block: 4 for the log, and 2 * 4 + 4 + 1 for the staged suffix and the chunk.
        let small = MemberLayout::new(1, 1, 4, step).unwrap();
        assert_eq!(bytes(&small, Part::Payload), 4 * unit);
        assert_eq!(bytes(&small, Part::Scratch), 13 * unit);
    }
    // A full four-level map has 270,549,121 pages. Each of four suffix entries can change two paths with one common root: nine pages, not five.
    let large = MemberLayout::new(54_760_833_024, 1, 4, Step::FourKiB).unwrap();
    assert_eq!(bytes(&large, Part::Map), 541_098_314 * 4096);
    // The four entries replace at most 4 * 32 = 128 blocks, once under the older root and once under the cut in progress: 54,760,833,024 + 2 * 128.
    assert_eq!(bytes(&large, Part::Data), 54_760_833_280 * 4096);
    // 1,697,694 pages of 32,256 bits leave 15,360 blocks for one more, and each of the 1,697,695 has four images.
    assert_eq!(bytes(&large, Part::Owed), 6_790_780 * 4096);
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

/// A leaf gives the place of a block 36 bits, in units of 4 KiB whatever the step, and the places are those of the log's payload and of the data. So the data ends at 2^48 at most, which is 2^35 steps of 8 KiB.
#[test]
fn a_booking_keeps_its_data_where_a_leaf_can_name_it() {
    // The map of 34,019,369,814 blocks has 166,761,617 leaves below 1,302,826 + 10,179 + 80 + 1 directories: 2 * (168,074,703 + 36) steps. The data takes 256 steps more than the blocks. Ahead of it stand also 8 steps for the supers, the hard pages and the roots, 4 of results, 4 * 1,054,668 of owed blocks, 8 of records and 128 of payload.
    let most = 34_019_369_814;
    let layout = MemberLayout::new(most, 1, 4, Step::EightKiB).unwrap();
    assert_eq!(layout.extent(Part::Data).end, 1 << 48);
    for blocks in [most + 1, 54_760_833_024] {
        assert_eq!(
            MemberLayout::new(blocks, 1, 4, Step::EightKiB).unwrap_err(),
            LayoutError::Extent
        );
    }
}
