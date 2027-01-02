//! The runs of a capture pass of the plan's owner on a rotating disk, beside a mix of hits and fills, counted by the
//! rule of an `st1` volume.

use std::collections::VecDeque;
use std::sync::atomic::Ordering;

use super::first_pass::ask;
use super::pace::Projected;
use super::{
    LAB, REQUESTS, ROUND_US, Round, SlotRun, Stepping, TURN_ROUNDS, Upload, WHOLE_SLOT, configured,
    get, hdd_facts, holding_mib, opened, planned_on, put_for, rotating, single_reach_served,
    turning_key,
};
use crate::bind::DeviceKind;
use crate::failover::records::{FIRST_SLOT_UNIT, delta_blocks};
use crate::host::config::{Config, ENGINE_BYTES};
use crate::host::duties::capture_tests::project_members;
use crate::host::duties::roll_tests;
use crate::host::recover::Role;
use crate::host::serve::loop_tests::journal_units;
use crate::host::{Exit, Rerun};
use crate::net::owner_tests::OWNER;
use crate::net::{Outcome as Fetched, UploadOutcome};
use crate::storage::IO_UNIT;
use crate::storage::device::sim::{Captured, Fault};
use crate::storage::device::{DeviceStatus, Operation};

const MIB: u64 = 1 << 20;
const SECOND_US: u64 = 1_000_000;

/// One command as the device took it: its operation and its bytes from the first to the one behind the last.
type Sent = (Operation, u64, u64);

/// The visits that an `st1` volume counts for `sent`, in the order the device took them: it joins a command to the
/// visit ahead where the two are of one operation, the command begins where the visit ends, and the visit then holds
/// 1 MiB at the most.
fn visits(sent: impl IntoIterator<Item = Sent>) -> u64 {
    let (mut counted, mut last) = (0, None::<Sent>);
    for (operation, start, end) in sent {
        let joined = last
            .filter(|&(ahead, from, to)| (ahead, to) == (operation, start) && end - from <= MIB);
        counted += u64::from(joined.is_none());
        last = Some((operation, joined.map_or(start, |(_, from, _)| from), end));
    }
    counted
}

#[test]
fn a_visit_is_a_run_of_adjoining_commands_of_one_operation_up_to_1_mib() {
    let (write, read) = (Operation::Write, Operation::Read);
    let quarter = MIB / 4;
    let run = |operation, from: u64| {
        (0..4).map(move |at| (operation, from + at * quarter, from + (at + 1) * quarter))
    };
    assert_eq!(visits([]), 0);
    assert_eq!(visits(run(write, 0)), 1);
    assert_eq!(visits(run(write, 0).chain(run(write, MIB))), 2, "2 MiB");
    assert_eq!(visits(run(write, 0).chain(run(read, 0))), 2, "read back");
    assert_eq!(visits(run(read, 0).chain(run(write, MIB))), 2, "turned");
    let parted = run(write, 0).take(2).chain(run(read, 8 * MIB));
    assert_eq!(visits(parted.chain(run(write, 0).skip(2))), 3, "a break");
}

/// What the device took in [`WINDOW_US`] from the first unit write of a pass at its long interval.
struct Beside {
    sent: Vec<(Sent, bool)>,
    hits: u64,
    fills: u64,
}

const WINDOW_US: u64 = 4 * SECOND_US;
const UNITS: u32 = 11_709;

/// Runs a tenure of an owner of 480,000 objects to its first pass behind the time ceiling, and beside that pass a
/// mix of fills of 241,664 bytes and of hits on them.
fn beside_a_mix() -> Beside {
    let _memory = holding_mib(2_000);
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: 480_000,
        volume_bytes: 8 << 30,
        engine_bytes: 2 * ENGINE_BYTES,
        ..configured()
    };
    let plan = planned_on(&config, DeviceKind::Hdd).expect("the sizing plans");
    let volume = rotating(&plan, config.volume_bytes);
    let _projected = Projected;
    project_members(Some(480_000));
    let each = SlotRun {
        each: true,
        ..SlotRun::default()
    };
    WHOLE_SLOT.set(Some((UNITS, each)));
    let layout = plan.layout();
    let pages =
        |units: std::ops::Range<u64>| units.start * IO_UNIT as u64..units.end * IO_UNIT as u64;
    let slots = pages(FIRST_SLOT_UNIT..journal_units(&layout).start);
    let object = vec![0x5A_u8; 241_664];
    let (mut open, mut rounds, mut from, mut offered) = (false, 0_u64, None::<u64>, 0_u64);
    let mut uploads: [(Upload, Option<u32>); 6] = Default::default();
    let (mut sent, mut fetches) = (0_u32, [None, None]);
    let mut kept = VecDeque::<u32>::new();
    let mut asked = [None::<u32>; 2];
    let mut beside = Beside {
        sent: Vec::new(),
        hits: 0,
        fills: 0,
    };
    let mut first = None::<u64>;
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        let capture = round.control.capture();
        round.control.clear_capture();
        assert!(!capture.overflow, "premise: the capture holds every event");
        rounds += 1;
        if !open {
            open = rounds.is_multiple_of(50) && opened(&volume);
            TURN_ROUNDS.set(if open { 4 } else { 1 });
            return;
        }
        let running = WHOLE_SLOT.get().is_some_and(|(_, run)| run.running);
        if !running && first.is_none() {
            let elapsed = now - *from.get_or_insert(now);
            while offered < elapsed * 7_150 / SECOND_US {
                offered += 1;
                let _ = round.storage.probe_fill(now * 1_000);
            }
            return;
        }
        // From here the device takes 1 ms for a command, and the clients hold six fills and two hits.
        TURN_ROUNDS.set(1);
        round.pace.set(10);
        for event in &capture.events {
            let Captured::Submitted {
                operation, device, ..
            } = *event
            else {
                continue;
            };
            let of_pass = slots.contains(&device.start());
            if of_pass && operation == Operation::Write {
                first.get_or_insert(now);
            }
            if first.is_some() {
                let command = (operation, device.start(), device.end());
                beside.sent.push((command, of_pass));
            }
        }
        if first.is_some_and(|first| now - first >= WINDOW_US) {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        for (at, (upload, named)) in uploads.iter_mut().enumerate() {
            let n = *named.get_or_insert_with(|| {
                sent += 1;
                sent - 1
            });
            let body = (&object[..], 3_600_000);
            let client = &mut round.clients[at % 2];
            let ended = put_for(client, upload, (turning_key(n), 0), body, now).0;
            if let Some(outcome) = ended {
                assert_eq!(outcome, UploadOutcome::Published, "a fill of the mix");
                kept.push_back(n);
                (*named, beside.fills) = (None, beside.fills + 1);
            }
        }
        for (client, (fetch, asked)) in
            (round.clients.iter_mut()).zip(fetches.iter_mut().zip(&mut asked))
        {
            if asked.is_none() && kept.len() > 8 {
                *asked = kept.pop_front();
            }
            let Some(n) = *asked else { continue };
            if let Some((outcome, bytes)) = get(client, fetch, turning_key(n), now) {
                assert_eq!((outcome, bytes.len()), (Fetched::Complete, object.len()));
                (*asked, beside.hits) = (None, beside.hits + 1);
            }
        }
    };
    let stepping = Stepping {
        view_us: 500_000,
        ..LAB
    };
    let exit = single_reach_served(
        (DeviceKind::Hdd, hdd_facts(config.volume_bytes)),
        &plan,
        config.volume_bytes,
        (Role::Fresh, &volume),
        (2, Some(stepping)),
        script,
    );
    assert_eq!(exit, Exit::Stopped);
    beside
}

/// The bound: at its long interval a pass moves 1 MiB a second to its slot and 1 MiB back, one visit each, and each
/// of the two parts at most one visit of the mix. Runs of 512 KiB make four visits of their own a second, and a write
/// of 1 MiB read back in transfers makes five. A read-back leaves beside the next write, so the pass comes between two
/// commands of the mix once a second, and twice where each leaves alone.
#[test]
fn a_pass_beside_a_mix_on_a_rotating_disk_makes_two_visits_a_second_and_comes_between_the_mix_once_a_second()
 {
    let beside = beside_a_mix();
    let seconds = WINDOW_US / SECOND_US;
    let of = |operation: Operation| {
        let pass = beside
            .sent
            .iter()
            .filter(|(sent, pass)| *pass && sent.0 == operation);
        pass.map(|((_, start, end), _)| end - start).sum::<u64>() / MIB
    };
    let moved = [Operation::Write, Operation::Read].map(of);
    assert!(
        moved
            .iter()
            .all(|moved| (seconds - 1..=seconds + 1).contains(moved)),
        "premise: the pass writes and reads back 1 MiB a second, {moved:?} in {seconds} s"
    );
    let whole = visits(beside.sent.iter().map(|(sent, _)| *sent));
    let mix = visits((beside.sent.iter()).filter_map(|(sent, pass)| (!pass).then_some(*sent)));
    let own = visits((beside.sent.iter()).filter_map(|(sent, pass)| pass.then_some(*sent)));
    assert!(
        mix >= 100 * seconds && beside.hits >= 50 * seconds && beside.fills >= 50 * seconds,
        "premise: {mix} visits, {} hits and {} fills of the mix in {seconds} s",
        beside.hits,
        beside.fills
    );
    let cost = whole - mix;
    let ahead = [false]
        .into_iter()
        .chain(beside.sent.iter().map(|(_, pass)| *pass));
    let comes = beside
        .sent
        .iter()
        .zip(ahead)
        .filter(|((_, pass), ahead)| *pass && !ahead);
    let comes = comes.count() as u64;
    assert!(
        comes <= seconds + 1,
        "the pass comes between the mix's commands {comes} times in {seconds} s"
    );
    assert!(
        own <= 2 * (seconds + 1) && cost <= 2 * own,
        "the pass costs {cost} visits in {seconds} s beside the mix's {mix}, {own} of them its own commands'"
    );
}

/// Three runs of the first pass of a tenure: two of 256 units and one of 88.
const STAGE: u32 = 600;
const RUN: u32 = 256;
/// The units of one transfer of the device.
const TRANSFER: u32 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plant {
    Nothing,
    /// The second half of this unit changes on the device ahead of the first read-back of its run.
    Torn(u32),
    /// The third transfer of the first read-back fails, and the fourth stays out for [`HELD`] rounds.
    FailedRead,
    /// The third transfer of each read-back of the first run fails.
    Unread,
    /// The third transfer of the first write fails.
    FailedWrite,
    /// The pass is the tenure's second, and a restart is asked this many rounds behind its first turn at the device.
    Restart(u64),
}

const HELD: u64 = 40;

#[derive(Debug, Default)]
struct Ran {
    /// The commands of the pass: the round, the operation, the first unit and the units. Transfers that one round
    /// sent to adjoining places are one.
    commands: Vec<(u64, Operation, u32, u32)>,
    /// The round of the pass's first turn at its unit commands.
    given: Option<u64>,
    /// The record names the pass's checkpoint at the end.
    published: bool,
    /// The units of the stage that stand whole in the slot at the end.
    whole: u32,
}

impl Ran {
    fn sent(&self) -> Vec<(Operation, u32, u32)> {
        (self.commands.iter())
            .map(|&(_, operation, unit, units)| (operation, unit, units))
            .collect()
    }
}

/// Runs one pass of a tenure on a rotating disk over a stage of [`STAGE`] units, each its number in its last four bytes,
/// to its publication or to the end of the tenure that a restart asks for.
fn pass(plant: Plant) -> Ran {
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: 32_768,
        ..configured()
    };
    let plan = planned_on(&config, DeviceKind::Hdd).expect("the sizing plans");
    let volume = rotating(&plan, config.volume_bytes);
    let _projected = Projected;
    let each = SlotRun {
        each: true,
        ..SlotRun::default()
    };
    WHOLE_SLOT.set(Some((STAGE, each)));
    let layout = plan.layout();
    let (mut ran, mut rounds) = (Ran::default(), 0_u64);
    let (mut start, mut held, mut planted) = (None::<u64>, None, false);
    let second = matches!(plant, Plant::Restart(_));
    let mut stood = None::<u64>;
    REQUESTS.set(second.then(Vec::new));
    roll_tests::reset();
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        let capture = round.control.capture();
        round.control.clear_capture();
        let run = WHOLE_SLOT.get().map_or(each, |(_, run)| run);
        if second && run.passes == 0 {
            return;
        }
        if second && !run.running && start.is_none() {
            // The changes above the first pass's cut make the second due at the ceiling and leave an exit its reach.
            TURN_ROUNDS.set(20);
            let blocks = delta_blocks(&layout);
            let cut = *stood.get_or_insert(volume.shard().cut);
            let above = round.storage.with_suffix(|log| log.head() - cut);
            if above.is_ok_and(|above| above < blocks * 3 / 8) {
                for _ in 0..2_000 {
                    let _ = round.storage.probe_append(round.now * 1_000);
                }
            }
            return;
        }
        TURN_ROUNDS.set(1);
        let given = run.given;
        if let (None, Some((_, slot, _))) = (start, given) {
            let first = layout.prefix_unit(slot, 0).expect("the slot's first unit");
            (start, ran.given) = (Some(first * IO_UNIT as u64), Some(rounds));
        }
        let Some(start) = start else { return };
        let slot = start..start + u64::from(STAGE) * IO_UNIT as u64;
        for event in &capture.events {
            let Captured::Submitted {
                token,
                operation,
                device,
                ..
            } = *event
            else {
                continue;
            };
            if !slot.contains(&device.start()) {
                continue;
            }
            let unit = ((device.start() - start) / IO_UNIT as u64) as u32;
            let units = device.byte_len() / IO_UNIT as u32;
            match ran.commands.last_mut() {
                Some((at, of, first, count))
                    if (*at, *of, *first + *count) == (rounds, operation, unit) =>
                {
                    *count += units;
                }
                _ => ran.commands.push((rounds, operation, unit, units)),
            }
            let third = unit == 2 * TRANSFER && !planted;
            if plant == Plant::Unread && operation == Operation::Read && unit == 2 * TRANSFER {
                let failed = Fault::Status(DeviceStatus::Kernel(-5));
                round.control.fault(token, failed);
            }
            match (plant, operation) {
                (Plant::Torn(torn), Operation::Read)
                    if unit <= torn && torn < unit + units && !planted =>
                {
                    let half = start as usize + torn as usize * IO_UNIT + IO_UNIT / 2;
                    round.control.write_device(half, &[0xA5; IO_UNIT / 2]);
                    planted = true;
                }
                (Plant::FailedRead, Operation::Read) | (Plant::FailedWrite, Operation::Write)
                    if third =>
                {
                    round
                        .control
                        .fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                    planted = true;
                }
                (Plant::FailedRead, Operation::Read) if planted && held.is_none() => {
                    round.control.hold(token);
                    held = Some((token, rounds + HELD));
                }
                _ => {}
            }
        }
        if let Some((token, _)) = held.filter(|(_, until)| rounds == *until) {
            round.control.release(token);
        }
        match (plant, ran.given) {
            (Plant::Restart(behind), Some(given)) => {
                if rounds == given + behind {
                    ask(&volume, 1);
                }
            }
            _ if volume.shard().checkpoint.is_some()
                || plant == Plant::Unread && ran.commands.len() > 1 && !run.running =>
            {
                round.stop.store(true, Ordering::Relaxed);
            }
            _ => {}
        }
    };
    let exit = single_reach_served(
        (DeviceKind::Hdd, hdd_facts(config.volume_bytes)),
        &plan,
        config.volume_bytes,
        (Role::Fresh, &volume),
        (1, Some(LAB)),
        script,
    );
    REQUESTS.set(None);
    let ends = match second {
        true => Exit::Rerun(Rerun::Planned),
        false => Exit::Stopped,
    };
    assert_eq!(exit, ends, "{plant:?}: {ran:?}");
    let record = volume.shard();
    ran.published = record.checkpoint.is_some() && stood.is_none_or(|cut| record.cut != cut);
    let start = start.expect("the pass reached its units") as usize;
    let media = volume.media.borrow();
    let unit = |at: u32| {
        let from = start + at as usize * IO_UNIT;
        media[from..from + IO_UNIT].split_at(IO_UNIT - 4)
    };
    let (body, _) = unit(0);
    let whole = |at: &u32| unit(*at) == (body, &at.to_le_bytes()[..]);
    ran.whole = match body.iter().any(|&byte| byte != 0) {
        true => (0..STAGE).filter(whole).count() as u32,
        false => 0,
    };
    ran
}

const WRITE: Operation = Operation::Write;
const READ: Operation = Operation::Read;
/// The commands behind the first run's own and the second run's write.
const REST: [(Operation, u32, u32); 3] = [
    (READ, RUN, RUN),
    (WRITE, 2 * RUN, STAGE - 2 * RUN),
    (READ, 2 * RUN, STAGE - 2 * RUN),
];

fn behind(first: &[(Operation, u32, u32)]) -> Vec<(Operation, u32, u32)> {
    first.iter().copied().chain(REST).collect()
}

#[test]
fn a_pass_on_a_rotating_disk_sends_each_run_of_1_mib_at_once_and_moves_64_units_of_it_a_turn() {
    let ran = pass(Plant::Nothing);
    let first = [(WRITE, 0, RUN), (READ, 0, RUN), (WRITE, RUN, RUN)];
    assert_eq!(ran.sent(), behind(&first));
    assert_eq!((ran.published, ran.whole), (true, STAGE), "{ran:?}");
    let given = ran.given.expect("the pass ran");
    let at: Vec<u64> = ran.commands.iter().map(|command| command.0).collect();
    assert!(
        at[0] - given >= 4 && at[5] - at[4] > 4,
        "four turns fill the buffer of a write, and four compare a read-back ahead of the next: {ran:?}"
    );
    assert_eq!(
        (at[1], at[3]),
        (at[2], at[4]),
        "a read-back leaves in the turn of the write behind it, and ahead of it: {ran:?}"
    );
}

/// A read-back that ends at the first transfer's units leaves the change unread, and one that takes the run as unequal
/// from there writes more than the one unit again.
#[test]
fn a_unit_that_changed_in_any_transfer_of_a_run_is_found_and_written_again_alone() {
    for torn in [0, 63, 64, 200, 255] {
        let ran = pass(Plant::Torn(torn));
        let first = [
            (WRITE, 0, RUN),
            (READ, 0, RUN),
            (WRITE, RUN, RUN),
            (WRITE, torn, 1),
            (READ, torn, RUN - torn),
        ];
        assert_eq!(ran.sent(), behind(&first), "unit {torn}");
        assert_eq!((ran.published, ran.whole), (true, STAGE), "unit {torn}");
    }
}

#[test]
fn a_transfer_that_fails_fails_its_whole_run_once_every_other_transfer_has_ended() {
    let ran = pass(Plant::FailedRead);
    let first = [
        (WRITE, 0, RUN),
        (READ, 0, RUN),
        (WRITE, RUN, RUN),
        (READ, 0, RUN),
    ];
    assert_eq!(ran.sent(), behind(&first));
    let at: Vec<u64> = ran.commands.iter().map(|command| command.0).collect();
    assert!(
        at[3] - at[1] >= HELD,
        "the run is read again behind the transfer that stayed out: {ran:?}"
    );
    assert_eq!((ran.published, ran.whole), (true, STAGE), "{ran:?}");

    let ran = pass(Plant::FailedWrite);
    let first = [
        (WRITE, 0, RUN),
        (WRITE, 0, RUN),
        (READ, 0, RUN),
        (WRITE, RUN, RUN),
    ];
    assert_eq!(ran.sent(), behind(&first));
    assert_eq!((ran.published, ran.whole), (true, STAGE), "{ran:?}");
}

/// The write of the second run stands on the device when the first run's read-back fails for good.
#[test]
fn a_run_that_never_reads_back_ends_the_pass_behind_the_next_run_s_write_and_publishes_nothing() {
    let ran = pass(Plant::Unread);
    let read = (READ, 0, RUN);
    assert_eq!(
        ran.sent(),
        [(WRITE, 0, RUN), read, (WRITE, RUN, RUN), read, read, read],
        "three tries more, and no further run"
    );
    assert!(!ran.published, "{ran:?}");
}

/// A restart that finds the pass under way takes the checkpoint that stands and drops the pass. The requests fall in
/// each turn of the pass's first run: while its buffer fills, while its write is out, while its read-back waits and is
/// out, and between the turns that compare it. A second run's write that is staged by then goes out as well.
#[test]
fn a_restart_asked_at_any_turn_of_a_run_ends_behind_that_run_and_publishes_no_part_of_the_pass() {
    // At the long interval the second run is due 10,000 rounds behind the first.
    let whole = pass(Plant::Restart(12_000));
    let given = whole.given.expect("the pass ran");
    let at = |nth: usize| whole.commands[nth].0 - given;
    let asked: Vec<u64> = (0..=at(0) + 1).chain(at(1) - 1..=at(1) + 6).collect();
    let sent = crate::failover::sim::on_threads(asked.len(), |nth| {
        let rounds = asked[nth];
        let _memory = holding_mib(170);
        let ran = pass(Plant::Restart(rounds));
        assert!(!ran.published, "asked {rounds} rounds behind: {ran:?}");
        let runs = ran.sent();
        assert!(
            [
                &[][..],
                &[(WRITE, 0, RUN)],
                &[(WRITE, 0, RUN), (WRITE, RUN, RUN)],
                &[(WRITE, 0, RUN), (READ, 0, RUN), (WRITE, RUN, RUN)]
            ]
            .contains(&&runs[..]),
            "asked {rounds} rounds behind: {ran:?}"
        );
        runs.len()
    });
    assert!(
        [1, 2, 3].iter().all(|count| sent.contains(count)),
        "premise: the requests fall ahead of the read-back and behind it: {sent:?}"
    );
}
