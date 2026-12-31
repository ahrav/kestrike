//! The `suffix_fixtures` command writes the suffix model's directed traces for the replay against the suffix log and its
//! store steps.
//!
//! Each trace follows the recipe of one run of the suffix family, under a case text that binds the run's bound and
//! its uncertified limit, and records under `#meta.suffix` its recipe, its seed, its number of steps, that limit
//! and the model's digest.

use std::ffi::OsString;
use std::fmt::Display;
use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{self, Model, Style};
use crate::quint_check::{first_module, suffix};
use crate::temp_dir::make_temp_dir;

pub const NAME: &str = "suffix_fixtures";

pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Directed suffix-model traces for the replay against the suffix log, its delta region and its store steps.",
    name: "suffix",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let write =
        |top: &Path| fixtures::write(&MODEL, top, args, &suffix::writer_traces(), fixtures::keep);
    let Ok(module) = first_module(&top.join("quint"), "suffix.qnt") else {
        return write(top);
    };
    let staged = match make_temp_dir("suffix-fixtures-", &std::env::temp_dir()) {
        Ok(staged) => staged,
        Err(error) => return failed(&error),
    };
    let models = staged.join("quint");
    let placed =
        fs::create_dir(&models).and_then(|()| fs::write(models.join("suffix.qnt"), module));
    let code = match placed {
        Ok(()) => write(&staged),
        Err(error) => failed(&format!("{}: {error}", models.display())),
    };
    match fs::remove_dir_all(&staged) {
        Err(error) if code == 0 => failed(&format!("{}: {error}", staged.display())),
        _ => code,
    }
}

fn failed(error: &dyn Display) -> u8 {
    eprintln!("{NAME}: {error}");
    1
}
