//! Prefix case generation requires `staleOf(1, 1)` in the reused recipe for
//! `prefix-mutant-shrink-frees-slot`.

use std::sync::LazyLock;

use super::super::case_tests::{object, text};
use super::super::coverage::tests::{
    Recorded, holds_recording, recorded, recorded_commands_give_the_scripts_argv_or_refuse,
};
use super::*;

static RECORDED: LazyLock<Recorded> = LazyLock::new(|| {
    recorded(
        include_str!("prefix_recorded.json"),
        include_bytes!("../../../../quint/prefix_check.py"),
        &["prefix.qnt"],
    )
});

#[test]
fn every_case_gives_the_recorded_fields_argv_and_instance_and_its_model_copy_while_the_model_is_recorded()
 {
    let cases = (FAMILY.module.cases)(None).unwrap();
    assert_eq!(cases.len(), 30);
    holds_recording(&FAMILY, &cases, &RECORDED, |name| {
        name == "case.qnt" || RECORDED.held.contains(name)
    });
}

#[test]
fn a_command_without_its_invariant_refuses_where_the_script_leaves_a_hole() {
    assert_eq!(
        recorded_commands_give_the_scripts_argv_or_refuse(&RECORDED),
        9
    );
}

#[test]
fn a_reused_recipe_without_the_stale_attempt_refuses_every_case() {
    let row = RECORDED
        .refusals
        .iter()
        .map(object)
        .find(|row| text(row.get("op").unwrap()) == "reused")
        .unwrap();
    assert_eq!(
        text(row.get("result").unwrap()),
        "'staleOf(1, 1)' is not in list"
    );
    let full = published_three(&[STALE, "recover"]);
    let shrunk: Vec<String> = full.iter().filter(|a| *a != STALE).cloned().collect();
    assert_eq!(
        cases_with(&shrunk).unwrap_err().to_string(),
        "prefix-mutant-shrink-frees-slot: its recipe holds no staleOf(1, 1)"
    );
    let cases = cases_with(&full).unwrap();
    let mutant = cases
        .iter()
        .find(|c| c.fields().name == "prefix-mutant-shrink-frees-slot")
        .unwrap();
    assert_eq!(mutant.fields().trace, Some(11usize.into()));
}
