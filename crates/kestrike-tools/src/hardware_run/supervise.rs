use std::any::Any;
use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::Duration;

use super::held::{Held, held};
use super::lane::{Case, Error, Lane, failure};
use crate::environ::Environ;
use crate::hardware_host::{
    Clocks, GroupSignal, Leader, Marked, POLL, group_alive, read, send, unmark_sentinel,
    write_custody_marker,
};
use crate::hardware_lane::STOP_SECONDS;
use crate::host_stop::{Delivered, Record};
use crate::json::{Integer, Object, Value};
use crate::paths::pure_bytes;
use crate::python;
use crate::test_run::{INTERRUPTED, REJECTED, start_leader};
use crate::text::{Text, text};

/// [`Lane::end`] measures the reap timeout `REAP` on the lane's clock.
const REAP: Duration = Duration::from_secs(10);

/// The shared start truncates `stdout` before `stderr`.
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
    /// The entry's `stop` gives the reason supervision ended. `supervise` leaves the group's handling
    /// to [`Lane::end`].
    Stopped(Text),
    /// The role reached its kill point after becoming ready.
    Kill,
}

/// `Supervised` holds the leader unreaped for [`Lane::end`]. Dropping it before [`Lane::end`] leaves
/// the group's marker or the sentinel in place and its lane's case open.
#[must_use = "the case's group stays unheld until the ending step runs"]
#[derive(Debug)]
pub struct Supervised {
    pub(super) child: Child,
    started: Option<u64>,
    ended: Result<Ended, Error>,
    ending: Ending,
    lane: u64,
    pub(super) relayed: Vec<(PathBuf, u64)>,
    pub(super) stepped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    Open,
    Passed,
    Failed,
}

impl Supervised {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub(super) fn open_in(&self, lane: u64) -> bool {
        self.lane == lane && self.ending == Ending::Open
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
    /// refuses to start the case. Otherwise, it starts the case through the crate's `start_leader`
    /// and writes the group's marker `<pgid>.json`, whose write removes the sentinel. `supervise` then
    /// reads the clock once and polls every [`POLL`] while the leader runs: it notes the readiness
    /// line, relays the observations, sets the entry's `stop` to `deadline` past the case's deadline
    /// or to `lane signal <n>` on a recorded signal and returns, and returns at the role's kill point;
    /// [`Lane::end`] handles group signaling. After the leader exits, `supervise` checks readiness
    /// and relays observations once more, then checks whether another group member remains. Every
    /// return of a started case holds the leader unreaped. After the child starts, `supervise` catches
    /// supervision panics, keeps the leader unreaped, and reports the panic as [`Error::Panicked`] in
    /// [`Supervised::ended`].
    ///
    /// The caller passes the case's receipt entry, whose `id` the group's marker records as its
    /// `case`; an entry without `id` fails the marker, and the started case goes to the ending step
    /// unwatched. If the census or marker write fails, `supervise` keeps the sentinel. If the entry
    /// holds no `custody`, the failure's sentence becomes the role's first failure, and the case
    /// continues. An observer error of the directory, the open, the lock, a held lock, the clock, the
    /// read, the node name or the write sets the entry's `stop` to `observer failure: <error>` and
    /// records a sentence that names the error as the role's first failure.
    ///
    /// # Errors
    ///
    /// If the sentinel write fails, `supervise` returns [`Error::Refused`] with code [`REJECTED`]. If
    /// `supervise` finds a recorded signal after writing the sentinel, it removes the sentinel and
    /// returns [`Error::Refused`] with code [`INTERRUPTED`]. Where the shared start refuses or the
    /// spawn fails, `supervise` removes the sentinel and returns [`Error::Start`] or
    /// [`Error::Unstarted`]. Until the lane's last case passes its [`Lane::end`], or while
    /// the sentinel stands as the only guard of a group whose leader the ending step left unreaped,
    /// `supervise` refuses with code [`REJECTED`] before it writes the sentinel, whose name the two
    /// cases share.
    pub fn supervise(
        &mut self,
        case: &Case,
        entry: &mut Object,
        start: &Start<'_>,
    ) -> Result<Supervised, Error> {
        if self.running.is_some() {
            let busy = " cannot start while another case of its lane runs";
            return Err(Error::refused(text!(&case.id, busy)));
        }
        if self.guarded.is_some() {
            let sentinel_stands =
                " cannot start while the custody sentinel guards an earlier case's group";
            return Err(Error::refused(text!(&case.id, sentinel_stands)));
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
        let child = match self.start_case(case, start) {
            Ok(child) => child,
            Err(error) => {
                unmark_sentinel(&self.directory, &sentinel);
                return Err(error);
            }
        };
        self.running = Some(child.id());
        let mut relayed = streams(start);
        let mut started = None;
        let after = std::panic::catch_unwind(AssertUnwindSafe(|| {
            self.mark_and_watch(
                case,
                entry,
                &child,
                start,
                &sentinel,
                &mut started,
                &mut relayed,
            )
        }));
        let ended = after.unwrap_or_else(|payload| Err(panicked(payload)));
        Ok(Supervised {
            child,
            started,
            ended,
            ending: Ending::Open,
            lane: self.id,
            relayed,
            stepped: false,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn mark_and_watch(
        &mut self,
        case: &Case,
        entry: &mut Object,
        child: &Child,
        start: &Start<'_>,
        sentinel: &str,
        started_at: &mut Option<u64>,
        relayed: &mut [(PathBuf, u64)],
    ) -> Result<Ended, Error> {
        let pid = child.id().to_string();
        let custody_text = text!(
            "running: process group ",
            &pid,
            " started ",
            &case.id,
            "; its supervisor has not recorded an end"
        );
        let marked = self
            .custody
            .mark_custody(child.id(), entry, Some(&custody_text));
        match &marked {
            Ok(Marked::Written) => unmark_sentinel(&self.directory, sentinel),
            Ok(Marked::Failed(reason)) => {
                self.guarded = Some(child.id());
                self.fail(reason.clone());
            }
            Ok(Marked::Noted) | Err(_) => self.guarded = Some(child.id()),
        }
        let clock = self.clocks.monotonic_ns().map_err(Error::Clock);
        *started_at = clock.as_ref().ok().copied();
        match (marked, clock) {
            (Err(error), _) => Err(Error::Custody(error)),
            (Ok(_), Err(error)) => Err(error),
            (Ok(_), Ok(started)) => self.watch(case, entry, child, start, started, relayed),
        }
    }

    fn start_case(&self, case: &Case, start: &Start<'_>) -> Result<Child, Error> {
        if let Some(signal) = self.interrupt.recorded() {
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
        match start_leader(
            start.argv,
            start.stdout,
            start.stderr,
            start.cwd,
            start.environ,
        ) {
            Ok(Ok(child)) => Ok(child),
            Ok(Err(error)) => Err(Error::Unstarted(error)),
            Err(stop) => Err(Error::Start(stop)),
        }
    }

    fn watch(
        &mut self,
        case: &Case,
        entry: &mut Object,
        child: &Child,
        start: &Start<'_>,
        started: u64,
        relayed: &mut [(PathBuf, u64)],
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
            let failed = match self.note_ready(case, entry, start, &mut ready_at)? {
                Some(reason) => Some(reason),
                None => self.note_observations(case, entry, relayed)?,
            };
            if let Some(reason) = failed {
                return Ok(Ended::Stopped(reason));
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
        let shown = error.to_string();
        self.fail(text!(&case.id, " could not record ", what, ": ", &shown));
        let reason = text!("observer failure: ", &shown);
        entry.insert("stop", Value::String(reason.clone()));
        reason
    }

    pub(super) fn survivors(&mut self, child: &Child, entry: &mut Object) -> Result<bool, Error> {
        let alive = self.census(child)?;
        if alive {
            let left = Text::from("left running after the case exited");
            entry.insert("descendants", Value::String(left));
        }
        Ok(alive)
    }

    /// `census` sends SIGSTOP to `child`'s group and waits up to [`STOP_SECONDS`] for the members to
    /// stop. It calls [`group_alive`] only after the stop proof succeeds. If a member still runs at
    /// the limit, `census` returns `Ok(true)`.
    fn census(&mut self, child: &Child) -> Result<bool, Error> {
        let leader = Leader::new(child).map_err(Error::Custody)?;
        send(&leader, GroupSignal::Stop).map_err(Error::Custody)?;
        let limit = Duration::from_secs_f64(STOP_SECONDS);
        let running =
            crate::hardware_host::stopped(child.id(), limit, &self.proc, &mut self.clocks)
                .map_err(Error::Custody)?;
        if !running.is_empty() {
            return Ok(true);
        }
        group_alive(&leader, &self.proc).map_err(Error::Processes)
    }

    /// When the monotonic clock read succeeds and `supervised.started` is `Some`, `end` records the
    /// elapsed `seconds`, rounded to three places, before the first cleanup step. For a group the
    /// lane does not hold: a leader that runs, or whose state cannot be read, prompts `end` to set
    /// `stop` to `lane error` if the key is absent and call `hold` on the child. An exited leader
    /// whose group contains another member, or whose group check fails, also triggers a call to
    /// `hold`. Where a `hold` succeeds and finds the group gone, and where the group check finds no
    /// member beside an exited leader, `end` waits for that leader alone, up to [`REAP`] on the lane's
    /// clock. A call after one that passed on the same `supervised` does nothing. `end` leaves the
    /// group's marker `<pgid>.json` in the lane's resolved custody directory. This module's run
    /// loop removes the marker from that directory only where [`Supervised::ended`] is `Ok`, the
    /// first `end` passed and [`Lane::held`] holds no row for the group.
    ///
    /// # Errors
    ///
    /// For an open case of this lane, `end` attempts the applicable cleanup steps before it returns
    /// an error. A clock error takes precedence over cleanup errors, and a failed state read or group
    /// check over a later `hold` or reap error. A failed `hold` ends cleanup for the group. A leader
    /// that another waiter reaped before `end`'s state read, or before its reap, gives `ECHILD`. A
    /// leader that still runs when the reap's bound passes stays unreaped and gives an error.
    /// If `end` fails for an open case of this lane, [`Lane::supervise`] refuses each later case of
    /// the lane.
    pub fn end(&mut self, supervised: &mut Supervised, entry: &mut Object) -> Result<(), Error> {
        let pid = supervised.child.id();
        let refused = |reason: &str| Error::Refused {
            code: REJECTED,
            reason: text!("the ending step of process group ", pid.to_string(), reason),
        };
        if supervised.lane != self.id {
            return Err(refused(" names a case of another lane"));
        }
        match supervised.ending {
            Ending::Passed => return Ok(()),
            Ending::Failed => return Err(refused(" failed at its first call")),
            Ending::Open => {}
        }
        let now = self.clocks.monotonic_ns().map_err(Error::Clock);
        if let (Ok(now), Some(started)) = (&now, supervised.started) {
            let elapsed = Value::Float(seconds(*now, started));
            entry.insert("seconds", python::round(&elapsed, 3).unwrap_or(elapsed));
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
                    let contained = self.hold_or_reap(&mut supervised.child, entry);
                    state.map(drop).map_err(Error::Process).and(contained)
                }
            }
        };
        let outcome = now.map(drop).and(ended);
        supervised.ending = if outcome.is_ok() {
            self.running = None;
            Ending::Passed
        } else {
            Ending::Failed
        };
        outcome
    }

    fn holds(&self, pid: u32) -> bool {
        self.held.iter().any(|(group, _)| *group == pid)
    }

    pub(super) fn hold(&mut self, child: &Child, entry: &mut Object) -> Result<(), Error> {
        let leader = Leader::new(child).map_err(Error::Custody)?;
        self.custody
            .hold(&leader, entry, &mut self.held, &mut self.clocks)
            .map_err(Error::Custody)
    }

    fn hold_or_reap(&mut self, child: &mut Child, entry: &mut Object) -> Result<(), Error> {
        self.hold(child, entry)?;
        if self.holds(child.id()) {
            Ok(())
        } else {
            self.reaped(child)
        }
    }

    /// `reap` reaps an exited leader whose group [`Lane::census`] finds empty. Where the group holds
    /// another member or cannot be read, `reap` holds it, and reaps the leader only where that hold
    /// finds the group gone.
    fn reap(&mut self, child: &mut Child, entry: &mut Object) -> Result<(), Error> {
        let alive = self.census(child);
        if matches!(alive, Ok(false)) {
            return self.reaped(child);
        }
        let contained = self.hold_or_reap(child, entry);
        alive.map(drop).and(contained)
    }

    /// `reaped` asks `try_wait` for `child` every [`POLL`] until the lane's clock reads [`REAP`] past
    /// the first clock reading after `try_wait` found the child running. Only a reap here clears
    /// the sentinel's guard: `supervise` refuses new cases while the guard stands, so the reaped
    /// leader is the guarded one.
    fn reaped(&mut self, child: &mut Child) -> Result<(), Error> {
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut begun = None;
        loop {
            if child.try_wait().map_err(Error::Process)?.is_some() {
                self.guarded = None;
                return Ok(());
            }
            let now = self.clocks.monotonic_ns().map_err(Error::Clock)?;
            if seconds(now, *begun.get_or_insert(now)) >= REAP.as_secs_f64() {
                return Err(Error::Process(io::Error::other(
                    "the case's leader outlived the wait for its end",
                )));
            }
            self.clocks.sleep(&mut record, POLL).map_err(Error::Sleep)?;
        }
    }
}

/// If dropping `payload` panics, `panicked` forgets the second payload and returns the message of
/// the first.
fn panicked(payload: Box<dyn Any + Send>) -> Error {
    let message = payload
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_default();
    if let Err(second) = std::panic::catch_unwind(AssertUnwindSafe(|| drop(payload))) {
        std::mem::forget(second);
    }
    Error::Panicked(Text::from(message))
}

fn streams(start: &Start<'_>) -> Vec<(PathBuf, u64)> {
    let mut relayed = vec![(start.stdout.to_owned(), 0)];
    let spelled = |path: &Path| pure_bytes(path.as_os_str().as_bytes());
    if spelled(start.stderr) != spelled(start.stdout) {
        relayed.push((start.stderr.to_owned(), 0));
    }
    relayed
}

/// `seconds` converts the nanoseconds from `earlier` to `now` to seconds. When `now < earlier`,
/// `seconds` returns zero.
fn seconds(now: u64, earlier: u64) -> f64 {
    Duration::from_nanos(now.saturating_sub(earlier)).as_secs_f64()
}

#[cfg(test)]
#[path = "supervise_tests.rs"]
mod tests;
