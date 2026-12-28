//! The lab build's four words of the exercise on a lab host pair: `start`, `kill`, `supervised-restart` and
//! `stop`. Each acts on one volume's supervised owner through its unit and its supervisor's record, and
//! each is a thin caller: the bind command's run, the kill and the record's read are functions of the
//! kernel crate (`kestrike::bind::supervise`), and the unit is asked through the bind tree's tool runner.
//! No word constructs a gate, opens a device or takes the owner lock, and none starts an owner: the unit's
//! supervisor does.
//!
//! - `start --config FILE -- BIND-PROGRAM [WORD...]`: it runs the bind command once, prints
//!   `bind status=N line=...` with the command's status and the first line of its standard output, asks
//!   the unit to start where that status is 0, and ends at 0 once the supervisor's record shows its newest
//!   child at the phase `Serving`. It gives that wait no bound of its own: a child that ends short is
//!   followed by the supervisor's next one, which can be the one that serves, so the word ends short only
//!   where the unit reads `inactive` or `failed`, and its caller's deadline bounds it otherwise.
//! - `kill --config FILE`: it sends `SIGKILL` to the record's newest child alone, through a descriptor
//!   held to the process ID, the start tick and the command line that the record states of it, and prints
//!   the note of the kill, which stands in the state directory's kill file as well.
//! - `supervised-restart --config FILE`: it starts nothing. Behind a kill it waits until the record shows
//!   the killed child's end by signal 9 and a child started behind it at the phase `Serving`, and prints
//!   the times of the restart on one line. Where no kill file names a child of the record, as in a run
//!   that sends no kill, it waits until the newest child serves and prints that child.
//! - `stop --config FILE`: it asks the unit to stop and ends at 0 once the unit reads `inactive`, inside a
//!   stated bound. It releases nothing: the volume's binding stays as `start` left it.
//!
//! What the words keep:
//!
//! - WORDS-RUN-NOTHING-REFUSED: a command line that is none of the four forms, a FILE that is no
//!   configuration of a unit, a BIND-PROGRAM that is no absolute path and a configuration that is refused
//!   each end the word at status 2 with nothing run: no bind command, no request of the unit, no signal.
//! - UNIT-BY-ITS-FILE: `start` and `stop` act on the unit `kestrike-owner@<i>.service` whose `ExecStart`
//!   reads `FILE`: `FILE` is `<i>.conf` in the unit's configuration directory, and `<i>` is its stem.
//! - BIND-AHEAD-OF-THE-UNIT: the unit is asked for only behind a bind command that ended at status 0. The
//!   bind command takes this command's environment, working directory and standard error, as the bind
//!   runbook runs the bind from its operator's shell, and it is the caller's whole command: the word adds
//!   no word to it and searches no path for it.
//! - REPORTS-OR-NO-ZERO: each word's report is one line on standard output, and a word whose report that
//!   stream refused ends at status 1 with a line that says so.
//! - TIMES-OF-THE-RECORD: every time `supervised-restart` prints is a reading of the owner host's boot
//!   clock in microseconds: the two readings the kill took around its signal, and the times of lines of
//!   the supervisor's record. The record holds a `status` line for a child's first status and for each
//!   change of its phase, and none for a status of a period, so `last_status_us` is the time of the ended
//!   child's last change of phase and no time of its last status period.
//!
//! The statuses, one table for the four words: [`DONE`]; [`FAILED`] for a word that ended short behind a
//! configuration it accepted; [`REFUSED`] for a command line or a configuration that is refused;
//! [`UNBOUND`] for a `start` whose bind command ended at another status than 0; and [`STANDING`] for a
//! `stop` whose unit did not read `inactive` inside the bound.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitStatus;
use std::time::Duration;

use kestrike::bind::supervise::{Run, Unkilled, Waited, kill, killed, ran, standing};
use kestrike::bind::{Kernel, SysfsKernel, pause};
use kestrike::failover::report::Phase;
use kestrike::host::config::Config;

use crate::supervise::{loaded, said};

/// The word did what its form states.
pub(crate) const DONE: u8 = 0;
/// The word ended short behind a configuration it accepted.
pub(crate) const FAILED: u8 = 1;
/// The command line or the configuration is refused, and nothing was run.
pub(crate) const REFUSED: u8 = 2;
/// `start`: the bind command ended at another status than 0, and the unit was not asked for.
pub(crate) const UNBOUND: u8 = 3;
/// `stop`: the unit did not read `inactive` inside the bound of the word's wait.
pub(crate) const STANDING: u8 = 4;

/// The four command lines this module answers, and what each line of them leaves to say.
pub(crate) const USAGE: &str = "\
usage: kestrike-owner start --config FILE -- BIND-PROGRAM [WORD...]
       kestrike-owner kill --config FILE
       kestrike-owner supervised-restart --config FILE
       kestrike-owner stop --config FILE
start and stop take FILE as /etc/kestrike-owner/<i>.conf and act on the unit kestrike-owner@<i>.service.
start runs BIND-PROGRAM, an absolute path, with its WORDs, once, with this command's environment, working \
directory and standard error, as the bind runbook runs the bind from its operator's shell; it prints \
`bind status=N line=<the program's first output line>` and asks for the unit only behind status 0.
supervised-restart prints times of this host's boot clock in microseconds; last_status_us is the time of \
the ended incarnation's last change of phase in the supervisor's record, and no time of its last status \
period.
stop waits for the unit to read inactive through 360 looks a quarter of a second apart.
statuses: 0 done; 1 ended short; 2 the command line or the configuration is refused, and nothing was run; \
3 start: the bind command's status was not 0, and the unit was not asked for; 4 stop: the unit did not \
read inactive inside its bound.";

/// The directory the unit `kestrike-owner@.service` reads its instances' configurations from.
const UNITS: &str = "/etc/kestrike-owner";
/// The wait between two looks at the record or at the unit.
const LOOK: Duration = Duration::from_millis(250);
/// The most looks `stop` takes at its unit, 90 s of waits: the unit's stop timeout twice, which the
/// service manager can take to end a supervisor that does not end on its `SIGTERM`, and ten seconds.
const STOP_LOOKS: u32 = 360;

/// The number of `SIGKILL`, as an `end` line of the supervisor's record states the signal that ended a
/// child.
const SIGKILL: i32 = 9;

/// A command line of one of the four forms: the word it opens with and, for `start`, the bind command.
enum Asked<'w> {
    Start(&'w OsStr, &'w [OsString]),
    Kill,
    Restarted,
    Stop,
}

/// The run of a bind command: the program and its words in, and its exit status and the first line of its
/// standard output back, or the error of a program that did not start.
pub(crate) type Bind<'a> = &'a dyn Fn(&OsStr, &[OsString]) -> io::Result<(ExitStatus, Vec<u8>)>;

/// What a word reads and does beside its files: the unit's configuration directory, the run of
/// `systemctl` with its words, which returns that program's standard output, the run of the bind command,
/// the wait between two looks, and the two streams it prints to. The process's own invocation gives the
/// bind tree's tool runner, the kernel crate's run of a bind command and its pause.
pub(crate) struct Exercise<'a> {
    pub(crate) units: &'a Path,
    pub(crate) systemctl: &'a dyn Fn(&[&str]) -> io::Result<String>,
    pub(crate) bind: Bind<'a>,
    pub(crate) pause: &'a dyn Fn(Duration) -> io::Result<()>,
    pub(crate) out: &'a mut dyn Write,
    pub(crate) err: &'a mut dyn Write,
}

/// The process's own invocation, whose words behind its name are `words`: the status of one of the four
/// words, or `None` where the first word is none of them.
pub(crate) fn invoked(words: &[OsString]) -> Option<u8> {
    let (mut out, mut err) = (io::stdout(), io::stderr());
    let mut exercise = Exercise {
        units: Path::new(UNITS),
        systemctl: &|words| SysfsKernel.run("systemctl", words, ""),
        bind: &ran,
        pause: &pause,
        out: &mut out,
        err: &mut err,
    };
    exercise.invoked(words)
}

/// The child of `runs` that serves: the newest one, where the record shows no end of it and its last
/// `status` line is of the phase `Serving`.
fn serving(runs: &[Run]) -> Option<&Run> {
    let newest = runs.last()?;
    (newest.end.is_none() && newest.phase == Some(Phase::Serving)).then_some(newest)
}

/// A time of the record that a child may not have, as the report prints it.
fn time(at_us: Option<u64>) -> String {
    at_us.map_or_else(|| "none".to_owned(), |at_us| at_us.to_string())
}

impl Exercise<'_> {
    /// The status of the word `words` name, or `None` where their first word is none of the four
    /// (WORDS-RUN-NOTHING-REFUSED).
    pub(crate) fn invoked(&mut self, words: &[OsString]) -> Option<u8> {
        let (word, rest) = words.split_first()?;
        let word = word.to_str()?;
        let (asked, file) = match (word, rest) {
            ("start", [flag, file, dashes, program, words @ ..])
                if flag == "--config" && dashes == "--" && Path::new(program).is_absolute() =>
            {
                (Asked::Start(program, words), file)
            }
            ("kill", [flag, file]) if flag == "--config" => (Asked::Kill, file),
            ("supervised-restart", [flag, file]) if flag == "--config" => (Asked::Restarted, file),
            ("stop", [flag, file]) if flag == "--config" => (Asked::Stop, file),
            ("start" | "kill" | "supervised-restart" | "stop", _) => {
                let _ = writeln!(self.err, "{USAGE}");
                return Some(REFUSED);
            }
            _ => return None,
        };
        let file = Path::new(file);
        let config = |err: &mut dyn Write| loaded(word, file, err).map(|(_, config)| config);
        Some(match asked {
            Asked::Start(program, words) => match self.placed(word, file) {
                Ok((unit, config)) => self.start(&config, &unit, program, words),
                Err(status) => status,
            },
            Asked::Stop => match self.placed(word, file) {
                Ok((unit, _)) => self.stop(&unit),
                Err(status) => status,
            },
            Asked::Kill => match config(self.err) {
                Ok(config) => self.kill(&config),
                Err(status) => status,
            },
            Asked::Restarted => match config(self.err) {
                Ok(config) => self.restarted(&config),
                Err(status) => status,
            },
        })
    }

    /// The unit of the configuration `file` and that configuration, for `word`, which acts on the unit;
    /// or the status of the refusal behind the line that says so. The unit's name is read from the path's
    /// text alone, ahead of the configuration's load.
    fn placed(&mut self, word: &str, file: &Path) -> Result<(String, Config), u8> {
        let Some(unit) = self.unit(file) else {
            let units = self.units.display();
            let line = format!(
                "the configuration is refused: FILE is no <i>.conf of {units} whose stem names the \
                 unit kestrike-owner@<i>.service in letters, digits, `-`, `_` and `.`"
            );
            return Err(self.ended(word, REFUSED, line));
        };
        let (_, config) = loaded(word, file, self.err)?;
        Ok((unit, config))
    }

    /// The unit whose `ExecStart` reads the configuration `file` (UNIT-BY-ITS-FILE), or `None` for a file
    /// that is no `<i>.conf` of the unit's configuration directory, by its text.
    fn unit(&self, file: &Path) -> Option<String> {
        let named =
            file.parent() == Some(self.units) && file.extension() == Some(OsStr::new("conf"));
        let instance = file.file_stem()?.to_str().filter(|_| named)?;
        let spelled = |letter: char| letter.is_ascii_alphanumeric() || "-_.".contains(letter);
        (!instance.is_empty() && instance.chars().all(spelled))
            .then(|| format!("kestrike-owner@{instance}.service"))
    }

    /// Prints `line` on the error stream as `word`'s last word to its operator and returns `status`. A
    /// stream that refuses the line changes no status.
    fn ended(&mut self, word: &str, status: u8, line: impl std::fmt::Display) -> u8 {
        said(self.err, format_args!("{word}: {line}"));
        status
    }

    /// Prints `line`, a report of `word`, on standard output, whole in one call, and returns `status`; or
    /// the status of a word whose report that stream refused (REPORTS-OR-NO-ZERO).
    fn told(&mut self, word: &str, status: u8, line: impl std::fmt::Display) -> u8 {
        let written = self.out.write_all(format!("{line}\n").as_bytes());
        match written.and_then(|()| self.out.flush()) {
            Ok(()) => status,
            Err(error) => self.ended(
                word,
                FAILED,
                format_args!("standard output refused the report: {error}"),
            ),
        }
    }

    /// What the service manager reads as the active state of `unit`.
    fn state(&self, unit: &str) -> io::Result<String> {
        let shown = (self.systemctl)(&["show", "--property=ActiveState", "--value", unit])?;
        Ok(shown.trim().to_owned())
    }

    fn start(&mut self, config: &Config, unit: &str, program: &OsStr, words: &[OsString]) -> u8 {
        let (status, line) = match (self.bind)(program, words) {
            Ok(ran) => ran,
            Err(error) => {
                return self.ended("start", FAILED, format_args!("the bind command: {error}"));
            }
        };
        let line = String::from_utf8_lossy(&line);
        let report = match status.code() {
            Some(code) => format!("bind status={code} line={line}"),
            None => format!("bind status=signal line={line}"),
        };
        if self.told("start", DONE, report) != DONE {
            return FAILED;
        }
        if status.code() != Some(0) {
            let line = "the bind command's status is not 0, and the unit is not asked for";
            return self.ended("start", UNBOUND, line);
        }
        if let Err(error) = (self.systemctl)(&["start", unit]) {
            return self.ended("start", FAILED, format_args!("the unit {unit}: {error}"));
        }
        loop {
            // A supervisor that has not made its record yet has started no child.
            let runs = match standing(&config.state) {
                Ok(runs) => runs,
                Err(absent) if absent.kind() == io::ErrorKind::NotFound => Vec::new(),
                Err(error) => {
                    let line = format_args!("the supervisor's record: {error}");
                    return self.ended("start", FAILED, line);
                }
            };
            if let Some(run) = serving(&runs) {
                let (volume, incarnation) =
                    (run.start.volume.as_str(), run.start.incarnation.get());
                let serving_us = time(run.serving_us);
                let report = format!(
                    "start volume={volume} incarnation={incarnation} serving_us={serving_us}"
                );
                return self.told("start", DONE, report);
            }
            match self.state(unit) {
                Ok(state) if state == "inactive" || state == "failed" => {
                    let line = format!(
                        "the unit {unit} reads {state}, and the supervisor's record shows no child \
                         that serves"
                    );
                    return self.ended("start", FAILED, line);
                }
                Ok(_) => {}
                Err(error) => {
                    return self.ended("start", FAILED, format_args!("the unit {unit}: {error}"));
                }
            }
            if let Err(error) = (self.pause)(LOOK) {
                return self.ended("start", FAILED, format_args!("the wait: {error}"));
            }
        }
    }

    fn kill(&mut self, config: &Config) -> u8 {
        match kill(&config.state) {
            Ok(killed) => self.told("kill", DONE, killed),
            // The signal was sent: the note goes to standard output as it would have, and the word ends
            // short, since no kill file holds it for `supervised-restart`.
            Err(unkilled @ Unkilled::Note(killed, _)) => {
                let _ = self.told("kill", FAILED, killed);
                self.ended("kill", FAILED, unkilled)
            }
            Err(unkilled) => self.ended("kill", FAILED, unkilled),
        }
    }

    fn restarted(&mut self, config: &Config) -> u8 {
        let word = "supervised-restart";
        let note = match killed(&config.state) {
            Ok(note) => note,
            Err(error) => return self.ended(word, FAILED, format_args!("the kill file: {error}")),
        };
        loop {
            let runs = match standing(&config.state) {
                Ok(runs) => runs,
                Err(error) => {
                    let line = format_args!("the supervisor's record: {error}");
                    return self.ended(word, FAILED, line);
                }
            };
            // A note that names no child of this record is an earlier cycle's, whose record a reset
            // emptied: this cycle sent no kill.
            let named =
                note.and_then(|note| Some((note, runs.iter().rposition(|run| note.names(run))?)));
            let Some((note, at)) = named else {
                if let Some(run) = serving(&runs) {
                    let (volume, serving) =
                        (run.start.volume.as_str(), run.start.incarnation.get());
                    return self.told(
                        word,
                        DONE,
                        format!("{word} volume={volume} serving={serving}"),
                    );
                }
                if let Err(error) = (self.pause)(LOOK) {
                    return self.ended(word, FAILED, format_args!("the wait: {error}"));
                }
                continue;
            };
            let (ended, later) = (&runs[at], &runs[at + 1..]);
            if let Some(end) = &ended.end {
                if end.waited != Waited::Signal(SIGKILL) {
                    let line = format!(
                        "the record shows the end of incarnation {} as {:?}, and no end by signal 9",
                        note.incarnation.get(),
                        end.waited
                    );
                    return self.ended(word, FAILED, line);
                }
                if let Some(successor) = later.iter().find(|run| run.serving_us.is_some()) {
                    let volume = note.volume.as_str();
                    let (killed, next) =
                        (note.incarnation.get(), successor.start.incarnation.get());
                    let (before_us, after_us, end_us) = (note.before_us, note.after_us, end.at_us);
                    let (started_us, serving_us) =
                        (successor.start.at_us, time(successor.serving_us));
                    let last = time(ended.statuses.map(|(_, last)| last));
                    let first = later
                        .iter()
                        .find_map(|run| run.statuses.map(|(first, _)| first));
                    let first = time(first);
                    let report = format!(
                        "{word} volume={volume} killed={killed} successor={next} \
                         signal_sent_us={before_us}..{after_us} end_seen_us={end_us} \
                         started_us={started_us} serving_us={serving_us} last_status_us={last} \
                         first_status_us={first}"
                    );
                    return self.told(word, DONE, report);
                }
            }
            if let Err(error) = (self.pause)(LOOK) {
                return self.ended(word, FAILED, format_args!("the wait: {error}"));
            }
        }
    }

    fn stop(&mut self, unit: &str) -> u8 {
        if let Err(error) = (self.systemctl)(&["stop", "--no-block", unit]) {
            return self.ended("stop", FAILED, format_args!("the unit {unit}: {error}"));
        }
        let mut state = String::new();
        for _ in 0..STOP_LOOKS {
            state = match self.state(unit) {
                Ok(state) => state,
                Err(error) => {
                    return self.ended("stop", FAILED, format_args!("the unit {unit}: {error}"));
                }
            };
            match state.as_str() {
                "inactive" => return self.told("stop", DONE, format!("stop unit={unit} inactive")),
                // A failed unit reads inactive at no later look.
                "failed" => break,
                _ => {}
            }
            if let Err(error) = (self.pause)(LOOK) {
                return self.ended("stop", FAILED, format_args!("the wait: {error}"));
            }
        }
        let line = format!("the unit {unit} reads {state} and not inactive");
        self.ended("stop", STANDING, line)
    }
}
