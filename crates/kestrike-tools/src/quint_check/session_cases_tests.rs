//! The family's reach cases against the least traces recorded from one-worker runs of the pinned checker,
//! and the refusal of a model whose witnesses and the table's names differ.

use std::fs;
use std::path::Path;

use super::cases;
use crate::json::{self, Integer, Value};
use crate::quint_check::case_tests::{array, count, object, text, violation};
use crate::quint_check::{Case, DISPATCH, Refused, SessionModel, judge};

/// Each witness with the states of its shortest trace, as the recorded runs gave them.
fn recorded() -> Vec<(String, usize)> {
    let document = json::parse_unique(include_str!("session_least_recorded.json")).unwrap();
    let traces = array(object(&document).get("traces").unwrap());
    let row = |row: &Value| {
        let [witness, states] = array(row) else {
            panic!("a row holds a witness and its states: {row:?}")
        };
        let states = count(states).unwrap().to_string().parse().unwrap();
        (text(witness).to_owned(), states)
    };
    traces.iter().map(row).collect()
}

fn model() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint/session.qnt");
    fs::read_to_string(path).unwrap()
}

/// The judgment of `witness`'s reach case on a violation's log of `states` states labelled 1 to `states`:
/// the trace it credits, or the sentence of its mismatch.
fn judged(listed: &[Case], witness: &str, states: usize) -> Result<usize, String> {
    let name = format!("reach-{witness}");
    let named = |case: &&Case| case.fields().name == name;
    let case = listed
        .iter()
        .find(named)
        .expect("the family lists the case");
    let status = Value::Integer(Integer::from(1u64));
    let session = SessionModel::no_session();
    match judge(&DISPATCH, case, &violation(states), &status, &session) {
        Ok(facts) => {
            let trace = count(facts.get("trace").unwrap()).unwrap();
            Ok(trace.to_string().parse().unwrap())
        }
        Err(Refused::Mismatch(sentence)) => Err(sentence),
        Err(other) => panic!("{name}: {other:?}"),
    }
}

/// Rejects a reach case that declares no floor, which passes a log of two ordered states that reaches no
/// step of its witness, and a floor one state below the least trace, which passes a log one state short.
#[test]
fn a_reach_case_refuses_each_trace_shorter_than_its_witness_s_least_trace() {
    let listed = cases(Some(&model())).unwrap();
    let mut two_states = Vec::new();
    for (witness, least) in recorded() {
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
    let recorded = recorded();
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
    let model = format!("{}  val witnessUncounted = true\n", model());
    let refused = cases(Some(&model)).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "session.qnt: the reach witness witnessUncounted has no least trace"
    );
}

/// Rejects a table that keeps the count of a witness the model no longer declares.
#[test]
fn a_least_trace_whose_witness_the_model_lacks_is_refused_by_name() {
    let model = model();
    for (witness, _) in recorded() {
        let declaration = format!("  val {witness} = ");
        let kept = |line: &&str| !line.starts_with(&declaration);
        let without: Vec<&str> = model.lines().filter(kept).collect();
        assert_eq!(without.len() + 1, model.lines().count(), "{witness}");
        let refused = cases(Some(&without.join("\n"))).unwrap_err();
        assert_eq!(
            refused.to_string(),
            format!("session.qnt: the least trace of {witness} names no witness of the model")
        );
    }
}
