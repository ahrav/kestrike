use super::*;

#[test]
fn each_outcome_exits_with_the_contracts_code() {
    let codes = [
        (Outcome::Credited, 0, "credited"),
        (Outcome::Mismatch, 1, "mismatch"),
        (Outcome::ToolFailure, 2, "tool-failure"),
        (Outcome::Incomplete, 3, "incomplete"),
    ];
    for (outcome, code, name) in codes {
        assert_eq!((outcome.code(), outcome.name()), (code, name));
    }
}
