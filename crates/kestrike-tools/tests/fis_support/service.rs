use std::cell::RefCell;
use std::ffi::OsString;
use std::rc::Rc;
use std::time::Duration;

use kestrike_tools::fis_controller::{Episode, Failure, Judged, Stopped, seconds};
use kestrike_tools::host_stop::{Delivered, Disk, Record, Signal};
use kestrike_tools::json::{Object, Text, Value};

use super::case::Case;
use super::clock::Clock;
use super::ending::{Closing, section};
use super::episode::{CREATED, STARTED, Scene};
use super::fis::{LanePlan, Plan, Stage, shown};
use super::value;

#[derive(Clone, Debug, Default)]
pub(crate) struct Page {
    pub(crate) token: &'static str,
    pub(crate) experiments: Vec<&'static str>,
    pub(crate) own_status: &'static str,
    pub(crate) next: Option<&'static str>,
    pub(crate) fail: bool,
    pub(crate) malformed: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Aws {
    pub(crate) volumes: Vec<Value>,
    pub(crate) volumes_started: Option<Vec<Value>>,
    pub(crate) volumes_later: Option<(usize, Vec<Value>)>,
    pub(crate) create_lost: usize,
    pub(crate) start: bool,
    pub(crate) start_lost: usize,
    pub(crate) list_failures: usize,
    pub(crate) list_empty_first: usize,
    pub(crate) listed_status: &'static str,
    pub(crate) listed_twins: bool,
    pub(crate) listed_twin_after_deletion: Option<&'static str>,
    pub(crate) listed_without_own: bool,
    pub(crate) listed_foreign_only: bool,
    pub(crate) listed_malformed: bool,
    pub(crate) listed_raw: Option<Value>,
    pub(crate) discovery_pages: Option<Vec<Page>>,
    pub(crate) discovery_rounds: Vec<Vec<Page>>,
    pub(crate) experiment_pages: Option<Vec<Page>>,
    pub(crate) list_templates_lost: usize,
    pub(crate) templates_raw: Option<Value>,
    pub(crate) delete_failures: usize,
    pub(crate) hang: Vec<(&'static str, f64)>,
    pub(crate) clock_fails_behind: Option<&'static str>,
}

impl Default for Aws {
    fn default() -> Self {
        Self {
            volumes: vec![super::episode::volume(&[])],
            volumes_started: None,
            volumes_later: None,
            create_lost: 0,
            start: true,
            start_lost: 0,
            list_failures: 0,
            list_empty_first: 0,
            listed_status: "running",
            listed_twins: false,
            listed_twin_after_deletion: None,
            listed_without_own: false,
            listed_foreign_only: false,
            listed_malformed: false,
            listed_raw: None,
            discovery_pages: None,
            discovery_rounds: Vec::new(),
            experiment_pages: None,
            list_templates_lost: 0,
            templates_raw: None,
            delete_failures: 0,
            hang: Vec::new(),
            clock_fails_behind: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Seen {
    pub(crate) describes: usize,
    pub(crate) creates: usize,
    pub(crate) starts: usize,
    pub(crate) started: bool,
    pub(crate) tags: Option<Object>,
    pub(crate) template_tags: Option<Value>,
    pub(crate) deleted: bool,
    pub(crate) listings: usize,
    pub(crate) template_listings: usize,
    pub(crate) deletes: usize,
    pub(crate) page_tokens: Vec<String>,
    pub(crate) rounds: usize,
    pub(crate) calls: usize,
    pub(crate) listed: Vec<(usize, String)>,
    pub(crate) stops: Vec<(usize, String)>,
}

impl Aws {
    pub(crate) fn service(self, clock: Clock) -> (Rc<RefCell<Seen>>, super::fis::Service) {
        let seen = Rc::new(RefCell::new(Seen::default()));
        let held = Rc::clone(&seen);
        let answer = move |words: &[OsString], limit: Duration| {
            let verb = shown(&words[1]);
            if let Some((_, seconds)) = self.hang.iter().find(|(hung, _)| *hung == verb) {
                let takes = Duration::from_secs_f64(*seconds);
                clock.advance(takes.min(limit));
                if takes >= limit {
                    return Some(None);
                }
            }
            let mut seen = held.borrow_mut();
            seen.calls += 1;
            if verb == "stop-experiment"
                && let Some(at) = words.iter().position(|word| word == "--id")
            {
                let call = seen.calls;
                seen.stops.push((call, shown(&words[at + 1])));
            }
            if self.clock_fails_behind == Some(verb.as_str()) {
                clock.fail();
            }
            self.answer(&mut seen, &verb, words)
        };
        (seen, Box::new(answer))
    }

    fn answer(&self, seen: &mut Seen, verb: &str, words: &[OsString]) -> Option<Option<Value>> {
        let after = |flag: &str| {
            let at = words.iter().position(|word| word == flag)?;
            words.get(at + 1).map(shown)
        };
        let reply = match verb {
            "describe-volumes" => {
                seen.describes += 1;
                let later = self
                    .volumes_later
                    .as_ref()
                    .filter(|(from, _)| seen.describes >= *from)
                    .map(|(_, volumes)| volumes);
                let started = self.volumes_started.as_ref().filter(|_| seen.starts > 0);
                let volumes = later.or(started).unwrap_or(&self.volumes);
                let mut reply = Object::new();
                reply.insert("Volumes", Value::Array(volumes.clone()));
                Some(Value::Object(reply))
            }
            "create-experiment-template" => {
                seen.creates += 1;
                let document = value(&after("--cli-input-json").expect("a document"));
                seen.template_tags = Some(super::member(&document, &["tags"]).clone());
                (seen.creates > self.create_lost).then(|| value(CREATED))
            }
            "start-experiment" => {
                if !self.start {
                    return Some(None);
                }
                seen.starts += 1;
                seen.started = true;
                if seen.tags.is_none() {
                    let tags = after("--tags").expect("the start's tags");
                    let (key, tag) = tags.split_once('=').expect("a tag key=value");
                    let mut own = Object::new();
                    own.insert(key, Value::String(Text::from(tag)));
                    seen.tags = Some(own);
                }
                (seen.starts > self.start_lost).then(|| value(STARTED))
            }
            "list-experiments" => {
                assert_eq!(
                    after("--experiment-template-id").as_deref(),
                    Some("EXT1"),
                    "a listing of the created template"
                );
                let reply = self.experiments(seen, &after);
                if let Some(reply) = &reply {
                    Self::named(seen, reply);
                }
                reply
            }
            "list-experiment-templates" => {
                seen.template_listings += 1;
                if seen.template_listings <= self.list_templates_lost {
                    return Some(None);
                }
                if let Some(raw) = &self.templates_raw {
                    return Some(Some(raw.clone()));
                }
                let mut templates = Vec::new();
                if let Some(tags) = seen.template_tags.clone().filter(|_| !seen.deleted) {
                    let mut template = Object::new();
                    template.insert("id", Value::String(Text::from("EXT1")));
                    template.insert("tags", tags);
                    templates.push(Value::Object(template));
                }
                let mut reply = Object::new();
                reply.insert("experimentTemplates", Value::Array(templates));
                Some(Value::Object(reply))
            }
            "delete-experiment-template" => {
                seen.deletes += 1;
                if seen.deleted || seen.deletes <= self.delete_failures {
                    return Some(None);
                }
                seen.deleted = true;
                Some(value(CREATED))
            }
            "get-experiment" if after("--id").as_deref() == Some("EXP0") => Some(value(
                r#"{"experiment": {"id": "EXP0", "state": {"status": "running"},
                    "actions": {"fault": {"state": {"status": "running"}}}}}"#,
            )),
            "stop-experiment" if after("--id").as_deref() == Some("EXP0") => None,
            _ => return None,
        };
        Some(reply)
    }
}

impl Aws {
    fn experiments(
        &self,
        seen: &mut Seen,
        after: &dyn Fn(&str) -> Option<String>,
    ) -> Option<Value> {
        seen.listings += 1;
        let own_tags = Value::Object(seen.tags.clone().unwrap_or_default());
        let entry = |id: &str, status: &str, tags: Value| {
            let mut state = Object::new();
            state.insert("status", Value::String(Text::from(status)));
            let mut found = Object::new();
            found.insert("id", Value::String(Text::from(id)));
            found.insert("state", Value::Object(state));
            found.insert("tags", tags);
            Value::Object(found)
        };
        let another = || value(r#"{"request": "another"}"#);
        let listing = |experiments: Vec<Value>| {
            let mut reply = Object::new();
            reply.insert("experiments", Value::Array(experiments));
            reply
        };
        let token = after("--next-token")
            .or_else(|| after("--starting-token"))
            .unwrap_or_default();
        if token.is_empty() && !seen.deleted {
            seen.rounds += 1;
        }
        let round = self
            .discovery_rounds
            .get(seen.rounds.saturating_sub(1))
            .or(self.discovery_rounds.last())
            .cloned();
        let pages = if seen.deleted {
            self.experiment_pages.clone()
        } else {
            round.or_else(|| self.discovery_pages.clone())
        };
        if let Some(pages) = pages {
            seen.page_tokens.push(if token.is_empty() {
                "-".to_owned()
            } else {
                token.clone()
            });
            let page = pages.iter().find(|page| page.token == token)?;
            if page.fail {
                return None;
            }
            if page.malformed {
                return Some(value(
                    r#"{"experiments": [{"state": {"status": "completed"}}]}"#,
                ));
            }
            let named = page
                .experiments
                .iter()
                .map(|name| match *name {
                    "own" => entry("EXP1", page.own_status, own_tags.clone()),
                    "twin" => entry("EXP2", "running", own_tags.clone()),
                    "foreign" => entry("EXP0", "running", another()),
                    "own retagged" => entry("EXP1", "running", another()),
                    other => panic!("no entry {other}"),
                })
                .collect();
            let mut reply = listing(named);
            if let Some(next) = page.next {
                reply.insert("nextToken", Value::String(Text::from(next)));
            }
            return Some(Value::Object(reply));
        }
        if let Some(raw) = &self.listed_raw {
            return Some(raw.clone());
        }
        if self.listed_malformed && seen.deleted {
            return Some(value(
                r#"{"experiments": [{"state": {"status": "completed"}}]}"#,
            ));
        }
        if seen.listings <= self.list_failures {
            return None;
        }
        if seen.listings <= self.list_empty_first {
            return Some(Value::Object(listing(Vec::new())));
        }
        let mut experiments = Vec::new();
        if seen.started {
            experiments.push(entry("EXP1", self.listed_status, own_tags.clone()));
        }
        if self.listed_twins && !experiments.is_empty() {
            experiments.insert(0, entry("EXP0", "running", another()));
        }
        if let Some(status) = self.listed_twin_after_deletion.filter(|_| seen.deleted) {
            experiments.insert(0, entry("EXP0", status, another()));
        }
        if self.listed_without_own {
            experiments.retain(|found| {
                super::member(found, &["id"]) != &Value::String(Text::from("EXP1"))
            });
        }
        if self.listed_foreign_only {
            experiments = vec![entry("EXP0", "completed", another())];
        }
        Some(Value::Object(listing(experiments)))
    }

    fn named(seen: &mut Seen, reply: &Value) {
        if let Value::Object(reply) = reply
            && let Some(Value::Array(found)) = reply.get("experiments")
        {
            for entry in found {
                if let Value::Object(entry) = entry
                    && let Some(Value::String(id)) = entry.get("id")
                {
                    let call = seen.calls;
                    seen.listed
                        .push((call, id.to_str().expect("UTF-8").to_owned()));
                }
            }
        }
    }
}

#[derive(Debug)]
pub(crate) struct Cleaned {
    pub(crate) section: Object,
    pub(crate) ran: Option<Stopped>,
    pub(crate) completed: Option<Result<(), Failure>>,
    pub(crate) cleaned: Result<(), Failure>,
    pub(crate) calls: Vec<String>,
    pub(crate) stopped: Vec<String>,
    pub(crate) deleted: Vec<String>,
    pub(crate) seen: Seen,
    pub(crate) run_deadline: Option<f64>,
    pub(crate) terminal: bool,
    pub(crate) restoration: Option<bool>,
    pub(crate) pending: Option<Signal>,
    pub(crate) again: Option<(Result<(), Failure>, bool)>,
    pub(crate) per_call: Vec<(String, Vec<f64>, Vec<Duration>)>,
    pub(crate) phase_from: usize,
    pub(crate) cleanup_from: usize,
    pub(crate) acknowledged: Option<String>,
}

impl Cleaned {
    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        self.section.get(key)
    }

    pub(crate) fn text(&self, key: &str) -> String {
        match self.get(key) {
            Some(Value::String(text)) => text.to_str().expect("UTF-8").to_owned(),
            other => panic!("{key} is a string, not {other:?}: {:?}", self.section),
        }
    }

    pub(crate) fn strings(&self, key: &str) -> Vec<String> {
        match self.get(key) {
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| match item {
                    Value::String(text) => text.to_str().expect("UTF-8").to_owned(),
                    other => panic!("{key} holds strings, not {other:?}"),
                })
                .collect(),
            other => panic!("{key} is a list, not {other:?}: {:?}", self.section),
        }
    }

    pub(crate) fn unconfirmed(&self) -> bool {
        self.get("fault_end_unconfirmed") == Some(&Value::Bool(true))
    }

    pub(crate) fn abort(&self) -> Option<String> {
        match self.get("abort") {
            Some(Value::Null) | None => None,
            Some(_) => Some(self.text("abort")),
        }
    }

    pub(crate) fn count(&self, call: &str) -> usize {
        self.calls.iter().filter(|made| *made == call).count()
    }

    pub(crate) fn times(&self, call: &str) -> Vec<f64> {
        self.per_call
            .iter()
            .find(|(made, _, _)| made == call)
            .map(|(_, times, _)| times.clone())
            .unwrap_or_default()
    }

    pub(crate) fn limits(&self, call: &str) -> Vec<Duration> {
        self.per_call
            .iter()
            .find(|(made, _, _)| made == call)
            .map(|(_, _, limits)| limits.clone())
            .unwrap_or_default()
    }

    pub(crate) fn during(&self) -> &[String] {
        &self.calls[self.cleanup_from..]
    }

    pub(crate) fn behind_run(&self) -> &[String] {
        &self.calls[self.phase_from..self.cleanup_from]
    }

    pub(crate) fn stops_named_listed_or_acknowledged(&self) {
        let acknowledged = self.acknowledged.as_deref();
        for (at, id) in &self.seen.stops {
            let listed = self
                .seen
                .listed
                .iter()
                .any(|(when, one)| when < at && one == id);
            assert!(
                acknowledged == Some(id.as_str()) || listed,
                "the stop of {id} names neither the acknowledged start nor an entry listed before it"
            );
        }
    }

    pub(crate) fn before(&self, call: &str, first: &str) -> usize {
        let end = self
            .calls
            .iter()
            .position(|made| made == first)
            .expect("the call was made");
        self.calls[..end]
            .iter()
            .filter(|made| *made == call)
            .count()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Complete,
    Finish,
    Abandoned,
    Neither,
}

pub(crate) struct Run {
    pub(crate) phase: Phase,
    pub(crate) plan: Plan,
    pub(crate) lane: LanePlan,
    pub(crate) aws: Aws,
    pub(crate) closing: Option<Closing>,
    pub(crate) signal: Option<(&'static str, usize, &'static Delivered)>,
    pub(crate) armed: bool,
    pub(crate) late: Option<Signal>,
    pub(crate) lose: bool,
    pub(crate) twice: bool,
}

impl Default for Run {
    fn default() -> Self {
        Self {
            phase: Phase::Complete,
            plan: Plan::default(),
            lane: LanePlan::default(),
            aws: Aws::default(),
            closing: None,
            signal: None,
            armed: false,
            late: None,
            lose: false,
            twice: false,
        }
    }
}

impl Scene {
    pub(crate) fn cleaned(&mut self, run: Run) -> Cleaned {
        self.cleaned_with(run, |_, _| {})
    }

    pub(crate) fn cleaned_with(
        &mut self,
        run: Run,
        between: impl FnOnce(&Episode<'_, Case>, &Clock),
    ) -> Cleaned {
        let mut between = Some(between);
        let _ = self.plane.clock.clone().patient();
        let closing = run.closing.unwrap_or_else(|| Closing::of(&run.lane));
        let handle = self.close(closing);
        if let Some((_, _, delivered)) = run.signal {
            self.signals = Some(delivered);
        }
        let mut fis = self.fis(run.plan, run.lane);
        fis.signal = run.signal;
        let (seen, service) = run.aws.service(self.plane.clock.clone());
        fis.service = Some(service);
        for _ in 0..2 {
            self.plane.judges.answer(Judged::Reasons(Vec::new()));
        }
        fis.lane.before(&mut self.plane.clock.clone());
        let highest = self
            .events()
            .iter()
            .filter_map(|event| match super::member(event, &["ordinal"]) {
                Value::Integer(ordinal) => ordinal.to_string().parse::<u64>().ok(),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        let now = self.plane.clock.now() as f64 / 1e9;
        self.ready_at(now + 0.01, highest + 1);
        let clock = self.plane.clock.clone();
        let mut cleaned = self.with_episode(|episode, plane, record| {
            let episode = episode.expect("the episode is built");
            let mut stage = Stage {
                plane,
                fis: &mut fis,
            };
            let ran = episode.run(&mut stage, &Disk, record).err();
            let mut interrupted = matches!(ran, Some(Stopped::Failed(Failure::Interrupted(_))));
            let phase_from = stage.fis.log.len();
            let acknowledged = ran.is_none() && episode.experiment_id().is_some();
            let completed = match run.phase {
                Phase::Complete if acknowledged => {
                    Some(episode.complete(&mut stage, &Disk, record))
                }
                Phase::Finish if acknowledged => {
                    Some(episode.finish(&mut stage, &Disk, record, false))
                }
                Phase::Abandoned if acknowledged => {
                    let watched = episode.watch(&mut stage, &Disk, record);
                    if let Some(between) = between.take() {
                        between(episode, &clock);
                    }
                    Some(watched.and_then(|()| episode.finish(&mut stage, &Disk, record, true)))
                }
                _ => None,
            };
            interrupted |= matches!(completed, Some(Err(Failure::Interrupted(_))));
            if let Some(between) = between.take() {
                between(episode, &clock);
            }
            if run.lose {
                handle.lose_at(seconds(clock.now()));
            }
            let cleanup_from = stage.fis.log.len();
            let quiet = Delivered::new();
            if let Some(signal) = run.late {
                quiet.deliver(signal);
            }
            let mut unarmed = Record::new(&quiet);
            let cleaned = if run.armed {
                record.arm();
                episode.cleanup(&mut stage, &Disk, record, interrupted)
            } else {
                episode.cleanup(&mut stage, &Disk, &mut unarmed, interrupted)
            };
            let pending = unarmed.pending();
            let again = run.twice.then(|| {
                let (from, before) = (stage.fis.log.len(), section(episode));
                let again = episode.cleanup(&mut stage, &Disk, &mut unarmed, interrupted);
                let unchanged = stage.fis.log.len() == from && section(episode) == before;
                (again, unchanged)
            });
            Cleaned {
                section: section(episode),
                ran,
                completed,
                cleaned,
                calls: Vec::new(),
                stopped: Vec::new(),
                deleted: Vec::new(),
                seen: Seen::default(),
                run_deadline: episode.deadlines().run(),
                terminal: episode.terminal(),
                restoration: episode.restoration(),
                pending,
                again,
                per_call: Vec::new(),
                phase_from,
                cleanup_from,
                acknowledged: episode
                    .experiment_id()
                    .map(|id| id.to_str().expect("UTF-8").to_owned()),
            }
        });
        cleaned.calls = fis.calls();
        cleaned.stopped = fis.sent("stop-experiment", "--id");
        cleaned.deleted = fis.sent("delete-experiment-template", "--id");
        cleaned.seen = seen.borrow().clone();
        let mut names: Vec<String> = cleaned.calls.clone();
        names.dedup();
        for name in names {
            if cleaned.per_call.iter().any(|(made, _, _)| *made == name) {
                continue;
            }
            let times = fis
                .log_times(&name)
                .iter()
                .map(|at| *at as f64 / 1e9)
                .collect();
            cleaned
                .per_call
                .push((name.clone(), times, fis.limits(&name)));
        }
        cleaned
    }
}
