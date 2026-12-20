use super::super::extent::tests::source;
use super::super::{DISPATCH, Expected, Refused, SessionModel, judge};
use super::*;
use crate::json::{Object, Value};
use crate::tools::starting_fixtures;

fn model() -> String {
    std::fs::read_to_string(source().join("starting.qnt")).unwrap()
}

fn listed() -> Vec<Case> {
    let any = forms::safety(FAMILY_NAME).unwrap();
    DISPATCH.family_cases(&any, None).unwrap()
}

#[test]
fn the_witness_table_is_the_models_declarations_in_file_order() {
    assert_eq!(forms::witnesses(&model()).collect::<Vec<_>>(), WITNESSES);
}

#[test]
fn the_family_lists_its_cases_with_no_model_text_and_the_named_mutant_ends_in_its_violation() {
    let cases = listed();
    assert_eq!(
        cases.len(),
        2 + WITNESSES.len() + 2 * RUNS.len() + MUTANTS.len()
    );
    let named = |name: &str| {
        let case = cases.iter().find(|case| case.fields().name == name);
        let fields = case.unwrap_or_else(|| panic!("no case {name}")).fields();
        (fields.expected, fields.invariant.clone())
    };
    assert_eq!(
        named("starting-mutant-hand-over-after-start"),
        (
            Expected::Violation,
            Some("finalNeverReplacesSuccessor".into())
        )
    );
    assert_eq!(
        named("starting-reach-witnessRestartBehindKill"),
        (Expected::Violation, Some("unreached".into()))
    );
    assert_eq!(
        named("starting-safety"),
        (Expected::Ok, Some("safety".into()))
    );
}

#[test]
fn each_mutant_replaces_one_place_of_the_model_and_is_judged_by_a_conjunct_of_safety() {
    let model = model();
    let safety = model
        .lines()
        .find(|line| line.starts_with("  val safety = "));
    let conjuncts: Vec<&str> = safety.unwrap()["  val safety = ".len()..]
        .split(" and ")
        .collect();
    let mut judged = Vec::new();
    for case in listed()
        .iter()
        .filter(|case| !case.fields().mutations.is_empty())
    {
        let fields = case.fields();
        let mutated = forms::mutate(case, model.clone()).unwrap();
        assert_ne!(mutated, model, "{}", fields.name);
        let texts = (FAMILY.inputs)(case, &source()).unwrap();
        assert_eq!(
            texts[0],
            ("starting.qnt".to_owned(), mutated),
            "{}",
            fields.name
        );
        let bound = format!("import starting(BOUND = {}).*", fields.recipe.len());
        assert!(
            texts[1].1.contains(&bound),
            "{}: {}",
            fields.name,
            texts[1].1
        );
        judged.push(fields.invariant.clone().unwrap());
    }
    judged.sort_unstable();
    judged.dedup();
    let mut conjuncts: Vec<String> = conjuncts.into_iter().map(str::to_owned).collect();
    conjuncts.sort_unstable();
    assert_eq!(judged, conjuncts);
}

#[test]
fn the_checked_runs_are_the_writer_s_first_recipes_under_their_names() {
    let cases = listed();
    for (at, name) in [
        "kill-restart",
        "hand-over-then-start",
        "abandoned-hand-over",
    ]
    .into_iter()
    .enumerate()
    {
        let (row, recipe) = starting_fixtures::RECIPES[at];
        assert_eq!(row.replace('_', "-"), name);
        for case in [
            format!("starting-run-{name}"),
            format!("starting-run-{name}-reached"),
        ] {
            let run = cases.iter().find(|listed| listed.fields().name == case);
            assert_eq!(run.unwrap().fields().recipe, recipe, "{case}");
        }
    }
    assert_eq!(BOUND, starting_fixtures::STEPS.to_string());
}

const SUMMARY: &str = "9 states generated, 7 distinct states found, 0 states left on queue.\n";
const END: &str = "Model checking completed. No error has been found.\n[ok] No violation found\n";

fn depth_line(depth: &str) -> String {
    format!("The depth of the complete state graph search is {depth}.\n")
}

/// `searched` returns the log of a completed search of depth `depth` that found no violation.
fn searched(depth: usize) -> String {
    format!("{SUMMARY}{}{END}", depth_line(&depth.to_string()))
}

/// `traced` returns the log of a violation whose trace holds `states` states, each a header of the form
/// `State <number>: ` with no body.
fn traced(states: usize) -> String {
    let states: String = (1..=states)
        .map(|at| format!("State {at}: made\n"))
        .collect();
    format!(
        "17 states generated, 7 distinct states found, 0 states left on queue.\nThe depth of the complete \
         state graph search is 5.\nError: Invariant q_inv is violated.\n[violation] Found an issue\n{states}"
    )
}

fn case_named<'c>(cases: &'c [Case], name: &str) -> &'c Case {
    let case = cases.iter().find(|case| case.fields().name == name);
    case.unwrap_or_else(|| panic!("no case {name}"))
}

fn judged(case: &Case, log: &str, status: u64) -> Result<Object, Refused> {
    let status = Value::Integer(Integer::from(status));
    judge(&DISPATCH, case, log, &status, &SessionModel::no_session())
}

fn sentence(refused: Result<Object, Refused>) -> String {
    match refused {
        Err(Refused::Mismatch(sentence)) => sentence,
        other => panic!("a mismatch: {other:?}"),
    }
}

/// The judge credits a completed safety search at the depth of `BOUND` steps and a witness trace of two
/// states to `BOUND + 1`, and refuses a completed search of another depth and a trace of more states, each
/// with the counts and the end lines of a run it would credit. The depth is the one the line directly behind
/// the last state-count summary states whole: the bound's depth behind an earlier summary, in a later line
/// that quotes the sentence, and ahead of a fraction is no depth of the search. A trace's states are its
/// headers of the form `State <label>: `: a trace one state past the bound whose last header holds a tab
/// behind its colon, or ends at the colon, is refused by that header and not counted as one state shorter.
#[test]
fn the_judge_refuses_a_safety_search_off_the_bound_s_depth_and_a_witness_trace_off_the_bound() {
    let cases = listed();
    let safety = case_named(&cases, "starting-safety");
    let deep: usize = BOUND.parse().unwrap();
    assert!(judged(safety, &searched(deep + 1), 0).is_ok());
    assert_eq!(
        sentence(judged(safety, &searched(5), 0)),
        "starting-safety: the search reached depth 5, not 17"
    );
    let bound = (deep + 1).to_string();
    for (log, shown) in [
        (
            format!("{SUMMARY}{}{SUMMARY}{END}", depth_line(&bound)),
            "None",
        ),
        (
            format!(
                "{SUMMARY}{}note: {}{END}",
                depth_line("5"),
                depth_line(&bound)
            ),
            "5",
        ),
        (
            format!("{SUMMARY}{}{END}", depth_line(&format!("{bound}.5"))),
            "None",
        ),
    ] {
        assert_eq!(
            sentence(judged(safety, &log, 0)),
            format!("starting-safety: the search reached depth {shown}, not 17"),
            "{log}"
        );
    }
    for witness in WITNESSES {
        let reach = case_named(&cases, &format!("starting-reach-{witness}"));
        for states in [2, deep + 1] {
            assert!(judged(reach, &traced(states), 1).is_ok(), "{witness}");
        }
        let past = sentence(judged(reach, &traced(deep + 2), 1));
        assert!(past.ends_with(" with 1 < N <= 17"), "{past}");
        for (last, shown) in [
            ("State 18:\tmade\n", r"'State 18:\t'"),
            ("State 18:\n", "'State 18:'"),
        ] {
            let log = format!("{}{last}", traced(deep + 1));
            assert_eq!(
                sentence(judged(reach, &log, 1)),
                format!(
                    "starting-reach-{witness}: the violation's trace holds the state header {shown}, not \
                     one of the form 'State <label>: '"
                )
            );
        }
    }
}

const QUOTED: &str =
    "note: 1552604 states generated, 392012 distinct states found, 0 states left on queue.\n";

/// A search's counts are those of the last whole line that is a state-count summary. A line that quotes a
/// summary behind other words is none: with the bound's depth sentence behind it, the search ahead of it
/// keeps its own depth of 5 and is refused.
#[test]
fn a_quoted_summary_with_the_bound_s_depth_behind_a_search_of_another_depth_is_refused() {
    let cases = listed();
    let safety = case_named(&cases, "starting-safety");
    let log = format!("{}{QUOTED}{}", searched(5), depth_line("17"));
    let refused = "starting-safety: the search reached depth 5, not 17";
    assert_eq!(
        judged(safety, &log, 0),
        Err(Refused::Mismatch(refused.into()))
    );
}

/// A search of the bound's depth keeps its counts and its depth where a line behind it quotes a summary of
/// other counts: the quoting line is no summary, so the judge reads the search's own and the depth behind it.
#[test]
fn a_search_of_the_bound_s_depth_keeps_its_counts_and_depth_behind_a_quoted_summary() {
    let cases = listed();
    let safety = case_named(&cases, "starting-safety");
    let own = judged(safety, &searched(17), 0);
    assert!(own.is_ok(), "{own:?}");
    assert_eq!(judged(safety, &format!("{}{QUOTED}", searched(17)), 0), own);
}

/// The last line that opens as a state-count summary, with a first word and ` states generated` behind any
/// spaces or tabs, is the search's summary whether or not it reads. Where a count of it is no number, the
/// line is cut short or it is indented, the judge refuses the log and reads no earlier summary in its place,
/// the whole one of a search of the bound's depth included, whichever depth the line behind the damaged
/// summary states. Such a line ahead of the last summary is not the search's, and the log passes.
#[test]
fn a_final_summary_with_an_unreadable_count_refuses_the_log_as_does_a_cut_or_an_indented_one() {
    let cases = listed();
    let safety = case_named(&cases, "starting-safety");
    let lines = [
        (
            "9 states generated, x distinct states found, 0 states left on queue.",
            "5",
        ),
        (
            "9,000 states generated, 7 distinct states found, 0 states left on queue.",
            "17",
        ),
        ("9 states generated, 7 distinct sta", "17"),
        (
            "  9 states generated, 7 distinct states found, 0 states left on queue.",
            "17",
        ),
    ];
    let last = |(line, depth)| format!("{}{line}\n{}", searched(17), depth_line(depth));
    let refused = |(line, _)| {
        Err(Refused::Mismatch(format!(
            "starting-safety: the log's last state-count summary is '{line}', not one of the form '<count> \
             states generated, <count> distinct states found, <count> states left on queue'"
        )))
    };
    assert_eq!(
        lines.map(|damaged| judged(safety, &last(damaged), 0)),
        lines.map(refused)
    );
    let own = judged(safety, &searched(17), 0);
    assert!(own.is_ok(), "{own:?}");
    for (line, _) in lines {
        let first = format!("{line}\n{}", searched(17));
        assert_eq!(judged(safety, &first, 0), own, "{line}");
    }
}

/// A trace's states are its headers of the form `State <label>: ` at a line's start. A trace one state past
/// the bound is refused where its last header is indented, holds no label or has lost its colon: the judge
/// refuses that header, and does not fold the state's body into the state ahead of it and count 17 states.
/// The same 17 states with that body and no such header pass, and the body's lines `State = 18` and
/// `State :> value` open as no header. A header of the canonical form whose label is no number is not
/// refused as a header: the order of the trace's labels refuses it.
#[test]
fn an_indented_an_unlabelled_and_a_colonless_last_header_each_refuse_a_trace_past_the_bound() {
    let cases = listed();
    let deep: usize = BOUND.parse().unwrap();
    let body = "/\\ now = 17\nState = 18\nState :> value\n";
    let headers = [
        (" State 18: made\n", "' State 18: '"),
        ("State : made\n", "'State : '"),
        ("State 18 made\n", "'State 18 '"),
    ];
    for witness in WITNESSES {
        let reach = case_named(&cases, &format!("starting-reach-{witness}"));
        let ended = |header: &str| {
            let log = format!("{}{header}{body}", traced(deep + 1));
            judged(reach, &log, 1)
        };
        assert!(ended("").is_ok(), "{witness}");
        let refused = |(_, shown)| {
            Err(Refused::Mismatch(format!(
                "starting-reach-{witness}: the violation's trace holds the state header {shown}, not one \
                 of the form 'State <label>: '"
            )))
        };
        assert_eq!(
            headers.map(|(header, _)| ended(header)),
            headers.map(refused),
            "{witness}"
        );
        let labelled = sentence(ended("State last: made\n"));
        assert!(labelled.contains(" states labelled ["), "{labelled}");
    }
}

/// `judge` reads a carriage return with a line feed behind it, and a carriage return alone, as a line
/// feed. A search of the bound's depth and a witness trace of 17 states each give the facts of their
/// line-feed form under either line end, the search its counts and its depth of 17 among them.
#[test]
fn a_log_with_cr_lf_or_cr_line_ends_gives_the_facts_of_its_line_feed_form() {
    let cases = listed();
    let safety = case_named(&cases, "starting-safety");
    let reach = case_named(&cases, "starting-reach-witnessWake");
    let logs = [(safety, searched(17), 0), (reach, traced(17), 1)];
    let ended = |end: &str| {
        logs.each_ref()
            .map(|(case, log, status)| judged(case, &log.replace('\n', end), *status))
    };
    let fed = ended("\n");
    let depth = Value::Integer(Integer::from(17u64));
    let search = fed[0].as_ref().expect("the search passes");
    assert_eq!(search.get("depth"), Some(&depth));
    assert!(fed[1].is_ok(), "{:?}", fed[1]);
    assert_eq!([&ended("\r\n"), &ended("\r")], [&fed, &fed]);
}

/// The bounds follow the cases' names. A listing in another order gives each case the bound it has in the
/// family's own order: the safety case the depth of `BOUND` steps, each witness's reach case a trace past
/// its first state, and no other case either. A listing that lacks a reach case or holds the safety case
/// twice is refused.
#[test]
fn the_bounds_stand_on_the_safety_case_and_each_reach_case_by_name_in_any_order() {
    let listed = forms::checked(FAMILY_NAME, WITNESSES, &RUNS).unwrap();
    let own = bounded(listed.clone()).unwrap();
    for case in &own {
        let fields = case.fields();
        let safety = fields.name == "starting-safety";
        let reach = fields.name.starts_with("starting-reach-");
        let depth = fields.depth.as_ref().map(Depth::as_str);
        assert_eq!(depth, safety.then_some("17"), "{}", fields.name);
        let after = reach.then(|| Integer::from(1u64));
        assert_eq!(fields.after, after, "{}", fields.name);
    }
    let mut turned = listed.clone();
    turned.reverse();
    let mut turned = bounded(turned).unwrap();
    turned.reverse();
    assert_eq!(turned, own);
    let mut short = listed.clone();
    short.retain(|case| case.fields().name != "starting-reach-witnessWake");
    assert_eq!(
        bounded(short).unwrap_err().to_string(),
        "starting: 21 cases take a bound, not the safety case and the reach case of each of the 21 \
         witnesses"
    );
    let mut twice = listed.clone();
    twice.push(listed[1].clone());
    assert_eq!(
        bounded(twice).unwrap_err().to_string(),
        "starting-safety: the case is listed twice"
    );
}
