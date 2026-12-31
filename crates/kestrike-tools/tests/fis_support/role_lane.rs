use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use kestrike_tools::hardware_host::{Observer, System, git_revision, mappings_facts};
use kestrike_tools::hardware_lane::OBSERVED;
use kestrike_tools::host_stop::{Delivered, Record};
use kestrike_tools::json::{self, Integer, Object, Text, Value};
use kestrike_tools::python::hexdigest;

use super::lane_shape::{case_arguments, envelope};
use super::role::{append, exists, read, write};
use super::role_aws::{get, now, number, object, sleep, string, truthy};

static READY: AtomicBool = AtomicBool::new(false);
static HOLD_BEFORE_READY: AtomicBool = AtomicBool::new(false);

fn on_terminate() {
    let action = || {
        let held = READY.load(Ordering::SeqCst) || HOLD_BEFORE_READY.load(Ordering::SeqCst);
        // SAFETY: `_exit` is async-signal-safe and takes the exit code by value.
        unsafe { libc::_exit(if held { 4 } else { 1 }) }
    };
    // SAFETY: `action` calls only `AtomicBool::load` and `_exit`, which are async-signal-safe.
    unsafe { signal_hook::low_level::register(libc::SIGTERM, action) }
        .expect("the SIGTERM handler is registered");
}

struct Lane<'a> {
    state: PathBuf,
    plan: Value,
    args: &'a [String],
    err: &'a mut dyn Write,
    clocks: System,
    delivered: &'static Delivered,
}

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

impl Lane<'_> {
    fn at(&self, name: &str) -> PathBuf {
        self.state.join(name)
    }

    fn plan(&self, key: &str) -> Option<&Value> {
        get(&self.plan, key)
    }

    fn value(&self, flag: &str) -> &str {
        let at = self
            .args
            .iter()
            .position(|arg| arg == flag)
            .expect("the lane names the flag");
        &self.args[at + 1]
    }

    fn abandoned(&self) -> bool {
        let mark = PathBuf::from(variable("KESTRIKE_FIS_ABANDONED").expect("the abandon mark"));
        mark.exists() && !truthy(self.plan("ignore_abandon"))
    }

    fn receipt_line(&mut self, receipt: &Path) {
        writeln!(self.err, "receipt: {}", receipt.display()).expect("the receipt line is written");
    }

    /// The four names by which a receipt is the receipt of this launch: the lane's `--profile`,
    /// `--role` and `--episode`, and the revision Git names for the checkout. The controller
    /// takes a verdict from an uncredited receipt only under these four.
    fn launch(&self) -> Vec<(&'static str, Value)> {
        let environ: Vec<_> = std::env::vars_os().collect();
        let revision = git_revision(&super::tree(), &environ).expect("git names the revision");
        vec![
            ("profile", string(self.value("--profile"))),
            ("role", string(self.value("--role"))),
            ("episode", string(self.value("--episode"))),
            ("revision", string(&revision)),
        ]
    }

    fn settle(&mut self) -> ! {
        let receipt = self.at("lane-receipt.json");
        if let Some(Value::String(text)) = self.plan("receipt_text") {
            write(&receipt, &text.to_string());
        } else {
            let failed = truthy(self.plan("failed_before_abandon"));
            let summary = if failed {
                "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 9 filtered out; finished in 1.00s"
            } else {
                "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 1.00s"
            };
            let case = object(vec![
                ("id", string("case")),
                (
                    "exit",
                    Value::Integer(if failed { 101u64 } else { 0 }.into()),
                ),
                ("summary", Value::Array(vec![string(summary)])),
            ]);
            let mut hardware = self.launch();
            hardware.extend([
                ("credited", Value::Bool(false)),
                ("first_failure", string("case lacks witnesses")),
                ("cases", Value::Array(vec![case])),
            ]);
            let hardware = object(hardware);
            write(&receipt, &json::line(&object(vec![("hardware", hardware)])));
        }
        write(&self.at("done"), "");
        write(&self.at("settled"), "");
        self.receipt_line(&receipt);
        let _ = self.err.flush();
        std::process::exit(1);
    }

    fn observer(&self, role: &str) -> Observer {
        Observer::new(
            OsStr::new(self.value("--observer")),
            OsStr::new(self.value("--episode")),
            Text::from(self.value("--profile")),
            Text::from(role),
            Duration::from_secs(5),
        )
    }

    fn append(&mut self, observer: &Observer, kind: &str, fields: Object) -> Value {
        let mut record = Record::new(self.delivered);
        let event = observer
            .append(&mut self.clocks, &mut record, kind, fields)
            .expect("the event is appended");
        event.map_or(Value::Null, Value::Object)
    }

    fn frontier(&mut self, observer: &Observer) -> Object {
        let mut record = Record::new(self.delivered);
        let events = observer
            .events(&mut self.clocks, &mut record)
            .expect("the observer log reads");
        let profile = string(self.value("--profile"));
        let role = string(self.value("--role"));
        let mut after = Object::new();
        for event in &events {
            let named = get(event, "role")
                .cloned()
                .expect("an event names its role");
            if get(event, "profile") == Some(&profile) && named != role {
                let Value::String(named) = named else {
                    panic!("a role is a string");
                };
                let ordinal = get(event, "ordinal").cloned().expect("an event's ordinal");
                after.insert(named, ordinal);
            }
        }
        after
    }

    fn observed(&mut self, observer: &Observer, name: &str) -> Value {
        let after = self.frontier(observer);
        let mut fields = Object::new();
        fields.insert("name", string(name));
        fields.insert("detail", string(""));
        fields.insert("case", string("case"));
        fields.insert("after", Value::Object(after));
        self.append(observer, "observed", fields)
    }

    fn wait_out(&mut self, seconds: f64, step: f64) {
        let until = Instant::now() + Duration::from_secs_f64(seconds.max(0.0));
        while Instant::now() < until {
            if self.abandoned() {
                self.settle();
            }
            sleep(step);
        }
    }
}

fn holds_reservation() -> bool {
    fs::read_dir("/proc/self/fd")
        .expect("the descriptors list")
        .filter_map(|entry| fs::read_link(entry.ok()?.path()).ok())
        .any(|target| target.to_string_lossy().ends_with("custody/fis.lock"))
}

fn lock_targets() -> Vec<String> {
    fs::read_dir("/proc/self/fd")
        .expect("the descriptors list")
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let target = fs::read_link(entry.path()).ok()?;
            let target = target.to_string_lossy().into_owned();
            if !target.ends_with("fis.lock") {
                return None;
            }
            let info = Path::new("/proc/self/fdinfo").join(entry.file_name());
            let info = fs::read_to_string(&info).unwrap_or_default();
            let exclusive = info.lines().any(|line| {
                line.starts_with("lock:") && line.contains(" FLOCK ") && line.contains(" WRITE ")
            });
            Some(format!(
                "{target}\t{}",
                if exclusive { "exclusive" } else { "unlocked" }
            ))
        })
        .collect()
}

pub(crate) fn lane(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let state = PathBuf::from(std::env::var_os("FAKE_STATE").expect("the case names FAKE_STATE"));
    let plan = json::parse(&read(&state.join("lane.json"))).expect("the plan is JSON");
    HOLD_BEFORE_READY.store(truthy(get(&plan, "hold_before_ready")), Ordering::SeqCst);
    on_terminate();
    if let Some(bytes) =
        get(&plan, "chatter_bytes").filter(|bytes| kestrike_tools::python::truthy(bytes))
    {
        let chatter = "x".repeat(number(Some(bytes)) as usize);
        writeln!(out, "{chatter}").expect("the chatter is written");
        out.flush().expect("the chatter is flushed");
    }
    let held = if holds_reservation() { "True" } else { "False" };
    write(&state.join("lane-holds-reservation"), held);
    write(&state.join("lane-locks.log"), &lock_targets().join("\n"));
    let delivered: &'static Delivered = Box::leak(Box::new(Delivered::new()));
    let mut lane = Lane {
        state,
        plan,
        args,
        err,
        clocks: System,
        delivered,
    };
    lane.run()
}

impl Lane<'_> {
    fn run(&mut self) -> i32 {
        write(
            &self.at("lane-ran"),
            &variable("KESTRIKE_FIS_TIMEOUT_US").unwrap_or_default(),
        );
        let launched = format!("{}/{}\n", self.value("--profile"), self.value("--role"));
        append(&self.at("launches.log"), &launched);
        let deadline = variable("KESTRIKE_FIS_DEADLINE_SECONDS").unwrap_or_default();
        write(&self.at("lane-deadline"), &deadline);
        let observer = self.observer(self.value("--role"));
        if truthy(self.plan("no_ready")) {
            return 1;
        }
        let mut relayed = Vec::new();
        for name in self.names("pre_observe") {
            relayed.push(self.observed(&observer, &name));
        }
        sleep(number(self.plan("ready_after_seconds")));
        let begun = Instant::now();
        while truthy(self.plan("ready_after_describe")) && !exists(&self.at("waiting-describe")) {
            if self.abandoned() {
                self.settle();
            }
            if begun.elapsed() > Duration::from_secs(20) {
                return 3;
            }
            sleep(0.02);
        }
        if let Some(setup) = self.plan("setup_after_describe").cloned() {
            let begun = Instant::now();
            while !exists(&self.at("waiting-describe")) && begun.elapsed() < Duration::from_secs(20)
            {
                sleep(0.02);
            }
            sleep(number(Some(&setup)));
            write(&self.at("setup-ended"), &now().to_string());
        }
        let mut fields = Object::new();
        fields.insert("case", string("case"));
        self.append(&observer, "ready", fields);
        READY.store(true, Ordering::SeqCst);
        if truthy(self.plan("exit_after_ready")) {
            return 1;
        }
        if truthy(self.plan("die_after_ready")) {
            kill_self();
        }
        let begun = Instant::now();
        let on_started = truthy(self.plan("observe_on_started"));
        let started_mark = PathBuf::from(variable("KESTRIKE_FIS_STARTED").expect("the start mark"));
        loop {
            let started = if on_started {
                exists(&self.at("started"))
            } else {
                started_mark.exists()
            };
            if started {
                break;
            }
            if self.abandoned() {
                self.settle();
            }
            if exists(&self.at("exit-case")) {
                return 1;
            }
            if begun.elapsed() > Duration::from_secs(60) {
                return 3;
            }
            sleep(0.05);
        }
        if on_started {
            sleep(0.2);
        }
        let other = self.observer("other");
        for name in self.names("foreign_observe") {
            let mut fields = Object::new();
            fields.insert("name", string(&name));
            fields.insert("detail", string(""));
            fields.insert("after", Value::Object(Object::new()));
            fields.insert("case", string("other-case"));
            self.append(&other, "observed", fields);
        }
        self.wait_out(number(self.plan("linger_seconds")), 0.02);
        let after_end = match self.plan("after_end") {
            Some(_) => self.names("after_end"),
            None => vec!["restored".to_owned()],
        };
        for name in self.names("observe") {
            if after_end.contains(&name) {
                let ended = PathBuf::from(variable("KESTRIKE_FIS_ENDED").expect("the end mark"));
                let begun = Instant::now();
                while !ended.exists() && begun.elapsed() < Duration::from_secs(20) {
                    if self.abandoned() {
                        self.settle();
                    }
                    sleep(0.05);
                }
                if ended.exists() {
                    let samples = self.at("status-samples");
                    let seen = if exists(&samples) {
                        read(&samples)
                    } else {
                        "0".to_owned()
                    };
                    write(&self.at("lane-saw-ended-after-status-samples"), &seen);
                }
            }
            if let Some(wait) = self
                .plan("after_started_seconds")
                .and_then(|waits| get(waits, &name))
                .map(|wait| number(Some(wait)))
            {
                let begun: f64 = read(&self.at("started"))
                    .trim()
                    .parse()
                    .expect("the start's time");
                while now() - begun < wait {
                    sleep(0.02);
                }
            }
            relayed.push(self.observed(&observer, &name));
            let pause = self
                .plan("seconds")
                .map_or(0.2, |seconds| number(Some(seconds)));
            self.wait_out(pause, 0.02);
        }
        self.receipt(relayed)
    }

    fn names(&self, key: &str) -> Vec<String> {
        match self.plan(key) {
            Some(Value::Array(names)) => names
                .iter()
                .map(|name| match name {
                    Value::String(name) => name.to_string(),
                    other => panic!("a name, not {other:?}"),
                })
                .collect(),
            _ => Vec::new(),
        }
    }
}

fn kill_self() -> ! {
    let pid = libc::pid_t::try_from(std::process::id()).expect("a process id fits");
    // SAFETY: `pid` is this process's own id, so SIGKILL reaches this process alone.
    unsafe { libc::kill(pid, libc::SIGKILL) };
    unreachable!("SIGKILL ends the process");
}

impl Lane<'_> {
    fn receipt(&mut self, relayed: Vec<Value>) -> i32 {
        let receipt = self.at("lane-receipt.json");
        let failed = truthy(self.plan("failed"));
        let summary = if failed {
            "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 9 filtered out; finished in 1.00s"
        } else {
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 1.00s"
        };
        let manifest_path = PathBuf::from(self.value("--manifest"));
        let text = fs::read(&manifest_path).expect("the hardware manifest reads");
        let manifest = json::parse(std::str::from_utf8(&text).expect("UTF-8")).expect("JSON");
        let lane_profile = get(
            get(&manifest, "profiles").expect("profiles"),
            self.value("--profile"),
        )
        .expect("the lane's profile")
        .clone();
        let row = variable("KESTRIKE_HARDWARE_PLATFORM").expect("the platform row");
        let approved = get(get(&manifest, "platforms").expect("platforms"), &row)
            .expect("the platform row")
            .clone();
        let roles = get(&lane_profile, "roles").expect("roles");
        let declared = match get(get(roles, self.value("--role")).expect("the role"), "cases") {
            Some(Value::Array(cases)) => cases.first().cloned().expect("a case"),
            other => panic!("a role's cases, not {other:?}"),
        };
        let executable = self.at("kestrike-fake").display().to_string();
        let mut inputs = Object::new();
        if let Some(Value::Array(names)) = get(&declared, "inputs") {
            for name in names {
                let Value::String(name) = name else {
                    panic!("an input's name");
                };
                if let Some(value) = std::env::var_os(name.to_string()) {
                    inputs.insert(name.clone(), Value::String(Text::from_os(&value)));
                }
            }
        }
        let mappings = match inputs.get("KESTRIKE_MAPPINGS") {
            Some(Value::String(path)) => {
                mappings_facts(&path.to_os().expect("a path")).map_or(Value::Null, Value::Object)
            }
            _ => Value::Null,
        };
        // The stand-in's case leaves the mappings file as it stood, so the digest a lane reads behind
        // the case is the one these facts hold.
        let mappings_after = get(&mappings, "sha256").cloned().unwrap_or(Value::Null);
        let id = get(&declared, "id").cloned().expect("the case's id");
        let Value::String(id_text) = &id else {
            panic!("a case's id is a string");
        };
        let mut command = vec![string(&executable)];
        command.extend(
            case_arguments(&id_text.to_string())
                .iter()
                .map(|word| string(word)),
        );
        let mut witnesses = Object::new();
        if let Some(Value::Array(names)) = get(&declared, "witnesses") {
            for name in names {
                let Value::String(name) = name else {
                    panic!("a witness's name");
                };
                witnesses.insert(name.clone(), Value::Integer(1u64.into()));
            }
        }
        let mut case = Object::new();
        case.insert("id", id.clone());
        case.insert("listed", Value::Integer(1u64.into()));
        case.insert("ignored", Value::Integer(1u64.into()));
        case.insert("executed", Value::Integer(1u64.into()));
        case.insert("seconds", Value::Float(1.0));
        case.insert("command", Value::Array(command));
        case.insert("inputs", Value::Object(inputs));
        case.insert("mappings", mappings);
        case.insert("mappings_after", mappings_after);
        case.insert("witness_counts", Value::Object(witnesses));
        case.insert("missing_witnesses", Value::Array(Vec::new()));
        case.insert("observed", Value::Array(relayed));
        if truthy(self.plan("aborted")) {
            case.insert(
                "exit",
                Value::Integer(Integer::from_digits(true, "6").expect("-6")),
            );
            case.insert("summary", Value::Array(Vec::new()));
        } else {
            case.insert(
                "exit",
                Value::Integer(if failed { 101u64 } else { 0 }.into()),
            );
            case.insert("summary", Value::Array(vec![string(summary)]));
        }
        if let Some(Value::Object(changes)) = self.plan("case") {
            for (key, value) in changes.iter() {
                case.insert(key.clone(), value.clone());
            }
        }
        let mut platform = Object::new();
        platform.insert("row", string(&row));
        if let Value::Object(members) = &approved {
            for (key, value) in members.iter() {
                platform.insert(key.clone(), value.clone());
            }
        }
        let declared_envelope = get(&approved, "envelope").expect("the row's envelope");
        let mut host = Object::new();
        for field in OBSERVED {
            host.insert(
                field,
                get(declared_envelope, field)
                    .cloned()
                    .expect("an envelope field"),
            );
        }
        host.insert(
            "machine",
            get(&approved, "machine")
                .cloned()
                .expect("the row's machine"),
        );
        let mut hardware = Object::new();
        let mut members = self.launch();
        members.extend([
            ("manifest_sha256", string(&hexdigest(&text))),
            ("platform", Value::Object(platform)),
            ("host", Value::Object(host)),
            ("dirty", Value::Bool(false)),
            ("untracked", Value::Array(Vec::new())),
            ("artifacts", string("artifacts")),
            (
                "toolchain",
                object(vec![
                    ("rustc", string("rustc 1.99.0 (fake)")),
                    ("cargo", string("cargo 1.99.0 (fake)")),
                ]),
            ),
            ("dependencies", Value::Array(vec![string("libc 0.2.0")])),
            ("build_environment", Value::Object(Object::new())),
            (
                "executable",
                object(vec![
                    ("path", string(&executable)),
                    ("sha256", string(&"0".repeat(64))),
                ]),
            ),
            ("attempts_allowed", Value::Integer(1u64.into())),
            ("retries", Value::Integer(0u64.into())),
            (
                "credited",
                self.plan("credited").cloned().unwrap_or(Value::Bool(true)),
            ),
            (
                "first_failure",
                self.plan("first_failure").cloned().unwrap_or(Value::Null),
            ),
            (
                "cases",
                self.plan("cases")
                    .cloned()
                    .unwrap_or_else(|| Value::Array(vec![Value::Object(case)])),
            ),
        ]);
        for (key, value) in members {
            hardware.insert(key, value);
        }
        if let Some(Value::Object(changes)) = self.plan("receipt") {
            for (key, value) in changes.iter() {
                hardware.insert(key.clone(), value.clone());
            }
        }
        for name in self.names("drop") {
            hardware.remove(&name).expect("the dropped member stands");
        }
        let written = match self.plan("receipt_text") {
            Some(Value::String(text)) if !text.is_empty() => text.to_string(),
            _ => json::line(&object(vec![
                ("envelope", envelope()),
                ("hardware", Value::Object(hardware)),
            ])),
        };
        write(&receipt, &written);
        if let Some(Value::String(corrupt)) = self.plan("corrupt_manifest") {
            write(&manifest_path, &corrupt.to_string());
        }
        write(&self.at("done"), "");
        if !truthy(self.plan("no_receipt")) {
            self.receipt_line(&receipt);
        }
        number(self.plan("exit")) as i32
    }
}
