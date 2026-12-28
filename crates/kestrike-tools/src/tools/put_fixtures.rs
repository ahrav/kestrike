//! Traces of the PUT owner model, `quint/put.qnt`, for the replay against the PUT owner.
//!
//! A directed trace follows one recipe of [`RECIPES`]. A seeded trace runs the model's own `step` for at
//! most [`STEPS`] steps with the corresponding seed from [`SEEDS`] and must take exactly the number of steps
//! listed for that seed.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style, Trace, case};
use crate::quint_check::put::{self, lent, ready, written};

pub const NAME: &str = "put_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "PUT owner model traces for the replay against the PUT owner: the directed recipes and seeded runs of `step`.",
    name: "put",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

pub const STEPS: usize = 10;
const RECIPE_SEED: u64 = 0x2a00;
#[rustfmt::skip]
pub const SEEDS: [(&str, u64, usize); 3] = [("step_a", 0x2b1c, 5), ("step_b", 0x2c3f, 7), ("step_c", 0x2c8c, 4)];

#[rustfmt::skip]
pub const RECIPES: [(&str, &[&str]); 22] = [
    ("published", written!["data(1)"]),
    ("out_of_order", &[
        "begin", "prepare", "data(1)", "data(0)", "terminal(0, true)", "terminal(1, true)", "terminal(2, true)",
    ]),
    ("header_first_published", ready!["terminal(0, true)", "terminal(2, true)", "terminal(1, true)"]),
    ("header_first_failed_payload", ready!["terminal(0, true)", "terminal(1, true)", "terminal(2, false)"]),
    ("successor", put::SUCCESSOR),
    ("failed_header", put::FAILED_HEADER),
    ("failed_payload", ready!["terminal(1, false)", "terminal(2, true)", "terminal(0, true)"]),
    ("cancel_draining", written!["cancel"]),
    ("cancel_authority", &["begin", "cancel"]),
    ("conflict_ended", &["begin", "prepare", "data(0)", "differ(0)"]),
    ("conflict_draining", ready!["differ(1)", "terminal(0, true)", "terminal(1, false)", "terminal(2, true)"]),
    ("revoked_at_data", &[
        "begin", "prepare", "data(0)", "invalidate", "data(0)", "data(1)", "sbegin", "sterminal(false)",
    ]),
    ("revoked_failed", ready![
        "invalidate", "terminal(1, false)", "terminal(0, true)", "terminal(2, true)", "sbegin", "sterminal(true)",
    ]),
    ("revoked_at_completion", ready!["terminal(1, true)", "invalidate", "terminal(2, true)", "terminal(0, true)"]),
    ("revoked_behind_base", &[
        "begin", "prepare", "invalidate", "data(1)", "sbegin", "data(1)", "sterminal(true)", "data(0)",
    ]),
    ("revoked_behind_base_failed", &[
        "begin", "prepare", "data(1)", "invalidate", "sbegin", "sterminal(false)", "data(0)",
    ]),
    ("lent_checked_ahead", &[
        "begin", "prepare", "lend(0)", "check(0, true)", "data(1)", "terminal(0, true)", "terminal(1, true)",
        "terminal(2, true)",
    ]),
    ("lent_published", lent![
        "terminal(1, true)", "check(0, true)", "check(1, true)", "terminal(0, true)", "terminal(2, true)",
    ]),
    ("lent_refuted_draining", lent!["check(1, false)", "terminal(2, true)", "terminal(1, false)"]),
    ("lent_refuted_behind_written", lent!["terminal(1, true)", "check(0, true)", "check(1, false)", "terminal(2, true)"]),
    ("lent_refuted_ended", &["begin", "prepare", "lend(0)", "check(0, false)"]),
    ("lent_failed_payload", lent!["check(0, true)", "terminal(2, false)", "terminal(1, true)"]),
];

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let case = |steps, recipe: Option<&[&str]>| {
        case::bounded(
            MODEL.name,
            if recipe.is_some() { steps } else { STEPS },
            recipe,
        )
    };
    let directed = RECIPES.iter().map(|&(name, recipe)| {
        Trace::new(
            name.into(),
            RECIPE_SEED,
            Some(recipe),
            recipe.len(),
            case,
            Vec::new(),
        )
        .declared(recipe.len())
    });
    let seeded = SEEDS.iter().map(|&(name, seed, steps)| {
        Trace::new(name.into(), seed, None, steps, case, Vec::new()).declared(STEPS)
    });
    let traces: Vec<Trace> = directed.chain(seeded).collect();
    fixtures::write(&MODEL, top, args, &traces, fixtures::keep)
}
