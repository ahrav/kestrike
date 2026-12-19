use std::num::NonZeroU32;

use super::*;
use crate::failover::records::Record;
use crate::storage::page_coverage::page_len;

const SPANS: Shape = Shape {
    keys: 40,
    fills: WIDE,
    spans: true,
};

fn bounded(seed: u64, entries: usize, limit: Option<usize>) -> Site {
    paged(seed, None, entries, limit)
}

fn paged(seed: u64, pages: Option<u16>, entries: usize, limit: Option<usize>) -> Site {
    let site = Site {
        page_limit: limit.map(page_len),
        ..Site::seeded(seed)
    };
    let mut record = recorded(&site.volume.0);
    if let Some(pages) = pages {
        let mut store = site.volume.0.clone();
        let first = (store.0.borrow().current(&Key::Page(record.shard, 0)))
            .expect("the fixture's first coverage page")
            .value
            .clone();
        for page in record.pages.get()..pages {
            let created = store.write(
                &Key::Page(record.shard, page),
                &Write::Create(first.clone()),
            );
            assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
        }
        record.pages = std::num::NonZeroU16::new(pages).expect("a page count above zero");
    }
    let cap = u32::try_from(page_len(entries)).expect("a page cap within 32 bits");
    record.page_cap = NonZeroU32::new(cap).expect("a page cap above zero");
    let key = Key::Shard(record.shard);
    let mut store = site.volume.0.clone();
    let expect = (store.0.borrow().current(&key))
        .expect("a committed shard record")
        .version;
    let value = record.encode();
    let written = store.write(&key, &Write::Exact { expect, value });
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    site
}

const HULLS: Shape = Shape { keys: 12, ..SPANS };

const STORE: Rates = Rates {
    write_fail: 300,
    store: 2_000,
    ..CALM
};

struct Lived {
    served: usize,
    counts: Counts,
    warm: (u64, u64),
    rows: Vec<(&'static str, usize)>,
    marks: Vec<String>,
}

fn lived(site: &mut Site, shape: Shape, label: &str) -> Lived {
    let step = site.incarnate(Tenure { shape, ..WORK }, label, None);
    let served = *live(step);
    assert_eq!(served.exit, Exit::Stopped, "{label}");
    let report = served.warm.as_ref().expect("the tenure's recovery report");
    Lived {
        served: (served.first.values())
            .filter(|version| version.is_some())
            .count(),
        warm: (report.warm.installed, report.warm.omitted),
        rows: firing(&served.entries),
        counts: served.counts,
        marks: served.marks,
    }
}

fn fires(lived: &Lived) -> bool {
    lived
        .rows
        .iter()
        .any(|(row, _)| *row == "coverage-saturated")
}

fn only_saturated(chain: &Chain, at: &str) {
    let other: Vec<&String> = (chain.marks.iter())
        .filter(|mark| !mark.starts_with("SATURATED"))
        .collect();
    assert!(other.is_empty(), "{at}: {other:?}");
    assert!(
        chain.stats.unwound.is_empty() && chain.stats.overflow == 0,
        "{at}: {:?}",
        chain.stats.unwound
    );
    assert_eq!(chain.starts, 1, "{at}: the first honest start serves");
}

#[test]
fn a_key_past_its_interval_bound_holds_its_hull_and_each_acknowledged_interval_stays_out_through_cuts_and_a_takeover()
 {
    let (mut hulled, mut armed, mut takeovers, mut cuts) = (0, 0, 0, 0);
    for seed in SEEDS {
        for rates in [CALM, STORE] {
            let at = format!("seed {seed}, store faults {}", rates.store);
            let chain = chain_on(bounded(seed, 120, None), HULLS, (seed, rates, STEPS));
            assert!(chain.marks.is_empty(), "{at}: {:?}", chain.marks);
            only_saturated(&chain, &at);
            let (stats, counts) = (&chain.stats, &chain.stats.counts);
            assert_eq!((counts.saturated, counts.shadowed), ([0, 0], 0), "{at}");
            assert!(
                chain.work.iter().all(|count| *count > 0),
                "{at}: {:?}",
                chain.work
            );
            assert!(counts.acks > 20 && counts.stale > 0 && counts.gaps > 0);
            hulled += counts.collateral[0];
            armed += stats.armed;
            takeovers += stats.takeovers;
            cuts += stats.cuts;
        }
    }
    assert!(
        hulled > 0 && armed > 50 && takeovers > 0 && cuts > 0,
        "{hulled} {armed} {takeovers} {cuts}"
    );
}

#[test]
fn a_page_past_its_cap_is_written_saturated_and_no_covered_version_returns_under_store_faults() {
    let (mut pages, mut shadowed, mut barred, mut armed) = (0, 0, 0, 0);
    for seed in SEEDS {
        for rates in [CALM, STORE] {
            let at = format!("seed {seed}, store faults {}", rates.store);
            let chain = chain_on(bounded(seed, 24, None), SPANS, (seed, rates, STEPS));
            only_saturated(&chain, &at);
            let (stats, counts) = (&chain.stats, &chain.stats.counts);
            pages += counts.saturated[0];
            shadowed += counts.shadowed;
            barred += counts.collateral[1];
            armed += stats.armed;
            assert_eq!(stats.rejected, 0, "{at}");
        }
    }
    assert!(
        pages > 0 && shadowed > 0 && barred > 0 && armed > 50,
        "{pages} {shadowed} {barred} {armed}"
    );
}

#[test]
fn a_store_size_rejection_is_answered_by_a_saturated_write_that_carries_each_acknowledged_interval()
{
    let mut at_publish = 0;
    let stormy = [15, 17, 18].map(|seed| (seed, STORE));
    let chains = (SEEDS.iter()).flat_map(|seed| [(*seed, CALM), (*seed, STORE)]);
    for (seed, rates) in chains.chain(stormy) {
        let at = format!("seed {seed}, store faults {}", rates.store);
        let chain = chain_on(bounded(seed, 40, Some(12)), SPANS, (seed, rates, STEPS));
        only_saturated(&chain, &at);
        let (stats, counts) = (&chain.stats, &chain.stats.counts);
        assert!(stats.rejected > 0, "{at}: the store rejects a page");
        assert!(
            counts.saturated[0] > 0 && counts.collateral[1] > 0,
            "{at}: {:?} {:?}",
            counts.saturated,
            counts.collateral
        );
        at_publish += refused(counts, "publish Superseded, unnamed");
    }
    assert!(
        at_publish > 0,
        "a FILL received ahead of another key's saturating write ends refused at its publish"
    );
}

#[test]
fn a_shard_whose_pages_saturate_admits_no_fill_on_either_host_and_its_row_fires_at_half_the_pages()
{
    const PAGES: usize = 8;
    for seed in SEEDS {
        let mut site = paged(seed, Some(PAGES as u16), 8, None);
        let (mut quiet, mut left_out, mut known) = (0, 0, 0);
        let mut still = 0;
        let mut owed = 0;
        for tenure in 0..30 {
            let at = format!("seed {seed}, tenure {tenure}");
            let full = known == PAGES;
            let lived = lived(&mut site, SPANS, &at);
            assert!(lived.marks.is_empty(), "{at}: {:?}", lived.marks);
            let counts = &lived.counts;
            if owed > 0 && lived.warm.1 > 0 {
                left_out += 1;
            }
            owed = counts.shadowed;
            still += counts.barred_hits;
            known = counts.saturated[0];
            if (1..PAGES / 2).contains(&known) {
                assert!(!fires(&lived), "{at}: {:?}", lived.rows);
                quiet += u64::from(counts.collateral[1] > 0);
            }
            if !full {
                continue;
            }
            assert_eq!((lived.served, counts.fills), (0, 0), "{at}");
            assert!(counts.acks > 0 && counts.collateral[1] > 10, "{at}");
            assert!(fires(&lived), "{at}: {:?}", lived.rows);
            if site.standby {
                break;
            }
            site.take_over().expect("the standby's takeover");
        }
        assert!(site.standby, "seed {seed}: every page saturates");
        assert_eq!(site.book.saturated_at.len(), PAGES, "seed {seed}");
        let (acks, keys) = site.book.saturated_at[0];
        assert!(acks >= 9 && keys >= 3, "seed {seed}: {acks} {keys}");
        assert!(
            quiet > 0 && left_out > 0 && still > 0,
            "seed {seed}: FILLs refused on a saturated page with no row, its objects served to the tenure's end and left out by the next load: {quiet} {left_out} {still}"
        );
    }
}

#[test]
fn control_the_planted_defects_of_the_coverage_are_marked_on_hulls_and_saturated_pages() {
    for (entries, shape) in [(120, HULLS), (24, SPANS)] {
        for seed in SEEDS {
            let _plant = planted(shrinks);
            let chain = chain_on(bounded(seed, entries, None), shape, (seed, CALM, STEPS));
            let kinds = kinds(&chain);
            assert!(
                kinds.contains("ADMITTED") || kinds.contains("COVERED"),
                "seed {seed}, {entries} entries: a coverage write that drops the page's entries: {kinds:?}"
            );
        }
        let acknowledged: Vec<u64> = (1..=15)
            .filter(|seed| {
                let _plant = planted(acks_unknown);
                let site = bounded(*seed, entries, None);
                let kinds = kinds(&chain_on(site, shape, (*seed, STORE, STEPS)));
                kinds.contains("ADMITTED") || kinds.contains("COVERED")
            })
            .collect();
        assert!(
            acknowledged.len() >= 2,
            "{entries} entries: an INVALIDATE acknowledged on an unknown page write: {acknowledged:?}"
        );
    }
}

#[test]
fn the_ledger_keeps_the_widest_intervals_and_reads_the_stored_page() {
    let mut spans = Vec::new();
    for interval in [(3, 5), (4, 4), (9, 9), (2, 6), (9, 12)] {
        span(&mut spans, interval);
    }
    assert_eq!(spans, [(2, 6), (9, 12)]);
    assert_eq!(within(Some(&spans), 6), Some((2, 6)));
    assert_eq!(within(Some(&spans), 7), None);
    assert_eq!((top(Some(&spans)), top(None)), (Some(12), None));
    let site = bounded(1, 8, None);
    assert!(!stored_excludes(&site.volume.0, 1, 7));
}
