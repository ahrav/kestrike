//! The word `run`: its command line and the judgments that stand ahead of every access.
//!
//! Invariant this file keeps:
//!
//! - REFUSE-BEFORE-ACCESS: the command line, the configuration and the key file are judged, in that order,
//!   and a refusal of any of them ends the run with the status of a refusal. Of the host's files the run reads
//!   those two and no other, through their loader, whose own reads under `/proc` and of the directories above
//!   the two files the module's text names: it takes no lock and reaches no device, store or port. The key
//!   file is loaded for the configuration's own clients and PUT grant (`PrincipalKeys::of`), so the key source
//!   is handed no peer and no grant of another configuration.
//!
//! Behind the three the word ends in this build: it says so in one line, which names the incarnation and the
//! label it read, and returns the status of a start that ended short.

use std::ffi::OsString;
use std::fmt::Display;
use std::io::{self, Write};
use std::path::PathBuf;

use kestrike::failover::report::Ended as Label;
use kestrike::host::config::Config;
use kestrike::host::keys::PrincipalKeys;
use kestrike::host::link::Incarnation;

use super::exits::{End, LABELS, usage, word};

/// The words behind `run`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Words {
    pub(crate) config: PathBuf,
    pub(crate) incarnation: Incarnation,
    pub(crate) ended: Option<Label>,
}

impl Words {
    /// The words of the one form `--config FILE --incarnation N --ended LABEL`, and `None` for every
    /// other command line: an incarnation of zero or beyond its type, and a label outside [`LABELS`].
    pub(crate) fn read(words: &[OsString]) -> Option<Self> {
        let [config, file, incarnation, number, ended, label] = words else {
            return None;
        };
        if config != "--config" || incarnation != "--incarnation" || ended != "--ended" {
            return None;
        }
        let number: u64 = number.to_str()?.parse().ok()?;
        let label = label.to_str()?;
        let (_, ended) = LABELS.iter().find(|(word, _)| *word == label)?;
        Some(Self {
            config: PathBuf::from(file),
            incarnation: Incarnation::new(number)?,
            ended: *ended,
        })
    }
}

/// The process's own invocation, whose words behind its name are `words`: the status of `run`, or `None`
/// where the first word is another. The binary's entry has set the write signals ignored ahead of it.
pub(crate) fn invoked(words: &[OsString]) -> Option<u8> {
    let (word, words) = words.split_first()?;
    if word != "run" {
        return None;
    }
    Some(run(words, &mut io::stderr().lock()))
}

/// Prints `line` as the run's last word on `err` and returns the status of `end`. A stream that refuses the
/// line changes no status.
fn ended(err: &mut dyn Write, end: End, line: impl Display) -> u8 {
    let _ = writeln!(err, "kestrike-owner: run: {line}");
    end.status()
}

/// Runs the command line `words` to the run's status, with its lines on `err` (REFUSE-BEFORE-ACCESS).
pub(crate) fn run(words: &[OsString], err: &mut dyn Write) -> u8 {
    let Some(words) = Words::read(words) else {
        let _ = writeln!(err, "kestrike-owner: {}", usage());
        return End::Refused.status();
    };
    let config = match Config::load(&words.config) {
        Ok(config) => config,
        Err(refused) => {
            let line = format!("the configuration is refused: {refused:?}");
            return ended(err, End::Refused, line);
        }
    };
    if let Err(refused) = PrincipalKeys::of(&config) {
        let line = format!("the key file is refused: {refused:?}");
        return ended(err, End::Refused, line);
    }
    let line = format!(
        "incarnation {} behind the last end {}: the command line, the configuration and the key file are \
         accepted, and this build's word ends there: it builds no start value, takes no lock and opens no \
         device, store or port",
        words.incarnation.get(),
        word(words.ended)
    );
    ended(err, End::Failed, line)
}
