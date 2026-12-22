//! The first defective page of a refused chunk is reported at `first_page` plus its index within the chunk, and
//! no page after it is queried.
//!
//! Both callers of `verify_chunk` run on the heap platform with scripted page-node answers
//! (`TestPlatform::fake_page_nodes`). The scripted platform refuses the range check of a chunk that holds an
//! answer off the mask, so the chunk settles page by page. Storage initialization verifies a control mapping of
//! two chunks of `RESIDENCY_CHUNK_PAGES` pages, and the buffer arena verifies three 2 MiB backing pages, one per
//! chunk. Each defect lies in a chunk after the first, where the page's index in the mapping differs from its
//! index in the chunk.
//!
//! What a test needs of its fixture is asserted apart from what it tests, each under the word "premise": a
//! control mapping that does not reach a second chunk, or an initialization that accepts a scripted defect,
//! would test nothing.

use super::device::{BufferArena, BufferConfig, PoolKind, PoolSpec, Released};
use super::init::{InitError, RESIDENCY_CHUNK_PAGES};
use super::mapping::Region;
use super::os::{HugepageSize, OsCode};
use super::placement::{NodeMask, PlacementConfig};
use super::test_platform::{Call, Op, TestPlatform};
use super::{EngineBudget, Storage, StorageConfig, ValidatedConfig, VolumeConfig, test_volume};

const PAGE: usize = 4096;
const TWO_MIB: usize = 2 << 20;
/// The node every mapping is bound to, which the heap platform's topology allows.
const HOME: usize = 0;
/// A node off the mask.
const AWAY: usize = 1;
/// The error number a scripted failed query carries.
const QUERY_ERROR: i32 = 5;

fn mask() -> NodeMask {
    NodeMask::from_nodes(&[HOME]).expect("premise: node zero fits a mask")
}

/// A storage configuration of 70,000 slots, whose control mapping is longer than one chunk of 4 KiB pages.
fn wide() -> ValidatedConfig {
    StorageConfig {
        page_size: PAGE,
        engine_budget: 1 << 30,
        body_cap: 60,
        metadata_cap: Some(4),
        lease_limit: 1024,
        object_rights: 64,
        reader_limit: 4,
        volume: VolumeConfig {
            nodes: mask(),
            ..test_volume(8 * PAGE, 70_000)
        },
    }
    .validate()
    .expect("premise: the configuration is valid")
}

/// What one storage initialization showed: its result, the control mapping's pages, and the control pages whose
/// node it queried, in call order.
struct Shown {
    result: Result<usize, InitError>,
    pages: usize,
    queried: Vec<usize>,
}

#[unit_fixture]
/// Initializes the storage with `answers`, one page-node answer per page of each mapping, repeated past its end;
/// a negative answer is a failed query with that error number. A healthy initialization reports the control
/// pages it verified.
fn initialize(answers: Vec<i32>) -> Shown {
    let platform = TestPlatform::heap(PAGE);
    let log = platform.log();
    platform.fake_page_nodes(answers);
    let placement = PlacementConfig { control_home: HOME };
    let result = match Storage::initialize(&wide(), &placement, platform) {
        Ok(storage) => {
            let report = storage.pool_report();
            drop(storage);
            Ok(report
                .expect("premise: an initialized storage reports its pool")
                .control_placement
                .pages_verified)
        }
        Err(failure) => Err(failure.error),
    };
    let (base, len) = log.ranges(Op::Map)[1];
    let queried: Vec<usize> = log
        .ranges(Op::PageNode)
        .into_iter()
        .map(|(start, unit)| {
            assert!(
                unit == PAGE && (base..base + len).contains(&start),
                "premise: every node query names one page of the control mapping"
            );
            (start - base) / PAGE
        })
        .collect();
    Shown {
        result,
        pages: len / PAGE,
        queried,
    }
}

#[unit_fixture]
/// The control mapping's page count, from an initialization whose every answer is on the mask.
fn control_pages() -> usize {
    let healthy = initialize(vec![HOME as i32]);
    assert!(
        healthy.pages > RESIDENCY_CHUNK_PAGES + 8 && healthy.pages <= 2 * RESIDENCY_CHUNK_PAGES,
        "premise: the control mapping of {} pages ends inside its second chunk",
        healthy.pages
    );
    healthy.pages
}

#[unit_fixture]
/// Answers for a control mapping of `pages` pages: every page on the mask except each `(page, answer)` given.
fn answers(pages: usize, defects: &[(usize, i32)]) -> Vec<i32> {
    let mut answers = vec![HOME as i32; pages];
    for &(page, answer) in defects {
        answers[page] = answer;
    }
    answers
}

/// A sibling of the refusals below: with every answer on the mask the same initialization succeeds, verifies
/// every control page and queries no page's node.
#[test]
fn an_initialization_whose_every_page_answers_on_the_mask_succeeds() {
    let pages = control_pages();
    let shown = initialize(answers(pages, &[]));
    assert_eq!(
        shown.result,
        Ok(pages),
        "the healthy initialization verifies every control page"
    );
    assert!(
        shown.queried.is_empty(),
        "a chunk whose range check passes queries no page"
    );
}

/// An off-mask answer at the first page of the control mapping's second chunk, at its seventh page and at the
/// mapping's last page is reported at that page's index from the start of the mapping, after node queries of the
/// second chunk's pages up to it and of no other page.
#[test]
fn an_off_mask_page_of_the_second_chunk_is_reported_at_its_index_in_the_mapping() {
    let pages = control_pages();
    for page in [RESIDENCY_CHUNK_PAGES, RESIDENCY_CHUNK_PAGES + 6, pages - 1] {
        let shown = initialize(answers(pages, &[(page, AWAY as i32)]));
        assert_eq!(
            shown.result,
            Err(InitError::WrongNode {
                region: Region::Control,
                page,
                node: AWAY,
            }),
            "the off-mask page {page} is reported at its index in the control mapping"
        );
        assert_eq!(
            shown.queried,
            (RESIDENCY_CHUNK_PAGES..=page).collect::<Vec<_>>(),
            "the queries cover the refused chunk through page {page} and stop there"
        );
    }
}

/// Of two off-mask pages in the second chunk the lower is reported, and the upper is never queried.
#[test]
fn the_first_of_two_off_mask_pages_is_reported_and_the_second_is_not_queried() {
    let pages = control_pages();
    let (first, second) = (RESIDENCY_CHUNK_PAGES + 3, RESIDENCY_CHUNK_PAGES + 9);
    let shown = initialize(answers(
        pages,
        &[(first, AWAY as i32), (second, AWAY as i32)],
    ));
    assert_eq!(
        shown.result,
        Err(InitError::WrongNode {
            region: Region::Control,
            page: first,
            node: AWAY,
        }),
        "the first defective page is the one reported, at its index in the mapping"
    );
    assert_eq!(
        shown.queried,
        (RESIDENCY_CHUNK_PAGES..=first).collect::<Vec<_>>(),
        "no page after the first defective one is queried"
    );
}

/// In the first chunk a page's index in the chunk is its index in the mapping: an off-mask answer at page 5 is
/// reported at page 5 after six queries, and the second chunk is never reached.
#[test]
fn an_off_mask_page_of_the_first_chunk_is_reported_at_its_index() {
    let pages = control_pages();
    let shown = initialize(answers(pages, &[(5, AWAY as i32)]));
    assert_eq!(
        shown.result,
        Err(InitError::WrongNode {
            region: Region::Control,
            page: 5,
            node: AWAY,
        }),
        "the off-mask page 5 is reported at its index"
    );
    assert_eq!(
        shown.queried,
        (0..=5).collect::<Vec<_>>(),
        "the queries stop at page 5"
    );
}

/// A failed node query in the second chunk is reported at the page's index in the mapping, and it ends the
/// queries as an off-mask answer does.
#[test]
fn a_failed_query_in_the_second_chunk_is_reported_at_its_index_in_the_mapping() {
    let pages = control_pages();
    let page = RESIDENCY_CHUNK_PAGES + 4;
    let shown = initialize(answers(
        pages,
        &[(page, -QUERY_ERROR), (page + 2, AWAY as i32)],
    ));
    assert_eq!(
        shown.result,
        Err(InitError::PageStatusError {
            region: Region::Control,
            page,
            code: OsCode(QUERY_ERROR),
        }),
        "the page whose query failed is reported at its index in the control mapping"
    );
    assert_eq!(
        shown.queried,
        (RESIDENCY_CHUNK_PAGES..=page).collect::<Vec<_>>(),
        "no page after the failed query is queried"
    );
}

/// 1 MiB, 3 MiB and 4 KiB of buffers: three 2 MiB backing pages.
const POOLS: [PoolSpec; 3] = [
    PoolSpec {
        kind: PoolKind::ReadResponse,
        count: 256,
        buffer_len: 4096,
    },
    PoolSpec {
        kind: PoolKind::ReceiveWrite,
        count: 3,
        buffer_len: 1 << 20,
    },
    PoolSpec {
        kind: PoolKind::Maintenance,
        count: 1,
        buffer_len: 4096,
    },
];
const BACKING_PAGES: usize = 3;

/// What one arena bring-up showed: its result, and the backing pages whose node it queried, in call order.
struct ArenaShown {
    result: Result<usize, InitError>,
    queried: Vec<usize>,
}

#[unit_fixture]
/// Brings the buffer arena up with `answers`, one page-node answer per backing page. A healthy bring-up reports
/// the backing pages it verified and releases the arena.
fn bring_up(answers: [i32; BACKING_PAGES]) -> ArenaShown {
    let platform = TestPlatform::heap(PAGE);
    let log = platform.log();
    platform.fake_page_nodes(answers.to_vec());
    let config = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: mask(),
        pools: &POOLS,
    }
    .validate()
    .expect("premise: the arena configuration is valid");
    let mut budget = EngineBudget::new(1 << 30);
    let result = match BufferArena::initialize(&config, platform, &mut budget) {
        Ok(arena) => {
            let verified = arena.placement().pages_verified;
            assert!(
                matches!(arena.release(), Ok(Released::Complete)),
                "premise: a healthy arena releases its mapping"
            );
            Ok(verified)
        }
        Err(failure) => {
            assert!(
                failure.retained.is_none(),
                "premise: the rollback releases the mapping"
            );
            Err(failure.error)
        }
    };
    let maps = log.calls(Op::MapHuge(HugepageSize::TwoMiB));
    assert_eq!(maps.len(), 1, "premise: the arena maps its backing once");
    let Call { base, len, .. } = maps[0];
    assert_eq!(
        len,
        BACKING_PAGES * TWO_MIB,
        "premise: the backing is three 2 MiB pages"
    );
    let queried: Vec<usize> = log
        .ranges(Op::PageNode)
        .into_iter()
        .map(|(start, unit)| {
            assert!(
                unit == TWO_MIB
                    && (base..base + len).contains(&start)
                    && (start - base).is_multiple_of(TWO_MIB),
                "premise: every node query names one backing page"
            );
            (start - base) / TWO_MIB
        })
        .collect();
    ArenaShown { result, queried }
}

/// A sibling of the arena refusals: with every backing page on the mask the bring-up succeeds, verifies three
/// pages and queries no page's node.
#[test]
fn an_arena_whose_every_backing_page_answers_on_the_mask_comes_up() {
    let shown = bring_up([HOME as i32; BACKING_PAGES]);
    assert_eq!(
        shown.result,
        Ok(BACKING_PAGES),
        "the healthy arena verifies every backing page"
    );
    assert!(
        shown.queried.is_empty(),
        "a backing page whose range check passes is not queried"
    );
}

/// The arena verifies one backing page per chunk. An off-mask answer at backing page 1 or 2 is reported at that
/// page's index from the base, after one node query of that page alone.
#[test]
fn an_off_mask_backing_page_past_the_first_is_reported_at_its_index_from_the_base() {
    for page in 1..BACKING_PAGES {
        let mut answers = [HOME as i32; BACKING_PAGES];
        answers[page] = AWAY as i32;
        let shown = bring_up(answers);
        assert_eq!(
            shown.result,
            Err(InitError::WrongNode {
                region: Region::Buffers,
                page,
                node: AWAY,
            }),
            "the off-mask backing page {page} is reported at its index from the base"
        );
        assert_eq!(
            shown.queried,
            [page],
            "the refused page is queried once and no page after it"
        );
    }
}

/// Of two off-mask backing pages the lower is reported and the upper is never checked; a failed query at backing
/// page 2 is reported at page 2.
#[test]
fn the_first_defective_backing_page_is_reported_and_no_later_page_is_queried() {
    let shown = bring_up([HOME as i32, AWAY as i32, AWAY as i32]);
    assert_eq!(
        shown.result,
        Err(InitError::WrongNode {
            region: Region::Buffers,
            page: 1,
            node: AWAY,
        }),
        "the first defective backing page is the one reported"
    );
    assert_eq!(
        shown.queried,
        [1],
        "no backing page after the first defective one is queried"
    );

    let shown = bring_up([HOME as i32, HOME as i32, -QUERY_ERROR]);
    assert_eq!(
        shown.result,
        Err(InitError::PageStatusError {
            region: Region::Buffers,
            page: 2,
            code: OsCode(QUERY_ERROR),
        }),
        "the backing page whose query failed is reported at its index from the base"
    );
    assert_eq!(shown.queried, [2], "the failed query is the only one");
}
