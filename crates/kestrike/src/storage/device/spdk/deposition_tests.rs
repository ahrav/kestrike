//! Only generic 0x83 and 0x1b classify as deposition; other codes and status types retain
//! device failure, and the phase and retry flags preserve the code's classification. A write
//! that the device fails ends `Failure::Deposed` exactly when its status word carries status
//! code type 0 and status code 0x83 or 0x1b, whatever its phase, retry-delay, more and
//! do-not-retry bits hold.
//!
//! The tests run a depth-8 command table on the scripted SPDK driver. For a payload buffer
//! (`PoolKind::ReceiveWrite`) and a metadata buffer (`PoolKind::Maintenance`) in turn, a test
//! submits one write per status word, lets the script complete it with that word, and records
//! the terminal the poll delivers. The first test completes writes with 0x83 and 0x1b under
//! each nonzero status code type and with other generic codes, and requires `Failure::Device`
//! of each. The second test walks all 65,536 words through `DeviceStatus::deposes`, the
//! classifier the table's data terminals read. The third completes writes with generic 0x83 and
//! 0x1b under every flag pattern and requires `Failure::Deposed`, and completes one write with
//! status zero and requires `Written`.
//!
//! Each test records what it observed as values, lets the table and the arena go, and only then
//! asserts.

use super::super::super::ledger::EngineBudget;
use super::super::super::os::HugepageSize;
use super::super::super::placement::NodeMask;
use super::super::super::test_platform::TestPlatform;
use super::super::status::DeviceStatus;
use super::super::{
    BufferArena, BufferConfig, CommandTable, CommandToken, DeviceRange, Failure, Operation,
    PoolKind, PoolSpec, Terminal,
};
use super::disk::SpdkDisk;
use super::disk_tests::{SCRIPT, Scripted, limits};

const LEN: u32 = 4096;

/// The pools a payload write and a metadata write draw their buffers from.
const WRITERS: [PoolKind; 2] = [PoolKind::ReceiveWrite, PoolKind::Maintenance];

/// Generic reservation conflict (status code 0x83, type 0) as a status word: the code sits in bits 8:1.
const CONFLICT: u16 = 0x83 << 1;
/// Generic command aborted due to preempt and abort (status code 0x1b, type 0) as a status word.
const PREEMPT_ABORT: u16 = 0x1b << 1;

/// The bits of a status word outside the status code and the status code type: phase (bit 0), command retry
/// delay (bits 13:12), more (bit 14) and do-not-retry (bit 15).
const PHASE: u16 = 0x0001;
const RETRY_DELAY: u16 = 0x3000;
const MORE: u16 = 0x4000;
const DO_NOT_RETRY: u16 = 0x8000;
const FLAG_PATTERNS: [u16; 6] = [
    0,
    PHASE,
    RETRY_DELAY,
    MORE,
    DO_NOT_RETRY,
    PHASE | RETRY_DELAY | MORE | DO_NOT_RETRY,
];

/// `word` with its status code type replaced by `sct`, which sits in bits 11:9.
fn typed(word: u16, sct: u16) -> u16 {
    word | (sct << 9)
}

/// What a poll delivered for one write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// One `Written` terminal carrying this status.
    Written(DeviceStatus),
    /// One `Failed` terminal of a write carrying this status and this failure.
    Failed(DeviceStatus, Failure),
    /// Anything else: the count of terminals delivered.
    Other(usize),
}

fn arena() -> BufferArena<TestPlatform> {
    let pools = [
        PoolKind::ReadResponse,
        PoolKind::ReceiveWrite,
        PoolKind::Maintenance,
    ]
    .map(|kind| PoolSpec {
        kind,
        count: 4,
        buffer_len: LEN,
    });
    let validated = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &pools,
    }
    .validate()
    .unwrap();
    BufferArena::initialize(
        &validated,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
    )
    .unwrap()
}

/// Submits one write per pool of `WRITERS` and per word of `words`, completes each with its word, and returns
/// the pool, the word and the ending of each. The table and the arena are gone when it returns.
fn complete_writes(address: &str, words: &[u16]) -> Vec<(PoolKind, u16, Ending)> {
    let arena = arena();
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted(address, limits(8));
    let probe = arena.acquire(PoolKind::ReadResponse).unwrap();
    disk.mark_verified(probe.range(LEN).unwrap());
    drop(probe);
    let mut table = CommandTable::new(disk, &arena, 8, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let mut endings = Vec::with_capacity(WRITERS.len() * words.len());
    for kind in WRITERS {
        for &word in words {
            let token = table
                .submit_write(
                    arena.acquire(kind).unwrap(),
                    DeviceRange::new(0, LEN).unwrap(),
                )
                .unwrap();
            SCRIPT.with_borrow_mut(|script| script.status.push_back(word));
            let mut out = Vec::with_capacity(8);
            table.poll(&mut out);
            let ending = match out.as_slice() {
                [
                    Terminal::Written {
                        token: t, status, ..
                    },
                ] if *t == token => Ending::Written(*status),
                [
                    Terminal::Failed {
                        token: t,
                        op: Operation::Write,
                        status,
                        failure,
                        ..
                    },
                ] if *t == token => Ending::Failed(*status, *failure),
                other => Ending::Other(other.len()),
            };
            endings.push((kind, word, ending));
        }
    }
    endings
}

/// The words of `endings` whose write did not end `Failed` with the scripted word as its status: a premise
/// of every judgment about the failure a word produces.
fn not_failed_with_own_word(endings: &[(PoolKind, u16, Ending)]) -> Vec<(PoolKind, u16, Ending)> {
    endings
        .iter()
        .copied()
        .filter(|&(_, word, ending)| {
            !matches!(ending, Ending::Failed(status, _) if status == DeviceStatus::Nvme(word))
        })
        .collect()
}

/// The entries of `endings` whose failure is not `expected`, each with its pool and its status word in hex.
fn failures_other_than(endings: &[(PoolKind, u16, Ending)], expected: Failure) -> Vec<String> {
    endings
        .iter()
        .filter(
            |(_, _, ending)| !matches!(ending, Ending::Failed(_, failure) if *failure == expected),
        )
        .map(|(kind, word, ending)| format!("{kind:?} write, status word {word:#06x}: {ending:?}"))
        .collect()
}

#[test]
fn conflict_codes_under_another_status_type_and_other_generic_codes_fail_writes_as_device_failures()
{
    // 0x83 and 0x1b under each nonzero status code type: command specific (1), media (2), path (3), the
    // reserved types (4 to 6) and vendor specific (7), bare and with every flag bit set.
    let mut words = Vec::new();
    for sct in 1..=7 {
        for code in [CONFLICT, PREEMPT_ABORT] {
            words.push(typed(code, sct));
            words.push(typed(code, sct) | PHASE | RETRY_DELAY | MORE | DO_NOT_RETRY);
        }
    }
    let typed_words = words.len();
    // Other generic codes: the neighbours of 0x83 and 0x1b, the codes whose word equals 0x83 or 0x1b as a
    // number (0x41 with the phase bit, 0x0d with the phase bit), and internal error.
    words.extend([
        0x82 << 1,
        0x84 << 1,
        0x1a << 1,
        0x1c << 1,
        0x03 << 1,
        0x9b << 1,
        0x0083,
        0x001b,
        0x06 << 1,
        (0x82 << 1) | DO_NOT_RETRY,
    ]);

    let endings = complete_writes("scripted:deposition-other-types", &words);

    assert_eq!(endings.len(), WRITERS.len() * words.len());
    assert_eq!(typed_words, 28);
    assert_eq!(
        not_failed_with_own_word(&endings),
        [],
        "premise: each write ends Failed with the scripted status word"
    );
    let deposed = failures_other_than(&endings, Failure::Device);
    assert!(
        deposed.is_empty(),
        "a status that is not generic 0x83 or generic 0x1b must fail its write as a device failure: {deposed:#?}"
    );
}

#[test]
fn a_status_word_deposes_exactly_when_its_type_is_generic_and_its_code_is_conflict_or_preempt_abort()
 {
    let mut wrong = Vec::new();
    let mut deposing = 0u32;
    for raw in 0..=u16::MAX {
        let (code, sct) = ((raw >> 1) & 0xFF, (raw >> 9) & 0x7);
        let expected = sct == 0 && (code == 0x83 || code == 0x1b);
        let deposes = DeviceStatus::Nvme(raw).deposes();
        deposing += u32::from(deposes);
        if deposes != expected && wrong.len() < 16 {
            wrong.push(format!(
                "status word {raw:#06x} (type {sct}, code {code:#04x}): deposes() is {deposes}"
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "only status code type 0 with code 0x83 or 0x1b deposes: {wrong:#?}"
    );
    // Two codes, each under 2 phase values and 16 patterns of the four upper flag bits.
    assert_eq!(deposing, 2 * 2 * 16);
}

#[test]
fn generic_conflict_and_preempt_abort_depose_writes_under_every_flag_pattern() {
    let words: Vec<u16> = [CONFLICT, PREEMPT_ABORT]
        .into_iter()
        .flat_map(|code| FLAG_PATTERNS.map(|flags| code | flags))
        .collect();

    let endings = complete_writes("scripted:deposition-generic", &words);
    let success = complete_writes("scripted:deposition-success", &[0]);

    assert_eq!((CONFLICT, PREEMPT_ABORT), (0x106, 0x36));
    assert_eq!(endings.len(), WRITERS.len() * words.len());
    assert_eq!(
        not_failed_with_own_word(&endings),
        [],
        "premise: each write ends Failed with the scripted status word"
    );
    let kept = failures_other_than(&endings, Failure::Deposed);
    assert!(
        kept.is_empty(),
        "generic 0x83 and generic 0x1b must depose under every phase and retry flag: {kept:#?}"
    );
    assert_eq!(
        success,
        WRITERS.map(|kind| (kind, 0, Ending::Written(DeviceStatus::Nvme(0)))),
        "a write the device completes with status zero is written, not failed"
    );
}

fn write_at<'a>(
    table: &mut CommandTable<'a, SpdkDisk<'_, Scripted>>,
    arena: &'a BufferArena<TestPlatform>,
    at: u64,
) -> Option<CommandToken> {
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let range = DeviceRange::new(at * u64::from(LEN), LEN).unwrap();
    table.submit_write(buffer, range).ok()
}

/// A reservation conflict that the turn's ring finds stays with the driver until the next pick: the ring tells no
/// end, the table takes a further write behind it, and the next poll delivers each command's own end, the conflict
/// as `Failure::Deposed`.
#[test]
fn a_conflict_that_the_ring_finds_deposes_at_the_next_poll() {
    let arena = arena();
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:ring-deposes", limits(8));
    let probe = arena.acquire(PoolKind::ReadResponse).unwrap();
    disk.mark_verified(probe.range(LEN).unwrap());
    drop(probe);
    let mut table = CommandTable::new(disk, &arena, 8, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let first = [0, 1].map(|at| write_at(&mut table, &arena, at).unwrap());
    SCRIPT.with_borrow_mut(|script| script.status.extend([0, CONFLICT]));
    let rung = (table.ring_disk(), table.report().pending, table.lost());
    let called = SCRIPT.with_borrow(|script| script.origins.len());
    let behind = write_at(&mut table, &arena, 2);
    let mut out = Vec::with_capacity(8);
    table.poll(&mut out);
    let told: Vec<_> = (out.iter())
        .map(|terminal| match terminal {
            Terminal::Written { token, .. } => (*token, None),
            Terminal::Failed { token, failure, .. } => (*token, Some(*failure)),
            other => panic!("no end of a write: {other:?}"),
        })
        .collect();
    drop(out);
    drop(table);
    drop(arena);
    assert_eq!(
        rung,
        (2, 2, false),
        "the ring finds two ends and tells none"
    );
    assert_eq!(
        called, 2,
        "premise: both callbacks ran ahead of the third write"
    );
    let behind = behind.expect("the table takes a write behind the ring");
    assert_eq!(
        told,
        [
            (first[0], None),
            (first[1], Some(Failure::Deposed)),
            (behind, None)
        ]
    );
}
