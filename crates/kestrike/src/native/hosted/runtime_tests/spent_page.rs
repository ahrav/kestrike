use std::sync::Arc;

use super::{Custody, FAR_US, Gate, done, fetched, link_up, put};
use crate::native::hosted::handle::Handle;
use crate::net::driver::Outcome;

const PAGE_BYTES: usize = 20_467;
const FIXED_BYTES: usize = 19;
const ENTRY_BYTES: usize = 48;
const ROOM: usize = (PAGE_BYTES - FIXED_BYTES) / ENTRY_BYTES;
const _: () = assert!(ROOM == 426);

const ODD_REFERENCE_WORDS: [u64; 16] = [
    0xe21f_0ab1_8e0c_3fdf,
    0x1b19_f53b_4f14_afed,
    0xe323_cf58_fb74_c9ef,
    0xe656_8a1b_acd5_1d15,
    0x802a_05b8_5fec_40f6,
    0x7041_1204_b516_966a,
    0x9193_a9b8_c40c_b875,
    0xb88e_5ce3_254c_be99,
    0x74de_64b1_b23d_020c,
    0xb735_e8fb_0c61_0248,
    0x13f1_9037_8fb9_3fc3,
    0xe806_6ed3_5a04_176a,
    0x6751_fdc0_0545_e6ae,
    0xc4f7_425c_d1b2_11e6,
    0x2bce_1636_3eaf_321e,
    0x485a_c56a_7a03_93c9,
];

fn keys_of(page: u64) -> impl Iterator<Item = [u8; 32]> {
    let last = (0..1_024_u16).filter(move |&last| {
        ODD_REFERENCE_WORDS[usize::from(last / 64)] >> (last % 64) & 1 == page
    });
    last.map(|last| {
        let mut key = [0; 32];
        key[..8].copy_from_slice(b"tenant-a");
        key[30..].copy_from_slice(&last.to_be_bytes());
        key
    })
}

fn purge(handle: &Handle, key: [u8; 32]) {
    let submitted = handle.invalidate(key, 0, 1, 0, handle.now_us() + FAR_US);
    let ticket = submitted.expect("the table takes the invalidate").ticket;
    assert_eq!(done(handle.wait(ticket)).outcome(), Outcome::Acknowledged);
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_427th_purged_key_of_a_page_of_426_entries_ends_later_puts_of_its_keys_failed_with_status_27()
{
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    let mut keys = keys_of(1);
    let kept = keys.next().expect("a key of page 1");
    let past_room = keys.next().expect("a second key of page 1");
    let filling: Vec<_> = keys.take(ROOM).collect();
    assert_eq!(filling.len(), ROOM);

    filling.into_iter().for_each(|key| purge(&handle, key));
    let full = put(&handle, kept, 1, b"a full page", 0);
    assert_eq!((full.outcome(), full.status()), (Outcome::Published, None));
    drop(full);

    purge(&handle, past_room);
    for version in [0, 9] {
        let ended = put(&handle, kept, version, b"a spent page", 0);
        assert_eq!(
            (ended.outcome(), ended.status(), ended.endpoint()),
            (Outcome::Failed, Some(27), Some(0)),
            "version {version}"
        );
    }

    let other = keys_of(0).next().expect("a key of page 0");
    let published = put(&handle, other, 1, b"the other page", 0);
    assert_eq!(published.outcome(), Outcome::Published);
    drop(published);
    let read = fetched(&handle, other);
    assert_eq!(
        (read.outcome(), read.bytes()),
        (Outcome::Complete, &b"the other page"[..])
    );
    drop(read);
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}
