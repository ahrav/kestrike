use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::process::Child;
use std::time::Duration;

use super::held::{Held, held};
use super::lane::{Case, Error, Lane, failure};
use crate::environ::Environ;
use crate::hardware_host::{
    Clocks, Leader, Marked, POLL, group_alive, read, unmark_sentinel, write_custody_marker,
};
use crate::host_stop::{Delivered, Record};
use crate::json::{Integer, Object, Value};
use crate::process::{self, GroupStop, GroupStopped};
use crate::python;
use crate::test_run::{INTERRUPTED, start_leader};
use crate::text::{Text, text};

/// `Lane::end` uses `GRACE` for each grace period when it stops an exited leader's group and as the
/// timeout for reaping the leader.
const GRACE: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug)]
pub struct Start<'c> {
    pub argv: &'c [OsString],
    pub environ: &'c Environ,
    pub cwd: Option<&'c Path>,
    pub stdout: &'c Path,
    pub stderr: &'c Path,
}

/// Why [`Lane::supervise`] returned with the leader held unreaped.
#[derive(Clone, Debug, PartialEq)]
pub enum Ended {
    /// The leader exited with `status`, its exit code or the negated number of the signal that ended
    /// it; `descendants` is true if another group member remained after the leader exited.
    Exited { status: i32, descendants: bool },
    /// The lane stopped the case for the reason that the entry's `stop` holds.
    Stopped(Text),
    /// The role reached its kill point after becoming ready.
    Kill,
}

/// A started case: its child, held unreaped until [`Lane::end`] reaps it, and why it ended.
#[must_use = "the case's group stays unheld until the ending step runs"]
#[derive(Debug)]
pub struct Supervised {
    pub(super) child: Child,
    started: Option<u64>,
    ended: Result<Ended, Error>,
    closed: bool,
    pub(super) relayed: Vec<(std::path::PathBuf, u64)>,
}

impl Supervised {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Why the case ended, or the error that left it to the ending step.
    ///
    /// # Errors
    ///
    /// `Err` identifies the error that ended supervision after the child started.
    pub fn ended(&self) -> Result<&Ended, &Error> {
        self.ended.as_ref()
    }
}

impl<C: Clocks> Lane<'_, C> {
    /// `supervise` writes the sentinel `starting-<own pid>.json`. If it finds a recorded signal, it
    /// refuses to start the case. Otherwise, it starts the case through [`start_leader`] and writes
    /// the group's marker `<pgid>.json`, whose write removes the sentinel. `supervise` then reads the
    /// clock once and polls every [`POLL`] while the leader runs: it notes the readiness line, relays
    /// the observations, stops the case past its deadline or on a recorded signal, and returns at the
    /// role's kill point. After the leader exits, `supervise` checks readiness and relays observations
    /// once more, then checks whether another group member remains. Every return of a started case
    /// holds the leader unreaped.
    ///
    /// If the census or marker write fails, `supervise` keeps the sentinel. If the entry holds no
    /// `custody`, the failure's sentence becomes the role's first failure, and the case continues. If
    /// [`failure`] classifies an observer error as a failure, `supervise` sets the entry's `stop` to
    /// `observer failure: <error>` and records a sentence that names the error as the role's first
    /// failure.
    ///
    /// # Errors
    ///
    /// If the sentinel write fails, `supervise` returns [`Error::Refused`] with code [`REJECTED`]. If
    /// `supervise` finds a recorded signal after writing the sentinel, it removes the sentinel and
    /// returns [`Error::Refused`] with code [`INTERRUPTED`]. Where [`start_leader`] refuses or the
    /// spawn fails, `supervise` removes the sentinel and returns [`Error::Start`] or
    /// [`Error::Unstarted`]. A case started by this lane and not yet passed to [`Lane::end`] refuses
    /// the call with code [`REJECTED`] before the sentinel, whose name the two cases would share.
    pub fn supervise(
        &mut self,
        case: &Case,
        entry: &mut Object,
        start: &Start<'_>,
    ) -> Result<Supervised, Error> {
        if self.running.is_some() {
            let running = " cannot start while another case of its lane runs";
            return Err(Error::refused(text!(&case.id, running)));
        }
        let own = std::process::id();
        let sentinel = format!("starting-{own}");
        let mut record = Object::new();
        record.insert("pgid", Value::Null);
        record.insert("supervisor", Value::Integer(Integer::from(u64::from(own))));
        record.insert("episode", Value::String(Text::from_os(&self.role.episode)));
        record.insert("profile", Value::String(self.role.profile.clone()));
        record.insert("role", Value::String(self.role.name.clone()));
        record.insert("case", Value::String(case.id.clone()));
        let starting = text!(
            "unknown: ",
            &case.id,
            " was starting when its supervisor ended"
        );
        record.insert("custody", Value::String(starting));
        if let Err(error) = write_custody_marker(&self.directory, &sentinel, &record, &self.boot) {
            return Err(Error::refused(text!(
                &case.id,
                "'s custody sentinel could not be written under ",
                &self.directory,
                ": ",
                &error.sentence()
            )));
        }
        if let Some(signal) = self.interrupt.recorded() {
            unmark_sentinel(&self.directory, &sentinel);
            return Err(Error::Refused {
                code: INTERRUPTED,
                reason: text!(
                    "interrupted by signal ",
                    signal,
                    " before ",
                    &case.id,
                    " started"
                ),
            });
        }
        let started = start_leader(
            start.argv,
            start.stdout,
            start.stderr,
            start.cwd,
            start.environ,
        );
        let child = match started {
            Ok(Ok(child)) => child,
            Ok(Err(error)) => {
                unmark_sentinel(&self.directory, &sentinel);
                return Err(Error::Unstarted(error));
            }
            Err(stop) => {
                unmark_sentinel(&self.directory, &sentinel);
                return Err(Error::Start(stop));
            }
        };
        self.running = Some(child.id());
        let pid = child.id().to_string();
        let running = text!(
            "running: process group ",
            &pid,
            " started ",
            &case.id,
            "; its supervisor has not recorded an end"
        );
        let marked = self.custody.mark_custody(child.id(), entry, Some(&running));
        match &marked {
            Ok(Marked::Written) => unmark_sentinel(&self.directory, &sentinel),
            Ok(Marked::Failed(failure)) => self.fail(failure.clone()),
            Ok(Marked::Noted) | Err(_) => {}
        }
        let started = self.clocks.monotonic_ns().map_err(Error::Clock);
        let at = started.as_ref().ok().copied();
        let mut relayed = vec![(start.stdout.to_owned(), 0)];
        if start.stderr != start.stdout {
            relayed.push((start.stderr.to_owned(), 0));
        }
        let ended = match (marked, started) {
            (Err(error), _) => Err(Error::Custody(error)),
            (Ok(_), Err(error)) => Err(error),
            (Ok(_), Ok(started)) => self.watch(case, entry, &child, start, started, &mut relayed),
        };
        Ok(Supervised {
            child,
            started: at,
            ended,
            closed: false,
            relayed,
        })
    }

    fn watch(
        &mut self,
        case: &Case,
        entry: &mut Object,
        child: &Child,
        start: &Start<'_>,
        started: u64,
        relayed: &mut [(std::path::PathBuf, u64)],
    ) -> Result<Ended, Error> {
        let mut ready_at = None;
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        loop {
            match held(child.id()).map_err(Error::Process)? {
                Held::Running => {}
                Held::Ended(status) => {
                    self.note_ready(case, entry, start, &mut ready_at)?;
                    self.note_observations(case, entry, relayed)?;
                    let descendants = self.survivors(child, entry)?;
                    return Ok(Ended::Exited {
                        status,
                        descendants,
                    });
                }
                Held::Gone => {
                    return Err(Error::Process(io::Error::from_raw_os_error(libc::ECHILD)));
                }
            }
            let stop = match self.note_ready(case, entry, start, &mut ready_at)? {
                Some(stop) => Some(stop),
                None => self.note_observations(case, entry, relayed)?,
            };
            if let Some(stop) = stop {
                return Ok(Ended::Stopped(stop));
            }
            let now = self.clocks.monotonic_ns().map_err(Error::Clock)?;
            let reason = if seconds(now, started) > case.deadline {
                Some(Text::from("deadline"))
            } else {
                self.interrupt
                    .recorded()
                    .map(|signal| text!("lane signal ", signal))
            };
            if let Some(reason) = reason {
                entry.insert("stop", Value::String(reason.clone()));
                return Ok(Ended::Stopped(reason));
            }
            if let (Some(kill), Some(ready_at)) = (self.role.kill, ready_at) {
                let now = self.clocks.monotonic_ns().map_err(Error::Clock)?;
                if seconds(now, ready_at) >= kill {
                    return Ok(Ended::Kill);
                }
            }
            self.clocks.sleep(&mut record, POLL).map_err(Error::Sleep)?;
        }
    }

    /// `note_ready` appends a `ready` event with `case.id` in the `case` field when the role's
    /// readiness string occurs in the stripped stdout text followed by the stderr text and `entry`
    /// lacks a `ready` key. The entry stores the returned event or `null` under `ready`. After the
    /// append succeeds, `note_ready` reads the monotonic clock and stores the reading in `ready_at`.
    /// It returns `Ok(Some(stop))` when `failure(&error)` is true and propagates other append errors
    /// as `Error::Observer`.
    fn note_ready(
        &mut self,
        case: &Case,
        entry: &mut Object,
        start: &Start<'_>,
        ready_at: &mut Option<u64>,
    ) -> Result<Option<Text>, Error> {
        let Some(ready) = &self.role.ready else {
            return Ok(None);
        };
        if entry.get("ready").is_some() {
            return Ok(None);
        }
        let mut output = read(start.stdout).unwrap_or_default();
        output.push_text(&read(start.stderr).unwrap_or_default());
        if !output.contains(ready) {
            return Ok(None);
        }
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut fields = Object::new();
        fields.insert("case", Value::String(case.id.clone()));
        match self
            .observer
            .append(&mut self.clocks, &mut record, "ready", fields)
        {
            Ok(event) => entry.insert("ready", event.map_or(Value::Null, Value::Object)),
            Err(error) if failure(&error) => {
                return Ok(Some(self.observer_failure(
                    case,
                    entry,
                    "its readiness",
                    &error,
                )));
            }
            Err(error) => return Err(Error::Observer(error)),
        }
        *ready_at = Some(self.clocks.monotonic_ns().map_err(Error::Clock)?);
        Ok(None)
    }

    fn note_observations(
        &mut self,
        case: &Case,
        entry: &mut Object,
        relayed: &mut [(std::path::PathBuf, u64)],
    ) -> Result<Option<Text>, Error> {
        match self.relay(case, entry, relayed) {
            Ok(()) => Ok(None),
            Err(Error::Observer(error)) if failure(&error) => Ok(Some(self.observer_failure(
                case,
                entry,
                "an observation",
                &error,
            ))),
            Err(error) => Err(error),
        }
    }

    fn observer_failure(
        &mut self,
        case: &Case,
        entry: &mut Object,
        what: &str,
        error: &dyn std::fmt::Display,
    ) -> Text {
        let error = error.to_string();
        self.fail(text!(&case.id, " could not record ", what, ": ", &error));
        let stop = text!("observer failure: ", &error);
        entry.insert("stop", Value::String(stop.clone()));
        stop
    }

    pub(super) fn survivors(&self, child: &Child, entry: &mut Object) -> Result<bool, Error> {
        let leader = Leader::new(child).map_err(Error::Custody)?;
        let alive = group_alive(&leader, &self.proc).map_err(Error::Processes)?;
        if alive {
            let left = Text::from("left running after the case exited");
            entry.insert("descendants", Value::String(left));
        }
        Ok(alive)
    }

    /// When the monotonic clock read succeeds and `supervised.started` is `Some`, `end` records the
    /// elapsed `seconds`, rounded to three places, before the first cleanup step. For a group the
    /// lane does not hold: a leader that runs, or whose state cannot be read, prompts `end` to set
    /// `stop` to `lane error` if the key is absent and call `hold` on the child. An exited leader
    /// whose group contains another member, or whose group check fails, also triggers a call to
    /// `hold`. Where a `hold` succeeds and finds the group gone, and where the group check finds no
    /// member beside an exited leader, `end` calls `reaped` to reap the leader. A second call on the
    /// same `supervised` does nothing.
    ///
    /// # Errors
    ///
    /// `end` attempts the applicable cleanup steps before it returns an error. A clock error takes
    /// precedence over cleanup errors, and a failed state read or group check over a later `hold` or
    /// stop error. A failed `hold` ends cleanup for the group. A leader that another waiter reaped
    /// gives `ECHILD`.
    pub fn end(&mut self, supervised: &mut Supervised, entry: &mut Object) -> Result<(), Error> {
        if supervised.closed {
            return Ok(());
        }
        supervised.closed = true;
        let pid = supervised.child.id();
        if self.running == Some(pid) {
            self.running = None;
        }
        let now = self.clocks.monotonic_ns().map_err(Error::Clock);
        if let (Ok(now), Some(started)) = (&now, supervised.started) {
            let seconds = Value::Float(seconds(*now, started));
            entry.insert("seconds", python::round(&seconds, 3).unwrap_or(seconds));
        }
        let ended = if self.holds(pid) {
            Ok(())
        } else {
            match held(pid) {
                Ok(Held::Gone) => Err(Error::Process(io::Error::from_raw_os_error(libc::ECHILD))),
                Ok(Held::Ended(_)) => self.reap(&mut supervised.child, entry),
                state => {
                    if entry.get("stop").is_none() {
                        entry.insert("stop", Value::String(Text::from("lane error")));
                    }
                    let hold = self.hold(&supervised.child, entry);
                    let gone = if hold.is_ok() && !self.holds(pid) {
                        reaped(&mut supervised.child)
                    } else {
                        Ok(())
                    };
                    state.map(drop).map_err(Error::Process).and(hold).and(gone)
                }
            }
        };
        now.map(drop).and(ended)
    }

    pub(super) fn holds(&self, pid: u32) -> bool {
        self.held.iter().any(|(group, _)| *group == pid)
    }

    pub(super) fn hold(&mut self, child: &Child, entry: &mut Object) -> Result<(), Error> {
        let leader = Leader::new(child).map_err(Error::Custody)?;
        self.custody
            .hold(&leader, entry, &mut self.held, &mut self.clocks)
            .map_err(Error::Custody)
    }

    /// `reap` reaps an exited leader whose group [`group_alive`] finds empty. Where the group holds
    /// another member or cannot be read, `reap` holds it, and reaps the leader only where that hold
    /// finds the group gone.
    fn reap(&mut self, child: &mut Child, entry: &mut Object) -> Result<(), Error> {
        let alive = {
            let leader = Leader::new(child).map_err(Error::Custody)?;
            group_alive(&leader, &self.proc).map_err(Error::Processes)
        };
        if !matches!(alive, Ok(false)) {
            let hold = self.hold(child, entry);
            if hold.is_err() || self.holds(child.id()) {
                return alive.map(drop).and(hold);
            }
        }
        let stopped = reaped(child);
        alive.map(drop).and(stopped)
    }
}

fn reaped(child: &mut Child) -> Result<(), Error> {
    match process::stop_group(child, &stop()) {
        Ok(GroupStopped::Running) => Err(Error::Process(io::Error::other(
            "the case's leader outlived the stop of its group",
        ))),
        Ok(GroupStopped::Reaped(_) | GroupStopped::ReapedElsewhere) => Ok(()),
        Err(error) => Err(Error::Process(error)),
    }
}

fn stop() -> GroupStop<'static> {
    GroupStop::new(GRACE, None, Some(GRACE), POLL).with_second_grace()
}

/// `seconds` converts the nanoseconds from `earlier` to `now` to seconds. When `now < earlier`,
/// `seconds` returns zero.
fn seconds(now: u64, earlier: u64) -> f64 {
    Duration::from_nanos(now.saturating_sub(earlier)).as_secs_f64()
}

#[cfg(test)]
#[path = "supervise_tests.rs"]
mod tests;
