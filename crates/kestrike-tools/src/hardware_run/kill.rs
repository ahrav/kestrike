//! At the role's kill point, [`Lane::kill`] writes the host's kill marker `killed-<episode>.json`
//! before it sends SIGKILL, and [`kill_verdict`] judges the case of a role that declares that point.

use std::io;
use std::path::PathBuf;
use std::process::Child;

use super::close::Closing;
use super::held::{Held, held};
use super::lane::{Case, Error, Lane, failure};
use crate::hardware_host::{
    Clocks, GroupSignal, Leader, POLL, group_alive, send, write_custody_marker,
};
use crate::host_stop::{Delivered, Record};
use crate::json::{Object, Value};
use crate::python;
use crate::text::{Text, text};

impl<C: Clocks> Lane<'_, C> {
    /// `kill` returns `Some(status)` at once when the leader has exited and the group is empty.
    /// Otherwise, `kill` writes `killed-<episode>.json`. If the marker write fails, the failure
    /// becomes the role's first failure, `stop` reads `kill withheld: its marker could not be
    /// written`, and `kill` calls [`Lane::close`]. After writing the marker, `kill` sends SIGKILL and
    /// appends a `killed` event; `entry["killed"]` holds the event, or `null` with no log. On an
    /// observer failure, `kill` stores `{"unrecorded": <error>}` in `entry["killed"]`, records a
    /// first failure, and continues. `kill` measures the case's grace from a single clock reading
    /// after the append and polls every [`POLL`] while the leader runs or another member lives. It
    /// then relays the streams once from the supervision's offsets, ignoring observer failures, and
    /// holds the group if any member remains alive. It returns the leader's status after the relay
    /// and any hold, or `None` if the leader is still running.
    ///
    /// # Errors
    ///
    /// `kill` propagates errors from leader admission, leader and group status checks, signaling,
    /// clock reads, sleep, close, and hold. It also propagates append and relay errors outside the
    /// observer-failure category. `kill` returns `ECHILD` if another waiter has reaped the leader.
    pub(super) fn kill(
        &mut self,
        case: &Case,
        closing: &Closing,
        child: &Child,
        relayed: &mut [(PathBuf, u64)],
        entry: &mut Object,
    ) -> Result<Option<i32>, Error> {
        let state = self.status(child)?;
        let leader = Leader::new(child).map_err(Error::Custody)?;
        if let Held::Ended(status) = state
            && !group_alive(&leader, &self.proc).map_err(Error::Processes)?
        {
            return Ok(Some(status));
        }
        if let Err(error) = self.mark_kill(case) {
            self.fail(text!(
                &case.id,
                " was not killed: its kill marker could not be written under ",
                &self.directory,
                ": ",
                &error
            ));
            let withheld = Text::from("kill withheld: its marker could not be written");
            entry.insert("stop", Value::String(withheld));
            return self.close(case, closing, child, entry).map(|()| None);
        }
        send(&leader, GroupSignal::Kill).map_err(Error::Custody)?;
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let mut fields = Object::new();
        fields.insert("case", Value::String(case.id.clone()));
        match self
            .observer
            .append(&mut self.clocks, &mut record, "killed", fields)
        {
            Ok(event) => entry.insert("killed", event.map_or(Value::Null, Value::Object)),
            Err(error) if failure(&error) => {
                let error = Text::from(error.to_string());
                let mut unrecorded = Object::new();
                unrecorded.insert("unrecorded", Value::String(error.clone()));
                entry.insert("killed", Value::Object(unrecorded));
                self.fail(text!(&case.id, " could not record its kill: ", &error));
            }
            Err(error) => return Err(Error::Observer(error)),
        }
        let start = self.clocks.monotonic_ns().map_err(Error::Clock)?;
        let deadline = u128::from(start).saturating_add(closing.grace.as_nanos());
        while self.lives(child, &leader)? {
            let now = self.clocks.monotonic_ns().map_err(Error::Clock)?;
            if u128::from(now) >= deadline {
                break;
            }
            self.clocks.sleep(&mut record, POLL).map_err(Error::Sleep)?;
        }
        match self.relay(case, entry, relayed) {
            Err(Error::Observer(error)) if failure(&error) => {}
            relayed => relayed?,
        }
        if self.lives(child, &leader)? {
            self.hold(child, entry)?;
        }
        Ok(match self.status(child)? {
            Held::Ended(status) => Some(status),
            Held::Running | Held::Gone => None,
        })
    }

    pub(super) fn status(&self, child: &Child) -> Result<Held, Error> {
        match held(child.id()).map_err(Error::Process)? {
            Held::Gone => Err(Error::Process(io::Error::from_raw_os_error(libc::ECHILD))),
            state => Ok(state),
        }
    }

    fn lives(&self, child: &Child, leader: &Leader<'_>) -> Result<bool, Error> {
        Ok(self.status(child)? == Held::Running
            || group_alive(leader, &self.proc).map_err(Error::Processes)?)
    }

    /// `mark_kill` writes `killed-<episode>.json` with `pgid` null, `episode`, `profile`, `role`,
    /// `case` and the custody `the killed owner's host awaits the deployment owner's containment`,
    /// and returns the write's sentence where it fails.
    fn mark_kill(&self, case: &Case) -> Result<(), Text> {
        let episode = Text::from_os(&self.role.episode);
        let Some(name) = episode.to_str().map(|episode| format!("killed-{episode}")) else {
            return Err(text!("the episode ", episode.repr(), " is no UTF-8 text"));
        };
        let custody = "the killed owner's host awaits the deployment owner's containment";
        let mut record = Object::new();
        record.insert("pgid", Value::Null);
        record.insert("episode", Value::String(episode));
        record.insert("profile", Value::String(self.role.profile.clone()));
        record.insert("role", Value::String(self.role.name.clone()));
        record.insert("case", Value::String(case.id.clone()));
        record.insert("custody", Value::String(Text::from(custody)));
        write_custody_marker(&self.directory, &name, &record, &self.boot)
            .map_err(|error| error.sentence())
    }
}

/// `kill_verdict` judges the case of a role with a kill point from its `entry`, its exit `status`
/// and its `missing` witnesses, in this order: an entry with `custody`; no `killed`, or a status
/// other than -9; a missing witness. It returns the first failure's sentence, or `None` where the
/// kill earns the case its credit.
pub fn kill_verdict(
    case: &Case,
    entry: &Object,
    status: Option<i32>,
    missing: &[Text],
) -> Option<Text> {
    if entry.get("custody").is_some() {
        return Some(text!(
            &case.id,
            "'s process group outlived its scheduled SIGKILL"
        ));
    }
    if entry.get("killed").is_none() || status != Some(-libc::SIGKILL) {
        let exit = status.map_or_else(|| "None".to_owned(), |status| status.to_string());
        return Some(text!(
            &case.id,
            " was not killed at its declared point; exit ",
            exit
        ));
    }
    if !missing.is_empty() {
        let missing = missing.iter().cloned().map(Value::String).collect();
        let missing = python::repr(&Value::Array(missing));
        return Some(text!(&case.id, " lacks witnesses ", missing));
    }
    None
}

#[cfg(test)]
#[path = "kill_tests.rs"]
mod tests;
