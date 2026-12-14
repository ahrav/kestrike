//! Each public function returns Quint module text that imports its model with the supplied constants. For a
//! directed trace the text adds the action `recipe`, which restricts each turn to the recipe's action at that
//! turn.

use std::fmt::Write;

/// `escrow` emits one branch per distinct action in first-appearance order; each branch matches every turn
/// assigned to that action.
pub fn escrow(bound: usize, volume: &str, recipe: Option<&[&str]>) -> String {
    module(
        "escrowCase",
        "escrow",
        &format!("BOUND = {bound}, VOLUME = {volume}"),
        &grouped(recipe),
    )
}

pub fn gate(bound: usize, recipe: Option<&[&str]>) -> String {
    bounded("gate", bound, recipe)
}

/// `bounded` writes the module `<model>Case`, which imports `<model>` with `BOUND` alone, and adds the recipe
/// as [`escrow`] does.
pub fn bounded(model: &str, bound: usize, recipe: Option<&[&str]>) -> String {
    module(
        &format!("{model}Case"),
        model,
        &format!("BOUND = {bound}"),
        &grouped(recipe),
    )
}

/// `marklog` and [`settle`] write the module as [`bounded`] does, with one recipe branch for each turn in
/// recipe order, `all { turn == <turn>, <action> }`.
pub fn marklog(bound: usize, recipe: Option<&[&str]>) -> String {
    module(
        "marklogCase",
        "marklog",
        &format!("BOUND = {bound}"),
        &turned(recipe),
    )
}

pub fn settle(bound: usize, recipe: Option<&[&str]>) -> String {
    module(
        "settleCase",
        "settle",
        &format!("BOUND = {bound}"),
        &turned(recipe),
    )
}

/// Callers choose `main` independently of the imported `model` and supply ready-to-insert text for
/// its `bindings` and trailing definitions (`extra`), including each definition's terminating line feed.
pub(crate) fn module(main: &str, model: &str, bindings: &str, extra: &str) -> String {
    format!("module {main} {{\n  import {model}({bindings}).* from \"./{model}\"\n{extra}}}\n")
}

pub(crate) fn tenure(bound: &str, extra: &str, recipe: &[&str]) -> String {
    let extra = format!("{extra}{}", grouped(Some(recipe)));
    module("coreCase", "tenure", &format!("BOUND = {bound}"), &extra)
}

pub(crate) fn turned(recipe: Option<&[&str]>) -> String {
    let Some(recipe) = recipe.filter(|recipe| !recipe.is_empty()) else {
        return String::new();
    };
    let mut extra = String::from("  action recipe = any {\n");
    for (turn, action) in recipe.iter().enumerate() {
        writeln!(extra, "    all {{ turn == {turn}, {action} }},")
            .expect("a String takes every write");
    }
    extra.push_str("  }\n");
    extra
}

pub(crate) fn grouped(recipe: Option<&[&str]>) -> String {
    let Some(recipe) = recipe.filter(|recipe| !recipe.is_empty()) else {
        return String::new();
    };
    let mut picks: Vec<(&str, Vec<String>)> = Vec::new();
    for (turn, &action) in recipe.iter().enumerate() {
        match picks.iter_mut().find(|(known, _)| *known == action) {
            Some((_, turns)) => turns.push(turn.to_string()),
            None => picks.push((action, vec![turn.to_string()])),
        }
    }
    let mut extra = String::from("  action recipe = any {\n");
    for (action, turns) in picks {
        writeln!(
            extra,
            "    all {{ Set({}).contains(turn), {action} }},",
            turns.join(", ")
        )
        .expect("a String takes every write");
    }
    extra.push_str("  }\n");
    extra
}
