//! [`Stage`], the seam of the cases that watch an episode past its start: the plane of
//! [`super::plane`], whose scripted replies answer the run's calls, beside a fake FIS and EC2 of
//! [`Fis`] that answers `fis get-experiment`, `fis stop-experiment` and
//! `ec2 describe-volume-status` from a [`Plan`] and the plane's clock, and a fake lane of [`Lane`]
//! that appends the case's observations to the observer log.
//!
//! The experiment's state is a function of the time since the first start request, as FIS's own
//! would be: it initiates, runs its fault action for the template's duration and completes, or ends
//! as the plan names; a stop the fake accepted ends it. Each reply carries the template's snapshot
//! that the creation request sent, with the fields the plan mutates. Every call the stage receives is
//! logged with its words, in order.
//!
//! The lane appends each observation of the case under the role `owner` once the fault-start mark
//! stands, one pause apart, and an observation `restored` once the fault-end mark stands; it is
//! done a pause behind its last observation, which a running experiment reads as the case's end.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use kestrike_tools::fis_controller::{Episode, Failure, Judged, Judgment, Launch, Seam};
use kestrike_tools::hardware_host::Observer;
use kestrike_tools::host_stop::{Delivered, Disk, Interrupted, Record, Signal};
use kestrike_tools::json::{self, Object, Text, Value};

use super::case::Case;
use super::clock::{Clock, nanoseconds};
use super::episode::{CREATED, STARTED, Scene, T0, create, describes, start, volume};
use super::plane::Plane;
use super::value;

/// How a reading of the experiment is lost.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Lost {
    /// Every reading.
    Watch,
    /// Every reading this many seconds past the start.
    After(f64),
    AfterStop,
}

/// The fake FIS's and EC2's answers, by the self-test's names.
#[derive(Clone, Debug)]
pub(crate) struct Plan {
    /// The experiment's own length, in place of the template's duration.
    pub(crate) run_seconds: Option<f64>,
    pub(crate) initiating_seconds: f64,
    /// The state the experiment ends in once it ran its length.
    pub(crate) final_status: &'static str,
    /// The fault action reports `failed` from the start.
    pub(crate) partial: bool,
    /// The fault action reports `failed` once the experiment ends `completed` or `stopped`.
    pub(crate) partial_on_terminal: bool,
    pub(crate) lost: Option<Lost>,
    /// The first reading is lost.
    pub(crate) flaky: bool,
    /// The first readings, by count, answer `get_raw`.
    pub(crate) raw_first_gets: usize,
    pub(crate) get_raw: Value,
    /// The first readings, by count, are lost.
    pub(crate) lost_first_gets: usize,
    /// The readings past those answer these states of the experiment and of its fault action in
    /// order, whatever the time, the last state for every reading behind them, and `stopped` with a
    /// `completed` action once a stop was accepted.
    pub(crate) gets: Vec<(&'static str, &'static str)>,
    /// A stop alarm ends the experiment at these seconds past the start.
    pub(crate) alarm_at_seconds: Option<f64>,
    pub(crate) terminal_lag_seconds: f64,
    pub(crate) action_lag_seconds: f64,
    pub(crate) stop_refused: bool,
    /// A stop is accepted and its reply lost.
    pub(crate) stop_lost: bool,
    /// Fields of the snapshot another principal's update changed: `actionId`, `parameters` (merged
    /// into the fault's), `resourceArns` (of the `Volumes` group), or any field of the experiment.
    pub(crate) mutated: Vec<(&'static str, Value)>,
    /// The first status samples, by count, read `impaired`.
    pub(crate) impaired_samples: usize,
    pub(crate) volume_status: &'static str,
    /// A status reply holds no row.
    pub(crate) no_status: bool,
    /// Every status reply is this, none for a call that gives no reply.
    pub(crate) status_raw: Option<Option<Value>>,
    pub(crate) stopping_seconds: f64,
    pub(crate) terminal_on_timeout: bool,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            run_seconds: None,
            initiating_seconds: 0.0,
            final_status: "completed",
            partial: false,
            partial_on_terminal: false,
            lost: None,
            flaky: false,
            raw_first_gets: 0,
            get_raw: Value::Null,
            lost_first_gets: 0,
            gets: Vec::new(),
            alarm_at_seconds: None,
            terminal_lag_seconds: 0.0,
            action_lag_seconds: 0.0,
            stop_refused: false,
            stop_lost: false,
            mutated: Vec::new(),
            impaired_samples: 0,
            volume_status: "ok",
            no_status: false,
            status_raw: None,
            stopping_seconds: 0.0,
            terminal_on_timeout: false,
        }
    }
}

/// What the fake lane's case observes, by the self-test's names.
#[derive(Clone, Debug)]
pub(crate) struct LanePlan {
    /// The observations, in order, behind the fault-start mark.
    pub(crate) observe: Vec<&'static str>,
    /// Observations appended before the run starts its case.
    pub(crate) pre_observe: Vec<&'static str>,
    /// Observations the role `foreign_role` appends once the fault-start mark stands.
    pub(crate) foreign_observe: Vec<&'static str>,
    pub(crate) foreign_role: &'static str,
    /// The pause behind each observation.
    pub(crate) seconds: f64,
    /// An observation waits until these seconds past the first start request.
    pub(crate) after_started_seconds: Vec<(&'static str, f64)>,
    /// The observations follow the first start request by 0.2 s, in place of the fault-start mark.
    pub(crate) observe_on_started: bool,
    /// The time the case lingers behind the mark before its first observation.
    pub(crate) linger_seconds: f64,
    /// Each observation's `monotonic_ns`, in place of the clock's reading, by name.
    pub(crate) readings: Vec<(&'static str, u64)>,
    pub(crate) restored_under_fault: bool,
}

impl Default for LanePlan {
    fn default() -> Self {
        Self {
            observe: vec!["timeout", "restored"],
            pre_observe: Vec::new(),
            foreign_observe: Vec::new(),
            foreign_role: "other",
            seconds: 0.2,
            after_started_seconds: Vec::new(),
            observe_on_started: false,
            linger_seconds: 0.0,
            readings: Vec::new(),
            restored_under_fault: false,
        }
    }
}

/// The fake lane: its observer logs and marks, and how far its case has come.
pub(crate) struct Lane {
    plan: LanePlan,
    own: Observer,
    other: Observer,
    profile: String,
    started: PathBuf,
    ended: PathBuf,
    /// When the case began its observations, in nanoseconds on the clock.
    begun: Option<u64>,
    next: usize,
    /// When the next observation may come.
    due: u64,
    done: Option<u64>,
}

impl Lane {
    /// The lane of the episode `e1` under `profile`, logging to `observer`, reading the marks
    /// `started` and `ended`.
    pub(crate) fn new(
        plan: LanePlan,
        observer: PathBuf,
        profile: &str,
        started: PathBuf,
        ended: PathBuf,
    ) -> Self {
        let log = |role: &str| {
            Observer::new(
                observer.as_os_str(),
                "e1".as_ref(),
                Text::from(profile),
                Text::from(role),
                Duration::from_secs(1),
            )
        };
        Self {
            own: log("owner"),
            other: log(plan.foreign_role),
            plan,
            profile: profile.to_owned(),
            started,
            ended,
            begun: None,
            next: 0,
            due: 0,
            done: None,
        }
    }

    /// Appends the observations made before the run starts its case.
    pub(crate) fn before(&mut self, clock: &mut Clock) {
        for name in self.plan.pre_observe.clone() {
            append(&self.own, (&self.profile, "owner"), clock, name, None);
        }
    }

    fn observed(&self, name: &str) -> bool {
        let log = self.own.path().expect("the lane logs");
        let named = format!(r#""name": "{name}""#);
        std::fs::read_to_string(log).is_ok_and(|log| log.contains(&named))
    }

    /// Whether the case finished its observations.
    fn done(&self, now: u64) -> bool {
        self.done.is_some_and(|done| done <= now)
    }

    /// Appends each observation due by the clock's time, the first start request's time given.
    fn tick(&mut self, clock: &mut Clock, started: Option<u64>) {
        let now = clock.now();
        if self.begun.is_none() {
            self.begun = if self.plan.observe_on_started {
                started.map(|at| at + nanoseconds(0.2))
            } else {
                self.started.exists().then_some(now)
            };
            let Some(begun) = self.begun else {
                return;
            };
            for name in self.plan.foreign_observe.clone() {
                append(
                    &self.other,
                    (&self.profile, self.plan.foreign_role),
                    clock,
                    name,
                    None,
                );
            }
            self.due = begun + nanoseconds(self.plan.linger_seconds);
        }
        while let Some(&name) = self.plan.observe.get(self.next) {
            let held = name == "restored" && !self.plan.restored_under_fault;
            if held && !self.ended.exists() {
                return;
            }
            let waits = self
                .plan
                .after_started_seconds
                .iter()
                .find(|(n, _)| *n == name);
            let at = match (waits, started) {
                (Some((_, seconds)), Some(started)) => {
                    self.due.max(started + nanoseconds(*seconds))
                }
                _ => self.due,
            };
            if at > clock.now() {
                return;
            }
            let reading = self.plan.readings.iter().find(|(n, _)| *n == name);
            let names = (self.profile.as_str(), "owner");
            append(&self.own, names, clock, name, reading.map(|(_, at)| *at));
            self.next += 1;
            self.due = clock.now() + nanoseconds(self.plan.seconds);
        }
        if self.done.is_none() {
            self.done = Some(self.due);
        }
    }
}

/// Appends the observation `name` under `observer`'s role, with `reading` as its `monotonic_ns` where
/// given. Its `after` names each other role's latest ordinal under the lane's profile, as the lane's
/// observations do.
pub(crate) fn append(
    observer: &Observer,
    (profile, role): (&str, &str),
    clock: &mut Clock,
    name: &str,
    reading: Option<u64>,
) {
    let log = observer.path().expect("the lane logs");
    let mut after = Object::new();
    for line in std::fs::read_to_string(log).unwrap_or_default().lines() {
        let Value::Object(event) = value(line) else {
            panic!("an event is an object: {line}");
        };
        let own = |key: &str, want: &str| event.get(key) == Some(&Value::String(Text::from(want)));
        if own("profile", profile) && !own("role", role) {
            let Some(Value::String(role)) = event.get("role") else {
                panic!("an event names its role: {line}");
            };
            after.insert(
                role.clone(),
                event.get("ordinal").cloned().unwrap_or(Value::Null),
            );
        }
    }
    let mut fields = Object::new();
    fields.insert("after", Value::Object(after));
    fields.insert("name", Value::String(Text::from(name)));
    fields.insert("detail", Value::String(Text::new()));
    fields.insert("case", Value::String(Text::from("case")));
    if let Some(reading) = reading {
        fields.insert("monotonic_ns", Value::Integer(reading.into()));
    }
    let quiet = Delivered::new();
    observer
        .append(clock, &mut Record::new(&quiet), "observed", fields)
        .expect("the lane's observation is appended");
}

/// The fake FIS and EC2: the plan and what the calls so far left.
pub(crate) struct Fis {
    pub(crate) plan: Plan,
    pub(crate) lane: Lane,
    template: Option<Value>,
    started: Option<u64>,
    stopped: Option<u64>,
    alarmed: bool,
    gets: usize,
    flaked: bool,
    gets_after_stop: usize,
    samples: usize,
    /// Every call's words, in order.
    pub(crate) log: Vec<Vec<OsString>>,
    /// Each call's time on the clock, in nanoseconds, in order.
    times: Vec<u64>,
    /// The count of readings the plan lost.
    pub(crate) lost: usize,
    /// At each status sample, whether the fault-end mark stood.
    pub(crate) ended_at_samples: Vec<bool>,
    /// A signal to store during the call of this count, by verb, into this store.
    pub(crate) signal: Option<(&'static str, usize, &'static Delivered)>,
    /// A signal to store during the first reading that answers a terminal state.
    pub(crate) signal_at_end: Option<&'static Delivered>,
    /// During the reading of this count, the clock moves on to this time in nanoseconds.
    pub(crate) jump: Option<(usize, u64)>,
}

impl Fis {
    pub(crate) fn new(plan: Plan, lane: Lane) -> Self {
        Self {
            plan,
            lane,
            template: None,
            started: None,
            stopped: None,
            alarmed: false,
            gets: 0,
            flaked: false,
            gets_after_stop: 0,
            samples: 0,
            log: Vec::new(),
            times: Vec::new(),
            lost: 0,
            ended_at_samples: Vec::new(),
            signal: None,
            signal_at_end: None,
            jump: None,
        }
    }

    /// Each call's service and verb, in order.
    pub(crate) fn calls(&self) -> Vec<String> {
        self.log
            .iter()
            .map(|words| format!("{} {}", shown(&words[0]), shown(&words[1])))
            .collect()
    }

    /// The time of each call whose service and verb are `call`, in order.
    pub(crate) fn log_times(&self, call: &str) -> Vec<u64> {
        self.calls()
            .iter()
            .zip(&self.times)
            .filter(|(made, _)| *made == call)
            .map(|(_, at)| *at)
            .collect()
    }

    /// The value after `flag` in each call of `verb`, in order.
    pub(crate) fn sent(&self, verb: &str, flag: &str) -> Vec<String> {
        self.log
            .iter()
            .filter(|words| words[1] == verb)
            .map(|words| {
                let at = words
                    .iter()
                    .position(|word| word == flag)
                    .expect("the flag");
                shown(&words[at + 1])
            })
            .collect()
    }

    /// Seconds since the first start request.
    fn ran(&self, now: u64) -> f64 {
        let started = self.started.expect("a reading follows the start");
        now.saturating_sub(started) as f64 / 1e9
    }

    /// The reply to a `get-experiment` at `now`.
    fn get(&mut self, now: u64) -> Option<Value> {
        let plan = &self.plan;
        self.gets += 1;
        if self.gets <= plan.raw_first_gets {
            return Some(plan.get_raw.clone());
        }
        if self.gets <= plan.lost_first_gets {
            return None;
        }
        let template = self
            .template
            .clone()
            .unwrap_or(Value::Object(Object::new()));
        let past = plan.raw_first_gets.max(plan.lost_first_gets);
        if let Some(&last) = plan.gets.last() {
            let (status, action) = if self.stopped.is_some() {
                ("stopped", "completed")
            } else {
                plan.gets.get(self.gets - past - 1).copied().unwrap_or(last)
            };
            return Some(snapshot(&template, status, action, &plan.mutated));
        }
        let ran = self.ran(now);
        match plan.lost {
            Some(Lost::Watch) => return None,
            Some(Lost::After(seconds)) if ran > seconds => return None,
            Some(Lost::AfterStop) if self.stopped.is_some() => {
                self.gets_after_stop += 1;
                if self.gets_after_stop > 1 {
                    return None;
                }
            }
            _ => {}
        }
        if plan.flaky && !self.flaked {
            self.flaked = true;
            return None;
        }
        let mut duration = plan.run_seconds.unwrap_or_else(|| declared(&template));
        if plan.terminal_on_timeout && self.lane.observed("timeout") {
            duration = 0.0;
        }
        if let Some(alarm) = plan.alarm_at_seconds
            && ran > alarm
            && self.stopped.is_none()
        {
            self.alarmed = true;
            duration = alarm;
        }
        let lag = plan.terminal_lag_seconds;
        let done = self.lane.done(now) && !plan.stop_refused && !plan.stop_lost;
        let alarmed = self.alarmed && ran > plan.alarm_at_seconds.unwrap_or(0.0) + lag;
        let stopping = nanoseconds(plan.stopping_seconds);
        let stopped = self
            .stopped
            .is_some_and(|at| now.saturating_sub(at) >= stopping);
        let status = if stopped || alarmed {
            "stopped"
        } else if ran > duration + lag || done {
            plan.final_status
        } else if ran < plan.initiating_seconds {
            "initiating"
        } else {
            "running"
        };
        let partial =
            plan.partial || plan.partial_on_terminal && matches!(status, "completed" | "stopped");
        let action = if partial {
            "failed"
        } else if status == "initiating" {
            "pending"
        } else if status == "running" && ran <= duration + plan.action_lag_seconds {
            "running"
        } else {
            "completed"
        };
        Some(snapshot(&template, status, action, &plan.mutated))
    }

    /// The reply to a `stop-experiment` at `now`: refused where the plan or an alarm refuses it,
    /// else accepted, its reply lost where the plan names that.
    fn stop(&mut self, now: u64) -> Option<Value> {
        if self.plan.stop_refused || self.alarmed {
            return None;
        }
        self.stopped.get_or_insert(now);
        if self.plan.stop_lost {
            return None;
        }
        Some(value(r#"{"experiment": {"id": "EXP1"}}"#))
    }

    /// The reply to a `describe-volume-status` of `words`.
    fn status(&mut self, words: &[OsString]) -> Option<Value> {
        self.samples += 1;
        self.ended_at_samples.push(self.lane.ended.exists());
        if let Some(raw) = &self.plan.status_raw {
            return raw.clone();
        }
        let status = if self.samples <= self.plan.impaired_samples {
            "impaired"
        } else {
            self.plan.volume_status
        };
        let at = words.iter().position(|word| word == "--volume-ids");
        let requested = at.map_or(Value::Null, |at| {
            Value::String(Text::from(shown(&words[at + 1])))
        });
        let volume = requested;
        let rows = if self.plan.no_status {
            "[]".to_owned()
        } else {
            format!(
                r#"[{{"VolumeId": {}, "VolumeStatus": {{"Status": "{status}"}}}}]"#,
                json::line(&volume)
            )
        };
        Some(value(&format!(r#"{{"VolumeStatuses": {rows}}}"#)))
    }
}

/// The `experiment.state.status` of a reading, where it is a string.
fn experiment_status(got: &Value) -> Option<String> {
    let mut at = got;
    for key in ["experiment", "state", "status"] {
        let Value::Object(fields) = at else {
            return None;
        };
        at = fields.get(key)?;
    }
    match at {
        Value::String(status) => status.to_str().map(str::to_owned),
        _ => None,
    }
}

fn shown(word: &OsString) -> String {
    word.to_string_lossy().into_owned()
}

/// The whole seconds of the template's `PT<seconds>S` duration.
fn declared(template: &Value) -> f64 {
    let duration = super::member(template, &["actions", "fault", "parameters", "duration"]);
    let Value::String(duration) = duration else {
        panic!("a duration string, not {duration:?}");
    };
    let duration = duration.to_str().expect("UTF-8");
    duration[2..duration.len() - 1]
        .parse()
        .expect("the duration's seconds")
}

/// The experiment `EXP1` as FIS reports it: the template's snapshot in `status` with the fault action
/// in `action`, then the fields `mutated` names.
fn snapshot(
    template: &Value,
    status: &str,
    action: &str,
    mutated: &[(&'static str, Value)],
) -> Value {
    let field = |key: &str| match template {
        Value::Object(fields) => fields.get(key).cloned(),
        _ => None,
    };
    let mut fault = match field("actions") {
        Some(Value::Object(actions)) => match actions.get("fault") {
            Some(Value::Object(fault)) => fault.clone(),
            _ => Object::new(),
        },
        _ => Object::new(),
    };
    fault.insert("state", value(&format!(r#"{{"status": "{action}"}}"#)));
    let mut experiment = Object::new();
    experiment.insert("id", Value::String(Text::from("EXP1")));
    experiment.insert("state", value(&format!(r#"{{"status": "{status}"}}"#)));
    experiment.insert("startTime", Value::String(Text::from("t0")));
    experiment.insert("endTime", Value::String(Text::from("t1")));
    let mut targets = field("targets").unwrap_or(Value::Object(Object::new()));
    let role = field("roleArn").unwrap_or(Value::Null);
    let stops = field("stopConditions").unwrap_or(Value::Array(Vec::new()));
    for (key, new) in mutated {
        match *key {
            "actionId" => fault.insert("actionId", new.clone()),
            "parameters" => {
                let Some(Value::Object(parameters)) = fault.get_mut("parameters") else {
                    panic!("the fault holds parameters");
                };
                let Value::Object(changes) = new else {
                    panic!("parameters are an object");
                };
                for (name, changed) in changes.iter() {
                    parameters.insert(name.clone(), changed.clone());
                }
            }
            "resourceArns" => {
                if let Value::Object(groups) = &mut targets
                    && let Some(Value::Object(volumes)) = groups.get_mut("Volumes")
                {
                    volumes.insert("resourceArns", new.clone());
                }
                let Value::Object(groups) = &targets else {
                    unreachable!("the targets are an object");
                };
                let mut only = Object::new();
                only.insert(
                    "Volumes",
                    groups.get("Volumes").cloned().unwrap_or(Value::Null),
                );
                targets = Value::Object(only);
            }
            _ => {}
        }
    }
    let mut actions = Object::new();
    actions.insert("fault", Value::Object(fault));
    experiment.insert("actions", Value::Object(actions));
    experiment.insert("targets", targets);
    experiment.insert("roleArn", role);
    experiment.insert("stopConditions", stops);
    for (key, new) in mutated {
        if !matches!(*key, "actionId" | "parameters" | "resourceArns") {
            experiment.insert(*key, new.clone());
        }
    }
    let mut reply = Object::new();
    reply.insert("experiment", Value::Object(experiment));
    Value::Object(reply)
}

/// The plane with the fake FIS beside it, as the module states.
pub(crate) struct Stage<'p> {
    pub(crate) plane: &'p mut Plane,
    pub(crate) fis: &'p mut Fis,
}

impl Seam for Stage<'_> {
    type Clocks = Clock;
    type Case = Case;

    /// Logs the call, captures a creation's template and a start's time, lets the lane append what is
    /// due, then answers: the fake FIS and EC2 take no time, and every other call takes the plane's
    /// scripted reply.
    fn call(
        &mut self,
        record: &mut Record<'_>,
        words: &[OsString],
        limit: Duration,
    ) -> Result<Option<Value>, Interrupted> {
        let fis = &mut *self.fis;
        let now = self.plane.clock.now();
        fis.log.push(words.to_vec());
        fis.times.push(now);
        let verb = shown(&words[1]);
        if verb == "create-experiment-template" {
            let at = words.iter().position(|word| word == "--cli-input-json");
            let document = at.map(|at| shown(&words[at + 1]));
            fis.template = document.map(|document| value(&document));
        }
        if verb == "start-experiment" {
            fis.started.get_or_insert(now);
        }
        fis.lane.tick(&mut self.plane.clock, fis.started);
        let answer = match verb.as_str() {
            "get-experiment" | "stop-experiment" | "describe-volume-status" => {
                record.read()?;
                let count = fis
                    .log
                    .iter()
                    .filter(|called| called[1] == words[1])
                    .count();
                if let Some((on, at, delivered)) = fis.signal
                    && on == verb
                    && at == count
                {
                    delivered.deliver(Signal::Terminate);
                }
                match verb.as_str() {
                    "get-experiment" => {
                        let got = fis.get(now);
                        fis.lost += usize::from(got.is_none());
                        let ended =
                            got.as_ref()
                                .and_then(experiment_status)
                                .is_some_and(|status| {
                                    ["completed", "stopped", "failed", "cancelled"]
                                        .iter()
                                        .any(|state| status == *state)
                                });
                        if ended && let Some(delivered) = fis.signal_at_end.take() {
                            delivered.deliver(Signal::Terminate);
                        }
                        if let Some((at, to)) = fis.jump
                            && at == count
                        {
                            let quiet = Delivered::new();
                            let left = Duration::from_nanos(to.saturating_sub(now));
                            self.plane
                                .clock
                                .pass(&mut Record::new(&quiet), left)
                                .expect("an unarmed pass raises nothing");
                        }
                        got
                    }
                    "stop-experiment" => fis.stop(now),
                    _ => fis.status(words),
                }
            }
            _ => self
                .plane
                .calls
                .call(&self.plane.clock, record, words, limit)?,
        };
        Ok(answer.filter(|reply| *reply != Value::Null))
    }

    fn clocks(&mut self) -> &mut Clock {
        &mut self.plane.clock
    }

    fn start(&mut self, launch: &Launch<'_>) -> io::Result<Case> {
        self.plane.starts.start(launch)
    }

    fn judge(
        &mut self,
        record: &mut Record<'_>,
        judgment: &Judgment<'_>,
    ) -> Result<Judged, Interrupted> {
        self.plane.judges.judge(record, judgment)
    }
}

/// What a watch left: the section, the watch's result, the episode's state, and the marks' text.
#[derive(Debug)]
pub(crate) struct Watched {
    pub(crate) section: Object,
    pub(crate) watched: Result<(), Failure>,
    pub(crate) terminal: bool,
    pub(crate) restoration: Option<bool>,
    pub(crate) bound: bool,
    pub(crate) started: Option<String>,
    pub(crate) ended: Option<String>,
}

impl Watched {
    /// What `episode` holds once `watched` returned, with the marks of `scene`.
    pub(crate) fn of(
        scene_marks: (PathBuf, PathBuf),
        episode: &Episode<'_, Case>,
        watched: Result<(), Failure>,
    ) -> Self {
        let Value::Object(receipt) = episode.section().receipt() else {
            unreachable!("a receipt is an object");
        };
        let Some(Value::Object(section)) = receipt.get("fis") else {
            unreachable!("a receipt holds its section");
        };
        let read = |path: &PathBuf| std::fs::read_to_string(path).ok();
        Self {
            section: section.clone(),
            watched,
            terminal: episode.terminal(),
            restoration: episode.restoration(),
            bound: episode.binding().checked(),
            started: read(&scene_marks.0),
            ended: read(&scene_marks.1),
        }
    }

    /// The section's member `key`, where it stands.
    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        self.section.get(key)
    }

    /// The section's member `key` as text, which must stand as a string.
    pub(crate) fn text(&self, key: &str) -> String {
        match self.get(key) {
            Some(Value::String(text)) => text.to_str().expect("UTF-8").to_owned(),
            other => panic!("{key} is a string, not {other:?}: {:?}", self.section),
        }
    }

    /// The section's `verdict`, `status` and `first_failure`, the failure empty where null.
    pub(crate) fn outcome(&self) -> (String, String, String) {
        let failure = match self.get("first_failure") {
            Some(Value::Null) => String::new(),
            _ => self.text("first_failure"),
        };
        (self.text("verdict"), self.text("status"), failure)
    }

    /// Whether the section holds `fault_end_unconfirmed` as `true`.
    pub(crate) fn unconfirmed(&self) -> bool {
        self.get("fault_end_unconfirmed") == Some(&Value::Bool(true))
    }
}

impl Scene {
    /// The fake FIS of `plan` beside the fake lane of `lane` for this scene's episode.
    pub(crate) fn fis(&self, plan: Plan, lane: LanePlan) -> Fis {
        let lane = Lane::new(
            lane,
            self.path("observer"),
            &self.lane_profile(),
            self.mark("started"),
            self.mark("ended"),
        );
        Fis::new(plan, lane)
    }

    /// Runs the episode over the stage of `fis` to the acknowledgement of the start `acknowledged`,
    /// then hands the episode, the stage and an unarmed record to `body`. The plane's clock is made
    /// patient. The run's describes,
    /// creation and start take the plane's scripted replies; the lane's early observations stand in
    /// the log before the run, and its readiness follows them.
    ///
    /// # Panics
    ///
    /// Where the episode cannot be built or its run ends before the acknowledgement.
    pub(crate) fn staged<T>(
        &mut self,
        fis: &mut Fis,
        acknowledged: &str,
        body: impl FnOnce(&mut Episode<'_, Case>, &mut Stage<'_>, &mut Record<'_>) -> T,
    ) -> T {
        // Another case's child holds the observer log's lock for the moment between its fork and its
        // exec, so each sleep also passes on the system's clock and a lock wait gets real time.
        let _ = self.plane.clock.clone().patient();
        let eligible = volume(&[]);
        self.replies(vec![
            describes(&eligible),
            describes(&eligible),
            create(Some(CREATED), 0.0),
            describes(&eligible),
            start(Some(acknowledged), 0.0),
        ]);
        let early = fis.lane.plan.pre_observe.len() as u64;
        fis.lane.before(&mut self.plane.clock.clone());
        self.ready_at(T0 + 0.01, early + 1);
        if self.handle.is_none() {
            self.case();
        }
        self.with_episode(|episode, plane, record| {
            let episode = episode.expect("the episode is built");
            let mut stage = Stage { plane, fis };
            let ran = episode.run(&mut stage, &Disk, record);
            assert!(ran.is_ok(), "the run reaches the start: {ran:?}");
            assert!(episode.experiment_id().is_some(), "{:?}", episode.section());
            body(episode, &mut stage, record)
        })
    }

    /// Runs the episode over the stage of `fis` to the start's acknowledgement of `EXP1`, watches it
    /// with an unarmed record, and returns what the watch left.
    pub(crate) fn watch(&mut self, fis: &mut Fis) -> Watched {
        let marks = (self.mark("started"), self.mark("ended"));
        self.staged(fis, STARTED, |episode, stage, record| {
            let watched = episode.watch(stage, &Disk, record);
            Watched::of(marks, episode, watched)
        })
    }

    /// The observer log's events, decoded.
    pub(crate) fn events(&self) -> Vec<Value> {
        let log = std::fs::read_to_string(self.log()).unwrap_or_default();
        log.lines().map(value).collect()
    }
}
