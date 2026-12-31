use super::super::forms_tests;
use super::*;

#[test]
fn each_rule_of_safety_is_broken_by_a_control_and_each_control_breaks_one() {
    forms_tests::each_rule_has_a_control(FAMILY_NAME, 10, &CONTROLS.map(|row| row.1));
}

#[test]
fn the_runs_take_each_action_of_the_model_s_step() {
    forms_tests::the_runs_take_each_action(FAMILY_NAME, "  action threadStep = {", 32);
}

#[test]
fn a_control_alone_changes_the_model() {
    forms_tests::a_control_alone_changes_the_model(FAMILY_NAME);
}
