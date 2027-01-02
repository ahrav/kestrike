//! [`Lane::supervise`] starts the case leader in its own session, watches it, and can return while
//! the leader still runs. [`Lane::end`] holds the group or reaps the leader.
//!
//! The leader stays unreaped from its start until the ending step reaps it, so its PID names its
//! group at each census and each hold. The custody sentinel or the group's marker stands from
//! before the start until the ending step. A lane runs one case at a time and starts the next only
//! after the last case's ending step returned `Ok`.

use std::any::Any;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::held::{Held, held};
use super::lane::{Case, Error, Lane, failure, past, past_in, recorded, transcript};
use crate::environ::Environ;
use crate::hardware_host::{
    Clocks, Leader, Marked, POLL, TRANSCRIPT_BYTES, dumping, group_alive, send, unmark_sentinel,
    write_custody_marker,
};
use crate::host_stop::{Delivered, Record};
use crate::json::{Integer, Object, Value};
use crate::paths::pure_bytes;
use crate::python;
use crate::test_run::{INTERRUPTED, REJECTED, start_leader_on, truncated};
use crate::text::{Text, newlines, text};

/// [`Lane::end`] measures the reap timeout `REAP` on the lane's clock.
const REAP: Duration = Duration::from_secs(10);

/// The words that end the line of a custody notice, the notice of a case's thread that parks for
/// good and keeps its process's memory and its lock until the host is contained from outside.
/// Each attempt of a park through `hold` or `hold_once` of
/// `crates/kestrike/src/storage/device/spdk/connect.rs` writes them behind `kestrike: ` and the
/// park's cause and ahead of a line feed (`noticed` of that file), whatever the cause, so the lane
/// reads these words and no cause. A cause of two lines carries them at the end of its second
/// line. A park of the cache crate behind a stop that is not shown that goes through neither
/// writes no such line, so the lane does not read it and kills its process at a kill point as it
/// kills a case that serves. A search of `crates/kestrike/` for `thread::park()` and for a loop
/// of sleeps finds such parks, and this file's row of "Rules held twice" in
/// `docs/agents/tools.md` names those it finds and says why no role runs one of them to a kill
/// point. A role of the manifest `scripts/hardware-profiles.json` declares `kill` only over a
/// case whose every park behind a stop that is not shown goes through `hold` or `hold_once`. No
/// check holds that rule: it is the manifest editor's to keep.
pub(super) const NOTICE_END: &str = "custody stays held until the host is contained";

/// The variable under which the lane names each case its readiness file: a path in the run's
/// directory, beside the case's two transcripts, at which the lane makes no file. The start of a
/// case sets it to [`Start::ready`], the path that the search then reads, and the manifest check
/// refuses a case or a role's `env` that names the variable.
pub(super) const READY_FILE: &str = "KESTRIKE_HARDWARE_READY";

/// The shared start truncates `stdout` before `stderr`.
#[derive(Clone, Copy, Debug)]
pub struct Start<'c> {
    pub argv: &'c [OsString],
    pub environ: &'c Environ,
    pub cwd: Option<&'c Path>,
    pub stdout: &'c Path,
    pub stderr: &'c Path,
    /// The path of the case's readiness file, absolute. The start sets [`READY_FILE`] to it in
    /// the case's environment, in the place of any value `environ` holds under that name, so
    /// the path the case is named and the path the lane reads are one; [`Lane::supervise`]
    /// refuses a relative path, which the case, in its own working directory, and the lane
    /// would read as two places. The lane makes no file there and reads what the case makes, as
    /// [`Search`] states. It neither looks at the path ahead of the start nor clears it, so the
    /// caller names a path at which nothing stands, a new one for each start: what an earlier
    /// start left there would read as this case's file.
    pub ready: &'c Path,
}

/// Why [`Lane::supervise`] returned with the leader held unreaped.
#[derive(Clone, Debug, PartialEq)]
pub enum Ended {
    /// The leader exited with `status`, its exit code or the negated number of the signal that ended
    /// it; `descendants` is true if another group member remained after the leader exited.
    Exited { status: i32, descendants: bool },
    /// The caller uses [`Lane::close`] for the entry's `stop` before [`Lane::end`].
    Stopped(Text),
    /// The role reached its kill point after becoming ready, and the lane's one read of the case's
    /// output there gave the text of both streams and no custody notice in either.
    Kill,
    /// At a deadline, lane signal or kill point, `watch` sends SIGSTOP if the kernel dumps the
    /// leader's core, and returns `Dumped` with the entry's `stop` if the leader still runs
    /// `case.grace` behind that stop.
    Dumped(Text),
}

/// `Supervised` holds the leader unreaped for [`Lane::end`]. Dropping it before [`Lane::end`] leaves
/// the group's marker or the sentinel in place and its lane's case open.
#[must_use = "the case's group stays unheld until the ending step runs"]
#[derive(Debug)]
pub struct Supervised {
    child: Child,
    case_id: Text,
    // The caller holds the exclusive lane borrow across the claim, so relaxed ordering suffices.
    close_started: AtomicBool,
    left_killed: AtomicBool,
    started: Option<u64>,
    ended: Result<Ended, Error>,
    ending: Ending,
    in_custody: bool,
    lane: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    Open,
    Passed,
    Failed,
}

impl Supervised {
    pub(super) fn child(&self, lane: u64) -> Result<&Child, Error> {
        if self.lane != lane || self.ending != Ending::Open {
            return Err(Error::refused(Text::from(
                "the handle is not an open case of this lane",
            )));
        }
        if held(self.pid()).map_err(Error::Process)? == Held::Gone {
            return Err(Error::Process(io::Error::from_raw_os_error(libc::ECHILD)));
        }
        Ok(&self.child)
    }

    pub(super) fn claim_close(&self, case: &Case, entry: &Object) -> Result<(), Error> {
        if self.case_id != case.id
            || !matches!(entry.get("id"), Some(Value::String(id)) if *id == self.case_id)
        {
            return Err(Error::refused(Text::from(
                "the case or entry belongs to another supervision",
            )));
        }
        if self.close_started.swap(true, Ordering::Relaxed) {
            return Err(Error::refused(Text::from(
                "the case already had a close or containment attempt",
            )));
        }
        Ok(())
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn reaped(&mut self) -> Option<i32> {
        if self.ending != Ending::Passed
            || self.in_custody
            || self.left_killed.load(Ordering::Relaxed)
        {
            return None;
        }
        self.child.try_wait().ok().flatten().map(python::returncode)
    }

    pub(super) fn keep_in_custody(&self) {
        self.left_killed.store(true, Ordering::Relaxed);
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
    /// refuses to start the case. Otherwise, it starts the case through the crate's `start_leader_on`,
    /// over the two transcripts it makes and of which the lane keeps a handle each until the read
    /// behind the case,
    /// and writes the group's marker `<pgid>.json`, whose write removes the sentinel. `supervise` then
    /// reads the clock once and polls every [`POLL`] while the leader runs: it notes the readiness
    /// line, relays the observations, sets the entry's `stop` to `deadline` past the case's deadline
    /// or to `lane signal <n>` on a recorded signal and returns, and returns at the role's kill point.
    /// On the turn that point falls due, behind the deadline, the signal and the dump check, it reads
    /// the case's output once, ahead of the kill marker's write, for a custody notice, a line that
    /// ends with the words of `NOTICE_END`. Where both streams gave their text and neither holds
    /// one, it returns [`Ended::Kill`]. Otherwise it withholds the kill, since SIGKILL would free
    /// the memory that a parked case keeps with no containment asked. The entry's `stop` then reads
    /// `kill withheld: the case's output holds a custody notice`,
    /// or, where a stream gave no text and the other holds no notice,
    /// `kill withheld: the case's output cannot be read`.
    /// `supervise` fails the role with that sentence behind the case's id and returns the sentence
    /// as a stop. A notice written behind that read does not withhold the kill, and the lane reads
    /// no other sign, so a case that has met a fault and has not yet written its notice is killed.
    /// Before [`Lane::end`], the caller uses [`Lane::close`] for a stop or withheld kill and
    /// [`Lane::contain_or_hold`] for an exit with descendants. On exit, `supervise` checks readiness
    /// and relays observations once more, then checks whether another group member remains. Every
    /// return of a started case holds the leader unreaped. After the child starts, `supervise` catches
    /// supervision panics, keeps the leader unreaped, and reports the panic as [`Error::Panicked`] in
    /// [`Supervised::ended`].
    ///
    /// A `ready` member present before the start refuses the entry before the sentinel: only this
    /// start can establish readiness. A relative [`Start::ready`] refuses it there as well, with
    /// code [`REJECTED`]. The group's marker records the entry's `id` as its
    /// `case`; an entry without `id` fails the marker, and the started case goes to the ending step
    /// unwatched. If the census or marker write fails, `supervise` keeps the sentinel. If the entry
    /// holds no `custody`, the failure's sentence becomes the role's first failure, and the case
    /// continues. An observer error of the directory, the open, the lock, a held lock, the clock, the
    /// read, the node name or the write sets the entry's `stop` to `observer failure: <error>` and
    /// records a sentence that names the error as the role's first failure. An append whose
    /// unlock or close failed behind its event's whole line is no such error: the entry stores
    /// the event, as [`recorded`] reads it.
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
        if entry.get("ready").is_some() {
            return Err(Error::refused(text!(
                &case.id,
                "'s entry already holds readiness before its start"
            )));
        }
        if !start.ready.is_absolute() {
            return Err(Error::refused(text!(
                &case.id,
                "'s readiness file is named by a relative path"
            )));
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
        let (child, made) = match self.start_case(case, start) {
            Ok(started) => started,
            Err(error) => {
                unmark_sentinel(&self.directory, &sentinel);
                return Err(error);
            }
        };
        self.transcripts = Some(made);
        self.running = Some(child.id());
        self.guarded = Some(child.id());
        let mut started = None;
        let after = std::panic::catch_unwind(AssertUnwindSafe(|| {
            self.mark_and_watch(case, entry, &child, start, &sentinel, &mut started)
        }));
        let ended = after.unwrap_or_else(|payload| Err(panicked(payload)));
        Ok(Supervised {
            child,
            case_id: case.id.clone(),
            close_started: AtomicBool::new(false),
            left_killed: AtomicBool::new(false),
            started,
            ended,
            ending: Ending::Open,
            in_custody: false,
            lane: self.id,
        })
    }

    fn mark_and_watch(
        &mut self,
        case: &Case,
        entry: &mut Object,
        child: &Child,
        start: &Start<'_>,
        sentinel: &str,
        started_at: &mut Option<u64>,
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
            Ok(Marked::Written) => {
                unmark_sentinel(&self.directory, sentinel);
                self.guarded = None;
            }
            Ok(Marked::Failed(reason)) => self.fail(reason.clone()),
            Ok(Marked::Noted) | Err(_) => {}
        }
        let clock = self.clocks.monotonic_ns().map_err(Error::Clock);
        *started_at = clock.as_ref().ok().copied();
        match (marked, clock) {
            (Err(error), _) => Err(Error::Custody(error)),
            (Ok(_), Err(error)) => Err(error),
            (Ok(_), Ok(started)) => self.watch(case, entry, child, start, started),
        }
    }

    /// `start_case` makes the case's two transcripts, standard output's first, and starts the
    /// case over them, with [`READY_FILE`] set to `start.ready` in its environment. Beside the
    /// child it returns a duplicate of each of the two descriptors, taken ahead of the spawn:
    /// while the lane holds them, the files it made keep their device and inode numbers,
    /// whatever the case puts at their names.
    fn start_case(&self, case: &Case, start: &Start<'_>) -> Result<(Child, [File; 2]), Error> {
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
        let out = truncated(start.stdout).map_err(Error::Start)?;
        let err = truncated(start.stderr).map_err(Error::Start)?;
        let made = out.try_clone().and_then(|out| Ok([out, err.try_clone()?]));
        let made = made.map_err(Error::Unstarted)?;
        let mut environ = start.environ.clone();
        crate::environ::set(&mut environ, READY_FILE, start.ready.into());
        match start_leader_on(start.argv, out, err, start.cwd, &environ) {
            Ok(Ok(child)) => Ok((child, made)),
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
    ) -> Result<Ended, Error> {
        let mut relayed = streams(start);
        let watched = self.watched(case, entry, child, start, started, &mut relayed);
        self.relayed = relayed;
        watched
    }

    fn watched(
        &mut self,
        case: &Case,
        entry: &mut Object,
        child: &Child,
        start: &Start<'_>,
        started: u64,
        relayed: &mut [(PathBuf, u64)],
    ) -> Result<Ended, Error> {
        let mut ready_at = None;
        let mut sought = Search::of(start);
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        loop {
            match held(child.id()).map_err(Error::Process)? {
                Held::Running => {}
                Held::Ended(status) => {
                    self.note_ready(case, entry, &mut sought, &mut ready_at)?;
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
            let failed = match self.note_ready(case, entry, &mut sought, &mut ready_at)? {
                Some(reason) => Some(reason),
                None => self.note_observations(case, entry, relayed)?,
            };
            if let Some(reason) = failed {
                return Ok(Ended::Stopped(reason));
            }
            let now = self.clocks.monotonic_ns().map_err(Error::Clock)?;
            let late = seconds(now, started) > case.deadline;
            let signal = self.interrupt.recorded();
            let due = match (self.role.kill, ready_at) {
                (Some(kill), Some(ready_at)) => seconds(now, ready_at) >= kill,
                _ => false,
            };
            if (late || signal.is_some() || due)
                && let Some(died) = dumping(child.id(), &self.proc).map_err(Error::Processes)?
            {
                // The kernel drops SIGSTOP for the leader it dumps and stops each other member, so
                // the leader's wait status keeps the signal the case died by.
                let leader = Leader::new(child).map_err(Error::Custody)?;
                send(&leader, libc::SIGSTOP).map_err(Error::Custody)?;
                let begun = self.clocks.monotonic_ns().map_err(Error::Clock)?;
                loop {
                    match held(child.id()).map_err(Error::Process)? {
                        Held::Ended(status) => {
                            self.note_ready(case, entry, &mut sought, &mut ready_at)?;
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
                        Held::Running => {}
                    }
                    let now = self.clocks.monotonic_ns().map_err(Error::Clock)?;
                    if seconds(now, begun) >= case.grace {
                        break;
                    }
                    self.clocks.sleep(&mut record, POLL).map_err(Error::Sleep)?;
                }
                let died = if died == 0 {
                    "a core-dumping signal".to_owned()
                } else {
                    format!("signal {died}")
                };
                let stop = text!(
                    died,
                    "; the kernel still dumped the case's core after its grace of ",
                    &case.grace_shown,
                    " s"
                );
                entry.insert("stop", Value::String(stop.clone()));
                return Ok(Ended::Dumped(stop));
            }
            let reason = if late {
                Some(Text::from("deadline"))
            } else {
                signal.map(|signal| text!("lane signal ", signal))
            };
            if let Some(reason) = reason {
                entry.insert("stop", Value::String(reason.clone()));
                // A readiness line the case wrote ahead of the deadline or the signal proves its
                // close handler, so the close judges by a read made behind them.
                if let Some(failed) = self.note_ready(case, entry, &mut sought, &mut ready_at)? {
                    return Ok(Ended::Stopped(failed));
                }
                return Ok(Ended::Stopped(reason));
            }
            if due {
                // A parked case keeps the memory its device may still reach, and SIGKILL would free
                // it with no containment asked. An output that gives no text shows nothing of a
                // park. The caller closes either case in the kill's place.
                if let Some(withheld) = withheld(start) {
                    let withheld = Text::from(withheld);
                    self.fail(text!(&case.id, ": ", &withheld));
                    entry.insert("stop", Value::String(withheld.clone()));
                    return Ok(Ended::Stopped(withheld));
                }
                return Ok(Ended::Kill);
            }
            self.clocks.sleep(&mut record, POLL).map_err(Error::Sleep)?;
        }
    }

    /// `note_ready` appends a `ready` event with `case.id` in the `case` field when a turn of the
    /// search finds the role's readiness and `entry` lacks a `ready` key. The search is
    /// [`Search`]'s: a case that made its readiness file is ready by a whole line of that file
    /// that opens with the role's readiness string, and a case that made none by the string in
    /// one of its streams. Each stream is searched by itself, through its [`Sought`]: a turn
    /// reads the
    /// bytes that stand behind the turn before it and searches them with that turn's last bytes
    /// ahead of them, so a string that two turns cut is found, and no turn reads a stream from
    /// its first byte again. A string whose head ends one stream and whose tail opens the other
    /// is not found, and a stream that holds more than the lane's budget of a transcript gives
    /// the search nothing. The entry stores the returned event or `null` under `ready`. After the
    /// append succeeds, `note_ready` reads the monotonic clock and stores the reading in `ready_at`.
    /// A `ready` event whose whole line stands in the log is the role's readiness, which a role
    /// that waits for this one acknowledges, also where the append's unlock or close failed
    /// behind the line: [`recorded`] reads that append as its event, the entry stores the
    /// event, and the clock is read as behind an append that returned.
    /// It returns `Ok(Some(stop))` when `failure(&error)` is true, for an append that leaves no
    /// whole line of the event, and propagates other append errors as `Error::Observer`.
    fn note_ready(
        &mut self,
        case: &Case,
        entry: &mut Object,
        sought: &mut Search,
        ready_at: &mut Option<u64>,
    ) -> Result<Option<Text>, Error> {
        let Some(ready) = &self.role.ready else {
            return Ok(None);
        };
        if entry.get("ready").is_some() {
            return Ok(None);
        }
        if !sought.holds(ready) {
            return Ok(None);
        }
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut fields = Object::new();
        fields.insert("case", Value::String(case.id.clone()));
        let appended = self
            .observer
            .append(&mut self.clocks, &mut record, "ready", fields);
        match recorded(appended) {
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

    /// `survivors` asks [`group_alive`] once, with the group running; its two passes over the process
    /// table narrow, and leave open, the window in which a member that a fork replaces goes unseen.
    pub(super) fn survivors(&self, child: &Child, entry: &mut Object) -> Result<bool, Error> {
        let leader = Leader::new(child).map_err(Error::Custody)?;
        let alive = group_alive(&leader, &self.proc).map_err(Error::Processes)?;
        if alive {
            let left = Text::from("left running after the case exited");
            entry.insert("descendants", Value::String(left));
        }
        Ok(alive)
    }

    /// When the clock read succeeds and `supervised.started` is `Some`, `end` takes the start reading
    /// from the handle and records the elapsed `seconds`, rounded to three places, before the first
    /// cleanup step. When `supervised.in_custody` is false, a leader that runs, or whose state cannot
    /// be read, prompts `end` to set
    /// `stop` to `lane error` if the key is absent and call `hold` on the child. An exited leader
    /// whose group contains another member, or whose group check fails, also triggers a call to
    /// `hold`. Where a `hold` succeeds and finds the group gone, and where the group check finds no
    /// member beside an exited leader, `end` waits for that leader alone, up to [`REAP`] on the lane's
    /// clock, and then probes the kernel for the leader's group: a member that the mounted `/proc`
    /// did not list, including one that `hold` left stopped after finding the group gone, fails the
    /// ending step with the marker standing. The hold's stop proof and the marker's census read the
    /// mounted table alone. After `end` succeeds, another call with the same `supervised` returns
    /// `Ok(())` immediately on the same lane. Another lane returns `Error::Refused`. `end` leaves the
    /// group's marker `<pgid>.json` in the lane's resolved custody directory. Removing the marker is
    /// valid only where [`Supervised::ended`] is `Ok`, the first `end` passed and [`Lane::held`]
    /// holds no row for the group.
    ///
    /// # Errors
    ///
    /// For an open case of this lane, `end` attempts the applicable cleanup steps before it returns
    /// an error. A clock error takes precedence over cleanup errors, and a failed state read or group
    /// check over a later `hold` or reap error. A failed `hold` ends cleanup for the group. A leader
    /// that another waiter reaped before `end`'s state read, or before its reap, gives `ECHILD`. The
    /// reap's bound limits the wait and leaves the time of the leader's exit open: after the bound
    /// or the count of turns ends the wait, one state check follows. A leader found ended at that
    /// check is reaped, and the group probe then decides the step. A leader that still runs at that
    /// check stays unreaped and gives an error.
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
        if let Ok(now) = &now
            && let Some(started) = supervised.started.take()
        {
            let elapsed = Value::Float(seconds(*now, started));
            entry.insert("seconds", python::round(&elapsed, 3).unwrap_or(elapsed));
        }
        let ended = if supervised.in_custody || supervised.left_killed.load(Ordering::Relaxed) {
            Ok(())
        } else {
            match held(pid) {
                Ok(Held::Gone) => Err(Error::Process(io::Error::from_raw_os_error(libc::ECHILD))),
                Ok(Held::Ended(_)) => self.reap(supervised, entry),
                state => {
                    if entry.get("stop").is_none() {
                        entry.insert("stop", Value::String(Text::from("lane error")));
                    }
                    let contained = self.hold_or_reap(supervised, entry);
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

    fn hold(&mut self, child: &Child, entry: &mut Object) -> Result<(), Error> {
        let leader = Leader::new(child).map_err(Error::Custody)?;
        self.custody
            .hold(&leader, entry, &mut self.held, &mut self.clocks)
            .map_err(Error::Custody)
    }

    fn hold_or_reap(
        &mut self,
        supervised: &mut Supervised,
        entry: &mut Object,
    ) -> Result<(), Error> {
        let rows = self.held.len();
        self.hold(&supervised.child, entry)?;
        supervised.in_custody = self.held.len() > rows;
        if supervised.in_custody {
            Ok(())
        } else {
            self.reaped(&mut supervised.child)
        }
    }

    /// `reap` reaps an exited leader whose group `group_alive` finds empty. Where the group holds
    /// another member or cannot be read, `reap` holds it, and reaps the leader only where that hold
    /// finds the group gone. The census is one call of `group_alive` on a running group, two passes
    /// over the process table, so a member that a fork replaces between a listing and a read can be
    /// missed. The census also misses members hidden by the mounted `/proc`. `reap` waits only for
    /// the leader. `reaped` then probes the kernel for the group. If a member the census missed
    /// stands in the group, the probe fails the ending step.
    fn reap(&mut self, supervised: &mut Supervised, entry: &mut Object) -> Result<(), Error> {
        let alive = {
            let leader = Leader::new(&supervised.child).map_err(Error::Custody)?;
            group_alive(&leader, &self.proc).map_err(Error::Processes)
        };
        if matches!(alive, Ok(false)) {
            return self.reaped(&mut supervised.child);
        }
        let contained = self.hold_or_reap(supervised, entry);
        alive.map(drop).and(contained)
    }

    /// `reaped` waits for `child` alone. The first turn calls [`Lane::reap_ended`]; each later turn
    /// reads the clock first and calls [`Lane::reap_ended`] while time of [`REAP`] is left. A turn
    /// that finds the child running sleeps [`POLL`], or the time left of [`REAP`] where that is
    /// shorter. The bound starts at the first clock reading, which occurs after the first child
    /// check and before the first sleep. The wait ends where the bound has passed, and after
    /// `REAP / POLL + 1` turns. When either limit ends the wait, `reaped` immediately calls
    /// [`Lane::reap_ended`] once more, which can reap a child that exited during the last sleep.
    /// `reaped` returns the bound's error when that final check returns `Ok(false)`. The final
    /// check establishes whether the child has exited, not when it exited. `reaped` can therefore
    /// reap a child that exited after the deadline.
    fn reaped(&mut self, child: &mut Child) -> Result<(), Error> {
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut begun = None;
        for _ in 0..=REAP.as_nanos() / POLL.as_nanos() {
            let left = match begun {
                None => REAP,
                Some(begun) => {
                    let now = self.clocks.monotonic_ns().map_err(Error::Clock)?;
                    REAP.saturating_sub(Duration::from_nanos(now.saturating_sub(begun)))
                }
            };
            if left.is_zero() {
                break;
            }
            if self.reap_ended(child)? {
                return Ok(());
            }
            if begun.is_none() {
                begun = Some(self.clocks.monotonic_ns().map_err(Error::Clock)?);
            }
            self.clocks
                .sleep(&mut record, left.min(POLL))
                .map_err(Error::Sleep)?;
        }
        if self.reap_ended(child)? {
            return Ok(());
        }
        Err(Error::Process(io::Error::other(
            "the case's leader outlived the reap's bound",
        )))
    }

    /// `reap_ended` makes one nonblocking call to [`held`] to check `child`'s state. It returns
    /// `Ok(false)` for a running child or an ended child when `try_wait` returns `Ok(None)`. A
    /// `try_wait` error propagates as `Error::Process`. It reaps an ended child through `try_wait`,
    /// probes the leader's group through [`group_gone`], clears the sentinel's guard where the
    /// group is gone and returns `Ok(true)`. A child that another waiter reaped is the error
    /// `ECHILD`. Each other answer of the probe is an error with the guard standing, so the lane
    /// stays closed: for a member the census did not list, for a group that holds only an unreaped
    /// member, for a process ID that another group reused between the reap and the probe, and for
    /// a probe the kernel denies. If the probe finds a member, `reap_ended` leaves surviving
    /// members in their existing state.
    fn reap_ended(&mut self, child: &mut Child) -> Result<bool, Error> {
        match held(child.id()).map_err(Error::Process)? {
            Held::Ended(_) => {
                if child.try_wait().map_err(Error::Process)?.is_none() {
                    return Ok(false);
                }
                group_gone(child.id())?;
                self.guarded = None;
                Ok(true)
            }
            Held::Gone => Err(Error::Process(io::Error::from_raw_os_error(libc::ECHILD))),
            Held::Running => Ok(false),
        }
    }
}

/// `group_gone` sends signal 0 to the process group `group`, which delivers nothing, and returns
/// `Ok` where the kernel answers `ESRCH`. A group that holds a process, an unreaped one included,
/// and each other answer of the kernel are errors.
fn group_gone(group: u32) -> Result<(), Error> {
    let group = libc::pid_t::try_from(group).expect("a process id fits pid_t");
    // SAFETY: `killpg` takes two integers and touches no memory of the caller.
    if unsafe { libc::killpg(group, 0) } == 0 {
        return Err(Error::Process(io::Error::other(format!(
            "a process stands in the case's group {group} behind its leader's reap"
        ))));
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        Ok(())
    } else {
        Err(Error::Process(error))
    }
}

/// `panicked` returns `Error::Panicked` with the message from a `&str` or `String` payload and drops
/// that payload. It forgets every other payload, whose drop can panic.
fn panicked(payload: Box<dyn Any + Send>) -> Error {
    let message = payload
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned());
    if message.is_none() {
        std::mem::forget(payload);
    }
    Error::Panicked(Text::from(message.unwrap_or_default()))
}

/// The sentence under which the kill point withholds the kill, from one read of the case's
/// output, or `None` where the kill goes out. Standard output and standard error are each read
/// whole, within the lane's budget of a transcript, by [`transcript`], and the lines of each apart, so the last line of
/// standard output and the first of standard error are never one line. A custody notice is a line
/// of either that ends with [`NOTICE_END`], and it gives the notice's sentence, also where the
/// other stream gave no text. With no notice, a stream that gave no text, one past the budget
/// among them, gives the sentence of an
/// output that cannot be read: the lane knows nothing of what such a case wrote, and the kill
/// would free its memory.
///
/// The read is one read, on the turn the kill point falls due and ahead of the kill marker's
/// write. A notice written behind it does not withhold the kill, and neither does a notice that
/// the case's stream refused, which is in no file. The lane reads no other sign, so a case that
/// has met a fault and has not yet written its notice is killed.
fn withheld(start: &Start<'_>) -> Option<&'static str> {
    let end = Text::from(NOTICE_END);
    let streams = [start.stdout, start.stderr].map(transcript);
    let noticed = |text: &Text| text.splitlines().iter().any(|line| line.ends_with(&end));
    if streams.iter().flatten().any(noticed) {
        Some("kill withheld: the case's output holds a custody notice")
    } else if streams.iter().any(Option::is_none) {
        Some("kill withheld: the case's output cannot be read")
    } else {
        None
    }
}

fn streams(start: &Start<'_>) -> Vec<(PathBuf, u64)> {
    let mut relayed = vec![(start.stdout.to_owned(), 0)];
    let spelled = |path: &Path| pure_bytes(path.as_os_str().as_bytes());
    if spelled(start.stderr) != spelled(start.stdout) {
        relayed.push((start.stderr.to_owned(), 0));
    }
    relayed
}

/// The readiness search of one case: the case's readiness file, held open with the search's
/// place in it from the first look that opens a regular file at its path; the search's place in
/// each of the case's streams; whether a look has found an entry at the file's path; and
/// whether a string found in a stream waits for a look that can say whether an entry stands.
///
/// A role's readiness is its case's own word. A case's streams also carry lines that the case
/// forwards or quotes from the programs it starts, and such a line can hold the role's readiness
/// string ahead of the case's readiness. So a case that made the file [`Start::ready`] names is
/// read from that file alone, by whole lines, and a case that made none is read from its two
/// streams, where the string counts anywhere.
struct Search {
    path: PathBuf,
    file: Option<Sought>,
    made: bool,
    pending: bool,
    streams: Vec<Sought>,
}

/// What a look at the path of a case's readiness file shows.
enum Look {
    /// No entry stands at the path, and no look has found one.
    None,
    /// An entry stands at the path, or an earlier look found one.
    Entry,
    /// The look failed by another error than a missing entry and no look has found an entry:
    /// it shows neither that an entry stands nor that none does.
    Unknown,
}

impl Search {
    fn of(start: &Start<'_>) -> Self {
        let paths = streams(start).into_iter().map(|(stream, _)| stream);
        Self {
            path: start.ready.to_owned(),
            file: None,
            made: false,
            pending: false,
            streams: paths.map(Stream::Path).map(Sought::of).collect(),
        }
    }

    /// Whether this turn finds the role's readiness `ready`. While the search holds no file, the
    /// turn looks first at the path of the readiness file, through [`Search::looked`]. Where the
    /// look shows that no entry stands there, and no earlier look found one, the turn searches
    /// the two streams, each through its [`Sought`]. A string it finds there counts only where a
    /// second look, made behind that search, still shows no entry: a case that made its file
    /// behind the first look and then forwarded a line had its file ahead of the line, so the
    /// file rules, and the second look finds the file of every such case that has not removed
    /// it. From the first look that finds an entry, the streams count for nothing, also where
    /// the entry is gone again. From the first look that holds a regular file, that turn and
    /// each later one search the file the look opened, through its descriptor, and no turn
    /// looks at the path again: what stands at the path behind that look, another file or a
    /// link among them, is not read, and the file is read on where its entry is gone.
    ///
    /// A look that shows neither, [`Look::Unknown`], latches nothing and counts nothing. Where
    /// it is a turn's first look, the turn reads no stream, so it passes no line over, and the
    /// next turn looks again. Where it is the second look, the string that the turn has found
    /// is kept as pending, since the streams' places have passed it, and the first look of the
    /// next turn decides it: no entry, and the string counts at that turn; an entry, and it is
    /// dropped; neither, and it waits for the turn behind. So one look that fails, as under a
    /// directory that cannot be searched for a moment, takes no readiness from a case that
    /// makes no file, and gives none to a case whose file stands unseen.
    ///
    /// The turn that finds the file's line gives the held descriptor back ahead of its answer.
    /// The append of the role's event follows that answer and opens the observer's log, and
    /// with one free descriptor in the process's table the held file would leave that open
    /// none. A search asked again behind that turn opens the file anew.
    fn holds(&mut self, ready: &Text) -> bool {
        self.holds_with(ready, || {})
    }

    /// [`Search::holds`] with `between` called in a turn that searches the streams, behind
    /// the turn's first look and ahead of that search.
    fn holds_with(&mut self, ready: &Text, between: impl FnOnce()) -> bool {
        let mut look = self.looked();
        if matches!(look, Look::None) && !std::mem::take(&mut self.pending) {
            between();
            if !self.streams.iter_mut().any(|stream| stream.holds(ready)) {
                return false;
            }
            look = self.looked();
            self.pending = matches!(look, Look::Unknown);
        }
        match look {
            Look::None => true,
            Look::Entry => {
                self.pending = false;
                let found = self.file.as_mut().is_some_and(|file| file.holds(ready));
                if found {
                    self.file = None;
                }
                found
            }
            Look::Unknown => false,
        }
    }

    /// One look at the path of the readiness file, where the search holds no file, and what
    /// the looks so far show. The look asks in two steps. A status call of the entry itself,
    /// which follows no link and takes no descriptor, says whether an entry stands, and it
    /// alone sets the latch: an entry of any kind latches, a link, a directory and a FIFO
    /// among them, and [`Look::Entry`] is the answer from then on. `NotFound` with no latch
    /// is [`Look::None`]. A call that fails by another error with no latch is
    /// [`Look::Unknown`]: a directory on the way that cannot be searched and the kernel's want
    /// of memory say nothing of the entry, so they latch nothing. Only where the call shows a
    /// regular file does the look open the entry, for reading: `O_NOFOLLOW` refuses a link put
    /// there since, `O_NONBLOCK` waits for no writer of a FIFO, and `O_NOCTTY` leaves the
    /// process's controlling terminal as it is. Where the descriptor's own status names a
    /// regular file the look holds it, so the kind is read from the file that the turns then
    /// read. An open that fails, as one does while the process has no free descriptor, holds
    /// nothing and leaves the latch as the status call set it, and the next turn looks again.
    fn looked(&mut self) -> Look {
        if self.file.is_none() {
            match fs::symlink_metadata(&self.path) {
                Ok(entry) => {
                    self.made = true;
                    if entry.is_file() {
                        let opened = File::options()
                            .read(true)
                            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
                            .open(&self.path);
                        let regular =
                            |file: &File| file.metadata().is_ok_and(|entry| entry.is_file());
                        let file = opened.ok().filter(regular);
                        self.file = file.map(Stream::Lines).map(Sought::of);
                    }
                }
                Err(error) if self.made || error.kind() == io::ErrorKind::NotFound => {}
                Err(_) => return Look::Unknown,
            }
        }
        if self.made { Look::Entry } else { Look::None }
    }
}

/// The place of the readiness search in one stream of a case, or in its readiness file: the
/// count of the bytes that its turns have searched, and the bytes kept of them for a string
/// that two turns cut. Of a stream the search keeps the last of those bytes. Of a readiness
/// file, where the string counts only at the start of a line, it keeps the first bytes of the
/// line that has no line feed yet.
struct Sought {
    stream: Stream,
    offset: u64,
    tail: Vec<u8>,
}

/// What a [`Sought`] reads: a stream of the case, by its path, which each turn opens anew
/// through [`past`], or the case's readiness file, by the descriptor that [`Search::looked`]
/// opened, where the string counts only where it opens a whole line.
enum Stream {
    Path(PathBuf),
    Lines(File),
}

impl Sought {
    /// The search of `stream` from its first byte.
    fn of(stream: Stream) -> Self {
        Self {
            stream,
            offset: 0,
            tail: Vec::new(),
        }
    }

    /// Whether the stream's bytes behind the search's place, read through [`past`] and decoded
    /// with the kept tail ahead of them, hold `ready`. The decoding is that of a whole
    /// transcript, with U+FFFD for an invalid sequence and `\r\n` and `\r` read as `\n`, and
    /// strips nothing: a string that begins or ends with white space is found at the stream's
    /// start and at its present end. The turn moves the place past the bytes it read and keeps
    /// the last of them, twice the string's length: the bytes of a match are at most twice the
    /// string's, since a `\r\n` of the stream is one `\n` of the string.
    ///
    /// A turn that reads no byte finds nothing: a stream that [`past`] does not return, one
    /// that holds nothing behind the place, and one that is shorter than the place, as a
    /// stream cut behind a turn is, which gives nothing until it grows past the place. The
    /// tail is kept across such a cut, so the bytes ahead of the cut and those written behind
    /// the place can join to the string; a case that cuts its stream could as well have
    /// written the string.
    ///
    /// A stream that holds more than [`TRANSCRIPT_BYTES`] gives the search nothing, as it
    /// gives the read of a whole transcript nothing: no part of a transcript past the budget
    /// is read as the case's output. A turn reads one byte past what the budget leaves behind
    /// the place. Where it takes that byte the stream holds more than the budget: the turn
    /// finds nothing, also in its bytes within the budget, and the stream is searched no
    /// more. A stream of exactly the budget is searched to its end, and no more behind it. So
    /// the search reads at most the budget and one byte of a stream over a case, and its
    /// memory does not follow a stream's length; the read behind the case fails the role of a
    /// transcript past the budget. The read checks no close of the stream, where the read of a
    /// whole transcript gives no text behind a failed close.
    ///
    /// In a readiness file the string counts only where it opens a whole line: the turn finds
    /// it where a line that a line feed ends begins with the string's bytes, compared as the
    /// file holds them, with no decoding. A line with no line feed behind it is no line yet.
    /// The turn keeps that line's first bytes, twice the string's length as of a stream, as a
    /// copy of that length, and the turn that reads its line feed judges the line by them, so
    /// the search's memory does not follow a line's length either. A string that holds a line
    /// feed ahead of its last byte opens no line. The file is read through [`past_in`], by the
    /// descriptor that the search holds, so the place is a place in that file whatever stands
    /// at its path. The place and the budget hold as in a stream: a file that is cut and
    /// written again is not read from its first byte, so a case appends its lines, and a file
    /// past the budget gives nothing.
    fn holds(&mut self, ready: &Text) -> bool {
        let budget = u64::try_from(TRANSCRIPT_BYTES).unwrap_or(u64::MAX);
        if self.offset >= budget {
            return false;
        }
        let most = (budget - self.offset).saturating_add(1);
        let fresh = match &self.stream {
            Stream::Path(stream) => past(stream, self.offset, most),
            Stream::Lines(file) => past_in(file, self.offset, most),
        };
        let fresh = fresh.unwrap_or_default();
        if fresh.is_empty() {
            return false;
        }
        let read = u64::try_from(fresh.len()).unwrap_or(u64::MAX);
        self.offset = self.offset.saturating_add(read);
        if self.offset > budget {
            self.tail = Vec::new();
            return false;
        }
        let mut window = std::mem::take(&mut self.tail);
        window.extend_from_slice(&fresh);
        let kept = ready.as_bytes().len().saturating_mul(2);
        if let Stream::Lines(_) = self.stream {
            let whole = window.iter().rposition(|&byte| byte == b'\n');
            let (lines, unended) = window.split_at(whole.map_or(0, |last| last + 1));
            self.tail = unended[..unended.len().min(kept)].to_vec();
            let mut lines = lines.split_inclusive(|&byte| byte == b'\n');
            return lines.any(|line| line.starts_with(ready.as_bytes()));
        }
        let text = Text::from(newlines(String::from_utf8_lossy(&window).into_owned()));
        self.tail = window.split_off(window.len().saturating_sub(kept));
        text.contains(ready)
    }
}

/// `seconds` converts the nanoseconds from `earlier` to `now` to seconds. When `now < earlier`,
/// `seconds` returns zero.
fn seconds(now: u64, earlier: u64) -> f64 {
    Duration::from_nanos(now.saturating_sub(earlier)).as_secs_f64()
}

#[cfg(test)]
#[path = "supervise_tests.rs"]
mod tests;
