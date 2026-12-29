use super::*;
use crate::failover::records::{FIRST_SLOT_UNIT, Reach};
use crate::host::duties::Set;
use crate::host::duties::capture::{Ahead, Pace, beside_over, publish_ahead_due};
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
                    let Set::Here(set) = std::mem::replace(&mut duties.possible, Set::Away(None))
                    else {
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
            if publish_ahead_due(
                &log,
                record,
                MARGIN,
                pass_us,
                windows,
                (moving, false, None),
            ) {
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
    let due = |cut| {
        publish_ahead_due(
            &log,
            (true, cut),
            MARGIN,
            pass_us,
            windows,
            (true, false, None),
        )
    };
    assert_eq!(
        (due(None), due(Some(1_000))),
        (true, false),
        "over an empty log the tenure's first pass is due at once, and a pass behind its own checkpoint waits \
         for the margin"
    );
}

#[test]
fn a_moving_log_that_turns_leads_its_capacity_by_half_its_region_while_its_pass_is_untimed() {
    // A region of 4,096 blocks whose capacity counts the floor 1,000: the last block is 5,095. A pass of 10 ms
    // at 100 blocks a second lets one block in, so its own lead is the margin and that block.
    const SPAN: u64 = 4_096;
    let at = |head: u64| Ahead {
        head,
        room: Some((1_000 + SPAN - head, LSN_LIMIT + 1 - (1_000 + SPAN))),
        turning: Some((1_000, 0)),
        reach: SPAN / 2,
    };
    let windows = [(100, 1_000_000); 3];
    let own = MARGIN + 1;
    let due = |head, cut, moving, half| {
        publish_ahead_due(
            &at(head),
            (true, cut),
            MARGIN,
            10_000,
            windows,
            (moving, half, None),
        )
    };
    let (above, on) = (1_000 + SPAN - SPAN / 2 - 1, 1_000 + SPAN - SPAN / 2);
    for cut in [None, Some(1_000)] {
        assert_eq!(
            (due(above, cut, true, true), due(on, cut, true, true)),
            (false, true),
            "with 2,049 blocks left the pass waits, and with 2,048, half the region, it is due: {cut:?}"
        );
        assert_eq!(
            (
                due(on, cut, true, false),
                due(1_000 + SPAN - own - 1, cut, true, false)
            ),
            (false, false),
            "a tenure whose pass is timed keeps the pass's own lead: {cut:?}"
        );
        assert!(
            due(1_000 + SPAN - own, cut, true, false) && due(1_000 + SPAN - own, cut, true, true),
            "the pass's own lead holds with and without the half: {cut:?}"
        );
    }
    assert!(
        !due(on, Some(1_001), true, true),
        "a capacity that does not yet count the published cut starts no pass"
    );
    let bounded = Ahead {
        turning: None,
        ..at(on)
    };
    let once = |half| {
        publish_ahead_due(
            &bounded,
            (true, Some(1_000)),
            MARGIN,
            10_000,
            windows,
            (true, half, None),
        )
    };
    assert_eq!(
        (once(true), once(false)),
        (false, false),
        "a log with a bound takes no lead from the half"
    );
}

#[test]
fn the_time_beside_a_pass_s_units_follows_the_units_up_to_twice_those_of_the_measured_pass() {
    // A pass over 100 units took 300 ms beside its units, 3 ms a unit.
    let over = |units| beside_over(300_000, units, 100);
    assert_eq!(
        [over(100), over(150), over(200)],
        [(300_000, false), (450_000, false), (600_000, false)],
        "150 units take 450 ms and 200 take 600 ms"
    );
    assert_eq!(
        [over(201), over(50_000)],
        [(600_000, true); 2],
        "past twice the measured units the time stays at twice, and the table has outgrown the measure"
    );
    assert_eq!(
        [over(99), over(1)],
        [(300_000, false); 2],
        "a table that shrank keeps the measured time"
    );
    assert_eq!(
        (beside_over(300_000, 50_000, 0), beside_over(7, 3, 2)),
        ((300_000, false), (11, false)),
        "a measure with no unit count is taken as it stands, and a part of a microsecond counts as one"
    );
}

#[test]
fn a_walk_rests_nineteen_times_a_batch_s_own_time_and_a_long_turn_lends_its_time_to_the_next_batches()
 {
    use crate::host::duties::capture::WalkShare;
    let started = WalkShare::at(100);
    assert_eq!(
        [99, 100, 119, 138, 200].map(|now| started.lent_ns(now)),
        [None, Some(0), Some(1_000), Some(2_000), Some(5_263)],
        "19 us beyond the rest's end lend 1 us of walking, and 100 us lend 5,263 ns"
    );
    let rests = |own_ns, lent_ns| WalkShare::behind(100, own_ns, lent_ns);
    assert_eq!(
        [rests(1_500, 0), rests(1_200, 0), rests(1_700, 0)],
        [WalkShare::at(130), WalkShare::at(124), WalkShare::at(134)],
        "1.5 us of a batch and 28.5 us of rest are 30 us, a twentieth of it the batch; 24 and 34 us likewise"
    );
    assert_eq!(
        (rests(1_500, 0).lent_ns(129), rests(1_500, 0).lent_ns(130)),
        (None, Some(0)),
        "the walk takes no batch on a turn inside the rest"
    );
    assert_eq!(
        [rests(4_500, 5_263), rests(3_000, 1_000), rests(0, 0)],
        [WalkShare::at(105), WalkShare::at(141), WalkShare::at(100)],
        "4.5 us under 5,263 ns lent owe nothing and count up to 5 us; 3 us under 1 us lent owe 2 us, 38 us and 3"
    );
    assert_eq!(
        [rests(50_000, 0), rests(50_001, 0), rests(10_000_000, 0)],
        [WalkShare::at(1_100); 3],
        "50 us of a batch rest a millisecond with their own time, and a longer batch rests no longer"
    );
    assert_eq!(
        WalkShare::behind(u64::MAX - 5, u64::MAX, 0),
        WalkShare::at(u64::MAX)
    );
}

#[test]
fn a_tenure_s_unmeasured_pass_counts_twenty_times_its_last_whole_walk_s_own_time_where_that_is_longer()
 {
    use crate::host::duties::capture::walked_over;
    let turns = 3_700_000_u64.div_ceil(410);
    assert_eq!(turns, 9_025);
    assert_eq!(
        [
            walked_over(turns, 2, 0),
            walked_over(turns, 2, 65_000_000),
            walked_over(turns, 200, 65_000_000),
            walked_over(turns, 0, 1),
        ],
        [18_050, 1_300_000, 1_805_000, 1],
        "9,025 turns of 2 us are 18 ms; a walk whose batches took 65 ms takes 1.3 s at a twentieth; turns of 200 us \
         take longer than that; a part of a microsecond counts as one"
    );
    assert_eq!(walked_over(u64::MAX, 2, u64::MAX), u64::MAX);
}

#[test]
fn a_pass_measured_beside_no_eviction_counts_one_and_a_half_times_once_evictions_have_begun() {
    use crate::host::duties::capture::evicted_over;
    let (calm, outgrown) = beside_over(1_760_000, 43_634, 37_844);
    assert_eq!(
        (calm, outgrown),
        (2_029_274, false),
        "a pass of 1.76 s over 37,844 units is reckoned at 2.03 s over 43,634"
    );
    let blocks = |pass_us: u128| (pass_us * 3_946).div_ceil(1_000_000);
    assert_eq!(
        (blocks(2_490_000), blocks(calm), blocks(evicted_over(calm))),
        (9_826, 8_008, 12_012),
        "at 3,946 blocks a second the pass of 2.49 s lets in 9,826: the reckoning of 2.03 s leads by 8,008 and \
         one and a half times it, 3.04 s, by 12,012"
    );
    assert_eq!(
        [evicted_over(0), evicted_over(1), evicted_over(u128::MAX)],
        [0, 2, u128::MAX]
    );
}

#[test]
fn a_graded_pass_leads_its_capacity_by_the_blocks_it_lets_in_and_by_half_the_region_at_the_most() {
    // A region of 4,096 blocks whose capacity counts the floor 1,000. At 1,000 blocks a second a pass of 1 s lets in
    // 1,000 blocks, one of 3 s 3,000, over half the region, and one of 5 s 5,000, over the whole.
    const SPAN: u64 = 4_096;
    let lead = |pass_us: u128, graded: Option<u64>| {
        let due = |left: &u64| {
            let log = Ahead {
                head: 1_000 + SPAN - left,
                room: Some((*left, LSN_LIMIT + 1 - (1_000 + SPAN))),
                turning: Some((1_000, 0)),
                reach: SPAN / 2,
            };
            let windows = [(1_000, 1_000_000); 3];
            let state = (true, false, graded);
            publish_ahead_due(&log, (true, Some(1_000)), MARGIN, pass_us, windows, state)
        };
        (0..=SPAN).rev().find(due)
    };
    let second = 1_000_000;
    assert_eq!(
        [1, 3, 5].map(|seconds| lead(seconds * second, Some(0))),
        [Some(1_000 + MARGIN), Some(SPAN / 2), Some(SPAN / 2)]
    );
    assert_eq!(
        [900, 1_500, 5_000].map(|stepped| lead(second, Some(stepped))),
        [Some(1_000 + MARGIN), Some(1_500), Some(SPAN / 2)],
        "the blocks of a pressed pass at the volume's stated rate hold the lead up where they are more"
    );
    assert_eq!(
        [1, 3, 5].map(|seconds| lead(seconds * second, None)),
        [Some(1_000 + MARGIN), Some(3_000 + MARGIN), Some(MARGIN)],
        "a pass that runs at the counted pace leads by all it lets in, and by the margin once that is a region"
    );
}
