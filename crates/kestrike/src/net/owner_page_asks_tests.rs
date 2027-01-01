//! The owner's write path places a key once. The hold of an INVALIDATE places its entry, the held entry carries
//! its page to the page write, and the start of the write routes each entry by the page it carries. For a fresh
//! local key that placement is the hold's one ask of a key's page, and the case arranges nine such keys: pages
//! that are not saturated, nothing above an interval for the removal to spare, and no acknowledged entry for a
//! repeat to probe. A lookup while a page of the shard is saturated, the removal's question for a resident or a
//! fill above the interval, and the probe for a repeat each ask the key's page besides.

use std::num::NonZeroU16;

use super::coverage_room_tests::{fenced, seeded};
use super::owner_tests::key;
use super::put_tests::{scene, versions};
use crate::storage::WorkBudget;
use crate::storage::page_coverage::{page_asks, page_len};

/// Nine local INVALIDATEs of nine fresh keys over a shard of two unsaturated pages, with no resident, no fill
/// and no acknowledged entry of any of them: the nine holds ask nine pages, and the page write that carries the
/// first held page's entries asks none. A hold that handed its entry to the coverage without its page asks two
/// pages a hold. A write that asks each carried entry's page asks as many pages as it carries entries, and one
/// that asks the first page before the loop and every page inside it asks one more.
#[test]
fn a_hold_asks_its_key_s_page_once_and_the_start_of_the_page_write_asks_none() {
    scene(&[], |mut scene| {
        let pages = NonZeroU16::new(2).unwrap();
        let (store, record) = seeded(&scene, pages, page_len(64) as u32);
        let _client = fenced(&mut scene, &store, &record);
        let asked = page_asks();
        for name in 1..=9 {
            let mut budget = WorkBudget::new(1 << 12);
            let held =
                (scene.owner).invalidate_interval(&key(name), versions(3, 5), 4, &mut budget);
            assert!(matches!(held, Ok(Some(_))), "key {name}");
        }
        assert_eq!(page_asks() - asked, 9, "each hold asks one page");
        let request = scene.owner.cover_begin(None, 0).unwrap();
        let request = request.expect("every page is fenced and an entry is held");
        assert_eq!(
            page_asks() - asked,
            9,
            "the start of the write of page {} asks no page",
            request.page()
        );
    });
}
