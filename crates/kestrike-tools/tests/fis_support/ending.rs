//! [`Closing`] scripts how a scene's fake case ends: the observations it still appends while the
//! controller waits for it, the lane receipt it writes and the code it exits with.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kestrike_tools::fis_controller::{Episode, Failure};
use kestrike_tools::hardware_host::Observer;
use kestrike_tools::host_stop::{Delivered, Disk, Record, Signal};
use kestrike_tools::json::{Object, Text, Value};
use kestrike_tools::python::{hexdigest, truthy};

use super::case::{Case, Handle};
use super::clock::nanoseconds;
use super::episode::{CREATED, EPISODE, STARTED, Scene, create, describes, start, volume};
use super::fis::{Fis, LanePlan, Stage, append};
use super::judges::Asked;
use super::{hardware_manifest, value};

const PASSED: &str =
    "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 1.00s";

const FAILED: &str = "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 9 filtered out; finished in 1.00s";

pub(crate) const DIGESTS: [&str; 4] = [
    "hardware_manifest",
    "lane_receipt_sha256",
    "fis_profiles_sha256",
    "profile_sha256",
];

#[derive(Clone, Debug)]
pub(crate) struct Closing {
    pub(crate) observe: Vec<&'static str>,
    /// The count of observations in the log before the run starts.
    pub(crate) early: usize,
    /// The case waits for the fault-end mark before appending observations listed in `after_end`.
    pub(crate) after_end: Vec<&'static str>,
    pub(crate) seconds: f64,
    pub(crate) credited: &'static str,
    pub(crate) failed: bool,
    pub(crate) aborted: bool,
    pub(crate) exit: i32,
    pub(crate) first_failure: &'static str,
    /// JSON for the receipt's `cases`; it replaces the case built from `failed` and `aborted`.
    pub(crate) cases: Option<&'static str>,
    pub(crate) no_receipt: bool,
    pub(crate) receipt_text: Option<String>,
    /// `receipt_text` is a receipt that names no launch, as the recorded script's fixtures are.
    /// The case writes an uncredited one with the launch's profile, role, episode and revision
    /// in its section: the controller takes a verdict from an uncredited receipt only under
    /// those four names. The lane writes the first three into every receipt and `revision` in
    /// its role's `execute`, behind the read of the host's facts. So the receipt that a role
    /// saves where it ends behind the making of its run directory and ahead of that write holds
    /// three of them. Four ends stand there: a Git probe or the save of the run's open that
    /// stops the role, an open of the run directory that fails, the second save of
    /// `artifact.json` that fails, and a read of the host's facts that faults. Such an end
    /// saves a receipt only where the receipt's own save passes, which behind a failed open of
    /// the run directory takes the save's own open of it, and a fault of the host's facts that
    /// is not handled ends the role with no receipt.
    pub(crate) launched: bool,
    pub(crate) failed_before_abandon: bool,
    pub(crate) ignore_abandon: bool,
    pub(crate) stays: bool,
    /// The case stores SIGTERM in this record as it exits.
    pub(crate) signal: Option<&'static Delivered>,
    pub(crate) episode: &'static str,
    pub(crate) line_suffix: &'static str,
}

impl Closing {
    pub(crate) fn of(lane: &LanePlan) -> Self {
        Self {
            observe: lane.observe.clone(),
            early: lane.pre_observe.len(),
            after_end: vec!["restored"],
            seconds: lane.seconds,
            credited: "true",
            failed: false,
            aborted: false,
            exit: 0,
            first_failure: "null",
            cases: None,
            no_receipt: false,
            receipt_text: None,
            launched: false,
            failed_before_abandon: false,
            ignore_abandon: false,
            stays: false,
            signal: None,
            episode: EPISODE,
            line_suffix: "",
        }
    }

    fn receipt(&self, lane: &str, settled: bool) -> String {
        let revision = Scene::revision();
        if let Some(text) = &self.receipt_text {
            let mut receipt = match (self.launched, kestrike_tools::json::parse(text)) {
                (true, Ok(Value::Object(receipt))) => receipt,
                _ => return text.clone(),
            };
            let Some(Value::Object(section)) = receipt.get_mut("hardware") else {
                return text.clone();
            };
            if section.get("credited").is_none_or(truthy) {
                return text.clone();
            }
            let names = [
                ("profile", lane),
                ("role", "owner"),
                ("episode", self.episode),
                ("revision", revision.as_str()),
            ];
            for (name, value) in names {
                section.insert(name, Value::String(Text::from(value)));
            }
            return kestrike_tools::json::text(&Value::Object(receipt));
        }
        let case = |exit: i32, summary: &str| {
            format!(r#"[{{"id": "case", "exit": {exit}, "summary": [{summary}]}}]"#)
        };
        let (credited, first, cases) = if settled {
            let failed = self.failed_before_abandon;
            let line = if failed { FAILED } else { PASSED };
            let cases = case(if failed { 101 } else { 0 }, &format!("{line:?}"));
            ("false", r#""case lacks witnesses""#, cases)
        } else {
            let cases = match self.cases {
                Some(cases) => cases.to_owned(),
                None if self.aborted => case(-6, ""),
                None if self.failed => case(101, &format!("{FAILED:?}")),
                None => case(0, &format!("{PASSED:?}")),
            };
            (self.credited, self.first_failure, cases)
        };
        let manifest = fs::read(hardware_manifest()).expect("the hardware manifest reads");
        let episode = self.episode;
        format!(
            r#"{{"envelope": {{"version": 1, "section": "hardware"}}, "hardware": {{"profile": "{lane}", "role": "owner", "episode": "{episode}", "revision": {revision:?}, "manifest_sha256": "{}", "credited": {credited}, "first_failure": {first}, "cases": {cases}}}}}"#,
            hexdigest(&manifest)
        )
    }
}

#[derive(Debug)]
pub(crate) struct Ended {
    pub(crate) section: Object,
    pub(crate) result: Result<(), Failure>,
    pub(crate) signals: Vec<&'static str>,
    pub(crate) judged: Vec<Asked>,
    pub(crate) identity: Option<Value>,
    pub(crate) receipt: PathBuf,
    pub(crate) started_mark: bool,
    pub(crate) abandoned_mark: bool,
    pub(crate) took: Duration,
    pub(crate) deadline: Option<f64>,
    pub(crate) at: u64,
    pub(crate) between: Option<Between>,
}

#[derive(Debug)]
pub(crate) struct Between {
    pub(crate) abandoned_mark: bool,
    pub(crate) signals: Vec<&'static str>,
    pub(crate) took: Duration,
    pub(crate) calls: usize,
    pub(crate) section: Object,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum How {
    Complete,
    Finish { abandon: bool },
    Again,
    Twice,
    Late,
}

impl Ended {
    fn of(
        episode: &Episode<'_, Case>,
        result: Result<(), Failure>,
        handle: &Handle,
        judged: &[Asked],
        [receipt, started, abandoned]: [PathBuf; 3],
        (took, at): (Duration, u64),
    ) -> Self {
        Self {
            deadline: episode.deadlines().run(),
            at,
            section: section(episode),
            result,
            signals: handle.signals(),
            judged: judged.to_vec(),
            identity: episode.launch_identity().cloned(),
            receipt,
            started_mark: started.exists(),
            abandoned_mark: abandoned.exists(),
            took,
            between: None,
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        self.section.get(key)
    }

    pub(crate) fn text(&self, key: &str) -> String {
        match self.get(key) {
            Some(Value::String(text)) => text.to_str().expect("UTF-8").to_owned(),
            other => panic!("{key} is a string, not {other:?}: {:?}", self.section),
        }
    }

    pub(crate) fn verdict(&self) -> String {
        self.text("verdict")
    }

    pub(crate) fn failure(&self) -> String {
        match self.get("first_failure") {
            Some(Value::Null) => String::new(),
            _ => self.text("first_failure"),
        }
    }

    pub(crate) fn proof(&self) -> bool {
        match self.get("release_proof") {
            Some(Value::Bool(proof)) => *proof,
            other => panic!("release_proof is a boolean, not {other:?}"),
        }
    }

    pub(crate) fn exit(&self) -> Option<Value> {
        self.get("case_exit").cloned()
    }

    pub(crate) fn digests(&self) -> Vec<&'static str> {
        DIGESTS
            .into_iter()
            .filter(|key| self.get(key).is_some())
            .collect()
    }
}

impl Scene {
    pub(crate) fn receipt(&self) -> PathBuf {
        self.path("lane-receipt.json")
    }

    pub(crate) fn close(&mut self, closing: Closing) -> Handle {
        let handle = match &self.handle {
            Some(handle) => handle.clone(),
            None => self.case(),
        };
        if closing.ignore_abandon && !closing.stays {
            handle.close_on_sigterm(0.0, 4);
        }
        let lane = self.lane_profile();
        let observer = Observer::new(
            self.path("observer").as_os_str(),
            self.episode.as_ref(),
            Text::from(lane.as_str()),
            Text::from("owner"),
            Duration::from_secs(1),
        );
        let (log, receipt) = (self.log(), self.receipt());
        let (started, ended, abandoned) = (
            self.mark("started"),
            self.mark("ended"),
            self.mark("abandoned"),
        );
        let mut clock = self.plane.clock.clone();
        let early = owned(&log).len() + closing.early;
        handle.beside(move |case, waiting| {
            let end = |settled: bool, code: i32| {
                fs::write(&receipt, closing.receipt(&lane, settled)).expect("the receipt writes");
                if settled || !closing.no_receipt {
                    let line = format!("receipt: {}{}\n", receipt.display(), closing.line_suffix);
                    case.output(line.as_bytes()).expect("the case logs");
                }
                if let Some(store) = closing.signal {
                    store.deliver(Signal::Terminate);
                }
                case.end(code);
                None
            };
            if abandoned.exists() && !closing.ignore_abandon {
                return end(true, 1);
            }
            if !started.exists() {
                return None;
            }
            let pause = nanoseconds(closing.seconds);
            loop {
                let seen = owned(&log);
                let made = seen.len().saturating_sub(early);
                let due = seen.last().map_or(0, |at| at + pause);
                let Some(name) = closing.observe.get(made) else {
                    if closing.stays {
                        return None;
                    }
                    if due > clock.now() {
                        return Some(due);
                    }
                    return end(false, closing.exit);
                };
                let waits = closing.after_end.contains(name) && !ended.exists();
                if waits || !waiting {
                    return None;
                }
                if due > clock.now() {
                    return Some(due);
                }
                append(&observer, (&lane, "owner"), &mut clock, name, None);
            }
        });
        handle
    }

    pub(crate) fn complete(&mut self, fis: &mut Fis, closing: Closing) -> Ended {
        self.end(fis, Some(closing), How::Complete, None, || {})
    }

    pub(crate) fn end(
        &mut self,
        fis: &mut Fis,
        closing: Option<Closing>,
        how: How,
        armed: Option<&'static Delivered>,
        prepare: impl FnOnce(),
    ) -> Ended {
        let handle = match closing {
            Some(closing) => self.close(closing),
            None => self.handle.clone().unwrap_or_else(|| self.case()),
        };
        let paths = self.paths();
        let abandoned = paths[2].clone();
        let clock = self.plane.clock.clone();
        self.staged_past(fis, |episode, stage, record| {
            prepare();
            let mut own = armed.map(|delivered| {
                let mut record = Record::new(delivered);
                record.arm();
                record
            });
            let record = own.as_mut().unwrap_or(record);
            let begun = clock.now();
            let mut between = None;
            let result = match how {
                How::Complete => episode.complete(stage, &Disk, record),
                How::Finish { abandon } => episode.finish(stage, &Disk, record, abandon),
                How::Again => {
                    let first = episode.complete(stage, &Disk, record);
                    assert_eq!(first, Ok(()), "{:?}", episode.section());
                    episode.finish(stage, &Disk, record, true)
                }
                How::Twice => {
                    let first = episode.finish(stage, &Disk, record, false);
                    assert!(
                        matches!(first, Err(Failure::Interrupted(_))),
                        "{first:?}: {:?}",
                        episode.section()
                    );
                    assert!(episode.section().get("case_exit").is_none());
                    assert!(episode.section().get("custody_unknown").is_none());
                    between = Some(Between {
                        abandoned_mark: abandoned.exists(),
                        signals: handle.signals(),
                        took: Duration::from_nanos(clock.now() - begun),
                        calls: stage.fis.log.len(),
                        section: section(episode),
                    });
                    episode.finish(stage, &Disk, record, true)
                }
                How::Late => {
                    let first = episode.finish(stage, &Disk, record, false);
                    assert_eq!(first, Ok(()), "{:?}", episode.section());
                    between = Some(Between {
                        abandoned_mark: abandoned.exists(),
                        signals: handle.signals(),
                        took: Duration::from_nanos(clock.now() - begun),
                        calls: stage.fis.log.len(),
                        section: section(episode),
                    });
                    episode.complete(stage, &Disk, record)
                }
            };
            let took = Duration::from_nanos(clock.now() - begun);
            let mut ended = Ended::of(
                episode,
                result,
                &handle,
                &stage.plane.judges.log,
                paths,
                (took, clock.now()),
            );
            ended.between = between;
            ended
        })
    }

    pub(crate) fn left(&mut self, closing: Closing) -> Ended {
        let handle = self.close(closing);
        let paths = self.paths();
        let clock = self.plane.clock.clone();
        self.with_episode(|episode, plane, record| {
            let episode = episode.expect("the episode is built");
            let ran = episode.run(plane, &Disk, record);
            assert!(ran.is_ok(), "the run ends without an error: {ran:?}");
            let begun = clock.now();
            let result = if episode.case().is_some() && episode.section().get("case_exit").is_none()
            {
                episode.finish(plane, &Disk, record, true)
            } else {
                Ok(())
            };
            let took = Duration::from_nanos(clock.now() - begun);
            let times = (took, clock.now());
            Ended::of(episode, result, &handle, &plane.judges.log, paths, times)
        })
    }

    fn staged_past<T>(
        &mut self,
        fis: &mut Fis,
        body: impl FnOnce(&mut Episode<'_, Case>, &mut Stage<'_>, &mut Record<'_>) -> T,
    ) -> T {
        let _ = self.plane.clock.clone().patient();
        let eligible = volume(&[]);
        self.replies(vec![
            describes(&eligible),
            describes(&eligible),
            create(Some(CREATED), 0.0),
            describes(&eligible),
            start(Some(STARTED), 0.0),
        ]);
        fis.lane.before(&mut self.plane.clock.clone());
        let highest = self
            .events()
            .iter()
            .filter_map(|event| match event {
                Value::Object(event) => match event.get("ordinal") {
                    Some(Value::Integer(ordinal)) => ordinal.to_string().parse::<u64>().ok(),
                    _ => None,
                },
                _ => None,
            })
            .max()
            .unwrap_or(0);
        let now = self.plane.clock.now() as f64 / 1e9;
        self.ready_at(now + 0.01, highest + 1);
        if !self.held {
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

    fn paths(&self) -> [PathBuf; 3] {
        [self.receipt(), self.mark("started"), self.mark("abandoned")]
    }
}

fn owned(log: &Path) -> Vec<u64> {
    let text = |text: &str| Value::String(Text::from(text));
    fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| match value(line) {
            Value::Object(event)
                if event.get("kind") == Some(&text("observed"))
                    && event.get("role") == Some(&text("owner")) =>
            {
                match event.get("monotonic_ns") {
                    Some(Value::Integer(at)) => at.to_string().parse().ok(),
                    _ => None,
                }
            }
            _ => None,
        })
        .collect()
}

pub(crate) fn section(episode: &Episode<'_, Case>) -> Object {
    let Value::Object(receipt) = episode.section().receipt() else {
        unreachable!("a receipt is an object");
    };
    let Some(Value::Object(section)) = receipt.get("fis") else {
        unreachable!("a receipt holds its section");
    };
    section.clone()
}
