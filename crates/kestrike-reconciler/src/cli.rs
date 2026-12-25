//! The command line, `kestrike-reconciler <command> --config <file>`, and the process's exit codes.

use std::fmt;
use std::io::Write;
use std::path::PathBuf;

/// `init` recorded the watermark, `run` stopped on SIGTERM or SIGINT after its tick in progress, or `verdict` read
/// the zone's volumes complete, whatever the verdicts it printed.
pub const EXIT_OK: u8 = 0;
/// The store table failed to open, the signal handlers failed to install, the boot clock failed to read (`run`,
/// and `verdict` ahead of its one read), or the status writer's draw from the operating system's entropy failed. A
/// boot clock that fails to read at the end of the withdrawing tick exits [`EXIT_WITHDRAWN`].
pub const EXIT_OPEN: u8 = 1;
/// The command line, the configuration or a file it names failed a check.
pub const EXIT_CONFIG: u8 = 2;
/// The store client withdrew under its alarm: `Regression`, `Checkpoint`, `Log` or `Namespace`
/// (`storage::store::Alarm`).
pub const EXIT_WITHDRAWN: u8 = 3;
/// The state directory failed a check or another process holds its lock. For `init` and `run`, `State::open` kept
/// an entry at `watermark.tmp` (`StateError::Staging`). For `init`, the state directory already holds a watermark,
/// or holds none and another entry. For `run`, the state directory holds no watermark, its watermark failed to
/// load or reload, or a status failed to publish into it on a tick after which the store client reads admitted; a
/// publish that fails on the withdrawing tick exits [`EXIT_WITHDRAWN`].
pub const EXIT_STATE: u8 = 4;
/// `verdict` read the zone's volumes incomplete: the listing failed, or it named a volume in two forms.
pub const EXIT_INCOMPLETE: u8 = 5;

pub const USAGE: &str = "usage: kestrike-reconciler init --config <file>\n       kestrike-reconciler run --config <file>\n       kestrike-reconciler verdict --config <file>\n       kestrike-reconciler check --config <file> --candidate <file> [--prior <file>]\n";

/// `report` ignores stderr write errors so the caller retains control of the exit code.
pub fn report(message: fmt::Arguments<'_>) {
    let _ = writeln!(std::io::stderr(), "kestrike-reconciler: {message}");
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Validates the configuration and the files it names, creates the state directory when absent, and records
    /// the empty watermark once.
    Init { config: PathBuf },
    /// Surveys the zone and publishes its status each tick until a stop request, a withdrawn store client, or a
    /// state directory or store table that fails to open.
    Run { config: PathBuf },
    /// Reads the zone's volume listing once and prints the zone loop's verdict for each listed volume. It opens
    /// neither the state directory nor the store table.
    Verdict { config: PathBuf },
    Check {
        config: PathBuf,
        candidate: PathBuf,
        prior: Option<PathBuf>,
    },
}

/// The file behind `option`, read from the next two words of `words`: the option, then its file. `None` where
/// the words have ended.
///
/// # Errors
///
/// A sentence that names another word that stands in the option's place, or the option that no word follows.
fn file<'w>(
    command: &str,
    option: &str,
    words: &mut impl Iterator<Item = &'w String>,
) -> Result<Option<PathBuf>, String> {
    match words.next() {
        None => Ok(None),
        Some(word) if word == option => match words.next() {
            Some(file) => Ok(Some(PathBuf::from(file))),
            None => Err(format!("`{option}` takes a file, and no word follows it")),
        },
        Some(word) => Err(format!("{word:?} stands where {command} takes `{option}`")),
    }
}

/// [`file`] for an option `command` requires.
///
/// # Errors
///
/// [`file`]'s, and a sentence that names the option where the words end ahead of it.
fn required<'w>(
    command: &str,
    option: &str,
    words: &mut impl Iterator<Item = &'w String>,
) -> Result<PathBuf, String> {
    file(command, option, words)?.ok_or_else(|| {
        format!("{command} takes `{option} <file>`, and the command line ends ahead of it")
    })
}

/// The command `args`, the arguments after the program name, name. A command's options stand in the usage's
/// order, each as one word with its file as the next.
///
/// # Errors
///
/// A sentence that names what the command line was refused at: that it holds no command, an unknown command, the
/// first word that stands where the command takes another or none, an option that no file follows, or the
/// required option the words end ahead of.
pub fn parse(args: &[String]) -> Result<Command, String> {
    let Some((command, words)) = args.split_first() else {
        return Err(
            "no command is given: the first word is init, run, verdict or check".to_owned(),
        );
    };
    let mut words = words.iter();
    let parsed = match command.as_str() {
        "init" => Command::Init {
            config: required(command, "--config", &mut words)?,
        },
        "run" => Command::Run {
            config: required(command, "--config", &mut words)?,
        },
        "verdict" => Command::Verdict {
            config: required(command, "--config", &mut words)?,
        },
        "check" => Command::Check {
            config: required(command, "--config", &mut words)?,
            candidate: required(command, "--candidate", &mut words)?,
            prior: file(command, "--prior", &mut words)?,
        },
        other => return Err(format!("unknown command {other:?}")),
    };
    match words.next() {
        None => Ok(parsed),
        Some(word) => Err(format!(
            "{word:?} stands behind the last word {command} takes"
        )),
    }
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
