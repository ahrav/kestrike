//! A device of 16,384-byte transfers takes a write of 65,536 bytes as four parts. The oracles are the byte
//! patterns the tests write: `OLD` on the medium ahead of the command and `NEW` in its buffer.

use super::super::ledger::EngineBudget;
use super::super::os::HugepageSize;
use super::super::placement::NodeMask;
use super::super::test_platform::TestPlatform;
use super::sim::{AtSample, Fault, Injection, QuiesceMode, ScriptReason, SimControl, SimDisk, sim};
use super::table_tests::{LEN, config};
use super::{
    BufferArena, BufferConfig, CommandTable, CommandToken, Completion, DeviceRange, DeviceStatus,
    Failure, Operation, PoolKind, PoolSpec, Refusal, RefusalReason, SubmitRefusal, Terminal,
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

/// `Some(n)` reports how many device queue entries `poll_arrived` took; `None` identifies an ordinary poll.
fn polled_through<'a>(
    table: &mut CommandTable<'a, SimDisk>,
    reaping: bool,
) -> (Vec<Terminal<'a>>, Option<usize>) {
    let mut out = Vec::with_capacity(4);
    let taken = match reaping {
        true => Some(table.poll_arrived(&mut out).1),
        false => {
            table.poll(&mut out);
            None
        }
    };
    (out, taken)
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
fn a_part_that_reports_more_bytes_than_its_own_fails_the_command_and_moves_none_of_its_own() {
    for told in [LEN + 512, 2 * LEN, LONG, LONG + LEN] {
        let arena = arena();
        let (mut table, control) = table(&arena, LONG);
        let token = submit(&mut table, &arena, LONG).unwrap();
        let parts = control.parts(token);
        control.fault(parts[0], Fault::Status(DeviceStatus::Kernel(told as i32)));
        parts.iter().for_each(|part| control.post(*part));
        let ended = polled(&mut table);
        assert!(
            matches!(&ended[..], [Terminal::Failed { token: named, failure: Failure::Device, .. }] if *named == token),
            "{told}: {ended:?}"
        );
        assert_eq!(
            medium(&control),
            [Some(OLD), Some(NEW), Some(NEW), Some(NEW)],
            "{told}"
        );
    }
}

#[test]
fn no_completion_is_injected_for_a_command_while_one_of_its_parts_is_out() {
    let arena = arena();
    let (mut table, control) = table(&arena, LONG);
    let token = submit(&mut table, &arena, LONG).unwrap();
    let whole = Completion {
        token,
        status: DeviceStatus::Kernel(LONG as i32),
    };
    let mut posted = Vec::new();
    for part in control.parts(token) {
        let refused = control.try_inject(whole, Injection::Duplicate);
        assert_eq!(
            refused.map_err(|refusal| refusal.reason),
            Err(ScriptReason::Pending(token))
        );
        assert_eq!(polled(&mut table).len(), 0, "a part is out");
        control.post(part);
        posted.push(part);
        for &part in &posted {
            let named = Completion {
                token: part,
                status: DeviceStatus::Kernel(LEN as i32),
            };
            assert_eq!(
                (control.try_inject(named, Injection::Duplicate)).map_err(|refusal| refusal.reason),
                Err(ScriptReason::Pending(part)),
                "a part of a command that is out, whether its own end waits for the pick or was picked"
            );
        }
    }
    let ended = polled(&mut table);
    assert!(matches!(ended[..], [Terminal::Written { .. }]), "{ended:?}");
}

#[test]
fn a_loss_scripted_for_a_pick_or_for_its_clock_sample_comes_with_the_command_s_one_completion() {
    for len in [LEN, LONG] {
        for sampled in [false, true] {
            let arena = arena();
            let (mut table, control) = table(&arena, LONG);
            let token = submit(&mut table, &arena, len).unwrap();
            match sampled {
                true => control.at_sample(AtSample::Gone),
                false => control.latch_gone_at_pick(),
            }
            let mut out = match len {
                LONG => control.parts(token),
                _ => vec![token],
            };
            let last = out.pop().expect("the device holds the command");
            for part in out {
                control.post(part);
                assert_eq!(polled(&mut table).len(), 0);
                control.sampled_now();
                assert!(!control.gone(), "{len} {sampled}: a part is out");
            }
            control.post(last);
            let ended = polled(&mut table);
            assert!(matches!(ended[..], [Terminal::Written { .. }]), "{ended:?}");
            assert_eq!(control.gone(), !sampled, "{len}: behind the pick");
            control.sampled_now();
            assert!(control.gone(), "{len} {sampled}: behind the clock sample");
        }
    }
}

#[test]
fn a_loss_scripted_for_the_second_read_comes_with_that_read_s_one_completion_and_not_with_a_part() {
    let arena = arena();
    let (mut table, control) = parted(&arena);
    control.latch_gone_at_read(2);
    for nth in 1..=2 {
        let token = read(&mut table, &arena).unwrap();
        let parts = control.parts(token);
        assert_eq!(parts.len(), 4, "premise: one pending record a part");
        for (at, part) in parts.into_iter().enumerate() {
            assert!(!control.gone(), "read {nth}: {at} of its parts ended");
            end(&control, part);
            assert_eq!(polled(&mut table).len(), usize::from(at == 3));
        }
        assert_eq!(control.gone(), nth == 2, "behind read {nth}");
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

const PART: u32 = 4096;

fn parted(arena: &BufferArena<TestPlatform>) -> (CommandTable<'_, SimDisk>, SimControl) {
    let (table, control) = table(arena, LONG);
    control.set_part(PART);
    for part in 0..4u8 {
        let at = usize::from(part) * PART as usize;
        control.write_device(at, &[part + 1; PART as usize]);
    }
    (table, control)
}

fn patterned() -> Vec<u8> {
    (1..=4u8).flat_map(|byte| [byte; PART as usize]).collect()
}

fn read<'a>(
    table: &mut CommandTable<'a, SimDisk>,
    arena: &'a BufferArena<TestPlatform>,
) -> Result<CommandToken, Refusal> {
    let mut buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    buffer.bytes_mut().fill(NEW);
    let range = DeviceRange::new(0, LEN).unwrap();
    (table.submit_read(buffer, range)).map_err(|rejected| rejected.refusal)
}

fn end(control: &SimControl, part: CommandToken) {
    control.execute(part);
    control.post(part);
}

/// Each part completion posts one device queue entry, and the last entry ends the read. Under either poll, the
/// first three polls deliver zero terminals and the fourth delivers the whole read. The reaping pick's count is
/// 1 at every poll.
#[test]
fn a_read_of_four_parts_comes_back_whole_only_behind_its_last_end_in_every_order_of_ends() {
    for order in orders() {
        for reaping in [false, true] {
            let arena = arena();
            let (mut table, control) = parted(&arena);
            let token = read(&mut table, &arena).unwrap();
            let parts = control.parts(token);
            assert_eq!(parts.len(), 4, "premise: one pending record a part");
            let one = reaping.then_some(1);
            for &part in &order[..3] {
                end(&control, parts[part]);
                let (ended, taken) = polled_through(&mut table, reaping);
                assert_eq!(ended.len(), 0, "{order:?} {reaping}: a part is out");
                assert_eq!(
                    taken, one,
                    "{order:?}: the pick took the one posted entry; a driver that counted the completions it pushed answers 0"
                );
                let free = arena.report(PoolKind::ReadResponse).free;
                assert_eq!(free, 1, "{order:?}: the buffer stays with the command");
            }
            end(&control, parts[order[3]]);
            let (ended, taken) = polled_through(&mut table, reaping);
            let [
                Terminal::Read {
                    token: named, done, ..
                },
            ] = &ended[..]
            else {
                panic!("{order:?} {reaping}: {ended:?}");
            };
            assert_eq!(*named, token);
            assert_eq!(done.bytes(), patterned(), "{order:?}: each part's bytes");
            assert_eq!(taken, one, "{order:?}: the pick took the last entry");
        }
    }
}

/// `poll_arrived` counts device queue entries it takes. Two reads of four parts post eight entries, the first
/// read's four first, and the output has one place. The pick takes seven entries and pushes the first read's
/// completion; the second read's last entry stays posted because the sink is full. The next poll takes that
/// entry, for a count of 1, and delivers the second read.
#[test]
fn a_reaping_pick_counts_the_ends_it_takes_and_not_the_end_a_full_sink_leaves_posted() {
    let arena = arena();
    let (mut table, control) = parted(&arena);
    let tokens = [(); 2].map(|()| read(&mut table, &arena).unwrap());
    for token in tokens {
        let parts = control.parts(token);
        assert_eq!(parts.len(), 4, "premise: one pending record a part");
        for part in parts {
            end(&control, part);
        }
    }
    let named = |out: &[Terminal<'_>]| -> Vec<CommandToken> {
        (out.iter())
            .map(|terminal| match terminal {
                Terminal::Read { token, .. } => *token,
                other => panic!("another terminal: {other:?}"),
            })
            .collect()
    };
    let mut first = Vec::with_capacity(1);
    let (report, taken) = table.poll_arrived(&mut first);
    assert!(!report.drained, "premise: the pick left an entry posted");
    assert_eq!(
        (named(&first), taken),
        (vec![tokens[0]], 7),
        "(the terminals, the entries the pick took): a driver that counted the completions it pushed answers 1, and one that counted the entries posted at the pick's start answers 8"
    );
    let mut second = Vec::with_capacity(1);
    let (report, taken) = table.poll_arrived(&mut second);
    assert_eq!(
        (named(&second), taken, report.drained),
        (vec![tokens[1]], 1, true),
        "(the terminals, the entries the pick took, drained): the one entry the pick before left posted"
    );
}

#[test]
fn a_reaping_pick_counts_each_part_of_a_read_it_takes_and_hands_over_the_read_with_the_last() {
    let arena = arena();
    let (mut table, control) = parted(&arena);
    let token = read(&mut table, &arena).unwrap();
    let parts = control.parts(token);
    assert_eq!(parts.len(), 4, "premise: one pending record a part");
    let mut seen = Vec::new();
    for posted in [&parts[..1], &parts[1..3], &[], &parts[3..]] {
        for &part in posted {
            end(&control, part);
        }
        let mut out = Vec::with_capacity(4);
        let (report, taken) = table.poll_arrived(&mut out);
        seen.push((taken, report.delivered, out.len()));
    }
    assert_eq!(
        seen,
        [(1, 0, 0), (2, 0, 0), (0, 0, 0), (1, 1, 1)],
        "(the entries each pick took, the terminals it delivered, the terminals handed over)"
    );
}

#[test]
fn a_read_whose_one_part_never_ends_keeps_its_buffer_and_its_slot_until_the_stop_is_proven() {
    for silent in 0..4 {
        let arena = arena();
        let (mut table, control) = parted(&arena);
        let token = read(&mut table, &arena).unwrap();
        let parts = control.parts(token);
        for part in (0..4).filter(|part| *part != silent) {
            end(&control, parts[part]);
        }
        let held = |table: &CommandTable<'_, SimDisk>| {
            let free = arena.report(PoolKind::ReadResponse).free;
            (free, table.report().pending)
        };
        for _ in 0..64 {
            assert_eq!(polled(&mut table).len(), 0, "part {silent} is out");
            assert_eq!(
                held(&table),
                (1, 1),
                "part {silent}: (buffers free, slots held)"
            );
        }
        control.set_quiesce(QuiesceMode::Reset);
        let mut out = Vec::with_capacity(4);
        table.quiesce(&mut out);
        assert!(
            matches!(&out[..], [Terminal::Quiesced { token: named, .. }] if *named == token),
            "part {silent}: {out:?}"
        );
        drop(out);
        assert_eq!(held(&table), (2, 0), "part {silent}: behind the stop");
    }
}

#[test]
fn a_fault_on_one_part_fails_the_read_behind_its_last_part_and_a_refused_third_part_ends_it_unsent()
{
    let arena = arena();
    let (mut table, control) = parted(&arena);
    let token = read(&mut table, &arena).unwrap();
    let parts = control.parts(token);
    control.fault(parts[1], Fault::Status(DeviceStatus::Kernel(-5)));
    for part in [1, 3, 0] {
        end(&control, parts[part]);
        assert_eq!(polled(&mut table).len(), 0, "part {part} ended");
    }
    end(&control, parts[2]);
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
        panic!("{ended:?}");
    };
    assert_eq!((*named, *op), (token, Operation::Read));
    assert_eq!(*failure, Failure::Device, "a posted error");
    drop(ended);

    control.refuse_part(
        2,
        SubmitRefusal {
            reason: RefusalReason::QueueFull,
            code: None,
        },
    );
    let token = read(&mut table, &arena).expect("the device took two parts");
    let parts = control.parts(token);
    assert_eq!(parts.len(), 2, "the device holds the first two parts");
    end(&control, parts[1]);
    assert_eq!(polled(&mut table).len(), 0, "one taken part is out");
    end(&control, parts[0]);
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
    drop(ended);

    let token = read(&mut table, &arena).expect("the same read again");
    for part in control.parts(token) {
        end(&control, part);
    }
    let ended = polled(&mut table);
    let [Terminal::Read { done, .. }] = &ended[..] else {
        panic!("{ended:?}");
    };
    assert_eq!(done.bytes(), patterned());
}

#[test]
fn the_simulated_device_takes_a_full_table_in_parts_with_one_long_write_and_refuses_the_command_past_it()
 {
    use super::{Disk, DmaRange};
    let (mut disk, control) = sim(config(31));
    control.set_long_write(LONG);
    control.set_part(PART);
    let commands = disk.geometry().queue_depth;
    assert_eq!(commands, 20, "premise: the table counts commands");
    let mut bytes = vec![0u8; 24 * LEN as usize];
    let base = std::ptr::NonNull::from(&mut bytes[..]).cast::<u8>();
    let mut offset = 0;
    for raw in 0..=commands {
        let len = if raw == commands - 1 { LONG } else { LEN };
        let device = DeviceRange::new(u64::from(offset), len).unwrap();
        // SAFETY: `offset + len` lies inside `bytes`.
        let memory = DmaRange::new(unsafe { base.add(offset as usize) }, offset as usize, len);
        let token = CommandToken::from_raw(u64::from(raw));
        // SAFETY: `bytes` outlives the device, and the case executes no command.
        let taken = unsafe {
            match raw < 8 {
                true => disk.submit_read(token, device, memory),
                false => disk.submit_write(token, device, memory),
            }
        };
        let taken = taken.map_err(|refusal| refusal.reason);
        match raw < commands {
            true => assert_eq!(taken, Ok(()), "command {raw} of the table"),
            false => assert_eq!(taken, Err(RefusalReason::QueueFull), "one past it"),
        }
        offset += len;
    }
    assert_eq!(
        control.pending(),
        80,
        "19 commands of four parts and one long write of four transfers"
    );
}
