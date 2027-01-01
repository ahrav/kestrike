//! The count of a span's time with no pass in flight: against duties that the case runs itself, and over views worked by
//! hand.

use std::cell::Cell;

use super::super::gated::owner::boot_ticks;
use super::client_tests::{mixed, now_us, watched};
use super::gaps::{Idle, Views};
use super::tenure::TICKS;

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
/// a step by need ahead of the pass. The last ones do so as well, and the store refuses half of their steps, as it does
/// where another write came first: the duties then hold no read of the record until the next view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Starts {
    AtCeiling,
    Owed,
    Refused,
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
    /// Whether the duties hold a read of the record, which a start and a step ask.
    read: bool,
    /// Whether a step was refused since the last one that was not. The first refusal alone makes a view due at once.
    retried: bool,
    /// The turn of each pass's start, and the turn of the adoption of its Publish where it ended.
    ran: Vec<(u64, Option<u64>)>,
    /// The turn of each view's adoption.
    viewed: Vec<u64>,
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
                (self.named, self.read) = (names, true);
                self.viewed.push(now_us);
            }
            Some(Job::Step) if self.starts == Starts::Refused && (self.draw)(1) == 0 => {
                (stepped, self.read) = (true, false);
                if !std::mem::replace(&mut self.retried, true) {
                    self.view_at = 0;
                }
            }
            Some(Job::Step) => (stepped, self.retried) = (true, false),
            Some(Job::Publish) => {
                (self.stored, self.pass) = (self.stored + 1, Pass::Landed);
                self.ran.last_mut().unwrap().1 = Some(now_us);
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
        let need = match self.starts {
            Starts::AtCeiling => false,
            Starts::Owed => (self.draw)(3) == 0,
            Starts::Refused => true,
        };
        if self.lane.is_none() && self.read && need && !stepped {
            self.step(now_us);
        }
        let set_here = !matches!(self.lane, Some((Job::Step, _)));
        self.pass = match self.pass {
            Pass::Idle => {
                let due = match self.starts {
                    Starts::AtCeiling => now_us >= self.started_us + CEILING_US,
                    Starts::Owed | Starts::Refused => self.owed,
                };
                match due && set_here && self.read {
                    true => {
                        (self.owed, self.started_us) = (false, now_us);
                        self.ran.push((now_us, None));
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
        if self.lane.is_none() && self.read && now_us >= self.step_at {
            self.step(now_us);
        }
        // The watch behind the turn.
        self.owed |= naming;
        naming
    }

    /// What a span from `begin_us` to `end_us` counts, by the turns of this lane's own jobs. The gap between two passes runs
    /// from the view ahead of the first one's Publish to the first view that names it or a later one and that stands at the
    /// next one's start or behind it. A pass that started and did not end has no gap behind it.
    fn counts(&self, (begin_us, end_us): (u64, u64)) -> Idle {
        let (mut idle, mut edge): (Idle, Option<(u64, u64)>) = (Idle::default(), None);
        let mut named_us = 0;
        for (nth, (_, adopted_us)) in self.ran.iter().enumerate() {
            let Some(adopted_us) = adopted_us else { break };
            let ahead = self.viewed.iter().rfind(|at_us| *at_us < adopted_us);
            let from_us = ahead.map_or(0, |at_us| *at_us);
            let naming = self.viewed.iter().find(|at_us| *at_us > adopted_us);
            let naming_us = naming.map_or(u64::MAX, |at_us| *at_us);
            let next_us = self
                .ran
                .get(nth + 1)
                .map_or(u64::MAX, |(start_us, _)| *start_us);
            let to = (self.viewed.iter()).find(|at_us| **at_us >= naming_us.max(next_us));
            let to_us = to.map_or(u64::MAX, |at_us| *at_us);
            if naming_us != named_us {
                idle.adopted += u64::from(from_us >= begin_us && naming_us <= end_us);
            }
            named_us = naming_us;
            let (from_us, to_us) = (from_us.max(begin_us), to_us.min(end_us));
            if from_us >= to_us {
                continue;
            }
            edge = Some(match edge {
                Some((first_us, last_us)) if from_us <= last_us => {
                    idle.total_us += to_us.saturating_sub(last_us);
                    (first_us, last_us.max(to_us))
                }
                _ => {
                    (idle.gaps, idle.total_us) = (idle.gaps + 1, idle.total_us + to_us - from_us);
                    (from_us, to_us)
                }
            });
            let (first_us, last_us) = edge.unwrap_or_default();
            idle.longest_us = idle.longest_us.max(last_us - first_us);
        }
        idle
    }
}

/// Runs the duties of `starts` until a span of `length_us` has closed and a capture was named behind it, and returns what
/// the span counted, with the truth by the duties' own turns: what [`Duties::counts`] gives, and the time of the span with
/// no pass in flight. The span opens behind the third naming, `later` turns on. Behind each turn the count hears whether
/// the storage shows the next pass started, as the storage would answer of the capture behind the one named. Where `held`,
/// one answer of four finds the capture mutex held. The last value is whether the age fell with each view that named no
/// other capture.
fn ran(
    draw: &mut dyn FnMut(u64) -> u64,
    (starts, job_us, pass_us, turn_us): (Starts, u64, (u64, u64), u64),
    (later, length_us, held): (u64, u64, bool),
) -> (Idle, (Idle, u64), bool) {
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
        read: true,
        retried: false,
        ran: Vec::new(),
        viewed: Vec::new(),
    };
    let (mut views, mut now_us) = (Views::default(), CEILING_US);
    let (mut last_age_us, mut sees) = (u64::MAX, true);
    let (mut opens_in, mut begin_us, mut end_us) = (None, None, None);
    loop {
        let views_seen = duties.viewed.len();
        let naming = duties.turn(now_us);
        // The watch reads behind the turn, which takes a part of the time to the next one.
        let turn_us = 2 + (duties.draw)(turn_us);
        let at_us = now_us + turn_us / 2;
        let age_us = at_us - duties.sent_us;
        let last_us = std::mem::replace(&mut last_age_us, age_us);
        if duties.viewed.len() > views_seen {
            *duties.viewed.last_mut().unwrap() = at_us;
            sees &= naming || age_us < last_us;
        }
        views.turn(at_us, Some(age_us), naming);
        let answers = !held || (duties.draw)(3) > 0;
        views.started(answers && duties.ran.len() as u32 == duties.named + 1);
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
                let inside = |&(start_us, adopted_us): &(u64, Option<u64>)| {
                    let to_us = adopted_us.map_or(end_us, |at_us| at_us.min(end_us));
                    to_us.saturating_sub(start_us.max(begin_us))
                };
                let flown_us: u64 = duties.ran.iter().map(inside).sum();
                let truth = (
                    duties.counts((begin_us, end_us)),
                    end_us - begin_us - flown_us,
                );
                return (views.idle().unwrap(), truth, sees);
            }
            _ => {}
        }
        now_us += turn_us;
    }
}

/// Over 900 drawn spans the time counted is at least the time for which no pass of the case's own duties stood in flight,
/// and where the watch sees each view and hears each answer it is exactly what the views around each gap take in. The
/// passes that started and had not ended at the last reading are among them. The duties run in the order of the product's
/// turn, with one job at a time on their lane:
///
/// - A third of them start a pass at the ceiling alone and a third where the watch owes one, with steps by need ahead of it.
/// - In the last third the store refuses half of the steps. Behind a refused step no pass starts until a view has read the
///   record again, and that view's own turn sends the next step ahead of the start. So a view is no sign of a start.
/// - In a third of the spans a job lasts up to 400 ms, 80 times the deadline of a store call, and in another third a turn
///   lasts up to 60 ms.
/// - In a third the passes are short, so that a pass can end ahead of the ceiling and two views can name two captures.
///
/// A held mutex hides one answer of four in every other group of spans, and a turn that is longer than the time between two
/// views can adopt the later one with an age that reads no lower than the last one's, which shows no view. The count then
/// goes on to a later view: it never counts less time than the views around each gap take in, and never a Publish more.
/// Fifty spans or more of each kind of duties hide nothing.
#[test]
fn a_span_counts_at_least_the_time_with_no_pass_in_flight_and_no_pass_beside_it() {
    let mut state = 11_u64;
    let mut exact = [0; 3];
    let mut draw = |below: u64| {
        state = state.wrapping_mul(6_364_136_223_846_793_005);
        state = state.wrapping_add(1);
        match (state >> 33) % 8 {
            0 => 0,
            1 => below,
            _ => (state >> 20) % (below + 1),
        }
    };
    for nth in 0..900 {
        let starts = [Starts::AtCeiling, Starts::Owed, Starts::Refused][nth % 3];
        let job_us = [10 * MS, 400 * MS, 10 * MS][nth / 3 % 3];
        let turn_us = [MS, MS, 60 * MS][nth / 3 % 3];
        let pass_us = match nth / 9 % 3 {
            2 => (0, 30 * MS),
            _ => (400 * MS, 4_000 * MS),
        };
        let held = nth / 27 % 2 == 1;
        let length_us = 100 * MS + draw(9_000 * MS);
        let later = draw(200);
        let run = (starts, job_us, pass_us, turn_us);
        let (idle, (most, truth_us), sees) = ran(&mut draw, run, (later, length_us, held));
        let told = format!("{nth}, {starts:?}: {idle:?} of {most:?}, {truth_us} us");
        assert!(idle.total_us >= truth_us, "{told}");
        match sees && !held {
            true => {
                exact[nth % 3] += 1;
                assert_eq!(idle, most, "{told}");
            }
            false => {
                assert!(idle.total_us >= most.total_us, "{told}");
                assert!(idle.adopted <= most.adopted, "{told}");
            }
        }
    }
    assert!(exact.iter().all(|spans| *spans >= 50), "{exact:?}");
}

/// The count over views at 50 ms, worked by hand in milliseconds. The report names a capture at 1,000, at 1,050, at 1,500
/// and at 2,000, and the span runs from 1,070 to 1,980. The pass behind the capture named at 1,050 starts at 1,110 and the
/// one behind the capture named at 1,500 at 1,510, and the storage shows each of them from then on.
///
/// - The gap behind the capture named at 1,050 goes on to 1,150: no pass had started by the view at 1,100. The span holds
///   80 of it.
/// - The gap at 1,500 runs from the view at 1,450 to the one at 1,550.
/// - The gap at 2,000 begins at the view at 1,950, and the span holds 30 of it. The view behind the close tells that.
/// - Where a store call holds the view at 1,550 back to 1,730, its gap is 180 longer.
/// - Where the view at 1,550 fails, no reading shows it, and its gap goes on to the view at 1,600.
/// - Where refused steps hold the start back to 1,790, five views fall ahead of it and none of them ends the gap, which
///   goes on to the view at 1,800. A count that takes one of them for the start's own sign is up to 250 short.
#[test]
fn a_gap_is_counted_from_the_view_ahead_of_its_naming_to_the_view_behind_the_next_start() {
    let counted = |next: u64, starts: u64| {
        let mut views = Views::default();
        let mut sent = 0;
        for ms in (50..=2_000).step_by(10) {
            if ms == next || (ms % 50 == 0 && !(1_501..next).contains(&ms)) {
                sent = ms - 5;
            }
            let naming = [1_000, 1_050, 1_500, 2_000].contains(&ms);
            views.turn(ms * MS, Some((ms - sent) * MS), naming);
            views.started((1_110..1_500).contains(&ms) || (starts..2_000).contains(&ms));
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
    assert_eq!(counted(1_550, 1_510), idle(80 + 100 + 30, 100));
    assert_eq!(counted(1_730, 1_510), idle(80 + 280 + 30, 280));
    assert_eq!(counted(1_600, 1_510), idle(80 + 150 + 30, 150));
    assert_eq!(counted(1_550, 1_790), idle(80 + 350 + 30, 350));
}

/// Which namings of a span count as a Publish adopted inside it, over the views at 50 ms. The Publishes are adopted at
/// 1,460 and at 1,960 and named at 1,500 and at 2,000, and the span closes at 2,020.
///
/// - Opened at 1,440 the span holds both Publishes, and the view at 1,450 stands between the opening and the first of them.
/// - Opened at 1,470 it stands behind the first Publish, whose naming falls inside the span all the same. It holds one.
///
/// So neither a count of each naming inside nor one that always leaves the first out gives both.
#[test]
fn a_naming_counts_where_a_view_stands_between_the_opening_and_it() {
    for (opens, adopted) in [(1_440, 2), (1_470, 1)] {
        let mut views = Views::default();
        for ms in (50..=2_050).step_by(10) {
            let age = ms % 50 + 5;
            let naming = [1_000, 1_500, 2_000].contains(&ms);
            views.turn(ms * MS, Some(age * MS), naming);
            match ms {
                _ if ms == opens => views.open(ms * MS),
                2_020 => views.close(ms * MS),
                _ => {}
            }
        }
        let inside = [1_460, 1_960].iter().filter(|ms| **ms > opens).count();
        assert_eq!(inside as u64, adopted);
        assert_eq!(views.idle().unwrap().adopted, adopted, "opened at {opens}");
    }
}

thread_local! {
    /// The turn clock that a case of this thread holds, in microseconds, and none ahead of its first step.
    static HELD_US: Cell<Option<u64>> = const { Cell::new(None) };
}

fn held_ticks() -> Option<u64> {
    let held_us = HELD_US.get();
    held_us.map_or_else(boot_ticks, |held_us| Some(held_us * 1_000))
}

/// The clock of this thread's tenures while it lives: the boot clock up to the first step, and from then on one that the
/// case alone moves. So a duty that the turn clock makes due falls due where the case says so, and the time that the host
/// takes moves none.
pub(super) struct Stepped;

impl Stepped {
    pub(super) fn held() -> Self {
        TICKS.set(held_ticks);
        Self
    }

    /// Holds the clock from the first call on, and moves it by `us`.
    pub(super) fn step(&self, us: u64) {
        HELD_US.set(Some(HELD_US.get().unwrap_or_else(now_us) + us));
    }
}

impl Drop for Stepped {
    fn drop(&mut self) {
        TICKS.set(boot_ticks);
        HELD_US.set(None);
    }
}

/// What a case knows of the instant that a view was sent at, from the ages that the turns since its adoption showed.
#[derive(Debug, Clone, Copy)]
struct Sent {
    least_us: u64,
    most_us: u64,
}

/// Over a tenure of the simulated rig the last view's age counts from the sending of that view, whether the view names
/// another capture or the one before. The case holds the turn clock, and one view falls due at each step of it. Behind a
/// step the age comes to count from a later instant once, which is none ahead of the step. While the clock stands, every
/// reading gives one and the same instant.
///
/// A reading bounds that instant from both sides, since the age was taken behind the watch's last call of the turn before
/// and ahead of the present one. So no stretch in which the host keeps the thread off its processor moves the verdict. The
/// case ends behind three namings and three views or more that named no other capture.
#[test]
fn a_view_s_age_counts_from_its_own_sending_whether_or_not_it_names_another_capture() {
    let clock = Stepped::held();
    let (mut named, mut namings, mut views) = (None, 0, 0);
    let (mut last_us, mut stepped_us, mut still) = (0, None, 0);
    let mut sent: Option<Sent> = None;
    watched(&mixed(24), &mut |turn| {
        let Some(age_us) = turn.view_age_us.filter(|_| turn.behind) else {
            return false;
        };
        let reads = Sent {
            least_us: last_us.max(age_us) - age_us,
            most_us: now_us() - age_us,
        };
        let held = sent.get_or_insert(reads);
        let checkpoint = turn.checkpoint();
        if checkpoint != std::mem::replace(&mut named, checkpoint) {
            namings += 1;
            let stepped_us = stepped_us.expect("a naming while no view was due");
            assert!(reads.most_us >= stepped_us, "naming {namings}: {reads:?}");
            // This tree's duties start no pass over a tenure that changed nothing unless one is owed.
            turn.owed.set(true);
        }
        if reads.least_us > held.most_us {
            *held = reads;
            // The first step can find a view in the lane that was sent ahead of it.
            if views > 0 || stepped_us.is_some_and(|stepped_us| reads.most_us >= stepped_us) {
                let due_us = stepped_us.take().expect("a view that no step made due");
                assert!(reads.most_us >= due_us, "view {views}: {reads:?}, {due_us}");
                (views, still) = (views + 1, 0);
            }
        }
        held.least_us = held.least_us.max(reads.least_us);
        held.most_us = held.most_us.min(reads.most_us);
        assert!(held.least_us <= held.most_us, "view {views}: {held:?}");
        still += 1;
        if stepped_us.is_none() && still >= 4 {
            clock.step(VIEW_US);
            stepped_us = Some(now_us());
        }
        last_us = now_us();
        namings >= 3 && views >= namings + 3
    });
}
