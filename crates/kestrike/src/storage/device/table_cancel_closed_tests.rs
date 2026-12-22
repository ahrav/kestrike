//! A cancel detaches the command it targets only when the command is
//! accepted and admission is open or lost. Each test runs one accepted read on
//! a command table over the simulated disk, moves admission to one state,
//! cancels the read's token, lets the device complete the read and polls.
//!
//! On a closed table, whether `close` or a quiesce that is still draining
//! closed it, the cancel returns `Err(Stale)`, the table's report and every
//! pool's report equal the ones taken before the cancel, and the poll delivers
//! the read's own `Terminal::Read` with the buffer the requester submitted and
//! the device's bytes in it. The two controls run the same steps on an open
//! table and on a table whose admission was lost: there the cancel returns
//! `Ok(())`, the buffer waits in quarantine, and the terminal is `Abandoned`.
//!
//! Every run reads what it saw into plain values, ends its table through a
//! proven stop, releases its arena and only then asserts, so a failed check
//! ends in the test's own result line.

use super::super::ledger::EngineBudget;
use super::super::os::HugepageSize;
use super::super::placement::NodeMask;
use super::super::test_platform::TestPlatform;
use super::sim::{Mode, QuiesceMode, SCRIPT, SimConfig, StatusForm, sim};
use super::{
    Admission, BufferArena, BufferConfig, BufferPoolReport, CommandTable, DeviceRange,
    DeviceStatus, Operation, PoolKind, PoolSpec, QuiesceProgress, Refusal, RefusalReason, Stale,
    SubmitRefusal, TableReport, Terminal,
};

/// Bytes of one read and of each buffer of the two data pools.
const LEN: u32 = 16384;

/// Slots of the table under test.
const DEPTH: u16 = 4;

/// Buffers of the pool the read's buffer comes from.
const READ_BUFFERS: u32 = 4;

const POOLS: [PoolSpec; 3] = [
    PoolSpec {
        kind: PoolKind::ReadResponse,
        count: READ_BUFFERS,
        buffer_len: LEN,
    },
    PoolSpec {
        kind: PoolKind::ReceiveWrite,
        count: 4,
        buffer_len: LEN,
    },
    PoolSpec {
        kind: PoolKind::Maintenance,
        count: 1,
        buffer_len: 4096,
    },
];

/// What moves admission between the read's acceptance and its cancel.
#[derive(Debug, Clone, Copy)]
enum Before {
    /// Nothing: admission stays open.
    Nothing,
    /// The driver refuses a second submit with `DeviceGone`: admission is lost.
    Loss,
    /// `CommandTable::close`.
    Close,
    /// A quiesce whose driver proves no stop while the read is outstanding.
    DrainingQuiesce,
}

/// The table's report with the report of every pool, at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Counts {
    table: TableReport,
    pools: Vec<BufferPoolReport>,
}

impl Counts {
    #[unit_fixture]
    /// The report of the pool the read's buffer came from.
    fn read_pool(&self) -> BufferPoolReport {
        *self
            .pools
            .iter()
            .find(|pool| pool.kind == PoolKind::ReadResponse)
            .expect("the arena has a read pool")
    }
}

/// How the read ended, as the poll delivered it.
#[derive(Debug, PartialEq, Eq)]
enum Ending {
    /// The read's own terminal: whether it names the read's token, returns
    /// the buffer the requester submitted and carries the device's bytes.
    Read {
        own_token: bool,
        own_buffer: bool,
        device_bytes: bool,
    },
    /// The terminal of a detached command, which returns no buffer.
    Abandoned {
        own_token: bool,
        op: Operation,
        with_status: bool,
    },
    /// Any other terminal, printed.
    Other(String),
}

/// What one run saw.
#[derive(Debug)]
struct Seen {
    /// The quiesce's answer, for a run that closes through one.
    quiesce: Option<String>,
    /// Terminals the closing step itself delivered.
    delivered_by_closing: usize,
    /// The counts after admission moved, before the cancel.
    before: Counts,
    cancel: Result<(), Stale>,
    /// The counts after the cancel.
    after: Counts,
    /// Whether the table lends its driver immediately before and after `cancel`, respectively.
    lends: (bool, bool),
    /// Terminals a poll delivered before the device completed the read.
    early: usize,
    /// The terminals the poll delivered once the device completed the read.
    endings: Vec<Ending>,
    /// The counts once the terminal's buffer, if any, was dropped.
    settled: Counts,
    /// Whether a quiesce with a resetting driver proved the stop.
    stopped: bool,
    /// Whether the arena released after the table was dropped.
    released: bool,
}

/// The bytes the device holds where the read lands.
fn pattern() -> Vec<u8> {
    (0..LEN).map(|index| (index % 251) as u8).collect()
}

fn counts<D: super::Disk>(
    table: &CommandTable<'_, D>,
    arena: &BufferArena<TestPlatform>,
) -> Counts {
    Counts {
        table: table.report(),
        pools: PoolKind::ALL
            .iter()
            .filter(|kind| POOLS.iter().any(|pool| pool.kind == **kind))
            .map(|kind| arena.report(*kind))
            .collect(),
    }
}

/// Accepts one read, applies `before`, cancels the read's token, completes
/// the read on the device and polls; then stops the table and releases the
/// arena.
fn run(before: Before) -> Seen {
    let validated = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &POOLS,
    }
    .validate()
    .unwrap();
    let arena = BufferArena::initialize(
        &validated,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
    )
    .unwrap();
    let (disk, control) = sim(SimConfig {
        seed: 0x0984,
        capacity: 64 * u64::from(LEN),
        queue_depth: 20,
        max_transfer: LEN,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    });
    let mut table = CommandTable::new(disk, &arena, DEPTH, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let pattern = pattern();
    control.write_device(0, &pattern);

    let mut buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    buffer.bytes_mut().fill(0xEE);
    let offset = buffer.offset();
    let token = table
        .submit_read(buffer, DeviceRange::new(0, LEN).unwrap())
        .map_err(|rejected| rejected.refusal)
        .expect("premise: an open table accepts the read");

    let mut out = Vec::with_capacity(usize::from(DEPTH));
    let mut quiesce = None;
    match before {
        Before::Nothing => {}
        Before::Loss => {
            let gone = SubmitRefusal {
                reason: RefusalReason::DeviceGone,
                code: None,
            };
            control.refuse_next(gone);
            let second = arena.acquire(PoolKind::ReadResponse).unwrap();
            let refusal = table
                .submit_read(second, DeviceRange::new(u64::from(LEN), LEN).unwrap())
                .map(|_| ())
                .map_err(|rejected| rejected.refusal);
            assert_eq!(
                refusal,
                Err(Refusal::Device(gone)),
                "premise: the driver's DeviceGone refuses the second read"
            );
        }
        Before::Close => table.close(),
        Before::DrainingQuiesce => {
            control.set_quiesce(QuiesceMode::AllReturned);
            quiesce = Some(format!("{:?}", table.quiesce(&mut out)));
        }
    }
    let delivered_by_closing = out.len();
    out.clear();

    let counted = counts(&table, &arena);
    let lent_before = table.disk_mut().is_some();
    let cancel = table.cancel(token);
    let lends = (lent_before, table.disk_mut().is_some());
    let after = counts(&table, &arena);

    table.poll(&mut out);
    let early = out.len();
    out.clear();

    control.post(token);
    table.poll(&mut out);
    let endings = out
        .drain(..)
        .map(|terminal| match terminal {
            Terminal::Read {
                token: named, done, ..
            } => {
                let device_bytes = done.bytes() == pattern.as_slice();
                let buffer = done.into_buffer();
                Ending::Read {
                    own_token: named == token,
                    own_buffer: buffer.offset() == offset,
                    device_bytes,
                }
            }
            Terminal::Abandoned {
                token: named,
                op,
                status,
            } => Ending::Abandoned {
                own_token: named == token,
                op,
                with_status: matches!(status, Some(DeviceStatus::Kernel(_))),
            },
            other => Ending::Other(format!("{other:?}")),
        })
        .collect();
    let settled = counts(&table, &arena);

    // The proven stop ends whatever a wrong run left outstanding, so the
    // table and the arena end the same way on every path.
    control.set_quiesce(QuiesceMode::Reset);
    let mut stopped = false;
    for _ in 0..2 {
        if let QuiesceProgress::Quiesced(_) = table.quiesce(&mut out) {
            stopped = true;
            break;
        }
        out.clear();
    }
    drop(out);
    drop(table);
    let released = arena.release().is_ok();
    Seen {
        quiesce,
        delivered_by_closing,
        before: counted,
        cancel,
        after,
        lends,
        early,
        endings,
        settled,
        stopped,
        released,
    }
}

#[unit_fixture]
/// The checks every run shares: the read was pending before the cancel, no
/// terminal came before the device completed it, exactly one came after, and
/// the table and the arena ended with nothing outstanding.
fn common(seen: &Seen, admission: Admission) {
    assert_eq!(seen.before.table.admission, admission, "{seen:?}");
    assert_eq!(
        (seen.before.table.pending, seen.before.table.abandoned),
        (1, 0),
        "premise: the accepted read is pending and attached at the cancel: {seen:?}"
    );
    let pool = seen.before.read_pool();
    assert_eq!(
        (pool.storage, pool.quarantined),
        (1, 0),
        "premise: the device holds the read's buffer at the cancel: {seen:?}"
    );
    assert_eq!(
        seen.lends,
        (false, false),
        "the table lends no driver while it holds the read's command, pending or abandoned: {seen:?}"
    );
    assert_eq!(seen.delivered_by_closing, 0, "{seen:?}");
    assert_eq!(seen.early, 0, "{seen:?}");
    assert_eq!(seen.endings.len(), 1, "{seen:?}");
    assert_eq!(
        (seen.settled.table.pending, seen.settled.table.abandoned),
        (0, 0),
        "{seen:?}"
    );
    let pool = seen.settled.read_pool();
    assert_eq!(
        (pool.storage, pool.quarantined, pool.application),
        (0, 0, 0),
        "{seen:?}"
    );
    assert!(seen.stopped, "{seen:?}");
    assert!(seen.released, "{seen:?}");
}

#[unit_fixture]
/// On a closed table the cancel is stale, changes no count of the
/// table or of any pool, and the read ends in its own terminal with its
/// buffer and the device's bytes.
fn stale_and_unchanged(seen: &Seen) {
    common(seen, Admission::Closed);
    assert_eq!(seen.cancel, Err(Stale), "{seen:?}");
    assert_eq!(seen.after, seen.before, "{seen:?}");
    assert_eq!(
        seen.endings,
        [Ending::Read {
            own_token: true,
            own_buffer: true,
            device_bytes: true,
        }],
        "{seen:?}"
    );
    assert_eq!(seen.settled.read_pool().free, READ_BUFFERS, "{seen:?}");
}

#[unit_fixture]
/// Where admission is open or lost the cancel detaches the read, its
/// buffer waits in quarantine, and the terminal is `Abandoned` with the
/// device's status and no buffer.
fn detached(seen: &Seen, admission: Admission) {
    common(seen, admission);
    assert_eq!(seen.cancel, Ok(()), "{seen:?}");
    assert_eq!(
        (seen.after.table.pending, seen.after.table.abandoned),
        (0, 1),
        "{seen:?}"
    );
    let pool = seen.after.read_pool();
    assert_eq!((pool.storage, pool.quarantined), (0, 1), "{seen:?}");
    assert_eq!(seen.after.table.admission, admission, "{seen:?}");
    assert_eq!(
        seen.endings,
        [Ending::Abandoned {
            own_token: true,
            op: Operation::Read,
            with_status: true,
        }],
        "{seen:?}"
    );
    assert_eq!(seen.settled.read_pool().free, READ_BUFFERS, "{seen:?}");
}

#[test]
fn a_cancel_after_close_is_stale_changes_nothing_and_the_read_ends_in_its_own_terminal() {
    let seen = run(Before::Close);
    assert_eq!(seen.quiesce, None, "{seen:?}");
    stale_and_unchanged(&seen);
}

#[test]
fn a_cancel_during_a_draining_quiesce_is_stale_and_the_read_ends_in_its_own_terminal() {
    let seen = run(Before::DrainingQuiesce);
    assert_eq!(
        seen.quiesce.as_deref(),
        Some("Draining { outstanding: 1 }"),
        "premise: the quiesce closes admission and proves no stop: {seen:?}"
    );
    stale_and_unchanged(&seen);
}

#[test]
fn a_cancel_on_an_open_table_detaches_the_read_and_quarantines_its_buffer() {
    let seen = run(Before::Nothing);
    detached(&seen, Admission::Open);
}

#[test]
fn a_cancel_after_admission_was_lost_detaches_the_read() {
    let seen = run(Before::Loss);
    detached(&seen, Admission::Lost);
}
