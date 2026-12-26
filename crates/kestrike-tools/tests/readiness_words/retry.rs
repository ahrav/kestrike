//! The marks of each `RB-rollback` case must hold the excerpts that `RULE_MARKS` assigns to the case: the send rule of step 2 of the wave and the rollback runbook, and the gate's `Busy` refusal.

use super::table;
use super::walking::marks;

const RULE_MARKS: [(&str, &str); 5] = [
    (
        "a_committed_wave_reads_its_list_again_ahead_of_each_send",
        "before each send of a `Start`, the first included, read step 1's two lists again and apply its stops",
    ),
    (
        "a_committed_wave_reads_its_list_again_ahead_of_each_send",
        "release it on its evidence or by step 7, then send again behind the action's read of the two lists",
    ),
    (
        "a_committed_rollback_reads_its_two_lists_again_ahead_of_each_send",
        "before each send of the rollback, the first included, read step 1's two lists again and apply its stops",
    ),
    (
        "a_committed_rollback_reads_its_two_lists_again_ahead_of_each_send",
        "then send the rollback again behind the action's read of the two lists",
    ),
    (
        "a_committed_rollback_reads_its_two_lists_again_ahead_of_each_send",
        "return Decision::Refused(Reason::Busy);",
    ),
];

/// The walk fails when a rollback word table case lacks its expected send-rule excerpt.
#[test]
fn the_send_rule_of_the_walk_stands_in_the_word_rows() {
    let rollback = table("RB-rollback").unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
    for (case, rule) in RULE_MARKS {
        let held = rollback
            .rows()
            .iter()
            .filter(|row| row.case() == case)
            .flat_map(marks)
            .any(|mark| mark.contains(rule));
        assert!(held, "no mark of the case {case} holds {rule:?}");
    }
}
