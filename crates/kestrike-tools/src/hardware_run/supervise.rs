//! [`Lane::supervise`] starts the case leader in its own session, watches it, and can return while
//! the leader still runs. [`Lane::end`] holds the group or reaps the leader.
//!
//! The leader stays unreaped from its start until the ending step reaps it, so its PID names its
//! group at each census and each hold. The custody sentinel stands from before the start until the
//! end of the ending step lifts it, as the case's fence, and the group's marker stands beside it
//! from the start on. A lane runs one case at a time and starts the next only
//! after the last case's ending step returned `Ok` and lifted the fence.

use std::any::Any;
use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use super::close::{OUTLIVED, UNCONFIRMED, UNHELD, device_stop};
use super::held::{Held, held};
use super::lane::{Case, Error, Lane, failure, past, recorded};
use crate::environ::Environ;
use crate::hardware_host::{
    Clocks, Holding, Leader, Marked, POLL, StopError, TRANSCRIPT_BYTES, alive_since,
    create_custody_marker, dumping, group_alive, held_marker, holding_custody, holds_with_no_group,
    own_start, read_made, send, unmark_sentinel, with_device_stop, write_custody_marker,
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

/// The words that open the stop of a kill the watch withheld at a role's kill point for what it
/// read of the case's output. Each sentence [`withheld`] gives opens with them, and no other stop
/// of the watch does.
const WITHHELD: &str = "kill withheld: ";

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

/// The cause of a fence that stays behind an end that would lift it, for a case whose group's
/// marker the start did not write whole: a write that failed can have left a file at the
/// marker's name, and it leaves no marker that a reading can rest on.
const UNMARKED: &str =
    "the write of the marker of the case's process group did not pass at the case's start";

/// The cause of a fence that stays where a read of the ending step found a member of the
/// case's group behind its leader's end, and the step's hold of the group then found none.
const SEEN: &str = "the ending step read a member of the case's group behind its leader's end";

/// The end of the row of a fence whose cause the ending step could not write into the file.
pub(super) const UNWRITTEN: &str =
    "; this cause could not be written into the case's fence, so take this host offline";

/// Why a start made no process.
enum Unstarted {
    /// A file in the custody directory holds the host, by this line.
    Held(Text),
    /// The start failed with this error.
    Failed(Error),
}

/// `Supervised` holds the leader unreaped for [`Lane::end`]. Dropping it before [`Lane::end`] leaves
/// the sentinel, the group's marker where the start wrote one, and its lane's case open.
#[must_use = "the case's group stays unheld until the ending step runs"]
#[derive(Debug)]
pub struct Supervised {
    child: Child,
    case_id: Text,
    // The caller holds the exclusive lane borrow across the claim, so relaxed ordering suffices.
    close_started: AtomicBool,
    left_killed: AtomicBool,
    /// The first cause that a road of the lane left for which the stop of the case's device
    /// functions is not shown. It is words for the row of a fence that stays, and no part of
    /// the fence: a case with none is fenced as one with a cause.
    unproven: Mutex<Option<String>>,
    /// Why [`Lane::kill`] withheld the case's kill at the kill point, where it did: the kill
    /// marker that could not be written, or a lane signal. A case with such a reason has no
    /// clean close, however it then ends.
    withheld: Mutex<Option<String>>,
    /// What the lane has been shown of the case, by which [`Lane::end`] lifts the fence.
    shown: Mutex<Shown>,
    /// The name of the case's fence: the sentinel that the lane wrote ahead of the start.
    sentinel: String,
    /// Whether the start wrote the group's marker beside the fence. Where it did not, the
    /// fence is what holds for the case's group: an end that would lift the fence by what
    /// the lane read of the group leaves the file, with the lane's guard and a row.
    marked: bool,
    /// The count of the lane's held rows at the case's start, where the row of a fence that
    /// stays goes in, ahead of each row that the case's own group took.
    rows: usize,
    started: Option<u64>,
    ended: Result<Ended, Error>,
    ending: Ending,
    in_custody: bool,
    /// A read of the ending step found a member of the case's group behind its leader's end,
    /// and the step's hold of the group took no row. The member was there once: no later
    /// read that misses it shows that it ended, so the fence and the group's marker stay.
    seen: bool,
    /// The names of the two transcripts that the lane made for the case, standard output's
    /// first, by which the close reads the case's output for a custody notice.
    streams: [PathBuf; 2],
    lane: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    Open,
    Passed,
    Failed,
}

/// What a lane has been shown of a started case. The fence stands for each of these values, and
/// [`Lane::end`] alone lifts it, for the value that stands at its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shown {
    /// Nothing: the value of each case from its start.
    Nothing,
    /// [`Lane::close`] read the case clean: the leader's exit 0 inside its grace behind the
    /// close's SIGTERM with no other member read in its group, behind no withheld kill, and
    /// with no custody notice in the case's output at the close's read behind that exit.
    Clean,
    /// The lane sent the case's kill behind the kill marker it wrote, which holds the host
    /// from then on with no lifter in the lane.
    Killed,
    /// The controller acknowledged the case's containment, with exit 0 and the exact answer.
    Acknowledged,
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

    /// Whether the marker of the case's process group stays behind the ending step whatever
    /// the step found at its end: a read of the step found a member of the group behind the
    /// leader's end.
    pub(super) fn keeps_marker(&self) -> bool {
        self.seen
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

    /// [`Lane::kill`] withheld the case's kill at the kill point for `why`.
    pub(super) fn withhold(&self, why: String) {
        *self.withheld.lock().unwrap_or_else(PoisonError::into_inner) = Some(why);
    }

    /// Why [`Lane::kill`] withheld the case's kill at the kill point, where it did.
    pub(super) fn withheld_at_the_kill(&self) -> Option<String> {
        self.withheld
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The names of the case's two transcripts, standard output's first.
    pub(super) fn streams(&self) -> [&Path; 2] {
        [&self.streams[0], &self.streams[1]]
    }

    /// A road of the lane that finds the stop of the case's device functions not shown calls
    /// `leave` with the cause it knows. The first cause stands; a later one is dropped.
    pub(super) fn leave(&self, why: impl FnOnce() -> String) {
        self.unproven
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(why);
    }

    /// `show` records what the lane was shown of the case. An acknowledgement stands behind
    /// whatever is shown later.
    pub(super) fn show(&self, shown: Shown) {
        let mut held = self.shown.lock().unwrap_or_else(PoisonError::into_inner);
        if *held != Shown::Acknowledged {
            *held = shown;
        }
    }

    /// What the watch read of the case's output where it withheld the kill at the role's kill
    /// point: the words of its stop behind `kill withheld: `, a custody notice in the output or
    /// an output that cannot be read. None for every other end of a supervision, among them a
    /// case that ended as [`Ended::Kill`] and whose kill [`Lane::kill`] then withheld for its
    /// marker's write or a lane signal, which is no reading of the case's output and stands
    /// with the handle by [`Supervised::withhold`].
    pub(super) fn kill_withheld(&self) -> Option<&str> {
        match &self.ended {
            Ok(Ended::Stopped(stop)) => stop.to_str()?.strip_prefix(WITHHELD),
            _ => None,
        }
    }

    /// Why the case ended, or the error that left it to the ending step.
    ///
    /// # Errors
    ///
    /// `Err` identifies the error that ended supervision after the child started.
    pub fn ended(&self) -> Result<&Ended, &Error> {
        self.ended.as_ref()
    }

    /// Whether the watch itself read the leader's exit 0 with no other member left in its
    /// group and `entry` holds no `stop`: the one end of a case with no close, no containment
    /// and no sent kill for which [`Lane::end`] lifts the fence.
    fn ended_clean(&self, entry: &Object) -> bool {
        let clean = Ended::Exited {
            status: 0,
            descendants: false,
        };
        self.ended.as_ref().is_ok_and(|ended| *ended == clean) && entry.get("stop").is_none()
    }

    /// The cause for the row of a fence that stays behind an end for which no road of the
    /// lane left one: how the case ended, as the watch returned it.
    fn unshown(&self) -> String {
        match &self.ended {
            Ok(Ended::Exited { status, .. }) if *status > 0 => {
                format!("the case ended by itself with status {status}, which shows no stop")
            }
            Ok(Ended::Exited { status, .. }) if *status < 0 => {
                format!("the case died by signal {}, which shows no stop", -status)
            }
            Ok(Ended::Exited {
                descendants: true, ..
            }) => "the case ended by itself with a member left in its group, and no containment \
                   of it was claimed"
                .to_owned(),
            Ok(Ended::Exited { .. }) => {
                "the case's entry records a stop behind its leader's own exit 0".to_owned()
            }
            Ok(Ended::Stopped(stop)) => format!(
                "the watch of the case stopped for {stop}, and no close of the case was claimed"
            ),
            Ok(Ended::Dumped(_)) => "the kernel dumped the case's core".to_owned(),
            Ok(Ended::Kill) => "the lane sent no kill at the case's kill point".to_owned(),
            Err(error) => format!("the watch of the case ended with an error: {error}"),
        }
    }
}

impl<C: Clocks> Lane<'_, C> {
    /// `supervise` writes the sentinel `starting-<own pid>.json`. If it finds a recorded signal, it
    /// refuses to start the case. Otherwise, it starts the case through the crate's `start_leader_on`,
    /// over the two transcripts it makes and of which the lane keeps a handle each until the read
    /// behind the case,
    /// and writes the group's marker `<pgid>.json` beside the sentinel, which stays as the case's
    /// fence until the end of [`Lane::end`] lifts it. `supervise` then
    /// reads the clock once and polls every [`POLL`] while the leader runs: it notes the readiness
    /// line, relays the observations, sets the entry's `stop` to `deadline` past the case's deadline
    /// or to `lane signal <n>` on a recorded signal and returns, and returns at the role's kill point.
    /// On the turn that point falls due, behind the deadline, the signal and the dump check, it reads
    /// the case's output once, ahead of the kill marker's write, for a custody notice, a line that
    /// ends with the words of `NOTICE_END`. It reads each stream by its name and holds the file it
    /// opens there to the handle the lane kept of the file it made for that stream, so a stream
    /// whose name holds another file by then gives no text. Where both streams gave their text and
    /// neither holds one, it returns [`Ended::Kill`]. Otherwise it withholds the kill, since SIGKILL would free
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
    /// start can establish readiness. The group's marker records the entry's `id` as its
    /// `case`; an entry without `id` fails the marker, and the started case goes to the ending step
    /// unwatched. The sentinel stays whether or not the census and the marker's write pass. If the entry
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
    /// [`Error::Unstarted`]. Until the lane's last case passes its [`Lane::end`], and while
    /// the fence of an earlier case stands because the end of its ending step did not lift it,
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
        // An acknowledgement that stands in the entry ahead of the start is no answer to a
        // request of this case: the containment reads it from the entry at its return.
        if entry.get("containment").is_some() {
            return Err(Error::refused(text!(
                &case.id,
                "'s entry already holds a containment before its start"
            )));
        }
        let own = std::process::id();
        let sentinel = format!("starting-{own}");
        // A file that holds the host at the fence's own name is that of an earlier start of
        // this boot under this process's number. The start leaves it and is refused, and the
        // lane holds a row for it. A file there that holds nothing, as one of another boot,
        // goes as an admission removes it.
        match held_marker(&self.directory, &sentinel, &self.proc, &self.boot) {
            Ok(None) => {
                unmark_sentinel(&self.directory, &sentinel);
            }
            Ok(Some(line)) => return Err(self.held_ahead(case, &line)),
            Err(error) => {
                let unread = text!(
                    &sentinel,
                    ".json under ",
                    &self.directory,
                    " cannot be judged: ",
                    error.to_string()
                );
                return Err(self.held_ahead(case, &unread));
            }
        }
        // The words are the start's, and a sweep's marker for a dead supervisor repeats them.
        // They stand in the file through the case, so a supervisor that ends while its case
        // runs or ends leaves them for a case that was no longer starting.
        let starting = text!(
            "unknown: ",
            &case.id,
            " was starting when its supervisor ended"
        );
        let record = self.fence(&case.id, starting);
        // The write makes the file: it fails where an entry stands at the name, so a start
        // never cuts a file that it did not make, and each removal of the fence behind this
        // line is that of its maker.
        if let Err(error) = create_custody_marker(&self.directory, &sentinel, &record, &self.boot) {
            return Err(Error::refused(text!(
                &case.id,
                "'s custody sentinel could not be written under ",
                &self.directory,
                ": ",
                &error.sentence()
            )));
        }
        let (child, made) = match self.start_case(case, start, &sentinel) {
            Ok(started) => started,
            Err(unstarted) => {
                // The fence of a start that made no process goes, by its maker.
                unmark_sentinel(&self.directory, &sentinel);
                return Err(match unstarted {
                    Unstarted::Held(held) => self.held_ahead(case, &held),
                    Unstarted::Failed(error) => error,
                });
            }
        };
        self.transcripts = Some(made);
        self.running = Some(child.id());
        self.guarded = Some(child.id());
        let mut started = None;
        let mut marked = false;
        let after = std::panic::catch_unwind(AssertUnwindSafe(|| {
            self.mark_and_watch(case, entry, &child, start, &mut started, &mut marked)
        }));
        let ended = after.unwrap_or_else(|payload| Err(panicked(payload)));
        Ok(Supervised {
            child,
            case_id: case.id.clone(),
            close_started: AtomicBool::new(false),
            left_killed: AtomicBool::new(false),
            unproven: Mutex::new(None),
            withheld: Mutex::new(None),
            shown: Mutex::new(Shown::Nothing),
            sentinel,
            marked,
            rows: self.held.len(),
            started,
            ended,
            ending: Ending::Open,
            in_custody: false,
            seen: false,
            streams: [start.stdout.to_owned(), start.stderr.to_owned()],
            lane: self.id,
        })
    }

    /// The refusal of the start of `case` for a file that holds the host ahead of it, by the
    /// line `held` of that file: the lane holds a row under group 0 for it, so the role ends
    /// with the status of a held host.
    fn held_ahead(&mut self, case: &Case, held: &Text) -> Error {
        let custody = text!(
            "unknown: a file held the host ahead of the start of ",
            &case.id,
            ": ",
            held,
            "; the host is left for an operator"
        );
        self.held.push((0, custody));
        Error::refused(text!(
            &case.id,
            " cannot start while a file holds the host: ",
            held
        ))
    }

    /// The record of the lane's fence for the case `case`, the sentinel
    /// `starting-<supervisor>.json`: a null `pgid`, this process as `supervisor`, the lane's
    /// episode, profile and role, `case` and `custody`.
    fn fence(&self, case: &Text, custody: Text) -> Object {
        let own = std::process::id();
        let mut record = Object::new();
        record.insert("pgid", Value::Null);
        record.insert("supervisor", Value::Integer(Integer::from(u64::from(own))));
        // The start time tells this process from a later one of its number: a lane that
        // reads the file ahead of a start of its own takes its writer for a live peer only
        // by the number and the start time together.
        if let Some(started) = own_start() {
            record.insert("supervisor_started", Value::Integer(started));
        }
        record.insert("episode", Value::String(Text::from_os(&self.role.episode)));
        record.insert("profile", Value::String(self.role.profile.clone()));
        record.insert("role", Value::String(self.role.name.clone()));
        record.insert("case", Value::String(case.clone()));
        record.insert("custody", Value::String(custody));
        record
    }

    fn mark_and_watch(
        &mut self,
        case: &Case,
        entry: &mut Object,
        child: &Child,
        start: &Start<'_>,
        started_at: &mut Option<u64>,
        written: &mut bool,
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
        // The sentinel stays behind the write of the group's marker: it is the case's fence,
        // and the end of the ending step alone lifts it.
        *written = matches!(marked, Ok(Marked::Written));
        if let Ok(Marked::Failed(reason)) = &marked {
            self.fail(reason.clone());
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
    /// case over them. Beside the child it returns a duplicate of each of the two descriptors,
    /// taken ahead of the spawn: while the lane holds them, the files it made keep their device
    /// and inode numbers, whatever the case puts at their names. Straight ahead of the spawn
    /// it reads the custody directory ([`Lane::holding_ahead`]), behind the write of the
    /// fence `own`: a file that holds the host refuses the start.
    fn start_case(
        &self,
        case: &Case,
        start: &Start<'_>,
        own: &str,
    ) -> Result<(Child, [File; 2]), Unstarted> {
        let failed = Unstarted::Failed;
        if let Some(signal) = self.interrupt.recorded() {
            return Err(failed(Error::Refused {
                code: INTERRUPTED,
                reason: text!(
                    "interrupted by signal ",
                    signal,
                    " before ",
                    &case.id,
                    " started"
                ),
            }));
        }
        let out = truncated(start.stdout)
            .map_err(Error::Start)
            .map_err(failed)?;
        let err = truncated(start.stderr)
            .map_err(Error::Start)
            .map_err(failed)?;
        let made = out.try_clone().and_then(|out| Ok([out, err.try_clone()?]));
        let made = made.map_err(Error::Unstarted).map_err(failed)?;
        if let Some(held) = self.holding_ahead(own) {
            return Err(Unstarted::Held(held));
        }
        match start_leader_on(start.argv, out, err, start.cwd, start.environ) {
            Ok(Ok(child)) => Ok((child, made)),
            Ok(Err(error)) => Err(failed(Error::Unstarted(error))),
            Err(stop) => Err(failed(Error::Start(stop))),
        }
    }

    /// The lane's own read of the custody directory straight ahead of a case's spawn: the
    /// line of the first file that holds the host and refuses the start, or none. The read
    /// is that of an admission by the strict reading, and it removes nothing.
    ///
    /// Two kinds of file that hold do not refuse. One is the fence `own` of this start. The
    /// other is the files of a live peer, a lane of another process that runs its case on
    /// this host beside this one: a fence that carries no word of a held end and whose
    /// supervisor the process table shows alive with the start time that the fence
    /// records, and the marker of a process group that names that supervisor. Every other
    /// file refuses: a fence whose supervisor has ended or took its number later, a fence
    /// that its ending step left for a hold, a file with no process group and no such
    /// supervisor, as the marker of a kill, a group's marker with no live peer, and a file
    /// that does not read. A directory that cannot be read refuses as well.
    ///
    /// The read is one read: a peer whose end is still open at that moment is a live peer,
    /// and the case starts beside it.
    fn holding_ahead(&self, own: &str) -> Option<Text> {
        let holding = match holding_custody(&self.directory, &self.proc, &self.boot) {
            Ok(holding) => holding,
            Err(error) => {
                return Some(text!(
                    "the custody directory ",
                    &self.directory,
                    " cannot be read: ",
                    error.to_string()
                ));
            }
        };
        let own = format!("{own}.json");
        let fence =
            |file: &Holding| file.name.as_bytes().starts_with(b"starting-") && !file.held_end();
        let peers: Vec<Integer> = holding
            .iter()
            .filter(|file| file.name != own.as_str() && fence(file))
            .filter_map(|file| {
                let (supervisor, started) = file.supervisor()?;
                let alive = alive_since(&self.proc, &supervisor, &started?).ok()?;
                alive.then_some(supervisor)
            })
            .collect();
        let spared = |file: &Holding| {
            let peer = file
                .supervisor()
                .is_some_and(|(supervisor, _)| peers.contains(&supervisor));
            file.name == own.as_str() || (peer && (fence(file) || file.names_group()))
        };
        holding
            .into_iter()
            .find(|file| !spared(file))
            .map(|file| file.line)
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
        let mut sought: Vec<Sought> = streams(start).into_iter().map(Sought::of).collect();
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
                let streams = [start.stdout, start.stderr];
                if let Some(withheld) = withheld(streams, self.transcripts.as_ref()) {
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
    /// search finds the role's readiness string in one of the case's streams and `entry` lacks a
    /// `ready` key. Each stream is searched by itself, through its [`Sought`]: a turn reads the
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
        sought: &mut [Sought],
        ready_at: &mut Option<u64>,
    ) -> Result<Option<Text>, Error> {
        let Some(ready) = &self.role.ready else {
            return Ok(None);
        };
        if entry.get("ready").is_some() {
            return Ok(None);
        }
        if !sought.iter_mut().any(|stream| stream.holds(ready)) {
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
    /// mounted table alone. A `hold` that returns an error has not established custody of the
    /// group: its stop proof returned the error, or the proof passed, so that the entry can
    /// hold `stopped`, and a later read of the group failed, the census of its marker among
    /// them. What
    /// the group holds is then not known: `end` holds a row for the group, `unknown: the stop of
    /// process group <pgid> is not proven: <error>; the group is left for an operator`, with the
    /// entry's `device_stop` behind it where the entry holds one, leaves that error as a cause
    /// for the case's fence, and returns the error; a row gives the role the exit of a held
    /// host. One error of a `hold` takes no row for the group, [`StopError::Entry`]: the error
    /// of the group marker's write for an entry that lacks a member or holds a `custody` that
    /// is no text.
    ///
    /// The case's fence, the sentinel that [`Lane::supervise`] wrote ahead of the start,
    /// stands through the step, and the step's last act, `settle`, lifts it or leaves it with
    /// its row under group 0. Where [`Lane::close`] read the case clean, `end` takes that
    /// result as final only where it passes and holds no row for the group: the close's census
    /// can miss a member, and the group's marker goes with the group. No act of the step writes
    /// a marker beside the fence, and none writes the fence a second time for safety: the
    /// one write `settle` makes into a fence that stays puts the cause there as words.
    ///
    /// After `end` succeeds, another call with the same `supervised` returns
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
        self.settle(supervised, entry, &outcome);
        supervised.ending = if outcome.is_ok() {
            self.running = None;
            Ending::Passed
        } else {
            Ending::Failed
        };
        outcome
    }

    /// `settle` is the one place that lifts the fence of a started case, the sentinel
    /// `starting-<supervisor>.json`, at the end of the ending step whose result is `outcome`.
    /// It lifts the fence for what the case's handle was shown and for nothing else:
    ///
    /// - the controller's acknowledgement of the case's containment, whatever `outcome` is;
    /// - a close that read the case clean, where the step passed, holds no row for the
    ///   case's group and read no member of it;
    /// - a kill that the lane sent, where the kill marker reads back from the custody
    ///   directory as one that holds the host in the running boot with no process group
    ///   ([`holds_with_no_group`]): the hold then passes to that marker, which nothing in the
    ///   lane removes behind a sent kill;
    /// - a case that ended by itself with no close and no containment attempted: the watch
    ///   read the leader's exit 0 with no other member left in its group, the entry holds no
    ///   `stop`, and the step passed, holds no row for the case's group and read no member
    ///   of it.
    ///
    /// The second and the fourth lift by what the lane read of the case's group, and two
    /// more things hold for them. The start wrote the group's marker: where it did not, the
    /// fence is what holds for the group, and it stays. And the group's marker holds nothing
    /// by the judgment that an admission gives it ([`held_marker`]): a member that the start
    /// recorded there and that lives under its recorded start time, in whichever group,
    /// keeps the marker with a row for the group, and the fence with it. Behind an
    /// acknowledgement the same judgment keeps the marker and its row, and the fence goes.
    ///
    /// Every other end with no close, no containment and no sent kill shows nothing of the
    /// case's device functions and leaves the fence: an exit other than 0, a death by a
    /// signal, a core that the kernel dumps or has dumped, a watch that failed, a kill that
    /// the lane did not send since the group had ended at its read, and an error of the
    /// kill, of the close or of the containment ahead of its claim.
    ///
    /// A lifted fence clears the lane's guard, so the lane can start its next case. A removal
    /// that fails leaves the file, which holds the host at the next reading of the custody
    /// directory, so the guard stays and the lane holds a row that says so.
    ///
    /// On every other end the fence stays and the lane holds one row
    /// under group 0, ahead of each row that the case's group took: `unknown: the stop of the
    /// case's device functions is unproven: <cause>; <port and PCI functions>; the host is
    /// left for an operator`. The cause is the first that a road of the lane left with the
    /// handle. Where none was left it is the kill marker that did not read back, the clean
    /// close that the step did not confirm, the step's error, the group that the step
    /// holds, or the way the case ended, as the watch returned it. `settle` then writes that
    /// text into the fence as its `custody`, with the member `held`, by which a lane of
    /// another process takes the file for a hold also while this process lives. Where the cause
    /// is the grace that a ready case outlived and the start wrote the group's marker, it
    /// writes the `release` `the case's device
    /// functions are shown stopped or the host is contained` beside it, as the marker of that
    /// timeout carried it; with every other cause the file names no `release`, and a reading
    /// of the custody directory gives the condition of the start's file, `its case is
    /// contained`. That write is words alone, and the
    /// fence does not rest on it. Where it fails ahead of the file's open, as where the boot
    /// identity does not read, the file stands as the start wrote it. Where it fails behind
    /// that open, the file can stand empty or cut short, and a reading of the custody
    /// directory holds the host for it as for a marker it cannot read. Either way the row
    /// ends with the instruction to take the host offline ([`UNWRITTEN`]), the role fails
    /// for nothing, and one line for the role's error stream names the file.
    fn settle(&mut self, supervised: &Supervised, entry: &Object, outcome: &Result<(), Error>) {
        let pid = supervised.child.id();
        let shown = *supervised
            .shown
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let rowless = self.held.iter().all(|(group, _)| *group != pid);
        let settled = outcome.is_ok() && rowless && !supervised.seen;
        let attempted = supervised.close_started.load(Ordering::Relaxed);
        let left = supervised
            .unproven
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let open = match shown {
            Shown::Acknowledged => None,
            Shown::Killed => self.handed_over().err(),
            Shown::Clean if settled => None,
            Shown::Clean => Some(left.unwrap_or_else(|| UNCONFIRMED.to_owned())),
            Shown::Nothing if settled && !attempted && supervised.ended_clean(entry) => None,
            Shown::Nothing => Some(left.unwrap_or_else(|| match outcome {
                Err(error) => format!("the ending step ended with an error: {error}"),
                Ok(()) if !settled => "the ending step holds the case's process group".to_owned(),
                Ok(()) => supervised.unshown(),
            })),
        };
        // An end that lifts the fence by what the lane read of the case's group: a clean
        // close, or the leader's own exit. An acknowledgement and a kill marker that reads
        // back lift it by what holds or contains the host from outside the group.
        let lifts = open.is_none() && matches!(shown, Shown::Clean | Shown::Nothing);
        // The fence of a case whose group's marker the start did not write whole is what
        // holds for the case's group. Such an end leaves it there, as it stood before the
        // fence outlasted the start; it leaves it with the lane's guard and a row, so the
        // lane starts no next case over it and the role ends with the status of a held host.
        let mut open = open;
        if lifts && !supervised.marked {
            open = Some(UNMARKED.to_owned());
        }
        // Ahead of such an end, and behind an acknowledgement, the group's marker gets the
        // judgment that an admission gives it. A member that the start recorded there and
        // that lives under its recorded start time holds the case's memory, in whichever
        // group it now stands, though each read of the group found it empty. The marker then
        // stays with a row for the group, and so does the fence, which the acknowledgement
        // alone lifts. A marker that cannot be judged holds as one that holds. Behind a sent
        // kill the kill marker holds the host, and nothing in the lane lifts that.
        let judged = supervised.marked && (lifts || shown == Shown::Acknowledged);
        if judged && outcome.is_ok() && rowless {
            let group = pid.to_string();
            let holds = match held_marker(&self.directory, &group, &self.proc, &self.boot) {
                Ok(None) => None,
                Ok(Some(_)) => Some(format!(
                    "the marker of process group {group} holds the host behind the group's \
                     end, by the judgment of an admission: a member that the start recorded \
                     there lives, or the marker does not read"
                )),
                Err(error) => Some(format!(
                    "the marker of process group {group} cannot be judged behind the group's \
                     end: {error}"
                )),
            };
            if let Some(holds) = holds {
                let custody = text!(
                    "unknown: ",
                    holds.as_str(),
                    "; the group is left for an operator"
                );
                self.held.push((pid, with_device_stop(custody, entry)));
                if lifts {
                    open = Some(holds);
                }
            }
        }
        let Some(why) = open else {
            if unmark_sentinel(&self.directory, &supervised.sentinel) {
                self.guarded = None;
            } else {
                let unremoved = text!(
                    "unknown: the fence of ",
                    &supervised.case_id,
                    ", ",
                    &supervised.sentinel,
                    ".json, could not be removed behind an end that lifts it; the host is left \
                     for an operator"
                );
                self.held
                    .insert(supervised.rows.min(self.held.len()), (0, unremoved));
            }
            return;
        };
        let custody = text!(
            "unknown: ",
            device_stop(entry, &why),
            "; the host is left for an operator"
        );
        let mut record = self.fence(&supervised.case_id, custody.clone());
        // The word of a held end: a lane of another process that reads this file ahead of a
        // start of its own takes it for a hold, also while this process lives.
        record.insert("held", Value::Bool(true));
        // The release by a shown stop of the device functions stands where it stood before
        // the fence, for the grace that a ready case outlived, and for no other cause: a
        // fence with another cause names none, and a reading of the custody directory gives
        // the condition of the start's file, that its case is contained. The fence of a
        // case whose group's marker was not written whole keeps that condition as well: a
        // shown stop of the device says nothing of the case's group, for which the fence
        // then holds.
        if why == OUTLIVED && supervised.marked {
            let release = "the case's device functions are shown stopped or the host is contained";
            record.insert("release", Value::String(Text::from(release)));
        }
        let written =
            write_custody_marker(&self.directory, &supervised.sentinel, &record, &self.boot);
        let mut custody = custody;
        if let Err(error) = written {
            self.unwritten.push(text!(
                "the cause for which ",
                &supervised.case_id,
                " leaves the host held could not be written into ",
                &supervised.sentinel,
                ".json under ",
                &self.directory,
                ": ",
                &error.sentence()
            ));
            // The file then stands as the start wrote it, or empty or cut short, and says
            // nothing of this end: the row carries the instruction that a hold with no
            // written cause has carried on each road of the lane.
            custody = text!(custody, UNWRITTEN);
        }
        self.held
            .insert(supervised.rows.min(self.held.len()), (0, custody));
    }

    /// Whether the lane's kill marker `killed-<episode>.json` reads back as one that holds the
    /// host in the running boot with no process group, so that the fence of a case whose kill
    /// the lane sent can pass its hold on to it. The error is the cause for the row of the
    /// fence that then stays: it names the marker and says what the reading found.
    fn handed_over(&self) -> Result<(), String> {
        let name = format!("killed-{}", Text::from_os(&self.role.episode));
        holds_with_no_group(&self.directory, &name, &self.boot).map_err(|which| {
            format!("the lane sent the case's kill, and its kill marker {name}.json {which}")
        })
    }

    /// `hold` holds the case's group through
    /// [`Custody::hold`](crate::hardware_host::Custody::hold), which pushes the group's row where
    /// it finds the group alive. Where the leader is refused or that hold returns an error,
    /// custody of the group is not established and what the group holds is not known: the
    /// error is the stop proof's, or that of a later read of the group, the census of its
    /// marker among them, behind a proof that passed. `hold` pushes a row for
    /// the group that names the error, leaves the error as a cause for the case's fence where
    /// no road left one before, and returns the error as it was. The group's marker goes with
    /// the group, so the fence is what then holds the host. [`StopError::Entry`] alone takes no
    /// row for the group and leaves no cause: it is the error of the group marker's write for
    /// an entry that lacks a member or holds a `custody` that is no text.
    fn hold(&mut self, supervised: &mut Supervised, entry: &mut Object) -> Result<(), Error> {
        let pgid = supervised.child.id();
        let held = Leader::new(&supervised.child).and_then(|leader| {
            self.custody
                .hold(&leader, entry, &mut self.held, &mut self.clocks)
        });
        if let Err(error) = &held
            && !matches!(error, StopError::Entry(_))
        {
            let custody = text!(
                "unknown: the stop of process group ",
                pgid.to_string(),
                " is not proven: ",
                error.to_string(),
                "; the group is left for an operator"
            );
            self.held.push((pgid, with_device_stop(custody, entry)));
            supervised.leave(|| format!("{UNHELD}: {error}"));
        }
        held.map_err(Error::Custody)
    }

    fn hold_or_reap(
        &mut self,
        supervised: &mut Supervised,
        entry: &mut Object,
    ) -> Result<(), Error> {
        let rows = self.held.len();
        self.hold(supervised, entry)?;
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
        // The read found a member, and the hold that followed it took no row and passed: the
        // member was there once, and the read that misses it does not show that it ended.
        if matches!(alive, Ok(true)) && contained.is_ok() && !supervised.in_custody {
            supervised.seen = true;
            supervised.leave(|| SEEN.to_owned());
        }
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
    /// probes the leader's group through [`group_gone`] and returns `Ok(true)` where the group is
    /// gone. A child that another waiter reaped is the error
    /// `ECHILD`. Each other answer of the probe is an error, so the ending step fails with the
    /// case's fence and the lane's guard standing, and the lane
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
/// whole, within the lane's budget of a transcript, and the lines of each apart, so the last
/// line of standard output and the first of standard error are never one line. Each stream is
/// read by its name through [`read_made`], which holds the file it opens there to the file of
/// `made` that the lane made for that stream and gave the case: the case writes its notice to
/// the file it was given, whatever stands at the stream's name by then. A custody notice is a
/// line of either that ends with [`NOTICE_END`], and it gives the notice's sentence, also where
/// the other stream gave no text. With no notice, a stream that gave no text gives the sentence
/// of an output that cannot be read: the lane knows nothing of what such a case wrote, and the
/// kill would free its memory. A stream gives no text where the reader does not return it,
/// where it is past the budget, where its name holds another file than the one the lane made,
/// and where the lane holds no file for it.
///
/// The read is one read, on the turn the kill point falls due and ahead of the kill marker's
/// write. A notice written behind it does not withhold the kill, and neither does a notice that
/// the case's stream refused, which is in no file. The lane reads no other sign, so a case that
/// has met a fault and has not yet written its notice is killed.
///
/// [`Lane::close`] asks the same read once more behind a close that read the case clean, with
/// the handles that the lane still holds of the two transcripts: a sentence there makes the
/// close no clean one.
pub(super) fn withheld(streams: [&Path; 2], made: Option<&[File; 2]>) -> Option<&'static str> {
    let end = Text::from(NOTICE_END);
    let read = |at: usize| {
        let made = &made?[at];
        read_made(streams[at], made, TRANSCRIPT_BYTES)
            .ok()
            .flatten()
    };
    let streams = [read(0), read(1)];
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

/// The place of the readiness search in one stream of a case: the count of the stream's bytes
/// that its turns have searched, and the last of those bytes, kept for a string that two turns
/// cut.
struct Sought {
    stream: PathBuf,
    offset: u64,
    tail: Vec<u8>,
}

impl Sought {
    fn of((stream, offset): (PathBuf, u64)) -> Self {
        Self {
            stream,
            offset,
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
    fn holds(&mut self, ready: &Text) -> bool {
        let budget = u64::try_from(TRANSCRIPT_BYTES).unwrap_or(u64::MAX);
        if self.offset >= budget {
            return false;
        }
        let most = (budget - self.offset).saturating_add(1);
        let fresh = past(&self.stream, self.offset, most).unwrap_or_default();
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
        let text = Text::from(newlines(String::from_utf8_lossy(&window).into_owned()));
        let kept = ready.as_bytes().len().saturating_mul(2);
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
