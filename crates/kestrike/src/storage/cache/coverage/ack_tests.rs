//! INVALIDATE acknowledgments over the simulated store: an acknowledgment follows its page write's acknowledged
//! success, INVALIDATEs on one page share one write, a resend after a timeout is acknowledged once its page covers
//! the interval, and every invalidation a crashed tenure could have acknowledged is in its successor's coverage.

use super::{
    Cover, Entry, Fencing, Interval, Progress, Withdraw, decode_entries, page_len, page_of,
};
use crate::failover::records::{CoveragePage, PageFormat, Record};
use crate::storage::store::sim::{Arm, MemLog, Shared};
use crate::storage::store::{Client, Key, Outcome, Refusal, Store, Write};
use crate::storage::store_tests::{client, page, record, seeded, shard};
use crate::storage::{CacheVersion, session_at};

#[test]
fn one_dense_page_reserves_only_its_observed_entries() {
    let store = seeded();
    let mut client = client(&store);
    let mut settings = record();
    settings.pages = std::num::NonZeroU16::new(64).unwrap();
    settings.page_cap = std::num::NonZeroU32::new(1 << 20).unwrap();
    let entries: Vec<_> = (0..64)
        .map(|nth| (super::key_on(0, settings.pages, nth), interval(5, 9)))
        .collect();
    let read = client.read::<CoveragePage>(Key::Page(shard(), 0)).unwrap();
    // The page stands under the count of the record that the fencing below is built from, which the store
    // double's own write plants: a client's replacement keeps the count of the page it replaces.
    let dense = CoveragePage {
        entries: super::encode_entries(&entries),
        format: PageFormat::Counted(settings.pages),
        ..read.value().clone()
    };
    let planted = Write::Exact {
        expect: read.version(),
        value: dense.encode(),
    };
    let planted = store.clone().write(&Key::Page(shard(), 0), &planted);
    assert!(matches!(planted, Outcome::Committed(_)), "{planted:?}");
    let mut fencing = Fencing::new(&settings, &session_at(3, 1), 4).unwrap();
    assert_eq!(fencing.fence(&mut client, 0), Ok(Progress::Done));
    assert_eq!(fencing.coverage.full, entries.len());
    assert!(fencing.coverage.slots.len() <= entries.len() * 2);
    assert_eq!(fencing.fenced, 1);
}

/// Key `n` of the cases: a key on page `n mod 2` of the seeded record's two pages, so keys 1 and 3 share a page
/// that key 2 does not lie on.
fn key(n: u64) -> [u8; 32] {
    super::key_on((n % 2) as u16, record().pages, (n / 2) as usize)
}

fn interval(low: u64, high: u64) -> Interval {
    Interval::new(CacheVersion(low), CacheVersion(high)).unwrap()
}

/// A fencing of tenure `tenure` whose every page is fenced over `store`.
fn fenced(store: &Shared, tenure: u32) -> (Fencing, Client<Shared, MemLog>) {
    let mut client = client(store);
    let mut fencing = Fencing::new(&record(), &session_at(3, tenure), 4).unwrap();
    for at in 0..record().pages.get() {
        assert!(
            (0..8).any(|_| fencing.fence(&mut client, at) == Ok(Progress::Done)),
            "page {} fences",
            at
        );
    }
    (fencing, client)
}

/// Two fencings that took equal inputs through equal steps print alike under `Debug`: when built, and once every
/// page is fenced and a coverage write committed. Their identities differ, and each coverage draws its own hash
/// keys, which place the covered key's mark.
#[test]
fn fencings_of_equal_inputs_and_steps_print_alike() {
    let built = || Fencing::new(&record(), &session_at(3, 0), 4).unwrap();
    let (one, other) = (built(), built());
    assert_ne!(one.id, other.id);
    assert_eq!(format!("{one:?}"), format!("{other:?}"));

    let covered = || {
        let (mut fencing, mut client) = fenced(&seeded(), 0);
        let entry = (key(1), interval(3, 5));
        assert_eq!(
            fencing.cover_page(&mut client, &[entry]),
            Ok(Progress::Done)
        );
        fencing
    };
    let (one, other) = (covered(), covered());
    assert_ne!(one.id, other.id);
    assert!(one.marks.iter().any(|marks| marks.len > 0));
    assert_eq!(format!("{one:?}"), format!("{other:?}"));
}

/// The writes the store has acknowledged on `entry`'s page.
fn replies(store: &Shared, entry: &Entry) -> usize {
    let at = page_of(&entry.0, record().pages);
    store
        .0
        .borrow()
        .replied
        .get(&Key::Page(shard(), at))
        .copied()
        .unwrap_or(0)
}

/// Whether the store's current value of `entry`'s page holds `entry` under `fence`.
fn committed(store: &Shared, entry: &Entry, fence: u64) -> bool {
    let value = page(store, page_of(&entry.0, record().pages));
    value.fence == fence
        && decode_entries(&value.entries).is_some_and(|entries| entries.contains(entry))
}

/// Runs one INVALIDATE under every store arm and checks the oracle: an acknowledgment needs an acknowledged reply
/// to the page write and the entry committed in the page under the tenure's fence. `ack_on_submit` acknowledges at
/// submission instead, the mutation the oracle catches.
fn acknowledgments(ack_on_submit: bool) -> Result<(), &'static str> {
    for arm in [
        Arm::Pass,
        Arm::Timeout { commit: true },
        Arm::Timeout { commit: false },
        Arm::Failure { commit: true },
        Arm::Failure { commit: false },
        Arm::Unavailable,
        Arm::Delay,
        Arm::Hold,
    ] {
        let store = seeded();
        let (mut fencing, mut client) = fenced(&store, 0);
        let own = session_at(3, 0).get();
        let entry = (key(1), interval(3, 5));
        let before = replies(&store, &entry);
        store.schedule(arm);
        let progress = fencing.cover_page(&mut client, &[entry]);
        let acknowledged = ack_on_submit || progress == Ok(Progress::Done);
        if acknowledged && (replies(&store, &entry) == before || !committed(&store, &entry, own)) {
            return Err("an INVALIDATE was acknowledged before its page write was");
        }
        if !acknowledged && !fencing.partial().covers(&entry.0, CacheVersion(4)) {
            return Err("an unacknowledged INVALIDATE left the coverage");
        }
    }
    Ok(())
}

/// No INVALIDATE is acknowledged before its page write is acknowledged with the entry committed under the
/// tenure's fence; an unacknowledged one stays in the coverage. The control acknowledges at submission, and the
/// timed-out and unavailable arms make the oracle name it.
#[test]
fn ack_only_after_page_write() {
    assert_eq!(acknowledgments(false), Ok(()));
    assert_eq!(
        acknowledgments(true),
        Err("an INVALIDATE was acknowledged before its page write was")
    );
}

/// An INVALIDATE whose write timed out after committing is resent: the resend's write fails its condition, its
/// re-read shows the committed entry, and the next resend is acknowledged with the page holding the interval once.
#[test]
fn resent_invalidate_idempotent() {
    let store = seeded();
    let (mut fencing, mut client) = fenced(&store, 0);
    let entry = (key(1), interval(3, 5));
    store.schedule(Arm::Timeout { commit: true });
    assert_eq!(
        fencing.cover_page(&mut client, &[entry]),
        Ok(Progress::Unresolved)
    );
    let mut resends = 0;
    while fencing.cover_page(&mut client, &[entry]) != Ok(Progress::Done) {
        resends += 1;
        assert!(resends < 4, "the resend is acknowledged");
    }
    let value = page(&store, page_of(&entry.0, record().pages));
    let entries = decode_entries(&value.entries).unwrap();
    assert_eq!(entries.iter().filter(|held| **held == entry).count(), 1);
    assert_eq!(entries.len(), 1);
}

/// Two INVALIDATEs on one page share one write: the page takes one commit for both, and both are acknowledged by
/// that write's success.
#[test]
fn invalidates_on_one_page_share_one_write() {
    let store = seeded();
    let (mut fencing, mut client) = fenced(&store, 0);
    let pages = record().pages;
    let second = (2..)
        .map(key)
        .find(|other| page_of(other, pages) == page_of(&key(1), pages))
        .unwrap();
    let entries = [(key(1), interval(1, 2)), (second, interval(7, 7))];
    let at = Key::Page(shard(), page_of(&key(1), pages));
    let before = store.0.borrow().commit_count(&at);
    assert_eq!(
        fencing.cover_page(&mut client, &entries),
        Ok(Progress::Done)
    );
    assert_eq!(store.0.borrow().commit_count(&at), before + 1);
    let own = session_at(3, 0).get();
    assert!(entries.iter().all(|entry| committed(&store, entry, own)));
}

/// Where tenure 0 stops before a crash. The boundaries after an acknowledgment, before its emission and before
/// its delivery, are owner-level cases in `net::put_tests`, where the INVALIDATED is emitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Boundary {
    /// The entry is held in memory after the removal and no write was submitted.
    AfterRemoval,
    /// The write timed out uncommitted and the tenure lives on, refusing FILLs of the interval.
    TimedOutAlive,
    /// The write timed out after committing.
    TimeoutCommits,
    /// The client resent after a timeout and the resend was acknowledged.
    ClientRetry,
}

/// Tenure 0 runs one INVALIDATE to `boundary` and crashes; tenure 1 fences every page. Whether tenure 0
/// acknowledged is what its own steps returned, and an acknowledged INVALIDATE is in tenure 1's coverage, which
/// refuses a racing FILL of each covered version.
fn crash_at(boundary: Boundary) {
    let store = seeded();
    let (mut earlier, mut client) = fenced(&store, 0);
    let entry = (key(1), interval(3, 5));
    let acked = match boundary {
        Boundary::AfterRemoval => {
            earlier.hold(entry);
            false
        }
        Boundary::TimedOutAlive => {
            store.schedule(Arm::Timeout { commit: false });
            let progress = earlier.cover_page(&mut client, &[entry]);
            assert!(
                !earlier.admits(&entry.0, CacheVersion(4)),
                "the timed-out INVALIDATE refuses the FILL"
            );
            progress == Ok(Progress::Done)
        }
        Boundary::TimeoutCommits => {
            store.schedule(Arm::Timeout { commit: true });
            earlier.cover_page(&mut client, &[entry]) == Ok(Progress::Done)
        }
        Boundary::ClientRetry => {
            store.schedule(Arm::Timeout { commit: false });
            assert_eq!(
                earlier.cover_page(&mut client, &[entry]),
                Ok(Progress::Unresolved)
            );
            let mut resends = 0;
            while earlier.cover_page(&mut client, &[entry]) != Ok(Progress::Done) {
                resends += 1;
                assert!(resends < 4, "the resend is acknowledged");
            }
            true
        }
    };
    let committed = committed(&store, &entry, session_at(3, 0).get());
    let (later, _) = fenced(&store, 1);
    for version in 3..=5 {
        let covered = later
            .coverage()
            .unwrap()
            .covers(&entry.0, CacheVersion(version));
        assert!(
            covered || !acked,
            "{boundary:?}: an acknowledged v{version} lost"
        );
        assert_eq!(
            covered, committed,
            "{boundary:?}: the successor adopts exactly the committed entry"
        );
        assert_eq!(
            later.admits(&entry.0, CacheVersion(version)),
            !covered,
            "{boundary:?}"
        );
    }
    assert_eq!(
        (acked, committed),
        match boundary {
            Boundary::AfterRemoval | Boundary::TimedOutAlive => (false, false),
            Boundary::TimeoutCommits => (false, true),
            Boundary::ClientRetry => (true, true),
        },
        "{boundary:?}"
    );
}

#[test]
fn invalidate_ack_boundary_after_removal() {
    crash_at(Boundary::AfterRemoval);
}

#[test]
fn invalidate_ack_boundary_timed_out_alive() {
    crash_at(Boundary::TimedOutAlive);
}

#[test]
fn invalidate_ack_boundary_timeout_commits() {
    crash_at(Boundary::TimeoutCommits);
}

#[test]
fn invalidate_ack_boundary_client_retry() {
    crash_at(Boundary::ClientRetry);
}

/// Tenure 0's write is submitted and parked unacknowledged when it crashes. Released after tenure 1 fenced the
/// page, it fails its version condition, and tenure 1's page and coverage are unchanged; released before tenure 1
/// fences, it commits and tenure 1 adopts the entry. Tenure 0 acknowledged neither.
#[test]
fn invalidate_ack_boundary_submitted_unacknowledged() {
    for release_first in [false, true] {
        let store = seeded();
        let (mut earlier, mut client) = fenced(&store, 0);
        let entry = (key(1), interval(3, 5));
        store.schedule(Arm::Hold);
        assert_eq!(
            earlier.cover_page(&mut client, &[entry]),
            Ok(Progress::Unresolved)
        );
        let at = page_of(&entry.0, record().pages);
        if release_first {
            let released = store.release();
            assert!(
                matches!(released[..], [Outcome::Committed(_)]),
                "{released:?}"
            );
            let (later, _) = fenced(&store, 1);
            assert!(later.coverage().unwrap().covers(&entry.0, CacheVersion(4)));
            continue;
        }
        let (later, _) = fenced(&store, 1);
        let (page_before, covered_before) = (
            page(&store, at),
            later.coverage().unwrap().covers(&entry.0, CacheVersion(4)),
        );
        let released = store.release();
        assert!(
            matches!(released[..], [Outcome::NotCommitted(Refusal::Condition)]),
            "{released:?}"
        );
        assert_eq!(
            page(&store, at),
            page_before,
            "the stale write leaves tenure 1's page"
        );
        assert_eq!(page_before.fence, session_at(3, 1).get());
        assert_eq!(
            later.coverage().unwrap().covers(&entry.0, CacheVersion(4)),
            covered_before
        );
        assert!(
            !covered_before,
            "an unacknowledged, uncommitted INVALIDATE is not carried"
        );
    }
}

/// The test models FILL admission across a crash after acknowledgment of INVALIDATE(k, [3, 5]): the predicate the
/// insert check consults refuses version 4 under tenure 0's coverage and under tenure 1's fenced coverage.
#[test]
fn invalidate_ack_boundary_racing_covered_fill() {
    let store = seeded();
    let (mut earlier, mut client) = fenced(&store, 0);
    let entry = (key(1), interval(3, 5));
    assert!(
        earlier.admits(&entry.0, CacheVersion(4)),
        "version 4 is admissible before the INVALIDATE"
    );
    assert_eq!(
        earlier.cover_page(&mut client, &[entry]),
        Ok(Progress::Done)
    );
    assert!(
        !earlier.admits(&entry.0, CacheVersion(4)),
        "the predicate the insert check consults refuses version 4"
    );
    let (later, _) = fenced(&store, 1);
    assert!(!later.admits(&entry.0, CacheVersion(4)));
}

/// FILL admission refuses every FILL until every page is fenced and after a withdrawal. Once fenced, under
/// INVALIDATE(k, [3, 5]) it admits versions 2 and 6 of k and refuses 3 through 5, refuses version 0 of k, which
/// recovery judges by key alike, and admits version 0 of a key the coverage leaves untouched.
#[test]
fn fill_admission_over_versions_fencing_and_withdrawal() {
    let store = seeded();
    let mut client = client(&store);
    let mut fencing = Fencing::new(&record(), &session_at(3, 0), 4).unwrap();
    assert!(
        !fencing.admits(&key(2), CacheVersion(1)),
        "no page is fenced"
    );
    assert!(
        (0..8).any(|_| fencing.fence(&mut client, 0) == Ok(Progress::Done)),
        "page {} fences",
        0
    );
    assert!(
        !fencing.admits(&key(2), CacheVersion(0)),
        "one page is unfenced"
    );
    for at in 1..record().pages.get() {
        assert!(
            (0..8).any(|_| fencing.fence(&mut client, at) == Ok(Progress::Done)),
            "page {} fences",
            at
        );
    }
    assert_eq!(
        fencing.cover_page(&mut client, &[(key(1), interval(3, 5))]),
        Ok(Progress::Done)
    );
    let admitted: Vec<bool> = (2..=6)
        .map(|v| fencing.admits(&key(1), CacheVersion(v)))
        .collect();
    assert_eq!(admitted, [true, false, false, false, true]);
    // A checkpoint's stored version 0 is judged by key, so version 0 is too: an interval of the key that leaves 0
    // uncovered still refuses it, and a warm restore's key-judged omission removes no admitted fill.
    assert!(!fencing.admits(&key(1), CacheVersion(0)));
    assert!(fencing.admits(&key(2), CacheVersion(0)));
    let (_successor, _) = fenced(&store, 1);
    store.schedule(Arm::Pass);
    assert!(
        matches!(
            fencing.cover_page(&mut client, &[(key(2), interval(1, 1))]),
            Err(Withdraw::NewerFence { .. })
        ),
        "the newer fence withdraws"
    );
    assert!(
        !fencing.admits(&key(2), CacheVersion(9)),
        "a withdrawn tenure admits nothing"
    );
    assert!(!fencing.admits(&key(3), CacheVersion(0)));
}

/// A page whose coverage write is rejected for size saturates, and its saturation alone refuses a version 0 FILL of
/// a key on that page that holds no interval; a key on another page stays admitted.
#[test]
fn a_saturated_page_refuses_version_zero_fills_of_its_keys() {
    let store = seeded();
    let (mut fencing, mut client) = fenced(&store, 0);
    store.0.borrow_mut().limit = page_len(0);
    assert_eq!(
        fencing.cover_page(&mut client, &[(key(1), interval(5, 9))]),
        Ok(Progress::Done)
    );
    assert!(page(&store, page_of(&key(1), record().pages)).saturated);
    let on = page_of(&key(1), record().pages);
    let same = (2..).map(key).find(|k| page_of(k, record().pages) == on);
    let other = (2..).map(key).find(|k| page_of(k, record().pages) != on);
    assert!(!fencing.admits(&same.unwrap(), CacheVersion(0)));
    assert!(fencing.admits(&other.unwrap(), CacheVersion(0)));
}

/// A page that holds more intervals of one key than the fencing tenure's bound refuses `Malformed` at the fence, since
/// adopting it would merge the intervals into their hull and cover the versions between them; under a bound that holds
/// them the page fences and the gap stays admitted.
#[test]
fn a_page_past_the_tenures_interval_bound_refuses_rather_than_widening() {
    let store = seeded();
    let (mut writer, mut client) = fenced(&store, 0);
    for low in [1, 3] {
        assert_eq!(
            writer.cover_page(&mut client, &[(key(1), interval(low, low))]),
            Ok(Progress::Done)
        );
    }
    let at = page_of(&key(1), record().pages);
    for (bound, refuses) in [(1, true), (2, false)] {
        let mut successor = Fencing::new(&record(), &session_at(3, 1), bound).unwrap();
        let fenced = (0..8)
            .map(|_| successor.fence(&mut client, at))
            .find(|step| *step != Ok(Progress::Unresolved));
        if refuses {
            assert_eq!(
                fenced,
                Some(Err(Withdraw::Malformed { page: at })),
                "bound {bound}"
            );
            continue;
        }
        assert_eq!(fenced, Some(Ok(Progress::Done)), "bound {bound}");
        for other in 0..record().pages.get() {
            assert!((0..8).any(|_| successor.fence(&mut client, other) == Ok(Progress::Done)));
        }
        assert!(
            successor.admits(&key(1), CacheVersion(2)),
            "the gap stays admitted"
        );
        assert!(!successor.admits(&key(1), CacheVersion(3)));
    }
}

/// An interval bound of 0 retains one hull interval per key; a successor with the same bound fences that page, with the
/// hull's versions covered and later versions admitted.
#[test]
fn a_page_written_under_bound_zero_fences_under_bound_zero() {
    let store = seeded();
    let mut client = client(&store);
    let mut writer = Fencing::new(&record(), &session_at(3, 0), 0).unwrap();
    for at in 0..record().pages.get() {
        assert!((0..8).any(|_| writer.fence(&mut client, at) == Ok(Progress::Done)));
    }
    for low in [1, 3] {
        assert_eq!(
            writer.cover_page(&mut client, &[(key(1), interval(low, low))]),
            Ok(Progress::Done)
        );
    }
    let mut successor = Fencing::new(&record(), &session_at(3, 1), 0).unwrap();
    for at in 0..record().pages.get() {
        assert!((0..8).any(|_| successor.fence(&mut client, at) == Ok(Progress::Done)));
    }
    assert!(!successor.admits(&key(1), CacheVersion(2)));
    assert!(successor.admits(&key(1), CacheVersion(4)));
}

#[test]
fn acknowledging_an_unknown_outcome_fails_the_ack_on_commit_checks() {
    super::ACK_ON_UNKNOWN.with(|plant| plant.set(true));
    let oracle = acknowledgments(false);
    let crash = std::panic::catch_unwind(|| crash_at(Boundary::TimedOutAlive));
    super::ACK_ON_UNKNOWN.with(|plant| plant.set(false));
    assert_eq!(
        oracle,
        Err("an INVALIDATE was acknowledged before its page write was")
    );
    let payload = crash.expect_err("the crash boundary check fails");
    let message = payload
        .downcast_ref::<String>()
        .expect("the ACK-ON-COMMIT assertion formats its message");
    let lost = format!("{:?}: an acknowledged v3 lost", Boundary::TimedOutAlive);
    assert_eq!(
        message, &lost,
        "the acknowledged-version check, not another panic"
    );
}

#[test]
fn an_entry_is_acknowledged_blocked_exactly_behind_an_acknowledged_coverage_write() {
    for arm in [
        Arm::Pass,
        Arm::Timeout { commit: true },
        Arm::Timeout { commit: false },
        Arm::Failure { commit: true },
        Arm::Failure { commit: false },
        Arm::Unavailable,
        Arm::Hold,
    ] {
        let store = seeded();
        let (mut fencing, mut client) = fenced(&store, 0);
        let own = session_at(3, 0).get();
        let entry = (key(1), interval(3, 5));
        fencing.hold(entry);
        assert!(fencing.partial().covers(&entry.0, CacheVersion(4)));
        assert!(!fencing.acknowledged_blocks(entry), "{arm:?}: held");
        store.schedule(arm);
        let first = fencing.cover_page(&mut client, &[entry]) == Ok(Progress::Done);
        assert_eq!(fencing.acknowledged_blocks(entry), first, "{arm:?}: step 1");
        assert!(fencing.partial().covers(&entry.0, CacheVersion(4)));
        let second = fencing.cover_page(&mut client, &[entry]) == Ok(Progress::Done);
        let blocks = fencing.acknowledged_blocks(entry);
        assert_eq!(blocks, first || second, "{arm:?}: step 2");
        assert!(!blocks || committed(&store, &entry, own), "{arm:?}");
        if matches!(arm, Arm::Timeout { commit: true }) {
            let known = fencing.known(page_of(&entry.0, record().pages)).unwrap();
            let read = decode_entries(&known.value().entries).unwrap();
            assert!(
                read.contains(&entry) && committed(&store, &entry, own) && !blocks,
                "premise: the re-read shows the committed entry"
            );
        }
    }
}

#[test]
fn acknowledged_blocks_equals_containment_in_one_interval_of_the_known_value() {
    let store = seeded();
    let (mut fencing, mut client) = fenced(&store, 0);
    let pages = record().pages;
    let on = |other: &[u8; 32]| page_of(other, pages) == page_of(&key(1), pages);
    let other = (2..).map(key).find(on).unwrap();
    let held = |fencing: &Fencing| {
        let known = fencing.known(page_of(&key(1), pages)).unwrap();
        decode_entries(&known.value().entries).unwrap()
    };
    for (low, high) in [(3, 5), (7, 9), (11, 11), (13, 14), (16, 16)] {
        let written = fencing.cover_page(&mut client, &[(key(1), interval(low, high))]);
        assert_eq!(written, Ok(Progress::Done));
        let held = held(&fencing);
        for (low, high) in (0..18).flat_map(|low| (low..18).map(move |high| (low, high))) {
            let asked = interval(low, high);
            let contained = held.iter().any(|(of, held)| {
                *of == key(1) && held.low() <= asked.low() && asked.high() <= held.high()
            });
            assert_eq!(
                fencing.acknowledged_blocks((key(1), asked)),
                contained,
                "[{low}, {high}] in {held:?}"
            );
            assert!(!fencing.acknowledged_blocks((other, asked)));
        }
    }
    assert_eq!(held(&fencing), [(key(1), interval(3, 16))], "the hull");
    assert!(fencing.admits(&other, CacheVersion(4)));
}

#[test]
fn a_saturated_acknowledged_value_blocks_every_entry_of_its_page() {
    let store = seeded();
    let (mut fencing, mut client) = fenced(&store, 0);
    store.0.borrow_mut().limit = page_len(0);
    assert_eq!(
        fencing.cover_page(&mut client, &[(key(1), interval(5, 9))]),
        Ok(Progress::Done)
    );
    let on = page_of(&key(1), record().pages);
    assert!(page(&store, on).saturated);
    let same = (2..).map(key).find(|k| page_of(k, record().pages) == on);
    let other = (2..).map(key).find(|k| page_of(k, record().pages) != on);
    assert!(fencing.acknowledged_blocks((same.unwrap(), interval(0, 0))));
    assert!(!fencing.acknowledged_blocks((other.unwrap(), interval(0, 0))));
}

#[test]
fn a_fence_writes_value_answers_what_the_store_held_and_a_withdrawal_ends_the_answer() {
    let store = seeded();
    let (mut earlier, mut client) = fenced(&store, 0);
    let pages = record().pages;
    let committed_entry = (key(1), interval(3, 5));
    let on = |other: &[u8; 32]| page_of(other, pages) == page_of(&key(1), pages);
    let neighbor = (2..).map(key).find(|other| on(other)).unwrap();
    let lost = (2..)
        .map(key)
        .find(|other| !on(other))
        .map(|other| (other, interval(3, 5)))
        .unwrap();
    let second = (lost.0, interval(7, 9));
    for entry in [committed_entry, second] {
        assert_eq!(
            earlier.cover_page(&mut client, &[entry]),
            Ok(Progress::Done)
        );
    }
    store.schedule(Arm::Timeout { commit: false });
    assert_eq!(
        earlier.cover_page(&mut client, &[lost]),
        Ok(Progress::Unresolved)
    );
    assert!(earlier.acknowledged_blocks(committed_entry));
    assert!(earlier.acknowledged_blocks(second));
    let (mut later, mut later_client) = fenced(&store, 1);
    let carried = later.coverage().unwrap();
    assert!(carried.covers(&committed_entry.0, CacheVersion(4)));
    assert!(carried.covers(&second.0, CacheVersion(8)));
    assert!(later.acknowledged_blocks(committed_entry));
    assert!(later.acknowledged_blocks(second));
    assert!(!later.acknowledged_blocks(lost));
    assert_eq!(
        later.cover_page(&mut later_client, &[(neighbor, interval(1, 1))]),
        Ok(Progress::Done)
    );
    assert!(later.acknowledged_blocks(committed_entry));
    assert!(later.acknowledged_blocks(second));
    assert!(!later.acknowledged_blocks(lost));
    assert!(matches!(
        earlier.cover_page(&mut client, &[lost]),
        Err(Withdraw::NewerFence { .. })
    ));
    assert!(!earlier.acknowledged_blocks(committed_entry));
    let unfenced = Fencing::new(&record(), &session_at(3, 2), 4).unwrap();
    assert!(!unfenced.acknowledged_blocks(committed_entry));
}

#[test]
fn a_successors_fenced_page_answers_exactly_the_entries_its_fence_write_committed() {
    for (arm, applied) in [
        (Arm::Pass, true),
        (Arm::Timeout { commit: true }, true),
        (Arm::Timeout { commit: false }, false),
        (Arm::Failure { commit: true }, true),
        (Arm::Failure { commit: false }, false),
        (Arm::Throttled { commit: true }, true),
        (Arm::Throttled { commit: false }, false),
        (Arm::Unavailable, false),
    ] {
        let store = seeded();
        let (mut earlier, mut client) = fenced(&store, 0);
        let entry = (key(1), interval(3, 5));
        store.schedule(arm);
        let answered = earlier.cover_page(&mut client, &[entry]) == Ok(Progress::Done);
        assert_eq!(
            answered,
            arm == Arm::Pass,
            "{arm:?}: the predecessor's answer"
        );
        let (later, _) = fenced(&store, 1);
        let own = session_at(3, 1).get();
        assert_eq!(
            committed(&store, &entry, own),
            applied,
            "{arm:?}: the store"
        );
        assert_eq!(later.acknowledged_blocks(entry), applied, "{arm:?}");
        let inside = (entry.0, interval(4, 4));
        assert_eq!(
            later.acknowledged_blocks(inside),
            applied,
            "{arm:?}: inside"
        );
        let wider = (entry.0, interval(3, 6));
        assert!(!later.acknowledged_blocks(wider), "{arm:?}: wider");
        let mut held = later;
        held.hold(wider);
        assert!(
            !held.acknowledged_blocks(wider),
            "{arm:?}: held in memory alone"
        );
    }
}

#[test]
fn a_fence_write_answers_behind_its_acknowledged_reply_once_every_page_is_fenced_and_until_a_newer_fence()
 {
    let store = seeded();
    let (mut earlier, mut lane) = fenced(&store, 0);
    let pages = record().pages;
    let entry = (key(1), interval(3, 5));
    let at = page_of(&entry.0, pages);
    let others = || (0..pages.get()).filter(move |&other| other != at);
    assert_eq!(earlier.cover_page(&mut lane, &[entry]), Ok(Progress::Done));

    let mut later = Fencing::new(&record(), &session_at(3, 1), 4).unwrap();
    let mut later_lane = client(&store);
    for other in others() {
        assert_eq!(later.fence(&mut later_lane, other), Ok(Progress::Done));
    }
    store.schedule(Arm::Pass);
    store.schedule(Arm::Timeout { commit: true });
    assert_eq!(later.fence(&mut later_lane, at), Ok(Progress::Unresolved));
    assert!(
        committed(&store, &entry, session_at(3, 1).get()),
        "premise: the fence write of unknown outcome committed the entry under the later session"
    );
    assert!(!later.acknowledged_blocks(entry), "an unknown outcome");
    assert_eq!(later.fence(&mut later_lane, at), Ok(Progress::Done));
    assert!(later.acknowledged_blocks(entry));

    let mut newest = Fencing::new(&record(), &session_at(3, 2), 4).unwrap();
    let mut newest_lane = client(&store);
    assert_eq!(newest.fence(&mut newest_lane, at), Ok(Progress::Done));
    let known = newest.known(at).unwrap();
    assert!(
        decode_entries(&known.value().entries)
            .unwrap()
            .contains(&entry),
        "premise: the acknowledged fence write's value holds the entry"
    );
    assert!(!newest.acknowledged_blocks(entry), "a page is unfenced");
    for other in others() {
        assert_eq!(newest.fence(&mut newest_lane, other), Ok(Progress::Done));
    }
    assert!(newest.acknowledged_blocks(entry));

    let neighbor = (2..).map(key).find(|other| page_of(other, pages) == at);
    assert!(matches!(
        later.cover_page(&mut later_lane, &[(neighbor.unwrap(), interval(1, 1))]),
        Err(Withdraw::NewerFence { .. })
    ));
    assert!(!later.acknowledged_blocks(entry), "a newer fence");
}

#[test]
fn a_page_saturated_in_memory_answers_from_its_acknowledged_value() {
    let store = seeded();
    let (mut fencing, mut client) = fenced(&store, 0);
    let pages = record().pages;
    let at = page_of(&key(1), pages);
    let mut beside = (2..).map(key).filter(|other| page_of(other, pages) == at);
    let entry = (key(1), interval(3, 5));
    assert_eq!(
        fencing.cover_page(&mut client, &[entry]),
        Ok(Progress::Done)
    );
    let absent = (beside.next().unwrap(), interval(3, 5));
    let mut held = 0;
    while !fencing.coverage.saturated[usize::from(at)] {
        fencing.hold((beside.next().unwrap(), interval(1, 1)));
        held += 1;
    }
    let cap = record().page_cap.get() as usize;
    assert!(page_len(1 + held) > cap && page_len(held) <= cap);
    assert!(!fencing.known(at).unwrap().value().saturated);
    assert!(fencing.acknowledged_blocks(entry));
    assert!(!fencing.acknowledged_blocks(absent));
    assert!(!fencing.acknowledged_blocks((key(1), interval(3, 6))));

    let third = (beside.next().unwrap(), interval(7, 9));
    let request = fencing.cover_begin(&[third]).unwrap().unwrap();
    assert!(
        fencing.index[usize::from(at)].is_none(),
        "the request in flight carries the page's index"
    );
    assert!(fencing.acknowledged_blocks(entry));
    assert!(!fencing.acknowledged_blocks(absent));
    assert!(!fencing.acknowledged_blocks(third));
    assert!(matches!(
        fencing.cover_end(request.run(&mut client)),
        Ok(Cover::Done)
    ));
    assert_eq!(
        decode_entries(&page(&store, at).entries).unwrap(),
        [entry, third],
        "the write after the in-memory saturation commits the page unsaturated"
    );
    assert!(fencing.coverage.saturated[usize::from(at)]);
    assert!(fencing.acknowledged_blocks(entry));
    assert!(fencing.acknowledged_blocks(third));
    assert!(!fencing.acknowledged_blocks(absent));
}

#[test]
fn a_re_read_ends_the_acknowledged_answer_until_the_next_acknowledged_write() {
    let store = seeded();
    let (mut fencing, mut client) = fenced(&store, 0);
    let pages = record().pages;
    let at = page_of(&key(1), pages);
    let entry = (key(1), interval(3, 5));
    let neighbor = (2..).map(key).find(|other| page_of(other, pages) == at);
    let neighbor = (neighbor.unwrap(), interval(1, 1));
    assert_eq!(
        fencing.cover_page(&mut client, &[entry]),
        Ok(Progress::Done)
    );
    assert!(fencing.acknowledged_blocks(entry));
    store.schedule(Arm::Timeout { commit: true });
    assert_eq!(
        fencing.cover_page(&mut client, &[neighbor]),
        Ok(Progress::Unresolved)
    );
    assert!(
        fencing.acknowledged_blocks(entry),
        "an unknown outcome keeps the acknowledged value"
    );
    assert_eq!(
        fencing.cover_page(&mut client, &[neighbor]),
        Ok(Progress::Unresolved),
        "the stale basis fails its condition and the re-read becomes the basis"
    );
    let known = fencing.known(at).unwrap();
    assert_eq!(
        decode_entries(&known.value().entries).unwrap(),
        [entry, neighbor],
        "premise: the re-read value holds the entry"
    );
    assert!(!fencing.acknowledged_blocks(entry));
    assert_eq!(
        fencing.cover_page(&mut client, &[neighbor]),
        Ok(Progress::Done)
    );
    assert!(fencing.acknowledged_blocks(entry));
}
