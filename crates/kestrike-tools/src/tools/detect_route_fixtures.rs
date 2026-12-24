use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::args::Choice;
use crate::fixtures::{self, Model, Style, Trace};
use crate::quint_check::{Recipes, detect_route_recipes, detect_route_trace_case};

pub const NAME: &str = "detect_route_fixtures";

const ABOUT: &str =
    "Detect and route model traces for the replay against the detector, arbiter and route cores.";

pub(crate) const STYLE: Style = Style::Kept {
    key: "cores",
    main: "coreCase",
};

pub(crate) const LIMIT: Duration = Duration::from_secs(60);

const SEED: u64 = 0x1169;

const FAMILY: Choice = Choice {
    name: &["--family"],
    choices: &["detect", "route", "restart"],
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let build = |family| {
        let name = if family == "restart" {
            "detect"
        } else {
            family
        };
        (model(name), traces(name, detect_route_recipes(family)))
    };
    fixtures::write_chosen(NAME, ABOUT, &FAMILY, top, args, build, fixtures::keep)
}

pub(crate) fn model(family: &'static str) -> Model {
    Model {
        tool: NAME,
        about: ABOUT,
        name: family,
        style: STYLE,
        limit: Some(LIMIT),
    }
}

pub(crate) fn traces(family: &str, recipes: Recipes) -> Vec<Trace> {
    recipes
        .iter()
        .map(|(name, recipe)| {
            let recipe: Vec<&str> = recipe.iter().map(String::as_str).collect();
            let case = |_, recipe: Option<&[&str]>| {
                detect_route_trace_case(family, recipe.unwrap_or_default())
            };
            Trace::new((*name).to_owned(), SEED, Some(&recipe), 0, case, Vec::new())
                .declared(recipe.len() + 1)
        })
        .collect()
}
