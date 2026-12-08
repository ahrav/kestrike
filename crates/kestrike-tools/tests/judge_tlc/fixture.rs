//! The fixture builds a valid evidence directory for a `pr` or `scheduled` run from the checkout at
//! the run: the registry `verification/tlc/expected.json`, the runner's cases from
//! [`tla_check::cases`] and the committed models under `tla/`. [`Fixture`] holds each file of the
//! directory in a field. After a case changes a field, [`Fixture::write`] updates the directory to
//! match the fields, and [`ran`] runs the tool on the directory.
//!
//! Each completing case's `tlc.log` reports the registry's pinned distinct-state count and one coverage
//! section for each action of the case's `coverage`, or `Tick`; `put`'s `CBegin` section also lists the
//! span 2:1-2:3 of `tla/Lifecycle.tla` with 0. Each violation's log reports 7 distinct states and a
//! trace: the initial state, a step of the first mutated action of a kill case, then a step of the
//! case's declared last action where it declares one. `exclude-keeps-binding`'s log carries a coverage
//! report between its trace and its summary.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, DirBuilder, File};
use std::io::Read;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::judge_tlc::{REGISTRY, digests, model_digests, read_json};
use kestrike_tools::python::{self, hexdigest};
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::text::Text;
use kestrike_tools::tla_check::{self, Case};

use crate::restart::waitable;
use crate::scratch_support::scratch_root;

pub(crate) const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds one run of a child.
pub(crate) const WITHIN: Duration = Duration::from_secs(120);
/// The jar path the identity record and the recorded command name.
pub(crate) const JAR: &str = "/opt/tlc/tla2tools.jar";
pub(crate) const REVISION: &str = "0000000000000000000000000000000000000000";
pub(crate) const REPORT_OPEN: &str = "The coverage statistics at 2026-11-20 08:18:21 (see \
     https://explain.tlapl.us/module-coverage-statistics for how to interpret the following \
     statistics).\n";
pub(crate) const REPORT_END: &str = "End of statistics.\n";
/// TLC opens the trace of an invariant, action-property or deadlock violation with `TRACE`, and that of
/// a temporal-property violation with `COUNTEREXAMPLE`.
pub(crate) const TRACE: &str = "Error: The behavior up to this point is:";
pub(crate) const COUNTEREXAMPLE: &str =
    "Error: The following behavior constitutes a counter-example:";
/// The files of the evidence directory's top that [`Fixture::write`] writes, and the judge's two
/// outputs, which [`Fixture::write`] removes.
const TOP_FILES: [&str; 8] = [
    "report.json",
    "receipt.json",
    "identity.json",
    "pins.txt",
    "tlc.argv",
    "tlc.exit",
    "tlc.txt",
    "results.json",
];
/// The entries of the checkout a scratch top copies: the registry, the models, and the committed files
/// a receipt binds.
const TOP_ENTRIES: [&str; 5] = [
    "verification/tlc/expected.json",
    "tla",
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
];

/// [`checkout`] reads the registry, the cases, the committed models and each case's retained inputs
/// once for the test process.
pub(crate) struct Checkout {
    pub(crate) top: PathBuf,
    pub(crate) registry: Value,
    pub(crate) cases: Vec<Case>,
    /// The identity record's `models`: each committed model's name with its SHA-256.
    pub(crate) models: Value,
    /// The committed `.tla` files by name, with their bytes.
    pub(crate) committed: BTreeMap<String, Vec<u8>>,
    /// The bytes the runner leaves in each case's directory, by case and file name: each committed
    /// model, the case's target with its mutation applied, and `model.cfg`.
    retained: BTreeMap<String, BTreeMap<String, Vec<u8>>>,
    /// The SHA-256 of each file of `retained`, as the object a result records.
    recorded: BTreeMap<String, Value>,
    /// The first action of each kill case's mutated-action set.
    steps: BTreeMap<String, String>,
}

pub(crate) fn checkout() -> &'static Checkout {
    static READ: OnceLock<Checkout> = OnceLock::new();
    READ.get_or_init(read_checkout)
}

/// `top` panics where `CARGO_MANIFEST_DIR/../..` does not resolve.
pub(crate) fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

fn read_checkout() -> Checkout {
    let top = top();
    let (registry, _) = read_json(&top, Path::new(REGISTRY)).expect("the registry reads");
    let cases = tla_check::cases();
    let held = model_digests(&top).expect("the committed models read");
    let models = digests(&held);
    let committed: BTreeMap<String, Vec<u8>> = held
        .iter()
        .map(|model| (model.name.to_string(), model.bytes.clone()))
        .filter(|(name, _)| name.ends_with(".tla"))
        .collect();
    let source = top.join("tla");
    let mut retained = BTreeMap::new();
    let mut recorded = BTreeMap::new();
    let mut steps = BTreeMap::new();
    for case in &cases {
        let mut files = committed.clone();
        if let Some((anchor, replacement)) = &case.mutation {
            let target = String::from_utf8(committed[&case.target].clone()).expect("UTF-8");
            files.insert(
                case.target.clone(),
                target.replace(anchor.as_str(), replacement).into_bytes(),
            );
        }
        let configuration =
            tla_check::configuration(case, &source).expect("the configuration generates");
        files.insert("model.cfg".to_owned(), configuration.into_bytes());
        let mut digest = Object::new();
        for (name, bytes) in &files {
            digest.insert(name.as_str(), text(&hexdigest(bytes)));
        }
        recorded.insert(case.name.clone(), Value::Object(digest));
        retained.insert(case.name.clone(), files);
        if killed(case) {
            let basis = tla_check::kill_basis(case, &source).expect("the kill basis derives");
            let first = match basis.get("actions") {
                Some(Value::Array(actions)) => python::str_of(&actions[0]).to_string(),
                other => panic!("{}'s kill basis lists {other:?}", case.name),
            };
            steps.insert(case.name.clone(), first);
        }
    }
    Checkout {
        top,
        registry,
        cases,
        models,
        committed,
        retained,
        recorded,
        steps,
    }
}

/// `killed` returns `true` for a mutation case whose outcome names the property it violates.
pub(crate) fn killed(case: &Case) -> bool {
    tla_check::killing(case)
        .expect("the case's outcome reads")
        .is_some()
}

pub(crate) fn completes(case: &Case) -> bool {
    tla_check::completes(case).expect("the case's outcome has an exit status")
}

impl Checkout {
    /// `tier` lists matching cases in runner order.
    pub(crate) fn tier(&self, tier: &str) -> Vec<&Case> {
        self.cases.iter().filter(|case| case.tier == tier).collect()
    }

    pub(crate) fn names(&self, tier: &str) -> Vec<String> {
        let names: BTreeSet<String> = self
            .tier(tier)
            .iter()
            .map(|case| case.name.clone())
            .collect();
        names.into_iter().collect()
    }

    pub(crate) fn case(&self, name: &str) -> &Case {
        self.cases
            .iter()
            .find(|case| case.name == name)
            .unwrap_or_else(|| panic!("the runner holds the case {name}"))
    }

    /// `pinned` is the `distinct` count the registry pins on the completing case `name`.
    pub(crate) fn pinned(&self, name: &str) -> u64 {
        let pin = member(member(&self.registry, "cases"), name);
        python::str_of(member(pin, "distinct"))
            .to_string()
            .parse()
            .expect("the registry pins a count")
    }

    /// `retained` is a fresh copy of the bytes the runner leaves in case `name`'s directory.
    pub(crate) fn retained(&self, name: &str) -> BTreeMap<String, Vec<u8>> {
        self.retained[name].clone()
    }

    /// `step` is the action of the kill case `name`'s healthy log's step 2.
    pub(crate) fn step(&self, name: &str) -> &str {
        &self.steps[name]
    }
}

/// `tlc_log` places `case.expected` first and the state-count summary last. A completing case's log
/// holds a coverage report between them; another case's holds a trace, with a coverage report behind it
/// for `exclude-keeps-binding`.
fn tlc_log(checkout: &Checkout, case: &Case, states: &[String; 2]) -> String {
    let mut body = String::new();
    if completes(case) {
        let module = case.target.trim_end_matches(".tla");
        body.push_str(REPORT_OPEN);
        let tick = ["Tick".to_owned()];
        let actions = if case.coverage.is_empty() {
            &tick[..]
        } else {
            &case.coverage[..]
        };
        for action in actions {
            body.push_str(&format!(
                "<{action} line 1, col 1 to line 1, col 2 of module {module}>: 3:5\n\
                 \x20 line 1, col 1 to line 1, col 4 of module {module}: 2\n"
            ));
            if case.name == "put" && action == "CBegin" {
                body.push_str("  line 2, col 1 to line 2, col 3 of module Lifecycle: 0\n");
            }
        }
        body.push_str(REPORT_END);
    } else {
        let temporal = case.expected.starts_with("Error: Temporal property");
        let heading = if temporal { COUNTEREXAMPLE } else { TRACE };
        body.push_str(&format!("{heading}\nState 1: <Initial predicate>\n"));
        if let Some(action) = checkout.steps.get(&case.name) {
            body.push_str(&format!(
                "State 2: <{action}(1,\"x\") line 1, col 1 to line 1, col 2 of module M>\n"
            ));
        }
        if let Some(last) = case.ends.first() {
            let number = if killed(case) { 3 } else { 2 };
            body.push_str(&format!(
                "State {number}: <{last}(1) line 1, col 1 to line 1, col 2 of module M>\n"
            ));
        }
        if case.name == "exclude-keeps-binding" {
            body.push_str(REPORT_OPEN);
            body.push_str(
                "<Exclude line 1, col 1 to line 1, col 2 of module Recovery>: 3:5\n  \
                 line 1, col 1 to line 1, col 4 of module Recovery: 2\n",
            );
            body.push_str(REPORT_END);
        }
    }
    format!(
        "{}\n{body}{} states generated, {} distinct states found, 0 states left on queue.\n",
        case.expected, states[0], states[1]
    )
}

/// `result` returns the case's result record and a map of `sany.log` and `tlc.log` to their bytes.
fn result(checkout: &Checkout, case: &Case) -> (Value, BTreeMap<String, Vec<u8>>) {
    let mut command = vec!["java", "tlc2.TLC", "-coverage", "1"];
    if case.liveness {
        command.extend(["-lncheck", "final"]);
    }
    let root = format!("{}.tla", case.module);
    command.extend(["-config", "model.cfg", root.as_str()]);
    let sany = format!(
        "Parsing file /evidence/{0}.tla\nSemantic processing of module {0}\n",
        case.module
    );
    let states = if completes(case) {
        let pinned = checkout.pinned(&case.name);
        [(pinned + 3).to_string(), pinned.to_string()]
    } else {
        ["10".to_owned(), "7".to_owned()]
    };
    let tlc = tlc_log(checkout, case, &states);
    let status = tla_check::exit_status(&case.expected).expect("the outcome has an exit status");
    let coverage: Vec<&str> = case.coverage.iter().map(String::as_str).collect();
    let result = object(vec![
        ("case", text(&case.name)),
        ("tier", text(&case.tier)),
        ("expected", text(&case.expected)),
        ("returncode", int(u64::from(status))),
        ("coverage", texts(&coverage)),
        ("liveness", Value::Bool(case.liveness)),
        ("seconds", Value::Float(1.0)),
        ("command", texts(&command)),
        ("states", texts(&[&states[0], &states[1]])),
        ("inputs", checkout.recorded[&case.name].clone()),
        (
            "logs",
            object(vec![
                ("sany.log", text(&hexdigest(sany.as_bytes()))),
                ("tlc.log", text(&hexdigest(tlc.as_bytes()))),
            ]),
        ),
    ]);
    let logs = BTreeMap::from([
        ("sany.log".to_owned(), sany.into_bytes()),
        ("tlc.log".to_owned(), tlc.into_bytes()),
    ]);
    (result, logs)
}

/// A scratch directory of mode 0700 that holds an evidence directory and any scratch tops; drop
/// removes its tree.
pub(crate) struct Fixture {
    root: PathBuf,
    /// The top the tool starts on: the checkout's, or a scratch top of [`Fixture::scratch_top`].
    pub(crate) top: PathBuf,
    pub(crate) evidence: PathBuf,
    pub(crate) profile: String,
    /// `identity.json`'s record.
    pub(crate) identity: Value,
    /// `tlc.argv`'s words, which [`Fixture::write`] writes only for `Some`.
    pub(crate) argv: Option<Vec<String>>,
    /// `tlc.exit`'s number.
    pub(crate) exit: i64,
    /// `results.json`'s `jar_sha256`.
    pub(crate) jar_sha: Value,
    /// `results.json`'s `runtime`.
    pub(crate) runtime: Value,
    /// `results.json`'s `results`, by case name in the order of the list.
    pub(crate) results: Vec<(String, Value)>,
    /// The bytes of each case's `sany.log` and `tlc.log`.
    pub(crate) logs: BTreeMap<String, BTreeMap<String, Vec<u8>>>,
    /// The bytes of each case's retained inputs.
    pub(crate) inputs: BTreeMap<String, BTreeMap<String, Vec<u8>>>,
    /// The bytes each file below `tlc/` held at the last write, by case and file name.
    written: BTreeMap<(String, String), Vec<u8>>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    /// `new` makes the scratch directory and its empty `evidence`, and holds the healthy `pr` run in
    /// memory.
    pub(crate) fn new() -> Self {
        let parent = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        let root = make_temp_dir("judge-tlc-", &parent).expect("the scratch directory is made");
        let evidence = root.join("evidence");
        DirBuilder::new()
            .mode(0o700)
            .create(&evidence)
            .expect("the evidence directory is made");
        let mut fixture = Self {
            root,
            top: checkout().top.clone(),
            evidence,
            profile: String::new(),
            identity: Value::Null,
            argv: None,
            exit: 0,
            jar_sha: Value::Null,
            runtime: Value::Null,
            results: Vec::new(),
            logs: BTreeMap::new(),
            inputs: BTreeMap::new(),
            written: BTreeMap::new(),
        };
        fixture.reset();
        fixture
    }

    /// `reset` restores the checkout's top and the healthy `pr` run's data, and keeps `root`, `evidence`
    /// and `written`.
    pub(crate) fn reset(&mut self) {
        let checkout = checkout();
        self.top = checkout.top.clone();
        let registry = &checkout.registry;
        let version = python::str_of(member(member(registry, "java"), "version"));
        let reported = format!("openjdk version \"{version}\" 2026-08-18 LTS");
        let jar = member(registry, "jar");
        self.identity = object(vec![
            (
                "java",
                object(vec![
                    ("path", text("/opt/jdk/bin/java")),
                    ("version", text(&reported)),
                    (
                        "install",
                        object(vec![
                            (
                                "sha256",
                                member(member(registry, "java"), "install").clone(),
                            ),
                            ("files", int(249)),
                        ]),
                    ),
                ]),
            ),
            (
                "jar",
                object(vec![
                    ("path", text(JAR)),
                    ("sha256", member(jar, "sha256").clone()),
                    ("version", member(jar, "version").clone()),
                ]),
            ),
            ("models", checkout.models.clone()),
        ]);
        let workers = python::str_of(member(registry, "workers")).to_string();
        let output = self
            .evidence
            .join("tlc")
            .to_str()
            .expect("UTF-8")
            .to_owned();
        self.argv = Some(
            [
                "/usr/bin/python3",
                "tla/check.py",
                "--jar",
                JAR,
                "--workers",
                &workers,
                "--tier",
                "pr",
                "--output",
                &output,
            ]
            .map(str::to_owned)
            .to_vec(),
        );
        self.profile = "pr".to_owned();
        self.exit = 0;
        self.jar_sha = member(jar, "sha256").clone();
        self.runtime = text(&format!("{reported}\n"));
        self.results.clear();
        self.logs.clear();
        self.inputs.clear();
        for case in checkout.tier("pr") {
            self.add(case);
        }
    }

    /// `add` sets the case's healthy result, logs and retained inputs; a new result goes last in
    /// `results`.
    pub(crate) fn add(&mut self, case: &Case) {
        let (result, logs) = result(checkout(), case);
        match self.results.iter_mut().find(|(name, _)| *name == case.name) {
            Some((_, held)) => *held = result,
            None => self.results.push((case.name.clone(), result)),
        }
        self.logs.insert(case.name.clone(), logs);
        self.inputs
            .insert(case.name.clone(), checkout().retained(&case.name));
    }

    pub(crate) fn scheduled(&mut self) {
        self.profile = "scheduled".to_owned();
        let argv = self.argv.as_mut().expect("the fixture records a command");
        let at = argv
            .iter()
            .position(|word| word == "--tier")
            .expect("--tier");
        argv[at + 1] = "scheduled".to_owned();
        for case in checkout().tier("scheduled") {
            self.add(case);
        }
    }

    /// `result` is case `name`'s result; it panics where `results` holds none.
    pub(crate) fn result(&mut self, name: &str) -> &mut Value {
        self.results
            .iter_mut()
            .find(|(held, _)| held == name)
            .map(|(_, result)| result)
            .unwrap_or_else(|| panic!("the fixture holds a result of {name}"))
    }

    pub(crate) fn remove_result(&mut self, name: &str) {
        self.results.retain(|(held, _)| held != name);
    }

    /// `rewrite` changes case `name`'s log `log` and binds the result's digest to the changed bytes.
    pub(crate) fn rewrite(&mut self, name: &str, log: &str, change: impl FnOnce(&str) -> String) {
        let held = &self.logs[name][log];
        let changed = change(std::str::from_utf8(held).expect("the log is UTF-8"));
        self.rebind(name, log, changed.into_bytes());
    }

    pub(crate) fn rebind(&mut self, name: &str, log: &str, bytes: Vec<u8>) {
        let digest = text(&hexdigest(&bytes));
        put(member_mut(self.result(name), "logs"), log, digest);
        self.logs
            .get_mut(name)
            .expect("the case has logs")
            .insert(log.to_owned(), bytes);
    }

    /// `log` panics where the case or the log is missing or its bytes are not UTF-8.
    pub(crate) fn log(&self, name: &str, log: &str) -> String {
        String::from_utf8(self.logs[name][log].clone()).expect("the log is UTF-8")
    }

    /// `write` removes each file tracked in `written` whose case and file name are absent from both
    /// `logs` and `inputs`, writes each file of `logs` and `inputs` whose bytes differ from those
    /// `written` holds for it, then clears [`TOP_FILES`] and writes the top-level evidence files.
    pub(crate) fn write(&mut self) {
        let mut declared: BTreeMap<(String, String), &Vec<u8>> = BTreeMap::new();
        for (name, files) in self.logs.iter().chain(self.inputs.iter()) {
            for (file, bytes) in files {
                declared.insert((name.clone(), file.clone()), bytes);
            }
        }
        let tlc = self.evidence.join("tlc");
        let stale: Vec<(String, String)> = self
            .written
            .keys()
            .filter(|key| !declared.contains_key(*key))
            .cloned()
            .collect();
        for (name, file) in stale {
            cleared(&tlc.join(&name).join(&file));
            self.written.remove(&(name, file));
        }
        for ((name, file), bytes) in declared {
            let key = (name, file);
            if self.written.get(&key) != Some(bytes) {
                let directory = tlc.join(&key.0);
                fs::create_dir_all(&directory).expect("the case's directory is made");
                cleared(&directory.join(&key.1));
                fs::write(directory.join(&key.1), bytes).expect("the file is written");
                self.written.insert(key, bytes.clone());
            }
        }
        for name in TOP_FILES {
            cleared(&self.evidence.join(name));
        }
        let file = |name: &str, bytes: &[u8]| {
            fs::write(self.evidence.join(name), bytes).expect("the evidence file is written");
        };
        file("identity.json", json::line(&self.identity).as_bytes());
        file("pins.txt", b"- tla2tools.jar\n");
        if let Some(argv) = &self.argv {
            file("tlc.argv", format!("{}\n", argv.join("\n")).as_bytes());
        }
        file("tlc.exit", format!("{}\n", self.exit).as_bytes());
        let output = self
            .argv
            .as_ref()
            .and_then(|argv| argv.get(9))
            .map_or("", String::as_str);
        let printed = format!("Evidence: {output}\nAll expected outcomes verified.\n");
        file("tlc.txt", printed.as_bytes());
        let results = object(vec![
            ("jar_sha256", self.jar_sha.clone()),
            ("runtime", self.runtime.clone()),
            (
                "results",
                Value::Array(
                    self.results
                        .iter()
                        .map(|(_, result)| result.clone())
                        .collect(),
                ),
            ),
        ]);
        file("results.json", json::line(&results).as_bytes());
    }

    /// `scratch_top` copies [`TOP_ENTRIES`] of the checkout into a new top `<root>/<name>`, writes there
    /// the registry that `change` makes of the checkout's, and returns the top's path.
    pub(crate) fn scratch_top(&self, name: &str, change: impl FnOnce(&mut Value)) -> PathBuf {
        let mut registry = checkout().registry.clone();
        change(&mut registry);
        self.scratch_top_text(name, &json::line(&registry))
    }

    /// `scratch_top_text` is [`Fixture::scratch_top`] with the registry file's text `registry`.
    pub(crate) fn scratch_top_text(&self, name: &str, registry: &str) -> PathBuf {
        let top = self.root.join(name);
        for entry in TOP_ENTRIES {
            copied(&checkout().top.join(entry), &top.join(entry));
        }
        fs::write(top.join(REGISTRY), registry).expect("the registry copy is written");
        top
    }

    /// `scratch` is the path `<root>/<name>`, which the fixture's drop removes with its root.
    pub(crate) fn scratch(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    pub(crate) fn command(&self, words: &[OsString]) -> Command {
        let mut command = Command::new(BINARY);
        command.arg(&self.top).arg("judge-tlc").args(words);
        command
    }

    pub(crate) fn words(&self, word: &str) -> Vec<OsString> {
        self.words_at(word, &self.evidence)
    }

    pub(crate) fn words_at(&self, word: &str, evidence: &Path) -> Vec<OsString> {
        [word, "--profile", &self.profile, "--evidence"]
            .map(OsString::from)
            .into_iter()
            .chain([evidence.as_os_str().to_owned()])
            .chain(["--revision", REVISION].map(OsString::from))
            .collect()
    }

    pub(crate) fn judge(&mut self) -> Judged {
        self.write();
        self.judged()
    }

    /// `judged` runs `judge` on the evidence as it stands and returns the run with the report and the
    /// receipt it wrote. It asserts that the exit is the report's code and that standard output is the
    /// report read back, one line with sorted keys.
    pub(crate) fn judged(&self) -> Judged {
        let ran = ran(&mut self.command(&self.words("judge")));
        let report = read(&self.evidence.join("report.json"));
        let receipt = read(&self.evidence.join("receipt.json"));
        let code = python::str_of(member(&report, "code")).to_string();
        assert_eq!(ran.code.map(|code| code.to_string()), Some(code), "{ran}");
        assert_eq!(ran.out(), json::line_sorted(&report) + "\n", "{ran}");
        Judged {
            ran,
            report,
            receipt,
        }
    }

    pub(crate) fn refused(&mut self, code: u64, words: &str) -> Judged {
        self.write();
        let judged = self.judged();
        judged.refused(code, words);
        judged
    }
}

pub(crate) struct Judged {
    pub(crate) ran: Ran,
    pub(crate) report: Value,
    pub(crate) receipt: Value,
}

/// One row of a table of refusals: its label, the edit of the healthy fixture, and the code and the
/// words of the refusal.
pub(crate) type Row<'a> = (&'a str, &'a dyn Fn(&mut Fixture), u64, String);

/// `refused_rows` reuses one fixture, resets it before each row's edit, and checks the row's refusal
/// with [`Judged::refused`].
pub(crate) fn refused_rows(rows: &[Row<'_>]) {
    let mut fixture = Fixture::new();
    for (label, edit, code, words) in rows {
        eprintln!("row: {label}");
        fixture.reset();
        edit(&mut fixture);
        fixture.refused(*code, words);
    }
}

impl Judged {
    /// `refused` asserts the report's code `code` and a reason that holds `words`, a report without
    /// `unreached` or `unreached_read`, a receipt with `executed: []` and `executions: 0`, and standard
    /// error `judge-tlc: <reason>` on one line.
    pub(crate) fn refused(&self, code: u64, words: &str) {
        let reason = self.reason();
        assert_eq!(member(&self.report, "code"), &int(code), "{reason}");
        assert!(reason.contains(words), "{reason:?} holds {words:?}");
        for absent in ["unreached", "unreached_read"] {
            assert_eq!(get(&self.report, absent), None, "{absent}");
        }
        assert_eq!(member(&self.receipt, "executed"), &Value::Array(Vec::new()));
        assert_eq!(member(&self.receipt, "executions"), &int(0));
        assert_eq!(self.ran.err(), format!("judge-tlc: {reason}\n"));
    }

    pub(crate) fn reason(&self) -> String {
        python::str_of(member(&self.report, "reason")).to_string()
    }
}

/// A child's exit code, `None` where it ended by a signal, and the bytes of its piped streams.
pub(crate) struct Ran {
    pub(crate) code: Option<i32>,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

impl Ran {
    pub(crate) fn out(&self) -> String {
        String::from_utf8(self.stdout.clone()).expect("standard output is UTF-8")
    }

    pub(crate) fn err(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

impl std::fmt::Display for Ran {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "exit {:?}; standard error {:?}", self.code, self.err())
    }
}

/// `ran` starts `command` with standard input on `/dev/null` and standard output and standard error
/// on pipes. If the child still runs at the [`WITHIN`] deadline, `ran` attempts to kill it, calls
/// `wait`, and panics.
pub(crate) fn ran(command: &mut Command) -> Ran {
    finished(command, Stdio::piped())
}

/// `ran_into` is [`ran`] with standard output on `out`; the returned `stdout` is empty.
pub(crate) fn ran_into(command: &mut Command, out: File) -> Ran {
    finished(command, Stdio::from(out))
}

fn drained(stream: Option<impl Read + Send + 'static>) -> Option<JoinHandle<Vec<u8>>> {
    stream.map(|mut stream| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            stream.read_to_end(&mut bytes).expect("the stream reads");
            bytes
        })
    })
}

fn finished(command: &mut Command, out: Stdio) -> Ran {
    command
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(Stdio::piped());
    waitable().unwrap_or_else(|reason| panic!("the child is not started: {reason}"));
    let mut child = command.spawn().expect("the child starts");
    let stdout = drained(child.stdout.take());
    let stderr = drained(child.stderr.take());
    let deadline = Instant::now() + WITHIN;
    let status = loop {
        if let Some(status) = child.try_wait().expect("the child is waited on") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the child ends within {WITHIN:?}");
        }
        thread::sleep(Duration::from_millis(10));
    };
    let joined = |reader: Option<JoinHandle<Vec<u8>>>| {
        reader.map_or_else(Vec::new, |reader| reader.join().expect("the reader ends"))
    };
    Ran {
        code: status.code(),
        stdout: joined(stdout),
        stderr: joined(stderr),
    }
}

/// `read` parses the JSON file at `path`; it panics where the file is missing or holds no JSON.
pub(crate) fn read(path: &Path) -> Value {
    let bytes = fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    parsed(&bytes)
}

pub(crate) fn parsed(bytes: &[u8]) -> Value {
    let text = std::str::from_utf8(bytes).expect("the document is UTF-8");
    json::parse_unique(text).unwrap_or_else(|error| panic!("{error}: {text}"))
}

pub(crate) fn cleared(path: &Path) {
    match fs::symlink_metadata(path) {
        Ok(status) if status.is_dir() => {
            fs::remove_dir_all(path).expect("the directory is removed")
        }
        Ok(_) => fs::remove_file(path).expect("the file is removed"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

/// `copied` copies the file or the directory tree at `from` to `to`, making `to`'s parents.
pub(crate) fn copied(from: &Path, to: &Path) {
    fs::create_dir_all(to.parent().expect("a parent")).expect("the parents are made");
    if fs::metadata(from).expect("the entry reads").is_dir() {
        DirBuilder::new()
            .mode(0o700)
            .create(to)
            .expect("the copy is made");
        for entry in fs::read_dir(from).expect("the directory lists") {
            let entry = entry.expect("the directory lists");
            copied(&entry.path(), &to.join(entry.file_name()));
        }
    } else {
        fs::copy(from, to).expect("the file is copied");
    }
}

/// `member` is `value`'s member `key`; it panics where `value` is no object or lacks `key`.
pub(crate) fn member<'v>(value: &'v Value, key: &str) -> &'v Value {
    get(value, key).unwrap_or_else(|| panic!("{} holds {key}", json::line(value)))
}

pub(crate) fn member_mut<'v>(value: &'v mut Value, key: &str) -> &'v mut Value {
    match value {
        Value::Object(object) => object
            .get_mut(key)
            .unwrap_or_else(|| panic!("the object holds {key}")),
        other => panic!("{other:?} is an object"),
    }
}

pub(crate) fn get<'v>(value: &'v Value, key: &str) -> Option<&'v Value> {
    match value {
        Value::Object(object) => object.get(key),
        _ => None,
    }
}

pub(crate) fn put(value: &mut Value, key: &str, new: Value) {
    match value {
        Value::Object(object) => object.insert(key, new),
        other => panic!("{other:?} is an object"),
    }
}

pub(crate) fn removed(value: &mut Value, key: &str) {
    match value {
        Value::Object(object) => {
            object.remove(key);
        }
        other => panic!("{other:?} is an object"),
    }
}

pub(crate) fn text(words: &str) -> Value {
    Value::String(Text::from(words))
}

pub(crate) fn texts(items: &[&str]) -> Value {
    Value::Array(items.iter().map(|item| text(item)).collect())
}

pub(crate) fn int(number: u64) -> Value {
    Value::Integer(Integer::from(number))
}

pub(crate) fn object(members: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

pub(crate) fn listed(items: &[&str]) -> String {
    python::repr(&texts(items))
}
