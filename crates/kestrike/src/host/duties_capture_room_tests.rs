//! A walk that takes its share of the owner's thread by the journal's room (`WalkByRoom`), and a batch of each turn that
//! took nothing (`WalkInAir`).

use std::cell::Cell;
use std::sync::atomic::Ordering;

use super::{
    Ahead, Asked, BEHIND_SPARE, Capture, Pass, PassTime, RoomPass, Told, WALK_SHARE, WALK_SPARE,
    WALK_UNIT_NS, WalkRoom, WalkShare, unit_took_ns,
};
use crate::bind::DeviceKind;
use crate::host::Exit;
use crate::host::duties::capture_tests::{
    CaptureDuties, GetRun, capture_duties_under, change_behind, policy_every,
};
use crate::host::duties::{Open, roll_tests, step_tests};
use crate::host::lane::tests::bounds;
use crate::host::recover_tests::own_holds;
use crate::host::serve::loop_tests::{ROUND_US, Stage, staged_over, staged_over_on};
use crate::host::serve::tests::warm_volume_certified;
use crate::storage::device::AttachShape;
use crate::storage::owner_fixture::{samples_taken, set_clock, with_pool_held};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::storage_of;
use crate::storage::{CaptureConfig, CapturePolicy, EngineBudget, Storage};

const BATCH_NS: u64 = 20_000;

/// What [`ran`] saw of the pass that it judged.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Ran {
    /// The turns of its walk, its start among them, and the samples of the clock on them.
    walked: u64,
    samples: usize,
    /// The slots that the walk had visited behind each of those turns, and the turn's samples.
    visits: Vec<(usize, usize)>,
    /// The microseconds from each of those turns to the end of the walk's rest behind it.
    rests: Vec<i64>,
    /// The least blocks left to the log's capacity.
    least: u64,
    /// The time by which a restart behind it is judged.
    took_us: u64,
}

/// Runs ahead of a turn, with the turn's count and its time.
type Script<'s> =
    dyn FnMut(&mut CaptureDuties<'_>, &Storage<TestPlatform>, (u64, u64)) -> bool + 's;

/// [`ran`] over a tenure's second pass. Its first is measured beside a still log.
fn judged(policy: CapturePolicy, script: &mut Script<'_>) -> Ran {
    ran((2, policy), script)
}

/// The datagrams that a turn of the owner received, those that it sent and the PUTs that it published.
type Sources = (u64, u64, u64);

/// What the owner's turn took ahead of each of the duties' turns of the judged pass, by the place of that turn in
/// [`Ran::visits`]. A tenure's second pass has its walk's turn of place `n` at the script's turn `n + 1`, since the turn
/// that ends the pass ahead counts there.
type Took<'t> = dyn Fn(u64) -> Sources + 't;

const NOTHING: Sources = (0, 0, 0);
/// What each turn of a full thread takes at the least: one datagram.
const TOOK: Sources = (1, 0, 0);

/// Runs two passes of a tenure under `policy` on a full thread, each timed batch of whose walks takes 20 us. `script` runs
/// ahead of each turn of pass `judges`, counted from 1, and holds the pool's gate over that turn where it returns `true`.
fn ran(judged: (u64, CapturePolicy), script: &mut Script<'_>) -> Ran {
    ran_in(&|_| TOOK, judged, script)
}

/// [`ran`] on a thread whose turns took what `took` says.
fn ran_in(took: &Took<'_>, judged: (u64, CapturePolicy), script: &mut Script<'_>) -> Ran {
    staged_over(warm_volume_certified(0), |stage| {
        played(stage, (took, BATCH_NS), judged, script)
    })
}

fn played(
    mut stage: Stage<'_>,
    (took, batch_ns): (&Took<'_>, u64),
    (judges, policy): (u64, CapturePolicy),
    script: &mut Script<'_>,
) -> Ran {
    let mut duties = capture_duties_under(&stage, policy);
    let storage = stage.storage;
    let mut ran = Ran {
        least: u64::MAX,
        ..Ran::default()
    };
    let (mut turn, mut changed) = (0_u64, 0);
    let ended = Cell::new(false);
    let (served, _) = stage.serve_until(
        |_, _, stop| {
            if ended.get() {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, now| {
            set_clock(storage, &[Some(now * 1_000), Some(now * 1_000 + batch_ns)]);
            let opened = duties.open == Open::Opened;
            let capture = duties.capture.as_mut().unwrap();
            let (behind, runs) = (capture.published, !matches!(capture.pass, Pass::Idle));
            if opened && !runs && behind < 2 {
                capture.policy.changed_bytes(u64::MAX);
            }
            let judging = behind + 1 == judges;
            let held = judging && runs && {
                turn += 1;
                script(&mut duties, storage, (turn, now))
            };
            owner.stand_last_turn(if judging && runs {
                took(ran.walked)
            } else {
                TOOK
            });
            let sampled = samples_taken(storage);
            let exit = match held {
                true => with_pool_held(storage, || duties.turn(owner, now)),
                false => duties.turn(owner, now),
            };
            let sampled = samples_taken(storage) - sampled;
            change_behind(&duties, owner, &mut changed);
            let capture = duties.capture.as_mut().unwrap();
            if let (true, Pass::Walking { cut, .. }) = (judging, &capture.pass) {
                ran.walked += 1;
                ran.samples += sampled;
                ran.visits.push((cut.visited(), sampled));
                ran.rests.push(capture.share.rests_us as i64 - now as i64);
            }
            if judging && runs {
                let left = storage.with_suffix(|log| log.headroom());
                let left = left.ok().flatten().map_or(u64::MAX, |(left, _)| left);
                ran.least = ran.least.min(left);
            }
            let idle = matches!(capture.pass, Pass::Idle);
            if idle && capture.published == 2 {
                ran.took_us = capture.took_us;
            }
            ended.set(idle && capture.published + capture.abandoned == 2);
            exit
        },
    );
    assert_eq!(served.exit, Exit::Stopped);
    let capture = duties.capture.as_ref().unwrap();
    assert_eq!((capture.published, capture.abandoned), (2, 0), "{ran:?}");
    ran
}

/// A projection that saw the log's pace `seen` ahead of the pass.
fn asked(seen: (u64, u64)) -> Asked {
    Asked {
        log: Ahead {
            head: 0,
            room: None,
            turning: None,
            reach: 0,
        },
        record: (false, None),
        margin: 0,
        seen: [seen; 3],
        moving: true,
        members: 0,
        run: 1,
        unit_ns: (1, 1),
        graded: false,
        timed: false,
        pass: PassTime::Measured {
            passes: [(0, 0, 0); 3],
            evicting: false,
        },
    }
}

/// Gives the running pass a log that took a block each 5 ms ahead of it, and a projection by which it lets in `lets` blocks.
fn projects(duties: &mut CaptureDuties<'_>, lets: u64) {
    let capture = duties.capture.as_mut().unwrap();
    (capture.asked, capture.lets) = (Some(asked((1, 5_000))), lets);
}

fn walks(slots: u32, by_room: bool) -> CapturePolicy {
    let policy = policy_every(step_tests::NEVER).walking(slots).unwrap();
    policy.resting_by_room(by_room)
}

/// Appends a block to the log at each `every`th turn.
fn appends(storage: &Storage<TestPlatform>, (turn, now): (u64, u64), every: u64) {
    if turn.is_multiple_of(every) {
        let appended = storage.probe_append(now * 1_000);
        assert!(matches!(appended, Some(Ok(_))), "turn {turn}: {appended:?}");
    }
}

/// Every block of a log that quickens tenfold behind a walk's first 40 turns finds room. The projection's windows are
/// of the time ahead of the pass, and the pass's mean lags: a walk that reads those alone rests until the log is full.
#[test]
fn a_walk_whose_log_quickens_behind_its_begin_rests_less_from_the_next_window_on_and_each_block_finds_room()
 {
    let paced = |fast: u64| {
        judged(walks(1, true), &mut |duties, storage, (turn, now)| {
            projects(duties, 0);
            appends(storage, (turn, now), if turn > 40 { fast } else { 50 });
            false
        })
    };
    let (slow, fast) = (paced(50), paced(5));
    assert!(
        slow.walked > 3 * 64,
        "control: a walk of 20 us a slot takes one turn of four beside a log with room: {slow:?}"
    );
    assert!(
        (70..3 * 64).contains(&fast.walked) && fast.least >= 1,
        "{fast:?}"
    );
}

/// Behind a start no pass was measured and no walk was timed, and the room gives no share: turn for turn the walk visits
/// the slots and reads the clock as one by 19:1, beside a still log as under hits alone, beside one that quickens, and
/// at the mark.
#[test]
fn a_tenure_s_first_walk_takes_the_slots_and_the_samples_of_one_by_19_to_1_on_every_turn() {
    for (log, lets, seen) in [
        ("still", 0, (0, 1)),
        ("quick", 0, (1, 200)),
        ("at the mark", u64::MAX, (1, 5_000)),
    ] {
        let walk = |by_room| {
            let first = (1, walks(8, by_room));
            ran(first, &mut |duties, storage, at| {
                let capture = duties.capture.as_mut().unwrap();
                (capture.asked, capture.lets) = (Some(asked(seen)), lets);
                if seen.0 > 0 {
                    appends(storage, at, 50);
                }
                false
            })
            .visits
        };
        let (room, today) = (walk(true), walk(false));
        assert_eq!(
            today.len() > 1 + 64 / 8,
            lets == 0,
            "premise, {log}: a walk by 19:1 rests above its mark and not at it: {today:?}"
        );
        assert_eq!(room, today, "{log}");
    }
}

/// On a log with no block to spare a walk by the journal's room and a walk by 19:1 each visit the policy's slots on
/// every turn and read no clock, so a clock that fails takes nothing from either.
#[test]
fn a_walk_with_no_room_visits_its_policy_s_slots_each_turn_and_reads_no_clock_as_a_walk_by_19_to_1()
{
    let pressed = |by_room| {
        judged(walks(8, by_room), &mut |duties, storage, (_, now)| {
            let left = storage.with_suffix(|log| log.headroom()).unwrap();
            duties.bounds.margin = left.expect("an open log").0;
            set_clock(storage, &[Some(now * 1_000), None]);
            false
        })
    };
    let (room, today) = (pressed(true), pressed(false));
    assert_eq!(
        (room.walked, room.samples),
        (1 + 64 / 8, 0),
        "the start and a turn for each 8 of 64 slots: {room:?}"
    );
    assert_eq!((today.walked, today.samples), (1 + 64 / 8, 0), "{today:?}");
}

/// A log whose capacity rises behind the first visit of a walk gives the walk no rest back.
#[test]
fn a_walk_that_was_given_no_rest_takes_none_to_its_end_whatever_room_comes_back() {
    let pressed_to = |last: u64| {
        judged(walks(8, true), &mut |duties, storage, (turn, now)| {
            let left = storage.with_suffix(|log| log.headroom()).unwrap();
            let left = left.expect("an open log").0;
            duties.bounds.margin = if turn <= last { left } else { bounds().margin };
            projects(duties, 0);
            appends(storage, (turn, now), 50);
            false
        })
    };
    let (rested, pressed) = (pressed_to(0), pressed_to(2));
    assert!(rested.walked > 4 * 7, "control: {rested:?}");
    assert_eq!(pressed.walked, 1 + 64 / 8, "{pressed:?}");
}

/// Where the blocks left stand at the margin and half of what the pass lets in, a walk by 19:1 takes no rest, whatever
/// the room gives: that is the walk of a volume and of a rotating disk. By the journal's room it goes on resting.
#[test]
fn a_volume_s_walk_takes_no_rest_at_its_mark_where_a_local_drive_s_walk_rests_by_the_room() {
    let marked = |by_room| {
        judged(walks(1, by_room), &mut |duties, storage, at| {
            projects(duties, u64::MAX);
            appends(storage, at, 50);
            false
        })
    };
    let (today, room) = (marked(false), marked(true));
    assert_eq!((today.walked, today.samples), (1 + 64, 0), "{today:?}");
    assert!(room.walked > 2 * 64, "{room:?}");
    assert_eq!(
        DeviceKind::ALL.map(|kind| (kind, AttachShape::walks_by_room(kind))),
        [
            (DeviceKind::Ebs, false),
            (DeviceKind::Nvme, true),
            (DeviceKind::Hdd, false)
        ]
    );
}

/// The time by which a restart is judged counts every turn of the last pass's walk, those of its rest and those that a
/// held gate took. A walk that the gate leaves with no slot books no rest for it and tries again on the next turn.
#[test]
fn the_time_of_a_pass_counts_its_walk_s_rest_and_a_held_gate_s_900_turns_each_of_which_tries_again()
{
    let with_held = |held: u64| {
        judged(walks(1, true), &mut |duties, storage, (turn, now)| {
            projects(duties, u64::MAX);
            appends(storage, (turn, now), if held > 0 { 400 } else { 50 });
            (20..20 + held).contains(&turn)
        })
    };
    let none = judged(walks(1, false), &mut |duties, _, _| {
        projects(duties, u64::MAX);
        false
    });
    let (rested, held) = (with_held(0), with_held(900));
    assert!(
        rested.walked > none.walked + 2 * 64 && held.walked > none.walked + 900,
        "premise: {rested:?} {held:?} {none:?}"
    );
    for ran in [&rested, &held] {
        assert!(
            ran.took_us + 8 * ROUND_US >= none.took_us + (ran.walked - none.walked) * ROUND_US,
            "{ran:?} {none:?}"
        );
    }
    // The log's next block, at turn 400, ends all rest, and a walk with none reads no clock.
    let tries = (held.visits[24..390].iter()).filter(|(_, samples)| *samples > 0);
    assert_eq!(tries.count(), 390 - 24, "{held:?}");
}

/// An exit that comes while a walk rests ends the rest on its turn, and its walk takes none. An exit that is taken back
/// leaves the walk the share that it had.
#[test]
fn an_exit_s_walk_waits_for_no_rest_and_one_taken_back_leaves_the_walk_its_share() {
    staged_over(warm_volume_certified(0), |stage| {
        let duties = capture_duties_under(&stage, walks(1, true));
        let mut duties = duties.rolling(roll_tests::deadline(), 0);
        let share = WalkShare::at(0).rests(1_000, 20_000, 0);
        duties.capture.as_mut().unwrap().share = share;
        assert_eq!(duties.lent_by_room(1_100), None, "control: inside the rest");
        duties.roll_due = true;
        assert!(duties.exit_presses(), "premise");
        assert!(duties.lent_by_room(1_100).is_some());
        assert!(!duties.rests_by_room(stage.storage, 1_100));
        duties.roll_due = false;
        assert_eq!(duties.capture.as_ref().unwrap().share, share);
        assert_eq!(duties.lent_by_room(1_200), None);
    });
}

/// The log's capacity rises some time behind a pass's end, by a step of the record, and until then no block of it is
/// free. That time counts to what lies behind a walk.
#[test]
fn the_time_from_a_pass_s_end_until_the_log_s_capacity_rises_lies_behind_the_next_walk() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties_under(&stage, walks(1, true));
        duties.margin_only = false;
        let told = Cell::new(None);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if told.get().is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let opened = duties.open == Open::Opened && now > 1_000;
                let capture = duties.capture.as_mut().unwrap();
                if opened && matches!(capture.pass, Pass::Idle) && told.get().is_none() {
                    (capture.publish_due, capture.ahead_at) = (false, 0);
                    (capture.capacity_from, capture.ended) = (Some(Some(0)), now - 700);
                    (capture.measured, capture.told.tail_us) = (Some((10, 20)), 5);
                    let _ = duties.publish_ahead(owner, now);
                    let capture = duties.capture.as_ref().unwrap();
                    told.set(Some((capture.measured, capture.told.tail_us)));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(told.get(), Some((Some((10, 720)), 705)));
    });
}

fn local_policy(by_room: bool) -> CapturePolicy {
    let (paced, _) = AttachShape::pass_share(DeviceKind::Nvme);
    let pressed = AttachShape::pressed_share(DeviceKind::Nvme, None);
    let config: CaptureConfig = crate::host::plan::capture(1 << 12, (paced, pressed));
    let policy = CapturePolicy::new(config, 0, &mut EngineBudget::unlimited());
    policy.unwrap().resting_by_room(by_room)
}

/// A pass over 72,000,000 objects in 73,000,000 slots beside a log that takes 2,800 blocks a second of a region of
/// 262,144. Units of 15,360 ns and 2 s beside them are 28.974 s behind the walk, and a quarter more 36.217 s. Half of
/// the region less a margin of 32 and a spare of 8,192 blocks lasts 43.874 s. So 7.657 s are left for 1.752 s of walk.
#[test]
fn a_walk_over_72_million_objects_takes_a_fourth_of_the_thread_beside_2_800_blocks_a_second() {
    const REACH: u64 = 131_072;
    const SLOTS: u64 = 73_000_000;
    const MEMBERS: u64 = 72_000_000;
    staged_over(warm_volume_certified(0), |stage| {
        let mut duties = capture_duties_under(&stage, local_policy(true));
        let capture: &mut Capture = duties.capture.as_mut().unwrap();
        let units = MEMBERS.div_ceil(41) + 1;
        let set = |capture: &mut Capture| {
            (capture.measured, capture.measured_units) = (Some((1, 1)), units);
            (capture.asked, capture.lets) = (None, 0);
            capture.told = Told {
                slot: (24, 1),
                tail_us: 2_000_000,
                unit_ns: 4_000,
            };
            capture.room = RoomPass {
                members: MEMBERS,
                live: (437, 156_072),
                whole: (1, 1_000_000),
                ..RoomPass::default()
            };
        };
        let parts = |capture: &mut Capture, left: u64, rest: u64, last: u64| {
            capture.parts_by_room((left, 32, REACH), 10, (rest, SLOTS), last)
        };
        set(capture);
        assert_eq!((REACH / WALK_SPARE, BEHIND_SPARE), (8_192, 4));
        assert_eq!(parts(capture, REACH, SLOTS, 20), Some(4));
        // By hand: with 4,096 blocks of the spare set free 45.337 s last, and 9.12 s are left for half of 1.752 s of walk:
        // 10 parts; with the whole spare 8.
        assert_eq!(parts(capture, REACH, SLOTS / 2, 4), Some(8));
        assert_eq!(parts(capture, REACH, SLOTS / 2, 13), Some(10));
        capture.told.unit_ns = 9_600;
        assert_eq!(
            parts(capture, REACH, SLOTS, 20),
            Some(4),
            "a unit that took 9,600 ns in the last pass counts 15,360"
        );
        capture.told.unit_ns = 16_800;
        assert_eq!(
            parts(capture, REACH, SLOTS, 20),
            Some(2),
            "the units of a pass that took 16,800 ns each are 29.502 s, and 39.378 s lie behind the walk"
        );
        capture.told.unit_ns = 4_000;
        capture.room.own = (40 * SLOTS / 256, SLOTS / 256 + 1);
        assert_eq!(
            parts(capture, REACH, SLOTS, 20),
            Some(2),
            "40 ns a slot over one part in 256 of them are 2.92 s"
        );
        capture.room.own = (4_000 * 64, 64);
        assert_eq!(
            parts(capture, REACH, SLOTS, 20),
            Some(4),
            "one batch that an interrupt held for 256 us tells nothing of 73,000,000 slots"
        );
        type Lack = (&'static str, fn(&mut Capture));
        let lacks: [Lack; 5] = [
            ("no measured pass", |capture| capture.measured = None),
            ("a log that no window saw rise", |capture| {
                (capture.room.live, capture.room.whole) = ((0, 156_072), (0, 1))
            }),
            ("no window", |capture| {
                (capture.room.live, capture.room.whole) = ((0, 0), (0, 0))
            }),
            ("no timed walk", |capture| capture.told.slot = (0, 0)),
            ("a table over twice the measured one", |capture| {
                capture.measured_units = capture.measured_units / 2 - 1;
            }),
        ];
        for (lack, set_lack) in lacks {
            set(capture);
            set_lack(capture);
            let above = parts(capture, 41, SLOTS, 20);
            capture.lets = 50;
            let at = parts(capture, 41, SLOTS, 20);
            assert_eq!(
                (above, at),
                (Some(WALK_SHARE), None),
                "{lack}: 19:1 above the mark of 32 and half of 18 blocks, and no rest at it"
            );
        }
    });
}

#[test]
fn a_local_drive_s_pass_has_one_unit_command_out_and_a_graded_pass_of_a_volume_two() {
    let commands = |by_room| {
        let mut policy = local_policy(by_room);
        assert!(
            policy.graded(),
            "premise: 7,680 ns are under a third of 40,960"
        );
        assert_eq!(WALK_UNIT_NS, 2 * policy.pressed_unit_ns());
        policy.started(0).unwrap();
        policy.press_half(0);
        let half = (policy.unit_price(), policy.pairs());
        policy.press(0);
        [half, (policy.unit_price(), policy.pairs())]
    };
    let prices = [Some((15_360, 40_960)), Some((7_680, 40_960))];
    assert_eq!(commands(true), prices.map(|price| (price, false)));
    assert_eq!(commands(false), prices.map(|price| (price, true)));
}

#[test]
fn a_walk_rests_as_many_times_its_own_time_as_end_it_in_the_journal_s_time_and_nineteen_times_at_the_most()
 {
    let parts = |blocks, behind_us| {
        let pace = (1, 1_000);
        let room = WalkRoom {
            blocks,
            pace,
            behind_us,
        };
        room.parts(441_000_000)
    };
    assert_eq!(
        [60_000, 8_820, 5_292, 882, 881, 0].map(|blocks| parts(blocks, 0)),
        [Some(20), Some(20), Some(12), Some(2), None, None],
        "441 ms of walking in 8.82 s are a twentieth of them, in 5.292 s a twelfth and in 882 ms half; a block less \
         leaves the walk no rest"
    );
    assert_eq!(
        [15_292, 10_881, 10_882].map(|blocks| parts(blocks, 8_000_000)),
        [Some(12), None, Some(2)],
        "8 s behind the walk count 10"
    );
    let wide = |blocks, pace, behind_us| {
        let room = WalkRoom {
            blocks,
            pace,
            behind_us,
        };
        room.parts(1)
    };
    assert_eq!(
        [
            wide(u64::MAX, (1, 1), u64::MAX),
            wide(u64::MAX, (1, u64::MAX), u64::MAX),
            wide(0, (1, u64::MAX), 0)
        ],
        [None, Some(20), None],
        "a time behind the walk without end leaves no rest in a room that is no longer, and no product wraps"
    );
    let twelfth = WalkShare {
        parts: Some(12),
        ..WalkShare::at(0)
    };
    let twelfth = twelfth.rests(100, 1_500, 0);
    assert_eq!(
        [117, 118, 129].map(|now| twelfth.lent_ns(now)),
        [None, Some(0), Some(1_000)],
        "1.5 us of a batch and 16.5 us of rest are 18 us, a twelfth of them the batch, and 11 us beyond them lend 1"
    );
}

#[test]
fn a_walk_holds_its_share_between_what_the_whole_spare_and_what_is_left_of_it_give() {
    let held = |blocks, rest, last| {
        let room = WalkRoom {
            blocks,
            pace: (1, 1_000),
            behind_us: 0,
        };
        room.held(100_000_000, 400, (rest, 4), last)
    };
    assert_eq!(
        [
            held(1_400, 4, 20),
            held(1_400, 2, 10),
            held(1_400, 2, 20),
            held(1_400, 2, 5)
        ],
        [Some(10), Some(10), Some(12), Some(10)],
        "100 ms of walking in 1,400 ms: a tenth with the 400 kept whole, a twelfth with a half of them set free"
    );
    assert_eq!(
        [
            held(500, 1, 8),
            held(500, 4, 8),
            held(300, 1, 8),
            held(100, 1, 8)
        ],
        [Some(4), None, Some(2), None],
        "where the share that it had ends it too late the walk rests less, and not at all where half would"
    );
}

#[test]
fn a_walk_s_price_outlives_turns_that_read_no_clock() {
    let mut told = Told::default();
    told.walked((240, 10), 20);
    assert_eq!(told.slot, (240, 10), "half of the slots were timed");
    told.walked((0, 0), 20);
    assert_eq!(told.slot, (240, 10), "a walk with no sample tells nothing");
    told.walked((9, 9), 20);
    assert_eq!(told.slot, (240, 10), "fewer than half, and cheaper");
    told.walked((270, 9), 20);
    assert_eq!(told.slot, (270, 9), "fewer than half, and dearer");
    told.walked((20, 20), 20);
    assert_eq!(told.slot, (20, 20));
}

#[test]
fn a_log_s_pace_is_read_from_windows_that_close_in_the_pass_and_from_the_whole_of_it() {
    let mut room = RoomPass::at((1_000, 50), 7);
    room.samples(1_099, 90, 100);
    assert_eq!(
        (room.live, room.whole),
        ((0, 0), (0, 0)),
        "no window closed"
    );
    room.samples(1_100, 90, 100);
    assert_eq!((room.live, room.whole), ((40, 100), (40, 100)));
    room.samples(1_150, 290, 100);
    assert_eq!((room.live, room.whole), ((40, 100), (240, 150)));
    room.samples(1_220, 340, 100);
    assert_eq!((room.live, room.whole), ((250, 120), (290, 220)));
}

#[test]
fn a_unit_counts_what_it_took_from_the_first_pressed_write_on_and_its_commands_where_nothing_pressed()
 {
    let runs = (40_000, 1_000);
    assert_eq!(
        unit_took_ns(Some((27_000, 300)), runs),
        90_000,
        "300 units in 27 ms under the press: the waits of the device count"
    );
    assert_eq!(
        unit_took_ns(None, runs),
        40_000,
        "40 ms with a command out for 1,000 units, and no wait of the pace"
    );
    assert_eq!(
        [Some((1, 3)), Some((7, 0)), None].map(|pressed| unit_took_ns(pressed, (0, 0))),
        [334, 7_000, 0]
    );
    let wide = (u64::MAX / 500, 1_000);
    assert_eq!(unit_took_ns(None, wide), u64::MAX / 500);
}

/// The pass that [`grown`] makes: whether its walk rested and the least blocks that it left.
#[derive(Debug, Clone, Copy)]
struct Made {
    rested: bool,
    least: i64,
}

/// Passes one behind the other over a table that takes `uploads` objects a second and that grows, each write and
/// read-back of a unit taking `unit_ns` more by a tenth in each pass, in a region of 65,536 blocks with a half left at
/// the most at each start. `in_time` walks by [`WalkRoom`]; without it the walk has no rest once the blocks left are
/// the margin and half of what the pass lets in by the projection. A walk with no rest takes 15 in 100 of the thread and
/// a slot 40 ns.
fn grown(in_time: bool, uploads: u64, mut unit_ns: u64) -> Vec<Made> {
    const MARGIN: u64 = 1_024;
    const REACH: u64 = 32_768;
    const STEP_US: u64 = 1_000;
    let (blocks_a_s, mut members) = (uploads / 22, 4_000_000_u64);
    let (mut left, mut took_ns, mut made) = (REACH as i64, unit_ns, Vec::new());
    while made.last().is_none_or(|last: &Made| last.least > 0) && made.len() < 60 {
        let units = members / 41 + 1;
        let tail_us = 20_000 + units;
        let projected_us = units * took_ns / 1_000 + tail_us + members * 40 * 20 / 1_000;
        let lets = projected_us * blocks_a_s / 1_000_000;
        let (mut own_ns, mut us, mut rested, mut last) = (members * 40, 0, false, Some(20));
        while own_ns > 0 {
            let now_left = left - (us * blocks_a_s / 1_000_000) as i64;
            let now_left = u64::try_from(now_left).unwrap_or(0);
            let room = WalkRoom {
                blocks: now_left.saturating_sub(MARGIN),
                pace: (blocks_a_s, 1_000_000),
                behind_us: units * took_ns / 1_000 + tail_us,
            };
            let rest = (own_ns, members * 40);
            last = match in_time {
                true => last.and_then(|last| room.held(own_ns, REACH / WALK_SPARE, rest, last)),
                false => (now_left > MARGIN + lets / 2).then_some(20),
            };
            rested |= last.is_some();
            let walked_ns = last.map_or(u64::MAX, |parts| STEP_US * 1_000 / parts);
            own_ns = own_ns.saturating_sub(walked_ns.min(STEP_US * 150));
            us += STEP_US;
        }
        unit_ns += unit_ns / 10;
        took_ns = unit_ns;
        us += units * unit_ns / 1_000 + tail_us;
        let let_in = (us * blocks_a_s / 1_000_000) as i64;
        let least = left - let_in;
        made.push(Made { rested, least });
        left = (2 * REACH as i64 - let_in).min(REACH as i64);
        members += uploads * us / 1_000_000;
    }
    made
}

#[test]
fn over_a_table_that_grows_on_a_device_that_slows_no_pass_fills_the_log_ahead_of_one_by_19_to_1() {
    for (uploads, unit_ns) in [
        (50_000, 40_000),
        (50_000, 80_000),
        (90_000, 15_000),
        (200_000, 8_000),
    ] {
        let (old, new) = (
            grown(false, uploads, unit_ns),
            grown(true, uploads, unit_ns),
        );
        let row = format!("{uploads} a second, {unit_ns} ns a unit: {old:?} {new:?}");
        let full = old.last().expect("a pass").least <= 0;
        assert!(full, "premise: the table outgrows the log: {row}");
        assert!(new.len() >= old.len(), "{row}");
        assert!(new.iter().any(|pass| pass.rested), "premise: {row}");
        for (old, new) in old.iter().zip(&new) {
            assert!(new.least > 0 || old.least <= 0, "{row}");
        }
    }
}

/// The blocks that a pass over a full volume of 17.3 million objects leaves of half a region of 131,072 beside 12,860
/// blocks a second, where its units take `slower` in 100 longer than those of the pass ahead, and whether its walk of
/// 346 ms rested. A walk with no rest takes 15 in 100 of the thread.
fn left_beside_slower_units(in_time: bool, slower: u64) -> (u64, bool) {
    const REACH: u64 = 131_072;
    const WHOLE_NS: u64 = 346_000_000;
    const UNITS: u64 = 422_000;
    const TAIL_US: u64 = 440_000;
    const STEP_US: u64 = 1_000;
    let came = |us: u64| us * 12_860 / 1_000_000;
    let (mut own_ns, mut us, mut last, mut rested) = (WHOLE_NS, 0, Some(20), false);
    while own_ns > 0 {
        let room = WalkRoom {
            blocks: REACH.saturating_sub(came(us) + 1_024),
            pace: (12_860, 1_000_000),
            behind_us: UNITS * 7_680 / 1_000 + TAIL_US,
        };
        let rest = (own_ns, WHOLE_NS);
        last = last.and_then(|last| room.held(own_ns, REACH / WALK_SPARE, rest, last));
        last = last.filter(|_| in_time);
        rested |= last.is_some();
        let walked_ns = STEP_US * 1_000 / last.unwrap_or(1);
        own_ns = own_ns.saturating_sub(walked_ns.min(STEP_US * 150));
        us += STEP_US;
    }
    us += UNITS * (7_680 * (100 + slower) / 100) / 1_000 + TAIL_US;
    (REACH.saturating_sub(came(us)), rested)
}

#[test]
fn a_walk_that_rested_leaves_blocks_where_the_units_behind_it_take_a_quarter_longer_than_reckoned()
{
    let (least, rested) = left_beside_slower_units(true, 25);
    assert!(rested && least > 1_024, "{least}");
    let (none, _) = left_beside_slower_units(false, 25);
    assert!(
        none > least,
        "what the walk's rest spends: {none} blocks with none, {least} with it"
    );
}

/// The first and the least divisor of a walk over a table of 19.9 million objects that takes 326,795 more a second,
/// beside a log that takes 7,970 blocks a second and from 4 s on `faster` in 100 more. A slot costs `dearer` in 100
/// more than in the last walk, which took 500 ms of the thread. `held` walks by [`WalkRoom::held`]; without it the walk
/// keeps the whole spare to its end. A walk with no rest counts 1 and takes 17 in 100 of the thread.
fn first_and_least_parts(held: bool, faster: u64, dearer: u64) -> (u64, u64) {
    const REACH: u64 = 131_072;
    const SPARE: u64 = REACH / WALK_SPARE;
    const STEP_US: u64 = 100;
    let whole_ns = 5_000_000 * (100 + dearer);
    let (mut own_ns, mut us, mut came) = (whole_ns, 0, 0);
    let (mut last, mut first, mut least) = (20, None, 20);
    while own_ns > 0 {
        let blocks_a_s = 7_970 * (100 + if us > 4_000_000 { faster } else { 0 }) / 100;
        let members = 19_900_000 + 326_795 * us / 1_000_000;
        let room = WalkRoom {
            blocks: REACH - 1_024 - came / 1_000_000,
            pace: (blocks_a_s, 1_000_000),
            behind_us: members / 41 * 13_000 / 1_000 + members / 40 + 41_000,
        };
        let seen_ns = if us == 0 { 500_000_000 } else { own_ns };
        let parts = match held {
            true => room.held(seen_ns, SPARE, (own_ns, whole_ns), last),
            false => WalkRoom {
                blocks: room.blocks - SPARE,
                ..room
            }
            .parts(seen_ns),
        };
        last = parts.unwrap_or(20);
        first = first.or(parts);
        least = least.min(parts.unwrap_or(1));
        own_ns = own_ns.saturating_sub((STEP_US * 1_000 / parts.unwrap_or(1)).min(STEP_US * 170));
        us += STEP_US;
        came += blocks_a_s * STEP_US;
    }
    (first.unwrap_or(1), least)
}

#[test]
fn a_walk_that_comes_short_on_its_way_takes_at_no_time_twice_the_share_that_it_began_with() {
    for (faster, dearer) in [(0, 0), (5, 0), (0, 20), (3, 10)] {
        let row = format!("{faster} in 100 more blocks, slots {dearer} in 100 dearer");
        let (first, least) = first_and_least_parts(false, faster, dearer);
        assert!(
            least * 2 < first,
            "premise: with one instant for both ends the walk hurries at its end: {row}: {first} {least}"
        );
        let (first, least) = first_and_least_parts(true, faster, dearer);
        assert!(least * 2 >= first, "{row}: {first} {least}");
    }
}

/// A log that takes a block at each 50th turn, beside a projection of that pace.
fn slow_log(
    duties: &mut CaptureDuties<'_>,
    storage: &Storage<TestPlatform>,
    at: (u64, u64),
) -> bool {
    projects(duties, 0);
    appends(storage, at, 50);
    false
}

fn slots(ran: &Ran) -> Vec<usize> {
    ran.visits.iter().map(|(slots, _)| *slots).collect()
}

/// A walk of 20 us a slot rests three turns of four. On turns that took nothing it takes a slot each, and a datagram
/// received, one sent and a PUT published each leave it its share.
#[test]
fn a_walk_takes_a_batch_on_each_turn_that_took_nothing_and_its_share_alone_on_one_that_took_something()
 {
    let walk = |took: Sources| ran_in(&|_| took, (2, walks(1, true)), &mut slow_log);
    let air = walk(NOTHING);
    assert_eq!(slots(&air), (0..=64).collect::<Vec<_>>(), "{air:?}");
    assert!(
        air.visits[1..].iter().all(|(_, samples)| *samples == 2),
        "each batch is timed: {air:?}"
    );
    let full = walk(TOOK);
    for (turn, slots) in slots(&full).into_iter().enumerate().take(48).skip(1) {
        assert_eq!(
            slots,
            turn.div_ceil(4),
            "turn {turn}, ahead of the log's next block: {full:?}"
        );
    }
    let (sent, published) = (walk((0, 1, 0)), walk((0, 0, 1)));
    assert_eq!((&sent, &published), (&full, &full));
}

/// One turn of a full thread that took nothing, in the midst of a rest, moves that rest's end by the whole time that its
/// batch owes: the walk is one slot ahead until the next due turn, and from there on where it was without that turn.
#[test]
fn a_batch_on_a_turn_that_took_nothing_is_booked_behind_the_rest_that_runs() {
    let walk = |air: u64| {
        let took = |turn| if turn == air { NOTHING } else { TOOK };
        ran_in(&took, (2, walks(1, true)), &mut slow_log)
    };
    let (none, lone) = (walk(0), walk(10));
    let (without, with) = (slots(&none), slots(&lone));
    assert_eq!(
        (without[9], without[12], without[13]),
        (3, 3, 4),
        "{none:?}"
    );
    assert_eq!(with[..10], without[..10]);
    assert_eq!(with[10..13], [4, 4, 4], "{lone:?}");
    assert_eq!(with[13..], without[13..], "{lone:?}");
    assert_eq!(
        lone.rests[10],
        none.rests[10] + 400,
        "a batch of 20 us moves the rest's end by 20 times its time"
    );
}

/// On a turn that is due a walk takes what it takes there on a full thread, and books it so: where each batch takes 1 us
/// and rests 20, every turn of 100 us is due.
#[test]
fn a_due_turn_that_took_nothing_is_the_turn_of_a_full_thread() {
    let walk = |took: Sources| {
        staged_over(warm_volume_certified(0), |stage| {
            let took: &Took<'_> = &|_| took;
            played(stage, (took, 1_000), (2, walks(4, true)), &mut slow_log)
        })
    };
    let (air, full) = (walk(NOTHING), walk(TOOK));
    assert!(
        full.rests.iter().all(|rest| *rest < 100),
        "premise: {full:?}"
    );
    assert_eq!(air, full);
}

#[test]
fn a_lent_batch_moves_the_end_of_the_rest_that_runs_and_to_a_millisecond_from_now_at_the_most() {
    let share = WalkShare {
        parts: Some(12),
        ..WalkShare::at(150)
    };
    let ends = |share: WalkShare, at| (share.lent_ns(at - 1), share.lent_ns(at)) == (None, Some(0));
    let lent = share.lends(110, 1_500);
    assert!(
        ends(lent, 168),
        "1.5 us in a twelfth of the thread are 18 us: {lent:?}"
    );
    let many = (0..100).fold(share, |share, _| share.lends(110, 1_500));
    assert!(ends(many, 1_110), "{many:?}");
    assert_eq!(share.lends(110, 0), share, "no slot, no debt");
}

/// Where a reading lacks there is no share by the room, and a turn that took nothing lends no batch: a tenure's first
/// pass, and a later one under each lack, visit the same slots on the same turns and take the same samples as on a full
/// thread.
#[test]
fn a_walk_that_the_room_gives_no_share_goes_turn_for_turn_as_on_a_full_thread() {
    type Lack = (&'static str, (u64, u64), fn(&mut Capture));
    let lacks: [Lack; 7] = [
        ("first pass, still", (1, 0), |_| {}),
        ("first pass, a moving log", (1, 50), |_| {}),
        ("first pass at the mark", (1, 50), |capture| {
            capture.lets = u64::MAX
        }),
        ("no measured pass", (2, 50), |capture| {
            capture.measured = None
        }),
        ("a still log", (2, 0), |capture| {
            capture.asked = Some(asked((0, 1)))
        }),
        ("no timed walk", (2, 50), |capture| {
            (capture.told.slot, capture.room.own) = ((0, 0), (0, 0));
        }),
        ("a table over twice the measured one", (2, 50), |capture| {
            (capture.room.members, capture.measured_units) = (1_000, 12);
        }),
    ];
    for (lack, (judges, every), set_lack) in lacks {
        let walk = |took: Sources| {
            ran_in(
                &|_| took,
                (judges, walks(8, true)),
                &mut |duties, storage, at| {
                    projects(duties, 0);
                    if every > 0 {
                        appends(storage, at, every);
                    }
                    set_lack(duties.capture.as_mut().unwrap());
                    false
                },
            )
        };
        let (air, full) = (walk(NOTHING), walk(TOOK));
        assert_eq!((air.visits, air.rests), (full.visits, full.rests), "{lack}");
    }
}

/// Beside a held gate no slot advances, and a turn that took nothing books none and moves no rest: behind the hold the
/// walk stands where it does on a full thread, at the same slot and with the same rest.
#[test]
fn a_turn_that_took_nothing_beside_a_held_gate_leaves_the_walk_and_its_rest_as_they_stand() {
    let held = |turn: u64| (18..40).contains(&turn);
    let walk = |taken: Sources| {
        let took = |turn| if held(turn) { taken } else { TOOK };
        ran_in(&took, (2, walks(1, true)), &mut |duties, storage, at| {
            slow_log(duties, storage, at);
            held(at.0 - 1)
        })
    };
    let (air, full) = (walk(NOTHING), walk(TOOK));
    assert!(
        full.rests[18] > 0 && full.rests[39] == 0,
        "premise: {full:?}"
    );
    assert_eq!((slots(&air), &air.rests), (slots(&full), &full.rests));
    assert!(
        air.visits[18..40].iter().all(|(_, samples)| *samples == 2),
        "each turn of them tries: {air:?}"
    );
}

/// On a turn that took nothing the walk reads the room as on a due one, though none of its turns is due there. Once the
/// room gives no rest it takes none to its end: no turn that took something waits for a batch lent before.
#[test]
fn a_walk_in_an_idle_thread_reads_the_room_on_each_turn_and_keeps_no_rest_once_it_gives_none() {
    let took = |turn| if turn <= 10 { NOTHING } else { TOOK };
    let pressed = |from: u64| {
        ran_in(&took, (2, walks(2, true)), &mut |duties, storage, at| {
            slow_log(duties, storage, at);
            let left = storage.with_suffix(|log| log.headroom()).unwrap();
            if at.0 > from {
                duties.bounds.margin = left.expect("an open log").0;
            }
            false
        })
    };
    let (rested, ran) = (pressed(u64::MAX), pressed(8));
    assert!(
        rested.rests[10] > 900 && rested.walked > 2 * 32,
        "premise: {rested:?}"
    );
    assert_eq!(ran.walked, 1 + 64 / 2, "{ran:?}");
    assert!(
        ran.visits[1..8].iter().all(|(_, samples)| *samples == 2),
        "{ran:?}"
    );
    assert!(
        ran.visits[8..].iter().all(|(_, samples)| *samples == 0),
        "{ran:?}"
    );
    assert!(ran.rests[8..].iter().all(|rest| *rest == 0), "{ran:?}");
}

/// A walk with no room from its first turn on, and the walk of a volume and of a rotating disk, go turn for turn as on a
/// full thread.
#[test]
fn a_walk_with_no_rest_and_a_volume_s_walk_take_nothing_of_a_turn_that_took_nothing() {
    for (row, by_room, no_room) in [
        ("no room", true, true),
        ("a volume", false, false),
        ("a volume with no room", false, true),
    ] {
        let walk = |took: Sources| {
            ran_in(
                &|_| took,
                (2, walks(8, by_room)),
                &mut |duties, storage, at| {
                    slow_log(duties, storage, at);
                    if no_room {
                        let left = storage.with_suffix(|log| log.headroom()).unwrap();
                        duties.bounds.margin = left.expect("an open log").0;
                    }
                    false
                },
            )
        };
        let (air, full) = (walk(NOTHING), walk(TOOK));
        assert_eq!(
            full.walked > 1 + 64 / 8,
            !no_room,
            "premise, {row}: {full:?}"
        );
        assert_eq!((air.visits, air.rests), (full.visits, full.rests), "{row}");
    }
}

/// Inside a rest a turn that took nothing lends one batch of 64 slots and no more, where the policy has room for the whole
/// table and a batch takes 1 us, and where the clock gives no reading.
#[test]
fn a_turn_that_took_nothing_lends_64_slots_at_the_most_with_a_clock_and_with_none() {
    let walk = |took: Sources| {
        let make = || storage_of(1_024, [605, 605]);
        staged_over_on(warm_volume_certified(0), own_holds(), make, |stage| {
            let took: &Took<'_> = &|_| took;
            let passes = (2, walks(410, true));
            played(
                stage,
                (took, 400_000),
                passes,
                &mut |duties, storage, at| {
                    slow_log(duties, storage, at);
                    let (turn, now) = (at.0 - 1, at.1);
                    if (2..=5).contains(&turn) {
                        let capture = duties.capture.as_mut().unwrap();
                        capture.share = WalkShare::at(now + 500);
                        let ticks = (turn < 4).then_some([now * 1_000, now * 1_000 + 1_000]);
                        set_clock(storage, &ticks.map_or([None; 2], |ticks| ticks.map(Some)));
                    }
                    false
                },
            )
        })
    };
    let (air, full) = (walk(NOTHING), walk(TOOK));
    assert_eq!(
        slots(&full)[..6],
        [0, 64, 64, 64, 64, 64],
        "premise: {full:?}"
    );
    assert_eq!(slots(&air)[..6], [0, 64, 128, 192, 256, 320], "{air:?}");
}

/// Over mixed turns, each of which lends some four batches of 1.3 us, a walk that takes the batches of the turns that took
/// nothing is at no turn more than one batch behind one by its share alone.
#[test]
fn a_walk_over_mixed_turns_is_at_no_turn_more_than_a_batch_behind_one_by_its_share() {
    const SLOTS: usize = 4_096;
    let walk = |took: &Took<'_>| {
        let make = || storage_of(SLOTS, [2_229, 2_229]);
        staged_over_on(warm_volume_certified(0), own_holds(), make, |stage| {
            let timed = (took, BATCH_NS);
            played(
                stage,
                timed,
                (2, walks(410, true)),
                &mut |duties, storage, at| {
                    slow_log(duties, storage, at);
                    let ticks: Vec<_> = (0..9).map(|n| Some(at.1 * 1_000 + n * 1_300)).collect();
                    set_clock(storage, &ticks);
                    false
                },
            )
        })
    };
    let full = slots(&walk(&|_| TOOK));
    assert!(
        (SLOTS / 410 + 4..40).contains(&full.len()),
        "premise: {full:?}"
    );
    for (every, of) in [(1, 2), (1, 3), (2, 3), (3, 4), (1, 7)] {
        let took = |turn: u64| if turn % of < every { NOTHING } else { TOOK };
        let mixed = slots(&walk(&took));
        let behind = |(mixed, full): (&usize, &usize)| full.saturating_sub(*mixed);
        let most = mixed.iter().zip(&full).map(behind).max();
        assert!(
            most <= Some(64) && mixed.len() <= full.len(),
            "{every} of {of} turns took nothing: {most:?}, {mixed:?} {full:?}"
        );
    }
}

/// An exit's walk waits for no rest and takes its policy's slots with no sample, whatever the turn took.
#[test]
fn an_exit_s_walk_takes_its_policy_s_slots_on_a_turn_that_took_nothing_as_on_every_other() {
    let visit = |took: Sources| {
        staged_over(warm_volume_certified(0), |mut stage| {
            let duties = capture_duties_under(&stage, walks(8, true));
            let mut duties = duties.rolling(roll_tests::deadline(), 0);
            let storage = stage.storage;
            let seen = Cell::new(None);
            let (served, _) = stage.serve_until(
                |_, _, stop| {
                    if seen.get().is_some() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    let opened = duties.open == Open::Opened;
                    let capture = duties.capture.as_mut().unwrap();
                    if opened && matches!(capture.pass, Pass::Idle) {
                        capture.policy.changed_bytes(u64::MAX);
                    }
                    if seen.get().is_some() || !matches!(capture.pass, Pass::Walking { .. }) {
                        return duties.turn(owner, now);
                    }
                    let Pass::Walking { counter, cut } =
                        std::mem::replace(&mut capture.pass, Pass::Idle)
                    else {
                        unreachable!("the pass walks")
                    };
                    capture.room.reckons = true;
                    capture.share = WalkShare::at(now).rests(now, BATCH_NS, 0);
                    duties.roll_due = true;
                    assert!(duties.exit_presses(), "premise");
                    owner.stand_last_turn(took);
                    let (ahead, sampled) = (cut.visited(), samples_taken(storage));
                    let pass = duties.walk(owner, (counter, cut), now);
                    duties.roll_due = false;
                    let Pass::Walking { cut, .. } = &pass else {
                        panic!("the walk goes on")
                    };
                    let visited = cut.visited() - ahead;
                    let sampled = samples_taken(storage) - sampled;
                    let capture = duties.capture.as_mut().unwrap();
                    seen.set(Some((visited, sampled, capture.share.rests_us - now)));
                    capture.pass = pass;
                    None
                },
            );
            assert_eq!(served.exit, Exit::Stopped);
            seen.get()
        })
    };
    assert_eq!(
        (visit(NOTHING), visit(TOOK)),
        (Some((8, 0, 0)), Some((8, 0, 0)))
    );
}

/// Through the serving loop: the duties' turn runs behind the owner's poll of the same sample, and what it reads is what
/// that poll took, beside a client that asks for objects one behind the other.
#[test]
fn the_duties_read_what_the_owner_s_poll_of_the_same_sample_took() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties_under(&stage, walks(8, true));
        let (mut gets, mut turns, mut last) = (GetRun::new(&[1, 2, 3, 4]), [0_u32; 2], None);
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                if gets.turn(rounds) {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                assert_eq!(
                    owner.polled_at(),
                    Some(now),
                    "the poll of this sample is over"
                );
                let report = owner.report();
                let counts = (report.received, report.sent);
                if let Some(last) = last.replace(counts) {
                    assert_eq!(owner.took_nothing(), counts == last, "at {now}");
                    turns[usize::from(owner.took_nothing())] += 1;
                }
                duties.turn(owner, now)
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(turns.iter().all(|turns| *turns > 8), "premise: {turns:?}");
    });
}

/// How a walk of [`doubled`] goes: with no rest at all, 410 slots a turn of 24 ns each, or by the journal's room at 20 ns
/// a slot, with or without the batch of a turn that took nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum By {
    NoRest,
    Room { air: bool },
}

/// A pass over 3,280,000 objects in 6,560,000 slots beside a log that turns: 32,768 blocks left at its start, 4,000 a
/// second, and from 1.20 s on `grows` in 100 of that. Its 80,001 units take 45 us each and 100 ms lie beside them, before
/// and behind the step. The thread goes by its own time: a turn is 450 ns, and each of an upload's two turns 1,550 more.
/// `busy` in 100 of it lie in turns that took something, ahead of the step. Returns the blocks left at the pass's end, the
/// walk's end in nanoseconds and the walk's turns.
fn doubled(capture: &mut Capture, by: By, (busy, grows): (u64, u64)) -> (i64, u64, u64) {
    const SLOTS: u64 = 6_560_000;
    const MEMBERS: u64 = 3_280_000;
    const UNITS: u64 = 80_001;
    const LEFT: u64 = 32_768;
    const MARGIN: u64 = 1_024;
    const STEP_NS: u64 = 1_200_000_000;
    const EMPTY_NS: u64 = 450;
    const TAKEN_NS: u64 = 1_550;
    assert!(busy * grows <= 100 * 100, "a full thread takes no more");
    let came =
        |ns: u64| (4 * ns.min(STEP_NS) + 4 * ns.saturating_sub(STEP_NS) * grows / 100) / 1_000_000;
    let slot_ns = if by == By::NoRest { 24 } else { 20 };
    (capture.measured, capture.measured_units) = (Some((1, 1)), UNITS);
    (capture.asked, capture.lets) = (Some(asked((4_000, 1_000_000))), 69_024);
    capture.told = Told {
        slot: (20, 1),
        tail_us: 100_000,
        unit_ns: 45_000,
    };
    (capture.room, capture.share) = (RoomPass::at((0, 0), MEMBERS), WalkShare::at(0));
    let (mut ns, mut done, mut turns, mut next) = (0_u64, 0_u64, 0_u64, 0_u64);
    while done < SLOTS {
        let (now, mut took) = (ns / 1_000, 0);
        while next <= ns {
            took += 1;
            let grown = if next < STEP_NS { 100 } else { grows };
            next += (EMPTY_NS + TAKEN_NS) * 100 * 100 / (busy * grown);
        }
        ns += EMPTY_NS + TAKEN_NS * took;
        turns += 1;
        if by == By::NoRest {
            let visit = (SLOTS - done).min(410);
            (done, ns) = (done + visit, ns + visit * slot_ns);
            continue;
        }
        let lent_ns = capture.share.lent_ns(now);
        let air = lent_ns.is_none();
        if air && !(by == By::Room { air: true } && took == 0 && capture.room.reckons) {
            continue;
        }
        let head = came(now * 1_000);
        capture.room.samples(now, head, 62_500);
        let left = (LEFT.saturating_sub(head), MARGIN, LEFT);
        let rest = (SLOTS - done, SLOTS);
        capture.share.parts =
            (capture.share.parts).and_then(|last| capture.parts_by_room(left, MEMBERS, rest, last));
        let rests = capture.share.parts.is_some();
        let (lent, most) = match (rests, air) {
            (false, _) => (u64::MAX, 410),
            (true, true) => (0, 64),
            (true, false) => (lent_ns.unwrap_or(0), 410),
        };
        let (mut visit, mut own_ns) = (0, 0);
        while visit < most && (visit == 0 || own_ns < lent) {
            visit += (most - visit).min(64);
            own_ns = visit * slot_ns;
        }
        (done, ns) = (done + visit, ns + own_ns);
        capture.room.visited(visit, own_ns);
        capture.share = match (rests, air) {
            (false, _) => capture.share.rests(now, 0, 0),
            (true, true) => capture.share.lends(now, own_ns),
            (true, false) => capture.share.rests(now, own_ns, lent),
        };
    }
    let ended = came(ns + (UNITS * 45 + 100_000) * 1_000);
    (LEFT as i64 - ended as i64, ns, turns)
}

/// A load that doubles inside a walk over a drive as fast as ever. In a thread with air the walk is over ahead of the
/// step, as one with no rest is, and the image ends with more than the margin left. A walk that rests in that air still
/// walks at the step, and the log is full ahead of its image. Where the thread is fuller the load has less room to grow.
#[test]
fn a_walk_in_a_thread_with_air_is_over_ahead_of_a_load_that_doubles_and_its_image_finds_room() {
    staged_over(warm_volume_certified(0), |stage| {
        let mut duties = capture_duties_under(&stage, local_policy(true));
        let capture: &mut Capture = duties.capture.as_mut().unwrap();
        for (load, overruns) in [
            ((40, 200), true),
            ((50, 190), true),
            ((60, 160), false),
            ((80, 120), false),
        ] {
            let (former, former_ns, _) = doubled(capture, By::NoRest, load);
            let (rested, rested_ns, _) = doubled(capture, By::Room { air: false }, load);
            let (left, ns, turns) = doubled(capture, By::Room { air: true }, load);
            let row = format!(
                "{load:?}: no rest {former} at {former_ns}, by the room {rested} at {rested_ns}, in the air {left} \
                 at {ns} ns in {turns} turns"
            );
            assert!(former > 1_024, "premise: {row}");
            assert_eq!(rested < 0, overruns, "premise: {row}");
            assert!(left > 1_024 && left > rested, "{row}");
            assert!(
                ns <= former_ns + turns * 64 * 20,
                "a batch's time for each turn: {row}"
            );
        }
    });
}

/// One pass beside an even log: the objects, the slots of each ten of them, the blocks that the log takes a second of a
/// half region of `reach`, and the part in 100 of the thread that a walk with no rest gets.
#[derive(Debug, Clone, Copy)]
struct Even {
    members: u64,
    slots_of_ten: u64,
    blocks_a_s: u64,
    reach: u64,
    free: u64,
}

/// The blocks that the pass leaves of half the region where its units take `unit_ns` each, whether its walk rested, and
/// whether the thread gave that walk every share that the room gave it.
/// The pass ahead read units of 4 us. By the journal's room the units go out at 7,680 ns; `former`, a pass whose walk
/// takes no rest from its first turn on, as early as any pass by 19:1, has them out at 15,360.
fn left_by(capture: &mut Capture, row: Even, unit_ns: u64, former: bool) -> (i64, bool, bool) {
    const SLOT_NS: u64 = 20;
    const MARGIN: u64 = 1_024;
    const TAIL_US: u64 = 500_000;
    const STEP_US: u64 = 4_000;
    let (slots, units) = (
        row.members * row.slots_of_ten / 10,
        row.members.div_ceil(41) + 1,
    );
    (capture.measured, capture.measured_units) = (Some((1, 1)), units);
    (capture.asked, capture.lets) = (Some(asked((row.blocks_a_s, 1_000_000))), 0);
    capture.told = Told {
        slot: (SLOT_NS, 1),
        tail_us: TAIL_US,
        unit_ns: 4_000,
    };
    capture.room = RoomPass::at((0, 0), row.members);
    let came = |us: u64| row.blocks_a_s * us / 1_000_000;
    let (mut done, mut us, mut rested, mut given) = (0, 0, false, true);
    let mut parts = (!former).then_some(WALK_SHARE);
    while done < slots {
        let left = (row.reach.saturating_sub(came(us)), MARGIN, row.reach);
        let rest = (slots - done, slots);
        parts = parts.and_then(|last| capture.parts_by_room(left, row.members, rest, last));
        rested |= parts.is_some();
        let most = STEP_US * 1_000 * row.free / 100;
        let walked_ns = parts.map_or(most, |parts| most.min(STEP_US * 1_000 / parts));
        given &= parts.is_some_and(|parts| STEP_US * 1_000 / parts <= most);
        done += walked_ns.div_ceil(SLOT_NS);
        us += STEP_US;
    }
    let pace_ns = if former { 15_360 } else { 7_680 };
    let ended_us = us + units * unit_ns.max(pace_ns) / 1_000 + TAIL_US;
    (row.reach as i64 - came(ended_us) as i64, rested, given)
}

/// A command that ends late inside the former interval of a unit held no pass up, and now it holds up the units of a pass
/// at twice that pace. A walk that counts each unit at the former interval has left the room for it: in no pass beside an
/// even log does the image end behind the log where one whose walk takes no rest at all, at the former pace, ends in time.
#[test]
fn no_unit_that_fits_the_former_interval_ends_an_image_late_that_a_walk_with_no_rest_ends_in_time()
{
    staged_over(warm_volume_certified(0), |stage| {
        let mut duties = capture_duties_under(&stage, local_policy(true));
        let capture: &mut Capture = duties.capture.as_mut().unwrap();
        let (mut in_time, mut rests) = (0, 0);
        for members in [3_000_000, 14_000_000, 30_000_000, 73_000_000] {
            for (slots_of_ten, reach) in [(10, 32_768), (10, 131_072), (30, 32_768), (20, 131_072)]
            {
                for blocks_a_s in [500, 1_500, 2_800, 4_000, 5_500, 7_000, 9_200, 12_000] {
                    for free in [8, 35] {
                        let row = Even {
                            members,
                            slots_of_ten,
                            blocks_a_s,
                            reach,
                            free,
                        };
                        for unit_ns in [0, 7_680, 10_000, 12_800, 15_360] {
                            let (former, ..) = left_by(capture, row, unit_ns, true);
                            let (left, rested, given) = left_by(capture, row, unit_ns, false);
                            in_time += u32::from(former > 0);
                            rests += u32::from(former > 0 && rested);
                            assert!(
                                left > 0 || former <= 0,
                                "{row:?}, units of {unit_ns} ns: {left} blocks left for {former}"
                            );
                            assert!(!given || left > 1_024, "{row:?}, {unit_ns} ns: {left}");
                        }
                    }
                }
            }
        }
        assert!(in_time > 300 && rests > 200, "premise: {in_time} {rests}");
    });
}
