//! The chain scan copies the identities of every occupied pair whose tag equals `tag`
//! along the chain from base bucket `start`, following at most `depth` links. A pending pair is not
//! occupied, so the scan never copies one, whatever tag its word carries.
//!
//! The first test links one overflow bucket behind a base bucket, publishes an occupied pair of tag T in
//! the base bucket and reserves a pending pair of the same tag T in the overflow bucket. A pending
//! lane holds every filter bit set, so T's low three bits are all set: that is the tag for which a scan
//! that chose lanes by their filter bits alone would load the pending pair's word and find its tag
//! equal. The scan over the chain must visit both buckets, compare one occupied pair and copy exactly
//! the occupied pair's identity. After `activate_pair` the same scan copies both identities, which
//! shows the pending pair was the one withheld; after `cancel_pair` on a second chain it copies the
//! occupied pair alone. The pending pair is reserved at the first, a middle and the last pair of the
//! overflow bucket.
//!
//! The second test's tags have their low three bits clear, the filter bits of a free lane. After
//! `cancel_pair` the pair's lane is free and its word still carries the cancelled tag, so the lane's
//! occupancy bit keeps the pair out of the copy. A pair of `Bucket::empty` holds the zero word, whose
//! tag matches a lookup of tag zero, so the occupancy bit keeps each unwritten pair out of that copy.
//!
//! The control test runs the same steps with tags whose low three bits are neither all set nor all
//! clear, where the filter bits of a pending lane and of a free lane both differ from the tag's.

use super::bucket::{Bucket, Identity, OverflowLink, PAIRS};
use super::scan::{Corrupt, ScanWork, scan_chain};
use crate::storage::{AllocationId, SlotIndex};

#[unit_fixture]
/// The occupied pair's allocation, in the base bucket.
fn visible() -> AllocationId {
    AllocationId::new(SlotIndex(4), 2)
}

#[unit_fixture]
/// The pending pair's allocation, in the overflow bucket.
fn pending() -> AllocationId {
    AllocationId::new(SlotIndex(8), 5)
}

/// One scan of the chain for `tag`: the result, the identities copied and the work counted.
type Scan = (Result<usize, Corrupt>, Vec<Identity>, ScanWork);

#[unit_fixture]
/// Scans the chain of `buckets`, one base bucket and the overflow bucket behind it, for `tag`.
fn scan(buckets: &[Bucket; 2], tag: u16) -> Scan {
    let mut scratch = [Identity::unpack(0); 2 * PAIRS];
    let mut work = ScanWork::default();
    let copied = scan_chain(buckets, 1, 0, 1, tag, &mut scratch, &mut work);
    let identities = scratch[..copied.unwrap_or(0)].to_vec();
    (copied, identities, work)
}

/// What one chain showed, in plain values.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// Whether the pending pair was reserved.
    reserved: bool,
    /// The scan while the pair is pending.
    while_pending: Scan,
    /// The tag `activate_pair` returned, or whether `cancel_pair` freed the pair.
    ended: Ending,
    /// The scan after the pair was activated or cancelled.
    afterwards: Scan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    Activated(Option<u16>),
    Cancelled(bool),
}

#[unit_fixture]
/// Builds the chain with an occupied pair of `tag` in the base bucket and a pending pair of `tag` at
/// `pair` of the overflow bucket, scans it, ends the reservation by activating or cancelling it, and
/// scans again.
fn chain(tag: u16, pair: usize, activate: bool) -> Seen {
    let buckets = [Bucket::empty(), Bucket::empty()];
    buckets[0].publish_pair(0, 0, tag, visible());
    buckets[0].link(OverflowLink::encode(0).expect("the first overflow bucket has a link"));
    let reserved = buckets[1].reserve_pair(pair, tag, pending());
    let while_pending = scan(&buckets, tag);
    let ended = if activate {
        Ending::Activated(buckets[1].activate_pair(pair))
    } else {
        Ending::Cancelled(buckets[1].cancel_pair(pair))
    };
    let afterwards = scan(&buckets, tag);
    Seen {
        reserved,
        while_pending,
        ended,
        afterwards,
    }
}

#[unit_fixture]
/// What the property requires of `chain(tag, _, activate)`: while the pair is pending the scan visits
/// both buckets, compares the one occupied pair and copies its identity alone; once the pair is
/// activated it compares two occupied pairs and copies both, in chain order; once it is cancelled it
/// copies the occupied pair alone again.
fn required(tag: u16, activate: bool) -> Seen {
    let occupied = Identity::new(tag, visible());
    let alone = (
        Ok(1),
        vec![occupied],
        ScanWork {
            visits: 2,
            comparisons: 1,
        },
    );
    let both = (
        Ok(2),
        vec![occupied, Identity::new(tag, pending())],
        ScanWork {
            visits: 2,
            comparisons: 2,
        },
    );
    Seen {
        reserved: true,
        while_pending: alone.clone(),
        ended: if activate {
            Ending::Activated(Some(tag))
        } else {
            Ending::Cancelled(true)
        },
        afterwards: if activate { both } else { alone },
    }
}

#[unit_fixture]
/// The chains that differ from what the property requires, over `tags`, the three pair positions and
/// both endings, one line each.
fn differing(tags: &[u16]) -> Vec<String> {
    let mut differing = Vec::new();
    for &tag in tags {
        for pair in [0, 3, PAIRS - 1] {
            for activate in [true, false] {
                let (seen, required) = (chain(tag, pair, activate), required(tag, activate));
                if seen != required {
                    differing.push(format!(
                        "tag {tag:#06x}, pending pair {pair}, activate {activate}: saw {seen:?}, required {required:?}"
                    ));
                }
            }
        }
    }
    differing
}

/// A pending pair of the key's tag in a linked overflow bucket is never copied, for tags whose low
/// three bits are all set, as a pending lane's filter bits are. The scan reaches the overflow bucket
/// (two visits), and the same scan copies the pair once it is activated.
#[test]
fn a_pending_pair_of_the_keys_tag_in_a_linked_overflow_bucket_is_not_copied() {
    let tags = [0x0007, 0x001F, 0x0AB7, 0xFFFF];
    assert!(
        tags.iter().all(|tag| tag & 0b111 == 0b111),
        "premise: each tag's filter bits equal a pending lane's"
    );
    assert_eq!(
        differing(&tags),
        Vec::<String>::new(),
        "the chain scan copies occupied pairs only"
    );
}

/// Cancellation keeps the reserved word. For a tag whose low three bits equal a free lane's filter
/// bits, only the lane's clear occupancy bit keeps the cancelled pair out of the copy.
#[test]
fn a_cancelled_pair_whose_free_lane_carries_the_tags_filter_bits_is_not_copied() {
    let tags = [0x0000, 0x0008, 0x0AB0, 0xFFF8];
    assert!(
        tags.iter().all(|tag| tag & 0b111 == 0b000),
        "premise: each tag's filter bits equal a free lane's"
    );
    assert_eq!(
        differing(&tags),
        Vec::<String>::new(),
        "the chain scan copies occupied pairs only"
    );
}

/// The control: the same chains with tags whose low three bits are neither all set nor all clear. The
/// pending lane's filter bits differ from the tag's, and so do a free lane's, so no selection by filter
/// bits reaches the pair while it is pending or after it is cancelled.
#[test]
fn a_pending_pair_whose_lane_differs_from_the_tags_filter_bits_is_not_copied() {
    let tags = [0x0001, 0x0013, 0x0AB5, 0xFFFE];
    assert!(
        tags.iter()
            .all(|tag| ![0b000, 0b111].contains(&(tag & 0b111))),
        "premise: each tag's filter bits differ from a pending lane's and from a free lane's"
    );
    assert_eq!(
        differing(&tags),
        Vec::<String>::new(),
        "the chain scan copies occupied pairs only"
    );
}
