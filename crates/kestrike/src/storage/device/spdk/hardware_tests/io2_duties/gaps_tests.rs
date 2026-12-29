//! The count of a span's time with no pass in flight: against duties that the case runs itself, and over views worked by
//! hand.

use super::client_tests::{mixed, now_us, watched};
use super::gaps::{Idle, Views};

const MS: u64 = 1_000;
const VIEW_US: u64 = 50 * MS;
const CEILING_US: u64 = 100 * MS;

/// A job of the case's lane. A view names the capture that the store held when it was sent, since one job runs at a time.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    View { sent_us: u64, names: u32 },
    Step,
    Publish,
}

/// Where the pass of the case's duties stands. A Publish that was adopted leaves one turn that moves no pass, and the turn
/// behind it ends the pass.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Idle,
    Flies { until_us: u64 },
    Publishes,
    Landed,
    Ends,
}

/// How the case's duties start a pass: at the policy's ceiling alone, or where the watch owes one. The second ones also send
/// a step by need ahead of the pass.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Starts {
    AtCeiling,
    Owed,
}

/// The duties of a tenure in the order of their turn, and the passes that they ran.
struct Duties<'d> {
    draw: &'d mut dyn FnMut(u64) -> u64,
    starts: Starts,
    /// The longest job of the lane.
    job_us: u64,
    pass_us: (u64, u64),
    lane: Option<(Job, u64)>,
    view_at: u64,
    step_at: u64,
    stored: u32,
    named: u32,
    sent_us: u64,
    owed: bool,
    started_us: u64,
    pass: Pass,
    /// Each pass's start and the adoption of its Publish.
    ran: Vec<(u64, u64)>,
}

impl Duties<'_> {
    fn send(&mut self, now_us: u64, job: Job) {
        let runs_us = 1 + (self.draw)(self.job_us);
        self.lane = Some((job, now_us + runs_us));
    }

    fn step(&mut self, now_us: u64) {
        self.step_at = now_us + VIEW_US;
        self.send(now_us, Job::Step);
    }

    /// One turn at `now_us`. Returns whether it adopted a view that names another capture.
    fn turn(&mut self, now_us: u64) -> bool {
        let done = self.lane.take_if(|(_, ends_us)| *ends_us <= now_us);
        let (mut naming, mut stepped) = (false, false);
        match done.map(|(job, _)| job) {
            Some(Job::View { sent_us, names }) => {
                (naming, self.sent_us) = (names != self.named, sent_us);
                self.named = names;
            }
            Some(Job::Step) => stepped = true,
            Some(Job::Publish) => {
                (self.stored, self.pass) = (self.stored + 1, Pass::Landed);
                self.ran.push((self.started_us, now_us));
            }
            None => {}
        }
        if self.lane.is_none() && now_us >= self.view_at {
            self.view_at = now_us + VIEW_US;
            let names = self.stored;
            self.send(
                now_us,
                Job::View {
                    sent_us: now_us,
                    names,
                },
            );
        }
        let need = self.starts == Starts::Owed && !stepped && (self.draw)(3) == 0;
        if self.lane.is_none() && need {
            self.step(now_us);
        }
        let set_here = !matches!(self.lane, Some((Job::Step, _)));
        self.pass = match self.pass {
            Pass::Idle => {
                let due = match self.starts {
                    Starts::AtCeiling => now_us >= self.started_us + CEILING_US,
                    Starts::Owed => self.owed,
                };
                match due && set_here {
                    true => {
                        (self.owed, self.started_us) = (false, now_us);
                        let (least_us, more_us) = self.pass_us;
                        let until_us = now_us + least_us + (self.draw)(more_us);
                        Pass::Flies { until_us }
                    }
                    false => Pass::Idle,
                }
            }
            Pass::Flies { until_us } if now_us >= until_us && self.lane.is_none() => {
                self.send(now_us, Job::Publish);
                Pass::Publishes
            }
            Pass::Landed => Pass::Ends,
            Pass::Ends => Pass::Idle,
            stands => stands,
        };
        if self.lane.is_none() && now_us >= self.step_at {
            self.step(now_us);
        }
        // The watch behind the turn.
        self.owed |= naming;
        naming
    }
}

/// Runs the duties of `starts` until a span of `length_us` has closed and a capture was named behind it, and returns what
/// the span counted, with its true time with no pass in flight and the Publishes adopted inside it. The span opens behind
/// the third naming, `later` turns on.
fn ran(
    draw: &mut dyn FnMut(u64) -> u64,
    (starts, job_us, pass_us, turn_us): (Starts, u64, (u64, u64), u64),
    (later, length_us): (u64, u64),
) -> (Idle, (u64, u64)) {
    let mut duties = Duties {
        draw,
        starts,
        job_us,
        pass_us,
        lane: None,
        view_at: 0,
        step_at: 0,
        stored: 0,
        named: 0,
        sent_us: 0,
        owed: true,
        started_us: 0,
        pass: Pass::Idle,
        ran: Vec::new(),
    };
    let (mut views, mut now_us) = (Views::default(), CEILING_US);
    let (mut opens_in, mut begin_us, mut end_us) = (None, None, None);
    loop {
        let naming = duties.turn(now_us);
        // The watch reads behind the turn, which takes a part of the time to the next one.
        let turn_us = 2 + (duties.draw)(turn_us);
        let at_us = now_us + turn_us / 2;
        views.turn(at_us, Some(at_us - duties.sent_us), naming);
        match (begin_us, end_us) {
            (None, _) => {
                if naming && duties.named >= 3 && opens_in.is_none() {
                    opens_in = Some(later);
                }
                if let Some(turns) = &mut opens_in {
                    if *turns == 0 {
                        views.open(at_us);
                        begin_us = Some(at_us);
                    }
                    *turns = turns.saturating_sub(1);
                }
            }
            (Some(begin_us), None) if at_us >= begin_us + length_us => {
                views.close(at_us);
                end_us = Some(at_us);
            }
            (Some(begin_us), Some(end_us)) if naming => {
                let inside = |&(start_us, adopted_us): &(u64, u64)| {
                    let (from_us, to_us) = (start_us.max(begin_us), adopted_us.min(end_us));
                    to_us.saturating_sub(from_us)
                };
                let flown_us: u64 = duties.ran.iter().map(inside).sum();
                let adopted =
                    (duties.ran.iter()).filter(|(_, at_us)| (begin_us..=end_us).contains(at_us));
                let truth = (end_us - begin_us - flown_us, adopted.count() as u64);
                return (views.idle().unwrap(), truth);
            }
            _ => {}
        }
        now_us += turn_us;
    }
}

/// Over 600 drawn spans the time counted is at least the time for which no pass of the case's own duties stood in flight.
/// The duties run in the order of the product's turn, with one job at a time on their lane:
///
/// - Half of them start a pass at the ceiling alone and half where the watch owes one, with steps by need ahead of it.
/// - In a third of the spans a job lasts up to 400 ms, 80 times the deadline of a store call, and in another third a turn
///   lasts up to 60 ms.
/// - In a third the passes are short, so that a pass can end ahead of the ceiling and two views can name two captures.
///
/// Where no job is longer than 10 ms and no turn than a millisecond, the count stays under 135 ms a gap, two view periods
/// with their jobs, so it does not count the passes themselves.
#[test]
fn a_span_counts_at_least_the_time_with_no_pass_in_flight_and_no_pass_beside_it() {
    let mut state = 11_u64;
    let mut draw = |below: u64| {
        state = state.wrapping_mul(6_364_136_223_846_793_005);
        state = state.wrapping_add(1);
        match (state >> 33) % 8 {
            0 => 0,
            1 => below,
            _ => (state >> 20) % (below + 1),
        }
    };
    for nth in 0..600 {
        let starts = [Starts::AtCeiling, Starts::Owed][nth % 2];
        let job_us = [10 * MS, 400 * MS, 10 * MS][nth / 2 % 3];
        let turn_us = [MS, MS, 60 * MS][nth / 2 % 3];
        let long = nth / 6 % 3 < 2;
        let pass_us = if long {
            (400 * MS, 4_000 * MS)
        } else {
            (0, 30 * MS)
        };
        let length_us = 100 * MS + draw(9_000 * MS);
        let later = draw(200);
        let run = (starts, job_us, pass_us, turn_us);
        let (idle, (truth_us, adopted)) = ran(&mut draw, run, (later, length_us));
        assert!(idle.total_us >= truth_us, "{nth}: {idle:?}, {truth_us} us");
        assert!(idle.longest_us <= idle.total_us, "{nth}: {idle:?}");
        let counted = idle.adopted..=idle.adopted + 2;
        assert!(
            counted.contains(&adopted),
            "{nth}: {idle:?}, {adopted} adopted"
        );
        if long && (job_us, turn_us) == (10 * MS, MS) {
            let most_us = idle.gaps * 135 * MS;
            assert!(idle.total_us <= most_us, "{nth}: {idle:?}");
        }
    }
}

/// The count over views at 50 ms, worked by hand in milliseconds. The report names a capture at 1,000, at 1,050, at 1,500
/// and at 2,000, and the span runs from 1,070 to 1,980.
///
/// - The gap behind the capture named at 1,050 goes on to 1,150: the view at 1,100 stands under a ceiling behind 1,050, by
///   which the named pass had started. The span holds 80 of it.
/// - The gap at 1,500 runs from the view at 1,450 to the one at 1,550.
/// - The gap at 2,000 begins at the view at 1,950, and the span holds 30 of it. The view behind the close tells that.
/// - Where a store call holds the view at 1,550 back to 1,730, its gap is 180 longer.
/// - Where the view at 1,550 fails, no reading shows it, and its gap goes on to the view at 1,600.
#[test]
fn a_gap_is_counted_from_the_view_ahead_of_its_naming_to_the_view_behind_it() {
    let counted = |next: u64| {
        let mut views = Views::default();
        let mut sent = 0;
        for ms in (50..=2_000).step_by(10) {
            if ms == next || (ms % 50 == 0 && !(1_501..next).contains(&ms)) {
                sent = ms - 5;
            }
            let naming = [1_000, 1_050, 1_500, 2_000].contains(&ms);
            views.turn(ms * MS, Some((ms - sent) * MS), naming);
            match ms {
                1_070 => views.open(ms * MS),
                1_980 => views.close(ms * MS),
                1_990 => assert_eq!(views.idle(), None),
                _ => {}
            }
        }
        views.idle().unwrap()
    };
    let idle = |total: u64, longest: u64| Idle {
        total_us: total * MS,
        gaps: 3,
        longest_us: longest * MS,
        adopted: 1,
    };
    assert_eq!(counted(1_550), idle(80 + 100 + 30, 100));
    assert_eq!(counted(1_730), idle(80 + 280 + 30, 280));
    assert_eq!(counted(1_600), idle(80 + 150 + 30, 150));
}

/// Over a tenure of the simulated rig the last view's age falls in each turn whose report names another capture, and it
/// falls once for each view: the instants that it counts from lie a view period apart. The case reads each of them as the
/// least that the readings up to the next fall give, so a turn that the host held back moves none. It reads behind the
/// duties' turn until the report has named eight captures.
#[test]
fn a_view_s_age_falls_in_the_turn_that_adopts_the_view_and_in_no_other() {
    let (mut named, mut namings) = (None, 0);
    let (mut last, mut sent): (Option<u64>, Vec<u64>) = (None, Vec::new());
    watched(&mixed(24), &mut |turn| {
        if !turn.behind {
            return false;
        }
        let fell = (turn.view_age_us.zip(last)).is_some_and(|(age_us, last_us)| age_us < last_us);
        last = turn.view_age_us;
        if let Some(age_us) = last {
            let sent_us = now_us() - age_us;
            match sent.last_mut().filter(|_| !fell) {
                Some(least_us) => *least_us = sent_us.min(*least_us),
                None => sent.push(sent_us),
            }
        }
        let checkpoint = turn.checkpoint();
        if checkpoint != std::mem::replace(&mut named, checkpoint) {
            namings += 1;
            assert!(fell, "naming {namings}: an age of {last:?} us");
            // This tree's duties start no pass over a tenure that changed nothing unless one is owed.
            turn.owed.set(true);
        }
        namings == 8
    });
    let least = sent.windows(2).map(|pair| pair[1] - pair[0]).min();
    assert!(least >= Some(45 * MS), "{sent:?}");
}
