//! A rule text of the history oracle: 'two exclusive custodians held one incarnation'.
//!
//! Each test drives a command table over the simulated disk and records what production did as oracle rows,
//! then judges the rows with `oracle::check`. The two custodies come from different observations:
//!
//! - `Custodian::Storage` holds a command and its buffer incarnation (`CommandTable::evidence`) from the
//!   device's `Submitted` event until the device's `Delivered` event for a token it still held. A completion
//!   the test injected names a token the device no longer holds, so it ends no storage custody.
//! - `Custodian::Owner` holds the incarnation of each buffer a terminal handed back (`Buffer::identity`),
//!   until the test drops the handle. The oracle lets no exclusive custodian retake an incarnation it
//!   returned, so each read takes a fresh buffer and the record starts at the device's acceptance.
//!
//! The scenario completes one read in a slot and drops its buffer, submits a second read in that slot which
//! the device holds, injects a completion that names the first read's token (`Injection::Old`), polls, and
//! only then lets the device complete the second read. The sibling runs the same steps without the injected
//! completion. `run` computes what it saw into plain values and lets every fixture go before a test asserts, so a
//! failed check unwinds through no fixture.
//!
//! A table that let a completion reach a slot's pending command when its token is at or below the token
//! the slot last issued would hand the second read's buffer back at the poll after the injected completion,
//! while the device still holds the command. The recorder would then write an Owner take of an incarnation
//! Storage holds, and the oracle's verdict would fail the first assertion.

use std::collections::BTreeMap;

use super::super::ledger::EngineBudget;
use super::super::os::HugepageSize;
use super::super::placement::NodeMask;
use super::super::test_platform::TestPlatform;
use super::sim::{Event, Injection, Mode, SCRIPT, SimConfig, SimControl, SimDisk, StatusForm, sim};
use super::{
    Buffer, BufferArena, BufferConfig, CommandTable, CommandToken, Completion, DeviceRange,
    DeviceStatus, PoolKind, PoolSpec, Terminal, slot_of,
};
use crate::oracle::{Custodian, Obligation, Outcome, Recorder, ResourceKind, check};

const LEN: u32 = 16384;
const DEPTH: u16 = 4;
const READ: PoolKind = PoolKind::ReadResponse;

const POOLS: [PoolSpec; 3] = [
    PoolSpec {
        kind: PoolKind::ReadResponse,
        count: 4,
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

type Instance = (ResourceKind, u32, u64);

fn command(token: CommandToken) -> Instance {
    (
        ResourceKind::Command,
        u32::from(slot_of(token)),
        token.raw(),
    )
}

fn buffer((index, incarnation): (u32, u64)) -> Instance {
    (ResourceKind::Buffer, index, incarnation)
}

/// The test's own custody record of one table run.
struct Watch {
    rec: Recorder,
    /// The buffer of each command the device accepted and has not completed, by raw token.
    device: BTreeMap<u64, Instance>,
    /// How many device events the record has read.
    read: usize,
}

/// What one poll showed.
struct Polled<'a> {
    /// The token and the buffer of each terminal, in delivery order.
    returned: Vec<(u64, Buffer<'a>)>,
    /// How far the poll raised the table's stale count.
    stale: u64,
}

impl Watch {
    fn new() -> Self {
        Self {
            rec: Recorder::new(1),
            device: BTreeMap::new(),
            read: 0,
        }
    }

    /// Records storage's custody from the device's events since the last call: a take for each command the device accepted, and a terminal and a release for each completion the device delivered for a command it still held.
    fn device_side(&mut self, table: &CommandTable<'_, SimDisk>, control: &SimControl) {
        let events = control.events();
        for event in &events[self.read..] {
            match *event {
                Event::Submitted(token, _) => {
                    let evidence = table
                        .evidence(token)
                        .expect("premise: the table holds a command the device accepted");
                    assert_eq!(evidence.buffer.0, READ, "premise: a read-response buffer");
                    let held = buffer((evidence.buffer.1 as u32, evidence.buffer.2));
                    self.rec.take(command(token), Custodian::Storage, None);
                    self.rec.take(held, Custodian::Storage, None);
                    self.device.insert(token.raw(), held);
                }
                Event::Delivered(token) => {
                    if let Some(held) = self.device.remove(&token.raw()) {
                        self.rec.terminal(command(token), Outcome::Complete);
                        self.rec.release(held, Custodian::Storage);
                    }
                }
                _ => {}
            }
        }
        self.read = events.len();
    }

    fn dropped(&mut self, handle: Buffer<'_>) {
        let identity = handle.identity();
        drop(handle);
        self.rec.release(buffer(identity), Custodian::Owner);
    }

    /// Submits a read of block `index` into `handle`, a buffer no terminal handed back.
    fn submit<'a>(
        &mut self,
        table: &mut CommandTable<'a, SimDisk>,
        control: &SimControl,
        handle: Buffer<'a>,
        index: u64,
    ) -> CommandToken {
        let range = DeviceRange::new(index * u64::from(LEN), LEN).expect("premise: a device range");
        let token = match table.submit_read(handle, range) {
            Ok(token) => token,
            Err(rejected) => panic!(
                "premise: the table accepts the read: {:?}",
                rejected.refusal
            ),
        };
        self.device_side(table, control);
        token
    }

    /// Polls the table once and records the device's deliveries, then an Owner take for each buffer a terminal handed back.
    fn poll<'a>(
        &mut self,
        table: &mut CommandTable<'a, SimDisk>,
        control: &SimControl,
    ) -> Polled<'a> {
        let before = table.report().stale;
        let mut out = Vec::with_capacity(usize::from(DEPTH));
        table.poll(&mut out);
        self.device_side(table, control);
        let mut returned = Vec::new();
        for terminal in out {
            let token = terminal.token().raw();
            let handle = match terminal {
                Terminal::Read { done, .. } => done.into_buffer(),
                Terminal::Written { buffer, .. }
                | Terminal::Failed { buffer, .. }
                | Terminal::Quiesced { buffer, .. } => buffer,
                Terminal::Reservation { .. } | Terminal::Abandoned { .. } => continue,
            };
            self.rec
                .take(buffer(handle.identity()), Custodian::Owner, None);
            returned.push((token, handle));
        }
        Polled {
            returned,
            stale: table.report().stale - before,
        }
    }
}

/// What one run showed, read before the fixtures went.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// The tokens of the terminals the first poll delivered, beside the first read's token.
    first: (Vec<u64>, u64),
    /// Whether the second read took the first read's slot under a different token.
    reissued: bool,
    /// The commands the device held before the middle poll.
    device_held: usize,
    /// The middle poll: the terminals it delivered, how far it raised the stale count, and the commands the table held pending after it.
    middle: (usize, u64, u32),
    /// The tokens of the terminals the last poll delivered, beside the second read's token, and how far that poll raised the stale count.
    last: (Vec<u64>, u64, u64),
    /// The commands the table and the device held at the end.
    left: (u32, usize),
    /// The rule the oracle raised over the recorded rows, if any.
    violated: Option<(Obligation, &'static str)>,
    /// Whether the oracle's verdict satisfies the custody obligation.
    custody: bool,
    /// The oracle's verdict in full.
    verdict: String,
    /// Whether the arena released once the table and every handle were gone.
    released: bool,
}

fn arena() -> BufferArena<TestPlatform> {
    let validated = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).expect("premise: node 0"),
        pools: &POOLS,
    }
    .validate()
    .expect("premise: a valid buffer configuration");
    BufferArena::initialize(
        &validated,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
    )
    .expect("premise: an arena")
}

/// Runs the two reads, with the injected completion of the first read's token before the middle poll when `old` is set.
fn run(old: bool) -> Seen {
    let arena = arena();
    let (disk, control) = sim(SimConfig {
        seed: 6,
        capacity: 64 * u64::from(LEN),
        queue_depth: u32::from(DEPTH),
        max_transfer: LEN,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    });
    let mut table = match CommandTable::new(disk, &arena, DEPTH, &mut EngineBudget::new(usize::MAX))
    {
        Ok(table) => table,
        Err((error, _)) => panic!("premise: a command table: {error:?}"),
    };
    let mut watch = Watch::new();

    let handle = arena.acquire(READ).expect("premise: a free buffer");
    let first = watch.submit(&mut table, &control, handle, 0);
    control.post(first);
    let Polled { mut returned, .. } = watch.poll(&mut table, &control);
    let first_tokens: Vec<u64> = returned.iter().map(|(token, _)| *token).collect();
    let (_, handle) = returned
        .pop()
        .expect("premise: the first read's terminal hands its buffer back");
    watch.dropped(handle);
    let mut held: Vec<Buffer<'_>> = returned.into_iter().map(|(_, h)| h).collect();

    let handle = arena.acquire(READ).expect("premise: a free buffer");
    let second = watch.submit(&mut table, &control, handle, 1);
    let reissued = slot_of(second) == slot_of(first) && second != first;
    let device_held = control.pending();
    if old {
        control.inject(
            Completion {
                token: CommandToken::from_raw(first.raw()),
                status: DeviceStatus::Kernel(LEN as i32),
            },
            Injection::Old,
        );
    }
    let Polled { returned, stale } = watch.poll(&mut table, &control);
    let middle = (returned.len(), stale, table.report().pending);
    held.extend(returned.into_iter().map(|(_, h)| h));

    control.post(second);
    let Polled { returned, stale } = watch.poll(&mut table, &control);
    let last = (
        returned.iter().map(|(token, _)| *token).collect(),
        second.raw(),
        stale,
    );
    held.extend(returned.into_iter().map(|(_, h)| h));
    let left = (table.report().pending, control.pending());

    for handle in held {
        watch.dropped(handle);
    }
    let verdict = check(&watch.rec.finish());
    drop(table);
    Seen {
        first: (first_tokens, first.raw()),
        reissued,
        device_held,
        middle,
        last,
        left,
        violated: verdict.violated(),
        custody: verdict.satisfies(&[Obligation::Custody]),
        verdict: format!("{verdict:?}"),
        released: arena.release().is_ok(),
    }
}

#[unit_fixture]
/// Asserts the oracle's verdict first, then what the polls showed against `stale`, the stale completions the run injected.
fn judge(seen: &Seen, stale: u64) {
    // No buffer incarnation has two exclusive custodians at once.
    assert_eq!(seen.violated, None, "{seen:?}");
    assert!(seen.custody, "the rows satisfy Custody: {seen:?}");
    assert_eq!(
        seen.first.0,
        [seen.first.1],
        "the first poll ends the first read: {seen:?}"
    );
    assert!(
        seen.reissued,
        "the second read reuses the first read's slot: {seen:?}"
    );
    assert_eq!(
        seen.device_held, 1,
        "the device holds the second read: {seen:?}"
    );
    assert_eq!(
        seen.middle,
        (0, stale, 1),
        "the middle poll delivers no terminal and counts each stale completion: {seen:?}"
    );
    assert_eq!(
        (seen.last.0.as_slice(), seen.last.2),
        ([seen.last.1].as_slice(), 0),
        "the second read ends at its own completion: {seen:?}"
    );
    assert_eq!(seen.left, (0, 0), "nothing is left outstanding: {seen:?}");
    assert!(seen.released, "the arena releases: {seen:?}");
}

#[test]
fn an_old_completion_of_the_slot_leaves_the_held_read_and_its_buffer_with_storage() {
    judge(&run(true), 1);
}

#[test]
fn two_reads_in_one_slot_without_an_old_completion_keep_one_custodian() {
    judge(&run(false), 0);
}
