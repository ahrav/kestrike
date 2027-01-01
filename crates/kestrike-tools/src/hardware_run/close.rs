//! A stopped group can receive SIGKILL only after the controller acknowledges the case's ID.
//!
//! Where a ready case outlives its grace behind SIGTERM, the stop of its device functions is
//! unproven, and the end of its process group does not prove it. [`Lane::close`] then writes the
//! marker `device-<episode>-<pgid>.json` with a null `pgid` in the custody directory, ahead of
//! the group's SIGSTOP. The marker names no process group, so it holds the host for the current
//! boot whatever becomes of the group, and the role exits as held by a row of it under group 0.
//! An acknowledged containment removes the marker and leaves no row; an operator's removal of
//! the file and a reboot are the only other releases.
//!
//! Where the wait of that grace ends with an error, of the clock, of the sleep or of the read of
//! the leader's status, the close does not know the outcome of the grace. It writes the same
//! marker and holds the same row ahead of the error's return, so no return of a close behind
//! its SIGTERM leaves the device unmarked unless the leader was shown to have ended inside its
//! grace.

use std::io;
use std::time::Duration;

use super::controller::{ask_marked, mark_host};
use super::held::{Held, held};
use super::{Case, Error, Lane, Supervised};
use crate::hardware_host::{
    Clocks, Leader, POLL, group_dumping, send, stop_proved, stopped, unmark_sentinel,
};
use crate::hardware_lane::STOP_SECONDS;
use crate::host_stop::{Delivered, Record};
use crate::json::{Integer, Object, Value};
use crate::python::{repr, repr_float};
use crate::text::{Text, strip_str, text};

const KILL_SECONDS: f64 = 20.0;

/// What [`device_stop`] says of a grace that the leader outlived.
const OUTLIVED: &str = "the ready case outlived its grace behind SIGTERM";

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
    /// adds. For such a case `close` also writes the marker `device-<episode>-<pgid>.json` ahead
    /// of the group's SIGSTOP, with the custody text `unknown: <device_stop>; the host is left
    /// for an operator`. Unless the controller acknowledges the case's containment, the lane
    /// holds a row of that text under group 0 on each return of `close`, an error among them; a
    /// write that fails adds the instruction to take the host offline to the row and fails the
    /// role. An acknowledged containment releases the hold: `close` removes the marker, passing
    /// over a removal that fails, and holds no row for it, also where the group outlives its
    /// SIGKILL and keeps its own custody. The lane takes the controller's answer
    /// `contained <case id>` for the containment of the case's device functions as well as of
    /// its process group. The caller owns
    /// the stop reason, supplies the original checked declaration and its unmodified entry, and calls
    /// [`Lane::end`] on success or error. The claim remains spent if a later clock read or send fails.
    ///
    /// Where the wait of the grace ends with an error, `close` does not know whether the leader
    /// ended inside its grace. It leaves `grace` unwritten, writes the marker
    /// `device-<episode>-<pgid>.json` and `device_stop` with a sentence that says that the outcome
    /// of the grace is not known and gives the error, holds the marker's row under group 0, asks
    /// no controller and returns that error, the first it met. [`Lane::end`] removes no such
    /// marker, so it stands behind a reap of the group.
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
        let mut exit = None;
        let mut unproven = None;
        let grace = if !case.closes_on_sigterm {
            "not requested: the case does not close on SIGTERM"
        } else if entry.get("ready").is_none() {
            "not requested: the case had not reported the readiness its close handler prints"
        } else {
            let now = self.clocks.monotonic_ns().map_err(Error::Clock)?;
            status(child.id())?;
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
                    let unknown = format!(
                        "the outcome of the ready case's grace behind SIGTERM is not known ({error})"
                    );
                    let unproven = device_stop(entry, &unknown);
                    let (_, left) = self.mark_device(case, child.id(), &unproven);
                    entry.insert("device_stop", Value::String(unproven));
                    self.left(left);
                    return Err(error);
                }
            };
            if exit.is_some() {
                "exited within grace"
            } else {
                unproven = Some(device_stop(entry, OUTLIVED));
                "alive after grace"
            }
        };
        entry.insert("grace", Value::String(Text::from(grace)));
        let device = unproven.map(|unproven| {
            let marked = self.mark_device(case, child.id(), &unproven);
            entry.insert("device_stop", Value::String(unproven));
            marked
        });
        if exit == Some(0) && !self.survivors(child, entry)? {
            return Ok(());
        }
        let contained = self.contain_group(case, entry, child, controller, seconds);
        if let Some((name, left)) = device {
            let acknowledged = matches!(
                entry.get("containment"),
                Some(Value::Object(containment))
                    if containment.get("acknowledged") == Some(&Value::Bool(true))
            );
            if acknowledged {
                unmark_sentinel(&self.marks.directory, &name);
            } else {
                self.left(left);
            }
        }
        if contained? {
            supervised.keep_in_custody();
        }
        Ok(())
    }

    /// `mark_device` writes the marker `device-<episode>-<pgid>.json` for a ready case that
    /// outlived its grace behind SIGTERM, or whose grace ended with an error, whose entry names
    /// the stop of its device functions as `unproven`, and returns the marker's name with the
    /// row for [`Lane::left`].
    fn mark_device(
        &self,
        case: &Case,
        pgid: u32,
        unproven: &Text,
    ) -> (String, super::controller::Left) {
        let name = format!("device-{}-{pgid}", self.marks.episode);
        let custody = text!("unknown: ", unproven, "; the host is left for an operator");
        let release =
            Text::from("the case's device functions are shown stopped or the host is contained");
        let id = Value::String(case.id.clone());
        let (_, left) = mark_host(&self.marks, &name, "device", &id, custody, release, None);
        (name, left)
    }

    /// Stops the group after a natural exit with survivors. For a supervision stop or withheld kill,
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
            Ok(super::Ended::Exited {
                descendants: true,
                ..
            })
        ) {
            return Err(Error::refused(Text::from(
                "direct containment requires an exit with survivors; use close for a stop or withheld kill",
            )));
        }
        supervised.claim_close(case, entry)?;
        if self.contain_group(case, entry, child, controller, seconds)? {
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
            (
                report(
                    Value::Null,
                    false,
                    Text::from("not asked: the group had not stopped"),
                ),
                false,
            )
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

/// The sentence of a ready case whose close, behind its SIGTERM, did not see the leader end
/// inside its grace: `grace` says that the case outlived it, [`OUTLIVED`], or that its outcome is
/// not known. Its process may hold itself because a device function's stop is not shown, and the
/// lane cannot tell which, so the
/// sentence names the stop of the case's device functions as unproven. It names the port by the
/// `address` of the entry's `mappings`, `unnamed` where that is no text, and the PCI functions by
/// their `functions`, as `repr` prints a flat array of texts, the form the lane's start writes. Any
/// other `functions` reads `unreadable`: the sentence is built ahead of the group's stop, so it
/// reads the kind of each item of the outer array and descends into no value. An entry whose
/// `mappings` is no object names no port.
fn device_stop(entry: &Object, grace: &str) -> Text {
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
        grace,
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
