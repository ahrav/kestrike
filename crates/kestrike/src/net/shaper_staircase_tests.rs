//! "The cut and the step are those of a staircase, the up-and-down search for a threshold from yes-or-no answers
//! (Dixon and Mood, *A Method for Obtaining and Analyzing Sensitivity Data*, 1948), whose step narrows where the
//! answers reverse at one level and widens where they run one way (Taylor and Creelman, *PEST: Efficient Estimates
//! on Probability Functions*, 1967). At their widest the cut is an eighth of the rate and the step
//! [`Shaper::STEP`]; each narrowing halves both, down to a sixty-fourth of the rate and an eighth of the step at
//! [`Shaper::NARROWEST`]. [...] A shaper starts at the widest. [`Shaper::CALM`] reversals in a row at one level
//! narrow the staircase by one halving; a cut that leaves the count rising and [`Shaper::PROBE`] held steps above
//! the last cut's rate each widen it by one, and a rise far above the usual one widens it all the way, so the
//! staircase is wide again while the allowance moves."
//!
//! The cases step a bare `Shaper` through `Shaper::control` and read `Shaper::rate` after each step. Every case
//! starts from one shaper: 32 MB over the interval before the first rise measure 1.6 GB/s and shape it at
//! 1.4 GB/s, the widest cut below a level of 1.6 GB/s. A cycle climbs from a cut back to that level on held counts
//! and reverses there, so every cycle's cut and step divide the 200 MB/s between the two rates without a
//! remainder, at each width. The first cases hold each rule of the paragraph to rates written out in bytes per
//! second. The last runs seeded histories of rises, held counts and missing counts against a second statement of
//! the rules, and requires that the histories reached each rule.

use crate::storage::seeded::SplitMix64;

use super::pace::Shaper;

/// The level every cycle reverses at, and the rate the widest cut leaves below it.
const LEVEL: u64 = 1_600_000_000;
const SHAPED: u64 = 1_400_000_000;

/// The rise every reversal of a cycle reports, so the usual rise is this one throughout.
const RISE: u64 = 10;

/// One shaper and the device's count, stepped a control interval at a time.
struct Steps {
    shaper: Shaper,
    at: u64,
    count: u64,
}

impl Steps {
    /// A shaper that one rise of [`RISE`] shaped at seven eighths of an interval's egress of `egress` bytes per
    /// second, a whole number of megabytes.
    fn from_egress(egress: u64) -> Self {
        let mut shaper = Shaper::new(0);
        shaper.control(Shaper::CONTROL_US, Some(0));
        assert!(shaper.take(Shaper::CONTROL_US, egress / 1_000_000 * Shaper::CONTROL_US));
        shaper.control(2 * Shaper::CONTROL_US, Some(RISE));
        Self {
            shaper,
            at: 2 * Shaper::CONTROL_US,
            count: RISE,
        }
    }

    /// A shaper that one rise of [`RISE`] shaped at [`SHAPED`] from an egress of [`LEVEL`].
    fn shaped() -> Self {
        let steps = Self::from_egress(LEVEL);
        assert_eq!(steps.shaper.rate(), SHAPED);
        steps
    }

    /// One control step that reports the count `rise` above the last one, and the rate behind it.
    fn rose(&mut self, rise: u64) -> u64 {
        self.count += rise;
        self.held()
    }

    /// One control step that reports the last count again, and the rate behind it.
    fn held(&mut self) -> u64 {
        self.at += Shaper::CONTROL_US;
        self.shaper.control(self.at, Some(self.count));
        self.shaper.rate()
    }

    /// Held steps up to [`LEVEL`], then a reversal of [`RISE`]: the rate behind the reversal's cut.
    fn cycle(&mut self) -> u64 {
        while self.shaper.rate() < LEVEL {
            self.held();
        }
        assert_eq!(self.shaper.rate(), LEVEL, "a climb ends on the level");
        self.rose(RISE)
    }

    /// A shaper whose staircase `halvings` rows of calm reversals narrowed, standing behind the last row's cut.
    fn narrowed(halvings: u8) -> Self {
        let mut steps = Self::shaped();
        for _ in 0..u32::from(halvings) * u32::from(Shaper::CALM) {
            steps.cycle();
        }
        steps
    }
}

/// The reversal that completes a row of `Shaper::CALM` keeps the row's cut, an eighth, and the steps behind it are
/// half a `Shaper::STEP`; the next reversal at the level cuts a sixteenth. A staircase that never narrowed would
/// step by `Shaper::STEP` and cut an eighth again, and one that narrowed the completing cut itself would leave
/// 1.5 GB/s behind it.
#[test]
fn the_reversal_that_completes_a_calm_row_keeps_its_cut_and_halves_the_steps_and_cuts_behind_it() {
    let mut steps = Steps::shaped();
    let row: Vec<u64> = (0..Shaper::CALM).map(|_| steps.cycle()).collect();
    let first_step = steps.held();
    let next_cut = steps.cycle();
    assert_eq!(
        (row, first_step, next_cut),
        (
            vec![SHAPED; usize::from(Shaper::CALM)],
            SHAPED + Shaper::STEP / 2,
            LEVEL - LEVEL / 16,
        )
    );
}

/// Rows of calm reversals at one level take the cut from an eighth to a sixteenth, a thirty-second and a
/// sixty-fourth of the rate, each row's last cut still at the row's width, and a further row leaves it at a
/// sixty-fourth.
#[test]
fn a_level_that_holds_narrows_the_cut_to_a_sixty_fourth_and_no_further() {
    let mut steps = Steps::shaped();
    let cuts: Vec<u64> = (0..5 * u32::from(Shaper::CALM))
        .map(|_| LEVEL - steps.cycle())
        .collect();
    let row = usize::from(Shaper::CALM);
    let expected: Vec<u64> = [8, 16, 32, 64, 64]
        .iter()
        .flat_map(|part| vec![LEVEL / part; row])
        .collect();
    assert_eq!((Shaper::NARROWEST, cuts), (3, expected));
}

/// A second rise in a row under half the first is the tail of the first's cut: the rate stays where the cut left
/// it, and the held count behind the tail adds the step. A second rise of half the first is a run, and cuts again.
#[test]
fn a_rise_under_half_the_rise_before_it_cuts_nothing_and_a_rise_of_half_cuts_again() {
    let mut tail = Steps::shaped();
    tail.cycle();
    let behind_tail = [tail.rose(RISE / 2 - 1), tail.held()];
    let mut run = Steps::shaped();
    run.cycle();
    let behind_run = run.rose(RISE / 2);
    assert_eq!(
        (behind_tail, behind_run),
        ([SHAPED, SHAPED + Shaper::STEP], SHAPED - SHAPED / 8)
    );
}

/// Behind a cut of a sixty-fourth, each further rise that is no tail doubles the cut: a thirty-second, a
/// sixteenth, an eighth, and an eighth again at the widest.
#[test]
fn a_cut_that_leaves_the_count_rising_doubles_the_next_cut_up_to_an_eighth() {
    let mut steps = Steps::narrowed(Shaper::NARROWEST);
    let mut rate = steps.cycle();
    let mut seen = vec![rate];
    let mut expected = vec![LEVEL - LEVEL / 64];
    for part in [32, 16, 8, 8] {
        expected.push(rate - rate / part);
        rate = steps.rose(RISE);
        seen.push(rate);
    }
    assert_eq!(seen, expected);
}

/// At the narrowest, the held steps up to the last cut's rate and the first `Shaper::PROBE` above it add an
/// eighth of `Shaper::STEP`; each further `Shaper::PROBE` steps double the step, up to `Shaper::STEP`.
#[test]
fn held_steps_above_the_last_cuts_rate_double_the_step_at_each_probe() {
    let mut steps = Steps::narrowed(Shaper::NARROWEST);
    let mut rate = steps.cycle();
    let probe = usize::from(Shaper::PROBE);
    let to_level = ((LEVEL - rate) / (Shaper::STEP / 8)) as usize;
    let raises: Vec<u64> = (0..to_level + 3 * probe + 2)
        .map(|_| {
            let before = std::mem::replace(&mut rate, steps.held());
            rate - before
        })
        .collect();
    let expected: Vec<u64> = [
        vec![Shaper::STEP / 8; to_level + probe],
        vec![Shaper::STEP / 4; probe],
        vec![Shaper::STEP / 2; probe],
        vec![Shaper::STEP; 2],
    ]
    .concat();
    assert_eq!((to_level, raises), (20, expected));
}

/// At the narrowest and a usual rise of [`RISE`], a reversal whose rise is one datagram more than `Shaper::FALL`
/// times [`RISE`] takes an eighth at once; a rise of `Shaper::FALL` times [`RISE`] takes the staircase's
/// sixty-fourth.
#[test]
fn a_reversal_far_above_the_usual_rise_takes_the_widest_cut_at_once() {
    let behind = |rise: u64| {
        let mut steps = Steps::narrowed(Shaper::NARROWEST);
        steps.cycle();
        while steps.shaper.rate() < LEVEL {
            steps.held();
        }
        steps.rose(rise)
    };
    assert_eq!(
        (behind(Shaper::FALL * RISE + 1), behind(Shaper::FALL * RISE)),
        (LEVEL - LEVEL / 8, LEVEL - LEVEL / 64)
    );
}

/// A reversal behind a climb that recovered under half of the last cut starts the row again: the three calm
/// reversals ahead of it count for nothing, and the steps stay `Shaper::STEP` until `Shaper::CALM` further calm
/// reversals. A step with no count between them changes neither the rate nor the row.
#[test]
fn a_reversal_early_in_a_climb_starts_the_calm_row_again() {
    let mut steps = Steps::shaped();
    for _ in 0..3 {
        steps.cycle();
    }
    for _ in 0..9 {
        steps.held();
    }
    steps.rose(RISE);
    let mut first_steps = Vec::new();
    for _ in 0..Shaper::CALM {
        let cut = steps.shaper.rate();
        first_steps.push(steps.held() - cut);
        for _ in 0..12 {
            steps.held();
        }
        steps.at += Shaper::CONTROL_US;
        steps.shaper.control(steps.at, None);
        steps.rose(RISE);
    }
    let cut = steps.shaper.rate();
    first_steps.push(steps.held() - cut);
    let mut expected = vec![Shaper::STEP; usize::from(Shaper::CALM)];
    expected.push(Shaper::STEP / 2);
    assert_eq!(first_steps, expected);
}

/// The staircase of a shaped shaper, stated a second time from the paragraph and the documentation of
/// `Shaper::control`: the rate, the two ends of the last cut, and the rows the rules count.
struct Model {
    rate: u64,
    level: u64,
    low: u64,
    halvings: u32,
    calm: u32,
    above: u32,
    rises: u32,
    last_rise: u64,
    usual: u64,
}

/// The rule that settled one rise.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rule {
    Tail,
    Run,
    Fall,
    Calm,
    Early,
}

impl Model {
    /// The model of [`Steps::from_egress`].
    fn from_egress(egress: u64) -> Self {
        let rate = (egress - egress / 8).clamp(Shaper::FLOOR, Shaper::CEILING);
        Self {
            rate,
            level: egress,
            low: rate,
            halvings: 0,
            calm: 0,
            above: 0,
            rises: 1,
            last_rise: RISE,
            usual: RISE,
        }
    }

    fn wider(&mut self) {
        self.halvings = self.halvings.saturating_sub(1);
        (self.calm, self.above) = (0, 0);
    }

    fn held(&mut self) {
        self.rate = (self.rate + (Shaper::STEP >> self.halvings)).min(Shaper::CEILING);
        self.rises = 0;
        if self.rate > self.level {
            self.above += 1;
            if self.above == u32::from(Shaper::PROBE) {
                self.wider();
            }
        }
    }

    fn rose(&mut self, rise: u64) -> Rule {
        let reversal = self.rises == 0;
        let mut width = self.halvings;
        let rule = if !reversal && rise < self.last_rise / 2 {
            Rule::Tail
        } else if !reversal {
            self.wider();
            width = self.halvings;
            Rule::Run
        } else if rise > Shaper::FALL * self.usual {
            (self.halvings, self.calm, width) = (0, 0, 0);
            Rule::Fall
        } else if self.rate.saturating_sub(self.low) >= self.level.saturating_sub(self.low) / 2 {
            self.calm += 1;
            if self.calm == u32::from(Shaper::CALM) {
                self.halvings = (self.halvings + 1).min(u32::from(Shaper::NARROWEST));
                self.calm = 0;
            }
            Rule::Calm
        } else {
            self.calm = 0;
            Rule::Early
        };
        if reversal {
            self.usual = (self.usual - self.usual / 4).max(rise);
        }
        if rule != Rule::Tail {
            self.level = self.rate;
            self.rate = (self.rate - (self.rate >> (3 + width))).max(Shaper::FLOOR);
            (self.low, self.above) = (self.rate, 0);
        }
        (self.rises, self.last_rise) = (self.rises + 1, rise);
        rule
    }
}

/// What the seeded histories reached; the case requires every member.
#[derive(Debug, Default, PartialEq, Eq)]
struct Reached {
    rules: [bool; 5],
    narrowest: bool,
    probed: bool,
    floor: bool,
    ceiling: bool,
    uncounted: bool,
}

/// Steps one shaper and the model through `draws` seeded draws from an egress of `egress` bytes per second, and
/// compares the two rates after every control step.
fn history(egress: u64, seed: u64, draws: u32, reached: &mut Reached) {
    let mut rng = SplitMix64::new(seed);
    let (mut steps, mut model) = (Steps::from_egress(egress), Model::from_egress(egress));
    let held = |steps: &mut Steps, model: &mut Model, reached: &mut Reached| {
        let before = model.halvings;
        model.held();
        reached.probed |= model.halvings < before;
        reached.ceiling |= model.rate == Shaper::CEILING;
        assert_eq!(steps.held(), model.rate, "a held count, seed {seed}");
    };
    let rose = |steps: &mut Steps, model: &mut Model, reached: &mut Reached, rise: u64| {
        let rule = model.rose(rise);
        reached.rules[rule as usize] = true;
        reached.narrowest |= model.halvings == u32::from(Shaper::NARROWEST);
        reached.floor |= model.rate == Shaper::FLOOR;
        assert_eq!(
            steps.rose(rise),
            model.rate,
            "a rise of {rise}, seed {seed}"
        );
    };
    for _ in 0..draws {
        match rng.below(16) {
            0..=6 => {
                while model.rate < model.level.min(Shaper::CEILING) {
                    held(&mut steps, &mut model, reached);
                }
                rose(&mut steps, &mut model, reached, 1 + rng.below(2 * RISE));
            }
            7..=9 => held(&mut steps, &mut model, reached),
            10 => {
                steps.at += Shaper::CONTROL_US;
                steps.shaper.control(steps.at, None);
                reached.uncounted = true;
                assert_eq!(steps.shaper.rate(), model.rate, "no count, seed {seed}");
            }
            11 => rose(&mut steps, &mut model, reached, 1),
            12 => rose(&mut steps, &mut model, reached, 1 + rng.below(30)),
            13 => rose(&mut steps, &mut model, reached, 200 + rng.below(2_000)),
            14 => {
                for _ in 0..30 {
                    held(&mut steps, &mut model, reached);
                }
            }
            _ => {
                for _ in 0..3 {
                    rose(&mut steps, &mut model, reached, 50);
                }
            }
        }
    }
}

/// Over seeded histories of held counts, missing counts and rises from one datagram to thousands, from the cases'
/// shaper and from one shaped half a step under the ceiling, the shaper's rate equals the model's after every
/// control step, and the histories reached every rule of a rise, the narrowest staircase, a widening on held
/// steps, the floor, the ceiling and a step with no count.
#[test]
fn seeded_histories_leave_the_rate_the_second_statement_of_the_rules_gives() {
    let mut reached = Reached::default();
    for seed in 0..16 {
        history(LEVEL, seed, 4_000, &mut reached);
        history(14_280_000_000, 1 << 32 | seed, 500, &mut reached);
    }
    let all = Reached {
        rules: [true; 5],
        narrowest: true,
        probed: true,
        floor: true,
        ceiling: true,
        uncounted: true,
    };
    assert_eq!(reached, all);
}
