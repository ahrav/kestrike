//! [`Lane::kill`] sends SIGKILL to a case's group at the role's declared point, behind the host's
//! kill marker `killed-<episode>.json`, and waits the case's grace for the group to end. The watch
//! hands it a case only where its one read of the case's output at that point gave the text of
//! both streams and no custody notice in either
//! ([`Ended::Kill`](super::supervise::Ended::Kill)): a case whose output held one at that read, or
//! could not be read, gets no SIGKILL at the kill point and takes [`Lane::close`]. A notice
//! written behind that read, ahead of the signal, does not withhold the kill.

use super::held::{Held, held};
use super::lane::{Case, Error, Lane, failure, recorded};
use super::supervise::{Shown, Supervised};
use crate::hardware_host::{
    Clocks, Leader, POLL, group_alive, group_census, send, unmark_sentinel, write_custody_marker,
};
use crate::host_stop::{Delivered, Record};
use crate::json::{Integer, Object, Value};
use crate::python::repr;
use crate::text::{Text, text};

impl<C: Clocks> Lane<'_, C> {
    /// `kill` returns the leader's status beside the result of its steps. A leader that ended with an
    /// empty group makes `kill` return its status before the marker's write. A marker write failure
    /// or a signal recorded behind the marker's write withholds the kill: `kill` sets the entry's
    /// `stop` and returns `(None, Lane::close(...))`. If the marker write succeeds and the signal
    /// check passes, `kill` rechecks the leader and its group: where the leader has ended and no
    /// member lives, it removes the marker and returns the leader's status before the SIGKILL step.
    /// After SIGKILL the marker
    /// stays; `kill` appends the `killed` event, waits `case.grace` for the leader and its group to
    /// end, relays the case's last observations, and hands a group that still stands to
    /// [`Lane::leave_killed`]. Where that recheck found the leader ended beside a living member,
    /// the lane still kills the group, and what it stores of the kill, the `killed` event's
    /// fields and the object of a kill it could not record alike, holds the leader's status as
    /// `ended`: the leader had not ended by this kill. A leader that ran at that read leaves no
    /// such member. A lane with no observer log stores a null of a kill that found the leader
    /// running and, of one that found it ended, an object that holds `ended` alone.
    ///
    /// What the entry stores as `killed` is what the log holds of the kill. A `killed` event
    /// whose whole line stands is that event, also where the append's unlock or close failed
    /// behind the line, as [`recorded`] reads it. The object with the member `unrecorded`, and
    /// the role's failure that the case could not record its kill, stand only for an append
    /// that [`failure`] takes, which leaves no whole line of the event. The relay of the
    /// case's last observations stores each observation whose line stands, and the kill
    /// passes over one that the relay could not record.
    pub(super) fn kill(
        &mut self,
        case: &Case,
        entry: &mut Object,
        supervised: &mut Supervised,
        controller: Option<&Text>,
        seconds: f64,
    ) -> (Option<i32>, Result<(), Error>) {
        match self.killed(case, entry, supervised) {
            Ok(Sent::Status(status)) => (status, Ok(())),
            Ok(Sent::Left(status)) => {
                supervised.keep_in_custody();
                (status, Ok(()))
            }
            Ok(Sent::Withheld(why)) => {
                // A kill that the lane withheld at the kill point is no clean close, however
                // the case then ends: the close keeps the reason with the handle.
                supervised.withhold(why);
                (
                    None,
                    self.close(case, entry, supervised, controller, seconds),
                )
            }
            Err(error) => (None, Err(error)),
        }
    }

    fn killed(
        &mut self,
        case: &Case,
        entry: &mut Object,
        supervised: &Supervised,
    ) -> Result<Sent, Error> {
        let child = supervised.child(self.id)?;
        let pid = child.id();
        let status = |pid| match held(pid).map_err(Error::Process)? {
            Held::Ended(status) => Ok(Some(status)),
            Held::Running => Ok(None),
            Held::Gone => Err(Error::Process(std::io::Error::from_raw_os_error(
                libc::ECHILD,
            ))),
        };
        let leader = Leader::new(child).map_err(Error::Custody)?;
        let alive = |lane: &Self| group_alive(&leader, &lane.proc).map_err(Error::Processes);
        if let Some(ended) = status(pid)?
            && !alive(self)?
        {
            return Ok(Sent::Status(Some(ended)));
        }
        let name = format!("killed-{}", Text::from_os(&self.role.episode));
        let mut record = Object::new();
        record.insert("pgid", Value::Null);
        record.insert("episode", Value::String(Text::from_os(&self.role.episode)));
        record.insert("profile", Value::String(self.role.profile.clone()));
        record.insert("role", Value::String(self.role.name.clone()));
        record.insert("case", Value::String(case.id.clone()));
        // The process that sends the kill: a sweep's read behind the end of a role takes the
        // marker for that role's by it.
        let own = Integer::from(u64::from(std::process::id()));
        record.insert("supervisor", Value::Integer(own));
        record.insert(
            "custody",
            Value::String(Text::from(
                "the killed owner's host awaits the deployment owner's containment",
            )),
        );
        if let Err(error) = write_custody_marker(&self.directory, &name, &record, &self.boot) {
            self.fail(text!(
                &case.id,
                " was not killed: its kill marker could not be written under ",
                &self.directory,
                ": ",
                &error.sentence()
            ));
            let withheld = "kill withheld: its marker could not be written";
            entry.insert("stop", Value::String(Text::from(withheld)));
            return Ok(Sent::Withheld("its marker could not be written".to_owned()));
        }
        if let Some(signal) = self.interrupt.recorded() {
            unmark_sentinel(&self.directory, &name);
            entry.insert("stop", Value::String(text!("lane signal ", signal)));
            return Ok(Sent::Withheld(format!("lane signal {signal}")));
        }
        // An unreaped leader keeps its group ID valid, so `killpg` succeeds after every member has
        // ended. The liveness check reserves SIGKILL and the `killed` event for groups with a live
        // member at the check.
        let ended = status(pid)?;
        if ended.is_some() && !alive(self)? {
            unmark_sentinel(&self.directory, &name);
            return Ok(Sent::Status(ended));
        }
        send(&leader, libc::SIGKILL).map_err(Error::Custody)?;
        // The kill marker holds the host from here on, and nothing in the lane removes it
        // behind a sent kill: the end of the ending step passes the fence's hold on to it.
        supervised.show(Shown::Killed);
        let delivered = Delivered::new();
        let mut signals = Record::new(&delivered);
        let mut fields = Object::new();
        fields.insert("case", Value::String(case.id.clone()));
        // A leader that had ended at that read did not end by this kill: what the lane stores
        // of the kill holds the leader's status then.
        let ended = ended.map(|status| super::case::integer(i64::from(status)));
        if let Some(ended) = &ended {
            fields.insert("ended", ended.clone());
        }
        let appended = self
            .observer
            .append(&mut self.clocks, &mut signals, "killed", fields);
        match recorded(appended) {
            Ok(Some(event)) => entry.insert("killed", Value::Object(event)),
            Ok(None) => {
                // No observer log: a null, or the status of a leader that this kill did not end.
                let stored = ended.map(|ended| {
                    let mut stored = Object::new();
                    stored.insert("ended", ended);
                    Value::Object(stored)
                });
                entry.insert("killed", stored.unwrap_or(Value::Null));
            }
            Err(error) if failure(&error) => {
                let shown = error.to_string();
                let mut unrecorded = Object::new();
                unrecorded.insert("unrecorded", Value::String(Text::from(shown.as_str())));
                if let Some(ended) = ended {
                    unrecorded.insert("ended", ended);
                }
                entry.insert("killed", Value::Object(unrecorded));
                self.fail(text!(&case.id, " could not record its kill: ", shown));
            }
            Err(error) => return Err(Error::Observer(error)),
        }
        let begun = self.clocks.monotonic_ns().map_err(Error::Clock)?;
        loop {
            if status(pid)?.is_some() && !alive(self)? {
                break;
            }
            let now = self.clocks.monotonic_ns().map_err(Error::Clock)?;
            if std::time::Duration::from_nanos(now.saturating_sub(begun)).as_secs_f64()
                >= case.grace
            {
                break;
            }
            self.clocks
                .sleep(&mut signals, POLL)
                .map_err(Error::Sleep)?;
        }
        let mut relayed = std::mem::take(&mut self.relayed);
        let relay = self.relay(case, entry, &mut relayed);
        self.relayed = relayed;
        match relay {
            Err(Error::Observer(error)) if failure(&error) => {}
            other => other?,
        }
        let ended = status(pid)?;
        if ended.is_some() && !alive(self)? {
            return Ok(Sent::Status(ended));
        }
        let behind = text!(
            &case.grace_shown,
            " s after the SIGKILL of the role's kill point"
        );
        let members = self.members(pid)?;
        let left = if members.is_empty() {
            text!(
                "process group ",
                pid.to_string(),
                " not reaped ",
                behind,
                ": no member holds memory, and each awaits its parent's wait"
            )
        } else {
            text!(
                "members ",
                repr(&Value::Array(members)),
                " of process group ",
                pid.to_string(),
                " alive ",
                behind,
                ": the kill has not completed"
            )
        };
        self.leave_killed(entry, pid, &left)?;
        Ok(Sent::Left(ended))
    }

    pub(super) fn members(&self, pgid: u32) -> Result<Vec<Value>, Error> {
        members_of(&self.proc, pgid)
    }

    /// `leave_killed` records custody of a group that took SIGKILL and still stands: the entry's
    /// `custody` starts with `unknown: ` followed by `left` and takes the entry's `device_stop` as
    /// [`with_device_stop`](crate::hardware_host::with_device_stop) gives it, ahead of the clause
    /// that a failed marker write adds; the lane rewrites the group's custody marker, and the group
    /// joins the lane's held groups for an operator.
    pub(super) fn leave_killed(
        &mut self,
        entry: &mut Object,
        pgid: u32,
        left: &Text,
    ) -> Result<(), Error> {
        let custody = text!("unknown: ", left, "; the group is left for an operator");
        let custody = crate::hardware_host::with_device_stop(custody, entry);
        entry.insert("custody", Value::String(custody));
        let _ = self
            .custody
            .mark_custody(pgid, entry, None)
            .map_err(Error::Custody)?;
        let Some(Value::String(custody)) = entry.get("custody") else {
            return Err(Error::Entry);
        };
        self.held.push((pgid, custody.clone()));
        Ok(())
    }
}

enum Sent {
    /// `Status` carries the leader's status once the process group has ended.
    Status(Option<i32>),
    /// The group still stands behind its SIGKILL and is in the lane's custody.
    Left(Option<i32>),
    /// The lane withheld the kill at the kill point, for the reason in words: the kill
    /// marker that could not be written, or a lane signal.
    Withheld(String),
}

pub(super) fn members_of(proc: &std::path::Path, pgid: u32) -> Result<Vec<Value>, Error> {
    let census = group_census(proc, &Integer::from(u64::from(pgid))).map_err(Error::Processes)?;
    let mut members: Vec<Integer> = census.into_iter().map(|(pid, _)| pid).collect();
    members.sort();
    Ok(members.into_iter().map(Value::Integer).collect())
}

#[cfg(test)]
#[path = "kill_tests.rs"]
pub(super) mod tests;
