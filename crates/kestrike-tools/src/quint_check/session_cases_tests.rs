//! The family's reach cases against the least traces recorded from one-worker runs of the pinned checker,
//! and the refusals of a model whose witness declarations and the table's names differ.

use std::path::Path;

use super::cases;
use crate::json::{self, Integer, Value};
use crate::quint_check::case_tests::{count, object, text, violation};
use crate::quint_check::recorded_tests::least_traces;
use crate::quint_check::session::CONSTANTS;
use crate::quint_check::{Case, DISPATCH, Refused, SessionModel, judge};
use crate::red_green::tree::blob_id;

fn model() -> String {
    let quint = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
    crate::quint_check::sweep_tests::source_text(&quint, "session.qnt")
}

/// `model` with `line` as the last line of its module, ahead of the closing brace.
fn with_line(model: &str, line: &str) -> String {
    let end = model.rfind('}').expect("the module closes");
    format!("{}{line}\n{}", &model[..end], &model[end..])
}

fn reach<'c>(listed: &'c [Case], witness: &str) -> &'c Case {
    let name = format!("reach-{witness}");
    let named = |case: &&Case| case.fields().name == name;
    listed
        .iter()
        .find(named)
        .expect("the family lists the case")
}

/// The judgment of `witness`'s reach case on a violation's log of `states` states labelled 1 to `states`:
/// the trace it credits, or the sentence of its mismatch.
fn judged(listed: &[Case], witness: &str, states: usize) -> Result<usize, String> {
    traced(listed, witness, &violation(states))
}

fn traced(listed: &[Case], witness: &str, log: &str) -> Result<usize, String> {
    let case = reach(listed, witness);
    let status = Value::Integer(Integer::from(1u64));
    let session = SessionModel::no_session();
    match judge(&DISPATCH, case, log, &status, &session) {
        Ok(facts) => {
            let trace = count(facts.get("trace").unwrap()).unwrap();
            Ok(trace.to_string().parse().unwrap())
        }
        Err(Refused::Mismatch(sentence)) => Err(sentence),
        Err(other) => panic!("{witness}: {other:?}"),
    }
}

/// Rejects a record whose counts were taken on another model text or under other constants than the
/// checkout's: an edit of either owes the one-worker runs again, in the change that makes it.
#[test]
fn the_recorded_traces_are_those_of_the_checkout_s_model_and_constants() {
    let record = json::parse_unique(include_str!("session_least_recorded.json")).unwrap();
    let head = object(object(&record).get("recorded").unwrap());
    let owed = "derive each least trace again with `quint-check --workers 1 --case reach-<witness>` \
                and record the counts";
    let blobs = object(head.get("blobs").unwrap());
    assert_eq!(
        text(blobs.get("quint/session.qnt").unwrap()),
        blob_id::<sha1::Sha1>(model().as_bytes()),
        "quint/session.qnt changed: {owed}"
    );
    let constants = object(head.get("constants").unwrap());
    let constants: Vec<_> = constants
        .iter()
        .map(|(name, value)| (name.to_str().unwrap(), text(value)))
        .collect();
    assert_eq!(constants, CONSTANTS, "the constants changed: {owed}");
}

/// Rejects a reach case that declares no floor, which passes a log of two ordered states that reaches no
/// step of its witness, and a floor one state below the least trace, which passes a log one state short.
#[test]
fn a_reach_case_refuses_each_trace_shorter_than_its_witness_s_least_trace() {
    let listed = cases(Some(&model())).unwrap();
    let mut two_states = Vec::new();
    for (witness, least) in least_traces() {
        let after = reach(&listed, &witness).fields().after.clone();
        assert_eq!(after, Some(Integer::from(least - 1)), "{witness}");
        for states in 2..least {
            let labels: Vec<_> = (1..=states).map(|at| format!("'{at}'")).collect();
            let sentence = format!(
                "reach-{witness}: the violation's trace holds {states} states labelled [{}], not states 1 \
                 to N in order with {} < N <= {states}",
                labels.join(", "),
                least - 1
            );
            assert_eq!(judged(&listed, &witness, states), Err(sentence));
        }
        if least == 2 {
            two_states.push(witness);
        }
    }
    assert_eq!(two_states, ["witnessReboot", "witnessRekey"]);
}

/// Rejects a floor one state above the least trace, which refuses the checker's own shortest trace, and
/// an exact count, which refuses the longer trace that a search with more workers can report first.
#[test]
fn a_reach_case_passes_its_witness_s_least_trace_and_a_longer_one() {
    let listed = cases(Some(&model())).unwrap();
    let recorded = least_traces();
    assert_eq!(recorded.len(), 29);
    for (witness, least) in recorded {
        for states in [least, least + 1] {
            assert_eq!(judged(&listed, &witness, states), Ok(states), "{witness}");
        }
    }
}

/// Rejects a family that lists a reach case for a witness whose least trace no one derived: the case
/// would hold no floor.
#[test]
fn a_model_witness_with_no_least_trace_is_refused_by_name() {
    let model = with_line(&model(), "  val witnessUncounted = true");
    let refused = cases(Some(&model)).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "session.qnt: the reach witness witnessUncounted has no least trace"
    );
}

/// Rejects a family that lists a second reach case for a witness the model declares again: the runner
/// ends on two cases of one name, and a listing holds a row and a copy of the model for each.
#[test]
fn a_witness_declared_twice_is_refused_as_a_duplicate_case() {
    let model = with_line(&model(), "  val witnessRekey = last.act == \"rekey\"");
    let refused = cases(Some(&model)).unwrap_err();
    assert_eq!(refused.to_string(), "duplicate case reach-witnessRekey");
}

/// Rejects a table that keeps the count of a witness the model no longer declares. Each model declares
/// the witness's predicate under another name, so the text stays a module. The declaration is one line
/// of the model: the text without the lines that start with it is one line shorter and is refused by the
/// same sentence, which a model that spells the declaration only inside another line is not held to by
/// the replacement alone.
#[test]
fn a_least_trace_whose_witness_the_model_lacks_is_refused_by_name() {
    let model = model();
    for (witness, _) in least_traces() {
        let declaration = format!("  val {witness} = ");
        let sentence =
            format!("session.qnt: the least trace of {witness} names no witness of the model");
        let without = model.replacen(&declaration, &format!("  val un{witness} = "), 1);
        assert_ne!(without, model, "{witness}");
        let refused = cases(Some(&without)).unwrap_err();
        assert_eq!(refused.to_string(), sentence);
        let kept = |line: &&str| !line.starts_with(&declaration);
        let dropped: Vec<&str> = model.lines().filter(kept).collect();
        assert_eq!(dropped.len() + 1, model.lines().count(), "{witness}");
        let refused = cases(Some(&dropped.join("\n"))).unwrap_err();
        assert_eq!(refused.to_string(), sentence);
    }
}

#[test]
fn a_reach_case_holds_the_action_of_its_trace_s_last_event_to_its_witness_s() {
    let listed = cases(Some(&model())).unwrap();
    let record = json::parse_unique(include_str!("session_reach_recorded.json")).unwrap();
    let head = object(object(&record).get("recorded").unwrap());
    let blobs = object(head.get("blobs").unwrap());
    assert_eq!(
        text(blobs.get("quint/session.qnt").unwrap()),
        blob_id::<sha1::Sha1>(model().as_bytes()),
        "quint/session.qnt changed: record the two logs again"
    );
    let logs = object(object(&record).get("logs").unwrap());
    let log = |witness: &str| text(logs.get(witness).unwrap());
    let foreign = |witness: &str, shown: &str, action: &str| {
        Err(format!(
            "reach-{witness}: the event of the violation's last state names {shown}, and the case's \
             witness {witness} names the action {action}"
        ))
    };
    for (witness, action, other, acted) in [
        ("witnessReboot", "reboot", "witnessRekey", "rekey"),
        ("witnessRekey", "rekey", "witnessReboot", "reboot"),
    ] {
        assert_eq!(traced(&listed, witness, log(witness)), Ok(2), "{witness}");
        assert_eq!(
            traced(&listed, witness, log(other)),
            foreign(witness, &format!("the action '{acted}'"), action),
            "{witness}"
        );
    }

    let rekey = log("witnessRekey");
    let first = "[ act |-> \"init\",\n";
    assert_eq!(rekey.matches(first).count(), 1);
    let earlier = rekey.replace(first, "[ act |-> \"reboot\",\n");
    assert_eq!(
        traced(&listed, "witnessReboot", &earlier),
        foreign("witnessReboot", "the action 'rekey'", "reboot")
    );

    let reboot = log("witnessReboot");
    let named = "/\\ q1case_session_last = [ act |-> \"reboot\",\n";
    assert_eq!(reboot.matches(named).count(), 1);
    let judged = |opening: &str| traced(&listed, "witnessReboot", &reboot.replace(named, opening));
    for (opening, shown) in [
        ("[ act |-> \"rekey\",\n", "the action 'rekey'"),
        (
            "[ act |-> \"rekey\", act |-> \"reboot\",\n",
            "the action 'rekey'",
        ),
        ("[ act |-> \"reboots\",\n", "the action 'reboots'"),
        ("[ xact |-> \"reboot\",\n", "no action"),
        ("[ act |-> \"reboot\" and more,\n", "no action"),
        ("[ frame |-> [act |-> \"reboot\"],\n", "no action"),
        ("act |-> \"reboot\",\n", "no action"),
    ] {
        let opening = format!("/\\ q1case_session_last = {opening}");
        assert_eq!(
            judged(&opening),
            foreign("witnessReboot", shown, "reboot"),
            "{opening}"
        );
    }
    for opening in [
        "/\\ session_last = [ act |-> \"reboot\",\n",
        "/\\ q1case_session_last = [ changed |-> FALSE, act |-> \"reboot\",\n",
        "/\\ q1case_session_seen = [ act |-> \"rekey\",\n",
    ] {
        assert_eq!(judged(opening), Ok(2), "{opening}");
    }
}

#[test]
fn the_action_of_each_reach_witness_is_the_one_its_declaration_names() {
    let model = model();
    let named = |line| {
        let (name, definition) = str::strip_prefix(line, "  val ")?.split_once(" = ")?;
        let (_, behind) = definition.split_once("last.act == \"")?;
        Some((name, behind.split_once('"')?.0))
    };
    let declared: Vec<(&str, &str)> = model.lines().filter_map(named).collect();
    assert_eq!(declared.len(), 9);
    assert_eq!(super::ACTS, declared);
}
