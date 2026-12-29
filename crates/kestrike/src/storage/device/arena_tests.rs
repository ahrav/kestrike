//! Tests verify arena bring-up, rollback, and release through the recording
//! platform's call log. Heap-backed tests run the production sequence over
//! zeroed, hugepage-aligned heap memory; the ignored native tests need a host
//! with reserved hugepages and run only with `--ignored hugepage`. The two
//! cases of the fork advice compare readings of the host's 2 MiB pool, which
//! the lock below does not keep from another process or from a hugepage case
//! of another module: they need a pool with no other user while they run, so
//! run each by its exact name with `--test-threads=1`.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::os::fd::AsRawFd;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use super::super::area_listing::assert_on_every_area;
use super::super::finalize::Finalization;
use super::super::init::{InitError, InitPhase};
use super::super::ledger::{EngineBudget, EngineBudgetExceeded};
use super::super::mapping::{Region, RetainedMapping};
use super::super::os::{HugepageSize, LinuxPlatform, OsCode, Platform};
use super::super::owner::Storage;
use super::super::placement::{NodeMask, PlacementConfig, PlacementError};
use super::super::publish_tests::{index_config, storage_config};
use super::super::test_platform::{Call, Fail, Log, Op, TestPlatform, finalize};
use super::{ArenaFailure, BufferArena, BufferConfig, PoolKind, PoolSpec, Pools, Released};
use crate::exact_child::{self, ExactChild, Outcome};

const MIB: usize = 1 << 20;
const TWO_MIB: usize = 2 * MIB;
const BASE_PAGE: usize = 4096;

/// 1 MiB + 1 MiB + 4 KiB of buffers: two 2 MiB backing pages, the second
/// holding one buffer unit and a tail of 2 MiB less 4 KiB.
const POOLS: [PoolSpec; 3] = [
    PoolSpec {
        kind: PoolKind::ReadResponse,
        count: 256,
        buffer_len: 4096,
    },
    PoolSpec {
        kind: PoolKind::ReceiveWrite,
        count: 1,
        buffer_len: 1 << 20,
    },
    PoolSpec {
        kind: PoolKind::Maintenance,
        count: 1,
        buffer_len: 4096,
    },
];
const BACKING: usize = 2 * TWO_MIB;
/// The one allocation the pools share: two 8-byte reference counts, then the pools.
const SHARED: usize = 16 + size_of::<Pools>();
/// Pool metadata for the fixture's 258 buffers: the shared allocation, and a 16-byte record and a 4-byte free-stack entry each.
const METADATA: usize = SHARED + 258 * 20;
/// Everything initialization charges for the fixture.
const CHARGE: usize = BACKING + METADATA;

fn node_mask(nodes: &[usize]) -> NodeMask {
    NodeMask::from_nodes(nodes).unwrap()
}

fn config(nodes: NodeMask) -> BufferConfig<'static> {
    BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes,
        pools: &POOLS,
    }
}

fn heap() -> (TestPlatform, Log) {
    let platform = TestPlatform::heap(BASE_PAGE);
    let log = platform.log();
    (platform, log)
}

/// A budget that already carries an unrelated charge, so a test can tell a
/// written budget from a replaced one.
fn budget(headroom: usize) -> EngineBudget {
    let mut budget = EngineBudget::new(1000 + headroom);
    budget.charge(1000).unwrap();
    budget
}

fn call(op: Op, base: usize, len: usize) -> Call {
    Call { op, base, len }
}

/// The complete successful bring-up of a `backing`-byte arena at `base` on a
/// platform whose base page is `base_page` bytes.
fn bring_up_log(base: usize, backing: usize, base_page: usize) -> Vec<Call> {
    let mut calls = vec![
        call(Op::PageSize, 0, 0),
        call(Op::Topology, 0, 0),
        call(Op::MapHuge(HugepageSize::TwoMiB), base, backing),
        call(Op::AdviseDontFork, base, backing),
        call(Op::Bind, base, backing),
        call(Op::Protect, base, backing),
    ];
    for page in 0..backing / TWO_MIB {
        let start = base + page * TWO_MIB;
        calls.extend([
            call(Op::Populate, start, TWO_MIB),
            call(Op::Residency, start, base_page),
            call(Op::CheckBound, start, TWO_MIB),
        ]);
    }
    calls
}

fn mapped_base(log: &Log) -> usize {
    let mapped = log.mapped();
    assert_eq!(mapped.len(), 1, "{:?}", log.all());
    mapped[0].0
}

#[test]
fn heap_initialization_logs_the_hugepage_sequence_and_charges_the_backing() {
    for base_page in [BASE_PAGE, 64 * 1024] {
        let platform = TestPlatform::heap(base_page);
        let log = platform.log();
        let validated = config(node_mask(&[0])).validate().unwrap();
        let mut budget = budget(CHARGE);
        let arena = BufferArena::initialize(&validated, platform, &mut budget).unwrap();
        let base = mapped_base(&log);
        assert_eq!(
            log.all(),
            bring_up_log(base, BACKING, base_page),
            "base page {base_page}"
        );
        assert!(log.calls(Op::AdviseHuge).is_empty());
        assert!(log.calls(Op::AdviseNormal).is_empty());
        assert_eq!(budget.used(), 1000 + CHARGE);
        assert_eq!(budget.limit(), 1000 + CHARGE);
        assert_eq!(validated.charge(), CHARGE, "the charge query");

        let placement = arena.placement();
        assert_eq!(placement.nodes, node_mask(&[0]));
        assert_eq!(placement.pages_verified, 2);
        let backing = arena.backing();
        assert_eq!(backing.base().as_ptr().addr(), base);
        assert_eq!(backing.extent(), BACKING);
        assert_eq!(backing.hugepage(), HugepageSize::TwoMiB);
        assert_eq!(arena.config(), &validated);

        assert_eq!(arena.release().unwrap(), Released::Complete);
        assert_eq!(log.ranges(Op::Unmap), [(base, BACKING)]);
        assert_eq!(
            log.all().len(),
            bring_up_log(base, BACKING, base_page).len() + 1
        );
    }
}

/// The platform maps the backing; the heap holds the pool metadata.
#[test]
fn heap_initialization_allocates_exactly_the_metadata_it_charges() {
    let (platform, _log) = heap();
    let validated = config(node_mask(&[0])).validate().unwrap();
    let mut budget = EngineBudget::new(CHARGE);
    let (arena, charged, allocated) = crate::instrument::charged(&mut budget, |budget| {
        BufferArena::initialize(&validated, platform, budget)
    });
    let arena = arena.unwrap();
    assert_eq!(
        (charged, allocated),
        (CHARGE, CHARGE - BACKING),
        "(bytes charged, heap bytes allocated)"
    );
    assert_eq!(arena.release().unwrap(), Released::Complete);
}

/// Every byte of the backing reads as zero after bring-up, and a pattern
/// written at the first and last byte of each backing page reads back.
#[test]
fn heap_backing_is_zeroed_and_writable_end_to_end() {
    let (platform, _log) = heap();
    let validated = config(node_mask(&[0])).validate().unwrap();
    let arena =
        BufferArena::initialize(&validated, platform, &mut EngineBudget::new(CHARGE)).unwrap();
    let base = arena.backing().base();
    // SAFETY: the arena owns the populated, writable backing and no other
    // path touches it during this test; the slice ends before the writes.
    unsafe {
        let bytes = std::slice::from_raw_parts(base.as_ptr(), BACKING);
        assert!(bytes.iter().all(|byte| *byte == 0));
        for page in 0..BACKING / TWO_MIB {
            for offset in [page * TWO_MIB, (page + 1) * TWO_MIB - 1] {
                base.add(offset).write(0xA5);
                assert_eq!(base.add(offset).read(), 0xA5);
            }
        }
    }
    assert_eq!(arena.release().unwrap(), Released::Complete);
}

#[test]
fn refusals_before_mapping_touch_neither_the_kernel_nor_the_budget() {
    let validated = |nodes: &[usize]| config(node_mask(nodes)).validate().unwrap();
    let cases = [
        (
            validated(&[0, 4]),
            CHARGE,
            InitError::Placement(PlacementError::NodeDoesNotExist {
                region: Region::Buffers,
                node: 4,
            }),
        ),
        (
            validated(&[3]),
            CHARGE,
            InitError::Placement(PlacementError::NodeWithoutMemory {
                region: Region::Buffers,
                node: 3,
            }),
        ),
        (
            validated(&[0, 2, 3]),
            CHARGE,
            InitError::Placement(PlacementError::NodeNotAllowed {
                region: Region::Buffers,
                node: 2,
            }),
        ),
        (
            validated(&[0]),
            BACKING - 1,
            InitError::Envelope(EngineBudgetExceeded {
                limit: 1000 + BACKING - 1,
                used: 1000,
                requested: BACKING,
            }),
        ),
        (
            validated(&[0]),
            CHARGE - 1,
            InitError::Envelope(EngineBudgetExceeded {
                limit: 1000 + CHARGE - 1,
                used: 1000 + BACKING,
                requested: METADATA,
            }),
        ),
    ];
    for (validated, headroom, expected) in cases {
        let (platform, log) = heap();
        let mut budget = budget(headroom);
        let before = budget;
        let failure = BufferArena::initialize(&validated, platform, &mut budget).unwrap_err();
        assert_eq!(
            failure,
            ArenaFailure {
                error: expected,
                retained: None
            }
        );
        assert_eq!(budget, before);
        assert_eq!(
            log.all(),
            [call(Op::PageSize, 0, 0), call(Op::Topology, 0, 0)]
        );
    }

    for (op, expected) in [
        (Op::PageSize, InitError::PageSizeUnavailable(OsCode(7))),
        (Op::Topology, InitError::TopologyUnavailable(OsCode(7))),
    ] {
        let (platform, log) = heap();
        platform.fail_at(Fail {
            op,
            ordinal: 1,
            code: OsCode(7),
            region: None,
        });
        let mut budget = budget(CHARGE);
        let before = budget;
        let failure = BufferArena::initialize(&validated(&[0]), platform, &mut budget).unwrap_err();
        assert_eq!(failure.error, expected);
        assert_eq!(failure.retained, None);
        assert_eq!(budget, before);
        assert!(log.mapped().is_empty());
        assert_eq!(log.all().last().unwrap().op, op);
    }
}

/// A failure injected at every kernel call of bring-up, in both backing
/// pages: the mapping is released once at its base and full extent right
/// after the failing call, nothing else runs, and the budget is untouched.
/// A failed map releases nothing.
#[test]
fn a_failure_at_every_phase_releases_the_mapping_once() {
    let cases = [
        (Op::MapHuge(HugepageSize::TwoMiB), 1, InitPhase::Map),
        (Op::AdviseDontFork, 1, InitPhase::ForkExclusion),
        (Op::Bind, 1, InitPhase::Placement),
        (Op::Protect, 1, InitPhase::Protect),
        (Op::Populate, 1, InitPhase::Populate),
        (Op::Residency, 1, InitPhase::VerifyPopulation),
        (Op::CheckBound, 1, InitPhase::VerifyPlacement),
        (Op::Populate, 2, InitPhase::Populate),
        (Op::Residency, 2, InitPhase::VerifyPopulation),
        (Op::CheckBound, 2, InitPhase::VerifyPlacement),
    ];
    for (op, ordinal, phase) in cases {
        let (platform, log) = heap();
        platform.fail_at(Fail {
            op,
            ordinal,
            code: OsCode(90),
            region: None,
        });
        let validated = config(node_mask(&[0])).validate().unwrap();
        let mut budget = budget(CHARGE);
        let before = budget;
        let failure = BufferArena::initialize(&validated, platform, &mut budget).unwrap_err();
        assert_eq!(
            failure,
            ArenaFailure {
                error: InitError::Os {
                    phase,
                    region: Region::Buffers,
                    code: OsCode(90),
                },
                retained: None,
            },
            "{op:?} #{ordinal}"
        );
        assert_eq!(budget, before);
        let all = log.all();
        let failed_at = all
            .iter()
            .enumerate()
            .filter(|(_, c)| c.op == op)
            .nth(ordinal - 1)
            .unwrap()
            .0;
        if phase == InitPhase::Map {
            assert_eq!(all.len(), failed_at + 1);
            assert!(log.mapped().is_empty());
        } else {
            let base = mapped_base(&log);
            assert_eq!(
                all[..failed_at + 1],
                bring_up_log(base, BACKING, BASE_PAGE)[..failed_at + 1]
            );
            assert_eq!(all[failed_at + 1..], [call(Op::Unmap, base, BACKING)]);
        }
    }
}

/// Defects found by verification name the backing page, counted from the
/// base, and end bring-up at that page: its failing call, then one release,
/// with the caller's budget untouched.
#[test]
fn verification_defects_name_the_backing_page_and_roll_back() {
    enum Defect {
        Unpopulated,
        WrongNode,
        StatusError,
    }
    for page in 0..2 {
        for defect in [Defect::Unpopulated, Defect::WrongNode, Defect::StatusError] {
            let (platform, log) = heap();
            let mut answers = vec![0, 0];
            let mut resident = vec![1, 1];
            let expected = match defect {
                Defect::Unpopulated => {
                    resident[page] = 0;
                    InitError::Unpopulated {
                        region: Region::Buffers,
                        page,
                    }
                }
                Defect::WrongNode => {
                    answers[page] = 1;
                    InitError::WrongNode {
                        region: Region::Buffers,
                        page,
                        node: 1,
                    }
                }
                Defect::StatusError => {
                    answers[page] = -5;
                    InitError::PageStatusError {
                        region: Region::Buffers,
                        page,
                        code: OsCode(5),
                    }
                }
            };
            platform.fake_residency(resident);
            platform.fake_page_nodes(answers);
            let validated = config(node_mask(&[0])).validate().unwrap();
            let mut budget = budget(CHARGE);
            let before = budget;
            let failure = BufferArena::initialize(&validated, platform, &mut budget).unwrap_err();
            assert_eq!(failure.error, expected);
            assert_eq!(failure.retained, None);
            assert_eq!(budget, before);
            let base = mapped_base(&log);
            let start = base + page * TWO_MIB;
            let mut calls = bring_up_log(base, BACKING, BASE_PAGE);
            // The log through the page's residency call, then the page's bound
            // check and one node query in its own unit when placement is at
            // fault.
            let residency = call(Op::Residency, start, BASE_PAGE);
            let reached = calls.iter().position(|logged| *logged == residency);
            calls.truncate(reached.unwrap() + 1);
            if !matches!(defect, Defect::Unpopulated) {
                calls.push(call(Op::CheckBound, start, TWO_MIB));
                calls.push(call(Op::PageNode, start, TWO_MIB));
            }
            calls.push(call(Op::Unmap, base, BACKING));
            assert_eq!(log.all(), calls, "page {page}");
        }
    }
}

/// A refused range check makes one node query per backing page it covers,
/// not one per base page; clean answers let bring-up continue.
#[test]
fn a_refused_range_check_queries_once_per_backing_page() {
    let (platform, log) = heap();
    platform.fail_at(Fail {
        op: Op::CheckBound,
        ordinal: 1,
        code: OsCode(libc::EIO),
        region: None,
    });
    let validated = config(node_mask(&[0])).validate().unwrap();
    let arena =
        BufferArena::initialize(&validated, platform, &mut EngineBudget::new(CHARGE)).unwrap();
    let base = mapped_base(&log);
    assert_eq!(log.calls(Op::PageNode), [call(Op::PageNode, base, TWO_MIB)]);
    assert_eq!(arena.placement().pages_verified, 2);
    assert_eq!(arena.release().unwrap(), Released::Complete);
}

/// Bind and every bound check receive exactly the validated mask, and every
/// residency query receives exactly one status byte.
#[test]
fn every_check_uses_the_bound_mask_and_one_status_byte() {
    let (platform, log) = heap();
    platform.fake_page_nodes(vec![1, 1]);
    let validated = config(node_mask(&[1])).validate().unwrap();
    let arena =
        BufferArena::initialize(&validated, platform, &mut EngineBudget::new(CHARGE)).unwrap();
    assert_eq!(
        log.masks(),
        [
            (Op::Bind, node_mask(&[1])),
            (Op::CheckBound, node_mask(&[1])),
            (Op::CheckBound, node_mask(&[1])),
        ]
    );
    assert_eq!(log.status_lens(), [1, 1]);
    assert_eq!(arena.placement().nodes, node_mask(&[1]));
    assert_eq!(arena.release().unwrap(), Released::Complete);
}

#[test]
fn a_misaligned_base_fails_after_mapping_and_releases_once() {
    let (platform, log) = heap();
    platform.misalign_hugepages();
    let validated = config(node_mask(&[0])).validate().unwrap();
    let mut budget = budget(CHARGE);
    let before = budget;
    let failure = BufferArena::initialize(&validated, platform, &mut budget).unwrap_err();
    let base = mapped_base(&log);
    assert_eq!(base % TWO_MIB, BASE_PAGE);
    assert_eq!(
        failure,
        ArenaFailure {
            error: InitError::MisalignedBase {
                region: Region::Buffers,
                base,
                align: TWO_MIB,
            },
            retained: None,
        }
    );
    assert_eq!(budget, before);
    let calls: Vec<Op> = log.all().iter().map(|c| c.op).collect();
    assert_eq!(
        calls,
        [
            Op::PageSize,
            Op::Topology,
            Op::MapHuge(HugepageSize::TwoMiB),
            Op::Unmap
        ]
    );
    assert_eq!(log.ranges(Op::Unmap), [(base, BACKING)]);
}

/// A rollback the kernel refuses is reported with the region, base, length
/// and code it saw, is never retried, and leaves the backing charged to the
/// caller.
#[test]
fn a_refused_rollback_is_retained_and_charged() {
    let (platform, log) = heap();
    for (op, code) in [(Op::Populate, OsCode(90)), (Op::Unmap, OsCode(91))] {
        platform.fail_at(Fail {
            op,
            ordinal: 1,
            code,
            region: None,
        });
    }
    let validated = config(node_mask(&[0])).validate().unwrap();
    let mut budget = budget(CHARGE);
    let failure = BufferArena::initialize(&validated, platform, &mut budget).unwrap_err();
    let base = mapped_base(&log);
    assert_eq!(
        failure,
        ArenaFailure {
            error: InitError::Os {
                phase: InitPhase::Populate,
                region: Region::Buffers,
                code: OsCode(90),
            },
            retained: Some(RetainedMapping {
                region: Region::Buffers,
                base,
                len: BACKING,
                code: OsCode(91),
            }),
        }
    );
    assert_eq!(budget.used(), 1000 + BACKING);
    assert_eq!(log.ranges(Op::Unmap), [(base, BACKING)]);
    assert!(log.calls(Op::Residency).is_empty());
}

#[test]
fn a_refused_release_is_reported_retained() {
    let (platform, log) = heap();
    platform.fail_at(Fail {
        op: Op::Unmap,
        ordinal: 1,
        code: OsCode(92),
        region: None,
    });
    let validated = config(node_mask(&[0])).validate().unwrap();
    let mut budget = budget(CHARGE);
    let arena = BufferArena::initialize(&validated, platform, &mut budget).unwrap();
    let base = mapped_base(&log);
    assert_eq!(
        arena.release().unwrap(),
        Released::Retained(RetainedMapping {
            region: Region::Buffers,
            base,
            len: BACKING,
            code: OsCode(92),
        })
    );
    assert_eq!(log.ranges(Op::Unmap), [(base, BACKING)]);
    assert_eq!(budget.used(), 1000 + CHARGE);
}

#[test]
fn release_refuses_while_a_device_mempool_serves_a_kind() {
    let (platform, log) = heap();
    let validated = config(node_mask(&[0])).validate().unwrap();
    let arena = BufferArena::initialize(&validated, platform, &mut budget(CHARGE)).unwrap();
    assert!(arena.pools().pool(PoolKind::Maintenance).claim_served());
    let blocked = arena.release().unwrap_err();
    assert_eq!(
        blocked.served,
        [
            (PoolKind::ReadResponse, false),
            (PoolKind::ReceiveWrite, false),
            (PoolKind::Maintenance, true),
            (PoolKind::PacketReceive, false),
            (PoolKind::PacketHeader, false),
            (PoolKind::Reservation, false),
            (PoolKind::ReceiveSmall, false)
        ]
    );
    assert!(blocked.held.iter().all(|(_, count)| *count == 0));
    assert!(log.calls(Op::Unmap).is_empty(), "nothing was unmapped");
    let arena = blocked.arena;
    arena.pools().pool(PoolKind::Maintenance).end_served();
    assert_eq!(arena.release().unwrap(), Released::Complete);
}

/// A pool anchor keeps the pools allocated and holds nothing of the backing, so release unmaps while one lives.
#[test]
fn a_pool_anchor_does_not_block_release() {
    let (platform, log) = heap();
    let validated = config(node_mask(&[0])).validate().unwrap();
    let arena = BufferArena::initialize(&validated, platform, &mut budget(CHARGE)).unwrap();
    let base = mapped_base(&log);
    let anchor = arena.pool_anchor(PoolKind::ReadResponse);
    assert_eq!(anchor.owners(), 2, "the arena and the anchor");
    assert_eq!(arena.release().unwrap(), Released::Complete);
    assert_eq!(log.ranges(Op::Unmap), [(base, BACKING)]);
    assert_eq!(
        anchor.owners(),
        1,
        "the anchor keeps the released arena's pools"
    );
}

#[test]
fn dropping_an_unreleased_arena_unmaps_nothing() {
    let (platform, log) = heap();
    let validated = config(node_mask(&[0])).validate().unwrap();
    let arena =
        BufferArena::initialize(&validated, platform, &mut EngineBudget::new(CHARGE)).unwrap();
    drop(arena);
    assert!(log.calls(Op::Unmap).is_empty());
}

#[test]
fn a_refused_map_names_its_pages_their_size_the_nodes_and_the_act_and_another_phase_its_call() {
    let words = |code: i32| std::io::Error::from_raw_os_error(code).to_string();
    for (op, code, nodes, line) in [
        (
            Op::MapHuge(HugepageSize::TwoMiB),
            libc::ENOMEM,
            &[0][..],
            format!(
                "the Map of 2 hugepages of 2 MiB on node 0 failed: {}, as it does where the pages run short \
                 there or this process's hugetlb control group is at its reservation limit \
                 (hugetlb.2MB.rsvd.max); reserve 2 free 2 MiB pages on node 0 beyond the native environment's \
                 draw from the same pool, or raise that limit, and run again",
                words(libc::ENOMEM)
            ),
        ),
        (
            Op::Populate,
            libc::EFAULT,
            &[0, 1][..],
            format!(
                "the Populate of 2 hugepages of 2 MiB on nodes 0, 1 failed: {}, as it does where the pages run \
                 short there or this process's hugetlb control group is at its limit; reserve 2 free 2 MiB pages \
                 on nodes 0, 1 beyond the native environment's draw from the same pool, or raise that limit, and \
                 run again",
                words(libc::EFAULT)
            ),
        ),
        (
            Op::Populate,
            libc::ENOMEM,
            &[0][..],
            format!("the Populate of Buffers failed: {}", words(libc::ENOMEM)),
        ),
        (
            Op::Protect,
            libc::ENOMEM,
            &[0][..],
            format!("the Protect of Buffers failed: {}", words(libc::ENOMEM)),
        ),
        (
            Op::Protect,
            libc::EPERM,
            &[0][..],
            format!("the Protect of Buffers failed: {}", words(libc::EPERM)),
        ),
        (
            Op::AdviseDontFork,
            libc::EINVAL,
            &[0][..],
            format!(
                "the ForkExclusion of Buffers failed: {}",
                words(libc::EINVAL)
            ),
        ),
        (
            Op::AdviseDontFork,
            libc::ENOMEM,
            &[0][..],
            format!(
                "the ForkExclusion of Buffers failed: {}",
                words(libc::ENOMEM)
            ),
        ),
        (
            Op::MapHuge(HugepageSize::TwoMiB),
            libc::EINVAL,
            &[0][..],
            format!("the Map of Buffers failed: {}", words(libc::EINVAL)),
        ),
    ] {
        let (platform, _log) = heap();
        platform.fail_at(Fail {
            op,
            ordinal: 1,
            code: OsCode(code),
            region: None,
        });
        let validated = config(node_mask(nodes)).validate().unwrap();
        let failure =
            BufferArena::initialize(&validated, platform, &mut budget(CHARGE)).unwrap_err();
        assert_eq!(failure.refusal(&validated), line, "{op:?} {code}");
    }
    let envelope = ArenaFailure {
        error: InitError::Envelope(EngineBudgetExceeded {
            limit: 1,
            used: 1,
            requested: 1,
        }),
        retained: Some(RetainedMapping {
            region: Region::Buffers,
            base: 1 << 21,
            len: 1 << 21,
            code: OsCode(libc::EBUSY),
        }),
    };
    let validated = config(node_mask(&[0])).validate().unwrap();
    assert_eq!(
        envelope.refusal(&validated),
        format!(
            "{:?}; arena rollback retained {:?}",
            envelope.error,
            envelope.retained.unwrap()
        )
    );
    let one_gib = BufferConfig {
        hugepage: HugepageSize::OneGiB,
        ..config(node_mask(&[0]))
    }
    .validate()
    .unwrap();
    let short = ArenaFailure {
        error: InitError::Os {
            phase: InitPhase::Map,
            region: Region::Buffers,
            code: OsCode(libc::ENOMEM),
        },
        retained: None,
    };
    assert_eq!(
        short.refusal(&one_gib),
        format!(
            "the Map of 1 hugepage of 1 GiB on node 0 failed: {}, as it does where the pages run short there or \
             this process's hugetlb control group is at its reservation limit (hugetlb.1GB.rsvd.max); reserve \
             1 free 1 GiB page on node 0 beyond the native environment's draw from the same pool, or raise \
             that limit, and run again",
            words(libc::ENOMEM)
        )
    );
}

#[test]
fn a_refused_populate_whose_rollback_kept_the_mapping_ends_with_the_mapping_and_no_act() {
    let (platform, log) = heap();
    for (op, code) in [(Op::Populate, libc::EFAULT), (Op::Unmap, libc::EBUSY)] {
        platform.fail_at(Fail {
            op,
            ordinal: 1,
            code: OsCode(code),
            region: None,
        });
    }
    let validated = config(node_mask(&[0])).validate().unwrap();
    let failure = BufferArena::initialize(&validated, platform, &mut budget(CHARGE)).unwrap_err();
    let base = mapped_base(&log);
    assert_eq!(
        failure.refusal(&validated),
        format!(
            "the Populate of 2 hugepages of 2 MiB on node 0 failed: {}, as it does where the pages run short \
             there or this process's hugetlb control group is at its limit; arena rollback retained \
             RetainedMapping {{ region: Buffers, base: {base}, len: 4194304, code: OsCode({}) }}",
            std::io::Error::from_raw_os_error(libc::EFAULT),
            libc::EBUSY
        )
    );
}

/// A 1 GiB configuration maps with its own size and refuses typed; the heap
/// backing never allocates a gigabyte for it.
#[test]
fn a_one_gib_arena_requests_its_page_size_and_refuses_typed() {
    let (platform, log) = heap();
    let one_gib = Op::MapHuge(HugepageSize::OneGiB);
    platform.fail_at(Fail {
        op: one_gib,
        ordinal: 1,
        code: OsCode(libc::EINVAL),
        region: None,
    });
    let validated = BufferConfig {
        hugepage: HugepageSize::OneGiB,
        ..config(node_mask(&[0]))
    }
    .validate()
    .unwrap();
    let mut budget = budget((1 << 30) + METADATA);
    let failure = BufferArena::initialize(&validated, platform, &mut budget).unwrap_err();
    assert_eq!(
        failure.error,
        InitError::Os {
            phase: InitPhase::Map,
            region: Region::Buffers,
            code: OsCode(libc::EINVAL),
        }
    );
    assert_eq!(log.calls(one_gib), [call(one_gib, 0, 1 << 30)]);
    assert!(log.calls(Op::Unmap).is_empty());
    assert_eq!(budget.used(), 1000);
}

/// Host facts for the 2 MiB hugepage pool, read from sysfs and printed so
/// every native run records the host it had.
#[derive(Debug)]
struct HugepageHost {
    kernel: String,
    total: usize,
    free: usize,
    /// The pool's overcommit limit as sysfs gave it, or `None` where the attribute did not read as a count.
    overcommit: Option<usize>,
    free_by_node: Vec<(usize, usize)>,
    /// Whether the kernel supports 1 GiB hugepages at all, and if so the
    /// size of its persistent pool.
    one_gib_pool: Option<usize>,
}

const ONE_GIB_POOL: &str = "/sys/kernel/mm/hugepages/hugepages-1048576kB";
const TWO_MIB_POOL: &str = "/sys/kernel/mm/hugepages/hugepages-2048kB";

/// Native tests share the host's hugepage pools, so one test's reservation
/// would change another's preconditions; each holds this for its whole run.
static NATIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn read_count(path: &str) -> Option<usize> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Takes the native-test lock, then samples the host.
fn hugepage_host() -> (std::sync::MutexGuard<'static, ()>, HugepageHost) {
    let guard = NATIVE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let pool = TWO_MIB_POOL;
    let allowed = LinuxPlatform.topology().unwrap().allowed;
    let free_by_node = allowed
        .nodes()
        .map(|node| {
            let path = format!(
                "/sys/devices/system/node/node{node}/hugepages/hugepages-2048kB/free_hugepages"
            );
            (node, read_count(&path).unwrap_or(0))
        })
        .collect();
    // SAFETY: `uname` fills the struct it is given and reads nothing else.
    let kernel = unsafe {
        let mut name: libc::utsname = std::mem::zeroed();
        assert_eq!(libc::uname(&mut name), 0);
        std::ffi::CStr::from_ptr(name.release.as_ptr())
            .to_string_lossy()
            .into_owned()
    };
    let host = HugepageHost {
        kernel,
        total: read_count(&format!("{pool}/nr_hugepages")).unwrap_or(0),
        free: read_count(&format!("{pool}/free_hugepages")).unwrap_or(0),
        overcommit: read_count(&format!("{pool}/nr_overcommit_hugepages")),
        free_by_node,
        one_gib_pool: std::fs::exists(ONE_GIB_POOL)
            .unwrap()
            .then(|| read_count(&format!("{ONE_GIB_POOL}/nr_hugepages")).unwrap()),
    };
    eprintln!(
        "hugepage host: kernel {}, nr_hugepages {}, free {}, nr_overcommit_hugepages {:?}, free by node {:?}, 1 GiB pool {:?}",
        host.kernel, host.total, host.free, host.overcommit, host.free_by_node, host.one_gib_pool
    );
    (guard, host)
}

/// Fails, loudly, on a host that cannot exercise the claim, so an unmet
/// precondition is never reported as a pass.
fn require(met: bool, what: &str, host: &HugepageHost) {
    assert!(
        met,
        "hugepage host precondition unmet: {what}; host {host:?}"
    );
}

/// Metadata charged for [`native_pools`] over `pages` backing pages: the shared allocation, and 512 buffers per page, 20 bytes each.
fn native_metadata(pages: usize) -> usize {
    SHARED + pages * 512 * 20
}

/// Three pools that fill exactly `pages` 2 MiB backing pages.
fn native_pools(pages: usize) -> [PoolSpec; 3] {
    let unit = |kind| PoolSpec {
        kind,
        count: 1,
        buffer_len: 4096,
    };
    [
        PoolSpec {
            count: u32::try_from(pages * 512 - 2).unwrap(),
            ..unit(PoolKind::ReadResponse)
        },
        unit(PoolKind::ReceiveWrite),
        unit(PoolKind::Maintenance),
    ]
}

fn native_config(nodes: NodeMask, pools: &[PoolSpec]) -> BufferConfig<'_> {
    BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes,
        pools,
    }
}

#[test]
#[ignore = "needs reserved 2 MiB hugepages"]
fn native_hugepage_arena_initializes_reports_placement_and_releases() {
    let (_native, host) = hugepage_host();
    require(
        host.overcommit == Some(0),
        "nr_overcommit_hugepages = 0",
        &host,
    );
    let node = host.free_by_node.iter().find(|(_, free)| *free >= 2);
    require(
        node.is_some(),
        "an allowed node with 2 free hugepages",
        &host,
    );
    let node = node.unwrap().0;
    let base_page = LinuxPlatform.page_size().unwrap();
    // An owner's indexed storage ahead of its arena, as the product initializes the two, at the runtime's
    // page size and on the node the arena takes. It records on a platform of its own, since the arena
    // platform's whole log is compared with the bring-up sequence below.
    let mut owner_config = storage_config(8);
    owner_config.page_size = base_page;
    owner_config.volume.nodes = node_mask(&[node]);
    let owner_config = owner_config.validate().unwrap();
    let index = index_config(&[8], (1, 1), 1)
        .validate(&owner_config)
        .unwrap();
    let storage_platform = TestPlatform::linux();
    let storage_log = storage_platform.log();
    let mut storage = Storage::initialize_indexed(
        &owner_config,
        index,
        &PlacementConfig { control_home: node },
        storage_platform,
    )
    .unwrap();
    let pools = native_pools(2);
    let validated = native_config(node_mask(&[node]), &pools)
        .validate()
        .unwrap();
    let platform = TestPlatform::linux();
    let log = platform.log();
    let mut budget = EngineBudget::new(usize::MAX);
    let arena = BufferArena::initialize(&validated, platform, &mut budget).unwrap();
    let base = mapped_base(&log);
    assert_eq!(base % TWO_MIB, 0);
    assert_eq!(log.all(), bring_up_log(base, 2 * TWO_MIB, base_page));
    assert_eq!(budget.used(), 2 * TWO_MIB + native_metadata(2));
    let placement = arena.placement();
    assert_eq!(placement.nodes, node_mask(&[node]));
    assert_eq!(placement.pages_verified, 2);
    // Independent residency witness: every base page of the backing is
    // resident, read through a call the arena never makes.
    let mut status = vec![0u8; 2 * TWO_MIB / base_page];
    // SAFETY: the arena owns the live backing; `status` holds one byte per
    // base page of it.
    let result = unsafe {
        libc::mincore(
            arena.backing().base().as_ptr().cast(),
            2 * TWO_MIB,
            status.as_mut_ptr(),
        )
    };
    assert_eq!(result, 0);
    assert!(status.iter().all(|byte| byte & 1 == 1));
    // The kernel's listing while the owner's four mappings are live. Each area over the storage's root,
    // control and index, three ordinary anonymous mappings, and each area over the arena's backing carries
    // `VM_DONTDUMP` (`dd`), which the mapping call's advice set. The areas over the backing are hugetlb
    // areas (`ht`) as well.
    let ordinary = storage_log.ranges(Op::Map);
    assert_eq!(ordinary.len(), 3, "the root, the control and the index");
    for (name, range) in ["root", "control", "index"].into_iter().zip(ordinary) {
        assert_on_every_area(name, range, &["dd"]);
    }
    assert_on_every_area("arena", (base, 2 * TWO_MIB), &["dd", "ht"]);
    assert_eq!(arena.release().unwrap(), Released::Complete);
    assert_eq!(log.ranges(Op::Unmap), [(base, 2 * TWO_MIB)]);
    assert_eq!(finalize(&mut storage), Ok(Finalization::Drained));
}

#[test]
#[ignore = "reads the host's 2 MiB hugepage pool"]
fn native_hugepage_request_beyond_the_free_pool_fails_at_map() {
    let (_native, host) = hugepage_host();
    require(
        host.overcommit == Some(0),
        "nr_overcommit_hugepages = 0",
        &host,
    );
    let node = host.free_by_node[0].0;
    let pools = native_pools(host.free + 1);
    let validated = native_config(node_mask(&[node]), &pools)
        .validate()
        .unwrap();
    let platform = TestPlatform::linux();
    let log = platform.log();
    let failure = BufferArena::initialize(&validated, platform, &mut EngineBudget::new(usize::MAX))
        .unwrap_err();
    assert_eq!(
        failure.error,
        InitError::Os {
            phase: InitPhase::Map,
            region: Region::Buffers,
            code: OsCode(libc::ENOMEM),
        }
    );
    assert!(log.calls(Op::Unmap).is_empty());
}

#[test]
#[ignore = "needs a host with no 1 GiB hugepage pool"]
fn native_hugepage_unconfigured_size_fails_at_map() {
    let (_native, host) = hugepage_host();
    // A kernel without 1 GiB support refuses the size itself; one that
    // supports it with an empty pool has no page to reserve.
    let expected = match host.one_gib_pool {
        None => libc::EINVAL,
        Some(pool) => {
            require(pool == 0, "an empty 1 GiB pool", &host);
            libc::ENOMEM
        }
    };
    let node = host.free_by_node[0].0;
    let pools = native_pools(1);
    let validated = BufferConfig {
        hugepage: HugepageSize::OneGiB,
        ..native_config(node_mask(&[node]), &pools)
    }
    .validate()
    .unwrap();
    let platform = TestPlatform::linux();
    let log = platform.log();
    let failure = BufferArena::initialize(&validated, platform, &mut EngineBudget::new(usize::MAX))
        .unwrap_err();
    assert_eq!(
        failure.error,
        InitError::Os {
            phase: InitPhase::Map,
            region: Region::Buffers,
            code: OsCode(expected),
        }
    );
    assert!(log.calls(Op::Unmap).is_empty());
}

/// Hugepages free on another node let the map succeed, but a mask naming a
/// node with none free fails population with a typed error, not a signal.
#[test]
#[ignore = "needs free 2 MiB hugepages on one allowed node and none on another"]
fn native_hugepage_node_shortage_fails_at_populate() {
    let (_native, host) = hugepage_host();
    require(
        host.overcommit == Some(0),
        "nr_overcommit_hugepages = 0",
        &host,
    );
    let empty = host.free_by_node.iter().find(|(_, free)| *free == 0);
    let stocked = host.free_by_node.iter().any(|(_, free)| *free >= 1);
    require(
        empty.is_some() && stocked,
        "one allowed node with free hugepages and one with none",
        &host,
    );
    let node = empty.unwrap().0;
    let has_memory = LinuxPlatform.topology().unwrap().has_memory;
    require(
        has_memory.contains(node),
        "the empty node has memory",
        &host,
    );
    let pools = native_pools(1);
    let validated = native_config(node_mask(&[node]), &pools)
        .validate()
        .unwrap();
    let platform = TestPlatform::linux();
    let log = platform.log();
    let failure = BufferArena::initialize(&validated, platform, &mut EngineBudget::new(usize::MAX))
        .unwrap_err();
    assert!(
        matches!(
            failure.error,
            InitError::Os {
                phase: InitPhase::Populate,
                region: Region::Buffers,
                code: OsCode(libc::EFAULT),
            }
        ),
        "{failure:?}"
    );
    assert_eq!(failure.retained, None);
    assert_eq!(log.ranges(Op::Unmap).len(), 1);
}

#[test]
fn an_arena_over_a_held_start_maps_the_file_named_arena_and_refuses_another_page_size() {
    let scratch = crate::bind::ScratchStart::new("arena-held");
    let start = || scratch.lock.held_start(scratch.pool()).unwrap();
    let validated = config(node_mask(&[0])).validate().unwrap();
    let entries = |held: &crate::bind::HeldMemory| {
        let stands = held.stands().unwrap();
        (stands.files, stands.bytes)
    };

    let early = start().paged(TWO_MIB as u64);
    let (platform, log) = heap();
    let envelope = BufferArena::initialize_held(&validated, &early, platform, &mut budget(0));
    assert!(envelope.is_err() && log.calls(Op::MapHuge(HugepageSize::TwoMiB)).is_empty());
    assert!(
        early.made().is_none(),
        "a refusal ahead of the mapping makes no directory"
    );

    let unpaged = start();
    let (platform, log) = heap();
    let failure = BufferArena::initialize_held(&validated, &unpaged, platform, &mut budget(CHARGE))
        .unwrap_err();
    let unsized_page = ArenaFailure {
        error: InitError::Os {
            phase: InitPhase::Map,
            region: Region::Buffers,
            code: OsCode(libc::EINVAL),
        },
        retained: None,
    };
    assert_eq!(
        failure, unsized_page,
        "a directory that states no hugepage size"
    );
    assert!(log.calls(Op::MapHuge(HugepageSize::TwoMiB)).is_empty());
    assert_eq!(entries(unpaged.made().unwrap()), (0, 0));

    let paged = start().paged(TWO_MIB as u64);
    let (platform, log) = heap();
    let mut charged = budget(CHARGE);
    let arena = BufferArena::initialize_held(&validated, &paged, platform, &mut charged).unwrap();
    let held = paged.made().unwrap();
    assert_ne!(held.path(), unpaged.made().unwrap().path());
    assert_eq!(log.calls(Op::MapHuge(HugepageSize::TwoMiB)).len(), 1);
    assert_eq!(
        log.calls(Op::AdviseDontFork),
        [call(Op::AdviseDontFork, mapped_base(&log), BACKING)],
        "one fork advice, over the range the held mapping returned"
    );
    assert_eq!(entries(held), (1, BACKING as u64));
    assert!(held.path().join(super::arena::ARENA).is_file());
    assert_eq!(arena.release().unwrap(), Released::Complete);
    assert_eq!(
        entries(held),
        (1, BACKING as u64),
        "the file stands behind the unmap"
    );

    let (platform, _) = heap();
    let taken = BufferArena::initialize_held(&validated, &paged, platform, &mut budget(CHARGE));
    let code = OsCode(libc::EEXIST);
    assert!(
        matches!(taken, Err(ArenaFailure { error: InitError::Os { code: found, .. }, .. }) if found == code)
    );
    assert!(!super::arena::ARENA.contains(crate::bind::SWEPT));
}

/// The 2 MiB pool's free and reserved page counts, as sysfs shows them now.
/// They are the host's counts and no arena's: two readings compare only
/// where no other user takes, returns or reserves a 2 MiB page between them.
fn pool_counts() -> (usize, usize) {
    let count = |name: &str| read_count(&format!("{TWO_MIB_POOL}/{name}")).unwrap();
    (count("free_hugepages"), count("resv_hugepages"))
}

/// An allowed node with `pages` free 2 MiB hugepages on a host with no
/// overcommit; a host without one fails the case.
fn node_with_free(host: &HugepageHost, pages: usize) -> usize {
    require(
        host.overcommit == Some(0),
        "nr_overcommit_hugepages = 0",
        host,
    );
    let node = host.free_by_node.iter().find(|(_, free)| *free >= pages);
    let what = format!("an allowed node with {pages} free hugepages");
    require(node.is_some(), &what, host);
    node.unwrap().0
}

/// The fork advice refused over the kernel's own hugepage mapping: the start
/// returns the code with nothing retained and the budget untouched, the
/// release at the mapping's base and full extent is the one call behind the
/// refusal, and the 2 MiB pool's free and reserved counts read as they stood
/// ahead of the map, so every page the start reserved is free again. The
/// double makes the refusal ahead of the binding, so the kernel is given no
/// fork advice here and refuses none: what the case observes of the kernel
/// is the reservation that the rollback's one release returns. The counts
/// are the host's, so the comparison holds on a pool with no other user
/// during the run.
#[test]
#[ignore = "needs 2 free 2 MiB hugepages on one allowed node"]
fn native_hugepage_refused_fork_advice_returns_every_page_to_the_pool() {
    let (_native, host) = hugepage_host();
    let node = node_with_free(&host, 2);
    let pools = native_pools(2);
    let validated = native_config(node_mask(&[node]), &pools)
        .validate()
        .unwrap();
    let platform = TestPlatform::linux();
    let log = platform.log();
    let refused = OsCode(libc::EAGAIN);
    platform.fail_at(Fail {
        op: Op::AdviseDontFork,
        ordinal: 1,
        code: refused,
        region: None,
    });
    let before = pool_counts();
    let mut budget = EngineBudget::new(usize::MAX);
    let failure = BufferArena::initialize(&validated, platform, &mut budget).unwrap_err();
    assert_eq!(
        failure,
        ArenaFailure {
            error: InitError::Os {
                phase: InitPhase::ForkExclusion,
                region: Region::Buffers,
                code: refused,
            },
            retained: None,
        }
    );
    assert_eq!(budget.used(), 0);
    let base = mapped_base(&log);
    let all = log.all();
    assert_eq!(
        all[all.len() - 2..],
        [
            call(Op::AdviseDontFork, base, 2 * TWO_MIB),
            call(Op::Unmap, base, 2 * TWO_MIB)
        ]
    );
    assert_eq!(
        pool_counts(),
        before,
        "(free, reserved) pages of the 2 MiB pool"
    );
}

/// The frame of each of `pages` 2 MiB backing pages from `base`, read from
/// the process's page map, which holds one 8-byte entry per base page: bit
/// 63 marks a present page and bits 0 to 54 hold its frame number. `None`
/// where an entry is unread, a page is absent, or the kernel shows a zero
/// frame, as it does to a process without `CAP_SYS_ADMIN`.
fn page_frames(base: usize, pages: usize) -> Option<Vec<u64>> {
    use std::os::unix::fs::FileExt;
    const PRESENT: u64 = 1 << 63;
    const FRAME: u64 = (1 << 55) - 1;
    let page_map = std::fs::File::open("/proc/self/pagemap").ok()?;
    let base_page = LinuxPlatform.page_size().ok()?;
    (0..pages)
        .map(|page| {
            let entry_at = (base + page * TWO_MIB) / base_page * size_of::<u64>();
            let mut entry = [0; size_of::<u64>()];
            page_map.read_exact_at(&mut entry, entry_at as u64).ok()?;
            let entry = u64::from_ne_bytes(entry);
            (entry & PRESENT != 0 && entry & FRAME != 0).then_some(entry & FRAME)
        })
        .collect()
}

/// The forked copy's exit code where no backing page's range holds a mapping.
const COPY_HOLDS_NONE: i32 = 10;
/// Its exit code where the kernel answers for a page of the arena's range.
const COPY_HOLDS_THE_ARENA: i32 = 11;
/// Its exit code where a query failed for another reason than an unmapped range.
const COPY_QUERY_FAILED: i32 = 12;
/// Its exit code where it holds a mapping of the range whose page is gone:
/// the kernel found no page for the parent's copy and took the copy's.
const COPY_LOST_ITS_PAGE: i32 = 13;

/// The whole life of the forked copy, which a copy of a threaded process
/// may lead: system calls, a read of `errno` that allocates nothing, and no
/// call that can panic, ended by `_exit`. It stays until the parent closes
/// the pipe, then asks the kernel for the residency of the first base page
/// of each backing page; `ENOMEM` is the kernel's answer for a range that
/// holds no mapping.
fn forked_copy(wake: [libc::c_int; 2], base: NonNull<u8>, pages: usize) -> ! {
    let errno = || std::io::Error::last_os_error().raw_os_error();
    let mut code = COPY_HOLDS_NONE;
    // SAFETY: the copy closes and reads its own copies of the pipe's descriptors, `byte` and `status` are live one-byte buffers for the one byte each call writes, the residency query dereferences no address of the range, and `_exit` ends the copy without an exit handler or a destructor of the parent's image.
    unsafe {
        libc::close(wake[1]);
        let mut byte = 0u8;
        while libc::read(wake[0], (&raw mut byte).cast(), 1) < 0 && errno() == Some(libc::EINTR) {}
        for page in 0..pages {
            let mut status = 0u8;
            let start = base.as_ptr().wrapping_add(page.wrapping_mul(TWO_MIB));
            if libc::mincore(start.cast(), 1, &raw mut status) != 0 {
                if errno() != Some(libc::ENOMEM) {
                    code = COPY_QUERY_FAILED;
                }
            } else if status & 1 == 0 {
                code = COPY_LOST_ITS_PAGE;
            } else {
                code = COPY_HOLDS_THE_ARENA;
            }
        }
        libc::_exit(code)
    }
}

/// The body of the fork case, in the case's own process. It maps an arena as
/// the product does, reads each backing page's frame and the pool's free
/// count, forks a copy that stays alive, writes one byte to each backing
/// page, and reads the frames and the free count again before it lets the
/// copy end. A kernel that shares the arena with the copy serves the
/// parent's write from another frame, which the frames show and which takes
/// one free page a backing page from the pool. The free count is the
/// host's: on a pool with no other user it shows whether the writes drew a
/// page from the pool, and it reads no frame.
fn a_copy_forked_beside_an_arena() {
    crate::exact_child::child_only();
    let (_native, host) = hugepage_host();
    // One page backs the arena, and a kernel that shares it with the copy
    // takes one more at the parent's write, from the pages that are free and
    // that no mapping has reserved; the third is a margin. A kernel that
    // finds no such page takes the copy's page and leaves the parent's frame.
    let node = node_with_free(&host, 3);
    let (free, reserved) = pool_counts();
    require(
        free.saturating_sub(reserved) >= 3,
        "3 free 2 MiB hugepages beyond the reserved ones",
        &host,
    );
    let pools = native_pools(1);
    let validated = native_config(node_mask(&[node]), &pools)
        .validate()
        .unwrap();
    let mut budget = EngineBudget::new(usize::MAX);
    let arena = BufferArena::initialize(&validated, LinuxPlatform, &mut budget).unwrap();
    let base = arena.backing().base();
    let pages = arena.backing().extent() / TWO_MIB;
    let frames = || page_frames(base.as_ptr().addr(), pages);
    let (first, free_first) = (frames(), pool_counts().0);
    let (wake, hold) = std::io::pipe().unwrap();
    // SAFETY: the copy runs `forked_copy` alone, which never returns.
    let copy = unsafe { libc::fork() };
    if copy == 0 {
        forked_copy([wake.as_raw_fd(), hold.as_raw_fd()], base, pages);
    }
    assert!(copy > 0, "fork: {}", std::io::Error::last_os_error());
    for page in 0..pages {
        // SAFETY: the arena owns the populated, writable backing, the offset lies inside it, and no buffer handle refers to its bytes.
        unsafe { base.add(page * TWO_MIB).write_volatile(0xA5) };
    }
    let (second, free_second) = (frames(), pool_counts().0);
    drop((wake, hold));
    let mut status = 0;
    // SAFETY: `status` is a live integer that `waitpid` fills for the one child this thread forked.
    let waited = unsafe { libc::waitpid(copy, &raw mut status, 0) };
    assert_eq!(waited, copy, "waitpid: {}", std::io::Error::last_os_error());
    let witness = if first.is_some() { "frames" } else { "pool" };
    exact_child::report(&format!(
        "observe: arena fork witness {witness}: frames {first:x?} then {second:x?}, free pages {free_first} then {free_second}, copy status {status:#x}"
    ));
    assert_eq!(
        second, first,
        "the parent's frames moved while the copy lived"
    );
    if first.is_none() {
        assert_eq!(
            free_second, free_first,
            "free 2 MiB pages across the parent's writes while the copy lived"
        );
    }
    assert!(
        libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == COPY_HOLDS_NONE,
        "the copy ended with status {status:#x}: its exit code is {COPY_HOLDS_THE_ARENA} where it holds a mapping of the arena's range, {COPY_LOST_ITS_PAGE} where it holds one whose page the kernel took, and {COPY_QUERY_FAILED} where a query failed"
    );
    assert_eq!(arena.release().unwrap(), Released::Complete);
}

/// A copy forked while an arena is mapped holds no mapping of the arena's
/// range, and the parent's writes beside the living copy stay on the frames
/// the parent read first. Where the process may not read frame numbers, the
/// pool's free count across those writes stands in their place: it shows
/// that the writes drew no page from the pool, on a host whose pool has no
/// other user during the run, and it observes no frame. The line the case
/// prints says which witness ran. The body runs in a process of its own,
/// so the copy inherits no descriptor and no lock of another case.
#[test]
#[ignore = "needs 3 free 2 MiB hugepages on one allowed node"]
fn native_hugepage_arena_is_absent_from_a_forked_copy_and_keeps_its_frames() {
    const ID: &str = "storage::device::arena_tests::native_hugepage_arena_is_absent_from_a_forked_copy_and_keeps_its_frames";
    if exact_child::is_child(ID) {
        exact_child::report(&exact_child::entered(ID));
        a_copy_forked_beside_an_arena();
        return;
    }
    // The pool's free count is a witness of the body, so no other native
    // case of this process maps a hugepage while the body's process runs.
    // The lock reaches no other process and no hugepage case of another
    // module.
    let (_native, _host) = hugepage_host();
    let outcome = ExactChild::spawn_under("env", &[], ID, &[])
        .unwrap()
        .finish(Instant::now() + Duration::from_secs(120));
    let Outcome::Completed { reports } = &outcome else {
        panic!("{ID} in a process of its own: {outcome:?}");
    };
    assert!(exact_child::credited(ID, &outcome), "{outcome:?}");
    for report in reports {
        eprintln!("{report}");
    }
}
