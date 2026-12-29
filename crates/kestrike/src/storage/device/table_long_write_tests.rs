//! A device of 16,384-byte transfers takes a write of 65,536 bytes as four parts. The oracles are the byte
//! patterns the tests write: `OLD` on the medium ahead of the command and `NEW` in its buffer.

use super::super::ledger::EngineBudget;
use super::super::os::HugepageSize;
use super::super::placement::NodeMask;
use super::super::test_platform::TestPlatform;
use super::sim::{Fault, QuiesceMode, SimControl, SimDisk, sim};
use super::table_tests::{LEN, config};
use super::{
    BufferArena, BufferConfig, CommandTable, CommandToken, DeviceRange, DeviceStatus, Failure,
    Operation, PoolKind, PoolSpec, Refusal, RefusalReason, SubmitRefusal, Terminal,
};

const PARTS: u32 = 4;
const LONG: u32 = PARTS * LEN;
const OLD: u8 = 0x11;
const NEW: u8 = 0xEE;

const POOLS: [PoolSpec; 3] = [
    PoolSpec {
        kind: PoolKind::ReadResponse,
        count: 2,
        buffer_len: 2 * LONG,
    },
    PoolSpec {
        kind: PoolKind::ReceiveWrite,
        count: 2,
        buffer_len: 2 * LONG,
    },
    PoolSpec {
        kind: PoolKind::Maintenance,
        count: 1,
        buffer_len: 4096,
    },
];

fn arena() -> BufferArena<TestPlatform> {
    let validated = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &POOLS,
    }
    .validate()
    .unwrap();
    let platform = TestPlatform::heap(4096);
    BufferArena::initialize(&validated, platform, &mut EngineBudget::new(usize::MAX)).unwrap()
}

fn table(arena: &BufferArena<TestPlatform>, long: u32) -> (CommandTable<'_, SimDisk>, SimControl) {
    let (disk, control) = sim(config(31));
    control.set_long_write(long);
    control.write_device(0, &[OLD; 2 * LONG as usize]);
    let table = CommandTable::new(disk, arena, 8, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    (table, control)
}

fn submit<'a>(
    table: &mut CommandTable<'a, SimDisk>,
    arena: &'a BufferArena<TestPlatform>,
    len: u32,
) -> Result<CommandToken, Refusal> {
    let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    buffer.bytes_mut().fill(NEW);
    let range = DeviceRange::new(0, len).unwrap();
    (table.submit_write(buffer, range)).map_err(|rejected| rejected.refusal)
}

fn polled<'a>(table: &mut CommandTable<'a, SimDisk>) -> Vec<Terminal<'a>> {
    let mut out = Vec::with_capacity(4);
    table.poll(&mut out);
    out
}

/// The byte each part's range holds on the medium, where every byte of the range is that byte.
fn medium(control: &SimControl) -> Vec<Option<u8>> {
    (0..PARTS)
        .map(|part| {
            let bytes = control.device((part * LEN) as usize, LEN as usize);
            bytes
                .iter()
                .all(|byte| *byte == bytes[0])
                .then_some(bytes[0])
        })
        .collect()
}

fn orders() -> Vec<[usize; 4]> {
    let mut all = Vec::new();
    for a in 0..4 {
        for b in (0..4).filter(|b| *b != a) {
            for c in (0..4).filter(|c| *c != a && *c != b) {
                all.push([a, b, c, 6 - a - b - c]);
            }
        }
    }
    all
}

#[test]
fn the_parts_land_in_every_order_and_the_command_is_written_only_behind_all_four() {
    let orders = orders();
    assert_eq!(orders.len(), 24, "premise: every order of four parts");
    for order in orders {
        for landed in 0..=4 {
            let arena = arena();
            let (mut table, control) = table(&arena, LONG);
            let token = submit(&mut table, &arena, LONG).unwrap();
            let parts = control.parts(token);
            assert_eq!(parts.len(), 4, "premise: one pending record a part");
            let mut expected = vec![Some(OLD); 4];
            for &part in &order[..landed] {
                control.execute(parts[part]);
                control.post(parts[part]);
                expected[part] = Some(NEW);
                let ended = polled(&mut table);
                let last = expected.iter().all(|byte| *byte == Some(NEW));
                assert_eq!(ended.len(), usize::from(last), "{order:?} {landed}");
                for terminal in ended {
                    let Terminal::Written { token: named, .. } = terminal else {
                        panic!("{order:?}: {terminal:?}");
                    };
                    assert_eq!(named, token);
                }
            }
            assert_eq!(medium(&control), expected, "{order:?} {landed}");
            assert_eq!(table.report().pending, u32::from(landed < 4));
            control.set_quiesce(QuiesceMode::Reset);
            let mut out = Vec::with_capacity(4);
            table.quiesce(&mut out);
            let stopped = |terminal: &Terminal<'_>| matches!(terminal, Terminal::Quiesced { .. });
            assert_eq!(out.len(), usize::from(landed < 4), "{order:?} {landed}");
            assert!(out.iter().all(stopped), "{order:?} {landed}");
        }
    }
}

#[test]
fn a_part_that_fails_or_tears_fails_the_command_behind_the_parts_that_land_late() {
    let torn = Fault::TornWrite { sectors: 3 };
    let failed = Fault::Status(DeviceStatus::Kernel(-5));
    for (fault, third) in [(failed, Some(OLD)), (torn, None)] {
        let arena = arena();
        let (mut table, control) = table(&arena, LONG);
        let token = submit(&mut table, &arena, LONG).unwrap();
        let parts = control.parts(token);
        control.fault(parts[2], fault);
        control.execute(parts[2]);
        control.post(parts[2]);
        assert_eq!(polled(&mut table).len(), 0, "three parts are out");
        for part in [3, 0] {
            control.execute(parts[part]);
            control.post(parts[part]);
            assert_eq!(polled(&mut table).len(), 0, "{fault:?}");
        }
        control.execute(parts[1]);
        let late = [Some(NEW), Some(NEW), third, Some(NEW)];
        assert_eq!(medium(&control), late, "{fault:?}: the late parts landed");
        assert_eq!(polled(&mut table).len(), 0, "the last part has not posted");
        control.post(parts[1]);
        let ended = polled(&mut table);
        let [
            Terminal::Failed {
                token: named,
                op,
                failure,
                ..
            },
        ] = &ended[..]
        else {
            panic!("{fault:?}: {ended:?}");
        };
        assert_eq!((*named, *op), (token, Operation::Write));
        assert_eq!(*failure, Failure::Device, "{fault:?}: a posted error");
    }
}

#[test]
fn a_planted_refusal_behind_the_first_part_reads_unsent_and_never_written() {
    let arena = arena();
    let (mut table, control) = table(&arena, LONG);
    control.refuse_part(
        1,
        SubmitRefusal {
            reason: RefusalReason::QueueFull,
            code: None,
        },
    );
    let token = submit(&mut table, &arena, LONG).expect("the device took the first part");
    let parts = control.parts(token);
    assert_eq!(parts.len(), 1, "the device holds the first part alone");
    assert_eq!(polled(&mut table).len(), 0, "the taken part is out");
    assert_eq!(
        arena.report(PoolKind::ReceiveWrite).free,
        1,
        "the buffer is held"
    );
    control.execute(parts[0]);
    control.post(parts[0]);
    let ended = polled(&mut table);
    let [
        Terminal::Failed {
            token: named,
            status,
            failure,
            ..
        },
    ] = &ended[..]
    else {
        panic!("{ended:?}");
    };
    assert_eq!(*named, token);
    assert_eq!((*status, *failure), (DeviceStatus::Unsent, Failure::Unsent));
    assert_eq!(
        medium(&control),
        [Some(NEW), Some(OLD), Some(OLD), Some(OLD)]
    );
    drop(ended);
    assert_eq!(arena.report(PoolKind::ReceiveWrite).free, 2);
}

#[test]
fn a_refused_first_part_returns_the_buffer_and_a_write_above_four_transfers_or_a_long_read_is_too_long()
 {
    let arena = arena();
    let (mut table, control) = table(&arena, LONG);
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    };
    control.refuse_part(0, full);
    assert_eq!(submit(&mut table, &arena, LONG), Err(Refusal::Device(full)));
    assert_eq!(control.pending(), 0, "the device holds no part");
    assert_eq!(arena.report(PoolKind::ReceiveWrite).free, 2);
    assert_eq!(
        submit(&mut table, &arena, LONG + LEN),
        Err(Refusal::TooLong)
    );
    let read = arena.acquire(PoolKind::ReadResponse).unwrap();
    let range = DeviceRange::new(0, 2 * LEN).unwrap();
    let refused = table
        .submit_read(read, range)
        .map_err(|rejected| rejected.refusal);
    assert_eq!(
        refused.err(),
        Some(Refusal::TooLong),
        "a read keeps one transfer"
    );
    drop(table);

    let (mut short, _control) = table_of_one_transfer(&arena);
    assert_eq!(submit(&mut short, &arena, 2 * LEN), Err(Refusal::TooLong));
}

fn table_of_one_transfer(
    arena: &BufferArena<TestPlatform>,
) -> (CommandTable<'_, SimDisk>, SimControl) {
    table(arena, LEN)
}
