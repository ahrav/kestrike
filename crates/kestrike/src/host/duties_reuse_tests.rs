use super::*;
use crate::failover::records::{FIRST_SLOT_UNIT, Reach};
use crate::host::duties::Set;
use crate::host::duties::capture::{Ahead, Pace, publish_ahead_due};
use crate::storage::device::sim::{Captured, Fault};
use crate::storage::device::{DeviceStatus, Operation};
use crate::storage::{IO_UNIT, LSN_LIMIT};

#[derive(Debug, Default)]
struct Passes {
    staged: Vec<(u32, u32)>,
    published: u64,
    abandoned: u64,
    refused: u64,
    roll_due: bool,
    /// Turns of the duties, and writes of the metadata area's slot units and delta region that were submitted, while
    /// the device held a unit write's completion.
    held: (u32, u32),
    /// The last sampled value of `log.turning()`.
    turning: Option<u64>,
}

/// `Unit` selects the write fault or delay for the designated pass.
#[derive(Clone, Copy)]
enum Unit {
    /// The device returns `DeviceStatus::Kernel(-5)` for slot-unit writes while the selected pass is faulting.
    Failed,
    /// The device holds the completion of one slot-unit write of the selected pass through this many turns of the
    /// duties.
    Held(u32),
    /// The device returns `DeviceStatus::Kernel(-5)` for the first delta-block write submitted after `passes`
    /// appends a record during the selected pass.
    Block,
}

fn slot_unit(start: u64) -> bool {
    let unit = start / IO_UNIT as u64;
    (FIRST_SLOT_UNIT..layout().units - region()).contains(&unit)
}

fn metadata_unit(start: u64) -> bool {
    (FIRST_SLOT_UNIT..layout().units).contains(&(start / IO_UNIT as u64))
}

fn passes(reach: Reach, failing: Option<(u32, Unit)>, ended: impl Fn(&Passes) -> bool) -> Passes {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties_under(&stage, policy_every(NEVER));
        let (mut seen, mut reached) = (Passes::default(), false);
        let (faulting, done) = (Cell::new(false), Cell::new(false));
        let (held, release, behind) = (Cell::new(None), Cell::new(false), Cell::new(0_u32));
        let (appended, failed) = (Cell::new(false), Cell::new(false));
        let storage = stage.storage;
        let mut turns = 0_u32;
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                for event in &rounds.control.capture().events {
                    if let Captured::Submitted {
                        token,
                        operation: Operation::Write,
                        device,
                        ..
                    } = *event
                        && metadata_unit(device.start())
                    {
                        behind.set(behind.get() + u32::from(held.get().is_some()));
                        match failing {
                            Some((_, Unit::Block))
                                if appended.get()
                                    && !slot_unit(device.start())
                                    && !failed.replace(true) =>
                            {
                                let status = Fault::Status(DeviceStatus::Kernel(-5));
                                rounds.control.try_fault(token, status).unwrap();
                            }
                            Some((_, unit)) if faulting.get() && slot_unit(device.start()) => {
                                match unit {
                                    Unit::Failed => {
                                        let status = Fault::Status(DeviceStatus::Kernel(-5));
                                        rounds.control.try_fault(token, status).unwrap();
                                    }
                                    Unit::Held(_) if held.get().is_none() && !release.get() => {
                                        rounds.control.try_hold(token).unwrap();
                                        held.set(Some(token));
                                    }
                                    Unit::Held(_) | Unit::Block => {}
                                }
                            }
                            _ => {}
                        }
                    }
                }
                if release.get()
                    && let Some(token) = held.take()
                {
                    rounds.control.release(token);
                }
                rounds.control.clear_capture();
                if done.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                turns += 1;
                let exit = duties.turn(owner, now);
                if !reached && matches!(duties.possible, Set::Here(_)) {
                    let Set::Here(set) = std::mem::replace(&mut duties.possible, Set::Away) else {
                        unreachable!()
                    };
                    duties.possible = Set::Here(set.drained(reach != Reach::Shared));
                    reached = true;
                }
                if let Some(stage) = pass_stage(&duties)
                    && seen.staged.last() != Some(&stage)
                {
                    seen.staged.push(stage);
                }
                let counter = pass_stage(&duties).map(|(counter, _)| counter);
                faulting.set(counter.is_some() && counter == failing.map(|(pass, _)| pass));
                if faulting.get() && matches!(failing, Some((_, Unit::Block))) && !appended.get() {
                    appended.set(matches!(storage.probe_append(now * 1_000), Some(Ok(_))));
                }
                seen.turning = storage.with_suffix(|log| log.turning()).ok().flatten();
                seen.held = (seen.held.0 + u32::from(held.get().is_some()), behind.get());
                if let Some((_, Unit::Held(turns))) = failing {
                    release.set(seen.held.0 >= turns);
                }
                seen.roll_due = duties.roll_due();
                let capture = duties.capture.as_mut().unwrap();
                (seen.published, seen.abandoned) = (capture.published, capture.abandoned);
                seen.refused = capture.refused;
                if reached && duties.open == Open::Opened && matches!(capture.pass, Pass::Idle) {
                    capture.publish_due = true;
                }
                done.set(ended(&seen) || turns > 20_000);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        seen
    })
}

fn slots(seen: &Passes) -> Vec<u32> {
    seen.staged.iter().map(|&(_, slot)| slot).collect()
}

#[test]
fn a_tenure_of_single_reach_stages_a_slot_it_left_and_one_of_shared_reach_stages_each_slot_once() {
    assert_eq!(layout().slots, 3, "premise: the fixture's layout");
    let single = passes(Reach::Instance, None, |seen| seen.published == 8);
    assert_eq!(slots(&single), [1, 0, 1, 0, 1, 0, 1, 0], "{single:?}");
    assert_eq!(
        (single.published, single.refused, single.roll_due),
        (8, 0, false),
        "{single:?}"
    );
    assert!(single.turning.is_some(), "{single:?}");
    let shared = passes(Reach::Shared, None, |seen| seen.roll_due);
    assert_eq!(slots(&shared), [1, 0, 2], "{shared:?}");
    assert_eq!((shared.published, shared.roll_due), (3, true), "{shared:?}");
}

#[test]
fn a_pass_abandoned_behind_a_failed_unit_write_leaves_each_slot_one_stage_for_the_rest_of_the_tenure()
 {
    let seen = passes(Reach::Instance, Some((3, Unit::Failed)), |seen| {
        seen.roll_due
    });
    assert_eq!(
        slots(&seen),
        [1, 0, 1, 2],
        "the third pass takes slot 1 again, and behind its failed write each pass takes a slot that no earlier \
         pass of the tenure staged: {seen:?}"
    );
    assert_eq!(
        (seen.published, seen.abandoned, seen.roll_due),
        (3, 1, true),
        "{seen:?}"
    );
    assert!(seen.refused >= 1, "{seen:?}");
}

#[test]
fn a_delta_block_s_failed_write_leaves_each_slot_one_stage_and_ends_the_log_s_ring_for_the_rest_of_the_tenure()
 {
    let seen = passes(Reach::Instance, Some((3, Unit::Block)), |seen| {
        seen.roll_due
    });
    assert_eq!(
        slots(&seen),
        [1, 0, 1, 2],
        "the third pass takes slot 1 again, and behind the block's failed write each pass takes a slot that no \
         earlier pass of the tenure staged: {seen:?}"
    );
    assert_eq!(
        (seen.turning, seen.roll_due),
        (None, true),
        "the log turns no more and the tenure asks its roll: {seen:?}"
    );
    assert_eq!(seen.published + seen.abandoned, 4, "{seen:?}");
}

#[test]
fn a_tenure_stages_no_slot_and_writes_no_unit_or_block_while_a_unit_write_s_completion_is_out() {
    let held = Some((3, Unit::Held(5_000)));
    let seen = passes(Reach::Instance, held, |seen| seen.published == 3);
    assert_eq!(
        slots(&seen),
        [1, 0, 1],
        "the third pass takes slot 1 again, and no pass stages a slot while its write is out: {seen:?}"
    );
    assert_eq!(
        (seen.published, seen.abandoned, seen.held),
        (3, 0, (5_000, 0)),
        "through 5,000 turns with the completion out the pass holds its stage and the tenure submits no write \
         of a slot unit or a delta block; the pass publishes behind the completion: {seen:?}"
    );
}

/// The delta region of [`carried`]'s log in blocks, the duties' margin and the time of one pass.
const REGION: u64 = 4_096;
const MARGIN: u64 = 128;
const PASS_US: u64 = 12_000_000;
/// One step of [`carried`]'s clock.
const TICK_US: u64 = 1_000;

#[derive(Debug, PartialEq, Eq)]
struct Carried {
    /// The blocks by which each pass raised the floor that the log's capacity counts.
    freed: Vec<u64>,
    /// The blocks the log took until the last pass ended, and that time in microseconds.
    taken: (u64, u64),
    /// The longest time over which the log took no block, in microseconds.
    longest_stop_us: u64,
}

fn carried(blocks_a_pass: u64) -> Carried {
    tenure(|_| blocks_a_pass, (10, TICK_US), None)
}

/// [`tenure`] stops on the first tick with `now >= END_US` if passes remain.
const END_US: u64 = 600_000_000;

/// Each `tick_us` step calls [`publish_ahead_due`] if the log is between passes. The simulation ends when `passes`
/// passes finish or on the first tick at or after [`END_US`]. `load(now)` gives the offered rate in blocks per
/// [`PASS_US`]: the three windows state that rate when `view_us` is `None`. With `Some(view_us)`,
/// [`Pace::sample`] derives the windows from `head`. A pass cuts at its starting `head`. The first tick at or after
/// the `PASS_US` deadline advances `floor` to that cut.
fn tenure(
    load: impl Fn(u64) -> u64,
    (passes, tick_us): (usize, u64),
    view_us: Option<u64>,
) -> Carried {
    let start = 1_000;
    let (mut floor, mut head, mut now) = (start, start, 0);
    let mut pass: Option<(u64, u64)> = None;
    let (mut freed, mut pace) = (Vec::new(), Pace::default());
    let (mut offered, mut stop_us, mut longest_stop_us) = (0, 0, 0);
    loop {
        if let Some((cut, _)) = pass.take_if(|(_, ends)| *ends <= now) {
            freed.push(cut - floor);
            floor = cut;
        }
        if freed.len() == passes || now >= END_US {
            break;
        }
        let capacity = floor + REGION;
        if pass.is_none() {
            let log = Ahead {
                head,
                room: Some((capacity - head, LSN_LIMIT + 1 - capacity)),
                turning: Some((floor, 0)),
                reach: REGION / 2,
            };
            let (windows, moving) = match view_us {
                Some(view_us) => {
                    let sampled = pace.sample(view_us, now, head);
                    (sampled.seen, sampled.moving)
                }
                None => ([(load(now), PASS_US); 3], true),
            };
            let pass_us = u128::from(PASS_US);
            let record = (true, Some(floor));
            if publish_ahead_due(&log, record, MARGIN, pass_us, windows, moving) {
                pass = Some((head, now + PASS_US));
                pace.pass_starts();
            }
        }
        stop_us = match capacity - head {
            0 => stop_us + tick_us,
            _ => 0,
        };
        longest_stop_us = longest_stop_us.max(stop_us);
        offered += load(now) * tick_us;
        let came = (offered / PASS_US).min(capacity - head);
        head += came;
        offered = match capacity - head {
            0 => 0,
            _ => offered - came * PASS_US,
        };
        now += tick_us;
    }
    Carried {
        freed,
        taken: (head - start, now),
        longest_stop_us,
    }
}

#[test]
fn a_log_that_fills_in_a_quarter_of_a_pass_starts_each_pass_at_its_margin_and_frees_the_region_less_the_margin()
 {
    let seen = carried(4 * REGION);
    assert!(
        seen.freed.iter().all(|&freed| freed >= REGION - MARGIN),
        "each pass starts with at most the margin left, so its cut frees the region less the margin, above the \
         four fifths of a region that are wanted; a pass that leads the capacity by the blocks it lets in starts \
         at once and frees nothing or the whole region in turn, half a region a pass: {seen:?}"
    );
    let (taken, span_us) = seen.taken;
    let fill_us = PASS_US / 4;
    assert!(
        taken >= 10 * (REGION - MARGIN) && span_us <= 10 * (PASS_US + fill_us),
        "ten passes take ten regions less the margin within ten passes and ten fills of the log, J / (P + J / r) \
         where passes back to back take J / (2 P): {seen:?}"
    );
    assert!(
        seen.longest_stop_us <= PASS_US,
        "the log stands full from the margin's fill to the pass's end, one pass at the most: {seen:?}"
    );
}

#[test]
fn a_log_that_fills_in_more_than_one_pass_leads_its_capacity_by_the_blocks_a_pass_lets_in_and_the_margin()
 {
    let [quarter, half, under_one] = [REGION / 4, REGION / 2, REGION - 1].map(carried);
    assert_eq!(
        quarter,
        Carried {
            freed: vec![REGION - REGION / 4 - MARGIN; 10],
            taken: (30_464, 357_000_000),
            longest_stop_us: 0,
        },
        "each pass starts with the quarter it lets in and the margin left and ends with the margin left, so the \
         log takes every offered block: 2,944 a pass and the tenth pass's 1,024"
    );
    assert_eq!(
        half,
        Carried {
            freed: vec![
                1_920, 2_048, 2_048, 2_048, 2_048, 2_048, 2_048, 2_048, 2_048, 2_048
            ],
            taken: (22_400, 131_250_000),
            longest_stop_us: 0,
        },
        "the first pass starts with a half and the margin left; each later one starts where the last ended and \
         fills the log at its own end"
    );
    assert_eq!(
        under_one,
        Carried {
            freed: vec![0, 4_095, 1, 4_095, 1, 4_095, 1, 4_095, 1, 4_095],
            taken: (20_480, 120_000_000),
            longest_stop_us: 11_997_000,
        },
        "the passes run back to back and take five regions in ten passes, J / (2 P), which a pass at a full log \
         does not better while a pass lets in less than the region"
    );
}

#[test]
fn a_tenure_that_samples_its_log_s_head_starts_no_pass_on_a_running_window_under_a_quarter_view_old()
 {
    let seen = tenure(|_| 4 * REGION, (20, 100), Some(50_000));
    assert!(
        seen.freed.iter().all(|&freed| freed >= REGION - MARGIN),
        "behind a pass the running window climbs from no block to the load's rate within a quarter view, and a \
         window read on that climb states a pass's blocks just under the region, which starts a pass over the \
         log that was just freed: 3,968 and 132 blocks in turn, half a region a pass: {seen:?}"
    );
}

#[test]
fn a_burst_that_ends_above_the_margin_gets_its_pass_in_the_quiet_behind_it_and_the_next_burst_is_taken_whole()
 {
    const BURST_US: u64 = 2_250_000;
    const SECOND_US: u64 = 30_000_000 + BURST_US;
    let bursts = |now: u64| match now < BURST_US || (SECOND_US..SECOND_US + BURST_US).contains(&now)
    {
        true => 4 * REGION,
        false => 0,
    };
    let seen = tenure(bursts, (2, TICK_US), Some(50_000));
    assert_eq!(
        seen,
        Carried {
            freed: vec![3_072; 2],
            taken: (6_144, 46_551_000),
            longest_stop_us: 0,
        },
        "a burst of 2.25 s at four regions a pass offers 3,072 blocks and ends with 1,024 left, above the margin; \
         51 ms behind its last block the head has stood for more than a view period, so the pass is due by the \
         blocks the burst's rate lets in and ends inside the quiet of 30 s; the second burst finds the region \
         whole, the log takes all 6,144 blocks and never stands full, and the second pass ends 12.051 s behind \
         that burst; a pass held to the margin's lead through the quiet starts 897 blocks into the second burst \
         and the log refuses the burst's last 2,048"
    );
}

#[test]
fn a_tenure_that_published_no_checkpoint_starts_its_pass_at_once_over_a_log_that_fills_within_a_pass()
 {
    let log = Ahead {
        head: 1_000,
        room: Some((REGION, LSN_LIMIT + 1 - (1_000 + REGION))),
        turning: Some((1_000, 0)),
        reach: REGION / 2,
    };
    let windows = [(4 * REGION, PASS_US); 3];
    let pass_us = u128::from(PASS_US);
    let due = |cut| publish_ahead_due(&log, (true, cut), MARGIN, pass_us, windows, true);
    assert_eq!(
        (due(None), due(Some(1_000))),
        (true, false),
        "over an empty log the tenure's first pass is due at once, and a pass behind its own checkpoint waits \
         for the margin"
    );
}

/// An `nvme` owner's recovery I/O share as its plan states it, and one pass of 480 runs of 64 units, each run
/// written and read back: 251,658,240 bytes, which the pressed rate of 400,000,000 bytes a second ends in 0.63 s.
const SHARE: crate::storage::HostShare = crate::storage::HostShare {
    bytes: 200_000_000,
    interval: 1_000_000,
    owners: 1,
};
const RUNS: u64 = 480;
const RUN_BYTES: u64 = 64 * IO_UNIT as u64;
/// The microseconds between two runs at the paced and at the pressed unit interval, 40,960 ns and 20,480 ns a
/// unit.
const RUN_US: (u64, u64) = (2_622, 1_311);
/// The microseconds a pass of [`spread`] spends ahead of its first unit and behind its last one.
const AHEAD_US: u64 = 300_000;
const TAIL_US: u64 = 100_000;
const VIEW_US: u64 = 50_000;

/// One pass of [`spread`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Spread {
    /// The tick of the pass's first unit, the microseconds the log left at that tick by the head's rate, and those
    /// from the first unit's write to the last.
    at_us: u64,
    left_us: u64,
    units_us: u64,
    pressed: bool,
    /// The blocks the log had left when the pass raised its floor.
    left: u64,
}

/// Runs `passes` passes over a log of `region` blocks whose head takes `rate(now)` blocks a second, on a clock of
/// 100 us. [`publish_ahead_due`] starts a pass on windows that [`Pace::sample`] reads, for a pass of `lead_us`.
/// Each run waits for the unit interval and for the share's pace; the hand-over is the duties': the unit commands
/// left and [`log_leaves`] over the pass's own windows, repeated one view period after the latest one while the
/// pace holds the run, and a log that leaves less than the share needs presses the pass. Every block charges the
/// share as a suffix block. Returns the passes and the microseconds the log stood full.
fn spread(
    region: u64,
    rate: impl Fn(u64) -> u64,
    (passes, lead_us): (usize, u64),
) -> (Vec<Spread>, u64) {
    use crate::host::duties::capture::{fastest, log_leaves};
    use crate::storage::{IoClass, IoShare};
    const TICK: u64 = 100;
    let block = IO_UNIT as u64;
    let mut share = IoShare::of_host(SHARE, RUN_BYTES).unwrap();
    let start = 1_000;
    let (mut floor, mut head, mut now, mut offered, mut full_us) = (start, start, 0, 0, 0);
    let (mut pace, mut inside) = (Pace::default(), Pace::default());
    let mut done = Vec::new();
    // The cut, the tick of the first unit, the runs left, the next unit's tick, the latest hand-over and the read.
    let mut pass: Option<(u64, u64, u64, u64, u64, Spread)> = None;
    let mut ends: Option<(u64, u64, Spread)> = None;
    while done.len() < passes && now < END_US {
        let capacity = floor + region;
        if let Some((cut, _, mut read)) = ends.take_if(|(_, at, _)| *at <= now) {
            read.left = capacity - head;
            (floor, pass) = (cut, None);
            done.push(read);
            continue;
        }
        if pass.is_none() {
            let log = Ahead {
                head,
                room: Some((capacity - head, LSN_LIMIT + 1 - capacity)),
                turning: Some((floor, 0)),
                reach: region / 2,
            };
            let sampled = pace.sample(VIEW_US, now, head);
            let record = (true, Some(floor));
            let lead = u128::from(lead_us);
            if publish_ahead_due(&log, record, MARGIN, lead, sampled.seen, sampled.moving) {
                inside = pace;
                pace.pass_starts();
                share.pace(now, None);
                let read = Spread {
                    at_us: 0,
                    left_us: 0,
                    units_us: 0,
                    pressed: false,
                    left: 0,
                };
                pass = Some((head, now + AHEAD_US, RUNS, 0, 0, read));
            }
        }
        if let Some((cut, first, runs, next, handed, read)) = pass.as_mut()
            && ends.is_none()
            && now >= *first
            && now >= *next
        {
            let held = !read.pressed && !share.paced(now);
            if !read.pressed && (!held || now - *handed >= VIEW_US) {
                *handed = now;
                let sampled = inside.sample(VIEW_US, now, head);
                let (blocks, over) = fastest(sampled.seen);
                let left = capacity - head;
                let leaves = log_leaves(left, MARGIN, sampled.seen, sampled.moving, TAIL_US);
                if read.units_us == 0 && *runs == RUNS {
                    read.at_us = now;
                    read.left_us = left * 1_000_000 / rate(now).max(1);
                }
                let bytes = *runs * 2 * RUN_BYTES;
                let needs =
                    (*runs * RUN_US.0).max(share.span_beside(bytes, (blocks * block, over)));
                read.pressed = leaves == 0 || needs > leaves;
                share.pace(now, (!read.pressed).then_some((bytes, leaves)));
            }
            let charge = match read.pressed {
                true => RUN_BYTES / 2,
                false => RUN_BYTES,
            };
            if (read.pressed || share.paced(now)) && share.holds(now, 2 * charge, IoClass::Bulk) {
                assert!(share.admit(now, charge, IoClass::Bulk));
                assert!(share.admit(now, charge, IoClass::Bulk));
                read.units_us = now - *first;
                *runs -= 1;
                let from = if now - *next < TICK { *next } else { now };
                *next = from + if read.pressed { RUN_US.1 } else { RUN_US.0 };
                if *runs == 0 {
                    ends = Some((*cut, now + TAIL_US, *read));
                }
            }
        }
        if capacity == head {
            full_us += TICK;
        }
        offered += rate(now) * TICK;
        let came = (offered / 1_000_000).min(capacity - head);
        for _ in 0..came {
            let _ = share.admit(now, block, IoClass::Suffix);
        }
        head += came;
        offered = match capacity - head {
            0 => 0,
            _ => offered - came * 1_000_000,
        };
        now += TICK;
    }
    (done, full_us)
}

/// The blocks a second a log of 16,384 blocks took on an instance drive at nine tenths and at half of a full
/// drive's fills, where a pass of 0.63 s stood 12 of 100 of the time and the log left a pass 2.8 s at its start.
const NINE_TENTHS: u64 = 2_035;
const HALF: u64 = 1_130;
/// The pass time a start reads in [`spread`]: the 2.8 s that the log left a pass at its start on that drive.
const LEAD_US: u64 = 2_800_000;

/// The microseconds `pass`'s log left its units at their first write, by the head's rate: what the log left less
/// the margin's blocks and the time behind the last unit.
fn left_to_units(pass: &Spread, rate: u64) -> u64 {
    pass.left_us - MARGIN * 1_000_000 / rate - TAIL_US
}

#[test]
fn a_pass_spreads_its_units_over_three_fifths_of_what_its_log_leaves_and_ends_ahead_of_the_margin()
{
    for (region, rate) in [16_384, 65_536]
        .into_iter()
        .flat_map(|region| [HALF, NINE_TENTHS].map(|rate| (region, rate)))
    {
        let (passes, full_us) = spread(region, |_| rate, (2, LEAD_US));
        assert_eq!((passes.len(), full_us), (2, 0), "{region} {rate}");
        for pass in passes {
            let leaves = left_to_units(&pass, rate);
            let aim = leaves * 3 / 5;
            assert!(
                (2_400_000..=2_650_000).contains(&leaves),
                "the start leaves 2.8 s and the margin by its fastest window, which a quarter view of 15 blocks \
                 reads up to a fourteenth above the rate; the first unit comes 0.3 s later, and the margin and \
                 the 0.1 s behind the last unit come off: 2.4 s to 2.65 s, {region} {rate} {pass:?}"
            );
            assert!(
                !pass.pressed && pass.units_us <= aim && pass.units_us >= aim - aim / 10,
                "the units end at three fifths of those microseconds, near 1.5 s where the pressed rate ends \
                 them in 0.63 s and the paced rate in 1.26 s: {region} {rate} {pass:?}"
            );
            let spare = (leaves - aim) * rate / 1_000_000;
            assert!(
                pass.left >= MARGIN + spare - spare / 10,
                "the floor rises with the margin and two fifths of those microseconds left, in blocks: \
                 {region} {rate} {pass:?}"
            );
        }
    }
}

/// The head's rate doubles 0.5 s behind the second pass's first unit. Until then the runs go a 480th of the aim
/// apart, near 3,200 us. The log then leaves half of what it left, so the pacing deadline is behind the
/// remaining runs and they go at the paced interval of 2,622 us: the units end near 1.37 s where a steady head's
/// end near 1.53 s, and the floor rises ahead of the margin's fill. A pace that keeps its first step ends the
/// units at the aim and raises the floor 0.05 s behind that fill, with one block left.
#[test]
fn a_head_whose_rate_doubles_inside_a_pass_gets_the_later_runs_sooner_and_the_floor_ahead_of_the_margin()
 {
    let (steady, _) = spread(16_384, |_| HALF, (2, LEAD_US));
    let doubles = steady[1].at_us + 500_000;
    let rate = |now| if now < doubles { HALF } else { 2 * HALF };
    let (passes, full_us) = spread(16_384, rate, (2, LEAD_US));
    assert_eq!(passes[0], steady[0]);
    let pass = passes[1];
    assert_eq!((full_us, pass.pressed), (0, false), "{pass:?}");
    let leaves = left_to_units(&steady[1], HALF);
    let step = leaves * 3 / 5 / RUNS;
    let later = RUNS - (500_000 / step + 1);
    let ends = 500_000 + later * RUN_US.0;
    assert!(
        (ends..=ends + VIEW_US).contains(&pass.units_us) && steady[1].units_us >= ends + 150_000,
        "the runs behind the doubling go at the paced interval from the first hand-over that reads it, one \
         view period behind it at the latest: {pass:?} {steady:?}"
    );
    let fills = 500_000 + (leaves + TAIL_US - 500_000) / 2;
    let ahead = (fills - (pass.units_us + TAIL_US)) * 2 * HALF / 1_000_000;
    assert!(
        (MARGIN + ahead - 10..=MARGIN + ahead + 10).contains(&pass.left) && ahead >= 150,
        "the floor rises {ahead} blocks ahead of the margin: {pass:?}"
    );
}

/// A start that leaves the log 1.0 s leaves the units under 0.6 s by `log_leaves`, less than the 1.3 s the share
/// needs for them, so the pass is pressed at its first unit. Its 480 runs then charge half their bytes,
/// 125,829,120, of which the bulk room holds 3,387,144 and the part's drain beside 2,035 blocks a second admits
/// 191,664,640 a second: 0.639 s.
#[test]
fn a_pass_whose_log_leaves_less_than_its_units_need_at_the_share_s_rate_runs_pressed() {
    let (passes, _) = spread(16_384, |_| NINE_TENTHS, (2, 1_000_000));
    for pass in passes {
        assert!(
            pass.pressed && (635_000..=645_000).contains(&pass.units_us),
            "{pass:?}"
        );
    }
}
