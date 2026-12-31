use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use super::super::allocation::ExtentReservation;
use super::super::budget::WorkBudget;
use super::super::claim_exit_tests::judged;
use super::super::config::StorageConfig;
use super::super::extent::{ExtentLocator, HOLD_LIMIT};
use super::super::lease::record_failed_write;
use super::super::owner_fixture::{fill_holds, write_holds};
use super::super::publication_tests::{DEADLINE, drain as serve, payload};
use super::super::publish_tests::{
    PAGE, TRIES, budget, index_config, key, storage_config, storage_from,
};
use super::super::reserve::{ReserveError, claimable_units};
use super::super::seeded::SplitMix64;
use super::super::tail_page::{TailPlace, settle_tail_unit, shares_tail};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{Device, arena_with};
use super::super::writable_tests::try_reserve_at;
use super::super::{IO_UNIT, Storage};
use super::config::test_volume;
use super::removed_slot_tests::{free, head, invalidate, open, settle};
use super::warm_sim::{cold, storage_changed, storage_sized};

fn sharing() -> Storage<TestPlatform> {
    storage_changed(|config| config.volume.shared_tails = true)
}

/// `Medium` models tail-page reuse: when `claim_all` reserves the page's unit, `serves` returns `false` for that page.
#[derive(Default)]
struct Medium(BTreeMap<u64, u64>);

const CLAIMED: u64 = u64::MAX;

impl Medium {
    fn page(&mut self, place: TailPlace) {
        self.0.insert(place.unit(), place.unit());
    }

    fn serves(&self, place: TailPlace) -> bool {
        self.0.get(&place.unit()) == Some(&place.unit())
    }

    fn claim_all(&mut self, storage: &Storage<TestPlatform>) -> usize {
        let mut held = Vec::new();
        while let Ok(claim) = storage.reserve(Some(0), Some(40), &mut WorkBudget::new(1 << 16)) {
            self.0.insert(claim.locator().start_unit(), CLAIMED);
            held.push(claim);
        }
        held.len()
    }
}

fn open_page(storage: &Storage<TestPlatform>, rows: u8) -> TailPlace {
    storage
        .open_tail_unit(rows, &mut None, &mut WorkBudget::new(1 << 16))
        .expect("a pool with free units opens a tail page")
}

fn end_page(storage: &Storage<TestPlatform>, place: TailPlace, unjoined: u8, failed: bool) {
    let pool = storage.live_pool().unwrap();
    let mut access = pool.lock().unwrap();
    settle_tail_unit(&mut access.tables(), pool, place, unjoined, failed);
    access.release();
}

fn counted(storage: &Storage<TestPlatform>, place: TailPlace) -> (u8, bool) {
    storage.pool().tail_units().read(place)
}

fn joined(
    storage: &Storage<TestPlatform>,
    place: TailPlace,
) -> ExtentReservation<'_, TestPlatform> {
    let budget = &mut WorkBudget::new(1 << 16);
    let member = storage.reserve(Some(0), Some(8), budget).unwrap();
    storage.pool().tail_places().join(member.id(), place);
    member
}

fn service_fills(storage: &Storage<TestPlatform>) {
    for shard in 0..2 {
        let shard = crate::index::ShardIndex(shard);
        let budget = &mut WorkBudget::new(1 << 20);
        storage.service_fills(shard, 8, budget).unwrap();
    }
}

fn member<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    n: u8,
    place: TailPlace,
) {
    let named = key(n);
    let mut fill = try_reserve_at(storage, &named, 4, 8).expect("a fill of one unit");
    storage.pool().tail_places().join(fill.id(), place);
    dev.fill(&mut fill, &payload(&named, &[n; 8]));
    let published = fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget());
    drop(published.expect("the member publishes"));
    service_fills(storage);
}

fn remove_certified(storage: &Storage<TestPlatform>, dev: &mut Device<'_, '_>, n: u8) {
    let lsn = head(storage);
    assert!(invalidate(storage, n), "premise: key {n} was resident");
    assert!(settle(storage, dev), "premise: the REMOVE is durable");
    dev.volume.certify_to(lsn + 1);
    serve(storage);
}

#[test]
fn a_tail_unit_returns_behind_the_certified_removal_of_its_last_member() {
    let storage = sharing();
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    assert!(open(&storage), "premise: the suffix log opened");
    let before = free(&storage);
    let mut medium = Medium::default();
    let page = open_page(&storage, 2);
    medium.page(page);
    for n in [1, 2] {
        member(&storage, &mut dev, n, page);
    }
    end_page(&storage, page, 0, false);
    assert_eq!(
        (free(&storage), counted(&storage, page)),
        (before - 3, (2, false))
    );

    remove_certified(&storage, &mut dev, 1);
    assert_eq!(
        free(&storage),
        before - 2,
        "the first member's own unit returned"
    );
    let claims = medium.claim_all(&storage);
    assert_eq!(
        claims as u64,
        before - 3,
        "every unit but the clean reserve"
    );
    assert!(medium.serves(page), "the second member's hit finds its row");

    let lsn = head(&storage);
    assert!(invalidate(&storage, 2) && settle(&storage, &mut dev));
    dev.volume.certify_to(lsn);
    serve(&storage);
    medium.claim_all(&storage);
    assert!(
        medium.serves(page),
        "the second REMOVE lies at the certified end"
    );
    dev.volume.certify_to(lsn + 1);
    serve(&storage);
    assert_eq!(
        (free(&storage), counted(&storage, page)),
        (before, (0, false))
    );
}

#[test]
fn negative_control_a_unit_that_returns_at_its_first_member_s_removal_is_claimed_under_the_second()
{
    let storage = sharing();
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    assert!(open(&storage), "premise: the suffix log opened");
    let mut medium = Medium::default();
    let page = open_page(&storage, 2);
    medium.page(page);
    for n in [1, 2] {
        member(&storage, &mut dev, n, page);
    }
    end_page(&storage, page, 1, false);
    remove_certified(&storage, &mut dev, 1);
    medium.claim_all(&storage);
    assert!(!medium.serves(page), "a claim took the second member's row");
}

#[test]
fn a_member_that_waits_for_nothing_leaves_the_unit_to_one_whose_removal_is_uncertified() {
    let storage = sharing();
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    assert!(open(&storage), "premise: the suffix log opened");
    let before = free(&storage);
    let mut medium = Medium::default();
    let page = open_page(&storage, 2);
    medium.page(page);
    member(&storage, &mut dev, 1, page);
    let unpublished = joined(&storage, page);
    end_page(&storage, page, 0, false);
    let lsn = head(&storage);
    assert!(invalidate(&storage, 1) && settle(&storage, &mut dev));
    dev.volume.certify_to(lsn);
    serve(&storage);
    assert_eq!(unpublished.cancel(), Ok(()));
    assert_eq!(counted(&storage, page), (1, false));
    medium.claim_all(&storage);
    assert!(
        medium.serves(page),
        "a start can still load the first member"
    );
    dev.volume.certify_to(lsn + 1);
    serve(&storage);
    assert_eq!(free(&storage), before);
}

/// `Owners` models one tail unit's expected owner count for comparison with the count table.
struct Owners<'s> {
    place: TailPlace,
    writer: bool,
    rows: u8,
    members: Vec<ExtentReservation<'s, TestPlatform>>,
    omitted: bool,
    failed: bool,
}

impl Owners<'_> {
    fn count(&self) -> u8 {
        u8::from(self.writer) + self.rows + self.members.len() as u8
    }
}

#[test]
fn drawn_histories_free_a_tail_unit_exactly_when_the_list_of_its_owners_is_empty() {
    let mut ends = [0usize; 3];
    for seed in 0..64 {
        let mut drawn = SplitMix64::new(seed);
        let storage = storage_sized(257, |config| config.volume.shared_tails = true);
        let pool = storage.pool();
        let whole = free(&storage);
        let mut pages: Vec<Owners<'_>> = Vec::new();
        let (mut failed, mut confirmed) = (0, false);
        for step in 0..300 {
            let at = drawn.below(pages.len().max(1) as u64) as usize;
            let opens = pages.len() < 12;
            match (drawn.below(8), pages.get_mut(at)) {
                (0 | 1, _) if opens => {
                    let rows = 1 + drawn.below(4) as u8;
                    pages.push(Owners {
                        place: open_page(&storage, rows),
                        writer: true,
                        rows,
                        members: Vec::new(),
                        omitted: false,
                        failed: false,
                    });
                }
                (2 | 3, Some(page)) if page.writer && page.rows > 0 => {
                    page.members.push(joined(&storage, page.place));
                    page.rows -= 1;
                }
                (4 | 5, Some(page)) if !page.members.is_empty() => {
                    let gone = drawn.below(page.members.len() as u64) as usize;
                    assert_eq!(page.members.swap_remove(gone).cancel(), Ok(()));
                }
                (6, Some(page)) if page.writer => {
                    page.failed = failed < 4 && drawn.below(4) == 0;
                    failed += u64::from(page.failed);
                    end_page(&storage, page.place, page.rows, page.failed);
                    (page.writer, page.rows) = (false, 0);
                }
                (7, Some(page)) if !confirmed => {
                    pool.tail_units().omit(page.place.unit());
                    page.omitted = true;
                }
                _ => {}
            }
            if !confirmed && drawn.below(100) == 0 {
                pool.tail_units().confirm();
                confirmed = true;
                let mut left = 1;
                while left != 0 {
                    let budget = &mut WorkBudget::new(storage.service_minimum());
                    left = storage.service(budget).unwrap().tail_units_left;
                }
                pages.iter_mut().for_each(|page| page.omitted = false);
            }
            let mut held = 0;
            pages.retain(|page| {
                let expected = (page.count(), page.omitted);
                let place = page.place;
                assert_eq!(
                    counted(&storage, place),
                    expected,
                    "{seed} {step} {place:?}"
                );
                let owned = page.count() != 0 || page.omitted;
                held += page.members.len() as u64 + u64::from(owned);
                ends[usize::from(page.failed)] += usize::from(!owned);
                owned
            });
            let kept = failed - pages.iter().filter(|page| page.failed).count() as u64;
            assert_eq!(free(&storage), whole - held - kept, "{seed} {step}");
            assert_eq!(write_holds(&storage).1, kept, "{seed} {step}");
            assert_eq!(judged(&storage), Ok(()), "{seed} {step}");
        }
        ends[2] += usize::from(confirmed);
    }
    assert!(
        ends.iter().all(|&count| count > 16),
        "premise: pages that ended well, failed pages and acknowledged Publishes: {ends:?}"
    );
}

#[test]
fn a_marked_unit_that_returned_behind_the_publish_stays_with_the_fill_that_took_it() {
    let storage = sharing();
    let units = storage.pool().tail_units();
    let pages = [open_page(&storage, 1), open_page(&storage, 1)];
    let member = joined(&storage, pages[0]);
    for page in pages {
        units.omit(page.unit());
    }
    end_page(&storage, pages[0], 0, false);
    end_page(&storage, pages[1], 1, false);
    units.confirm();
    assert_eq!(member.cancel(), Ok(()));
    assert_eq!(counted(&storage, pages[0]), (0, false), "the mark is clear");
    let mut fills = Vec::new();
    while let Ok(fill) = storage.reserve(Some(0), Some(40), &mut WorkBudget::new(1 << 16)) {
        fills.push(fill);
    }
    let took =
        |page: TailPlace| (fills.iter()).any(|fill| fill.locator().start_unit() == page.unit());
    assert_eq!(
        pages.map(took),
        [true, false],
        "premise: a fill took the unit"
    );
    let left = free(&storage);
    serve(&storage);
    assert_eq!(
        free(&storage),
        left + 1,
        "the sweep gave back the other unit"
    );
    assert_eq!(judged(&storage), Ok(()));
}

#[test]
fn a_body_of_one_unit_has_a_row_with_40_bytes_of_metadata_and_none_with_41() {
    let storage = sharing();
    let row = |metadata| {
        let (layout, units) = shares_tail(&storage.record, (metadata, 4_096))?;
        Some((
            units,
            layout.record_len() - u64::from(units) * IO_UNIT as u64,
        ))
    };
    assert_eq!(
        [row(0), row(40), row(41)],
        [Some((1, 88)), Some((1, 128)), None]
    );
}

#[test]
fn an_open_tail_unit_reads_as_taken_and_a_member_charges_its_own_units_alone() {
    let storage = sharing();
    let buffers = arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    assert!(open(&storage), "premise: the suffix log opened");
    let readings = || {
        let pool = storage.live_pool().unwrap();
        let mut access = pool.lock().unwrap();
        let mut tables = access.tables();
        let raw = tables.extents().ledger();
        let units = (
            tables.free_units(),
            claimable_units(&mut tables, pool),
            tables.placeable_units(),
        );
        let retired = tables.domain.retired_units;
        access.release();
        (units, raw.waste / IO_UNIT, retired)
    };
    let ((free, claimable, placeable), waste, _) = readings();
    let page = open_page(&storage, 1);
    let opened = ((free - 1, claimable - 1, placeable - 1), waste + 1, 0);
    assert_eq!(readings(), opened);
    assert_eq!(judged(&storage), Ok(()));
    member(&storage, &mut dev, 1, page);
    end_page(&storage, page, 0, false);
    assert!(invalidate(&storage, 1));
    let ((left, ..), _, retired) = readings();
    assert_eq!(
        (left, retired),
        (free - 2, 1),
        "the victim's charge is one unit"
    );
    assert_eq!(judged(&storage), Ok(()));
}

#[test]
fn a_promised_page_opens_in_a_pool_whose_every_claim_is_refused_and_an_unused_promise_comes_back() {
    let storage = sharing();
    let budget = || WorkBudget::new(1 << 16);
    let whole = free(&storage);
    let mut promise = Some(storage.promise_tail_unit(&mut budget()).unwrap());
    let unused = storage.promise_tail_unit(&mut budget()).unwrap();
    let mut fills = Vec::new();
    while let Ok(fill) = storage.reserve(Some(0), Some(40), &mut budget()) {
        fills.push(fill);
    }
    let reserve = 1;
    assert_eq!(
        fills.len() as u64,
        whole - reserve - 2,
        "two units are promised"
    );
    let refused = Err(ReserveError::CleanReserve);
    assert_eq!(storage.open_tail_unit(1, &mut None, &mut budget()), refused);
    let page = storage.open_tail_unit(1, &mut promise, &mut budget());
    assert!(page.is_ok() && promise.is_none());
    assert_eq!(free(&storage), reserve + 1);
    assert_eq!(storage.open_tail_unit(1, &mut None, &mut budget()), refused);
    drop(unused);
    assert!(storage.open_tail_unit(1, &mut None, &mut budget()).is_ok());
    assert_eq!(free(&storage), reserve);
    assert_eq!(storage.open_tail_unit(1, &mut None, &mut budget()), refused);
    assert_eq!(judged(&storage), Ok(()));
}

#[test]
fn no_page_opens_on_unit_zero_which_no_entry_can_name() {
    let storage = sharing();
    let whole = free(&storage);
    let page = open_page(&storage, 1);
    assert_eq!((page.unit(), free(&storage)), (1, whole - 1));
    let fill = joined(&storage, page);
    assert_eq!(
        fill.locator().start_unit(),
        0,
        "unit 0 stays free for a fill"
    );
    assert_eq!(judged(&storage), Ok(()));
}

#[test]
fn a_failed_page_reaches_the_hold_set_at_its_last_leave_and_a_full_record_keeps_its_unit() {
    for full in [false, true] {
        let storage = sharing();
        let before = free(&storage);
        let page = open_page(&storage, 3);
        let members = [joined(&storage, page), joined(&storage, page)];
        let ranges = &storage.pool().failed_writes;
        let far = ExtentLocator::new(1 << 20, 1).unwrap();
        while full && ranges.record(far) {}
        end_page(&storage, page, 1, true);
        assert_eq!(write_holds(&storage), (Vec::new(), 0), "{full}");
        for member in members {
            assert_eq!(member.cancel(), Ok(()), "{full}");
        }
        let (held, count) = match full {
            false => (vec![(page.unit(), 1)], 0),
            true => (Vec::new(), 1),
        };
        assert_eq!(write_holds(&storage).0, held, "{full}");
        assert_eq!(counted(&storage, page), (count, false), "{full}");
        assert_eq!(free(&storage), before - 1, "{full}: the unit stays taken");
        assert_eq!(judged(&storage), Ok(()), "{full}");
    }
}

#[test]
fn a_failed_page_that_the_hold_set_refuses_stays_taken_and_no_page_is_promised_or_opened_behind_it()
{
    let storage = sharing();
    let before = free(&storage);
    let budget = || WorkBudget::new(1 << 16);
    let promised = storage.promise_tail_unit(&mut budget()).unwrap();
    let page = open_page(&storage, 1);
    let member = joined(&storage, page);
    fill_holds(&storage, HOLD_LIMIT);
    end_page(&storage, page, 0, true);
    assert_eq!(member.cancel(), Ok(()));
    let report = storage.pool_report().unwrap();
    assert_eq!((report.holds_refused, report.kept_units), (1, 1));
    assert_eq!(counted(&storage, page), (0, false));
    assert_eq!(free(&storage), before - 1, "the page's unit stays taken");
    let refused = Some(ReserveError::WritesFailed);
    assert_eq!(storage.promise_tail_unit(&mut budget()).err(), refused);
    for mut promise in [None, Some(promised)] {
        let opened = storage.open_tail_unit(1, &mut promise, &mut budget());
        assert_eq!(opened.err(), refused);
    }
}

#[test]
fn one_failed_command_of_members_and_their_pages_takes_one_place_of_the_hold_set() {
    let mut volume = test_volume(1100 * IO_UNIT, 128);
    volume.shared_tails = true;
    let config = StorageConfig {
        volume,
        ..storage_config(128)
    };
    let index = index_config(&[128], (1, 1), 1);
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    let pages = [open_page(&storage, 31), open_page(&storage, 31)];
    let mut units: Vec<u64> = pages.iter().map(|page| page.unit()).collect();
    let mut members = Vec::new();
    for page in pages {
        for _ in 0..31 {
            let member = joined(&storage, page);
            let marks = record_failed_write(&storage, member.locator());
            let word = &storage.pool().records()[member.id().slot().0].ident;
            word.fetch_or(marks, Ordering::Relaxed);
            units.push(member.locator().start_unit());
            members.push(member);
        }
    }
    units.sort_unstable();
    assert_eq!(units, (0..64).collect::<Vec<u64>>(), "premise: one run");
    for page in pages {
        end_page(&storage, page, 0, true);
    }
    for member in members {
        assert_eq!(member.cancel(), Ok(()));
    }
    assert_eq!(write_holds(&storage), (vec![(0, 64)], 64));
}

mod sealed {
    crate::storage::volume_fixture::sealed_too! {
        a_tail_unit_returns_behind_the_certified_removal_of_its_last_member,
        negative_control_a_unit_that_returns_at_its_first_member_s_removal_is_claimed_under_the_second,
        a_member_that_waits_for_nothing_leaves_the_unit_to_one_whose_removal_is_uncertified,
        drawn_histories_free_a_tail_unit_exactly_when_the_list_of_its_owners_is_empty,
        a_marked_unit_that_returned_behind_the_publish_stays_with_the_fill_that_took_it,
        an_open_tail_unit_reads_as_taken_and_a_member_charges_its_own_units_alone,
        a_promised_page_opens_in_a_pool_whose_every_claim_is_refused_and_an_unused_promise_comes_back,
        no_page_opens_on_unit_zero_which_no_entry_can_name,
        a_failed_page_reaches_the_hold_set_at_its_last_leave_and_a_full_record_keeps_its_unit,
        a_failed_page_that_the_hold_set_refuses_stays_taken_and_no_page_is_promised_or_opened_behind_it,
        one_failed_command_of_members_and_their_pages_takes_one_place_of_the_hold_set,
    }
}
