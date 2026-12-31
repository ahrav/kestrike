//! These tests check per-second measurements under [`Capped`] for delayed write completions, a single outstanding write, a polling stall, and a read-only phase.

use super::cap::Capped;
use super::seconds::{self, Commands, Payload, Second};
use crate::storage::device::sim::{SimControl, SimDisk, Unwind};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{arena_with, attached, config_for};
use crate::storage::{
    BufferArena, CommandTable, DeviceRange, Disk, EngineBudget, IO_UNIT, PoolKind, Terminal,
};

const UNIT: u32 = IO_UNIT as u32;
const POLL_US: u64 = 1_000;
const PHASE_US: u64 = 20_000_000;
const SLOW_US: std::ops::Range<u64> = 8_000_000..13_000_000;

/// The owner keeps `held` writes of `bytes` bytes each outstanding. The drive completes each batch at the first poll at or after its deadline: `normal_us` after submission, doubled for submissions in `SLOW_US`. When `stalled` is true, the loop skips polls strictly between offsets 400,000 and 600,000 us of each second in `SLOW_US`.
struct Script {
    held: usize,
    bytes: u32,
    normal_us: u64,
    stalled: bool,
}

struct Drive<'a> {
    table: CommandTable<'a, Capped<SimDisk>>,
    control: SimControl,
    arena: &'a BufferArena<TestPlatform>,
    out: Vec<Terminal<'a>>,
}

impl<'a> Drive<'a> {
    fn over(arena: &'a BufferArena<TestPlatform>) -> Self {
        Self::on(attached(config_for(7)), arena)
    }

    fn on((disk, control): (SimDisk, SimControl), arena: &'a BufferArena<TestPlatform>) -> Self {
        let cap = disk.geometry().capacity;
        let capped = Capped::new(disk, cap).map_err(|(error, _)| error).unwrap();
        let table = CommandTable::new(capped, arena, 8, &mut EngineBudget::new(usize::MAX))
            .map_err(|(error, _)| error)
            .unwrap();
        Self {
            table,
            control,
            arena,
            out: Vec::with_capacity(8),
        }
    }

    fn write(&mut self, slot: u64, bytes: u32) {
        self.write_at(slot * 16_384, u64::from(bytes));
    }

    fn write_at(&mut self, start: u64, bytes: u64) {
        let buffer = self.arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let device = DeviceRange::new(start, bytes as u32).unwrap();
        assert!(self.table.submit_write(buffer, device).is_ok());
    }

    fn read(&mut self, slot: u64) {
        let buffer = self.arena.acquire(PoolKind::ReadResponse).unwrap();
        let device = DeviceRange::new(slot * 16_384, UNIT).unwrap();
        assert!(self.table.submit_read(buffer, device).is_ok());
    }

    fn poll(&mut self, at_us: u64, ends: bool) -> usize {
        seconds::turn(at_us);
        if ends {
            self.control.tick(64);
        }
        self.table.poll(&mut self.out);
        let delivered = self.out.len();
        self.out.clear();
        delivered
    }
}

fn phase(script: &Script) -> Vec<Second> {
    let arena = arena_with(4, 8);
    let mut drive = Drive::over(&arena);
    let batch = |drive: &mut Drive<'_>| {
        (0..script.held as u64).for_each(|slot| drive.write(slot, script.bytes));
    };
    let took = |at_us: u64| script.normal_us * (1 + u64::from(SLOW_US.contains(&at_us)));
    seconds::begin();
    batch(&mut drive);
    let mut due_us = script.normal_us;
    for at_us in (0..PHASE_US).step_by(POLL_US as usize) {
        let offset = at_us % 1_000_000;
        if script.stalled && SLOW_US.contains(&at_us) && offset > 400_000 && offset < 600_000 {
            continue;
        }
        if drive.poll(at_us, at_us >= due_us) == script.held {
            batch(&mut drive);
            due_us = at_us + took(at_us);
        }
    }
    let seconds = seconds::end().into_iter();
    seconds
        .map(|second| Second {
            apart: None,
            ..second
        })
        .collect()
}

fn second(least: u32, median_us: u64, gaps_us: u64, bytes: u64) -> Second {
    Second {
        writes_out_least: Some(least),
        write_at_drive_us: Some(median_us),
        poll_gaps_us: Some(gaps_us),
        written_bytes: bytes,
        payload: None,
        apart: None,
    }
}

fn stated(first: Second, normal: Second, slow: Second) -> Vec<Second> {
    let mut seconds = vec![first];
    seconds.extend([normal; 7]);
    seconds.extend([slow; 5]);
    seconds.extend([normal; 7]);
    seconds
}

#[test]
fn a_drive_that_ends_eight_writes_at_twice_the_time_states_eight_out_and_the_doubled_time() {
    let script = Script {
        held: 8,
        bytes: UNIT,
        normal_us: 10_000,
        stalled: false,
    };
    let expected = stated(
        second(8, 9_984, 0, 3_244_032),
        second(8, 9_984, 0, 3_276_800),
        second(8, 19_968, 0, 1_638_400),
    );
    assert_eq!(phase(&script), expected);
}

#[test]
fn an_owner_that_holds_one_write_out_states_one_at_the_same_bytes() {
    let script = Script {
        held: 1,
        bytes: 4 * UNIT,
        normal_us: 5_000,
        stalled: false,
    };
    let expected = stated(
        second(1, 4_992, 0, 3_260_416),
        second(1, 4_992, 0, 3_276_800),
        second(1, 9_984, 0, 1_638_400),
    );
    assert_eq!(phase(&script), expected);
}

#[test]
fn a_loop_held_up_for_a_fifth_of_a_second_states_the_gap() {
    let script = Script {
        held: 8,
        bytes: UNIT,
        normal_us: 10_000,
        stalled: true,
    };
    let expected = stated(
        second(8, 9_984, 0, 3_244_032),
        second(8, 9_984, 0, 3_276_800),
        second(8, 19_968, 200_000, 1_343_488),
    );
    assert_eq!(phase(&script), expected);
}

#[test]
fn a_phase_of_reads_alone_states_an_empty_list() {
    let arena = arena_with(8, 4);
    let mut drive = Drive::over(&arena);
    seconds::begin();
    for at_us in (0..3_000_000).step_by(10_000) {
        (0..4).for_each(|slot| drive.read(slot));
        assert_eq!(drive.poll(at_us, true), 4);
    }
    assert_eq!(seconds::end(), Vec::new());
}

#[test]
fn a_second_states_its_nine_members_in_their_order_and_null_for_one_it_lacks() {
    let whole = Second {
        payload: Some(Payload {
            sizes: [1, 2, 3],
            outside: 4,
        }),
        apart: Some(5),
        ..second(8, 19_968, 200_000, 1_343_488)
    };
    let stated = whole.stated().to_string();
    assert_eq!(stated, "[8,19968,200000,1343488,1,2,3,4,5]");
    let bare = Second {
        writes_out_least: None,
        write_at_drive_us: None,
        poll_gaps_us: None,
        written_bytes: 0,
        payload: None,
        apart: None,
    };
    let stated = bare.stated().to_string();
    assert_eq!(stated, "[null,null,null,0,null,null,null,null,null]");
}

#[test]
fn a_run_s_load_states_seconds_whose_bytes_are_whole_units() {
    let ran = super::phases_tests::short();
    let phased = |phase: &str| {
        let found = ran.drive_seconds.iter().find(|(name, _)| *name == phase);
        found.map(|(_, seconds)| seconds.as_slice())
    };
    let load = phased("load").expect("the load's seconds");
    let written: u64 = load.iter().map(|second| second.written_bytes).sum();
    assert!(
        written > 0 && written.is_multiple_of(u64::from(UNIT)),
        "{written}"
    );
    assert!(load.iter().all(|second| second.writes_out_least.is_some()));
    let counted = |second: &Second| {
        let payload = second
            .payload
            .expect("the run states where the payload begins");
        payload.sizes.iter().sum::<u64>()
    };
    let commands: u64 = load.iter().map(counted).sum();
    let sent = ran.written_in("load").commands;
    assert_eq!(commands, sent, "the load's payload write commands");
    let span_us = ran.busy_in("load").expect("the load closed").span_us;
    assert!(
        load.len() as u64 <= span_us / 1_000_000 + 1,
        "{}",
        load.len()
    );
    assert!(phased("steady").is_some() && phased("saturation").is_some());
}

super::binding::head_form! {
#[test]
fn a_pick_that_unwinds_in_a_phase_hands_the_table_the_completion_it_pushed() {
    let arena = arena_with(4, 8);
    let mut drive = Drive::over(&arena);
    seconds::begin();
    drive.write(0, UNIT);
    drive.control.tick(64);
    drive.control.unwind_next(Some(Unwind::Pushed));
    seconds::turn(0);
    let picked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        drive.table.poll(&mut drive.out);
    }));
    seconds::end();
    assert!(picked.is_err(), "the pick's unwind reaches the caller");
    assert!(matches!(drive.out.as_slice(), [Terminal::Written { .. }]));
}
}

/// Two reads go out at 1,000 us, one more read and a write at 3,000 us. The device ends all that stand at 5,000 us and
/// at 9,000 us, where a write of 8,000 us had joined them. The write of 9,000 us has no end inside the phase.
#[test]
fn a_phase_counts_the_commands_the_driver_took_and_times_those_it_ended_by_their_kind() {
    let arena = arena_with(4, 8);
    let mut drive = Drive::over(&arena);
    drive.write(7, UNIT);
    seconds::begin();
    drive.poll(1_000, true);
    drive.read(0);
    drive.read(1);
    drive.poll(3_000, false);
    drive.read(2);
    drive.write(3, UNIT);
    assert_eq!(drive.poll(5_000, true), 4);
    drive.poll(8_000, false);
    drive.write(4, UNIT);
    assert_eq!(drive.poll(9_000, true), 1);
    drive.write(5, UNIT);
    seconds::end();
    let reads = Commands {
        count: 3,
        timed: 3,
        sum_us: 4_000 + 4_000 + 2_000,
        longest_us: 4_000,
    };
    let writes = Commands {
        count: 3,
        timed: 2,
        sum_us: 2_000 + 1_000,
        longest_us: 2_000,
    };
    assert_eq!(seconds::commands(), [reads, writes]);
    let stated = serde_json::json!({"count": 3, "timed": 3, "mean_us": 3_333, "longest_us": 4_000});
    assert_eq!(reads.stated(), stated);
    let none = serde_json::json!({"count": 0, "timed": 0, "mean_us": null, "longest_us": null});
    seconds::begin();
    assert_eq!(
        seconds::commands().map(|kind| kind.stated()),
        [none.clone(), none]
    );
    seconds::end();
    drive.poll(10_000, true);
}

#[test]
fn a_thread_that_times_no_read_counts_it_and_times_the_write_beside_it() {
    let arena = arena_with(4, 8);
    let mut drive = Drive::over(&arena);
    seconds::times_reads(false);
    seconds::begin();
    drive.poll(1_000, true);
    drive.read(0);
    drive.read(1);
    assert_eq!(drive.poll(3_000, true), 2);
    drive.read(2);
    drive.write(3, UNIT);
    assert_eq!(drive.poll(5_000, true), 2);
    seconds::end();
    let counted = seconds::commands().map(|kind| (kind.count, kind.timed, kind.sum_us));
    assert_eq!(counted, [(3, 0, 0), (1, 1, 2_000)]);
}

super::binding::head_form! {
#[test]
fn a_second_counts_its_payload_writes_by_length_the_writes_below_the_payload_and_each_break_in_place()
 {
    use crate::storage::volume_fixture::{arena_classed, device_with};
    const KIB: u64 = 1 << 10;
    const PAYLOAD: u64 = 1 << 20;
    let arena = arena_classed((8, 262_144), (1, 16_384));
    let mut drive = Drive::on(device_with(7, 262_144), &arena);
    seconds::payload_from(Some(PAYLOAD));
    seconds::begin();
    drive.poll(0, true);
    let mut at = PAYLOAD;
    for kib in [124, 128, 248, 252, 256] {
        drive.write_at(at, kib * KIB);
        at += kib * KIB;
    }
    drive.write_at(PAYLOAD - 4 * KIB, 4 * KIB);
    drive.write_at(at, 4 * KIB);
    assert_eq!(drive.poll(500_000, true), 7);
    drive.poll(1_000_000, true);
    drive.write_at(at + 4 * KIB, 256 * KIB);
    drive.read(0);
    assert_eq!(drive.poll(1_500_000, true), 2);
    let counted = |second: &Second| (second.payload, second.apart);
    let ended = seconds::end();
    seconds::payload_from(None);
    let payload = |sizes, outside| Some(Payload { sizes, outside });
    assert_eq!(
        ended.iter().map(counted).collect::<Vec<_>>(),
        [
            (payload([2, 2, 2], 1), Some(2)),
            (payload([0, 0, 1], 0), Some(1)),
        ],
        "a write below the payload breaks the order as it goes out and again as the payload resumes, and a read \
         elsewhere breaks it once; a second that begins behind the last command's end counts no break"
    );
}
}

#[test]
fn a_thread_that_was_told_no_payload_states_no_sizes_and_one_that_times_no_read_states_no_break() {
    let arena = arena_with(4, 8);
    let mut drive = Drive::over(&arena);
    seconds::times_reads(false);
    seconds::begin();
    drive.poll(1_000, true);
    drive.write(3, UNIT);
    assert_eq!(drive.poll(3_000, true), 1);
    let ended = seconds::end();
    seconds::times_reads(true);
    let counted: Vec<_> = (ended.iter())
        .map(|second| (second.payload, second.apart))
        .collect();
    assert_eq!(counted, [(None, None)]);
}
