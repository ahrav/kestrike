//! After the operator starts the target again, `restore` checks the marks a run left, polls the
//! target until a read shows it running again, and writes `restoration.json` once.
//!
//! `restore` names the evidence by the pathname `DIR/injection`. Once it holds the lock it refuses
//! a name whose lookup finds another entry than the directory it locked; from there no command of
//! the controller removes that directory, and `restore` trusts the operator to keep it under that
//! name until `restore` returns.

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::checks::{check_roles, other_package, read_halt, refused};
use super::context::{Stream, beside, seconds};
use super::controller::{Controller, window};
use super::fault::Halt;
use super::run::TOOL;
use crate::gameday::{
    Decimal, Evidence, exact, must_be_sealed, package_of, parsed, read_evidence, shown,
};
use crate::host_stop::{
    Files, Number, Request, SKEW_SECONDS, Seam, check_reviewed, check_reviewed_loaded,
    check_stopped, check_stopped_loaded, instance_id, launch_time, read_bytes, read_json,
};
use crate::json::{Integer, Object, Value};
use crate::python::{hexdigest, repr, repr_float};
use crate::text::{Text, text};

const WRITTEN_ONCE: &str = "injection/restoration.json exists: the restoration is written once";

/// The times a ready read is dated against: restore's start, a wall reading; the latest time among
/// the stop, the stopped report and the abort; and the stopped report's time where one stands.
#[derive(Clone, Copy)]
struct Times {
    start: f64,
    floor: Number,
    stopped_at: Option<Number>,
    /// `open_stop` holds the abort's time while the stop request's outcome is unresolved:
    /// `stopped_at` is `None` and the abort detail indicates that the request left or may have
    /// left. The abort path dates its mark after the stop call returns, so a launch that follows
    /// that time by more than [`SKEW_SECONDS`] follows the request.
    open_stop: Option<Number>,
    /// `later_abort` holds the abort's time where a stopped report stands and the abort is later
    /// than it. A launch dated up to [`SKEW_SECONDS`] after the abort can lie before it, and the
    /// judge refuses a restoration dated before an abort, so a restoration for such a launch could
    /// lie behind the start.
    later_abort: Option<Number>,
}

impl<S: Seam, F: Files> Controller<'_, '_, S, F> {
    /// A return of 0 means `restore` wrote `restoration.json`. It returns 1 and writes no mark after
    /// a signal in the caller check or the poll, or a poll that reaches its bound. It returns 1
    /// after a write that fails: a failure through the link leaves the name as it found it, so an
    /// entry found at the link keeps its bytes and a later `restore` refuses it; a link whose
    /// outcome is unknown may leave the mark in place; a sync that fails
    /// after the link leaves the mark removed with the removal synced, removed with the removal
    /// unsynced, so the mark may stand again after a crash, or standing whole with its durability
    /// unknown, as the line on stderr says. Where `injection/collected.json` stands, `restore`
    /// first reads the evidence as the judge does, and returns 1 after writing a restoration for
    /// which [`must_be_sealed`] holds, since the judge's seal check refuses it unsealed; the
    /// restoration mark remains in place. A sealed `restore` uses the copies of `stopped.json` and
    /// `abort.json` from the same evidence load.
    ///
    /// A panic in the armed span or the mark's write unwinds out of `restore` and can leave the
    /// record armed or held and the poll's deadline set; [`entry`](super::entry) disarms the record
    /// and ends its hold.
    ///
    /// # Errors
    ///
    /// `restore` returns the first refusal in check order, and [`Halt::Fault`] for a failed close
    /// of a file its sealed branch reads or a failed write the mark does not word.
    pub fn restore(&mut self, evidence: &OsStr, reviewed: Option<&Path>) -> Result<u8, Halt> {
        if evidence.is_empty() {
            return Err(refused("no evidence directory is named"));
        }
        let start = self.wall();
        let (root, injection) = self.evidence_dirs(evidence, "no stop to restore from")?;
        let limit = self.cx.file_limit;
        let what = Text::from("injection/stop.json");
        let stop_read = read_bytes(&beside(&injection, "stop.json"), &what, limit)?;
        let stop = Request::checked(&parsed(&stop_read, &what)?, &what)?;
        if self.stands_in(&injection, "restoration.json")? {
            return Err(refused(WRITTEN_ONCE));
        }
        let instance = self.stopped_instance(&stop)?;
        let approval = self.operator.approval();
        let held = self.locked(&injection)?;
        self.at_its_name(&held, &injection)?;
        // Another `restore` may have written the mark and released the lock after the first lookup.
        if self.stands_in(&injection, "restoration.json")? {
            return Err(refused(WRITTEN_ONCE));
        }
        let shown = self.stands_in(&injection, "stopped.json")?;
        let aborted = self.stands_in(&injection, "abort.json")?;
        if !(aborted || shown) {
            return Err(self.outcome_unknown());
        }
        let what = Text::from("injection/roles.json");
        let roles = read_json(&beside(&injection, "roles.json"), &what, limit)?;
        check_roles(&roles, approval.package_sha256())?;
        let sealed = if self.stands_in(&injection, "collected.json")? {
            Some(self.sealed(&root)?)
        } else {
            None
        };
        let now = Number::from(start);
        let steps = self.gd2.steps();
        let (stopped_at, review) = match &sealed {
            Some(loaded) => {
                if loaded.mark("injection/stop.json") != Some(stop_read.as_slice()) {
                    return Err(refused(
                        "the sealed evidence holds other bytes for injection/stop.json than \
                         restore read before it took the lock, or holds none, so the request \
                         restore checked is not the sealed one; run restore again",
                    ));
                }
                if loaded.mark("injection/restoration.json").is_some() {
                    return Err(refused(WRITTEN_ONCE));
                }
                let stopped = loaded.mark("injection/stopped.json");
                let abort = loaded.mark("injection/abort.json");
                if stopped.is_none() && abort.is_none() {
                    return Err(self.outcome_unknown());
                }
                let stopped_at = stopped
                    .map(|stopped| check_stopped_loaded(stopped, &stop, now, "restore"))
                    .transpose()?;
                let review = abort
                    .map(|abort| {
                        check_reviewed_loaded(reviewed, abort, &root, steps, now, &stop, limit)
                    })
                    .transpose()?;
                (stopped_at, review)
            }
            None => {
                let stopped_at = shown
                    .then(|| {
                        let path = beside(&injection, "stopped.json");
                        check_stopped(&path, &stop, now, "restore", limit)
                    })
                    .transpose()?;
                let review = aborted
                    .then(|| {
                        let path = beside(&injection, "abort.json");
                        check_reviewed(reviewed, &path, &root, steps, now, &stop, limit)
                    })
                    .transpose()?;
                (stopped_at, review)
            }
        };
        let (reviewed_sha256, aborted_at, open) = if let Some((digest, at, departure)) = review {
            let line = Text::from(format!("{TOOL}reviewed record sha256 {digest}"));
            self.cx.say(Stream::Out, &line);
            (
                Value::String(Text::from(digest)),
                Some(at),
                departure.left().then_some(at),
            )
        } else {
            if reviewed.is_some() {
                return Err(refused(
                    "--reviewed names a review of an abort, and no abort stands",
                ));
            }
            (Value::Null, None, None)
        };
        // For ties at the latest time, `floor` keeps the first value in this order: the stop's
        // time, the stopped report's, the abort's.
        let mut floor = stop.time();
        for at in [stopped_at, aborted_at].into_iter().flatten() {
            if at > floor {
                floor = at;
            }
        }
        let times = Times {
            start,
            floor,
            stopped_at,
            open_stop: open.filter(|_| stopped_at.is_none()),
            later_abort: aborted_at.filter(|at| stopped_at.is_some_and(|stopped| *at > stopped)),
        };
        let unsent = aborted_at.filter(|_| stopped_at.is_none() && open.is_none());
        self.injection = Some(injection);
        let mut seen = Text::from("no status read was made");
        let polled = self.armed(|c| c.poll(&instance, times, &mut seen));
        self.deadline = None;
        let ready = match polled {
            Ok(ready) => ready,
            Err(Halt::Aborted(bound)) => {
                seen.push_str("; ");
                seen.push_text(bound.detail());
                None
            }
            Err(Halt::Interrupted(raised)) => {
                let mut line = Text::from(format!(
                    "{TOOL}signal {raised}: the restoration is unwritten: "
                ));
                line.push_text(&seen);
                self.cx.say(Stream::Out, &line);
                return Ok(1);
            }
            Err(other) => return Err(other),
        };
        let Some(ready) = ready else {
            let mut line = Text::from(format!(
                "{TOOL}the restoration was not shown within {} s, so it is unrecorded and the \
                 evidence is not to be judged as it stands: ",
                self.operator.deadline_seconds()
            ));
            line.push_text(&seen);
            if let Some(aborted) = times.open_stop {
                line.push_str(&format!(
                    "; a stop request left or may have left by the opening of \
                     injection/abort.json's detail and no stopped.json stands, so until a read \
                     shows a launch more than {SKEW_SECONDS} s after the abort at {aborted}, \
                     which the run dated behind that request, the stop's outcome is open: if \
                     AWS dates the instance's last launch (LaunchTime) more than {SKEW_SECONDS} \
                     s after that abort, run restore again; otherwise see the instance stop and \
                     start it, or stop and start it by hand, starting it more than {} s after \
                     that abort on this host's clock, then run restore again",
                    2 * SKEW_SECONDS + 1
                ));
            }
            self.cx.say(Stream::Out, &line);
            return Ok(1);
        };
        let code = self.write_restoration(&instance, ready, reviewed_sha256)?;
        if code != 0 {
            return Ok(code);
        }
        if let Some(loaded) = &sealed
            && must_be_sealed(loaded.package(), &ready.value())
        {
            let end = window(loaded.package(), "run").1;
            let line = format!(
                "{TOOL}the restoration dates {ready}, less than the clock error after the run \
                 window's end {end}, and the seal does not name it, so the judge refuses this \
                 evidence while the mark stands"
            );
            self.cx.say(Stream::Out, &Text::from(line));
            return Ok(1);
        }
        let mut line = Text::from(TOOL);
        line.push_text(&instance);
        // Behind an unsent request a time past the abort's comes from the record's launch alone.
        if let Some(aborted) = unsent.filter(|aborted| ready <= *aborted) {
            line.push_str(&format!(
                " runs with both status checks ok; no stop request was sent and its record dates \
                 its last launch not more than {SKEW_SECONDS} s after the abort at {aborted}, so \
                 the restoration holds the abort's time and dates no start; a new run takes a new \
                 export of the snapshot, cut after that abort"
            ));
        } else {
            line.push_str(
                " runs again with both status checks ok; a new run takes a new export of the \
                 snapshot, cut after this start",
            );
        }
        self.cx.say(Stream::Out, &line);
        Ok(0)
    }

    fn stop_request(&self, injection: &Path) -> Result<Request, Halt> {
        let what = Text::from("injection/stop.json");
        let stop = read_json(&beside(injection, "stop.json"), &what, self.cx.file_limit)?;
        Ok(Request::checked(&stop, &what)?)
    }

    /// `stop` must name the approval's target under the operator's identity, and that target must
    /// belong to the operator's declared set.
    fn stopped_instance(&self, stop: &Request) -> Result<Text, Halt> {
        let what = Text::from("injection/stop.json instance");
        let instance = instance_id(&Value::String(stop.instance().clone()), &what)?;
        if !self.operator.instances().contains(&instance) {
            let mut sentence = Text::from("the stop's instance ");
            sentence.push_text(&instance);
            sentence.push_str(" is outside the declared set");
            return Err(Halt::refused(sentence));
        }
        let approval = self.operator.approval();
        if instance != *approval.instance() || stop.identity() != self.operator.identity() {
            return Err(refused(
                "injection/stop.json names another instance or identity than the approval's \
                 target and the operator's",
            ));
        }
        Ok(instance)
    }

    fn outcome_unknown(&self) -> Halt {
        Halt::refused(text!(
            "the run ended with neither stopped.json nor abort.json, so its outcome is \
             unknown and restore records nothing; follow GD-2's restoration steps, as the \
             catalog holds them at this restore: ",
            self.gd2.steps(),
        ))
    }

    fn sealed(&mut self, root: &Path) -> Result<Evidence, Halt> {
        let bounds = self.bounds()?;
        let evidence = read_evidence(root, self.cx.file_limit, &bounds).map_err(read_halt)?;
        if *self.operator.approval().package_sha256() != evidence.package_sha256() {
            return Err(other_package());
        }
        Ok(evidence)
    }

    fn poll(
        &mut self,
        instance: &Text,
        times: Times,
        seen: &mut Text,
    ) -> Result<Option<Number>, Halt> {
        self.cx.record.release()?;
        self.deadline = None;
        self.require_caller()?;
        let deadline = self.monotonic() + seconds(self.operator.deadline_seconds());
        self.deadline = Some(deadline);
        while self.monotonic() < deadline {
            match self.ready_read(instance, times, seen) {
                Ok(Some(ready)) => return Ok(Some(ready)),
                Ok(None) => {}
                Err(Halt::Failed(failed)) => {
                    *seen = Text::from("a read failed: ");
                    seen.push_text(&failed.sentence());
                }
                Err(other) => return Err(other),
            }
            self.pause(deadline)?;
        }
        Ok(None)
    }

    fn ready_read(
        &mut self,
        instance: &Text,
        times: Times,
        seen: &mut Text,
    ) -> Result<Option<Number>, Halt> {
        let states = self.statuses(std::slice::from_ref(instance), None)?;
        let status = states.get(instance).expect("the statuses name the target");
        let at = self.wall();
        *seen = Text::from(format!("the target reads {}", repr(&status.to_value())));
        let ok = |check: Option<&Text>| check.is_some_and(|check| *check == "ok");
        if !(*status.state() == "running" && ok(status.instance()) && ok(status.system())) {
            return Ok(None);
        }
        // A reading that does not compare at or after the start, NaN included, leads to another
        // poll.
        if !matches!(
            at.partial_cmp(&times.start),
            Some(Ordering::Greater | Ordering::Equal)
        ) {
            seen.push_str(&format!(
                " at {}, before restore's start {}",
                repr_float(at),
                repr_float(times.start)
            ));
            return Ok(None);
        }
        match self.dated(instance, at, times)? {
            Ok(ready) => Ok(Some(ready)),
            Err(shown) => {
                *seen = shown;
                Ok(None)
            }
        }
    }

    /// For the ready read at wall reading `at`, `dated` returns `Ok(Err(reason))` when the record
    /// provides insufficient evidence to establish a restoration time. While `times.open_stop` or
    /// `times.later_abort` holds the abort's time, `dated` returns `Ok(Err(reason))` unless `launch`
    /// minus [`SKEW_SECONDS`] compares later than that time: any other launch leaves a post-request
    /// start unproven, or can lie before an abort that no restoration may precede. When the record
    /// establishes a time, `dated` returns `Ok(Ok(time))`, where `time` is the greater of
    /// `times.floor` and the record's `LaunchTime` minus [`SKEW_SECONDS`].
    fn dated(
        &mut self,
        instance: &Text,
        at: f64,
        times: Times,
    ) -> Result<Result<Number, Text>, Halt> {
        let record = self.instance_record(instance, None)?;
        let launch = launch_time(record.launch()).map_err(Halt::Failed)?;
        if *record.state() != "running" {
            let mut shown = Text::from("the target's record reads ");
            shown.push_text(record.state());
            return Ok(Err(shown));
        }
        let skew = Number::from(SKEW_SECONDS);
        if let Some(stopped_at) = times.stopped_at
            && launch.plus(skew) < stopped_at
        {
            let shown = format!(
                "the target's record dates its last launch at {launch}, more than {SKEW_SECONDS} s \
                 before the stopped report at {stopped_at}, so it shows no start after the stop"
            );
            return Ok(Err(Text::from(shown)));
        }
        if let Some(aborted) = times.open_stop.or(times.later_abort)
            && launch.minus(skew).partial_cmp(&aborted) != Some(Ordering::Greater)
        {
            let after = if times.stopped_at.is_none() {
                "stop request"
            } else {
                "abort; a second start by hand hides the first one and does not cure the record, and a \
                 new run takes the place of this one"
            };
            let shown = format!(
                "the target's record dates its last launch at {launch}, not more than \
                 {SKEW_SECONDS} s after the abort at {aborted}, so it shows no start after the \
                 {after}"
            );
            return Ok(Err(Text::from(shown)));
        }
        if launch.minus(skew) > Number::from(at) {
            let shown = format!(
                "the target's record dates its last launch at {launch}, more than {SKEW_SECONDS} s \
                 after the read at {} that shows it running",
                repr_float(at)
            );
            return Ok(Err(Text::from(shown)));
        }
        let earliest = launch.minus(skew);
        Ok(Ok(if earliest > times.floor {
            earliest
        } else {
            times.floor
        }))
    }

    fn write_restoration(
        &mut self,
        instance: &Text,
        ready: Number,
        reviewed: Value,
    ) -> Result<u8, Halt> {
        let mut mark = Object::new();
        mark.insert("instance", Value::String(instance.clone()));
        mark.insert("state", Value::String(Text::from("running")));
        mark.insert("time", ready.value());
        mark.insert("reviewed_sha256", reviewed);
        match self.mark("restoration", &Value::Object(mark)) {
            Ok(()) => Ok(0),
            Err(failed) => {
                self.failed_write("restoration.json", failed)?;
                Ok(1)
            }
        }
    }
}

/// `from` and `to` are the wall-clock times of the first and last qualifying reads; `reads` counts
/// qualifying reads.
struct Watched {
    from: f64,
    to: f64,
    reads: u64,
    launch: Number,
}

impl<S: Seam, F: Files> Controller<'_, '_, S, F> {
    pub fn watch(&mut self, evidence: &OsStr) -> Result<u8, Halt> {
        if evidence.is_empty() {
            return Err(refused("no evidence directory is named"));
        }
        let origin = (self.wall(), self.monotonic());
        let (_, injection) = self.evidence_dirs(evidence, "no stop to watch")?;
        let held = self.locked(&injection)?;
        self.at_its_name(&held, &injection)?;
        let within = held.within();
        self.held = Some(held);
        let ended = self.watch_within(&within, injection, origin);
        self.held = None;
        ended
    }

    fn watch_within(
        &mut self,
        within: &Path,
        injection: PathBuf,
        origin: (f64, f64),
    ) -> Result<u8, Halt> {
        let limit = self.cx.file_limit;
        let stop = self.stop_request(within)?;
        let instance = self.stopped_instance(&stop)?;
        for (mark, reason) in [
            ("watch.json", "the watch is written once"),
            (
                "restoration.json",
                "the target was started again, so no read shows it stopped since its stop",
            ),
            (
                "collected.json",
                "the seal names each mark that stands when it is written",
            ),
        ] {
            if self.stands_in(within, mark)? {
                return Err(Halt::refused(Text::from(format!(
                    "injection/{mark} exists: {reason}"
                ))));
            }
        }
        if !self.stands_in(within, "stopped.json")? {
            return Err(refused(
                "injection/stopped.json is missing: watch follows a stop that was shown",
            ));
        }
        if self.stands_in(within, "abort.json")? {
            return Err(refused(
                "injection/abort.json exists: watch follows a run that ended with no abort",
            ));
        }
        let what = Text::from("injection/roles.json");
        let roles = read_json(&beside(within, "roles.json"), &what, limit)?;
        let approved = self.operator.approval().package_sha256();
        check_roles(&roles, approved)?;
        let copy = beside(within, "../package.json");
        let package = read_bytes(&copy, &Text::from("package.json"), limit)?;
        if *approved != hexdigest(&package).as_str() {
            return Err(other_package());
        }
        let (p, _) = package_of(&package, &self.bounds()?)?;
        let end = exact(&window(&p, "run").1.value())
            .expect("the package check admitted the run window's end");
        let error = exact(
            p.get("clock_error_seconds")
                .expect("a package's clock error"),
        )
        .expect("the package check admitted the clock error");
        let until = &end + &error;
        let what = Text::from("injection/stopped.json");
        let report = read_bytes(&beside(within, "stopped.json"), &what, limit)?;
        let stopped_at = check_stopped_loaded(&report, &stop, Number::from(origin.0), "watch")?;
        let recorded = match parsed(&report, &what)? {
            Value::Object(report) => report.get("launch").and_then(Number::of),
            _ => None,
        }
        .expect("the stopped report's check admitted its launch");
        self.injection = Some(injection);
        let mut seen = Text::from("no status read was made");
        let stopped = (stopped_at, recorded);
        let watched = self.armed(|c| c.watching(&instance, stopped, &until, origin, &mut seen));
        self.deadline = None;
        let opening = match watched {
            Ok(Some(watched)) => return self.write_watch(&instance, &watched, &until),
            Ok(None) => None,
            Err(Halt::Aborted(bound)) => {
                seen.push_str("; ");
                seen.push_text(bound.detail());
                None
            }
            Err(Halt::Interrupted(raised)) => Some(format!("signal {raised}: ")),
            Err(other) => return Err(other),
        };
        let opening = opening.unwrap_or_else(|| {
            format!(
                "no read shows the target stopped at {}, the run window's end plus the clock \
                 error: ",
                shown(&until)
            )
        });
        let mut line = Text::from(format!("{TOOL}{opening}the watch is unwritten: "));
        line.push_text(&seen);
        self.cx.say(Stream::Out, &line);
        Ok(1)
    }

    fn write_watch(
        &mut self,
        instance: &Text,
        watched: &Watched,
        until: &Decimal,
    ) -> Result<u8, Halt> {
        let mut mark = Object::new();
        mark.insert("instance", Value::String(instance.clone()));
        mark.insert("state", Value::String(Text::from("stopped")));
        mark.insert("from", Value::Float(watched.from));
        mark.insert("to", Value::Float(watched.to));
        mark.insert("reads", Value::Integer(Integer::from(watched.reads)));
        mark.insert("launch", watched.launch.value());
        if let Err(failed) = self.mark("watch", &Value::Object(mark)) {
            self.failed_write("watch.json", failed)?;
            return Ok(1);
        }
        let mut line = Text::from(TOOL);
        line.push_text(instance);
        line.push_str(&format!(
            " read stopped {} times from {} to {}, at or after {}, the run window's end plus \
             the clock error",
            watched.reads,
            repr_float(watched.from),
            repr_float(watched.to),
            shown(until)
        ));
        self.cx.say(Stream::Out, &line);
        Ok(0)
    }

    fn watching(
        &mut self,
        instance: &Text,
        stopped: (Number, Number),
        until: &Decimal,
        origin: (f64, f64),
        seen: &mut Text,
    ) -> Result<Option<Watched>, Halt> {
        self.cx.record.release()?;
        let left = until.nearest() - origin.0;
        let ripe = origin.1 + left;
        let deadline = origin.1 + left.max(0.0) + seconds(self.operator.deadline_seconds());
        self.deadline = Some(deadline);
        self.require_caller()?;
        let mut watched: Option<Watched> = None;
        while self.monotonic() < deadline {
            match self.stopped_read(instance, stopped, seen) {
                Ok(Some((at, read_at, last_launch))) => {
                    let counted = watched.get_or_insert(Watched {
                        from: at,
                        to: at,
                        reads: 0,
                        launch: last_launch,
                    });
                    counted.to = at;
                    counted.reads += 1;
                    counted.launch = last_launch;
                    let reached = exact(&Value::Float(at)).is_some_and(|read| read >= *until);
                    if reached && read_at >= ripe {
                        return Ok(watched);
                    }
                }
                Ok(None) => return Ok(None),
                Err(Halt::Failed(failed)) => {
                    *seen = Text::from("a read failed: ");
                    seen.push_text(&failed.sentence());
                }
                Err(other) => return Err(other),
            }
            let next = if self.monotonic() < ripe {
                ripe
            } else {
                deadline
            };
            self.pause(next)?;
        }
        Ok(None)
    }

    fn stopped_read(
        &mut self,
        instance: &Text,
        (stopped_at, recorded): (Number, Number),
        seen: &mut Text,
    ) -> Result<Option<(f64, f64, Number)>, Halt> {
        let states = self.statuses(std::slice::from_ref(instance), None)?;
        let status = states.get(instance).expect("the statuses name the target");
        let (at, read_at) = (self.wall(), self.monotonic());
        *seen = Text::from(format!("the target reads {}", repr(&status.to_value())));
        if *status.state() != "stopped" {
            return Ok(None);
        }
        if !matches!(
            Number::from(at).partial_cmp(&stopped_at),
            Some(Ordering::Greater | Ordering::Equal)
        ) {
            seen.push_str(&format!(
                " at {}, not at or after the stopped report at {stopped_at}",
                repr_float(at)
            ));
            return Ok(None);
        }
        let record = self.instance_record(instance, None)?;
        if *record.state() != "stopped" {
            *seen = Text::from("the target's record reads ");
            seen.push_text(record.state());
            return Ok(None);
        }
        let last_launch = launch_time(record.launch()).map_err(Halt::Failed)?;
        if last_launch != recorded {
            *seen = Text::from(format!(
                "the target's record dates its last launch at {last_launch}, another time than \
                 the launch {recorded} that injection/stopped.json holds, so it shows no stop \
                 that held since that report"
            ));
            return Ok(None);
        }
        Ok(Some((at, read_at, last_launch)))
    }
}
