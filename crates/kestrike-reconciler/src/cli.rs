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

/// The words behind a command, read front to back as its options in the usage's order, each option as one word
/// with its file as the next.
struct Words<'w> {
    command: &'w str,
    rest: std::slice::Iter<'w, String>,
    /// The option [`Words::file`] read last, with the word it took as that option's file.
    last: Option<(&'static str, &'w str)>,
}

impl Words<'_> {
    /// The file behind `option`, read from the next two words: the option, then its file, whatever that word
    /// holds. `None` where the words have ended.
    ///
    /// # Errors
    ///
    /// A sentence that names another word that stands in the option's place, or the option that stands as the
    /// last word.
    fn file(&mut self, option: &'static str) -> Result<Option<PathBuf>, String> {
        let Some(word) = self.rest.next() else {
            return Ok(None);
        };
        if word != option {
            let command = self.command;
            return Err(self.refused(format_args!(
                "{word:?} stands where {command} takes `{option}`"
            )));
        }
        let Some(file) = self.rest.next() else {
            return Err(self.refused(format_args!(
                "`{option}` takes a file, and no word follows it"
            )));
        };
        self.last = Some((option, file));
        Ok(Some(PathBuf::from(file)))
    }

    /// [`Words::file`] for an option the command requires.
    ///
    /// # Errors
    ///
    /// [`Words::file`]'s, and a sentence that names the option where the words end ahead of it.
    fn required(&mut self, option: &'static str) -> Result<PathBuf, String> {
        let command = self.command;
        self.file(option)?.ok_or_else(|| {
            self.refused(format_args!(
                "{command} takes `{option} <file>`, and the command line ends ahead of it"
            ))
        })
    }

    /// Holds the words to their end.
    ///
    /// # Errors
    ///
    /// A sentence that names the first word behind the command's last.
    fn ended(mut self) -> Result<(), String> {
        let command = self.command;
        match self.rest.next() {
            None => Ok(()),
            Some(word) => Err(self.refused(format_args!(
                "{word:?} stands behind the last word {command} takes"
            ))),
        }
    }

    /// `sentence`, and behind it how the last file was read where that word opens as an option does. A file
    /// left out ahead of an option gives that option to the file's place, and the refusal then falls on a later
    /// word.
    fn refused(&self, sentence: fmt::Arguments<'_>) -> String {
        match self.last {
            Some((option, file)) if file.starts_with("--") => {
                format!("{sentence}; {file:?} was read as the file of `{option}`")
            }
            _ => sentence.to_string(),
        }
    }
}

/// The command `args`, the arguments after the program name, name. A command's options stand in the usage's
/// order, and each takes the next word as its file.
///
/// # Errors
///
/// A sentence that names what the command line was refused at: that it holds no command, an unknown command, the
/// first word that stands where the command takes another or none, an option that stands as the last word, or
/// the required option the words end ahead of. Where the file read last opens as an option does, the sentence
/// ends with that word and the option it was read as the file of.
pub fn parse(args: &[String]) -> Result<Command, String> {
    let Some((command, rest)) = args.split_first() else {
        return Err(
            "no command is given: the commands are init, run, verdict and check".to_owned(),
        );
    };
    let mut words = Words {
        command,
        rest: rest.iter(),
        last: None,
    };
    let parsed = match command.as_str() {
        "init" => Command::Init {
            config: words.required("--config")?,
        },
        "run" => Command::Run {
            config: words.required("--config")?,
        },
        "verdict" => Command::Verdict {
            config: words.required("--config")?,
        },
        "check" => Command::Check {
            config: words.required("--config")?,
            candidate: words.required("--candidate")?,
            prior: words.file("--prior")?,
        },
        other => return Err(format!("unknown command {other:?}")),
    };
    words.ended()?;
    Ok(parsed)
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
