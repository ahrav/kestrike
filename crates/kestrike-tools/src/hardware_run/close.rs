//! A stopped group can receive SIGKILL only after the controller acknowledges the case's ID.
//!
//! The end of a case's process group does not show its device functions stopped. The lane's
//! fence, the sentinel `starting-<supervisor>.json` that [`Lane::supervise`] writes ahead of a
//! case's start, holds the host from then on, and a close takes nothing away: [`Lane::end`]
//! alone lifts the fence, at its end, for what the case's handle was shown. A close shows two
//! things. It shows that it read the case clean: an exit 0 inside the grace with no other
//! member read in the group, behind no withheld kill. And it shows that the controller
//! acknowledged the case's containment, with exit 0 and the exact answer. On every other road
//! the close leaves the fence as it stands, with no act. Where it knows why the stop of the
//! case's device functions is not shown, it leaves the cause with the handle, for the row of a
//! fence that stays: a kill that the watch withheld, a grace that the case outlived or whose
//! wait ended with an error, an end inside the grace with no clean close, a containment that
//! ended with an error, that left members running or that no controller acknowledged, and an
//! error of the close itself. The first cause that a road leaves stands.

use std::io;
use std::time::Duration;

use super::controller::ask_marked;
use super::held::{Held, held};
use super::supervise::Shown;
use super::{Case, Error, Lane, Supervised};
use crate::hardware_host::{Clocks, Leader, POLL, group_dumping, send, stop_proved, stopped};
use crate::hardware_lane::STOP_SECONDS;
use crate::host_stop::{Delivered, Record};
use crate::json::{Integer, Object, Value};
use crate::python::{repr, repr_float};
use crate::text::{Text, strip_str, text};

const KILL_SECONDS: f64 = 20.0;

/// Why the stop of a case's device functions is unproven where its leader stands behind its
/// grace. A fence that stays with this cause alone carries the release by a shown stop of the
/// device functions.
pub(super) const OUTLIVED: &str = "the ready case outlived its grace behind SIGTERM";

/// Why that stop is unproven where the leader of a ready case ended inside its grace and the
/// close is not shown clean: the leader ended with another status than 0, left a member of its
/// group, or left a group whose census failed.
const UNCLEAN: &str = "the ready case ended inside its grace behind SIGTERM with no clean close";

/// Why that stop is unproven where the close found the ready case's leader ended at its read
/// ahead of its SIGTERM: the exit is no answer to the signal.
const AHEAD: &str = "the ready case had ended ahead of the close's SIGTERM";

/// The end of the cause for which that stop is unproven where the close read the case clean
/// and its read of the case's output then found a custody notice, or no text: the words
/// follow what the read found.
const NOTICED: &str = " behind the ready case's exit 0 inside its grace";

/// Why that stop is unproven where a close read clean, the leader's exit 0 inside its grace with
/// no other member read in its group, and the ending step then returned an error or held the
/// group.
pub(super) const UNCONFIRMED: &str = "the close read the ready case's exit 0 inside its grace behind SIGTERM and no other member of its group, and the ending step failed or held the group";

/// Why that stop is unproven where the ending step's hold of the case's group returned an
/// error, which follows these words.
pub(super) const UNHELD: &str =
    "the ending step did not prove the stop of the case's process group";

/// Why that stop is unproven where the wait of a ready case's grace ended with an error, which
/// follows these words: the close does not know whether the leader ended inside its grace.
const UNKNOWN: &str = "the outcome of the ready case's grace behind SIGTERM is not known";

/// Why that stop is unproven where the containment of the case's group, a close's or the one
/// behind an exit with survivors, returned an error, which follows these words: the error of
/// its stop proof, or of a read, a signal or a wait ahead of it or behind it.
const UNCONTAINED: &str = "the containment of the case's process group ended with an error";

/// Why that stop is unproven where the containment's stop proof ran to its limit with members
/// of the group still running, so that no controller was asked.
const RUNNING: &str =
    "members of the case's process group still ran at the limit of its stop proof";

/// Why that stop is unproven where the containment returned with no acknowledgement: no
/// controller was named, or the one that was asked did not answer with exit 0 and the exact
/// words.
const UNACKNOWLEDGED: &str = "no controller acknowledged the case's containment";

/// Why that stop is unproven where the close returned an error ahead of each of its other
/// causes, which follows these words.
const UNCLOSED: &str = "the close ended with an error";

/// What the containment records as its answer where its stop proof left members running.
const NOT_ASKED: &str = "not asked: the group had not stopped";

/// How the grace and the containment of a close ended.
enum Closed {
    /// The leader exited 0 inside its grace and the census read no member of its group, so no
    /// containment was asked.
    Clean,
    /// The containment returned; the value says whether the group outlived the SIGKILL of an
    /// acknowledged containment and keeps its own custody.
    Contained(bool),
}

impl<C: Clocks> Lane<'_, C> {
    /// After a supervision stop or withheld kill, a declared close gets SIGTERM and its grace
    /// on the lane clock if `entry` contains `ready`, including null. A clean exit with an empty
    /// group completes the close; otherwise containment follows the stop proof. The grace starts
    /// with a 1 ms pause and doubles each pause up to the smaller of [`POLL`] and the remaining
    /// grace. `grace` records the
    /// outcome or reason for skipping SIGTERM. `exited within grace` means that the last
    /// observation of the grace saw the leader ended; where the grace ran out, that observation
    /// begins behind the clock reading that finds it spent. The word gives no time of the exit,
    /// so a leader that ends just behind its grace can read as inside it. `alive after grace`
    /// comes only from an observation begun behind that reading.
    /// `close_requested` dates the request. A case that
    /// still stands behind its grace leaves `device_stop` in `entry`: the sentence that names the
    /// stop of its device functions as unproven, with the port and the PCI functions that the
    /// entry's `mappings` holds. The custody text of its group, held or left killed, carries
    /// that sentence behind its own words and ahead of the clause that a failed marker write
    /// adds. Where the wait of the grace ends with an error, `close` does not know whether the
    /// leader ended inside its grace: it leaves `grace` unwritten, leaves `device_stop` with a
    /// sentence that says that the outcome of the grace is not known and gives the error, asks
    /// no controller and returns that error, the first it met.
    ///
    /// `close` writes no marker and removes none. The fence that [`Lane::supervise`] wrote
    /// ahead of the case's start stands through every return of `close`, an error among them,
    /// and [`Lane::end`] lifts it for what `close` leaves with `supervised`: that it read the
    /// case clean, or that the controller acknowledged the case's containment. A clean close
    /// is an exit 0 inside the grace, behind the close's SIGTERM, with no member read in the
    /// group. It is none where the watch or [`Lane::kill`] withheld the case's kill, where
    /// the leader had ended at the close's read ahead of its signal, and where the case's
    /// output, which `close` reads once behind the exit, holds a custody notice or gives no
    /// text. On each other
    /// road `close` leaves the first cause it knows for which the stop of the case's device
    /// functions is not shown, for the row of the fence: the kill that the watch withheld, with
    /// what it read; the grace that the case outlived; the grace whose outcome is not known;
    /// the end inside the grace with no clean close; the containment that returned an error,
    /// that left members running at the limit of its stop proof, or that no controller
    /// acknowledged; and an error of `close` ahead of those.
    ///
    /// The lane takes the controller's answer
    /// `contained <case id>` for the containment of the case's device functions as well as of
    /// its process group. The caller owns
    /// the stop reason, supplies the original checked declaration and its unmodified entry, and calls
    /// [`Lane::end`] on success or error. The claim remains spent if a later clock read or send fails.
    ///
    /// # Errors
    /// `close` returns an error if the handle is ineligible or a group signal, census, clock read,
    /// sleep, or status read fails.
    pub fn close(
        &mut self,
        case: &Case,
        entry: &mut Object,
        supervised: &Supervised,
        controller: Option<&Text>,
        seconds: f64,
    ) -> Result<(), Error> {
        let child = supervised.child(self.id)?;
        if !matches!(
            supervised.ended(),
            Ok(super::Ended::Stopped(_) | super::Ended::Kill)
        ) {
            return Err(Error::refused(Text::from(
                "close requires a supervision stop or a withheld kill",
            )));
        }
        supervised.claim_close(case, entry)?;
        // A custody notice, and an output that may hide one, say that the stop of the case's
        // device functions is not shown, whatever the close then finds of the case's process.
        let withheld = supervised.kill_withheld();
        if let Some(read) = withheld {
            supervised.leave(|| format!("the case's kill was withheld at its kill point: {read}"));
        }
        // A kill that the lane's kill withheld, for its marker's write or a lane signal, is
        // no clean close either: the case stood at its kill point, and no kill was sent.
        let unsent = supervised.withheld_at_the_kill();
        let closed = self.closed(case, entry, supervised, child, controller, seconds);
        match &closed {
            Ok(Closed::Clean) if withheld.is_none() && unsent.is_none() => {
                // A custody notice says that the case keeps its memory until the host is
                // contained, whatever its process then does. The watch reads the case's
                // output for one at a kill point alone, so a case that a deadline or a lane
                // signal stopped comes here unread. The close reads the output once behind
                // the leader's exit: a notice that stands there, and an output that cannot be
                // read, make the close no clean one.
                let read =
                    super::supervise::withheld(supervised.streams(), self.transcripts.as_ref());
                match read.and_then(|read| read.strip_prefix("kill withheld: ")) {
                    None => supervised.show(Shown::Clean),
                    Some(read) => supervised.leave(|| format!("{read}{NOTICED}")),
                }
            }
            Ok(Closed::Contained(true)) => supervised.keep_in_custody(),
            Ok(Closed::Clean) => {
                if let Some(why) = unsent {
                    supervised
                        .leave(|| format!("the case's kill was withheld at its kill point: {why}"));
                }
            }
            Ok(Closed::Contained(false)) => {}
            Err(error) => supervised.leave(|| format!("{UNCLOSED}: {error}")),
        }
        closed.map(drop)
    }

    /// The grace and the containment of [`Lane::close`], behind its claim. On each return that
    /// is no clean close it has left with `supervised` the cause it knows for which the stop of
    /// the case's device functions is not shown, or what [`Lane::contained`] was shown.
    fn closed(
        &mut self,
        case: &Case,
        entry: &mut Object,
        supervised: &Supervised,
        child: &std::process::Child,
        controller: Option<&Text>,
        seconds: f64,
    ) -> Result<Closed, Error> {
        let mut exit = None;
        let mut outlived = false;
        let mut ahead = false;
        let grace = if !case.closes_on_sigterm {
            "not requested: the case does not close on SIGTERM"
        } else if entry.get("ready").is_none() {
            "not requested: the case had not reported the readiness its close handler prints"
        } else {
            let now = self.clocks.monotonic_ns().map_err(Error::Clock)?;
            // A leader that had ended at this read did not end by the close's SIGTERM: its
            // exit is no answer to that signal, whatever its status.
            ahead = status(child.id())?.is_some();
            let leader = Leader::new(child).map_err(Error::Custody)?;
            entry.insert(
                "close_requested",
                Value::Float(crate::fis_controller::seconds(now)),
            );
            send(&leader, libc::SIGTERM).map_err(Error::Custody)?;
            let waited = wait(
                &mut self.clocks,
                case.grace,
                Duration::from_millis(1),
                || status(child.id()),
            );
            exit = match waited {
                Ok(exit) => exit,
                Err(error) => {
                    let unknown = format!("{UNKNOWN} ({error})");
                    let unproven = device_stop(entry, &unknown);
                    entry.insert("device_stop", Value::String(unproven));
                    supervised.leave(|| unknown);
                    return Err(error);
                }
            };
            if exit.is_some() {
                "exited within grace"
            } else {
                outlived = true;
                "alive after grace"
            }
        };
        entry.insert("grace", Value::String(Text::from(grace)));
        if outlived {
            supervised.leave(|| OUTLIVED.to_owned());
            let unproven = device_stop(entry, OUTLIVED);
            entry.insert("device_stop", Value::String(unproven));
        }
        // A clean close is an exit 0 inside the grace, behind the close's SIGTERM, that left
        // no member of the group.
        let clean = match exit {
            Some(0) if !ahead => self.survivors(child, entry).map(|left| !left),
            _ => Ok(false),
        };
        if matches!(clean, Ok(true)) {
            return Ok(Closed::Clean);
        }
        if ahead {
            supervised.leave(|| AHEAD.to_owned());
        }
        if exit.is_some() {
            supervised.leave(|| UNCLEAN.to_owned());
        }
        clean?;
        self.contained(case, entry, supervised, child, controller, seconds)
            .map(Closed::Contained)
    }

    /// The containment of a case's group for [`Lane::close`] and [`Lane::contain_or_hold`],
    /// with what it leaves with `supervised`. Where the entry records the controller's
    /// acknowledgement, also behind an error of the steps that follow it, it shows that
    /// acknowledgement. Otherwise it leaves the cause for which the stop of the case's device
    /// functions is not shown: the error that the containment returned, whatever its step; the
    /// members that still ran at the limit of its stop proof; or the acknowledgement that no
    /// controller gave.
    fn contained(
        &mut self,
        case: &Case,
        entry: &mut Object,
        supervised: &Supervised,
        child: &std::process::Child,
        controller: Option<&Text>,
        seconds: f64,
    ) -> Result<bool, Error> {
        let contained = self.contain_group(case, entry, child, controller, seconds);
        let recorded = match entry.get("containment") {
            Some(Value::Object(containment)) => Some(containment),
            _ => None,
        };
        let member = |name: &str| recorded.and_then(|containment| containment.get(name));
        if member("acknowledged") == Some(&Value::Bool(true)) {
            supervised.show(Shown::Acknowledged);
        } else {
            supervised.leave(|| match &contained {
                Err(error) => format!("{UNCONTAINED}: {error}"),
                Ok(_) if member("answer") == Some(&Value::String(Text::from(NOT_ASKED))) => {
                    RUNNING.to_owned()
                }
                Ok(_) => UNACKNOWLEDGED.to_owned(),
            });
        }
        contained
    }

    /// Stops the group after a natural exit with survivors, and after a natural exit with
    /// another status than 0, a death by a signal among them, whose group holds the ended
    /// leader alone: such an exit shows nothing of the case's device functions, and the
    /// controller's acknowledgement is what can lift the fence behind it. For a supervision stop or withheld kill,
    /// [`Lane::close`] checks the declaration and readiness before choosing a signal. The stop
    /// proof requires a process table that exposes the group's members and tasks. After the proof,
    /// an absent or empty `controller` records `no controller`. Otherwise, exit zero and the
    /// stripped answer `contained <case id>` within `seconds` authorize SIGKILL.
    ///
    /// The receipt records `stopped` and `containment`. `Ok(())` also covers an expired stop proof,
    /// an unanswered request and members still present twenty seconds after SIGKILL. The caller passes
    /// the original checked declaration and its unmodified entry. A failure after `claim_close`
    /// succeeds consumes the shared attempt. The caller then uses [`Lane::end`] for custody or reap.
    ///
    /// # Errors
    /// `contain_or_hold` returns an error if the handle is ineligible or a signal, process read,
    /// clock read, or sleep fails.
    pub fn contain_or_hold(
        &mut self,
        case: &Case,
        entry: &mut Object,
        supervised: &Supervised,
        controller: Option<&Text>,
        seconds: f64,
    ) -> Result<(), Error> {
        let child = supervised.child(self.id)?;
        if !matches!(
            supervised.ended(),
            Ok(super::Ended::Exited { status, descendants }) if *descendants || *status != 0
        ) {
            return Err(Error::refused(Text::from(
                "direct containment requires an exit with survivors or with another status than 0; use close for a stop or withheld kill",
            )));
        }
        supervised.claim_close(case, entry)?;
        if self.contained(case, entry, supervised, child, controller, seconds)? {
            supervised.keep_in_custody();
        }
        Ok(())
    }

    fn contain_group(
        &mut self,
        case: &Case,
        entry: &mut Object,
        child: &std::process::Child,
        controller: Option<&Text>,
        seconds: f64,
    ) -> Result<bool, Error> {
        *self
            .gate
            .closing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        status(child.id())?;
        let leader = Leader::new(child).map_err(Error::Custody)?;
        send(&leader, libc::SIGSTOP).map_err(Error::Custody)?;
        let running = stopped(
            leader.pid(),
            Duration::from_secs_f64(STOP_SECONDS),
            &self.proc,
            &mut self.clocks,
        )
        .map_err(Error::Custody)?;
        let dumped = group_dumping(leader.pid(), &self.proc).map_err(Error::Processes)?;
        let proved = stop_proved(&running, &dumped, "the controller was asked");
        entry.insert("stopped", Value::String(proved.clone()));
        let (containment, acknowledged) = if running.is_empty() {
            self.contain(case, &leader, controller, seconds)
        } else {
            (report(Value::Null, false, Text::from(NOT_ASKED)), false)
        };
        entry.insert("containment", Value::Object(containment));
        if acknowledged {
            status(child.id())?;
            send(&leader, libc::SIGKILL).map_err(Error::Custody)?;
            let proc = self.proc.clone();
            let gone = wait(&mut self.clocks, KILL_SECONDS, POLL, || {
                Ok((status(child.id())?.is_some()
                    && super::kill::members_of(&proc, leader.pid())?.is_empty())
                .then_some(()))
            })?;
            let members = self.members(leader.pid())?;
            if gone.is_none() && !members.is_empty() {
                let left = text!(
                    "members ",
                    repr(&Value::Array(members)),
                    " of process group ",
                    leader.pid().to_string(),
                    " alive ",
                    repr_float(KILL_SECONDS),
                    " s after the SIGKILL of their acknowledged containment"
                );
                entry.insert("stopped", Value::String(text!(proved, "; ", &left)));
                let pid = leader.pid();
                self.leave_killed(entry, pid, &left)?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn left(&mut self, left: super::controller::Left) {
        if let Some(failure) = left.failure {
            self.fail(failure);
        }
        self.held.push((0, left.custody));
    }

    fn contain(
        &mut self,
        case: &Case,
        leader: &Leader<'_>,
        controller: Option<&Text>,
        seconds: f64,
    ) -> (Object, bool) {
        let mut request = Object::new();
        request.insert("episode", Value::String(Text::from_os(&self.role.episode)));
        request.insert("profile", Value::String(self.role.profile.clone()));
        request.insert("role", Value::String(self.role.name.clone()));
        request.insert("case", Value::String(case.id.clone()));
        request.insert(
            "pid",
            Value::Integer(Integer::from(u64::from(leader.pid()))),
        );
        request.insert("restoration", case.restoration.clone());
        let (ack, answer) = match controller.filter(|cmd| !cmd.is_empty()) {
            None => (false, Text::from("no controller")),
            Some(cmd) => {
                let asked = ask_marked(
                    cmd.clone(),
                    seconds,
                    Text::from("contain"),
                    request.clone(),
                    &self.marks,
                    None,
                );
                if let Some(left) = asked.left {
                    self.left(left);
                }
                match asked.code {
                    None => (false, Text::from(asked.out)),
                    Some(code) => {
                        let answer = Text::from(strip_str(&asked.out));
                        (
                            code == 0 && answer == text!("contained ", &case.id),
                            text!("exit ", code.to_string(), ": ", answer),
                        )
                    }
                }
            }
        };
        (report(Value::Object(request), ack, answer), ack)
    }
}

/// The sentence that names the stop of a case's device functions as unproven, for the cause
/// `why`, which a road of the lane left or the end of the ending step gives. The lane cannot
/// tell a process that holds itself because a device function's stop is not shown from another,
/// and the end of a process shows nothing of a device. The sentence names the port by the
/// `address` of the entry's `mappings`, `unnamed` where that is no text, and the PCI functions by
/// their `functions`, as `repr` prints a flat array of texts, the form the lane's start writes. Any
/// other `functions` reads `unreadable`: the sentence is built ahead of the group's stop, so it
/// reads the kind of each item of the outer array and descends into no value. An entry whose
/// `mappings` is no object names no port.
pub(super) fn device_stop(entry: &Object, why: &str) -> Text {
    let named = match entry.get("mappings") {
        Some(Value::Object(mappings)) => {
            let port = match mappings.get("address") {
                Some(Value::String(address)) => address.clone(),
                _ => Text::from("unnamed"),
            };
            let functions = match mappings.get("functions") {
                Some(list @ Value::Array(items))
                    if items.iter().all(|item| matches!(item, Value::String(_))) =>
                {
                    repr(list)
                }
                _ => "unreadable".to_owned(),
            };
            text!("port ", port, ", PCI functions ", functions)
        }
        _ => Text::from("no mappings file names its port"),
    };
    text!(
        "the stop of the case's device functions is unproven: ",
        why,
        "; ",
        named
    )
}

fn report(request: Value, ack: bool, answer: Text) -> Object {
    let mut entry = Object::new();
    entry.insert("requested", request);
    entry.insert("acknowledged", Value::Bool(ack));
    entry.insert("answer", Value::String(answer));
    entry
}

fn status(pid: u32) -> Result<Option<i32>, Error> {
    match held(pid).map_err(Error::Process)? {
        Held::Gone => Err(Error::Process(io::Error::from_raw_os_error(libc::ECHILD))),
        Held::Ended(code) => Ok(Some(code)),
        Held::Running => Ok(None),
    }
}

/// `wait` calls `observed` until it returns a result or the lane clock finds `seconds` spent since
/// the reading at its start, with a pause between two calls that starts at `interval` and doubles
/// up to [`POLL`], cut to the time left. Where a reading finds the time spent, `wait` calls
/// `observed` once more and returns that call's result, with no pause between the two. So
/// `Ok(None)`, the timeout, comes only from an observation begun behind the clock reading that
/// found the time spent, and a result that appeared between the last observation ahead of that
/// reading and the reading is returned. The last observation shows the state it saw and not when
/// that state came about: a result that appears just behind the expiry reads as one inside the
/// time.
///
/// # Errors
///
/// `wait` returns the error of `observed`, the last call's included, of a failed clock reading
/// and of a sleep.
fn wait<T>(
    clocks: &mut impl Clocks,
    seconds: f64,
    mut interval: Duration,
    mut observed: impl FnMut() -> Result<Option<T>, Error>,
) -> Result<Option<T>, Error> {
    let start = clocks.monotonic_ns().map_err(Error::Clock)?;
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    loop {
        if let Some(result) = observed()? {
            return Ok(Some(result));
        }
        let now = clocks.monotonic_ns().map_err(Error::Clock)?;
        let left = seconds - Duration::from_nanos(now.saturating_sub(start)).as_secs_f64();
        if left <= 0.0 {
            return observed();
        }
        let pause = Duration::from_secs_f64(left.min(interval.as_secs_f64()));
        interval = (pause * 2).min(POLL);
        clocks
            .sleep(&mut record, pause.max(Duration::from_nanos(1)))
            .map_err(Error::Sleep)?;
    }
}

#[cfg(test)]
#[path = "close_tests.rs"]
mod tests;
