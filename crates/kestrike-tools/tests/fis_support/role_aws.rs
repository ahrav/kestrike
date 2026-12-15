use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kestrike_tools::json::{self, Object, Text, Value};

use super::role::{append, exists, read, taken, write};

use super::role::taken as taken_once;

pub(crate) fn get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(object) => object.get(key),
        _ => None,
    }
}

pub(crate) fn number(value: Option<&Value>) -> f64 {
    match value {
        Some(Value::Integer(whole)) => whole.to_string().parse().expect("a plan's number"),
        Some(Value::Float(real)) => *real,
        Some(Value::Bool(flag)) => f64::from(u8::from(*flag)),
        _ => 0.0,
    }
}

pub(crate) fn truthy(value: Option<&Value>) -> bool {
    value.is_some_and(kestrike_tools::python::truthy)
}

pub(crate) fn string(value: &str) -> Value {
    Value::String(Text::from(value))
}

pub(crate) fn object(members: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

pub(crate) fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock reads past the epoch")
        .as_secs_f64()
}

pub(crate) fn sleep(seconds: f64) {
    if seconds > 0.0 {
        thread::sleep(Duration::from_secs_f64(seconds));
    }
}

fn after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let at = args.iter().position(|arg| arg == flag)?;
    Some(args.get(at + 1).expect("a flag takes a value").as_str())
}

fn armed(state: &Path) -> Vec<PathBuf> {
    let custody = state.join("custody");
    if !custody.is_dir() {
        return Vec::new();
    }
    fs::read_dir(&custody)
        .expect("the custody directory lists")
        .map(|entry| entry.expect("the entry reads").path())
        .filter(|path| {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned());
            name.is_some_and(|name| name.starts_with("fis-") && name.ends_with(".json"))
        })
        .collect()
}

fn custody_text(marker: &Path) -> String {
    match get(
        &json::parse(&read(marker)).expect("a marker is JSON"),
        "custody",
    ) {
        Some(Value::String(text)) => text.to_string(),
        other => panic!("a marker names its custody, not {other:?}"),
    }
}

fn ready(state: &Path) -> bool {
    let observer = state.join("observer");
    let Ok(entries) = fs::read_dir(&observer) else {
        return false;
    };
    entries
        .map(|entry| entry.expect("the entry reads").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "jsonl")
        })
        .any(|path| {
            fs::read_to_string(path)
                .unwrap_or_default()
                .contains("\"kind\": \"ready\"")
        })
}

fn reply(out: &mut dyn Write, value: &Value) {
    writeln!(out, "{}", json::line(value)).expect("the reply is written");
}

fn tags_of(state: &Path) -> Value {
    let log = state.join("start-tags.log");
    let tags: Vec<String> = if exists(&log) {
        read(&log).split_whitespace().map(str::to_owned).collect()
    } else {
        Vec::new()
    };
    match tags.first().and_then(|tag| tag.split_once('=')) {
        Some((key, value)) => object(vec![(key, string(value))]),
        None => Value::Object(Object::new()),
    }
}

/// `signal_parent` reads the process id in the state's file `signal-target` and sends `signal` to
/// the target once if the parent PID check matches, then waits until the parent PID changes or the
/// fixture's limit passes. The file `signal-sent` records `sent` or `withheld`, and `signal_parent`
/// writes `sent` before it calls `kill`, whose failure fails the role. It returns `false` when it
/// sent the signal and the parent PID then changed, and `true` otherwise.
fn signal_parent(state: &Path, signal: libc::c_int) -> bool {
    let target: libc::pid_t = read(&state.join("signal-target"))
        .trim()
        .parse()
        .expect("the case names a process id");
    // SAFETY: `getppid` takes no argument and always succeeds.
    let parent = || unsafe { libc::getppid() };
    if parent() != target {
        write(&state.join("signal-sent"), "withheld");
        return true;
    }
    write(&state.join("signal-sent"), "sent");
    // SAFETY: `kill` takes both integer arguments by value.
    let sent = unsafe { libc::kill(target, signal) };
    assert_eq!(sent, 0, "{}", std::io::Error::last_os_error());
    let held = Instant::now() + super::process::LIMIT;
    while parent() == target && Instant::now() < held {
        sleep(0.02);
    }
    parent() == target
}

pub(crate) fn aws(args: &[String], out: &mut dyn Write) -> i32 {
    let state = PathBuf::from(std::env::var_os("FAKE_STATE").expect("the case names FAKE_STATE"));
    let plan = json::parse(&read(&state.join("aws.json"))).expect("the plan is JSON");
    append(
        &state.join("calls.log"),
        &format!("{}\n", args[..2.min(args.len())].join(" ")),
    );
    append(
        &state.join("requests.log"),
        &format!("{}\n", args.join(" ")),
    );
    let attempts = std::env::var("AWS_MAX_ATTEMPTS").unwrap_or_else(|_| "-".to_owned());
    append(
        &state.join("attempts.log"),
        &format!("{}={attempts}\n", args[1]),
    );
    let (service, verb) = (args[0].as_str(), args[1].as_str());
    if after(args, "--client-token").is_some_and(|token| token.chars().count() > 64) {
        return 254;
    }
    if let Some(seconds) = get(&plan, "hang").and_then(|hang| get(hang, verb)) {
        sleep(number(Some(seconds)));
    }
    if let Some(signal) = get(&plan, "signal_parent").and_then(|signals| get(signals, verb))
        && !signal_parent(&state, number(Some(signal)) as libc::c_int)
    {
        return 0;
    }
    if let Some(seconds) = get(&plan, "hang_after_start").and_then(|hang| get(hang, verb))
        && exists(&state.join("starts"))
    {
        sleep(number(Some(seconds)));
    }
    let mut call = Call {
        state: &state,
        plan: &plan,
        args,
        out,
    };
    match (service, verb) {
        ("ec2", "describe-volumes") => call.describe(),
        ("fis", "create-experiment-template") => call.create(),
        ("fis", "start-experiment") => call.start(),
        ("fis", "get-experiment") => call.experiment(),
        ("fis", "stop-experiment") => call.stop(),
        ("fis", "list-experiments") => call.list(),
        ("fis", "list-experiment-templates") => call.templates(),
        ("fis", "delete-experiment-template") => call.delete(),
        ("ec2", "describe-volume-status") => call.status(),
        _ => 2,
    }
}

struct Call<'a> {
    state: &'a Path,
    plan: &'a Value,
    args: &'a [String],
    out: &'a mut dyn Write,
}

impl Call<'_> {
    fn at(&self, name: &str) -> PathBuf {
        self.state.join(name)
    }

    fn plan(&self, key: &str) -> Option<&Value> {
        get(self.plan, key)
    }

    fn whole(&self, key: &str) -> f64 {
        number(self.plan(key))
    }

    fn describe(&mut self) -> i32 {
        let taken = taken(&self.at("describes"));
        let count = taken as f64;
        if count == self.whole("exit_case_at_describe")
            && self.plan("exit_case_at_describe").is_some()
        {
            write(&self.at("exit-case"), "");
            sleep(1.0);
        }
        let mappings = || PathBuf::from(std::env::var_os("KESTRIKE_MAPPINGS").expect("mappings"));
        if self.plan("unmap_at_describe").is_some() && count == self.whole("unmap_at_describe") {
            write(&mappings(), "");
        }
        if self.plan("unlink_mappings_at_describe").is_some()
            && count == self.whole("unlink_mappings_at_describe")
        {
            fs::remove_file(mappings()).expect("the mappings are unlinked");
        }
        if self.plan("plant_marker_symlink_at_describe").is_some()
            && count == self.whole("plant_marker_symlink_at_describe")
        {
            let _ = fs::create_dir(self.at("custody"));
            write(&self.at("elsewhere-marker"), "kept");
            std::os::unix::fs::symlink(
                self.at("elsewhere-marker"),
                self.at("custody").join("fis-e1.json"),
            )
            .expect("the marker's link is planted");
        }
        let from = self
            .plan("volumes_later_from")
            .map_or(2.0, |from| number(Some(from)));
        let later = self.plan("volumes_later").is_some() && count >= from;
        let mut volumes = if later {
            self.plan("volumes_later").cloned()
        } else {
            self.plan("volumes").cloned()
        }
        .expect("the plan holds volumes");
        if let Some(phases) = self.plan("volumes_in").cloned() {
            let phase = if exists(&self.at("starts")) {
                "started"
            } else if exists(&self.at("creates")) {
                "created"
            } else if ready(self.state) {
                "ready"
            } else if exists(&self.at("lane-ran")) {
                "waiting"
            } else {
                "before"
            };
            append(&self.at("describe-phases.log"), &format!("{phase}\n"));
            let waited = read(&self.at("describe-phases.log"))
                .split_whitespace()
                .filter(|logged| *logged == "waiting")
                .count() as f64;
            let waiting_from = self
                .plan("waiting_from")
                .map_or(1.0, |from| number(Some(from)));
            let planted = phase != "waiting" || waited >= waiting_from;
            if planted && phase == "waiting" {
                write(&self.at("waiting-describe"), "");
                let held = Instant::now() + Duration::from_secs(20);
                while truthy(self.plan("hold_waiting"))
                    && !ready(self.state)
                    && Instant::now() < held
                {
                    sleep(0.02);
                }
                if truthy(self.plan("hold_waiting")) {
                    let line = if ready(self.state) {
                        "ready\n"
                    } else {
                        "unready\n"
                    };
                    append(&self.at("describe-holds.log"), line);
                }
            }
            let answer = if planted {
                get(&phases, phase)
                    .cloned()
                    .unwrap_or_else(|| volumes.clone())
            } else {
                volumes.clone()
            };
            if answer == string("fail") {
                return 255;
            }
            if let Some(raw) = get(&answer, "raw") {
                let shown = match raw {
                    Value::String(text) => text.to_string(),
                    other => json::line(other),
                };
                writeln!(self.out, "{shown}").expect("the reply is written");
                return 0;
            }
            let answer = if let Value::Object(_) = answer {
                sleep(number(get(&answer, "hang")));
                volumes.clone()
            } else {
                answer
            };
            append(&self.at("describe-replies.log"), &format!("{phase}\n"));
            volumes = answer;
        }
        reply(self.out, &object(vec![("Volumes", volumes)]));
        0
    }

    fn armed_at(&self, count: &str, text: &str) {
        let armed = armed(self.state);
        write(&self.at(count), &armed.len().to_string());
        if let Some(first) = armed.first() {
            write(&self.at(text), &custody_text(first));
        }
    }

    fn create(&mut self) -> i32 {
        self.armed_at("armed-at-create", "armed-text-at-create");
        let input = after(self.args, "--cli-input-json").expect("the creation names its input");
        write(&self.at("template.json"), input);
        let token = after(self.args, "--client-token").unwrap_or("-");
        append(&self.at("create-tokens.log"), &format!("{token}\n"));
        let taken = taken(&self.at("creates")) as f64;
        if taken <= self.whole("create_lost") {
            return 255;
        }
        let id = if taken <= self.whole("create_bad_id") {
            Value::Integer(7u64.into())
        } else {
            string("EXT1")
        };
        reply(
            self.out,
            &object(vec![("experimentTemplate", object(vec![("id", id)]))]),
        );
        0
    }

    fn start(&mut self) -> i32 {
        self.armed_at("armed-at-start", "armed-text");
        if self
            .plan("start")
            .is_some_and(|start| !kestrike_tools::python::truthy(start))
        {
            return 254;
        }
        let token = after(self.args, "--client-token").unwrap_or("-");
        append(&self.at("start-tokens.log"), &format!("{token}\n"));
        let tags = after(self.args, "--tags").unwrap_or("-");
        append(&self.at("start-tags.log"), &format!("{tags}\n"));
        let taken = taken(&self.at("starts")) as f64;
        if !exists(&self.at("started")) {
            write(&self.at("started"), &now().to_string());
        }
        if taken <= self.whole("start_lost") {
            return 255;
        }
        let id = if taken <= self.whole("start_bad_id") {
            Value::Integer(7u64.into())
        } else {
            string("EXP1")
        };
        reply(
            self.out,
            &object(vec![("experiment", object(vec![("id", id)]))]),
        );
        0
    }

    fn observed_timeout(&self) -> bool {
        let Ok(entries) = fs::read_dir(self.at("observer")) else {
            return false;
        };
        entries
            .map(|entry| entry.expect("the entry reads").path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "jsonl")
            })
            .any(|path| {
                fs::read_to_string(path)
                    .unwrap_or_default()
                    .contains("\"name\": \"timeout\"")
            })
    }

    fn stopped_since(&self) -> Option<f64> {
        let stopped = self.at("stopped");
        exists(&stopped).then(|| read(&stopped).trim().parse().unwrap_or(0.0))
    }

    fn experiment(&mut self) -> i32 {
        if after(self.args, "--id") == Some("EXP0") {
            let running = || object(vec![("status", string("running"))]);
            let fault = object(vec![("state", running())]);
            let experiment = object(vec![
                ("id", string("EXP0")),
                ("state", running()),
                ("actions", object(vec![("fault", fault)])),
            ]);
            reply(self.out, &object(vec![("experiment", experiment)]));
            return 0;
        }
        let started: f64 = read(&self.at("started"))
            .trim()
            .parse()
            .expect("the start's time");
        let taken = taken(&self.at("gets")) as f64;
        if taken <= self.whole("raw_first_gets") {
            let raw = self.plan("get_raw").expect("the plan holds get_raw");
            let shown = match raw {
                Value::String(text) => text.to_string(),
                other => json::line(other),
            };
            writeln!(self.out, "{shown}").expect("the reply is written");
            return 0;
        }
        if taken <= self.whole("lost_first_gets") {
            return 255;
        }
        let lost = self.plan("lost").cloned();
        if lost == Some(string("watch")) || lost == Some(string("final")) && now() - started > 0.5 {
            return 255;
        }
        if lost == Some(string("after_stop"))
            && exists(&self.at("stopped"))
            && taken_once(&self.at("gets-after-stop")) > 1
        {
            return 255;
        }
        if truthy(self.plan("flaky")) && !exists(&self.at("flaked")) {
            write(&self.at("flaked"), "");
            return 255;
        }
        let ran = now() - started;
        let mut duration = self
            .plan("run_seconds")
            .map(|seconds| number(Some(seconds)));
        if truthy(self.plan("terminal_on_timeout")) && self.observed_timeout() {
            duration = Some(0.0);
        }
        let shape_of =
            || json::parse(&read(&self.at("template.json"))).expect("the template is JSON");
        let duration = duration.unwrap_or_else(|| {
            let template = shape_of();
            let parameters = get(&template, "actions")
                .and_then(|actions| get(actions, "fault"))
                .and_then(|fault| get(fault, "parameters"))
                .and_then(|parameters| get(parameters, "duration"));
            let Some(Value::String(text)) = parameters else {
                panic!("the template names its duration");
            };
            let text = text.to_string();
            text[2..text.len() - 1]
                .parse()
                .expect("the duration's seconds")
        });
        let alarm = self
            .plan("alarm_at_seconds")
            .map(|alarm| number(Some(alarm)));
        let mut duration = duration;
        if let Some(alarm) = alarm
            && ran > alarm
            && !exists(&self.at("stopped"))
        {
            write(&self.at("alarmed"), "");
            duration = alarm;
        }
        let stopping = self.whole("stopping_seconds");
        let ended = self
            .stopped_since()
            .is_some_and(|stopped| now() - stopped >= stopping);
        let lag = self.whole("terminal_lag_seconds");
        let done = exists(&self.at("done"))
            && !truthy(self.plan("stop_refused"))
            && !truthy(self.plan("stop_lost"));
        let alarmed = || exists(&self.at("alarmed")) && ran > alarm.expect("an alarm") + lag;
        let status = if ended || alarmed() {
            string("stopped")
        } else if ran > duration + lag || done {
            self.plan("final")
                .cloned()
                .unwrap_or_else(|| string("completed"))
        } else if ran < self.whole("initiating_seconds") {
            string("initiating")
        } else {
            string("running")
        };
        let terminal = status == string("completed") || status == string("stopped");
        let partial =
            truthy(self.plan("partial")) || truthy(self.plan("partial_on_terminal")) && terminal;
        let action = if partial {
            "failed"
        } else if status == string("initiating") {
            "pending"
        } else if status == string("running") && ran <= duration + self.whole("action_lag_seconds")
        {
            "running"
        } else {
            "completed"
        };
        let shape = if exists(&self.at("template.json")) {
            shape_of()
        } else {
            Value::Object(Object::new())
        };
        let mut fault = match get(&shape, "actions").and_then(|actions| get(actions, "fault")) {
            Some(Value::Object(fault)) => fault.clone(),
            _ => Object::new(),
        };
        fault.insert("state", object(vec![("status", string(action))]));
        let mutated = match self.plan("mutated") {
            Some(Value::Object(mutated)) => mutated.clone(),
            _ => Object::new(),
        };
        let mut later = Vec::new();
        for (field, value) in mutated.iter() {
            match field.to_string().as_str() {
                "actionId" => fault.insert("actionId", value.clone()),
                "parameters" => {
                    let mut parameters = match fault.get("parameters") {
                        Some(Value::Object(parameters)) => parameters.clone(),
                        _ => Object::new(),
                    };
                    if let Value::Object(changes) = value {
                        for (key, changed) in changes.iter() {
                            parameters.insert(key.clone(), changed.clone());
                        }
                    }
                    fault.insert("parameters", Value::Object(parameters));
                }
                _ => later.push((field.clone(), value.clone())),
            }
        }
        let member = |key: &str, default: Value| get(&shape, key).cloned().unwrap_or(default);
        let mut experiment = Object::new();
        experiment.insert("id", string("EXP1"));
        experiment.insert("state", object(vec![("status", status)]));
        experiment.insert("startTime", string("t0"));
        experiment.insert("endTime", string("t1"));
        experiment.insert("actions", object(vec![("fault", Value::Object(fault))]));
        experiment.insert("targets", member("targets", Value::Object(Object::new())));
        experiment.insert("roleArn", member("roleArn", Value::Null));
        experiment.insert(
            "stopConditions",
            member("stopConditions", Value::Array(Vec::new())),
        );
        for (field, value) in later {
            if field.to_str() == Some("resourceArns") {
                let mut volumes =
                    match get(&shape, "targets").and_then(|targets| get(targets, "Volumes")) {
                        Some(Value::Object(volumes)) => volumes.clone(),
                        _ => panic!("the template names its volumes"),
                    };
                volumes.insert("resourceArns", value);
                experiment.insert("targets", object(vec![("Volumes", Value::Object(volumes))]));
            } else {
                experiment.insert(field, value);
            }
        }
        reply(
            self.out,
            &object(vec![("experiment", Value::Object(experiment))]),
        );
        0
    }

    fn stop(&mut self) -> i32 {
        let asked = taken(&self.at("stop-calls")) as f64;
        let id = after(self.args, "--id").expect("the stop names its experiment");
        append(&self.at("stopped-ids.log"), &format!("{id}\n"));
        if truthy(self.plan("stop_refused"))
            || exists(&self.at("alarmed"))
            || asked <= self.whole("stop_refusals")
        {
            return 254;
        }
        if id == "EXP0" {
            return 254;
        }
        write(&self.at("stopped"), &now().to_string());
        if truthy(self.plan("stop_lost")) {
            return 255;
        }
        reply(
            self.out,
            &object(vec![("experiment", object(vec![("id", string("EXP1"))]))]),
        );
        0
    }

    fn entry(id: &str, status: Value, tags: Value) -> Value {
        object(vec![
            ("id", string(id)),
            ("state", object(vec![("status", status)])),
            ("tags", tags),
        ])
    }

    fn list(&mut self) -> i32 {
        let taken = taken(&self.at("listings")) as f64;
        let deleted = exists(&self.at("template-deleted"));
        let pages = if deleted {
            self.plan("experiment_pages")
        } else {
            self.plan("discovery_pages")
        };
        if let Some(pages) = pages.cloned() {
            return self.page(&pages);
        }
        if truthy(self.plan("listed_malformed")) && deleted {
            let malformed = object(vec![(
                "experiments",
                Value::Array(vec![object(vec![(
                    "state",
                    object(vec![("status", string("completed"))]),
                )])]),
            )]);
            reply(self.out, &malformed);
            return 0;
        }
        if taken <= self.whole("list_failures") {
            return 255;
        }
        if taken <= self.whole("list_empty_first") {
            reply(
                self.out,
                &object(vec![("experiments", Value::Array(Vec::new()))]),
            );
            return 0;
        }
        let listed = self
            .plan("listed_status")
            .cloned()
            .unwrap_or_else(|| string("running"));
        let own = tags_of(self.state);
        let mut experiments = if exists(&self.at("started")) {
            vec![Self::entry("EXP1", listed, own)]
        } else {
            Vec::new()
        };
        let another = || object(vec![("request", string("another"))]);
        if truthy(self.plan("listed_twins")) && !experiments.is_empty() {
            experiments.insert(0, Self::entry("EXP0", string("running"), another()));
        }
        if let Some(twin) = self.plan("listed_twin_after_deletion")
            && kestrike_tools::python::truthy(twin)
            && deleted
        {
            let status = match twin {
                Value::String(_) => twin.clone(),
                _ => string("running"),
            };
            experiments.insert(0, Self::entry("EXP0", status, another()));
        }
        if truthy(self.plan("listed_without_own")) {
            experiments.retain(|found| get(found, "id") != Some(&string("EXP1")));
        }
        if truthy(self.plan("listed_foreign_only")) {
            experiments = vec![Self::entry("EXP0", string("completed"), another())];
        }
        reply(
            self.out,
            &object(vec![("experiments", Value::Array(experiments))]),
        );
        0
    }

    fn page(&mut self, pages: &Value) -> i32 {
        let flags = [("--next-token", "next"), ("--starting-token", "cli_next")];
        let given = flags
            .iter()
            .find(|(flag, _)| self.args.iter().any(|arg| arg == flag));
        let token = given.map_or("", |(flag, _)| after(self.args, flag).expect("a token"));
        let shown = if token.is_empty() { "-" } else { token };
        append(&self.at("page-tokens.log"), &format!("{shown}\n"));
        append(&self.at("page-times.log"), &format!("{}\n", now()));
        let Value::Object(listed) = pages else {
            panic!("the plan's pages are an object");
        };
        if let Some((_, key)) = given
            && listed
                .iter()
                .all(|(_, page)| get(page, key) != Some(&string(token)))
        {
            return 252;
        }
        let page = listed.get(token).expect("the plan holds the page").clone();
        sleep(number(get(&page, "sleep")));
        if truthy(get(&page, "fail")) {
            return 255;
        }
        if truthy(get(&page, "malformed")) {
            let malformed = object(vec![(
                "experiments",
                Value::Array(vec![object(vec![(
                    "state",
                    object(vec![("status", string("completed"))]),
                )])]),
            )]);
            reply(self.out, &malformed);
            return 0;
        }
        let own = tags_of(self.state);
        let own_status = get(&page, "own_status")
            .cloned()
            .unwrap_or_else(|| string("completed"));
        let entries = |name: &str| match name {
            "own" => Self::entry("EXP1", own_status.clone(), own.clone()),
            "twin" => Self::entry("EXP2", string("running"), own.clone()),
            "foreign" => Self::entry(
                "EXP0",
                string("running"),
                object(vec![("request", string("another"))]),
            ),
            other => panic!("no listed entry {other}"),
        };
        let named = match get(&page, "experiments") {
            Some(Value::Array(names)) => names.clone(),
            _ => Vec::new(),
        };
        let experiments = named
            .iter()
            .map(|name| match name {
                Value::String(name) => entries(&name.to_string()),
                other => panic!("an entry's name, not {other:?}"),
            })
            .collect();
        let mut listing = Object::new();
        listing.insert("experiments", Value::Array(experiments));
        if let Some(next) = get(&page, "next") {
            listing.insert("nextToken", next.clone());
        }
        if let Some(next) = get(&page, "cli_next") {
            listing.insert("NextToken", next.clone());
        }
        reply(self.out, &Value::Object(listing));
        0
    }

    fn templates(&mut self) -> i32 {
        let taken = taken(&self.at("template-listings")) as f64;
        if taken <= self.whole("list_templates_lost") {
            return 255;
        }
        let exists_now = exists(&self.at("template.json"))
            && !exists(&self.at("template-deleted"))
            && taken > self.whole("template_visible_after_listings");
        let tags = if exists_now {
            let template = json::parse(&read(&self.at("template.json"))).expect("the template");
            get(&template, "tags")
                .cloned()
                .expect("the template holds its tags")
        } else {
            Value::Object(Object::new())
        };
        let mut templates = if exists_now {
            vec![object(vec![("id", string("EXT1")), ("tags", tags.clone())])]
        } else {
            Vec::new()
        };
        if truthy(self.plan("stale_template")) {
            let episode = get(&tags, "episode")
                .cloned()
                .unwrap_or_else(|| string("e1"));
            let stale = object(vec![("episode", episode), ("request", string("earlier"))]);
            templates.insert(0, object(vec![("id", string("EXT0")), ("tags", stale)]));
        }
        let mut listing = Object::new();
        listing.insert("experimentTemplates", Value::Array(templates));
        let other = || {
            Value::Array(vec![object(vec![
                ("id", string("EXT0")),
                ("tags", Value::Object(Object::new())),
            ])])
        };
        if truthy(self.plan("templates_paged")) {
            listing = Object::new();
            listing.insert("experimentTemplates", other());
            listing.insert("nextToken", string("more"));
        }
        if truthy(self.plan("templates_cli_paged")) {
            listing = Object::new();
            listing.insert("experimentTemplates", other());
            listing.insert("NextToken", string("more"));
        }
        if let Some(Value::Object(tokens)) = self.plan("templates_tokens") {
            for (key, value) in tokens.iter() {
                listing.insert(key.clone(), value.clone());
            }
        }
        reply(self.out, &Value::Object(listing));
        0
    }

    fn delete(&mut self) -> i32 {
        let taken = taken(&self.at("deletes")) as f64;
        let id = after(self.args, "--id").expect("the deletion names its template");
        append(&self.at("deleted-ids.log"), &format!("{id}\n"));
        if exists(&self.at("template-deleted")) {
            return 254;
        }
        if taken <= self.whole("delete_failures") {
            return 255;
        }
        write(&self.at("template-deleted"), "");
        if truthy(self.plan("delete_lost")) {
            return 255;
        }
        reply(
            self.out,
            &object(vec![(
                "experimentTemplate",
                object(vec![("id", string("EXT1"))]),
            )]),
        );
        0
    }

    fn status(&mut self) -> i32 {
        let taken = taken(&self.at("status-samples")) as f64;
        let status = if taken <= self.whole("impaired_samples") {
            string("impaired")
        } else {
            self.plan("volume_status")
                .cloned()
                .unwrap_or_else(|| string("ok"))
        };
        if let Some(raw) = self.plan("status_raw") {
            let shown = match raw {
                Value::String(text) => text.to_string(),
                other => json::line(other),
            };
            writeln!(self.out, "{shown}").expect("the reply is written");
            return 0;
        }
        let requested = after(self.args, "--volume-ids").map_or(Value::Null, string);
        let statuses = if truthy(self.plan("no_status")) {
            Vec::new()
        } else {
            let volume = self.plan("status_volume").cloned().unwrap_or(requested);
            vec![object(vec![
                ("VolumeId", volume),
                ("VolumeStatus", object(vec![("Status", status)])),
            ])]
        };
        reply(
            self.out,
            &object(vec![("VolumeStatuses", Value::Array(statuses))]),
        );
        0
    }
}
