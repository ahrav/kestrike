//! Leaf images and paths are checked independently of the head that selects them.

use super::tree::Tree;
use super::{Error, Mapping, Op, Page, PageChange, PageId, Pages, Place, Refused, Stored};
use crate::block_volume::format::close;
use crate::storage::Crc32c;

#[derive(Default)]
struct Kept {
    images: Vec<Page>,
    reads: usize,
}

impl Pages for Kept {
    type Fault = PageId;

    fn write_page(&mut self, page: &Page) -> Result<PageId, PageId> {
        self.images.push(*page);
        Ok(PageId::new(self.images.len() as u64).unwrap())
    }

    fn read_page(&mut self, id: PageId, page: &mut Page) -> Result<(), PageId> {
        self.reads += 1;
        *page = *self.images.get(id.get() as usize - 1).ok_or(id)?;
        Ok(())
    }
}

pub(super) fn entry(view: u64, marks: u64) -> Mapping {
    Mapping {
        stored: Stored {
            place: Place(114_688 | marks),
            word: 0x8f04_c11c,
        },
        birth: Op(2),
        view,
    }
}

const LEAVES: [(&Page, u64, u64); 4] = [
    (include_bytes!("fixtures/leaf.img"), 0, 0),
    (include_bytes!("fixtures/leaf-marked.img"), 0, 1 << 63),
    (include_bytes!("fixtures/leaf-view.img"), 5, 0),
    (include_bytes!("fixtures/leaf-view-high.img"), 67_108_869, 0),
];

#[test]
fn complete_leaf_images_keep_the_place_marks_and_all_view_bits() {
    let tree = Tree::new(3).unwrap();
    for (image, view, marks) in LEAVES {
        let value = Some(entry(view, marks));
        let mut pages = Kept {
            images: vec![*image],
            reads: 0,
        };
        let mut read = [value; 3];
        tree.read(&mut pages, PageId::new(1), 0, &mut read).unwrap();
        assert_eq!(
            read,
            [value, None, None],
            "the fixture's marks and view belong to its mapped block"
        );
        let (root, changes) = tree.replace(&mut pages, None, 0, &[value]).unwrap();
        assert_eq!(root, PageId::new(2));
        assert_eq!(
            changes.as_slice(),
            &[PageChange {
                old: None,
                new: root
            }]
        );
        assert_eq!(pages.images[1], *image);
    }
}

#[test]
fn a_nonzero_entry_with_no_birth_is_damage_not_a_hole() {
    let mut page = *LEAVES[3].0;
    page[24] = 0;
    close(Crc32c::detect(), &mut page);
    let mut pages = Kept {
        images: vec![page],
        reads: 0,
    };
    assert_eq!(
        Tree::new(3)
            .unwrap()
            .read(&mut pages, PageId::new(1), 0, &mut [None]),
        Err(Error::Corrupt)
    );
}

#[test]
fn a_replaced_path_inherits_its_sibling_and_checks_each_middle_page() {
    let tree = Tree::new(26_128).unwrap();
    let mut pages = Kept::default();
    let values = [Some(entry(5, 1 << 62)); 32];
    let (root, added) = tree.replace(&mut pages, None, 26_096, &values).unwrap();
    assert_eq!(root, PageId::new(5));
    let children_first: [PageChange; 5] = std::array::from_fn(|i| PageChange {
        old: None,
        new: PageId::new(i as u64 + 1),
    });
    assert_eq!(added.as_slice(), &children_first);
    let newer = Some(entry(6, 1 << 63));
    let (next, changed) = tree.replace(&mut pages, root, 26_112, &[newer]).unwrap();
    assert_eq!(
        changed.as_slice(),
        &[(3, 6), (4, 7), (5, 8)].map(|(old, new)| PageChange {
            old: PageId::new(old),
            new: PageId::new(new)
        })
    );
    // The span touches two leaves and changes the left one alone.
    let (left, _) = tree
        .replace(&mut pages, root, 26_111, &[None, values[0]])
        .unwrap();
    for (top, want) in [
        (root, [values[0]; 2]),
        (next, [values[0], newer]),
        (left, [None, values[0]]),
    ] {
        let mut pair = [None; 2];
        tree.read(&mut pages, top, 26_111, &mut pair).unwrap();
        assert_eq!(pair, want);
    }
    // Pages one and two are the left leaf and its directory, needed by both roots, and page eight is the newer root. A seal alone cannot distinguish the wrong kind or first block, or a byte behind the directory's 128 children, which end at 12 + 128 * 8 = 1,036.
    let fields = [(0, true), (4, true), (4095, false)];
    let behind = [(1036, true), (4091, true)];
    for (page, wrong) in [
        (0, &fields[..]),
        (1, &fields[..]),
        (1, &behind[..]),
        (7, &fields[..]),
    ] {
        let saved = pages.images[page];
        for &(at, reseal) in wrong {
            pages.images[page][at] ^= 1;
            if reseal {
                close(Crc32c::detect(), &mut pages.images[page]);
            }
            assert_eq!(
                tree.read(&mut pages, next, 26_111, &mut [None]),
                Err(Error::Corrupt),
                "wrong byte {at} of page {page}"
            );
            assert_eq!(
                tree.replace(&mut pages, next, 26_111, &[newer]),
                Err(Error::Corrupt),
                "a replacement through byte {at} of page {page}"
            );
            let sibling = tree.read(&mut pages, next, 26_112, &mut [None]);
            assert_eq!(sibling.is_ok(), page != 7, "the sibling's path");
            pages.images[page] = saved;
        }
    }
}

#[test]
fn a_range_crossing_two_leaves_reads_their_shared_directories_once() {
    const TOP: u64 = 204 * 128 * 128 * 128;
    let tree = Tree::new(TOP + 1).unwrap();
    let values = [Some(entry(5, 0)), Some(entry(6, 1 << 62))];
    // Each path has five pages. The paths share four, three, two or one of them.
    for (boundary, reads) in [(204, 6), (204 * 128, 7), (204 * 128 * 128, 8), (TOP, 9)] {
        let mut pages = Kept::default();
        let (root, _) = tree
            .replace(&mut pages, None, boundary - 1, &values)
            .unwrap();
        let mut out = [None; 2];
        pages.reads = 0;
        tree.read(&mut pages, root, boundary - 1, &mut out).unwrap();
        assert_eq!(out, values);
        assert_eq!(pages.reads, reads, "boundary at block {boundary}");
    }
}

/// A page holds nothing behind the booking, at each level. A block that is mapped alone has its leaf in page one and the directories above it in the next pages, up to the root.
#[test]
fn a_directory_with_a_child_behind_the_booking_is_damage_at_each_level() {
    // Four directory levels: the last block is alone below its leaf and three directories, and the directories above block 0 are full but for the root.
    const WIDE: u64 = 204 * 128 * 128 * 128 + 1;
    // The last child word that the booking has on a page: 12 for the first child, 20 for the second and 1,028 for the last of 128.
    for (blocks, block, page, last) in [
        (205, 204, 2, 20),
        (408, 0, 2, 20),
        (26_112, 0, 2, 1_028),
        (WIDE, WIDE - 1, 2, 12),
        (WIDE, WIDE - 1, 3, 12),
        (WIDE, WIDE - 1, 4, 12),
        (WIDE, WIDE - 1, 5, 20),
        (WIDE, 0, 2, 1_028),
        (WIDE, 0, 3, 1_028),
        (WIDE, 0, 4, 1_028),
    ] {
        for (at, want) in [(last, Ok(())), (last + 8, Err(Error::Corrupt))] {
            let tree = Tree::new(blocks).unwrap();
            let mut pages = Kept::default();
            let value = Some(entry(5, 0));
            let (root, _) = tree.replace(&mut pages, None, block, &[value]).unwrap();
            let written = pages.images.len();
            let image = &mut pages.images[page - 1];
            if image[at] == 0 {
                image[at] = 1;
                close(Crc32c::detect(), image);
            }
            let context = format!("byte {at} of page {page} above block {block} of {blocks}");
            assert_eq!(
                tree.replace(&mut pages, root, block, &[None]).map(|_| ()),
                want,
                "a replacement: {context}"
            );
            assert_eq!(
                tree.read(&mut pages, root, block, &mut [None]),
                want,
                "a read: {context}"
            );
            if want.is_err() {
                assert_eq!(pages.images.len(), written, "no page is written: {context}");
            }
        }
    }
}

/// A replacement gives the rest of its leaf a new seal, so it takes no leaf that keeps an entry without a birth or one behind the booking. A read answers for the entries that it returns.
#[test]
fn a_replacement_keeps_no_entry_without_a_birth_and_none_behind_the_booking() {
    let value = Some(entry(5, 0));
    // The second leaf begins at block 204. It ends with the booking of 408 blocks, and that of 205 has its first entry alone.
    for (blocks, slot, born, block, want) in [
        (205, 1, true, 204, Err(Error::Corrupt)),
        (205, 203, true, 204, Err(Error::Corrupt)),
        (408, 203, true, 204, Ok(())),
        (408, 203, false, 204, Err(Error::Corrupt)),
        (408, 203, false, 407, Ok(())),
    ] {
        let tree = Tree::new(blocks).unwrap();
        let mut pages = Kept::default();
        let (root, _) = tree.replace(&mut pages, None, 204, &[value]).unwrap();
        let leaf = &mut pages.images[0];
        let at = 12 + 20 * slot;
        leaf.copy_within(12..32, at);
        if !born {
            leaf[at + 12..at + 20].fill(0);
        }
        close(Crc32c::detect(), leaf);
        let context = format!("block {block} of {blocks} beside entry {slot}, born: {born}");
        let mut first = [None];
        assert_eq!(tree.read(&mut pages, root, 204, &mut first), Ok(()));
        assert_eq!(first, [value]);
        assert_eq!(
            tree.replace(&mut pages, root, block, &[None]).map(|_| ()),
            want,
            "{context}"
        );
        let written = if want.is_ok() { 4 } else { 2 };
        assert_eq!(pages.images.len(), written, "{context}");
    }
}

/// 205 blocks have two leaves below one directory, and block 204 is alone in the second one.
#[test]
fn a_page_that_loses_its_last_entry_leaves_the_path_and_an_absent_leaf_reads_as_holes() {
    let tree = Tree::new(205).unwrap();
    let mut pages = Kept::default();
    let value = Some(entry(5, 0));
    let (root, _) = tree.replace(&mut pages, None, 204, &[value]).unwrap();
    assert_eq!(root, PageId::new(2));
    let (emptied, lost) = tree.replace(&mut pages, root, 204, &[None]).unwrap();
    assert_eq!(emptied, None);
    let leaf_first = [1, 2].map(|old| PageChange {
        old: PageId::new(old),
        new: None,
    });
    assert_eq!(lost.as_slice(), &leaf_first);
    assert_eq!(pages.images.len(), 2, "an emptied page is not written");
    // The buffer holds an entry ahead of each read, which a hole has to take away.
    for (top, want) in [(root, [None, value]), (emptied, [None; 2])] {
        let mut pair = [value; 2];
        tree.read(&mut pages, top, 203, &mut pair).unwrap();
        assert_eq!(pair, want);
    }
}

#[test]
fn an_unrepresentable_entry_writes_neither_leaf_of_the_span() {
    let tree = Tree::new(409).unwrap();
    let mut pages = Kept::default();
    let good = entry((1 << 36) - 1, 3 << 62);
    for bad in [
        Mapping {
            birth: Op(0),
            ..good
        },
        Mapping {
            birth: Op(1 << 54),
            ..good
        },
        entry(1 << 36, 0),
        Mapping {
            stored: Stored {
                place: Place(512),
                ..good.stored
            },
            ..good
        },
        Mapping {
            stored: Stored {
                place: Place(1 << 48),
                ..good.stored
            },
            ..good
        },
    ] {
        assert_eq!(
            tree.replace(&mut pages, None, 203, &[Some(good), Some(bad)]),
            Err(Error::Refused(Refused::Entry))
        );
    }
    // The second span ends with the booking, so its length alone refuses it.
    for (first, n) in [(0, 0), (204, 205), (409, 1), (u64::MAX, 2)] {
        let mut rows = vec![Some(good); n];
        assert_eq!(
            tree.replace(&mut pages, None, first, &rows),
            Err(Error::Refused(Refused::Span))
        );
        assert_eq!(
            tree.read(&mut pages, None, first, &mut rows),
            Err(Error::Refused(Refused::Span))
        );
    }
    assert!(pages.images.is_empty());
    let edge = Mapping {
        birth: Op((1 << 54) - 1),
        stored: Stored {
            place: Place((3 << 62) | ((1 << 48) - 4096)),
            ..good.stored
        },
        ..good
    };
    let (root, _) = tree.replace(&mut pages, None, 408, &[Some(edge)]).unwrap();
    let mut read = [None];
    tree.read(&mut pages, root, 408, &mut read).unwrap();
    assert_eq!(read, [Some(edge)]);
}
