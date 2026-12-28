//! `Gets::entry` returns the filed entry when the endpoint, slot, and generation match.

use super::gets::Gets;
use crate::net::requests::RequestId;

fn request(slot: u16, generation: u64) -> RequestId {
    RequestId::from_wire(u64::from(slot) << 48 | generation)
}

/// After slot reuse, `Gets::entry` returns `None` for the old generation, and `Gets::clear` preserves the new entry when the request ID names the old generation.
#[test]
fn a_request_slot_used_again_reads_its_entry_for_the_new_request_alone() {
    let mut gets = Gets::new(2, 4);
    let (old, new) = (request(3, 7), request(3, 8));
    gets.file(0, old, 5);
    assert_eq!(
        (gets.entry(0, old), gets.entry(0, new), gets.entry(1, old)),
        (Some(5), None, None)
    );
    gets.clear(0, old);
    assert_eq!((gets.entry(0, old), gets.len()), (None, 0));
    gets.file(0, new, 9);
    assert_eq!((gets.entry(0, new), gets.entry(0, old)), (Some(9), None));
    gets.clear(0, old);
    assert_eq!((gets.entry(0, new), gets.len()), (Some(9), 1));
}

/// `Gets::entry` returns `None` when the requested slot is empty at the queried endpoint or the slot index is at least the slot count.
#[test]
fn each_endpoint_reads_its_own_places() {
    let mut gets = Gets::new(2, 4);
    gets.file(0, request(3, 1), 10);
    gets.file(1, request(0, 1), 11);
    gets.file(1, request(3, 2), 12);
    assert_eq!(
        [
            gets.entry(0, request(3, 1)),
            gets.entry(1, request(0, 1)),
            gets.entry(1, request(3, 2)),
        ],
        [Some(10), Some(11), Some(12)]
    );
    assert_eq!(
        [
            gets.entry(0, request(0, 1)),
            gets.entry(0, request(4, 1)),
            gets.entry(1, request(4, 1)),
        ],
        [None; 3]
    );
    assert_eq!(gets.len(), 3);
}
