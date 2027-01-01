//! The `suffix_fixtures` command writes the suffix model's directed traces for the replay against the suffix log and its
//! store steps.
//!
//! Each trace follows the recipe of one run of the suffix family, under a case text that binds the run's bound and
//! its uncertified limit, and records under `#meta.suffix` its recipe, its seed, its number of steps, that limit
//! and the model's digest. The run stages the model under a directory of its own, which the library makes on
//! Linux alone; on another host [`run`] refuses the run with exit 2.

#[cfg(target_os = "linux")]
use std::ffi::OsString;
#[cfg(target_os = "linux")]
use std::fmt::Display;
#[cfg(target_os = "linux")]
use std::fs;
use std::path::Path;
#[cfg(any(test, target_os = "linux"))]
use std::time::Duration;

#[cfg(target_os = "linux")]
use crate::fixtures;
#[cfg(any(test, target_os = "linux"))]
use crate::fixtures::{Model, Style};
#[cfg(target_os = "linux")]
use crate::quint_check::{first_module, suffix};
#[cfg(target_os = "linux")]
use crate::temp_dir::make_temp_dir;

pub const NAME: &str = "suffix_fixtures";

#[cfg(any(test, target_os = "linux"))]
pub(crate) const MODEL: Model = Model {
    tool: NAME,
    about: "Directed suffix-model traces for the replay against the suffix log, its delta region and its store steps.",
    name: "suffix",
    style: Style::Record,
    limit: Some(Duration::from_secs(60)),
};

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
fn failed(error: &dyn Display) -> u8 {
    eprintln!("{NAME}: {error}");
    1
}

/// `run` refuses the run with exit 2 on a host other than Linux.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"suffix_fixtures: error: the tool needs Linux\n");
    2
}
