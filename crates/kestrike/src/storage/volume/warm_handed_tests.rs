//! A warm load keeps the members of its saturated coverage pages where its own entries add up to the digest that the
//! tenure before handed over, and leaves every one of them out for any other digest.

use super::super::super::super::CacheVersion;
use super::super::super::super::cache::coverage::{
    Coverage, Interval, Limits, decode_entries, merged, page_len, page_of,
};
use super::super::super::super::cache::handed::Saturated;
use super::super::super::super::recovery::delta::{Identity, identity_of};
use super::*;
use crate::failover::records::Handed;

/// The keys these loads hold: two on the page of key 1 and one on the page of key 2, as [`ONE`] and [`TWO`] name them.
const KEYS: [u8; 3] = [1, 2, 5];

/// A page of [`PAGES`] that two invalidations of keys no load here holds saturated under a cap of one entry.
fn full(page: u16) -> CoveragePage {
    let limits = Limits {
        intervals: 4,
        page_bytes: page_len(1),
    };
    let zero = Interval::new(CacheVersion(0), CacheVersion(0)).unwrap();
    let others = (100..=u8::MAX).filter(|&n| page_of(&key(n), PAGES) == page);
    let page = (others.take(2)).fold(CoveragePage::default(), |value, n| {
        merged(&value, (key(n), zero), limits).unwrap()
    });
    assert!(page.saturated && page.entries.is_empty(), "premise");
    page
}

/// The coverage in which the page of key 1 is saturated where `one` holds, and that of key 2 where `two` does.
fn filled(one: bool, two: bool) -> [CoveragePage; 4] {
    let value = |fills: bool, page| match fills {
        true => full(page),
        false => CoveragePage::default(),
    };
    paged(value(two, TWO.0), value(one, ONE.0))
}

fn digest(pages: &[CoveragePage; 4], members: impl IntoIterator<Item = Identity>) -> Handed {
    let saturated = Saturated::of(pages.iter().map(|page| page.saturated));
    let saturated = saturated.expect("a digest is over one saturated page or more");
    let sum = (members.into_iter()).fold(0, |sum: u128, member| {
        sum.wrapping_add(saturated.term(&member))
    });
    saturated.handed(sum)
}

/// The media of a writer's three objects and what a capture pass read of them, key by key.
struct Left(Media, Vec<CaptureEntry>);

impl Left {
    fn new() -> Self {
        let keyed = KEYS.map(|n| (n, 40));
        let (media, mut entries, _) = written_keyed(narrow, &keyed);
        entries.sort_by_key(|entry| entry.key);
        let on = KEYS.map(|n| page_of(&key(n), PAGES));
        assert_eq!(on, [ONE.0, TWO.0, ONE.0], "premise: the pages of the keys");
        Self(media, entries)
    }

    fn members(&self) -> Vec<Identity> {
        self.1.iter().map(identity_of).collect()
    }

    /// Loads `entries` on a relaunch of `make` under the coverage of `pages` with `handed` at hand: the installed and
    /// omitted entries as the recovery report counts them, and the keys of [`KEYS`] that are served their bytes. Each
    /// other key reads missing.
    fn loaded(
        &self,
        make: fn() -> Storage<TestPlatform>,
        pages: &[CoveragePage; 4],
        handed: Option<Handed>,
    ) -> ((u64, u64), Vec<u8>) {
        let coverage = std::sync::Arc::new(Coverage::of_pages(PAGES, pages));
        relaunch_under(
            make,
            &self.0,
            coverage,
            whole(&self.1),
            |storage, volume, control| {
                volume.assume_handed(handed);
                settle(volume, control);
                assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
                let report = volume.recovery_report().warm;
                live(storage, volume);
                let mut reader = storage.register().unwrap();
                let served = KEYS.into_iter().filter(|&n| {
                    let read = read_or_miss(&mut reader, volume, control, &key(n));
                    let exact = payload(&key(n), &[n; 40]);
                    assert!(
                        read.iter().all(|read| *read == exact),
                        "the bytes of key {n}"
                    );
                    read.is_some()
                });
                let served = served.collect();
                ((report.installed, report.omitted), served)
            },
        )
    }
}

#[test]
fn a_load_that_adds_up_to_the_handed_digest_serves_every_member_of_its_saturated_pages() {
    let left = Left::new();
    for (one, two) in [(true, false), (false, true), (true, true)] {
        let pages = filled(one, two);
        let handed = digest(&pages, left.members());
        for (routing, make) in ROUTED.into_iter().enumerate() {
            let loaded = left.loaded(make, &pages, Some(handed));
            assert_eq!(loaded, ((3, 0), KEYS.to_vec()), "{one} {two} {routing}");
        }
    }
}

/// SAME-SET from the load's side. The outgoing owner's members differ from the load's entries in one member or in one
/// field of one, or its saturated pages differ in one; a load with no digest is the reference.
#[test]
fn a_load_that_adds_up_to_another_digest_leaves_every_member_of_its_saturated_pages_out() {
    let left = Left::new();
    let [one, two, five] = left.members()[..] else {
        panic!("premise: three members");
    };
    let changed = |change: fn(&mut Identity)| {
        let mut five = five;
        change(&mut five);
        vec![one, two, five]
    };
    let (pages, both) = (filled(true, false), filled(true, true));
    let out = ((1, 2), vec![2]);
    assert_eq!(left.loaded(narrow, &pages, None), out, "no digest");
    let cases = [
        ("key 1 was invalidated", &pages, vec![two, five]),
        ("no member was left", &pages, vec![two]),
        (
            "a member that the load lacks",
            &pages,
            vec![one, two, five, Identity { key: key(9), ..one }],
        ),
        ("another version", &pages, changed(|five| five.version += 1)),
        (
            "another incarnation",
            &pages,
            changed(|five| five.allocation += 1),
        ),
        (
            "another slot",
            &pages,
            changed(|five| five.allocation += 1 << 32),
        ),
        ("another session", &pages, changed(|five| five.session += 2)),
        ("another saturated page", &both, vec![one, two, five]),
    ];
    for (what, over, members) in cases {
        let handed = Some(digest(over, members));
        assert_eq!(left.loaded(narrow, &pages, handed), out, "{what}");
    }
    let handed = Some(digest(&pages, [one, two, five]));
    assert_eq!(left.loaded(narrow, &both, handed), ((0, 3), vec![]));
}

/// Control: the comparison alone keeps an invalidated member out where the replay holds no record of its removal. The
/// outgoing owner removed key 1 for an INVALIDATE and handed over the digest of what it still held, and the load reads
/// key 1 from the checkpoint. A load that takes the digest as met serves it.
#[test]
fn a_load_that_takes_every_digest_as_met_serves_a_member_that_the_outgoing_owner_removed() {
    let left = Left::new();
    let pages = filled(true, false);
    let handed = Some(digest(&pages, left.members().into_iter().skip(1)));
    super::super::HANDED_UNCOMPARED.with(|plant| plant.set(true));
    let planted = left.loaded(narrow, &pages, handed);
    super::super::HANDED_UNCOMPARED.with(|plant| plant.set(false));
    assert_eq!(planted, ((3, 0), KEYS.to_vec()));
    assert_eq!(left.loaded(narrow, &pages, handed), ((1, 2), vec![2]));
}

/// The digest says nothing of a page that keeps its intervals: an entry that such a page covers stays out.
#[test]
fn a_met_digest_leaves_the_entries_of_every_other_page_to_the_coverage() {
    let left = Left::new();
    let limits = Limits {
        intervals: 4,
        page_bytes: page_len(4),
    };
    let zero = Interval::new(CacheVersion(0), CacheVersion(0)).unwrap();
    let covering = merged(&CoveragePage::default(), (key(2), zero), limits).unwrap();
    assert_eq!(
        decode_entries(&covering.entries),
        Some(vec![(key(2), zero)])
    );
    let pages = paged(covering, full(ONE.0));
    let handed = Some(digest(&pages, left.members()));
    assert_eq!(left.loaded(narrow, &pages, handed), ((2, 1), vec![1, 5]));
}

/// A digest with no saturated page in the load's coverage changes nothing: the load keeps every entry.
#[test]
fn a_digest_beside_no_saturated_page_is_not_read() {
    let left = Left::new();
    let handed = Some(Handed::new([0xa5; 16]));
    let loaded = left.loaded(narrow, &filled(false, false), handed);
    assert_eq!(loaded, ((3, 0), KEYS.to_vec()));
}

/// The outgoing owner's walk counts a member past its deadline that it has not removed, as the load's tally does ahead
/// of any clock verdict; the load then leaves that entry out as expired and keeps the others.
#[test]
fn an_expired_entry_counts_toward_the_digest_and_is_left_out_as_expired() {
    let mut left = Left::new();
    let pages = filled(true, false);
    let handed = Some(digest(&pages, left.members()));
    let expired = &mut left.1[0];
    expired.deadline_ns = u64::from(expired.lifetime_ms) * 1_000_000 + 1;
    let coverage = std::sync::Arc::new(Coverage::of_pages(PAGES, &pages));
    relaunch_under(
        narrow,
        &left.0,
        coverage,
        whole(&left.1),
        |_, volume, control| {
            volume.assume_handed(handed);
            settle(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            let warm = volume.recovery_report().warm;
            assert_eq!((warm.installed, warm.omitted, warm.expired), (2, 0, 1));
        },
    );
}
