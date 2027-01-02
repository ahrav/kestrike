//! A stopped group can receive SIGKILL only after the controller acknowledges the case's ID.
//!
//! The end of a case's process group does not show its device functions stopped. Where a close
//! leaves that stop unproven, [`Lane::close`] writes the marker `device-<episode>-<pgid>.json`
//! with a null `pgid` in the custody directory. It does so on three roads: for a case whose kill
//! the watch withheld at the role's kill point for what it read of the case's output, at the
//! close's start and ahead of SIGTERM; for a ready case that outlives its grace behind SIGTERM,
//! ahead of the group's SIGSTOP; and for a ready case that ends inside that grace with no clean
//! close, ahead of the group's SIGSTOP as well. A marker whose write at the close's start failed
//! is written once more on the later of those roads that applies, for its first cause. On one
//! road more, where the close's own stop proof returns an error, the close writes the marker
//! ahead of that error's return, whatever the case declares of its close, with the error in its
//! cause. On another, where the wait of a ready case's grace ends with an error, of the clock,
//! of the sleep or of the read of the leader's status, the close does not know the outcome of
//! the grace, and it writes the marker ahead of that error's return, with the error in its
//! cause. A
//! marker counts as written only where its write passed. A close that reads clean and leaves
//! no written marker leaves the write to the ending step, which makes it through
//! [`Lane::unconfirmed`] where it fails or holds the group and the close attempted no marker.
//! A marker whose last write failed at the close is written once more by the ending step at
//! each of its ends, a pass among them, through [`Lane::outstanding`], for its first cause.
//! Where the ending step's
//! hold of the case's group returns an error, so that custody of the group is not established,
//! and the case has no marker, the step writes the marker
//! through [`Lane::unheld`]. The marker names no
//! process group, so, once written, it holds the host whatever becomes of the group, and the
//! lane holds a row of it under group 0, by which the role exits 4 where its lines are written
//! and 1 where one of them cannot be. An acknowledged containment attempts the marker's removal
//! and leaves no row where that removal leaves no file; a removal that fails leaves the file,
//! which still holds the host, and the marker's row. An
//! operator's removal of the file releases this hold alone. A reboot releases it where the next
//! reading of the custody directory reads the marker, the boot identity it records and the
//! present one: a marker or a boot identity that cannot be read still holds.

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

/// Why the stop of a case's device functions is unproven where its leader stands behind its
/// grace.
const OUTLIVED: &str = "the ready case outlived its grace behind SIGTERM";

/// Why that stop is unproven where the leader of a ready case ended inside its grace and the
/// close is not shown clean: the leader ended with another status than 0, left a member of its
/// group, or left a group whose census failed.
const UNCLEAN: &str = "the ready case ended inside its grace behind SIGTERM with no clean close";

/// Why that stop is unproven where a close read clean, the leader's exit 0 inside its grace with
/// no other member read in its group, and the ending step then returned an error or held the
/// group.
const UNCONFIRMED: &str = "the close read the ready case's exit 0 inside its grace behind SIGTERM and no other member of its group, and the ending step failed or held the group";

/// Why that stop is unproven where the ending step's hold of the case's group returned an
/// error, which follows these words in the marker, and the case had no marker.
const UNHELD: &str = "the ending step did not prove the stop of the case's process group";

/// Why that stop is unproven where the close's own stop proof returned an error, which follows
/// these words in the marker, and no marker had been attempted for the case.
const UNSTOPPED: &str = "the close did not prove the stop of the case's process group";

/// Why that stop is unproven where the wait of a ready case's grace ended with an error, which
/// follows these words in the marker: the close does not know whether the leader ended inside
/// its grace.
const UNKNOWN: &str = "the outcome of the ready case's grace behind SIGTERM is not known";

/// The device marker of one case: its name, the sentence of the cause it was first written
/// for, and its row for [`Lane::left`], whose `failure` stands where the write failed.
#[derive(Debug)]
pub(super) struct Device {
    name: String,
    unproven: Text,
    left: super::controller::Left,
}

impl Device {
    /// A marker counts as written only where its write passed: behind a write that failed the
    /// lane counts on no file, and each later marking point writes the marker once more.
    pub(super) fn written(&self) -> bool {
        self.left.failure.is_none()
    }
}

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
    /// adds. For such a case `close` also writes the marker `device-<episode>-<pgid>.json` ahead
    /// of the group's SIGSTOP, with the custody text `unknown: <device_stop>; the host is left
    /// for an operator`.
    ///
    /// `close` writes that marker on two roads more, with a sentence of the same form that names
    /// another cause, and leaves no `device_stop` and no other member in `entry` for them. For a
    /// case whose kill the watch withheld at the role's kill point, for a custody notice in the
    /// case's output or for an output it could not read, `close` writes the marker at its
    /// start, ahead of SIGTERM and whatever the case declares of its close, with the cause `the
    /// case's kill was withheld at its kill point: <what the watch read>`; the marker then
    /// stands through a clean exit inside the grace, behind which `close` asks no containment,
    /// and a later road of the same close leaves its words as they are. For a ready case that
    /// ends inside its grace with no clean close, its leader ended with another status than 0,
    /// a member left in its group or a census of the group that failed, `close` writes the
    /// marker ahead of the group's SIGSTOP with the cause `the ready case ended inside its
    /// grace behind SIGTERM with no clean close`. A marker whose write at the start failed is
    /// written once more at the later of these points that the close reaches, the reading that
    /// finds the grace spent or the end inside the grace with no clean close, with the cause of
    /// the withheld kill; a close that reaches neither, as one behind a clean exit, makes no
    /// second write and leaves it to the ending step.
    ///
    /// Where the stop proof of the close's containment returns an error, `close` writes the
    /// marker ahead of that error's return, whatever the case declares of its close and whether
    /// or not it reported ready: the proof then shows no member stopped, and no controller is
    /// asked. The cause is `the close did not prove the stop of the case's process group:
    /// <error>`. A written marker stands as it is there, and one whose write failed is written
    /// once more for its first cause.
    ///
    /// Where the wait of the grace ends with an error, `close` does not know whether the leader
    /// ended inside its grace. It leaves `grace` unwritten, writes the marker where no written
    /// one stands, with the cause `the outcome of the ready case's grace behind SIGTERM is not
    /// known (<error>)`, leaves `device_stop` in `entry` with the sentence of that cause, asks
    /// no controller and returns that error, the first it met.
    ///
    /// A close that read clean and that no written marker covers is not final: `close`
    /// notes it in `supervised`, and [`Lane::end`] writes the marker where it fails or holds the
    /// group, with the first cause where a marker's write at the close failed. A marker whose
    /// last write failed is outstanding at the close's return, whatever the close read:
    /// [`Lane::end`] writes it once more on each of its ends, for its first cause. `close` leaves the
    /// marker as it stands at its return in `supervised` on every road, for the ending step.
    ///
    /// Unless the controller acknowledges the case's containment, the lane
    /// holds one row of the marker's text under group 0 on each return of `close` behind the
    /// marker's write, an error among them; where
    /// the marker's last write failed, the row carries the instruction to take the host offline
    /// and that write's sentence fails the
    /// role. An acknowledged containment ends the lane's own hold: `close` attempts the marker's
    /// removal and, where that leaves no file, holds no row for it, also where the group
    /// outlives its
    /// SIGKILL and keeps its own custody. Where the removal fails, the file
    /// stands and still holds the host at the next reading of the custody directory, and the
    /// lane keeps the marker's row. No other
    /// step of the lane removes the marker: the end
    /// of the case's group and the ending step's reap leave it. The lane takes the controller's answer
    /// `contained <case id>` for the containment of the case's device functions as well as of
    /// its process group. The caller owns
    /// the stop reason, supplies the original checked declaration and its unmodified entry, and calls
    /// [`Lane::end`] on success or error. The claim remains spent if a later clock read or send fails.
    ///
    /// # Errors
    /// `close` returns an error if the handle is ineligible or a group signal, census, clock read,
    /// sleep, or status read fails. An error of the grace or the containment is the role's
    /// failure where the role has none yet, ahead of the failure of a marker's write, which
    /// the marker's row names.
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
        let mut device = supervised.kill_withheld().map(|read| {
            let why = format!("the case's kill was withheld at its kill point: {read}");
            self.mark_device(&case.id, child.id(), device_stop(entry, &why))
        });
        let closed = self.closed(case, entry, child, controller, seconds, &mut device);
        let acknowledged = matches!(
            entry.get("containment"),
            Some(Value::Object(containment))
                if containment.get("acknowledged") == Some(&Value::Bool(true))
        );
        // A removal that fails leaves the file, which still holds the host, so its row stays.
        if acknowledged
            && let Some(marked) = &device
            && unmark_sentinel(&self.marks.directory, &marked.name)
        {
            device = None;
        }
        // The close's own error is the first fault: it is the role's failure ahead of the
        // failure of a marker's write, which the row of that write names.
        if let Err(error) = &closed {
            self.fail(Text::from(error.to_string()));
        }
        if let Some(device) = &device {
            self.left(device.left.clone());
        }
        let written = device.as_ref().is_some_and(Device::written);
        supervised.keep_device(device);
        match closed? {
            Closed::Clean if !written => supervised.await_the_end(),
            Closed::Contained(true) => supervised.keep_in_custody(),
            Closed::Clean | Closed::Contained(false) => {}
        }
        Ok(())
    }

    /// The grace and the containment of [`Lane::close`], behind its claim. `device` holds the
    /// device marker where one is written: on entry the one of a withheld kill,
    /// and on each return, an error among them, the one the close wrote where it found the stop
    /// of the case's device functions unproven and no written marker stood.
    fn closed(
        &mut self,
        case: &Case,
        entry: &mut Object,
        child: &std::process::Child,
        controller: Option<&Text>,
        seconds: f64,
        device: &mut Option<Device>,
    ) -> Result<Closed, Error> {
        let mut exit = None;
        let mut outlived = false;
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
                    let unproven = device_stop(entry, &format!("{UNKNOWN} ({error})"));
                    self.lay(&case.id, child.id(), device, &unproven);
                    entry.insert("device_stop", Value::String(unproven));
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
            let unproven = device_stop(entry, OUTLIVED);
            self.lay(&case.id, child.id(), device, &unproven);
            entry.insert("device_stop", Value::String(unproven));
        }
        // A clean close is an exit 0 inside the grace that left no member of the group.
        let clean = match exit {
            Some(0) => self.survivors(child, entry).map(|left| !left),
            _ => Ok(false),
        };
        if matches!(clean, Ok(true)) {
            return Ok(Closed::Clean);
        }
        if exit.is_some() {
            self.lay(&case.id, child.id(), device, &device_stop(entry, UNCLEAN));
        }
        clean?;
        let contained = self.contain_group(case, entry, child, controller, seconds);
        // A proof that returned an error left no `stopped` in the entry: nothing shows the group
        // stopped and no controller was asked, whatever the case declares of its close.
        if let Err(error) = &contained
            && entry.get("stopped").is_none()
        {
            let why = format!("{UNSTOPPED}: {error}");
            self.lay(&case.id, child.id(), device, &device_stop(entry, &why));
        }
        contained.map(Closed::Contained)
    }

    /// `lay` writes the device marker at a point that finds the stop of the case's device
    /// functions unproven. Where `device` holds none, it writes one for the cause
    /// `unproven`. Where the marker's earlier write failed, it writes once more, for the cause
    /// of that first write, and the row of this write takes the place of the earlier one. A
    /// marker that was written keeps its words.
    fn lay(&self, case: &Text, pgid: u32, device: &mut Option<Device>, unproven: &Text) {
        let unproven = match device {
            None => unproven.clone(),
            Some(first) if !first.written() => first.unproven.clone(),
            Some(_) => return,
        };
        *device = Some(self.mark_device(case, pgid, unproven));
    }

    /// `unconfirmed` is the marking point of an ending step that failed or held the group `pgid`
    /// behind a close that read clean and attempted no marker: the
    /// close's census can miss a member, so its clean result is final only behind an ending
    /// step that passes and holds no row for the group. [`Lane::end`] calls it for the case
    /// `case`, and it writes the marker as [`Lane::lay_at_the_end`] states.
    pub(super) fn unconfirmed(
        &mut self,
        case: &Text,
        pgid: u32,
        entry: &Object,
        device: &mut Option<Device>,
    ) {
        self.lay_at_the_end(case, pgid, device, &device_stop(entry, UNCONFIRMED));
    }

    /// `unheld` is the marking point of an ending step whose hold of the group `pgid` returned
    /// `error`, so that custody of the group is not established: the group's own marker goes with
    /// the group, and nothing then holds the host for the case's device functions. The ending
    /// step's hold calls it for the case `case`, and it writes the marker as
    /// [`Lane::lay_at_the_end`] states, with `error` behind the words of its cause.
    pub(super) fn unheld(
        &mut self,
        case: &Text,
        pgid: u32,
        entry: &Object,
        device: &mut Option<Device>,
        error: &dyn std::fmt::Display,
    ) {
        let why = format!("{UNHELD}: {error}");
        self.lay_at_the_end(case, pgid, device, &device_stop(entry, &why));
    }

    /// `lay_at_the_end` writes the device marker at a marking point of the ending step, for
    /// the cause `unproven`, where `device` holds none, and holds its row under group 0. A
    /// marker in `device` stands as it is, with its row: a written one takes no second write,
    /// and one whose write failed is [`Lane::outstanding`]'s to write once more.
    fn lay_at_the_end(
        &mut self,
        case: &Text,
        pgid: u32,
        device: &mut Option<Device>,
        unproven: &Text,
    ) {
        if device.is_none() {
            let marked = self.mark_device(case, pgid, unproven.clone());
            self.left(marked.left.clone());
            *device = Some(marked);
        }
    }

    /// `outstanding` is the last marking point of a marker in `device` whose write failed
    /// ahead of the ending step: the step writes it once more at its end, whatever that end
    /// is, a pass with no row for the group `pgid` among them, for the marker's first cause.
    /// A write that failed frees no host that the same write would hold had it passed. The
    /// row of this write takes the place of the earlier write's among the lane's rows, so one
    /// row stands for the marker. With no marker in `device`, and with a written one, it
    /// writes nothing. [`Lane::end`] calls it for the case `case`.
    pub(super) fn outstanding(&mut self, case: &Text, pgid: u32, device: &mut Option<Device>) {
        let Some(first) = device.take_if(|first| !first.written()) else {
            return;
        };
        let marked = self.mark_device(case, pgid, first.unproven);
        let earlier =
            |(group, custody): &(u32, Text)| *group == 0 && *custody == first.left.custody;
        match self.held.iter().position(earlier) {
            Some(row) => {
                if let Some(failure) = &marked.left.failure {
                    self.fail(failure.clone());
                }
                self.held[row].1 = marked.left.custody.clone();
            }
            None => self.left(marked.left.clone()),
        }
        *device = Some(marked);
    }

    /// `mark_device` writes the marker `device-<episode>-<pgid>.json` for the case `case`, the
    /// stop of whose device functions the sentence `unproven` names as not shown, and returns
    /// the marker with the row for [`Lane::left`].
    fn mark_device(&self, case: &Text, pgid: u32, unproven: Text) -> Device {
        let name = format!("device-{}-{pgid}", self.marks.episode);
        let custody = text!("unknown: ", &unproven, "; the host is left for an operator");
        let release =
            Text::from("the case's device functions are shown stopped or the host is contained");
        let id = Value::String(case.clone());
        let (_, left) = mark_host(&self.marks, &name, "device", &id, custody, release, None);
        Device {
            name,
            unproven,
            left,
        }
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

/// The sentence that names the stop of a case's device functions as unproven, for the cause
/// `why`: a ready case that outlived its grace behind SIGTERM, a case whose kill the watch
/// withheld, a ready case that ended inside its grace with no clean close, a ready case the
/// wait of whose grace ended with an error, a close whose stop
/// proof returned an error, a close that read
/// clean and that the ending step did not confirm, or an ending step whose hold of the case's
/// group returned an error. The lane cannot
/// tell a process that holds itself because a device function's stop is not shown from another,
/// and the end of a process shows nothing of a device. The sentence names the port by the
/// `address` of the entry's `mappings`, `unnamed` where that is no text, and the PCI functions by
/// their `functions`, as `repr` prints a flat array of texts, the form the lane's start writes. Any
/// other `functions` reads `unreadable`: the sentence is built ahead of the group's stop, so it
/// reads the kind of each item of the outer array and descends into no value. An entry whose
/// `mappings` is no object names no port.
fn device_stop(entry: &Object, why: &str) -> Text {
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
