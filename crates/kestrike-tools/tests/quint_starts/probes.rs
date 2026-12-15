//! These probes describe the rejection cases in each family's recorded runs. Each probe names the
//! rule that refuses, the case's form, label suffix, expected rejection message, and stimulus: the
//! Quint stand-in's report, exit status, and `PROBE` word. [`Report::text`] reproduces the recorder's
//! report format, so [`super::corpus::checked`] can match each row to the stimulus expected at that
//! row's position.

use super::corpus::Stated;

pub(super) const OK: &str = "expected a completed check without violation";
pub(super) const VIOLATION: &str = "expected 'Error: Invariant q_inv is violated.'";
const INVARIANT: &str = "Error: Invariant q_inv is violated.";
const TEMPORAL: &str = "Error: Temporal property q_temporalProps was violated.";
const COMPLETED: &str = "Model checking completed. No error has been found.";

/// The case of a family that a probe runs on: the first declared case of each form.
#[derive(Clone, Copy)]
pub(super) enum Kind {
    Typecheck,
    Safety,
    /// A violation expected with no recipe.
    Reach,
    /// A completed search expected under a recipe.
    Run,
    /// A violation expected under a recipe with no mutation.
    Reached,
    /// A mutant whose violation ends at the last action of a recipe of two or more actions.
    Mutant,
}

/// `Fixed` supplies a literal depth or state count; the other variants derive it from the probe's
/// case.
#[derive(Clone, Copy)]
pub(super) enum Length {
    Fixed(usize),
    /// The states a violation of the case holds: [`Stated::last`].
    Last,
    /// One state more than [`Length::Last`].
    Late,
    /// One state fewer than [`Length::Last`].
    Early,
    /// The count of the recipe's actions.
    Short,
    /// The count of the recipe's actions plus one.
    End,
}

impl Length {
    fn of(self, case: &Stated) -> usize {
        match self {
            Length::Fixed(count) => count,
            Length::Last => case.last(),
            Length::Late => case.last() + 1,
            Length::Early => case.last() - 1,
            Length::Short => case.steps,
            Length::End => case.steps + 1,
        }
    }
}

/// `Whole` preserves the completed search report; each other variant changes one part.
#[derive(Clone, Copy)]
pub(super) enum Search {
    Whole,
    NoMarker,
    /// A second terminal line, `Error: Deadlock reached.`.
    Deadlock,
    /// The report omits the state-count line.
    Unreported,
    ZeroStates,
    /// Three states left on the queue.
    Queue,
}

/// `Whole` preserves the violation report; each other variant changes one part.
#[derive(Clone, Copy)]
pub(super) enum Violation {
    Whole,
    /// The temporal property's terminal line in place of the invariant's.
    Temporal,
    NoMarker,
}

/// The report the Quint stand-in writes for a probe.
#[derive(Clone, Copy)]
pub(super) enum Report {
    Empty,
    /// One line that holds the word `error`.
    ErrorWord,
    Searched(Length, Search),
    /// A violation whose trace holds states 1 to the length.
    Violated(Length, Violation),
    /// A violation whose trace holds states of these labels.
    Labelled(&'static [&'static str]),
}
fn numbered(count: usize) -> Vec<String> {
    (1..=count).map(|state| state.to_string()).collect()
}

fn joined(lines: &[String]) -> String {
    format!("{}\n", lines.join("\n"))
}

fn searched(depth: usize, part: Search) -> String {
    let mut lines = Vec::new();
    if !matches!(part, Search::NoMarker) {
        lines.push("[ok] No violation found (12ms at 1 traces/second).".to_owned());
    }
    lines.push(COMPLETED.to_owned());
    if matches!(part, Search::Deadlock) {
        lines.push("Error: Deadlock reached.".to_owned());
    }
    if !matches!(part, Search::Unreported) {
        let (distinct, left) = match part {
            Search::ZeroStates => (0, 0),
            Search::Queue => (7, 3),
            _ => (7, 0),
        };
        lines.push(format!(
            "12 states generated, {distinct} distinct states found, {left} states left on queue."
        ));
    }
    lines.push(format!(
        "The depth of the complete state graph search is {depth}."
    ));
    joined(&lines)
}

fn violated<S: AsRef<str>>(labels: &[S], part: Violation) -> String {
    let mut lines = Vec::new();
    if !matches!(part, Violation::NoMarker) {
        lines.push("[violation] Found an issue (12ms at 1 traces/second).".to_owned());
    }
    let terminal = match part {
        Violation::Temporal => TEMPORAL,
        _ => INVARIANT,
    };
    lines.push(terminal.to_owned());
    lines.push("Error: The behavior up to this point is:".to_owned());
    for (at, label) in labels.iter().enumerate() {
        let action = if at == 0 { "Initial predicate" } else { "step" };
        lines.push(format!("State {}: <{action}>", label.as_ref()));
        lines.push(format!("/\\ turn = {at}"));
        lines.push(String::new());
    }
    lines.push("12 states generated, 7 distinct states found, 3 states left on queue.".to_owned());
    joined(&lines)
}

impl Report {
    /// The report's text for `case`.
    pub(super) fn text(self, case: &Stated) -> String {
        match self {
            Report::Empty => String::new(),
            Report::ErrorWord => "model.qnt:3:1 - error: [QNT000] a name is undefined\n".to_owned(),
            Report::Searched(depth, part) => searched(depth.of(case), part),
            Report::Violated(states, part) => violated(&numbered(states.of(case)), part),
            Report::Labelled(labels) => violated(labels, Violation::Whole),
        }
    }
}

/// The report and the exit status with which `case` reaches its declared outcome.
pub(super) fn passing(case: &Stated) -> (String, Option<u8>) {
    if case.typecheck {
        return (String::new(), None);
    }
    if case.violation {
        return (
            Report::Violated(Length::Last, Violation::Whole).text(case),
            Some(1),
        );
    }
    let depth = if case.steps > 0 {
        Length::End
    } else {
        Length::Fixed(4)
    };
    (Report::Searched(depth, Search::Whole).text(case), None)
}

/// `worded` writes a probe's words for `case`: `{ok}` is [`OK`], `{violation}` is [`VIOLATION`],
/// `{last}` is [`Stated::last`], `{late}` one more, `{early}` one fewer, and `{end}` the recipe's
/// action count plus one.
pub(super) fn worded(words: &str, case: &Stated) -> String {
    let last = case.last();
    words
        .replace("{ok}", OK)
        .replace("{violation}", VIOLATION)
        .replace("{last}", &last.to_string())
        .replace("{late}", &(last + 1).to_string())
        .replace("{early}", &(last - 1).to_string())
        .replace("{end}", &(case.steps + 1).to_string())
}

pub(super) struct Probe {
    pub(super) rule: &'static str,
    pub(super) suffix: &'static str,
    /// The refusal's words behind `<case>: `, which [`worded`] completes.
    pub(super) words: &'static str,
    pub(super) report: Report,
    /// The exit status the stand-in ends with, `None` being 0.
    pub(super) exit: Option<u8>,
    /// The stand-in's `PROBE` word: `kill` and `term` signal the stand-in, `signal-TERM` the runner.
    pub(super) word: &'static str,
}

const fn probe(
    rule: &'static str,
    suffix: &'static str,
    words: &'static str,
    report: Report,
    exit: Option<u8>,
    word: &'static str,
) -> Probe {
    Probe {
        rule,
        suffix,
        words,
        report,
        exit,
        word,
    }
}

const SEARCHED: Report = Report::Searched(Length::Fixed(4), Search::Whole);
const FOUND: Report = Report::Violated(Length::Last, Violation::Whole);

macro_rules! searched {
    ($part:ident) => {
        Report::Searched(Length::Fixed(4), Search::$part)
    };
}

/// Each refusing row of a family, in the document's order, with the form of its case.
#[rustfmt::skip]
pub(super) const PROBES: [(Kind, Probe); 31] = [
    (Kind::Typecheck, probe("failed run", "exit-1", "the model does not typecheck", Report::Empty, Some(1), "")),
    (Kind::Safety, probe("failed run", "exit-1", "{ok} (exit 1)", SEARCHED, Some(1), "")),
    (Kind::Mutant, probe("failed run", "exit-2", "{violation} (exit 2)", Report::Empty, Some(2), "")),
    (Kind::Typecheck, probe("mismatch", "error-word", "the model does not typecheck", Report::ErrorWord, None, "")),
    (Kind::Safety, probe("mismatch", "violated", "{ok} (exit 1)",
        Report::Violated(Length::Fixed(3), Violation::Whole), Some(1), "")),
    (Kind::Safety, probe("mismatch", "no-marker", "{ok} (exit 0)", searched!(NoMarker), None, "")),
    (Kind::Safety, probe("mismatch", "second-terminal", "{ok} (exit 0)", searched!(Deadlock), None, "")),
    (Kind::Run, probe("mismatch", "violated", "{ok} (exit 1)", FOUND, Some(1), "")),
    (Kind::Mutant, probe("mismatch", "survives", "{violation} (exit 0)",
        Report::Searched(Length::Last, Search::Whole), None, "")),
    (Kind::Mutant, probe("mismatch", "other-terminal", "{violation} (exit 1)",
        Report::Violated(Length::Last, Violation::Temporal), Some(1), "")),
    (Kind::Mutant, probe("mismatch", "no-marker", "{violation} (exit 1)",
        Report::Violated(Length::Last, Violation::NoMarker), Some(1), "")),
    (Kind::Mutant, probe("mismatch", "exit-0", "{violation} (exit 0)", FOUND, None, "")),
    (Kind::Reach, probe("missing witness", "unreached", "{violation} (exit 0)", SEARCHED, None, "")),
    (Kind::Reached, probe("missing witness", "unreached", "{violation} (exit 0)",
        Report::Searched(Length::Last, Search::Whole), None, "")),
    (Kind::Typecheck, probe("incomplete end", "exit-124", "incomplete command exit 124", Report::Empty, Some(124), "")),
    (Kind::Safety, probe("incomplete end", "exit-124", "incomplete command exit 124", SEARCHED, Some(124), "")),
    (Kind::Safety, probe("incomplete end", "exit-130", "incomplete command exit 130", SEARCHED, Some(130), "")),
    (Kind::Safety, probe("incomplete end", "exit-137", "incomplete command exit 137", SEARCHED, Some(137), "")),
    (Kind::Safety, probe("incomplete end", "exit-143", "incomplete command exit 143", SEARCHED, Some(143), "")),
    (Kind::Safety, probe("incomplete end", "killed", "incomplete command exit -9", Report::Empty, None, "kill")),
    (Kind::Safety, probe("incomplete end", "terminated", "incomplete command exit -15", Report::Empty, None, "term")),
    (Kind::Mutant, probe("incomplete end", "exit-137", "incomplete command exit 137", FOUND, Some(137), "")),
    (Kind::Safety, probe("stopped runner", "runner-term", "the runner stopped on a signal (exit 143)",
        Report::Empty, None, "signal-TERM")),
    (Kind::Safety, probe("no explored state", "unreported-states", "TLC reports no explored state",
        searched!(Unreported), None, "")),
    (Kind::Safety, probe("no explored state", "zero-states", "TLC reports no explored state",
        searched!(ZeroStates), None, "")),
    (Kind::Safety, probe("states left", "queue", "the search stopped with 3 states left on its queue",
        searched!(Queue), None, "")),
    (Kind::Run, probe("recipe end", "short", "recipe stopped before its final action",
        Report::Searched(Length::Short, Search::Whole), None, "")),
    (Kind::Reach, probe("initial state", "initial", "the violation holds in the initial state",
        Report::Labelled(&["1"]), Some(1), "")),
    (Kind::Reach, probe("state order", "order",
        "the violation's trace holds 2 states labelled ['1', '3'], not states 1 to N in order",
        Report::Labelled(&["1", "3"]), Some(1), "")),
    (Kind::Mutant, probe("trace length", "late",
        concat!("the violation's trace holds {late} states, not states 1 to {last} in order",
            ", which end at its recipe's last action"),
        Report::Violated(Length::Late, Violation::Whole), Some(1), "")),
    (Kind::Mutant, probe("trace length", "early",
        concat!("the violation's trace holds {early} states, not states 1 to {last} in order",
            ", which end at its recipe's last action"),
        Report::Violated(Length::Early, Violation::Whole), Some(1), "")),
];

/// The further refusing rows of a family whose mutants declare the length of an earlier trace, on
/// the first such mutant.
#[rustfmt::skip]
pub(super) const TRACED: [Probe; 3] = [
    probe("trace length", "late", "the violation's trace holds {late} states, not states 1 to {last} in order",
        Report::Violated(Length::Late, Violation::Whole), Some(1), ""),
    probe("trace length", "early", "the violation's trace holds {early} states, not states 1 to {last} in order",
        Report::Violated(Length::Early, Violation::Whole), Some(1), ""),
    probe("trace length", "recipe-end", "the violation's trace holds {end} states, not states 1 to {last} in order",
        Report::Violated(Length::End, Violation::Whole), Some(1), ""),
];
