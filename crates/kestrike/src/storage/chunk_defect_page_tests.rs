//! A populated chunk whose range check the kernel refuses is queried
//! one page at a time in page order, the first defective page is reported at
//! the chunk's first page plus its index within the chunk, and no page after
//! it is queried.
//!
//! Each test initializes a storage whose control mapping is longer than one
//! residency chunk of 1024 pages on the heap test platform, so the mapping's
//! second chunk starts at page 1024. The platform's script refuses that
//! chunk's range check with EIO and answers one page of it with a node outside
//! the mask or a failed query; the sibling refuses the same range check and
//! answers every page with node 0. The tests read the error and the platform's
//! call log, compute what they saw into plain values, let the fixture go, and
//! assert last. The expected page is this file's own arithmetic on the page it
//! scripted.
//!
//! The configuration repeats the private `wide` fixture of `storage::init`'s
//! tests.

use super::config::StorageConfig;
use super::init::InitError;
use super::mapping::Region;
use super::os::OsCode;
use super::owner::Storage;
use super::placement::{NodeMask, PlacementConfig};
use super::test_platform::{Fail, Op, TestPlatform};
use super::volume::VolumeConfig;

const PAGE: usize = 4096;

/// Pages of one residency chunk, as `storage::init` states them.
const CHUNK_PAGES: usize = 1024;

/// Slots that lay the control mapping out over more than one chunk and at most two.
const SLOTS: usize = 70_000;

/// What one initialization left in the platform's log, and its outcome.
struct Seen {
    outcome: Result<usize, InitError>,
    /// The control mapping's base and extent, the second range mapped.
    control: (usize, usize),
    /// The range checks made on the control mapping, in call order.
    checks: Vec<(usize, usize)>,
    /// Every page node query, in call order.
    queries: Vec<(usize, usize)>,
}

#[unit_fixture]
/// Initializes a storage of `SLOTS` slots bound to node 0 on a heap platform after `script` armed it. The outcome
/// is the pages the control mapping verified, or the initialization's error.
fn initialize(script: impl FnOnce(&TestPlatform)) -> Seen {
    let nodes = NodeMask::from_nodes(&[0]).expect("premise: node 0 forms a mask");
    let config = StorageConfig {
        page_size: PAGE,
        engine_budget: 1 << 30,
        body_cap: 60,
        metadata_cap: Some(4),
        lease_limit: 1024,
        object_rights: 64,
        reader_limit: 4,
        volume: VolumeConfig {
            nodes,
            ..super::test_volume(8 * PAGE, SLOTS)
        },
    };
    let validated = config
        .validate()
        .expect("premise: the wide configuration validates");
    let platform = TestPlatform::heap(PAGE);
    let log = platform.log();
    script(&platform);
    let placement = PlacementConfig { control_home: 0 };
    let outcome = Storage::initialize(&validated, &placement, platform)
        .map(|storage| {
            storage
                .pool_report()
                .expect("premise: an initialized storage reports its pool")
                .control_placement
                .pages_verified
        })
        .map_err(|failure| failure.error);
    let control = *log
        .ranges(Op::Map)
        .get(1)
        .expect("premise: the initialization mapped the control region second");
    let inside = |range: &(usize, usize)| (control.0..control.0 + control.1).contains(&range.0);
    Seen {
        outcome,
        control,
        checks: log
            .ranges(Op::CheckBound)
            .into_iter()
            .filter(inside)
            .collect(),
        queries: log.ranges(Op::PageNode),
    }
}

#[unit_fixture]
/// The premises every test rests on: the control mapping holds more than one chunk and at most two, and the
/// last range check made on it covers its second chunk, from page 1024 to its end.
fn premises(seen: &Seen) {
    let (base, extent) = seen.control;
    let pages = extent / PAGE;
    assert!(
        extent.is_multiple_of(PAGE) && pages > CHUNK_PAGES && pages <= 2 * CHUNK_PAGES,
        "premise: the control mapping of {pages} pages is longer than one chunk and at most two"
    );
    let second = (base + CHUNK_PAGES * PAGE, extent - CHUNK_PAGES * PAGE);
    assert_eq!(
        seen.checks,
        [(base, CHUNK_PAGES * PAGE), second],
        "premise: the control mapping is range-checked one chunk at a time, the second chunk last"
    );
}

#[unit_fixture]
/// The queries of the second chunk's pages `0..=last`, one each, in page order.
fn pages_through(seen: &Seen, last: usize) -> Vec<(usize, usize)> {
    (0..=last)
        .map(|index| (seen.control.0 + (CHUNK_PAGES + index) * PAGE, PAGE))
        .collect()
}

#[unit_fixture]
/// A page answer for every page of a two-chunk mapping, node 0 except `answer` at the second chunk's page `index`.
fn answers(index: usize, answer: i32) -> Vec<i32> {
    let mut nodes = vec![0i32; 2 * CHUNK_PAGES];
    nodes[CHUNK_PAGES + index] = answer;
    nodes
}

#[test]
fn a_page_outside_the_mask_in_a_refused_second_chunk_is_reported_at_its_page_in_the_mapping() {
    // Page 37 of the second chunk sits on node 1; the mask holds node 0 alone.
    const INDEX: usize = 37;
    let seen = initialize(|platform| platform.fake_page_nodes(answers(INDEX, 1)));
    premises(&seen);
    let expected_queries = pages_through(&seen, INDEX);
    let Seen {
        outcome, queries, ..
    } = seen;
    assert_eq!(
        outcome,
        Err(InitError::WrongNode {
            region: Region::Control,
            page: CHUNK_PAGES + INDEX,
            node: 1,
        }),
        "the first defective page is reported at `first_page` plus its index within the chunk"
    );
    assert_eq!(
        queries, expected_queries,
        "one node query per page of the refused chunk in page order, and none after the defective page"
    );
}

#[test]
fn a_failed_node_query_in_a_refused_second_chunk_is_reported_at_its_page_in_the_mapping() {
    // The node query of page 5 of the second chunk fails with EFAULT.
    const INDEX: usize = 5;
    let seen = initialize(|platform| platform.fake_page_nodes(answers(INDEX, -libc::EFAULT)));
    premises(&seen);
    let expected_queries = pages_through(&seen, INDEX);
    let Seen {
        outcome, queries, ..
    } = seen;
    assert_eq!(
        outcome,
        Err(InitError::PageStatusError {
            region: Region::Control,
            page: CHUNK_PAGES + INDEX,
            code: OsCode(libc::EFAULT),
        }),
        "the first defective page is reported at `first_page` plus its index within the chunk"
    );
    assert_eq!(
        queries, expected_queries,
        "one node query per page of the refused chunk in page order, and none after the defective page"
    );
}

/// The sibling: the same refusal of the second chunk's range check with every page on node 0.
#[test]
fn a_refused_second_chunk_without_a_defect_initializes_with_one_query_per_page() {
    // The third range check of the initialization is the control mapping's second chunk: the root mapping's
    // one page is checked first.
    let seen = initialize(|platform| {
        platform.fail_at(Fail {
            op: Op::CheckBound,
            ordinal: 3,
            code: OsCode(libc::EIO),
            region: None,
        });
    });
    premises(&seen);
    let pages = seen.control.1 / PAGE;
    let expected_queries = pages_through(&seen, pages - CHUNK_PAGES - 1);
    let Seen {
        outcome, queries, ..
    } = seen;
    assert_eq!(
        outcome,
        Ok(pages),
        "a refused chunk whose pages all sit on the mask's nodes verifies"
    );
    assert_eq!(
        queries, expected_queries,
        "only if the range check refuses, one node query per page of that chunk in page order"
    );
}
