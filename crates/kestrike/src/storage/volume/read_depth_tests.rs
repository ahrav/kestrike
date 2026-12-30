//! [`ReadDepth`] over readings worked by hand and over a device of a stated rate and working time, whose knee is the product of the two.

use std::collections::VecDeque;

use super::super::seeded::SplitMix64;
use super::ReadStatus;
use super::lifecycle_tests::dones;
use super::read_depth::ReadDepth;
use super::volume_tests::{
    CHUNK, SESSION, TICK, arena_with, attach, place, record, storage_shared,
};

/// Readings of a volume whose commands out and ended the case states tick by tick.
struct Script {
    depth: ReadDepth,
    now: u64,
    submitted: u64,
    out: u32,
}

impl Script {
    fn new(depth: ReadDepth) -> Self {
        Self {
            depth,
            now: 0,
            submitted: 0,
            out: 0,
        }
    }

    /// `ticks` ticks at each of which `ended` commands end and the requester submits what brings the commands out to `out`; the reading stands behind both.
    fn run(&mut self, out: u32, ended: u32, ticks: u64) {
        for _ in 0..ticks {
            let stay = self.out.saturating_sub(ended);
            assert!(
                out >= stay,
                "premise: the commands out fall by at most those that end"
            );
            self.submitted += u64::from(out - stay);
            self.out = out;
            self.now += 1;
            self.depth.read(self.now, out, self.submitted);
        }
    }

    /// One reading `span` ticks behind the last: `ended` commands ended in that time and `out` stand out.
    fn reading(&mut self, span: u64, out: u32, ended: u32) {
        assert!(
            out + ended >= self.out,
            "premise: the commands out fall by at most those that end"
        );
        self.submitted += u64::from(out + ended - self.out);
        self.out = out;
        self.now += span;
        self.depth.read(self.now, out, self.submitted);
    }

    /// Eight commands out and two ending a tick, so a command is out for 4 ticks: the first reading and the 512 of the first epoch, which ends the first watch. The probe stands at half of 8 + 1, rounded up: the commands out fall to 4 in two ticks, those 4 end in four ticks at the one a tick that 4 ticks a command give, and 1,024 more end in 1,024 ticks.
    fn least_of_four_ticks(&mut self) {
        self.run(8, 2, 513);
        assert_eq!(
            self.depth.limit(),
            5,
            "a probe stands at half the commands out"
        );
        self.run(6, 2, 1);
        self.run(4, 2, 1);
        self.run(4, 1, 4 + 1024);
        assert_eq!(self.depth.limit(), 96, "the probe read 4 ticks a command");
    }
}

#[test]
fn an_epoch_lowers_the_limit_by_half_the_held_commands_above_a_quarter_of_those_worked_on() {
    let mut script = Script::new(ReadDepth::new(4, 96));
    script.least_of_four_ticks();
    // Nine out are 4.5 ticks a command: the device works on 8 and holds one, and every reading found fewer than 96 out.
    script.run(9, 2, 512);
    assert_eq!(script.depth.limit(), 96);
    // Sixteen out are 8 ticks a command: the device works on 8, whose quarter is 2, and holds 8, so the limit falls to 16 + 1 - (8 - 2) / 2.
    script.run(16, 2, 512);
    assert_eq!(script.depth.limit(), 14);
    // Fourteen, 12 and then 11 out for 510 ticks: the time-sum of 5,636 less the 4,096 of 1,024 commands at 4 ticks leaves 3 held over 512 ticks, at or above the quarter of 2 and under the 4 that lower a limit.
    script.run(14, 2, 1);
    script.run(12, 2, 1);
    script.run(11, 2, 510);
    assert_eq!(script.depth.limit(), 14);
}

#[test]
fn an_epoch_sums_the_commands_each_reading_finds_out_over_the_time_since_the_reading_before() {
    let mut script = Script::new(ReadDepth::new(4, 96));
    script.least_of_four_ticks();
    // The device ends 8 commands in one tick of each four. A reading three ticks behind the last finds 16 out, and one a tick later finds the 8 that are left. In 128 such rounds 1,024 commands end over 512 ticks, and the time-sum is 128 * (16 * 3 + 8 * 1): 7,168, which is 14 out in the mean and 6 held beyond the 4,096 of 4 ticks a command. The limit falls to 14 + 1 - (6 - 2) / 2. Summed over the commands of the reading before, the same readings give 5,108 and one held.
    for _ in 0..128 {
        script.reading(3, 16, 0);
        script.reading(1, 8, 8);
    }
    assert_eq!(script.depth.limit(), 13);
}

#[test]
fn two_epochs_in_a_row_that_lower_the_limit_start_a_probe_whose_reading_replaces_the_least_time() {
    let mut script = Script::new(ReadDepth::new(4, 96));
    script.least_of_four_ticks();
    script.run(16, 2, 512);
    assert_eq!(script.depth.limit(), 14, "premise: 8 held of 16 out");
    // The second such epoch lowers the limit to 14 - 3 and starts a probe at half of 11, rounded up.
    script.run(16, 2, 512);
    assert_eq!(script.depth.limit(), 6);
    for out in [14, 12, 10, 8, 6] {
        script.run(out, 2, 1);
    }
    // The six commands the drain left end in three ticks. The device then takes 12 ticks for a command: of 6 out, one ends at each second tick, and 2,048 ticks end the probe's 1,024.
    script.run(6, 2, 3);
    for _ in 0..1024 {
        script.run(6, 0, 1);
        script.run(6, 1, 1);
    }
    assert_eq!(script.depth.limit(), 11, "the probe ended");
    // Twenty-four out with 2 ending a tick are 12 ticks a command: at the probe's time the device works on all 24 and the limit of 11 is reached, so it rises. At the 4 ticks the probe replaced, the same readings hold 16 of the 24.
    script.run(24, 2, 512);
    assert_eq!(script.depth.limit(), 12);
}

#[test]
fn an_epoch_that_reads_fewer_held_commands_than_its_quarter_raises_the_limit_only_where_a_reading_found_it_reached()
 {
    let mut script = Script::new(ReadDepth::new(4, 96));
    script.least_of_four_ticks();
    script.run(16, 2, 512);
    assert_eq!(script.depth.limit(), 14, "premise: 8 held of 16 out");
    // Four end at each tick now: 16 out are 4 ticks a command, the device works on all of them, and 16 stand at the limit of 14.
    script.run(16, 4, 256);
    assert_eq!(script.depth.limit(), 15);
    // Twelve and then 8 out with 4 ending a tick are worked on as well, and every reading finds fewer than 15 out.
    script.run(12, 4, 1);
    script.run(8, 4, 255);
    assert_eq!(script.depth.limit(), 15);
}

/// A device that works on each command for `work` ticks and ends at most `rate` commands a tick, those it took first, behind a requester that keeps `asked` reads open: a read that ends is asked again at once and waits where the depth is full.
struct Loop {
    depth: ReadDepth,
    /// The tick at which the device finishes its work on each command it holds, in the order it took them.
    held: VecDeque<u64>,
    work: u64,
    rate: u32,
    asked: u32,
    submitted: u64,
    now: u64,
}

impl Loop {
    fn new((work, rate): (u64, u32)) -> Self {
        Self {
            depth: ReadDepth::new(4, 96),
            held: VecDeque::new(),
            work,
            rate,
            asked: 96,
            submitted: 0,
            now: 0,
        }
    }

    /// Runs `ticks` ticks and returns the commands that ended in them and the greatest limit a tick read.
    fn run(&mut self, ticks: u64) -> (u64, u32) {
        let (mut ended, mut most) = (0, 0);
        for _ in 0..ticks {
            self.now += 1;
            (self.depth).read(self.now, self.held.len() as u32, self.submitted);
            most = most.max(self.depth.limit());
            for _ in 0..self.rate {
                if self.held.front().is_none_or(|&done| done > self.now) {
                    break;
                }
                self.held.pop_front();
                ended += 1;
            }
            while (self.held.len() as u32) < self.asked && !self.depth.full(self.held.len() as u32)
            {
                self.held.push_back(self.now + self.work);
                self.submitted += 1;
            }
        }
        (ended, most)
    }
}

#[test]
fn a_share_of_96_settles_a_quarter_above_the_knee_of_a_device_that_ends_2_commands_a_tick_after_10_ticks()
 {
    let mut run = Loop::new((10, 2));
    run.run(200_000);
    let (ended, most) = run.run(100_000);
    // The device works on 20 commands at its rate, whose quarter is 5. At 24 an epoch reads 4 held and raises the limit, at 27 it reads 7 and lowers it, and at 25 and 26 it leaves it.
    assert!(
        (25..=27).contains(&most),
        "the limit stands 5 to 7 above the knee of 20, read {most}"
    );
    assert!(
        ended >= 196_000,
        "{ended} of the 200,000 commands the device ends in that time, under 98 in 100"
    );
}

#[test]
fn a_device_that_ends_each_command_after_10_ticks_at_any_depth_keeps_the_whole_share() {
    let mut run = Loop::new((10, 96));
    run.run(100_000);
    let (ended, most) = run.run(100_000);
    assert_eq!(most, 96, "every epoch read its commands as worked on");
    // 96 commands of 10 ticks are 9.6 a tick. A probe stands at half the share for the 48 commands its drain left and its 1,024, once in 128 epochs of 1,024.
    assert!(
        ended >= 940_800,
        "{ended} of 960,000 commands ended, under 98 in 100"
    );
}

#[test]
fn a_working_time_that_doubles_raises_the_limit_to_the_new_knee() {
    let mut run = Loop::new((10, 2));
    run.run(200_000);
    run.work = 20;
    run.run(400_000);
    let (ended, most) = run.run(100_000);
    assert!(
        (50..=52).contains(&most),
        "at 20 ticks a command the device works on 40, whose quarter is 10, read {most}"
    );
    assert!(
        ended >= 196_000,
        "{ended} of the 200,000 commands the device ends in that time, under 98 in 100"
    );
}

#[test]
fn the_limit_stays_between_its_floor_and_the_share_under_any_readings() {
    for seed in 1..=64 {
        let mut rng = SplitMix64::new(seed);
        let floor = 1 + (rng.next_u64() % 8) as u32;
        let most = 1 + (rng.next_u64() % 128) as u32;
        let mut depth = ReadDepth::new(floor, most);
        let (mut now, mut submitted) = (0, 0);
        for _ in 0..20_000 {
            now += rng.next_u64() % 4;
            submitted += rng.next_u64() % 64;
            depth.read(now, (rng.next_u64() % 200) as u32, submitted);
            let limit = depth.limit();
            assert!(
                limit >= floor.min(most) && limit <= most && limit >= 1,
                "seed {seed}: the limit {limit} left {floor}..={most}"
            );
        }
    }
}

/// Ticks of [`closed_loop`], and how many of the last of them it reads.
const TICKS: u64 = 8_000;
const LAST: u64 = 2_000;

/// Six reads kept open on a volume whose read share is four commands, at a device that ends one command a tick, whichever it picks: the most commands the device held behind a tick and the reads that ended, both over the last [`LAST`] ticks, and the limit the volume reads behind the last tick.
fn closed_loop(follow: bool) -> (u32, u64, Option<u32>) {
    let storage = storage_shared(6, 4);
    let arena = arena_with(6, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    if follow {
        volume.follow_read_depth(1);
    }
    let placed = record(0, 0, CHUNK, SESSION, 1);
    place(&storage, &control, &placed);
    for _ in 0..6 {
        volume.read_raw(&placed.read, u64::MAX).expect("admitted");
    }
    let mut out = Vec::with_capacity(16);
    let (mut most, mut ended) = (0, 0);
    for now in 1..=TICKS {
        control.tick(1);
        let _ = volume.poll_storage(now, &mut out);
        for (_, status) in dones(&mut out) {
            assert_eq!(status, ReadStatus::Complete);
            volume.read_raw(&placed.read, u64::MAX).expect("admitted");
            ended += u64::from(now > TICKS - LAST);
        }
        if now > TICKS - LAST {
            most = most.max(volume.table_report().pending);
        }
    }
    (most, ended, volume.read_depth())
}

#[test]
fn a_volume_that_follows_its_depth_keeps_three_commands_at_a_device_that_ends_one_a_tick() {
    let (most, ended, limit) = closed_loop(false);
    assert_eq!(most, 4, "premise: the reads fill their share of four");
    assert!(ended >= LAST - 1, "premise: a read ends at each tick");
    assert_eq!(limit, None, "premise: the volume keeps its whole share");
    // The probe stands at two commands, which the device ends in two ticks each, so four out read two worked on, whose quarter rounds down to none, and two held: the limit falls to three, which read one held. The next probe is due 8 epochs of 1,024 commands behind the first, past the last tick.
    let (most, followed, limit) = closed_loop(true);
    assert_eq!((most, limit), (3, Some(3)));
    assert!(
        followed >= LAST - 1,
        "the reads that wait in the volume end at the device's rate: {followed} of {ended}"
    );
}
