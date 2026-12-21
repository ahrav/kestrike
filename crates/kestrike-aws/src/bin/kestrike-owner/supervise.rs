//! The lab build's words `supervise` and `status`: the supervisor of one volume's owner, and the read of its
//! record. Each is a thin caller of the shell (`kestrike::bind::supervise`); neither constructs a gate, opens a
//! device or takes the owner lock.
//!
//! - `supervise --config FILE`, the command of one unit a volume: it loads the configuration, reads the volume
//!   the state directory's mappings record, installs the stop guard and runs the shell over this executable's
//!   word `run`, under the shell's policy, until a stop request or the volume's last end. The shell starts
//!   each incarnation as `run --config FILE --incarnation N --ended LABEL --status-fd D`, with the label of
//!   the volume's last end by the one table of the labels' words and the number of the status pipe's write
//!   end, and reads each end's label from the status `run` ended with (`exits::exited`). A child runs the
//!   executable that stands at this executable's path at that start. The volume's status cell is this
//!   process's own: the shell publishes each status of the running child to it and hands each final status
//!   over to it, and no host agent of this tree takes from it.
//! - `status --config FILE`: it loads the configuration and prints, from the supervisor's record, the newest
//!   start with its latest phase, the newest end with the withdrawal label of the last tenure that withdrew
//!   ahead of it, and the lines of another tag that the newest start's child printed, the newest sixteen. It
//!   takes no lock, so it reads while a supervisor runs and while an owner is parked.
//!
//! What an operator reads of a child that does not end: the supervisor restarts behind an end alone, so behind
//! a child that parks, that holds itself behind a stop it cannot prove or that waits, `status` shows the
//! newest start with the phase of its last status, no later end, and the lines that child printed. A restart's
//! refusal that recurs on every start parks every child the same way: on this tree a child killed inside a
//! fresh first acquisition, between its acknowledged bump and the device's acquisition or behind its retention
//! marker, leaves records on which every later start refuses and parks. `status` tells none of these apart
//! beyond the phase and the kept lines, and it does not show the two signatures of a predecessor's late
//! landing: a header mismatch at a first extent under another key's record is answered as missing and counts
//! with the lookup's false positives in the owner's own report, and a first header that a restart finds
//! damaged is classed by its bytes alone, as a torn write is, whether or not a predecessor's session was
//! found; no field of a status or of a report entry tells either from its look-alike.
//!
//! The statuses of `supervise`, one table: [`STOPPED`] for a stop request that was carried out, with no child
//! left; [`FAILED`] for a supervision that ended short, a second supervisor of one state directory among
//! them; [`REFUSED`] for a command line or a configuration that is refused, ahead of the record's lock; and
//! [`CYCLE`] behind a child whose store cycle ended, where the shell starts no next child: the next start is
//! an operator's, behind a reset. The unit restarts the supervisor behind every status but `REFUSED` and
//! `CYCLE`. `status` ends with [`STOPPED`] behind its lines, with [`FAILED`] where the record cannot be read,
//! and with [`REFUSED`] as `supervise` does.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use kestrike::bind::supervise::{Failed, POLICY, Program, Stopped, Supervision, newest, supervise};
use kestrike::bind::{Mappings, mappings_path};
use kestrike::failover::records::VolumeId;
use kestrike::host::config::Config;
use kestrike::host::lab::LabStop;
use kestrike::host::link::StatusCell;

use crate::run::{Words, exited};

/// A stop request was carried out and no child is left; for `status`, the lines were printed.
pub(crate) const STOPPED: u8 = 0;
/// The command ended short behind a configuration it accepted.
pub(crate) const FAILED: u8 = 1;
/// The command line or the configuration is refused; nothing was locked or started.
pub(crate) const REFUSED: u8 = 2;
/// A child's store cycle ended: the supervisor started no next child, and the next start follows a reset.
pub(crate) const CYCLE: u8 = 9;

/// The two command lines this module answers.
const USAGE: &str =
    "usage: kestrike-owner supervise --config FILE\n       kestrike-owner status --config FILE";

/// Prints `line` on `err` as the command's word to its operator. A stream that refuses the line changes no
/// status.
fn said(err: &mut dyn Write, line: impl std::fmt::Display) {
    let _ = writeln!(err, "kestrike-owner: {line}");
}

/// The process's own invocation, whose words behind its name are `words`: the status of `supervise` or of
/// `status`, or `None` where the first word is neither.
pub(crate) fn invoked(words: &[OsString]) -> Option<u8> {
    let (word, rest) = words.split_first()?;
    let (mut out, mut err) = (io::stdout(), io::stderr());
    match word.to_str()? {
        "status" => Some(status(rest, &mut out, &mut err)),
        "supervise" => Some(own(rest, &mut err)),
        _ => None,
    }
}

/// `supervise` of the process's own invocation: the command line and the configuration are judged first, and
/// the shell then runs over this executable, under the guard of the process's SIGTERM, which stands ahead of
/// the first child and until the shell has returned.
fn own(words: &[OsString], err: &mut dyn Write) -> u8 {
    let (path, config) = match configured("supervise", words, err) {
        Ok(configured) => configured,
        Err(status) => return status,
    };
    let program = match std::env::current_exe() {
        Ok(program) => program,
        Err(error) => {
            said(
                err,
                format_args!("supervise: this executable's path: {error}"),
            );
            return FAILED;
        }
    };
    let stop = match LabStop::install() {
        Ok(stop) => stop,
        Err(error) => {
            said(err, format_args!("supervise: SIGTERM: {error}"));
            return FAILED;
        }
    };
    let supervised = Supervise {
        program: &program,
        stop: stop.flag(),
        err,
    };
    supervised.run(&path, &config)
}

/// The configuration that the words `--config FILE` of `command` name, with its path, or the status of the
/// refusal behind the line that says so: the usage text for another command line, the loader's refusal for
/// the file.
fn configured(
    command: &str,
    words: &[OsString],
    err: &mut dyn Write,
) -> Result<(PathBuf, Config), u8> {
    let [flag, file] = words else {
        let _ = writeln!(err, "{USAGE}");
        return Err(REFUSED);
    };
    if flag != "--config" {
        let _ = writeln!(err, "{USAGE}");
        return Err(REFUSED);
    }
    let path = PathBuf::from(file);
    match Config::load(&path) {
        Ok(config) => Ok((path, config)),
        Err(refused) => {
            let line = format_args!("{command}: the configuration is refused: {refused:?}");
            said(err, line);
            Err(REFUSED)
        }
    }
}

/// What one supervision of the word reads beside its files: the program it starts as each incarnation, the
/// stop request, and the stream of its own lines.
pub(crate) struct Supervise<'a> {
    pub(crate) program: &'a Path,
    pub(crate) stop: &'a AtomicBool,
    pub(crate) err: &'a mut dyn Write,
}

impl Supervise<'_> {
    /// Runs the shell over the state directory of `config`, the configuration at `path`, to the word's status.
    pub(crate) fn run(self, path: &Path, config: &Config) -> u8 {
        let Self { program, stop, err } = self;
        let volume = match Mappings::read(&mappings_path(&config.state)) {
            Ok(mappings) => mappings.nvme.and_then(|nvme| VolumeId::new(&nvme.volume)),
            Err(error) => {
                said(err, format_args!("supervise: the mappings: {error:?}"));
                return FAILED;
            }
        };
        let Some(volume) = volume else {
            said(err, "supervise: the mappings record no volume");
            return FAILED;
        };
        let words = |incarnation, ended, status| {
            let words = Words {
                config: path.to_owned(),
                incarnation,
                ended,
                status: Some(status),
            };
            words.written()
        };
        let cell = StatusCell::default();
        let ended = supervise(Supervision {
            state: &config.state,
            volume,
            program: Program {
                path: program,
                words: &words,
                exited: &exited,
            },
            policy: POLICY,
            cell: &cell,
            stop,
            err: &mut *err,
        });
        let (status, line) = ended_as(&ended);
        if let Some(line) = line {
            said(err, format_args!("supervise: {line}"));
        }
        status
    }
}

/// The status of a supervision that ended `ended`, and the line that says why where it is no carried-out
/// stop.
pub(crate) fn ended_as(ended: &Result<Stopped, Failed>) -> (u8, Option<String>) {
    match ended {
        Ok(Stopped::Requested) => (STOPPED, None),
        Ok(Stopped::Last(code)) => {
            let line = format!(
                "the child ended with status {code}, the end of its store cycle: no next child is started, \
                 and the next start follows a reset"
            );
            (CYCLE, Some(line))
        }
        Err(failed) => (FAILED, Some(failed.to_string())),
    }
}

/// The word `status`: the newest start and the newest end of the record in the configuration's state
/// directory, on `out`.
pub(crate) fn status(words: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let (_, config) = match configured("status", words, err) {
        Ok(configured) => configured,
        Err(status) => return status,
    };
    match newest(&config.state) {
        Ok(reading) => {
            let _ = write!(out, "{reading}");
            STOPPED
        }
        Err(error) => {
            said(
                err,
                format_args!("status: the supervisor's record: {error}"),
            );
            FAILED
        }
    }
}

#[cfg(test)]
#[path = "supervise_tests.rs"]
mod tests;
