//! The forms of a declared case, the report a stand-in writes for each start, and the refusing
//! probes. The judge's rules define the report texts and probe table used to check each
//! row's reports, child status and selector against independent expectations.

use kestrike_tools::json::{self, Object, Value};

use super::{array, member, object, string, text};

/// A probe runs on the first declared case of its form. A family runs the probes of the forms it
/// declares, as [`Declared::probes`] selects them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Form {
    Typecheck,
    /// The case expects an unguided search of the unmodified model to complete.
    Safety,
    /// The case expects an unguided search of the unmodified model to find a violation.
    Reach,
    /// The case expects the search of the unmodified model to complete under the recipe.
    Run,
    /// The case expects the recipe to produce a violation in the unmodified model.
    Reached,
    /// The case expects a violation in the mutated model at the recipe's last action.
    Mutant,
    /// The case expects an unguided search of the mutated model to find a violation and accepts
    /// any trace length.
    Loose,
    /// The case expects a violation with exactly the declared trace length.
    Traced,
    /// The case expects the search of the mutated model to complete.
    Held,
}

pub(super) struct Shape {
    pub(super) name: String,
    recipe: usize,
    trace: Option<u16>,
    /// `witnessed` is true when `recipe` is nonempty and an `extra` line starts with
    /// `  val <invariant> = not(turn == N and (`, where N is the recipe's action count.
    witnessed: bool,
}

impl Shape {
    /// The depth a completed search of the case reports: the states up to the recipe's last
    /// action, or four where the case has no recipe.
    fn whole(&self) -> usize {
        if self.recipe > 0 { self.recipe + 1 } else { 4 }
    }

    /// The count of states with which the case reaches its declared violation: the declared
    /// length, else the states up to the recipe's last action, else three.
    fn length(&self) -> usize {
        match self.trace {
            Some(length) => usize::from(length),
            None if self.recipe > 0 => self.recipe + 1,
            None => 3,
        }
    }

    /// The `late` probe uses the states through the recipe's last action when the case has a recipe
    /// and its declared trace length differs from that count. Otherwise, the probe uses one state
    /// past [`Shape::length`].
    fn late(&self) -> usize {
        match self.trace {
            Some(length) if self.recipe > 0 && usize::from(length) != self.recipe + 1 => {
                self.recipe + 1
            }
            _ => self.length() + 1,
        }
    }
}

const COMPLETED: &str = "Model checking completed. No error has been found.";
const INVARIANT: &str = "Error: Invariant q_inv is violated.";
const TEMPORAL: &str = "Error: Temporal property q_temporalProps was violated.";
const DEADLOCK: &str = "Error: Deadlock reached.";

/// The report of a completed search, with the members a probe changes.
struct Search {
    depth: usize,
    left: u8,
    distinct: u8,
    marker: bool,
    states: bool,
    second: bool,
}

impl Search {
    fn of(depth: usize) -> Self {
        Search {
            depth,
            left: 0,
            distinct: 7,
            marker: true,
            states: true,
            second: false,
        }
    }

    fn text(&self) -> String {
        let mut lines = Vec::new();
        if self.marker {
            lines.push("[ok] No violation found (12ms at 1 traces/second).".to_owned());
        }
        lines.push(COMPLETED.to_owned());
        if self.second {
            lines.push(DEADLOCK.to_owned());
        }
        if self.states {
            let (distinct, left) = (self.distinct, self.left);
            lines.push(format!(
                "12 states generated, {distinct} distinct states found, {left} states left on queue."
            ));
        }
        let depth = self.depth;
        lines.push(format!(
            "The depth of the complete state graph search is {depth}."
        ));
        lines.join("\n") + "\n"
    }
}

fn done(depth: usize) -> String {
    Search::of(depth).text()
}

/// The report of a violation whose trace holds one state for each label, with `second` adding a
/// second terminal line.
fn violated<S: AsRef<str>>(labels: &[S], terminal: &str, marker: bool, second: bool) -> String {
    let mut lines = Vec::new();
    if marker {
        lines.push("[violation] Found an issue (12ms at 1 traces/second).".to_owned());
    }
    lines.push(terminal.to_owned());
    if second {
        lines.push(DEADLOCK.to_owned());
    }
    lines.push("Error: The behavior up to this point is:".to_owned());
    for (at, label) in labels.iter().enumerate() {
        let (label, action) = (
            label.as_ref(),
            if at == 0 { "Initial predicate" } else { "step" },
        );
        lines.push(format!("State {label}: <{action}>"));
        lines.push(format!("/\\ turn = {at}"));
        lines.push(String::new());
    }
    lines.push("12 states generated, 7 distinct states found, 3 states left on queue.".to_owned());
    lines.join("\n") + "\n"
}

fn numbered(count: usize) -> Vec<String> {
    (1..=count).map(|state| state.to_string()).collect()
}

fn found(states: usize) -> String {
    violated(&numbered(states), INVARIANT, true, false)
}

const OK: &str = "expected a completed check without violation";
const VIOLATION: &str = "expected 'Error: Invariant q_inv is violated.'";
const LENGTH: &str = "the violation's trace holds";
/// `RECIPE_END` marks the suffix that witnessed cases omit from `native`.
const RECIPE_END: &str = ", which end at its recipe's last action";

/// The report a probe's stand-in writes for its case and the status the stand-in exits with, `None`
/// being 0 with no status file.
type Made = fn(&Shape) -> (String, Option<i32>);

/// Each refusing row, in the document's order: the rule that refuses, the form of its case, the
/// label's suffix, the refusal's words behind `<case>: `, the selector the stand-in reads from
/// `PROBE`, and the report and status of the stand-in. `{ok}` is [`OK`], `{violation}` is
/// [`VIOLATION`], `{holds}` is [`LENGTH`], `{last}` is [`Shape::length`], `{late}` is
/// [`Shape::late`] and `{early}` is one state fewer than `{last}`.
#[rustfmt::skip]
const PROBES: [(&str, Form, &str, &str, &str, Made); 44] = [
    ("failed run", Form::Typecheck, "exit-1", "the model does not typecheck", "", |_| (String::new(), Some(1))),
    ("failed run", Form::Safety, "exit-1", "{ok} (exit 1)", "", |_| (done(4), Some(1))),
    ("failed run", Form::Mutant, "exit-2", "{violation} (exit 2)", "", |_| (String::new(), Some(2))),
    ("failed run", Form::Loose, "exit-2", "{violation} (exit 2)", "", |_| (String::new(), Some(2))),
    ("failed run", Form::Traced, "exit-2", "{violation} (exit 2)", "", |_| (String::new(), Some(2))),
    ("mismatch", Form::Typecheck, "error-word", "the model does not typecheck", "",
     |_| ("model.qnt:3:1 - error: [QNT000] a name is undefined\n".to_owned(), None)),
    ("mismatch", Form::Safety, "violated", "{ok} (exit 1)", "", |_| (found(3), Some(1))),
    ("mismatch", Form::Safety, "no-marker", "{ok} (exit 0)", "",
     |_| (Search { marker: false, ..Search::of(4) }.text(), None)),
    ("mismatch", Form::Safety, "second-terminal", "{ok} (exit 0)", "",
     |_| (Search { second: true, ..Search::of(4) }.text(), None)),
    ("mismatch", Form::Run, "violated", "{ok} (exit 1)", "", |c| (found(c.whole()), Some(1))),
    ("mismatch", Form::Held, "violated", "{ok} (exit 1)", "", |_| (found(3), Some(1))),
    ("mismatch", Form::Mutant, "survives", "{violation} (exit 0)", "", |c| (done(c.whole()), None)),
    ("mismatch", Form::Mutant, "other-terminal", "{violation} (exit 1)", "",
     |c| (violated(&numbered(c.length()), TEMPORAL, true, false), Some(1))),
    ("mismatch", Form::Mutant, "no-marker", "{violation} (exit 1)", "",
     |c| (violated(&numbered(c.length()), INVARIANT, false, false), Some(1))),
    ("mismatch", Form::Loose, "survives", "{violation} (exit 0)", "", |c| (done(c.whole()), None)),
    ("mismatch", Form::Loose, "other-terminal", "{violation} (exit 1)", "",
     |c| (violated(&numbered(c.length()), TEMPORAL, true, false), Some(1))),
    ("mismatch", Form::Loose, "no-marker", "{violation} (exit 1)", "",
     |c| (violated(&numbered(c.length()), INVARIANT, false, false), Some(1))),
    ("mismatch", Form::Traced, "survives", "{violation} (exit 0)", "", |c| (done(c.whole()), None)),
    ("mismatch", Form::Reach, "exit-0", "{violation} (exit 0)", "", |_| (found(3), Some(0))),
    ("mismatch", Form::Reach, "second-terminal", "{violation} (exit 1)", "",
     |_| (violated(&numbered(3), INVARIANT, true, true), Some(1))),
    ("missing witness", Form::Reach, "unreached", "{violation} (exit 0)", "", |_| (done(4), None)),
    ("missing witness", Form::Reached, "unreached", "{violation} (exit 0)", "", |c| (done(c.whole()), None)),
    ("incomplete end", Form::Typecheck, "exit-124", "incomplete command exit 124", "", |_| (String::new(), Some(124))),
    ("incomplete end", Form::Safety, "exit-124", "incomplete command exit 124", "", |_| (done(4), Some(124))),
    ("incomplete end", Form::Safety, "exit-130", "incomplete command exit 130", "", |_| (done(4), Some(130))),
    ("incomplete end", Form::Safety, "exit-137", "incomplete command exit 137", "", |_| (done(4), Some(137))),
    ("incomplete end", Form::Safety, "exit-143", "incomplete command exit 143", "", |_| (done(4), Some(143))),
    ("incomplete end", Form::Safety, "killed", "incomplete command exit -9", "kill", |_| (String::new(), None)),
    ("incomplete end", Form::Safety, "terminated", "incomplete command exit -15", "term", |_| (String::new(), None)),
    ("incomplete end", Form::Mutant, "exit-137", "incomplete command exit 137", "", |c| (found(c.length()), Some(137))),
    ("incomplete end", Form::Loose, "exit-137", "incomplete command exit 137", "", |c| (found(c.length()), Some(137))),
    ("incomplete end", Form::Traced, "exit-137", "incomplete command exit 137", "", |c| (found(c.length()), Some(137))),
    ("stopped runner", Form::Safety, "runner-term", "the runner stopped on a signal (exit 143)", "signal-TERM",
     |_| (String::new(), None)),
    ("no explored state", Form::Safety, "unreported-states", "TLC reports no explored state", "",
     |_| (Search { states: false, ..Search::of(4) }.text(), None)),
    ("no explored state", Form::Safety, "zero-states", "TLC reports no explored state", "",
     |_| (Search { distinct: 0, ..Search::of(4) }.text(), None)),
    ("states left", Form::Safety, "queue", "the search stopped with 3 states left on its queue", "",
     |_| (Search { left: 3, ..Search::of(4) }.text(), None)),
    ("recipe end", Form::Run, "short", "recipe stopped before its final action", "", |c| (done(c.recipe), None)),
    ("initial state", Form::Reach, "initial", "the violation holds in the initial state", "",
     |_| (violated(&["1"], INVARIANT, true, false), Some(1))),
    ("initial state", Form::Traced, "initial", "the violation holds in the initial state", "",
     |_| (violated(&["1"], INVARIANT, true, false), Some(1))),
    ("state order", Form::Reach, "order", "{holds} 2 states labelled ['1', '3'], not states 1 to N in order", "",
     |_| (violated(&["1", "3"], INVARIANT, true, false), Some(1))),
    ("trace length", Form::Mutant, "late",
     "{holds} {late} states, not states 1 to {last} in order, which end at its recipe's last action", "",
     |c| (found(c.late()), Some(1))),
    ("trace length", Form::Mutant, "early",
     "{holds} {early} states, not states 1 to {last} in order, which end at its recipe's last action", "",
     |c| (found(c.length() - 1), Some(1))),
    ("trace length", Form::Traced, "late", "{holds} {late} states, not states 1 to {last} in order", "",
     |c| (found(c.late()), Some(1))),
    ("trace length", Form::Traced, "early", "{holds} {early} states, not states 1 to {last} in order", "",
     |c| (found(c.length() - 1), Some(1))),
];

/// One probe of a family: its rule, its case, its label, the refusal's sentence, and the selector,
/// report and status of its stand-in.
pub(super) struct Probe<'a> {
    pub(super) rule: &'static str,
    pub(super) case: &'a str,
    pub(super) label: String,
    pub(super) sentence: String,
    /// `native` is `sentence` without [`RECIPE_END`] when the probe's words end with it and the
    /// case's [`Shape`] is `witnessed`. Otherwise `native` equals `sentence`.
    pub(super) native: String,
    pub(super) selector: &'static str,
    pub(super) report: String,
    pub(super) status: Option<i32>,
}

/// The declared cases of a family in their order, each with its [`Form`].
pub(super) struct Declared {
    cases: Vec<(Form, Shape)>,
}

impl Declared {
    pub(super) fn names(&self) -> impl DoubleEndedIterator<Item = &str> {
        self.cases.iter().map(|(_, shape)| shape.name.as_str())
    }

    /// The report and the status with which each case reaches its declared outcome, in the cases'
    /// order.
    pub(super) fn passing(&self) -> Vec<(&str, String, Option<i32>)> {
        let made = |(form, shape): &(Form, Shape)| match form {
            Form::Typecheck => (String::new(), None),
            Form::Safety | Form::Run | Form::Held => (done(shape.whole()), None),
            Form::Reach | Form::Reached | Form::Mutant | Form::Loose | Form::Traced => {
                (found(shape.length()), Some(1))
            }
        };
        self.cases
            .iter()
            .map(|case| {
                let (report, status) = made(case);
                (case.1.name.as_str(), report, status)
            })
            .collect()
    }

    fn first(&self, form: Form) -> Option<&Shape> {
        let found = self.cases.iter().find(|(declared, _)| *declared == form);
        found.map(|(_, shape)| shape)
    }

    /// `probes` gives each probe of [`PROBES`] whose form the family declares. The probe `early`
    /// runs on a length of three states or more, where one state fewer is still a trace past the
    /// initial state.
    pub(super) fn probes(&self) -> Vec<Probe<'_>> {
        let mut probes = Vec::new();
        for (rule, form, suffix, words, selector, made) in PROBES {
            let Some(shape) = self.first(form) else {
                continue;
            };
            if suffix == "early" && shape.length() < 3 {
                continue;
            }
            let words = words
                .replace("{ok}", OK)
                .replace("{violation}", VIOLATION)
                .replace("{holds}", LENGTH)
                .replace("{last}", &shape.length().to_string())
                .replace("{late}", &shape.late().to_string())
                .replace("{early}", &(shape.length() - 1).to_string());
            let (report, status) = made(shape);
            let sentence = format!("{}: {words}", shape.name);
            let native = match words.strip_suffix(RECIPE_END) {
                Some(counted) if shape.witnessed => format!("{}: {counted}", shape.name),
                _ => sentence.clone(),
            };
            probes.push(Probe {
                rule,
                case: &shape.name,
                label: format!("{}/{suffix}", shape.name),
                sentence,
                native,
                selector,
                report,
                status,
            });
        }
        probes
    }
}

/// `texts` passes an array whose every item is a text, or an array of `width` texts where `width`
/// is above one, and returns the count of items.
fn texts(case: &Object, key: &str, width: usize) -> Result<usize, String> {
    let items = array(case, key)?;
    for item in items {
        let fits = match item {
            Value::String(_) => width == 1,
            Value::Array(parts) => {
                width > 1 && parts.len() == width && parts.iter().all(|part| string(part).is_ok())
            }
            _ => false,
        };
        if !fits {
            return Err(format!("{key}: {item:?} is no item of the member"));
        }
    }
    Ok(items.len())
}

/// `declared` reads the cases of the family `name` from its declared recording `document`.
///
/// # Errors
///
/// `declared` refuses a case of another command than `typecheck` and `tlc` or another outcome than
/// `ok` and `violation`, a case that declares a member the reports leave out (a temporal property,
/// a step, a depth, a lower bound of the trace, a deadline or a lasso), a trace length outside 2 to
/// 65,535, and a family with no typecheck, no reach case, or another first case of the form
/// [`Form::Safety`] than `<name>-safety`.
pub(super) fn declared(name: &str, document: &str) -> Result<(Value, Declared), String> {
    let document = json::parse_unique(document).map_err(|error| error.to_string())?;
    let mut cases = Vec::new();
    for case in array(object(&document)?, "cases")? {
        let case = object(case)?;
        let case_name = text(case, "name")?;
        let read = || -> Result<(Form, Shape), String> {
            for key in ["temporal", "step", "depth", "after", "deadline"] {
                if member(case, key)? != &Value::Null {
                    return Err(format!("the case declares {key}"));
                }
            }
            if member(case, "lasso")? != &Value::Bool(false) {
                return Err("the case declares lasso".into());
            }
            let recipe = texts(case, "recipe", 1)?;
            let witnessed = match (member(case, "invariant")?, member(case, "extra")?) {
                (invariant @ Value::String(_), extra @ Value::String(_)) if recipe > 0 => {
                    let opening =
                        format!("  val {} = not(turn == {recipe} and (", string(invariant)?);
                    string(extra)?
                        .lines()
                        .any(|line| line.starts_with(&opening))
                }
                _ => false,
            };
            let mutated = texts(case, "mutations", 2)? > 0;
            let trace = match member(case, "trace")? {
                Value::Null => None,
                Value::Integer(length) => match length.to_string().parse::<u16>() {
                    Ok(length) if length >= 2 => Some(length),
                    _ => return Err(format!("{length} is no trace length")),
                },
                other => return Err(format!("{other:?} is no trace length")),
            };
            let violation = match text(case, "expected")? {
                "ok" => false,
                "violation" => true,
                other => return Err(format!("{other:?} is no outcome")),
            };
            let form = match (text(case, "command")?, violation, recipe > 0, mutated) {
                ("typecheck", false, false, false) if trace.is_none() => Form::Typecheck,
                ("tlc", true, ..) if trace.is_some() => Form::Traced,
                ("tlc", false, ..) if trace.is_some() => {
                    return Err("a completed search declares a trace length".into());
                }
                ("tlc", true, true, true) => Form::Mutant,
                ("tlc", true, false, true) => Form::Loose,
                ("tlc", false, _, true) => Form::Held,
                ("tlc", true, true, false) => Form::Reached,
                ("tlc", true, false, false) => Form::Reach,
                ("tlc", false, true, false) => Form::Run,
                ("tlc", false, false, false) => Form::Safety,
                (command, ..) => return Err(format!("{command:?} is no command of the replay")),
            };
            let name = case_name.to_owned();
            Ok((
                form,
                Shape {
                    name,
                    recipe,
                    trace,
                    witnessed,
                },
            ))
        };
        cases.push(read().map_err(|error| format!("{case_name}: {error}"))?);
    }
    let declared = Declared { cases };
    for form in [Form::Typecheck, Form::Safety, Form::Reach] {
        if declared.first(form).is_none() {
            return Err(format!("{name}: no case has the form {form:?}"));
        }
    }
    let safety = declared
        .first(Form::Safety)
        .map(|shape| shape.name.as_str());
    if safety != Some(format!("{name}-safety").as_str()) {
        return Err(format!(
            "{name}: the first case of the form Safety is not {name}-safety"
        ));
    }
    Ok((document, declared))
}
