//! NVMe status words of zero code, classified and completed through the command table.
//!
//! An NVMe status word classifies from its status code (bits 8:1) and
//! its status code type (bits 11:9) alone, and succeeds when both are zero, so
//! 32 of the 65,536 words succeed. The scenario extracts the two fields with
//! its own shifts and masks and never reads the mask `classify` uses.
//!
//! `status::tests::every_nvme_status_word_classifies_by_its_code_and_type_alone`
//! classifies every word. The first test here sends reads through a
//! `CommandTable` over the simulated disk and completes each with a word of
//! zero code and nonzero type: every one must end as `Terminal::Failed`. The
//! second runs the same steps with words of zero code and zero type, which end
//! as `Terminal::Read`.
//!
//! The table tests read each terminal into a plain value while the table and
//! the arena are alive, drop both, and assert last.

use super::super::ledger::EngineBudget;
use super::super::os::HugepageSize;
use super::super::placement::NodeMask;
use super::super::test_platform::TestPlatform;
use super::sim::{Fault, Mode, SimConfig, StatusForm, sim};
use super::{
    BufferArena, BufferConfig, CommandTable, DeviceRange, DeviceStatus, Failure, Operation,
    PoolKind, PoolSpec, Terminal,
};

/// The length of every read.
const LEN: u32 = 16384;

/// The table's depth; each test holds one command at a time.
const DEPTH: u16 = 4;

/// The settings of the bits outside the code and the type that the table
/// tests complete a read with: none, the phase bit alone, the retry delay,
/// more and do-not-retry bits (15:12) alone, and all five.
const OUTSIDE: [u16; 4] = [0x0000, 0x0001, 0xF000, 0xF001];

const POOLS: [PoolSpec; 1] = [PoolSpec {
    kind: PoolKind::ReadResponse,
    count: 4,
    buffer_len: LEN,
}];

#[unit_fixture]
/// The status code of `word`, bits 8:1.
fn code(word: u16) -> u16 {
    (word >> 1) & 0xFF
}

#[unit_fixture]
/// The status code type of `word`, bits 11:9.
fn code_type(word: u16) -> u16 {
    (word >> 9) & 0x7
}

/// How a read ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// `Terminal::Read` of this length with this raw status.
    Read { len: u32, status: DeviceStatus },
    /// `Terminal::Failed` with this operation, raw status and failure.
    Failed {
        op: Operation,
        status: DeviceStatus,
        failure: Failure,
    },
}

#[unit_fixture]
/// Sends one read of [`LEN`] bytes through a table over the simulated disk
/// for each word of `words`, has the device complete it with that word as its
/// raw status, and returns how each read ended, in order, with whether the
/// arena then released. `Err` names a premise that did not form: a fixture
/// that was not built, a read the table refused, or a poll that did not
/// deliver the read's one terminal.
fn complete_reads_with(words: &[u16]) -> Result<(Vec<Ending>, bool), String> {
    let validated = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).ok_or("premise: node 0 forms a node mask")?,
        pools: &POOLS,
    }
    .validate()
    .map_err(|error| format!("premise: the buffer config validates: {error:?}"))?;
    let arena = BufferArena::initialize(
        &validated,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
    )
    .map_err(|error| format!("premise: the arena initializes: {error:?}"))?;
    let (disk, control) = sim(SimConfig {
        seed: 1,
        capacity: 64 * u64::from(LEN),
        queue_depth: u32::from(DEPTH),
        max_transfer: LEN,
        form: StatusForm::Nvme,
        mode: Mode::Direct,
        script: super::sim::SCRIPT,
    });
    let endings = {
        let mut table = CommandTable::new(disk, &arena, DEPTH, &mut EngineBudget::new(usize::MAX))
            .map_err(|(error, _disk)| format!("premise: the table is built: {error:?}"))?;
        let range = DeviceRange::new(0, LEN)
            .map_err(|error| format!("premise: the first block is a device range: {error:?}"))?;
        let mut endings = Vec::with_capacity(words.len());
        for &word in words {
            let buffer = arena.acquire(PoolKind::ReadResponse).map_err(|error| {
                format!("premise: {word:#06x}: a read buffer is free: {error:?}")
            })?;
            let token = table.submit_read(buffer, range).map_err(|rejected| {
                format!(
                    "premise: {word:#06x}: the read is accepted: {:?}",
                    rejected.refusal
                )
            })?;
            control
                .try_fault(token, Fault::Status(DeviceStatus::Nvme(word)))
                .map_err(|refusal| {
                    format!(
                        "premise: {word:#06x}: the device takes the scripted status: {refusal:?}"
                    )
                })?;
            control.tick(1);
            let mut out = Vec::with_capacity(2);
            table.poll(&mut out);
            let ending = match (out.pop(), out.pop()) {
                (
                    Some(Terminal::Read {
                        token: of,
                        done,
                        status,
                    }),
                    None,
                ) if of == token => Ending::Read {
                    len: done.read_len(),
                    status,
                },
                (
                    Some(Terminal::Failed {
                        token: of,
                        op,
                        status,
                        failure,
                        buffer: _,
                    }),
                    None,
                ) if of == token => Ending::Failed {
                    op,
                    status,
                    failure,
                },
                other => {
                    return Err(format!(
                        "premise: {word:#06x}: one poll delivers the read's one terminal: {other:?}"
                    ));
                }
            };
            endings.push(ending);
        }
        endings
    };
    drop(control);
    Ok((endings, arena.release().is_ok()))
}

/// A read the device completes with a word of zero code and nonzero type
/// ends as `Terminal::Failed` with that raw status and a device failure,
/// never as `Terminal::Read`: each of the seven nonzero types, under each
/// setting of the bits outside the code and the type.
#[test]
fn a_read_completed_with_a_zero_code_under_a_nonzero_type_fails() {
    let words: Vec<u16> = (1u16..=7)
        .flat_map(|sct| OUTSIDE.into_iter().map(move |outside| (sct << 9) | outside))
        .collect();
    let seen = complete_reads_with(&words);

    let (endings, released) = seen.unwrap_or_else(|premise| panic!("{premise}"));
    assert_eq!(endings.len(), words.len());
    for (word, ending) in words.into_iter().zip(endings) {
        assert_eq!((code(word), code_type(word) != 0), (0, true), "{word:#06x}");
        assert_eq!(
            ending,
            Ending::Failed {
                op: Operation::Read,
                status: DeviceStatus::Nvme(word),
                failure: Failure::Device,
            },
            "{word:#06x}: a zero status code under status code type {} is a failed read",
            code_type(word)
        );
    }
    assert!(released, "every buffer came back, so the arena releases");
}

/// The same steps with words of zero code and zero type: each read ends as
/// `Terminal::Read` of the whole requested length with that raw status,
/// under each setting of the bits outside the code and the type.
#[test]
fn a_read_completed_with_a_zero_code_and_a_zero_type_is_read() {
    let seen = complete_reads_with(&OUTSIDE);

    let (endings, released) = seen.unwrap_or_else(|premise| panic!("{premise}"));
    assert_eq!(endings.len(), OUTSIDE.len());
    for (word, ending) in OUTSIDE.into_iter().zip(endings) {
        assert_eq!((code(word), code_type(word)), (0, 0), "{word:#06x}");
        assert_eq!(
            ending,
            Ending::Read {
                len: LEN,
                status: DeviceStatus::Nvme(word),
            },
            "{word:#06x}: a zero status code under a zero status code type is a read"
        );
    }
    assert!(released, "every buffer came back, so the arena releases");
}
