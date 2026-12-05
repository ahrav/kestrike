//! [`Lane::finish`] ends a case that [`Lane::supervise`] returned: [`Lane::close`] for a case the
//! supervision stopped, [`Lane::kill`] at the role's kill point and [`Lane::contain_or_hold`] for a
//! member left beside an exited leader, then [`Lane::end`]. Each signal goes through
//! [`send`] to the group of the case's child, which stays unreaped until the ending step, so its
//! PID names its group at each send.
//!
//! [`Lane::close`] sends SIGTERM where the case declares `closes_on_sigterm` and its entry holds
//! `ready`. [`Lane::contain_or_hold`] sends SIGSTOP, proves the stop with
//! [`stopped`](crate::hardware_host::stopped), asks the controller to contain the stopped group,
//! and sends SIGKILL only after an acknowledgement; otherwise, it calls [`Lane::hold`].
//!
//! The lane is the sole waiter of the case's leader. Each step reads the leader's state through
//! `held` first and returns `ECHILD` for a leader that another waiter reaped. Each send requires a
//! [`Leader`], which admits only an unreaped child of this process and returns its refusal for a
//! leader reaped behind that read.

use std::io;
use std::panic::AssertUnwindSafe;
use std::process::Child;
use std::time::{Duration, Instant};

use super::controller::{Asked, Controller, ask};
use super::held::Held;
use super::lane::{Case, Error, Lane};
use super::supervise::{Ended, Supervised};
use crate::hardware_host::{Clocks, GroupSignal, Leader, POLL, send, stopped};
use crate::hardware_lane::STOP_SECONDS;
use crate::host_stop::{Delivered, Record};
use crate::json::{Integer, Object, Value};
use crate::python::{self, repr_float};
use crate::text::{Text, text};

/// The bound on the wait for the group's end behind the SIGKILL of an acknowledged containment.
const KILLED: Duration = Duration::from_secs(10);

/// A case's close declaration from its manifest object, and the lane's controller.
#[derive(Clone, Debug)]
pub struct Closing {
    pub(super) grace: Duration,
    closes_on_sigterm: bool,
    restoration: Value,
    pub(super) controller: Option<Controller>,
}

impl Closing {
    /// `new` reads `grace`, `closes_on_sigterm` and `restoration` from the case's manifest object.
    ///
    /// # Errors
    ///
    /// `new` returns a `REJECTED` refusal unless `grace` is a finite number above 0 that a
    /// [`Duration`] holds and the monotonic clock can add to its present reading,
    /// `closes_on_sigterm` is a boolean, and `restoration` is present.
    pub fn new(case: &Object, controller: Option<Controller>) -> Result<Self, Error> {
        let id = case.get("id").map_or_else(Text::new, python::str_of);
        let grace = match case.get("grace") {
            Some(Value::Integer(integer)) => integer.to_string().parse().ok(),
            Some(Value::Float(float)) => Some(*float),
            _ => None,
        }
        .filter(|grace: &f64| *grace > 0.0)
        .and_then(|grace| Duration::try_from_secs_f64(grace).ok())
        .filter(|grace| Instant::now().checked_add(*grace).is_some())
        .ok_or_else(|| Error::refused(text!(&id, "'s grace is no count of seconds above 0")))?;
        let Some(Value::Bool(closes_on_sigterm)) = case.get("closes_on_sigterm") else {
            return Err(Error::refused(text!(
                &id,
                "'s closes_on_sigterm is no boolean"
            )));
        };
        let restoration = case
            .get("restoration")
            .cloned()
            .ok_or_else(|| Error::refused(text!(&id, " names no restoration")))?;
        Ok(Self {
            grace,
            closes_on_sigterm: *closes_on_sigterm,
            restoration,
            controller,
        })
    }
}

impl<C: Clocks> Lane<'_, C> {
    /// `finish` runs the step that `supervised`'s end calls for, then [`Lane::end`]: [`Lane::close`]
    /// for [`Ended::Stopped`], [`Lane::kill`] for [`Ended::Kill`], [`Lane::contain_or_hold`] for
    /// [`Ended::Exited`] with `descendants`. It returns the leader's status for an exited case and
    /// the status of [`Lane::kill`], and `None` for a closed case and for a supervision that ended
    /// by an error, which [`Supervised::ended`] keeps.
    ///
    /// # Errors
    ///
    /// `finish` calls [`Lane::end`] even if the selected step fails. It returns the first error. It
    /// returns a `REJECTED` refusal, before any signal, for a case of another lane, a case whose
    /// ending step ran, or a case whose PID is not the lane's running case.
    ///
    /// # Panics
    ///
    /// If the selected step panics, `finish` catches the panic, calls [`Lane::end`], and resumes
    /// unwinding; `finish` catches any panic from that [`Lane::end`] call and passes its payload to
    /// `disposed`. If [`Lane::end`] panics behind a step that returned, `supervised.stepped` keeps
    /// the step's result. On retry, `finish` calls [`Lane::end`] alone. The saved step error takes
    /// precedence over an `end` error; if both succeed, `finish` returns the saved status.
    pub fn finish(
        &mut self,
        case: &Case,
        closing: &Closing,
        supervised: &mut Supervised,
        entry: &mut Object,
    ) -> Result<Option<i32>, Error> {
        if !supervised.open_in(self.id) || self.running != Some(supervised.pid()) {
            let pid = supervised.pid().to_string();
            let open = " names no open case of this lane";
            return Err(Error::refused(text!("process group ", pid, open)));
        }
        if supervised.stepped.is_none() {
            supervised.stepped = Some(Ok(None));
            let rows = self.held.len();
            let stepped = std::panic::catch_unwind(AssertUnwindSafe(|| {
                self.step(case, closing, supervised, entry)
            }));
            if self.held.len() > rows {
                supervised.in_custody = true;
            }
            match stepped {
                Ok(result) => supervised.stepped = Some(result),
                Err(payload) => {
                    let ended = AssertUnwindSafe(|| self.end(supervised, entry));
                    if let Err(second) = std::panic::catch_unwind(ended) {
                        disposed(second);
                    }
                    std::panic::resume_unwind(payload)
                }
            }
        }
        let ended = self.end(supervised, entry);
        let result = supervised.stepped.replace(Ok(None)).unwrap_or(Ok(None));
        result.and_then(|status| ended.map(|()| status))
    }

    fn step(
        &mut self,
        case: &Case,
        closing: &Closing,
        supervised: &mut Supervised,
        entry: &mut Object,
    ) -> Result<Option<i32>, Error> {
        match supervised.ended().ok().cloned() {
            Some(Ended::Exited {
                status,
                descendants,
            }) => {
                let contained = if descendants {
                    self.contain_or_hold(case, closing, &supervised.child, entry)
                } else {
                    Ok(())
                };
                contained.map(|()| Some(status))
            }
            Some(Ended::Stopped(_)) => self
                .close(case, closing, &supervised.child, entry)
                .map(|()| None),
            Some(Ended::Kill) => {
                let child = &supervised.child;
                self.kill(case, closing, child, &mut supervised.relayed, entry)
            }
            None => Ok(None),
        }
    }

    /// Where `closing` declares `closes_on_sigterm` and `entry` holds `ready`, `close` records
    /// `close_requested`, the monotonic clock in seconds, sends SIGTERM and waits up to the grace
    /// for the leader to leave the running state, preserving its wait status; `grace` records
    /// `exited within grace` or `alive after grace`. A leader that exited with status 0 then goes
    /// to [`Lane::survivors`]; `close` returns if the group is empty. If either SIGTERM
    /// prerequisite is missing, `grace` names the missing prerequisite. A missing prerequisite, a
    /// running leader, a nonzero exit status, or surviving members cause `close` to call
    /// [`Lane::contain_or_hold`].
    ///
    /// # Errors
    ///
    /// A clock reading, a sleep, the admission of the leader, a signal, a read of the leader's state or
    /// the containment fails, the grace passes the range of the lane's clock, or `held` reads the
    /// leader as gone (`ECHILD`).
    pub(super) fn close(
        &mut self,
        case: &Case,
        closing: &Closing,
        child: &Child,
        entry: &mut Object,
    ) -> Result<(), Error> {
        if closing.closes_on_sigterm && entry.get("ready").is_some() {
            self.status(child)?;
            let now = self.clocks.monotonic_ns().map_err(Error::Clock)?;
            let requested = Duration::from_nanos(now).as_secs_f64();
            entry.insert("close_requested", Value::Float(requested));
            let leader = Leader::new(child).map_err(Error::Custody)?;
            send(&leader, GroupSignal::Terminate).map_err(Error::Custody)?;
            let start = self.clocks.monotonic_ns().map_err(Error::Clock)?;
            let cutoff = cutoff(start, closing.grace)?;
            let delivered = Delivered::new();
            let mut record = Record::new(&delivered);
            let mut now = start;
            let running = loop {
                if self.status(child)? != Held::Running {
                    break now > cutoff;
                }
                if now >= cutoff {
                    break true;
                }
                let pause = POLL.min(Duration::from_nanos(cutoff - now));
                self.clocks
                    .sleep(&mut record, pause)
                    .map_err(Error::Sleep)?;
                now = self.clocks.monotonic_ns().map_err(Error::Clock)?;
            };
            let grace = if running {
                "alive after grace"
            } else {
                "exited within grace"
            };
            entry.insert("grace", Value::String(Text::from(grace)));
            if !running && self.status(child)? == Held::Ended(0) && !self.survivors(child, entry)? {
                return Ok(());
            }
        } else {
            let grace = if closing.closes_on_sigterm {
                "not requested: the case had not reported the readiness its close handler prints"
            } else {
                "not requested: the case does not close on SIGTERM"
            };
            entry.insert("grace", Value::String(Text::from(grace)));
        }
        self.contain_or_hold(case, closing, child, entry)
    }

    /// `contain_or_hold` sends SIGSTOP and proves the stop for up to [`STOP_SECONDS`]. Where a member
    /// still runs, `stopped` lists the running members, `containment.requested` is null, and
    /// `contain_or_hold` calls [`Lane::hold`]. Where every member stopped, `containment` holds
    /// [`Lane::containment`]'s record. On acknowledgement, `contain_or_hold` sends SIGKILL to the group
    /// and waits up to [`KILLED`] on the lane's clock for the leader's end and an empty group, and the
    /// ending step reaps or holds what is left; an unacknowledged containment goes to [`Lane::hold`].
    ///
    /// # Errors
    ///
    /// The admission of the leader, a signal, the stop proof, the containment, the hold, a clock
    /// reading, a sleep or a read of the group fails, or another waiter reaped the leader (`ECHILD`).
    pub(super) fn contain_or_hold(
        &mut self,
        case: &Case,
        closing: &Closing,
        child: &Child,
        entry: &mut Object,
    ) -> Result<(), Error> {
        let pid = child.id();
        self.status(child)?;
        let leader = Leader::new(child).map_err(Error::Custody)?;
        send(&leader, GroupSignal::Stop).map_err(Error::Custody)?;
        let limit = Duration::from_secs_f64(STOP_SECONDS);
        let running = stopped(pid, limit, &self.proc, &mut self.clocks).map_err(Error::Custody)?;
        let acknowledged = if running.is_empty() {
            let every = Text::from("every member stopped before the controller was asked");
            entry.insert("stopped", Value::String(every));
            let (containment, acknowledged) = self.containment(case, closing, pid)?;
            entry.insert("containment", Value::Object(containment));
            acknowledged
        } else {
            let members = python::repr(&Value::Array(
                running.into_iter().map(Value::Integer).collect(),
            ));
            let seconds = repr_float(STOP_SECONDS);
            let line = text!(
                "members ",
                members,
                " still running ",
                seconds,
                " s after SIGSTOP"
            );
            entry.insert("stopped", Value::String(line));
            let mut containment = Object::new();
            containment.insert("requested", Value::Null);
            containment.insert("acknowledged", Value::Bool(false));
            let unasked = Text::from("not asked: the group had not stopped");
            containment.insert("answer", Value::String(unasked));
            entry.insert("containment", Value::Object(containment));
            false
        };
        if !acknowledged {
            return self.hold(child, entry);
        }
        self.status(child)?;
        let leader = Leader::new(child).map_err(Error::Custody)?;
        send(&leader, GroupSignal::Kill).map_err(Error::Custody)?;
        let start = self.clocks.monotonic_ns().map_err(Error::Clock)?;
        let deadline = u128::from(start).saturating_add(KILLED.as_nanos());
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        loop {
            let ended = !self.lives(child, &leader)?;
            let now = self.clocks.monotonic_ns().map_err(Error::Clock)?;
            if ended || u128::from(now) >= deadline {
                return Ok(());
            }
            self.clocks.sleep(&mut record, POLL).map_err(Error::Sleep)?;
        }
    }

    /// `containment` builds the request `episode`, `profile`, `role`, `case`, `pid` and `restoration`, in
    /// that order, and returns `requested`, `acknowledged` and `answer`: `no controller` where the lane
    /// has none, the reason [`ask`] gave no answer, or `exit <code>: <output, stripped>`, acknowledged
    /// for code 0 and the output `contained <id>` alone.
    ///
    /// # Errors
    ///
    /// [`ask`] fails.
    fn containment(
        &mut self,
        case: &Case,
        closing: &Closing,
        pid: u32,
    ) -> Result<(Object, bool), Error> {
        let mut request = Object::new();
        let episode = Text::from_os(&self.role.episode);
        request.insert("episode", Value::String(episode));
        request.insert("profile", Value::String(self.role.profile.clone()));
        request.insert("role", Value::String(self.role.name.clone()));
        request.insert("case", Value::String(case.id.clone()));
        request.insert("pid", Value::Integer(Integer::from(u64::from(pid))));
        request.insert("restoration", closing.restoration.clone());
        let request = Value::Object(request);
        let mut containment = Object::new();
        containment.insert("requested", request.clone());
        let mut acknowledged = false;
        let answer = match &closing.controller {
            None => Text::from("no controller"),
            Some(controller) => match ask(controller, "contain", &request, &mut self.clocks)? {
                Asked::Unanswered(reason) => reason,
                Asked::Answer { code, output } => {
                    let answer = output.strip();
                    acknowledged = code == 0 && answer == text!("contained ", &case.id);
                    text!("exit ", code.to_string(), ": ", &answer)
                }
            },
        };
        containment.insert("acknowledged", Value::Bool(acknowledged));
        containment.insert("answer", Value::String(answer));
        Ok((containment, acknowledged))
    }
}

/// `disposed` drops a `&str` or `String` payload and forgets every other payload, whose drop can
/// panic.
fn disposed(payload: Box<dyn std::any::Any + Send>) {
    if !payload.is::<&str>() && !payload.is::<String>() {
        std::mem::forget(payload);
    }
}

fn cutoff(now: u64, grace: Duration) -> Result<u64, Error> {
    u64::try_from(grace.as_nanos())
        .ok()
        .and_then(|grace| now.checked_add(grace))
        .ok_or_else(|| {
            let reason = "the close's grace passes the range of the lane's clock";
            Error::Process(io::Error::new(io::ErrorKind::InvalidInput, reason))
        })
}

#[cfg(test)]
#[path = "close_tests.rs"]
pub(super) mod tests;
