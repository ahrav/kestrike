//! The ordering figure: how reliably one sweep catches each planted ordering control of the scenario.
//!
//! The first of these decides the run: invalid records; a control with a missed run, broken; a control
//! with zero caught in at least the row's floor of eligible runs, with a replay and a delivered link
//! fault, broken; a control under the floor, incomplete; held. A control's eligible runs ended caught,
//! missed or with no effect. A miss stands on a sweep exit 1 with the alarm alone, which names the
//! status's missed runs, and every other figure on exit 0 with no totals flag and no suspect.
//!
//! A control run names in its label the control its build leaves uncaught: the label begins with that
//! control's name and `-`, and zero caught is broken for that control alone.
//!
//! A receipt of a measured run holds the scope, each control's line and the rounding of its proportions.
//!
//! A held figure shows the scenario's witness together with a held receipt of [`super::Validity`] for
//! the same run, which requires a replay and a delivered link fault of every control.

use std::collections::HashMap;

use super::storage::{formatted, push, put, slots, write};
use crate::text::try_text;

use crate::json::{Object, Text, Value};
use crate::python::{try_format_general, try_repr_float};

use super::super::core::values::{
    Count, count, counted, fault, held, member, object, string, try_cut, try_named, try_quoted,
    try_shown, try_total,
};
use super::super::core::{
    BROKEN, Code, Evidence, Family, Frames, HELD, INCOMPLETE, INVALID, Section, Verdict, minimum,
    recorded, recorded_exit,
};
use super::bound::{Rounding, ceiling, floored, lower_bound, percent, written, yardstick};
use super::records::{self, NO_EFFECT};

const WITNESSED: &str = "each planted ordering control caught";
/// The most runs of one control for which the lower bound's arithmetic is checked.
pub const MOST_RUNS: u64 = 10_000_000;
/// The greatest confidence: near 1 the binary error of `1 - confidence` passes [`SLACK`].
pub const MOST_CONFIDENCE: f64 = 0.999_999_9;
/// The figure reduces each computed bound by the fraction `SLACK` before writing it. The bisection
/// agrees with the exact bound to this relative error up to [`MOST_RUNS`] and [`MOST_CONFIDENCE`].
const SLACK: f64 = 1e-7;
/// `DEEPEST` caps the planted depth in [`SCOPE`]'s `depth 1 to 3` range.
pub const DEEPEST: u64 = 3;
/// `ROUNDING` tells receipt readers what [`written`] retains from each proportion and which
/// [`Rounding`] `measured` gives each member.
const ROUNDING: &str = "rate, lower_bound, confidence and yardstick are written to nine fraction digits when at \
     least 0.0001 and to nine significant digits below it; lower_bound and confidence are cut \
     down and the others rounded to nearest";
const SCOPE: &str = "Per-run rate at which `campaign sweep` of archive build {build}, campaign {campaign}, \
     counts {counts}, catches each planted ordering control of depth 1 to 3 beside \
     `cluster-broad`, over {runs} runs each, with a {percent} lower bound: one thread, turn \
     granularity, this profile, these counts and this build, and orders the turn controller \
     can select. Each rate counts every run the sweep finished, those that ended at a limit \
     among them, the row's floor of runs counts those that ended caught, missed or with no \
     effect, and each bound holds for its own control and takes its run count as fixed, while \
     --for sets that count by the wall clock. A caught run is a run that ended in the row's \
     rule, which the sweep does not tie to the read the plant changed. Each control measures \
     how often a drawn run reaches a rare interleaving of link deliveries with the upload: \
     the chooser picks each GET's issue and orders the events ready at one instant, and link \
     draws and the turn controller's clock rule decide when the others become ready. A read \
     of version 0 that completes before the upload's session reports it published is an order \
     of the real code that no run of this controller reaches: in the probes of blotter pull \
     request 2117 the order formed in 0 of 300 `cluster-broad` roots and in 0 of 60,000 \
     control runs, and the reason offered is that the turn controller holds the clock still \
     while an event is runnable.";
const YARDSTICK: &str = "not applicable: the bound 1/(n*k^(d-1)) holds for a scheduler that draws priorities and \
     d-1 change points, so that it picks the d orders; this chooser draws uniformly at each \
     turn, and link draws and the clock rule decide when the events of each premise become \
     ready, so it picks no d orders; n, k and d are given for information";

/// `filled` substitutes the fields in `values`, including their braces, in template order.
///
/// # Panics
///
/// `filled` panics if `template` holds a `{` outside the fields that `values` names in order.
fn filled(template: &str, values: &[(&str, &Text)]) -> Result<Text, Verdict> {
    let mut out = Text::new();
    let mut rest = template;
    for (name, value) in values {
        let (ahead, behind) = rest
            .split_once(name)
            .expect("the template holds each named field in order");
        assert!(!ahead.contains('{'), "each field ahead of {name} is named");
        out.try_push_str(ahead)?;
        out.try_push_text(value)?;
        rest = behind;
    }
    assert!(!rest.contains('{'), "each field of the template is named");
    out.try_push_str(rest)?;
    Ok(out)
}

/// # Errors
///
/// `confidence_of` returns `INVALID` unless `threshold.confidence` is a float from 0.5, where the bound
/// lies at or below the rate, to [`MOST_CONFIDENCE`].
fn confidence_of(row: &Object) -> Result<f64, Verdict> {
    let value = member(held(row, "threshold"), "confidence");
    match value {
        Value::Float(share) if (0.5..=MOST_CONFIDENCE).contains(share) => Ok(*share),
        _ => {
            let most = try_repr_float(MOST_CONFIDENCE)?;
            let id = try_named(held(row, "id"))?;
            let value = try_shown(value)?;
            let head = try_text!(id, ": threshold.confidence is ", value)?;
            Err(Verdict::new(
                INVALID,
                try_text!(head, ", which is no share from 0.5 to ", most)?,
            ))
        }
    }
}

/// One control's line of the figure.
struct Line<'a> {
    control: &'a str,
    depth: u64,
    n: Count,
    k: Count,
    runs: u64,
    caught: u64,
    no_effect: u64,
    missed: u64,
    other: u64,
    endings: Object,
    suspects: Count,
    unaccounted: u64,
    eligible: u64,
    /// The rate and the lower bound, for a control with runs that each have an ending.
    sampled: Option<(f64, f64)>,
    confidence: f64,
    yardstick: f64,
    not_found: Option<String>,
}

impl Line<'_> {
    fn value(&self) -> Result<Value, Verdict> {
        let number = |count: u64| Count::from(count).try_integer().map(Value::Integer);
        let share = |share: Option<f64>| share.map_or(Value::Null, Value::Float);
        let mut line = Object::new();
        let mut insert = |key, value| put(&mut line, key, value);
        insert("control", Value::String(try_text!(self.control)?))?;
        for (key, count) in [
            ("depth", number(self.depth)?),
            ("n", Value::Integer(self.n.try_integer()?)),
            ("k", Value::Integer(self.k.try_integer()?)),
            ("runs", number(self.runs)?),
        ] {
            insert(key, count)?;
        }
        insert("caught", number(self.caught)?)?;
        insert("no_effect", number(self.no_effect)?)?;
        insert("missed", number(self.missed)?)?;
        insert("other", number(self.other)?)?;
        insert("other_endings", Value::Object(self.endings.try_clone()?))?;
        insert("suspects", Value::Integer(self.suspects.try_integer()?))?;
        insert("unaccounted", number(self.unaccounted)?)?;
        insert("eligible", number(self.eligible)?)?;
        insert("rate", share(self.sampled.map(|(rate, _)| rate)))?;
        insert("lower_bound", share(self.sampled.map(|(_, bound)| bound)))?;
        insert("confidence", Value::Float(self.confidence))?;
        insert("yardstick", Value::Float(self.yardstick))?;
        insert("yardstick_comparison", Value::String(try_text!(YARDSTICK)?))?;
        let found = match &self.not_found {
            Some(reason) => Value::String(try_text!(reason)?),
            None => Value::Null,
        };
        insert("not_found", found)?;
        Ok(Value::Object(line))
    }

    /// `shown` formats the detail clause. When `sampled` holds a rate and `not_found` is `None`, the
    /// lower-bound label shows `confidence` as a percentage.
    fn shown(&self) -> Result<String, Verdict> {
        let head = formatted(format_args!(
            "{} (depth {}, n {}, k {})",
            self.control, self.depth, self.n, self.k
        ))?;
        let mut counts = formatted(format_args!(
            "runs {}, caught {}, no effect {}, missed {}, other {}",
            self.runs, self.caught, self.no_effect, self.missed, self.other
        ))?;
        if self.unaccounted > 0 {
            write(
                &mut counts,
                format_args!(", suspects under no ending {}", self.unaccounted),
            )?;
        }
        let four = std::num::NonZeroUsize::new(4).expect("4 is above 0");
        match (self.sampled, &self.not_found) {
            (None, _) => {
                let none = self.unaccounted;
                formatted(format_args!(
                    "{head}: {counts}; no rate, since {none} of its runs have no ending"
                ))
            }
            (_, Some(not_found)) => formatted(format_args!("{head}: {not_found}; {counts}")),
            (Some((rate, bound)), None) => formatted(format_args!(
                "{head}: {counts}; rate {}, {} lower bound {}; yardstick {}, a comparison not applicable",
                try_format_general(rate, four)?,
                percent(self.confidence)?,
                floored(bound)?,
                try_format_general(self.yardstick, four)?
            )),
        }
    }
}

/// `measured` reads one control's line from its status entry and the row's numbers. The entry's caught
/// runs count under the row's rule alone, and its caught, missed, no-effect and other-ending runs with
/// its suspects other than misses account for its runs.
fn measured<'a>(
    row: &Object,
    control: &'a str,
    entry: &Value,
    rule: &Text,
    confidence: f64,
) -> Result<Line<'a>, Verdict> {
    let what = try_text!("control ", control)?;
    let runs = count(entry, "runs", &what)?;
    let caught = count(entry, "caught", &what)?;
    let missed = count(entry, "missed", &what)?;
    let Some(runs) = runs.narrow().filter(|runs| *runs <= MOST_RUNS) else {
        let detail = formatted(format_args!(
            "{control} has {runs} runs, and the lower bound's arithmetic is checked up to {MOST_RUNS}"
        ))?;
        return Err(Verdict::new(INVALID, detail));
    };
    let Some(uncredited) = object(member(entry, "uncredited")) else {
        let detail = try_text!(control, " records no uncredited map")?;
        return Err(Verdict::new(INVALID, detail));
    };
    let mut sorted = slots(uncredited.len())?;
    sorted.extend(uncredited.iter());
    sorted.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    let (mut endings, mut no_effect, mut others) = (Object::new(), Count::ZERO, Vec::new());
    for (key, value) in sorted {
        let ended = counted(value, key, &what)?;
        if *key == NO_EFFECT {
            no_effect = ended;
        } else {
            let key = key.try_clone()?;
            let value = value.try_clone()?;
            endings.try_insert(key, value)?;
            push(&mut others, ended)?;
        }
    }
    let Some(rules) = object(member(entry, "caught_rules")) else {
        let detail = try_text!(control, " records no caught_rules")?;
        return Err(Verdict::new(INVALID, detail));
    };
    let mut matches = true;
    let mut found = false;
    for (key, value) in rules.iter() {
        let under = counted(value, key, &what)?;
        if under > 0 {
            matches &= key == rule && under == caught;
            found = true;
        }
    }
    if !matches || found != (caught > 0) {
        let rules = try_shown(member(entry, "caught_rules"))?;
        let head = formatted(format_args!(
            "{control} counts {caught} caught runs and caught_rules {rules}"
        ))?;
        let tail = "; every caught run of the figure counts under the row's rule \"";
        let detail = try_cut(&try_text!(head, tail, rule, "\"")?, 600)?;
        return Err(Verdict::new(INVALID, detail));
    }
    let other = try_total(&others)?;
    let suspects = count(entry, "suspects", &what)?;
    // A sum past the digits Python converts lies above the runs, and the script's detail of the
    // unaccounted runs raises this error while it writes the sum.
    let Some(other) = other.exact() else {
        return Err(fault(
            "ValueError: Exceeds the limit (4300) for integer string conversion; use \
             sys.set_int_max_str_digits() to increase the limit",
        ));
    };
    let accounted = match [&caught, &missed, &no_effect, other].map(Count::narrow) {
        [Some(caught), Some(missed), Some(no_effect), Some(other)] => {
            let ended = [caught, missed, no_effect, other];
            let left = ended
                .iter()
                .try_fold(runs, |left, ended| left.checked_sub(*ended));
            left.filter(|left| suspects >= left + missed)
                .map(|left| (caught, missed, no_effect, other, left))
        }
        _ => None,
    };
    let Some((caught, missed, no_effect, other, unaccounted)) = accounted else {
        let detail = formatted(format_args!(
            "{control} counts {caught} caught, {missed} missed, {no_effect} with no effect, {other} under \
             other endings and {suspects} suspects, which do not account for its {runs} runs"
        ))?;
        return Err(Verdict::new(INVALID, detail));
    };
    // The ending counts total at most `runs`, so `eligible` fits in `u64`.
    let eligible = caught + missed + no_effect;
    let parameter = |name: &str| {
        let key = try_text!(control, ".", name)?;
        super::super::core::rows::minimum_under(row, "threshold", &key)
    };
    let depth = parameter("depth")?;
    let n = parameter("n")?;
    let k = parameter("k")?;
    let Some(depth) = depth.narrow().filter(|depth| *depth <= DEEPEST) else {
        let id = try_named(held(row, "id"))?;
        let tail = formatted(format_args!(
            ": threshold.{control}.depth is {depth}, and the figure covers depth 1 to {DEEPEST}"
        ))?;
        return Err(Verdict::new(INVALID, try_text!(id, tail)?));
    };
    let reciprocal = yardstick(
        &formatted(format_args!("{n}"))?,
        &formatted(format_args!("{k}"))?,
        depth,
    );
    let sampled = runs > 0 && unaccounted == 0;
    let not_found = if sampled && caught == 0 {
        let (ceiling, percent) = (ceiling(confidence)?, percent(confidence)?);
        Some(formatted(format_args!(
            "not found in {runs} runs; rate below {ceiling}/{runs} at {percent}"
        ))?)
    } else {
        None
    };
    let sampled = if sampled {
        let bound = lower_bound(caught, runs, confidence) * (1.0 - SLACK);
        Some((
            written(caught as f64 / runs as f64, Rounding::Nearest)?,
            written(bound, Rounding::Down)?,
        ))
    } else {
        None
    };
    Ok(Line {
        control,
        depth,
        n,
        k,
        runs,
        caught,
        no_effect,
        missed,
        other,
        endings,
        suspects,
        unaccounted,
        eligible,
        sampled,
        confidence: written(confidence, Rounding::Down)?,
        yardstick: written(reciprocal, Rounding::Nearest)?,
        not_found,
    })
}

/// `scope` gives the scope of the measured `lines`, one for each control of the sweep list in its
/// order, and the scope's sentence. The run counts are those of the lines, each at most [`MOST_RUNS`].
fn scope(evidence: &Evidence, lines: &[&Line], confidence: f64) -> Result<(Object, Text), Verdict> {
    let field = |name: &str| evidence.field(name);
    let mut runs = Object::new();
    if lines.is_empty() {
        return Err(fault("the scenario names no control"));
    }
    let mut each = String::new();
    for (at, line) in lines.iter().enumerate() {
        put(
            &mut runs,
            line.control,
            Value::Integer(Count::from(line.runs).try_integer()?),
        )?;
        let separator = if at == 0 {
            ""
        } else if at + 1 == lines.len() {
            " and "
        } else {
            ", "
        };
        write(&mut each, format_args!("{separator}{}", line.runs))?;
    }
    let set = object(field("counts")?);
    let mut sorted = slots(set.map_or(0, Object::len))?;
    sorted.extend(set.into_iter().flat_map(Object::iter));
    sorted.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    let mut counts = Text::new();
    if sorted.is_empty() {
        counts.try_push_str("default")?;
    }
    for (at, (key, value)) in sorted.into_iter().enumerate() {
        if at > 0 {
            counts.try_push_str(", ")?;
        }
        counts.try_push_text(key)?;
        counts.try_push_str("=")?;
        counts.try_push_text(&try_named(value)?)?;
    }
    let (build, campaign) = (
        try_named(field("system_build")?)?,
        try_named(field("campaign")?)?,
    );
    let (each, percent) = (Text::from(each), Text::from(percent(confidence)?));
    let values = [
        ("{build}", &build),
        ("{campaign}", &campaign),
        ("{counts}", &counts),
        ("{runs}", &each),
        ("{percent}", &percent),
    ];
    let sentence = filled(SCOPE, &values)?;
    let mut scope = Object::new();
    for (key, name) in [
        ("build", "system_build"),
        ("campaign", "campaign"),
        ("counts", "counts"),
        ("profiles", "profiles"),
    ] {
        let value = field(name)?;
        put(&mut scope, key, value.try_clone()?)?;
    }
    put(&mut scope, "runs", Value::Object(runs))?;
    put(&mut scope, "sentence", Value::String(sentence.try_clone()?))?;
    Ok((scope, sentence))
}

/// The ordering judge keeps the scope and lines its last decision measured, for that run's receipt.
/// `decide` clears `measured` before validating the row.
#[derive(Default)]
pub struct Figure {
    measured: Object,
}

impl Family for Figure {
    fn section(&self) -> Section {
        Section::Invariants
    }

    fn key(&self) -> Object {
        self.measured.clone()
    }

    /// The depths at which `chaos/judges/ordering/figure.py` first makes each read.
    fn frames(&self) -> Frames {
        Frames {
            status: 4,
            recorded: 4,
            history: 6,
            suspects: 5,
        }
    }

    fn decide(
        &mut self,
        row: &Object,
        scenario: &Object,
        evidence: &mut Evidence,
    ) -> Result<(Code, Text), Verdict> {
        self.measured = Object::new();
        let id = try_named(held(row, "id"))?;
        let rule = string(member(held(row, "control"), "expect")).filter(|rule| !rule.is_empty());
        let Some(rule) = rule else {
            let tail = ": the row needs the rule text a caught run counts under as control.expect";
            return Err(Verdict::new(INVALID, try_text!(id, tail)?));
        };
        let need = minimum(row, "threshold", "min_runs_per_control")?;
        let confidence = confidence_of(row)?;
        let code = recorded_exit(evidence)?;
        let status = evidence.status()?;
        let controls = records::controls(scenario, evidence, &status)?;
        records::ranges(evidence, &status)?;
        // Dropping `status` frees the first copy before `recorded` reads and returns another.
        drop(status);
        let status = recorded(scenario, evidence)?;
        let entries = held(&status, "profiles");
        // A weighted sweep list names a control more than once; each name's line is measured once.
        let (mut measured_once, mut order) = (Vec::new(), slots(controls.len())?);
        let mut places: HashMap<&str, usize> = HashMap::new();
        for name in &controls {
            let place = match places.get(name.as_str()) {
                Some(place) => *place,
                None => {
                    let line = measured(row, name, member(entries, name), rule, confidence)?;
                    push(&mut measured_once, line)?;
                    places.try_reserve(1)?;
                    places.insert(name, measured_once.len() - 1);
                    measured_once.len() - 1
                }
            };
            order.push(place);
        }
        let mut lines = slots(order.len())?;
        lines.extend(order.into_iter().map(|place| &measured_once[place]));
        records::totals(&status)?;
        let flags = records::flags(&status)?;
        let flagged = records::flag_detail(&flags)?;
        let mut missed = Vec::new();
        for &line in lines.iter().filter(|line| line.missed > 0) {
            push(&mut missed, line)?;
        }
        if let Some(first) = missed.first() {
            let carried = held(&status, "alarm");
            let stands = match code == 1 && flags == ["alarm"] {
                true => {
                    let alarm = records::alarm(&status)?.map_or(Value::Null, Value::String);
                    crate::python::try_equal(carried, &alarm)?
                }
                false => false,
            };
            if !stands {
                let head = formatted(format_args!(
                    "{} missed {} runs, and campaign sweep exited {code} with the totals flags {flagged} and \
                     the alarm {}",
                    first.control,
                    first.missed,
                    try_shown(carried)?
                ))?;
                let tail = "; a miss stands on exit 1 with the alarm alone, which names the status's missed runs";
                return Err(Verdict::new(
                    INVALID,
                    try_cut(&try_text!(head, tail)?, 600)?,
                ));
            }
        } else if code != 0 || !flags.is_empty() {
            let detail = formatted(format_args!(
                "campaign sweep exited {code} with the totals flags {flagged}, and no control of the scenario \
                 missed a run; a figure without a miss stands on exit 0 with no flag"
            ))?;
            return Err(Verdict::new(INVALID, detail));
        }
        records::alarmed(&status)?;
        for line in &missed {
            records::missed_shown(&status, line.control)?;
        }
        if let Some(suspect) = lines
            .iter()
            .find(|line| line.suspects > 0)
            .filter(|_| missed.is_empty())
        {
            let detail = formatted(format_args!(
                "{} lists {} suspects and no control of the scenario missed a run; a figure without a miss \
                 stands on runs that each ended",
                suspect.control, suspect.suspects
            ))?;
            return Err(Verdict::new(INVALID, detail));
        }
        let uncaught = |line: &&Line| line.caught == 0 && need <= line.eligible;
        let mut unfound = Vec::new();
        for line in lines.iter().copied().filter(uncaught) {
            push(&mut unfound, line)?;
        }
        if !evidence.live() {
            let label = evidence.try_defect()?;
            let names = |line: &&Line| {
                label
                    .as_bytes()
                    .strip_prefix(line.control.as_bytes())
                    .is_some_and(|rest| rest.starts_with(b"-"))
            };
            let mut matches = lines.iter().copied().filter(names);
            let Some(chosen) = matches.next().filter(|_| matches.next().is_none()) else {
                let tail = " begins with the name of no one control of the scenario, so it names no control \
                            its build leaves uncaught";
                let quoted = try_quoted(&label)?;
                let detail = try_text!("the control run's label ", quoted, tail)?;
                return Err(Verdict::new(INVALID, try_cut(&detail, 300)?));
            };
            if chosen.caught > 0 {
                let head = formatted(format_args!(
                    "{} was caught in {} of its {} runs, and the control run ",
                    chosen.control, chosen.caught, chosen.runs
                ))?;
                let tail = " names it as the control its build leaves uncaught";
                let quoted = try_quoted(&label)?;
                let detail = try_text!(head, quoted, tail)?;
                return Err(Verdict::new(INVALID, try_cut(&detail, 400)?));
            }
            unfound.retain(|line| std::ptr::eq(*line, chosen));
        }
        if missed.is_empty() {
            for line in &unfound {
                let (entry, what) = (member(entries, line.control), try_text!(line.control)?);
                if count(entry, "replays", &what)? == 0
                    || count(entry, "faults_delivered", &what)? == 0
                {
                    let tail = " was caught in none of its runs, and it has no replay or delivered no link \
                                fault, so its runs show no working control";
                    return Err(Verdict::new(INVALID, try_text!(line.control, tail)?));
                }
            }
        }
        let (found, sentence) = scope(evidence, &lines, confidence)?;
        put(&mut self.measured, "scope", Value::Object(found))?;
        let mut figure = slots(lines.len())?;
        for line in &lines {
            figure.push(line.value()?);
        }
        put(&mut self.measured, "figure", Value::Array(figure))?;
        put(
            &mut self.measured,
            "figure_rounding",
            Value::String(try_text!(ROUNDING)?),
        )?;
        let quoted = try_text!("the row's rule \"", rule, "\"")?;
        let mut clauses = Text::new();
        let separator = |out: &mut Text| {
            if !out.is_empty() {
                out.try_push_str("; ")?;
            }
            Ok::<_, Verdict>(())
        };
        if !missed.is_empty() {
            for line in &missed {
                separator(&mut clauses)?;
                let head = formatted(format_args!(
                    "{} missed {} runs whose plant took effect and met no check under ",
                    line.control, line.missed
                ))?;
                clauses.try_push_str(&head)?;
                clauses.try_push_text(&quoted)?;
                clauses.try_push_str(": ")?;
                clauses.try_push_str(&line.shown()?)?;
            }
            return Ok((BROKEN, clauses));
        }
        if !unfound.is_empty() {
            let tail = formatted(format_args!(
                ", and the row requires a catch in {need} runs that ended caught, missed or with no effect"
            ))?;
            for line in &unfound {
                separator(&mut clauses)?;
                clauses.try_push_str(&line.shown()?)?;
                clauses.try_push_str("; no run was caught under ")?;
                clauses.try_push_text(&quoted)?;
                clauses.try_push_str(&tail)?;
            }
            return Ok((BROKEN, clauses));
        }
        for line in lines.iter().filter(|line| need > line.eligible) {
            separator(&mut clauses)?;
            let clause = formatted(format_args!(
                "{} has {} runs that ended caught, missed or with no effect, of its {} runs, and the row \
                 requires {need}",
                line.control, line.eligible, line.runs
            ))?;
            clauses.try_push_str(&clause)?;
        }
        if !clauses.is_empty() {
            return Err(Verdict::new(INCOMPLETE, clauses));
        }
        for line in lines {
            separator(&mut clauses)?;
            clauses.try_push_str(&line.shown()?)?;
        }
        let detail = try_text!(WITNESSED, " under ", quoted, ": ", clauses, ". ", sentence)?;
        Ok((HELD, detail))
    }
}

#[cfg(test)]
#[path = "figure_tests.rs"]
mod tests;
