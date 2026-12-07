//! Traces of the read model, `quint/read.qnt`, for the volume read replays: the base instance's traces by
//! default and the deep instance's under `--deep`.
//!
//! A directed trace follows one recipe under the seed `0x3b00`. A seeded trace of the base instance takes
//! [`STEPS`] steps of the model's own `step`; one of the deep instance takes [`DEEP_STEPS`] steps of [`WALK`].

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::args::Flag;
use crate::fixtures::{self, Model, Style, Trace};
use crate::json::{Integer, Value};
use crate::quint_check::read::{self, DEEP_RUNS, RUNS};

pub const NAME: &str = "read_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Read model traces for the replays of a volume's read: the directed recipes and seeded runs of one \
            instance, the base one or, with --deep, the deep one.",
    name: "read",
    style: Style::Record,
    limit: Duration::from_secs(60),
};

const DEEP: Flag = Flag {
    name: &["--deep"],
    help: "write the deep instance's traces",
};

const RECIPE_SEED: u64 = 0x3b00;
pub const STEPS: usize = 10;
pub const DEEP_STEPS: usize = 24;
const SEEDS: [(&str, u64); 3] = [("step_a", 0x3b01), ("step_b", 0x3b08), ("step_c", 0x3b09)];
#[rustfmt::skip]
const DEEP_SEEDS: [(&str, u64); 4] = [("walk_a", 0x3d08), ("walk_b", 0x3d0f), ("walk_c", 0x3d0a), ("walk_d", 0x3d01)];

/// The deep seeded scheduler may select `cancel` when `turn >= 18`. A terminal action fails when `roll` is 1.
pub const WALK: &str = "  action walk = {
    nondet k = 1.to(COMMANDS).oneOf()
    nondet roll = 1.to(6).oneOf()
    any {admit, grant, terminal(k, roll > 1), all {turn >= 18, cancel}}
  }
";

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    fixtures::write_flagged(&MODEL, &DEEP, top, args, traces, fixtures::keep)
}

fn recipe(runs: &[read::Run], name: &str) -> &'static [&'static str] {
    runs.iter()
        .find(|run| run.0 == name)
        .map(|run| run.1)
        .expect("the family declares the run")
}

#[rustfmt::skip]
fn recipes() -> [(&'static str, &'static [&'static str]); 13] {
    [
        ("complete", recipe(&RUNS, "read-run-complete")),
        ("ahead_first", &["admit", "grant", "grant", "terminal(2, true)", "terminal(1, true)", "grant", "terminal(3, true)"]),
        ("kept_merged", &[
            "admit", "grant", "grant", "grant", "terminal(1, true)", "terminal(2, true)", "grant", "terminal(3, true)",
            "grant", "cancel",
        ]),
        ("cancel_two_out", &["admit", "grant", "cancel", "terminal(1, true)", "terminal(2, true)", "grant"]),
        ("cancel_after_chunk", &["admit", "grant", "terminal(1, true)", "cancel", "terminal(2, true)"]),
        ("failed_ahead", recipe(&RUNS, "read-run-failed-ahead")),
        ("failed_ahead_kept", &["admit", "grant", "grant", "terminal(2, false)", "terminal(1, true)"]),
        ("failed_current", &["admit", "grant", "grant", "terminal(1, false)", "terminal(2, true)"]),
        ("failed_last", &["admit", "grant", "terminal(1, true)", "terminal(2, true)", "grant", "terminal(3, false)"]),
        ("failed_ahead_last", &["admit", "grant", "terminal(1, true)", "grant", "terminal(3, false)", "terminal(2, true)"]),
        ("newest_first_tail", &["admit", "grant", "terminal(1, true)", "grant", "terminal(3, true)", "terminal(2, true)"]),
        ("one_at_a_time", &["admit", "terminal(1, true)", "grant", "terminal(2, true)", "grant", "terminal(3, true)"]),
        ("failed_first", &["admit", "terminal(1, false)", "grant", "cancel"]),
    ]
}

#[rustfmt::skip]
fn deep_recipes() -> [(&'static str, &'static [&'static str]); 9] {
    [
        ("complete", recipe(&DEEP_RUNS, "read-deep-run-complete")),
        ("handed_full", &[
            "admit", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "terminal(8, true)",
            "terminal(7, true)", "terminal(6, true)", "terminal(5, true)", "terminal(4, true)", "terminal(3, true)",
            "terminal(2, true)", "terminal(1, true)", "terminal(9, true)",
        ]),
        ("cancel_full", &[
            "admit", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "cancel", "terminal(1, true)",
            "terminal(2, true)", "terminal(3, true)", "terminal(4, true)", "terminal(5, true)", "terminal(6, true)",
            "terminal(7, true)", "terminal(8, true)", "grant",
        ]),
        ("failed_ahead", &[
            "admit", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "terminal(5, false)",
            "terminal(1, true)", "terminal(2, true)", "terminal(3, true)", "terminal(4, true)", "terminal(6, true)",
            "terminal(7, true)", "terminal(8, true)",
        ]),
        ("failed_current", &[
            "admit", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "terminal(1, false)",
            "terminal(2, true)", "terminal(3, true)", "terminal(4, true)", "terminal(5, true)", "terminal(6, true)",
            "terminal(7, true)", "terminal(8, true)",
        ]),
        ("kept_merged", &[
            "admit", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "grant",
            "terminal(2, true)", "terminal(1, true)", "grant", "cancel",
        ]),
        ("one_at_a_time", &[
            "admit", "terminal(1, true)", "grant", "terminal(2, true)", "grant", "terminal(3, true)", "grant",
            "terminal(4, true)", "grant", "terminal(5, true)", "grant", "terminal(6, true)", "grant",
            "terminal(7, true)", "grant", "terminal(8, true)", "grant", "terminal(9, true)", "grant",
        ]),
        ("failed_last", &[
            "admit", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "terminal(1, true)",
            "terminal(2, true)", "terminal(3, true)", "terminal(4, true)", "terminal(5, true)", "terminal(6, true)",
            "terminal(7, true)", "terminal(8, true)", "grant", "terminal(9, false)",
        ]),
        ("kept_failed_ahead", &[
            "admit", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "grant", "terminal(3, false)",
            "terminal(2, true)", "terminal(1, true)", "terminal(4, true)", "terminal(5, true)", "terminal(6, true)",
            "terminal(7, true)", "terminal(8, true)", "terminal(9, true)",
        ]),
    ]
}

fn traces(deep: bool) -> Vec<Trace> {
    let (recipes, seeds, steps, [commands, ahead], step, extra) = if deep {
        let [(_, commands), (_, ahead)] = read::DEEP;
        (
            deep_recipes().to_vec(),
            &DEEP_SEEDS[..],
            DEEP_STEPS,
            [commands, ahead],
            "walk",
            WALK,
        )
    } else {
        let [_, (_, commands), (_, ahead)] = read::CONSTANTS;
        (
            recipes().to_vec(),
            &SEEDS[..],
            STEPS,
            [commands, ahead],
            "step",
            "",
        )
    };
    let instance = |name: &str| -> Value {
        Value::Integer(Integer::from(
            name.parse::<u64>()
                .expect("an instance's constant is a count"),
        ))
    };
    let closing = vec![("commands", instance(commands)), ("ahead", instance(ahead))];
    let directed = recipes
        .into_iter()
        .map(|(name, recipe)| (name, RECIPE_SEED, Some(recipe)));
    let seeded = seeds.iter().map(|&(name, seed)| (name, seed, None));
    directed
        .chain(seeded)
        .map(|(name, seed, recipe)| {
            let extra = if recipe.is_some() { "" } else { extra };
            let case = |steps: usize, recipe: Option<&[&str]>| {
                read::instance(
                    [&steps.to_string(), commands, ahead],
                    extra,
                    recipe.unwrap_or_default(),
                )
            };
            Trace::new(name.to_owned(), seed, recipe, steps, case, Vec::new())
                .stepping(step)
                .closing(closing.clone())
                .unreadable()
        })
        .collect()
}
